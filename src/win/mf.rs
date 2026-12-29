use super::{Cpu, Image, System};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

mod attributes;
mod avi;
mod startup;
pub(super) use avi::Video;
mod riff;
mod track;
use track::Track;
mod sample;
mod source;
mod wave;
use attributes::{Store, Value};
use sample::{Buffer, Sample};
use source::{File, Reader, Stream};
use wave::Wave;

pub(super) type Hr<T = u64> = Result<T, u64>;
pub(super) type Guid = [u8; 16];

pub(super) const NOT_IMPL: u64 = 0x80004001;
pub(super) const NO_INTERFACE: u64 = 0x80004002;
pub(super) const POINTER: u64 = 0x80004003;
pub(super) const OUT_OF_MEMORY: u64 = 0x8007000e;
pub(super) const INVALID: u64 = 0x80070057;
const INVALID_REQUEST: u64 = 0xc00d36b2;
const INVALID_MEDIA: u64 = 0xc00d36b4;
const INVALID_TYPE: u64 = 0xc00d36bd;
const MISSING: u64 = 0xc00d36e6;
const SHUTDOWN: u64 = 0xc00d3e85;
const PLATFORM: &str = "mfplat.dll";
const READWRITE: &str = "mfreadwrite.dll";
pub(super) const UNKNOWN: Guid = guid(0x00000000_0000_0000_c000_000000000046);
const ATTRIBUTES: Guid = guid(0x2cd2d921_c447_44a7_a13c_4adabfc247e3);

pub(super) const fn guid(id: u128) -> Guid {
    let [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p] = id.to_be_bytes();
    [d, c, b, a, f, e, h, g, i, j, k, l, m, n, o, p]
}

pub(super) fn read(img: &Image, ptr: u64, n: usize) -> Hr<&[u8]> {
    let i = img.offset(ptr, n).map_err(|_| POINTER)?;
    Ok(&img.mem[i..i + n])
}

pub(super) fn guid_at(img: &Image, ptr: u64) -> Hr<Guid> {
    Ok(read(img, ptr, 16)?.try_into().unwrap())
}

pub(super) fn out(img: &mut Image, ptr: u64, n: usize) -> Hr<&mut [u8]> {
    let i = img.writable(ptr, n).map_err(|_| POINTER)?;
    Ok(&mut img.mem[i..i + n])
}

pub(super) fn put32(img: &mut Image, ptr: u64, n: u32) -> Hr {
    out(img, ptr, 4)?.copy_from_slice(&n.to_le_bytes());
    Ok(0)
}

pub(super) fn put64(img: &mut Image, ptr: u64, n: u64) -> Hr {
    img.put64(ptr, n).map_err(|_| POINTER)?;
    Ok(0)
}

pub(super) fn arg(img: &Image, cpu: &Cpu, n: u64) -> Hr {
    img.read64(cpu.gpr[4].wrapping_add(8 * n))
        .map_err(|_| POINTER)
}

#[derive(Default)]
pub(super) struct State {
    startups: u32,
    tables: [u64; 12],
    queue: startup::Queue,
    codecs: wave::acm::Codecs,
    next_token: u32,
    objects: BTreeMap<u64, Object>,
    files: Vec<Weak<File>>,
    blob_bytes: usize,
    scratch: Vec<u8>,
}

struct Object {
    refs: u32,
    owner: Option<(u32, u32)>,
    attrs: Store,
    kind: Kind,
}

