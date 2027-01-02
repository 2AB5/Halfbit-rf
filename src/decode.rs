use crate::{iq::C32, protocol::*};

#[derive(Clone, Debug)]
pub struct Packet {
    pub time_s: f64,
    pub freq_hz: f32,
    /// Length of one chip as sent, in samples.
    pub chip: f32,
    /// 0 to 1: how cleanly "on" chips stand out from "off" chips.
    pub quality: f32,
    /// Data bits after the known header, packed into bytes, last byte left-aligned.
    pub data: Vec<u8>,
}

/// Samples per second that the decoder is made for.
pub const RATE: u64 = 250_000;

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

/// Same result, much faster, and for several windows at once: the oscillators repeat every 64
/// samples, so they are a table, and a window is a running sum of 4-sample blocks.
pub fn energy_fast(x: &[C32], windows: &[usize]) -> Vec<Vec<Row>> {
    const ZERO: (Row, Row) = ([0.0; BINS], [0.0; BINS]);
    let mut tw = vec![ZERO; BINS];
    for (i, t) in tw.iter_mut().enumerate() {
        for k in 0..BINS {
            let a = -std::f64::consts::TAU * ((i * k) % BINS) as f64 / BINS as f64;
            t.0[k] = a.cos() as f32;
            t.1[k] = a.sin() as f32;
        }
    }
    const RING: usize = MAX_WINDOW + 1;
    let mut ring = [ZERO; RING];
    let mut sums = vec![ZERO; windows.len()];
    let mut out: Vec<Vec<Row>> = windows.iter().map(|w| Vec::with_capacity((x.len() / HOP + 1).saturating_sub(*w))).collect();
    for (b, s) in x.chunks_exact(HOP).enumerate() {
        let t: &[(Row, Row)] = &tw[(b * HOP) % BINS..][..HOP];
        let mut new = ZERO;
        for i in 0..HOP {
            for k in 0..BINS {
                new.0[k] += s[i].re * t[i].0[k] - s[i].im * t[i].1[k];
                new.1[k] += s[i].re * t[i].1[k] + s[i].im * t[i].0[k];
            }
        }
        ring[b % RING] = new;
        for ((sum, &w), out) in sums.iter_mut().zip(windows).zip(&mut out) {
            if b % 1024 == 1023 {
                // Start the running sum afresh so rounding errors cannot build up.
                *sum = ZERO;
                for r in (0..w).map(|n| &ring[(b - n) % RING]) {
                    for k in 0..BINS {
                        sum.0[k] += r.0[k];
                        sum.1[k] += r.1[k];
                    }
                }
            } else {
                // Before the first `w` blocks, what leaves the window is still zero.
                let old = &ring[(b + RING - w) % RING];
                for k in 0..BINS {
                    sum.0[k] += new.0[k] - old.0[k];
                    sum.1[k] += new.1[k] - old.1[k];
                }
            }
            if b + 1 >= w {
                let mut row = [0f32; BINS];
                for k in 0..BINS {
                    row[k] = sum.0[k] * sum.0[k] + sum.1[k] * sum.1[k];
                }
                out.push(row);
            }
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

/// A possible packet: header score, protocol, start sample and frequency bin.
struct Candidate {
    score: f32,
    protocol: usize,
    at: usize,
    bin: usize,
}

/// How a protocol's chips are searched for.
struct Plan {
    chip: f32,
    /// Long chips are searched in several shorter windows, so that a carrier between two bins
    /// is not lost.
    parts: usize,
    window: usize,
    /// Samples in a whole packet, and in its header with a little to spare.
    frame: usize,
    overlap: usize,
}

impl Plan {
    fn new(p: &Protocol, fs: f32) -> Plan {
        let chip = p.chip_us * 1e-6 * fs;
        let parts = (chip / (MAX_WINDOW as f32 * HOP as f32 + 3.0)).ceil().max(1.0) as usize;
        Plan {
            chip,
            parts,
            window: ((chip / parts as f32 / HOP as f32) as usize).clamp(1, MAX_WINDOW),
            frame: (chip * p.chips() as f32) as usize,
            overlap: (chip * (p.header.len() + 2) as f32) as usize / BINS * BINS + BINS,
        }
    }
}

/// Length of signal searched at a time. Keeps memory flat and the noise floor local.
pub(crate) const CHUNK: usize = 1 << 16;

pub fn matched(x: &[C32], fs: f32, p: &'static Protocol, cfg: &Config) -> Vec<Packet> {
    decode(x, fs, &[p], cfg).into_iter().map(|f| f.1).collect()
}

/// Try several protocols on one recording, in time order.
///
/// One protocol can lock on to part of another's packet and pass an 8-bit checksum by
/// luck, so where packets overlap only the cleanest is kept.
pub fn all(x: &[C32], fs: f32, protocols: &[&'static Protocol], cfg: &Config) -> Vec<(&'static Protocol, Packet)> {
    let mut found = decode(x, fs, protocols, cfg);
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

fn decode(x: &[C32], fs: f32, protocols: &[&'static Protocol], cfg: &Config) -> Vec<(&'static Protocol, Packet)> {
    let plans: Vec<Plan> = protocols.iter().map(|p| Plan::new(p, fs)).collect();
    let mut cand = Vec::new();
    // Sensors with similar chips share the costly part.
    let mut windows: Vec<usize> = plans.iter().map(|p| p.window).collect();
    windows.sort_unstable();
    windows.dedup();
    let most = plans.iter().map(|p| p.overlap).max().unwrap_or(0);
    for a in (0..x.len()).step_by(CHUNK) {
        let energies = energy_fast(&x[a..(a + CHUNK + most).min(x.len())], &windows);
        let mut done = vec![false; plans.len()];
        for i in 0..plans.len() {
            let (p, plan) = (protocols[i], &plans[i]);
            if done[i] || a + plan.overlap >= x.len() {
                continue;
            }
            // Some differ only in how far apart their tones are, or send the same header for
            // longer. They share the search too, from the shortest header to the longest.
            let mut alike: Vec<usize> = (i..plans.len())
                .filter(|&h| !done[h] && protocols[h].chip_us == p.chip_us)
                .filter(|&h| protocols[h].header.iter().zip(p.header).all(|(a, b)| a == b))
                .filter(|&h| a + plans[h].overlap < x.len())
                .collect();
            alike.sort_by_key(|&h| protocols[h].header.len());
            alike.iter().for_each(|&h| done[h] = true);
            let steps = |h: usize| ((CHUNK + plans[h].overlap).min(x.len() - a) / HOP + 1).saturating_sub(plan.window);
            let e = &energies[windows.iter().position(|w| *w == plan.window).unwrap()];
            let wanted: Vec<Wanted> = alike
                .iter()
                .map(|&h| Wanted { header: protocols[h].header, tone: protocols[h].deviation_hz, steps: steps(h) })
                .collect();
            search(e, &noise_floor(&e[..steps(i)]), &wanted, plan, fs, cfg, |score, m, bin, which| {
                let h = alike[which];
                // Genuine packets, even weak ones, were all above these limits by 0.05 or more.
                let need = protocols[h].min_quality - if protocols[h].deviation_hz.is_some() { 0.13 } else { 0.21 };
                if glance(e, m, bin, protocols[h], &plans[h], fs) > need {
                    cand.push(Candidate { score, protocol: h, at: a + m * HOP, bin })
                }
            });
        }
    }
    cand.sort_by(|a, b| b.score.total_cmp(&a.score));

    let mut out: Vec<(usize, usize, Packet)> = Vec::new();
    for c in cand {
        let (p, plan) = (protocols[c.protocol], &plans[c.protocol]);
        let taken = |(u, i, q): &(usize, usize, Packet)| {
            // Nothing much beats a clean packet, so what overlaps one is not worth a look.
            c.at.abs_diff(*u) < plan.frame && *i == c.protocol
                || q.quality > 0.9 && c.at < *u + plans[*i].frame && *u < c.at + plan.frame
        };
        if out.iter().any(taken) {
            continue;
        }
        let f = if c.bin > BINS / 2 { c.bin as f32 - BINS as f32 } else { c.bin as f32 } * fs / BINS as f32;
        if let Some(q) = demod(x, fs, c.at, f, plan.chip, p) {
            out.push((c.at, c.protocol, q));
        }
    }
    out.sort_by_key(|p| p.0);
    out.into_iter().map(|(_, i, q)| (protocols[i], q)).collect()
}

/// One sensor's part in a shared search.
struct Wanted {
    header: &'static [u8],
    tone: Option<f32>,
    /// How many steps of the energy belong to this stretch of signal.
    steps: usize,
}

/// Look for the header at every time and frequency.
///
/// "Right" energy is where the header says the carrier should be, "wrong" is where
/// it should not. Their difference must stand out from the noise floor and also be
/// large next to the total, which rejects strong signals of any other shape.
///
/// `wanted` all have the same chips, and each header starts with the one before it.
fn search(e: &[Row], floor: &Row, wanted: &[Wanted], plan: &Plan, fs: f32, cfg: &Config, mut found: impl FnMut(f32, usize, usize, usize)) {
    let Plan { chip, parts, .. } = *plan;
    // Time steps between tries: about a third of a chip, and never more than two for the shortest.
    let stride = ((chip / HOP as f32 * 0.42) as usize).max(2);
    let Some(longest) = wanted.last() else { return };
    let offs: Vec<(usize, u8)> = longest
        .header
        .iter()
        .enumerate()
        .flat_map(|(c, &h)| (0..parts).map(move |s| (((c as f32 + s as f32 / parts as f32) * chip / HOP as f32).round() as usize, h)))
        .collect();

    // The stronger a header is, the less noise can be blamed for a poor match. Real packets
    // reach 0.7 from a score of 10 and 0.8 from 50; most strong mistakes are near 0.5.
    let clean = |right: f32, wrong: f32, floor: f32| {
        let score = (right - wrong) / floor;
        let need = if score > 50.0 { 0.65 } else if score > 10.0 { 0.55 } else { cfg.min_contrast };
        if right - wrong > need * (right + wrong) { score } else { 0.0 }
    };
    struct Part {
        from: usize,
        to: usize,
        n_on: f32,
        n_all: f32,
        tone: Option<usize>,
        floor: Row,
        steps: usize,
    }
    let mut from = 0;
    let wanted: Vec<Part> = wanted
        .iter()
        .map(|w| {
            let to = w.header.len() * parts;
            let tone = w.tone.map(|d| (d / fs * BINS as f32).round() as usize);
            let floor = tone.map_or(*floor, |d| {
                let (high, low) = (turn(floor, d), turn(floor, BINS - d));
                std::array::from_fn(|k| high[k].max(low[k]))
            });
            let part = Part {
                from,
                to,
                n_on: offs[..to].iter().filter(|o| o.1 == 1).count() as f32,
                n_all: to as f32,
                tone,
                floor,
                steps: w.steps.saturating_sub(offs[to - 1].0).div_ceil(stride),
            };
            from = to;
            part
        })
        .collect();
    let mut scores: Vec<Vec<(f32, u8)>> = wanted.iter().map(|w| vec![(0.0, 0); w.steps]).collect();
    for i in 0..wanted.iter().map(|w| w.steps).max().unwrap_or(0) {
        let (mut on, mut off) = ([0f32; BINS], [0f32; BINS]);
        for (w, score) in wanted.iter().zip(&mut scores) {
            if i >= w.steps {
                break;
            }
            for &(o, h) in &offs[w.from..w.to] {
                let row = &e[i * stride + o];
                let acc = if h == 1 { &mut on } else { &mut off };
                for k in 0..BINS {
                    acc[k] += row[k];
                }
            }
            let mut v = [0f32; BINS];
            match w.tone {
                None => {
                    for k in 0..BINS {
                        v[k] = clean(on[k] / w.n_on, off[k] / (w.n_all - w.n_on), w.floor[k]);
                    }
                }
                Some(d) => {
                    // on[k] holds energy at k during ones, off[k] during zeros.
                    let (on_high, on_low, off_high, off_low) = (turn(&on, d), turn(&on, BINS - d), turn(&off, d), turn(&off, BINS - d));
                    for k in 0..BINS {
                        v[k] = clean((on_high[k] + off_low[k]) / w.n_all, (off_high[k] + on_low[k]) / w.n_all, w.floor[k]);
                    }
                }
            }
            let top = highest(&v);
            if top > cfg.min_score {
                score[i] = (top, v.iter().position(|&b| b == top).unwrap_or(0) as u8);
            }
        }
    }

    // Keep peaks only: one attempt per half chip, so near-duplicates don't each get a checksum guess.
    let near = ((chip / 2.0) as usize / (HOP * stride)).max(1);
    for (which, score) in scores.iter().enumerate() {
        for (i, &(v, k)) in score.iter().enumerate() {
            if v > cfg.min_score {
                let w = &score[i.saturating_sub(near)..(i + near + 1).min(score.len())];
                if w.iter().all(|o| o.0 <= v) {
                    found(v, i * stride, k as usize, which);
                }
            }
        }
    }
}

/// Fit of the whole packet for a header found at step `m`, read from energies that are already
/// there. Rough, but far cheaper than tuning in. 1 where the energies end too soon to tell.
fn glance(e: &[Row], m: usize, bin: usize, p: &Protocol, plan: &Plan, fs: f32) -> f32 {
    let step = |i: usize| (i as f32 * plan.chip / plan.parts as f32 / HOP as f32).round() as usize;
    if m + step(p.chips() * plan.parts) + 2 >= e.len() {
        return 1.0;
    }
    let (high, low) = match p.deviation_hz.map(|d| (d / fs * BINS as f32).round() as usize) {
        Some(d) => ((bin + d) % BINS, Some((bin + BINS - d) % BINS)),
        None => (bin, None),
    };
    let mut buf = [(0f32, 0f32); MAX_CHIPS];
    let out = &mut buf[..p.chips()];
    [-2i32, -1, 0, 1, 2]
        .into_iter()
        .filter_map(|shift| {
            let m = m.checked_add_signed(shift as isize)?;
            for (c, o) in out.iter_mut().enumerate() {
                *o = (0.0, 0.0);
                for s in 0..plan.parts {
                    let row = &e[m + step(c * plan.parts + s)];
                    o.0 += row[high];
                    o.1 += low.map_or(0.0, |l| row[l]);
                }
            }
            cap_spikes(out);
            Some(fit(out, p).quality())
        })
        .fold(0.0, f32::max)
}

/// The largest value, eight at a time.
fn highest(row: &Row) -> f32 {
    let mut best = [0f32; 8];
    for eight in row.chunks_exact(8) {
        for (b, &v) in best.iter_mut().zip(eight) {
            *b = if v > *b { v } else { *b };
        }
    }
    best.into_iter().fold(0.0, f32::max)
}

/// The row seen from `by` bins further up, wrapping round.
fn turn(row: &Row, by: usize) -> Row {
    let by = by % BINS;
    let mut out = [0f32; BINS];
    out[..BINS - by].copy_from_slice(&row[by..]);
    out[BINS - by..].copy_from_slice(&row[..by]);
    out
}

/// Prefix sums of the mixed-down signal: any chip's integral is one subtraction.
fn mix(x: &[C32], fs: f32, freq: f32) -> Vec<(f64, f64)> {
    const LANES: usize = 4;
    let w = -std::f64::consts::TAU * freq as f64 / fs as f64;
    let mut c: [f64; LANES] = std::array::from_fn(|i| (w * i as f64).cos());
    let mut s: [f64; LANES] = std::array::from_fn(|i| (w * i as f64).sin());
    let (ws, wc) = (w * LANES as f64).sin_cos();
    let (mut re, mut im) = (0f64, 0f64);
    let mut pre = Vec::with_capacity(x.len() + 1 + LANES);
    pre.push((0.0, 0.0));
    let mut add = |v: &[C32; LANES]| {
        let (mut r, mut q) = ([0f64; LANES], [0f64; LANES]);
        for i in 0..LANES {
            let (a, b) = (v[i].re as f64, v[i].im as f64);
            r[i] = a * c[i] - b * s[i];
            q[i] = a * s[i] + b * c[i];
            (c[i], s[i]) = (c[i] * wc - s[i] * ws, c[i] * ws + s[i] * wc);
        }
        for i in 0..LANES {
            re += r[i];
            im += q[i];
            pre.push((re, im));
        }
    };
    let mut blocks = x.chunks_exact(LANES);
    for b in &mut blocks {
        add(b.try_into().unwrap());
    }
    let mut rest = [C32 { re: 0.0, im: 0.0 }; LANES];
    rest[..blocks.remainder().len()].copy_from_slice(blocks.remainder());
    add(&rest);
    pre.truncate(x.len() + 1);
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
    fn quality(&self) -> f32 {
        Fit { right: self.right, wrong: self.wrong }.quality()
    }
}

/// Most chips in any packet.
const MAX_CHIPS: usize = 512;

/// Ignition and switching noise comes in spikes far stronger than any signal. Capped, a few of
/// them cannot pass for a whole packet.
fn cap_spikes(energies: &mut [(f32, f32)]) {
    let mut level = [0f32; MAX_CHIPS];
    for (l, e) in level.iter_mut().zip(energies.iter()) {
        *l = e.0 + e.1;
    }
    let cap = 2.0 * *level[..energies.len()].select_nth_unstable_by(energies.len() * 3 / 4, f32::total_cmp).1;
    for e in energies.iter_mut() {
        *e = (e.0.min(cap), e.1.min(cap));
    }
}

/// Energy in every chip for one alignment. `None` past the end of the signal.
fn chips<'a>(m: &Mixed, start: f32, len: f32, p: &Protocol, buf: &'a mut [(f32, f32); MAX_CHIPS]) -> Option<&'a [(f32, f32)]> {
    let n = p.chips();
    let edge = |i: usize| (start + i as f32 * len + 0.5) as usize;
    if edge(n) >= m.high.len() {
        return None;
    }
    let d = |a: (f64, f64), b: (f64, f64)| ((b.0 - a.0) * (b.0 - a.0) + (b.1 - a.1) * (b.1 - a.1)) as f32;
    let out = &mut buf[..n];
    let mut a = edge(0);
    for (i, e) in out.iter_mut().enumerate() {
        let b = edge(i + 1);
        *e = (d(m.high[a], m.high[b]), m.low.as_ref().map_or(0.0, |l| d(l[a], l[b])));
        a = b;
    }
    cap_spikes(out);
    Some(out)
}

fn is_one(sym: &[(f32, f32)], p: &Protocol) -> bool {
    // Amplitudes, not energies: a long pulse's middle chip is judged against half its
    // level, and squaring would make the strong side of that line the noisy one.
    match p.weights {
        // Where two are compared, squaring changes nothing.
        [1.0, -1.0] if p.deviation_hz.is_none() => sym[0].0 > sym[1].0,
        [1.0] => sym[0].0 > sym[0].1,
        w => sym.iter().zip(w).map(|(e, w)| w * (e.0.sqrt() - e.1.sqrt())).sum::<f32>() > 0.0,
    }
}

/// How well a packet fits one alignment: mean energy where the decided chips say the carrier
/// is, and where it is not.
#[derive(Clone, Copy)]
struct Fit {
    right: f32,
    wrong: f32,
}

impl Fit {
    const NONE: Fit = Fit { right: 0.0, wrong: f32::MAX };
    fn gap(&self) -> f32 {
        self.right - self.wrong
    }
    fn quality(&self) -> f32 {
        self.gap() / (self.right + self.wrong).max(1e-20)
    }
}

fn fit(energies: &[(f32, f32)], p: &Protocol) -> Fit {
    // Totals over the chips that should be on, and those that should be off.
    let (mut on, mut off, mut n_on, mut n_off) = ((0f32, 0f32), (0f32, 0f32), 0u32, 0u32);
    let mut count = |pattern: &[u8], e: &[(f32, f32)]| {
        for (&c, e) in pattern.iter().zip(e) {
            if c == 1 {
                on = (on.0 + e.0, on.1 + e.1);
                n_on += 1;
            } else {
                off = (off.0 + e.0, off.1 + e.1);
                n_off += 1;
            }
        }
    };
    let (head, data) = energies.split_at(p.header.len());
    count(p.header, head);
    for sym in data.chunks_exact(p.zero.len()) {
        count(if is_one(sym, p) { p.one } else { p.zero }, sym);
    }
    if p.deviation_hz.is_some() {
        let n = (n_on + n_off) as f32;
        Fit { right: (on.0 + off.1) / n, wrong: (on.1 + off.0) / n }
    } else {
        Fit { right: on.0 / n_on as f32, wrong: off.0 / n_off as f32 }
    }
}

/// How many of the bits known in advance are not as they should be?
fn wrong_bits(energies: &[(f32, f32)], p: &Protocol) -> usize {
    let data = energies[p.header.len()..].chunks_exact(p.zero.len());
    data.zip(p.known).filter(|(sym, &bit)| is_one(sym, p) as u8 != bit).count()
}

/// Decide every data bit, and look at the packet more closely.
fn slice(energies: &[(f32, f32)], p: &Protocol) -> Sliced {
    let fsk = p.deviation_hz.is_some();
    let Fit { right, wrong } = fit(energies, p);
    // Sensors that differ only in how long the header is fit each other's packets well.
    const LEAD: usize = 8;
    let on: Vec<f32> = p.header.iter().zip(energies.iter()).filter(|(&c, _)| c == 1).take(2 * LEAD).map(|(_, e)| e.0).collect();
    let led = fsk || on.len() < 2 * LEAD || on[..LEAD].iter().sum::<f32>() > 0.4 * on[LEAD..].iter().sum::<f32>();
    let bits: Vec<u8> = energies[p.header.len()..].chunks_exact(p.zero.len()).map(|sym| is_one(sym, p) as u8).collect();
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
    Sliced { bits, right, wrong, steady, worst, led }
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

/// All the power on the air, at a level that a few spikes cannot move. A far stronger signal on
/// another frequency leaks into every chip of a packet and can spell out anything.
fn on_air(x: &[C32]) -> f32 {
    let mut power: Vec<f32> = x.iter().map(|c| c.power()).collect();
    let upper = power.len() * 3 / 4;
    power.select_nth_unstable_by(upper, f32::total_cmp).1.max(1e-20)
}

/// Refine frequency, start and chip length on the whole frame, then slice once.
/// Only the single best alignment gets a checksum test.
fn demod(x: &[C32], fs: f32, t: usize, f: f32, chip: f32, p: &Protocol) -> Option<Packet> {
    let pad = (chip * (1.0 + p.slip as f32 * p.zero.len() as f32)) as usize + 8;
    let a = t.saturating_sub(pad);
    let b = (t + (chip * 1.02 * p.chips() as f32) as usize + 2 * pad).min(x.len());
    let step = fs / BINS as f32 / 4.0;
    let base = (t - a) as f32;
    let mut buf = [(0f32, 0f32); MAX_CHIPS];

    let mut first_buf = [(0f32, 0f32); MAX_CHIPS];
    let hop = (chip / 8.0).min(4.0);
    let mut try_freq = |df: i32| {
        let freq = f + df as f32 * step;
        let m = Mixed::new(&x[a..b], fs, freq, p);
        let best = (-3..=3)
            .filter_map(|ds| chips(&m, base + ds as f32 * hop, chip, p, &mut buf).map(|e| fit(e, p)))
            .max_by(|a, b| a.gap().total_cmp(&b.gap()))
            .unwrap_or(Fit::NONE);
        (best, m, freq)
    };
    let mid = try_freq(0);
    // Most candidates are noise, and noise rarely gets past this.
    if mid.0.quality() < 0.75 * p.min_quality {
        return None;
    }
    // Nor does leakage from a stronger signal, which would cost much more to refine. Until the
    // frequency is right a packet with long chips can look weak too, so its limit is a loose one.
    let all = on_air(&x[a..b]) * chip * chip;
    if mid.0.right < if chip < 32.0 { 0.04 } else { 0.005 } * all {
        return None;
    }
    // Before fine-tuning, half of the bits known in advance may still be wrong.
    if !p.known.is_empty() {
        let first = (-3..=3)
            .filter_map(|ds| chips(&mid.1, base + ds as f32 * hop, chip, p, &mut first_buf).map(|e| (fit(e, p).gap(), wrong_bits(e, p))))
            .max_by(|a, b| a.0.total_cmp(&b.0));
        if first.is_none_or(|(_, n)| n > p.known.len() / 2) {
            return None;
        }
    }
    let (near, m, freq) = [-2, -1, 1, 2].into_iter().map(&mut try_freq).fold(mid, |a, b| if b.0.gap() > a.0.gap() { b } else { a });
    if near.right < 0.05 * all {
        return None;
    }

    // Coarse then fine timing. Chip-length steps shrink with frame length, so that the
    // last chip never moves by more than about half a chip.
    let fine = 0.35 / p.chips() as f32;
    let mut best = (Fit::NONE, base, 0f32);
    for (n_start, d_start, n_len, d_len) in [(4, hop, (0.015 / (2.0 * fine)).ceil() as i32, 2.0 * fine), (1, hop / 2.0, 1, fine)] {
        let (start0, stretch0) = (best.1, best.2);
        for dl in -n_len..=n_len {
            let stretch = stretch0 + dl as f32 * d_len;
            for ds in -n_start..=n_start {
                let start = start0 + ds as f32 * d_start;
                if start < 0.0 {
                    continue;
                }
                if let Some(s) = chips(&m, start, chip * (1.0 + stretch), p, &mut buf).map(|e| fit(e, p)) {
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
    let (_, start) = (-slip..=slip)
        .map(|n| start + n as f32 * bit)
        .filter(|&start| start >= 0.0)
        .filter_map(|start| Some((fit(chips(&m, start, chip * (1.0 + stretch), p, &mut buf)?, p), start)))
        .max_by(|a, b| a.0.gap().total_cmp(&b.0.gap()))?;
    let s = slice(chips(&m, start, chip * (1.0 + stretch), p, &mut buf)?, p);
    let data = pack(&s.bits);
    let end = (start + p.chips() as f32 * chip) as usize;
    let share = s.right / (chip * chip) / on_air(&x[a + start as usize..(a + end).min(b)]);
    // Two sensors can send back to back, and then the quality speaks for itself.
    if p.alone && s.quality() < 0.98 && !alone(x, fs, a + start as usize, a + end, freq, chip, &s) {
        return None;
    }
    ((0.12..1.6).contains(&share) && s.quality() >= p.min_quality && s.whole() && s.led && (p.check)(&data)).then(|| Packet {
        time_s: (a as f64 + start as f64) / fs as f64,
        freq_hz: freq,
        chip: chip * (1.0 + stretch),
        quality: s.quality(),
        data,
    })
}
