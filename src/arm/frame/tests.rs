use crate::tests::vm;

const BASE: u64 = 0x6_0000_0000;

#[test]
fn pop_memory_uses_the_incremented_stack_and_keeps_flags() {
    for split in [false, true] {
        for (prefix, width) in [(&[][..], 8u64), (&[0x66][..], 2)] {
            for (address, index, displacement) in [
                (&[0x04, 0x24][..], 0, 0),
                (&[0x44, 0x74, 0xf0][..], 14, -16),
                (&[0x44, 0x24, 0xf8][..], 0, -8),
            ] {
                let code = [
                    &[0x48, 0x89, 0xdc][..],
                    prefix,
                    &[0x8f],
                    address,
                    &[0x48, 0x89, 0xe0, 0x48, 0x89, 0xfc, 0xc3],
                ]
                .concat();
                let mut v = vm(&code);
                v.split_stores = split;
                let start = mapping(&mut v, BASE, 4);
                let stack = BASE + 257;
                let addr = (stack + width + index * 2).wrapping_add_signed(displacement);
                v.cpu.gpr[6] = index;
                v.cpu.gpr[3] = stack;
                v.cpu.gpr[7] = v.image.stack;
                v.cpu.set_flags(0xcd5);
                let flags = v.cpu.flags();
                let mut expected = v.image.mem[start..start + 4096].to_vec();
                expected.copy_within(257..257 + width as usize, (addr - BASE) as usize);
                assert_eq!(v.run(), Ok(stack + width));
                assert_eq!(&v.image.mem[start..start + 4096], expected);
                assert_eq!(v.cpu.flags(), flags);
            }
        }
    }
}

#[test]
fn pop_word_sp_merges_with_the_incremented_stack_address() {
    let mut v = vm(&[
        0x48, 0x89, 0xdc, 0x66, 0x5c, 0x48, 0x89, 0xe0, 0x48, 0x89, 0xfc, 0xc3,
    ]);
    let offset = mapping(&mut v, BASE + 0xf000, 4);
    v.image.mem[offset + 4094..offset + 4096].copy_from_slice(&0x1234u16.to_le_bytes());
    v.cpu.gpr[3] = BASE + 0xfffe;
    v.cpu.gpr[7] = v.image.stack;
    assert_eq!(v.run(), Ok(BASE + 0x11234));
}

#[test]
fn pop_memory_wraps_esp_before_applying_the_segment_base() {
    let mut v = vm(&[
        0x48, 0x89, 0xdc, 0x65, 0x67, 0x8f, 0x44, 0x24, 0xf8, 0x48, 0x89, 0xfc, 0xc3,
    ]);
    let offset = mapping(&mut v, BASE, 4);
    v.cpu.gpr[3] = BASE + 128;
    v.cpu.gpr[7] = v.image.stack;
    let data = v.image.mem[offset + 128..offset + 136].to_vec();
    assert_eq!(v.run(), Ok(0));
    let target = v.image.offset(v.image.gs + 128, 8).unwrap();
    assert_eq!(&v.image.mem[target..target + 8], data);
}

#[test]
fn pop_memory_fault_does_not_consume_the_stack() {
    for prefix in [&[][..], &[0x66][..]] {
        for fail_read in [false, true] {
            let mut v = vm(&[&[0x48, 0x89, 0xdc][..], prefix, &[0x8f, 0x06, 0xc3]].concat());
            let base = crate::arm::TEST_PAGE;
            let offset = mapping(&mut v, base, if fail_read { 4 } else { 2 });
            let expected = v.image.mem[offset..offset + 4096].to_vec();
            let stack = if fail_read {
                base + 4095
            } else {
                v.image.stack
            };
            v.cpu.gpr[3] = stack;
            v.cpu.gpr[6] = base + 8;
            assert!(v.run().unwrap_err().contains("memory access"));
            assert_eq!(v.ip, v.image.entry + 3);
            assert_eq!(v.cpu.fault, if fail_read { stack } else { base + 8 });
            assert_eq!(v.cpu.gpr[4], stack);
            assert_eq!(&v.image.mem[offset..offset + 4096], expected);
        }
    }
}

