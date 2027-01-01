use crate::{
    classify::{classify, Guess, Modulation},
    cluster::{clusters, main_clusters, Cluster},
    iq::C32,
    live::Live,
    pulses::{self, Burst, Keying, Widths},
    tones::{self, Tones},
};

/// All widths are in samples.
#[derive(Clone, Debug)]
pub struct Report {
    pub start: usize,
    pub end: usize,
    pub keying: Keying,
    pub modulation: Modulation,
    pub short: f32,
    pub long: f32,
    /// Longest gap inside a packet.
    pub reset: f32,
    /// Share of the widths that fit the model.
    pub fit: f32,
    pub pulses: Vec<Cluster>,
    pub gaps: Vec<Cluster>,
    /// Leading pulse, in multiples of `short`, when it is longer than any other.
    pub sync_units: Option<u32>,
    /// Bits of the first packet.
    pub bits: Vec<u8>,
    /// For FSK, the midpoint of the two tones.
    pub carrier_hz: f32,
    /// Half the tone spacing. Zero for OOK.
    pub deviation_hz: f32,
}

/// Analyse every packet group in a recording.
pub fn analyze(x: &[C32], fs: f32) -> Vec<Report> {
    let mut live = Live::new(fs);
    let mut found = Vec::new();
    // In one pass, scattered noise spikes can join a long recording into a single burst, so
    // take it a stretch at a time. A short one may be mostly signal, and is best seen whole.
    if x.len() as f32 > fs * 10.0 {
        for c in x.chunks((fs * 0.2) as usize + 1) {
            found.extend(live.push(c));
        }
    } else {
        live.hold(x);
    }
    found.extend(live.finish());
    found
        .into_iter()
        .map(|(time, mut r)| {
            let length = r.end - r.start;
            r.start = (time * fs as f64).round() as usize;
            r.end = r.start + length;
            r
        })
        .collect()
}

/// Smoothing windows to try, in samples.
const WINDOWS: [usize; 7] = [1, 3, 5, 9, 17, 33, 65];

pub fn analyze_burst(x: &[C32], b: &Burst, fs: f32) -> Option<Report> {
    let pad = (fs * 100e-6) as usize;
    let lo = b.start.saturating_sub(pad);
    let seg = &x[lo..(b.end + pad).min(x.len())];
    let (on, share) = pulses::longest_on(seg, b, fs);

    // Two tones inside the longest unbroken carrier means FSK. An OOK burst is many
    // short carriers, so none of them holds much of the total.
    let mut fsk: Option<(f32, Guess, Widths, Tones)> = None;
    if on.len() as f32 > fs * 600e-6 && share > 0.15 {
        // Look for two tones in a short piece before spending time on all of it.
        let piece = &on[..on.len().min((fs * 20e-3) as usize)];
        let two_tones = |w: usize, x: &[C32]| {
            let f = tones::frequency(x, fs, w);
            let t = tones::tones(&f[(2 * w).min(f.len() / 4)..]);
            t.separation >= 3.0 && t.high_hz - t.low_hz >= 1200.0
        };
        for w in WINDOWS.into_iter().take_while(|w| w * 30 <= on.len()) {
            if piece.len() < on.len() && !two_tones(w, piece) {
                continue;
            }
            let f = tones::frequency(on, fs, w);
            let f = &f[(2 * w).min(f.len() / 4)..];
            let t = tones::tones(f);
            if t.separation < 3.4 || t.high_hz - t.low_hz < 1500.0 {
                continue;
            }
            let v = tones::fsk_widths(f, &t);
            if v.pulses.len() < 8 {
                continue;
            }
            let g = pick_polarity(&v);
            let s = rank(&g, v.pulses.len());
            if s > 1.0 && fsk.as_ref().is_none_or(|b| s > b.0) {
                fsk = Some((s, g, v, t));
            }
        }
    }

    let mut tried: Vec<(f32, Guess, Widths)> = Vec::new();
    if fsk.is_none() || share < 0.6 {
        for w in WINDOWS {
            let v = pulses::ook_widths(seg, b, w);
            if !v.pulses.is_empty() {
                let g = classify(&v.pulses, &v.gaps, Keying::Ook);
                tried.push((rank(&g, v.pulses.len()), g, v));
            }
        }
    }
    let ook = pick(tried);

    let ook_is_clear = ook.as_ref().is_some_and(|o| o.0 > 1.8 && o.2.pulses.len() >= 10);
    if let Some((_, g, v, t)) = fsk.filter(|_| !ook_is_clear) {
        let mut r = report(Keying::Fsk, g, &v, b.start, b.end);
        r.carrier_hz = (t.low_hz + t.high_hz) / 2.0;
        r.deviation_hz = (t.high_hz - t.low_hz) / 2.0;
        return Some(r);
    }
    let (_, mut g, v) = ook?;
    // Receiver noise that rises and falls with the gain control can pass for a burst,
    // but its "pulses" are only a sample or two wide.
    if g.short < 2.6 {
        g.modulation = Modulation::Unknown;
        g.bits.clear();
    }
    // Take the ends from the pulses: the burst itself may include such noise.
    let start = lo + v.first as usize;
    let length = v.pulses.iter().chain(&v.gaps).sum::<f32>();
    let mut r = report(Keying::Ook, g, &v, start, start + length as usize);
    let on = if on.is_empty() { seg } else { on };
    r.carrier_hz = carrier(&on[..on.len().min(1 << 16)], fs);
    Some(r)
}

