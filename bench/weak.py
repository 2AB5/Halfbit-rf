#!/usr/bin/env python3
"""How weak can a signal get? Adds noise to public recordings and gives both tools the same file.

usage: bench/weak.py [RTL_433_TESTS] [SENSOR ...]
"""
import json
import sys
import tempfile
from pathlib import Path

import numpy as np

from common import HERE, RATE, RTL_SETTINGS, halfbit, recordings_dir, rtl_433
from sensors import SENSORS

LEVELS = [15, 12, 9, 7, 6, 5, 4, 3, 2, 1, 0, -1, -2, -3, -4, -5, -6, -7, -8]
SEEDS = range(1001, 1006)  # not used while developing the decoder


def read_rtl(sensor, path, *settings):
    found = rtl_433(path, "-R", str(sensor["code"]), *settings)
    return [(float(d["time"].strip("@s")), sensor["theirs"](d)) for d in found if d["model"] in models(sensor)]


def models(sensor):
    # Both names appear in both folders: rtl_433 tells these two apart by tone spacing.
    return ("Fineoffset-WH24", "Fineoffset-WH65B") if sensor["model"] in ("Fineoffset-WH24", "Fineoffset-WH65B") else (sensor["model"],)


def read_halfbit(name, sensor, path):
    return [(d["time"] + sensor.get("lead", 0), sensor["ours"](bytes.fromhex(d["data"]))) for d in halfbit(path, name)]


def load(sensor, tests):
    """Join the sensor's recordings, scaled so that every packet has power 1.

    Returns the samples, the noise already in them, and what rtl_433 reads from the originals.
    """
    rng = np.random.default_rng(0)
    paths = sorted({p for g in sensor["files"] for p in tests.glob(g + ".cu8") if "_250k" in p.name or "k.cu8" not in p.name})
    signal, own, truth, used, at = [], [], [], 0, 0
    for path in paths:
        packets = read_rtl(sensor, path)
        if not packets:
            continue
        raw = np.fromfile(path, np.uint8).astype(np.float32) - 127.5
        x = raw[::2] + 1j * raw[1::2]
        power = np.abs(x) ** 2
        smooth = np.convolve(power, np.ones(9) / 9, "same")
        level = []
        for start, _ in packets:
            p = smooth[int(start * RATE) : int((start + sensor["length"]) * RATE)]
            level.append(np.mean(p[p > np.percentile(p, 97) / 2]))
        blocks = power[: len(power) // 32 * 32].reshape(-1, 32).mean(1)
        noise = max(np.percentile(blocks, 3) * 1.3, 0.5)
        gain = 1 / max(np.median(level) - noise, 1)
        if noise * gain > 0.1:
            continue  # already noisier than 10 dB
        pad = int(0.03 * RATE)
        quiet = np.sqrt(noise * gain / 2) * (rng.standard_normal(pad) + 1j * rng.standard_normal(pad))
        signal += [x * np.sqrt(gain), quiet]
        own.append(np.full(len(x) + pad, noise * gain, np.float32))
        for start, reading in packets:
            start += at / RATE
            if not any(reading == r and abs(start - s) < sensor.get("group", 0) for s, r in truth):
                truth.append((start, reading))
        at += len(x) + pad
        used += 1
    return np.concatenate(signal), np.concatenate(own), truth, used


def add_noise(signal, own, snr_db, seed, path):
    rng = np.random.default_rng(seed)
    n = len(signal)
    extra = np.sqrt(np.maximum(10 ** (-snr_db / 10) - own, 0) / 2)
    y = 40 * (signal + extra * (rng.standard_normal(n) + 1j * rng.standard_normal(n)))
    out = np.empty(2 * n)
    out[::2], out[1::2] = y.real, y.imag
    np.clip(np.floor(out + 127.5 + rng.random(2 * n)), 0, 255).astype(np.uint8).tofile(path)


def score(sensor, found, truth):
    """Messages read correctly, and readings that match nothing that was sent."""
    near = max(0.006, sensor.get("group", 0))
    used, wrong = set(), 0
    for time, reading in found:
        hits = {i for i, (t, r) in enumerate(truth) if r == reading and abs(time - t) <= near}
        used |= hits
        wrong += not hits and not any(r == reading and abs(time - t) < 1.2 for t, r in truth)
    return len(used), wrong


def crossing(rows, tool):
    """Signal level where the tool reads half the messages."""
    for a, b in zip(rows, rows[1:]):
        if a[tool] >= 50 > b[tool]:
            return round(b["snr"] + (50 - b[tool]) * (a["snr"] - b["snr"]) / (a[tool] - b[tool]), 1)


def main():
    tests = recordings_dir()
    results = {}
    print(f"{'sensor':24}{'messages':>9}{'halfbit':>9}{'rtl_433':>9}{'gain':>7}   dB at which half are read")
    for name in sys.argv[2:] or SENSORS:
        sensor = SENSORS[name]
        signal, own, truth, used = load(sensor, tests)
        rows = []
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "noisy_433.92M_250k.cu8"
            for snr in LEVELS:
                ours, theirs, each = [0, 0], [[0, 0] for _ in RTL_SETTINGS], []
                for seed in SEEDS:
                    add_noise(signal, own, snr, seed, path)
                    got = score(sensor, read_halfbit(name, sensor, path), truth)
                    each.append(100 * got[0] / len(truth))
                    ours = [a + b for a, b in zip(ours, got)]
                    for i, settings in enumerate(RTL_SETTINGS):
                        theirs[i] = [a + b for a, b in zip(theirs[i], score(sensor, read_rtl(sensor, path, *settings), truth))]
                best, total = max(theirs), len(SEEDS) * len(truth) / 100
                rows.append(dict(snr=snr, halfbit=ours[0] / total, rtl_433=best[0] / total, halfbit_wrong=ours[1], rtl_433_wrong=best[1], each_run=each))
        a, b = crossing(rows, "halfbit"), crossing(rows, "rtl_433")
        runs = [crossing([dict(snr=r["snr"], halfbit=r["each_run"][i]) for r in rows], "halfbit") for i in range(len(SEEDS))]
        results[name] = dict(title=sensor["title"], recordings=used, messages=len(truth), sensors=len({r[0] for _, r in truth}),
                             half_read_at=dict(halfbit=a, rtl_433=b, halfbit_each_run=runs), rows=rows)
        print(f"{sensor['title']:24}{len(truth):9}{a:9}{b:9}{b - a:7.1f}", flush=True)
    saved = HERE / "weak.json"
    if sys.argv[2:] and saved.exists():
        results = json.loads(saved.read_text()) | results
    saved.write_text(json.dumps(results, indent=1))


main()
