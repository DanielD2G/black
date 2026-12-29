use super::*;

#[cfg(target_os = "macos")]
fn installed_bytes() -> Option<u64> {
    let mut bytes = 0u64;
    let mut len = size_of::<u64>();
    let result = unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&mut bytes as *mut u64).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    (result == 0 && len == size_of::<u64>()).then_some(bytes)
}

#[cfg(any(target_os = "android", test))]
fn ddr_bytes(value: &str) -> Option<u64> {
    let value = value.trim().trim_start_matches('+');
    let (number, unit) = value.split_at(value.find(|c: char| !c.is_ascii_digit())?);
    let multiplier = match unit.trim().to_ascii_uppercase().as_str() {
        "B" => 1,
        "K" | "KB" => 1_000,
        "M" | "MB" => 1_000_000,
        "G" | "GB" => 1_000_000_000,
        "KI" | "KIB" => 1 << 10,
        "MI" | "MIB" => 1 << 20,
        "GI" | "GIB" => 1 << 30,
        _ => return None,
    };
    number.parse::<u64>().ok()?.checked_mul(multiplier)
}

#[cfg(target_os = "android")]
fn installed_bytes() -> Option<u64> {
    // Android's advertisedMem falls back to rounding usable RAM when this property is absent.
    let mut buf = [0u8; libc::PROP_VALUE_MAX as usize];
    let n = unsafe {
        libc::__system_property_get(c"ro.boot.ddr_size".as_ptr(), buf.as_mut_ptr().cast())
    };
    ddr_bytes(std::str::from_utf8(buf.get(..n as usize)?).ok()?)
}

#[cfg(not(any(target_os = "macos", target_os = "android")))]
fn installed_bytes() -> Option<u64> {
    None
}

pub(in crate::win) fn installed(img: &mut Image, ptr: u64) -> Result<u64> {
    if ptr == 0 {
        return invalid(img, 87);
    }
    let Ok(out) = img.writable(ptr, 8) else {
        return invalid(img, 998);
    };
    static BYTES: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    let Some(bytes) = *BYTES.get_or_init(installed_bytes) else {
        return invalid(img, 50);
    };
    let kib = bytes / 1024;
    if kib == 0 || kib * 1024 < physical_limit() {
        return invalid(img, 13);
    }
    img.mem[out..out + 8].copy_from_slice(&kib.to_le_bytes());
    Ok(1)
}

#[cfg(target_os = "macos")]
pub(super) fn resident_bytes() -> Option<u64> {
    let mut task = std::mem::MaybeUninit::<libc::proc_taskinfo>::uninit();
    let len = size_of::<libc::proc_taskinfo>() as i32;
    let n = unsafe {
        libc::proc_pidinfo(
            libc::getpid(),
            libc::PROC_PIDTASKINFO,
            0,
            task.as_mut_ptr().cast(),
            len,
        )
    };
    (n == len).then(|| unsafe { task.assume_init() }.pti_resident_size)
}

#[cfg(not(target_os = "macos"))]
pub(super) fn resident_bytes() -> Option<u64> {
    use std::io::Read;
    let mut buf = [0u8; 128];
    let n = std::fs::File::open("/proc/self/statm")
        .ok()?
        .read(&mut buf)
        .ok()?;
    let pages = std::str::from_utf8(&buf[..n])
        .ok()?
        .split_ascii_whitespace()
        .nth(1)?;
    pages
        .parse::<u64>()
        .ok()?
        .checked_mul(crate::pe::arena::page_size() as u64)
}

impl System {
    pub(in crate::win) fn process_memory_info(
        &self,
        img: &mut Image,
        handle: u64,
        ptr: u64,
        cap: u32,
    ) -> Result<u64> {
        if handle != u64::MAX {
            return invalid(img, 6);
        }
        // Two numbers and eight sizes. The extended form has one more.
        let word = crate::wow::word() as usize;
        let basic = 8 + 8 * word;
        let len = match cap as usize {
            cap if cap < basic => return invalid(img, 122),
            cap if cap < basic + word => basic,
            _ => basic + word,
        };
        let Ok(out) = img.writable(ptr, len) else {
            return invalid(img, 998);
        };
        let Some(rss) = resident_bytes() else {
            return invalid(img, 50);
        };
        let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
        if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
            return invalid(img, 50);
        }
        let usage = unsafe { usage.assume_init() };
        let faults = (usage.ru_minflt as u32).wrapping_add(usage.ru_majflt as u32);
        let peak = usage.ru_maxrss as u64 * if cfg!(target_os = "macos") { 1 } else { 1024 };

