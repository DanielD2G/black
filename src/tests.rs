use crate::{pe::Image, vm::Vm};

const BASE: u64 = 0x140000000;
pub(crate) fn pe(code: &[u8]) -> Vec<u8> {
    let len = code.len().next_multiple_of(512).max(512);
    let mut bytes = vec![0; 512 + len];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[60] = 0x80;
    bytes[0x80..0x88].copy_from_slice(b"PE\0\0\x64\x86\x01\0");
    bytes[0x94] = 240;
    let h = &mut bytes[0x98..];
    h[..2].copy_from_slice(&0x20bu16.to_le_bytes());
    h[16..20].copy_from_slice(&4096u32.to_le_bytes());
    h[24..32].copy_from_slice(&BASE.to_le_bytes());
    h[56..60].copy_from_slice(&8192u32.to_le_bytes());
    h[60..64].copy_from_slice(&512u32.to_le_bytes());
    h[108] = 16;
    let section = &mut h[240..];
    section[8..12].copy_from_slice(&(len as u32).to_le_bytes());
    section[12..16].copy_from_slice(&4096u32.to_le_bytes());
    section[16..20].copy_from_slice(&(len as u32).to_le_bytes());
    section[20..24].copy_from_slice(&512u32.to_le_bytes());
    section[39] = 0xe0;
    bytes[512..512 + code.len()].copy_from_slice(code);
    bytes
}

pub(crate) fn vm(code: &[u8]) -> Vm<'static> {
    let mut v = Vm::new(Image::parse(&pe(code)).unwrap());
    v.limit = 10000;
    v
}

#[test]
fn rejects_truncation_and_bad_directories() {
    let mut bytes = pe(&[0xc3]);
    for n in [0, 1, 60, 63, 0x80, 151, 360, 511, 512, 1023] {
        assert!(Image::parse(&bytes[..n]).is_err())
    }
    bytes[0x98 + 120..0x98 + 124].fill(255);
    assert!(Image::parse(&bytes).is_err());
    bytes[0x98 + 120..0x98 + 124].fill(0);
    bytes[0x98 + 56..0x98 + 60].fill(255);
    assert!(Image::parse(&bytes).is_err());
}

#[test]
fn arithmetic_and_partial_registers() {
    let mut v = vm(&[
        0xb8, 0xff, 0xff, 0xff, 0xff, 0x66, 0xb8, 0x34, 0x12, 0xb0, 0x56, 0xc3,
    ]);
    assert_eq!(v.run(), Ok(0xffff1256));
    let mut v = vm(&[
        0x48, 0x83, 0xc8, 0xff, 0x83, 0xc0, 1, 0x0f, 0x92, 0xc0, 0xc3,
    ]);
    assert_eq!(v.run(), Ok(1));
    let mut v = vm(&[0xb0, 0x7f, 4, 1, 0x0f, 0x90, 0xc0, 0xc3]);
    assert_eq!(v.run(), Ok(1));
    assert_eq!(
        vm(&[0xb0, 0x01, 0x3c, 0x02, 0x19, 0xc0, 0xc3]).run(),
        Ok(u32::MAX as u64)
    );
}

#[test]
fn cached_loop_is_bounded_and_matches_control() {
    let mut fast = vm(&[
        0xb9, 100, 0, 0, 0, 0x31, 0xc0, 0x01, 0xc8, 0xff, 0xc9, 0x75, 0xfa, 0xc3,
    ]);
    let mut slow = vm(&fast.image.mem[4096..4110]);
    slow.chain = false;
    assert_eq!(fast.run(), Ok(5050));
    assert_eq!(slow.run(), Ok(5050));
    assert!(fast.returns < slow.returns / 10);
    assert_eq!(fast.cpu, slow.cpu);
    assert_eq!(fast.image.mem, slow.image.mem);
    let mut spin = vm(&[0xeb, 0xfe]);
    spin.limit = 123;
    assert_eq!(spin.run().unwrap_err(), "dispatch limit");
    assert_eq!(spin.steps, 123);
}

#[test]
fn call_return_and_stack() {
    let mut v = vm(&[0xe8, 1, 0, 0, 0, 0xc3, 0x6a, 42, 0x58, 0xc3]);
    assert_eq!(v.run(), Ok(42));
    assert_eq!(v.cpu.gpr[4], v.image.stack + 8)
}

#[test]
fn narrow_products_preserve_upper_registers_and_report_overflow() {
    for (ops, a, b, ax, dx, overflow) in [
        (&[0x41, 0xf6, 0xe1][..], 0xff, 2, 510, 0x7654, true),
        (&[0xf6, 0xe4], 0x0309, 0, 27, 0x7654, false),
        (&[0x41, 0xf6, 0xe9], 0x80, 0xff, 128, 0x7654, true),
        (&[0xf6, 0xec], 0x04fe, 0, 0xfff8, 0x7654, false),
        (&[0x66, 0x41, 0xf7, 0xe1], 0xfffe, 3, 0xfffa, 2, true),
        (&[0x66, 0x41, 0xf7, 0xe9], 0xffff, 3, 0xfffd, 0xffff, false),
        (&[0x66, 0x41, 0xf7, 0xe9], 0x8000, 0xffff, 0x8000, 0, true),
    ] {
        let mut code = vec![0x48, 0xba];
        code.extend(0x9988776655447654_u64.to_le_bytes());
        code.extend_from_slice(ops);
        code.push(0xc3);
        let mut v = vm(&code);
        v.cpu.gpr[0] = 0xabcd765443210000 | a;
        v.cpu.gpr[9] = 0xffeeddccbbaa0000 | b;
        assert_eq!(v.run(), Ok(0xabcd765443210000 | ax));
        assert_eq!(v.cpu.gpr[2], 0x9988776655440000 | dx);
        assert_eq!(v.cpu.flags() & 0x801, if overflow { 0x801 } else { 0 });
    }
    for (opcode, high, low, overflow) in [
        (0x23, 1, 0xfffffffe, true),
        (0x2b, 0xffffffff, 0xfffffffe, false),
    ] {
        let mut v = vm(&[0x48, 0x89, 0xc2, 0xf7, opcode, 0xc3]);
        v.cpu.gpr[0] = u64::MAX;
        v.cpu.gpr[3] = v.image.stack - 16;
        v.image.put64(v.cpu.gpr[3], 2).unwrap();
        assert_eq!(v.run(), Ok(low));
        assert_eq!(v.cpu.gpr[2], high);
        assert_eq!(v.cpu.flags() & 0x801, if overflow { 0x801 } else { 0 });
    }
}

