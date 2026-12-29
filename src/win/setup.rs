use super::*;

mod config;
mod property;
const ROOT_ID: &str = r"HTREE\ROOT\0";
const DISPLAY_BASE: u32 = 0x100;
fn pad_id(id: xinput::Identity) -> String {
    format!(r"HID\{}\{}", id.hardware(), id.instance())
}

const START: u64 = 0x00fd_0000;
const DISPLAY: [u8; 16] = [
    0x68, 0xe9, 0x36, 0x4d, 0x25, 0xe3, 0xce, 0x11, 0xbf, 0xc1, 0x08, 0x00, 0x2b, 0xe1, 0x03, 0x18,
];
const CLASS: &str = "{4D36E968-E325-11CE-BFC1-08002BE10318}";

#[derive(Default)]
pub(super) struct Devices {
    live: u64,
    displays: u64,
    pads: [u64; 4],
    adapters: Vec<Adapter>,
    notifications: config::Notifications,
}

struct Adapter {
    name: String,
    hardware: String,
    instance: String,
    driver: String,
}

fn error(img: &mut Image, code: u32) -> Result<u64> {
    set_error(img, code)?;
    Ok(0)
}

fn put(img: &mut Image, addr: u64, value: u32) -> Result<()> {
    if addr != 0 {
        let p = img.writable(addr, 4)?;
        img.mem[p..p + 4].copy_from_slice(&value.to_le_bytes());
    }
    Ok(())
}

impl Devices {
    pub(super) fn disconnect_pad(&mut self, index: usize) {
        self.pads[index] = 0;
    }

    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    pub(super) fn add(
        &mut self,
        registry: &mut registry::Registry,
        name: String,
        vendor: u32,
        id: u32,
        version: u32,
    ) {
        let n = self.adapters.len();
        // The guest PCI identity must use the same full-width IDs as DXGI, including non-PCI GPUs.
        let hardware = format!(r"PCI\VEN_{vendor:04X}&DEV_{id:04X}&SUBSYS_00000000&REV_00");
        let instance = format!(r"{hardware}\BLACK_{n:04}");
        let driver = format!(r"{CLASS}\{n:04}");
        registry.add_display(&driver, &name, version);
        self.adapters.push(Adapter {
            name,
            hardware,
            instance,
            driver,
        })
    }
}

const HID_CLASS: [u8; 16] = [
    0xa0, 0x17, 0x5a, 0x74, 0xd3, 0x74, 0xd0, 0x11, 0xb6, 0xfe, 0, 0xa0, 0xc9, 0x0f, 0x57, 0xda,
];
fn structure(img: &Image, p: u64) -> Option<usize> {
    let at = img.writable(p, 32).ok()?;
    (img.mem[at..at + 4] == 32u32.to_le_bytes()).then_some(at)
}
fn record(img: &mut Image, at: usize, set: u64, i: usize, interface: bool) {
    let data = &mut img.mem[at..at + 32];
    data[4..20].copy_from_slice(if interface {
        &xinput::hid::GUID
    } else {
        &HID_CLASS
    });
    data[20..24].copy_from_slice(&(if interface { 1 } else { i as u32 + 1 }).to_le_bytes());
    data[24..].copy_from_slice(&(set | ((i as u64 + 1) << 32)).to_le_bytes());
}
fn slot(img: &Image, p: u64, set: u64, pads: u8, interface: bool) -> Option<usize> {
    let at = img.offset(p, 32).ok()?;
    let data = &img.mem[at..at + 32];
    let token = u64::from_le_bytes(data[24..].try_into().unwrap());
    let i = ((token >> 32) as usize).checked_sub(1)?;
    (i < 4
        && pads & (1 << i) != 0
        && token as u32 as u64 == set
        && data[..4] == 32u32.to_le_bytes()
        && data[4..20]
            == if interface {
                xinput::hid::GUID
            } else {
                HID_CLASS
            })
    .then_some(i)
}
fn detail(sys: &System, img: &mut Image, cpu: &Cpu, pads: u8, wide: bool) -> Result<u64> {
    let [set, p, out, cap] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9] as u32 as u64];
    let Some(i) = slot(img, p, set, pads, true) else {
        return error(img, 87);
    };
    let required = img.read64(cpu.gpr[4] + 40)?;
    let dev = img.read64(cpu.gpr[4] + 48)?;
    if out == 0 {
        if cap != 0 {
            return error(img, 1784);
        }
    } else {
        let Ok(at) = img.offset(out, 4) else {
            return error(img, 1784);
        };
        let cb = u32::from_le_bytes(img.mem[at..at + 4].try_into().unwrap());
        // The structure of a 32-bit program is packed.
        let known = match (crate::wow::enabled(), wide) {
            (true, true) => cb == 6,
            (true, false) => cb == 5,
            (false, true) => (6..=8).contains(&cb),
            (false, false) => cb == 8,
        };
        if !known {
            return error(img, 1784);
        }
    }
    let mut path = sys.hid_name(i);
    path.make_ascii_lowercase();
    let bytes = 4 + (path.len() + 1) * (1 + usize::from(wide));
    if put(img, required, bytes as u32).is_err() {
        return error(img, 998);
    }
    if dev != 0
        && let Some(at) = structure(img, dev)
    {
        record(img, at, set, i, false);
    }
    if cap < bytes as u64 {
        return error(img, 122);
    }
    if img.writable(out, bytes).is_err() {
        return error(img, 1784);
    }
    paths::write(img, out + 4, &path, wide, path.len())?;
    Ok(1)
}

