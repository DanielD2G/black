use super::*;
use crate::win::mf::{Guid, guid};

const INTERFACE: Guid = guid(0x026e516e_b814_414b_83cd_856d6fef4822);
const DEVICE: Guid = guid(0xa45c254e_df1c_4efd_8020_67d146a850e0);
const INSTANCE: Guid = guid(0x78c34fc8_104a_4aca_9ea4_524d52996e57);
const RELATIONS: Guid = guid(0x4340a6c5_93fa_4706_972c_7b648008a5a7);

pub(super) enum Device<'a> {
    Pad(xinput::Identity),
    Display(&'a Adapter),
}

pub(super) fn query(img: &mut Image, cpu: &Cpu, device: Device, interface: bool) -> Result<u64> {
    let [key, ty, sp] = [cpu.gpr[8], cpu.gpr[9], cpu.gpr[4]];
    let buf = img.read64(sp + 40)?;
    let cap = img.read64(sp + 48)? as u32;
    let required = img.read64(sp + 56)?;
    if !interface && key == 0 {
        return error(img, 13);
    }
    if img.writable(ty, 4).is_err() || (buf == 0 && cap != 0) {
        return error(img, 1784);
    }
    let Ok(at) = img.offset(key, 20) else {
        return error(img, 13);
    };
    if img.read64(sp + 64)? as u32 != 0 {
        return error(img, 1004);
    }
    let fmt: Guid = img.mem[at..at + 16].try_into().unwrap();
    let pid = u32::from_le_bytes(img.mem[at + 16..at + 20].try_into().unwrap());
    let (kind, bytes) = match (fmt, pid, interface) {
        (INTERFACE, 3, true) => (17, vec![0xff]),
        (INTERFACE, 4, true) => (13, xinput::hid::GUID.to_vec()),
        (DEVICE, 10, false) => (
            13,
            match device {
                Device::Pad(_) => HID_CLASS,
                Device::Display(_) => DISPLAY,
            }
            .to_vec(),
        ),
        _ => {
            let text = match (fmt, pid, interface, device) {
                (INSTANCE, 256, _, Device::Pad(id)) => pad_id(id),
                (INSTANCE, 256, false, Device::Display(dev)) => dev.instance.clone(),
                (RELATIONS, 8, false, _) => ROOT_ID.into(),
                (INTERFACE, 2, true, Device::Pad(id))
                | (DEVICE, 2 | 14, false, Device::Pad(id)) => id.product().into(),
                (DEVICE, 2 | 14, false, Device::Display(dev)) => dev.name.clone(),
                (DEVICE, 3, false, Device::Pad(id)) => format!("HID\\{}\0", id.hardware()),
                (DEVICE, 3, false, Device::Display(dev)) => format!("{}\0", dev.hardware),
                (DEVICE, 9, false, Device::Pad(_)) => "HIDClass".into(),
                (DEVICE, 9, false, Device::Display(_)) => "Display".into(),
                (DEVICE, 11, false, Device::Display(dev)) => dev.driver.clone(),
                (DEVICE, 13, false, Device::Pad(id)) => id.manufacturer().into(),
                (DEVICE, 24, false, Device::Pad(_)) => "HID".into(),
                (DEVICE, 24, false, Device::Display(_)) => "PCI".into(),
                _ => {
                    put(img, ty, 0)?;
                    if put(img, required, 0).is_err() {
                        return error(img, 998);
                    }
                    return error(img, 1168);
                }
            };
            let kind = if text.ends_with('\0') { 0x2012 } else { 18 };
            (
                kind,
                text.encode_utf16()
                    .chain([0])
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            )
        }
    };
    put(img, ty, kind)?;
    if put(img, required, bytes.len() as u32).is_err() {
        return error(img, 998);
    }
    if (cap as usize) < bytes.len() {
        return error(img, 122);
    }
    let Ok(at) = img.writable(buf, bytes.len()) else {
        return error(img, 1784);
    };
    img.mem[at..at + bytes.len()].copy_from_slice(&bytes);
    set_error(img, 0)?;
    Ok(1)
}
