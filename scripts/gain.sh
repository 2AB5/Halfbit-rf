#!/bin/bash
# Try several gains with nothing transmitting, and save the best one.
source "$(dirname "$0")/common.sh"
need rtl_sdr python3
mkdir -p recordings
echo "Keep fobs and sensors quiet for about 20 seconds."
for g in 10 20 30 37 44 49; do
    f=$(mktemp); rtl_sdr -f $FREQ -s $RATE -g $g -n $((2 * RATE)) "$f" 2>/dev/null || { rm -f "$f"; die "rtl_sdr failed. Run scripts/setup.sh"; }
    echo "$g $f"
done | python3 scripts/gain.py recordings/gain.txt
