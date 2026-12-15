use super::super::{Image, Result, words};

const RANGE_LIMIT: usize = 4096;
const SAMPLER_LIMIT: usize = 2032;
const APPEND: u32 = u32::MAX;

fn compress(state: &mut [u32; 4], chunk: &[u8]) {
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];
    const S: [[u32; 4]; 4] = [
        [7, 12, 17, 22],
        [5, 9, 14, 20],
        [4, 11, 16, 23],
        [6, 10, 15, 21],
    ];
    let block: [u32; 16] =
        std::array::from_fn(|i| u32::from_le_bytes(chunk[4 * i..4 * i + 4].try_into().unwrap()));
    let [mut a, mut b, mut c, mut d] = *state;
    for i in 0..64 {
        let (f, j) = match i / 16 {
            0 => ((b & c) | (!b & d), i),
            1 => ((d & b) | (!d & c), (i * 5 + 1) & 15),
            2 => (b ^ c ^ d, (3 * i + 5) & 15),
            _ => (c ^ (b | !d), (7 * i) & 15),
        };
        let v = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(block[j]);
        (a, b, c, d) = (d, b.wrapping_add(v.rotate_left(S[i / 16][i % 4])), b, c);
    }
    for (dst, v) in state.iter_mut().zip([a, b, c, d]) {
        *dst = dst.wrapping_add(v)
    }
}

// DXBC uses MD5 compression with a different length encoding in the final block.
pub(super) fn checksum(data: &[u8]) -> [u8; 16] {
    let mut state = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476];
    let (chunks, tail) = data.as_chunks::<64>();
    for chunk in chunks {
        compress(&mut state, chunk);
    }
    let mut block = [0u8; 64];
    if tail.len() >= 56 {
        block[..tail.len()].copy_from_slice(tail);
        block[tail.len()] = 0x80;
        compress(&mut state, &block);
        block.fill(0);
    } else {
        block[4..4 + tail.len()].copy_from_slice(tail);
        block[4 + tail.len()] = 0x80;
    }
    let len = data.len() as u32;
    block[..4].copy_from_slice(&(len * 8).to_le_bytes());
    block[60..].copy_from_slice(&(len * 2 + 1).to_le_bytes());
    compress(&mut state, &block);
    let mut digest = [0u8; 16];
    for (chunk, v) in digest.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        chunk.copy_from_slice(&v.to_le_bytes())
    }
    digest
}

fn at(words: &[u32]) -> u32 {
    (words.len() * 4) as u32
}
fn copy(img: &Image, out: &mut Vec<u32>, addr: u64, count: usize) -> Result<()> {
    if count == 0 {
        return Ok(());
    }
    let p = img.offset(addr, count * 4)?;
    out.extend(
        img.mem[p..p + 4 * count]
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(u32::from_le_bytes),
    );
    Ok(())
}

pub(super) fn serialize(img: &Image, ptr: u64, version: u32) -> Result<Vec<u8>> {
    if !matches!(version, 1 | 2) {
        return Err("Expected root signature version 1.0 or 1.1".into());
    }
    let [n, _, _, _, samplers, _, _, _, flags] = words(img, ptr)?;
    if n > 64 || samplers as usize > SAMPLER_LIMIT {
        return Err("Root signature count exceeds limit".into());
    }
    let params = img.read64(ptr + 8)?;
    let sampler = img.read64(ptr + 24)?;
    if n > 0 {
        img.offset(params, n as usize * 32)?;
    }
    let mut data = vec![version, n, 24, samplers, 0, flags];
    data.resize(6 + n as usize * 3, 0);
    let mut left = RANGE_LIMIT;
    for i in 0..n as usize {
        let param = params + i as u64 * 32;
        let [kind, _, _, _, _, _, visibility] = words(img, param)?;
        let entry = [kind, visibility, at(&data)];
        data[6 + i * 3..9 + i * 3].copy_from_slice(&entry);
        match kind {
            0 => {
                let [ranges] = words(img, param + 8)?;
                left = left
                    .checked_sub(ranges as usize)
                    .ok_or("Too many descriptor ranges")?;
                data.extend([ranges, at(&data) + 8]);
                copy(
                    img,
                    &mut data,
                    img.read64(param + 16)?,
                    ranges as usize * (4 + version as usize),
                )?;
            }
            1 => copy(img, &mut data, param + 8, 3)?,
            2..=4 => copy(img, &mut data, param + 8, 1 + version as usize)?,
            _ => return Err("Unknown root parameter type".into()),
        }
    }
    data[4] = at(&data);
    copy(img, &mut data, sampler, samplers as usize * 13)?;
    Layout::validate(&data)?;
    let length = at(&data);
    let mut bytes = Vec::with_capacity(44 + length as usize);
    bytes.extend(b"DXBC");
    bytes.resize(20, 0);
    for v in [1, 44 + length, 1, 36, u32::from_le_bytes(*b"RTS0"), length]
        .into_iter()
        .chain(data)
    {
        bytes.extend(v.to_le_bytes());
    }
    let hash = checksum(&bytes[20..]);
    bytes[4..20].copy_from_slice(&hash);
    Ok(bytes)
}

