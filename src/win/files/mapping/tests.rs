use super::*;
use std::fs;

const A: &str = "psapi.dll!GetMappedFileNameA";
const W: &str = "psapi.dll!GetMappedFileNameW";
const K32_A: &str = "kernel32.dll!K32GetMappedFileNameA";
const K32_W: &str = "kernel32.dll!K32GetMappedFileNameW";
const SELF: u64 = u64::MAX;

struct Guest {
    sys: System,
    img: Image,
}

impl Guest {
    fn new() -> Self {
        let img = crate::tests::vm(&[0xc3]).image;
        Self {
            sys: System::new(&img),
            img,
        }
    }

    fn call(&mut self, op: &str, args: &[u64]) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = self.img.stack;
        for (i, &arg) in args.iter().enumerate() {
            if i < 4 {
                cpu.gpr[[1, 2, 8, 9][i]] = arg;
            } else {
                self.img
                    .put64(self.img.stack + (i as u64 + 1) * 8, arg)
                    .unwrap();
            }
        }
        self.sys
            .call(op, &mut cpu, &mut self.img, false, b"MZ")
            .unwrap();
        cpu.gpr[0]
    }

    fn error(&self) -> u32 {
        get32(&self.img, self.img.teb + 0x68).unwrap()
    }
}

#[test]
fn mapped_file_names_stop_at_the_image_boundary_and_skip_private_memory() {
    let mut g = Guest::new();
    let out = g.img.stack - 512;
    let path = r"\Device\HarddiskVolume1\game.exe";
    for op in [
        A,
        W,
        K32_A,
        K32_W,
        "kernelbase.dll!GetMappedFileNameA",
        "kernelbase.dll!GetMappedFileNameW",
        "kernelbase.dll!K32GetMappedFileNameA",
        "kernelbase.dll!K32GetMappedFileNameW",
    ] {
        for addr in [g.img.base, g.img.entry, g.img.gs - 1] {
            set_error(&mut g.img, 42).unwrap();
            assert_eq!(g.call(op, &[SELF, addr, out, 128]), path.len() as u64);
            assert_eq!(string(&g.img, out, op.ends_with('W')).unwrap(), path);
            assert_eq!(g.error(), 42);
        }
    }
    let private = g.sys.virtual_alloc(&mut g.img, 0, 4096, 0x3000, 4).unwrap();
    assert_ne!(private, 0);
    for addr in [
        0,
        g.img.base - 1,
        g.img.gs,
        g.img.stack,
        private + 7,
        u64::MAX,
    ] {
        g.img.put64(out, 42).unwrap();
        assert_eq!(g.call(W, &[SELF, addr, out, 128]), 0);
        assert_eq!(g.error(), 59);
        assert_eq!(g.img.read64(out), Ok(42));
    }
}

#[test]
fn mapped_file_name_checks_output_ranges_and_truncates_in_guest_units() {
    let mut g = Guest::new();
    let addr = g.img.entry;
    let out = g.img.stack - 512;
    let len = r"\Device\HarddiskVolume1\game.exe".len() as u64;
    for op in [A, W] {
        g.img.put64(out, u64::MAX).unwrap();
        for (args, error) in [
            ([0, addr, out, 128], 6),
            ([SELF, addr, 0, 128], 87),
            ([SELF, addr, out, 1 << 32], 122),
            ([SELF, addr, u64::MAX, 128], 998),
            ([SELF, addr, g.img.base, 128], 998),
        ] {
            assert_eq!(g.call(op, &args), 0);
            assert_eq!(g.error(), error);
            assert_eq!(g.img.read64(out), Ok(u64::MAX));
        }
    }
    assert_eq!(g.call(A, &[SELF, addr, out, 1]), 1);
    assert_eq!(g.img.read64(out), Ok(u64::MAX - 255));
    assert_eq!(g.call(K32_A, &[SELF, addr, out, 4]), 4);
    assert_eq!(
        g.img.read64(out),
        Ok(u64::from_le_bytes(*b"\\De\0\xff\xff\xff\xff"))
    );
    g.img.put64(out, u64::MAX).unwrap();
    assert_eq!(g.call(K32_W, &[SELF, addr, out, (1 << 32) | 3]), len);
    assert_eq!(g.error(), 122);
    assert_eq!(
        g.img.read64(out),
        Ok(u64::from_le_bytes(*b"\\\0D\0\0\0\xff\xff"))
    );
}

struct Fixture(std::path::PathBuf);

