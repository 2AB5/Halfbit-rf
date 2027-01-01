use crate::{iq::C32, protocol::*};

#[derive(Clone, Debug)]
pub struct Packet {
    pub time_s: f64,
    pub freq_hz: f32,
    /// 0 to 1: how cleanly "on" chips stand out from "off" chips.
    pub quality: f32,
    /// Data bits after the known header, packed into bytes, last byte left-aligned.
    pub data: Vec<u8>,
}

/// Frequency bins across the sample rate. Bin width must stay well under 1/chip.
const BINS: usize = 64;
/// Samples per time step.
const HOP: usize = 4;
/// Longest integration window, in steps.
const MAX_WINDOW: usize = 7;

type Row = [f32; BINS];

pub struct Config {
    /// Lowest accepted header score, in units of the noise energy per window.
    pub min_score: f32,
    /// Lowest accepted (right - wrong) / (right + wrong) over the header.
    pub min_contrast: f32,
}

impl Default for Config {
    fn default() -> Self {
        Config { min_score: 2.0, min_contrast: 0.4 }
    }
}

/// Energy in a window of `window` steps for every (time step, bin). Straightforward
/// version, kept as the reference that the fast one is tested against.
pub fn energy_reference(x: &[C32], window: usize) -> Vec<Row> {
    let steps = (x.len() / HOP + 1).saturating_sub(window);
    let mut e = vec![[0f32; BINS]; steps];
    for k in 0..BINS {
        let w = -std::f64::consts::TAU * k as f64 / BINS as f64;
        for (m, row) in e.iter_mut().enumerate() {
            let (mut re, mut im) = (0f64, 0f64);
            for i in m * HOP..(m + window) * HOP {
                let (s, c) = (w * i as f64).sin_cos();
                re += x[i].re as f64 * c - x[i].im as f64 * s;
                im += x[i].re as f64 * s + x[i].im as f64 * c;
            }
            row[k] = (re * re + im * im) as f32;
        }
    }
    e
}

/// Same result, much faster: the oscillators repeat every 64 samples, so they are
/// a table, and the window is a running sum of 4-sample blocks.
pub fn energy_fast(x: &[C32], window: usize) -> Vec<Row> {
    const ZERO: (Row, Row) = ([0.0; BINS], [0.0; BINS]);
    let mut tw = vec![ZERO; BINS];
    for (i, t) in tw.iter_mut().enumerate() {
        for k in 0..BINS {
            let a = -std::f64::consts::TAU * ((i * k) % BINS) as f64 / BINS as f64;
            t.0[k] = a.cos() as f32;
            t.1[k] = a.sin() as f32;
        }
    }
    let mut ring = vec![ZERO; window];
    let mut sum = ZERO;
    let mut out = Vec::with_capacity((x.len() / HOP + 1).saturating_sub(window));
    for (b, s) in x.chunks_exact(HOP).enumerate() {
        let t: &[(Row, Row)] = &tw[(b * HOP) % BINS..][..HOP];
        let old = &mut ring[b % window];
        for k in 0..BINS {
            let mut re = 0.0;
            let mut im = 0.0;
            for i in 0..HOP {
                re += s[i].re * t[i].0[k] - s[i].im * t[i].1[k];
                im += s[i].re * t[i].1[k] + s[i].im * t[i].0[k];
            }
            sum.0[k] += re - old.0[k];
            sum.1[k] += im - old.1[k];
            old.0[k] = re;
            old.1[k] = im;
        }
        if b % 1024 == 1023 {
            // Start the running sum afresh so rounding errors cannot build up.
            sum = ZERO;
            for r in &ring {
                for k in 0..BINS {
                    sum.0[k] += r.0[k];
                    sum.1[k] += r.1[k];
                }
            }
        }
        if b + 1 >= window {
            let mut row = [0f32; BINS];
            for k in 0..BINS {
                row[k] = sum.0[k] * sum.0[k] + sum.1[k] * sum.1[k];
            }
            out.push(row);
        }
    }
    out
}

