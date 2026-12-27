# Halfbit-rf

Modulation analyser and weak-signal decoder for 433 MHz sensors, written in Rust.
It works on IQ recordings, such as those from an RTL-SDR.

Work in progress. So far it loads recordings, finds bursts and measures their pulse and gap widths.

## Build

    cargo build --release
    cargo test

## Licence

GPL-2.0-or-later. See [LICENSE](LICENSE).
