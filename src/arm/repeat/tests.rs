use crate::tests::vm;

fn program(movs: bool, width: usize, count: u32) -> Vec<u8> {
    let mut code = vec![0xb9];
    code.extend(count.to_le_bytes());
    code.push(0xf3);
    match width {
        2 => code.push(0x66),
        8 => code.push(0x48),
        _ => {}
    }
    code.push(if movs { 0xa4 } else { 0xaa } | u8::from(width != 1));
    code.push(0xc3);
    code
}

#[test]
fn exact_ranges_and_registers_match_the_dispatcher() {
    for movs in [true, false] {
        for width in [1, 2, 4, 8] {
            for count in 0..=(64 / width + 1) {
                let code = program(movs, width, count as u32);
                let n = width * count;
                let run = |split, baseline| {
                    let mut v = vm(&code);
                    if baseline {
                        v.tier2 = None;
                    }
                    v.split_stores = split;
                    v.cpu.gpr[0] = 0x45670123_cdef89ab;
                    let data = v.image.gs + 0x10301;
                    v.cpu.gpr[6] = data;
                    v.cpu.gpr[7] = data + 97;
                    let start = v.image.offset(data, 200).unwrap();
                    for (j, byte) in v.image.mem[start..start + 200].iter_mut().enumerate() {
                        *byte = (j * 13 + 9) as u8;
                    }
                    v.cpu.ymm[0] = [42; 4];
                    v.cpu.nzcv = 0xb000_0000;
                    v.cpu.parity = 0xd5;
                    assert_eq!(v.run(), Ok(0x45670123_cdef89ab));
                    assert_eq!(v.cpu.gpr[1], 0);
                    assert_eq!(v.cpu.gpr[6], data + if movs { n as u64 } else { 0 });
                    assert_eq!(v.cpu.gpr[7], data + 97 + n as u64);
                    assert_eq!(v.steps, 2);
                    assert_eq!((v.cpu.nzcv, v.cpu.parity), (0xb000_0000, 0xd5));
                    assert_eq!(v.cpu.ymm[0], [42; 4]);
                    if !baseline {
                        return v.image.mem[start..start + 200].to_vec();
                    }
                    if !split && (1..=64).contains(&n) {
                        assert_eq!(v.returns, 1);
                    } else {
                        assert_eq!(v.returns, 3);
                    }
                    v.image.mem[start..start + 200].to_vec()
                };
                let reference = run(true, true);
                assert_eq!(run(false, true), reference, "{code:x?}");
                assert_eq!(run(false, false), reference, "{code:x?}");
            }
        }
    }
}

#[test]
fn aliases_observe_forward_element_order() {
    check_aliases(true);
    check_aliases(false);
}

fn check_aliases(baseline: bool) {
    for width in [1, 2, 4, 8] {
        let code = program(true, width, (32 / width) as u32);
        for delta in [-9, -1, 0, 1, 3, 8, 31, 32] {
            let mut v = vm(&code);
            if baseline {
                v.tier2 = None;
            }
            let src = v.image.gs + 0x10801;
            let dst = src.wrapping_add_signed(delta);
            v.cpu.gpr[6] = src;
            v.cpu.gpr[7] = dst;
            let pos = v.image.offset(src - 16, 96).unwrap();
            let mut expect = [0u8; 96];
            for (index, byte) in expect.iter_mut().enumerate() {
                *byte = index as u8;
            }
            v.image.mem[pos..pos + 96].copy_from_slice(&expect);
            for at in (16..48).step_by(width) {
                expect.copy_within(at..at + width, (at as i64 + delta) as usize);
            }
            v.run().unwrap();
            assert_eq!(v.image.mem[pos..pos + 96], expect);
            if baseline {
                assert_eq!(v.returns, if (0..32).contains(&delta) { 3 } else { 1 });
            }
        }
    }
}

#[test]
fn no_effects_before_both_endpoints_are_valid() {
    for source in [false, true] {
        let mut v = vm(&program(true, 1, 24));
        let end = v.image.base + v.image.main_len as u64;
        v.cpu.gpr[6] = v.image.gs + 0x800;
        v.cpu.gpr[7] = v.image.gs + 0x900;
        let index = if source { 6 } else { 7 };
        v.cpu.gpr[index] = end - 24;
        let [src, dst] = [v.cpu.gpr[6], v.cpu.gpr[7]];
        v.image.put64(src, 123).unwrap();
        v.run().unwrap();
        assert_eq!(v.image.read64(dst), Ok(123));
        v.image.put64(dst, 555).unwrap();
        v.cpu.gpr[6] = src;
        v.cpu.gpr[7] = dst;
        v.cpu.gpr[index] += 1;
        let before = [v.cpu.gpr[6], v.cpu.gpr[7]];
        assert!(v.run().unwrap_err().contains("guest memory"));
        assert_eq!(v.image.read64(dst), Ok(555));
        assert_eq!(v.ip, v.image.entry + 5);
        assert_eq!(v.cpu.gpr[1], 24);
        assert_eq!([v.cpu.gpr[6], v.cpu.gpr[7]], before);
    }
    let mut v = vm(&program(false, 1, 24));
    v.cpu.gpr[7] = v.image.base + 4096 - 2;
    assert!(v.run().unwrap_err().contains("write protection"));
    assert_eq!(v.cpu.gpr[1], 24);
}

