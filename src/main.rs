use halfbit::{analyze, classify::Modulation, cluster::Cluster, iq, pulses::Keying};
use std::{path::Path, process::exit};

const USAGE: &str = "usage: halfbit analyze FILE [-s RATE] [--json]
FILE is .cu8 or .cs16. RATE is in samples per second and defaults to 250000.";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [cmd, file, rest @ ..] = &args[..] else {
        eprintln!("{USAGE}");
        exit(2)
    };
    if cmd != "analyze" {
        eprintln!("{USAGE}");
        exit(2)
    }
    let fs = match rest.iter().position(|a| a == "-s") {
        None => 250_000.0,
        Some(i) => rest.get(i + 1).and_then(|v| v.parse().ok()).filter(|&v| v > 0.0).unwrap_or_else(|| {
            eprintln!("-s needs a sample rate");
            exit(2)
        }),
    };
    let x = iq::load(Path::new(file)).unwrap_or_else(|e| {
        eprintln!("{file}: {e}");
        exit(1)
    });
    report(&x, fs, rest.iter().any(|a| a == "--json"));
}

fn report(x: &[iq::C32], fs: f32, json: bool) {
    let us = 1e6 / fs;
    for r in analyze::analyze(x, fs) {
        let (short, long, reset) = (r.short * us, r.long * us, r.reset * us * 1.5 + r.short * us * 3.0);
        let keying = if r.keying == Keying::Fsk { "FSK" } else { "OOK" };
        let (code, long_out) = match r.modulation {
            Modulation::Manchester => ("MC_ZEROBIT", 0.0),
            Modulation::Pwm => ("PWM", long),
            Modulation::Ppm => ("PPM", long),
            Modulation::Nrz | Modulation::Rz => ("PCM", long),
            Modulation::Unknown => ("", 0.0),
        };
        if json {
            println!(
                "{{\"start\":{:.6},\"end\":{:.6},\"keying\":\"{keying}\",\"modulation\":\"{:?}\",\"code\":\"{code}\",\"short_us\":{short:.1},\"long_us\":{long:.1},\"fit\":{:.3},\"carrier_hz\":{:.0},\"deviation_hz\":{:.0}}}",
                r.start as f32 / fs, r.end as f32 / fs, r.modulation, r.fit, r.carrier_hz, r.deviation_hz
            );
            continue;
        }
        if r.modulation == Modulation::Unknown && r.pulses.iter().map(|c| c.count).sum::<usize>() < 6 {
            continue;
        }
        println!("{keying} burst at {:.4} s, {:.2} ms long", r.start as f32 / fs, (r.end - r.start) as f32 * us / 1e3);
        if r.keying == Keying::Fsk {
            println!("  centre {:+.1} kHz, deviation {:.1} kHz", r.carrier_hz / 1e3, r.deviation_hz / 1e3);
        } else {
            println!("  carrier {:+.2} kHz", r.carrier_hz / 1e3);
        }
        let show = |c: &[Cluster]| c.iter().map(|c| format!("{:.0} us x{}", c.mean * us, c.count)).collect::<Vec<_>>().join(", ");
        println!("  pulses: {}\n  gaps:   {}", show(&r.pulses), show(&r.gaps));
        if r.modulation == Modulation::Unknown {
            println!("  modulation: not recognised");
            continue;
        }
        println!("  modulation: {:?}, short {short:.1} us, long {long:.1} us, fit {:.0}%", r.modulation, r.fit * 100.0);
        if let Some(s) = r.sync_units {
            println!("  sync pulse: {s} x short");
        }
        let hex: String = r.bits.chunks(4).map(|c| format!("{:x}", c.iter().fold(0, |a, b| a << 1 | b) << (4 - c.len()))).collect();
        println!("  first packet: {{{}}}{hex}", r.bits.len());
        println!("  rtl_433 -X 'n=name,m={keying}_{code},s={short:.0},l={long_out:.0},r={reset:.0}'");
    }
}