#[test]
fn word_stack_preserves_registers_and_sign_extends_the_short_immediate() {
    for (push, low) in [
        (&[0x66, 0x68, 0xef, 0xbe][..], 0xbeef),
        (&[0x66, 0x6a, 0x80][..], 0xff80),
        (&[0x66, 0x53][..], 0x1234),
        (&[0x66, 0xff, 0x36][..], 0x5678),
    ] {
        for pop in [&[0x66, 0x58][..], &[0x66, 0x8f, 0xc0][..]] {
            let mut v = vm(&[push, pop, &[0xc3]].concat());
            v.cpu.gpr[0] = 0x7edc_ba98_7654_3210;
            v.cpu.gpr[6] = v.image.stack - 64;
            v.cpu.gpr[3] = 0x9876_1234;
            v.image.put64(v.cpu.gpr[6], 0x1234_5678).unwrap();
            assert_eq!(v.run(), Ok(0x7edc_ba98_7654_0000 | low));
            assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
        }
    }
}

#[test]
fn word_pop_flags_retains_the_high_id_bit() {
    for id in [0, 1 << 21] {
        for value in [0, 1, 0x8d5, 0xfed7] {
            let mut v = vm(&[0x66, 0x53, 0x66, 0x9d, 0x66, 0x9c, 0x66, 0x58, 0xc3]);
            v.cpu.gpr[3] = value;
            v.cpu.set_flags(id | 0x400);
            let expected = (value & 0x4cd5) | 0x202;
            assert_eq!(v.run(), Ok(expected));
            assert_eq!(v.cpu.flags(), id | expected);
            assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
        }
    }
}

#[test]
fn return_stack_adjustment_accepts_the_largest_immediate() {
    for extra in [0u16, 4087, 4088, 65535] {
        let mut v = vm(&[0xc2, extra as u8, (extra >> 8) as u8]);
        assert_eq!(v.run(), Ok(0));
        assert_eq!(v.cpu.gpr[4], v.image.stack + 8 + u64::from(extra));
    }
}

fn enter(width: usize, allocate: u16, level: u8) -> Vec<u8> {
    let mut code = vec![0x48, 0x89, 0xdc]; // mov rsp,rbx
    if width == 2 {
        code.push(0x66)
    }
    code.push(0xc8);
    code.extend(allocate.to_le_bytes());
    code.extend([
        level, 0x49, 0x89, 0xe0, 0x49, 0x89, 0xe9, 0x48, 0x89, 0xfc, 0xc3,
    ]);
    code
}

fn mapping(v: &mut crate::vm::Vm<'_>, start: u64, protection: u64) -> usize {
    let offset = crate::arm::test_region(&mut v.image, start, 4096, protection, 0);
    for (i, byte) in v.image.mem[offset..].iter_mut().enumerate() {
        *byte = (i * 137) as u8;
    }
    offset
}

