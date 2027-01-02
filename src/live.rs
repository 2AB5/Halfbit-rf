use crate::{
    analyze::{analyze_burst, Report},
    decode::{self, Packet, CHUNK},
    iq::C32,
    protocol::{self, Protocol},
    pulses::{find_bursts_above, noise_power, trim},
    resample::Resampler,
};
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    net::TcpStream,
};

/// Bursts closer together than this belong to one group.
const RESET_US: f32 = 12_000.0;
/// Longest group to wait for, in seconds.
const LONGEST: f32 = 3.0;

/// Analyses samples as they arrive, reporting each burst once it is over.
pub struct Live {
    fs: f32,
    held: Vec<C32>,
    /// Stream position of `held[0]`.
    offset: u64,
    /// Samples since the last search.
    fresh: usize,
    /// Noise power so far. It may fall at once but only rises slowly: a transmission that
    /// fills everything held would otherwise pass for noise.
    noise: f32,
}

impl Live {
    pub fn new(fs: f32) -> Live {
        Live { fs, held: Vec::new(), offset: 0, fresh: 0, noise: f32::MAX }
    }

    /// Take samples without searching them yet.
    pub(crate) fn hold(&mut self, x: &[C32]) {
        self.held.extend_from_slice(x);
        self.fresh += x.len();
    }

    /// Returns finished bursts with their start time in seconds.
    pub fn push(&mut self, x: &[C32]) -> Vec<(f64, Report)> {
        self.hold(x);
        if (self.fresh as f32) < self.fs * 0.2 {
            return Vec::new();
        }
        self.search(false)
    }

    /// Report whatever is left when the stream ends.
    pub fn finish(&mut self) -> Vec<(f64, Report)> {
        self.search(true)
    }

    fn search(&mut self, last: bool) -> Vec<(f64, Report)> {
        self.fresh = 0;
        let quiet = (self.fs * RESET_US * 1e-6) as usize;
        let len = self.held.len();
        let full = len as f32 > self.fs * LONGEST;
        let mut keep = len.saturating_sub(2 * quiet);
        let mut out = Vec::new();
        self.noise = noise_power(&self.held, self.fs).min(self.noise * 1.05);
        for b in find_bursts_above(&self.held, self.fs, RESET_US, self.noise) {
            if b.snr_db() < 7.5 {
                continue;
            }
            let Some(b) = trim(&self.held, &b, self.fs) else { continue };
            if b.end + quiet > len && !last && !full {
                keep = keep.min(b.start.saturating_sub(quiet));
                break;
            }
            keep = keep.max(b.end);
            if let Some(r) = analyze_burst(&self.held, &b, self.fs) {
                out.push(((self.offset + r.start as u64) as f64 / self.fs as f64, r));
            }
        }
        self.held.drain(..keep);
        self.offset += keep as u64;
        out
    }
}

/// Decodes samples as they arrive.
struct Decoder {
    held: Vec<C32>,
    /// Stream position of `held[0]`, always a whole number of chunks.
    offset: usize,
    /// Packets starting before this have been reported.
    done: usize,
    /// Longest packet in samples, rounded up to chunks.
    tail: usize,
}

/// Chunks searched at a time.
const STEP: usize = 4 * CHUNK;

impl Decoder {
    fn new() -> Decoder {
        let longest = protocol::ALL.iter().map(|p| p.chips() as f32 * p.chip_us).fold(0.0, f32::max);
        let tail = ((longest * 1e-6 * decode::RATE as f32) as usize).next_multiple_of(CHUNK);
        Decoder { held: Vec::new(), offset: 0, done: 0, tail: tail + CHUNK }
    }

