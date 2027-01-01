cd "$(dirname "${BASH_SOURCE[0]}")/.."
RATE=250000
FREQ=${FREQ:-433800000}
halfbit=target/release/halfbit
die() { echo "$*" >&2; exit 1; }
need() { for t in "$@"; do command -v "$t" >/dev/null || die "$t is not installed. Run scripts/setup.sh"; done; }
saved_gain() { cat recordings/gain.txt 2>/dev/null || echo 30; }
