//! Frame descriptions for the decoder. Layouts were taken from real recordings, with field
//! meanings from the rtl_433 decoders named in each comment.

pub struct Protocol {
    pub name: &'static str,
    /// Half the tone spacing for FSK, `None` for on-off keying.
    pub deviation_hz: Option<f32>,
    pub chip_us: f32,
    /// Known chips that start every frame (1 = carrier on, or the higher tone).
    pub header: &'static [u8],
    /// Chips sent for each bit value.
    pub zero: &'static [u8],
    pub one: &'static [u8],
    /// A bit is a one if the weighted sum of its chip energies is positive.
    pub weights: &'static [f32],
    /// Data bits after the header.
    pub bits: usize,
    /// How many bits the header can be mistaken by, when it is a run of equal bits.
    pub slip: u8,
    /// Bits that every packet starts with, after the header. Only for headers without `slip`.
    pub known: &'static [u8],
    /// The sender is silent before and after each packet, so a match inside a longer
    /// transmission is a mistake.
    pub alone: bool,
    /// Set just above what noise reaches.
    pub min_quality: f32,
    pub check: fn(&[u8]) -> bool,
}

impl Protocol {
    pub fn chips(&self) -> usize {
        self.header.len() + self.bits * self.zero.len()
    }
}

/// Repeat `unit` `n` times after `lead`, at compile time.
const fn header<const N: usize>(lead: &[u8], unit: &[u8], tail: &[u8]) -> [u8; N] {
    let mut out = [0u8; N];
    let mut i = 0;
    while i < N {
        out[i] = if i < lead.len() {
            lead[i]
        } else if i >= N - tail.len() {
            tail[i - (N - tail.len())]
        } else {
            unit[(i - lead.len()) % unit.len()]
        };
        i += 1;
    }
    out
}

/// Four-chip sync pulse, then Manchester `00000 11`. Data: flags (8), id (28),
/// pressure (8), temperature (8), CRC-8.
///
/// rtl_433's `schraeder.c` documents the start as nibbles `7 F`. That is its slicer
/// reading the preamble half a bit out of step; the fields after it are the same.
pub static SCHRADER: Protocol = Protocol {
    name: "schrader",
    deviation_hz: None,
    chip_us: 122.0,
    header: &header::<18>(&[1, 1, 1, 1], &[0, 1], &[1, 0, 1, 0]),
    zero: &[0, 1],
    one: &[1, 0],
    weights: &[1.0, -1.0],
    bits: 60,
    known: &[],
    slip: 0,
    alone: true,
    min_quality: 0.7,
    check: |b| {
        // The 60 bits sit left-aligned; the CRC covers them with a zero nibble in front.
        let v = b[..8].iter().fold(0u64, |a, &x| a << 8 | x as u64) >> 4;
        let v = v.to_be_bytes();
        // Zeros pass any CRC that starts at zero.
        v != [0; 8] && crc8(&v[..7], 0x07, 0) == v[7]
    },
};

/// Schrader EG53MA4 (`schraeder.c`): silence, 40 Manchester zeros, then flags (32),
/// id (24), pressure (8), temperature (8), checksum (8).
pub static EG53MA4: Protocol = EG53MA4_FRAME;

const EG53MA4_FRAME: Protocol = Protocol {
    name: "eg53ma4",
    deviation_hz: None,
    chip_us: 118.8,
    header: &header::<86>(&[0, 0, 0, 0, 0, 0], &[0, 1], &[]),
    zero: &[0, 1],
    one: &[1, 0],
    weights: &[1.0, -1.0],
    bits: 80,
    known: &[],
    slip: 2,
    alone: true,
    min_quality: 0.7,
    check: |b| {
        let set = b[1] | b[2] | b[4] | b[5] | b[7] | b[8] != 0;
        // Every recording starts 4C or 4D. An 8-bit sum alone lets shifted bits through.
        set && b[0] & 0xFE == 0x4C && sum(&b[..9]) == b[9]
    },
};

/// General Motors tyre sensor (`tpms_gm.c`): the EG53MA4's frame after 48 zeros, not 40,
/// with pressure in steps of 2.75 kPa and temperature in Celsius plus 60.
pub static GM: Protocol = Protocol { name: "gm", header: &header::<102>(&[0, 0, 0, 0, 0, 0], &[0, 1], &[]), ..EG53MA4_FRAME };

/// LaCrosse TX141W / TX145wsdth (`lacrosse_tx141x.c`): four long syncs, then pulse
/// widths of one or two chips in a three-chip bit. 64 bits ending in a CRC-8.
pub static TX141W: Protocol = Protocol {
    name: "tx141w",
    deviation_hz: None,
    chip_us: 244.0,
    header: &header::<24>(&[], &[1, 1, 1, 0, 0, 0], &[]),
    zero: &[1, 0, 0],
    one: &[1, 1, 0],
    // The middle chip decides; the other two are always on and always off.
    weights: &[-0.5, 1.0, -0.5],
    bits: 64,
    known: &[],
    slip: 0,
    alone: false,
    min_quality: 0.5,
    check: |b| b[0] >> 3 == 1 && matches!(b[3] & 15, 1 | 2) && crc8(&b[..8], 0x31, 0) == 0,
};

