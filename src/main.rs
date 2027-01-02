use halfbit::{analyze, analyze::Report, classify::Modulation, cluster::Cluster, decode, fields, iq, live, protocol, pulses::Keying, resample};
use std::{
    io::{self, Read},
    path::Path,
    process::exit,
};

const USAGE: &str = "usage:
  halfbit analyze FILE [-s RATE] [--json]
  halfbit decode FILE [-s RATE] [-p SENSOR]
  halfbit live [-s RATE] [-i FORMAT] [-f HZ] [-g DB] [--tcp HOST:PORT] [--json]

analyze shows the modulation and timing of each signal in a recording.
decode finds sensor packets in a recording.
live does both, from standard input or from an rtl_tcp server with --tcp.

Recordings are .cu8, .cs8, .cs16 or .cf32 files.
decode and live lower the rate to 250000 and use the middle of the band.

  -s  samples per second (default 250000)
  -i  format on standard input: cu8, cs8, cs16 or cf32 (default cu8)
  -p  one type of sensor (default: all)
  -f  frequency for --tcp (default 433920000)
  -g  gain in dB for --tcp (default: automatic)";

fn usage() -> ! {
    let sensors: Vec<_> = protocol::ALL.iter().map(|p| p.name).collect();
    eprintln!("{USAGE}\n\nsensors: {}", sensors.join(", "));
    exit(2)
}

fn fail(what: &str, e: io::Error) -> ! {
    eprintln!("{what}: {e}");
    exit(1)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let text = |name: &str| args.iter().position(|a| a == name).map(|i| args.get(i + 1).cloned().unwrap_or_else(|| usage()));
    let number = |name: &str| text(name).map(|v| v.parse::<f64>().ok().filter(|&v| v >= 0.0).unwrap_or_else(|| usage()));
    let json = args.iter().any(|a| a == "--json");
    let rate = number("-s").unwrap_or(250_000.0);
    if rate < 1000.0 {
        usage()
    }
    let fs = rate as f32;
    match args.first().map(String::as_str) {
        Some("analyze") => {
            let file = args.get(1).unwrap_or_else(|| usage());
            let x = iq::load(Path::new(file)).unwrap_or_else(|e| fail(file, e));
            for r in analyze::analyze(&x, fs) {
                show(&r, r.start as f64 / rate, fs, json);
            }
        }
        Some("decode") => {
            let file = args.get(1).unwrap_or_else(|| usage());
            high_enough(rate);
            let wanted = text("-p");
            let chosen: Vec<_> = protocol::ALL.into_iter().filter(|p| wanted.as_ref().is_none_or(|w| w == p.name)).collect();
            if chosen.is_empty() {
                usage()
            }
            let x = iq::load(Path::new(file)).unwrap_or_else(|e| fail(file, e));
            let x = if rate as u64 == decode::RATE { x } else { resample::resample(&x, rate as u64, decode::RATE) };
            for (p, q) in decode::all(&x, decode::RATE as f32, &chosen, &Default::default()) {
                packet_json(p, &q);
            }
        }
        Some("live") => {
            high_enough(rate);
            let named = text("-i").map(|n| iq::Format::named(&n).unwrap_or_else(|| usage()));
            let source: Box<dyn Read> = match text("--tcp") {
                None => Box::new(io::stdin().lock()),
                Some(address) => {
                    let t = live::Tuning {
                        freq_hz: number("-f").unwrap_or(433.92e6) as u32,
                        rate: rate as u32,
                        gain: number("-g").map(|g| (g * 10.0).round() as u32),
                    };
                    Box::new(live::connect(&address, &t).unwrap_or_else(|e| fail(&address, e)))
                }
            };
            listen(source, rate as u64, named.unwrap_or(iq::Format::Cu8), json);
        }
        _ => usage(),
    }
}

fn high_enough(rate: f64) {
    if rate < decode::RATE as f64 {
        eprintln!("decoding needs at least {} samples per second", decode::RATE);
        exit(2)
    }
}

fn listen(mut source: Box<dyn Read>, rate: u64, format: iq::Format, json: bool) {
    let mut receiver = live::Receiver::new(rate);
    let mut raw = vec![0u8; 1 << 16];
    let mut have = 0;
    let report = |events: Vec<live::Event>| {
        for e in events {
            match e {
                live::Event::Packet(p, q) if json => packet_json(p, &q),
                live::Event::Packet(p, q) => {
                    let values: Vec<_> = fields::fields(p, &q.data).iter().map(|f| format!("{} {}", f.name.to_lowercase(), f.text)).collect();
                    println!("{} at {:.4} s: {}", p.name, q.time_s, values.join(", "));
                }
                live::Event::Signal(t, r) => show(&r, t, decode::RATE as f32, json),
            }
        }
    };
    loop {
        match source.read(&mut raw[have..]) {
            Ok(0) => break,
            Ok(n) => have += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => fail("input", e),
        }
        // Reads can end halfway through a sample.
        let whole = have - have % format.size();
        report(receiver.push(&format.read(&raw[..whole])));
        raw.copy_within(whole..have, 0);
        have -= whole;
    }
    report(receiver.finish());
}

fn packet_json(p: &protocol::Protocol, q: &decode::Packet) {
    let hex: String = q.data.iter().map(|b| format!("{b:02x}")).collect();
    let values: String = fields::fields(p, &q.data).iter().map(|f| format!(",\"{}\":\"{}\"", f.name.to_lowercase().replace(' ', "_"), f.text)).collect();
    println!(
        "{{\"time\":{:.6},\"protocol\":\"{}\",\"freq_offset_hz\":{:.0},\"quality\":{:.3},\"data\":\"{hex}\"{values}}}",
        q.time_s, p.name, q.freq_hz, q.quality
    );
}

fn show(r: &Report, time: f64, fs: f32, json: bool) {
    let us = 1e6 / fs;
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
            time, time + (r.end - r.start) as f64 / fs as f64, r.modulation, r.fit, r.carrier_hz, r.deviation_hz
        );
        return;
    }
    if r.modulation == Modulation::Unknown && r.pulses.iter().map(|c| c.count).sum::<usize>() < 6 {
        return;
    }
    println!("{keying} burst at {:.4} s, {:.2} ms long", time, (r.end - r.start) as f32 * us / 1e3);
    if r.keying == Keying::Fsk {
        println!("  centre {:+.1} kHz, deviation {:.1} kHz", r.carrier_hz / 1e3, r.deviation_hz / 1e3);
    } else {
        println!("  carrier {:+.2} kHz", r.carrier_hz / 1e3);
    }
    let widths = |c: &[Cluster]| c.iter().map(|c| format!("{:.0} us x{}", c.mean * us, c.count)).collect::<Vec<_>>().join(", ");
    println!("  pulses: {}\n  gaps:   {}", widths(&r.pulses), widths(&r.gaps));
    if r.modulation == Modulation::Unknown {
        println!("  modulation: not recognised");
        return;
    }
    println!("  modulation: {:?}, short {short:.1} us, long {long:.1} us, fit {:.0}%", r.modulation, r.fit * 100.0);
    if let Some(s) = r.sync_units {
        println!("  sync pulse: {s} x short");
    }
    let hex: String = r.bits.chunks(4).map(|c| format!("{:x}", c.iter().fold(0, |a, b| a << 1 | b) << (4 - c.len()))).collect();
    println!("  first packet: {{{}}}{hex}", r.bits.len());
    println!("  rtl_433 -X 'n=name,m={keying}_{code},s={short:.0},l={long_out:.0},r={reset:.0}'");
}
