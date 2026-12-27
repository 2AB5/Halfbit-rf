use crate::iq::C32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Keying {
    Ook,
    Fsk,
}

#[derive(Clone, Debug)]
pub struct Burst {
    pub start: usize,
    pub end: usize,
    /// Mean power while the carrier is on, with noise removed.
    pub on_power: f32,
    pub noise_power: f32,
}

impl Burst {
    pub fn snr_db(&self) -> f32 {
        10.0 * (self.on_power / self.noise_power).log10()
    }
}

/// Alternating widths in samples. `gaps[i]` follows `pulses[i]`; the last pulse has no gap.
#[derive(Clone, Debug, Default)]
pub struct Widths {
    /// Offset of the first edge from the start of the sliced signal.
    pub first: f32,
    pub pulses: Vec<f32>,
    pub gaps: Vec<f32>,
}

pub(crate) fn smooth(p: &[f32], n: usize) -> Vec<f32> {
    if n <= 1 {
        return p.to_vec();
    }
    let mut out = vec![0f32; p.len()];
    let mut sum = 0f64;
    for i in 0..p.len() + n / 2 {
        if i < p.len() {
            sum += p[i] as f64;
        }
        if i >= n {
            sum -= p[i - n] as f64;
        }
        if i >= n / 2 {
            out[i - n / 2] = (sum / n as f64) as f32;
        }
    }
    out
}

/// Noise power from the quietest 0.13 ms blocks. The gaps inside a burst count too,
/// so this works even when a recording holds nothing but signal.
pub fn noise_power(x: &[C32], fs: f32) -> f32 {
    let n = ((fs * 128e-6) as usize).max(16);
    let mut m: Vec<f32> =
        x.chunks_exact(n).map(|b| b.iter().map(|c| c.power()).sum::<f32>() / n as f32).collect();
    // Below this there is only 8-bit rounding noise.
    const FLOOR: f32 = 1e-5;
    if m.is_empty() {
        return FLOOR;
    }
    m.sort_by(f32::total_cmp);
    (m[m.len() / 33] * 1.3).max(FLOOR)
}

/// Split the recording wherever the carrier is off for longer than `reset_us`.
pub fn find_bursts(x: &[C32], fs: f32, reset_us: f32) -> Vec<Burst> {
    let noise = noise_power(x, fs);
    let power: Vec<f32> = x.iter().map(|c| c.power()).collect();
    let env = smooth(&power, ((fs * 20e-6) as usize).max(3) | 1);
    let reset = (reset_us * 1e-6 * fs) as usize;

    let mut out: Vec<Burst> = Vec::new();
    for (i, &e) in env.iter().enumerate() {
        if e > noise * 3.5 {
            match out.last_mut() {
                Some(b) if i - b.end <= reset => b.end = i + 1,
                _ => out.push(Burst { start: i, end: i + 1, on_power: 0.0, noise_power: noise }),
            }
        }
    }
    let mut split = Vec::new();
    for b in out {
        let level = on_level(&env[b.start..b.end]);
        // A second pass at this burst's own level drops weak clutter on either side.
        let thr = (level * 0.2).max(noise * 2.5);
        let mut cur: Option<(usize, usize)> = None;
        for i in b.start..b.end {
            if env[i] > thr {
                cur = match cur {
                    Some((s, e)) if i - e > reset => {
                        split.push((s, e));
                        Some((i, i + 1))
                    }
                    Some((s, _)) => Some((s, i + 1)),
                    None => Some((i, i + 1)),
                };
            }
        }
        split.extend(cur);
    }
    split
        .into_iter()
        .map(|(start, end)| Burst {
            start,
            end,
            on_power: (on_level(&env[start..end]) - noise).max(1e-12),
            noise_power: noise,
        })
        .collect()
}

fn on_level(env: &[f32]) -> f32 {
    let mut s = env.to_vec();
    s.sort_by(f32::total_cmp);
    let peak = s[(s.len() * 98 / 100).min(s.len() - 1)];
    let on = &s[s.partition_point(|&v| v <= peak * 0.5)..];
    if on.is_empty() { peak } else { on.iter().sum::<f32>() / on.len() as f32 }
}

/// An edge must clear `mid` by `margin` to count, but is timed where it crossed `mid`.
pub(crate) fn edges(v: &[f32], mid: f32, margin: f32) -> Widths {
    let mut w = Widths::default();
    let mut high = false;
    let mut cross = 0f32;
    let mut last: Option<f32> = None;
    for i in 1..v.len() {
        let (p, q) = (v[i - 1], v[i]);
        if (p > mid) != (q > mid) {
            cross = i as f32 - 1.0 + (mid - p) / (q - p);
        }
        if (!high && q > mid + margin) || (high && q < mid - margin) {
            high = !high;
            match last {
                None => w.first = cross,
                Some(l) if high => w.gaps.push(cross - l),
                Some(l) => w.pulses.push(cross - l),
            }
            last = Some(cross);
        }
    }
    w.gaps.truncate(w.pulses.len().saturating_sub(1));
    w
}

