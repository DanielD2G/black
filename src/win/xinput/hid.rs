use super::{BlackPad, Cpu, Image, Result, System, sony::Layout};
use crate::win::{files::completion, paths, set_error};
use std::collections::{BTreeMap, BTreeSet};

mod layout;
mod usages;

const DEVICE: u64 = 0x00eb_0000;
pub(in crate::win) const GUID: [u8; 16] = [
    0xb2, 0x55, 0x1e, 0x4d, 0x6f, 0xf1, 0xcf, 0x11, 0x88, 0xcb, 0, 0x11, 0x11, 0, 0, 0x30,
];
const FILE: u64 = 0x00eb_1000;
const LIMIT: u64 = 64;
const UINT_ERROR: u64 = u32::MAX as u64;
const DESCRIPTOR: u64 = u64::from_le_bytes(*b"BlackH01");
const REPORT: usize = 13;
const SUCCESS: u64 = 0x00110000;
const BAD_DESCRIPTOR: u64 = 0xc0110001;
const BAD_REPORT_TYPE: u64 = 0xc0110002;
const SHORT_BUFFER: u64 = 0xc0110007;
const AXES: [u8; 6] = [0x30, 0x31, 0x33, 0x34, 0x32, 0x35];

struct File {
    index: Option<usize>,
    read: bool,
    shared: bool,
    overlapped: bool,
    reads: u8,
    report_len: u32,
    buffers: u32,
}

#[derive(Default)]
pub(super) struct Devices {
    files: BTreeMap<u64, File>,
    descriptors: BTreeSet<u64>,
    next: u64,
}

impl Devices {
    pub(super) fn disconnect(&mut self, index: usize) {
        for file in self.files.values_mut() {
            if file.index == Some(index) {
                file.index = None;
            }
        }
    }
}

pub(in crate::win) fn is_file(h: u64) -> bool {
    (FILE..FILE + LIMIT * 4).contains(&h)
}

#[cfg(test)]
pub(in crate::win) fn name(index: usize) -> String {
    // Windows applications identify XInput collections by the IG_ marker.
    format!(
        r"\\?\HID#VID_045E&PID_028E&IG_{index:02}#Black{index}#{{4d1e55b2-f16f-11cf-88cb-001111000030}}"
    )
}

fn fail(img: &mut Image, error: u32, ret: u64) -> Result<u64> {
    set_error(img, error)?;
    Ok(ret)
}
fn get32(img: &Image, p: u64) -> Result<u32> {
    let at = img.offset(p, 4)?;
    Ok(u32::from_le_bytes(img.mem[at..at + 4].try_into().unwrap()))
}
fn put(img: &mut Image, p: u64, bytes: &[u8]) -> Result<()> {
    let at = img.writable(p, bytes.len())?;
    img.mem[at..at + bytes.len()].copy_from_slice(bytes);
    Ok(())
}
fn put32(img: &mut Image, p: u64, value: u32) -> Result<()> {
    put(img, p, &value.to_le_bytes())
}

impl System {
    fn hid_handle(&self, index: usize) -> u64 {
        let generation = self.input.slots[index].connection();
        (DEVICE + index as u64 * 4) | u64::from(generation) << 32
    }

    pub(in crate::win) fn hid_mask(&self) -> u8 {
        self.input
            .slots
            .iter()
            .enumerate()
            .fold(0, |mask, (i, slot)| {
                mask | (u8::from(slot.raw.is_some()) << i)
            })
    }

