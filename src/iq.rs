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

/// How a sample is stored. Names are as in rtl_433.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Format {
    /// Unsigned 8-bit, from RTL-SDR.
    Cu8,
    /// Signed 8-bit, from HackRF.
    Cs8,
    /// Little-endian signed 16-bit.
    Cs16,
    /// Little-endian 32-bit float.
    Cf32,
}

impl Format {
    pub fn named(name: &str) -> Option<Format> {
        match name {
            "cu8" => Some(Format::Cu8),
            "cs8" => Some(Format::Cs8),
            "cs16" => Some(Format::Cs16),
            "cf32" => Some(Format::Cf32),
            _ => None,
        }
    }

    /// Bytes for one sample, both halves.
    pub fn size(self) -> usize {
        match self {
            Format::Cu8 | Format::Cs8 => 2,
            Format::Cs16 => 4,
            Format::Cf32 => 8,
        }
    }

    /// Bytes short of a whole sample at the end are ignored.
    pub fn read(self, raw: &[u8]) -> Vec<C32> {
        let pairs = raw.chunks_exact(self.size());
        match self {
            Format::Cu8 => {
                // The converter's midpoint is 127.5, not 128.
                let f = |b: u8| (b as f32 - 127.5) / 127.5;
                pairs.map(|p| C32 { re: f(p[0]), im: f(p[1]) }).collect()
            }
            Format::Cs8 => pairs.map(|p| C32 { re: p[0] as i8 as f32 / 128.0, im: p[1] as i8 as f32 / 128.0 }).collect(),
            Format::Cs16 => {
                let f = |a: u8, b: u8| i16::from_le_bytes([a, b]) as f32 / 32768.0;
                pairs.map(|p| C32 { re: f(p[0], p[1]), im: f(p[2], p[3]) }).collect()
            }
            Format::Cf32 => {
                let f = |p: &[u8]| Some(f32::from_le_bytes(p.try_into().unwrap())).filter(|v| v.is_finite()).unwrap_or(0.0);
                pairs.map(|p| C32 { re: f(&p[..4]), im: f(&p[4..]) }).collect()
            }
        }
    }
}

/// Load a recording, taking the sample format from the file extension.
pub fn load(path: &Path) -> io::Result<Vec<C32>> {
    let format = path.extension().and_then(|e| e.to_str()).and_then(Format::named);
    match format {
        Some(f) => Ok(f.read(&fs::read(path)?)),
        None => Err(io::Error::new(io::ErrorKind::InvalidInput, "expected a .cu8, .cs8, .cs16 or .cf32 file")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cu8_spans_plus_and_minus_one() {
        assert_eq!(Format::Cu8.read(&[0, 255]), [C32 { re: -1.0, im: 1.0 }]);
    }

    #[test]
    fn cs16_is_little_endian() {
        assert_eq!(Format::Cs16.read(&[0x00, 0x40, 0x00, 0x80]), [C32 { re: 0.5, im: -1.0 }]);
    }

    #[test]
    fn cs8_and_cf32() {
        assert_eq!(Format::Cs8.read(&[0x40, 0x80]), [C32 { re: 0.5, im: -1.0 }]);
        let raw: Vec<u8> = [0.25f32, -0.5, f32::NAN, 1.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(Format::Cf32.read(&raw), [C32 { re: 0.25, im: -0.5 }, C32 { re: 0.0, im: 1.0 }]);
    }

    #[test]
    fn incomplete_samples_are_dropped() {
        assert_eq!(Format::Cu8.read(&[0, 0, 0]).len(), 1);
        assert_eq!(Format::Cs16.read(&[0; 7]).len(), 1);
    }

    #[test]
    fn unknown_extension_is_an_error() {
        let path = std::env::temp_dir().join("halfbit-test.wav");
        fs::write(&path, [0; 4]).unwrap();
        assert!(load(&path).is_err());
        fs::remove_file(&path).unwrap();
    }
}
