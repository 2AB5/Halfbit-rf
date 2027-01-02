#!/bin/bash
# usage: scripts/record.sh NAME [SECONDS]
# Record once, so both tools can be given the same samples later.
source "$(dirname "$0")/common.sh"
name=${1:-}; seconds=${2:-120}; gain=${GAIN:-$(saved_gain)}
[[ $name =~ ^[A-Za-z0-9-]+$ ]] || die "usage: scripts/record.sh NAME [SECONDS]   (letters, digits and - only)"
[[ $seconds =~ ^[1-9][0-9]*$ ]] || die "SECONDS must be a whole number"
[ "$gain" != 0 ] || die "gain 0 means automatic. Use a fixed gain"
need rtl_sdr
[ -x $halfbit ] || die "Run scripts/setup.sh first"
mkdir -p recordings
rec=recordings/${name}_$(python3 -c "print('%g' % ($FREQ / 1e6))")M_250k.cu8
[ ! -e "$rec" ] || die "$rec already exists. Pick another name"
echo "Recording $seconds s at $gain dB. Bursts show below as they are heard."
rtl_sdr -f $FREQ -s $RATE -g "$gain" -n $((seconds * RATE)) - 2>recordings/rtl_sdr.log |
    tee "$rec" | $halfbit live -s $RATE | grep --line-buffered -E 'burst at|modulation| at [0-9.]+ s: '
bytes=$(stat -c %s "$rec")
[ "$bytes" -gt 0 ] || { rm "$rec"; cat recordings/rtl_sdr.log; die "nothing recorded"; }
got=$((bytes / 2 / RATE))
echo "gain=$gain freq=$FREQ rate=$RATE seconds=$got asked=$seconds date=$(date -Is)" > "${rec%.cu8}.txt"
echo "Saved $rec ($got s). Next: scripts/compare.py"
if [ "$bytes" -lt $((seconds * RATE * 2)) ]; then
    cp recordings/rtl_sdr.log "${rec%.cu8}.log"
    if grep -q 'Signal caught' recordings/rtl_sdr.log; then
        echo "Stopped by you at $got s of $seconds s."
        exit 0
    fi
    echo
    grep -q 'status: 5' recordings/rtl_sdr.log && echo "The dongle disconnected from USB. Check the cable, the port and power."
    echo "STOPPED EARLY: $got s of $seconds s. What was recorded is good. The dongle's last words:"
    grep -v '^ *$' recordings/rtl_sdr.log | tail -5 | sed 's/^/  /'
    echo "The kernel's (look for \"USB disconnect\" or \"reset\"):"
    { dmesg 2>/dev/null || journalctl -k -n 200 --no-pager 2>/dev/null; } | grep -i usb | tail -5 | sed 's/^/  /'
    echo "If that is empty, run: sudo dmesg | grep -i usb | tail"
    exit 1
fi