#[test]
fn div_and_multiply() {
    assert_eq!(
        vm(&[
            0x48, 0xc7, 0xc0, 0xf1, 0xff, 0xff, 0xff, 0x48, 0x99, 0xb9, 3, 0, 0, 0, 0x48, 0xf7,
            0xf9, 0xc3
        ])
        .run(),
        Ok((-5i64) as u64)
    );
    assert_eq!(
        vm(&[
            0xb8, 5, 0, 0, 0, 0x6b, 0xc0, 7, 0x31, 0xd2, 0xb9, 3, 0, 0, 0, 0xf7, 0xf1, 0xc3
        ])
        .run(),
        Ok(11)
    );
    assert!(vm(&[0x31, 0xc9, 0x48, 0xf7, 0xf1, 0xc3]).run().is_err())
}

#[test]
fn traps_are_precise() {
    for addr in [
        0,
        BASE - 1,
        BASE + (8192u64 + (16 << 20)).next_multiple_of(crate::pe::arena::page_size() as u64) - 7,
        u64::MAX,
    ] {
        let mut v = vm(&[0x90, 0x48, 0x8b, 0x03, 0xc3]);
        v.cpu.gpr[3] = addr;
        assert!(v.run().unwrap_err().contains("memory access"));
        assert_eq!(v.ip, v.image.entry + 1);
        assert_eq!(v.steps, 1);
    }
    let mut v = vm(&[0x90, 0x0f, 0x0b, 0xc3]);
    assert!(v.run().unwrap_err().contains("ud2"));
    assert_eq!(v.steps, 1);
}

#[test]
fn gs_and_indexed_address() {
    let mut v = vm(&[
        0x65, 0x48, 0x8b, 4, 0x25, 0x60, 0, 0, 0, 0x48, 0x8b, 0x40, 0x10, 0xc3,
    ]);
    assert_eq!(v.run(), Ok(BASE));
    let mut v = vm(&[0x48, 0x8d, 0x44, 0x9b, 7, 0xc3]);
    v.cpu.gpr[3] = 42;
    assert_eq!(v.run(), Ok(217));
}

#[test]
fn atomic_read_modify_write() {
    let mut v = vm(&[
        0xb8, 7, 0, 0, 0, 0xf0, 0x48, 0x0f, 0xc1, 0x03, 0xf0, 0x48, 0xff, 0x03, 0xc3,
    ]);
    let ptr = v.image.gs + 0x500;
    v.cpu.gpr[3] = ptr;
    v.image.put64(ptr, 9).unwrap();
    assert_eq!(v.run(), Ok(9));
    assert_eq!(v.image.read64(ptr), Ok(17));
    let mut v = vm(&[0xb8, 9, 0, 0, 0, 0xf0, 0x48, 0x0f, 0xb1, 0x3b, 0xc3]);
    v.cpu.gpr[3] = ptr;
    v.cpu.gpr[7] = 33;
    v.image.put64(ptr, 9).unwrap();
    assert_eq!(v.run(), Ok(9));
    assert_eq!(v.image.read64(ptr), Ok(33))
}

#[test]
fn f16c_and_avx_across_both_halves() {
    let mut v = vm(&[
        0xc5, 0xfc, 0x10, 0x0b, 0xc4, 0xe3, 0x7d, 0x1d, 0xca, 0, 0xc4, 0xe2, 0x7d, 0x13, 0xda,
        0xc5, 0xf4, 0x58, 0xe3, 0xc5, 0xfc, 0x11, 0x27, 0xc5, 0xf8, 0x77, 0xc3,
    ]);
    let src = v.image.gs + 0x400;
    let dst = src + 64;
    v.cpu.gpr[3] = src;
    v.cpu.gpr[7] = dst;
    let inputs = [1.0f32, -2.0, 0.0, 0.5, 65504.0, 3.25, 16.5, -0.0];
    let p = v.image.offset(src, 32).unwrap();
    for (chunk, f) in v.image.mem[p..p + 32].chunks_mut(4).zip(inputs) {
        chunk.copy_from_slice(&f.to_le_bytes())
    }
    v.run().unwrap();
    assert_eq!(v.cpu.ymm[2][0], 0x38000000c0003c00);
    assert_eq!(v.cpu.ymm[4][2..], [0, 0]);
    for (chunk, f) in v.image.mem[p + 64..p + 96].chunks(4).zip(inputs) {
        assert_eq!(chunk, (f + f).to_le_bytes())
    }
}