fn block(data: &[u32], offset: u32, len: usize) -> Result<&[u32]> {
    if !offset.is_multiple_of(4) || (len > 0 && offset < 24) {
        return Err("Root signature offset".into());
    }
    let start = offset as usize / 4;
    data.get(start..start + len)
        .ok_or_else(|| "Root signature block out of bounds".into())
}

pub(super) fn sampler(data: &[u32], min: usize) -> Result<()> {
    if data[0] & !0x1d5 != 0
        || data[0] & 0x40 != 0 && data[0] & 0x15 != 0x15
        || data[1..4].iter().any(|v| !(1..=5).contains(v))
        || !f32::from_bits(data[4]).is_finite()
        || data[5] > 16
        || data[6] > 8
        || f32::from_bits(data[min]).is_nan()
        || f32::from_bits(data[min + 1]).is_nan()
        || f32::from_bits(data[min]) > f32::from_bits(data[min + 1])
    {
        return Err("Invalid sampler description".into());
    }
    Ok(())
}

fn descriptor_flags(ty: u32, flags: u32) -> Result<()> {
    if flags & !0x1000f != 0
        || (flags & 14).count_ones() > 1
        || flags & 0x10001 == 0x10001
        || flags & 9 == 9
        || ty == 3 && flags & !1 != 0
    {
        return Err("Incompatible descriptor flags".into());
    }
    Ok(())
}

pub(super) struct Register {
    number: u32,
    space: u32,
    visibility: u32,
}

impl Register {
    pub fn matches(&self, number: u32, space: u32, stage: u32) -> bool {
        self.number == number
            && self.space == space
            && (self.visibility == 0 || self.visibility == stage)
    }
}

pub(super) struct SampleRange {
    pub ty: u32,
    pub space: u32,
    pub base: u32,
    pub count: u32,
    pub offset: u32,
}

pub(super) enum Parameter {
    Table {
        heap: u32,
        span: u32,
        visibility: u32,
        ranges: Box<[SampleRange]>,
    },
    Constants {
        register: Register,
        first: usize,
        count: u32,
    },
    Address(u32, Register),
}

pub(super) struct Layout {
    pub parameters: Vec<Parameter>,
    pub words: Vec<u32>,
}

