use super::*;

const PCM: Guid = guid(0x00000001_0000_0010_8000_00aa00389b71);
const FLOAT: Guid = guid(0x00000003_0000_0010_8000_00aa00389b71);

#[derive(Clone, Copy)]
pub(super) struct Format {
    pub rate: u32,
    pub channels: usize,
    pub bytes: usize,
    pub stride: u32,
    float: bool,
    mask: u32,
    raw: [u8; 40],
}

impl Format {
    pub fn primary(ep: Endpoint) -> Self {
        let mut raw = [0; 40];
        let stride = ep.channels as u32 * 2;
        put(&mut raw, 0, 1 | ((ep.channels as u32) << 16));
        put(&mut raw, 4, ep.rate);
        put(&mut raw, 8, ep.rate * stride);
        put(&mut raw, 12, stride | (16 << 16));
        Self {
            rate: ep.rate,
            channels: ep.channels,
            bytes: 2,
            stride,
            float: false,
            mask: 0,
            raw,
        }
    }

    pub fn parse(img: &Image, ptr: u64) -> DsResult<Self> {
        let data = read(img, ptr, 16)?;
        let tag = word(data, 0) as u16;
        let channels = (word(data, 0) >> 16) as usize;
        let rate = word(data, 4);
        let stride = word(data, 12) & 0xffff;
        let bits = word(data, 12) >> 16;
        if !(1..=8).contains(&channels)
            || channels > 2 && tag != 0xfffe
            || !(1..=MAX_FREQUENCY).contains(&rate)
            || !matches!(bits, 8 | 16 | 24 | 32)
            || stride != channels as u32 * bits / 8
            || word(data, 8) == 0
        {
            return Err(INVALID);
        }
        let mut raw = [0; 40];
        raw[..16].copy_from_slice(data);
        let mut mask = 0;
        let float = match tag {
            1 => false,
            3 => true,
            0xfffe => {
                raw.copy_from_slice(read(img, ptr, 40)?);
                let cb = word(&raw, 16) & 0xffff;
                if cb < 22 || word(&raw, 16) >> 16 > bits {
                    return Err(INVALID);
                }
                if !matches!(cb, 22 | 40) {
                    return Err(NO_CONTROL);
                }
                raw[16] = 22;
                mask = word(&raw, 20);
                if mask != 0 && mask.count_ones() as usize != channels {
                    return Err(INVALID);
                }
                if mask == 0 {
                    mask = match channels {
                        3 => 7,
                        4 => 0x33,
                        5 => 0x37,
                        6 => 0x3f,
                        7 => 0x13f,
                        8 => 0x63f,
                        _ => 0,
                    };
                }
                if raw[24..] == FLOAT {
                    true
                } else if raw[24..] == PCM {
                    false
                } else {
                    return Err(INVALID);
                }
            }
            _ => return Err(UNSUPPORTED),
        };
        if float && bits != 32 {
            return Err(INVALID);
        }
        Ok(Self {
            rate,
            channels,
            bytes: (bits / 8) as usize,
            stride,
            float,
            mask,
            raw,
        })
    }

    pub fn get(&self, img: &mut Image, out: u64, bytes: u32, written: u64) -> DsResult {
        let size = 18 + usize::from(self.raw[16]);
        let n = if out == 0 {
            if written == 0 {
                return Err(INVALID);
            }
            size
        } else {
            let n = size.min(bytes as usize);
            output(img, out, n)?.copy_from_slice(&self.raw[..n]);
            n
        };
        if written != 0 {
            put32(img, written, n as u32)?
        }
        if n < size {
            return Err(INVALID);
        }
        Ok(0)
    }

    #[inline]
    pub fn frame(&self, src: &[u8], index: usize) -> [f32; 2] {
        let data = &src[index * self.stride as usize..];
        let sample = |i: usize| {
            let v = pcm::sample(&data[i * self.bytes..], self.bytes, self.float);
            if v.is_finite() { v.clamp(-1., 1.) } else { 0. }
        };
        if self.channels == 1 {
            return [sample(0); 2];
        }
        if self.channels == 2 {
            return [sample(0), sample(1)];
        }
        let mut mask = self.mask;
        let mut stereo = [0.; 2];
        for i in 0..self.channels {
            let channel = mask.trailing_zeros();
            mask &= mask - 1;
            let v = sample(i);
            match channel {
                0 | 1 => stereo[channel as usize] += v,
                4 | 6 | 9 => stereo[0] += v * std::f32::consts::FRAC_1_SQRT_2,
                5 | 7 | 10 => stereo[1] += v * std::f32::consts::FRAC_1_SQRT_2,
                _ => {
                    let factor = if channel == 3 {
                        0.5
                    } else {
                        std::f32::consts::FRAC_1_SQRT_2
                    };
                    stereo[0] += v * factor;
                    stereo[1] += v * factor;
                }
            }
        }
        stereo
    }
}
