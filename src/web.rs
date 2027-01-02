//! Calls for the browser. Text comes back as JSON, with its address and length packed in one number.

use crate::{analyze, classify::Modulation, decode, fields, iq, protocol, pulses::Keying};
use std::fmt::Write;

#[no_mangle]
pub extern "C" fn reserve(len: usize) -> *mut u8 {
    Box::leak(vec![0u8; len].into_boxed_slice()).as_mut_ptr()
}

/// # Safety
/// `at` and `len` must be from `reserve`, or from text that has been read.
#[no_mangle]
pub unsafe extern "C" fn release(at: *mut u8, len: usize) {
    drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(at, len)));
}

fn give(s: String) -> u64 {
    let b = Box::leak(s.into_bytes().into_boxed_slice());
    (b.as_ptr() as u64) << 32 | b.len() as u64
}

#[no_mangle]
pub extern "C" fn sensors() -> u64 {
    give(format!("[{}]", protocol::ALL.iter().map(|p| format!("\"{}\"", p.name)).collect::<Vec<_>>().join(",")))
}

/// # Safety
/// `at` must hold `len` bytes of 8-bit IQ.
#[no_mangle]
pub unsafe extern "C" fn packets(at: *const u8, len: usize) -> u64 {
    let x = iq::Format::Cu8.read(std::slice::from_raw_parts(at, len));
    let mut out = Vec::new();
    for (p, q) in decode::all(&x, 250_000.0, &protocol::ALL, &Default::default()) {
        let bits: String = (0..p.bits).map(|i| char::from(b'0' + (q.data[i / 8] >> (7 - i % 8) & 1))).collect();
        let hex: String = q.data.iter().map(|b| format!("{b:02x}")).collect();
        let values: Vec<_> = fields::fields(p, &q.data)
            .iter()
            .map(|f| format!("{{\"name\":\"{}\",\"from\":{},\"len\":{},\"text\":\"{}\"}}", f.name, f.from, f.len, f.text))
            .collect();
        out.push(format!(
            "{{\"time\":{:.6},\"sensor\":\"{}\",\"freq\":{:.0},\"quality\":{:.3},\"chip\":{:.4},\"header\":{},\"per_bit\":{},\"deviation\":{},\"bits\":\"{bits}\",\"hex\":\"{hex}\",\"fields\":[{}]}}",
            q.time_s, p.name, q.freq_hz, q.quality, q.chip, p.header.len(), p.zero.len(), p.deviation_hz.unwrap_or(0.0), values.join(",")
        ));
    }
    give(format!("[{}]", out.join(",")))
}

/// # Safety
/// `at` must hold `len` bytes of 8-bit IQ.
#[no_mangle]
pub unsafe extern "C" fn bursts(at: *const u8, len: usize, rate: f32) -> u64 {
    let x = iq::Format::Cu8.read(std::slice::from_raw_parts(at, len));
    let us = 1e6 / rate;
    let mut out = String::from("[");
    for r in analyze::analyze(&x, rate) {
        let code = match r.modulation {
            Modulation::Manchester => "MC_ZEROBIT",
            Modulation::Pwm => "PWM",
            Modulation::Ppm => "PPM",
            Modulation::Nrz | Modulation::Rz => "PCM",
            Modulation::Unknown => "",
        };
        let widths = |c: &[crate::cluster::Cluster]| c.iter().map(|c| format!("[{:.0},{}]", c.mean * us, c.count)).collect::<Vec<_>>().join(",");
        let bits: String = r.bits.iter().map(|b| char::from(b'0' + b)).collect();
        write!(
            out,
            "{}{{\"start\":{:.6},\"end\":{:.6},\"keying\":\"{}\",\"modulation\":\"{:?}\",\"code\":\"{code}\",\"short\":{:.1},\"long\":{:.1},\"reset\":{:.0},\"fit\":{:.3},\"freq\":{:.0},\"deviation\":{:.0},\"pulses\":[{}],\"gaps\":[{}],\"bits\":\"{bits}\"}}",
            if out.len() > 1 { "," } else { "" },
            r.start as f32 / rate, r.end as f32 / rate, if r.keying == Keying::Fsk { "FSK" } else { "OOK" }, r.modulation,
            r.short * us, r.long * us, r.reset * us * 1.5 + r.short * us * 3.0, r.fit, r.carrier_hz, r.deviation_hz, widths(&r.pulses), widths(&r.gaps)
        )
        .unwrap();
    }
    out.push(']');
    give(out)
}
