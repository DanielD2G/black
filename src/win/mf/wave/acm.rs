// Synchronous Audio Compression Manager streams use the same WAVE decoder as MF.
use super::*;

const INVALID_HANDLE: u64 = 5;
const INVALID_FLAGS: u64 = 10;
const BAD_PARAM: u64 = 11;
const NOT_POSSIBLE: u64 = 512;
const UNPREPARED: u64 = 514;
const PREPARED: u32 = 0x20000;
const DONE: u32 = 0x10000;

#[derive(Default)]
pub(in crate::win::mf) struct Codecs {
    next: u64,
    streams: BTreeMap<u64, Converter>,
}
struct Converter {
    source: Format,
    dest: Format,
    codec: Option<Adpcm>,
    scratch: Vec<u8>,
    headers: BTreeMap<u64, (u64, u32, u64, u32)>,
}

fn format(img: &Image, p: u64) -> Hr<(Format, Option<Adpcm>)> {
    let header = read(img, p, 16)?;
    let n = if word(header, 0) == 1 {
        16
    } else {
        18 + word(read(img, p, 18)?, 16) as usize
    };
    Format::parse(read(img, p, n)?).map_err(|_| NOT_POSSIBLE)
}

fn suggest(img: &mut Image, cpu: &Cpu) -> Hr {
    let [driver, src, dst, size] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
    if driver != 0 {
        return Err(INVALID_HANDLE);
    }
    if (size as u32) < 16 {
        return Err(BAD_PARAM);
    }
    let flags = arg(img, cpu, 5)? as u32;
    if flags & !0xf0000 != 0 {
        return Err(INVALID_FLAGS);
    }
    let (src, _) = format(img, src)?;
    let target = out(img, dst, if size as u32 >= 18 { 18 } else { 16 })?;
    let tag = if flags & 0x10000 != 0 {
        word(target, 0)
    } else {
        1
    };
    let bits = if tag == 3 { 32 } else { 16 };
    if !matches!(tag, 1 | 3)
        || (flags & 0x20000 != 0 && word(target, 2) != src.channels)
        || (flags & 0x40000 != 0 && dword(target, 4) != src.rate)
        || (flags & 0x80000 != 0 && word(target, 14) != bits)
    {
        return Err(NOT_POSSIBLE);
    }
    let stride = bits / 8 * src.channels;
    target.fill(0);
    for (at, value) in [(0, tag), (2, src.channels), (12, stride), (14, bits)] {
        target[at..at + 2].copy_from_slice(&(value as u16).to_le_bytes());
    }
    target[4..8].copy_from_slice(&src.rate.to_le_bytes());
    target[8..12].copy_from_slice(&(src.rate * stride).to_le_bytes());
    Ok(0)
}

impl System {
    pub(in crate::win) fn acm_call(&mut self, img: &mut Image, cpu: &Cpu, op: &str) -> u64 {
        let result = self.mf.codecs.call(img, cpu, op);
        match result {
            Ok(n) => n,
            Err(POINTER) => BAD_PARAM,
            Err(code) => code,
        }
    }
}

