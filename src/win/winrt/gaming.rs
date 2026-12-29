use super::*;
use crate::win::mf::{
    Guid, Hr, NO_INTERFACE, NOT_IMPL, UNKNOWN, arg, guid, guid_at, out, put64, read,
};
use crate::win::xinput::Identity;
use std::collections::VecDeque;

const FACTORY: Guid = guid(0x00000035_0000_0000_c000_000000000046);
const INSPECTABLE: Guid = guid(0xaf86e2e0_b12d_4c6a_9c5a_d7aa65101e90);
const AGILE: Guid = guid(0x94ea2b94_e9cc_49e0_c0ff_ee64ca8f5b90);
const GAMEPAD: Guid = guid(0xbc7bb43c_0a69_3903_9e9d_a50f86a45de5);
const RAW: Guid = guid(0x7cad6d91_a7e1_4f71_9a78_33e9c5dfea62);
const CONTROLLER: Guid = guid(0x1baf6522_5f64_42c5_8267_b9fe2215bfbd);
const GAMEPAD2: Guid = guid(0x42676dc5_0856_47c4_9213_b395504c3a3c);
const CLASSES: [(&str, Guid); 5] = [
    (
        "Windows.Gaming.Input.Gamepad",
        guid(0x8bbce529_d49c_39e9_9560_e47dde96b7c8),
    ),
    (
        "Windows.Gaming.Input.RawGameController",
        guid(0xeb8d0792_e95a_4b19_afc7_0a59f8bf759e),
    ),
    (
        "Windows.Gaming.Input.RacingWheel",
        guid(0x3ac12cd5_581b_4936_9f94_69f1e6514c7d),
    ),
    (
        "Windows.Gaming.Input.ArcadeStick",
        guid(0x5c37b8c8_37b1_4ad8_9458_200f1a30018e),
    ),
    (
        "Windows.Gaming.Input.FlightStick",
        guid(0x5514924a_fecc_435e_83dc_5cec8a18a520),
    ),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Factory,
    Statics,
    Statics2,
    View,
    Gamepad,
    Raw,
    Controller,
}
impl Kind {
    fn methods(self) -> &'static [&'static str] {
        match self {
            Self::Factory => &["ActivateInstance"],
            Self::Statics => &[
                "AddArrival",
                "RemoveArrival",
                "AddRemoval",
                "RemoveRemoval",
                "Devices",
                "FromController",
            ],
            Self::Statics2 => &["FromController"],
            Self::View => &["GetAt", "Size", "IndexOf", "GetMany"],
            Self::Gamepad => &["GetVibration", "SetVibration", "Reading"],
            Self::Raw => &[
                "AxisCount",
                "ButtonCount",
                "Motors",
                "ProductId",
                "VendorId",
                "SwitchCount",
                "Label",
                "RawReading",
                "SwitchKind",
            ],
            Self::Controller => &[
                "Unsupported",
                "Unsupported",
                "Unsupported",
                "Unsupported",
                "Unsupported",
                "Unsupported",
                "Headset",
                "Wireless",
                "User",
            ],
        }
    }
}
struct Object {
    refs: u32,
    class: usize,
    kind: Kind,
    pad: Option<Identity>,
    devices: Vec<Identity>,
}

#[derive(Default)]
pub(super) struct State {
    tables: [u64; 7],
    objects: BTreeMap<u64, Object>,
    /// Objects that are the same for every caller. A game may hold on to
    /// thousands of views, so a search goes through these only.
    shared: Vec<u64>,
    handlers: BTreeMap<u64, (usize, bool, u64)>,
    next: u64,
    callbacks: VecDeque<(u64, u64, Option<Identity>)>,
    current: BTreeMap<u32, u64>,
}

