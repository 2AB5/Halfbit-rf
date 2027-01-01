#!/usr/bin/env python3
"""A weather station whose second tone falls just outside the dongle's view.

usage: bench/offcentre.py [RTL_433_TESTS]
"""
from common import RTL_SETTINGS, halfbit, recordings_dir, rtl_433

files = sorted((recordings_dir() / "fineoffset/fineoffset_wh2303/01").glob("433*/*.cu8"))
ours = sum(bool(halfbit(f, "wh24")) for f in files)
theirs = [sum(any("WH24" in d["model"] or "WH65" in d["model"] for d in rtl_433(f, *s)) for f in files) for s in RTL_SETTINGS]
print(f"{len(files)} recordings: halfbit reads {ours}, rtl_433 {max(theirs)} at best")