fn pad_property(img: &mut Image, cpu: &Cpu, op: &str, id: xinput::Identity) -> Result<u64> {
    let wide = op.ends_with('W');
    let sp = cpu.gpr[4];
    let instance = op.starts_with("SetupDiGetDeviceInstanceId");
    let hw = format!(r"HID\{}", id.hardware());
    let (text, kind, out, cap, required) = if instance {
        (
            format!(r"{hw}\{}", id.instance()),
            1,
            cpu.gpr[8],
            cpu.gpr[9] as u32,
            img.read64(sp + 40)?,
        )
    } else {
        let (text, kind) = match cpu.gpr[8] as u32 {
            0 | 12 => (id.product().into(), 1),
            1 => (hw, 7),
            7 => ("HIDClass".into(), 1),
            8 => ("{745A17A0-74D3-11D0-B6FE-00A0C90F57DA}".into(), 1),
            11 => (id.manufacturer().into(), 1),
            22 => ("HID".into(), 1),
            _ => return error(img, 13),
        };
        put(img, cpu.gpr[9], kind)?;
        (
            text,
            kind,
            img.read64(sp + 40)?,
            img.read64(sp + 48)? as u32,
            img.read64(sp + 56)?,
        )
    };
    let step = 1 + usize::from(wide);
    let units = text.len() + 1 + usize::from(kind == 7);
    let bytes = units * step;
    let needed = if instance { units } else { bytes };
    put(img, required, needed as u32)?;
    if out == 0 || (cap as usize) < needed {
        return error(img, 122);
    }
    let at = img.writable(out, bytes)?;
    if kind == 7 {
        img.mem[at + bytes - step..at + bytes].fill(0);
    }
    paths::write(img, out, &text, wide, text.len())?;
    Ok(1)
}

