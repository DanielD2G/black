use crate::{pe::Window, tests::vm};

#[test]
fn branch_forms_preserve_status_and_select_the_address_size() {
    for short in [false, true] {
        for op in 0xe0..=0xe3 {
            let mut code = vec![0x4c, 0x89, 0xc1];
            if short {
                code.push(0x67);
            }
            code.extend([op, 6, 0xb8, 1, 0, 0, 0, 0xc3, 0xb8, 2, 0, 0, 0, 0xc3]);
            let mut v = vm(&code);
            for c in [0u64, 1, 2, u64::MAX, 1 << 32, (1 << 32) + 1] {
                for z in [false, true] {
                    let mask = if short { u32::MAX as u64 } else { u64::MAX };
                    let result = if op == 0xe3 {
                        c
                    } else {
                        c.wrapping_sub(1) & mask
                    };
                    let taken = match op {
                        0xe0 => result != 0 && !z,
                        0xe1 => result != 0 && z,
                        0xe2 => result != 0,
                        _ => result & mask == 0,
                    };
                    v.cpu.gpr[8] = c;
                    v.cpu.set_flags(0xc95 | (u64::from(z) << 6));
                    let flags = v.cpu.flags();
                    assert_eq!(v.run().unwrap(), 1 + u64::from(taken), "{code:x?} c={c:x}");
                    assert_eq!(v.cpu.gpr[1], result);
                    assert_eq!(v.cpu.flags(), flags);
                }
            }
        }
    }
}

#[test]
fn loop_back_observes_budget_and_width() {
    for chain in [false, true] {
        for short in [false, true] {
            let mut code = vec![0x4c, 0x89, 0xc1, 0x48, 0xff, 0xc0];
            if short {
                code.push(0x67);
            }
            code.extend([0xe2, if short { 0xfa } else { 0xfb }, 0xc3]);
            let mut v = vm(&code);
            v.chain = chain;
            v.limit = 7;
            v.cpu.gpr[8] = 0x1_0000_0005;
            let result = v.run();
            if short {
                assert_eq!(result, Ok(5));
                assert_eq!(v.cpu.gpr[1], 0);
            } else {
                assert!(result.is_err());
                assert_eq!(v.cpu.gpr[0], 7);
                assert_eq!(v.cpu.gpr[1], 0xffff_fffe);
            }
        }
    }
}

