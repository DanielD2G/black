use crate::tests::vm;

#[test]
fn compact_constants_execute_with_full_register_width() {
    let mut values = vec![
        (0, 1),
        (u64::MAX, 1),
        (0x1_4000_0000, 2),
        (0xffff_ffff_cafe_f00d, 2),
        (0x1234_5678_9abc_def0, 4),
        (0xffff_1234, 1),
        (0x1234_ffff, 1),
        (0xffff_ffff, 1),
        (0x8000_0000_0000_07ff, 1),
    ];
    for shift in [0, 16, 32, 48] {
        values.push((0x7654 << shift, 1));
        values.push((!(0x7654u64 << shift), 1));
    }
    for rotation in 0..64 {
        values.push((0x1f_ffffu64.rotate_right(rotation), 1));
    }
    for (value, words) in values {
        let mut e = super::Emit::default();
        e.imm(7, value);
        assert_eq!(e.words.len(), words, "{value:#x}");
        let mut code = vec![0x48, 0xb8];
        code.extend(value.to_le_bytes());
        code.push(0xc3);
        let mut v = vm(&code);
        v.cpu.gpr[0] = !value;
        v.run().unwrap();
        assert_eq!(v.cpu.gpr[0], value, "{:x?}", e.words);
    }
}

#[test]
fn back_edges_preserve_budget_flags_and_single_step() {
    for branch in [&[0x75, 0xfc][..], &[0x0f, 0x85, 0xf8, 0xff, 0xff, 0xff]] {
        let code = [&[0xff, 0xc8][..], branch, &[0xc3]].concat();
        for limit in [1, 2, 96, 97, 98] {
            let run = |chain, trace| {
                let mut v = vm(&code);
                v.cpu.gpr[0] = 97;
                v.limit = limit;
                v.chain = chain;
                v.trace = trace;
                let result = v.run();
                let count = limit.min(97);
                assert_eq!(v.cpu.gpr[0], 97 - count);
                assert_eq!(v.steps, count + limit);
                assert_eq!(v.blocks, limit);
                if limit <= 97 {
                    assert_eq!(result.unwrap_err(), "dispatch limit");
                    let offset = if limit < 97 { 0 } else { code.len() - 1 };
                    assert_eq!(v.ip, v.image.entry + offset as u64);
                } else {
                    assert_eq!(result, Ok(0));
                }
                if trace || !chain {
                    assert_eq!(v.returns, limit);
                } else {
                    assert!(v.returns <= 2);
                }
                v.cpu
            };
            let fast = run(true, false);
            assert_eq!(fast, run(false, false));
            if limit <= 2 {
                assert_eq!(fast, run(true, true));
            }
        }
    }
}

#[test]
fn executable_store_breaks_a_local_back_edge() {
    for split in [false, true] {
        let mut v = vm(&[
            0x83, 0xc0, 1, // add eax,1
            0xc6, 0x05, 0xf8, 0xff, 0xff, 0xff, 2, // change the immediate to 2
            0xff, 0xcf, 0x75, 0xf2, 0xc3,
        ]);
        v.split_stores = split;
        v.cpu.gpr[7] = 3;
        assert_eq!(v.run(), Ok(5));
        assert_eq!(v.cpu.gpr[7], 0);
    }
}

#[test]
fn packed_sse_reads_check_last_fifteen_addresses_after_a_scalar_hit() {
    let mut v = vm(&[
        0x8b, 0x47, 0xe0, // mov eax,[rdi-32]
        0x0f, 0x10, 0x0f, // movups xmm1,[rdi]
        0xc3,
    ]);
    let start = 0x6700_0000_0000;
    let offset = v.image.mem.len();
    v.image.mem.resize(offset + 131072, 5);
    v.image.windows.push(crate::pe::Window {
        start,
        size: 131072,
        offset,
        protection: 4,
    });
    for available in (1..=16).rev() {
        v.cpu.gpr[7] = start + 131072 - available;
        v.cpu.ymm[1] = [1, 2, 3, 4];
        if available == 16 {
            assert_eq!(v.run(), Ok(0x05050505));
            assert_eq!(v.cpu.ymm[1], [0x0505050505050505, 0x0505050505050505, 3, 4]);
        } else {
            assert!(v.run().unwrap_err().contains("memory access"));
            assert_eq!(
                (v.ip, v.cpu.fault, v.cpu.completed),
                (v.image.entry + 3, v.cpu.gpr[7], 1)
            );
            assert_eq!(v.cpu.ymm[1], [1, 2, 3, 4]);
            v.cpu.trap = 0;
        }
    }
}

#[test]
fn scalar_hints_keep_main_priority_at_a_sparse_overlap() {
    for indexed in [false, true] {
        let ops = if indexed {
            &[
                0xf3, 0x0f, 0x10, 0x14, 0x1f, 0x0f, 0xb6, 4, 0x1f, 0x8b, 0x4c, 0x1f, 0xfc, 0xc3,
            ][..]
        } else {
            &[
                0xf3, 0x0f, 0x10, 0x17, 0x0f, 0xb6, 7, 0x8b, 0x4f, 0xfc, 0xc3,
            ][..]
        };
        let mut v = vm(ops);
        let offset = v.image.mem.len();
        let edge = v.image.base + offset as u64;
        v.image.mem[offset - 16..].fill(11);
        v.image.mem.resize(offset + 65536, 22);
        v.image.windows.push(crate::pe::Window {
            start: edge & !65535,
            size: 65536,
            offset,
            protection: 4,
        });
        for available in 0..=4 {
            v.cpu.gpr[3] = 7;
            v.cpu.gpr[7] = edge - available - if indexed { 7 } else { 0 };
            assert_eq!(v.run(), Ok(if available == 0 { 22 } else { 11 }));
            assert_eq!(v.cpu.gpr[1], 0x0b0b0b0b);
            assert_eq!(
                v.cpu.ymm[2][0],
                if available == 4 {
                    0x0b0b0b0b
                } else {
                    0x16161616
                }
            );
        }
    }
}

#[test]
fn scalar_pointer_and_double_reads_use_all_eight_bytes() {
    let mut v = vm(&[
        0x0f, 0xb7, 0x47, 0xf8, // movzx eax,word [rdi-8]
        0x48, 0x8b, 0x0f, // mov rcx,[rdi]
        0xf2, 0x0f, 0x10, 0x17, // movsd xmm2,[rdi]
        0x0f, 0xb6, 0x17, // movzx edx,byte [rdi]
        0xc3,
    ]);
    let start = 0x6700_0000_0000;
    let offset = v.image.mem.len();
    v.image.mem.resize(offset + 131072, 11);
    v.image.mem.resize(offset + 196608, 22);
    for available in 1..=8 {
        v.cpu.gpr[7] = start + 131072 - available;
        v.image.windows = vec![crate::pe::Window {
            start,
            size: 131072,
            offset,
            protection: 2,
        }]
        .into();
        v.cpu.ymm[2] = [1, 2, 3, 4];
        if available < 8 {
            assert!(v.run().unwrap_err().contains("memory access"));
            assert_eq!(
                (v.ip, v.cpu.fault, v.cpu.completed),
                (v.image.entry + 4, v.cpu.gpr[7], 1)
            );
            assert_eq!(v.cpu.ymm[2], [1, 2, 3, 4]);
            v.cpu.trap = 0;
        }
        v.image.windows.push(crate::pe::Window {
            start: start + 131072 - 4096,
            size: 65536,
            offset: offset + 131072,
            protection: 4,
        });
        let word = if available == 8 {
            0x0b0b0b0b0b0b0b0b
        } else {
            0x1616161616161616
        };
        assert_eq!(v.run(), Ok(0x0b0b));
        assert_eq!(v.cpu.gpr[1], word);
        assert_eq!(v.cpu.ymm[2], [word, 0, 3, 4]);
        assert_eq!(v.cpu.gpr[2], 11);
    }
}

