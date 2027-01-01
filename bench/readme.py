#!/usr/bin/env python3
"""Puts the numbers from weak.json and modulation.json into README.md."""
import json
import re

from common import HERE
from sensors import SENSORS

COMMIT = "d683b6ce5a1b57542c9c8e860ad027b3a1496725"


def db(x):
    return ("\u2212" if x < 0 else "") + f"{abs(x):.1f}"


def source(files):
    folders = dict.fromkeys(re.sub(r"(/0\*)?(/\*\*)?/\*$", "", f) for f in files)
    return ", ".join(f"[{f}](https://github.com/merbanan/rtl_433_tests/tree/{COMMIT}/tests/{f})" for f in folders)


weak = json.loads((HERE / "weak.json").read_text())
rows = ["| Sensor | halfbit | rtl_433 | Gain | Recordings | Source |", "|---|---|---|---|---|---|"]
for name, d in weak.items():
    a, b = d["half_read_at"]["halfbit"], d["half_read_at"]["rtl_433"]
    rows.append(f"| {d['title']} | {db(a)} dB | {db(b)} dB | {b - a:.1f} dB | {d['recordings']} | {source(SENSORS[name]['files'])} |")
guess = ["| Recordings | Devices | halfbit | rtl_433 `-A` |", "|---|---|---|---|"]
for name, d in json.loads((HERE / "modulation.json").read_text()).items():
    share = lambda k: f"{d[k]} ({100 * d[k] / d['recordings']:.0f}%)"
    guess.append(f"| {d['recordings']}, {name} | {d['devices']} | {share('halfbit')} | {share('rtl_433')} |")

text = (HERE / "README.md").read_text()
for mark, table in (("weak", rows), ("modulation", guess)):
    text = re.sub(rf"(<!-- {mark} -->\n).*?(\n<!-- end -->)", lambda m: m[1] + "\n".join(table) + m[2], text, flags=re.S)
(HERE / "README.md").write_text(text)