enum Kind {
    Attributes,
    Type,
    Sample(Sample),
    Buffer(Buffer),
    Reader(Reader),
    Stream(Stream),
    Resolver,
    Source(Option<Vec<Track>>),
    Async(startup::Async),
    Manager(u32),
    Allocator(u32),
    Sync(Vec<Track>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Interface {
    Attributes,
    Type,
    Sample,
    Buffer,
    Reader,
    Stream,
    Resolver,
    Source,
    Async,
    Manager,
    Allocator,
    Sync,
}

impl Kind {
    fn interface(&self) -> Interface {
        match self {
            Self::Attributes => Interface::Attributes,
            Self::Type => Interface::Type,
            Self::Sample(_) => Interface::Sample,
            Self::Buffer(_) => Interface::Buffer,
            Self::Reader(_) => Interface::Reader,
            Self::Stream(_) => Interface::Stream,
            Self::Resolver => Interface::Resolver,
            Self::Source(_) => Interface::Source,
            Self::Async(_) => Interface::Async,
            Self::Manager(_) => Interface::Manager,
            Self::Allocator(_) => Interface::Allocator,
            Self::Sync(_) => Interface::Sync,
        }
    }
}

const COM: &[&str] = &["QueryInterface", "AddRef", "Release"];
const TYPE_METHODS: &[&str] = &[
    "GetMajorType",
    "IsCompressedFormat",
    "IsEqual",
    "GetRepresentation",
    "FreeRepresentation",
];

impl Interface {
    fn iid(self) -> Guid {
        match self {
            Self::Attributes => ATTRIBUTES,
            Self::Type => guid(0x44ae0fa8_ea31_4109_8d2e_4cae4997c555),
            Self::Sample => guid(0xc40a00f2_b93a_4d80_ae8c_5a1c634f58e4),
            Self::Buffer => guid(0x045fa593_8799_42b8_bc8d_8968c6453507),
            Self::Reader => guid(0x70ae66f2_c809_4e4f_8915_bdcb406b7993),
            Self::Stream => guid(0xad4c1b00_4bf7_422f_9175_756693d9130d),
            Self::Resolver => guid(0xfbe5a32d_a497_4b61_bb85_97b1a848a6e3),
            Self::Async => guid(0xac6b7889_0740_4d51_8619_905994a55cc6),
            Self::Manager => guid(0xeb533d5d_2db6_40f8_97a9_494692014f07),
            Self::Allocator => startup::EXT_ALLOCATOR,
            Self::Sync => guid(0x9397f121_7705_4dc9_b049_98b698188414),
            Self::Source => guid(0x279a808d_aec7_40c8_9c6b_a6b492c78a66),
        }
    }

    fn has_attributes(self) -> bool {
        matches!(self, Self::Attributes | Self::Type | Self::Sample)
    }

    fn methods(self) -> &'static [&'static str] {
        match self {
            Self::Attributes => &[],
            Self::Type => TYPE_METHODS,
            Self::Sample => sample::SAMPLE,
            Self::Buffer => sample::BUFFER,
            Self::Reader => source::READER,
            Self::Stream => source::STREAM,
            Self::Resolver => source::RESOLVER,
            Self::Source => source::SOURCE,
            Self::Async => startup::ASYNC,
            Self::Manager => startup::DXGI,
            Self::Allocator => startup::ALLOCATOR,
            Self::Sync => startup::SYNC,
        }
    }

    fn dll(self) -> &'static str {
        if self == Self::Reader {
            READWRITE
        } else {
            PLATFORM
        }
    }
}

pub(super) fn exports(dll: &str, op: &str) -> bool {
    if let Some(method) = op.strip_prefix("MF::") {
        return match dll {
            PLATFORM => [
                COM,
                attributes::METHODS,
                TYPE_METHODS,
                sample::SAMPLE,
                sample::BUFFER,
                source::STREAM,
                source::RESOLVER,
                source::SOURCE,
                startup::ASYNC,
                startup::DXGI,
                startup::ALLOCATOR,
                startup::SYNC,
            ]
            .iter()
            .any(|methods| methods.contains(&method)),
            READWRITE => COM.contains(&method) || source::READER.contains(&method),
            _ => false,
        };
    }
    match dll {
        PLATFORM => matches!(
            op,
            "MFStartup"
                | "MFAverageTimePerFrameToFrameRate"
                | "MFCreateAsyncResult"
                | "MFInvokeCallback"
                | "MFTEnumEx"
                | "MFCreateDXGIDeviceManager"
                | "MFCreateVideoSampleAllocatorEx"
                | "MFShutdown"
                | "MFGetSystemTime"
                | "MFCreateAttributes"
                | "MFCreateMediaType"
                | "MFCreateSample"
                | "MFCreateMemoryBuffer"
                | "MFCreateAlignedMemoryBuffer"
                | "MFCalculateImageSize"
                | "MFGetStrideForBitmapInfoHeader"
                | "MFCopyImage"
                | "MFCreateFile"
                | "MFCreateSourceResolver"
                | "MFInitMediaTypeFromWaveFormatEx"
                | "MFCreateWaveFormatExFromMFMediaType"
        ),
        READWRITE => matches!(
            op,
            "MFCreateSinkWriterFromURL"
                | "MFCreateSourceReaderFromURL"
                | "MFCreateSourceReaderFromByteStream"
                | "MFCreateSourceReaderFromMediaSource"
        ),
        "mf.dll" => matches!(
            op,
            "MFGetService" | "MFCreateSourceResolver" | "MFShutdownObject"
        ),
        "wmvcore.dll" => op == "WMCreateSyncReader",
        _ => false,
    }
}