/// Pulse and gap widths, slicing at half the carrier amplitude. Smoothing over `window`
/// samples stretches pulses, and shortens gaps, by about half of it.
pub fn ook_widths(x: &[C32], b: &Burst, window: usize) -> Widths {
    let p: Vec<f32> = x.iter().map(|c| c.power()).collect();
    let env: Vec<f32> = smooth(&p, window).iter().map(|v| v.max(0.0).sqrt()).collect();
    let (on, off) = ((b.on_power + b.noise_power).sqrt(), b.noise_power.sqrt());
    let mid = (on + off) / 2.0;
    edges(&env, mid, (on - off) * 0.12)
}

/// Longest stretch with the carrier on, ignoring very short dropouts, and its share
/// of the burst's total carrier time.
pub fn longest_on<'a>(x: &'a [C32], b: &Burst, fs: f32) -> (&'a [C32], f32) {
    let p: Vec<f32> = x.iter().map(|c| c.power()).collect();
    let env = smooth(&p, ((fs * 12e-6) as usize).max(3) | 1);
    let thr = (b.on_power * 0.25).max(b.noise_power * 2.0);
    let hold = (fs * 20e-6) as usize;
    let (mut best, mut cur, mut total) = ((0, 0), (0, 0), 0usize);
    for (i, &e) in env.iter().enumerate() {
        if e > thr {
            total += 1;
            if i > cur.1 + hold {
                cur.0 = i;
            }
            cur.1 = i + 1;
            if cur.1 - cur.0 > best.1 - best.0 {
                best = cur;
            }
        }
    }
    (&x[best.0..best.1], (best.1 - best.0) as f32 / total.max(1) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f32 = 250_000.0;

    /// Carrier keyed by (level, microseconds) runs, over weak alternating "noise".
    fn keyed(runs: &[(f32, f32)]) -> Vec<C32> {
        let mut x = Vec::new();
        for &(level, us) in runs {
            for _ in 0..(us * 1e-6 * FS).round() as usize {
                let a = 0.3 * x.len() as f32;
                let noise = if x.len() % 2 == 0 { 0.01 } else { -0.01 };
                x.push(C32 { re: level * a.cos() + noise, im: level * a.sin() + noise });
            }
        }
        x
    }

    #[test]
    fn noise_power_ignores_the_carrier() {
        let x = keyed(&[(0.0, 3000.0), (0.5, 9000.0)]);
        let noise = noise_power(&x, FS);
        assert!((1.5e-4..3.5e-4).contains(&noise), "{noise}");
    }

    #[test]
    fn noise_power_has_a_floor() {
        assert!(noise_power(&[], FS) > 0.0);
        assert!(noise_power(&[C32::default(); 4096], FS) > 0.0);
    }

    #[test]
    fn widths_match_the_keying() {
        let x = keyed(&[(0.0, 5000.0), (0.5, 500.0), (0.0, 250.0), (0.5, 250.0), (0.0, 500.0), (0.5, 250.0), (0.0, 5000.0)]);
        let bursts = find_bursts(&x, FS, 2000.0);
        assert_eq!(bursts.len(), 1);
        let w = ook_widths(&x, &bursts[0], 1);
        let us = |v: &[f32]| v.iter().map(|w| w / FS * 1e6).collect::<Vec<_>>();
        for (got, want) in us(&w.pulses).iter().zip([500.0, 250.0, 250.0]) {
            assert!((got - want).abs() < 4.1, "pulse {got}, expected {want}");
        }
        for (got, want) in us(&w.gaps).iter().zip([250.0, 500.0]) {
            assert!((got - want).abs() < 4.1, "gap {got}, expected {want}");
        }
        assert_eq!((w.pulses.len(), w.gaps.len()), (3, 2));

        let stretch = ook_widths(&x, &bursts[0], 9).pulses[0] - w.pulses[0];
        assert!((stretch - 4.5).abs() < 1.0, "stretched by {stretch} samples");
    }

    #[test]
    fn a_long_gap_splits_bursts() {
        let x = keyed(&[(0.0, 3000.0), (0.5, 400.0), (0.0, 3000.0), (0.5, 400.0), (0.0, 3000.0)]);
        assert_eq!(find_bursts(&x, FS, 2000.0).len(), 2);
        assert_eq!(find_bursts(&x, FS, 4000.0).len(), 1);
    }

    #[test]
    fn silence_and_empty_input_have_no_bursts() {
        assert!(find_bursts(&keyed(&[(0.0, 10_000.0)]), FS, 2000.0).is_empty());
        assert!(find_bursts(&[], FS, 2000.0).is_empty());
    }
}