    pub(in crate::win) fn raw_controllers(
        &self,
        op: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if op == "GetRawInputDeviceList" {
            if c as u32 != 16 || b == 0 || a & 3 != 0 {
                return fail(img, 87, UINT_ERROR);
            }
            let slots = self
                .input
                .slots
                .iter()
                .enumerate()
                .filter(|(_, slot)| slot.raw.is_some());
            let count = slots.clone().count() as u32;
            if a == 0 || get32(img, b)? < count {
                put32(img, b, count)?;
                return if a == 0 {
                    Ok(0)
                } else {
                    fail(img, 122, UINT_ERROR)
                };
            }
            if count > 0 {
                img.writable(a, count as usize * 16)?;
                for (n, (i, _)) in slots.enumerate() {
                    let p = a + n as u64 * 16;
                    img.put64(p, self.hid_handle(i))?;
                    img.put64(p + 8, 2)?;
                }
            }
            return Ok(count as u64);
        }
        let index = (a.wrapping_sub(DEVICE) as u32 / 4) as usize;
        if a & 3 != 0
            || !self
                .input
                .slots
                .get(index)
                .is_some_and(|slot| slot.raw.is_some())
            || self.hid_handle(index) != a
        {
            return fail(img, 6, UINT_ERROR);
        }
        if d == 0 || c & 3 != 0 {
            return fail(img, 87, UINT_ERROR);
        }
        const PREPARSED: u32 = 0x20000005;
        const NAME: u32 = 0x20000007;
        const INFO: u32 = 0x2000000b;
        let key = self.hid_name(index);
        let size = match b as u32 {
            NAME => key.len() as u32 + 1,
            INFO => 32,
            PREPARSED => 8,
            _ => return fail(img, 87, UINT_ERROR),
        };
        if c == 0 || get32(img, d)? < size {
            put32(img, d, size)?;
            return if c == 0 {
                Ok(0)
            } else {
                fail(img, 122, UINT_ERROR)
            };
        }
        match b as u32 {
            NAME => paths::write(img, c, &key, op.ends_with('W'), key.len())?,
            PREPARSED => img.put64(c, self.input.slots[index].layout().descriptor())?,
            _ => {
                if get32(img, c)? != 32 {
                    return fail(img, 87, UINT_ERROR);
                }
                img.writable(c, 32)?;
                let (vid, pid, ver) = self.hid_identity(index);
                for (i, word) in [
                    32,
                    2,
                    u32::from(vid),
                    u32::from(pid),
                    u32::from(ver),
                    0x50001,
                    0,
                    0,
                ]
                .into_iter()
                .enumerate()
                {
                    put32(img, c + 4 * i as u64, word)?;
                }
            }
        }
        Ok(size as u64)
    }