#[test]
fn cached_body_rechecks_sparse_remaps_and_protection() {
    let mut v = vm(&program(true, 1, 24));
    let start = crate::arm::TEST_PAGE;
    let src = start + 65536 + 128;
    let offset = crate::arm::test_region(&mut v.image, start, 4096, 4, 0);
    crate::arm::test_region(&mut v.image, src - 128, 4096, 4, 0);
    v.image.put64(src, 77).unwrap();
    for _ in 0..2 {
        v.image.unmap_pages(start, 4096);
        v.image.protect_pages(start, start + 4096, 4);
        v.cpu.gpr[6] = src;
        v.cpu.gpr[7] = start;
        assert_eq!(v.image.read64(start), Ok(0));
        v.run().unwrap();
        assert_eq!(v.image.read64(start), Ok(77));
    }
    assert_eq!((v.returns, v.compiled), (2, 1));
    v.image.put64(src, 99).unwrap();
    for permission in [2, 0x20, 1] {
        v.image.windows[0].protection = permission;
        v.image.protect_pages(start, start + 4096, permission);
        v.cpu.gpr[6] = src;
        v.cpu.gpr[7] = start;
        let error = v.run().unwrap_err();
        assert!(
            error.contains("write protection") || error.contains("guest memory"),
            "{error}"
        );
        assert_eq!(v.cpu.gpr[1], 24);
        v.image.protect_pages(start, start + 4096, 4);
        v.image.windows[0].protection = 4;
        assert_eq!(v.image.read64(start), Ok(77));
        assert_eq!(&v.image.mem[offset..offset + 8], &77u64.to_le_bytes());
    }
}

#[test]
fn code_changes_resume_at_the_interpreted_rep() {
    for op in [0xaa, 0xa4] {
        let mut v = vm(&[0xb9, 1, 0, 0, 0, 0xf3, op, 0xb8, 7, 0, 0, 0, 0xc3]);
        v.cpu.gpr[0] = 23;
        v.cpu.gpr[6] = v.image.gs + 0x900;
        v.image.put64(v.cpu.gpr[6], 23).unwrap();
        v.cpu.gpr[7] = v.image.entry + 8;
        assert_eq!(v.run(), Ok(23));
        assert_eq!(v.cpu.gpr[1], 0);
        assert_eq!(v.returns, 3);
    }
}

#[test]
fn unproved_counts_and_direction_never_take_the_forward_body() {
    check_direction(true);
    check_direction(false);
}

fn check_direction(baseline: bool) {
    let mut v = vm(&[0xfd, 0xb9, 4, 0, 0, 0, 0xf3, 0xaa, 0xc3]);
    if baseline {
        v.tier2 = None;
    }
    v.cpu.gpr[7] = v.image.gs + 0x900;
    let dst = v.cpu.gpr[7];
    v.image.put64(dst - 3, u64::MAX).unwrap();
    assert_eq!(v.run(), Ok(0));
    assert_eq!(v.image.read64(dst - 3), Ok(0xffff_ffff_0000_0000));
    assert_eq!(v.cpu.gpr[7], dst - 4);
    if baseline {
        assert_eq!(v.returns, 3);
    }

    // An immediate ending in B9 04 00 00 00 is not a standalone MOV ECX,4.
    let mut v = vm(&[
        0xb9, 2, 0, 0, 0, 0x48, 0xb8, 0x11, 0, 0, 0xb9, 4, 0, 0, 0, 0xf3, 0xaa, 0xc3,
    ]);
    if baseline {
        v.tier2 = None;
    }
    v.cpu.gpr[7] = v.image.gs + 0x900;
    let dst = v.cpu.gpr[7];
    v.image.put64(dst, 0).unwrap();
    v.run().unwrap();
    assert_eq!(v.image.read64(dst), Ok(0x1111));
    if baseline {
        assert_eq!(v.returns, 3);
    }
}

#[test]
fn bulk_chunks_preserve_order_and_defer_short_or_backward_copies() {
    for movs in [true, false] {
        for n in [0, 1, 127, 128, 256, 4096, 4097] {
            for delta in [1, 31, 32, 129, 8192] {
                let run = |split| {
                    let mut v = vm(&[0x48, 0x89, 0xd9, 0xf3, if movs { 0xa4 } else { 0xaa }, 0xc3]);
                    v.split_stores = split;
                    v.cpu.gpr[0] = 0x3d;
                    v.cpu.gpr[3] = n;
                    let start = v.image.gs + 0x10801;
                    v.cpu.gpr[6] = start;
                    v.cpu.gpr[7] = start + delta;
                    let pos = v.image.offset(start, 16384).unwrap();
                    for (k, b) in v.image.mem[pos..pos + 16384].iter_mut().enumerate() {
                        *b = k as u8;
                    }
                    assert_eq!(v.run(), Ok(0x3d));
                    assert_eq!(v.cpu.gpr[1], 0);
                    assert_eq!(v.cpu.gpr[6], start + if movs { n } else { 0 });
                    assert_eq!(v.cpu.gpr[7], start + delta + n);
                    if !split && n == 4096 && delta == 8192 {
                        assert_eq!(v.returns, 1);
                    }
                    v.image.mem[pos..pos + 16384].to_vec()
                };
                assert!(run(false) == run(true), "movs={movs} n={n} delta={delta}");
            }
        }
    }
}
