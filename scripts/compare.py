#!/usr/bin/env python3
"""Run halfbit and rtl_433 over the same recordings and compare them.

usage: scripts/compare.py [RECORDING.cu8 ...]     default: everything in recordings/
"""
import collections, glob, json, os, re, shutil, subprocess, sys, time

os.chdir(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
HALFBIT = "target/release/halfbit"
RTL_433 = ["rtl_433", "-c", "/dev/null"]
# rtl_433 is run with each of these and gets credit for its best.
SETTINGS = [[], ["-Y", "autolevel"], ["-Y", "autolevel", "-Y", "magest"], ["-Y", "autolevel", "-Y", "minsnr=3"]]
MODELS = {
    "Schrader": "schrader",
    "Schrader-EG53MA4": "eg53ma4",
    "LaCrosse-TX141W": "tx141w",
    "Fineoffset-WH24": "wh24",
    "Fineoffset-WH65B": "wh65b",
    "Fineoffset-WH25": "wh25",
    "AmbientWeather-WH31E": "wh31e",
    "Acurite-Tower": "acurite",
    "GM-Aftermarket": "gm",
    "Toyota": "toyota",
}
SAME_PACKET = 0.05  # seconds
SAME_MESSAGE = 0.5  # these repeat each message, and rtl_433 reports it once


def window(who):
    return SAME_MESSAGE if who[0] in ("tx141w", "acurite") else SAME_PACKET


def halfbit_packet(d):
    b = bytes.fromhex(d["data"])
    p = d["protocol"]
    if p == "eg53ma4":
        return p, b[4:7].hex().upper(), f"{b[7] * 2.5:.0f} kPa, {(b[8] - 32) / 1.8:.0f} C"
    if p == "schrader":
        v = (int.from_bytes(b[:8], "big") >> 4).to_bytes(8, "big")
        return p, "%07X" % (int.from_bytes(v[1:5], "big") & 0xFFFFFFF), f"{v[5] * 2.5:.0f} kPa, {v[6] - 50} C"
    if p == "tx141w":
        return p, str((b[0] & 7) << 16 | b[1] << 8 | b[2]), ""
    if p == "acurite":
        return p, str((b[0] & 63) << 8 | b[1]), f"{((b[4] & 127) << 7 | b[5] & 127) * 0.1 - 100:.1f} C"
    if p == "gm":
        return p, str(int.from_bytes(b[2:7], "big")), f"{b[7] * 2.75:.0f} kPa, {b[8] - 60} C"
    if p == "wh25":
        return p, str((b[0] & 15) << 4 | b[1] >> 4), f"{((b[1] & 3) << 8 | b[2]) * 0.1 - 40:.1f} C"
    if p == "wh31e":
        return p, str(b[1]), f"{((b[2] & 3) << 8 | b[3]) * 0.1 - 40:.1f} C"
    if p == "toyota":  # half-bits: equal halves make a one
        half = [b[i // 8] >> (7 - i % 8) & 1 for i in range(64)]
        return p, "%08x" % int("".join("01"[half[i] == half[i + 1]] for i in range(0, 64, 2)), 2), ""
    return "wh24/wh65b", str(b[1]), ""


def rtl_packet(d):
    p = MODELS[d["model"]]
    return ("wh24/wh65b" if p in ("wh24", "wh65b") else p), str(d["id"])


def run(cmd):
    t = time.time()
    r = subprocess.run(cmd, capture_output=True, text=True, errors="replace")
    if r.returncode:
        sys.exit(f"{' '.join(cmd)}\n{r.stderr.strip()}")
    return r.stdout, r.stderr, time.time() - t


def json_lines(text):
    return [json.loads(l) for l in text.splitlines() if l.startswith("{")]


def unique(packets):
    """Drop repeats of one packet: same sensor at the same moment."""
    out = []
    for t, who, *rest in sorted(packets, key=lambda p: p[0]):
        if not any(who == q[1] and abs(t - q[0]) < window(who) for q in out):
            out.append((t, who, *rest))
    return out


def measure(path):
    source = ["-s", "250000", "-r", f"cu8:{path}"]
    out, _, _ = run([HALFBIT, "decode", path])
    ours = []
    for d in json_lines(out):
        protocol, sensor, text = halfbit_packet(d)
        ours.append((d["time"], (protocol, sensor), text))
    theirs, others, snr = [], collections.Counter(), {}
    for extra in SETTINGS:
        out, _, _ = run(RTL_433 + extra + source + ["-F", "json", "-M", "level"])
        found = []
        for d in json_lines(out):
            if d.get("model") in MODELS:
                t = float(d["time"].strip("@s"))
                found.append((t, rtl_packet(d)))
                snr[round(t, 2)] = d.get("snr")
            elif not extra:
                others[d.get("model")] += 1
        theirs.append(unique(found))
    kinds, t_ours = collections.Counter(), 0
    out, _, t_ours = run([HALFBIT, "analyze", path, "--json"])
    for d in json_lines(out):
        if d["modulation"] != "Unknown":
            kinds[f"{d['keying']} {d['modulation']} {d['short_us']:.0f} us"] += 1
    _, err, t_theirs = run(RTL_433 + ["-A", "-F", "null"] + source)
    guesses = collections.Counter(re.findall(r"Guessing modulation: ([^\n]+)", re.sub(r"\x1b\[[0-9;]*m", "", err)))
    return dict(ours=unique(ours), theirs=theirs, others=others, snr=snr, kinds=kinds, guesses=guesses, seconds=(t_ours, t_theirs))


def main():
    paths = sys.argv[1:] or sorted(glob.glob("recordings/*.cu8"))
    if not paths:
        sys.exit("No recordings yet. Make one with scripts/record.sh")
    if not os.access(HALFBIT, os.X_OK) or not shutil.which("rtl_433"):
        sys.exit("Run scripts/setup.sh first")
    results = {}
    for p in paths:
        print(f"Reading {os.path.basename(p)} ...", file=sys.stderr)
        results[p] = measure(p)

    # There is no answer key for an off-air recording. Count a packet only if rtl_433 read it
    # too, or its sensor turned up more than once; a checksum alone passes 1 in 256 mistakes.
    seen = collections.Counter(who for r in results.values() for _, who, *_ in r["ours"])
    trusted = {who for who, n in seen.items() if n > 1} | {who for r in results.values() for run_ in r["theirs"] for _, who in run_}

    lines = [f"{'recording':28} {'halfbit':>8} {'rtl_433':>8} {'(default)':>10} {'only ours':>10} {'only theirs':>12} {'doubtful':>9}"]
    for p, r in results.items():
        ours = [q for q in r["ours"] if q[1] in trusted]
        best = max(r["theirs"], key=len)
        met = lambda q, others: any(q[1] == o[1] and abs(q[0] - o[0]) < window(q[1]) for o in others)
        lines.append(
            f"{os.path.basename(p)[:-4]:28} {len(ours):8} {len(best):8} {len(r['theirs'][0]):10} "
            f"{sum(not met(q, best) for q in ours):10} {sum(not met(q, ours) for q in best):12} {len(r['ours']) - len(ours):9}"
        )
    lines += ["", "Packets from the sensor types both tools can read. rtl_433 is shown at its best of",
              f"{len(SETTINGS)} settings. Doubtful: a sensor halfbit heard once and rtl_433 never did."]

    sensors = collections.defaultdict(list)
    for r in results.values():
        for _, who, text in r["ours"]:
            if who in trusted:
                sensors[who].append(text)
    if sensors:
        lines += ["", "Sensors heard, with their last reading"]
        lines += [f"  {k[0]:10} {k[1]:9} {len(v):4} packets   {v[-1]}".rstrip() for k, v in sorted(sensors.items())]

    for p, r in results.items():
        top = lambda c: ", ".join(f"{k} x{n}" for k, n in c.most_common(3)) or "nothing"
        lines += ["", os.path.basename(p), f"  halfbit sees   {top(r['kinds'])}", f"  rtl_433 -A     {top(r['guesses'])}"]
        if r["others"]:
            lines.append(f"  rtl_433 also decoded   {top(r['others'])}")
        levels = sorted(v for v in r["snr"].values() if v is not None)
        if levels:
            lines.append(f"  rtl_433 packet SNR     {levels[0]:.0f} to {levels[-1]:.0f} dB")
        lines.append(f"  analysis time  halfbit {r['seconds'][0]:.2f} s, rtl_433 {r['seconds'][1]:.2f} s")
    report = "\n".join(lines)
    print(report)
    os.makedirs("recordings", exist_ok=True)
    with open("recordings/report.txt", "w") as f:
        f.write(report + "\n")
    print("\nSaved as recordings/report.txt", file=sys.stderr)


main()