    fn push(&mut self, x: &[C32], out: &mut Vec<(&'static Protocol, Packet)>) {
        self.held.extend_from_slice(x);
        while self.offset + self.held.len() >= self.done + STEP + self.tail {
            self.search(self.done + STEP, out);
        }
    }

    fn finish(&mut self, out: &mut Vec<(&'static Protocol, Packet)>) {
        self.search(usize::MAX, out);
    }

    /// Report packets that start before `until`, keeping a chunk of what came before them.
    fn search(&mut self, until: usize, out: &mut Vec<(&'static Protocol, Packet)>) {
        let fs = decode::RATE as f32;
        let end = until.saturating_add(self.tail).min(self.offset + self.held.len());
        for (p, mut q) in decode::all(&self.held[..end - self.offset], fs, &protocol::ALL, &Default::default()) {
            let at = (q.time_s * fs as f64) as usize + self.offset;
            q.time_s += self.offset as f64 / fs as f64;
            if (self.done..until).contains(&at) {
                out.push((p, q));
            }
        }
        self.done = until;
        let keep = until.saturating_sub(CHUNK).clamp(self.offset, end);
        self.held.drain(..keep - self.offset);
        self.offset = keep;
    }
}

pub enum Event {
    Packet(&'static Protocol, Packet),
    /// A signal that no decoder recognised, with its start time in seconds.
    Signal(f64, Report),
}

/// Takes samples at any rate from `decode::RATE` up, and reports packets and unknown signals.
pub struct Receiver {
    resampler: Option<Resampler>,
    live: Live,
    decoder: Decoder,
    /// Signals the decoder has not reached yet.
    waiting: VecDeque<(f64, Report)>,
    /// Start and end of recent packets, in seconds.
    recent: VecDeque<(f64, f64)>,
}

impl Receiver {
    pub fn new(rate: u64) -> Receiver {
        Receiver {
            resampler: (rate != decode::RATE).then(|| Resampler::new(rate, decode::RATE)),
            live: Live::new(decode::RATE as f32),
            decoder: Decoder::new(),
            waiting: VecDeque::new(),
            recent: VecDeque::new(),
        }
    }

    pub fn push(&mut self, x: &[C32]) -> Vec<Event> {
        let lowered = self.resampler.as_mut().map(|r| r.push(x));
        let x = lowered.as_deref().unwrap_or(x);
        let mut packets = Vec::new();
        self.waiting.extend(self.live.push(x));
        self.decoder.push(x, &mut packets);
        self.sort(packets)
    }

    pub fn finish(&mut self) -> Vec<Event> {
        let mut packets = Vec::new();
        if let Some(r) = &mut self.resampler {
            let rest = r.finish();
            self.waiting.extend(self.live.push(&rest));
            self.decoder.push(&rest, &mut packets);
        }
        self.waiting.extend(self.live.finish());
        self.decoder.finish(&mut packets);
        self.sort(packets)
    }

    fn sort(&mut self, packets: Vec<(&'static Protocol, Packet)>) -> Vec<Event> {
        let fs = decode::RATE as f64;
        let done = self.decoder.done as f64 / fs;
        let mut out = Vec::new();
        for (p, q) in packets {
            self.recent.push_back((q.time_s, q.time_s + p.chips() as f64 * p.chip_us as f64 * 1e-6));
            out.push((q.time_s, Event::Packet(p, q)));
        }
        let over = |t: f64, r: &Report| t + (r.end - r.start) as f64 / fs;
        while self.waiting.front().is_some_and(|(t, r)| over(*t, r) < done) {
            let (t, r) = self.waiting.pop_front().unwrap();
            if !self.recent.iter().any(|&(a, b)| t < b && a < over(t, &r)) {
                out.push((t, Event::Signal(t, r)));
            }
        }
        while self.recent.front().is_some_and(|&(_, b)| b + 4.0 * (LONGEST as f64) < done) {
            self.recent.pop_front();
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.into_iter().map(|e| e.1).collect()
    }
}

/// Settings for a dongle shared by rtl_tcp.
pub struct Tuning {
    pub freq_hz: u32,
    pub rate: u32,
    /// Tenths of a dB. `None` leaves automatic gain on.
    pub gain: Option<u32>,
}

pub fn connect(address: &str, t: &Tuning) -> io::Result<TcpStream> {
    let mut s = TcpStream::connect(address)?;
    let mut header = [0u8; 12];
    s.read_exact(&mut header)?;
    if &header[..4] != b"RTL0" {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "not an rtl_tcp server"));
    }
    let mut set = |command: u8, value: u32| {
        let mut m = [command, 0, 0, 0, 0];
        m[1..].copy_from_slice(&value.to_be_bytes());
        s.write_all(&m)
    };
    set(0x02, t.rate)?;
    set(0x01, t.freq_hz)?;
    set(0x03, t.gain.is_some() as u32)?;
    if let Some(g) = t.gain {
        set(0x04, g)?;
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{analyze::analyze, classify::Modulation};

    #[test]
    fn a_loud_start_does_not_split_a_burst() {
        let fs = 250_000.0;
        let x: Vec<C32> = (0..150_000)
            .map(|n| {
                let c = (n as f32 / fs - 0.05) / 300e-6;
                let on = (0.0..1500.0).contains(&c) && (c as u32 / 2 * 7 % 5 < 2) == (c as u32 % 2 == 0);
                let a = if !on { 0.004 } else if c < 100.0 { 1.0 } else { 0.42 };
                let (s, k) = (0.7 * n as f32).sin_cos();
                C32 { re: a * k, im: a * s }
            })
            .collect();
        let mut live = Live::new(fs);
        let mut got: Vec<_> = x.chunks(5000).flat_map(|c| live.push(c)).collect();
        got.extend(live.finish());
        assert_eq!(got.len(), 1);
        let ms = (got[0].1.end - got[0].1.start) as f32 / fs * 1e3;
        assert!((ms - 450.0).abs() < 2.0, "{ms} ms");
    }

    #[test]
    fn a_carrier_longer_than_the_search_is_not_noise() {
        let fs = 250_000.0;
        // 0.7 s of FSK, constant in power, after 0.5 s of quiet.
        let mut phase = 0f32;
        let x: Vec<C32> = (0..400_000u32)
            .map(|n| {
                let on = (125_000..300_000).contains(&n);
                let bit = 0x9A3C_51E6_u32 >> (n / 125 % 32) & 1 == 1;
                phase = (phase + if bit { 0.08 } else { -0.08 }).fract();
                let (s, k) = (std::f32::consts::TAU * phase).sin_cos();
                let a = if on { 0.4 } else { 0.004 };
                C32 { re: a * k, im: a * s }
            })
            .collect();
        let mut live = Live::new(fs);
        let mut got: Vec<_> = x.chunks(16_384).flat_map(|c| live.push(c)).collect();
        got.extend(live.finish());
        assert_eq!(got.len(), 1);
        assert!((got[0].0 - 0.5).abs() < 2e-3);
    }

    #[test]
    fn sets_up_rtl_tcp() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = server.local_addr().unwrap().to_string();
        let dongle = std::thread::spawn(move || {
            let (mut s, _) = server.accept().unwrap();
            s.write_all(b"RTL0\0\0\0\x05\0\0\0\x1d").unwrap();
            let mut got = [0u8; 20];
            s.read_exact(&mut got).unwrap();
            got
        });
        connect(&address, &Tuning { freq_hz: 433_920_000, rate: 250_000, gain: Some(439) }).unwrap();
        let got = dongle.join().unwrap();
        let commands: Vec<_> = got.chunks(5).map(|c| (c[0], u32::from_be_bytes(c[1..].try_into().unwrap()))).collect();
        assert_eq!(commands, [(2, 250_000), (1, 433_920_000), (3, 1), (4, 439)]);
    }

    #[test]
    fn matches_whole_file_analysis_for_any_chunk_size() {
        let fs = 250_000.0;
        let mut seed = 5u32;
        let mut x = Vec::new();
        for n in 0..500_000u32 {
            let t = n as f32 / fs - 0.31;
            // A 17 ms Manchester frame every half second.
            let c = t.rem_euclid(0.5) / 122e-6;
            let on = t > 0.0 && c < 138.0 && {
                let bit = 0x9A3C_51E6_u32 >> (c as u32 / 2 % 32) & 1 == 1;
                (c < 4.0) || (bit == (c as u32 % 2 == 0))
            };
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = 0.04 * ((seed >> 8) as f32 / 16_777_216.0 - 0.5);
            let (s, k) = (std::f32::consts::TAU * (0.12 * n as f32).fract()).sin_cos();
            let a = if on { 0.4 } else { 0.0 };
            x.push(C32 { re: a * k + noise, im: a * s - noise });
        }
        let whole = analyze(&x, fs);
        assert_eq!(whole.len(), 4);
        for size in [1000, 16_384, 77_777] {
            let mut live = Live::new(fs);
            let mut got: Vec<_> = x.chunks(size).flat_map(|c| live.push(c)).collect();
            got.extend(live.finish());
            assert_eq!(got.len(), whole.len(), "chunks of {size}");
            for ((t, g), w) in got.iter().zip(&whole) {
                assert_eq!(g.modulation, Modulation::Manchester);
                assert!((t - w.start as f64 / fs as f64).abs() < 1e-4);
                assert!((g.short - w.short).abs() < 0.2);
            }
        }
    }
}