/// Noise energy per bin, from the median (exponential distribution: median = ln2 * mean).
fn noise_floor(e: &[Row]) -> Row {
    let step = (e.len() / 512).max(1);
    let mut out = [0f32; BINS];
    for (k, o) in out.iter_mut().enumerate() {
        let mut v: Vec<f32> = e.iter().step_by(step).map(|r| r[k]).collect();
        let mid = v.len() / 2;
        *o = (*v.select_nth_unstable_by(mid, f32::total_cmp).1 / std::f32::consts::LN_2).max(1e-12);
    }
    out
}

/// Try several protocols on one recording, in time order.
///
/// One protocol can lock on to part of another's packet and pass an 8-bit checksum by
/// luck, so where packets overlap only the cleanest is kept.
pub fn all(x: &[C32], fs: f32, protocols: &[&'static Protocol], cfg: &Config) -> Vec<(&'static Protocol, Packet)> {
    let mut found: Vec<_> =
        protocols.iter().flat_map(|&p| matched(x, fs, p, cfg).into_iter().map(move |q| (p, q))).collect();
    found.sort_by(|a, b| b.1.quality.total_cmp(&a.1.quality));
    let end = |p: &Protocol, q: &Packet| q.time_s + p.chips() as f64 * p.chip_us as f64 * 1e-6;
    let mut kept: Vec<(&'static Protocol, Packet)> = Vec::new();
    for (p, q) in found {
        if !kept.iter().any(|(r, s)| q.time_s < end(r, s) && s.time_s < end(p, &q)) {
            kept.push((p, q));
        }
    }
    kept.sort_by(|a, b| a.1.time_s.total_cmp(&b.1.time_s));
    kept
}

/// Length of signal searched at a time. Keeps memory flat and the noise floor local.
const CHUNK: usize = 1 << 16;

pub fn matched(x: &[C32], fs: f32, p: &Protocol, cfg: &Config) -> Vec<Packet> {
    matched_with(x, fs, p, cfg, energy_fast)
}

pub fn matched_with(x: &[C32], fs: f32, p: &Protocol, cfg: &Config, energy: fn(&[C32], usize) -> Vec<Row>) -> Vec<Packet> {
    let chip = p.chip_us * 1e-6 * fs;
    // Long chips are searched in several shorter windows, so that a carrier
    // between two bins is not lost.
    let parts = (chip / (MAX_WINDOW as f32 * HOP as f32 + 3.0)).ceil().max(1.0) as usize;
    let window = ((chip / parts as f32 / HOP as f32) as usize).clamp(1, MAX_WINDOW);
    let frame = (chip * p.chips() as f32) as usize;
    let overlap = (chip * (p.header.len() + 2) as f32) as usize / BINS * BINS + BINS;

    let mut cand: Vec<(f32, usize, usize)> = Vec::new();
    let mut a = 0;
    while a + overlap < x.len() {
        let b = (a + CHUNK + overlap).min(x.len());
        search(&energy(&x[a..b], window), p, chip, parts, fs, cfg, |v, m, k| cand.push((v, a + m * HOP, k)));
        a += CHUNK;
    }
    cand.sort_by(|a, b| b.0.total_cmp(&a.0));

    let mut out: Vec<(usize, Packet)> = Vec::new();
    for (_, t, k) in cand {
        if out.iter().any(|(u, _)| t.abs_diff(*u) < frame) {
            continue;
        }
        let f = if k > BINS / 2 { k as f32 - BINS as f32 } else { k as f32 } * fs / BINS as f32;
        if let Some(q) = demod(x, fs, t, f, chip, p) {
            out.push((t, q));
        }
    }
    out.sort_by_key(|p| p.0);
    out.into_iter().map(|p| p.1).collect()
}

/// Look for the header at every time and frequency.
///
/// "Right" energy is where the header says the carrier should be, "wrong" is where
/// it should not. Their difference must stand out from the noise floor and also be
/// large next to the total, which rejects strong signals of any other shape.
fn search(e: &[Row], p: &Protocol, chip: f32, parts: usize, fs: f32, cfg: &Config, mut found: impl FnMut(f32, usize, usize)) {
    /// Two time steps are still only half of the shortest chip in use.
    const STRIDE: usize = 2;
    let offs: Vec<(usize, u8)> = p
        .header
        .iter()
        .enumerate()
        .flat_map(|(c, &h)| (0..parts).map(move |s| (((c as f32 + s as f32 / parts as f32) * chip / HOP as f32).round() as usize, h)))
        .collect();
    let last = offs[offs.len() - 1].0;
    if e.len() <= last {
        return;
    }
    let floor = noise_floor(e);
    let tone = p.deviation_hz.map(|d| (d / fs * BINS as f32).round() as usize);
    let (n_on, n_off) = match tone {
        Some(_) => (offs.len() as f32, offs.len() as f32),
        None => {
            let on = offs.iter().filter(|o| o.1 == 1).count() as f32;
            (on, offs.len() as f32 - on)
        }
    };

    let mut score = vec![(0f32, 0u8); (e.len() - last).div_ceil(STRIDE)];
    for (i, best) in score.iter_mut().enumerate() {
        let (mut on, mut off) = ([0f32; BINS], [0f32; BINS]);
        for &(o, h) in &offs {
            let row = &e[i * STRIDE + o];
            let acc = if h == 1 { &mut on } else { &mut off };
            for k in 0..BINS {
                acc[k] += row[k];
            }
        }
        let mut v = [0f32; BINS];
        match tone {
            None => {
                for k in 0..BINS {
                    let (a, b) = (on[k] / n_on, off[k] / n_off);
                    v[k] = if a - b > cfg.min_contrast * (a + b) { (a - b) / floor[k] } else { 0.0 };
                }
            }
            Some(d) => {
                // on[k] holds energy at k during ones, off[k] during zeros.
                for k in 0..BINS {
                    let (h, l) = ((k + d) % BINS, (k + BINS - d) % BINS);
                    let (a, b) = ((on[h] + off[l]) / n_on, (off[h] + on[l]) / n_off);
                    v[k] = if a - b > cfg.min_contrast * (a + b) { (a - b) / floor[h].max(floor[l]) } else { 0.0 };
                }
            }
        }
        for (k, &v) in v.iter().enumerate() {
            if v > best.0 {
                *best = (v, k as u8);
            }
        }
    }

    // Keep peaks only: one attempt per half chip, so near-duplicates don't each get a checksum guess.
    let near = ((chip / 2.0) as usize / (HOP * STRIDE)).max(1);
    for (i, &(v, k)) in score.iter().enumerate() {
        if v > cfg.min_score {
            let w = &score[i.saturating_sub(near)..(i + near + 1).min(score.len())];
            if w.iter().all(|o| o.0 <= v) {
                found(v, i * STRIDE, k as usize);
            }
        }
    }
}

/// Prefix sums of the mixed-down signal: any chip's integral is one subtraction.
fn mix(x: &[C32], fs: f32, freq: f32) -> Vec<(f64, f64)> {
    let (ws, wc) = (-std::f64::consts::TAU * freq as f64 / fs as f64).sin_cos();
    let (mut c, mut s) = (1f64, 0f64);
    let (mut re, mut im) = (0f64, 0f64);
    let mut pre = Vec::with_capacity(x.len() + 1);
    pre.push((0.0, 0.0));
    for v in x {
        re += v.re as f64 * c - v.im as f64 * s;
        im += v.re as f64 * s + v.im as f64 * c;
        pre.push((re, im));
        (c, s) = (c * wc - s * ws, c * ws + s * wc);
    }
    pre
}

/// Prefix sums at the carrier, or at the two tones.
struct Mixed {
    high: Vec<(f64, f64)>,
    low: Option<Vec<(f64, f64)>>,
}

impl Mixed {
    fn new(x: &[C32], fs: f32, freq: f32, p: &Protocol) -> Mixed {
        match p.deviation_hz {
            None => Mixed { high: mix(x, fs, freq), low: None },
            Some(d) => Mixed { high: mix(x, fs, freq + d), low: Some(mix(x, fs, freq - d)) },
        }
    }
}

#[derive(Default)]
struct Sliced {
    bits: Vec<u8>,
    /// Mean energy where the decided chips say the carrier is, and where it is not.
    right: f32,
    wrong: f32,
    /// Weakest quarter of the data over the strongest, by "right" energy. Near zero when
    /// the frame runs off the end of a signal.
    steady: f32,
    /// Quality of the worst quarter.
    worst: f32,
    /// Was the first part of the header sent, going by the part after it?
    led: bool,
}

impl Sliced {
    /// Is the packet all there? A turning wheel can fade a tyre sensor by 15 dB within one
    /// packet, so uneven strength is fine as long as every part reads cleanly.
    fn whole(&self) -> bool {
        self.steady > 0.3 || self.worst > 0.8
    }
    fn gap(&self) -> f32 {
        self.right - self.wrong
    }
    fn quality(&self) -> f32 {
        self.gap() / (self.right + self.wrong).max(1e-20)
    }
}

/// Decide every data bit for one alignment. `None` past the end of the signal.
fn slice(m: &Mixed, start: f32, len: f32, p: &Protocol, energies: &mut Vec<(f32, f32)>) -> Option<Sliced> {
    let at = |v: &[(f64, f64)], i: usize| v.get((start + i as f32 * len + 0.5) as usize).copied();
    energies.clear();
    let mut prev = (at(&m.high, 0)?, m.low.as_ref().and_then(|l| at(l, 0)));
    let d = |a: (f64, f64), b: (f64, f64)| ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)) as f32;
    for i in 1..=p.chips() {
        let h = at(&m.high, i)?;
        let l = match &m.low {
            Some(l) => Some(at(l, i)?),
            None => None,
        };
        energies.push((d(prev.0, h), l.map_or(0.0, |l| d(prev.1.unwrap_or_default(), l))));
        prev = (h, l);
    }
    // Ignition and switching noise comes in spikes far stronger than any signal. Capped,
    // a few of them cannot pass for a whole packet.
    let mut level: Vec<f32> = energies.iter().map(|e| e.0 + e.1).collect();
    let typical = level.len() * 3 / 4;
    let cap = 2.0 * *level.select_nth_unstable_by(typical, f32::total_cmp).1;
    for e in energies.iter_mut() {
        *e = (e.0.min(cap), e.1.min(cap));
    }
    let fsk = m.low.is_some();
    let (mut right, mut wrong, mut n_right, mut n_wrong) = (0f32, 0f32, 0f32, 0f32);
    let mut count = |chip: u8, e: (f32, f32)| {
        if fsk {
            let (r, w) = if chip == 1 { e } else { (e.1, e.0) };
            right += r;
            wrong += w;
            n_right += 1.0;
            n_wrong += 1.0;
        } else if chip == 1 {
            right += e.0;
            n_right += 1.0;
        } else {
            wrong += e.0;
            n_wrong += 1.0;
        }
    };
    for (&c, &e) in p.header.iter().zip(energies.iter()) {
        count(c, e);
    }
    // Sensors that differ only in how long the header is fit each other's packets well.
    const LEAD: usize = 8;
    let on: Vec<f32> = p.header.iter().zip(energies.iter()).filter(|(&c, _)| c == 1).take(2 * LEAD).map(|(_, e)| e.0).collect();
    let led = fsk || on.len() < 2 * LEAD || on[..LEAD].iter().sum::<f32>() > 0.4 * on[LEAD..].iter().sum::<f32>();
    let mut bits = Vec::with_capacity(p.bits);
    for sym in energies[p.header.len()..].chunks_exact(p.zero.len()) {
        // Amplitudes, not energies: a long pulse's middle chip is judged against half its
        // level, and squaring would make the strong side of that line the noisy one.
        let soft: f32 = sym.iter().zip(p.weights).map(|(e, w)| w * (e.0.sqrt() - e.1.sqrt())).sum();
        let bit = (soft > 0.0) as u8;
        for (&c, &e) in if bit == 1 { p.one } else { p.zero }.iter().zip(sym) {
            count(c, e);
        }
        bits.push(bit);
    }
    // Per quarter of the packet: energy where the bits say there is some, and elsewhere.
    let quarter = |q: usize| -> (f32, f32) {
        let n = p.bits / 4;
        let (mut on, mut off, mut n_on, mut n_off) = (0f32, 0f32, 0f32, 0f32);
        for i in q * n..(q + 1) * n {
            let sym = &energies[p.header.len() + i * p.zero.len()..][..p.zero.len()];
            for (&c, e) in if bits[i] == 1 { p.one } else { p.zero }.iter().zip(sym) {
                let (r, w) = if c == 1 { (e.0, e.1) } else { (e.1, e.0) };
                if c == 1 || fsk {
                    on += r;
                    n_on += 1.0;
                }
                if c == 0 || fsk {
                    off += w;
                    n_off += 1.0;
                }
            }
        }
        (on / n_on, off / n_off)
    };
    let q = [quarter(0), quarter(1), quarter(2), quarter(3)];
    let steady = q.iter().map(|q| q.0).fold(f32::MAX, f32::min) / q.iter().map(|q| q.0).fold(1e-20, f32::max);
    let worst = q.iter().map(|q| (q.0 - q.1) / (q.0 + q.1).max(1e-20)).fold(f32::MAX, f32::min);
    Some(Sliced { bits, right: right / n_right, wrong: wrong / n_wrong, steady, worst, led })
}

