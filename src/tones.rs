use crate::{
    iq::C32,
    pulses::{edges, smooth, Widths},
};

#[derive(Clone, Debug)]
pub struct Tones {
    pub low_hz: f32,
    pub high_hz: f32,
    /// Tone spacing over the spread around each tone. One tone plus noise gives about 2.7.
    pub separation: f32,
}

/// Instantaneous frequency in Hz, averaged over `window` samples. `x` should hold only carrier.
pub fn frequency(x: &[C32], fs: f32, window: usize) -> Vec<f32> {
    // Limit the bandwidth to about 600 kHz before the phase difference, to keep out noise.
    let pre = ((fs / 600e3).round() as usize).max(1);
    let (re, im): (Vec<f32>, Vec<f32>) = x.iter().map(|c| (c.re, c.im)).unzip();
    let (re, im) = (smooth(&re, pre), smooth(&im, pre));
    let (mut a, mut b) = (vec![0f32; x.len()], vec![0f32; x.len()]);
    for i in pre..x.len() {
        a[i] = re[i] * re[i - pre] + im[i] * im[i - pre];
        b[i] = im[i] * re[i - pre] - re[i] * im[i - pre];
    }
    let (a, b) = (smooth(&a, window), smooth(&b, window));
    let k = fs / (std::f32::consts::TAU * pre as f32);
    a.iter().zip(&b).map(|(&a, &b)| b.atan2(a) * k).collect()
}

/// Split frequency samples into two groups with 2-means.
pub fn tones(f: &[f32]) -> Tones {
    let mut s = f.to_vec();
    s.sort_by(f32::total_cmp);
    let trim = s.len() / 50;
    let s = &s[trim..s.len() - trim];
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len().max(1) as f32;
    if s.len() < 8 {
        return Tones { low_hz: 0.0, high_hz: 0.0, separation: 0.0 };
    }
    let mut mid = (s[0] + s[s.len() - 1]) / 2.0;
    let (mut lo, mut hi) = (0.0, 0.0);
    let mut cut = 0;
    for _ in 0..20 {
        cut = s.partition_point(|&v| v < mid).clamp(1, s.len() - 1);
        (lo, hi) = (mean(&s[..cut]), mean(&s[cut..]));
        mid = (lo + hi) / 2.0;
    }
    let var = (s[..cut].iter().map(|v| (v - lo).powi(2)).sum::<f32>()
        + s[cut..].iter().map(|v| (v - hi).powi(2)).sum::<f32>())
        / s.len() as f32;
    // Use medians for the levels: samples caught between tones pull the means inwards.
    let (lo, hi) = (s[cut / 2], s[(cut + s.len()) / 2]);
    Tones { low_hz: lo, high_hz: hi, separation: (hi - lo) / var.sqrt().max(1.0) }
}

/// Time spent on each tone. Pulses are the higher one.
pub fn fsk_widths(f: &[f32], t: &Tones) -> Widths {
    let mid = (t.low_hz + t.high_hz) / 2.0;
    edges(f, mid, (t.high_hz - t.low_hz) * 0.15)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f32 = 250_000.0;

    fn keyed(runs: &[(f32, usize)]) -> Vec<C32> {
        let mut phase = 0f32;
        let mut x = Vec::new();
        for &(hz, n) in runs {
            for _ in 0..n {
                phase = (phase + hz / FS).fract();
                let (s, c) = (std::f32::consts::TAU * phase).sin_cos();
                x.push(C32 { re: 0.5 * c, im: 0.5 * s });
            }
        }
        x
    }

    #[test]
    fn measures_both_tones() {
        let runs: Vec<_> = (0..40).map(|i| (if i % 2 == 0 { 45_000.0 } else { -25_000.0 }, 20 + i % 3 * 10)).collect();
        let f = frequency(&keyed(&runs), FS, 3);
        let t = tones(&f);
        assert!((t.high_hz - 45_000.0).abs() < 200.0, "{}", t.high_hz);
        assert!((t.low_hz + 25_000.0).abs() < 200.0, "{}", t.low_hz);
        assert!(t.separation > 6.0, "{}", t.separation);

        let w = fsk_widths(&f, &t);
        for (got, want) in w.gaps.iter().zip(runs.iter().skip(1).step_by(2)) {
            assert!((got - want.1 as f32).abs() < 1.0, "{got} {}", want.1);
        }
    }

    #[test]
    fn one_noisy_tone_is_not_two() {
        let mut seed = 7u32;
        let f: Vec<f32> = (0..4000)
            .map(|_| {
                (0..8).fold(0.0, |a, _| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    a + (seed >> 8) as f32 / 16_777_216.0 - 0.5
                }) * 3000.0
            })
            .collect();
        assert!(tones(&f).separation < 3.2, "{}", tones(&f).separation);
    }
}
