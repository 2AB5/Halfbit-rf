//! Packets as readable values. Meanings are from the rtl_433 decoders named in `protocol`.

use crate::protocol::{differential, Protocol};

/// Part of a packet: `len` data bits from `from`, and what they say.
pub struct Field {
    pub name: &'static str,
    pub from: usize,
    pub len: usize,
    pub text: String,
}

pub fn fields(p: &Protocol, data: &[u8]) -> Vec<Field> {
    // Toyota packets are kept as half-bits, two for each bit.
    let whole;
    let (b, scale): (&[u8], usize) = if p.name == "toyota" {
        match differential(data) {
            Some(d) => whole = d,
            None => return Vec::new(),
        }
        (&whole, 2)
    } else {
        (data, 1)
    };
    let get = |from: usize, len: usize| (from..from + len).fold(0u64, |a, i| a << 1 | (b[i / 8] >> (7 - i % 8) & 1) as u64);
    let mut out = Vec::new();
    let mut add = |name, from: usize, len: usize, text: String| out.push(Field { name, from: from * scale, len: len * scale, text });
    let hex = |from, len: usize| format!("{:0w$X}", get(from, len), w = len.div_ceil(4));
    let num = |from, len| get(from, len) as f64;
    let kpa = |v: f64| format!("{v:.1} kPa ({:.1} psi)", v * 0.145038);
    let c = |v: f64| format!("{v:.1} \u{b0}C");
    let percent = |v: f64| format!("{v:.0} %");
    match p.name {
        "schrader" => {
            add("Flags", 0, 8, hex(0, 8));
            add("ID", 8, 28, hex(8, 28));
            add("Pressure", 36, 8, kpa(num(36, 8) * 2.5));
            add("Temperature", 44, 8, c(num(44, 8) - 50.0));
            add("CRC", 52, 8, hex(52, 8));
        }
        "eg53ma4" => {
            add("Flags", 0, 32, hex(0, 32));
            add("ID", 32, 24, hex(32, 24));
            add("Pressure", 56, 8, kpa(num(56, 8) * 2.5));
            add("Temperature", 64, 8, c((num(64, 8) - 32.0) / 1.8));
            add("Checksum", 72, 8, hex(72, 8));
        }
        "gm" => {
            add("Flags", 0, 16, hex(0, 16));
            add("ID", 16, 40, get(16, 40).to_string());
            add("Pressure", 56, 8, kpa(num(56, 8) * 2.75));
            add("Temperature", 64, 8, c(num(64, 8) - 60.0));
            add("Checksum", 72, 8, hex(72, 8));
        }
        "toyota" => {
            add("ID", 0, 32, hex(0, 32));
            add("Pressure", 33, 8, kpa((num(33, 8) * 0.25 - 7.0) / 0.145038));
            add("Temperature", 41, 8, c(num(41, 8) - 40.0));
            add("CRC", 64, 8, hex(64, 8));
        }
        "tx141w" => {
            add("ID", 5, 19, get(5, 19).to_string());
            if get(28, 4) == 1 {
                add("Temperature", 32, 12, c((num(32, 12) - 500.0) * 0.1));
                add("Humidity", 44, 12, percent(num(44, 12)));
            } else {
                add("Wind", 32, 12, format!("{:.1} km/h", num(32, 12) * 0.1));
                add("Direction", 44, 12, format!("{}\u{b0}", get(44, 12)));
            }
            add("CRC", 56, 8, hex(56, 8));
        }
        "acurite" => {
            add("ID", 2, 14, get(2, 14).to_string());
            add("Humidity", 25, 7, percent(num(25, 7)));
            // Each byte starts with a parity bit.
            add("Temperature", 33, 15, c((get(33, 7) << 7 | get(41, 7)) as f64 * 0.1 - 100.0));
            add("Checksum", 48, 8, hex(48, 8));
        }
        "wh24" | "wh65b" => {
            add("ID", 8, 8, get(8, 8).to_string());
            add("Temperature", 29, 11, c((num(29, 11) - 400.0) * 0.1));
            add("Humidity", 40, 8, percent(num(40, 8)));
            add("CRC", 120, 8, hex(120, 8));
        }
        "wh25" => {
            add("ID", 4, 8, get(4, 8).to_string());
            add("Temperature", 14, 10, c((num(14, 10) - 400.0) * 0.1));
            add("Humidity", 24, 8, percent(num(24, 8)));
            if get(32, 16) != 0xFFFF {
                add("Air pressure", 32, 16, format!("{:.1} hPa", num(32, 16) * 0.1));
            }
            add("Checksum", 48, 8, hex(48, 8));
        }
        "wh31e" => {
            add("ID", 8, 8, get(8, 8).to_string());
            add("Temperature", 22, 10, c((num(22, 10) - 400.0) * 0.1));
            add("Humidity", 32, 8, percent(num(32, 8)));
            add("CRC", 40, 8, hex(40, 8));
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol;

    fn text(p: &Protocol, data: &[u8]) -> String {
        fields(p, data).iter().map(|f| format!("{} {}", f.name, f.text)).collect::<Vec<_>>().join(", ")
    }

    #[test]
    fn values_match_rtl_433() {
        // From rtl_433_tests: fineoffset/fineoffset_wh25/01/gfile001.cu8.
        let wh25 = [0xE5, 0x02, 0x78, 0x39, 0x27, 0x1B, 0xDA, 0xA9];
        assert_eq!(text(&protocol::WH25, &wh25), "ID 80, Temperature 23.2 \u{b0}C, Humidity 57 %, Air pressure 1001.1 hPa, Checksum DA");
    }

    #[test]
    fn no_barometer_no_pressure() {
        let data = [0xE5, 0x02, 0x78, 0x39, 0xFF, 0xFF, 0, 0];
        assert!(!text(&protocol::WH25, &data).contains("pressure"));
    }
}
