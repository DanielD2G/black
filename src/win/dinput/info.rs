use super::*;
use crate::win::windows::{self, Call, Callback};

const PAD_TYPE: u32 = 0x00010215;
const PRODUCT: Guid = guid(0x00010000_0000_0000_0000_504944564944);
const JOYSTICK: Guid = guid(0x6f1d2b70_d5a0_11cf_bfc7_444553540000);

const BUFFER_SIZE: u64 = 1;
const AXIS_MODE: u64 = 2;
const GRANULARITY: u64 = 3;
const RANGE: u64 = 4;
const DEADZONE: u64 = 5;
const SATURATION: u64 = 6;
const GUID_AND_PATH: u64 = 12;
const INSTANCE_NAME: u64 = 13;
const PRODUCT_NAME: u64 = 14;
const JOYSTICK_ID: u64 = 15;
const PHYSICAL_RANGE: u64 = 18;
const LOGICAL_RANGE: u64 = 19;
pub(super) const VIDPID: u64 = 24;

pub(super) fn instance(index: usize) -> Guid {
    let mut id = guid(0x424c4b00_37df_4e23_8592_41d87c9ffae0);
    id[0] = index as u8;
    id
}

fn device_id(identity: Identity) -> Guid {
    let mut guid = instance(identity.index);
    if identity.generation != 0 {
        guid[10..12].copy_from_slice(&identity.attributes().1.to_le_bytes());
        guid[12..].copy_from_slice(&identity.generation.to_le_bytes());
    }
    guid
}

fn vidpid((vendor, product, _): (u16, u16, u16)) -> u32 {
    u32::from(vendor) | u32::from(product) << 16
}

fn product_id(identity: Identity) -> Guid {
    let mut guid = PRODUCT;
    guid[..4].copy_from_slice(&vidpid(identity.attributes()).to_le_bytes());
    guid
}

pub(super) fn find(sys: &System, id: Guid) -> Option<usize> {
    let mask = sys.hid_mask();
    (0..4).find(|&i| {
        let mut joystick = JOYSTICK;
        joystick[0] += i as u8;
        let pad = sys.pad_identity(i);
        mask & (1 << i) != 0 && (device_id(pad) == id || id == product_id(pad) || id == joystick)
    })
}

pub(super) fn object_id(i: usize) -> u32 {
    if i < AXES {
        2 | (i as u32) << 8
    } else {
        4 | ((i - AXES) as u32) << 8
    }
}

pub(super) fn object_guid(i: usize) -> Guid {
    let mut id = guid(0xa36d02f0_c9f3_11cf_bfc7_444553540000);
    if i < AXES {
        id[0] = [0xe0, 0xe1, 0xe2, 0xf4, 0xf5, 0xe3][i];
    }
    id
}

fn usage(i: usize) -> u32 {
    if i < AXES {
        0x10030 + i as u32
    } else {
        0x90001 + (i - AXES) as u32
    }
}

fn text(dst: &mut [u8], value: &str, wide: bool) {
    dst.fill(0);
    for (out, byte) in dst
        .iter_mut()
        .step_by(if wide { 2 } else { 1 })
        .zip(value.bytes())
    {
        *out = byte;
    }
}

#[derive(Clone, Copy)]
pub(super) enum Info {
    Pad(Identity),
    Object(usize),
}

impl Info {
    fn sizes(self, wide: bool) -> (usize, usize) {
        let name = if wide { 520 } else { 260 };
        match self {
            Self::Pad(_) => (40 + 2 * name, 60 + 2 * name),
            Self::Object(_) => (32 + name, 56 + name),
        }
    }

