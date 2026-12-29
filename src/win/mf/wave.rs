use super::*;
use riff::{BAD_FILE, Chunks, UNSUPPORTED_FORMAT, dword, word};
pub(super) mod acm;
mod adpcm;
use adpcm::Adpcm;

pub(super) const MAJOR: Guid = guid(0x48eba18e_f8c9_4687_bf11_0a74c9f96a8f);
pub(super) const SUBTYPE: Guid = guid(0xf7e34c9a_42e8_4714_b74b_cb29d72c35e5);
pub(super) const AUDIO: Guid = guid(0x73647561_0000_0010_8000_00aa00389b71);
pub(super) const PCM: Guid = guid(0x00000001_0000_0010_8000_00aa00389b71);
pub(super) const ADPCM: Guid = guid(0x00000002_0000_0010_8000_00aa00389b71);
pub(super) const FLOAT: Guid = guid(0x00000003_0000_0010_8000_00aa00389b71);
pub(super) const CHANNELS: Guid = guid(0x37e48bf5_645e_4c5b_89de_ada9e29b696a);
pub(super) const RATE: Guid = guid(0x5faeeae7_0290_4c31_9e8a_c534f68d9dba);
pub(super) const BITS: Guid = guid(0xf2deb57f_40fa_4764_aa33_ed4f2d1ff669);
const AVG: Guid = guid(0x1aab75c8_cfef_451c_ab95_ac034b8e1731);
const BLOCK: Guid = guid(0x322de230_9eeb_43bd_ab7a_ff412251541d);
const MASK: Guid = guid(0x55fb5765_644a_4caf_8479_938983bb1588);
const VALID_BITS: Guid = guid(0xd9bf8d6a_9530_4b7c_9ddf_ff6fd58bbd06);
pub(super) const INDEPENDENT: Guid = guid(0xc9173739_5e56_461c_b713_46fb995cb95f);
const USER_DATA: Guid = guid(0xb6bc765f_4c3b_40a4_bd51_2535b66fe09d);
const PREFER_BASIC: Guid = guid(0xa901aaba_e037_458a_bdf6_545be2074042);
const TICKS: u64 = 10_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Format {
    subtype: Guid,
    channels: u32,
    rate: u32,
    bits: u32,
    mask: u32,
    valid: u32,
}

impl Format {
    fn parse(data: &[u8]) -> Hr<(Self, Option<Adpcm>)> {
        if data.len() < 16
            || data.len() == 17
            || (data.len() >= 18 && 18 + word(data, 16) as usize > data.len())
        {
            return Err(BAD_FILE);
        }
        let (subtype, mask, valid) = match word(data, 0) {
            1 => (PCM, 0, 0),
            2 => (ADPCM, 0, 0),
            3 => (FLOAT, 0, 0),
            0xfffe if data.len() >= 40 && word(data, 16) >= 22 => (
                data[24..40].try_into().unwrap(),
                dword(data, 20),
                word(data, 18),
            ),
            0xfffe => return Err(BAD_FILE),
            _ => return Err(UNSUPPORTED_FORMAT),
        };
        let fmt = Self {
            subtype,
            channels: word(data, 2),
            rate: dword(data, 4),
            bits: word(data, 14),
            mask,
            valid,
        };
        if !(1..=768_000).contains(&fmt.rate) {
            return Err(BAD_FILE);
        }
        if subtype == ADPCM {
            return Ok((fmt, Some(Adpcm::parse(fmt, data)?)));
        }
        if !matches!((subtype, fmt.bits), (PCM, 8 | 16 | 24 | 32) | (FLOAT, 32)) {
            return Err(UNSUPPORTED_FORMAT);
        }
        if !(1..=32).contains(&fmt.channels)
            || valid > fmt.bits
            || (mask != 0 && mask.count_ones() != fmt.channels)
            || fmt.stride() != word(data, 12)
            || fmt.stride() * fmt.rate != dword(data, 8)
        {
            return Err(BAD_FILE);
        }
        Ok((fmt, None))
    }

    fn stride(self) -> u32 {
        self.channels * (self.bits / 8)
    }

