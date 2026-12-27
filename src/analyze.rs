use crate::{
    classify::{classify, Guess, Modulation},
    cluster::{clusters, main_clusters, Cluster},
    iq::C32,
    pulses::{self, Burst, Widths},
};

/// All widths are in samples.
#[derive(Clone, Debug)]
pub struct Report {
    pub start: usize,
    pub end: usize,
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
    pub carrier_hz: f32,
}

/// Analyse every packet group in a recording.
pub fn analyze(x: &[C32], fs: f32) -> Vec<Report> {
    let mut out = Vec::new();
    // Long gaps stay inside a group: PPM gaps reach several ms.
    for b in pulses::find_bursts(x, fs, 12_000.0) {
        // Clusters of noise peaks reach about 7 dB, and look like data if you let them.
        if b.snr_db() < 7.5 {
            continue;
        }
        out.extend(analyze_burst(x, &b, fs));
    }
    out
}

/// Smoothing windows to try, in samples.
const WINDOWS: [usize; 7] = [1, 3, 5, 9, 17, 33, 65];

pub fn analyze_burst(x: &[C32], b: &Burst, fs: f32) -> Option<Report> {
    let pad = (fs * 100e-6) as usize;
    let lo = b.start.saturating_sub(pad);
    let seg = &x[lo..(b.end + pad).min(x.len())];

    let mut best: Option<(f32, Guess, Widths)> = None;
    for w in WINDOWS {
        let v = pulses::ook_widths(seg, b, w);
        if v.pulses.is_empty() {
            continue;
        }
        let g = classify(&v.pulses, &v.gaps);
        let s = rank(&g, v.pulses.len());
        if best.as_ref().is_none_or(|b| s > b.0) {
            best = Some((s, g, v));
        }
    }
    let (_, mut g, v) = best?;
    // Receiver noise that rises and falls with the gain control can pass for a burst,
    // but its "pulses" are only a sample or two wide.
    if g.short < 2.6 {
        g.modulation = Modulation::Unknown;
        g.bits.clear();
    }
    // Take the ends from the pulses: the burst itself may include such noise.
    let start = lo + v.first as usize;
    let length = v.pulses.iter().chain(&v.gaps).sum::<f32>();
    let mut r = report(g, &v, start, start + length as usize);
    r.carrier_hz = carrier(pulses::longest_on(seg, b, fs), fs);
    Some(r)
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

fn report(g: Guess, v: &Widths, start: usize, end: usize) -> Report {
    let longest = v.pulses.iter().skip(1).copied().fold(0.0, f32::max);
    let gaps = clusters(&v.gaps);
    let sync = (g.short > 0.0 && v.pulses.len() > 1 && v.pulses[0] > longest * 1.4).then(|| (v.pulses[0] / g.short).round() as u32);
    Report {
        start,
        end,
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
    fn empty_input_gives_no_reports() {
        assert!(analyze(&[], FS).is_empty());
    }
}
