#!/usr/bin/env python3
"""Runs halfbit on every public recording and lists reads that rtl_433 does not confirm.

usage: bench/false_reads.py [RTL_433_TESTS]      (about 20 minutes)
"""
import os
import re
from concurrent.futures import ThreadPoolExecutor

from common import HALFBIT, RTL_433, json_lines, recordings_dir
from sensors import SENSORS

tests = recordings_dir()
files = [p for p in tests.rglob("*.cu8") if not (m := re.search(r"_([\d.]+[kM])\.cu8", p.name)) or m[1] == "250k"]


def check(path):
    ours = json_lines([HALFBIT, "decode", str(path)])
    if not ours:
        return 0, []
    codes = {str(SENSORS[d["protocol"]]["code"]) for d in ours}
    found = {d["protocol"] for c in codes for d in json_lines([RTL_433, "-c", "/dev/null", "-R", c, "-M", "protocol", "-r", str(path), "-F", "json"])}
    return len(ours), [d for d in ours if SENSORS[d["protocol"]]["code"] not in found]


with ThreadPoolExecutor(os.cpu_count()) as pool:
    results = list(pool.map(check, files))
for path, (_, odd) in zip(files, results):
    for d in odd:
        print(path.relative_to(tests), d["protocol"], d["quality"], d["data"])
print(f"{len(files)} recordings, {sum(r[0] for r in results)} reads, {sum(len(r[1]) for r in results)} not confirmed")
