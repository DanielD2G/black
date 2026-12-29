use super::*;
use std::ops::Range;

#[derive(Clone)]
pub(super) struct Adpcm {
    pub(super) block: u32,
    pub(super) samples: u32,
    pub(super) avg: u32,
    pub(super) extra: Rc<[u8]>,
}

impl Adpcm {
    pub(super) fn parse(fmt: Format, data: &[u8]) -> Hr<Self> {
        if data.len() < 18 {
            return Err(BAD_FILE);
        }
        let offset = if word(data, 0) == 0xfffe { 40 } else { 18 };
        let extra = &data[offset..18 + word(data, 16) as usize];
        let block = word(data, 12);
        let avg = dword(data, 8);
        let samples = Self::validate(fmt.channels, fmt.bits, block, avg, extra)?;
        Ok(Self {
            block,
            samples,
            avg,
            extra: extra.into(),
        })
    }

    pub(super) fn validate(
        channels: u32,
        bits: u32,
        block: u32,
        avg: u32,
        extra: &[u8],
    ) -> Hr<u32> {
        if bits != 4 || !matches!(channels, 1 | 2) {
            return Err(UNSUPPORTED_FORMAT);
        }
        if extra.len() < 4 {
            return Err(BAD_FILE);
        }
        let samples = word(extra, 0);
        let coefficients = word(extra, 2);
        if block < 7 * channels
            || block > u32::from(u16::MAX)
            || samples != 2 * block / channels - 12
            || avg == 0
            || !(1..=256).contains(&coefficients)
            || extra.len() != 4 + 4 * coefficients as usize
        {
            return Err(BAD_FILE);
        }
        Ok(samples)
    }

    pub(super) fn frames(&self, size: usize, channels: u32, fact: Option<u32>) -> Hr<u64> {
        let tail = (size % self.block as usize) as u32;
        let mut frames = (size as u64 / u64::from(self.block)) * u64::from(self.samples);
        if tail != 0 {
            if tail < 7 * channels {
                return Err(BAD_FILE);
            }
            frames += u64::from(2 * tail / channels - 12);
        }
        // A final padded block can contain more nibbles than the original recording.
        if let Some(n) = fact {
            if u64::from(n) > frames {
                return Err(BAD_FILE);
            }
            frames = u64::from(n);
        }
        Ok(frames)
    }

    pub(super) fn skip(&self, frame: u64) -> u32 {
        (frame % u64::from(self.samples)) as u32
    }

    pub(super) fn range(&self, frame: u64, count: u32, size: usize) -> Range<usize> {
        let start = frame as usize / self.samples as usize * self.block as usize;
        let blocks = (self.skip(frame) + count).div_ceil(self.samples);
        start..(start + (blocks * self.block) as usize).min(size)
    }

    pub(super) fn decode(
        &self,
        src: &[u8],
        mut skip: u32,
        output: Format,
        dst: &mut [u8],
    ) -> Hr<()> {
        let stride = output.stride() as usize;
        let mut rest = dst;
        for block in src.chunks(self.block as usize) {
            let bytes = ((self.samples - skip) as usize * stride).min(rest.len());
            let (samples, next) = rest.split_at_mut(bytes);
            let channels = output.channels as usize;
            let mut left = self.channel(block, channels, 0)?;
            let mut right = if channels == 2 {
                self.channel(block, 2, 1)?
            } else {
                left
            };
            let size = stride / channels;
            let mut out = samples.chunks_exact_mut(size);
            let mut discard = skip as usize * channels;
            let mut emit = |sample: i16| {
                if discard != 0 {
                    discard -= 1;
                } else if let Some(buf) = out.next() {
                    if size == 2 {
                        buf.copy_from_slice(&sample.to_le_bytes());
                    } else {
                        buf.copy_from_slice(&(f32::from(sample) / 32768.).to_le_bytes());
                    }
                }
            };
            emit(left.older);
            if channels == 2 {
                emit(right.older);
            }
            emit(left.newer);
            if channels == 2 {
                emit(right.newer);
            }
            let needed = (skip as usize + bytes / stride).saturating_sub(2) * channels;
            let payload = block
                .get(7 * channels..7 * channels + needed.div_ceil(2))
                .ok_or(BAD_FILE)?;
            for &byte in payload {
                emit(left.next(byte >> 4));
                emit(if channels == 2 {
                    right.next(byte & 15)
                } else {
                    left.next(byte & 15)
                });
            }
            skip = 0;
            rest = next;
        }
        if rest.is_empty() {
            Ok(())
        } else {
            Err(BAD_FILE)
        }
    }

    fn channel(&self, block: &[u8], channels: usize, i: usize) -> Hr<Channel> {
        if block.len() < 7 * channels {
            return Err(BAD_FILE);
        }
        let pos = 4 + 4 * usize::from(block[i]);
        let coeffs = self.extra.get(pos..pos + 4).ok_or(BAD_FILE)?;
        let start = channels + i * 2;
        let delta = word(block, start) as i16;
        if delta < 0 {
            return Err(BAD_FILE);
        }
        Ok(Channel {
            delta: i64::from(delta),
            newer: word(block, start + 2 * channels) as i16,
            older: word(block, start + 4 * channels) as i16,
            a: i64::from(word(coeffs, 0) as i16),
            b: i64::from(word(coeffs, 2) as i16),
        })
    }
}

#[derive(Clone, Copy)]
struct Channel {
    delta: i64,
    older: i16,
    newer: i16,
    a: i64,
    b: i64,
}

impl Channel {
    fn next(&mut self, code: u8) -> i16 {
        const ADAPT: [i64; 16] = [
            230, 230, 230, 230, 307, 409, 512, 614, 768, 614, 512, 409, 307, 230, 230, 230,
        ];
        let prediction = (self.a * i64::from(self.newer) + self.b * i64::from(self.older)) / 256;
        let error = i64::from((code << 4) as i8 >> 4) * self.delta;
        self.older = self.newer;
        self.newer = (prediction + error).clamp(-32768, 32767) as i16;
        self.delta = (self.delta * ADAPT[usize::from(code)] / 256).clamp(16, i64::from(i32::MAX));
        self.newer
    }
}