/// FSK has no natural "off", so pulse-width codes may appear on either tone.
fn pick_polarity(v: &Widths) -> Guess {
    let a = classify(&v.pulses, &v.gaps, Keying::Fsk);
    if matches!(a.modulation, Modulation::Pwm | Modulation::Manchester) || v.gaps.len() < 8 {
        return a;
    }
    let b = classify(&v.gaps, &v.pulses[1..], Keying::Fsk);
    if b.modulation == Modulation::Pwm { b } else { a }
}

/// The best rank decides the modulation. Among windows that agree on Manchester and
/// rank about as well, the closest fit then gives the best chip length.
fn pick(mut tried: Vec<(f32, Guess, Widths)>) -> Option<(f32, Guess, Widths)> {
    let mut best = 0;
    for i in 1..tried.len() {
        if tried[i].0 > tried[best].0 {
            best = i;
        }
    }
    let top = tried.get(best)?.0;
    // Heavy smoothing stretches pulses, which can make Manchester look like PWM. The reverse
    // does not happen: PWM keeps a constant period, and the Manchester test rules that out.
    if tried[best].1.modulation == Modulation::Pwm {
        if let Some(i) = (0..tried.len()).find(|&i| tried[i].1.modulation == Modulation::Manchester && tried[i].0 > top - 0.05) {
            best = i;
        }
    }
    let top = tried[best].0;
    if tried[best].1.modulation == Modulation::Manchester {
        for i in 0..tried.len() {
            let t = &tried[i];
            if t.1.modulation == Modulation::Manchester && t.0 > top - 0.03 && t.1.error < tried[best].1.error {
                best = i;
            }
        }
    }
    Some(tried.swap_remove(best))
}

/// Prefer models that explain the widths, then windows that keep more edges.
/// Anything only a couple of samples wide is more likely ripple than data.
fn rank(g: &Guess, edges: usize) -> f32 {
    if g.modulation == Modulation::Unknown {
        return 0.0;
    }
    let tiny = if g.short < 2.6 { 0.8 } else { 0.0 };
    1.0 + g.fit + 0.02 * (edges as f32).ln() - tiny
}

