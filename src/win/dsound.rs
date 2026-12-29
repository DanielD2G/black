use super::{
    Cpu, Image, System,
    audio::pcm::{self, Channel::DirectSound},
    sync::Sync,
    windows::{self, Call, Callback},
};
use std::collections::{BTreeMap, VecDeque};

mod buffer;
mod effects;
mod format;
mod mixer;
mod spatial;
use buffer::{Buffer, Device};
use format::Format;
use spatial::Spatial;

type DsResult<T = u64> = Result<T, u64>;
type Guid = [u8; 16];
const INVALID: u64 = 0x80070057;
const NO_INTERFACE: u64 = 0x80004002;
const UNSUPPORTED: u64 = 0x80004001;
const NO_MEMORY: u64 = 0x8007000e;
const NO_DRIVER: u64 = 0x88780078;
const UNINITIALIZED: u64 = 0x887800aa;
const ALREADY_INITIALIZED: u64 = 0x88780082;
const NO_CONTROL: u64 = 0x8878001e;
const PRIORITY: u64 = 0x88780046;
const INVALID_CALL: u64 = 0x88780032;
const LOST: u64 = 0x88780096;
const PRIMARY: u32 = 1;
const CTRL_3D: u32 = 0x10;
const CTRL_NOTIFY: u32 = 0x100;
const CTRL_FX: u32 = 0x200;
const MAX_FREQUENCY: u32 = 200_000;

const fn guid(id: u128) -> Guid {
    let [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p] = id.to_be_bytes();
    [d, c, b, a, f, e, h, g, i, j, k, l, m, n, o, p]
}
const CLASS: Guid = guid(0x47d4d946_62e8_11cf_93bc_444553540000);
const CLASS8: Guid = guid(0x3901cc3f_84b5_4fa4_ba35_aa8172b8a09b);
const FACTORY: Guid = guid(0x00000001_0000_0000_c000_000000000046);
const UNKNOWN: Guid = guid(0x00000000_0000_0000_c000_000000000046);
const SOUND: Guid = guid(0x279afa83_4981_11ce_a521_0020af0be560);
const SOUND8: Guid = guid(0xc50a7e93_f395_4834_9ef6_7fa99de50966);
const BUFFER: Guid = guid(0x279afa85_4981_11ce_a521_0020af0be560);
const BUFFER8: Guid = guid(0x6825a449_7524_4d82_920f_50e36ab3ab1e);
const NOTIFY: Guid = guid(0xb0210783_89cd_11d0_af08_00a0c925cd16);
const LISTENER: Guid = guid(0x279afa84_4981_11ce_a521_0020af0be560);
const SOURCE: Guid = guid(0x279afa86_4981_11ce_a521_0020af0be560);
const DEFAULT: Guid = guid(0xdef00000_9c6d_47ed_aaf1_4dda8f2b5c03);
const VOICE: Guid = guid(0xdef00002_9c6d_47ed_aaf1_4dda8f2b5c03);
const CAPTURE: Guid = guid(0xdef00001_9c6d_47ed_aaf1_4dda8f2b5c03);
const VOICE_CAPTURE: Guid = guid(0xdef00003_9c6d_47ed_aaf1_4dda8f2b5c03);

pub(super) fn class(id: &[u8]) -> bool {
    id == CLASS || id == CLASS8
}

fn read(img: &Image, p: u64, size: usize) -> DsResult<&[u8]> {
    let at = img.offset(p, size).map_err(|_| INVALID)?;
    Ok(&img.mem[at..at + size])
}
fn output(img: &mut Image, p: u64, size: usize) -> DsResult<&mut [u8]> {
    let at = img.writable(p, size).map_err(|_| INVALID)?;
    Ok(&mut img.mem[at..at + size])
}
fn word(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}
fn put(data: &mut [u8], at: usize, value: u32) {
    data[at..at + 4].copy_from_slice(&value.to_le_bytes());
}
fn put32(img: &mut Image, p: u64, value: u32) -> DsResult<()> {
    put(output(img, p, 4)?, 0, value);
    Ok(())
}
fn put64(img: &mut Image, p: u64, value: u64) -> DsResult<()> {
    img.put64(p, value).map_err(|_| INVALID)
}
fn iid(img: &Image, p: u64) -> DsResult<Guid> {
    Ok(read(img, p, 16)?.try_into().unwrap())
}
fn stack(cpu: &Cpu, img: &Image, slot: u64) -> DsResult<u64> {
    img.read64(cpu.gpr[4].wrapping_add(40 + 8 * slot))
        .map_err(|_| INVALID)
}