impl System {
    pub(super) fn setup_api(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let wide = op.ends_with('W');
        let sp = cpu.gpr[4];
        if op == "SetupGetInfDriverStoreLocationW" {
            // No INF store is mounted for the process.
            return error(img, 120);
        }
        let connected = self.hid_mask();
        let sets = &mut self.device_sets;
        if matches!(op, "SetupDiGetClassDevsW" | "SetupDiGetClassDevsA") {
            let flags = d as u32;
            if a == 0 && flags & 4 == 0 {
                set_error(img, 87)?;
                return Ok(u64::MAX);
            }
            if sets.live == u64::MAX {
                set_error(img, 8)?;
                return Ok(u64::MAX);
            }
            let display = flags & 16 == 0
                && (flags & 4 != 0 || {
                    let p = img.offset(a, 16)?;
                    img.mem[p..p + 16] == DISPLAY
                })
                && (b == 0 || string(img, b, wide)?.eq_ignore_ascii_case("PCI"));
            let idx = sets.live.trailing_ones();
            if display {
                #[cfg(any(target_os = "android", black_mac_vulkan))]
                if sets.adapters.is_empty() {
                    self.dxgi.populate_devices(sets, &mut self.registry)?;
                }
                sets.displays |= 1 << idx;
            }
            if connected != 0
                && flags & 16 != 0
                && (flags & 4 != 0
                    || img
                        .offset(a, 16)
                        .is_ok_and(|p| img.mem[p..p + 16] == xinput::hid::GUID))
                && (b == 0 || string(img, b, wide)?.eq_ignore_ascii_case("HID"))
            {
                for (i, mask) in sets.pads.iter_mut().enumerate() {
                    if connected & (1 << i) != 0 {
                        *mask |= 1 << idx;
                    }
                }
            }
            sets.live |= 1 << idx;
            return Ok(START + idx as u64);
        }
        let idx = a.wrapping_sub(START);
        if idx >= 64 || sets.live & (1 << idx) == 0 {
            return error(img, 6);
        }
        if matches!(
            op,
            "SetupDiOpenDeviceInterfaceW" | "SetupDiOpenDeviceInterfaceA"
        ) {
            if b == 0 {
                return error(img, 87);
            }
            let Ok(path) = string(img, b, wide) else {
                return error(img, 87);
            };
            let Some(i) = (0..4).find(|&i| {
                connected & (1 << i) != 0 && self.hid_name(i).eq_ignore_ascii_case(&path)
            }) else {
                return error(img, 0xe0000225);
            };
            if d != 0 {
                let Some(at) = structure(img, d) else {
                    return error(img, 1784);
                };
                record(img, at, a, i, true);
            }
            self.device_sets.pads[i] |= 1 << idx;
            return Ok(1);
        }
        if op == "SetupDiDestroyDeviceInfoList" {
            sets.live &= !(1 << idx);
            sets.displays &= !(1 << idx);
            for mask in &mut sets.pads {
                *mask &= !(1 << idx);
            }
            return Ok(1);
        }
        let displays = sets.displays & (1 << idx) != 0;
        let pads = sets.pads.iter().enumerate().fold(0u8, |v, (i, set)| {
            v | (u8::from(set & (1 << idx) != 0) << i)
        }) & connected;
        if op == "SetupDiGetDeviceInterfacePropertyW" {
            let Some(i) = slot(img, b, a, pads, true) else {
                return error(img, 87);
            };
            return property::query(img, cpu, property::Device::Pad(self.pad_identity(i)), true);
        }
        if op.starts_with("SetupDiGetDeviceInterfaceDetail") {
            return detail(self, img, cpu, pads, wide);
        }
        if op == "SetupDiEnumDeviceInterfaces" {
            if pads == 0
                || !img
                    .offset(c, 16)
                    .is_ok_and(|p| img.mem[p..p + 16] == xinput::hid::GUID)
            {
                return error(img, 259);
            }
            let out = img.read64(sp + 40)?;
            let Some(at) = structure(img, out) else {
                return error(img, 87);
            };
            let filter = if b != 0 {
                let Some(i) = slot(img, b, a, pads, false) else {
                    return error(img, 87);
                };
                1 << i
            } else {
                pads
            };
            img.mem[at + 4..at + 32].fill(0);
            let Some(i) = (0..4)
                .filter(|i| filter & (1 << i) != 0)
                .nth(d as u32 as usize)
            else {
                return error(img, 259);
            };
            record(img, at, a, i, true);
            return Ok(1);
        }
        if op == "SetupDiEnumDeviceInfo" {
            let index = b as u32;
            if index < pads.count_ones() {
                let Some(i) = (0..4).filter(|i| pads & (1 << i) != 0).nth(index as usize) else {
                    return error(img, 259);
                };
                let Some(at) = structure(img, c) else {
                    return error(img, 1784);
                };
                record(img, at, a, i, false);
                return Ok(1);
            }
            let index = index - pads.count_ones();
            if !displays || index as usize >= sets.adapters.len() {
                return error(img, 259);
            }
            if c == 0 {
                return error(img, 87);
            }
            let p = img.writable(c, 32)?;
            let data = &mut img.mem[p..p + 32];
            if data[..4] != 32_u32.to_le_bytes() {
                return error(img, 1784);
            }
            data[4..20].copy_from_slice(&DISPLAY);
            data[20..24].copy_from_slice(&(index + DISPLAY_BASE).to_le_bytes());
            data[24..].copy_from_slice(&a.to_le_bytes());
            return Ok(1);
        }
        if pads != 0
            && let Some(i) = slot(img, b, a, pads, false)
        {
            if op == "SetupDiGetDevicePropertyW" {
                return property::query(
                    img,
                    cpu,
                    property::Device::Pad(self.pad_identity(i)),
                    false,
                );
            }
            return pad_property(img, cpu, op, self.pad_identity(i));
        }
        if b == 0 || !displays {
            return error(img, 87);
        }
        let p = img.offset(b, 32)?;
        let data = &img.mem[p..p + 32];
        if data[..4] != 32u32.to_le_bytes()
            || data[4..20] != DISPLAY
            || data[24..] != a.to_le_bytes()
        {
            return error(img, 87);
        }
        let n = u32::from_le_bytes(data[20..24].try_into().unwrap());
        let Some(dev) = sets.adapters.get(n.wrapping_sub(DISPLAY_BASE) as usize) else {
            return error(img, 87);
        };
        if op == "SetupDiGetDevicePropertyW" {
            return property::query(img, cpu, property::Device::Display(dev), false);
        }
        let instance = op.starts_with("SetupDiGetDeviceInstanceId");
        let (text, kind, out, capacity, required) = if instance {
            (&*dev.instance, 1, c, d as u32, img.read64(sp + 40)?)
        } else {
            let (text, kind) = match c as u32 {
                0 | 12 => (&*dev.name, 1),
                1 => (&*dev.hardware, 7),
                7 => ("Display", 1),
                8 => (CLASS, 1),
                9 => (&*dev.driver, 1),
                22 => ("PCI", 1),
                _ => return error(img, 13),
            };
            put(img, d, kind)?;
            (
                text,
                kind,
                img.read64(sp + 40)?,
                img.read64(sp + 48)? as u32,
                img.read64(sp + 56)?,
            )
        };
        let units = paths::units(text, wide);
        let step = 1 + wide as usize;
        let bytes = (units + 1 + usize::from(kind == 7)) * step;
        let needed = if instance { bytes / step } else { bytes };
        put(img, required, needed as u32)?;
        if out == 0 || (capacity as usize) < needed {
            return error(img, 122);
        }
        if kind == 7 {
            let q = img.writable(out, bytes)?;
            img.mem[q + bytes - step..q + bytes].fill(0);
        }
        paths::write(img, out, text, wide, units)?;
        Ok(1)
    }
}