fn report(keying: Keying, g: Guess, v: &Widths, start: usize, end: usize) -> Report {
    let longest = v.pulses.iter().skip(1).copied().fold(0.0, f32::max);
    let gaps = clusters(&v.gaps);
    let sync = (g.short > 0.0 && v.pulses.len() > 1 && v.pulses[0] > longest * 1.4).then(|| (v.pulses[0] / g.short).round() as u32);
    Report {
        start,
        end,
        keying,
        modulation: g.modulation,
        short: g.short,
        long: g.long,
        reset: main_clusters(&gaps).last().map_or(0.0, |c| c.mean),
        fit: g.fit,
        pulses: clusters(&v.pulses),
        gaps,
        sync_units: sync,
        bits: g.bits,
        carrier_hz: 0.0,
        deviation_hz: 0.0,
    }
}

/// Strongest spectral line, refined by parabolic interpolation.
pub fn carrier(x: &[C32], fs: f32) -> f32 {
    let n = x.len().max(64).next_power_of_two() * 2;
    let mut a: Vec<(f64, f64)> = vec![(0.0, 0.0); n];
    for (i, c) in x.iter().enumerate() {
        let w = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / x.len() as f64).cos();
        a[i] = (c.re as f64 * w, c.im as f64 * w);
    }
    fft(&mut a);
    let p: Vec<f64> = a.iter().map(|c| c.0 * c.0 + c.1 * c.1).collect();
    let k = (0..n).max_by(|&i, &j| p[i].total_cmp(&p[j])).unwrap();
    let l = |i: usize| (p[i % n] + 1e-30).ln();
    let (y0, y1, y2) = (l(k + n - 1), l(k), l(k + 1));
    let d = 0.5 * (y0 - y2) / (y0 - 2.0 * y1 + y2);
    let f = k as f64 + if d.is_finite() { d } else { 0.0 };
    let f = if f > n as f64 / 2.0 { f - n as f64 } else { f };
    (f / n as f64 * fs as f64) as f32
}

