use crate::iq::C32;
use std::f64::consts::PI;

/// Filter length to each side, in output samples.
const REACH: u64 = 60;
/// Where the filter is halfway down, as a part of the output rate.
const CUTOFF: f64 = 0.495;
/// Most positions between two input samples that get a filter of their own.
const PHASES: u64 = 1024;
/// Kaiser window shape, for a stopband of about 70 dB.
const BETA: f64 = 6.8;
/// How fast the radio's own offset is followed, in Hz.
const DRIFT_HZ: f64 = 2.0;
const LANES: usize = 8;

/// Lowers the sample rate of a stream, filtering out what would fold back. Also removes
/// the steady offset that many wideband radios add at their centre frequency.
pub struct Resampler {
    from: u64,
    to: u64,
    reach: usize,
    taps: usize,
    filters: Vec<Vec<f32>>,
    re: Vec<f32>,
    im: Vec<f32>,
    /// Input position of `re[0]`, where the stream starts at `reach`.
    offset: u64,
    /// Output samples so far.
    sent: u64,
    steady: (f64, f64),
}

fn bessel(x: f64) -> f64 {
    let (mut term, mut sum) = (1.0, 1.0);
    for k in 1..40 {
        term *= (x / 2.0 / k as f64).powi(2);
        sum += term;
    }
    sum
}

impl Resampler {
    /// Rates are in samples per second, and `to` may not be above `from`.
    pub fn new(from: u64, to: u64) -> Resampler {
        assert!(0 < to && to <= from);
        let (mut a, mut b) = (from, to);
        while b > 0 {
            (a, b) = (b, a % b);
        }
        let count = (to / a).min(PHASES);
        let reach = (REACH * from).div_ceil(to) as usize;
        let taps = (2 * reach + 1).next_multiple_of(LANES);
        let band = CUTOFF * to as f64 / from as f64;
        let filters = (0..count)
            .map(|phase| {
                let shift = phase as f64 / count as f64;
                let h: Vec<f64> = (0..taps)
                    .map(|n| {
                        let t = n as f64 - reach as f64 - shift;
                        let edge = t / (reach + 1) as f64;
                        if edge.abs() >= 1.0 {
                            return 0.0;
                        }
                        let sinc = if t == 0.0 { 2.0 * band } else { (2.0 * PI * band * t).sin() / (PI * t) };
                        sinc * bessel(BETA * (1.0 - edge * edge).sqrt())
                    })
                    .collect();
                let sum: f64 = h.iter().sum();
                h.iter().map(|v| (v / sum) as f32).collect()
            })
            .collect();
        Resampler { from, to, reach, taps, filters, re: vec![0.0; reach], im: vec![0.0; reach], offset: 0, sent: 0, steady: (0.0, 0.0) }
    }

    pub fn push(&mut self, x: &[C32]) -> Vec<C32> {
        self.re.extend(x.iter().map(|c| c.re));
        self.im.extend(x.iter().map(|c| c.im));
        let count = self.filters.len() as u64;
        let mut out = Vec::with_capacity(x.len() * self.to as usize / self.from as usize + 1);
        loop {
            let at = self.sent as u128 * self.from as u128;
            let (whole, rest) = ((at / self.to as u128) as u64, (at % self.to as u128) as u64);
            let start = (whole - self.offset) as usize;
            if start + self.taps > self.re.len() {
                self.re.drain(..start.min(self.re.len()));
                self.im.drain(..start.min(self.im.len()));
                self.offset = whole;
                return out;
            }
            let h = &self.filters[(rest * count / self.to) as usize];
            let (re, im) = (dot(h, &self.re[start..]), dot(h, &self.im[start..]));
            self.sent += 1;
            // Starts as an average, so that the offset is gone quickly.
            let rate = (1.0 / (self.sent + self.to / 500) as f64).max(2.0 * PI * DRIFT_HZ / self.to as f64);
            self.steady.0 += (re as f64 - self.steady.0) * rate;
            self.steady.1 += (im as f64 - self.steady.1) * rate;
            out.push(C32 { re: re - self.steady.0 as f32, im: im - self.steady.1 as f32 });
        }
    }

    /// The last samples, which were waiting for more input.
    pub fn finish(&mut self) -> Vec<C32> {
        self.push(&vec![C32::default(); self.taps - self.reach - 1])
    }
}

fn dot(h: &[f32], x: &[f32]) -> f32 {
    let mut sum = [0f32; LANES];
    for (h, x) in h.chunks_exact(LANES).zip(x.chunks_exact(LANES)) {
        for n in 0..LANES {
            sum[n] += h[n] * x[n];
        }
    }
    sum.iter().sum()
}

/// A whole recording at once.
pub fn resample(x: &[C32], from: u64, to: u64) -> Vec<C32> {
    let mut r = Resampler::new(from, to);
    let mut out = r.push(x);
    out.extend(r.finish());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f64, rate: u64, seconds: f64) -> Vec<C32> {
        (0..(rate as f64 * seconds) as u64)
            .map(|n| {
                let (s, c) = (2.0 * PI * (hz * n as f64 / rate as f64).fract()).sin_cos();
                C32 { re: c as f32, im: s as f32 }
            })
            .collect()
    }

    #[test]
    fn keeps_a_tone_and_its_timing() {
        for from in [250_000, 1_024_000, 2_000_000, 2_048_000, 2_083_333, 3_000_000] {
            for hz in [-115_000.0, 10_000.0, 61_000.0] {
                let got = resample(&tone(hz, from, 0.02), from, 250_000);
                let want = tone(hz, 250_000, 0.02);
                assert!(got.len().abs_diff(want.len()) <= 1, "{from}: {} samples", got.len());
                for (g, w) in got.iter().zip(&want).skip(100).take(4800) {
                    let error = C32 { re: g.re - w.re, im: g.im - w.im }.power().sqrt();
                    assert!(error < 0.02, "{hz} Hz at {from}: {error}");
                }
            }
        }
    }

    #[test]
    fn removes_what_would_fold_back() {
        for from in [1_024_000, 2_000_000, 3_000_000] {
            for hz in [135_000.0, 260_000.0, -400_000.0] {
                let got = resample(&tone(hz, from, 0.02), from, 250_000);
                let worst = got[100..4900].iter().map(|c| c.power()).fold(0.0, f32::max);
                assert!(worst < 1e-6, "{hz} Hz at {from}: {worst}");
            }
        }
    }

    #[test]
    fn removes_a_steady_offset() {
        let x: Vec<C32> = tone(50_000.0, 2_000_000, 0.1).iter().map(|c| C32 { re: c.re * 0.1 + 0.3, im: c.im * 0.1 - 0.2 }).collect();
        let got = resample(&x, 2_000_000, 250_000);
        let end = &got[20_000..24_900];
        let mean = |f: fn(&C32) -> f32| end.iter().map(f).sum::<f32>() / end.len() as f32;
        assert!(mean(|c| c.re).abs() < 0.01 && mean(|c| c.im).abs() < 0.01);
    }

    #[test]
    fn chunks_do_not_matter() {
        let x = tone(40_000.0, 2_048_000, 0.01);
        let whole = resample(&x, 2_048_000, 250_000);
        let mut r = Resampler::new(2_048_000, 250_000);
        let mut got: Vec<C32> = x.chunks(777).flat_map(|c| r.push(c)).collect();
        got.extend(r.finish());
        assert_eq!(got, whole);
    }
}
