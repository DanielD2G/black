use super::super::content::Entry;
use super::*;
use std::cell::Cell;

pub(super) const STREAM: &[&str] = &[
    "GetCapabilities",
    "GetLength",
    "SetLength",
    "GetCurrentPosition",
    "SetCurrentPosition",
    "IsEndOfStream",
    "Read",
    "BeginRead",
    "EndRead",
    "Write",
    "BeginWrite",
    "EndWrite",
    "Seek",
    "Flush",
    "Close",
];
pub(super) const READER: &[&str] = &[
    "GetStreamSelection",
    "SetStreamSelection",
    "GetNativeMediaType",
    "GetCurrentMediaType",
    "SetCurrentMediaType",
    "SetCurrentPosition",
    "ReadSample",
    "Flush",
    "GetServiceForStream",
    "GetPresentationAttribute",
];
pub(super) const RESOLVER: &[&str] = &[
    "CreateObjectFromURL",
    "CreateObjectFromByteStream",
    "BeginCreateObjectFromURL",
    "EndCreateObjectFromURL",
    "BeginCreateObjectFromByteStream",
    "EndCreateObjectFromByteStream",
    "CancelObjectCreation",
];
pub(super) const SOURCE: &[&str] = &[
    "GetEvent",
    "BeginGetEvent",
    "EndGetEvent",
    "QueueEvent",
    "GetCharacteristics",
    "CreatePresentationDescriptor",
    "Start",
    "Stop",
    "Pause",
    "Shutdown",
];

const BAD_STREAM: u64 = 0xc00d36b3;
const BAD_FILE: u64 = 0xc00d36be;
const DENIED: u64 = 0x80070005;
const NOT_FOUND: u64 = 0x80070002;
const BAD_POSITION: u64 = 0xc00d36e5;

const ALL: u32 = 0xfffffffe;
const MEDIA_SOURCE: u32 = 0xffffffff;
const ASYNC_CALLBACK: Guid = guid(0x1e3dbeac_bb43_4c35_b507_cd644464c965);
pub(super) const DURATION: Guid = guid(0x6c990d33_bb8e_477a_8598_0d5d96fcd88a);
pub(super) const FILE_SIZE: Guid = guid(0x6c990d34_bb8e_477a_8598_0d5d96fcd88a);
const CHARACTERISTICS: Guid = guid(0x6d23f5c8_c5d7_4a9b_9971_5d11f8bca880);
const CLEAN_POINT: Guid = guid(0x9cdf01d8_a0f0_43ba_b077_eaa06cbd728a);
const DISCONTINUITY: Guid = guid(0x9cdf01d9_a0f0_43ba_b077_eaa06cbd728a);

pub(super) enum File {
    Installed(Entry),
    Temp(Vec<u8>),
    Embedded {
        file: Rc<File>,
        base: usize,
        cursor: Rc<Cell<u64>>,
    },
}

impl File {
    pub(super) fn len(&self) -> usize {
        match self {
            Self::Installed(entry) => entry.size,
            Self::Temp(bytes) => bytes.len(),
            Self::Embedded { file, base, .. } => file.len() - base,
        }
    }

    pub(super) fn read(&self, pos: usize, dst: &mut [u8]) -> Hr<()> {
        let len = self.len();
        if pos > len || dst.len() > len - pos {
            return Err(BAD_FILE);
        }
        match self {
            Self::Installed(entry) => entry.read(pos, dst).map_err(|_| BAD_FILE),
            Self::Temp(bytes) => {
                dst.copy_from_slice(&bytes[pos..pos + dst.len()]);
                Ok(())
            }
            Self::Embedded { file, base, cursor } => {
                let absolute = base + pos;
                file.read(absolute, dst)?;
                cursor.set((absolute + dst.len()) as u64);
                Ok(())
            }
        }
    }
}

pub(super) struct Stream {
    file: Option<Rc<File>>,
    cursor: Rc<Cell<u64>>,
}

impl Stream {
    fn new(file: Rc<File>) -> Self {
        Self {
            file: Some(file),
            cursor: Rc::default(),
        }
    }