const BASE: &[&str] = &["QueryInterface", "AddRef", "Release"];
const DEV: &[&str] = &[
    "CreateSoundBuffer",
    "GetCaps",
    "DuplicateSoundBuffer",
    "SetCooperativeLevel",
    "Compact",
    "GetSpeakerConfig",
    "SetSpeakerConfig",
    "Initialize",
    "VerifyCertification",
];
const BUF: &[&str] = &[
    "GetCaps",
    "GetCurrentPosition",
    "GetFormat",
    "GetVolume",
    "GetPan",
    "GetFrequency",
    "GetStatus",
    "Initialize",
    "Lock",
    "Play",
    "SetCurrentPosition",
    "SetFormat",
    "SetVolume",
    "SetPan",
    "SetFrequency",
    "Stop",
    "Unlock",
    "Restore",
    "SetFX",
    "AcquireResources",
    "GetObjectInPath",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Unknown,
    Factory,
    Device,
    Device8,
    Primary,
    Secondary,
    Notify,
    Listener,
    Source,
    Echo,
    Eq,
    Gargle,
}

impl Kind {
    fn methods(self) -> &'static [&'static str] {
        match self {
            Self::Unknown => &[],
            Self::Factory => &["CreateInstance", "LockServer"],
            Self::Device => &DEV[..8],
            Self::Device8 => DEV,
            Self::Primary => &BUF[..18],
            Self::Secondary => BUF,
            Self::Notify => &["SetNotificationPositions"],
            Self::Listener => spatial::LISTENER_METHODS,
            Self::Source => spatial::SOURCE_METHODS,
            Self::Echo | Self::Eq | Self::Gargle => &["SetAllParameters", "GetAllParameters"],
        }
    }
}

pub(super) fn exports(op: &str) -> bool {
    if let Some(method) = op.strip_prefix("DS::") {
        return BASE.contains(&method)
            || [
                Kind::Factory,
                Kind::Device8,
                Kind::Secondary,
                Kind::Notify,
                Kind::Listener,
                Kind::Source,
            ]
            .iter()
            .any(|k| k.methods().contains(&method));
    }
    matches!(
        op,
        "DirectSoundCreate"
            | "#1"
            | "DirectSoundEnumerateA"
            | "#2"
            | "DirectSoundEnumerateW"
            | "#3"
            | "DirectSoundCaptureCreate"
            | "#6"
            | "DirectSoundCaptureEnumerateA"
            | "#7"
            | "DirectSoundCaptureEnumerateW"
            | "#8"
            | "GetDeviceID"
            | "#9"
            | "DirectSoundFullDuplexCreate"
            | "#10"
            | "DirectSoundCreate8"
            | "#11"
            | "DirectSoundCaptureCreate8"
            | "#12"
            | "DllGetClassObject"
            | "DllCanUnloadNow"
    )
}

#[derive(Default)]
pub(super) struct State(Option<Box<Engine>>);

#[derive(Default)]
struct Engine {
    tables: [u64; 12],
    controllers: BTreeMap<u64, effects::Parameters>,
    descriptions: [u64; 2],
    objects: BTreeMap<u64, Identity>,
    devices: BTreeMap<u64, Device>,
    buffers: BTreeMap<u64, Buffer>,
    endpoint: Option<Endpoint>,
    storage: usize,
    locks: u32,
    mix: Vec<f32>,
    active: bool,
    queued: usize,
    // The refill threshold if no voice needs cursor updates between passes.
    refill_only: Option<usize>,
}

#[derive(Clone, Copy)]
struct Endpoint {
    rate: u32,
    channels: usize,
    id: Guid,
    name: &'static str,
}

struct Identity {
    kind: Kind,
    extra: [Option<Kind>; 2],
    refs: [u32; 3],
    version8: bool,
}

