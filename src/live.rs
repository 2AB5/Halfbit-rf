use crate::{
    analyze::{analyze_burst, Report},
    iq::C32,
    pulses::{find_bursts_above, noise_power, trim},
};
use std::{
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
