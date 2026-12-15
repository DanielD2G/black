use super::{INVALID, Image, Result, dword, read};

#[derive(Clone, Copy)]
pub(super) enum Sample {
    U8,
    I16,
    I24,
    I32,
    Float,
}

impl Sample {
    pub fn format(img: &Image, ptr: u64) -> Result<(Self, usize, u32)> {
        let b = read(img, ptr, 16)?;
        let word = |i| u16::from_le_bytes([b[i], b[i + 1]]);
        let channels = word(2) as usize;
        let rate = dword(b, 4);
        let bits = word(14);
        let tag = match word(0) {
            0xfffe => {
                let ext = read(img, ptr, 40)?;
                let valid = u16::from_le_bytes([ext[18], ext[19]]);
                let mask = dword(ext, 20);
                if u16::from_le_bytes([ext[16], ext[17]]) < 22
                    || valid > bits
                    || mask != 0 && mask.count_ones() as usize != channels
                    || ext[28..] != [0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]
                {
                    return Err(INVALID);
                }
                dword(ext, 24)
            }
            tag => tag.into(),
        };
        let sample = match (tag, bits) {
            (1, 8) => Self::U8,
            (1, 16) => Self::I16,
            (1, 24) => Self::I24,
            (1, 32) => Self::I32,
            (3, 32) => Self::Float,
            _ => return Err(INVALID),
        };
        if !(1..=8).contains(&channels)
            || !(1000..=200000).contains(&rate)
            || word(12) as usize != channels * sample.bytes()
            || dword(b, 8) != rate * u32::from(word(12))
        {
            return Err(INVALID);
        }
        Ok((sample, channels, rate))
    }

    pub fn bytes(self) -> usize {
        match self {
            Self::U8 => 1,
            Self::I16 => 2,
            Self::I24 => 3,
            Self::I32 | Self::Float => 4,
        }
    }

    #[inline]
    pub fn decode(self, data: &[u8]) -> f32 {
        let s = super::pcm::sample(data, self.bytes(), matches!(self, Self::Float));
        if s.is_finite() { s } else { 0. }
    }
}