impl Identity {
    fn interface(&self, id: Guid) -> DsResult<usize> {
        let slot = match (self.kind, id) {
            (Kind::Factory, FACTORY | UNKNOWN) => 0,
            (Kind::Gargle, effects::GARGLE_IID | UNKNOWN)
            | (Kind::Echo, effects::ECHO_IID | UNKNOWN)
            | (Kind::Eq, effects::EQ_IID | UNKNOWN) => 0,
            (Kind::Device | Kind::Device8, SOUND) => 0,
            (Kind::Device8, SOUND8) => 0,
            (Kind::Device | Kind::Device8, UNKNOWN) => 1,
            (Kind::Primary | Kind::Secondary, BUFFER | UNKNOWN) => 0,
            (Kind::Secondary, BUFFER8) => 0,
            (Kind::Secondary, NOTIFY) if self.extra[0].is_some() => 1,
            (Kind::Primary, LISTENER) => 2,
            (Kind::Secondary, SOURCE) if self.extra[1].is_some() => 2,
            _ => return Err(NO_INTERFACE),
        };
        Ok(slot)
    }

    fn add(&mut self, slot: usize) -> u64 {
        self.refs[slot] = self.refs[slot].saturating_add(1);
        self.refs[slot].into()
    }
}

impl System {
    pub(super) fn dsound_call(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> u64 {
        let mut ds = self.dsound.0.take().unwrap_or_default();
        let result = ds.call(self, op, cpu, img);
        self.dsound.0 = Some(ds);
        result.unwrap_or_else(|hr| hr)
    }
    pub(super) fn dsound_instance(
        &mut self,
        img: &mut Image,
        cls: u64,
        ctx: u32,
        id: u64,
        out: u64,
    ) -> u64 {
        if ctx & 1 == 0 {
            return 0x80040154;
        }
        let mut ds = self.dsound.0.take().unwrap_or_default();
        let result = ds.create(self, img, iid(img, cls) == Ok(CLASS8), id, out);
        self.dsound.0 = Some(ds);
        result.unwrap_or_else(|hr| hr)
    }

    /// Wake below the refill threshold, or at the first burst since the
    /// last cursor update when there can be position or stop notifications.
    pub(super) fn dsound_wake_padding(&self) -> usize {
        self.dsound.0.as_ref().map_or(0, |ds| {
            ds.refill_only.unwrap_or(ds.queued).saturating_sub(1)
        })
    }

    pub(super) fn dsound_poll(&mut self, img: &Image) {
        if let Some(ds) = self.dsound.0.as_deref_mut()
            && ds.active
        {
            ds.poll(&mut self.audio, &mut self.sync, img);
        }
    }
}

impl Engine {
    fn output(&mut self, sys: &System) -> DsResult<Endpoint> {
        if let Some(ep) = self.endpoint {
            return Ok(ep);
        }
        let (rate, channels, index, name) = sys.audio.pcm_device(DirectSound).ok_or(NO_DRIVER)?;
        let id = guid(0xbeae6a2e_36d6_4b66_bc50_9aba00000000 | u128::from(index));
        let ep = Endpoint {
            rate,
            channels,
            id,
            name,
        };
        self.endpoint = Some(ep);
        Ok(ep)
    }

    fn check_device(&mut self, sys: &System, img: &Image, p: u64) -> DsResult<()> {
        let ep = self.output(sys)?;
        if p != 0 {
            let id = iid(img, p)?;
            if matches!(id, CAPTURE | VOICE_CAPTURE) {
                return Err(NO_DRIVER);
            }
            if !matches!(id, DEFAULT | VOICE) && id != [0; 16] && id != ep.id {
                return Err(INVALID);
            }
        }
        Ok(())
    }

    fn enumerate(
        &mut self,
        sys: &mut System,
        img: &mut Image,
        proc: u64,
        context: u64,
        wide: bool,
    ) -> DsResult {
        if !windows::proc_valid(img, proc) {
            return Err(INVALID);
        }
        let Ok(ep) = self.output(sys) else {
            return Ok(0);
        };
        let base = &mut self.descriptions[wide as usize];
        if *base == 0 {
            *base = sys.alloc(img, 512).map_err(|_| NO_MEMORY)?;
        }
        let data = output(img, *base, 512)?;
        data.fill(0);
        data[..16].copy_from_slice(&ep.id);
        for (off, text) in [
            (16, "Primary Sound Driver"),
            (96, ep.name),
            (448, "dsound.dll"),
        ] {
            for (dst, ch) in data[off..]
                .chunks_exact_mut(if wide { 2 } else { 1 })
                .zip(text.bytes())
            {
                dst[0] = ch;
            }
        }
        let p = *base;
        sys.windows.pending = Some(Callback::Enumerate(vec![
            Call {
                proc,
                args: [0, p + 16, p + 80, context],
            },
            Call {
                proc,
                args: [p, p + 96, p + 448, context],
            },
        ]));
        Ok(0)
    }

