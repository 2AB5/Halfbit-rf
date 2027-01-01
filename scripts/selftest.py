#!/usr/bin/env python3
"""Make fake tyre sensor recordings at known noise levels, then run compare.py on them.

Needs no dongle. The sensors are invented.
"""
import math, os, random, subprocess, sys

os.chdir(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
RATE, CHIP = 250_000, 118.8e-6
random.seed(1)


def frame(sensor, kpa, fahrenheit):
    b = bytes([0x4C, 0x90, 0x00, 0x70]) + sensor.to_bytes(3, "big") + bytes([int(kpa / 2.5), fahrenheit])
    bits = "0" * 40 + "".join(f"{x:08b}" for x in b + bytes([sum(b) & 255]))
    return "".join("10" if c == "1" else "01" for c in bits)


def recording(path, snr_db, packets=12):
    amp, noise = 40, 40 * 10 ** (-snr_db / 20) / math.sqrt(2)
    out = bytearray()
    for k in range(packets):
        chips = frame([0xABC001, 0xABC002][k % 2], 220 + 2.5 * (k % 2), 100 + k)
        for n in range(int(RATE * 0.2)):
            c = (n / RATE - 0.08) / CHIP
            on = amp if 0 <= c < len(chips) and chips[int(c)] == "1" else 0
            a = 2 * math.pi * 0.12 * n
            for v in (on * math.cos(a), on * math.sin(a)):
                out.append(max(0, min(255, int(v + random.gauss(0, noise) + 128))))
    with open(path, "wb") as f:
        f.write(out)


os.makedirs("recordings/selftest", exist_ok=True)
paths = []
for name, snr in (("strong", 15), ("medium", 5), ("weak", 0)):
    paths.append(f"recordings/selftest/{name}_433.8M_250k.cu8")
    print(f"Making {name}: 12 packets at {snr} dB", file=sys.stderr)
    recording(paths[-1], snr)
subprocess.run([sys.executable, "scripts/compare.py", *paths], check=True)
