use super::*;
use riff::{BAD_FILE, Chunks, UNSUPPORTED_FORMAT, dword, word};
use wave::{INDEPENDENT, MAJOR, SUBTYPE};

pub(super) const VIDEO: Guid = guid(0x73646976_0000_0010_8000_00aa00389b71);
pub(super) const RGB24: Guid = guid(0x00000014_0000_0010_8000_00aa00389b71);
pub(super) const RGB32: Guid = guid(0x00000016_0000_0010_8000_00aa00389b71);
pub(super) const SIZE: Guid = guid(0x1652c33d_d6b2_4012_b834_72030849a37d);
pub(super) const RATE: Guid = guid(0xc459a2e8_3d2c_4e44_b132_fee5156c7bb0);
pub(super) const STRIDE: Guid = guid(0x644b4e48_1e02_4516_b0eb_c01ca9d49ac6);
const ASPECT: Guid = guid(0xc6376a1e_8d0a_4027_be45_6d9a0ad39bb6);
const INTERLACE: Guid = guid(0xe2724bb8_e676_4806_b4b2_a8d6efb44ccd);
const SAMPLE_SIZE: Guid = guid(0xdad3ab78_1990_408b_bce2_ebae73dacc10);
const FIXED: Guid = guid(0xb8ebefaf_b718_4e04_b0a9_116775e3321b);
const MAX_FRAMES: usize = 1 << 18;

