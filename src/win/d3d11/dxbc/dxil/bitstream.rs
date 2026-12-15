use super::Result;
// LLVM bitcode block IDs used by DXIL 1.x.
const ROOT: u32 = u32::MAX;
const BLOCKINFO: u32 = 0;
pub(super) const MODULE: u32 = 8;
pub(super) const CONSTANTS: u32 = 11;
pub(super) const FUNCTION: u32 = 12;
pub(super) const SYMBOLS: u32 = 14;
pub(super) const METADATA: u32 = 15;
pub(super) const ATTACHMENT: u32 = 16;
pub(super) const TYPES: u32 = 17;

#[derive(Clone, Copy)]
enum Field {
    Literal(u64),
    Fixed(u32),
    Vbr(u32),
    Char,
    Array,
    Blob,
}

type Abbreviation = std::ops::Range<usize>;

#[derive(Default)]
pub(super) struct Records {
    pub(super) module_constants: usize,
    fields: Vec<u64>,
    entries: Vec<(u32, u32, std::ops::Range<usize>)>,
}

impl Records {
    pub(super) fn instruction(&mut self, kind: u32, args: &[u64]) {
        let start = self.fields.len();
        self.fields.extend_from_slice(args);
        self.entries
            .push((FUNCTION, kind, start..self.fields.len()));
    }

    pub fn iter(&self, id: u32) -> impl DoubleEndedIterator<Item = (u32, &[u64])> {
        self.entries
            .iter()
            .filter(move |e| e.0 == id)
            .map(|(_, kind, range)| (*kind, &self.fields[range.clone()]))
    }
}

struct Bits<'a> {
    bytes: &'a [u8],
    bit: usize,
    end: usize,
}

