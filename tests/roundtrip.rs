use halfbit::{
    decode,
    iq::C32,
    live::{Event, Receiver},
    protocol::{self, Protocol},
};

const FS: f32 = 250_000.0;

/// Small deterministic Gaussian source (xorshift + Box-Muller).
struct Rng(u64);
impl Rng {
    fn unit(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 40) as f32 + 1.0) / 16_777_217.0
    }
    fn pair(&mut self) -> (f32, f32) {
        let (r, a) = ((-2.0 * self.unit().ln()).sqrt(), std::f32::consts::TAU * self.unit());
        (r * a.cos(), r * a.sin())
    }
}

/// Made-up data that passes each protocol's own check.
fn payload(p: &Protocol) -> Vec<u8> {
    let sum = |b: &[u8]| b.iter().fold(0u8, |a, &x| a.wrapping_add(x));
    match p.name {
        "schrader" => {
            let body = [0x05, 0xA1, 0x23, 0x45, 0x67, 0x50, 0x4B]; // leading zero nibble
            let v = body.iter().chain([&protocol::crc8(&body, 0x07, 0)]).fold(0u64, |a, &b| a << 8 | b as u64);
            (v << 4).to_be_bytes().to_vec()
        }
        "eg53ma4" | "gm" => {
            let mut b = vec![0x4C, 0x91, 0x02, 0x70, 0x2B, 0xCD, 0xEF, 0x5A, 0x44];
            b.push(sum(&b));
            b
        }
        "tx141w" => {
            let mut b = vec![0x0A, 0xBC, 0xDE, 0x01, 0x2D, 0x90, 0x33];
            b.push(protocol::crc8(&b, 0x31, 0));
            b
        }
        "wh25" => {
            let b = [0xE5, 0x02, 0x78, 0x39, 0x27, 0x1B];
            let xor = b.iter().fold(0u8, |a, x| a ^ x).rotate_left(4);
            [&b[..], &[sum(&b), xor]].concat()
        }
        "wh31e" => {
            let mut b = vec![0x30, 0xC3, 0x82, 0x0A, 0x5E];
            b.push(protocol::crc8(&b, 0x31, 0));
            b.push(sum(&b));
            b
        }
        "acurite" => {
            let mut b = vec![0x2F, 0x15, 0x44, 0xCA, 0x09, 0xF3];
            b.push(sum(&b));
            b
        }
        // Half-bits, as the decoder returns them.
        "toyota" => vec![0x33, 0x55, 0x34, 0xB4, 0xD2, 0xCD, 0x32, 0xAC, 0xCB, 0x52, 0xD2, 0xAD, 0x2A, 0xAA, 0xB4, 0xD2, 0xD5, 0x2A],
        _ => {
            let mut b = vec![0x24, 0xA2, 0xD6, 0x62, 0x31, 0x45, 0x0F, 0x02, 0x00, 0xFA, 0x00, 0x6B, 0x03, 0x83, 0x85];
            b.push(protocol::crc8(&b, 0x31, 0));
            b.push(sum(&b));
            b
        }
    }
}

/// One frame starting at 40 ms in noise. `stretch` scales the sender's clock.
fn recording(p: &Protocol, snr_db: f32, freq: f32, stretch: f32) -> (Vec<C32>, Vec<u8>) {
    let data = payload(p);
    let mut chips = p.header.to_vec();
    for i in 0..p.bits {
        chips.extend(if data[i / 8] >> (7 - i % 8) & 1 == 1 { p.one } else { p.zero });
    }
    let sigma = (10f32.powf(-snr_db / 10.0) / 2.0).sqrt();
    let chip = p.chip_us * 1e-6 * FS * stretch;
    let mut rng = Rng(0x9E3779B97F4A7C15);
    let mut phase = 0f32;
    let x = (0..35_000)
        .map(|n| {
            let c = (n as f32 - 10_000.0) / chip;
            let level = if c >= 0.0 { chips.get(c as usize).copied() } else { None };
            let (on, f) = match (level, p.deviation_hz) {
                (None, _) => (0.0, freq),
                (Some(v), None) => (v as f32, freq),
                (Some(v), Some(d)) => (1.0, freq + if v == 1 { d } else { -d }),
            };
            phase = (phase + f / FS).fract();
            let a = std::f32::consts::TAU * phase;
            let (i, q) = rng.pair();
            C32 { re: 0.3 * (on * a.cos() + sigma * i), im: 0.3 * (on * a.sin() + sigma * q) }
        })
        .collect();
    (x, data)
}