    fn attrs(self, codec: Option<&Adpcm>) -> Store {
        let (block, avg) = codec.map_or_else(
            || (self.stride(), self.stride() * self.rate),
            |c| (c.block, c.avg),
        );
        let mut attrs = vec![
            (MAJOR, Value::Id(AUDIO)),
            (SUBTYPE, Value::Id(self.subtype)),
            (CHANNELS, Value::U32(self.channels)),
            (RATE, Value::U32(self.rate)),
            (BITS, Value::U32(self.bits)),
            (BLOCK, Value::U32(block)),
            (AVG, Value::U32(avg)),
            (INDEPENDENT, Value::U32(codec.is_none() as u32)),
        ];
        if let Some(c) = codec {
            attrs.push((USER_DATA, Value::Blob(c.extra.clone())));
        }
        if self.mask != 0 {
            attrs.push((MASK, Value::U32(self.mask)));
        }
        if self.valid != 0 {
            attrs.push((VALID_BITS, Value::U32(self.valid)));
        }
        if self.mask == 0 && self.valid == 0 {
            attrs.push((PREFER_BASIC, Value::U32(1)));
        }
        Store(attrs)
    }

    pub(super) fn negotiate(self, store: &Store) -> Hr<Self> {
        if store.id(MAJOR) != Ok(AUDIO) {
            return Err(INVALID_MEDIA);
        }
        let subtype = store.id(SUBTYPE).map_err(|_| INVALID_MEDIA)?;
        let bits = store.u32(BITS).unwrap_or(if subtype == self.subtype {
            self.bits
        } else if subtype == FLOAT {
            32
        } else {
            16
        });
        if !matches!((subtype, bits), (PCM, 16) | (FLOAT, 32))
            && (subtype, bits) != (self.subtype, self.bits)
        {
            return Err(INVALID_MEDIA);
        }
        let mut next = Self {
            subtype,
            bits,
            ..self
        };
        if next != self {
            next.valid = 0;
        }
        for (key, v) in [
            (RATE, next.rate),
            (CHANNELS, next.channels),
            (BITS, bits),
            (BLOCK, next.stride()),
            (AVG, next.stride() * next.rate),
            (MASK, next.mask),
        ] {
            if store.get(key).is_some_and(|value| value != &Value::U32(v)) {
                return Err(INVALID_MEDIA);
            }
        }
        Ok(next)
    }

    fn convert(self, src: &[u8], output: Self, dst: &mut [u8]) {
        for (input, output_bytes) in src
            .chunks_exact((self.bits / 8) as usize)
            .zip(dst.chunks_exact_mut((output.bits / 8) as usize))
        {
            let normalized = match (self.subtype, self.bits) {
                (FLOAT, _) => f32::from_le_bytes(input.try_into().unwrap()),
                (_, 8) => (f32::from(input[0]) - 128.0) / 128.0,
                (_, 16) => f32::from(i16::from_le_bytes(input.try_into().unwrap())) / 32768.0,
                (_, 24) => {
                    i32::from_le_bytes([0, input[0], input[1], input[2]]) as f32 / 2147483648.0
                }
                _ => i32::from_le_bytes(input.try_into().unwrap()) as f32 / 2147483648.0,
            };
            if output.subtype == FLOAT {
                output_bytes.copy_from_slice(&normalized.to_le_bytes());
            } else {
                output_bytes
                    .copy_from_slice(&((normalized * 32768.0).round() as i16).to_le_bytes());
            }
        }
    }
}

#[derive(Clone)]
pub(super) struct Wave {
    pub(super) file: Rc<File>,
    pub(super) native: Format,
    codec: Option<Adpcm>,
    start: usize,
    size: usize,
    segments: Option<Rc<[(u32, u32)]>>,
    pub(super) frames: u64,
}

impl Wave {
    #[cfg(test)]
    pub(super) fn open(file: Rc<File>) -> Hr<Self> {
        let (form, chunks) = Chunks::open(&file)?;
        if &form != b"WAVE" {
            return Err(UNSUPPORTED_FORMAT);
        }
        Self::parse(file, chunks)
    }