    fn table(&mut self, sys: &mut System, img: &mut Image, kind: Kind) -> DsResult {
        let entry = &mut self.tables[kind as usize];
        if *entry == 0 {
            let module = sys.module("dsound.dll").ok_or(UNSUPPORTED)?;
            let methods = kind.methods();
            let mut ptrs = Vec::with_capacity(methods.len() + 3);
            for method in BASE.iter().chain(methods) {
                let addr = sys
                    .resolve(img, module, format!("DS::{method}"))
                    .map_err(|_| NO_MEMORY)?;
                if addr == 0 {
                    return Err(UNSUPPORTED);
                }
                ptrs.push(addr.to_le_bytes());
            }
            let bytes = ptrs.as_flattened();
            let ptr = sys.alloc(img, bytes.len() as u64).map_err(|_| NO_MEMORY)?;
            output(img, ptr, bytes.len())?.copy_from_slice(bytes);
            *entry = ptr;
        }
        Ok(*entry)
    }

    fn object(
        &mut self,
        sys: &mut System,
        img: &mut Image,
        mut obj: Identity,
        id: Guid,
        out: u64,
    ) -> DsResult {
        let slot = obj.interface(id)?;
        if self.objects.len() >= 512 {
            return Err(NO_MEMORY);
        }
        let table = self.table(sys, img, obj.kind)?;
        let mut extra = [0; 2];
        for (ptr, kind) in extra.iter_mut().zip(obj.extra) {
            if let Some(kind) = kind {
                *ptr = self.table(sys, img, kind)?;
            }
        }
        let base = sys.alloc(img, 24).map_err(|_| NO_MEMORY)?;
        put64(img, base, table)?;
        put64(img, base + 8, extra[0])?;
        put64(img, base + 16, extra[1])?;
        put64(img, out, base + slot as u64 * 8)?;
        obj.add(slot);
        self.objects.insert(base, obj);
        Ok(base)
    }

    fn create(
        &mut self,
        sys: &mut System,
        img: &mut Image,
        version8: bool,
        id: u64,
        out: u64,
    ) -> DsResult {
        put64(img, out, 0)?;
        let interface = if id == 0 {
            if version8 { SOUND8 } else { SOUND }
        } else {
            iid(img, id)?
        };
        let kind = if version8 {
            Kind::Device8
        } else {
            Kind::Device
        };
        let obj = Identity {
            kind,
            extra: [Some(Kind::Unknown), None],
            refs: [0; 3],
            version8,
        };
        let base = self.object(sys, img, obj, interface, out)?;
        self.devices.insert(base, Device::new(id == 0));
        Ok(0)
    }

    fn release(&mut self, sys: &mut System, base: u64) {
        self.objects.remove(&base);
        self.controllers.remove(&base);
        sys.free(base);
        if self.devices.remove(&base).is_some() {
            let children: Vec<_> = self
                .buffers
                .iter()
                .filter(|(_, b)| b.owner == base)
                .map(|(&p, _)| p)
                .collect();
            for p in children {
                self.release(sys, p)
            }
        } else if let Some(buffer) = self.buffers.remove(&base) {
            if !self.buffers.values().any(|b| b.data == buffer.data) {
                self.storage -= if buffer.primary() {
                    65536
                } else {
                    buffer.len as usize
                };
                sys.free(buffer.data);
            }
            if buffer.primary()
                && let Some(device) = self.devices.get_mut(&buffer.owner)
            {
                device.primary = 0;
                device.gain = [1.; 2];
            }
            if buffer.playing {
                self.stop_idle(&mut sys.audio)
            }
        }
    }