    pub(in crate::win) fn open_hid(
        &mut self,
        key: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<u64> {
        let Some(index) = self
            .input
            .slots
            .iter()
            .enumerate()
            .position(|(i, s)| s.raw.is_some() && key.eq_ignore_ascii_case(&self.hid_name(i)))
        else {
            return fail(img, 2, u64::MAX);
        };
        let access = cpu.gpr[2] as u32;
        let share = cpu.gpr[8] as u32;
        let sp = cpu.gpr[4];
        if share & !7 != 0 || img.read64(sp + 40)? as u32 != 3 {
            return fail(img, 87, u64::MAX);
        }
        if access & 0x50000002 != 0 {
            return fail(img, 5, u64::MAX);
        }
        let read = access & 0x80000001 != 0;
        let shared = share & 1 != 0;
        let overlapped = img.read64(sp + 48)? & 0x40000000 != 0;
        let hid = &mut self.input.hid;
        if hid
            .files
            .values()
            .any(|f| f.index == Some(index) && (read && !f.shared || f.read && !shared))
        {
            return fail(img, 32, u64::MAX);
        }
        for _ in 0..LIMIT {
            let h = FILE + 4 * hid.next;
            hid.next = (hid.next + 1) % LIMIT;
            if let std::collections::btree_map::Entry::Vacant(e) = hid.files.entry(h) {
                e.insert(File {
                    index: Some(index),
                    read,
                    shared,
                    overlapped,
                    reads: 0,
                    buffers: 32,
                    report_len: self.input.slots[index].layout().len() as u32,
                });
                return Ok(h);
            }
        }
        fail(img, 4, u64::MAX)
    }

    pub(in crate::win) fn hid_file(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [h, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let files = &mut self.input.hid.files;
        if op == "CloseHandle" {
            let Some(file) = files.remove(&h) else {
                return fail(img, 6, 0);
            };
            if file.reads == 2
                && let Some(index) = file.index
            {
                self.input.slots[index].native_reader(index, false, self.input.disabled);
            }
            return Ok(1);
        }
        let Some(file) = files.get_mut(&h) else {
            return fail(img, 6, 0);
        };
        if op == "CancelIo" {
            return Ok(1);
        }
        if op.starts_with("GetOverlappedResult") {
            if !file.overlapped
                || b == 0
                || c == 0
                || img.read_word(b)? != 0
                || img.read_word(b + completion::layout().count)? != u64::from(file.report_len)
            {
                return fail(img, 87, 0);
            }
            put32(img, c, file.report_len)?;
            return Ok(1);
        }
        let Some(index) = file.index else {
            return fail(img, 1167, 0);
        };
        let slot = &mut self.input.slots[index];
        let size = slot.layout().len() as u32;
        let Some(pad) = slot.raw else {
            return fail(img, 1167, 0);
        };
        if !file.read {
            return fail(img, 5, 0);
        }
        let ov = img.read64(cpu.gpr[4] + 40)?;
        if (file.overlapped || d == 0) && ov == 0 || b == 0 || (c as u32) < size {
            return fail(img, 87, 0);
        }
        if d != 0 {
            img.writable(d, 4)?;
        }
        let event = if ov != 0 {
            img.writable(ov, completion::layout().size)?;
            img.read_word(ov + completion::layout().event)? & !1
        } else {
            0
        };
        if event != 0 && !self.sync.is_event(event) {
            return fail(img, 6, 0);
        }
        // Reading the latest controller snapshot can complete inline even with OVERLAPPED.
        if let Some(source) = &slot.source {
            put(img, b, source.report())?;
        } else {
            put(img, b, &report(pad))?;
        }
        if d != 0 {
            put32(img, d, size)?;
        }
        if ov != 0 {
            completion::progress(img, ov, 0, size.into())?;
            file.report_len = size;
            if event != 0 {
                self.sync.signal(event, true);
            }
        }
        // Enumeration, failed requests and a single probe do not claim native input.
        if slot.source.is_some() && file.reads < 2 {
            file.reads += 1;
            if file.reads == 2 {
                slot.native_reader(index, true, self.input.disabled);
            }
        }
        Ok(1)
    }
}

pub(in crate::win) fn report(pad: BlackPad) -> [u8; REPORT] {
    let b = pad.buttons;
    let buttons = b >> 12 | (b & 0x300) >> 4 | (b & 0xf0) << 2 | (b & 0xf) << 10;
    let mut data = [0; REPORT];
    data[1..3].copy_from_slice(&buttons.to_le_bytes());
    for (out, axis) in data[3..11].as_chunks_mut::<2>().0.iter_mut().zip([
        pad.lx,
        pad.ly.saturating_neg(),
        pad.rx,
        pad.ry.saturating_neg(),
    ]) {
        *out = (axis as u16 ^ 0x8000).to_le_bytes();
    }
    data[11] = pad.lt;
    data[12] = pad.rt;
    data
}

impl System {
    pub(in crate::win) fn hid_api(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if op.starts_with("HidP_") {
            let descriptor = match op {
                "HidP_GetCaps" => a,
                "HidP_MaxDataListLength" => b,
                "HidP_GetButtonCaps" | "HidP_GetValueCaps" | "HidP_GetData" => d,
                _ => return usages::parse(op, cpu, img),
            };
            let Some(layout) = Layout::read(img, descriptor) else {
                return Ok(if op == "HidP_MaxDataListLength" {
                    0
                } else {
                    BAD_DESCRIPTOR
                });
            };
            return match op {
                "HidP_GetCaps" => {
                    let mut info = [0; 64];
                    for (word, v) in [
                        (0, 5_u16),
                        (1, 1),
                        (2, layout.len() as u16),
                        (22, 1),
                        (23, 1),
                        (24, layout.axes().len() as u16),
                        (25, layout.count()),
                    ] {
                        info[2 * word..2 * word + 2].copy_from_slice(&v.to_le_bytes());
                    }
                    put(img, b, &info)?;
                    Ok(SUCCESS)
                }
                "HidP_MaxDataListLength" => Ok(if a as u32 == 0 {
                    u64::from(layout.count())
                } else {
                    0
                }),
                _ if a as u32 > 2 => Ok(BAD_REPORT_TYPE),
                "HidP_GetData" => get_data(cpu, img, layout),
                _ => capabilities(img, b, c, a as u32 == 0, op == "HidP_GetButtonCaps", layout),
            };
        }
        if op == "HidD_FreePreparsedData" {
            if !self.input.hid.descriptors.remove(&a) || Layout::read(img, a).is_none() {
                return fail(img, 6, 0);
            }
            img.put64(a, 0)?;
            self.free(a);
            return Ok(1);
        }
        let Some(file) = self.input.hid.files.get_mut(&a) else {
            return fail(img, 6, 0);
        };
        let Some(index) = file.index else {
            return fail(img, 1167, 0);
        };
        match op {
            "HidD_SetNumInputBuffers" => {
                if !(2..=512).contains(&(b as u32)) {
                    return fail(img, 87, 0);
                }
                file.buffers = b as u32;
            }
            "HidD_GetNumInputBuffers" => {
                if put32(img, b, file.buffers).is_err() {
                    return fail(img, 998, 0);
                }
            }
            "HidD_GetIndexedString" => {
                // The virtual collections have no indexed string descriptors.
                return fail(img, if c == 0 || d as u32 == 0 { 87 } else { 50 }, 0);
            }
            "HidD_GetFeature" | "HidD_SetFeature" | "HidD_SetOutputReport" => {
                // The virtual pad advertises a zero FeatureReportByteLength.
                let size = c as u32 as usize;
                if b == 0 || size == 0 {
                    return fail(img, 87, 0);
                }
                let range = if op == "HidD_GetFeature" {
                    img.writable(b, size)
                } else {
                    img.offset(b, size)
                };
                return fail(img, if range.is_err() { 998 } else { 50 }, 0);
            }
            "HidD_GetPreparsedData" => {
                if self.input.hid.descriptors.len() >= LIMIT as usize {
                    return fail(img, 8, 0);
                }
                img.writable(b, 8)?;
                let p = self.alloc(img, 8)?;
                img.put64(p, self.input.slots[index].layout().descriptor())?;
                self.input.hid.descriptors.insert(p);
                img.put64(b, p)?;
            }
            "HidD_GetAttributes" => {
                if get32(img, b)? != 12 {
                    return fail(img, 87, 0);
                }
                let (vid, pid, version) = self.hid_identity(index);
                let mut data = [0; 12];
                data[0] = 12;
                data[4..6].copy_from_slice(&vid.to_le_bytes());
                data[6..8].copy_from_slice(&pid.to_le_bytes());
                data[8..10].copy_from_slice(&version.to_le_bytes());
                put(img, b, &data)?;
            }
            "HidD_GetManufacturerString"
            | "HidD_GetProductString"
            | "HidD_GetSerialNumberString" => {
                let identity = self.pad_identity(index);
                let text = match op {
                    "HidD_GetProductString" => identity.product(),
                    "HidD_GetSerialNumberString" if self.input.slots[index].source.is_some() => {
                        return fail(img, 50, 0);
                    }
                    "HidD_GetSerialNumberString" => ["1", "2", "3", "4"][index],
                    _ => identity.manufacturer(),
                };
                if (c as u32) < (text.len() as u32 + 1) * 2 {
                    return fail(img, 122, 0);
                }
                paths::write(img, b, text, true, text.len())?;
            }
            _ => return Err(format!("unsupported HID operation {op}")),
        }
        Ok(1)
    }
}

fn capabilities(
    img: &mut Image,
    addr: u64,
    len: u64,
    input: bool,
    buttons: bool,
    layout: Layout,
) -> Result<u64> {
    let n = if !input {
        0u16
    } else if buttons {
        1
    } else {
        layout.axes().len() as u16
    };
    let p = img.writable(len, 2)?;
    let cap = u16::from_le_bytes(img.mem[p..p + 2].try_into().unwrap());
    img.mem[p..p + 2].copy_from_slice(&n.to_le_bytes());
    if cap < n {
        return Ok(SHORT_BUFFER);
    }
    if n == 0 {
        return Ok(SUCCESS);
    }
    let p = img.writable(addr, 72 * n as usize)?;
    for (i, entry) in img.mem[p..p + 72 * n as usize]
        .as_chunks_mut::<72>()
        .0
        .iter_mut()
        .enumerate()
    {
        entry.fill(0);
        entry[2] = layout.id();
        entry[4] = 2;
        entry[8] = 5;
        entry[10] = 1;
        entry[15] = 1;
        if buttons {
            entry[0] = 9;
            entry[12] = 1;
            entry[56] = 1;
            entry[58] = layout.buttons() as u8;
            entry[70] = layout.buttons() as u8 - 1;
        } else {
            entry[0] = 1;
            entry[18] = layout.width(i);
            entry[20] = 1;
            entry[56] = layout.axes()[i];
            entry[68] = layout.buttons() as u8 + i as u8;
            let max = if entry[56] == 0x39 {
                entry[16] = 1;
                7
            } else {
                (1u32 << entry[18]) - 1
            };
            entry[44..48].copy_from_slice(&max.to_le_bytes());
            entry[52..56].copy_from_slice(&max.to_le_bytes());
        }
    }
    Ok(SUCCESS)
}

fn get_data(cpu: &Cpu, img: &mut Image, layout: Layout) -> Result<u64> {
    let (ty, out, len, sp) = (cpu.gpr[1] as u32, cpu.gpr[2], cpu.gpr[8], cpu.gpr[4]);
    if ty != 0 || img.read64(sp + 48)? as u32 != layout.len() as u32 {
        return Ok(0xc0110003);
    }
    let p = img.offset(img.read64(sp + 40)?, layout.len())?;
    let mut data = [0; 78];
    data[..layout.len()].copy_from_slice(&img.mem[p..p + layout.len()]);
    if data[0] != layout.id() {
        return Ok(0xc011000a);
    }
    let buttons = layout.bits(&data);
    let n = layout.axes().len() as u32 + buttons.count_ones();
    let cap = get32(img, len)?;
    put32(img, len, n)?;
    if cap < n {
        return Ok(SHORT_BUFFER);
    }
    img.writable(out, n as usize * 8)?;
    let mut p = out;
    for index in 0..layout.count() {
        let value = if index < layout.buttons() {
            if buttons & (1 << index) == 0 {
                continue;
            }
            1
        } else {
            layout.axis(&data, usize::from(index - layout.buttons()))
        };
        img.put64(p, index as u64 | u64::from(value) << 32)?;
        p += 8;
    }
    Ok(SUCCESS)
}

#[cfg(test)]
pub(in crate::win) mod tests {
    use super::*;
    pub(in crate::win) fn call(sys: &mut System, img: &mut Image, name: &str, args: &[u64]) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack;
        for (i, &arg) in args.iter().enumerate() {
            if i < 4 {
                cpu.gpr[[1, 2, 8, 9][i]] = arg;
            } else {
                img.put64(img.stack + (i as u64 + 1) * 8, arg).unwrap();
            }
        }
        let dll = if name.starts_with("GetRaw") {
            "user32"
        } else if name.starts_with("SetupDi") {
            "setupapi"
        } else if name.starts_with("Hid") {
            "hid"
        } else {
            "kernel32"
        };
        sys.call(&format!("{dll}.dll!{name}"), &mut cpu, img, false, &[])
            .unwrap();
        cpu.gpr[0]
    }

    #[test]
    fn raw_controller_list_and_names_use_only_connected_slots() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let size = img.stack - 1024;
        let out = size + 16;
        let list = "GetRawInputDeviceList";
        let info = "GetRawInputDeviceInfoW";
        assert_eq!(call(&mut sys, &mut img, list, &[0, size, 16]), 0);
        assert_eq!(get32(&img, size), Ok(0));
        sys.update_pad(3, Some(BlackPad::default()));
        assert_eq!(call(&mut sys, &mut img, list, &[out, size, 16]), UINT_ERROR);
        assert_eq!(get32(&img, size), Ok(1));
        assert_eq!(call(&mut sys, &mut img, list, &[out, size, 16]), 1);
        let device = img.read64(out).unwrap();
        assert_eq!(get32(&img, out + 8), Ok(2));
        let key = name(3);
        assert_eq!(
            call(&mut sys, &mut img, info, &[device, 0x20000007, 0, size]),
            0
        );
        assert_eq!(get32(&img, size), Ok(key.len() as u32 + 1));
        assert_eq!(
            call(&mut sys, &mut img, info, &[device, 0x20000007, out, size]),
            key.len() as u64 + 1
        );
        assert_eq!(crate::win::string(&img, out, true), Ok(key));
        sys.update_pad(3, None);
        assert_eq!(
            call(&mut sys, &mut img, info, &[device, 0x20000007, 0, size]),
            UINT_ERROR
        );
    }