    fn open_tracks(&self) -> Hr<Vec<Track>> {
        let file = self.file.as_ref().ok_or(SHUTDOWN)?;
        let origin = self.cursor.get();
        if origin >= file.len() as u64 {
            return Err(BAD_FILE);
        }
        // The probe is non-consuming. Later packet reads share the physical
        // cursor but always address the media relative to this fixed origin.
        let result = Track::open_all(Rc::new(File::Embedded {
            file: file.clone(),
            base: origin as usize,
            cursor: self.cursor.clone(),
        }));
        self.cursor.set(origin);
        result
    }

    pub(super) fn call(&mut self, img: &mut Image, cpu: &Cpu, op: &str) -> Hr {
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if op == "Close" {
            self.file = None;
            return Ok(0);
        }
        let file = self.file.as_ref().ok_or(SHUTDOWN)?;
        let length = file.len() as u64;
        let cursor = self.cursor.get();
        match op {
            "GetCapabilities" => put32(img, b, 5),
            "GetLength" => put64(img, b, length),
            "GetCurrentPosition" => put64(img, b, cursor),
            "SetCurrentPosition" => {
                self.cursor.set(b);
                Ok(0)
            }
            "IsEndOfStream" => put32(img, b, (cursor >= length) as u32),
            "Read" => {
                put32(img, d, 0)?;
                let n = length.saturating_sub(cursor).min(u64::from(c as u32));
                if n != 0 {
                    file.read(cursor as usize, out(img, b, n as usize)?)?;
                    self.cursor.set(cursor + n);
                }
                put32(img, d, n as u32)
            }
            "Seek" => {
                // CANCEL_PENDING_IO is the only defined flag. Reads here are synchronous.
                if d as u32 & !1 != 0 {
                    return Err(INVALID);
                }
                let base = match b as u32 {
                    0 => 0u64,
                    1 => cursor,
                    _ => return Err(INVALID),
                };
                let next = base.checked_add_signed(c as i64).ok_or(INVALID)?;
                let dest = arg(img, cpu, 5)?;
                if dest != 0 {
                    put64(img, dest, next)?;
                }
                self.cursor.set(next);
                Ok(0)
            }
            "Flush" => Ok(0),
            "SetLength" | "Write" => Err(DENIED),
            _ => Err(NOT_IMPL),
        }
    }
}

pub(super) struct Reader {
    channels: Vec<Channel>,
    pub(super) source: Option<u64>,
}

struct Channel {
    track: Track,
    selected: bool,
    frame: u64,
    delivered: u64,
    discontinuity: bool,
    reported_eos: bool,
}

impl Reader {
    fn index(&self, index: u32) -> Option<usize> {
        if (index as usize) < self.channels.len() {
            return Some(index as usize);
        }
        self.channels.iter().position(|s| s.track.accepts(index))
    }

    fn next(&self) -> Option<usize> {
        let mut oldest: Option<(u64, usize)> = None;
        let mut finished = None;
        for (i, stream) in self.channels.iter().enumerate() {
            if !stream.selected {
                continue;
            }
            if stream.frame >= stream.track.frames() {
                if !stream.reported_eos {
                    return Some(i);
                }
                finished.get_or_insert(i);
            } else if oldest.is_none_or(|(time, _)| stream.delivered < time) {
                // ANY_STREAM compares timestamps already handed to the client.
                oldest = Some((stream.delivered, i));
            }
        }
        oldest.map(|(_, i)| i).or(finished)
    }
}

impl State {
    pub(super) fn stream_mut(&mut self, p: u64) -> Hr<&mut Stream> {
        match &mut self.get_mut(p)?.kind {
            Kind::Stream(s) => Ok(s),
            _ => Err(NO_INTERFACE),
        }
    }

    fn reader_mut(&mut self, p: u64) -> Hr<&mut Reader> {
        match &mut self.get_mut(p)?.kind {
            Kind::Reader(r) => Ok(r),
            _ => Err(NO_INTERFACE),
        }
    }

    pub(super) fn source_call(&mut self, img: &mut Image, p: u64, b: u64, op: &str) -> Hr {
        let Kind::Source(source) = &mut self.get_mut(p)?.kind else {
            return Err(NO_INTERFACE);
        };
        match op {
            _ if source.is_none() => Err(SHUTDOWN),
            "Shutdown" => {
                *source = None;
                Ok(0)
            }
            "GetCharacteristics" => put32(img, b, 2),
            _ => Err(NOT_IMPL),
        }
    }
}