impl Codecs {
    fn call(&mut self, img: &mut Image, cpu: &Cpu, op: &str) -> Hr {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if op == "acmFormatSuggest" {
            return suggest(img, cpu);
        }
        if op == "acmStreamOpen" {
            let flags = arg(img, cpu, 8)? as u32;
            if b != 0 {
                return Err(INVALID_HANDLE);
            }
            if flags & !7 != 0 {
                return Err(INVALID_FLAGS);
            }
            if flags & 2 != 0 || arg(img, cpu, 5)? != 0 {
                return Err(8);
            }
            let (source, codec) = format(img, c)?;
            let (dest, _) = format(img, d)?;
            if source.channels != dest.channels
                || source.rate != dest.rate
                || !matches!((dest.subtype, dest.bits), (PCM, 16) | (FLOAT, 32)) && source != dest
                || dest.subtype == ADPCM
            {
                return Err(NOT_POSSIBLE);
            }
            if flags & 1 != 0 {
                return Ok(0);
            }
            if self.streams.len() >= 256 {
                return Err(7);
            }
            self.next += 1;
            let handle = 0x4143_0000_0000 + self.next;
            put64(img, a, handle)?;
            self.streams.insert(
                handle,
                Converter {
                    source,
                    dest,
                    codec,
                    scratch: Vec::new(),
                    headers: BTreeMap::new(),
                },
            );
            return Ok(0);
        }
        let stream = self.streams.get_mut(&a).ok_or(INVALID_HANDLE)?;
        let (src, dst) = stream
            .codec
            .as_ref()
            .map_or((stream.source.stride(), stream.dest.stride()), |codec| {
                (codec.block, codec.samples * stream.dest.stride())
            });
        match op {
            "acmStreamClose" | "acmStreamReset" => {
                if b as u32 != 0 {
                    return Err(INVALID_FLAGS);
                }
                if op == "acmStreamClose" {
                    self.streams.remove(&a);
                }
            }
            "acmStreamSize" => {
                let (input, output) = match d as u32 {
                    0 => (src, dst),
                    1 => (dst, src),
                    _ => return Err(INVALID_FLAGS),
                };
                put32(img, c, 0)?;
                let size = (b as u32)
                    .div_ceil(input)
                    .checked_mul(output)
                    .ok_or(NOT_POSSIBLE)?;
                put32(img, c, size)?;
            }
            _ => {
                let h = out(img, b, 124)?;
                if dword(h, 0) < 124 {
                    return Err(BAD_PARAM);
                }
                let status = dword(h, 4);
                let from = u64::from_le_bytes(h[16..24].try_into().unwrap());
                let to = u64::from_le_bytes(h[40..48].try_into().unwrap());
                let (n, m) = (dword(h, 24), dword(h, 48));
                if op != "acmStreamConvert" && c as u32 != 0 {
                    return Err(INVALID_FLAGS);
                }
                if op == "acmStreamPrepareHeader" {
                    if n == 0 || m == 0 || from == 0 || to == 0 {
                        return Err(BAD_PARAM);
                    }
                    if n < src {
                        return Err(NOT_POSSIBLE);
                    }
                    if stream.headers.len() >= 1024 {
                        return Err(7);
                    }
                    read(img, from, n as usize)?;
                    out(img, to, m as usize)?;
                    stream.headers.insert(b, (from, n, to, m));
                    return put32(img, b + 4, (status & !DONE) | PREPARED);
                }
                let &(input, limit, output, capacity) = stream.headers.get(&b).ok_or(UNPREPARED)?;
                if status & PREPARED == 0 {
                    return Err(UNPREPARED);
                }
                if op == "acmStreamUnprepareHeader" {
                    stream.headers.remove(&b);
                    return put32(img, b + 4, status & !PREPARED);
                }
                put32(img, b + 28, 0)?;
                put32(img, b + 52, 0)?;
                if from != input || to != output || n > limit || m > capacity {
                    return Err(BAD_PARAM);
                }
                let blocks = (n / src).min(m / dst);
                if blocks == 0 {
                    return Ok(0);
                }
                let (used, written) = (blocks * src, blocks * dst);
                let start = img.offset(from, used as usize).map_err(|_| BAD_PARAM)?;
                let end = img.writable(to, written as usize).map_err(|_| BAD_PARAM)?;
                let input = start..start + used as usize;
                let output = end..end + written as usize;
                if stream.source == stream.dest {
                    img.mem.copy_within(input, end);
                } else {
                    // Reuse one source buffer per stream. The guest ranges may overlap.
                    let src = &mut stream.scratch;
                    src.clear();
                    src.try_reserve(input.len()).map_err(|_| 7u64)?;
                    src.extend_from_slice(&img.mem[input]);
                    let dst = &mut img.mem[output];
                    if let Some(codec) = &stream.codec {
                        codec
                            .decode(src, 0, stream.dest, dst)
                            .map_err(|_| NOT_POSSIBLE)?;
                    } else {
                        stream.source.convert(src, stream.dest, dst);
                    }
                }
                put32(img, b + 28, used)?;
                put32(img, b + 52, written)?;
                put32(img, b + 4, status | DONE)?;
            }
        }
        Ok(0)
    }
}
