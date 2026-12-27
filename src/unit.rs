pub struct Unit {
    pub t: f32,
    /// Pulses read long, and gaps short, by this much.
    pub bias: f32,
    /// RMS error over `t`.
    pub error: f32,
}

/// Fit widths to whole multiples of one unit. A threshold that is slightly off
/// stretches pulses and shrinks gaps equally, so that offset is fitted as well.
pub fn fit_unit(p: &[f32], g: &[f32]) -> Option<Unit> {
    let w: Vec<(f32, f32)> = p.iter().map(|&x| (x, 1.0)).chain(g.iter().map(|&x| (x, -1.0))).collect();
    if w.len() < 8 {
        return None;
    }
    let mut sorted: Vec<f32> = w.iter().map(|w| w.0).collect();
    sorted.sort_by(f32::total_cmp);
    let small = sorted[sorted.len() / 10];
    let solve = |t0: f32| -> Unit {
        let (mut t, mut bias, mut error) = (t0, 0f32, f32::MAX);
        for _ in 0..4 {
            let (mut kk, mut ks, mut kx, mut sx, mut n) = (0f32, 0f32, 0f32, 0f32, 0f32);
            let mut e: Vec<f32> = Vec::with_capacity(w.len());
            for &(x, s) in &w {
                let k = ((x - s * bias) / t).round().max(1.0);
                if k <= 12.0 {
                    kk += k * k;
                    ks += k * s;
                    kx += k * x;
                    sx += s * x;
                    n += 1.0;
                }
            }
            let det = kk * n - ks * ks;
            if det.abs() < 1e-3 {
                break;
            }
            t = (kx * n - ks * sx) / det;
            bias = ((kk * sx - ks * kx) / det).clamp(-0.4 * t, 0.4 * t);
            for &(x, s) in &w {
                let k = ((x - s * bias) / t).round().max(1.0);
                if k <= 12.0 {
                    e.push((x - s * bias - k * t).powi(2));
                }
            }
            // The worst tenth may be glitches.
            e.sort_by(f32::total_cmp);
            let m = (e.len() * 9 / 10).max(1);
            error = (e[..m.min(e.len())].iter().sum::<f32>() / m as f32).sqrt() / t;
        }
        Unit { t, bias, error }
    };
    // Longest unit first: any fraction of the right unit fits just as well.
    let mut t = small * 1.4;
    let mut best: Option<Unit> = None;
    while t > (small * 0.3).max(1.5) {
        let u = solve(t);
        if best.as_ref().is_some_and(|b| b.error < 0.09 && t < b.t * 0.85) {
            break;
        }
        if u.t > 1.5 && best.as_ref().is_none_or(|b| u.error < b.error * 0.6) {
            best = Some(u);
        }
        t *= 0.97;
    }
    best
}

/// Levels and their lengths in whole units, starting with the first pulse.
pub fn runs(p: &[f32], g: &[f32], u: &Unit) -> Vec<(u8, usize)> {
    let k = |x: f32| (x / u.t).round().max(1.0) as usize;
    let mut out = Vec::new();
    for i in 0..p.len() {
        out.push((1, k(p[i] - u.bias)));
        if i < g.len() {
            out.push((0, k(g[i] + u.bias)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const PULSES: [usize; 10] = [1, 1, 2, 1, 2, 2, 1, 1, 3, 1];
    const GAPS: [usize; 9] = [1, 2, 1, 1, 2, 1, 3, 1, 2];

    fn widths(unit: f32, bias: f32) -> (Vec<f32>, Vec<f32>) {
        let p = PULSES.iter().map(|&k| k as f32 * unit + bias).collect();
        let g = GAPS.iter().map(|&k| k as f32 * unit - bias).collect();
        (p, g)
    }

    #[test]
    fn recovers_unit_and_threshold_bias() {
        for bias in [-4.0, 0.0, 5.0] {
            let (p, g) = widths(30.5, bias);
            let u = fit_unit(&p, &g).unwrap();
            assert!((u.t - 30.5).abs() < 0.05, "unit {}", u.t);
            assert!((u.bias - bias).abs() < 0.05, "bias {}", u.bias);
            let r = runs(&p, &g, &u);
            assert_eq!(r.iter().step_by(2).map(|r| r.1).collect::<Vec<_>>(), PULSES);
            assert_eq!(r.iter().skip(1).step_by(2).map(|r| r.1).collect::<Vec<_>>(), GAPS);
        }
    }

    #[test]
    fn too_few_widths_give_no_unit() {
        assert!(fit_unit(&[30.0, 30.0], &[30.0]).is_none());
    }
}