    #[test]
    fn hid_usages_preserve_axis_widths_and_partial_button_updates() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        sys.update_pad(0, Some(BlackPad::default()));
        let desc = img.stack - 1024;
        let (out, list, n) = (desc + 32, desc + 64, desc + 96);
        put32(&mut img, n, 8).unwrap();
        assert_eq!(
            call(
                &mut sys,
                &mut img,
                "GetRawInputDeviceInfoW",
                &[DEVICE, 0x20000005, desc, n]
            ),
            8
        );
        put(&mut img, out, &[0x7f; REPORT + 1]).unwrap();
        let init = "HidP_InitializeReportForID";
        assert_eq!(
            call(&mut sys, &mut img, init, &[0, 0, desc, out, 13]),
            SUCCESS
        );
        let mut expected = [0u8; REPORT + 1];
        expected[REPORT] = 0x7f;
        for (axis, &usage) in AXES.iter().enumerate() {
            let mut args = [
                0,
                1,
                0,
                usage as u64,
                0xdead1234 + axis as u64,
                desc,
                out,
                13,
            ];
            assert_eq!(
                call(&mut sys, &mut img, "HidP_SetUsageValue", &args),
                SUCCESS
            );
            let value = if axis < 4 {
                expected[3 + axis * 2..5 + axis * 2]
                    .copy_from_slice(&(args[4] as u16).to_le_bytes());
                args[4] as u16 as u32
            } else {
                expected[11 + axis - 4] = args[4] as u8;
                args[4] as u8 as u32
            };
            args[4] = n;
            assert_eq!(
                call(&mut sys, &mut img, "HidP_GetUsageValue", &args),
                SUCCESS
            );
            assert_eq!(get32(&img, n), Ok(value));
        }
        put(&mut img, list, &[1, 0, 14, 0, 14, 0, 15, 0]).unwrap();
        let args = [0, 9, 0, list, n, desc, out, 13];
        put32(&mut img, n, 4).unwrap();
        assert_eq!(
            call(&mut sys, &mut img, "HidP_SetUsages", &args),
            0xc0110004
        );
        expected[1..3].copy_from_slice(&[1, 0x20]);
        let p = img.offset(out, expected.len()).unwrap();
        assert_eq!(&img.mem[p..p + expected.len()], expected.as_slice());
        img.mem[p] = 8;
        assert_eq!(
            call(&mut sys, &mut img, "HidP_UnsetUsages", &args),
            0xc011000a
        );
        assert_eq!(
            call(&mut sys, &mut img, "HidP_GetUsages", &args),
            0xc011000a
        );
        assert_eq!(get32(&img, n), Ok(0));
        assert_eq!(&img.mem[p + 1..p + expected.len()], &expected[1..]);
    }

    #[test]
    fn overlapped_controller_read_round_trips_through_hid_parser() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let n = img.stack - 2048;
        let key = n + 16;
        let out = n + 256;
        let ov = n + 320;
        let entries = n + 512;
        let pad = BlackPad {
            buttons: 0x1000,
            lx: 16384,
            rt: 255,
            ..Default::default()
        };
        sys.update_pad(0, Some(pad));
        paths::write(&mut img, key, &name(0), true, name(0).len()).unwrap();
        let h = call(
            &mut sys,
            &mut img,
            "CreateFileW",
            &[key, 0x80000000, 7, 0, 3, 0x40000000, 0],
        );
        assert!(is_file(h));
        assert_eq!(
            call(&mut sys, &mut img, "HidD_GetPreparsedData", &[h, n]),
            1
        );
        let desc = img.read64(n).unwrap();
        assert_eq!(
            call(&mut sys, &mut img, "HidP_GetCaps", &[desc, out]),
            SUCCESS
        );
        assert_eq!(get32(&img, out), Ok(0x10005));
        put32(&mut img, n, 5).unwrap();
        assert_eq!(
            call(
                &mut sys,
                &mut img,
                "HidP_GetValueCaps",
                &[0, entries, n, desc]
            ),
            SHORT_BUFFER
        );
        assert_eq!(get32(&img, n), Ok(6));
        assert_eq!(
            call(
                &mut sys,
                &mut img,
                "HidP_GetValueCaps",
                &[0, entries, n, desc]
            ),
            SUCCESS
        );
        let event = call(&mut sys, &mut img, "CreateEventW", &[0, 1, 0, 0]);
        img.put64(ov + 24, event).unwrap();
        assert_eq!(
            call(&mut sys, &mut img, "ReadFile", &[h, out, 12, 0, ov]),
            0
        );
        assert_eq!(
            call(&mut sys, &mut img, "ReadFile", &[h, out, 13, 0, ov]),
            1
        );
        assert_eq!(
            call(&mut sys, &mut img, "WaitForSingleObject", &[event, 0]),
            0
        );
        assert_eq!(
            call(&mut sys, &mut img, "GetOverlappedResult", &[h, ov, n, 0]),
            1
        );
        assert_eq!(get32(&img, n), Ok(13));
        crate::wow::narrow(|| {
            img.put32(ov + 16, event as u32).unwrap();
            img.put32(ov + 20, 0xfeedface).unwrap();
            assert_eq!(
                call(&mut sys, &mut img, "ReadFile", &[h, out, 13, 0, ov]),
                1
            );
            for op in ["GetOverlappedResult", "GetOverlappedResultEx"] {
                img.put32(n, 0).unwrap();
                assert_eq!(call(&mut sys, &mut img, op, &[h, ov, n, 0, 0]), 1);
                assert_eq!(get32(&img, n), Ok(13));
            }
            assert_eq!(img.read32(ov + 20), Ok(0xfeedface));
        });
        let args = [0, entries, n, desc, out, 13];
        assert_eq!(call(&mut sys, &mut img, "HidP_GetData", &args), SUCCESS);
        assert_eq!(get32(&img, n), Ok(7));
        assert_eq!(img.read64(entries), Ok(1u64 << 32));
        assert_eq!(img.read64(entries + 8), Ok(14 | (49152u64 << 32)));
        assert_eq!(img.read64(entries + 48), Ok(19 | (255u64 << 32)));
        sys.update_pad(0, None);
        sys.update_pad(0, Some(pad));
        assert_eq!(
            call(&mut sys, &mut img, "ReadFile", &[h, out, 13, 0, ov]),
            0
        );
        assert_eq!(call(&mut sys, &mut img, "CloseHandle", &[h]), 1);
        assert_eq!(
            call(&mut sys, &mut img, "HidD_FreePreparsedData", &[desc]),
            1
        );
        assert_eq!(
            call(&mut sys, &mut img, "HidP_GetCaps", &[desc, out]),
            BAD_DESCRIPTOR
        );
    }
    #[test]
    fn setup_paths_open_only_live_hid_collections_without_feature_reports() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let guid = img.stack - 2048;
        let entry = guid + 32;
        let dev = guid + 64;
        let required = guid + 96;
        let out = guid + 112;
        let report = guid + 600;
        let instance = guid + 640;
        macro_rules! invoke {
            ($name:expr,$($v:expr),*)=>{call(&mut sys,&mut img,$name,&[$($v),*])};
        }
        put(&mut img, guid, &GUID).unwrap();
        let empty = invoke!("SetupDiGetClassDevsA", guid, 0, 0, 18);
        sys.update_pad(2, Some(BlackPad::default()));
        let set = invoke!("SetupDiGetClassDevsW", guid, 0, 0, 18);
        let other = invoke!("SetupDiGetClassDevsW", guid, 0, 0, 18);
        let enumerate = "SetupDiEnumDeviceInterfaces";
        let detail = "SetupDiGetDeviceInterfaceDetailW";
        put32(&mut img, entry, 32).unwrap();
        assert_eq!(invoke!(enumerate, empty, 0, guid, 0, entry), 0);
        assert_eq!(invoke!("GetLastError",), 259);
        assert_eq!(invoke!(enumerate, set, 0, guid, 1, entry), 0);
        assert_eq!(invoke!(enumerate, set, 0, guid, 0, entry), 1);
        assert_eq!(invoke!(detail, other, entry, 0, 0, required, 0), 0);
        assert_eq!(invoke!("GetLastError",), 87);
        put32(&mut img, dev, 32).unwrap();
        assert_eq!(invoke!(detail, set, entry, 0, 0, required, dev), 0);
        assert_eq!(invoke!("GetLastError",), 122);
        let need = get32(&img, required).unwrap() as u64;
        assert_eq!(need, 4 + 2 * (name(2).len() + 1) as u64);
        assert_eq!(invoke!(enumerate, set, dev, guid, 0, entry), 1);
        assert_eq!(
            invoke!(
                "SetupDiGetDeviceInstanceIdA",
                set,
                dev,
                instance,
                128,
                required
            ),
            1
        );
        assert!(
            crate::win::string(&img, instance, false)
                .unwrap()
                .ends_with("Black2")
        );
        put32(&mut img, out, 3).unwrap();
        assert_eq!(invoke!(detail, set, entry, out, need, required, 0), 0);
        assert_eq!(invoke!("GetLastError",), 1784);
        img.put64(out, 0x1234567800000008).unwrap();
        assert_eq!(invoke!(detail, set, entry, out, need - 1, required, 0), 0);
        assert_eq!(invoke!("GetLastError",), 122);
        assert_eq!(get32(&img, out + 4), Ok(0x12345678));
        assert_eq!(invoke!(detail, set, entry, out, need, required, dev), 1);
        assert_eq!(
            crate::win::string(&img, out + 4, true),
            Ok(name(2).to_ascii_lowercase())
        );
        let h = invoke!("CreateFileW", out + 4, 0x80000000, 7, 0, 3, 0, 0);
        assert!(is_file(h));
        let ansi = "SetupDiGetDeviceInterfaceDetailA";
        assert_eq!(invoke!(ansi, set, entry, out, need, required, 0), 1);
        assert_eq!(get32(&img, required), Ok(5 + name(2).len() as u32));
        assert_eq!(
            crate::win::string(&img, out + 4, false),
            Ok(name(2).to_ascii_lowercase())
        );
        img.put64(report, u64::MAX).unwrap();
        for op in ["HidD_GetFeature", "HidD_SetFeature"] {
            assert_eq!(invoke!(op, h, report, 8), 0);
            assert_eq!(invoke!("GetLastError",), 50);
            assert_eq!(invoke!(op, h, report, 0), 0);
            assert_eq!(invoke!("GetLastError",), 87);
            assert_eq!(invoke!(op, h, u64::MAX, 8), 0);
            assert_eq!(invoke!("GetLastError",), 998);
            assert_eq!(img.read64(report), Ok(u64::MAX));
        }
        sys.update_pad(2, None);
        assert_eq!(invoke!("HidD_GetFeature", h, report, 8), 0);
        assert_eq!(invoke!("GetLastError",), 1167);
        assert_eq!(invoke!("CloseHandle", h), 1);
        assert_eq!(invoke!("SetupDiDestroyDeviceInfoList", set), 1);
        assert_eq!(invoke!(detail, set, entry, out, need, required, dev), 0);
        assert_eq!(invoke!("GetLastError",), 6);
    }

    #[test]
    fn a_32_bit_program_gets_paths_in_a_packed_structure() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let [guid, entry, required, out] = [2048, 2016, 1952, 1936].map(|n| img.stack - n);
        macro_rules! invoke {
            ($name:expr,$($v:expr),*)=>{call(&mut sys,&mut img,$name,&[$($v),*])};
        }
        put(&mut img, guid, &GUID).unwrap();
        sys.update_pad(2, Some(BlackPad::default()));
        let set = invoke!("SetupDiGetClassDevsW", guid, 0, 0, 18);
        put32(&mut img, entry, 32).unwrap();
        assert_eq!(
            invoke!("SetupDiEnumDeviceInterfaces", set, 0, guid, 0, entry),
            1
        );
        let path = name(2).to_ascii_lowercase();
        for (detail, wide, cb) in [
            ("SetupDiGetDeviceInterfaceDetailA", false, 5),
            ("SetupDiGetDeviceInterfaceDetailW", true, 6),
        ] {
            assert_eq!(invoke!(detail, set, entry, 0, 0, required, 0), 0);
            let need = get32(&img, required).unwrap();
            assert_eq!(
                need as usize,
                4 + (path.len() + 1) * (1 + usize::from(wide))
            );
            put(&mut img, out, &[0xa5; 512]).unwrap();
            for size in [3, 5, 6, 7, 8] {
                put32(&mut img, out, size).unwrap();
                let known = crate::wow::narrow(|| {
                    invoke!(detail, set, entry, out, u64::from(need), required, 0)
                });
                assert_eq!(known, u64::from(size == cb), "{detail} {size}");
            }
            assert_eq!(crate::win::string(&img, out + 4, wide).unwrap(), path);
            let end = img.offset(out + u64::from(need), 8).unwrap();
            assert_eq!(img.mem[end..end + 8], [0xa5; 8]);
        }
    }
}