#[test]
fn scalar_read_hints_respect_partial_aliases_in_both_directions() {
    use crate::pe::Window;
    let mut v = vm(&[
        0x0f, 0xb6, 0x47, 0xfc, // movzx eax,byte [rdi-4]
        0xf3, 0x0f, 0x10, 0x17, // movss xmm2,[rdi]
        0x8b, 0x4f, 0xfc, // mov ecx,[rdi-4]
        0x8b, 0x1f, // mov ebx,[rdi]
        0x0f, 0xb6, 0x57, 0xfc, // movzx edx,byte [rdi-4]
        0xc3,
    ]);
    let start = 0x6700_0000_0000;
    let offset = v.image.mem.len();
    v.image.mem.resize(offset + 65536, 11);
    v.image.mem.resize(offset + 3 * 65536, 22);
    v.image.windows.extend([
        Window {
            start,
            size: 4096,
            offset,
            protection: 2,
        },
        Window {
            start,
            size: 131072,
            offset: offset + 65536,
            protection: 4,
        },
    ]);
    for edge in [4096, 4097, 4098, 4112, 65536] {
        v.image.windows[0].size = edge;
        for available in 1..=4 {
            v.cpu.gpr[7] = start + edge - available;
            v.cpu.ymm[2] = [1, 2, 3, 4];
            let value = if available == 4 {
                0x0b0b0b0b
            } else {
                0x16161616
            };
            assert_eq!(v.run(), Ok(11));
            assert_eq!(v.cpu.ymm[2], [value, 0, 3, 4]);
            assert_eq!(
                (v.cpu.gpr[1], v.cpu.gpr[2], v.cpu.gpr[3]),
                (0x0b0b0b0b, 11, value)
            );
        }
    }
}

#[test]
fn scalar_read_hints_keep_faulting_sse_load_precise() {
    let mut v = vm(&[
        0x8b, 0x44, 0x1f, 0xfc, // mov eax,[rdi+rbx-4]
        0xf3, 0x0f, 0x59, 0x14, 0x1f, // mulss xmm2,[rdi+rbx]
        0xc3,
    ]);
    let start = 0x6700_0000_0000;
    let offset = v.image.mem.len();
    v.image.mem.resize(offset + 4096 + 4, 5);
    v.image.windows.push(crate::pe::Window {
        start,
        size: 4096,
        offset,
        protection: 2,
    });
    for available in 0..=3 {
        v.cpu.gpr[7] = start;
        v.cpu.gpr[3] = 4096 - available;
        v.cpu.ymm[2] = [1, 2, 3, 4];
        v.cpu.set_flags(0x8d5);
        assert!(v.run().unwrap_err().contains("memory access"));
        assert_eq!(
            (v.ip, v.cpu.fault, v.cpu.completed),
            (v.image.entry + 4, start + 4096 - available, 1)
        );
        assert_eq!(v.cpu.gpr[0], 0x05050505);
        assert_eq!(v.cpu.ymm[2], [1, 2, 3, 4]);
        assert_eq!(v.cpu.flags(), 0xad7);
    }
}

#[test]
fn byte_read_hints_preserve_first_alias_across_edges_and_reentry() {
    use crate::pe::Window;
    let base = 0x6600_0000_0000;
    for edge in [1u64, 16, 4096, 65536] {
        for indexed in [true, false] {
            let ops = if indexed {
                &[0x0f, 0xb6, 4, 0x1f, 0x0f, 0xb6, 0x4c, 0x1f, 1, 0xc3][..]
            } else {
                &[0x0f, 0xb6, 7, 0x0f, 0xb6, 0x4f, 1, 0xc3][..]
            };
            let mut v = vm(ops);
            let offset = v.image.mem.len();
            v.image.mem.resize(offset + 3 * 65536, 0);
            v.image.windows.extend([
                Window {
                    start: base + edge,
                    size: 65536,
                    offset: offset + 2 * 65536,
                    protection: 2,
                },
                Window {
                    start: base,
                    size: 2 * 65536,
                    offset,
                    protection: 4,
                },
            ]);
            v.image.mem[offset + edge as usize - 1] = 3;
            v.image.mem[offset + edge as usize] = 4;
            v.image.mem[offset + 2 * 65536] = 5;
            let addr = base + edge - 1;
            for expected in [5, 4] {
                v.cpu.gpr[3] = 123;
                v.cpu.gpr[7] = if indexed { addr - 123 } else { addr };
                assert_eq!(v.run(), Ok(3));
                assert_eq!(v.cpu.gpr[1], expected);
                v.image.windows.swap(0, 1);
            }
        }
    }
}

#[test]
fn byte_read_hints_check_full_addresses_after_a_hash_collision() {
    let mut v = vm(&[0x0f, 0xb6, 7, 0x0f, 0xb6, 0x0e, 0xc3]);
    let first = 0x6600_0000_0000;
    let second = first + (1 << 38);
    for (start, byte) in [(first, 11), (second, 23)] {
        let offset = v.image.mem.len();
        v.image.mem.resize(offset + 4096, byte);
        v.image.windows.push(crate::pe::Window {
            start,
            size: 4096,
            offset,
            protection: 2,
        });
    }
    v.cpu.gpr[7] = first;
    v.cpu.gpr[6] = second;
    assert_eq!(v.run(), Ok(11));
    assert_eq!(v.cpu.gpr[1], 23);
}

#[test]
fn byte_read_hints_reload_values_and_respect_unmapping() {
    let mut v = vm(&[
        0x0f, 0xb6, 7, // movzx eax,byte ptr [rdi]
        0xc6, 7, 11, // mov byte ptr [rdi],11
        0x0f, 0xb6, 0x0f, // movzx ecx,byte ptr [rdi]
        0xc3,
    ]);
    let offset = v.image.mem.len();
    let start = 0x6700_0000_0000;
    v.image.mem.resize(offset + 4096, 7);
    v.image.windows.push(crate::pe::Window {
        start,
        size: 4096,
        offset,
        protection: 4,
    });
    v.cpu.gpr[7] = start + 127;
    assert_eq!(v.run(), Ok(7));
    assert_eq!(v.cpu.gpr[1], 11);
    v.image.windows[0].protection = 1;
    assert!(v.run().unwrap_err().contains("memory access"));
    assert_eq!((v.cpu.fault, v.cpu.completed), (start + 127, 0));
}

#[test]
fn byte_read_hints_do_not_cross_sparse_ends_or_change_flags_on_fault() {
    for size in [4096u64, 4097, 65536] {
        let mut v = vm(&[0x0f, 0xb6, 7, 0x0f, 0xb6, 0x4f, 1, 0xc3]);
        let offset = v.image.mem.len();
        let start = 0x6800_0000_0000;
        v.image.mem.resize(offset + size as usize + 1, 77);
        v.image.windows.push(crate::pe::Window {
            start,
            size,
            offset,
            protection: 2,
        });
        v.cpu.gpr[7] = start + size - 1;
        v.cpu.set_flags(0x8d5);
        assert!(v.run().unwrap_err().contains("memory access"));
        assert_eq!(
            (v.ip, v.cpu.fault, v.cpu.completed),
            (v.image.entry + 3, start + size, 1)
        );
        assert_eq!((v.cpu.gpr[0], v.cpu.gpr[1]), (77, 0));
        assert_eq!(v.cpu.flags(), 0xad7);
    }
}