#[test]
fn enter_copies_displays_in_order_and_masks_level() {
    for width in [2usize, 8] {
        for (level, allocate, delta) in [
            (0, 0, -512i32),
            (1, 9, -512),
            (2, 17, 128),
            (0x23, 0, 0),
            (31, 19, 1),
            (255, 0, 0),
            (32, 12, 0),
        ]
        .into_iter()
        .chain((0..32).map(|level| (level, 13, -511)))
        {
            for split in [false, true] {
                let mut v = vm(&enter(width, allocate, level));
                v.split_stores = split;
                let offset = mapping(&mut v, BASE, 4);
                let mut bytes = v.image.mem[offset..].to_vec();
                let mut sp = 2049usize;
                let bp = sp.checked_add_signed(delta as isize).unwrap();
                let old_bp = BASE + bp as u64;
                for r in 3..16 {
                    v.cpu.gpr[r] = 0x1234_5678_abcd_0000 + r as u64;
                }
                v.cpu.gpr[3] = BASE + sp as u64;
                v.cpu.gpr[5] = old_bp;
                v.cpu.gpr[7] = v.image.stack;
                v.cpu.set_flags(0xed5);
                let flags = v.cpu.flags();
                let mut regs = v.cpu.gpr;
                let frame = v.cpu.gpr[3] - width as u64;
                for k in 0..=usize::from(level & 31) {
                    sp -= width;
                    if k == 0 {
                        bytes[sp..sp + width].copy_from_slice(&old_bp.to_le_bytes()[..width]);
                    } else if k == usize::from(level & 31) {
                        bytes[sp..sp + width].copy_from_slice(&frame.to_le_bytes()[..width]);
                    } else {
                        let from = bp - k * width;
                        bytes.copy_within(from..from + width, sp);
                    }
                }
                regs[4] = v.image.stack + 8;
                regs[5] = frame;
                regs[8] = BASE + sp as u64 - u64::from(allocate);
                regs[9] = frame;
                assert_eq!(v.run(), Ok(0), "{width} {level} {split}");
                assert_eq!(v.cpu.flags(), flags);
                assert_eq!(v.cpu.gpr, regs);
                assert_eq!(&v.image.mem[offset..offset + 4096], bytes);
            }
        }
    }
}

#[test]
fn word_frames_preserve_the_high_bits_of_rbp() {
    let mut v = vm(&enter(2, 65535, 0));
    v.cpu.gpr[3] = v.image.stack;
    v.cpu.gpr[7] = v.image.stack;
    v.cpu.gpr[5] = 0x1122334455667777;
    assert_eq!(v.run(), Ok(0));
    assert_eq!(
        v.cpu.gpr[5],
        0x1122334455660000 | ((v.image.stack - 2) & 0xffff)
    );
    assert_eq!(v.cpu.gpr[8], v.image.stack - 65537);
    assert_eq!(v.image.read64(v.image.stack - 2).unwrap() as u16, 0x7777);
}

#[test]
fn enter_validates_late_reads_writes_and_final_stack_access_before_commit() {
    for width in [2usize, 8] {
        let w = width as u64;
        for (sp, bp, level, alloc, bad, prot) in [
            (256, w, 3, 0, BASE - w, 4),
            (w * 2, 512, 2, 0, BASE - w, 4),
            (256, 512, 0, 256, BASE - w, 4),
            (256, 512, 3, 256, BASE - 4 * w, 4),
            (256, 512, 1, 0, BASE + 256 - w, 2),
            (4096 + w - 1, 512, 0, 0, BASE + 4095, 4),
        ] {
            let mut v = vm(&enter(width, alloc, level));
            let base = if sp > 4096 {
                crate::arm::TEST_PAGE
            } else {
                BASE
            };
            let bad = base.wrapping_add(bad.wrapping_sub(BASE));
            let offset = mapping(&mut v, base, prot);
            let before = v.image.mem[offset..].to_vec();
            v.cpu.gpr[3] = base + sp;
            v.cpu.gpr[5] = base + bp;
            v.cpu.set_flags(0x8d5);
            let flags = v.cpu.flags();
            assert!(v.run().unwrap_err().contains("memory access"));
            assert_eq!(v.cpu.fault, bad);
            assert_eq!(v.cpu.gpr[4], base + sp);
            assert_eq!(v.cpu.gpr[5], base + bp);
            assert_eq!(v.ip, v.image.entry + 3);
            assert_eq!(v.cpu.flags(), flags);
            assert_eq!(&v.image.mem[offset..offset + 4096], before);
        }
    }
}

