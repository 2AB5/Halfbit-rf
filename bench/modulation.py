#!/usr/bin/env python3
"""Does each tool's analyser recognise how an unknown signal is modulated?

usage: bench/modulation.py [RTL_433_TESTS]      (needs RTL_433_SOURCE, a checkout of rtl_433)

rtl_433's decoders give the right answer: a recording counts if one of them reads it, and the
modulation and timing that decoder is written for are what the analysers should find. Neither
analyser is told which device it is.
"""
import hashlib
import json
import os
import re
import subprocess
import sys
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from common import HALFBIT, HERE, RTL_433, json_lines, recordings_dir

FAMILY = {"PWM": "PWM", "PPM": "PPM", "PCM": "PCM", "NRZS": "PCM", "RZ": "PCM", "MANCHESTER_ZEROBIT": "MC", "DMC": "MC"}


def devices(source):
    """Modulation and timing of every decoder, from rtl_433's source, by decoder number."""
    names = re.findall(r"^\s*DECL\((\w+)\)", (source / "include/rtl_433_devices.h").read_text(), re.M)
    text = "\n".join(p.read_text(errors="ignore") for p in (source / "src/devices").glob("*.c"))
    table = {}
    for number, name in enumerate(names, 1):
        body = re.search(r"r_device(?: const)?\s+(?:const\s+)?" + name + r"\s*=\s*\{(.*?)\n\};", text, re.S)
        get = lambda k: (re.search(rf"\.{k}\s*=\s*([^,\n]+)", body[1]) or [0, "0"])[1].strip()
        kind = get("modulation")
        family = FAMILY.get(kind.split("PULSE_")[-1])
        if family and "PULSE_" in kind:
            table[number] = ("FSK" if kind.startswith("FSK") else "OOK", family, number_in(get("short_width")), number_in(get("long_width")))
    return table


def number_in(text):
    text = re.sub(r"(?<=\d)f\b", "", text)
    return float(eval(text, {"__builtins__": {}})) if re.fullmatch(r"[\d.+*/() -]+", text) else 0.0


def sample_rate(path):
    m = re.search(r"_(\d+(?:\.\d+)?)([kM])\.c[us]", path.name)
    return int(float(m[1]) * (1e3 if m[2] == "k" else 1e6)) if m else 250_000


def only_decoder(path, tests):
    """Folders say which decoder a recording is for when it is off by default."""
    for folder in path.parents:
        if folder == tests:
            return []
        if (folder / "protocol").is_file():
            number = (folder / "protocol").read_text().split()[:1]
            return ["-R", number[0]] if number and number[0].isdigit() else []


def near(a, b):
    return b > 0 and abs(a - b) <= 0.2 * b


def right(guess, truth):
    """Carrier, kind and timing all right, timing to within 20%."""
    if not guess or guess[0] != truth[0]:
        return False
    _, kind, short, long = guess
    _, want, s, l = truth
    if want == "PCM" and l and s != l:  # returns to zero: l is the bit period
        return kind in ("PCM", "PPM") and (near(short, s) or near(short, l))
    if want == "PCM":  # many of these decoders undo Manchester afterwards
        return kind in ("PCM", "MC") and near(short, s)
    return kind == want and near(short, s) and (want == "MC" or near(long, l))


def ask_halfbit(path, time):
    kinds = {"Manchester": "MC", "Pwm": "PWM", "Ppm": "PPM", "Nrz": "PCM", "Rz": "PCM"}
    for d in json_lines([HALFBIT, "analyze", str(path), "-s", str(sample_rate(path)), "--json"]):
        if d["start"] - 0.003 <= time <= d["end"] + 0.003:
            return d["keying"], kinds.get(d["modulation"]), d["short_us"], d["long_us"]


def ask_rtl_433(path, time, keying):
    kinds = {"PWM": "PWM", "PPM": "PPM", "PCM": "PCM", "MC_ZEROBIT": "MC", "DMC": "MC"}
    text = subprocess.run([RTL_433, "-c", "/dev/null", "-A", "-F", "null", "-r", str(path)], capture_output=True, text=True, errors="ignore").stderr
    best = None
    for block in re.split(r"(?=Detected (?:OOK|FSK) package)", text)[1:]:
        at = re.search(r"@([\d.]+)s", block)
        found = re.search(r"m=(OOK|FSK)_(\w+),s=(\d+),l=(\d+)", block)
        if at and found and abs(float(at[1]) - time) < 0.0005 and (best is None or found[1] == keying):
            best = found[1], kinds.get(found[2]), float(found[3]), float(found[4])
    return best


def main():
    tests = recordings_dir()
    if "RTL_433_SOURCE" not in os.environ:
        sys.exit("set RTL_433_SOURCE to a checkout of rtl_433")
    table = devices(Path(os.environ["RTL_433_SOURCE"]))

    def case(path):
        command = [RTL_433, "-c", "/dev/null", *only_decoder(path, tests), "-M", "protocol", "-r", str(path), "-F", "json"]
        read = [d for d in json_lines(command) if "protocol" in d]
        if not read or path.stat().st_size > 3e7:
            return None
        number = Counter(d["protocol"] for d in read).most_common(1)[0][0]
        times = [float(d["time"][1:-1]) for d in read if d["protocol"] == number and d.get("time", "").startswith("@")]
        if number not in table or not times:
            return None
        truth = table[number]
        return path, number, right(ask_halfbit(path, times[0]), truth), right(ask_rtl_433(path, times[0], truth[0]), truth)

    paths = [p for p in tests.rglob("*") if p.suffix in (".cu8", ".cs16")]
    with ThreadPoolExecutor(os.cpu_count()) as pool:
        cases = [c for c in pool.map(case, paths) if c]

    # The analyser was developed on up to four recordings of each device, picked by hash.
    cases.sort(key=lambda c: hashlib.md5(("full/" + str(c[0].relative_to(tests.parent))).encode()).hexdigest())
    seen, sets = Counter(), defaultdict(list)
    for c in cases:
        sets["used in development" if seen[c[1]] < 4 else "never used"].append(c)
        seen[c[1]] += 1
    result = {}
    for name, group in sets.items():
        n = len(group)
        a, b = sum(c[2] for c in group), sum(c[3] for c in group)
        result[name] = dict(recordings=n, devices=len({c[1] for c in group}), halfbit=a, rtl_433=b)
        print(f"{name}: {n} recordings of {result[name]['devices']} devices. halfbit {a} ({100 * a / n:.1f}%), rtl_433 -A {b} ({100 * b / n:.1f}%)")
    (HERE / "modulation.json").write_text(json.dumps(result, indent=1))


main()
