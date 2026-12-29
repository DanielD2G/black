use super::*;

const COPIES: [&str; 14] = [
    "strcpy",
    "strcat",
    "strncat",
    "strncpy",
    "wcsncpy",
    "strcpy_s",
    "strncpy_s",
    "strcat_s",
    "strncat_s",
    "wcscpy_s",
    "wcsncpy_s",
    "wcscat_s",
    "wcsncat_s",
    "strrchr",
];

// Short strings of few letters at any place of a small buffer that ends with
// the memory, so that they overlap, touch, end on the last byte or never end.
#[test]
fn strings_leave_what_the_dispatcher_does() {
    const SIZE: usize = 48;
    let mut vm = crate::tests::vm(&[0xc3]);
    vm.cpu.fast = context(&mut vm.image);
    vm.cpu.gpr[4] = vm.image.stack - 512;
    let end = vm.image.base + vm.image.main_len as u64;
    let start = end - SIZE as u64;
    let area = vm.image.main_len - SIZE;
    assert!(vm.cpu.fast.write(start, SIZE).is_some());
    let errno = vm.image.teb + 0x6050;
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 8) % n
    };
    for op in COPIES {
        let (secure, wide) = (op.ends_with("_s"), op.starts_with("wcs"));
        let (mut native, mut declined) = (0, 0);
        for _ in 0..20000 {
            for p in area..area + SIZE {
                vm.image.mem[p] = if wide && p % 2 == 1 {
                    [0, 0, 0, 1][random(4) as usize]
                } else {
                    [0, b'a', b'b', b'c', 0xe9][random(5) as usize]
                };
            }
            vm.image.put64(errno, 77).unwrap();
            let even = |x: u64| if wide && x % 8 != 1 { x & !1 } else { x };
            let count = match random(8) {
                0 => u64::MAX,
                _ => random(20),
            };
            let room = match random(20) {
                0 => 1 << 24,
                1 => (1 << 24) + 1,
                _ => random(20),
            };
            let (dst, src) = (start + even(random(49)), start + even(random(49)));
            let mut cpu = vm.cpu.clone();
            cpu.gpr[1] = dst;
            if secure {
                (cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]) = (room, src, count);
            } else if op == "strrchr" {
                cpu.gpr[2] = [0, u64::from(b'b'), 0x1e9, 0x100][random(4) as usize];
            } else {
                (cpu.gpr[2], cpu.gpr[8]) = (src, count);
            }
            let before = vm.image.mem[area..area + SIZE].to_vec();
            let mut slow = cpu.clone();
            let asked = cpu.clone();
            let call = memory::resolve(op).unwrap()(&mut cpu);
            assert_eq!(vm.image.read64(errno), Ok(77));
            if call != 0 {
                assert_eq!(cpu, asked, "{op}");
                assert_eq!(vm.image.mem[area..area + SIZE], before, "{op}");
                declined += 1;
                continue;
            }
            native += 1;
            let after = vm.image.mem[area..area + SIZE].to_vec();
            vm.image.mem[area..area + SIZE].copy_from_slice(&before);
            let name = format!("msvcrt.dll!{op}");
            (vm.sys)
                .call(&name, &mut slow, &mut vm.image, false, &[])
                .unwrap();
            let args = format!(
                "{op} {:x?} {before:x?} from {start:x}",
                [1, 2, 8, 9].map(|i| asked.gpr[i])
            );
            // The dispatcher returns, the native call leaves that to its caller.
            cpu.gpr[4] += 8;
            assert_eq!(cpu.gpr, slow.gpr, "{args}");
            assert_eq!(vm.image.mem[area..area + SIZE], after, "{args}");
            assert_eq!(vm.image.read64(errno), Ok(77), "{args}");
        }
        assert!(native > 2000 && declined > 20, "{op} {native} {declined}");
    }
}