fn fft(a: &mut [(f64, f64)]) {
    let n = a.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            a.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let tw: Vec<(f64, f64)> = (0..len / 2)
            .map(|k| (-std::f64::consts::TAU * k as f64 / len as f64).sin_cos())
            .collect();
        for s in a.chunks_mut(len) {
            let (u, v) = s.split_at_mut(len / 2);
            for k in 0..len / 2 {
                let (sn, cs) = tw[k];
                let t = (v[k].0 * cs - v[k].1 * sn, v[k].0 * sn + v[k].1 * cs);
                v[k] = (u[k].0 - t.0, u[k].1 - t.1);
                u[k] = (u[k].0 + t.0, u[k].1 + t.1);
            }
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f32 = 250_000.0;

    /// Manchester zeros and ones after a four-chip sync pulse, 5 ms into the recording.
    fn recording(freq: f32) -> Vec<C32> {
        let mut chips = vec![1u8; 4];
        for i in 0..64u32 {
            let b = (0x9A3C_51E6_u32 >> (i % 32) & 1) as u8;
            chips.extend([b, 1 - b]);
        }
        let mut seed = 1u32;
        let mut noise = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1 << 24) as f32 - 0.5
        };
        (0..12_000)
            .map(|n| {
                let c = (n as f32 / FS - 5e-3) / 122e-6;
                let on = if c >= 0.0 { chips.get(c as usize).copied().unwrap_or(0) as f32 } else { 0.0 };
                let a = std::f32::consts::TAU * (freq / FS * n as f32).fract();
                C32 { re: 0.4 * on * a.cos() + 0.05 * noise(), im: 0.4 * on * a.sin() + 0.05 * noise() }
            })
            .collect()
    }

    #[test]
    fn measures_a_manchester_burst() {
        let r = analyze(&recording(-31_400.0), FS);
        assert_eq!(r.len(), 1);
        let us = 1e6 / FS;
        assert_eq!(r[0].modulation, Modulation::Manchester);
        assert_eq!(r[0].sync_units, Some(4));
        assert!((r[0].short * us - 122.0).abs() < 1.0, "{}", r[0].short * us);
        assert!((r[0].start as f32 * us - 5000.0).abs() < 20.0, "{}", r[0].start);
        assert!((r[0].carrier_hz + 31_400.0).abs() < 100.0, "{}", r[0].carrier_hz);
    }

    #[test]
    fn measures_an_fsk_burst() {
        let mut seed = 3u32;
        let mut phase = 0f32;
        let x: Vec<C32> = (0..12_000)
            .map(|n| {
                let chip = (n as f32 - 2500.0) / (100e-6 * FS);
                let (on, bit) = match chip as usize {
                    c if chip >= 0.0 && c < 32 => (1.0, c % 2 == 0),
                    c if chip >= 0.0 && c < 160 => (1.0, (0x9A3C_51E6_D417_0F2B_u64 >> (c % 64)) & 1 == 1),
                    _ => (0.0, false),
                };
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = 0.05 * ((seed >> 8) as f32 / 16_777_216.0 - 0.5);
                phase = (phase + (12_000.0 + if bit { 30_000.0 } else { -30_000.0 }) / FS).fract();
                let (s, c) = (std::f32::consts::TAU * phase).sin_cos();
                C32 { re: 0.4 * on * c + noise, im: 0.4 * on * s - noise }
            })
            .collect();
        let r = analyze(&x, FS);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].keying, r[0].modulation), (Keying::Fsk, Modulation::Nrz));
        assert!((r[0].short / FS * 1e6 - 100.0).abs() < 1.0, "{}", r[0].short);
        assert!((r[0].carrier_hz - 12_000.0).abs() < 500.0, "{}", r[0].carrier_hz);
        assert!((r[0].deviation_hz - 30_000.0).abs() < 500.0, "{}", r[0].deviation_hz);
    }

    #[test]
    fn closest_fit_wins_among_equal_ranks() {
        let guess = |modulation, short, error| Guess { modulation, short, long: 0.0, fit: 1.0, error, bits: vec![] };
        let tried = vec![
            (2.11, guess(Modulation::Manchester, 70.5, 0.060), Widths::default()),
            (2.10, guess(Modulation::Manchester, 73.5, 0.002), Widths::default()),
            (2.09, guess(Modulation::Pwm, 60.0, 0.0), Widths::default()),
            (1.50, guess(Modulation::Manchester, 40.0, 0.001), Widths::default()),
        ];
        assert_eq!(pick(tried).unwrap().1.short, 73.5);
        assert!(pick(vec![]).is_none());
    }

    #[test]
    fn manchester_wins_over_a_pwm_lookalike() {
        let guess = |modulation, short| Guess { modulation, short, long: 0.0, fit: 1.0, error: 0.01, bits: vec![] };
        let pwm = |rank| (rank, guess(Modulation::Pwm, 107.0), Widths::default());
        let tried = vec![(2.08, guess(Modulation::Manchester, 73.5), Widths::default()), pwm(2.10)];
        assert_eq!(pick(tried).unwrap().1.modulation, Modulation::Manchester);
        let tried = vec![(1.60, guess(Modulation::Manchester, 73.5), Widths::default()), pwm(2.10)];
        assert_eq!(pick(tried).unwrap().1.modulation, Modulation::Pwm);
    }

    #[test]
    fn spikes_do_not_join_a_long_recording() {
        // A packet every 4 s, and a strong 40 us noise spike every 5 ms.
        let packet = recording(20_000.0);
        let x: Vec<C32> = (0..13 * FS as usize)
            .map(|n| {
                if n % 1_000_000 < 5_500 {
                    return packet[n % 1_000_000];
                }
                let quiet = packet[n % 1000];
                let size = 0.7 + 0.3 * (n / 1250 * 7919 % 101) as f32 / 101.0;
                if n % 1250 < 10 { C32 { re: quiet.re + 0.3 * size, im: quiet.im } } else { quiet }
            })
            .collect();
        let found = analyze(&x, FS);
        let packets = found.iter().filter(|r| r.modulation == Modulation::Manchester && (r.short - 30.5).abs() < 1.0).count();
        assert_eq!(packets, 4);
    }

    #[test]
    fn empty_input_gives_no_reports() {
        assert!(analyze(&[], FS).is_empty());
    }
}