impl Bits<'_> {
    #[cold]
    fn last_word(tail: &[u8]) -> u64 {
        let mut chunk = [0; 8];
        chunk[..tail.len()].copy_from_slice(tail);
        u64::from_le_bytes(chunk)
    }

    #[inline(always)]
    fn take(&mut self, width: u32) -> Result<u32> {
        if self.bit + width as usize > self.end {
            return Err("truncated DXIL bitstream".into());
        }
        let tail = &self.bytes[self.bit / 8..];
        let bits = if let Some(chunk) = tail.first_chunk::<8>() {
            u64::from_le_bytes(*chunk)
        } else {
            Self::last_word(tail)
        };
        let value = (bits >> (self.bit & 7)) & ((1u64 << width) - 1);
        self.bit += width as usize;
        Ok(value as u32)
    }

    #[inline]
    fn vbr(&mut self, width: u32) -> Result<u64> {
        let bits = self.take(width)?;
        let more = 1 << (width - 1);
        if bits < more {
            return Ok(u64::from(bits));
        }
        self.vbr_tail(width, more, u64::from(bits - more))
    }

    fn vbr_tail(&mut self, width: u32, more: u32, mut value: u64) -> Result<u64> {
        let step = width as usize - 1;
        for shift in (step..64).step_by(step) {
            let bits = self.take(width)?;
            let chunk = u64::from(bits & !more);
            if chunk > u64::MAX >> shift {
                break;
            }
            value |= chunk << shift;
            if bits < more {
                return Ok(value);
            }
        }
        Err("DXIL VBR overflow".into())
    }

    fn length(&mut self, width: u32, max: usize) -> Result<usize> {
        let n = self.vbr(width)?;
        if n > max as u64 {
            return Err("DXIL count out of range".into());
        }
        Ok(n as usize)
    }

    fn align(&mut self) -> Result<()> {
        self.bit = self.bit.next_multiple_of(32);
        if self.bit > self.end {
            return Err("invalid DXIL alignment".into());
        }
        Ok(())
    }

    fn abbreviation(&mut self, fields: &mut Vec<Field>) -> Result<Abbreviation> {
        let n = self.length(5, 64)?;
        let start = fields.len();
        fields.reserve(n);
        for i in 0..n {
            let field = if self.take(1)? != 0 {
                Field::Literal(self.vbr(8)?)
            } else {
                match self.take(3)? {
                    kind @ (1 | 2) => {
                        let width = self.length(5, 32)? as u32;
                        match (kind, width) {
                            (_, 0) => Field::Literal(0),
                            (1, _) => Field::Fixed(width),
                            (2, 2..) => Field::Vbr(width),
                            _ => return Err("invalid DXIL VBR width".into()),
                        }
                    }
                    3 if i > 0 && i + 2 == n => Field::Array,
                    4 => Field::Char,
                    5 if i > 0 && i + 1 == n => Field::Blob,
                    _ => return Err("invalid DXIL abbreviation field".into()),
                }
            };
            fields.push(field);
        }
        Ok(start..fields.len())
    }

    fn scalar(&mut self, field: Field) -> Result<u64> {
        Ok(match field {
            Field::Literal(value) => value,
            Field::Fixed(width) => self.take(width)? as u64,
            Field::Vbr(width) => self.vbr(width)?,
            Field::Char => {
                b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._"
                    [self.take(6)? as usize] as u64
            }
            _ => return Err("nested DXIL array".into()),
        })
    }

    fn record(&mut self, fields: &[Field], out: &mut Vec<u64>) -> Result<()> {
        for (i, &field) in fields.iter().enumerate() {
            match field {
                Field::Array => {
                    let len = self.length(6, 16384)?;
                    for _ in 0..len {
                        out.push(self.scalar(fields[i + 1])?);
                    }
                    break;
                }
                Field::Blob => {
                    let len = self.length(6, 16384)?;
                    self.align()?;
                    if self.bit + len * 8 > self.end {
                        return Err("truncated DXIL blob".into());
                    }
                    let start = self.bit / 8;
                    out.extend(self.bytes[start..start + len].iter().map(|&x| u64::from(x)));
                    self.bit += len * 8;
                    self.align()?;
                }
                _ => out.push(self.scalar(field)?),
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct Decoder {
    definitions: Vec<Field>,
    shared: [Vec<Abbreviation>; TYPES as usize + 1],
    records: Records,
    blocks: usize,
    module: bool,
    function: bool,
    attachments: bool,
    abbreviations: usize,
}

impl Decoder {
    fn block(&mut self, stream: &mut Bits<'_>, id: u32, width: u32) -> Result<()> {
        let mut target = None;
        let mut local = Vec::new();
        while stream.bit < stream.end {
            let code = stream.take(width)?;
            if id == ROOT && code != 1 {
                return Err("DXIL record outside module".into());
            }
            match code {
                0 => {
                    stream.align()?;
                    if stream.bit != stream.end {
                        return Err("invalid DXIL block end".into());
                    }
                    return Ok(());
                }
                1 => {
                    let sub = stream.length(8, 255)? as u32;
                    match (id, sub) {
                        (ROOT, MODULE) if !self.module => self.module = true,
                        (MODULE, BLOCKINFO | 9 | 10 | CONSTANTS | SYMBOLS | METADATA | TYPES)
                            if !self.function => {}
                        (MODULE, FUNCTION) if !self.function => self.function = true,
                        (FUNCTION, CONSTANTS) if !self.attachments => {}
                        (FUNCTION, ATTACHMENT) if !self.attachments => self.attachments = true,
                        _ => return Err(format!("unsupported DXIL block {sub}")),
                    }
                    let bits = stream.length(4, 32)? as u32;
                    stream.align()?;
                    let len = stream.take(32)? as usize * 32;
                    self.blocks += 1;
                    if bits < 2 || self.blocks > 1024 || stream.bit + len > stream.end {
                        return Err("invalid DXIL block".into());
                    }
                    let end = stream.end;
                    stream.end = stream.bit + len;
                    self.block(stream, sub, bits)?;
                    stream.end = end;
                }
                2 => {
                    self.abbreviations += 1;
                    if self.abbreviations > 4096 {
                        return Err("too many DXIL abbreviations".into());
                    }
                    let def = stream.abbreviation(&mut self.definitions)?;
                    if id == BLOCKINFO {
                        let block: usize = target.ok_or("DXIL BLOCKINFO target")?;
                        self.shared[block].push(def);
                    } else {
                        local.push(def);
                    }
                }
                _ => {
                    let out = &mut self.records.fields;
                    let start = out.len();
                    if code == 3 {
                        out.push(stream.vbr(6)?);
                        let n = stream.length(6, 16384)?;
                        for _ in 0..n {
                            out.push(stream.vbr(6)?);
                        }
                    } else {
                        let shared = &self.shared[id as usize];
                        let index = code as usize - 4;
                        let def = if index < shared.len() {
                            &shared[index]
                        } else {
                            local
                                .get(index - shared.len())
                                .ok_or("unknown DXIL abbreviation")?
                        };
                        stream.record(&self.definitions[def.clone()], out)?;
                    }
                    if out.len() > 1 << 19 || self.records.entries.len() >= 32768 {
                        return Err("DXIL record budget".into());
                    }
                    let kind = u32::try_from(*out.get(start).ok_or("empty DXIL record")?)
                        .map_err(|_| "DXIL record overflow")?;
                    if id == BLOCKINFO && kind == 1 {
                        let [bid] = out[start + 1..] else {
                            return Err("DXIL SETBID".into());
                        };
                        if bid > TYPES as u64 {
                            return Err("unsupported DXIL abbreviation block".into());
                        }
                        target = Some(bid as usize);
                    }
                    if id == CONSTANTS && !self.function {
                        self.records.module_constants += 1;
                    }
                    self.records.entries.push((id, kind, start + 1..out.len()));
                }
            }
        }
        if id == ROOT {
            Ok(())
        } else {
            Err("unterminated DXIL block".into())
        }
    }
}

pub(super) fn decode(bytes: &[u8]) -> Result<Records> {
    if !bytes.starts_with(b"BC\xc0\xde")
        || !bytes.len().is_multiple_of(4)
        || bytes.len() > 256 << 10
    {
        return Err("invalid DXIL bitcode".into());
    }
    let mut stream = Bits {
        bytes,
        bit: 32,
        end: bytes.len() * 8,
    };
    let mut decoder = Decoder::default();
    decoder.definitions.reserve(64);
    decoder.records.fields.reserve(bytes.len() / 2);
    decoder.records.entries.reserve(bytes.len() / 8);
    decoder.block(&mut stream, ROOT, 2)?;
    Ok(decoder.records)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_arrays_require_an_internal_constant_and_a_matching_module_initializer() {
        use super::super::{Builder, Value, declarations};
        let valid = |flags, init, linkage, ty, count, record, raw| {
            let mut r = Records {
                module_constants: record,
                ..Records::default()
            };
            for (block, op, data) in [
                (MODULE, 1, &[1][..]),
                (MODULE, 7, &[1, flags, init, linkage, 3, 0]),
                (TYPES, 1, &[3]),
                (TYPES, 7, &[32]),
                (TYPES, 11, &[count, 0]),
                (TYPES, 11, &[count, 0]),
                (CONSTANTS, 1, &[ty]),
                (CONSTANTS, 22, &[1, raw]),
            ] {
                let start = r.fields.len();
                r.fields.extend_from_slice(data);
                r.entries.push((block, op, start..r.fields.len()));
            }
            declarations(&r, &mut Builder::default())
                .is_ok_and(|(v, _)| matches!(v.first(), Some(Value::Table(1, ..))))
        };
        assert!(valid(3, 2, 3, 1, 2, 2, u32::MAX as u64));
        assert!(!valid(2, 2, 3, 1, 2, 2, 1));
        assert!(!valid(7, 2, 3, 1, 2, 2, 1));
        assert!(!valid(3, 0, 3, 1, 2, 2, 1));
        assert!(!valid(3, 1, 3, 1, 2, 2, 1));
        assert!(!valid(3, 2, 0, 1, 2, 2, 1));
        assert!(!valid(3, 2, 3, 2, 2, 2, 1));
        assert!(!valid(3, 2, 3, 1, 3, 2, 1));
        assert!(!valid(3, 2, 3, 1, 2, 0, 1));
        assert!(!valid(3, 2, 3, 1, 2, 2, 1 << 32));
    }

    #[test]
    fn variable_width_integers_cross_byte_and_word_boundaries() {
        for width in 2..=32 {
            let more = 1u64 << (width - 1);
            for mut value in [0, 1, more - 1, more, more + 1, u32::MAX as u64, u64::MAX] {
                let expected = value;
                let mut bytes = [0u8; 20];
                let mut end = 5usize;
                loop {
                    let mut group = value & (more - 1);
                    value >>= width - 1;
                    if value != 0 {
                        group |= more;
                    }
                    for bit in 0..width {
                        bytes[end / 8] |= ((group >> bit) as u8 & 1) << (end % 8);
                        end += 1;
                    }
                    if value == 0 {
                        break;
                    }
                }
                let mut stream = Bits {
                    bytes: &bytes[..end.div_ceil(8)],
                    bit: 5,
                    end,
                };
                assert_eq!(stream.vbr(width), Ok(expected));
                assert_eq!(stream.bit, end);
                stream.bit = 5;
                stream.end -= 1;
                assert!(stream.vbr(width).is_err());
            }
        }
        let mut stream = Bits {
            bytes: &[255; 16],
            bit: 0,
            end: 128,
        };
        assert!(stream.vbr(8).is_err());
    }
}
