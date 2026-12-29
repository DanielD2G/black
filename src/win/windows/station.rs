use super::*;

// The guest's single interactive station and input desktop outlive all its HWNDs.
pub(super) const INTERACTIVE: u64 = DESKTOP_HWND + 2;
pub(super) const DEFAULT_DESKTOP: u64 = DESKTOP_HWND + 3;

pub(super) fn information(img: &mut Image, cpu: &Cpu, wide: bool) -> Result<u64> {
    let station = match cpu.gpr[1] {
        INTERACTIVE => true,
        DEFAULT_DESKTOP => false,
        _ => return bad(img, 6),
    };
    let mut bytes = [0u8; 28];
    let len = match cpu.gpr[2] as u32 {
        1 => {
            // USEROBJECTFLAGS = fInherit, fReserved, dwFlags (WSF_VISIBLE).
            bytes[8] = u8::from(station);
            12
        }
        index @ (2 | 3) => {
            let text = match (index, station) {
                (2, true) => "WinSta0",
                (2, false) => "Default",
                (_, true) => "WindowStation",
                (_, false) => "Desktop",
            };
            let stride = 1 + usize::from(wide);
            for (dst, ch) in bytes.iter_mut().step_by(stride).zip(text.bytes()) {
                *dst = ch;
            }
            (text.len() + 1) * stride
        }
        4 | 5 => return bad(img, 50), // No logon SID or Windows desktop heap.
        6 => {
            bytes[0] = u8::from(!station);
            4
        }
        _ => return bad(img, 87),
    };
    let Ok(needed) = stack(img, cpu, 5) else {
        return bad(img, 998);
    };
    if needed != 0 && write32(img, needed, len as u32).is_err() {
        return bad(img, 998);
    }
    if (cpu.gpr[9] as u32) < len as u32 {
        return bad(img, 122);
    }
    let Ok(start) = img.writable(cpu.gpr[8], len) else {
        return bad(img, 998);
    };
    img.mem[start..start + len].copy_from_slice(&bytes[..len]);
    Ok(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_station_and_desktop_follow_live_threads() {
        let mut v = crate::tests::vm(&[0xc3]);
        let mut sys = System::new(&v.image);
        let tid = v.image.tid as u64;
        let mut call = |sys: &mut System, name, arg| {
            v.cpu.gpr[4] = v.image.stack;
            v.cpu.gpr[1] = arg;
            sys.call(name, &mut v.cpu, &mut v.image, false, &[])
                .unwrap();
            v.cpu.gpr[0]
        };
        let station = call(&mut sys, "user32.dll!GetProcessWindowStation", 0);
        assert_eq!(station, INTERACTIVE);
        assert!(!sys.windows.is_window(station));
        let thread = "user32.dll!GetThreadDesktop";
        let desktop = call(&mut sys, thread, tid);
        assert_eq!(desktop, DEFAULT_DESKTOP);
        assert_ne!(station, desktop);
        assert!(!sys.windows.is_window(desktop));
        let worker = 513;
        assert_eq!(call(&mut sys, thread, worker), 0);
        sys.sync.thread(0x3000 + worker);
        assert_eq!(call(&mut sys, thread, worker), desktop);
        sys.sync.exit_thread(worker as u32, 0);
        assert_eq!(call(&mut sys, thread, worker), 0);
        assert_eq!(read32(&v.image, v.image.teb + 0x68).unwrap(), 1444);
    }

    #[test]
    fn guest_user_objects_report_counted_names_and_flags() {
        let mut v = crate::tests::vm(&[0xc3]);
        let mut sys = System::new(&v.image);
        let img = &mut v.image;
        let needed = img.stack - 128;
        let out = img.stack - 64;
        let cpu = &mut v.cpu;
        cpu.gpr[4] = img.stack;
        img.put64(img.stack + 40, needed).unwrap();
        let start = img.writable(out, 32).unwrap();
        for (object, name, kind, visible) in [
            (INTERACTIVE, "WinSta0", "WindowStation", 1),
            (DEFAULT_DESKTOP, "Default", "Desktop", 0),
        ] {
            cpu.gpr[1] = object;
            cpu.gpr[8] = out;
            cpu.gpr[2] = 1;
            cpu.gpr[9] = 12;
            img.mem[start..start + 16].fill(0xaa);
            assert_eq!(sys.window("GetUserObjectInformationW", cpu, img), Ok(1));
            assert_eq!(img.read64(out).unwrap(), 0);
            assert_eq!(read32(img, out + 8).unwrap(), visible);
            assert_eq!(read32(img, out + 12).unwrap(), 0xaaaa_aaaa);
            assert_eq!(read32(img, needed).unwrap(), 12);
            cpu.gpr[2] = 6;
            cpu.gpr[9] = 4;
            assert_eq!(sys.window("GetUserObjectInformationA", cpu, img), Ok(1));
            assert_eq!(read32(img, out).unwrap(), 1 - visible);
            for (index, text) in [(2, name), (3, kind)] {
                cpu.gpr[2] = index;
                for (op, wide) in [
                    ("GetUserObjectInformationA", false),
                    ("GetUserObjectInformationW", true),
                ] {
                    let len = (text.len() + 1) * (1 + usize::from(wide));
                    img.mem[start..start + 32].fill(0xaa);
                    cpu.gpr[9] = len as u64 - 1;
                    assert_eq!(sys.window(op, cpu, img), Ok(0));
                    assert_eq!(read32(img, img.teb + 0x68).unwrap(), 122);
                    assert_eq!(read32(img, needed).unwrap(), len as u32);
                    assert_eq!(&img.mem[start..start + 32], &[0xaa; 32]);
                    cpu.gpr[9] += 1;
                    assert_eq!(sys.window(op, cpu, img), Ok(1));
                    assert_eq!(string(img, out, wide).unwrap(), text);
                    assert_eq!(img.mem[start + len], 0xaa);
                }
            }
        }
    }

    #[test]
    fn user_object_information_rejects_invalid_handles_indices_and_buffers() {
        let mut v = crate::tests::vm(&[0xc3]);
        let img = &mut v.image;
        let cpu = &mut v.cpu;
        cpu.gpr[4] = img.stack;
        let out = img.stack - 32;
        img.put64(out, u64::MAX).unwrap();
        for (object, index, ptr, capacity, needed, error) in [
            (DESKTOP_HWND, 1, out, 12, 0, 6),
            (DISPLAY_MONITOR, 1, out, 12, 0, 6),
            (INTERACTIVE, 7, out, 12, 0, 87),
            (INTERACTIVE, 1, 0, 0, out - 8, 122),
            (INTERACTIVE, 1, 0, 12, 0, 998),
            (INTERACTIVE, 1, out, 12, u64::MAX, 998),
        ] {
            cpu.gpr[1] = object;
            cpu.gpr[2] = index;
            cpu.gpr[8] = ptr;
            cpu.gpr[9] = capacity;
            img.put64(img.stack + 40, needed).unwrap();
            assert_eq!(information(img, cpu, true), Ok(0));
            assert_eq!(read32(img, img.teb + 0x68).unwrap(), error);
            assert_eq!(img.read64(out).unwrap(), u64::MAX);
        }
        assert_eq!(read32(img, out - 8).unwrap(), 12);
    }
}