#[test]
fn constant_links_check_full_tags_secondary_slots_and_budgets() {
    use crate::native::{Cpu, Dispatch, Pages};
    let mut pages = Pages::new();
    let mut table = Dispatch::new();
    let mut image = vm(&[0xc3]).image;
    for low in [0u64, 31, 32, 255, 256, 287, 288, 0x733, 4095] {
        let ip = 0x1234_0000_1000 + low;
        for (op, taken) in [(0xeb, true), (0x74, true), (0x74, false)] {
            let start = ip - if taken { 7 } else { 2 };
            let mut translate = |address, bytes: &[u8]| {
                super::translate(
                    address,
                    bytes,
                    false,
                    &mut pages,
                    &mut table,
                    &Default::default(),
                )
                .unwrap()
                .next()
                .unwrap()
                .1
                .code
            };
            let branch = translate(start, &[op, 5]);
            let body = translate(ip, &[0x90, 0xf3, 0x90]);
            let mut run = |links: &Dispatch, budget| {
                let mut cpu = Cpu {
                    remaining: budget,
                    ..Default::default()
                };
                cpu.set_flags(u64::from(taken) << 6);
                let next = branch.run(&mut cpu, &mut image, links);
                (next, cpu.remaining, cpu.steps, cpu.trap)
            };
            table.publish(body.link(ip));
            assert_eq!(run(&table, 1), (ip, 0, 1, 0));
            assert_eq!(run(&table, 2), (ip + 3, 0, 3, 4));
            table.publish(body.link(ip + (1 << 32)));
            assert!(table.secondary_hit(ip));
            assert_eq!(run(&table, 2), (ip + 3, 0, 3, 4));
            table.unlink(ip);
            assert_eq!(run(&table, 2), (ip, 1, 1, 0));
            table.clear_links();
            assert_eq!(run(&table, 2), (ip, 1, 1, 0));
        }
    }
}

#[test]
fn register_forwarding_publishes_writes_and_does_not_cross_a_skipped_store() {
    use super::{Decoder, DecoderOptions, Emit};
    let ops = [0x01, 0xd9, 0x89, 0xc8]; // add ecx,ebx; mov eax,ecx
    let mut e = Emit::default();
    let mut decoder = Decoder::new(64, &ops, DecoderOptions::NONE);
    e.instruction(&decoder.decode(), &ops[..2]).unwrap();
    assert_eq!(e.words.last(), Some(&0xf9000407)); // str x7,[x0,#8]
    let start = e.words.len();
    e.instruction(&decoder.decode(), &ops[2..]).unwrap();
    assert_eq!(e.words[start], 0xaa0703e5); // mov x5,x7

    for chain in [true, false] {
        for (input, expected) in [(0, 25), (1, 12)] {
            let mut v = vm(&[
                0xb8, 20, 0, 0, 0, 0x85, 0xdb, 0x74, 5, // mov eax,20; test ebx,ebx; jz skip
                0xb8, 7, 0, 0, 0, // mov eax,7
                0x83, 0xc0, 5, 0xc3, // skip: add eax,5; ret
            ]);
            v.chain = chain;
            v.cpu.gpr[3] = input;
            assert_eq!(v.run(), Ok(expected));
        }
    }
}

#[test]
fn forwarded_shift_obeys_zero_count_and_partial_register_writes() {
    for count in [0, 1, 7, 31, 32, 64] {
        let mut v = vm(&[
            0xb1, count, 0xd3, 0xeb, // mov cl,count; shr ebx,cl
            0x89, 0xd8, 0xb4, 0xdd, 0x48, 0x83, 0xc0, 1,
            0xc3, // mov eax,ebx; mov ah,0xdd; add rax,1; ret
        ]);
        v.cpu.gpr[3] = 0xffff_ffff_8012_34ff;
        let word = 0x8012_34ffu64 >> (count & 31);
        assert_eq!(v.run(), Ok(((word & !0xff00) | 0xdd00) + 1));
        assert_eq!(v.cpu.gpr[3], word);
    }
}

#[test]
fn displacement_limits_wrap_at_the_guest_address_width() {
    let base = 0xffff_ffff_ffff_ffeeu64;
    for d in [i32::MIN, -4096, -4095, -1, 0, 1, 4095, 4096, i32::MAX] {
        for bits in [32, 64] {
            let mut code = Vec::new();
            if bits == 32 {
                code.push(0x67);
            }
            code.extend([0x48, 0x8d, 0x84, 0xf3]); // lea rax,[rbx+rsi*8+disp32]
            code.extend(d.to_le_bytes());
            code.push(0xc3);
            let mut v = vm(&code);
            v.cpu.gpr[3] = base;
            v.cpu.gpr[6] = 3;
            v.cpu.set_flags(0x8d5);
            let address = base.wrapping_add_signed(i64::from(d)).wrapping_add(24);
            assert_eq!(v.run(), Ok(address & (u64::MAX >> (64 - bits))));
            assert_eq!(v.cpu.flags(), 0xad7);
        }
    }
}

#[test]
fn short_base_offsets_use_one_load_and_at_most_one_immediate() {
    use super::{Decoder, DecoderOptions, Emit};
    for d in [-4095i32, -1, 0, 1, 4095] {
        let mut op = vec![0x48, 0x8b, 0x83]; // mov rax,[rbx+disp32]
        op.extend(d.to_le_bytes());
        let i = Decoder::new(64, &op, DecoderOptions::NONE).decode();
        let mut e = Emit::default();
        e.address(&i, true).unwrap();
        assert_eq!(e.words.len(), 1 + usize::from(d != 0));
        op.push(0xc3);
        let mut v = vm(&op);
        let target = v.image.gs + 0x500;
        v.image.put64(target, 0x1234_5678_9abc_def0).unwrap();
        v.cpu.gpr[3] = target.wrapping_add_signed(-i64::from(d));
        assert_eq!(v.run(), Ok(0x1234_5678_9abc_def0));
        let mut v = vm(&op);
        v.cpu.gpr[3] = 0u64.wrapping_add_signed(-i64::from(d));
        assert!(v.run().is_err());
        assert_eq!(v.ip, v.image.entry);
        assert_eq!(v.cpu.fault, 0);
    }
}

#[test]
fn carry_arithmetic_matches_widened_reference() {
    for (bits, prefix) in [(8, &[][..]), (16, &[0x66]), (32, &[]), (64, &[0x48])] {
        let mask = u64::MAX >> (64 - bits);
        let sign = 1u64 << (bits - 1);
        for subtract in [false, true] {
            let op = if subtract { 0x18 } else { 0x10 };
            let code = [prefix, &[op + u8::from(bits != 8), 0xd8, 0xc3]].concat();
            for a in [0, 1, sign - 1, sign, mask - 1, mask] {
                for b in [0, 1, sign - 1, sign, mask - 1, mask] {
                    for carry in [0, 1] {
                        let mut v = vm(&code);
                        v.cpu.gpr[0] = a | !mask;
                        v.cpu.gpr[3] = b | !mask;
                        v.cpu.nzcv = (1 - carry) << 29;
                        let signed = |n: u64| ((n ^ sign) as i128) - sign as i128;
                        let math = |a: i128, b: i128| {
                            if subtract {
                                a - b - carry as i128
                            } else {
                                a + b + carry as i128
                            }
                        };
                        let total = math(a as i128, b as i128);
                        let result = total as u64 & mask;
                        let overflow = math(signed(a), signed(b)) != signed(result);
                        let no_carry = (0..=mask as i128).contains(&total);
                        let flags = (u64::from(result & sign != 0) << 31)
                            | (u64::from(result == 0) << 30)
                            | (u64::from(no_carry) << 29)
                            | (u64::from(overflow) << 28);
                        assert_eq!(v.run(), Ok(result | if bits < 32 { !mask } else { 0 }));
                        assert_eq!(
                            v.cpu.nzcv, flags,
                            "bits={bits} sub={subtract} a={a} b={b} c={carry}"
                        );
                        assert_eq!(v.cpu.parity as u8, result as u8);
                    }
                }
            }
        }
    }
    let mut v = vm(&[0x10, 0xdc, 0xc3]); // adc ah, bl
    v.cpu.nzcv = 0;
    v.cpu.gpr[0] = 0x1234_ff11;
    v.cpu.gpr[3] = 1;
    assert_eq!(v.run(), Ok(0x1234_0111));
    assert_eq!(v.cpu.nzcv, 0);
}