impl System {
    fn gaming_object(
        &mut self,
        img: &mut Image,
        kind: Kind,
        class: usize,
        pad: Option<Identity>,
    ) -> Hr {
        let state = &mut self.winrt.gaming;
        if kind != Kind::View {
            for &p in &state.shared {
                if let Some(o) = state.objects.get_mut(&p)
                    && (o.kind, o.class, o.pad) == (kind, class, pad)
                {
                    o.refs = o.refs.saturating_add(1);
                    return Ok(p);
                }
            }
        }
        let mut table = state.tables[kind as usize];
        if table == 0 {
            let names = [
                "QueryInterface",
                "AddRef",
                "Release",
                "GetIids",
                "ClassName",
                "Trust",
            ];
            let methods = kind.methods();
            table = self
                .alloc(img, 8 * (names.len() + methods.len()) as u64)
                .map_err(|_| E_OUTOFMEMORY)?;
            let dll = self
                .module("windows.gaming.input.dll")
                .ok_or(E_OUTOFMEMORY)?;
            for (i, name) in names.iter().chain(methods).enumerate() {
                let method = self
                    .resolve(img, dll, format!("Gaming::{name}"))
                    .map_err(|_| E_OUTOFMEMORY)?;
                put64(img, table + 8 * i as u64, method)?;
            }
            self.winrt.gaming.tables[kind as usize] = table;
        }
        let p = self.alloc(img, 8).map_err(|_| E_OUTOFMEMORY)?;
        put64(img, p, table)?;
        let devices = if kind == Kind::View && class < 2 {
            let mask = self.hid_mask();
            (0..4)
                .filter(|&i| mask & (1 << i) != 0)
                .map(|i| self.pad_identity(i))
                .collect()
        } else {
            Vec::new()
        };
        self.winrt.gaming.objects.insert(
            p,
            Object {
                refs: 1,
                class,
                kind,
                pad,
                devices,
            },
        );
        if kind != Kind::View {
            self.winrt.gaming.shared.push(p);
        }
        Ok(p)
    }

    fn gaming_release(&mut self, p: u64) -> u64 {
        let Some(obj) = self.winrt.gaming.objects.get_mut(&p) else {
            return 0;
        };
        obj.refs -= 1;
        if obj.refs != 0 {
            return obj.refs as u64;
        }
        self.winrt.gaming.objects.remove(&p);
        self.winrt.gaming.shared.retain(|&q| q != p);
        self.free(p);
        0
    }

    fn gaming_factory(&mut self, img: &mut Image, class: usize, iid: Guid, dest: u64) -> Hr {
        put64(img, dest, 0)?;
        let kind = match iid {
            FACTORY | UNKNOWN | INSPECTABLE | AGILE => Kind::Factory,
            GAMEPAD2 if class == 0 => Kind::Statics2,
            _ if iid == CLASSES[class].1 => Kind::Statics,
            _ => return Err(NO_INTERFACE),
        };
        let p = self.gaming_object(img, kind, class, None)?;
        put64(img, dest, p)
    }

    pub(super) fn gaming_class(&self, img: &Image, h: u64) -> Option<usize> {
        let view = self.winrt.get(img, h).ok()?;
        if view.len > 64 {
            return None;
        }
        CLASSES.iter().position(|(s, _)| {
            s.len() == view.len as usize && view.units(img).is_ok_and(|v| v.eq(s.encode_utf16()))
        })
    }

    pub(super) fn gaming_activate(
        &mut self,
        img: &mut Image,
        class: usize,
        iid: u64,
        dest: u64,
    ) -> u64 {
        guid_at(img, iid)
            .and_then(|id| self.gaming_factory(img, class, id, dest))
            .unwrap_or_else(|hr| hr)
    }

    pub(in crate::win) fn gaming_call(&mut self, img: &mut Image, op: &str, cpu: &Cpu) -> u64 {
        self.gaming_method(img, op, cpu).unwrap_or_else(|hr| hr)
    }