#[test]
fn display_catalog_uses_dxgi_ids_and_read_only_keys() {
    let mut v = crate::tests::vm(&[0xc3]);
    let mut s = System::new(&v.image);
    s.device_sets.add(
        &mut s.registry,
        "Test GPU".into(),
        0xabcd,
        0xABCDEF03,
        0x3210_7654,
    );
    let base = v.image.stack - 3000;
    let out = base + 128;
    let len = base + 16;
    let ty = base + 24;
    let entry = base + 48;
    let key = base + 1024;
    let driver = base + 1400;
    let handle = base + 1460;
    paths::write(&mut v.image, base, "PCI", true, 3).unwrap();
    let (cpu, img) = (&mut v.cpu, &mut v.image);
    cpu.gpr[4] = base + 1600;
    let mut call = |name: &str, args: &[u64], img: &mut Image| {
        for (i, n) in args.iter().enumerate() {
            if i < 4 {
                cpu.gpr[[1, 2, 8, 9][i]] = *n;
            } else {
                img.put64(cpu.gpr[4] + 8 * (i as u64 + 1), *n).unwrap();
            }
        }
        if name.starts_with("Setup") {
            s.setup_api(name, cpu, img).unwrap()
        } else {
            s.registry.call(img, cpu, name).unwrap()
        }
    };
    let set = call("SetupDiGetClassDevsW", &[0, base, 0, 4], img);
    assert_ne!(set, u64::MAX);
    img.put64(entry, 32).unwrap();
    assert_eq!(call("SetupDiEnumDeviceInfo", &[set, 0, entry], img), 1);
    assert_eq!(call("SetupDiEnumDeviceInfo", &[set, 1, entry], img), 0);
    let prop = "SetupDiGetDeviceRegistryPropertyW";
    assert_eq!(call(prop, &[set, entry, 1, ty, 0, 0, len], img), 0);
    let n = img.read64(len).unwrap() & 0xffffffff;
    assert_eq!(call(prop, &[set, entry, 1, ty, out, n - 1, len], img), 0);
    assert_eq!(call(prop, &[set, entry, 1, ty, out, n, len], img), 1);
    assert_eq!(img.read64(ty).unwrap() & 0xffffffff, 7);
    let id = string(img, out, true).unwrap();
    assert_eq!(id, r"PCI\VEN_ABCD&DEV_ABCDEF03&SUBSYS_00000000&REV_00");
    assert_eq!(n, 2 * (id.len() as u64 + 2));
    assert_eq!(img.read64(out + n - 4).unwrap() & 0xffffffff, 0);
    assert_eq!(call(prop, &[set, entry, 7, ty, out, 256, len], img), 1);
    assert_eq!(string(img, out, true).unwrap(), "Display");
    assert_eq!(call(prop, &[set, entry, 9, ty, out, 256, len], img), 1);
    let path = format!(
        r"SYSTEM\CurrentControlSet\Control\Class\{}",
        string(img, out, true).unwrap()
    );
    paths::write(img, key, &path, true, path.len()).unwrap();
    paths::write(img, driver, "DriverVersion", true, 13).unwrap();
    let machine = 0xffff_ffff_8000_0002;
    assert_eq!(
        call(
            "RegOpenKeyExW",
            &[0x8000_0001, key, 0, 0x20019, handle],
            img
        ),
        2
    );
    assert_eq!(
        call("RegOpenKeyExW", &[machine, key, 0, 0x20006, handle], img),
        5
    );
    assert_eq!(
        call("RegOpenKeyExW", &[machine, key, 0, 0x20019, handle], img),
        0
    );
    let h = img.read64(handle).unwrap();
    assert_eq!(
        call("RegQueryValueExW", &[h, driver, 0, ty, 0, len], img),
        0
    );
    assert_eq!(
        call("RegQueryValueExW", &[h, driver, 0, ty, out, len], img),
        0
    );
    assert_eq!(string(img, out, true).unwrap(), "0.0.12816.30292");
    assert_eq!(call("RegDeleteValueW", &[h, driver], img), 5);
    assert_eq!(call("RegCloseKey", &[h], img), 0);
    assert_eq!(call("SetupDiDestroyDeviceInfoList", &[set], img), 1);
    assert_eq!(call("SetupDiEnumDeviceInfo", &[set, 0, entry], img), 0);
    let empty = call("SetupDiGetClassDevsW", &[0, 0, 0, 4 | 16], img);
    assert_eq!(call("SetupDiEnumDeviceInfo", &[empty, 0, entry], img), 0);
}