#[test]
fn published_continuations_recheck_guest_bytes() {
    let patched_by_call = &[
        0xe8, 6, 0, 0, 0, 0xb8, 1, 0, 0, 0, 0xc3, 0xc6, 5, 0xf4, 0xff, 0xff, 0xff, 23, 0xc3,
    ][..];
    let patched_by_stos = &[
        0xb9, 1, 0, 0, 0, 0xb0, 23, 0xf3, 0xaa, 0xb8, 1, 0, 0, 0, 0xc3,
    ][..];
    for code in [patched_by_call, patched_by_stos] {
        let run = |pack| {
            let mut v = vm(code);
            v.tier2 = None; // Baseline batches publish a speculative continuation.
            v.pages.pack = pack;
            v.cpu.gpr[7] = v.image.entry + 10;
            assert_eq!(v.run(), Ok(23));
            v
        };
        let (single, batch) = (run(false), run(true));
        // Dynamic REP is now emitted together with its continuation. Its
        // slow exit must still discard those stale instructions after STOS.
        assert_eq!(
            batch.compiled,
            single.compiled + u64::from(code == patched_by_call)
        );
        assert_eq!(batch.blocks, single.blocks);
        assert_eq!(batch.cpu, single.cpu);
        assert_eq!(batch.image.mem, single.image.mem);
    }
}

#[test]
fn unused_return_site_does_not_raise_a_guest_trap() {
    let mut v = vm(&[0xe8, 2, 0, 0, 0, 0x0f, 0x0b, 0x58, 0x6a, 42, 0x58, 0xc3]);
    assert_eq!(v.run(), Ok(42));
    assert_eq!(v.steps, 5);
}

#[test]
fn self_modifying_code_retranslates() {
    let mut v = vm(&[
        0xb8, 1, 0, 0, 0, 0x83, 0xf8, 2, 0x74, 9, 0xc6, 0x05, 0xf0, 0xff, 0xff, 0xff, 2, 0xeb,
        0xed, 0xc3,
    ]);
    assert_eq!(v.run(), Ok(2))
}

pub(crate) fn map(image: &mut Image, start: u64, size: u64, protection: u64) -> usize {
    let offset = image.mem.offset(start);
    image.protect_pages(start, start + size, protection);
    image.windows.push(crate::pe::Window {
        start,
        size,
        offset,
        protection,
    });
    offset
}

#[test]
fn sparse_page_rechecks_mapping_after_replacement_and_removal() {
    let mut v = vm(&[0x90, 0x48, 0x8b, 0x03, 0xc3]);
    let start = 0x6_4000_0000;
    map(&mut v.image, start, 4096, 4);
    v.image.put64(start, 17).unwrap();
    v.cpu.gpr[3] = start;
    assert_eq!(v.run(), Ok(17));
    for i in 1..257 {
        map(&mut v.image, start + i * 65536, 4096, 4);
    }
    v.image.unmap_pages(start, 4096);
    v.image.windows.remove(0);
    map(&mut v.image, start, 4096, 4);
    assert_eq!(v.image.read64(start), Ok(0));
    v.image.put64(start, 42).unwrap();
    assert_eq!(v.run(), Ok(42));
    v.image.unmap_pages(start, 4096);
    v.image.windows.pop();
    assert!(v.run().unwrap_err().contains("memory access"));
    assert_eq!(v.cpu.fault, start);
    assert_eq!(v.cpu.completed, 1);
    // A signal retry can compile the faulting instruction in tier one.
    assert_eq!(
        v.compiled,
        1 + u64::from(v.tier2.as_ref().is_some_and(|flow| flow.is_eager()))
    );
}

#[test]
fn sparse_page_checks_width_and_permissions_on_every_access() {
    for protection in [1, 2, 4, 0x20, 0x40] {
        for write in [false, true] {
            let mut v = vm(&[0x48, if write { 0x89 } else { 0x8b }, 0x03, 0xc3]);
            let end = 0x6_4010_0000;
            map(&mut v.image, end - 8192, 8192, 4);
            v.cpu.gpr[0] = 17;
            v.cpu.gpr[3] = end - 4096 - 4;
            assert!(v.run().is_ok());
            v.image.windows[0].protection = protection;
            v.image.protect_pages(end - 8192, end, protection);
            v.cpu.gpr[0] = 42;
            v.cpu.gpr[3] = end - 8;
            let ok = protection != 1 && (!write || matches!(protection, 4 | 0x40));
            assert_eq!(v.run().is_ok(), ok);
            if ok {
                v.cpu.gpr[3] += 1;
                assert!(v.run().unwrap_err().contains("memory access"));
            }
            assert_eq!(v.cpu.fault, v.cpu.gpr[3]);
            v.image.protect_pages(end - 8192, end, 4);
            assert_eq!(
                v.image.mem[v.image.mem.offset(end - 8)],
                if ok && write { 42 } else { 0 }
            );
            // A signal retry can compile the faulting instruction in tier one.
            assert_eq!(
                v.compiled,
                1 + u64::from(v.tier2.as_ref().is_some_and(|flow| flow.is_eager()))
            );
        }
    }
}

#[test]
fn adjacent_file_views_read_contiguous_bytes() {
    let mut v = vm(&[0x48, 0x8b, 0x03, 0xc3]);
    let start = 0x6_4000_0000;
    for n in 0..2 {
        let p = map(&mut v.image, start + n * 4096, 4096, 2);
        v.image.mem[p..p + 4096].fill(10 + n as u8);
    }
    for addr in [start + 4096, start + 4096 - 4] {
        v.cpu.gpr[3] = addr;
        assert_eq!(v.run(), v.image.read64(addr));
    }
}

#[test]
fn sparse_window_bounds_and_permissions() {
    for (prot, ok) in [(4, true), (2, false), (0x20, false)] {
        let mut v = vm(&[0x48, 0x89, 0x03, 0x48, 0x8b, 0x03, 0xc3]);
        map(&mut v.image, 0x180000000, 4096, prot);
        v.cpu.gpr[3] = 0x180000000;
        v.cpu.gpr[0] = 0x1234;
        if ok {
            assert_eq!(v.run(), Ok(0x1234))
        } else {
            assert!(v.run().is_err())
        }
    }
}