#[test]
fn count_zeroes_distinguishes_zero_source_from_zero_result() {
    for (bits, prefix) in [(16, &[0x66, 0xf3][..]), (32, &[0xf3]), (64, &[0xf3, 0x48])] {
        let mask = u64::MAX >> (64 - bits);
        for opcode in [0xbc, 0xbd] {
            let code = [prefix, &[0x0f, opcode, 0xc3, 0xc3]].concat();
            for n in [0, 1, 2, 3, 1u64 << (bits - 1), mask] {
                let mut v = vm(&code);
                v.cpu.gpr[0] = u64::MAX;
                v.cpu.gpr[3] = n | !mask;
                let expected = if opcode == 0xbc {
                    n.trailing_zeros().min(bits)
                } else {
                    n.leading_zeros() - (64 - bits)
                };
                assert_eq!(
                    v.run(),
                    Ok(expected as u64 | if bits == 16 { !mask } else { 0 })
                );
                assert_eq!(
                    v.cpu.nzcv,
                    (u64::from(expected == 0) << 30) | (u64::from(n != 0) << 29)
                );
            }
        }
    }
}

#[test]
fn narrow_exchange_preserves_untouched_register_and_memory_bits() {
    for (code, offset, reg, mem) in [
        (&[0x86, 0x23, 0xc3][..], 1, 0xabcd_5644, 0x1234_ef78),
        (&[0x66, 0x87, 0x03, 0xc3], 0, 0xabcd_5678, 0x1234_ef44),
    ] {
        let mut v = vm(code);
        let p = v.image.gs + 0x400;
        v.image.put64(p, 0x1234_5678).unwrap();
        v.cpu.gpr[0] = 0xabcd_ef44;
        v.cpu.gpr[3] = p + offset;
        assert_eq!(v.run(), Ok(reg));
        assert_eq!(v.image.read64(p), Ok(mem));
    }
    let mut v = vm(&[0x98, 0xc3]);
    v.cpu.gpr[0] = 0xffff_8001;
    assert_eq!(v.run(), Ok(0xffff_8001));
    let mut v = vm(&[0x66, 0x98, 0xc3]);
    v.cpu.gpr[0] = 0x1234_0080;
    assert_eq!(v.run(), Ok(0x1234_ff80));
}

#[test]
fn shifts_by_cl_keep_status_for_zero_counts_and_read_the_original_rcx() {
    for (bits, prefix) in [(8, &[][..]), (16, &[0x66]), (32, &[]), (64, &[0x48])] {
        let mask = u64::MAX >> (64 - bits);
        let sign = 1u64 << (bits - 1);
        for field in [4, 5, 6, 7] {
            let left = matches!(field, 4 | 6);
            for dest in [0, 1] {
                for count in [0, 1, 2, 7, 8, 15, 16, 31, 32, 33, 63, 64, 65, 128, 255] {
                    let mut code = vec![0x48, 0xb9];
                    let rcx = 0xa344_0023_8100_7a00u64 | count;
                    code.extend(rcx.to_le_bytes());
                    code.extend(prefix);
                    code.extend([0xd2 + u8::from(bits != 8), 0xc0 | field << 3 | dest, 0xc3]);
                    let mut v = vm(&code);
                    v.cpu.gpr[0] = 0x7777_abcd_89ab_8193;
                    v.cpu.set_flags(0x8d5);
                    let original = if dest == 1 { rcx } else { v.cpu.gpr[0] };
                    let value = original & mask;
                    let n = count & if bits == 64 { 63 } else { 31 };
                    let signed = ((value ^ sign) as i128 - sign as i128) as i64;
                    let result = match field {
                        4 | 6 => value << n,
                        5 => value >> n,
                        _ => (signed >> n) as u64,
                    } & mask;
                    v.run().unwrap();
                    assert_eq!(
                        v.cpu.gpr[dest as usize],
                        result | if bits < 32 { original & !mask } else { 0 },
                        "{bits} field={field} count={count}"
                    );
                    if dest == 0 {
                        assert_eq!(v.cpu.gpr[1], rcx);
                    }
                    let flags = v.cpu.flags();
                    if n == 0 {
                        assert_eq!(flags, 0xad7);
                        continue;
                    }
                    assert_eq!(flags & 0x80 != 0, result & sign != 0);
                    assert_eq!(flags & 0x40 != 0, result == 0);
                    assert_eq!(
                        flags & 4 != 0,
                        (result as u8).count_ones().is_multiple_of(2)
                    );
                    if n < bits || field == 7 {
                        let carry = if left {
                            value >> (bits - n)
                        } else if field == 7 {
                            (signed >> (n - 1)) as u64
                        } else {
                            value >> (n - 1)
                        };
                        assert_eq!(flags & 1, carry & 1);
                    }
                    if n == 1 {
                        assert_eq!(flags & 0x800 != 0, (value ^ result) & sign != 0);
                    }
                }
            }
        }
    }
}

#[test]
fn shift_aliases_cover_register_memory_and_implicit_counts() {
    // Both encodings are displayed as SHL, but the /6 form decodes as SAL.
    for opcode in [0xe2, 0xf2] {
        let mut v = vm(&[0xb2, 3, 0xb1, 5, 0xd3, opcode, 0x89, 0xd0, 0xc3]);
        assert_eq!(v.run(), Ok(96));
    }
    let mut v = vm(&[
        0x66, 0xb9, 1, 0x83, 0xd2, 0xf5, // sal ch,cl
        0x66, 0xd1, 0xf1, // sal cx,1
        0x48, 0xc1, 0xf1, 4, // sal rcx,4
        0x48, 0x89, 0xc8, 0xc3,
    ]);
    assert_eq!(v.run(), Ok(0xc020));
    for (op, expected) in [(0x23, 0x20), (0x33, 0x20), (0x2b, 0x18), (0x3b, 0xf8)] {
        let mut v = vm(&[0xb1, 3, 0xd2, op, 0xc3]);
        let p = v.image.gs + 0x501;
        v.image.put64(p, 0x11223344556677c4).unwrap();
        v.cpu.gpr[3] = p;
        v.run().unwrap();
        assert_eq!(v.image.read64(p), Ok(0x1122334455667700 | expected));
    }
}

#[test]
fn memory_shift_checks_write_access_before_committing_flags() {
    for count in [1, 32] {
        let mut v = vm(&[0xb1, count, 0xd3, 0x23, 0xc3]);
        let target = v.image.base + 0x80;
        let before = v.image.read64(target).unwrap();
        v.cpu.gpr[3] = target;
        v.cpu.set_flags(0x8d5);
        assert!(v.run().is_err());
        assert_eq!(v.ip, v.image.entry + 2);
        assert_eq!(v.cpu.flags(), 0xad7);
        assert_eq!(v.image.read64(target), Ok(before));
    }
}

#[test]
fn carry_control_does_not_change_other_status_bits() {
    for (opcode, initial, result) in [
        (0xf9, 0x8d4, 0xad7),
        (0xf8, 0x8d5, 0xad6),
        (0xf5, 0x8d4, 0xad7),
        (0xf5, 0x8d5, 0xad6),
    ] {
        let mut v = vm(&[opcode, 0x9c, 0x58, 0xc3]);
        v.cpu.set_flags(initial);
        assert_eq!(v.run(), Ok(result));
    }
}

