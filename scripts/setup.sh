#!/bin/bash
# Check the tools and the dongle, then build and test.
source "$(dirname "$0")/common.sh"
bad=0
for t in cargo python3 rtl_sdr rtl_test rtl_433; do
    if command -v $t >/dev/null; then echo "ok       $t"; else echo "MISSING  $t"; bad=1; fi
done
[ $bad = 0 ] || die "
On Debian or Ubuntu:  sudo apt install rtl-sdr rtl-433 python3
Rust:                 https://rustup.rs"
cargo test --release 2>&1 | grep -E '^test result|FAILED|^error' | grep -v ' 0 passed'
cargo build --release 2>&1 | tail -1
[ -x $halfbit ] || die "build failed"

echo; echo "Dongle:"
info=$(timeout 3 rtl_test 2>&1 || true)
echo "$info" | grep -iE 'found|blog|tuner|usb_|failed|no supported' | sed 's/^/  /'
if echo "$info" | grep -q 'No supported devices'; then
    echo "  Not found. Plug it in and run this again."
elif echo "$info" | grep -qE 'usb_claim|usb_open'; then
    echo "  Found but not usable. Close other SDR programs. If that is not it, run:"
    echo "    sudo rmmod dvb_usb_rtl28xxu"
elif ! echo "$info" | grep -qi 'blog v4'; then
    echo "  Not reported as a Blog V4. If yours is a V4, install the RTL-SDR Blog driver:"
    echo "    https://github.com/rtlsdrblog/rtl-sdr-blog"
fi