#[test]
fn instruction_pointer_and_writes_match_when_blocks_are_merged() {
    for split in [false, true] {
        let mut v = vm(&[0x50, 0x50, 0x5b, 0x58, 0x48, 0x8b, 0x00, 0xc3]);
        v.split_stores = split;
        assert!(v.run().unwrap_err().contains("memory"));
        assert_eq!(v.steps, 4);
        assert_eq!(v.ip, v.image.entry + 4);
        assert_eq!(v.cpu.gpr[4], v.image.stack)
    }
}

#[test]
fn forward_rep_copy_observes_overlapping_stores() {
    let mut v = vm(&[0xb9, 9, 0, 0, 0, 0xf3, 0xa4, 0xc3]);
    let a = v.image.gs + 0x500;
    v.cpu.gpr[6] = a;
    v.cpu.gpr[7] = a + 1;
    v.image.put64(a, 0x42).unwrap();
    v.run().unwrap();
    assert_eq!(v.image.read64(a), Ok(0x4242424242424242));
    assert_eq!(v.cpu.gpr[1], 0);
    assert_eq!(v.cpu.gpr[7], a + 10)
}

#[test]
fn wide_stores_validate_the_complete_span_and_alignment() {
    let code = [
        0xc5, 0xfd, 0xe7, 0x0b, 0x0f, 0xae, 0xf8, 0xc5, 0xfe, 0x6f, 0x13, 0xc5, 0xfe, 0x7f, 0x53,
        0x21, 0xc3,
    ];
    let mut v = vm(&code);
    let base = v.image.gs + 0x400;
    v.cpu.gpr[3] = base;
    v.cpu.ymm[1] = [0x1234, 0x81838486, 0x55cc, 0xf0f0];
    v.run().unwrap();
    assert_eq!(v.cpu.ymm[2], v.cpu.ymm[1]);
    for i in 0..4 {
        assert_eq!(
            v.image.read64(base + 33 + i * 8).unwrap(),
            v.cpu.ymm[1][i as usize]
        );
    }
    let mut v = vm(&code);
    v.cpu.gpr[3] = base + 1;
    v.cpu.ymm[1] = [u64::MAX; 4];
    assert!(v.run().is_err());
    assert_eq!(v.image.read64(base + 1), Ok(0));
}

#[test]
fn x87_control_and_vector_extract_round_trip() {
    let mut v = vm(&[
        0xd9, 0x3b, 0xd9, 0x6b, 2, 0xd9, 0x7b, 4, 0x66, 0x0f, 0xc5, 0xc0, 6, 0xc3,
    ]);
    let base = v.image.gs + 0x400;
    v.cpu.gpr[3] = base;
    v.cpu.ymm[0][1] = 0x7fee_3456_fedc_ba98;
    v.image.put64(base, 0x077f0000).unwrap();
    assert_eq!(v.run(), Ok(0x3456));
    assert_eq!(v.image.read64(base), Ok(0x077f_077f_027f));
    assert_eq!(v.cpu.x87_control, 0x077f);
}

#[test]
fn packed_float_masks_select_only_sign_bits() {
    let lanes = [
        0x8000_0000_7fff_ffff,
        0x7fff_ffff_8000_0000,
        u64::MAX,
        0x8000_0000_0000_0000,
    ];
    for (code, mask) in [
        (&[0x0f, 0x50, 0xc0, 0xc3][..], 6),
        (&[0xc5, 0xfc, 0x50, 0xc0, 0xc3], 0xb6),
        (&[0xc5, 0xfd, 0x50, 0xc0, 0xc3], 13),
    ] {
        let mut v = vm(code);
        v.cpu.ymm[0] = lanes;
        assert_eq!(v.run(), Ok(mask))
    }
}

#[test]
fn sign_masks_and_shuffle_are_lane_ordered() {
    let mut v = vm(&[0x66, 0x0f, 0xd7, 0xc0, 0x0f, 0xc6, 0xc9, 0xd2, 0xc3]);
    v.cpu.ymm[0] = [0x80_00_00_80_00_00_00_80, 0x00_00_80_00_80_00_00_00, 0, 0];
    v.cpu.ymm[1] = [2 << 32 | 1, 4 << 32 | 3, 0, 0];
    assert_eq!(v.run(), Ok(0x2891));
    assert_eq!(v.cpu.ymm[1], [1 << 32 | 3, 4 << 32 | 2, 0, 0])
}

#[test]
fn high_byte_and_bit_registers() {
    let mut v = vm(&[0xb4, 0x89, 0x0f, 0xba, 0xf0, 0x0f, 0x0f, 0x92, 0xc0, 0xc3]);
    assert_eq!(v.run(), Ok(0x901))
}

#[test]
fn callbacks_run_before_entry() {
    let mut file = pe(&[0x48, 0x89, 0xd3, 0xc3, 0x48, 0x89, 0xd8, 0xc3]);
    file[0x98 + 16..0x98 + 20].copy_from_slice(&0x1004u32.to_le_bytes());
    file[0x98 + 112 + 72..0x98 + 112 + 76].copy_from_slice(&0x1040u32.to_le_bytes());
    for (off, val) in [
        (0x50, BASE + 0x1100),
        (0x58, BASE + 0x1080),
        (0x80, BASE + 0x1000),
    ] {
        file[512 + off..520 + off].copy_from_slice(&val.to_le_bytes())
    }
    let mut v = Vm::new(Image::parse(&file).unwrap());
    assert_eq!(v.run(), Ok(1));
}