#[test]
fn rotates_preserve_status_and_mask_the_count_before_changing_carry() {
    for (bits, prefix) in [(8, &[][..]), (16, &[0x66]), (32, &[]), (64, &[0x48])] {
        for left in [false, true] {
            for by_cl in [true, false] {
                for count in [0, 1, 3, bits as u8, 32, 64, 255] {
                    let mut code = vec![0xb1, count];
                    code.extend(prefix);
                    code.push(if by_cl { 0xd2 } else { 0xc0 } + u8::from(bits != 8));
                    code.push(if left { 0xc0 } else { 0xc8 });
                    if !by_cl {
                        code.push(count);
                    }
                    code.push(0xc3);
                    let mut v = vm(&code);
                    let a = 0xabc1_2387_caba_8193u64;
                    let mask = u64::MAX >> (64 - bits);
                    v.cpu.gpr[0] = a;
                    v.cpu.nzcv = 0xf0000000;
                    v.cpu.parity = 0x35;
                    let n = count as u32 & if bits == 64 { 63 } else { 31 };
                    let rot = if left { n.wrapping_neg() } else { n } & (bits - 1);
                    let operand = (a & mask) as u128;
                    let result = ((operand >> rot) | (operand << (bits - rot))) as u64 & mask;
                    let expected = result | if bits < 32 { a & !mask } else { 0 };
                    assert_eq!(v.run(), Ok(expected), "{code:x?}");
                    assert_eq!(v.cpu.parity, 0x35);
                    assert_eq!(v.cpu.nzcv & 0xc0000000, 0xc0000000);
                    if n == 0 {
                        assert_eq!(v.cpu.nzcv, 0xf0000000);
                    } else {
                        let cf = if left {
                            result & 1
                        } else {
                            result >> (bits - 1)
                        };
                        assert_eq!(v.cpu.nzcv >> 29 & 1, 1 - cf);
                        if n == 1 {
                            assert_eq!(
                                v.cpu.nzcv >> 28 & 1,
                                cf ^ (result >> (bits - if left { 1 } else { 2 }) & 1)
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn memory_bit_immediates_address_only_the_selected_word() {
    for (kind, expected) in [(4, 0x10), (5, 0x10), (6, 0), (7, 0)] {
        let mut v = vm(&[0x0f, 0xba, 3 | (kind << 3), 36, 0xc3]);
        let p = v.image.gs + 0x400;
        v.cpu.gpr[3] = p;
        v.image.put64(p, 0xabcd_0000_0000_0010).unwrap();
        v.run().unwrap();
        assert_eq!(v.cpu.nzcv & (1 << 29), 0);
        assert_eq!(v.image.read64(p), Ok(0xabcd_0000_0000_0000 | expected));
    }
}

#[test]
fn rotates_through_carry_match_an_extra_bit_at_every_width() {
    for (bits, prefix) in [(8, &[][..]), (16, &[0x66]), (32, &[]), (64, &[0x48])] {
        for left in [false, true] {
            for by_cl in [false, true] {
                for count in [
                    0u8, 1, 2, 3, 8, 9, 15, 16, 17, 18, 26, 31, 32, 33, 63, 64, 65, 255,
                ] {
                    let mut bytes = vec![0xb1, count];
                    bytes.extend(prefix);
                    bytes.push(if by_cl { 0xd2 } else { 0xc0 } + u8::from(bits != 8));
                    bytes.push(if left { 0xd0 } else { 0xd8 });
                    if !by_cl {
                        bytes.push(count);
                    }
                    bytes.push(0xc3);
                    for carry in [0u64, 1] {
                        let mut v = vm(&bytes);
                        let a = 0x83fc_5221_d751_96a5u64 ^ carry.wrapping_neg();
                        let mask = u64::MAX >> (64 - bits);
                        let initial = 0xd0000000 | ((1 - carry) << 29);
                        v.cpu.gpr[0] = a;
                        v.cpu.nzcv = initial;
                        v.cpu.parity = 0x35;
                        let n = (count as u32 & if bits == 64 { 63 } else { 31 }) % (bits + 1);
                        let x = u128::from(a & mask) | (u128::from(carry) << bits);
                        let right = if left { bits + 1 - n } else { n };
                        let rotated = (x >> right) | (x << (bits + 1 - right));
                        let cf = (rotated >> bits) as u64 & 1;
                        let expected =
                            (rotated as u64 & mask) | if bits < 32 { a & !mask } else { 0 };
                        assert_eq!(v.run(), Ok(expected), "{bytes:x?} carry {carry}");
                        assert_eq!(v.cpu.parity, 0x35);
                        assert_eq!(v.cpu.nzcv & 0xe0000000, 0xc0000000 | ((1 - cf) << 29));
                        if n == 0 {
                            assert_eq!(v.cpu.nzcv, initial);
                        }
                        if n == 1 {
                            let overflow = if left {
                                cf ^ (expected >> (bits - 1))
                            } else {
                                (expected >> (bits - 1)) ^ (expected >> (bits - 2))
                            };
                            assert_eq!(v.cpu.nzcv >> 28 & 1, overflow & 1);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn rotate_carry_implicit_one_handles_memory_high_bytes_and_extended_registers() {
    let mut v = vm(&[0x41, 0xd1, 0xd8, 0xd0, 0xd4, 0x48, 0xd1, 0x1b, 0xc3]);
    v.cpu.gpr[8] = 0xffff_ffff_0000_0003;
    v.cpu.gpr[0] = 0x1234_a59e;
    v.cpu.nzcv = 0;
    let p = v.image.gs + 0x300;
    v.cpu.gpr[3] = p;
    v.image.put64(p, 6).unwrap();
    assert_eq!(v.run(), Ok(0x1234_4b9e));
    assert_eq!(v.cpu.gpr[8], 0x8000_0001);
    assert_eq!(v.image.read64(p), Ok((1 << 63) | 3));
    assert_ne!(v.cpu.nzcv & (1 << 29), 0);
}

#[test]
fn popcnt_counts_only_the_selected_width_and_clears_parity() {
    for (bits, prefix) in [(16, &[0x66, 0xf3][..]), (32, &[0xf3]), (64, &[0xf3, 0x48])] {
        for form in [0xc0, 0xc3, 0x03] {
            let code = [prefix, &[0x0f, 0xb8, form, 0xc3]].concat();
            let mask = u64::MAX >> (64 - bits);
            for value in [0, 1, 1u64 << (bits - 1), u64::MAX, 0x8000_00f0_ffff_0000] {
                let mut v = vm(&code);
                let input = if form == 0xc0 {
                    value
                } else {
                    0xdead_beef_1234_5678
                };
                v.cpu.gpr[0] = input;
                v.cpu.gpr[3] = if form == 3 {
                    let addr = v.image.stack - 63;
                    v.image.put64(addr, value).unwrap();
                    addr
                } else {
                    value
                };
                v.cpu.nzcv = 0xf0000000;
                v.cpu.parity = 0;
                let count = (value & mask).count_ones() as u64;
                assert_eq!(
                    v.run(),
                    Ok(count | if bits == 16 { input & !mask } else { 0 })
                );
                assert_eq!(v.cpu.nzcv, (1 << 29) | (u64::from(count == 0) << 30));
                assert_eq!(v.cpu.parity & 1, 1);
            }
        }
    }
    let mut v = vm(&[0xb8, 1, 0, 0, 0, 0x0f, 0xa2, 0x89, 0xc8, 0xc3]);
    assert_ne!(v.run().unwrap() & (1 << 23), 0);
}

#[test]
fn memory_alu_matches_register_result_and_status_at_all_widths() {
    for (size, prefix) in [(1, &[][..]), (2, &[0x66]), (4, &[]), (8, &[0x48])] {
        for (op, field) in [
            (0x00, 1u8),
            (0x08, 1),
            (0x10, 1),
            (0x18, 1),
            (0x20, 1),
            (0x28, 1),
            (0x30, 1),
            (0xfe, 0),
            (0xfe, 1),
            (0xf6, 2),
            (0xf6, 3),
        ] {
            let code = |operand: u8| {
                let mut bytes = vec![0x89, 0xf1]; // mov ecx,esi
                bytes.extend_from_slice(prefix);
                bytes.extend([op + u8::from(size != 1), operand | (field << 3), 0xc3]);
                bytes
            };
            let mut register = vm(&code(0xc0));
            let mut memory = vm(&code(0x03));
            let target = memory.image.gs + 0x50d;
            let mask = u64::MAX >> ((8 - size) * 8);
            for (initial, src, flags) in [(0x7fff_ffff_7fff_7f7f, 1, 0), (u64::MAX, 0x908f, 0x8d5)]
            {
                register.cpu.gpr[0] = initial;
                memory.image.put64(target, initial).unwrap();
                memory.cpu.gpr[3] = target;
                for v in [&mut register, &mut memory] {
                    v.cpu.gpr[6] = src;
                    v.cpu.set_flags(flags);
                    v.run().unwrap();
                }
                let expected = (register.cpu.gpr[0] & mask) | (initial & !mask);
                assert_eq!(memory.image.read64(target), Ok(expected));
                assert_eq!(memory.cpu.flags(), register.cpu.flags());
            }
        }
    }
}

#[test]
fn memory_alu_checks_both_pages_before_committing_flags() {
    for (start, page) in [(0x100, 0), (0x1ffd, 2)] {
        let mut v = vm(&[0x90, 0x48, 0x83, 0x13, 2, 0xc3]); // adc qword ptr [rbx],2
        let target = v.image.base + start;
        v.image.permissions[page] = 2;
        v.image.readonly_end = v.image.gs + 4096;
        let before = v.image.read64(target).unwrap();
        v.cpu.gpr[3] = target;
        v.cpu.set_flags(0x8d5);
        assert!(v.run().is_err());
        assert_eq!(
            (v.ip, v.cpu.fault, v.cpu.completed),
            (v.image.entry + 1, target, 1)
        );
        assert_eq!(v.cpu.flags(), 0xad7);
        assert_eq!(v.image.read64(target), Ok(before));
    }
}

#[test]
fn memory_alu_rechecks_sparse_aliases_and_preserves_the_first_writable_view() {
    use crate::pe::Window;
    let mut v = vm(&[0x08, 0x64, 0xb3, 0xf8, 0xc3]); // or byte ptr [rbx+rsi*4-8],ah
    let offset = v.image.mem.len();
    v.image.mem.resize(offset + 8192, 0);
    let start = 0x6900_0000_0000;
    let data = Window {
        start,
        size: 4096,
        offset,
        protection: 4,
    };
    let other = Window {
        offset: offset + 4096,
        ..data
    };
    let collision = Window {
        start: start + 8192,
        protection: 2,
        ..other
    };
    v.cpu.gpr[0] = 0x5400;
    v.cpu.gpr[6] = 2;
    v.cpu.gpr[3] = start;
    v.image.windows.extend([collision, data, other]);
    v.run().unwrap();
    assert_eq!((v.image.mem[offset], v.image.mem[offset + 4096]), (0x54, 0));
    for protection in [1, 2, 0x20] {
        for first in [true, false] {
            let blocked = Window {
                protection,
                ..other
            };
            v.image.windows = if first {
                vec![collision, blocked, data]
            } else {
                vec![collision, data, blocked]
            }
            .into();
            v.cpu.gpr[0] = 0xab00;
            v.cpu.set_flags(0x8d5);
            assert!(v.run().is_err());
            assert_eq!((v.ip, v.cpu.fault), (v.image.entry, start));
            assert_eq!(v.cpu.flags(), 0xad7);
            assert_eq!((v.image.mem[offset], v.image.mem[offset + 4096]), (0x54, 0));
        }
    }
}

#[test]
fn memory_alu_retranslates_the_next_instruction_after_code_writes() {
    let mut v = vm(&[
        0x80, 0x0d, 1, 0, 0, 0, 0x20, // or byte ptr [rip+1],0x20
        0xb8, 3, 0, 0, 0, 0xc3,
    ]);
    assert_eq!(v.run(), Ok(0x23));
    assert_eq!(v.steps, 3);
}

#[test]
fn word_alu_and_moves_zero_the_high_half_before_a_wide_read() {
    for (op, expected) in [
        (&[0xf7, 0xd0][..], 0xffff_fffe),   // not eax
        (&[0xf7, 0xd8], 0xffff_ffff),       // neg eax
        (&[0xff, 0xc0], 2),                 // inc eax
        (&[0xff, 0xc8], 0),                 // dec eax
        (&[0x83, 0xd0, 0xff], 1),           // adc eax,-1
        (&[0x83, 0xd8, 1], 0xffff_ffff),    // sbb eax,1
        (&[0x83, 0xc0, 0xff], 0),           // add eax,-1
        (&[0x83, 0xc8, 0xff], 0xffff_ffff), // or eax,-1
        (&[0x89, 0xd8], 0xffee_ff80),       // mov eax,ebx
        (&[0x0f, 0xb6, 0xc3], 0x80),        // movzx eax,bl
        (&[0x0f, 0xbe, 0xc3], 0xffff_ff80), // movsx eax,bl
        (&[0xb8, 0x40, 0, 0, 0xff], 0xff00_0040),
    ] {
        let mut v = vm(&[op, &[0x48, 0x89, 0xc6, 0xc3]].concat()); // mov rsi,rax
        v.cpu.gpr[0] = 0x7fff_ffff_0000_0001;
        v.cpu.gpr[3] = 0xffff_ffff_ffee_ff80;
        v.cpu.set_flags(1);
        assert_eq!(v.run(), Ok(expected), "{op:x?}");
        assert_eq!(v.cpu.gpr[6], expected, "{op:x?}");
    }
}

#[test]
fn word_alu_ignores_inactive_high_halves_for_results_and_flags() {
    for opcode in [0x01, 0x09, 0x11, 0x19, 0x21, 0x29, 0x31, 0x39, 0x85] {
        let mut v = vm(&[opcode, 0xd8, 0xc3]);
        let mut run = |a, b| {
            v.cpu.gpr[0] = a;
            v.cpu.gpr[3] = b;
            v.cpu.set_flags(0x8d5);
            let value = v.run().unwrap();
            if matches!(opcode, 0x39 | 0x85) {
                assert_eq!(value, a);
            } else {
                assert_eq!(value >> 32, 0);
            }
            assert_eq!(v.cpu.gpr[3], b);
            (value as u32, v.cpu.flags())
        };
        for (a, b) in [(0, 0), (0x7fff_ffff, 1), (0x8000_0000, 0xffff_ffff)] {
            assert_eq!(
                run(a, b),
                run(a | 0x8123_4567_0000_0000, b | 0x8234_5678_0000_0000)
            );
        }
    }
}

#[test]
fn indexed_sse_reads_alternate_views_without_crossing_their_end() {
    for (prefix, width) in [(&[0xf3][..], 4usize), (&[0xf2][..], 8), (&[][..], 16)] {
        let mut bytes = vec![0x8b, 7, 0xf3, 0x0f, 0x10, 0x0c, 0x1e];
        bytes.extend_from_slice(prefix);
        bytes.extend_from_slice(&[0x0f, 0x10, 0x14, 0x1f, 0xf3, 0x0f, 0x10, 0x1c, 0x1e, 0xc3]);
        let mut v = vm(&bytes);
        let start = 0x6700_0000_0000;
        let offset = v.image.mem.len();
        for (i, value) in [0x11, 0x22].into_iter().enumerate() {
            v.image.windows.push(crate::pe::Window {
                start: start + i as u64 * 65536,
                size: 4096,
                offset: offset + i * 4096,
                protection: 2,
            });
            v.image.mem.resize(offset + (i + 1) * 4096, value);
        }
        for available in (1..=17).rev() {
            v.cpu.gpr[7] = start;
            v.cpu.gpr[3] = 4096 - available as u64;
            v.cpu.gpr[6] = start + 65536 + 64 - v.cpu.gpr[3];
            v.cpu.ymm[2] = [1, 2, 3, 4];
            if available >= width {
                assert_eq!(v.run(), Ok(0x11111111));
                let mut expected = [0u8; 16];
                expected[..width].fill(0x11);
                assert_eq!(
                    v.cpu.ymm[2][0],
                    u64::from_le_bytes(expected[..8].try_into().unwrap())
                );
                assert_eq!(
                    v.cpu.ymm[2][1],
                    u64::from_le_bytes(expected[8..].try_into().unwrap())
                );
                assert_eq!(v.cpu.ymm[3][0], 0x22222222);
            } else {
                assert!(v.run().unwrap_err().contains("memory access"));
                assert_eq!(
                    (v.ip, v.cpu.fault, v.cpu.completed),
                    (v.image.entry + 7, start + v.cpu.gpr[3], 2)
                );
                assert_eq!(v.cpu.ymm[2], [1, 2, 3, 4]);
                v.cpu.trap = 0;
            }
            assert_eq!(v.cpu.ymm[1][0], 0x22222222);
        }
    }
}

#[test]
fn alternating_indexed_integer_reads_use_exact_width_and_fault_ip() {
    for (rex, width) in [(0x44, 4u64), (0x4c, 8)] {
        for op in [0x8b, 0x03] {
            let mut v = vm(&[
                0x8b, 7, 0x8b, 0x0c, 0x1e, rex, op, 0x04, 0x1f, 0x8b, 0x14, 0x1e, 0xc3,
            ]);
            let start = 0x6700_0000_0000;
            let offset = v.image.mem.len();
            for (i, value) in [0x11, 0x22].into_iter().enumerate() {
                v.image.windows.push(crate::pe::Window {
                    start: start + i as u64 * 65536,
                    size: 4096,
                    offset: offset + i * 4096,
                    protection: 2,
                });
                v.image.mem.resize(offset + (i + 1) * 4096, value);
            }
            for available in [17, 16, 15, width, width - 1] {
                v.cpu.gpr[7] = start;
                v.cpu.gpr[3] = 4096 - available;
                v.cpu.gpr[6] = start + 65536 + 64 - v.cpu.gpr[3];
                v.cpu.gpr[8] = 3;
                if available >= width {
                    assert_eq!(v.run(), Ok(0x11111111));
                    let expected = if width == 4 {
                        0x11111111
                    } else {
                        0x1111111111111111
                    };
                    assert_eq!(v.cpu.gpr[8], expected + if op == 0x03 { 3 } else { 0 });
                    assert_eq!(v.cpu.gpr[2], 0x22222222);
                } else {
                    assert!(v.run().is_err());
                    assert_eq!(
                        (v.ip, v.cpu.fault, v.cpu.completed, v.cpu.gpr[8]),
                        (v.image.entry + 5, start + v.cpu.gpr[3], 2, 3)
                    );
                }
                assert_eq!(v.cpu.gpr[1], 0x22222222);
            }
        }
    }
}

#[test]
fn pointer_reads_leave_the_secondary_range_to_indexed_operands() {
    use iced_x86::{Decoder, DecoderOptions};
    let pointer = &[0x48, 0x8b, 0x0e][..]; // mov rcx,[rsi]
    let direct = &[0xf3, 0x0f, 0x10, 0x01][..]; // movss xmm0,[rcx]
    let other = &[0xf3, 0x0f, 0x59, 0x46, 8][..]; // mulss xmm0,[rsi+8]
    let indexed = &[0xf3, 0x0f, 0x59, 0x04, 0x9f][..]; // mulss xmm0,[rdi+rbx*4]
    let reads = |parts: &[&[u8]]| {
        let bytes = parts.concat();
        let mut decoder = Decoder::with_ip(64, &bytes, 0x1000, DecoderOptions::NONE);
        let mut hints = super::PointerReads::default();
        let mut selected = Vec::new();
        for (n, part) in parts.iter().enumerate() {
            let i = decoder.decode();
            let end = decoder.position();
            assert_eq!(i.len(), part.len());
            if hints.secondary(&i, &mut decoder, n as u64) {
                selected.push(n);
            }
            assert_eq!((decoder.position(), decoder.ip()), (end, i.next_ip()));
        }
        selected
    };
    assert_eq!(reads(&[pointer, direct, other, direct]), [1, 3]);
    assert_eq!(reads(&[pointer, direct, &[0x75, 0], indexed]), [1]);
    assert!(reads(&[direct, other]).is_empty());
    assert!(reads(&[pointer, direct, indexed]).is_empty());
    assert!(reads(&[indexed, pointer, direct]).is_empty());
    assert!(reads(&[&[0x8b, 0x0e], direct]).is_empty());
}

#[test]
fn indirect_scalar_fault_commits_the_pointer_and_previous_lane() {
    use crate::pe::Window;
    for (prefix, width) in [(0xf3, 4), (0xf2, 8)] {
        let mut v = vm(&[
            0x48, 0x8b, 0x0e, // mov rcx,[rsi]
            prefix, 0x0f, 0x10, 0x09, // movs[sd] xmm1,[rcx]
            0x48, 0x8b, 0x46, 8, // mov rax,[rsi+8]
            prefix, 0x0f, 0x58, 0xc1, // adds[sd] xmm0,xmm1
            prefix, 0x0f, 0x59, 0x00, // muls[sd] xmm0,[rax]
            0xc3,
        ]);
        let start = 0x6700_0000_0007u64;
        let offset = v.image.mem.len();
        v.image.mem.resize(offset + 8192, 0);
        v.image.windows.push(Window {
            start,
            size: 4096,
            offset,
            protection: 2,
        });
        let bits = |x: f64| {
            if width == 4 {
                u64::from((x as f32).to_bits())
            } else {
                x.to_bits()
            }
        };
        let high = if width == 4 { 0xabcdef00_00000000 } else { 0 };
        v.image.mem[offset..offset + 8].copy_from_slice(&bits(2.).to_le_bytes());
        let ptr = v.image.gs + 0x400;
        let fields = v.image.offset(ptr, 16).unwrap();
        v.image.mem[fields..fields + 8].copy_from_slice(&start.to_le_bytes());
        for available in 0..=width {
            let addr = start + 4096 - available;
            let pos = offset + 4096 - available as usize;
            v.image.mem[pos..pos + 8].copy_from_slice(&bits(3.).to_le_bytes());
            v.image.mem[fields + 8..fields + 16].copy_from_slice(&addr.to_le_bytes());
            v.cpu.gpr[6] = ptr;
            v.cpu.ymm[0] = [bits(1.) | high, 7, 8, 9];
            v.cpu.set_flags(0x8d5);
            let fault = available < width;
            v.cpu.trap = 0;
            assert_eq!(v.run().is_err(), fault);
            assert_eq!(v.cpu.gpr[0], addr);
            assert_eq!(
                v.cpu.ymm[0],
                [bits(if fault { 3. } else { 9. }) | high, 7, 8, 9]
            );
            if fault {
                assert_eq!(
                    (v.ip, v.cpu.fault, v.cpu.completed),
                    (v.image.entry + 15, addr, 4)
                );
                assert_eq!(v.cpu.flags(), 0xad7);
            }
        }
    }
}

#[test]
fn pop_return_commits_only_the_readable_stack_prefix() {
    for sparse in [false, true] {
        for pops in [&[0x58][..], &[0x58, 0x59], &[0x58, 0x59, 0x58]] {
            let mut code = vec![0x48, 0x89, 0xf4]; // mov rsp,rsi
            code.extend_from_slice(pops);
            code.push(0xc3);
            for bytes in 0..8 * (pops.len() + 2) {
                let available = bytes / 8;
                let run = |split| {
                    let mut v = vm(&code);
                    v.split_stores = split;
                    let end = if sparse {
                        let start = 0x6700_0000_0000;
                        let offset = v.image.mem.len();
                        v.image.mem.resize(offset + 4096, 0);
                        v.image.windows.push(crate::pe::Window {
                            start,
                            size: 4096,
                            offset,
                            protection: 4,
                        });
                        start + 4096
                    } else {
                        v.image.base + v.image.main_len as u64
                    };
                    let end = end - (bytes % 8) as u64;
                    let stack = end - available as u64 * 8;
                    v.cpu.gpr[6] = stack;
                    for j in 0..available {
                        let value = if j == pops.len() {
                            crate::pe::RETURN
                        } else {
                            42 + j as u64
                        };
                        v.image.put64(stack + j as u64 * 8, value).unwrap();
                    }
                    let result = v.run();
                    if available <= pops.len() {
                        assert!(result.unwrap_err().contains("memory access"));
                        assert_eq!(
                            (v.ip, v.cpu.fault, v.cpu.completed),
                            (
                                v.image.entry + 3 + available as u64,
                                end,
                                1 + available as u64
                            )
                        );
                    } else {
                        assert_eq!(result, Ok(if pops.len() == 3 { 44 } else { 42 }));
                    }
                    assert_eq!(v.cpu.gpr[4], end);
                    (
                        v.ip,
                        v.cpu.gpr,
                        v.cpu.flags(),
                        v.cpu.completed,
                        v.cpu.fault,
                        v.cpu.steps,
                    )
                };
                assert_eq!(run(false), run(true));
            }
        }
    }
}

#[test]
fn pop_rsp_redirects_the_return_stack_even_after_two_pops() {
    let mut v = vm(&[0x48, 0x89, 0xf4, 0x58, 0x59, 0x5c, 0xc3]);
    let stack = v.image.stack - 128;
    v.cpu.gpr[6] = stack;
    v.image.put64(stack, 55).unwrap();
    v.image.put64(stack + 16, v.image.stack).unwrap();
    assert_eq!(v.run(), Ok(55));
    assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
}

#[test]
fn pop_return_resolves_each_stack_slot_across_overlapping_views() {
    for split in [false, true] {
        let mut v = vm(&[0x48, 0x89, 0xf4, 0x58, 0x59, 0x5a, 0xc3]);
        v.split_stores = split;
        let base = 0x6700_0000_0000;
        for start in [base, base + 4096] {
            let offset = v.image.mem.len();
            v.image.mem.resize(offset + 8192, 0);
            v.image.windows.push(crate::pe::Window {
                start,
                size: 8192,
                offset,
                protection: 4,
            });
        }
        let stack = base + 8192 - 16;
        v.cpu.gpr[6] = stack;
        for (j, value) in [22, 33, 44, crate::pe::RETURN].into_iter().enumerate() {
            v.image.put64(stack + 8 * j as u64, value).unwrap();
        }
        assert_eq!(v.run(), Ok(22));
        assert_eq!(&v.cpu.gpr[..3], &[22, 33, 44]);
        assert_eq!(v.cpu.gpr[4], stack + 32);
    }
}

#[test]
fn pop_return_does_not_drop_a_ret_immediate() {
    let mut v = vm(&[0x48, 0x89, 0xf4, 0x58, 0x59, 0x5a, 0xc2, 24, 0]);
    let stack = v.image.stack - 24;
    v.cpu.gpr[6] = stack;
    v.image.put64(stack, 77).unwrap();
    assert_eq!(v.run(), Ok(77));
    assert_eq!(v.cpu.gpr[4], stack + 32 + 24);
}

#[test]
fn castagnoli_crc_updates_all_operand_sizes_and_preserves_flags() {
    if !std::arch::is_aarch64_feature_detected!("crc") {
        return;
    }
    fn update(mut crc: u32, input: u64, n: usize) -> u64 {
        for byte in &input.to_le_bytes()[..n] {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ if crc & 1 != 0 { 0x82f63b78 } else { 0 };
            }
        }
        u64::from(crc)
    }
    let forms: &[(usize, &[u8])] = &[
        (1, &[0xf2, 0x0f, 0x38, 0xf0]),
        (1, &[0xf2, 0x48, 0x0f, 0x38, 0xf0]),
        (2, &[0x66, 0xf2, 0x0f, 0x38, 0xf1]),
        (4, &[0xf2, 0x0f, 0x38, 0xf1]),
        (8, &[0xf2, 0x48, 0x0f, 0x38, 0xf1]),
    ];
    for &(width, prefix) in forms {
        for src in [0xc0, 0xc3, 0xc4, 3] {
            if src == 0xc4 && (prefix.len() != 4 || width != 1) {
                continue;
            }
            let code = [prefix, &[src, 0xc3]].concat();
            let mut v = vm(&code);
            let addr = v.image.gs + 0x407;
            let pos = v.image.offset(addr, 8).unwrap();
            let mut x = 0x2059_dc23_dc82_c01du64;
            for _ in 0..64 {
                x = x.wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(1);
                let seed = x.rotate_left(13);
                let input = match src {
                    0xc0 => seed,
                    0xc4 => seed >> 8,
                    _ => x,
                };
                v.cpu.gpr[0] = seed;
                let rbx = if src == 3 { addr } else { x };
                v.cpu.gpr[3] = rbx;
                v.image.mem[pos..pos + 8].copy_from_slice(&x.to_le_bytes());
                v.cpu.set_flags(0x8d5);
                let flags = v.cpu.flags();
                assert_eq!(v.run(), Ok(update(seed as u32, input, width)), "{code:x?}");
                assert_eq!(v.cpu.flags(), flags);
                assert_eq!(v.cpu.gpr[3], rbx);
            }
            if src == 3 {
                v.cpu.gpr[0] = u64::MAX;
                v.cpu.gpr[3] = 0x7200_0000_0000;
                assert!(v.run().unwrap_err().contains("memory access"));
                assert_eq!(v.cpu.gpr[0], u64::MAX);
            }
        }
    }
}

#[test]
fn bmi2_shifts_mask_counts_and_preserve_flags_when_operands_alias() {
    let values = [0, 1, 31, 32, 63, 64, 127, 128, 255, 256, u64::MAX, 1 << 63];
    for wide in [false, true] {
        for op in [0x49, 0x4b, 0x4a, 0x7b] {
            for src in [0xc3, 3] {
                for dst in [0, 3, 6] {
                    for &count in &values {
                        let vex = op | if wide { 0x80 } else { 0 };
                        let modrm = src | (dst << 3);
                        let code = if op == 0x7b {
                            vec![0xc4, 0xe3, vex, 0xf0, modrm, count as u8, 0xc3]
                        } else {
                            vec![0xc4, 0xe2, vex, 0xf7, modrm, 0xc3]
                        };
                        let mut v = vm(&code);
                        let addr = v.image.gs + 0x503;
                        let p = v.image.offset(addr, 8).unwrap();
                        for x in [0xabcd_abcd_ee11_0f11_u64, 0xabcd_abcd_7711_0f11] {
                            v.cpu.gpr[3] = if src == 3 { addr } else { x };
                            v.cpu.gpr[6] = count;
                            v.image.mem[p..p + 8].copy_from_slice(&x.to_le_bytes());
                            v.cpu.set_flags(0x8d5);
                            let flags = v.cpu.flags();
                            let k = (count & if wide { 63 } else { 31 }) as u32;
                            let want = if wide {
                                match op {
                                    0x49 => x << k,
                                    0x4b => x >> k,
                                    0x4a => ((x as i64) >> k) as u64,
                                    _ => x.rotate_right(k),
                                }
                            } else {
                                let word = x as u32;
                                u64::from(match op {
                                    0x49 => word << k,
                                    0x4b => word >> k,
                                    0x4a => ((word as i32) >> k) as u32,
                                    _ => word.rotate_right(k),
                                })
                            };
                            v.run().unwrap();
                            assert_eq!(v.cpu.gpr[dst as usize], want, "{code:x?}");
                            assert_eq!(v.cpu.flags(), flags);
                        }
                    }
                }
            }
        }
    }
}
