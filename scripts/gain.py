"""Pick a gain: high enough to hear the antenna over the converter, low enough to leave headroom."""
import math, os, sys

rows = []
for line in sys.stdin:
    gain, path = line.split()
    with open(path, "rb") as f:
        raw = f.read()[100_000:]  # the first 0.2 s is the tuner settling
    os.unlink(path)
    if not raw:
        sys.exit("no samples received")
    n = len(raw)
    mean = sum(raw) / n
    rms = math.sqrt(sum((b - mean) ** 2 for b in raw) / n)
    rows.append((int(gain), rms, 100 * sum(b in (0, 255) for b in raw) / n))

print("  gain   noise level   at full scale")
for g, rms, clip in rows:
    print(f"  {g:3d} dB   {rms:8.2f}      {clip:6.3f} %")
good = [r for r in rows if r[1] >= 2 and r[2] < 0.01]
quiet = [r for r in rows if r[2] < 0.01]
if good:
    best = good[0][0]
elif quiet:
    best = quiet[-1][0]
else:
    best = rows[0][0]
with open(sys.argv[1], "w") as f:
    f.write(f"{best}\n")
print(f"Using {best} dB. Keep it for every recording you want to compare.")
if rows[-1][1] < 1.2 * rows[0][1]:
    print("The noise barely changes with gain. Check that the antenna is connected.")