#[test]
fn scalar_min_and_unordered_compare() {
    let mut v = vm(&[
        0xf2, 0x0f, 0x5d, 0xc1, 0x66, 0x0f, 0x2e, 0xd1, 0x0f, 0x9a, 0xc0, 0xc3,
    ]);
    v.cpu.ymm[0][0] = 9.0f64.to_bits();
    v.cpu.ymm[1][0] = 2.0f64.to_bits();
    v.cpu.ymm[2][0] = f64::NAN.to_bits();
    assert_eq!(v.run(), Ok(1));
    assert_eq!(v.cpu.ymm[0][0], 2.0f64.to_bits())
}

#[test]
fn empty_crt_copy_ignores_null_source() {
    let mut v = vm(&[0x48, 0xb8, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xe0]);
    v.image
        .imports
        .insert(crate::pe::IMPORTS, "vcruntime140.dll!memmove".into());
    v.cpu.gpr[8] = 0;
    assert_eq!(v.run(), Ok(0));
    v.cpu.gpr[8] = 1;
    assert!(v.run().unwrap_err().contains("guest memory"));
}

#[test]
fn widening_and_narrowing_floats_follow_vector_width() {
    let mut v = vm(&[
        0x0f, 0x5a, 0xd8, 0xc5, 0xfc, 0x5a, 0xc8, 0xc5, 0xfd, 0x5a, 0xd1, 0xc3,
    ]);
    let input = [0.5f32, -1.0, 4.25, -0.0];
    let expected = input.map(|f| (f as f64).to_bits());
    let bits = input.map(|f| f.to_bits() as u64);
    v.cpu.ymm[0] = [bits[0] | bits[1] << 32, bits[2] | bits[3] << 32, 0, 0];
    v.cpu.ymm[2] = [1; 4];
    v.cpu.ymm[3] = [9; 4];
    v.run().unwrap();
    assert_eq!(v.cpu.ymm[1], expected);
    assert_eq!(v.cpu.ymm[2], v.cpu.ymm[0]);
    assert_eq!(v.cpu.ymm[3], [expected[0], expected[1], 9, 9]);
}

#[test]
fn adjacent_translations_share_pages_only_when_enabled() {
    for packed in [false, true] {
        let mut v = vm(&[
            0xb9, 10, 0, 0, 0, 0x31, 0xc0, 0x01, 0xc8, 0xff, 0xc9, 0x75, 0xfa, 0xc3,
        ]);
        v.pages.pack = packed;
        assert_eq!(v.run(), Ok(55));
        assert!(v.compiled > 1);
        assert_eq!(v.pages.mappings, if packed { 1 } else { v.compiled });
    }
}

#[test]
fn pe_exports_by_name_and_ordinal() {
    let mut file = pe(&[0xc3]);
    let mut put = |at: usize, value: u32| file[at..at + 4].copy_from_slice(&value.to_le_bytes());
    put(0x98 + 112, 0x1040);
    put(0x98 + 116, 0x70);
    let start = 512 + 64;
    for (index, v) in [7, 2, 1, 0x1070, 0x1078, 0x107c].into_iter().enumerate() {
        put(start + 16 + 4 * index, v);
    }
    put(512 + 0x74, 0x1000);
    put(512 + 0x78, 0x1080);
    put(512 + 0x7c, 1);
    file[512 + 0x80..512 + 0x84].copy_from_slice(b"test");
    let mut img = Image::parse(&file).unwrap();
    assert_eq!(img.export("test"), Ok(Some(BASE + 4096)));
    assert_eq!(img.export("#8"), Ok(Some(BASE + 4096)));
    for miss in ["#0", "#7", "#9", "TEST", "tess", "test2"] {
        assert_eq!(img.export(miss), Ok(None));
    }
    img.mem[0x1074..0x1078].copy_from_slice(&0x1080u32.to_le_bytes());
    assert!(img.export("test").unwrap_err().contains("forwarded"));
    img.mem[0x1074..0x1078].fill(255);
    assert!(img.export("#8").is_err());
}

#[test]
fn unpack_bytes_and_words_respects_half_and_lane() {
    for (op, width, high) in [
        (0x60u8, 1, false),
        (0x68, 1, true),
        (0x61, 2, false),
        (0x69, 2, true),
    ] {
        let mut v = vm(&[0x66, 0x0f, op, 0xc1, 0xc3]);
        v.cpu.ymm[0] = [0x0706050403020100, 0x0f0e0d0c0b0a0908, 7, 9];
        v.cpu.ymm[1] = [0x1716151413121110, 0x1f1e1d1c1b1a1918, 0, 0];
        v.run().unwrap();
        let mut expected = [0u8; 16];
        for (i, byte) in expected.iter_mut().enumerate() {
            *byte = (8 * usize::from(high)
                + i / (2 * width) * width
                + (i / width % 2) * 16
                + i % width) as u8;
        }
        assert_eq!(
            &v.cpu.ymm[0][..2],
            &[
                u64::from_le_bytes(expected[..8].try_into().unwrap()),
                u64::from_le_bytes(expected[8..].try_into().unwrap())
            ]
        );
        assert_eq!(&v.cpu.ymm[0][2..], &[7, 9]);
    }
}

