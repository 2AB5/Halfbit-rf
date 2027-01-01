# Testing on your own signals

Linux, an RTL-SDR, and about an hour. Recordings stay in `recordings/`, which git ignores.

    scripts/setup.sh                 check tools and dongle, build, run the tests
    scripts/selftest.py              try the comparison on made-up signals, no dongle needed
    scripts/gain.sh                  choose a fixed gain, with nothing transmitting
    scripts/live.sh                  watch for bursts, Ctrl-C to stop
    scripts/record.sh NAME SECONDS   record, showing bursts as they arrive
    scripts/compare.py               run both tools on every recording and save a report

Both tools always read the same recording. `GAIN=25 scripts/record.sh ...` overrides the saved
gain and `FREQ=315000000 scripts/record.sh ...` changes the frequency.

Allow 30 MB of disk a minute, and about 1 GB of memory to compare a 5 minute recording.

Do not publish recordings of car fobs, or tyre sensor IDs.