/// Is it quiet on both sides of the packet, and no quieter than where the packet itself
/// says the carrier is off?
fn alone(x: &[C32], fs: f32, start: usize, end: usize, freq: f32, chip: f32, s: &Sliced) -> bool {
    const CHIPS: usize = 10;
    let side = (chip * (CHIPS + 1) as f32) as usize;
    let quiet = |from: usize, to: usize| -> f32 {
        let (m, step) = (mix(&x[from..to], fs, freq), chip as usize);
        // Chips that are out of step with the sender look half as strong, so try two phases.
        let level = |phase: usize| {
            let e: Vec<f32> = (phase..m.len().saturating_sub(step))
                .step_by(step)
                .map(|i| ((m[i + step].0 - m[i].0).powi(2) + (m[i + step].1 - m[i].1).powi(2)) as f32)
                // Capped, so that one noise spike cannot pass for a transmission.
                .map(|e| e.min(s.right))
                .collect();
            // A recording may start or end with the packet.
            if e.len() < 3 { 0.0 } else { e.iter().sum::<f32>() / e.len() as f32 }
        };
        level(0).max(level(step / 2))
    };
    let gap = chip as usize;
    let before = quiet(start.saturating_sub(side + gap), start.saturating_sub(gap));
    let after = quiet((end + gap).min(x.len()), (end + gap + side).min(x.len()));
    before.max(after) < 0.25 * s.right && s.wrong < 0.13 * s.right + 2.0 * before.max(after)
}

