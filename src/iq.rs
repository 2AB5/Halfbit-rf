use std::{fs, io, path::Path};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct C32 {
    pub re: f32,
    pub im: f32,
}

impl C32 {
    pub fn power(self) -> f32 {
        self.re * self.re + self.im * self.im
    }
}

/// Unsigned 8-bit IQ, as written by rtl_sdr and rtl_433.
pub fn from_cu8(raw: &[u8]) -> Vec<C32> {
    // The converter's midpoint is 127.5, not 128.
    let f = |b: u8| (b as f32 - 127.5) / 127.5;
    raw.chunks_exact(2).map(|p| C32 { re: f(p[0]), im: f(p[1]) }).collect()
}

/// Little-endian signed 16-bit IQ.
pub fn from_cs16(raw: &[u8]) -> Vec<C32> {
    let f = |a: u8, b: u8| i16::from_le_bytes([a, b]) as f32 / 32768.0;
    raw.chunks_exact(4).map(|p| C32 { re: f(p[0], p[1]), im: f(p[2], p[3]) }).collect()
}

/// Load a recording, taking the sample format from the file extension.
pub fn load(path: &Path) -> io::Result<Vec<C32>> {
    let raw = fs::read(path)?;
    match path.extension().and_then(|e| e.to_str()) {
        Some("cu8") => Ok(from_cu8(&raw)),
        Some("cs16") => Ok(from_cs16(&raw)),
        _ => Err(io::Error::new(io::ErrorKind::InvalidInput, "expected a .cu8 or .cs16 file")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cu8_spans_plus_and_minus_one() {
        assert_eq!(from_cu8(&[0, 255]), [C32 { re: -1.0, im: 1.0 }]);
    }

    #[test]
    fn cs16_is_little_endian() {
        assert_eq!(from_cs16(&[0x00, 0x40, 0x00, 0x80]), [C32 { re: 0.5, im: -1.0 }]);
    }

    #[test]
    fn incomplete_samples_are_dropped() {
        assert_eq!(from_cu8(&[0, 0, 0]).len(), 1);
        assert_eq!(from_cs16(&[0; 7]).len(), 1);
    }

    #[test]
    fn unknown_extension_is_an_error() {
        let path = std::env::temp_dir().join("halfbit-test.wav");
        fs::write(&path, [0; 4]).unwrap();
        assert!(load(&path).is_err());
        fs::remove_file(&path).unwrap();
    }
}