#[test]
fn exchange_pair_validates_both_words_and_returns_old_value() {
    for (lo, hi, ok) in [(7, 9, true), (7, 10, false), (8, 9, false)] {
        let mut v = vm(&[
            0xba, 9, 0, 0, 0, 0xb9, 17, 0, 0, 0, 0xf0, 0x48, 0x0f, 0xc7, 0x0e, 0xc3,
        ]);
        let p = v.image.gs + 0x1000;
        v.cpu.gpr[0] = 7;
        v.cpu.gpr[3] = 13;
        v.cpu.gpr[6] = p;
        v.image.put64(p, lo).unwrap();
        v.image.put64(p + 8, hi).unwrap();
        assert_eq!(v.run(), Ok(lo));
        assert_eq!(v.cpu.gpr[2], hi);
        assert_eq!(v.cpu.nzcv & (1 << 30) != 0, ok);
        assert_eq!(v.image.read64(p), Ok(if ok { 13 } else { lo }));
        assert_eq!(v.image.read64(p + 8), Ok(if ok { 17 } else { hi }));
    }
}

#[test]
fn locked_dword_alu_writes_only_the_low_word() {
    for (op, expected) in [(3, 15u64), (0xb, 15), (0x23, 0), (0x2b, 3), (0x33, 15)] {
        let mut v = vm(&[0xf0, 0x83, op, 6, 0xc3]);
        let p = v.image.gs + 0x1000;
        v.cpu.gpr[3] = p;
        v.image.put64(p, 0x100000009).unwrap();
        v.run().unwrap();
        assert_eq!(v.image.read64(p), Ok(0x100000000 | expected));
        assert_eq!(v.cpu.nzcv & (1 << 30) != 0, expected == 0);
    }
}

#[test]
fn reciprocal_sqrt_lane_order_and_signed_zero() {
    let mut v = vm(&[0x0f, 0x52, 0xc1, 0xc3]);
    v.cpu.ymm[1] = [0x408000003f800000, 0x8000000000000000, 0, 0];
    v.run().unwrap();
    assert_eq!(v.cpu.ymm[0], [0x3f0000003f800000, 0xff8000007f800000, 0, 0]);
}

#[test]
fn shuffle_packed_words() {
    for (prefix, base) in [(0xf2, 0), (0xf3, 4)] {
        for mask in [0, 0xff, 0x1b, 0xb2, 0xe4] {
            let mut v = vm(&[prefix, 0x0f, 0x70, 0xc8, mask, 0xc3]);
            let values = [1_u16, 2, 3, 4, 5, 6, 7, 8];
            v.cpu.ymm[0] = [0x0004000300020001, 0x0008000700060005, 0, 0];
            let mut expected = values;
            for j in 0..4 {
                expected[base + j] = values[base + ((mask >> (j * 2)) & 3) as usize];
            }
            v.run().unwrap();
            for (j, item) in expected.iter().enumerate() {
                assert_eq!((v.cpu.ymm[1][j / 4] >> (16 * (j % 4))) as u16, *item);
            }
        }
    }
}

#[test]
fn byte_reversal_and_big_endian_memory() {
    for (code, expected) in [
        (
            &[0x49, 0x0f, 0xc8, 0x4c, 0x89, 0xc0, 0xc3][..],
            0x0807060504030201,
        ),
        (&[0x41, 0x0f, 0xc8, 0x4c, 0x89, 0xc0, 0xc3], 0x08070605),
        (
            &[0x4c, 0x0f, 0x38, 0xf1, 0x03, 0x48, 0x8b, 0x03, 0xc3],
            0x0807060504030201,
        ),
        (
            &[0x4c, 0x89, 0x03, 0x0f, 0x38, 0xf0, 0x03, 0xc3],
            0x08070605,
        ),
    ] {
        let mut v = vm(code);
        v.cpu.gpr[3] = v.image.stack - 72;
        v.cpu.gpr[8] = 0x0102030405060708;
        assert_eq!(v.run(), Ok(expected));
    }
}

#[test]
fn signed_division_uses_edx_eax_and_detects_overflow() {
    for (n, d) in [
        (-17i64, 3i32),
        (17, -3),
        (-17, -3),
        (0, 1),
        (1, 0),
        (i32::MIN as i64, -1),
        (i64::MIN, -1),
        (0x1_0000_0001, 7),
    ] {
        let mut v = vm(&[0x4c, 0x89, 0xc2, 0xf7, 0x3b, 0xc3]);
        v.cpu.gpr[0] = n as u64;
        v.cpu.gpr[8] = (n >> 32) as u64;
        v.cpu.gpr[3] = v.image.stack - 24;
        v.image.put64(v.cpu.gpr[3], d as u64).unwrap();
        let result = v.run();
        if let Some(q) = n.checked_div(d as i64).and_then(|x| i32::try_from(x).ok()) {
            assert_eq!(result, Ok(q as u32 as u64));
            assert_eq!(v.cpu.gpr[2], (n % d as i64) as u32 as u64);
        } else {
            assert!(result.unwrap_err().contains("division"));
        }
    }
}

#[test]
fn convert_scalar_from_memory_to_signed_integer() {
    for x in [
        -3.75,
        1.5,
        2.5,
        128.2,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        2147483648.0,
        (1u64 << 63) as f64,
    ] {
        for wide in [false, true] {
            let mut v = vm(if wide {
                &[0xf2, 0x48, 0x0f, 0x2c, 0x03, 0xc3]
            } else {
                &[0xf2, 0x0f, 0x2c, 0x03, 0xc3]
            });
            v.cpu.gpr[3] = v.image.stack - 32;
            v.image.put64(v.cpu.gpr[3], x.to_bits()).unwrap();
            let n = if wide { 1u64 << 63 } else { 1u64 << 31 };
            let expected = if !x.is_finite() || x >= n as f64 || x < -(n as f64) {
                n
            } else if wide {
                x as i64 as u64
            } else {
                x as i32 as u32 as u64
            };
            assert_eq!(v.run(), Ok(expected));
        }
    }
}

