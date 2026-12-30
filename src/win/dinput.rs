use super::{
    Cpu, Image, System,
    xinput::{BlackPad, Identity, hid},
};
use std::collections::BTreeMap;
mod format;
mod info;
use format::{Axis, Format};
use info::{Info, object_guid, object_id};

type DiResult<T> = std::result::Result<T, u64>;
type Guid = [u8; 16];

const UNSUPPORTED: u64 = 0x80004001;
const NO_INTERFACE: u64 = 0x80004002;
const POINTER: u64 = 0x80004003;
const NO_AGGREGATION: u64 = 0x80040110;
const NOT_REGISTERED: u64 = 0x80040154;
const NOT_FOUND: u64 = 0x80070002;
const DENIED: u64 = 0x80070005;
const INVALID_HANDLE: u64 = 0x80070006;
const NOT_ACQUIRED: u64 = 0x8007000c;
const OUT_OF_MEMORY: u64 = 0x8007000e;
const NOT_INITIALIZED: u64 = 0x80070015;
const INPUT_LOST: u64 = 0x8007001e;
const INVALID: u64 = 0x80070057;
const ACQUIRED: u64 = 0x800700aa;
const NOT_BUFFERED: u64 = 0x80040207;

const AXES: usize = 6;
const OBJECTS: usize = AXES + 14;
const CLASS8: Guid = guid(0x25e609e4_b259_11cf_bfc7_444553540000);
const UNKNOWN: Guid = guid(0x00000000_0000_0000_c000_000000000046);
const INPUT_A: Guid = guid(0xbf798030_483a_4da2_aa99_5d64ed369700);
const INPUT_W: Guid = guid(0xbf798031_483a_4da2_aa99_5d64ed369700);
const DEVICE_A: Guid = guid(0x54d41080_dc15_4833_a41b_748f73a38179);
const DEVICE_W: Guid = guid(0x54d41081_dc15_4833_a41b_748f73a38179);

const fn guid(id: u128) -> Guid {
    let [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p] = id.to_be_bytes();
    [d, c, b, a, f, e, h, g, i, j, k, l, m, n, o, p]
}

fn read(img: &Image, ptr: u64, size: usize) -> DiResult<&[u8]> {
    let at = img.offset(ptr, size).map_err(|_| POINTER)?;
    Ok(&img.mem[at..at + size])
}

fn output(img: &mut Image, ptr: u64, size: usize) -> DiResult<&mut [u8]> {
    let at = img.writable(ptr, size).map_err(|_| POINTER)?;
    Ok(&mut img.mem[at..at + size])
}

fn word(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}

