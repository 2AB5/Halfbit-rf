use crate::{
    cluster::*,
    pulses::Keying,
    unit::{fit_unit, runs},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Modulation {
    /// Every bit has a transition in the middle. `short` is half a bit.
    Manchester,
    /// Bits differ in pulse width: `short` and `long` are the pulses.
    Pwm,
    /// Bits differ in gap width: `short` and `long` are the gaps.
    Ppm,
    /// Level is the bit: `short` and `long` are both the bit period.
    Nrz,
    /// Pulse or no pulse per bit: `short` is the pulse, `long` the bit period.
    Rz,
    Unknown,
}

/// Widths are in samples. What `short` and `long` mean depends on the modulation.
pub struct Guess {
    pub modulation: Modulation,
    pub short: f32,
    pub long: f32,
    /// Share of the widths that fit the model.
    pub fit: f32,
    /// How far widths stray from the fitted unit, as a share of it. Manchester only.
    pub error: f32,
    /// Bits of the first packet.
    pub bits: Vec<u8>,
}

/// Bits of the first packet: widths `v` split at the midpoint of `a` and `b`, from
/// after any sync up to the first long gap.
fn first_packet(v: &[f32], p: &[f32], g: &[f32], a: &Cluster, b: &Cluster) -> Vec<u8> {
    let long_gap = main_clusters(&clusters(g)).last().map_or(f32::MAX, |c| c.mean * 1.6);
    let long_pulse = main_clusters(&clusters(p)).last().map_or(f32::MAX, |c| c.mean * 1.4);
    let stop = g.iter().position(|&x| x > long_gap).map_or(v.len(), |i| (i + 1).min(v.len()));
    let first = usize::from(p[0] > long_pulse);
    let mid = (a.mean + b.mean) / 2.0;
    v[first.min(stop)..stop].iter().map(|&x| (x > mid) as u8).collect()
}

/// Try to read runs as Manchester: only single and double units, and doubles only
/// where a bit boundary falls. Returns the bits and the share of runs that obeyed.
fn manchester(runs: &[(u8, usize)]) -> (Vec<u8>, f32) {
    let mut best: (Vec<u8>, f32) = (vec![], 0.0);
    // Cut at anything longer than two units (syncs, packet gaps) and score each piece.
    let (mut good, mut total) = (0usize, 0usize);
    for piece in runs.split(|r| r.1 > 2) {
        if piece.len() < 8 {
            continue;
        }
        let chips: Vec<u8> = piece.iter().flat_map(|&(v, n)| std::iter::repeat_n(v, n)).collect();
        let (mut top, mut bits) = (0usize, vec![]);
        for phase in 0..2 {
            let pairs: Vec<&[u8]> = chips[phase..].chunks_exact(2).collect();
            let ok = pairs.iter().filter(|p| p[0] != p[1]).count();
            if ok > top {
                top = ok;
                bits = pairs.iter().map(|p| p[0]).collect();
            }
        }
        good += top;
        total += chips.len() / 2;
        if bits.len() > best.0.len() {
            best.0 = bits;
        }
    }
    if total > 0 {
        best.1 = good as f32 / total as f32;
    }
    best
}

fn spread(v: &[f32]) -> f32 {
    if v.len() < 2 {
        return 1.0;
    }
    let m = v.iter().sum::<f32>() / v.len() as f32;
    (v.iter().map(|x| (x - m).powi(2)).sum::<f32>() / v.len() as f32).sqrt() / m
}

/// Length of a leading run of near-identical pulse/gap pairs, if long enough to be a preamble.
fn preamble(p: &[f32], g: &[f32]) -> usize {
    let near = |a: f32, b: f32| (a - b).abs() < b * 0.2 + 1.5;
    if g.len() < 20 || !near(p[2], g[2]) {
        return 0;
    }
    let n = (3..g.len()).find(|&i| !near(p[i], p[2]) || !near(g[i], g[2])).unwrap_or(0);
    if n >= 8 && g.len() - n >= 10 { n } else { 0 }
}

/// Work out the line code from alternating pulse and gap widths.
pub fn classify(p: &[f32], g: &[f32], keying: Keying) -> Guess {
    let none = Guess { modulation: Modulation::Unknown, short: 0.0, long: 0.0, fit: 0.0, error: 0.0, bits: vec![] };
    if p.len() < 6 {
        return none;
    }
    let (pa, ga) = (clusters(p), clusters(g));
    let (mut pc, mut gc) = (main_clusters(&pa), main_clusters(&ga));
    if pc.len() == 1 && gc.len() == 1 {
        // Nearly all bits alike. Whichever side has a clear second width carries the data.
        let (a, b) = (runner_up(&pa, &pc[0]), runner_up(&ga, &gc[0]));
        let count = |c: &Option<Cluster>| c.as_ref().map_or(0, |c| c.count);
        if count(&a) >= count(&b) {
            pc.extend(a);
        } else {
            gc.extend(b);
        }
        pc.sort_by(|a, b| a.mean.total_cmp(&b.mean));
        gc.sort_by(|a, b| a.mean.total_cmp(&b.mean));
    }
    let is = |x: f32, c: &Cluster| (x - c.mean).abs() < c.mean * 0.2 + 1.5;
    let any = |x: f32, c: &[Cluster]| c.iter().any(|c| is(x, c));
    let unit = fit_unit(p, g);
    if let Some(u) = unit.as_ref().filter(|u| u.error < 0.17) {
        let r = runs(p, g, u);
        let singles = r.iter().filter(|r| r.1 == 1).count();
        let doubles = r.iter().filter(|r| r.1 == 2).count();
        let (bits, ok) = manchester(&r);
        let periods: Vec<f32> = p.iter().zip(g).filter(|(a, b)| any(**a, &pc) && any(**b, &gc)).map(|(a, b)| a + b).collect();
        if ok > 0.95 && doubles * 12 > r.len() && singles + doubles > r.len() * 8 / 10 && spread(&periods) > 0.08 {
            return Guess {
                modulation: Modulation::Manchester,
                short: u.t,
                long: 0.0,
                fit: (singles + doubles) as f32 / r.len() as f32,
                error: u.error,
                bits,
            };
        }
    }

    // The rest looks at which widths go together, and a preamble says nothing about that.
    let cut = preamble(p, g);
    let (p, g) = (&p[cut..], &g[cut..]);
    let (pa, ga, pc) = (clusters(p), clusters(g), main_clusters(&clusters(p)));
    let share = |f: &dyn Fn(usize) -> bool| (0..g.len()).filter(|&i| f(i)).count() as f32 / g.len() as f32;
    let fsk = keying == Keying::Fsk;

    // PWM: two pulse widths, and the pulse decides the gap after it (or before it).
    if let Some((a, b)) = top_two(&pa, if fsk { 0.9 } else { 0.8 }) {
        let gap_next_to = |c: &Cluster, before: usize| {
            let mut v: Vec<f32> = (0..g.len().min(p.len() - before)).filter(|&i| is(p[i + before], c)).map(|i| g[i]).collect();
            v.sort_by(f32::total_cmp);
            let mid = v.get(v.len() / 2).copied().unwrap_or(0.0);
            (v.iter().filter(|&&x| (x - mid).abs() < mid * 0.15 + 1.5).count(), v.len())
        };
        let ok = |v: (usize, usize)| v.0 as f32 >= v.1 as f32 * if fsk { 0.9 } else { 0.7 };
        let fixed = |before: usize| {
            let (x, y) = (gap_next_to(&a, before), gap_next_to(&b, before));
            ok(x) && ok(y) && x.0 + y.0 >= 6
        };
        if fixed(0) || fixed(1) {
            let bits = first_packet(p, p, g, &a, &b);
            return Guess { modulation: Modulation::Pwm, short: a.mean, long: b.mean, fit: share(&|i| is(p[i], &a) || is(p[i], &b)), error: 0.0, bits };
        }
    }
    if !fsk && pc.len() == 1 && main_clusters(&ga).len() >= 3 {
        // Pulses at whole multiples of a bit period?
        let periods: Vec<f32> = p.iter().zip(g).map(|(a, b)| a + b).collect();
        if let Some(u) = fit_unit(&periods, &[]).filter(|u| u.error < 0.1) {
            if pc[0].mean < u.t * 0.8 {
                let bits = periods.iter().flat_map(|x| {
                    let k = (x / u.t).round().clamp(1.0, 64.0) as usize;
                    std::iter::once(1).chain(std::iter::repeat_n(0, k - 1))
                });
                return Guess { modulation: Modulation::Rz, short: pc[0].mean, long: u.t, fit: 1.0 - u.error, error: 0.0, bits: bits.collect() };
            }
        }
    }
    // PPM: one pulse width, two gap widths. No rtl_433 decoder uses this with FSK, where
    // it is a sign of NRZ data that is mostly idle.
    if !fsk && pa.iter().map(|c| c.count).max().unwrap_or(0) * 10 >= p.len() * 8 {
        if let Some((a, b)) = top_two(&ga, 0.75) {
            let bits = first_packet(g, p, g, &a, &b);
            return Guess { modulation: Modulation::Ppm, short: a.mean, long: b.mean, fit: share(&|i| is(g[i], &a) || is(g[i], &b)), error: 0.0, bits };
        }
    }
    if let Some(u) = unit.filter(|u| u.error < 0.2) {
        let bits = runs(p, g, &u).into_iter().take_while(|r| r.1 < 64).flat_map(|(v, n)| std::iter::repeat_n(v, n)).collect();
        return Guess { modulation: Modulation::Nrz, short: u.t, long: u.t, fit: 1.0 - u.error, error: 0.0, bits };
    }
    none
}

#[cfg(test)]
mod tests {
    use super::*;

    const BITS: [u8; 24] = [1, 0, 1, 1, 0, 0, 1, 0, 0, 1, 1, 1, 0, 1, 0, 0, 0, 1, 1, 0, 1, 0, 0, 1];

    /// Pulse and gap widths of a chip sequence that starts high.
    fn widths(chips: &[u8], unit: f32) -> (Vec<f32>, Vec<f32>) {
        let runs: Vec<f32> = chips.chunk_by(|a, b| a == b).map(|c| c.len() as f32 * unit).collect();
        let p: Vec<f32> = runs.iter().step_by(2).copied().collect();
        let mut g: Vec<f32> = runs.iter().skip(1).step_by(2).copied().collect();
        g.truncate(p.len() - 1);
        (p, g)
    }

    fn encode(one: &[u8], zero: &[u8]) -> Vec<u8> {
        BITS.iter().flat_map(|&b| if b == 1 { one } else { zero }).copied().collect()
    }

    fn check(chips: &[u8], modulation: Modulation, short: f32, long: f32) -> Guess {
        let (p, g) = widths(chips, 40.0);
        let r = classify(&p, &g, Keying::Ook);
        assert_eq!(r.modulation, modulation);
        assert!((r.short - short).abs() < 0.5 && (r.long - long).abs() < 0.5, "{} {}", r.short, r.long);
        r
    }

    #[test]
    fn manchester_bits() {
        let r = check(&encode(&[1, 0], &[0, 1]), Modulation::Manchester, 40.0, 0.0);
        assert_eq!(r.bits[..20], BITS[..20]);
    }

    #[test]
    fn pwm_bits() {
        let r = check(&encode(&[1, 1, 1, 0], &[1, 0, 0, 0]), Modulation::Pwm, 40.0, 120.0);
        assert_eq!(r.bits, BITS);
    }

    #[test]
    fn ppm_bits() {
        let r = check(&encode(&[1, 0, 0, 0, 0], &[1, 0, 0]), Modulation::Ppm, 80.0, 160.0);
        assert_eq!(r.bits, BITS[..23]);
    }

    #[test]
    fn nrz_bits() {
        let chips = [BITS, BITS].concat();
        let r = check(&chips, Modulation::Nrz, 40.0, 40.0);
        assert_eq!(r.bits, chips);
    }

    #[test]
    fn a_few_pulses_are_not_enough() {
        assert_eq!(classify(&[40.0; 4], &[40.0; 3], Keying::Ook).modulation, Modulation::Unknown);
    }
}
