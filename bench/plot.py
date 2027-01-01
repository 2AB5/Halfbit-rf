#!/usr/bin/env python3
"""Draws weak.png from weak.json."""
import json

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt

from common import HERE

data = {k: d for k, d in json.loads((HERE / "weak.json").read_text()).items() if d["recordings"] > 2}
plt.rcParams.update({"font.size": 9, "axes.linewidth": 0.8})
fig, axes = plt.subplots(3, 3, figsize=(10, 7.6), sharex=True, sharey=True)
for ax, d in zip(axes.flat, data.values()):
    snr = [r["snr"] for r in d["rows"]]
    ax.plot(snr, [r["halfbit"] for r in d["rows"]], "o-", ms=3, lw=1.3, color="C0", label="halfbit")
    ax.plot(snr, [r["rtl_433"] for r in d["rows"]], "s--", ms=3, lw=1.3, color="C1", label="rtl_433, best of 6 settings")
    ax.axhline(50, color="0.8", lw=0.8, zorder=0)
    ax.set_title(f"{d['title']}  ({d['messages']} messages)", fontsize=9)
    ax.grid(color="0.93", lw=0.6)
axes[0, 0].set(xlim=(15.5, -8.5), ylim=(-4, 104))
for ax in axes[-1]:
    ax.set_xlabel("signal to noise in 250 kHz (dB)\nstronger \u2190      \u2192 weaker")
for ax in axes[:, 0]:
    ax.set_ylabel("messages read (%)")
fig.legend(*axes[0, 0].get_legend_handles_labels(), loc="upper center", ncols=2, frameon=False, fontsize=10)
fig.tight_layout(rect=(0, 0, 1, 0.965))
fig.savefig(HERE / "weak.png", dpi=150)