/// Refine frequency, start and chip length on the whole frame, then slice once.
/// Only the single best alignment gets a checksum test.
fn demod(x: &[C32], fs: f32, t: usize, f: f32, chip: f32, p: &Protocol) -> Option<Packet> {
    let pad = (chip * (1.0 + p.slip as f32 * p.zero.len() as f32)) as usize + 8;
    let a = t.saturating_sub(pad);
    let b = (t + (chip * 1.02 * p.chips() as f32) as usize + 2 * pad).min(x.len());
    let step = fs / BINS as f32 / 4.0;
    let base = (t - a) as f32;
    let mut buf = Vec::with_capacity(p.chips());

    let hop = (chip / 8.0).min(4.0);
    let mut try_freq = |df: i32| {
        let freq = f + df as f32 * step;
        let m = Mixed::new(&x[a..b], fs, freq, p);
        let best = (-3..=3)
            .filter_map(|ds| slice(&m, base + ds as f32 * hop, chip, p, &mut buf))
            .max_by(|a, b| a.gap().total_cmp(&b.gap()))
            .unwrap_or_default();
        (best, m, freq)
    };
    let mid = try_freq(0);
    // Most candidates are noise, and noise rarely gets past this.
    if mid.0.quality() < 0.75 * p.min_quality {
        return None;
    }
    let (_, m, freq) = [-2, -1, 1, 2].into_iter().map(&mut try_freq).fold(mid, |a, b| if b.0.gap() > a.0.gap() { b } else { a });

    // Coarse then fine timing. Chip-length steps shrink with frame length, so that the
    // last chip never moves by more than about half a chip.
    let fine = 0.35 / p.chips() as f32;
    let mut best = (Sliced { right: f32::MIN, ..Default::default() }, base, 0f32);
    for (n_start, d_start, n_len, d_len) in [(4, hop, (0.015 / (2.0 * fine)).ceil() as i32, 2.0 * fine), (1, hop / 2.0, 1, fine)] {
        let (start0, stretch0) = (best.1, best.2);
        for dl in -n_len..=n_len {
            let stretch = stretch0 + dl as f32 * d_len;
            for ds in -n_start..=n_start {
                let start = start0 + ds as f32 * d_start;
                if start < 0.0 {
                    continue;
                }
                if let Some(s) = slice(&m, start, chip * (1.0 + stretch), p, &mut buf) {
                    if s.gap() > best.0.gap() {
                        best = (s, start, stretch);
                    }
                }
            }
        }
        if best.0.quality() < 0.85 * p.min_quality {
            return None;
        }
    }
    let (_, start, stretch) = best;
    // A header that repeats (a run of equal bits) can lock a bit early or late. Compare
    // the neighbours by fit, not by checksum: a plain sum often survives a one-bit shift.
    let bit = p.zero.len() as f32 * chip * (1.0 + stretch);
    let slip = p.slip as i32;
    let (s, start) = (-slip..=slip)
        .map(|n| start + n as f32 * bit)
        .filter(|&start| start >= 0.0)
        .filter_map(|start| Some((slice(&m, start, chip * (1.0 + stretch), p, &mut buf)?, start)))
        .max_by(|a, b| a.0.gap().total_cmp(&b.0.gap()))?;
    let data = pack(&s.bits);
    // A far stronger signal on another frequency leaks into every chip and can spell out
    // anything. Compare with all the power on the air, at a level a few spikes cannot move.
    let end = (start + p.chips() as f32 * chip) as usize;
    let mut power: Vec<f32> = x[a + start as usize..(a + end).min(b)].iter().map(|c| c.power()).collect();
    let upper = power.len() * 3 / 4;
    let all = *power.select_nth_unstable_by(upper, f32::total_cmp).1;
    let share = s.right / (chip * chip) / all.max(1e-20);
    // Two sensors can send back to back, and then the quality speaks for itself.
    if p.alone && s.quality() < 0.98 && !alone(x, fs, a + start as usize, a + end, freq, chip, &s) {
        return None;
    }
    ((0.12..1.6).contains(&share) && s.quality() >= p.min_quality && s.whole() && s.led && (p.check)(&data)).then(|| Packet {
        time_s: (a as f64 + start as f64) / fs as f64,
        freq_hz: freq,
        quality: s.quality(),
        data,
    })
}