    pub(super) fn parse(file: Rc<File>, mut chunks: Chunks) -> Hr<Self> {
        let mut fmt = None;
        let mut data = None;
        let mut fact = None;
        while let Some(chunk) = chunks.next(&file)? {
            match &chunk.id {
                b"fmt " if fmt.is_none() && chunk.len <= 65553 => {
                    let mut bytes = vec![0; chunk.len];
                    file.read(chunk.start, &mut bytes)?;
                    fmt = Some(Format::parse(&bytes)?);
                }
                b"data" if data.is_none() => data = Some((chunk.start, chunk.len)),
                b"fact" => {
                    fact = Some(if fact.is_none() {
                        chunk.prefix(&file).map(u32::from_le_bytes)
                    } else {
                        Err(BAD_FILE)
                    });
                }
                b"fmt " | b"data" => return Err(BAD_FILE),
                _ => {}
            }
        }
        let (native, codec) = fmt.ok_or(BAD_FILE)?;
        let (start, size) = data.ok_or(BAD_FILE)?;
        let frames = if let Some(c) = &codec {
            c.frames(size, native.channels, fact.transpose()?)?
        } else {
            if !size.is_multiple_of(native.stride() as usize) {
                return Err(BAD_FILE);
            }
            size as u64 / u64::from(native.stride())
        };
        Ok(Self {
            file,
            native,
            codec,
            start,
            size,
            segments: None,
            frames,
        })
    }

    pub(super) fn interleaved(
        file: Rc<File>,
        mut header: Chunks,
        mut segments: Vec<(u32, u32)>,
    ) -> Hr<Self> {
        let (mut info, mut format) = (None, None);
        while let Some(chunk) = header.next(&file)? {
            match &chunk.id {
                b"strh" if info.is_none() => info = Some(chunk.prefix::<56>(&file)?),
                b"strf" if format.is_none() && chunk.len <= 65553 => {
                    let mut data = vec![0; chunk.len];
                    file.read(chunk.start, &mut data)?;
                    format = Some(Format::parse(&data)?);
                }
                b"strh" | b"strf" => return Err(BAD_FILE),
                _ => {}
            }
        }
        let info = info.ok_or(BAD_FILE)?;
        let (native, codec) = format.ok_or(BAD_FILE)?;
        if &info[..4] != b"auds"
            || codec.is_some()
            || dword(&info, 28) != 0
            || dword(&info, 8) & 1 != 0
            || dword(&info, 16) != 0
        {
            return Err(UNSUPPORTED_FORMAT);
        }
        let stride = native.stride();
        if dword(&info, 44) != stride
            || dword(&info, 20) == 0
            || dword(&info, 20).checked_mul(native.rate) != Some(dword(&info, 24))
        {
            return Err(BAD_FILE);
        }
        // Index by exclusive end frame so seeks never scan earlier audio chunks.
        let mut frames = 0u32;
        for (_, length) in &mut segments {
            if !length.is_multiple_of(stride) {
                return Err(BAD_FILE);
            }
            frames = frames.checked_add(*length / stride).ok_or(BAD_FILE)?;
            *length = frames;
        }
        let declared = dword(&info, 32);
        if frames == 0 || (declared != 0 && declared != frames) {
            return Err(BAD_FILE);
        }
        Ok(Self {
            file,
            native,
            codec: None,
            start: 0,
            size: frames as usize * stride as usize,
            segments: Some(segments.into()),
            frames: frames.into(),
        })
    }

    fn segment(&self, frame: u64) -> Option<(usize, u32)> {
        let segments = self.segments.as_ref()?;
        let frame = frame as u32;
        let i = segments.partition_point(|&(_, end)| end <= frame);
        let &(offset, end) = segments.get(i)?;
        let start = if i == 0 { 0 } else { segments[i - 1].1 };
        Some((
            offset as usize + (frame - start) as usize * self.native.stride() as usize,
            end - frame,
        ))
    }

    pub(super) fn attrs(&self, output: Format) -> Store {
        output.attrs(if output.subtype == ADPCM {
            self.codec.as_ref()
        } else {
            None
        })
    }