#[test]
fn load_and_repeat_respect_direction_count_and_register_width() {
    for short in [false, true] {
        for reverse in [false, true] {
            for rep in [0, 0xf2, 0xf3] {
                for n in [1usize, 2, 4, 8] {
                    let mut code = vec![0x4c, 0x89, 0xc1, 0x65];
                    if short {
                        code.push(0x67);
                    }
                    if rep != 0 {
                        code.push(rep);
                    }
                    if n == 2 {
                        code.push(0x66);
                    }
                    if n == 8 {
                        code.push(0x48);
                    }
                    code.extend([if n == 1 { 0xac } else { 0xad }, 0xc3]);
                    let mut v = vm(&code);
                    let start = 0x501;
                    let p = v.image.offset(v.image.gs + start, 80).unwrap();
                    let bytes: [u8; 80] = std::array::from_fn(|j| (j as u8) ^ 0x93);
                    v.image.mem[p..p + 80].copy_from_slice(&bytes);
                    for count in [0, 1, 8] {
                        let times = if rep != 0 { count } else { 1 };
                        let ix = if reverse { 64 } else { 0 };
                        let at = |j: usize| if reverse { ix - j * n } else { ix + j * n };
                        let upper = if short { 0xabcd_0000_0000 } else { 0 };
                        v.cpu.gpr[0] = u64::MAX;
                        v.cpu.gpr[8] = count as u64 | upper;
                        v.cpu.gpr[6] = (start + ix as u64) | upper;
                        v.cpu.set_flags(0x8d5 | (u64::from(reverse) << 10));
                        let flags = v.cpu.flags();
                        let expected = if times != 0 {
                            let mut word = [if n < 4 { 0xff } else { 0 }; 8];
                            word[..n].copy_from_slice(&bytes[at(times - 1)..][..n]);
                            u64::from_le_bytes(word)
                        } else {
                            u64::MAX
                        };
                        assert_eq!(v.run(), Ok(expected), "{code:x?} count={count}");
                        assert_eq!(v.cpu.flags(), flags);
                        assert_eq!(
                            v.cpu.gpr[1],
                            if rep != 0 && times != 0 {
                                0
                            } else {
                                upper | count as u64
                            }
                        );
                        assert_eq!(
                            v.cpu.gpr[6],
                            start + at(times) as u64 + if times == 0 { upper } else { 0 }
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn repeat_stops_at_first_inaccessible_element_and_xlat_wraps() {
    let mut v = vm(&[0x4c, 0x89, 0xc1, 0xf3, 0xad, 0xc3]);
    let base = 0x5700_0000_0000;
    let offset = v.image.mem.len();
    v.image.mem.resize(offset + 4096, 0x13);
    v.image.windows.push(Window {
        start: base,
        size: 4096,
        offset,
        protection: 4,
    });
    v.cpu.gpr[6] = base + 4088;
    v.cpu.gpr[8] = 4;
    assert!(v.run().unwrap_err().contains("memory access"));
    assert_eq!(v.cpu.gpr[0], 0x13131313);
    assert_eq!(v.cpu.gpr[1], 2);
    assert_eq!(v.cpu.gpr[6], base + 4096);
    assert_eq!(v.cpu.fault, base + 4096);
    assert_eq!(v.ip, v.image.entry + 3);

    for short in [false, true] {
        let code = if short {
            &[0x67, 0x65, 0xd7, 0xc3][..]
        } else {
            &[0x65, 0xd7, 0xc3][..]
        };
        let mut v = vm(code);
        let p = v.image.offset(v.image.gs + 0x73, 1).unwrap();
        v.image.mem[p] = 0x9f;
        v.cpu.gpr[0] = 0x1234_fffe;
        v.cpu.gpr[3] = if short { 0xffff_ff75 } else { u64::MAX - 0x8a };
        assert_eq!(v.run(), Ok(0x1234_ff9f));
    }
}

fn stos_page(v: &mut crate::vm::Vm<'_>, start: u64, protection: u64) -> usize {
    let offset = v.image.mem.len();
    v.image.mem.resize(offset + 4096, 0xa5);
    v.image.windows.push(Window {
        start,
        size: 4096,
        offset,
        protection,
    });
    offset
}

#[test]
fn stos32_uses_flat_edi_and_preserves_the_accumulator_source_and_flags() {
    let value = 0x0123_4567_89ab_cdefu64;
    let upper = 0xabcd_0000_0000;
    let page = 0x8100_0000;
    for n in [1usize, 2, 4, 8] {
        for prefix in [0, 0xf2, 0xf3] {
            let mut code = vec![0x4c, 0x89, 0xc1, 0x65, 0x67];
            if prefix != 0 {
                code.push(prefix);
            }
            match n {
                2 => code.push(0x66),
                8 => code.push(0x48),
                _ => {}
            }
            code.extend([if n == 1 { 0xaa } else { 0xab }, 0xc3]);
            let mut v = vm(&code);
            let p = stos_page(&mut v, page, 4);
            for reverse in [false, true] {
                for count in [0, 1, 4] {
                    let writes = if prefix == 0 { 1 } else { count };
                    let mut expected = [0xa5; 80];
                    let mut next = 37;
                    for _ in 0..writes {
                        expected[next..next + n].copy_from_slice(&value.to_le_bytes()[..n]);
                        next = if reverse { next - n } else { next + n };
                    }
                    v.image.mem[p..p + 80].fill(0xa5);
                    v.cpu.gpr[0] = value;
                    v.cpu.gpr[6] = u64::MAX;
                    v.cpu.gpr[7] = upper | (page + 37);
                    v.cpu.gpr[8] = upper | count;
                    v.cpu.set_flags(0x8d5 | (u64::from(reverse) << 10));
                    let flags = v.cpu.flags();
                    assert_eq!(v.run(), Ok(value), "{code:x?} df={reverse} count={count}");
                    assert_eq!(v.cpu.gpr[1], if prefix == 0 { upper | count } else { 0 });
                    assert_eq!(v.cpu.gpr[6], u64::MAX);
                    assert_eq!(v.cpu.gpr[7], page + next as u64);
                    assert_eq!(v.cpu.flags(), flags);
                    assert_eq!(v.image.mem[p..p + 80], expected);
                }
            }
        }
    }
}

#[test]
fn stos32_wraps_between_elements_and_restarts_at_the_first_denied_store() {
    let top = 0xffff_fff8;
    let value = 0xf1f2_f3f4_f5f6_f7f8;
    for prefix in [0xf2, 0xf3] {
        for reverse in [false, true] {
            for writable in [false, true] {
                let mut v = vm(&[0x4c, 0x89, 0xc1, prefix, 0x67, 0x48, 0xab, 0xc3]);
                let (first, second, end) = if reverse {
                    (0, top, top - 8)
                } else {
                    (top, 0, 8)
                };
                stos_page(&mut v, first & !4095, 4);
                stos_page(&mut v, second & !4095, if writable { 4 } else { 2 });
                v.cpu.gpr[0] = value;
                v.cpu.gpr[7] = (1 << 48) | first;
                v.cpu.gpr[8] = (1 << 32) | 2;
                v.cpu.set_flags(0x811 | (u64::from(reverse) << 10));
                let flags = v.cpu.flags();
                let result = v.run();
                if writable {
                    assert_eq!(result, Ok(value));
                    assert_eq!((v.cpu.gpr[7], v.cpu.gpr[1]), (end, 0));
                    assert_eq!(v.image.read64(second), Ok(value));
                } else {
                    assert!(result.unwrap_err().contains("memory access"));
                    assert_eq!((v.ip, v.cpu.fault), (v.image.entry + 3, second));
                    assert_eq!((v.cpu.gpr[7], v.cpu.gpr[1]), (second, 1));
                    assert_eq!(v.image.read64(second), Ok(0xa5a5_a5a5_a5a5_a5a5));
                }
                assert_eq!(v.image.read64(first), Ok(value));
                assert_eq!(v.cpu.flags(), flags);
            }
        }
    }
}

#[test]
fn stos32_empty_repeat_skips_memory_and_first_fault_preserves_full_registers() {
    for prefix in [0xf2, 0xf3] {
        for count in [0, 1] {
            let mut v = vm(&[0x4c, 0x89, 0xc1, 0x67, prefix, 0xab, 0xc3]);
            let base = 0x1100_0000;
            let p = stos_page(&mut v, base, 4);
            let dest = base + 4094;
            let upper = 0x1234_0000_0000;
            v.cpu.gpr[7] = upper | dest;
            v.cpu.gpr[8] = upper | count;
            v.cpu.set_flags(0xcd5);
            let flags = v.cpu.flags();
            if count == 0 {
                assert_eq!(v.run(), Ok(0));
                assert_eq!((v.cpu.gpr[7], v.cpu.gpr[1]), (dest, 0));
            } else {
                assert!(v.run().unwrap_err().contains("memory access"));
                assert_eq!((v.ip, v.cpu.fault), (v.image.entry + 3, dest));
                assert_eq!((v.cpu.gpr[7], v.cpu.gpr[1]), (upper | dest, upper | count));
            }
            assert_eq!(v.image.mem[p + 4094..p + 4096], [0xa5; 2]);
            assert_eq!(v.cpu.flags(), flags);
        }
    }
}

#[test]
fn stos32_respects_the_block_budget_and_redecodes_modified_instructions() {
    for chain in [false, true] {
        let mut v = vm(&[0x4c, 0x89, 0xc1, 0x67, 0xf3, 0xaa, 0xc3]);
        let dest = 0x2200_0000;
        let p = stos_page(&mut v, dest, 4);
        v.chain = chain;
        v.limit = 3;
        v.cpu.gpr[0] = 42;
        v.cpu.gpr[7] = (1 << 40) | dest;
        v.cpu.gpr[8] = u64::MAX;
        assert_eq!(v.run(), Err("dispatch limit".into()));
        assert_eq!(v.ip, v.image.entry + 3);
        assert_eq!((v.cpu.gpr[7], v.cpu.gpr[1]), (dest + 3, 0xffff_fffc));
        assert_eq!(v.image.mem[p..p + 4], [42, 42, 42, 0xa5]);

        let mut v = vm(&[0xc3]);
        v.chain = chain;
        let p = stos_page(&mut v, dest, 0x40);
        v.image.entry = dest;
        v.image.mem[p..p + 8].copy_from_slice(&[0x67, 0xaa, 0xb8, 1, 0, 0, 0, 0xc3]);
        for value in [42, 21] {
            v.cpu.gpr[0] = value;
            v.cpu.gpr[7] = (1 << 40) | (dest + 3);
            assert_eq!(v.run(), Ok(value));
            assert_eq!(v.cpu.gpr[7], dest + 4);
        }
    }
}

#[test]
fn scas32_preserves_source_and_truncates_only_the_indices_it_uses() {
    let high = 0x6162_6364_0000_0000u64;
    let base = 0x1000_0000;
    let a = 0x1234_5678_abcd_ef41_u64;
    for (n, enc) in [
        (1, &[0xae][..]),
        (2, &[0x66, 0xaf]),
        (4, &[0xaf]),
        (8, &[0x48, 0xaf]),
    ] {
        for repeat in [0, 0xf2, 0xf3] {
            let mut code = vec![0x4c, 0x89, 0xc1, 0x65, 0x67];
            if repeat != 0 {
                code.push(repeat);
            }
            code.extend(enc);
            code.push(0xc3);
            let mut v = vm(&code);
            let p = stos_page(&mut v, base, 4);
            for reverse in [false, true] {
                for count in [0, 1, 3] {
                    let step = if reverse { 0usize.wrapping_sub(n) } else { n };
                    let mut next = 48usize;
                    for index in 0..2 {
                        let value = a ^ u64::from((index == 0) == (repeat == 0xf2));
                        v.image.mem[p + next..p + next + n]
                            .copy_from_slice(&value.to_le_bytes()[..n]);
                        next = next.wrapping_add(step);
                    }
                    v.cpu.gpr[0] = a;
                    v.cpu.gpr[6] = u64::MAX;
                    v.cpu.gpr[7] = high | (base + 48);
                    v.cpu.gpr[8] = high | count;
                    v.cpu.set_flags(0x895 | (u64::from(reverse) << 10));
                    let before = v.cpu.flags();
                    let iterations = if repeat == 0 { 1 } else { count.min(2) };
                    assert_eq!(v.run(), Ok(a), "{code:x?}");
                    assert_eq!(
                        v.cpu.gpr[1],
                        if repeat == 0 {
                            high | count
                        } else {
                            count - iterations
                        }
                    );
                    assert_eq!(
                        v.cpu.gpr[7],
                        (base + 48).wrapping_add(iterations.wrapping_mul(step as u64))
                    );
                    assert_eq!(v.cpu.gpr[6], u64::MAX);
                    if iterations == 0 {
                        assert_eq!(v.cpu.flags(), before);
                    } else {
                        assert_eq!(
                            v.cpu.flags() & 0x40 != 0,
                            (iterations == 1) != (repeat == 0xf2)
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn scas32_wraps_and_preserves_the_last_completed_step_on_fault() {
    let mut v = vm(&[0x4c, 0x89, 0xc1, 0x67, 0xf2, 0xae, 0xc3]);
    stos_page(&mut v, 0xffff_f000, 4);
    v.cpu.gpr[7] = u64::MAX;
    v.cpu.gpr[8] = 0x1_0000_0002;
    assert!(v.run().unwrap_err().contains("memory access"));
    assert_eq!((v.cpu.gpr[7], v.cpu.gpr[1], v.cpu.fault), (0, 1, 0));
    assert_eq!(v.cpu.flags() & 0x41, 1);
}

#[test]
fn prefetch_hints_leave_unmapped_addresses_and_flags_untouched() {
    for op in [0x0d, 0x18] {
        let mut code = Vec::new();
        for prefix in [&[][..], &[0x66], &[0xf2], &[0xf3]] {
            for mode in 0..8 {
                code.extend(prefix);
                code.extend([0x0f, op, mode << 3]);
            }
        }
        code.push(0xc3);
        let mut v = vm(&code);
        v.cpu.gpr[0] = u64::MAX;
        v.cpu.set_flags(0x8d5);
        let flags = v.cpu.flags();
        assert_eq!(v.run(), Ok(u64::MAX));
        assert_eq!(v.cpu.flags(), flags);
    }
}

#[test]
fn reserved_nops_do_not_require_a_valid_memory_address() {
    let mut code = vec![0x48, 0xc7, 0xc2, 0xff, 0xff, 0xff, 0xff];
    for second in 0x19..=0x1f {
        for prefix in [&[][..], &[0x66], &[0x48]] {
            code.extend(prefix);
            code.extend([0x0f, second, 0x02]);
        }
    }
    code.push(0xc3);
    let mut v = vm(&code);
    v.cpu.set_flags(0x8d5);
    let flags = v.cpu.flags();
    assert_eq!(v.run(), Ok(0));
    assert_eq!(v.cpu.flags(), flags);
    assert_eq!(v.cpu.gpr[2], u64::MAX);
}