fn put(data: &mut [u8], at: usize, value: u32) {
    data[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn guid_at(img: &Image, ptr: u64) -> DiResult<Guid> {
    Ok(read(img, ptr, 16)?.try_into().unwrap())
}

pub(super) fn class(img: &Image, cls: u64) -> bool {
    guid_at(img, cls) == Ok(CLASS8)
}

fn initialize(module: u64, version: u32) -> DiResult<u64> {
    match version {
        _ if module == 0 => Err(INVALID),
        0 => Err(NOT_INITIALIZED),
        1..0x800 => Err(0x80070481),
        0x800 => Ok(0),
        _ => Err(0x8007047e),
    }
}

fn interface(device: bool, iid: Guid) -> DiResult<bool> {
    match (device, iid) {
        (_, UNKNOWN) | (false, INPUT_W) | (true, DEVICE_W) => Ok(true),
        (false, INPUT_A) | (true, DEVICE_A) => Ok(false),
        _ => Err(NO_INTERFACE),
    }
}

const INPUT_METHODS: [&str; 8] = [
    "CreateDevice",
    "EnumDevices",
    "GetDeviceStatus",
    "RunControlPanel",
    "Initialize",
    "FindDevice",
    "EnumDevicesBySemantics",
    "ConfigureDevices",
];

const DEVICE_METHODS: [&str; 29] = [
    "GetCapabilities",
    "EnumObjects",
    "GetProperty",
    "SetProperty",
    "Acquire",
    "Unacquire",
    "GetDeviceState",
    "GetDeviceData",
    "SetDataFormat",
    "SetEventNotification",
    "SetCooperativeLevel",
    "GetObjectInfo",
    "GetDeviceInfo",
    "RunControlPanel",
    "Initialize",
    "CreateEffect",
    "EnumEffects",
    "GetEffectInfo",
    "GetForceFeedbackState",
    "SendForceFeedbackCommand",
    "EnumCreatedEffectObjects",
    "Escape",
    "Poll",
    "SendDeviceData",
    "EnumEffectsInFile",
    "WriteEffectToFile",
    "BuildActionMap",
    "SetActionMap",
    "GetImageInfo",
];

#[derive(Default)]
pub(super) struct Devices {
    tables: [u64; 2],
    descriptions: [u64; 4],
    objects: BTreeMap<u64, Object>,
}

enum Creation {
    Com,
    Direct,
    Device(usize),
}

struct Object {
    refs: u32,
    initialized: bool,
    device: Option<Box<Device>>,
}

#[derive(PartialEq, Eq, Default)]
enum Status {
    #[default]
    Idle,
    Held,
    Lost,
}

#[derive(Default)]
struct Device {
    identity: Identity,
    status: Status,
    foreground: Option<u64>,
    exclusive: bool,
    axes: [Axis; AXES],
    format: Option<Format>,
}

impl Devices {
    pub(super) fn disconnect(&mut self, index: usize) {
        for obj in self.objects.values_mut() {
            if let Some(d) = &mut obj.device
                && d.identity.index == index
                && d.status == Status::Held
            {
                d.status = Status::Lost;
            }
        }
    }

    fn device_mut(&mut self, base: u64) -> DiResult<&mut Device> {
        self.objects
            .get_mut(&base)
            .and_then(|obj| obj.device.as_deref_mut())
            .ok_or(POINTER)
    }

    fn acquire(&mut self, base: u64, present: bool, active: u64) -> DiResult<u64> {
        for dev in self
            .objects
            .values_mut()
            .filter_map(|o| o.device.as_deref_mut())
        {
            if dev.status == Status::Held && dev.foreground.is_some_and(|w| w != active) {
                dev.status = Status::Lost;
            }
        }
        let dev = self
            .objects
            .get(&base)
            .and_then(|o| o.device.as_deref())
            .ok_or(POINTER)?;
        if dev.status == Status::Held {
            return Ok(1);
        }
        if dev.format.is_none() {
            return Err(INVALID);
        }
        if !present {
            return Err(INPUT_LOST);
        }
        if dev.foreground.is_some_and(|w| w != active)
            || self
                .objects
                .values()
                .filter_map(|o| o.device.as_deref())
                .any(|other| {
                    other.identity == dev.identity
                        && other.status == Status::Held
                        && (other.exclusive || dev.exclusive)
                })
        {
            return Err(DENIED);
        }
        self.device_mut(base)?.status = Status::Held;
        Ok(0)
    }
}

impl System {
    pub(super) fn dinput_instance(&mut self, cpu: &Cpu, img: &mut Image) -> u64 {
        let Ok(out) = img.read64(cpu.gpr[4].wrapping_add(40)) else {
            return POINTER;
        };
        if img.put64(out, 0).is_err() {
            return POINTER;
        }
        if self.apartment_kind().is_none() {
            return 0x800401f0;
        }
        if cpu.gpr[8] & 1 == 0 {
            return NOT_REGISTERED;
        }
        if cpu.gpr[2] != 0 {
            return NO_AGGREGATION;
        }
        guid_at(img, cpu.gpr[9])
            .and_then(|iid| interface(false, iid))
            .and_then(|wide| self.di_create(img, out, wide, Creation::Com))
            .unwrap_or_else(|hr| hr)
    }

    fn di_create(
        &mut self,
        img: &mut Image,
        out: u64,
        wide: bool,
        creation: Creation,
    ) -> DiResult<u64> {
        if self.input.direct.objects.len() >= 256 {
            return Err(OUT_OF_MEMORY);
        }
        let (initialized, index) = match creation {
            Creation::Com => (false, None),
            Creation::Direct => (true, None),
            Creation::Device(index) => (true, Some(index)),
        };
        let kind = index.is_some() as usize;
        let mut table = self.input.direct.tables[kind];
        if table == 0 {
            let methods: &[&str] = if index.is_some() {
                &DEVICE_METHODS
            } else {
                &INPUT_METHODS
            };
            let module = self.module("dinput8.dll").ok_or(UNSUPPORTED)?;
            table = self
                .alloc(img, (3 + methods.len() as u64) * 8)
                .map_err(|_| OUT_OF_MEMORY)?;
            for (slot, name) in ["QueryInterface", "AddRef", "Release"]
                .iter()
                .chain(methods)
                .enumerate()
            {
                let method = self
                    .resolve(img, module, format!("DI::{name}"))
                    .map_err(|_| OUT_OF_MEMORY)?;
                img.put64(table + slot as u64 * 8, method)
                    .map_err(|_| POINTER)?;
            }
            self.input.direct.tables[kind] = table;
        }

        // The two 8-byte interface pointers share a single COM identity and reference count.
        let base = self.alloc(img, 16).map_err(|_| OUT_OF_MEMORY)?;
        img.put64(base, table).map_err(|_| POINTER)?;
        img.put64(base + 8, table).map_err(|_| POINTER)?;
        let device = index.map(|index| {
            Box::new(Device {
                identity: self.pad_identity(index),
                ..Default::default()
            })
        });
        self.input.direct.objects.insert(
            base,
            Object {
                refs: 1,
                initialized,
                device,
            },
        );
        img.put64(out, base + 8 * u64::from(wide))
            .map_err(|_| POINTER)?;
        Ok(0)
    }

    pub(super) fn dinput_call(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> u64 {
        self.direct_input(op, cpu, img).unwrap_or_else(|hr| hr)
    }

    fn direct_input(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> DiResult<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let fifth = |img: &Image| img.read64(cpu.gpr[4].wrapping_add(40)).map_err(|_| POINTER);
        if matches!(op, "DirectInput8Create" | "#1") {
            img.put64(d, 0).map_err(|_| POINTER)?;
            let wide = interface(false, guid_at(img, c)?)?;
            if fifth(img)? != 0 {
                return Err(NO_AGGREGATION);
            }
            initialize(a, b as u32)?;
            return self.di_create(img, d, wide, Creation::Direct);
        }
        let op = op.strip_prefix("DI::").ok_or(UNSUPPORTED)?;
        #[cfg(target_os = "android")]
        if matches!(op, "Poll" | "GetDeviceState" | "Acquire" | "EnumDevices") {
            self.poll_local_pad();
        }
        let base = a & !8;
        let wide = a != base;
        let obj = self.input.direct.objects.get_mut(&base).ok_or(POINTER)?;
        match op {
            "QueryInterface" => {
                let iid = guid_at(img, b)?;
                img.put64(c, 0).map_err(|_| POINTER)?;
                let wide = interface(obj.device.is_some(), iid)?;
                img.put64(c, base + 8 * u64::from(wide))
                    .map_err(|_| POINTER)?;
                obj.refs = obj.refs.saturating_add(1);
                return Ok(0);
            }
            "AddRef" => {
                obj.refs = obj.refs.saturating_add(1);
                return Ok(u64::from(obj.refs));
            }
            "Release" => {
                obj.refs -= 1;
                let refs = obj.refs;
                if refs == 0 {
                    self.input.direct.objects.remove(&base);
                    self.free(base);
                }
                return Ok(u64::from(refs));
            }
            _ => (),
        }
        let Some(device) = obj.device.as_deref() else {
            return match op {
                "Initialize" => {
                    initialize(b, c as u32)?;
                    obj.initialized = true;
                    Ok(0)
                }
                "CreateDevice" | "GetDeviceStatus" => {
                    if op == "CreateDevice" {
                        img.put64(c, 0).map_err(|_| POINTER)?;
                    }
                    let id = guid_at(img, b)?;
                    if !obj.initialized {
                        return Err(NOT_INITIALIZED);
                    }
                    let index = info::find(self, id);
                    if op == "GetDeviceStatus" {
                        return Ok(index.is_none() as u64);
                    }
                    if d != 0 {
                        return Err(NO_AGGREGATION);
                    }
                    self.di_create(img, c, wide, Creation::Device(index.ok_or(NOT_REGISTERED)?))
                }
                "RunControlPanel" => {
                    if b != 0 && !self.windows.is_window(b) {
                        return Err(INVALID_HANDLE);
                    }
                    if c as u32 != 0 {
                        return Err(INVALID);
                    }
                    Err(if obj.initialized {
                        UNSUPPORTED
                    } else {
                        NOT_INITIALIZED
                    })
                }
                "EnumDevices" => {
                    let flags = fifth(img)? as u32;
                    if c == 0 || !matches!(b as u32, 0..=4 | 0x11..=0x1c) || flags & !0x70101 != 0 {
                        return Err(INVALID);
                    }
                    if !obj.initialized {
                        return Err(NOT_INITIALIZED);
                    }
                    let mask = if matches!(b as u32, 0 | 4 | 0x15) && flags & 0x100 == 0 {
                        self.hid_mask() as u32
                    } else {
                        0
                    };
                    self.di_enumerate(img, wide, false, c, d, mask)
                }
                _ => Err(UNSUPPORTED),
            };
        };

        let identity = device.identity;
        let index = identity.index;
        let foreground = device.foreground;
        let pad = self.input.pad(identity);
        let attached = pad.is_some();
        if op == "Acquire" {
            let active = self
                .window("GetForegroundWindow", cpu, img)
                .map_err(|_| DENIED)?;
            return self.input.direct.acquire(base, attached, active);
        }
        if matches!(op, "Poll" | "GetDeviceState") {
            let focused = match foreground {
                Some(hwnd) => self.window("GetForegroundWindow", cpu, img).ok() == Some(hwnd),
                None => true,
            };
            let device = self.input.direct.device_mut(base)?;
            let out = (op == "GetDeviceState").then_some((c, b as u32 as usize));
            return device.poll(img, pad, focused, out);
        }
        if op == "EnumObjects" {
            return self.di_enumerate(img, wide, true, b, c, d as u32);
        }
        if op == "SetCooperativeLevel" {
            let flags = c as u32;
            if !matches!(flags & 3, 1 | 2) || !matches!(flags & 12, 4 | 8) || flags & !31 != 0 {
                return Err(INVALID);
            }
            if !(b == 0 && flags == 10 || self.windows.is_window(b)) {
                return Err(INVALID_HANDLE);
            }
            if b != 0 && b != super::DESKTOP_HWND {
                let mut query = Cpu::default();
                query.gpr[1] = b;
                query.gpr[2] = -16_i64 as u64;
                let style = self
                    .window("GetWindowLongW", &query, img)
                    .map_err(|_| INVALID_HANDLE)?;
                if style & 0x40000000 != 0 {
                    return Err(INVALID_HANDLE);
                }
            }
        }
        let bridge = if attached && op == "GetProperty" && b == info::VIDPID {
            self.xinput_identity(index)
        } else {
            None
        };
        let device = self.input.direct.device_mut(base)?;
        match op {
            "GetCapabilities" => device.capabilities(img, b, attached),
            "GetDeviceInfo" => Info::Pad(identity).get(img, b, wide),
            "GetObjectInfo" => Info::Object(device.object(c as u32, d as u32)?).get(img, b, wide),
            "GetProperty" | "SetProperty" => {
                device.property(img, b, c, op == "SetProperty", bridge)
            }
            "SetDataFormat" | "SetCooperativeLevel" if device.status == Status::Held => {
                Err(ACQUIRED)
            }
            "SetDataFormat" => {
                device.format = Some(Format::parse(img, b)?);
                Ok(0)
            }
            "SetCooperativeLevel" => {
                device.foreground = (c & 4 != 0).then_some(b);
                device.exclusive = c & 1 != 0;
                Ok(0)
            }
            "Unacquire" => {
                let idle = device.status != Status::Held;
                device.status = Status::Idle;
                Ok(idle as u64)
            }
            "GetDeviceData" => Err(NOT_BUFFERED),
            _ => Err(UNSUPPORTED),
        }
    }
}

impl Device {
    fn poll(
        &mut self,
        img: &mut Image,
        pad: Option<BlackPad>,
        focused: bool,
        out: Option<(u64, usize)>,
    ) -> DiResult<u64> {
        if matches!(out, Some((0, _))) {
            return Err(INVALID);
        }
        if !focused && self.status == Status::Held {
            self.status = Status::Lost;
        }
        match self.status {
            Status::Idle => return Err(NOT_ACQUIRED),
            Status::Lost => return Err(INPUT_LOST),
            Status::Held => (),
        }
        let state = self.format.as_mut().ok_or(INVALID)?.poll(
            pad.ok_or(INPUT_LOST)?,
            &self.axes,
            self.identity.is_virtual(),
        );
        if let Some((ptr, size)) = out {
            if size != state.len() {
                return Err(INVALID);
            }
            output(img, ptr, size)?.copy_from_slice(state);
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests;