        // VirtualQuery classifies the main arena after the PE as committed MEM_PRIVATE.
        let main = img.main_len as u64 - (img.gs - img.base);
        let private = main + self.private.committed;
        let peak_private = main + self.private.peak_committed;
        let fields = [
            peak.max(rss),
            rss,
            // Black has no NT paged or nonpaged kernel pools.
            0,
            0,
            0,
            0,
            private,
            peak_private,
            private,
        ];
        let (head, sizes) = img.mem[out..out + len].split_at_mut(8);
        head[..4].copy_from_slice(&(len as u32).to_le_bytes());
        head[4..].copy_from_slice(&faults.to_le_bytes());
        let most = u64::MAX >> (64 - 8 * word);
        for (dst, field) in sizes.chunks_exact_mut(word).zip(fields) {
            dst.copy_from_slice(&field.min(most).to_le_bytes()[..word]);
        }
        Ok(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_ddr_units_require_an_explicit_capacity() {
        assert_eq!(ddr_bytes("12 GiB"), Some(12 << 30));
        assert_eq!(ddr_bytes("12288Mi"), Some(12 << 30));
        assert_eq!(ddr_bytes("16gb"), Some(16_000_000_000));
        for text in ["", "1234", "-2GB", "12 GiB junk", "18446744073709551615KiB"] {
            assert_eq!(ddr_bytes(text), None);
        }
    }

    #[test]
    fn installed_memory_preserves_bad_output_and_reports_kib() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let ptr = img.stack - 32;
        img.put64(ptr, u64::MAX).unwrap();
        assert_eq!(installed(&mut img, 0), Ok(0));
        assert_eq!(img.read64(img.teb + 0x68).unwrap() as u32, 87);
        assert_eq!(installed(&mut img, u64::MAX), Ok(0));
        assert_eq!(img.read64(img.teb + 0x68).unwrap() as u32, 998);
        let ok = installed(&mut img, ptr).unwrap();
        #[cfg(target_os = "macos")]
        assert_eq!(ok, 1);
        if ok == 1 {
            let kib = img.read64(ptr).unwrap();
            assert!(kib * 1024 >= physical_limit());
            assert_eq!(kib, installed_bytes().unwrap() / 1024);
        } else {
            assert_eq!(img.read64(ptr).unwrap(), u64::MAX);
        }
    }

    #[test]
    fn memory_queries_accept_only_the_guest_process() {
        let mut v = crate::tests::vm(&[0xc3]);
        let mut sys = System::new(&v.image);
        let img = &mut v.image;
        let ptr = img.stack - 128;
        let cpu = &mut v.cpu;
        let mut call = |name, handle, ptr, len| {
            cpu.gpr[4] = img.stack;
            cpu.gpr[1] = handle;
            cpu.gpr[2] = ptr;
            cpu.gpr[8] = len;
            sys.call(name, cpu, img, false, &[]).unwrap();
            (cpu.gpr[0], img.read64(img.teb + 0x68).unwrap() as u32)
        };
        let current = call("kernel32.dll!GetCurrentProcess", 0, 0, 0).0;
        let pid = call("kernel32.dll!GetCurrentProcessId", 0, 0, 0).0;
        let get_pid = "kernel32.dll!GetProcessId";
        let query = "kernel32.dll!K32GetProcessMemoryInfo";
        assert_eq!(call(get_pid, current, 0, 0).0, pid);
        for handle in [0, pid, u64::MAX - 1] {
            assert_eq!(call(get_pid, handle, 0, 0), (0, 6));
            assert_eq!(call(query, handle, ptr, 72), (0, 6));
        }
        assert_eq!(call(query, current, ptr, 71), (0, 122));
        assert_eq!(call(query, current, u64::MAX, 72), (0, 998));
        assert_eq!(call(query, current, ptr, 72).0, 1);
        assert_eq!(img.read64(ptr).unwrap() as u32, 72);
        assert_eq!(img.read64(ptr + 72).unwrap(), 0);
        assert!(img.read64(ptr + 8).unwrap() >= img.read64(ptr + 16).unwrap());
        assert!(img.read64(ptr + 16).unwrap() > 0);
    }

    #[test]
    fn private_charge_tracks_commits_and_peaks_without_sampling_allocations() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let ptr = img.stack - 128;
        let main = img.main_len as u64 - (img.gs - img.base);
        let base = sys
            .virtual_alloc(&mut img, 0, 8 * PAGE, RESERVE, 4)
            .unwrap();
        assert_ne!(base, 0);
        let check = |sys: &System, img: &mut Image, live, peak| {
            assert_eq!(sys.process_memory_info(img, u64::MAX, ptr, 80), Ok(1));
            assert_eq!(img.read64(ptr).unwrap() as u32, 80);
            assert_eq!(img.read64(ptr + 56).unwrap(), main + live);
            assert_eq!(img.read64(ptr + 64).unwrap(), main + peak);
            assert_eq!(img.read64(ptr + 72).unwrap(), main + live);
        };
        check(&sys, &mut img, 0, 0);
        assert_eq!(
            sys.virtual_alloc(&mut img, base, 2 * PAGE, COMMIT, 4),
            Ok(base)
        );
        assert_eq!(
            sys.virtual_alloc(&mut img, base, 4 * PAGE, COMMIT, 4),
            Ok(base)
        );
        assert_eq!(sys.virtual_free(&mut img, base, PAGE, 0x4000), Ok(1));
        check(&sys, &mut img, 3 * PAGE, 4 * PAGE);
        assert_eq!(sys.virtual_free(&mut img, base, 0, 0x8000), Ok(1));
        check(&sys, &mut img, 0, 4 * PAGE);
    }
}
