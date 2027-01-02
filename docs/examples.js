// Recordings stay in rtl_433_tests and are loaded from there, at the commit used by bench/.
const COMMIT = "d683b6ce5a1b57542c9c8e860ad027b3a1496725";
const FILES = `https://raw.githubusercontent.com/merbanan/rtl_433_tests/${COMMIT}/tests/`;
const SOURCE = `https://github.com/merbanan/rtl_433_tests/blob/${COMMIT}/tests/`;
const EXAMPLES = [
  { id: "simulated", name: "Simulated car, four tyres", about: "Made by this page, with invented sensor IDs. The third tyre is low, and the fourth sends a signal about as strong as the noise." },
  { id: "offcentre", name: "Weather station, off-centre", about: "Fine Offset WH2303. One of its two tones falls outside the recording and folds onto the other edge. rtl_433 does not read this recording.", file: "fineoffset/fineoffset_wh2303/01/433850MHz/gfile001.cu8" },
  { id: "toyota", name: "Toyota tyre", about: "Toyota PMV-C210. It switches between two tones 47 kHz apart.", file: "Toyota_TPMS/02/0d5aee3_g007_433.92M_250k.cu8" },
  { id: "acurite", name: "Two Acurite sensors", about: "Acurite Tower. Two sensors, each sending three times.", file: "acurite/Acurite_592TXR/acurite-592txr-two-sensors.cu8" },
  { id: "wh31e", name: "Ambient Weather", about: "WH31E, a temperature and humidity sensor.", file: "ambient_weather/04/g001_915M_250k.cu8" },
  { id: "gm", name: "GM tyre", about: "GM sensor in learning mode, so it reports no pressure.", file: "gm_tpms/pres_0_temp_27_id_2017968551_433.92M_250k.cu8" },
  { id: "remote", name: "Unknown sensor", about: "A Nexus thermometer. Halfbit has no decoder for it, so it shows the modulation instead, and settings for reading it with rtl_433.", file: "nexus/03/g027_433.92M_250k.cu8" },
];

// Four Schrader EG53MA4 tyre sensors, each sending three times, as an RTL-SDR would record them.
function simulatedCar() {
  const rate = 250000, chip = 118.8e-6 * rate, samples = 1.2 * rate, noise = 4;
  let seed = 433;
  const unit = () => ((seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) + 1) / 4294967297;
  const signal = new Float64Array(2 * samples);
  for (let n = 0; n < signal.length; n += 2) {
    const r = noise * Math.sqrt(-2 * Math.log(unit())), a = 2 * Math.PI * unit();
    signal[n] = r * Math.cos(a); signal[n + 1] = r * Math.sin(a);
  }
  const tyres = [
    { id: [0x11, 0xaa, 0x01], kpa: 230, celsius: 31, hz: 21000, amplitude: 70, at: [0.05, 0.42, 0.81] },
    { id: [0x22, 0xbb, 0x02], kpa: 227.5, celsius: 32, hz: 26500, amplitude: 38, at: [0.13, 0.55, 0.93] },
    { id: [0x33, 0xcc, 0x03], kpa: 180, celsius: 36, hz: 17500, amplitude: 20, at: [0.22, 0.63, 1.02] },
    { id: [0x44, 0xdd, 0x04], kpa: 232.5, celsius: 30, hz: 24000, amplitude: 5.2, at: [0.31, 0.72, 1.11] },
  ];
  for (const t of tyres) {
    const data = [0x4c, 0x90, 0x00, 0x70, ...t.id, Math.round(t.kpa / 2.5), Math.round(t.celsius * 1.8 + 32)];
    data.push(data.reduce((a, b) => a + b) & 255);
    const bits = Array(40).fill(0).concat(data.flatMap((b) => [7, 6, 5, 4, 3, 2, 1, 0].map((i) => (b >> i) & 1)));
    const chips = bits.flatMap((b) => (b ? [1, 0] : [0, 1]));
    for (const start of t.at) {
      const first = Math.round(start * rate), phase = 2 * Math.PI * unit();
      for (let n = 0; n < chips.length * chip && first + n < samples; n++) {
        if (!chips[Math.floor(n / chip)]) continue;
        const a = phase + (2 * Math.PI * t.hz * n) / rate;
        signal[2 * (first + n)] += t.amplitude * Math.cos(a); signal[2 * (first + n) + 1] += t.amplitude * Math.sin(a);
      }
    }
  }
  return Uint8Array.from(signal, (v) => Math.max(0, Math.min(255, Math.round(v + 127.5))));
}