/// Acurite Tower 592TXR (`acurite.c`): four long syncs, then the TX141W's bit shape.
/// 7 bytes, with even parity in four of them and a sum.
pub static ACURITE: Protocol = Protocol {
    name: "acurite",
    deviation_hz: None,
    chip_us: 204.5,
    header: &header::<24>(&[], &[1, 1, 1, 0, 0, 0], &[]),
    zero: &[1, 0, 0],
    one: &[1, 1, 0],
    weights: &[-0.5, 1.0, -0.5],
    bits: 56,
    known: &[],
    slip: 0,
    alone: false,
    min_quality: 0.5,
    check: |b| b[2] & 0x3F == 4 && b[2..6].iter().all(|x| x.count_ones() % 2 == 0) && sum(&b[..6]) == b[6],
};

/// Fine Offset WH24 (`fineoffset.c`): FSK, alternating preamble, sync word 2D D4,
/// 17 bytes with a CRC-8 and a checksum.
pub static WH24: Protocol = WH24_FRAME;

const WH24_FRAME: Protocol = Protocol {
    name: "wh24",
    deviation_hz: Some(60_600.0),
    chip_us: 57.7,
    header: &header::<40>(&[], &[1, 0], &[0, 0, 1, 0, 1, 1, 0, 1, 1, 1, 0, 1, 0, 1, 0, 0]),
    zero: &[0],
    one: &[1],
    weights: &[1.0],
    bits: 136,
    known: &[0, 0, 1, 0, 0, 1, 0, 0],
    slip: 0,
    alone: false,
    min_quality: 0.7,
    check: |b| b[0] == 0x24 && crc8(&b[..16], 0x31, 0) == 0 && sum(&b[..16]) == b[16],
};

/// Fine Offset WH65B: the same frame as the WH24, with narrower tones.
pub static WH65B: Protocol = Protocol { name: "wh65b", deviation_hz: Some(35_000.0), ..WH24_FRAME };

/// Fine Offset WH25 (`fineoffset.c`): 8 bytes with a sum and a nibble-swapped xor.
pub static WH25: Protocol = Protocol {
    name: "wh25",
    bits: 64,
    known: &[1, 1, 1, 0],
    check: |b| {
        // Humidity in percent, and pressure in tenths of a hPa, or all ones without a barometer.
        let air = u16::from_be_bytes([b[4], b[5]]);
        let possible = b[3] <= 100 && ((3000..=12000).contains(&air) || air == 0xFFFF);
        b[0] >> 4 == 0xE && possible && sum(&b[..6]) == b[6] && b[..6].iter().fold(0, |a, x| a ^ x).rotate_left(4) == b[7]
    },
    ..WH24_FRAME
};

/// Ambient Weather WH31E (`ambientweather_wh31e.c`): 7 bytes ending in CRC-8 and a sum.
pub static WH31E: Protocol = Protocol {
    name: "wh31e",
    deviation_hz: Some(34_300.0),
    bits: 56,
    known: &[0, 0, 1, 1, 0, 0, 0, 0],
    check: |b| b[0] == 0x30 && crc8(&b[..6], 0x31, 0) == 0 && sum(&b[..6]) == b[6],
    ..WH24_FRAME
};

/// Toyota tyre sensor PMV-C210 (`tpms_toyota.c`): 72 bits of differential Manchester,
/// kept here as 144 chips. Pressure is sent twice, and a CRC-8 ends the frame.
pub static TOYOTA: Protocol = Protocol {
    name: "toyota",
    deviation_hz: Some(23_400.0),
    chip_us: 49.7,
    header: &[0, 1, 0, 1, 0, 1, 0, 1, 0, 0, 1, 1, 1, 1],
    bits: 144,
    known: &[],
    check: |b| differential(b).is_some_and(|d| d[7] ^ 0xFF == (d[4] << 1 | d[5] >> 7) && crc8(&d[..8], 0x07, 0x80) == d[8]),
    ..WH24_FRAME
};

/// Differential Manchester: the level always changes between bits, and also in the
/// middle of a zero.
pub fn differential(b: &[u8]) -> Option<[u8; 9]> {
    let chip = |i: usize| b[i / 8] >> (7 - i % 8) & 1;
    let mut out = [0; 9];
    for i in 0..72 {
        if i > 0 && chip(2 * i - 1) == chip(2 * i) {
            return None;
        }
        out[i / 8] |= u8::from(chip(2 * i) == chip(2 * i + 1)) << (7 - i % 8);
    }
    Some(out)
}

pub static ALL: [&Protocol; 10] = [&SCHRADER, &EG53MA4, &GM, &TX141W, &ACURITE, &WH24, &WH65B, &WH25, &WH31E, &TOYOTA];

fn sum(b: &[u8]) -> u8 {
    b.iter().fold(0, |a, &x| a.wrapping_add(x))
}

pub fn crc8(data: &[u8], poly: u8, init: u8) -> u8 {
    data.iter().fold(init, |c, &b| (0..8).fold(c ^ b, |c, _| if c & 0x80 != 0 { (c << 1) ^ poly } else { c << 1 }))
}

/// Bits to bytes, most significant first, last byte left-aligned.
pub fn pack(bits: &[u8]) -> Vec<u8> {
    bits.chunks(8).map(|c| c.iter().fold(0, |a, &b| a << 1 | b) << (8 - c.len())).collect()
}