    pub(super) fn negotiate(&self, store: &Store) -> Hr<Format> {
        if self.codec.is_some() && store.id(SUBTYPE) == Ok(ADPCM) {
            if store.id(MAJOR) != Ok(AUDIO)
                || self
                    .attrs(self.native)
                    .0
                    .iter()
                    .any(|(key, expected)| store.get(*key).is_some_and(|v| v != expected))
            {
                return Err(INVALID_MEDIA);
            }
            return Ok(self.native);
        }
        self.native.negotiate(store)
    }

    pub(super) fn packet_start(&self, frame: u64, output: Format) -> u64 {
        if output.subtype == ADPCM
            && let Some(codec) = &self.codec
        {
            return frame - frame % u64::from(codec.samples);
        }
        frame
    }

    pub(super) fn packet(&self, frame: u64, output: Format) -> (u32, u32) {
        let mut limit = 1024;
        if let Some(c) = &self.codec {
            // Finish complete blocks to avoid replaying predictor history on the next read.
            limit = (limit / c.samples).max(1) * c.samples - c.skip(frame);
        } else if let Some((_, available)) = self.segment(frame) {
            limit = limit.min(available);
        }
        let count = (self.frames - frame).min(u64::from(limit)) as u32;
        if output.subtype == ADPCM
            && let Some(c) = &self.codec
        {
            return (count, c.range(frame, count, self.size).len() as u32);
        }
        (count, count * output.stride())
    }

    pub(super) fn time(&self, frame: u64) -> u64 {
        frame * TICKS / u64::from(self.native.rate)
    }

    pub(super) fn seek(&self, ticks: u64) -> u64 {
        // Invert the timestamp of the preceding frame, even at non-integral tick rates.
        if ticks >= self.time(self.frames) {
            return self.frames;
        }
        ((ticks + 1) * u64::from(self.native.rate) - 1) / TICKS
    }

    pub(super) fn read(
        &self,
        frame: u64,
        count: u32,
        output: Format,
        dst: &mut [u8],
        scratch: &mut Vec<u8>,
    ) -> Hr<()> {
        if let Some(codec) = &self.codec {
            let range = codec.range(frame, count, self.size);
            let pos = self.start + range.start;
            if output.subtype == ADPCM {
                return self.file.read(pos, dst);
            }
            scratch.resize(range.len(), 0);
            self.file.read(pos, scratch)?;
            return codec.decode(scratch, codec.skip(frame), output, dst);
        }
        let pos = if self.segments.is_some() {
            let (offset, available) = self.segment(frame).ok_or(BAD_FILE)?;
            if count > available {
                return Err(BAD_FILE);
            }
            offset
        } else {
            self.start + frame as usize * self.native.stride() as usize
        };
        if self.native == output {
            return self.file.read(pos, dst);
        }
        scratch.resize((count * self.native.stride()) as usize, 0);
        self.file.read(pos, scratch)?;
        self.native.convert(scratch, output, dst);
        Ok(())
    }
}

impl State {
    pub(super) fn media_type(&self, ptr: u64) -> Hr<&Store> {
        let obj = self.get(ptr)?;
        if !matches!(obj.kind, Kind::Type) {
            return Err(NO_INTERFACE);
        }
        Ok(&obj.attrs)
    }
}

impl System {
    pub(super) fn mf_media_type(&self, img: &mut Image, op: &str, p: u64, b: u64, c: u64) -> Hr {
        let attrs = self.mf.media_type(p)?;
        match op {
            "GetMajorType" => {
                out(img, b, 16)?.copy_from_slice(&attrs.id(MAJOR)?);
                Ok(0)
            }
            "IsCompressedFormat" => {
                put32(img, b, (attrs.u32(INDEPENDENT).unwrap_or(0) == 0) as u32)
            }
            "IsEqual" => {
                put32(img, c, 0)?;
                let other = self.mf.media_type(b)?;
                let mut flags = u32::from(
                    attrs.id(MAJOR).map_err(|_| INVALID)?
                        == other.id(MAJOR).map_err(|_| INVALID)?,
                );
                if attrs.id(SUBTYPE) == other.id(SUBTYPE) {
                    flags |= 2;
                }
                let (a, b) = if attrs.0.len() > other.0.len() {
                    (other, attrs)
                } else {
                    (attrs, other)
                };
                if a.0
                    .iter()
                    .all(|(k, v)| *k == USER_DATA || b.get(*k) == Some(v))
                {
                    flags |= 4;
                }
                if attrs.get(USER_DATA) == other.get(USER_DATA) {
                    flags |= 8;
                }
                put32(img, c, flags)?;
                Ok(u64::from(flags != 15))
            }
            _ => Err(0xc00d36b7),
        }
    }