#[test]
fn guest_rounding_mode_is_local_to_the_cpu() {
    for (mode, rounded) in [(0x3f80, 1), (0x5f80, 2), (0x7f80, 1), (0x1f80, 2)] {
        let mut v = vm(&[
            0x0f, 0xae, 0x13, 0xf2, 0x0f, 0x2d, 0x43, 8, 0x0f, 0xae, 0x5b, 16, 0xc3,
        ]);
        let data = v.image.stack - 96;
        v.cpu.gpr[3] = data;
        v.image.put64(data, mode).unwrap();
        v.image.put64(data + 8, 1.75f64.to_bits()).unwrap();
        assert_eq!(v.run(), Ok(rounded));
        assert_eq!(v.image.read64(data + 16).unwrap(), mode);
        assert_eq!(v.cpu.mxcsr, mode);
    }
}

#[test]
fn packed_integer_shifts_saturate_counts_and_preserve_legacy_upper_lanes() {
    for (code, low) in [
        ([0x66, 0x0f, 0x72, 0xe0, 39], 0xffff_ffff_0000_0000),
        ([0x66, 0x0f, 0x71, 0xf0, 4], 0x0000_1230_4560_7890),
        ([0x66, 0x0f, 0x73, 0xf0, 64], 0),
    ] {
        let mut v = vm(&[code[0], code[1], code[2], code[3], code[4], 0xc3]);
        v.cpu.ymm[0] = [0x8000_0123_0456_0789, 0, 17, 19];
        v.run().unwrap();
        assert_eq!(v.cpu.ymm[0], [low, 0, 17, 19]);
    }
    let mut v = vm(&[0xc5, 0xed, 0x72, 0xd0, 5, 0xc3]);
    v.cpu.ymm[0] = [0x80000000_00000020, 0, 32, 128];
    v.run().unwrap();
    assert_eq!(v.cpu.ymm[2], [0x04000000_00000001, 0, 1, 4]);
}
#[test]
fn packed_products_horizontal_sum_and_scalar_merge() {
    let mut v = vm(&[0x66, 0x0f, 0xf4, 0xc1, 0x66, 0x0f, 0xd4, 0xc1, 0xc3]);
    v.cpu.ymm[0] = [0xdeadbeef_ffffffff, 0xcccccccc_00000005, 7, 8];
    v.cpu.ymm[1] = [3, 11, 0, 0];
    v.run().unwrap();
    assert_eq!(v.cpu.ymm[0], [3 << 32, 66, 7, 8]);
    let mut v = vm(&[0xc5, 0xfa, 0x58, 0xd1, 0xf2, 0x0f, 0x7c, 0xc1, 0xc3]);
    let pair = |x: f32, y: f32| x.to_bits() as u64 | ((y.to_bits() as u64) << 32);
    v.cpu.ymm[0] = [pair(1., 2.), pair(3., 4.), 7, 8];
    v.cpu.ymm[1] = [pair(5., 6.), pair(7., 8.), 0, 0];
    v.cpu.ymm[2] = [u64::MAX; 4];
    v.run().unwrap();
    assert_eq!(v.cpu.ymm[0], [pair(3., 7.), pair(11., 15.), 7, 8]);
    assert_eq!(v.cpu.ymm[2], [pair(6., 2.), pair(3., 4.), 0, 0]);
}

#[test]
fn packed_double_conversion_matches_x86_indefinite_and_upper_lanes() {
    let mut legacy = vm(&[0x66, 0x0f, 0xe6, 0xc2, 0xc3]);
    legacy.cpu.ymm[2] = [(-3.75f64).to_bits(), 5.99f64.to_bits(), 17, 19];
    legacy.cpu.ymm[0] = [7, 11, 23, 29];
    legacy.run().unwrap();
    assert_eq!(legacy.cpu.ymm[0], [0x0000_0005_ffff_fffd, 0, 23, 29]);
    let mut wide = vm(&[0xc5, 0xfd, 0xe6, 0xc0, 0xc3]);
    wide.cpu.ymm[0] = [
        f64::NAN.to_bits(),
        f64::NEG_INFINITY.to_bits(),
        2147483647.99f64.to_bits(),
        2147483648f64.to_bits(),
    ];
    wide.run().unwrap();
    assert_eq!(
        wide.cpu.ymm[0],
        [0x8000_0000_8000_0000, 0x8000_0000_7fff_ffff, 0, 0]
    );
}