#[test]
fn every_protocol_survives_a_round_trip() {
    for p in protocol::ALL {
        for (snr, freq, stretch) in [(20.0, 11_000.0, 1.0), (4.0, -17_300.0, 1.006)] {
            let (x, data) = recording(p, snr, freq, stretch);
            let got = decode::matched(&x, FS, p, &Default::default());
            assert_eq!(got.len(), 1, "{} at {snr} dB", p.name);
            assert_eq!(got[0].data, data, "{} at {snr} dB", p.name);
            assert!((got[0].time_s - 0.04).abs() < 1.5e-4, "{} started at {}", p.name, got[0].time_s);
        }
    }
}

#[test]
fn protocols_ignore_each_other() {
    for sent in protocol::ALL {
        let (x, _) = recording(sent, 20.0, 5_000.0, 1.0);
        for p in protocol::ALL.iter().filter(|p| p.name != sent.name) {
            assert!(decode::matched(&x, FS, p, &Default::default()).is_empty(), "{} read as {}", sent.name, p.name);
        }
    }
}

#[test]
fn spikes_are_not_packets() {
    let mut rng = Rng(77);
    let mut x: Vec<C32> = (0..1_000_000).map(|_| rng.pair()).map(|(i, q)| C32 { re: 0.01 * i, im: 0.01 * q }).collect();
    for n in 0..4000 {
        let at = 250 * n + (rng.unit() * 200.0) as usize;
        let size = 0.9 * rng.unit();
        for s in &mut x[at..at + 4] {
            s.re += size;
        }
    }
    let got = decode::all(&x, FS, &protocol::ALL, &Default::default());
    assert!(got.is_empty(), "{} false packets", got.len());
}

#[test]
fn a_fading_packet_is_read() {
    for p in protocol::ALL {
        for rising in [false, true] {
            let (mut x, data) = recording(p, 30.0, 11_000.0, 1.0);
            let (from, len) = (10_000, x.len() - 20_000);
            for (i, s) in x.iter_mut().enumerate() {
                let along = (i.saturating_sub(from) as f32 / len as f32).min(1.0);
                let amp = 10f32.powf(-0.75 * if rising { 1.0 - along } else { along });
                *s = C32 { re: s.re * amp, im: s.im * amp };
            }
            let got = decode::matched(&x, FS, p, &Default::default());
            assert_eq!(got.len(), 1, "{} rising {rising}", p.name);
            assert_eq!(got[0].data, data, "{} rising {rising}", p.name);
        }
    }
}

#[test]
fn a_strong_signal_is_not_read_as_another_sensor() {
    // Random 294 us Manchester, like a car key, 40 dB above the noise.
    let mut rng = Rng(5);
    let mut bit = 0u32;
    let x: Vec<C32> = (0..1_000_000u32)
        .map(|n| {
            let chip = (n as f32 / 73.5) as u32;
            if n == 0 || chip != ((n - 1) as f32 / 73.5) as u32 {
                bit = if chip % 2 == 0 { (rng.unit() > 0.5) as u32 } else { 1 - bit };
            }
            let (s, c) = (std::f32::consts::TAU * (n as f32 * 0.4776).fract()).sin_cos();
            let (i, q) = rng.pair();
            C32 { re: 0.5 * bit as f32 * c + 0.004 * i, im: 0.5 * bit as f32 * s + 0.004 * q }
        })
        .collect();
    let got = decode::all(&x, FS, &protocol::ALL, &Default::default());
    assert!(got.is_empty(), "{} false packets", got.len());
}

#[test]
fn twins_are_told_apart() {
    // Same frame, but GM sends eight more zeros first.
    for sent in [&protocol::EG53MA4, &protocol::GM] {
        for snr in [30.0, 0.0] {
            let (x, data) = recording(sent, snr, 9_000.0, 1.0);
            let got = decode::all(&x, FS, &protocol::ALL, &Default::default());
            let got: Vec<_> = got.iter().map(|(p, q)| (p.name, &q.data)).collect();
            assert_eq!(got, [(sent.name, &data)], "{} at {snr} dB", sent.name);
        }
    }
}