fn pair(a: u32, b: u32) -> Value {
    Value::U64((u64::from(a) << 32) | u64::from(b))
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Layout {
    subtype: Guid,
    bottom_up: bool,
    stride: u32,
}

impl Layout {
    fn new(subtype: Guid, bottom_up: bool, width: u32) -> Hr<Self> {
        let bytes = match subtype {
            RGB24 => 3,
            RGB32 => 4,
            _ => return Err(INVALID_MEDIA),
        };
        let stride = width
            .checked_mul(bytes)
            .filter(|n| *n <= i32::MAX as u32 - 3)
            .ok_or(INVALID_MEDIA)?
            .next_multiple_of(4);
        Ok(Self {
            subtype,
            bottom_up,
            stride,
        })
    }

    fn signed_stride(self) -> u32 {
        if self.bottom_up {
            self.stride.wrapping_neg()
        } else {
            self.stride
        }
    }
}

#[derive(Clone)]
pub(in crate::win) struct Video {
    pub(super) file: Rc<File>,
    offsets: Rc<[u32]>,
    width: u32,
    height: u32,
    rate: u32,
    scale: u32,
    native: Layout,
    current: Layout,
}

// Keep the read-ahead local to indexing. Nested rec lists use the same
// window, and large RGB frames still skip straight to the next header.
fn movie_headers(
    file: &File,
    end: usize,
    frame_size: usize,
) -> impl FnMut(usize, &mut [u8]) -> Hr<()> {
    const WINDOW: usize = 16 * 1024;
    // For sparse headers, fit just LIST + rec + the first packet header.
    let window = if frame_size > WINDOW / 8 {
        8 + 4 + 8
    } else {
        WINDOW
    };
    let mut bytes = Vec::new();
    let mut start = 0;
    move |pos, dst| {
        if matches!(file, File::Temp(_)) {
            return file.read(pos, dst);
        }
        if pos < start || pos + dst.len() > start + bytes.len() {
            start = pos;
            bytes.resize((end - pos).min(window), 0);
            if file.read(start, &mut bytes).is_err() {
                // A skipped payload need not be readable to index its header.
                bytes.clear();
                return file.read(pos, dst);
            }
        }
        dst.copy_from_slice(&bytes[pos - start..pos - start + dst.len()]);
        Ok(())
    }
}

fn frames(
    read: &mut impl FnMut(usize, &mut [u8]) -> Hr<()>,
    mut list: Chunks,
    offsets: &mut Vec<u32>,
    audio: &mut Option<Vec<(u32, u32)>>,
    size: usize,
    nested: bool,
    budget: &mut usize,
) -> Hr<()> {
    while let Some(chunk) = list.next_with(&mut *read)? {
        *budget = budget.checked_sub(1).ok_or(BAD_FILE)?;
        match &chunk.id {
            b"00db" | b"00dc" => {
                if chunk.len != size
                    || offsets.len() + audio.as_ref().map_or(0, |a| 2 * a.len()) >= MAX_FRAMES
                {
                    return Err(BAD_FILE);
                }
                offsets.push(u32::try_from(chunk.start).map_err(|_| BAD_FILE)?);
            }
            b"01wb" => {
                let segments = audio.as_mut().ok_or(UNSUPPORTED_FORMAT)?;
                if offsets.len() + 2 * (segments.len() + 1) > MAX_FRAMES || chunk.len == 0 {
                    return Err(BAD_FILE);
                }
                segments.push((
                    u32::try_from(chunk.start).map_err(|_| BAD_FILE)?,
                    chunk.len as u32,
                ));
            }
            b"JUNK" | b"idx1" => {}
            b"LIST" if !nested => {
                let (id, rec) = chunk.list_with(&mut *read)?;
                if &id != b"rec " {
                    return Err(UNSUPPORTED_FORMAT);
                }
                frames(read, rec, offsets, audio, size, true, budget)?;
            }
            _ => return Err(UNSUPPORTED_FORMAT),
        }
    }
    Ok(())
}

impl Video {
    pub(super) fn parse(
        file: Rc<File>,
        mut root: Chunks,
        allow_audio: bool,
    ) -> Hr<(Self, Option<Wave>)> {
        let (mut headers, mut movie) = (None, None);
        while let Some(chunk) = root.next(&file)? {
            if &chunk.id != b"LIST" {
                continue;
            }
            let (id, list) = chunk.list(&file)?;
            match &id {
                b"hdrl" if headers.is_none() => headers = Some(list),
                b"movi" if movie.is_none() => movie = Some(list),
                b"hdrl" | b"movi" => return Err(BAD_FILE),
                _ => {}
            }
        }
        let mut headers = headers.ok_or(BAD_FILE)?;
        let (mut main, mut stream, mut audio) = (None, None, None);
        while let Some(chunk) = headers.next(&file)? {
            match &chunk.id {
                b"avih" if main.is_none() => main = Some(chunk.prefix::<56>(&file)?),
                b"avih" => return Err(BAD_FILE),
                b"LIST" => {
                    let (id, list) = chunk.list(&file)?;
                    if &id == b"strl" {
                        if stream.is_none() {
                            stream = Some(list);
                        } else if allow_audio && audio.is_none() {
                            audio = Some(list);
                        } else {
                            return Err(UNSUPPORTED_FORMAT);
                        }
                    }
                }
                _ => {}
            }
        }
        let main = main.ok_or(BAD_FILE)?;
        if dword(&main, 24) != 1 + u32::from(audio.is_some()) || dword(&main, 12) & 0x20 != 0 {
            return Err(UNSUPPORTED_FORMAT);
        }
        let mut stream = stream.ok_or(BAD_FILE)?;
        let (mut header, mut bitmap) = (None, None);
        while let Some(chunk) = stream.next(&file)? {
            match &chunk.id {
                b"strh" if header.is_none() => header = Some(chunk.prefix::<56>(&file)?),
                b"strf" if bitmap.is_none() => {
                    let dib = chunk.prefix::<40>(&file)?;
                    if !(40..=chunk.len).contains(&(dword(&dib, 0) as usize)) {
                        return Err(BAD_FILE);
                    }
                    bitmap = Some(dib);
                }
                b"strf" | b"strh" => return Err(BAD_FILE),
                _ => {}
            }
        }
        let h = header.ok_or(BAD_FILE)?;
        let dib = bitmap.ok_or(BAD_FILE)?;
        if &h[..4] != b"vids" || dword(&h, 28) != 0 || dword(&dib, 16) != 0 {
            return Err(UNSUPPORTED_FORMAT);
        }
        let (scale, rate) = (dword(&h, 20), dword(&h, 24));
        let width = dword(&dib, 4);
        let signed_height = dword(&dib, 8) as i32;
        let height = signed_height.unsigned_abs();
        if !(1..=8192).contains(&width)
            || !(1..=8192).contains(&height)
            || width != dword(&main, 32)
            || height != dword(&main, 36)
            || word(&dib, 12) != 1
            || rate == 0
            || scale == 0
            || u64::from(rate) > u64::from(scale) * 1000
            || u64::from(scale) > u64::from(rate) * 3600
        {
            return Err(BAD_FILE);
        }
        let subtype = match word(&dib, 14) {
            24 => RGB24,
            32 => RGB32,
            _ => return Err(UNSUPPORTED_FORMAT),
        };
        let native = Layout::new(subtype, signed_height > 0, width)?;
        let size = native.stride * height;
        if size > 64 << 20 || (dword(&dib, 20) != 0 && dword(&dib, 20) != size) {
            return Err(BAD_FILE);
        }
        let mut offsets = Vec::new();
        let mut segments = audio.as_ref().map(|_| Vec::new());
        let mut budget = MAX_FRAMES * 2;
        let movie = movie.ok_or(BAD_FILE)?;
        frames(
            &mut movie_headers(&file, movie.end, size as usize),
            movie,
            &mut offsets,
            &mut segments,
            size as usize,
            false,
            &mut budget,
        )?;
        if offsets.is_empty()
            || [dword(&main, 16), dword(&h, 32)]
                .iter()
                .any(|&n| n != 0 && n as usize != offsets.len())
        {
            return Err(BAD_FILE);
        }
        let audio = audio
            .zip(segments)
            .map(|(header, segments)| Wave::interleaved(file.clone(), header, segments))
            .transpose()?;
        Ok((
            Self {
                file,
                offsets: offsets.into(),
                width,
                height,
                rate,
                scale,
                native,
                current: native,
            },
            audio,
        ))
    }

    pub(in crate::win) fn frames(&self) -> u64 {
        self.offsets.len() as u64
    }
    pub(in crate::win) fn len(&self) -> u32 {
        self.current.stride * self.height
    }

    pub(in crate::win) fn time(&self, index: u64) -> u64 {
        (u128::from(index) * 10_000_000 * u128::from(self.scale) / u128::from(self.rate)) as u64
    }

    pub(in crate::win) fn seek(&self, ticks: u64) -> u64 {
        let frame = ((u128::from(ticks) + 1) * u128::from(self.rate) - 1)
            / (u128::from(self.scale) * 10_000_000);
        frame.min(u128::from(self.frames())) as u64
    }

    pub(super) fn attrs(&self, native: bool) -> Store {
        let layout = if native { self.native } else { self.current };
        Store(vec![
            (MAJOR, Value::Id(VIDEO)),
            (SUBTYPE, Value::Id(layout.subtype)),
            (SIZE, pair(self.width, self.height)),
            (RATE, pair(self.rate, self.scale)),
            (ASPECT, pair(1, 1)),
            (INTERLACE, Value::U32(2)),
            (STRIDE, Value::U32(layout.signed_stride())),
            (SAMPLE_SIZE, Value::U32(layout.stride * self.height)),
            (FIXED, Value::U32(1)),
            (INDEPENDENT, Value::U32(1)),
        ])
    }

    pub(super) fn negotiate(&mut self, attrs: &Store) -> Hr<()> {
        if attrs.id(MAJOR) != Ok(VIDEO) {
            return Err(INVALID_MEDIA);
        }
        let subtype = attrs.id(SUBTYPE).map_err(|_| INVALID_MEDIA)?;
        let mut next = Layout::new(subtype, self.native.bottom_up, self.width)?;
        if let Ok(stride) = attrs.u32(STRIDE) {
            next.bottom_up = (stride as i32) < 0;
        }
        for (key, value) in [
            (SIZE, pair(self.width, self.height)),
            (RATE, pair(self.rate, self.scale)),
            (STRIDE, Value::U32(next.signed_stride())),
            (SAMPLE_SIZE, Value::U32(next.stride * self.height)),
        ] {
            if attrs.get(key).is_some_and(|v| *v != value) {
                return Err(INVALID_MEDIA);
            }
        }
        if next.stride * self.height > 64 << 20 {
            return Err(INVALID_MEDIA);
        }
        self.current = next;
        Ok(())
    }

    pub(super) fn read(&self, frame: u64, dst: &mut [u8], scratch: &mut Vec<u8>) -> Hr<()> {
        let pos = *self.offsets.get(frame as usize).ok_or(BAD_FILE)? as usize;
        if self.native == self.current {
            return self.file.read(pos, dst);
        }
        let pitch = self.native.stride as usize;
        scratch.resize(pitch * self.height as usize, 0);
        self.file.read(pos, scratch)?;
        for (i, row) in dst
            .chunks_exact_mut(self.current.stride as usize)
            .enumerate()
        {
            let src_y = if self.native.bottom_up == self.current.bottom_up {
                i
            } else {
                self.height as usize - 1 - i
            };
            let src = &scratch[src_y * pitch..(src_y + 1) * pitch];
            match (self.native.subtype, self.current.subtype) {
                (RGB24, RGB32) => {
                    for (s, d) in src
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .zip(row.as_chunks_mut::<4>().0)
                    {
                        d.copy_from_slice(&[s[0], s[1], s[2], 0xff]);
                    }
                }
                (RGB32, RGB24) => {
                    for (s, d) in src
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .zip(row.as_chunks_mut::<3>().0)
                    {
                        d.copy_from_slice(&s[..3]);
                    }
                    row[self.width as usize * 3..].fill(0);
                }
                _ => row.copy_from_slice(src),
            }
        }
        Ok(())
    }
}

pub(super) fn image(img: &mut Image, cpu: &Cpu, op: &str) -> Hr {
    let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
    match op {
        "MFGetStrideForBitmapInfoHeader" => {
            put32(img, c, 0)?;
            let subtype = match a as u32 {
                20 => RGB24,
                22 => RGB32,
                _ => return Err(INVALID_MEDIA),
            };
            put32(
                img,
                c,
                Layout::new(subtype, true, b as u32)?.signed_stride(),
            )
        }
        "MFCalculateImageSize" => {
            put32(img, d, 0)?;
            let format = Layout::new(guid_at(img, a)?, false, b as u32).map_err(|_| INVALID)?;
            put32(img, d, format.stride.checked_mul(c as u32).ok_or(INVALID)?)
        }
        "MFCopyImage" => {
            let width = arg(img, cpu, 5)? as u32 as usize;
            let rows = arg(img, cpu, 6)? as u32 as usize;
            if width == 0 || rows == 0 {
                return Ok(0);
            }
            if rows > 65536 || width * rows > 256 << 20 {
                return Err(INVALID);
            }
            let span = |ptr: u64, stride: u64| -> Hr<(u64, usize)> {
                let last = i64::from(stride as i32) * (rows as i64 - 1);
                Ok((
                    ptr.checked_add_signed(last.min(0)).ok_or(POINTER)?,
                    last.unsigned_abs() as usize + width,
                ))
            };
            let (src, n) = span(c, d)?;
            let (dest, m) = span(a, b)?;
            let src = img.offset(src, n).map_err(|_| POINTER)?;
            let dest = img.writable(dest, m).map_err(|_| POINTER)?;
            for row in 0..rows {
                let offset = |stride: i32| {
                    if stride < 0 {
                        (rows - 1 - row) * stride.unsigned_abs() as usize
                    } else {
                        row * stride as usize
                    }
                };
                let from = src + offset(d as i32);
                img.mem
                    .copy_within(from..from + width, dest + offset(b as i32));
            }
            Ok(0)
        }
        _ => Err(NOT_IMPL),
    }
}
impl Video {
    pub(in crate::win) fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    pub(in crate::win) fn seconds_per_frame(&self) -> f64 {
        f64::from(self.scale) / f64::from(self.rate)
    }

    pub(in crate::win) fn dib(&self, frame: u64) -> Hr<Vec<u8>> {
        let mut dst = vec![0u8; 40 + self.len() as usize];
        let height = if self.native.bottom_up {
            self.height
        } else {
            self.height.wrapping_neg()
        };
        let bits = if self.native.subtype == RGB24 {
            24u32
        } else {
            32
        };
        for (i, n) in [40, self.width, height, 1 | (bits << 16), 0, self.len()]
            .into_iter()
            .enumerate()
        {
            dst[i * 4..i * 4 + 4].copy_from_slice(&n.to_le_bytes());
        }
        self.read(frame, &mut dst[40..], &mut Vec::new())?;
        Ok(dst)
    }
}

#[test]
fn movie_header_crossing_window_refreshes_inside_list() {
    let end = 16 * 1024 + 24;
    let cursor = Rc::new(std::cell::Cell::new(0));
    let file = File::Embedded {
        file: Rc::new(File::Temp((0..end + 100).map(|n| n as u8).collect())),
        base: 8,
        cursor: cursor.clone(),
    };
    let mut read = movie_headers(&file, end, 1024);
    let mut dst = [0; 8];
    read(0, &mut dst).unwrap();
    assert_eq!(dst, [8, 9, 10, 11, 12, 13, 14, 15]);
    read(16 * 1024 - 4, &mut dst).unwrap();
    assert_eq!(dst, [4, 5, 6, 7, 8, 9, 10, 11]);
    assert_eq!(cursor.get(), (end + 8) as u64);
}
