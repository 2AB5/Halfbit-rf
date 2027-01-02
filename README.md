# Halfbit-rf

Reads 433 MHz sensors that are too weak for a threshold, and works out the modulation of signals
it does not know. Written in Rust, for RTL-SDR recordings and live use.

Try it on a recording in your browser: [Halfbit viewer](https://2ab5.github.io/Halfbit-rf/).

![The same tyre sensor received in the car and about 15 m away](docs/near-and-far.png)

## Why

[rtl_433](https://github.com/merbanan/rtl_433) compares the power of everything it receives with a
threshold. That is fast and covers hundreds of devices, but a weak sensor is lost once its power
drops to the level of the noise. I wanted to see how much further the same dongle could go.

## How it works

1. Search for a sensor's known start pattern at every frequency in the recording.
2. Tune to it and add up the signal over each half-bit, so that the noise averages out.
3. Compare the halves of each bit. Most sensors need no threshold.
4. Check the packet's checksum, and that nothing stronger could have caused it.

## Results

| Test | halfbit | rtl_433 |
|---|---|---|
| Tyre packets, in the car (6 min) | 116 | 102 |
| Tyre packets, about 15 m away (5 min) | 12 | 0 |
| Weather station, dongle tuned off-centre | 44 of 44 | 0 |
| Modulation recognised, 2,347 recordings | 92% | 44% (`-A`) |

With noise added to public recordings, halfbit reads signals 8 to 12 dB weaker across ten types of
sensor. [bench](bench/README.md) has the charts, the sources and the scripts to repeat it.

- rtl_433 is shown at the best of several settings.
- The car tests are one car and one type of sensor. The decoder was developed on those recordings
  and on the public collection.
- The 15 m recording was tuned 0.12 MHz off the sensor, which cost it about 3 dB. With that
  corrected in software, rtl_433 reads 3 of the 12 and halfbit all 12.
- Filtered to the sensor's frequency first, rtl_433 reads 10 of the 12.
- rtl_433's own decoders supply the answers for the last row. 44% is its analyser for unknown
  signals, not its decoders.

## Use

[Releases](https://github.com/2AB5/Halfbit-rf/releases) have programs for Windows, macOS and Linux,
including 64-bit Raspberry Pi OS. To build it yourself, install [Rust](https://rustup.rs) and run:

    cargo build --release

    target/release/halfbit analyze recording.cu8     modulation and timing of each burst
    target/release/halfbit decode recording.cu8      packets from the sensors below
    rtl_sdr -f 433.92M -s 250000 - | target/release/halfbit live

`live` prints packets as they arrive, and the modulation of signals it cannot decode. For other
radios, give the sample rate and format: `live -s 2000000 -i cs8` for a HackRF at 2 MS/s.

[TESTING.md](TESTING.md) describes the scripts that record and compare with rtl_433.
`scripts/build-web.sh` rebuilds the decoder used by the viewer in [docs](docs).

## Sensors

`decode` reads tyre sensors from Schrader (two types), Toyota and GM, and weather sensors: LaCrosse
TX141W, Acurite Tower, Ambient Weather WH31E, and Fine Offset WH24, WH25 and WH65B. It gives each
packet's raw bytes and its readings, such as pressure and temperature.

## Limits

- Ten types of sensor. rtl_433 reads hundreds, so use it for everyday listening.
- Decoding uses 250 kHz of bandwidth. Higher sample rates are lowered to that, keeping the middle.
- Tested with recordings at 250,000 samples per second. Other radios and rates have been tried by
  converting those recordings, not with the radios themselves.
- Close to its limit it can misread: about 2% of packets from one Schrader type at −5 dB.

## Credits

Packet formats come from rtl_433, and test recordings from
[rtl_433_tests](https://github.com/merbanan/rtl_433_tests).

GPL-2.0-or-later. See [LICENSE](LICENSE).

## Help wanted: recordings

More sensors need more recordings. Please open an issue with a `.cu8` file, the sensor's name and
what its display showed. Weak or distant recordings help most. Do not post car key recordings, and
remember that a tyre sensor's recording contains its ID.