    pub(super) fn mf_init_type(&mut self, img: &Image, p: u64, format: u64, size: u32) -> Hr {
        self.mf.media_type(p)?;
        if size < 18 {
            return Err(INVALID);
        }
        let bytes = read(img, format, size as usize)?;
        let (fmt, codec) = Format::parse(bytes).map_err(|_| INVALID)?;
        self.mf_replace(p, fmt.attrs(codec.as_ref()))
    }

    pub(super) fn mf_wave_format(
        &mut self,
        img: &mut Image,
        p: u64,
        dest: u64,
        len: u64,
        flags: u32,
    ) -> Hr {
        put64(img, dest, 0)?;
        out(img, len, 4)?;
        let attrs = self.mf.media_type(p)?;
        if attrs.id(MAJOR)? != AUDIO {
            return Err(INVALID);
        }
        let subtype = attrs.id(SUBTYPE)?;
        if !matches!(subtype, PCM | FLOAT | ADPCM) {
            return Err(INVALID_MEDIA);
        }
        let channels = attrs.u32(CHANNELS).unwrap_or(0);
        let extra = if subtype == ADPCM {
            let Some(Value::Blob(extra)) = attrs.get(USER_DATA) else {
                return Err(INVALID_MEDIA);
            };
            Adpcm::validate(
                channels,
                attrs.u32(BITS)?,
                attrs.u32(BLOCK)?,
                attrs.u32(AVG)?,
                extra,
            )
            .map_err(|_| INVALID_MEDIA)?;
            Some(extra.clone())
        } else {
            None
        };
        let extended = flags == 1 || (channels > 2 && attrs.get(MASK).is_some());
        let header = if extended { 40 } else { 18 };
        let size = header + extra.as_ref().map_or(0, |v| v.len());
        let mut bytes = [0; 40];
        let mask = attrs.u32(MASK).unwrap_or(match channels {
            1 => 4,
            2 => 3,
            _ => 0,
        });
        for (offset, value) in [
            (
                0,
                if extended {
                    0xfffe
                } else {
                    u32::from(subtype[0])
                },
            ),
            (2, channels),
            (12, attrs.u32(BLOCK).unwrap_or(0)),
            (14, attrs.u32(BITS).unwrap_or(0)),
            (16, (size - 18) as u32),
            (18, attrs.u32(VALID_BITS).unwrap_or(0)),
        ] {
            bytes[offset..offset + 2].copy_from_slice(
                &u16::try_from(value)
                    .map_err(|_| INVALID_MEDIA)?
                    .to_le_bytes(),
            );
        }
        bytes[4..8].copy_from_slice(&attrs.u32(RATE).unwrap_or(0).to_le_bytes());
        bytes[8..12].copy_from_slice(&attrs.u32(AVG).unwrap_or(0).to_le_bytes());
        bytes[20..24].copy_from_slice(&mask.to_le_bytes());
        bytes[24..].copy_from_slice(&subtype);
        let ptr = self
            .task_alloc_bytes(img, size as u64)
            .map_err(|_| OUT_OF_MEMORY)?;
        let data = out(img, ptr, size)?;
        data[..header].copy_from_slice(&bytes[..header]);
        if let Some(extra) = extra {
            data[header..].copy_from_slice(&extra);
        }
        put32(img, len, size as u32)?;
        put64(img, dest, ptr)
    }
}