impl State {
    fn get(&self, p: u64) -> Hr<&Object> {
        self.objects.get(&p).ok_or(POINTER)
    }

    fn get_mut(&mut self, p: u64) -> Hr<&mut Object> {
        self.objects.get_mut(&p).ok_or(POINTER)
    }

    fn retain(&mut self, ptr: u64) -> Hr {
        let obj = self.get_mut(ptr)?;
        obj.refs = obj.refs.saturating_add(1);
        Ok(obj.refs.into())
    }

    fn query(&mut self, img: &mut Image, ptr: u64, iid: Guid, dest: u64) -> Hr {
        put64(img, dest, 0)?;
        let interface = self.get(ptr)?.kind.interface();
        if iid != UNKNOWN
            && iid != interface.iid()
            && !(iid == startup::BASE_ALLOCATOR && interface == Interface::Allocator)
            && !(iid == ATTRIBUTES && interface.has_attributes())
        {
            return Err(NO_INTERFACE);
        }
        self.retain(ptr)?;
        put64(img, dest, ptr)
    }
}

impl System {
    fn mf_table(&mut self, img: &mut Image, interface: Interface) -> Hr {
        let slot = interface as usize;
        if self.mf.tables[slot] != 0 {
            return Ok(self.mf.tables[slot]);
        }
        let parent = if interface.has_attributes() {
            attributes::METHODS
        } else {
            &[]
        };
        let methods = COM.iter().chain(parent).chain(interface.methods());
        let module = self.module(interface.dll()).ok_or(NOT_IMPL)?;
        let mut entries = Vec::new();
        for name in methods {
            let addr = self
                .resolve(img, module, format!("MF::{name}"))
                .map_err(|_| OUT_OF_MEMORY)?;
            if addr == 0 {
                return Err(NOT_IMPL);
            }
            entries.extend_from_slice(&addr.to_le_bytes());
        }
        let table = self
            .alloc(img, entries.len() as u64)
            .map_err(|_| OUT_OF_MEMORY)?;
        out(img, table, entries.len())?.copy_from_slice(&entries);
        self.mf.tables[slot] = table;
        Ok(table)
    }

    fn mf_object(&mut self, img: &mut Image, kind: Kind, attrs: Store) -> Hr {
        if self.mf.objects.len() >= 4096 {
            return Err(OUT_OF_MEMORY);
        }
        let table = self.mf_table(img, kind.interface())?;
        let ptr = self.alloc(img, 8).map_err(|_| OUT_OF_MEMORY)?;
        put64(img, ptr, table)?;
        self.mf.objects.insert(
            ptr,
            Object {
                refs: 1,
                owner: None,
                attrs,
                kind,
            },
        );
        Ok(ptr)
    }

    fn mf_create(&mut self, img: &mut Image, dest: u64, kind: Kind, attrs: Store) -> Hr {
        put64(img, dest, 0)?;
        let ptr = self.mf_object(img, kind, attrs)?;
        put64(img, dest, ptr)
    }

    pub(super) fn mf_release(&mut self, ptr: u64) -> Hr {
        let mut current = ptr;
        let mut pending = Vec::new();
        loop {
            let obj = self.mf.get_mut(current)?;
            obj.refs -= 1;
            let refs = u64::from(obj.refs);
            if refs == 0 {
                let obj = self.mf.objects.remove(&current).unwrap();
                self.free(current);
                for (_, value) in obj.attrs.0 {
                    self.mf.blob_bytes -= value.bytes();
                    if let Value::Unknown(other) = value {
                        pending.push(other);
                    }
                }
                match obj.kind {
                    Kind::Buffer(buf) => {
                        let _ = self.aligned_free(buf.data);
                    }
                    Kind::Sample(s) => pending.extend(s.buffers),
                    Kind::Reader(reader) => pending.extend(reader.source),
                    Kind::Async(result) => {
                        for p in [result.object, result.state, result.callback] {
                            if self.mf.objects.contains_key(&p) {
                                pending.push(p);
                            } else {
                                self.async_ref(p, false)?;
                            }
                        }
                    }
                    _ => {}
                }
            } else if current == ptr {
                return Ok(refs);
            }
            let Some(next) = pending.pop() else {
                return Ok(0);
            };
            current = next;
        }
    }

