# Halfbit-rf

Modulation analyser and weak-signal decoder for 433 MHz sensors, written in Rust.
It works on IQ recordings, such as those from an RTL-SDR.

Work in progress. So far it loads recordings and estimates their noise power.

## Build

    cargo build --release
    cargo test

## Licence

GPL-2.0-or-later. See [LICENSE](LICENSE).