// The dispatcher has to find the same call when the native one gives up.
#[test]
fn strings_need_no_more_than_their_own_pages() {
    let mut data = [0xa5u8; 8192];
    let base = 0x10000u64;
    let mut pages = [4u8, 1];
    let armed = std::sync::atomic::AtomicU64::new(0);
    let mut cpu = Cpu::default();
    cpu.fast.base = base;
    cpu.fast.mem = data.as_mut_ptr() as usize;
    cpu.fast.len = data.len();
    cpu.fast.pages = pages.as_ptr() as usize;
    cpu.fast.armed = std::ptr::from_ref(&armed) as usize;
    cpu.fast.shift = 12;
    let call = |cpu: &mut Cpu, op: &str, args: [u64; 4]| {
        for (i, value) in [1, 2, 8, 9].into_iter().zip(args) {
            cpu.gpr[i] = value;
        }
        let before = cpu.clone();
        let result = memory::resolve(op).unwrap()(cpu);
        assert!(result == 0 || *cpu == before, "{op}");
        result
    };
    let (out, last) = (base + 16, base + 4092);
    for wide in [false, true] {
        let ops: [(&str, [u64; 4]); 7] = if wide {
            [
                ("wcsncpy", [out, last, 6, 0]),
                ("wcscpy_s", [out, 6, last, 0]),
                ("wcsncpy_s", [out, 6, last, 5]),
                ("wcsncpy_s", [out, 6, last, u64::MAX]),
                ("wcscat_s", [out, 6, last, 0]),
                ("wcsncat_s", [out, 6, last, 5]),
                ("wcsncat_s", [out, 6, last, u64::MAX]),
            ]
        } else {
            [
                ("strcpy", [out, last, 0, 0]),
                ("strncpy", [out, last, 12, 0]),
                ("strncat", [out, last, 9, 0]),
                ("strcpy_s", [out, 12, last, 0]),
                ("strncpy_s", [out, 12, last, 11]),
                ("strcat_s", [out, 12, last, 0]),
                ("strncat_s", [out, 12, last, 11]),
            ]
        };
        for (op, args) in ops {
            data[4092..4096].copy_from_slice(if wide { b"A\0\0\0" } else { b"ABC\0" });
            data[16..32].fill(0xa5);
            if op.contains("cat") {
                data[16..18].fill(0);
            }
            cpu.fast.mem = data.as_mut_ptr() as usize;
            assert_eq!(call(&mut cpu, op, args), 0, "{op}");
            assert_eq!(data[16..20], data[4092..4096], "{op}");
            assert_eq!(data[28..32], [0xa5; 4], "{op}");
            // Without an end, the string goes on in the page that is not there.
            data[4095] = 1;
            data[16..32].fill(0);
            cpu.fast.mem = data.as_mut_ptr() as usize;
            let before = data;
            assert_eq!(call(&mut cpu, op, args), 1, "{op}");
            assert!(data == before, "{op}");
        }
        // Neither may a part of the result be written.
        for (op, args) in [
            ("strcpy", [base + 4095, out, 0, 0]),
            ("strncpy", [base + 4095, out, 4, 0]),
            ("wcsncpy", [base + 4094, out, 4, 0]),
            ("strcpy_s", [base + 4095, 4, out, 0]),
            ("wcsncpy_s", [base + 4094, 4, out, 2]),
        ] {
            data[16..32].copy_from_slice(b"A\0B\0C\0\0\0AB\0\0\0\0\0\0");
            let args = args.map(|x| {
                if x == out && op.starts_with('s') {
                    x + 8
                } else {
                    x
                }
            });
            cpu.fast.mem = data.as_mut_ptr() as usize;
            let before = data;
            assert_eq!(call(&mut cpu, op, args), 1, "{op}");
            assert!(data == before, "{op}");
        }
    }
    // A count that ends before the page does needs no zero.
    data[16..32].fill(0);
    data[4092..4096].copy_from_slice(b"ABCD");
    cpu.fast.mem = data.as_mut_ptr() as usize;
    assert_eq!(call(&mut cpu, "strncpy", [out, last, 4, 0]), 0);
    assert_eq!(call(&mut cpu, "strncpy_s", [out + 8, 5, last, 4]), 0);
    assert_eq!(&data[16..29], b"ABCD\0\0\0\0ABCD\0");
    assert_eq!(call(&mut cpu, "wcsncpy", [out, last, 2, 0]), 0);
    assert_eq!(call(&mut cpu, "strncpy", [out, u64::MAX, 0, 0]), 0);
    // A page that is watched for changes of the code belongs to the dispatcher.
    armed.store(1, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(call(&mut cpu, "strncpy", [out, last, 4, 0]), 1);
    armed.store(0, std::sync::atomic::Ordering::Relaxed);
    // Strings go on in the next page once it is there.
    pages[1] = 4;
    data[4096..4100].copy_from_slice(b"E\0\0\0");
    cpu.fast.pages = pages.as_ptr() as usize;
    cpu.fast.mem = data.as_mut_ptr() as usize;
    assert_eq!(call(&mut cpu, "strcpy", [base + 4090, last, 0, 0]), 0);
    assert_eq!(&data[4090..4096], b"ABCDE\0");
}