    fn gaming_method(&mut self, img: &mut Image, op: &str, cpu: &Cpu) -> Hr {
        let [p, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if op == "DllGetActivationFactory" {
            put64(img, b, 0)?;
            let class = self.gaming_class(img, p).ok_or(0x80040111u64)?;
            return self.gaming_factory(img, class, FACTORY, b);
        }
        if op == "DllCanUnloadNow" {
            return Ok(u64::from(
                !self.winrt.gaming.objects.is_empty() || !self.winrt.gaming.handlers.is_empty(),
            ));
        }
        // The game may read the pad only through this interface.
        #[cfg(target_os = "android")]
        if matches!(
            op,
            "Gaming::Devices" | "Gaming::Reading" | "Gaming::RawReading"
        ) {
            self.poll_local_pad();
        }
        let obj = self.winrt.gaming.objects.get(&p).ok_or(E_POINTER)?;
        let (class, kind, pad) = (obj.class, obj.kind, obj.pad);
        let op = op.strip_prefix("Gaming::").ok_or(NOT_IMPL)?;
        match op {
            "AddRef" => {
                let obj = self.winrt.gaming.objects.get_mut(&p).unwrap();
                obj.refs = obj.refs.saturating_add(1);
                Ok(obj.refs as u64)
            }
            "Release" => Ok(self.gaming_release(p)),
            "QueryInterface" => {
                put64(img, c, 0)?;
                let iid = guid_at(img, b)?;
                if matches!(kind, Kind::Factory | Kind::Statics | Kind::Statics2) {
                    return self.gaming_factory(img, class, iid, c);
                }
                let target = match iid {
                    UNKNOWN | INSPECTABLE | AGILE => kind,
                    CONTROLLER if pad.is_some() => Kind::Controller,
                    GAMEPAD if pad.is_some() => Kind::Gamepad,
                    RAW if pad.is_some() => Kind::Raw,
                    _ if kind == Kind::View
                        && ((class == 0
                            && iid == guid(0xeb97bb69_09c9_5a99_86b2_3e36085284d4))
                            || (class == 1
                                && iid == guid(0x779cc322_40c0_55c1_8dc5_cc6e3afe02cf))) =>
                    {
                        kind
                    }
                    _ => return Err(NO_INTERFACE),
                };
                let result = if target == kind {
                    let obj = self.winrt.gaming.objects.get_mut(&p).unwrap();
                    obj.refs = obj.refs.saturating_add(1);
                    p
                } else {
                    self.gaming_object(img, target, usize::from(target == Kind::Raw), pad)?
                };
                put64(img, c, result)
            }
            "Trust" => mf::put32(img, b, 0),
            "Headset" | "User" => put64(img, b, 0),
            "AddArrival" | "AddRemoval" => {
                let table = img.read64(b).map_err(|_| E_INVALIDARG)?;
                for slot in [1, 2, 3] {
                    let proc = img
                        .read64(table.wrapping_add(8 * slot))
                        .map_err(|_| E_INVALIDARG)?;
                    img.callable(proc).map_err(|_| E_INVALIDARG)?;
                }
                let state = &mut self.winrt.gaming;
                state.next += 1;
                put64(img, c, state.next)?;
                state
                    .handlers
                    .insert(state.next, (class, op == "AddArrival", b));
                state.callbacks.push_back((b, 1, None));
                Ok(0)
            }
            "RemoveArrival" | "RemoveRemoval" => {
                let state = &mut self.winrt.gaming;
                if let Some(&(owner, arrival, handler)) = state.handlers.get(&b)
                    && owner == class
                    && arrival == (op == "RemoveArrival")
                {
                    state.handlers.remove(&b);
                    state
                        .callbacks
                        .retain(|(token, slot, _)| *slot != 3 || *token != b);
                    state.callbacks.push_back((handler, 2, None));
                }
                Ok(0)
            }
            "Devices" => {
                put64(img, b, 0)?;
                let ptr = self.gaming_object(img, Kind::View, class, None)?;
                put64(img, b, ptr)
            }
            "Size" => mf::put32(img, b, obj.devices.len() as u32),
            "IndexOf" => {
                let id = self.winrt.gaming.objects.get(&b).and_then(|o| o.pad);
                let index = obj.devices.iter().position(|&i| Some(i) == id);
                mf::put32(img, c, index.unwrap_or(0) as u32)?;
                out(img, d, 1)?[0] = u8::from(index.is_some());
                Ok(0)
            }
            "GetMany" => {
                let first = b as u32 as usize;
                let ids = obj.devices.get(first..).ok_or(E_BOUNDS)?;
                let n = ids.len().min(c as u32 as usize);
                let ids = ids[..n].to_vec();
                let count = arg(img, cpu, 5)?;
                mf::put32(img, count, 0)?;
                if n != 0 {
                    out(img, d, 8 * n)?;
                }
                for (i, id) in ids.into_iter().enumerate() {
                    let ptr = self.controller(img, class, id)?;
                    put64(img, d + 8 * i as u64, ptr)?;
                }
                mf::put32(img, count, n as u32)
            }
            "GetAt" | "FromController" => {
                put64(img, c, 0)?;
                let id = if op == "GetAt" {
                    *obj.devices.get(b as u32 as usize).ok_or(E_BOUNDS)?
                } else {
                    if class >= 2 {
                        return Ok(0);
                    }
                    let Some(id) = self.winrt.gaming.objects.get(&b).and_then(|o| o.pad) else {
                        return Ok(0);
                    };
                    id
                };
                let ptr = self.controller(img, class, id)?;
                put64(img, c, ptr)
            }
            _ if pad.is_some() => self.controller_method(img, op, cpu, pad.unwrap()),
            _ => Err(NOT_IMPL),
        }
    }

    fn controller(&mut self, img: &mut Image, class: usize, id: Identity) -> Hr {
        self.gaming_object(
            img,
            if class == 0 { Kind::Gamepad } else { Kind::Raw },
            class,
            Some(id),
        )
    }

    pub(in crate::win) fn gaming_changed(&mut self, index: usize, connected: bool) {
        let id = self.pad_identity(index);
        let state = &mut self.winrt.gaming;
        for (&token, &(class, arrival, _)) in &state.handlers {
            if class < 2 && arrival == connected {
                state.callbacks.push_back((token, 3, Some(id)));
            }
        }
    }

    pub(in crate::win) fn gaming_pending(&self) -> bool {
        !self.winrt.gaming.callbacks.is_empty()
    }

    pub(in crate::win) fn gaming_next(&mut self, img: &mut Image) -> Option<[u64; 5]> {
        if let Some(p) = self.winrt.gaming.current.remove(&img.tid) {
            self.gaming_release(p);
        }
        while let Some((key, slot, pad)) = self.winrt.gaming.callbacks.pop_front() {
            let (handler, value) = if let Some(id) = pad {
                let &(class, _, handler) = self.winrt.gaming.handlers.get(&key)?;
                let value = self.controller(img, class, id).ok()?;
                self.winrt.gaming.current.insert(img.tid, value);
                (handler, value)
            } else {
                (key, 0)
            };
            let table = img.read64(handler).ok()?;
            let proc = img.read64(table.wrapping_add(8 * slot)).ok()?;
            if img.callable(proc).is_ok() {
                return Some([proc, handler, 0, value, 0]);
            }
        }
        None
    }
}

impl System {
    fn controller_method(&mut self, img: &mut Image, op: &str, cpu: &Cpu, id: Identity) -> Hr {
        let [b, c] = [cpu.gpr[2], cpu.gpr[8]];
        let pad = self.input.pad(id).ok_or(0x8007048fu64)?;
        let (vendor, product, _) = id.attributes();
        let axis = |v: i16| {
            if v < 0 {
                f64::from(v) / 32768.
            } else {
                f64::from(v) / 32767.
            }
        };
        let axes = [
            axis(pad.lx),
            axis(pad.ly),
            axis(pad.rx),
            axis(pad.ry),
            f64::from(pad.lt) / 255.,
            f64::from(pad.rt) / 255.,
        ];
        let buttons = u32::from(pad.buttons);
        let mapped = ((buttons >> 4) & 3)
            | ((buttons >> 10) & 0x3c)
            | ((buttons & 15) << 6)
            | ((buttons & 0x300) << 2)
            | ((buttons & 0xc0) << 6);
        match op {
            "AxisCount" => mf::put32(img, b, 6),
            "ButtonCount" => mf::put32(img, b, 14),
            "SwitchCount" => mf::put32(img, b, 0),
            "Label" if (b as u32) < 14 => mf::put32(img, c, 0),
            "Label" | "SwitchKind" => Err(E_BOUNDS),
            "Wireless" => {
                out(img, b, 1)?[0] = u8::from(id.wireless());
                Ok(0)
            }
            "VendorId" | "ProductId" => {
                let value = if op == "VendorId" { vendor } else { product };
                out(img, b, 2)?.copy_from_slice(&value.to_le_bytes());
                Ok(0)
            }
            "Reading" => {
                let data = out(img, b, 64)?;
                data[..8].copy_from_slice(&(self.counter() / 1000).to_le_bytes());
                data[8..16].copy_from_slice(&u64::from(mapped).to_le_bytes());
                for (i, j) in [4, 5, 0, 1, 2, 3].into_iter().enumerate() {
                    data[16 + 8 * i..24 + 8 * i].copy_from_slice(&axes[j].to_le_bytes());
                }
                Ok(0)
            }
            "RawReading" => {
                let n = b as u32 as usize;
                let m = arg(img, cpu, 6)? as u32 as usize;
                if n < 14 || m < 6 {
                    return Err(E_BOUNDS);
                }
                let dest = arg(img, cpu, 7)?;
                let timestamp = arg(img, cpu, 8)?;
                for (i, byte) in out(img, c, 14)?.iter_mut().enumerate() {
                    *byte = ((mapped >> i) & 1) as u8;
                }
                for (i, value) in axes.into_iter().enumerate() {
                    put64(
                        img,
                        dest.wrapping_add(8 * i as u64),
                        if i < 4 {
                            (0.5 + value * 0.5).to_bits()
                        } else {
                            value.to_bits()
                        },
                    )?;
                }
                put64(img, timestamp, self.counter() / 1000)
            }
            "GetVibration" => {
                let data = out(img, b, 32)?;
                data.fill(0);
                for (i, n) in self.input.vibration(id.index).into_iter().enumerate() {
                    data[8 * i..8 * i + 8].copy_from_slice(&(f64::from(n) / 65535.).to_le_bytes());
                }
                Ok(0)
            }
            "SetVibration" => {
                let data = read(img, b, 32)?;
                let speeds = [0, 8].map(|at| {
                    let value = f64::from_le_bytes(data[at..at + 8].try_into().unwrap());
                    (value.clamp(0., 1.) * 65535.).round() as u16
                });
                let status = self.input.vibrate(id.index, speeds);
                Ok(if status == 0 {
                    0
                } else {
                    0x80070000 | u64::from(status)
                })
            }
            _ => Err(NOT_IMPL),
        }
    }
}

#[test]
fn gamepad_view_is_a_snapshot_but_readings_use_the_live_slot() {
    use crate::win::{mf::tests::Guest, xinput::BlackPad};
    let mut g = Guest::new();
    let p = g.p;
    let statics = g
        .sys
        .gaming_object(&mut g.img, Kind::Statics, 0, None)
        .unwrap();
    let pad = BlackPad {
        buttons: 0x1011,
        lx: i16::MIN,
        ry: i16::MAX,
        rt: 255,
        ..Default::default()
    };
    assert!(g.sys.update_pad(1, Some(pad)));
    assert_eq!(g.method(statics, 10, &[p]), 0);
    let view = g.qword(p);
    assert_eq!(g.method(view, 7, &[p]), 0);
    assert_eq!(g.dword(p), 1);
    assert_eq!(g.method(view, 6, &[0, p]), 0);
    let device = g.qword(p);
    assert_eq!(g.method(device, 8, &[p]), 0);
    assert_eq!(g.dword(p + 8), 0x45);
    assert_eq!(g.qword(p + 24), 1f64.to_bits());
    assert_eq!(g.qword(p + 32), (-1f64).to_bits());
    assert_eq!(g.qword(p + 56), 1f64.to_bits());
    assert!(g.sys.update_pad(1, None));
    assert_eq!(g.method(device, 8, &[p]), 0x8007048f);
    assert_eq!(g.method(view, 7, &[p]), 0);
    assert_eq!(g.dword(p), 1);
    for object in [view, device, statics] {
        assert_eq!(g.method(object, 2, &[]), 0);
    }
}