    fn call(&mut self, sys: &mut System, op: &str, cpu: &Cpu, img: &mut Image) -> DsResult {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        match op {
            "DirectSoundCreate" | "#1" | "DirectSoundCreate8" | "#11" => {
                put64(img, b, 0)?;
                if c != 0 {
                    return Err(INVALID);
                }
                self.check_device(sys, img, a)?;
                return self.create(sys, img, matches!(op, "DirectSoundCreate8" | "#11"), 0, b);
            }
            "DirectSoundEnumerateA" | "#2" | "DirectSoundEnumerateW" | "#3" => {
                return self.enumerate(
                    sys,
                    img,
                    a,
                    b,
                    matches!(op, "DirectSoundEnumerateW" | "#3"),
                );
            }
            "DirectSoundCaptureEnumerateA" | "#7" | "DirectSoundCaptureEnumerateW" | "#8" => {
                return if windows::proc_valid(img, a) {
                    Ok(0)
                } else {
                    Err(INVALID)
                };
            }
            "DirectSoundCaptureCreate" | "#6" | "DirectSoundCaptureCreate8" | "#12" => {
                put64(img, b, 0)?;
                return Err(if c == 0 { NO_DRIVER } else { INVALID });
            }
            "DirectSoundFullDuplexCreate" | "#10" => {
                for i in 2..=4 {
                    put64(img, stack(cpu, img, i)?, 0)?
                }
                return Err(NO_DRIVER);
            }
            "GetDeviceID" | "#9" => {
                let id = match iid(img, a)? {
                    DEFAULT | VOICE => self.output(sys)?.id,
                    CAPTURE | VOICE_CAPTURE => return Err(NO_DRIVER),
                    id => id,
                };
                output(img, b, 16)?.copy_from_slice(&id);
                return Ok(0);
            }
            "DllGetClassObject" => {
                put64(img, c, 0)?;
                let cls = iid(img, a)?;
                if !class(&cls) {
                    return Err(0x80040111);
                }
                let obj = Identity {
                    kind: Kind::Factory,
                    extra: [None; 2],
                    refs: [0; 3],
                    version8: cls == CLASS8,
                };
                self.object(sys, img, obj, iid(img, b)?, c)?;
                return Ok(0);
            }
            "DllCanUnloadNow" => return Ok((!self.objects.is_empty() || self.locks > 0) as u64),
            _ => (),
        }
        let op = op.strip_prefix("DS::").ok_or(UNSUPPORTED)?;
        let (&base, obj) = self.objects.range_mut(..=a).next_back().ok_or(INVALID)?;
        let slot = match a - base {
            0 => 0,
            8 => 1,
            16 => 2,
            _ => return Err(INVALID),
        };
        let kind = if slot == 0 {
            obj.kind
        } else {
            obj.extra[slot - 1].ok_or(INVALID)?
        };
        if obj.refs[slot] == 0 {
            return Err(INVALID);
        }
        match op {
            "QueryInterface" => {
                put64(img, c, 0)?;
                let which = obj.interface(iid(img, b)?)?;
                put64(img, c, base + which as u64 * 8)?;
                obj.add(which);
                return Ok(0);
            }
            "AddRef" => return Ok(obj.add(slot)),
            "Release" => {
                obj.refs[slot] -= 1;
                let count = obj.refs[slot];
                if obj.refs == [0; 3] {
                    self.release(sys, base)
                }
                return Ok(count.into());
            }
            _ => (),
        }
        let v8 = obj.version8;
        match kind {
            Kind::Factory => match op {
                "CreateInstance" => {
                    put64(img, d, 0)?;
                    if b != 0 {
                        return Err(0x80040110);
                    }
                    if c == 0 {
                        return Err(INVALID);
                    }
                    self.create(sys, img, v8, c, d)
                }
                "LockServer" => {
                    self.locks = if b as u32 != 0 {
                        self.locks.saturating_add(1)
                    } else {
                        self.locks.saturating_sub(1)
                    };
                    Ok(0)
                }
                _ => Err(UNSUPPORTED),
            },
            Kind::Unknown => Err(UNSUPPORTED),
            Kind::Echo | Kind::Gargle | Kind::Eq => {
                effects::control(&self.controllers[&base], kind, img, op, b)
            }
            Kind::Device | Kind::Device8 => self.device(sys, img, base, v8, op, [b, c, d]),
            Kind::Primary | Kind::Secondary | Kind::Notify => self.buffer(sys, img, base, op, cpu),
            Kind::Listener | Kind::Source => self.spatial(img, base, op, cpu),
        }
    }
}

#[cfg(test)]
mod tests;