#[test]
fn leave_checks_operand_width_before_updating_either_pointer() {
    for width in [2usize, 8] {
        let mut code = vec![0x66, 0xc9, 0x49, 0x89, 0xe0, 0x48, 0x89, 0xfc, 0xc3];
        if width == 8 {
            code.remove(0);
        }
        for fail in [false, true] {
            let mut v = vm(&code);
            let base = crate::arm::TEST_PAGE;
            let offset = mapping(&mut v, base, 2);
            let bp = base + 4096 - width as u64 + u64::from(fail);
            v.cpu.gpr[5] = bp;
            v.cpu.gpr[7] = v.image.stack;
            v.cpu.set_flags(0xed5);
            let flags = v.cpu.flags();
            let value = 0x123456789abc7788u64;
            v.image.mem[offset + 4096 - width..offset + 4096]
                .copy_from_slice(&value.to_le_bytes()[..width]);
            if fail {
                assert!(v.run().unwrap_err().contains("memory access"));
                assert_eq!(
                    (v.cpu.fault, v.cpu.gpr[4], v.cpu.gpr[5]),
                    (bp, v.image.stack, bp)
                );
            } else {
                assert_eq!(v.run(), Ok(0));
                assert_eq!(v.cpu.gpr[8], base + 4096);
                assert_eq!(
                    v.cpu.gpr[5],
                    if width == 2 {
                        (base & !65535) + 0x7788
                    } else {
                        value
                    }
                );
            }
            assert_eq!(v.cpu.flags(), flags);
        }
    }
}

#[test]
fn first_push_to_executable_view_forces_retranslation_even_when_last_is_data() {
    for split in [false, true] {
        let mut v = vm(&[0xff, 0xe6]);
        v.split_stores = split;
        mapping(&mut v, BASE - 4096, 4);
        let off = mapping(&mut v, BASE, 0x40);
        let code = [
            0x48, 0x89, 0xdc, 0xc8, 0, 0, 1, 0xb8, 1, 0, 0, 0, 0x48, 0x89, 0xfc, 0xc3,
        ];
        v.image.mem[off..off + code.len()].copy_from_slice(&code);
        v.cpu.gpr[3] = BASE + 8;
        v.cpu.gpr[5] = 0xb900000000000000;
        v.cpu.gpr[6] = BASE;
        v.cpu.gpr[7] = v.image.stack;
        assert_eq!(v.run(), Ok(0));
        assert_eq!(v.cpu.gpr[1], 1);
    }
}

#[test]
fn ancestor_can_alias_an_earlier_push_through_a_read_only_view() {
    let alias = BASE + 0x10000;
    for width in [2usize, 8] {
        let mut v = vm(&enter(width, 31, 4));
        v.image
            .test_shared_views(&[(BASE, 0, 4096, 4), (alias, 0, 4096, 2)]);
        let offset = v.image.mem.offset(BASE);
        let old_bp = alias + 512;
        let new_bp = BASE + 512 - width as u64;
        v.cpu.gpr[3] = BASE + 512;
        v.cpu.gpr[5] = old_bp;
        v.cpu.gpr[7] = v.image.stack;
        assert_eq!(v.run(), Ok(0));
        let expected = if width == 2 { alias + 512 - 2 } else { new_bp };
        assert_eq!(v.cpu.gpr[5], expected);
        for n in 1..=5 {
            let start = offset + 512 - n * width;
            let value = if n == 5 { new_bp } else { old_bp };
            assert_eq!(
                &v.image.mem[start..start + width],
                &value.to_le_bytes()[..width]
            );
        }
    }
}

#[test]
fn restricted_page_blocks_writes_on_a_later_push() {
    let mut v = vm(&enter(8, 0, 1));
    mapping(&mut v, BASE - 4096, 2);
    let offset = mapping(&mut v, BASE, 4);
    let before = v.image.mem[offset..].to_vec();
    v.cpu.gpr[3] = BASE + 8;
    v.cpu.gpr[5] = BASE + 512;
    assert!(v.run().unwrap_err().contains("memory access"));
    assert_eq!(v.cpu.fault, BASE - 8);
    assert_eq!(v.cpu.gpr[4], BASE + 8);
    assert_eq!(&v.image.mem[offset..offset + 4096], before);
}