impl Fixture {
    fn new(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!("black-map-{tag}-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let dir = Self(root);
        fs::write(dir.0.join("Probe.EXE"), b"MZ").unwrap();
        dir
    }

    fn guest(&self) -> Guest {
        let mut g = Guest::new();
        g.sys.files.mount = Some(Mount::new(&self.0, "Probe.EXE").unwrap());
        g
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn partial_views_keep_the_guest_file_after_close_and_forget_it_on_unmap() {
    let dir = Fixture::new("views");
    fs::write(dir.0.join("€x.bin"), vec![7; 0x12000]).unwrap();
    let mut g = dir.guest();
    let out = g.img.stack - 512;
    let name = g.img.stack - 1024;
    paths::write(&mut g.img, name, "€X.BIN", true, 6).unwrap();
    let file = g.call(
        "kernel32.dll!CreateFileW",
        &[name, 0x80000000, 1, 0, 3, 0, 0],
    );
    assert_ne!(file, u64::MAX);
    paths::write(&mut g.img, name, "alias", false, 5).unwrap();
    let section = g.call("kernel32.dll!CreateFileMappingA", &[file, 0, 2, 0, 0, name]);
    assert_ne!(section, 0);
    assert_eq!(g.call("kernel32.dll!CloseHandle", &[file]), 1);
    let alias = g.call("kernel32.dll!OpenFileMappingA", &[4, 0, name]);
    assert_ne!(alias, 0);
    assert_eq!(g.call("kernel32.dll!CloseHandle", &[section]), 1);
    let base = g.call(
        "kernel32.dll!MapViewOfFileEx",
        &[alias, 4, 0, 65536, 4097, 0],
    );
    assert_ne!(base, 0);
    assert_eq!(g.call("kernel32.dll!CloseHandle", &[alias]), 1);
    let expected = r"\Device\HarddiskVolume1\€x.bin";
    let len = expected.encode_utf16().count() as u64;
    for addr in [base, base + 4096, base + 8191] {
        assert_eq!(g.call(W, &[SELF, addr, out, len + 1]), len);
        assert_eq!(string(&g.img, out, true).unwrap(), expected);
    }
    assert_eq!(g.call(A, &[SELF, base + 8192, out, 128]), 0);
    assert_eq!(g.error(), 59);
    assert_eq!(g.img.read64(base + 4096), Ok(7));
    assert_eq!(g.call(A, &[SELF, base, out, len + 1]), len);
    assert_eq!(
        byte_string(&g.img, out, 128, None).unwrap(),
        b"\\Device\\HarddiskVolume1\\\x80x.bin"
    );
    assert_eq!(g.call("kernel32.dll!UnmapViewOfFile", &[base]), 1);
    assert_eq!(g.call(K32_W, &[SELF, base, out, 128]), 0);
    assert_eq!(g.error(), 59);

    let exe = g
        .sys
        .open_file(&mut g.img, r"c:\game.exe".into(), 0x80000000, 1, 3, 0)
        .unwrap();
    assert_ne!(exe, u64::MAX);
    let section = g.call("kernel32.dll!CreateFileMappingW", &[exe, 0, 2, 0, 0, 0]);
    assert_ne!(section, 0);
    assert_eq!(
        g.call("kernel32.dll!MapViewOfFileEx", &[section, 4, 0, 0, 0, base]),
        base
    );
    let path = r"\Device\HarddiskVolume1\Probe.EXE";
    assert_eq!(g.call(W, &[SELF, base, out, 128]), path.len() as u64);
    assert_eq!(string(&g.img, out, true).unwrap(), path);
}

#[test]
fn mapped_names_follow_guest_dll_lifetime() {
    let dir = Fixture::new("dll");
    let mut dll = crate::tests::pe(&[0xc3]);
    dll[0x97] |= 0x20;
    dll[0xb0..0xb8].copy_from_slice(&0x180000000u64.to_le_bytes());
    fs::write(dir.0.join("Test.dll"), dll).unwrap();
    let mut g = dir.guest();
    let out = g.img.stack - 512;
    let module = g
        .sys
        .load_library(&mut g.img, "Test.dll", 0, false)
        .unwrap();
    assert_ne!(module, 0);
    let path = r"\Device\HarddiskVolume1\Test.dll";
    assert_eq!(
        g.call(K32_A, &[SELF, module + 4096, out, 128]),
        path.len() as u64
    );
    assert_eq!(string(&g.img, out, false).unwrap(), path);
    g.sys.retire_library(&mut g.img, 0, false).unwrap();
    assert_eq!(g.call(W, &[SELF, module + 4096, out, 128]), 0);
    assert_eq!(g.error(), 59);
}

const CREATE: &str = "kernel32.dll!CreateFileMappingW";
const OPEN: &str = "kernel32.dll!OpenFileMappingW";
const MAP: &str = "kernel32.dll!MapViewOfFile";
const UNMAP: &str = "kernel32.dll!UnmapViewOfFile";
const CLOSE: &str = "kernel32.dll!CloseHandle";

#[test]
fn mapped_pe_bytes_do_not_register_a_second_image() {
    let mut g = Guest::new();
    let (base, entry, out) = (g.img.base, g.img.entry, g.img.stack - 512);
    let size = get32(&g.img, base + 0x98 + 56).unwrap() as usize;
    let src = g.img.offset(base, size).unwrap();
    let before: Vec<_> = g.sys.libraries.mapped_bases().collect();
    let h = g.call(CREATE, &[SELF, 0, 4, 0, size as u64, 0]);
    assert_ne!(h, 0);
    let rw = g.call(MAP, &[h, 2, 0, 0, 0]);
    let dst = g.img.writable(rw, size).unwrap();
    g.img.mem.copy_within(src..src + size, dst);
    assert_eq!(g.call(UNMAP, &[rw]), 1);
    let ro = g.call(MAP, &[h, 4, 0, 0, 0]);
    assert_eq!(g.call(CLOSE, &[h]), 1);
    let copy = g.img.offset(ro, size).unwrap();
    assert_eq!(g.img.mem[src..src + size], g.img.mem[copy..copy + size]);
    assert!(g.img.writable(ro, 1).is_err());
    for offset in [0, entry - base] {
        for (addr, kind, owner) in [(base + offset, 0x1000000, base), (ro + offset, 0x40000, 0)] {
            assert_eq!(g.call("kernel32.dll!VirtualQuery", &[addr, out, 48]), 48);
            assert_eq!(get32(&g.img, out + 40), Ok(kind));
            assert_eq!(g.call("ntdll.dll!RtlPcToFileHeader", &[addr, out]), owner);
            assert_eq!(g.img.read64(out), Ok(owner));
            let found = g.call("kernel32.dll!GetModuleHandleExW", &[6, addr, out]);
            if owner == 0 {
                assert_eq!(found, 0);
                assert_eq!(g.error(), 126);
            } else {
                assert_eq!(found, 1);
                assert_eq!(g.img.read64(out), Ok(owner));
            }
        }
    }
    assert!(g.sys.libraries.mapped_bases().eq(before));
    assert_eq!(g.call(UNMAP, &[ro]), 1);
}

#[test]
fn pagefile_views_share_page_rounded_storage_with_independent_protections() {
    let mut g = Guest::new();
    let out = g.img.stack - 512;
    let name = out - 128;
    paths::write(&mut g.img, name, "pages", true, 6).unwrap();
    let h = g.call(CREATE, &[SELF, 0, 0x08000004, 0, 65537, name]);
    assert_ne!(h, 0);
    assert_eq!(g.error(), 0);
    let other = g.call(CREATE, &[SELF, 0, 2, 0, 8192, name]);
    assert_ne!(other, 0);
    assert_eq!(g.error(), 183);
    let rw = g.call(MAP, &[h, 0xf001f, 0, 0, 0]);
    let ro = g.call(MAP, &[other, 4, 0, 65536, 0]);
    assert!(rw != 0 && ro != 0 && rw != ro);
    assert_ne!(g.img.offset(rw + 65536, 4096), g.img.offset(ro, 4096));
    assert_eq!(g.img.read64(ro + 4088), Ok(0));
    assert!(g.img.put64(ro, 42).is_err());
    assert_eq!(g.call(MAP, &[other, 2, 0, 0, 0]), 0);
    assert_eq!(g.error(), 5);
    assert_eq!(g.call(CLOSE, &[h]), 1);
    assert_eq!(g.call(CLOSE, &[other]), 1);
    g.img.put64(rw + 65536 + 4088, 42).unwrap();
    assert_eq!(g.img.read64(ro + 4088), Ok(42));
    assert_eq!(g.call("kernel32.dll!FlushViewOfFile", &[ro, 0]), 1);
    assert_eq!(g.call("msvcrt.dll!memcmp", &[rw + 65536, ro, 4096]), 0);
    for (addr, prot, size) in [(rw, 4, 69632), (ro, 2, 4096)] {
        assert_eq!(g.call("kernel32.dll!VirtualQuery", &[addr, out, 48]), 48);
        assert_eq!(g.img.read64(out + 8), Ok(addr));
        assert_eq!(get32(&g.img, out + 16), Ok(prot));
        assert_eq!(g.img.read64(out + 24), Ok(size));
        assert_eq!(get32(&g.img, out + 32), Ok(0x1000));
        assert_eq!(get32(&g.img, out + 36), Ok(prot));
        assert_eq!(get32(&g.img, out + 40), Ok(0x40000));
        assert_eq!(g.call(W, &[SELF, addr, out, 128]), 0);
        assert_eq!(g.error(), 59);
    }
    let reopened = g.call(OPEN, &[2, 0, name]);
    assert_ne!(reopened, 0);
    assert_eq!(g.call(UNMAP, &[ro]), 1);
    assert_eq!(g.call(UNMAP, &[rw]), 1);
    assert!(g.img.offset(ro, 1).is_err() && g.img.offset(rw, 1).is_err());
    let last = g.call(MAP, &[reopened, 2, 0, 65536, 1]);
    assert_eq!(g.img.read64(last + 4088), Ok(42));
    assert_eq!(g.call(CLOSE, &[reopened]), 1);
    assert_eq!(g.call(UNMAP, &[last]), 1);
    assert_eq!(g.call(OPEN, &[4, 0, name]), 0);
    assert_eq!(g.error(), 2);
    assert!(g.sys.reservations.is_empty());
    assert_eq!(g.sys.maps.pagefile_span, 0);
}

#[test]
fn pagefile_reclaims_only_after_both_handles_and_views_are_gone() {
    let mut g = Guest::new();
    let old = g.img.mem.len();
    for (reverse, close_first) in [(true, true), (false, true), (true, false), (false, false)] {
        let h = g.call(CREATE, &[SELF, 0, 4, 0, 4096, 0]);
        let a = g.call(MAP, &[h, 2, 0, 0, 0]);
        let b = g.call(MAP, &[h, 2, 0, 0, 0]);
        assert!(g.img.mem.len() > old);
        let (first, last) = if reverse { (b, a) } else { (a, b) };
        assert_eq!(g.img.read64(first), Ok(0));
        g.img.put64(first, 123).unwrap();
        if close_first {
            assert_eq!(g.call(CLOSE, &[h]), 1);
        }
        assert_eq!(g.call(UNMAP, &[first]), 1);
        assert_eq!(g.img.read64(last), Ok(123));
        assert_eq!(g.call(UNMAP, &[last]), 1);
        if !close_first {
            let again = g.call(MAP, &[h, 4, 0, 0, 0]);
            assert_eq!(g.img.read64(again), Ok(123));
            assert_eq!(g.call(UNMAP, &[again]), 1);
            assert_eq!(g.call(CLOSE, &[h]), 1);
        }
    }
    let reused = g.call("kernel32.dll!VirtualAlloc", &[0, 4096, 0x3000, 4]);
    assert_eq!(g.img.offset(reused, 1), Ok(g.img.mem.offset(reused)));
    assert_eq!(g.img.read64(reused), Ok(0));
}

#[test]
fn pagefile_rejects_unsupported_flags_and_ranges_without_consuming_space() {
    let mut g = Guest::new();
    let old = g.img.mem.len();
    for (prot, high, low, error) in [
        (4, 0, 0, 87),
        (0x04000004, 0, 4096, 87),
        (8, 0, 4096, 87),
        (4, 64, 0, 1455),
        (4, u32::MAX as u64, u32::MAX as u64, 8),
    ] {
        assert_eq!(g.call(CREATE, &[SELF, 0, prot, high, low, 0]), 0);
        assert_eq!(g.error(), error);
    }
    assert_eq!(g.img.mem.len(), old);
    let h = g.call(CREATE, &[SELF, 0, 2, 0, 4096, 0]);
    for (mode, offset, bytes, err) in [
        (1, 0, 0, 5),
        (2, 0, 0, 5),
        (0x24, 0, 0, 5),
        (4, 1, 0, 1132),
        (4, 65536, 0, 87),
        (4, 0, 4097, 87),
    ] {
        assert_eq!(g.call(MAP, &[h, mode, 0, offset, bytes]), 0);
        assert_eq!(g.error(), err);
    }
    assert!(g.sys.reservations.is_empty() && g.img.windows.is_empty());
    let base = g.call(MAP, &[h, 4, 0, 0, 0]);
    assert_ne!(base, 0);
    assert_eq!(
        g.call("kernel32.dll!MapViewOfFileEx", &[h, 4, 0, 0, 0, base]),
        0
    );
    assert_eq!(g.error(), 487);
    assert_eq!(g.call("kernel32.dll!VirtualFree", &[base, 0, 0x8000]), 0);
    assert_eq!(
        g.call("kernel32.dll!VirtualProtect", &[base, 4096, 4, base]),
        0
    );
    assert_eq!(g.call("kernel32.dll!FlushViewOfFile", &[base, 4097]), 0);
    assert_eq!(g.call(UNMAP, &[base + 4096]), 0);
    assert_eq!(g.img.read64(base), Ok(0));
    assert_eq!(g.call(UNMAP, &[base]), 1);
    assert_eq!(g.call(CLOSE, &[h]), 1);
    assert_eq!(g.sys.maps.pagefile_span, 0);
}

#[test]
fn pagefile_executable_alias_observes_guest_stores_to_another_view() {
    let mut g = Guest::new();
    let h = g.call(CREATE, &[SELF, 0, 0x40, 0, 69632, 0]);
    let rw = g.call(MAP, &[h, 2, 0, 0, 0]);
    let rx = g.call(MAP, &[h, 0x24, 0, 65536, 0]);
    assert_ne!(rx, 0);
    let change = rw + 65537;
    assert!(!g.img.touches_code(rw, 65536));
    assert!(g.img.touches_code(change, 1));
    assert!(g.img.code(rw).is_err() && g.img.put64(rx, 0).is_err());
    g.img.put64(change - 1, 0xc300000001b8).unwrap();
    let main = g.img.entry;
    let p = g.img.offset(main, 4).unwrap();
    g.img.mem[p..p + 4].copy_from_slice(&[0x88, 0x03, 0xff, 0xe6]);
    g.img.entry = rx;
    let mut v = crate::vm::Vm::new(g.img);
    assert_eq!(v.run(), Ok(1));
    v.image.entry = main;
    v.cpu.gpr[3] = change;
    v.cpu.gpr[6] = rx;
    for n in [42, 9] {
        v.cpu.gpr[0] = n;
        assert_eq!(v.run(), Ok(n));
    }
}

#[test]
fn pagefile_capacity_failures_retain_the_original_aliases() {
    let mut g = Guest::new();
    let name = g.img.stack - 512;
    paths::write(&mut g.img, name, "quota", true, 6).unwrap();
    let h = g.call(CREATE, &[SELF, 0, 4, 0, 4096, name]);
    let top = g.img.mem.len();
    let lines = g.sys.private.listen();
    let aliases: Vec<_> = (1..MAX_HANDLES)
        .map(|_| g.call(OPEN, &[4, 0, name]))
        .collect();
    assert!(!aliases.contains(&0));
    assert_eq!(g.call(CREATE, &[SELF, 0, 4, 0, 4096, 0]), 0);
    assert_eq!(g.error(), 4);
    assert_eq!(g.img.mem.len(), top);
    let views: Vec<_> = (0..MAX_VIEWS)
        .map(|_| g.call(MAP, &[h, 2, 0, 0, 0]))
        .collect();
    assert!(!views.contains(&0));
    g.img.put64(views[0], 77).unwrap();
    assert_eq!(g.call(MAP, &[h, 2, 0, 0, 0]), 0);
    assert_eq!(g.error(), 8);
    assert_eq!(g.sys.reservations.len(), MAX_VIEWS);
    assert_eq!(
        lines.take(),
        [
            "compat mapping refused call=CreateFileMappingW error=4 sections=256 views=0 count=1",
            "compat mapping refused call=MapViewOfFile error=8 sections=256 views=128 count=1",
        ]
    );
    for handle in aliases.into_iter().chain([h]) {
        assert_eq!(g.call(CLOSE, &[handle]), 1);
    }
    for addr in views.into_iter().rev() {
        assert_eq!(g.img.read64(addr), Ok(77));
        assert_eq!(g.call(UNMAP, &[addr]), 1);
    }
    assert!(g.sys.reservations.is_empty() && g.img.windows.is_empty());
    assert_eq!(g.sys.maps.pagefile_span, 0);
    assert_eq!(g.call(CREATE, &[SELF, 0, 4, 0, 4096, 0]), h);
    assert_eq!(g.sys.maps.pagefile_span, 0);
    assert_eq!(g.call(CLOSE, &[h]), 1);
}