    fn write(self, out: &mut [u8], wide: bool) {
        let (short, full) = self.sizes(wide);
        out.fill(0);
        put(out, 0, out.len() as u32);
        match self {
            Self::Pad(identity) => {
                out[4..20].copy_from_slice(&device_id(identity));
                out[20..36].copy_from_slice(&product_id(identity));
                put(out, 36, PAD_TYPE);
                for dst in out[40..short].chunks_exact_mut((short - 40) / 2) {
                    text(dst, identity.product(), wide);
                }
                if out.len() == full {
                    put(out, short + 16, 0x00050001);
                }
            }
            Self::Object(i) => {
                out[4..20].copy_from_slice(&object_guid(i));
                put(out, 24, object_id(i));
                if i < AXES {
                    put(out, 20, (4 * i) as u32);
                    put(out, 28, 0x100);
                    text(
                        &mut out[32..short],
                        [
                            "X Axis", "Y Axis", "Z Axis", "Rx Axis", "Ry Axis", "Rz Axis",
                        ][i],
                        wide,
                    );
                } else {
                    put(out, 20, (48 + i - AXES) as u32);
                    text(&mut out[32..short], &format!("Button {}", i - AXES), wide);
                }
                if out.len() == full {
                    put(out, short + 12, usage(i).rotate_left(16));
                }
            }
        }
    }

    pub(super) fn get(self, img: &mut Image, ptr: u64, wide: bool) -> DiResult<u64> {
        let size = word(read(img, ptr, 4)?, 0) as usize;
        let (short, full) = self.sizes(wide);
        if size != short && size != full {
            return Err(INVALID);
        }
        self.write(output(img, ptr, size)?, wide);
        Ok(0)
    }
}

impl System {
    pub(super) fn di_enumerate(
        &mut self,
        img: &mut Image,
        wide: bool,
        objects: bool,
        proc: u64,
        context: u64,
        filter: u32,
    ) -> DiResult<u64> {
        if !windows::proc_valid(img, proc) {
            return Err(INVALID);
        }
        let (count, size) = if objects {
            if filter & !0xdf != 0 {
                return Err(INVALID);
            }
            (OBJECTS, Info::Object(0).sizes(wide).1)
        } else {
            (4, Info::Pad(Identity::default()).sizes(wide).1)
        };
        let mut calls = Vec::new();
        let slot = objects as usize * 2 + wide as usize;
        let mut base = self.input.direct.descriptions[slot];
        for i in 0..count {
            let info = if objects {
                if filter != 0 && filter & object_id(i) & 0xff == 0 {
                    continue;
                }
                Info::Object(i)
            } else {
                if filter & (1 << i) == 0 {
                    continue;
                }
                Info::Pad(self.pad_identity(i))
            };
            // Callbacks can re-enter DirectInput. Keep separate stable records per object and encoding.
            if base == 0 {
                base = self
                    .alloc(img, (count * size) as u64)
                    .map_err(|_| OUT_OF_MEMORY)?;
                self.input.direct.descriptions[slot] = base;
            }
            let ptr = base + (i * size) as u64;
            info.write(output(img, ptr, size)?, wide);
            calls.push(Call {
                proc,
                args: [ptr, context, 0, 0],
            });
        }
        if !calls.is_empty() {
            self.windows.pending = Some(Callback::Enumerate(calls));
        }
        Ok(0)
    }
}

impl Device {
    pub(super) fn capabilities(&self, img: &mut Image, ptr: u64, attached: bool) -> DiResult<u64> {
        let size = word(read(img, ptr, 4)?, 0) as usize;
        if !matches!(size, 24 | 44) {
            return Err(INVALID);
        }
        let out = output(img, ptr, size)?;
        out[4..].fill(0);
        let flags = u32::from(attached) | 2 | 4 | (u32::from(self.format.is_some()) << 3);
        put(out, 4, flags);
        put(out, 8, PAD_TYPE);
        put(out, 12, AXES as u32);
        put(out, 16, (OBJECTS - AXES) as u32);
        Ok(0)
    }

    pub(super) fn object(&self, id: u32, how: u32) -> DiResult<usize> {
        match how {
            1 => self.format.as_ref().and_then(|f| f.at_offset(id)),
            2 => (0..OBJECTS).find(|&i| object_id(i) == id & 0xffffff),
            3 => (0..OBJECTS).find(|&i| usage(i) == id),
            _ => return Err(INVALID),
        }
        .ok_or(NOT_FOUND)
    }

