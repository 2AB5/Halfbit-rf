use crate::iq::C32;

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
}
