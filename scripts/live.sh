#!/bin/bash
# Watch for bursts until Ctrl-C. Nothing is saved.
source "$(dirname "$0")/common.sh"
need rtl_sdr
[ -x $halfbit ] || die "Run scripts/setup.sh first"
rtl_sdr -f $FREQ -s $RATE -g "${GAIN:-$(saved_gain)}" - 2>/dev/null | $halfbit live -s $RATE