    pub(super) fn property(
        &mut self,
        img: &mut Image,
        prop: u64,
        ptr: u64,
        set: bool,
        bridge: Option<(u16, u16, u16)>,
    ) -> DiResult<u64> {
        let h = read(img, ptr, 16).map_err(|_| INVALID)?;
        let (size, obj, how) = (word(h, 0) as usize, word(h, 8), word(h, 12));
        if word(h, 4) != 16 || how > 3 || how == 0 && obj != 0 {
            return Err(INVALID);
        }
        let expected = match prop {
            BUFFER_SIZE | AXIS_MODE | GRANULARITY | DEADZONE | SATURATION | JOYSTICK_ID
            | VIDPID => 20,
            RANGE | PHYSICAL_RANGE | LOGICAL_RANGE => 24,
            GUID_AND_PATH => 552,
            INSTANCE_NAME | PRODUCT_NAME => 536,
            _ => return Err(UNSUPPORTED),
        };
        if size != expected {
            return Err(INVALID);
        }
        if matches!(
            prop,
            GRANULARITY | RANGE | DEADZONE | SATURATION | PHYSICAL_RANGE | LOGICAL_RANGE
        ) {
            if how == 0 && !set {
                return Err(UNSUPPORTED);
            }
            let axes = if how == 0 {
                0..AXES
            } else {
                let i = self.object(obj, how)?;
                if i >= AXES {
                    return Err(UNSUPPORTED);
                }
                i..i + 1
            };
            if set {
                let data = read(img, ptr, size)?;
                let value = word(data, 16);
                for axis in &mut self.axes[axes] {
                    match prop {
                        RANGE => {
                            let max = word(data, 20) as i32;
                            if value as i32 > max {
                                return Err(INVALID);
                            }
                            axis.min = value as i32;
                            axis.max = max;
                        }
                        DEADZONE | SATURATION if value > 10000 => return Err(INVALID),
                        DEADZONE => axis.dead = value,
                        SATURATION => axis.saturation = value,
                        _ => return Err(DENIED),
                    }
                }
                if let Some(f) = &mut self.format {
                    f.invalidate();
                }
            } else {
                let i = axes.start;
                let axis = self.axes[i];
                let out = output(img, ptr, size)?;
                match prop {
                    GRANULARITY => put(out, 16, 1),
                    RANGE => {
                        put(out, 16, axis.min as u32);
                        put(out, 20, axis.max as u32);
                    }
                    DEADZONE => put(out, 16, axis.dead),
                    SATURATION => put(out, 16, axis.saturation),
                    _ => {
                        put(out, 16, 0);
                        put(out, 20, if matches!(i, 2 | 5) { 255 } else { 65535 });
                    }
                }
            }
        } else if how != 0 {
            return Err(UNSUPPORTED);
        } else if set {
            if !matches!(prop, BUFFER_SIZE | AXIS_MODE) {
                return Err(DENIED);
            }
            if self.status == Status::Held {
                return Err(ACQUIRED);
            }
            match (prop, word(read(img, ptr, size)?, 16)) {
                (_, 0) => (),
                (AXIS_MODE, 2..) => return Err(INVALID),
                _ => return Err(UNSUPPORTED),
            }
        } else {
            let out = output(img, ptr, size)?;
            match prop {
                BUFFER_SIZE | AXIS_MODE => put(out, 16, 0),
                GUID_AND_PATH => {
                    out[16..32].copy_from_slice(&hid::GUID);
                    text(&mut out[32..], &self.identity.path(), true);
                }
                INSTANCE_NAME | PRODUCT_NAME => text(&mut out[16..], self.identity.product(), true),
                JOYSTICK_ID => put(out, 16, self.identity.index as u32),
                VIDPID => put(
                    out,
                    16,
                    vidpid(bridge.unwrap_or_else(|| self.identity.attributes())),
                ),
                _ => return Err(UNSUPPORTED),
            }
        }
        Ok(0)
    }
}