    pub(super) fn mf_call(&mut self, dll: &str, op: &str, cpu: &Cpu, img: &mut Image) -> u64 {
        self.mf_dispatch(dll, op, cpu, img).unwrap_or_else(|hr| hr)
    }

    fn mf_dispatch(&mut self, dll: &str, op: &str, cpu: &Cpu, img: &mut Image) -> Hr {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if let Some(method) = op.strip_prefix("MF::") {
            let interface = self.mf.get(a)?.kind.interface();
            if interface.dll() != dll {
                return Err(NOT_IMPL);
            }
            return match method {
                "QueryInterface" => self.mf.query(img, a, guid_at(img, b)?, c),
                "AddRef" => self.mf.retain(a),
                "Release" => self.mf_release(a),
                _ if interface.has_attributes() && attributes::METHODS.contains(&method) => {
                    self.mf_attribute(img, cpu, method)
                }
                _ if !interface.methods().contains(&method) => Err(NOT_IMPL),
                _ => match interface {
                    Interface::Type => self.mf_media_type(img, method, a, b, c),
                    Interface::Sample => self.mf_sample(img, method, a, b, c),
                    Interface::Buffer => self.mf.buffer_mut(a)?.call(img, method, b, c, d),
                    Interface::Reader => self.mf_reader(img, cpu, method),
                    Interface::Stream => self.mf.stream_mut(a)?.call(img, cpu, method),
                    Interface::Resolver => self.mf_resolve(img, cpu, method),
                    Interface::Source => self.mf.source_call(img, a, b, method),
                    Interface::Async
                    | Interface::Manager
                    | Interface::Allocator
                    | Interface::Sync => self.mf_startup_method(img, cpu, method),
                    Interface::Attributes => Err(NOT_IMPL),
                },
            };
        }
        if !exports(dll, op) {
            return Err(NOT_IMPL);
        }
        match op {
            "MFStartup" => {
                if !matches!(a as u32, 0x10070 | 0x20070) {
                    return Err(0xc00d36e3);
                }
                self.mf.startups = self.mf.startups.saturating_add(1);
                Ok(0)
            }
            "MFShutdown" => {
                self.mf.startups = self.mf.startups.saturating_sub(1);
                Ok(0)
            }
            "MFGetSystemTime" => Ok(self.counter() / 100),
            "MFCreateAttributes" => self.mf_create(img, a, Kind::Attributes, Store::default()),
            "MFCreateMediaType" => self.mf_create(img, a, Kind::Type, Store::default()),
            "MFCreateSample" => {
                self.mf_create(img, a, Kind::Sample(Sample::default()), Store::default())
            }
            "MFCreateMemoryBuffer" | "MFCreateAlignedMemoryBuffer" => {
                let (dest, mask) = if op == "MFCreateMemoryBuffer" {
                    (b, 0)
                } else {
                    (c, b as u32)
                };
                put64(img, dest, 0)?;
                let ptr = self.mf_buffer(img, a as u32, mask)?;
                put64(img, dest, ptr)
            }
            "MFCreateSourceResolver" => self.mf_create(img, a, Kind::Resolver, Store::default()),
            "MFShutdownObject" => {
                if let Ok(Object {
                    kind: Kind::Source(source),
                    ..
                }) = self.mf.get_mut(a)
                {
                    *source = None;
                }
                Ok(0)
            }
            "MFCalculateImageSize" | "MFGetStrideForBitmapInfoHeader" | "MFCopyImage" => {
                avi::image(img, cpu, op)
            }
            "MFCreateFile" => self.mf_file(img, cpu),
            "MFInitMediaTypeFromWaveFormatEx" => self.mf_init_type(img, a, b, c as u32),
            "MFCreateWaveFormatExFromMFMediaType" => self.mf_wave_format(img, a, b, c, d as u32),
            "MFCreateSourceReaderFromURL"
            | "MFCreateSourceReaderFromByteStream"
            | "MFCreateSourceReaderFromMediaSource" => self.mf_open_reader(img, op, a, b, c),
            _ => self.mf_startup_api(img, cpu, op),
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