#[test]
fn packed_conversions_agree_with_scalar_reference_in_all_rounding_modes() {
    let samples = [
        0.0,
        -0.0,
        1.5,
        2.5,
        -1.5,
        -2.5,
        0.25,
        -0.75,
        f64::NAN,
        f64::from_bits(0xfff0_0000_0000_0001),
        f64::INFINITY,
        f64::NEG_INFINITY,
        2147483647.0,
        2147483647.49,
        2147483647.5,
        2147483648.0,
        -2147483648.0,
        -2147483648.75,
        -2147483649.0,
        2147483520.0,
        1.0e30,
        -1.0e30,
        0.4999999999999,
        -0.500000000001,
    ];
    for (code, double, round, wide) in [
        ([0x66, 0x0f, 0xe6, 0xc2], true, false, false),
        ([0xf2, 0x0f, 0xe6, 0xc2], true, true, false),
        ([0xc5, 0xf9, 0xe6, 0x03], true, false, false),
        ([0xc5, 0xfb, 0xe6, 0xc2], true, true, false),
        ([0xc5, 0xfd, 0xe6, 0xc2], true, false, true),
        ([0xc5, 0xff, 0xe6, 0x03], true, true, true),
        ([0xf3, 0x0f, 0x5b, 0xc2], false, false, false),
        ([0x66, 0x0f, 0x5b, 0xc2], false, true, false),
        ([0xc5, 0xfa, 0x5b, 0xc2], false, false, false),
        ([0xc5, 0xf9, 0x5b, 0xc2], false, true, false),
        ([0xc5, 0xfe, 0x5b, 0xc2], false, false, true),
        ([0xc5, 0xfd, 0x5b, 0x03], false, true, true),
    ] {
        let mut v = vm(&[code[0], code[1], code[2], code[3], 0xc3]);
        let addr = v.image.stack - 113;
        v.cpu.gpr[3] = addr;
        let lanes = (if double { 2 } else { 4 }) * if wide { 2 } else { 1 };
        for mode in 0..4 {
            v.cpu.mxcsr = 0x1f80 | (mode << 13);
            for inputs in samples.chunks_exact(lanes) {
                let mut src = [0u64; 4];
                let mut expected = [0u64; 4];
                if code[0] != 0xc5 {
                    expected[2..].copy_from_slice(&[7, 9]);
                }
                for (k, &sample) in inputs.iter().enumerate() {
                    let x = if double {
                        src[k] = sample.to_bits();
                        sample
                    } else {
                        src[k / 2] |= ((sample as f32).to_bits() as u64) << (32 * (k % 2));
                        (sample as f32) as f64
                    };
                    let n = match (round, mode) {
                        (true, 0) => x.round_ties_even(),
                        (true, 1) => x.floor(),
                        (true, 2) => x.ceil(),
                        _ => x.trunc(),
                    };
                    let out = if (-2147483648.0..2147483648.0).contains(&n) {
                        n as i32
                    } else {
                        i32::MIN
                    };
                    expected[k / 2] |= (out as u32 as u64) << (32 * (k % 2));
                }
                v.cpu.ymm[0] = [3, 5, 7, 9];
                v.cpu.ymm[2] = src;
                for (k, n) in src.into_iter().enumerate() {
                    v.image.put64(addr + 8 * k as u64, n).unwrap();
                }
                v.run().unwrap();
                assert_eq!(v.cpu.ymm[0], expected, "{code:x?} mode={mode} {inputs:?}");
            }
        }
    }
}

#[test]
fn vex_conversions_widen_signed_lanes_and_merge_scalar_inputs() {
    let mut v = vm(&[0xc5, 0xfe, 0xe6, 0xc0, 0xc3]);
    v.cpu.ymm[0] = [0x8000_0000_ffff_ffff, 0x7fff_ffff_0000_002a, 1, 2];
    v.run().unwrap();
    assert_eq!(
        v.cpu.ymm[0],
        [-1.0, -2147483648.0, 42.0, 2147483647.0].map(f64::to_bits)
    );
    for (code, input, expected) in [
        (
            &[0xc5, 0xf2, 0x5a, 0xc2, 0xc3][..],
            2.5f32.to_bits() as u64,
            2.5f64.to_bits(),
        ),
        (
            &[0xc5, 0xf3, 0x5a, 0x03, 0xc3],
            (-1.5f64).to_bits(),
            0x1122_3344_bfc0_0000,
        ),
        (
            &[0xc4, 0xe1, 0xf3, 0x2a, 0xc0, 0xc3],
            (-12345678901i64) as u64,
            (-12345678901f64).to_bits(),
        ),
        (
            &[0xc5, 0xf2, 0x2a, 0xc0, 0xc3],
            u32::MAX as u64,
            0x1122_3344_bf80_0000,
        ),
    ] {
        let mut v = vm(code);
        v.cpu.gpr[0] = input;
        v.cpu.gpr[3] = v.image.stack - 64;
        v.image.put64(v.cpu.gpr[3], input).unwrap();
        v.cpu.ymm[0] = [2, 3, 5, 7];
        v.cpu.ymm[1] = [0x1122_3344_5566_7788, 17, 19, 23];
        v.cpu.ymm[2][0] = input;
        v.run().unwrap();
        assert_eq!(v.cpu.ymm[0], [expected, 17, 0, 0], "{code:x?}");
    }
}

#[test]
fn implicit_string_search_tracks_terminators_polarity_and_block_edges() {
    fn lanes(bytes: &[u8]) -> [u64; 4] {
        let mut block = [0u8; 16];
        block[..bytes.len()].copy_from_slice(bytes);
        [
            u64::from_le_bytes(block[..8].try_into().unwrap()),
            u64::from_le_bytes(block[8..].try_into().unwrap()),
            0,
            0,
        ]
    }
    for (mode, a, b, expected, flags) in [
        (0x0d, &b"a\0b\0"[..], &b"x\0a\0b\0"[..], 1, 12),
        (0x0d, b"a\0b\0", b"x\0a\0", 8, 14),
        (0x0c, b"abc", b"123456789012345a", 15, 8),
        (0x0c, b"abc", b"12345678901234ax", 16, 10),
        (0x4c, b"ab", b"abxab", 3, 13),
        (0x0c, b"", b"", 0, 13),
        (0x18, b"abc", b"abc", 16, 14),
        (0x18, b"abc", b"abd", 2, 12),
        (0x34, b"09", b"7x", 1, 12),
        (0x06, b"\x80\x7f", b"\xff", 0, 13),
        (0x04, b"\x80\x7f", b"\xff", 16, 14),
    ] {
        let mut v = vm(&[0x66, 0x0f, 0x3a, 0x63, 0xd0, mode, 0x89, 0xc8, 0xc3]);
        v.cpu.ymm[2] = lanes(a);
        v.cpu.ymm[0] = lanes(b);
        assert_eq!(v.run(), Ok(expected), "mode={mode:x} {a:?} {b:?}");
        assert_eq!(v.cpu.nzcv >> 28, flags, "mode={mode:x}");
    }
}