#[test]
fn part_of_a_longer_transmission_is_not_a_packet() {
    // A poor but valid Schrader packet, alone and then with the carrier keyed around it.
    let p = &protocol::SCHRADER;
    let (x, data) = recording(p, -1.0, 9_000.0, 1.0);
    let got = decode::matched(&x, FS, p, &Default::default());
    assert_eq!(got.iter().map(|g| &g.data).collect::<Vec<_>>(), [&data]);
    let chip = p.chip_us * 1e-6 * FS;
    let end = 10_000 + (p.chips() as f32 * chip) as usize;
    let y: Vec<C32> = x
        .iter()
        .enumerate()
        .map(|(n, s)| {
            let on = (n < 10_000 || n > end) && (n as f32 / chip) as usize % 2 == 0;
            let (i, q) = (std::f32::consts::TAU * (n as f32 * 9_000.0 / FS).fract()).sin_cos();
            if on { C32 { re: s.re + 0.3 * q, im: s.im + 0.3 * i } } else { *s }
        })
        .collect();
    assert!(decode::matched(&y, FS, p, &Default::default()).is_empty());
}

#[test]
fn impossible_weather_is_not_a_packet() {
    // From a doorbell: both checks pass, but the air pressure would be 3584 hPa.
    assert!(!(protocol::WH25.check)(&[0xE6, 0xAF, 0xFD, 0x3E, 0x8B, 0xFE, 0x59, 0xFF]));
}

#[test]
fn overlapping_reads_keep_the_cleanest() {
    // The same protocol listed twice reads the same packet twice.
    let p = &protocol::EG53MA4;
    let (x, data) = recording(p, 15.0, 9_000.0, 1.0);
    let got = decode::all(&x, FS, &[p, p, &protocol::SCHRADER], &Default::default());
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].1.data, data);
}

#[test]
fn fast_energy_equals_reference() {
    let (x, _) = recording(&protocol::SCHRADER, 10.0, 5_000.0, 1.0);
    for window in [3, 7] {
        let (a, b) = (decode::energy_reference(&x, window), decode::energy_fast(&x, &[window]).remove(0));
        assert_eq!(a.len(), b.len());
        let peak = a.iter().flatten().copied().fold(0.0, f32::max);
        for (p, q) in a.iter().flatten().zip(b.iter().flatten()) {
            assert!((p - q).abs() < 1e-4 * peak);
        }
    }
}

#[test]
fn damaged_and_empty_input() {
    for p in protocol::ALL {
        let mut data = payload(p);
        assert!((p.check)(&data));
        data[4] ^= 0x10;
        assert!(!(p.check)(&data), "{}", p.name);
        let (x, _) = recording(p, 20.0, 0.0, 1.0);
        assert!(decode::matched(&x[..10_900], FS, p, &Default::default()).is_empty());
        assert!(decode::matched(&[], FS, p, &Default::default()).is_empty());
    }
}

#[test]
fn live_reads_what_a_recording_holds() {
    // Packets every 0.14 s land on every side of the steps that live decoding takes.
    let x: Vec<C32> = (0..20).flat_map(|n| recording(protocol::ALL[n % protocol::ALL.len()], 15.0, 5_000.0, 1.0).0).collect();
    let whole = decode::all(&x, FS, &protocol::ALL, &Default::default());
    assert_eq!(whole.len(), 20);
    for size in [7_000, 65_536, 400_000] {
        let mut live = Receiver::new(decode::RATE);
        let mut events: Vec<Event> = x.chunks(size).flat_map(|c| live.push(c)).collect();
        events.extend(live.finish());
        let got: Vec<_> = events.iter().filter_map(|e| if let Event::Packet(p, q) = e { Some((p.name, q)) } else { None }).collect();
        assert_eq!(got.len(), whole.len(), "chunks of {size}");
        for ((name, g), (p, w)) in got.iter().zip(&whole) {
            assert_eq!((*name, &g.data), (p.name, &w.data));
            assert!((g.time_s - w.time_s).abs() < 1e-4);
        }
    }
}