#[test]
fn setup_sony_pnp_identity_tracks_the_live_hid_instance() {
    use xinput::{
        HidBus, HidMode, HidPad,
        hid::{GUID, tests::call},
    };
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let guid = img.stack - 2048;
    let (entry, dev, ty, n, out) = (guid + 32, guid + 64, guid + 96, guid + 104, guid + 112);
    let p = img.writable(guid, 16).unwrap();
    img.mem[p..p + 16].copy_from_slice(&GUID);
    macro_rules! invoke {
        ($name:expr, $($arg:expr),*) => {call(&mut sys, &mut img, $name, &[$($arg),*])}
    }
    let mut report = [0; 64];
    report[0] = 1;
    report[8] = 8;
    for mode in [HidMode::Native, HidMode::Automatic, HidMode::XInput] {
        let device = HidPad {
            vendor: 0x054c,
            product: 0x0df2,
            version: 0x0401,
            bus: HidBus::Usb,
            mode,
        };
        sys.update_hid_pad(2, device, &report).unwrap();
        let path = sys.hid_name(2);
        let hw = if mode == HidMode::XInput {
            r"HID\VID_054C&PID_0DF2&IG_02"
        } else {
            r"HID\VID_054C&PID_0DF2"
        };
        let set = invoke!("SetupDiGetClassDevsW", guid, 0, 0, 18);
        let enumerate = "SetupDiEnumDeviceInterfaces";
        let detail = "SetupDiGetDeviceInterfaceDetailW";
        img.put64(entry, 32).unwrap();
        img.put64(dev, 32).unwrap();
        img.put64(out, 8).unwrap();
        assert_eq!(invoke!(enumerate, set, 0, guid, 0, entry), 1);
        assert_eq!(invoke!(detail, set, entry, out, 512, n, dev), 1);
        assert_eq!(
            string(&img, out + 4, true).unwrap(),
            path.to_ascii_lowercase()
        );
        let h = invoke!("CreateFileW", out + 4, 0, 7, 0, 3, 0, 0);
        assert_ne!(h, u64::MAX);
        img.put64(out, 12).unwrap();
        assert_eq!(invoke!("HidD_GetAttributes", h, out), 1);
        assert_eq!(
            img.read64(out + 4).unwrap() & 0xffff_ffff_ffff,
            0x0401_0df2_054c
        );
        assert_eq!(invoke!("CloseHandle", h), 1);
        for (id, text) in [
            (1, hw),
            (0, "Wireless Controller"),
            (12, "Wireless Controller"),
            (11, "Sony"),
        ] {
            assert_eq!(
                invoke!(
                    "SetupDiGetDeviceRegistryPropertyW",
                    set,
                    dev,
                    id,
                    ty,
                    out,
                    512,
                    n
                ),
                1
            );
            assert_eq!(string(&img, out, true).unwrap(), text);
            if id == 1 {
                let required = img.read64(n).unwrap() as u32;
                assert_eq!(required, 2 * (text.len() as u32 + 2));
                assert_eq!(img.read64(out + u64::from(required) - 4).unwrap() as u32, 0);
            }
        }
        assert_eq!(
            invoke!("SetupDiGetDeviceInstanceIdA", set, dev, out, 256, n),
            1
        );
        let instance = string(&img, out, false).unwrap();
        assert!(instance.starts_with(&format!(r"{hw}\Black2-")));
        assert!(path.contains(&instance.replace('\\', "#")));
        assert!(sys.disconnect_hid_pad(2));
        sys.update_hid_pad(2, device, &report).unwrap();
        assert_ne!(sys.hid_name(2), path);
        assert_eq!(invoke!(enumerate, set, 0, guid, 0, entry), 0);
        assert_eq!(invoke!(detail, set, entry, out, 512, n, dev), 0);
        assert_eq!(invoke!("SetupDiDestroyDeviceInfoList", set), 1);
        assert!(sys.disconnect_hid_pad(2));
    }
}