impl System {
    pub(super) fn mf_open(&mut self, img: &Image, url: u64) -> Hr<Rc<File>> {
        let name = super::super::string(img, url, true).map_err(|_| POINTER)?;
        let path = if name
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case("file:///"))
        {
            &name[8..]
        } else if name.contains("://") {
            return Err(0xc00d36c3);
        } else {
            &name
        };
        let path = self.files.path(path).map_err(|_| DENIED)?;
        self.mf.files.retain(|file| file.strong_count() > 0);
        if self.mf.files.len() >= 64 {
            return Err(OUT_OF_MEMORY);
        }
        let file = if let Some(bytes) = self.files.files.get(&path) {
            let used: usize = self
                .mf
                .files
                .iter()
                .filter_map(Weak::upgrade)
                .map(|f| match &*f {
                    File::Temp(bytes) => bytes.len(),
                    _ => 0,
                })
                .sum();
            if used + bytes.len() > 32 << 20 {
                return Err(OUT_OF_MEMORY);
            }
            File::Temp(bytes.to_vec())
        } else {
            let mount = self.files.mount.as_mut().ok_or(NOT_FOUND)?;
            let entry = mount.open(&path).map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    NOT_FOUND
                } else {
                    DENIED
                }
            })?;
            if entry.directory {
                return Err(DENIED);
            }
            File::Installed(entry)
        };
        let file = Rc::new(file);
        self.mf.files.push(Rc::downgrade(&file));
        Ok(file)
    }

    pub(super) fn mf_file(&mut self, img: &mut Image, cpu: &Cpu) -> Hr {
        let dest = arg(img, cpu, 5)?;
        put64(img, dest, 0)?;
        if cpu.gpr[1] as u32 != 1 || cpu.gpr[2] as u32 != 0 {
            return Err(DENIED);
        }
        if cpu.gpr[8] as u32 & !3 != 0 {
            return Err(INVALID);
        }
        let file = self.mf_open(img, cpu.gpr[9])?;
        self.mf_create(img, dest, Kind::Stream(Stream::new(file)), Store::default())
    }

    pub(super) fn mf_resolve(&mut self, img: &mut Image, cpu: &Cpu, op: &str) -> Hr {
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let (flags, props, slot) = match op {
            "CreateObjectFromURL" => (c as u32, d, 5),
            "CreateObjectFromByteStream" => (d as u32, arg(img, cpu, 5)?, 6),
            _ => return Err(NOT_IMPL),
        };
        let (kind, dest) = (arg(img, cpu, slot)?, arg(img, cpu, slot + 1)?);
        put32(img, kind, 2)?;
        put64(img, dest, 0)?;
        if props != 0 {
            return Err(NOT_IMPL);
        }
        if flags & 0x20000 != 0 {
            return Err(DENIED);
        }
        let object = match (flags & 3, slot) {
            (1, 5) => Kind::Source(Some(Track::open_all(self.mf_open(img, b)?)?)),
            (1, _) => Kind::Source(Some(self.mf.stream_mut(b)?.open_tracks()?)),
            (2, 5) => Kind::Stream(Stream::new(self.mf_open(img, b)?)),
            (2, _) => {
                if self.mf.stream_mut(b)?.file.is_none() {
                    return Err(SHUTDOWN);
                }
                self.mf.retain(b)?;
                put64(img, dest, b)?;
                return put32(img, kind, 1);
            }
            _ => return Err(INVALID),
        };
        self.mf_create(img, dest, object, Store::default())?;
        put32(img, kind, (flags & 3) - 1)
    }

    pub(super) fn mf_open_reader(
        &mut self,
        img: &mut Image,
        op: &str,
        p: u64,
        attrs: u64,
        dest: u64,
    ) -> Hr {
        put64(img, dest, 0)?;
        if self.mf.startups == 0 {
            return Err(0xc00d36b0);
        }
        if attrs != 0 && self.mf.attrs(attrs)?.get(ASYNC_CALLBACK).is_some() {
            return Err(NOT_IMPL);
        }
        let tracks = match op {
            "MFCreateSourceReaderFromURL" => Track::open_all(self.mf_open(img, p)?)?,
            "MFCreateSourceReaderFromByteStream" => self.mf.stream_mut(p)?.open_tracks()?,
            "MFCreateSourceReaderFromMediaSource" => match &self.mf.get(p)?.kind {
                Kind::Source(s) => s.clone().ok_or(SHUTDOWN)?,
                _ => return Err(NO_INTERFACE),
            },
            _ => return Err(NOT_IMPL),
        };
        let source = (op == "MFCreateSourceReaderFromMediaSource").then_some(p);
        let reader = Reader {
            channels: tracks
                .into_iter()
                .map(|track| Channel {
                    track,
                    selected: true,
                    frame: 0,
                    delivered: 0,
                    discontinuity: true,
                    reported_eos: false,
                })
                .collect(),
            source,
        };
        self.mf_create(img, dest, Kind::Reader(reader), Store::default())?;
        if let Some(source) = source {
            self.mf.retain(source)?;
        }
        Ok(0)
    }

    pub(super) fn mf_reader(&mut self, img: &mut Image, cpu: &Cpu, op: &str) -> Hr {
        let [p, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let index = b as u32;
        let shutdown = if let Kind::Reader(Reader {
            source: Some(source),
            ..
        }) = &self.mf.get(p)?.kind
        {
            !matches!(self.mf.get(*source)?.kind, Kind::Source(Some(_)))
        } else {
            false
        };
        if op == "ReadSample" {
            return self.mf_read_sample(img, cpu, shutdown);
        }
        if shutdown {
            return Err(SHUTDOWN);
        }
        let reader = self.mf.reader_mut(p)?;
        let slot = reader.index(index);
        match op {
            "SetCurrentPosition" => {
                if guid_at(img, b)? != [0; 16] {
                    return Err(0xc00d36c5);
                }
                let data = read(img, c, 24)?;
                if u16::from_le_bytes(data[..2].try_into().unwrap()) != 20 {
                    return Err(INVALID_TYPE);
                }
                let ticks = i64::from_le_bytes(data[8..16].try_into().unwrap());
                if ticks < 0 {
                    return Err(BAD_POSITION);
                }
                for channel in &mut reader.channels {
                    channel.frame = channel.track.seek(ticks as u64);
                    channel.delivered = 0;
                    channel.discontinuity = true;
                    channel.reported_eos = false;
                }
                Ok(0)
            }
            "GetPresentationAttribute" if index == MEDIA_SOURCE => {
                let value = match guid_at(img, c)? {
                    DURATION => Value::U64(
                        reader
                            .channels
                            .iter()
                            .map(|s| s.track.time(s.track.frames()))
                            .max()
                            .unwrap(),
                    ),
                    FILE_SIZE => Value::U64(reader.channels[0].track.file_size()),
                    CHARACTERISTICS => Value::U32(2),
                    _ => return Err(MISSING),
                };
                self.mf_variant(img, d, &value)
            }
            "GetServiceForStream" => {
                put64(img, arg(img, cpu, 5)?, 0)?;
                Err(0xc00d36ba)
            }
            "Flush" | "SetStreamSelection" => {
                let channels = if index == ALL {
                    &mut reader.channels[..]
                } else {
                    std::slice::from_mut(&mut reader.channels[slot.ok_or(BAD_STREAM)?])
                };
                for stream in channels {
                    if op == "Flush" {
                        stream.reported_eos = false;
                    } else if stream.selected != (c as u32 != 0) {
                        stream.selected = c as u32 != 0;
                        stream.discontinuity = true;
                        stream.reported_eos = false;
                    }
                }
                Ok(0)
            }
            "GetNativeMediaType" | "GetCurrentMediaType" => {
                let native = op == "GetNativeMediaType";
                let dest = if native { d } else { c };
                put64(img, dest, 0)?;
                let slot = slot.ok_or(BAD_STREAM)?;
                if native && !matches!(c as u32, 0 | u32::MAX) {
                    return Err(0xc00d36b9);
                }
                let attrs = reader.channels[slot].track.attrs(native);
                let ptr = self.mf_object(img, Kind::Type, Store::default())?;
                if let Err(hr) = self.mf_replace(ptr, attrs) {
                    self.mf_release(ptr)?;
                    return Err(hr);
                }
                put64(img, dest, ptr)
            }
            "GetStreamSelection" => put32(
                img,
                c,
                reader.channels[slot.ok_or(BAD_STREAM)?].selected as u32,
            ),
            "SetCurrentMediaType" => {
                let slot = slot.ok_or(BAD_STREAM)?;
                if c != 0 {
                    return Err(INVALID);
                }
                let mut track = reader.channels[slot].track.clone();
                track.negotiate(self.mf.media_type(d)?)?;
                self.mf.reader_mut(p)?.channels[slot].track = track;
                Ok(0)
            }
            "GetPresentationAttribute" => Err(if slot.is_some() { MISSING } else { BAD_STREAM }),
            _ => Err(NOT_IMPL),
        }
    }

    fn mf_read_sample(&mut self, img: &mut Image, cpu: &Cpu, shutdown: bool) -> Hr {
        let [p, b, c, actual] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let (flags, time, dest) = (arg(img, cpu, 5)?, arg(img, cpu, 6)?, arg(img, cpu, 7)?);
        put64(img, dest, 0)?;
        put32(img, flags, 0)?;
        if time != 0 {
            put64(img, time, 0)?;
        }
        let reader = self.mf.reader_mut(p)?;
        let any = b as u32 == ALL;
        let slot = if any {
            reader.next()
        } else {
            reader.index(b as u32)
        };
        let selected = slot.filter(|&i| reader.channels[i].selected);
        if actual != 0 {
            put32(img, actual, selected.map_or(b as u32, |i| i as u32))?;
        }
        if shutdown {
            put32(img, flags, 1)?;
            return Err(SHUTDOWN);
        }
        let Some(slot) = selected else {
            put32(img, flags, 1)?;
            return Err(if any || slot.is_some() {
                INVALID_REQUEST
            } else {
                BAD_STREAM
            });
        };
        if c as u32 > 1 {
            return Err(INVALID);
        }
        let channel = &mut reader.channels[slot];
        if channel.frame >= channel.track.frames() {
            channel.reported_eos = true;
            return put32(img, flags, 2);
        }
        if c as u32 == 1 {
            return Ok(0);
        }
        let frame = channel.track.packet_start(channel.frame);
        let (count, len) = channel.track.packet(frame);
        let start = channel.track.time(frame);
        let next = frame + u64::from(count);
        let duration = channel.track.time(next) - start;
        let track = channel.track.clone();
        let discontinuity = channel.discontinuity;

        let buffer = self.mf_buffer(img, len, 0)?;
        let result = (|| {
            let buf = self.mf.buffer_mut(buffer)?;
            buf.len = len;
            let dst = out(img, buf.data, len as usize)?;
            track.read(frame, count, dst, &mut self.mf.scratch)?;
            let sample = Sample {
                time: Some(start),
                duration: Some(duration),
                buffers: vec![buffer],
                flags: 0,
            };
            let mut attrs = Vec::with_capacity(2);
            attrs.push((CLEAN_POINT, Value::U32(1)));
            if discontinuity {
                attrs.push((DISCONTINUITY, Value::U32(1)));
            }
            self.mf_object(img, Kind::Sample(sample), Store(attrs))
        })();
        let ptr = match result {
            Ok(ptr) => ptr,
            Err(hr) => {
                self.mf_release(buffer)?;
                put32(img, flags, 1)?;
                return Err(hr);
            }
        };
        if time != 0 {
            put64(img, time, start)?;
        }
        put64(img, dest, ptr)?;
        let channel = &mut self.mf.reader_mut(p)?.channels[slot];
        channel.frame = next;
        channel.delivered = start;
        channel.discontinuity = false;
        Ok(0)
    }
}
impl System {
    pub(in crate::win) fn open_local_video(&mut self, img: &Image, name: u64) -> Hr<Video> {
        let file = self.mf_open(img, name)?;
        let (form, chunks) = riff::Chunks::open(&file)?;
        if &form != b"AVI " {
            return Err(riff::UNSUPPORTED_FORMAT);
        }
        Video::parse(file, chunks, false).map(|(video, _)| video)
    }
}