impl Layout {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < 44
            || bytes.get(..4) != Some(b"DXBC")
            || bytes[4..20] != checksum(&bytes[20..])
        {
            return Err("Invalid root signature container or checksum".into());
        }
        let word = |at: usize| -> Result<u32> {
            let data = bytes.get(at..at + 4).ok_or("Truncated DXBC container")?;
            Ok(u32::from_le_bytes(data.try_into().unwrap()))
        };
        let n = word(28)? as usize;
        if word(20)? != 1 || word(24)? as usize != bytes.len() || n > 64 {
            return Err("Invalid DXBC directory".into());
        }
        let mut root = None;
        let mut sections = Vec::with_capacity(n);
        for i in 0..n {
            let start = word(32 + i * 4)? as usize;
            let size = word(start + 4)? as usize;
            let end = start + 8 + size;
            if start < 32 + n * 4
                || !start.is_multiple_of(4)
                || end > bytes.len()
                || sections.iter().any(|&(a, b)| start < b && end > a)
            {
                return Err("Invalid DXBC section".into());
            }
            sections.push((start, end));
            if &bytes[start..start + 4] == b"RTS0" {
                if root.is_some() || !size.is_multiple_of(4) || size > 256 << 10 {
                    return Err("Invalid RTS0 section".into());
                }
                root = Some(&bytes[start + 8..end]);
            }
        }
        let words: Vec<_> = root
            .ok_or("Missing RTS0 section")?
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(u32::from_le_bytes)
            .collect();
        Self::from_words(words)
    }

    pub(super) fn from_words(words: Vec<u32>) -> Result<Self> {
        let parameters = Self::validate(&words)?;
        Ok(Self { parameters, words })
    }

    fn validate(data: &[u32]) -> Result<Vec<Parameter>> {
        let &[
            version @ (1 | 2),
            n,
            offset,
            sampler_count,
            sampler_offset,
            flags,
            ..,
        ] = data
        else {
            return Err("Root signature header".into());
        };
        if n > 64
            || sampler_count as usize > SAMPLER_LIMIT
            || flags & !0xfff != 0
            || (flags & 0x80 != 0 && flags != 0x80)
        {
            return Err("Invalid root signature count or flags".into());
        }
        let mut params = Vec::with_capacity(n as usize);
        let mut registers = Vec::new();
        let mut left = RANGE_LIMIT;
        let mut cost = 0usize;
        for entry in block(data, offset, n as usize * 3)?.as_chunks::<3>().0 {
            let (kind, vis, p) = (entry[0], entry[1], entry[2]);
            let param = match kind {
                0 => {
                    cost += 1;
                    let table = block(data, p, 2)?;
                    let len = table[0] as usize;
                    left = left.checked_sub(len).ok_or("Too many descriptor ranges")?;
                    if len == 0 {
                        return Err("Empty descriptor table".into());
                    }
                    let stride = 4 + version as usize;
                    let ranges = block(data, table[1], stride * len)?;
                    let heap = u32::from(ranges[0] == 3);
                    let mut samples = Vec::new();
                    let (mut cursor, mut span) = (0u32, 0u32);
                    for r in ranges.chunks_exact(stride) {
                        let (ty, count, base, space) = (r[0], r[1], r[2], r[3]);
                        if ty > 3 || count == 0 || u32::from(ty == 3) != heap {
                            return Err("Invalid or mixed descriptor table".into());
                        }
                        if version == 2 {
                            descriptor_flags(ty, r[4])?;
                        }
                        let start = if r[stride - 1] == APPEND {
                            cursor
                        } else {
                            r[stride - 1]
                        };
                        if vis == 0 || (ty != 1 && matches!(vis, 1 | 5)) {
                            samples.push(SampleRange {
                                ty,
                                space,
                                base,
                                count,
                                offset: start,
                            });
                        }
                        let required = if count == u32::MAX { 1 } else { count };
                        let end = start
                            .checked_add(required)
                            .ok_or("Descriptor table overflow")?;
                        span = span.max(end);
                        cursor = if count == u32::MAX { APPEND } else { end };
                        registers.push((ty, space, base, count, vis));
                    }
                    Parameter::Table {
                        heap,
                        span,
                        visibility: vis,
                        ranges: samples.into_boxed_slice(),
                    }
                }
                1 => {
                    let c = block(data, p, 3)?;
                    if c[2] == 0 {
                        return Err("Empty root constants".into());
                    }
                    registers.push((2, c[1], c[0], 1, vis));
                    let first = cost;
                    cost += c[2] as usize;
                    Parameter::Constants {
                        register: Register {
                            number: c[0],
                            space: c[1],
                            visibility: vis,
                        },
                        first,
                        count: c[2],
                    }
                }
                2..=4 => {
                    let r = block(data, p, 1 + version as usize)?;
                    if version == 2 && !matches!(r[2], 0 | 2 | 4 | 8) {
                        return Err("Invalid root descriptor flags".into());
                    }
                    cost += 2;
                    registers.push((kind % 3, r[1], r[0], 1, vis));
                    Parameter::Address(
                        kind,
                        Register {
                            number: r[0],
                            space: r[1],
                            visibility: vis,
                        },
                    )
                }
                _ => return Err("Invalid root parameter type".into()),
            };
            if cost > 64 {
                return Err("Root signature exceeds 64 DWORDs".into());
            }
            params.push(param);
        }
        for s in block(data, sampler_offset, sampler_count as usize * 13)?
            .as_chunks::<13>()
            .0
        {
            sampler(s, 8)?;
            if s[7] > 2 {
                return Err("Invalid sampler border color".into());
            }
            registers.push((3, s[11], s[10], 1, s[12]));
        }
        registers.sort_unstable();
        let mut group = None;
        let mut ends = [0u64; 8];
        for (ty, space, base, count, vis) in registers {
            if space >= 0xfffffff0 || vis > 7 {
                return Err("Invalid shader visibility or reserved space".into());
            }
            if group != Some((ty, space)) {
                group = Some((ty, space));
                ends.fill(0);
            }
            let finish = if count == u32::MAX {
                1u64 << 32
            } else {
                base as u64 + count as u64
            };
            let stage = vis as usize;
            if finish > 1u64 << 32
                || ends[0] > base as u64
                || (stage == 0 && ends.iter().any(|&end| end > base as u64))
                || ends[stage] > base as u64
            {
                return Err("Overlapping or overflowing shader registers".into());
            }
            ends[stage] = finish;
        }
        Ok(params)
    }
}
