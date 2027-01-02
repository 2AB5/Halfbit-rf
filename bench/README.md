# Comparing halfbit with rtl_433

Both tools are given the same files. rtl_433 is run at six settings and its best score counts.

## Weak signals

![Messages read against signal strength, nine sensors](weak.png)

Signal strength at which each tool still reads half the messages. Lower is better.

<!-- weak -->
| Sensor | halfbit | rtl_433 | Gain | Recordings | Source |
|---|---|---|---|---|---|
| Toyota PMV-C210 tyre | −0.8 dB | 8.3 dB | 9.1 dB | 15 | [Toyota_TPMS](https://github.com/merbanan/rtl_433_tests/tree/d683b6ce5a1b57542c9c8e860ad027b3a1496725/tests/Toyota_TPMS) |
| Schrader EG53MA4 tyre | −6.0 dB | 4.9 dB | 10.9 dB | 6 | [Schrader_EG53MA4_TPMS/01](https://github.com/merbanan/rtl_433_tests/tree/d683b6ce5a1b57542c9c8e860ad027b3a1496725/tests/Schrader_EG53MA4_TPMS/01), [Schrader_TPMS_SMD3MA4/02](https://github.com/merbanan/rtl_433_tests/tree/d683b6ce5a1b57542c9c8e860ad027b3a1496725/tests/Schrader_TPMS_SMD3MA4/02) |
| Schrader tyre | −5.6 dB | 4.2 dB | 9.8 dB | 54 | [Schrader/01](https://github.com/merbanan/rtl_433_tests/tree/d683b6ce5a1b57542c9c8e860ad027b3a1496725/tests/Schrader/01) |
| GM aftermarket tyre | −5.3 dB | 4.7 dB | 10.0 dB | 1 | [gm_tpms](https://github.com/merbanan/rtl_433_tests/tree/d683b6ce5a1b57542c9c8e860ad027b3a1496725/tests/gm_tpms) |
| Ambient Weather WH31E | −2.7 dB | 7.1 dB | 9.8 dB | 16 | [ambient_weather/04](https://github.com/merbanan/rtl_433_tests/tree/d683b6ce5a1b57542c9c8e860ad027b3a1496725/tests/ambient_weather/04), [ambient_weather/06](https://github.com/merbanan/rtl_433_tests/tree/d683b6ce5a1b57542c9c8e860ad027b3a1496725/tests/ambient_weather/06) |
| Fine Offset WH25 | −2.3 dB | 9.4 dB | 11.7 dB | 7 | [fineoffset/fineoffset_wh25](https://github.com/merbanan/rtl_433_tests/tree/d683b6ce5a1b57542c9c8e860ad027b3a1496725/tests/fineoffset/fineoffset_wh25) |
| Fine Offset WH24 | −1.1 dB | 7.3 dB | 8.4 dB | 33 | [fineoffset/fineoffset_wh2303](https://github.com/merbanan/rtl_433_tests/tree/d683b6ce5a1b57542c9c8e860ad027b3a1496725/tests/fineoffset/fineoffset_wh2303), [fineoffset/fineoffset_wh24](https://github.com/merbanan/rtl_433_tests/tree/d683b6ce5a1b57542c9c8e860ad027b3a1496725/tests/fineoffset/fineoffset_wh24) |
| Fine Offset WH65B | −1.9 dB | 6.2 dB | 8.1 dB | 13 | [fineoffset/fineoffset_wh65b](https://github.com/merbanan/rtl_433_tests/tree/d683b6ce5a1b57542c9c8e860ad027b3a1496725/tests/fineoffset/fineoffset_wh65b) |
| Acurite Tower | −4.6 dB | 3.3 dB | 7.9 dB | 3 | [acurite/Acurite_592TXR](https://github.com/merbanan/rtl_433_tests/tree/d683b6ce5a1b57542c9c8e860ad027b3a1496725/tests/acurite/Acurite_592TXR) |
| LaCrosse TX141W | −6.3 dB | 3.7 dB | 10.0 dB | 16 | [lacrosse/tx145wsdth](https://github.com/merbanan/rtl_433_tests/tree/d683b6ce5a1b57542c9c8e860ad027b3a1496725/tests/lacrosse/tx145wsdth), [lacrosse/tx141w](https://github.com/merbanan/rtl_433_tests/tree/d683b6ce5a1b57542c9c8e860ad027b3a1496725/tests/lacrosse/tx141w) |
<!-- end -->

`weak.py` joins each sensor's recordings, adds noise and counts the messages each tool reads
correctly. Each level is run five times with fresh noise. The signal is the carrier's power
while it is on, and the noise is everything in the 250 kHz received.

- The noise is simulated. Real interference comes in bursts and is less kind.
- GM, WH25 and Acurite rest on few recordings. GM has only one and is left out of the chart.
- rtl_433's reading of the clean recording is taken as the right answer.
- The decoder was developed on recordings from this collection.
- Near its limit halfbit can misread. At −5 dB wrong readings came to about 2% of the messages
  sent for the Schrader and 1% for the EG53MA4. Their checksums are only 8 bits.

## Off-centre signals

[44 recordings](https://github.com/merbanan/rtl_433_tests/tree/d683b6ce5a1b57542c9c8e860ad027b3a1496725/tests/fineoffset/fineoffset_wh2303/01) of a WH2303 weather station, made with the
dongle tuned 70 kHz to either side. One of the station's two tones then falls about 130 kHz from
the centre, just beyond the 125 kHz the dongle covers, and shows up folded onto the other edge.
halfbit reads 44 of 44. rtl_433 reads none.

## Unknown signals

Is the carrier, kind of modulation and timing right, to within 20%? rtl_433's own decoders give
the answers, so this compares the two analysers, not the two programs.

<!-- modulation -->
| Recordings | Devices | halfbit | rtl_433 `-A` |
|---|---|---|---|
| 984, used in development | 310 | 828 (84%) | 368 (37%) |
| 2347, never used | 148 | 2157 (92%) | 1044 (44%) |
<!-- end -->

## False reads

halfbit was run on all 3,509 recordings made at 250,000 samples per second, most of them of other
devices. It gave 781 reads.

- 714 are in recordings where rtl_433 reads the same type of sensor.
- 44 are the off-centre recordings above.
- 11 more are confirmed by rtl_433 once the signal is centred and filtered for it.
- 11 are not confirmed, but look real: the values make sense, and the packet repeats, comes from a
  sensor seen elsewhere in the collection, or is a Toyota frame, which carries its pressure twice.
- 1 is doubtful, in `lacrosse/tx019t-bv0`.

Ten minutes of plain noise gave none.

## Run it

    git clone https://github.com/merbanan/rtl_433_tests bench/rtl_433_tests
    git -C bench/rtl_433_tests checkout d683b6ce5a
    pip install numpy matplotlib
    cargo build --release
    bench/weak.py            # about 15 minutes
    bench/offcentre.py
    bench/modulation.py      # needs RTL_433_SOURCE, a checkout of rtl_433
    bench/false_reads.py     # about 20 minutes
    bench/plot.py && bench/readme.py

rtl_433 must be installed. If it is not on your path, set `RTL_433` to it. These results used
commit `11c43c8`.

## Credits

Recordings: contributors to [rtl_433_tests](https://github.com/merbanan/rtl_433_tests).
Packet formats: [rtl_433](https://github.com/merbanan/rtl_433).
