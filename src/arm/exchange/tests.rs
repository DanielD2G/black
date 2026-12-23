use crate::tests::vm;

fn flags(a: u64, b: u64, c: u64, bits: u32, add: bool) -> u64 {
    let sign = 1u64 << (bits - 1);
    let overflow = (if add { !(a ^ b) } else { a ^ b }) & (a ^ c) & sign != 0;
    u64::from(if add { c < a } else { a < b })
        | (u64::from((c as u8).count_ones().is_multiple_of(2)) << 2)
        | ((a ^ b ^ c) & 16)
        | (u64::from(c == 0) << 6)
        | (u64::from(c & sign != 0) << 7)
        | (u64::from(overflow) << 11)
}

#[test]
fn compare_and_exchange_status_width_and_aliases() {
    for add in [false, true] {
        for bits in [8u32, 16, 32, 64] {
            for mode in 0..=4 {
                let mem = mode < 2;
                let lock = mode == 1;
                let mut code = Vec::new();
                if lock {
                    code.push(0xf0);
                }
                if bits == 16 {
                    code.push(0x66);
                }
                if bits == 64 {
                    code.push(0x48);
                }
                let op = if add { 0xc0 } else { 0xb0 } + u8::from(bits != 8);
                let reg = if bits == 8 { 4 } else { 6 };
                let dest = match mode {
                    0 | 1 => 3,
                    2 => 0xc3,
                    3 => 0xc0,
                    _ => 0xc0 | reg,
                };
                code.extend([0x0f, op, dest | reg << 3, 0xc3]);
                let mut v = vm(&code);
                let addr = v.image.gs + if lock { 0x500 } else { 0x501 };
                let mask = u64::MAX >> (64 - bits);
                let sign = 1u64 << (bits - 1);
                let operands = [0, 1, 15, 16, sign, sign - 1, sign + 1, mask];
                for a in operands {
                    for b in operands {
                        for d in operands {
                            let high = 0xcafe_7788_3311_0000 & !mask;
                            let initial = high | a | if bits == 8 { b << 8 } else { 0 };
                            v.cpu.gpr[0] = initial;
                            v.cpu.gpr[6] = high | b;
                            v.cpu.gpr[3] = if mem { addr } else { high | d };
                            v.image
                                .put64(addr, 0xabcd_7766_5544_3300 & !mask | d)
                                .unwrap();
                            let dst = match mode {
                                3 => a,
                                4 => b,
                                _ => d,
                            };
                            let lhs = if add { b } else { a };
                            let calc = if add {
                                lhs.wrapping_add(dst)
                            } else {
                                lhs.wrapping_sub(dst)
                            } & mask;
                            let mut expected = [initial, v.cpu.gpr[3], v.cpu.gpr[6]];
                            let mut expected_mem = v.image.read64(addr).unwrap();
                            let mut set = |k: usize, x: u64| {
                                if k == 2 && bits == 8 {
                                    expected[0] = expected[0] & !0xff00 | x << 8;
                                } else {
                                    expected[k] =
                                        x | if bits < 32 { expected[k] & !mask } else { 0 };
                                }
                            };
                            if add {
                                set(2, dst);
                            }
                            if add || a == dst {
                                let new = if add { calc } else { b };
                                if mem {
                                    expected_mem = expected_mem & !mask | new;
                                } else {
                                    set(
                                        match mode {
                                            3 => 0,
                                            4 => 2,
                                            _ => 1,
                                        },
                                        new,
                                    );
                                }
                            } else {
                                set(0, dst);
                            }
                            v.run().unwrap();
                            assert_eq!(
                                [v.cpu.gpr[0], v.cpu.gpr[3], v.cpu.gpr[6]],
                                expected,
                                "{code:x?} {a} {b} {d}"
                            );
                            assert_eq!(
                                v.cpu.flags() & 0x8d5,
                                flags(lhs, dst, calc, bits, add),
                                "{code:x?} {a} {b} {d}"
                            );
                            assert_eq!(v.image.read64(addr).unwrap(), expected_mem);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn split_locked_words_update_exactly_two_bytes_and_keep_source_width() {
    for op in [0xb1, 0xc1] {
        let mut v = vm(&[0xf0, 0x66, 0x0f, op, 0x33, 0xc3]);
        let p = v.image.gs + 0x501;
        v.cpu.gpr[3] = p;
        v.cpu.gpr[0] = 0x1234;
        v.cpu.gpr[6] = 0xbeef;
        v.cpu.set_flags(0xcd5);
        v.image.put64(p - 1, 0x7654_3210_ff12_34aa).unwrap();
        v.run().unwrap();
        let add = op == 0xc1;
        let value = if add { 0xd123 } else { 0xbeef };
        assert_eq!(v.cpu.gpr[0], 0x1234);
        assert_eq!(v.cpu.gpr[6], if add { 0x1234 } else { 0xbeef });
        assert_eq!(
            v.image.read64(p - 1).unwrap(),
            0x7654_3210_ff00_00aa | (value << 8)
        );
        assert_eq!(v.cpu.flags() & 0x40 != 0, !add);
    }
}

#[test]
fn locked_byte_and_word_alu_match_unlocked_status_and_preserve_neighbours() {
    for word in [false, true] {
        for (op, imm) in [
            (0x00, 0),
            (0x08, 1),
            (0x20, 4),
            (0x28, 5),
            (0x30, 6),
            (0xfe, 0),
            (0xfe, 1),
        ] {
            for immediate in [false, true] {
                if op == 0xfe && immediate {
                    continue;
                }
                let mut code = vec![0xf0];
                if word {
                    code.push(0x66);
                }
                if immediate {
                    code.extend([if word { 0x83 } else { 0x80 }, imm << 3 | 3, 0x91]);
                } else if op == 0xfe {
                    code.extend([op + u8::from(word), imm << 3 | 3]);
                } else {
                    code.extend([op + u8::from(word), if word { 0x33 } else { 0x23 }]);
                }
                code.push(0xc3);
                let mut locked = vm(&code);
                let mut plain = vm(&code[1..]);
                for c in [0, 1] {
                    for value in [0, 1, 15, 16, 127, 128, 255, 256, 32767, 32768, 65535] {
                        for src in [0, 1, 0x7f, 0x80, 0xff, 0x7fff, 0x8000, 0xffff] {
                            let mut observed = None;
                            for v in [&mut plain, &mut locked] {
                                let p = v.image.gs + 0x540;
                                v.image.put64(p, 0xabc0_dead_beef_0000 | value).unwrap();
                                v.cpu.set_flags(0xcd4 | c);
                                v.cpu.gpr[0] = src << 8;
                                v.cpu.gpr[6] = src;
                                v.cpu.gpr[3] = p;
                                v.run().unwrap();
                                let result = (
                                    v.cpu.flags(),
                                    v.image.read64(p).unwrap(),
                                    v.cpu.gpr[0],
                                    v.cpu.gpr[6],
                                );
                                if let Some(expected) = observed {
                                    assert_eq!(
                                        result, expected,
                                        "{code:x?}, v={value}, s={src}, c={c}"
                                    );
                                }
                                observed = Some(result);
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn unaligned_concurrent_access_retries_at_the_exact_instruction() {
    use crate::native::{Dispatch, Pages};
    for op in [
        &[0xf0, 0x48, 0x11, 0x33][..], // lock adc [rbx],rsi
        &[0x48, 0x87, 0x33],           // xchg [rbx],rsi
        &[0x48, 0x0f, 0xb1, 0x33],     // cmpxchg [rbx],rsi
        &[0xf0, 0x0f, 0xc7, 0x0b],     // lock cmpxchg8b [rbx]
    ] {
        let bytes = [&[0xf9][..], op].concat(); // stc
        let mut v = vm(&bytes);
        let ip = v.image.entry;
        let mut pages = Pages::new();
        let mut table = Dispatch::new();
        let block = crate::arm::translate(
            ip,
            &bytes,
            false,
            &mut pages,
            &mut table,
            &Default::default(),
        )
        .unwrap()
        .next()
        .unwrap()
        .1;
        let addr = v.image.gs + 0x53f;
        v.image.put64(addr, 10).unwrap();
        v.cpu.gpr[0] = 10;
        v.cpu.gpr[3] = addr;
        v.cpu.gpr[6] = 7;
        v.cpu.set_flags(0x8d4);
        let flags = v.cpu.flags();
        let regs = v.cpu.gpr;
        v.cpu.concurrent = 1;
        v.cpu.remaining = 10;
        let next = block.code.run(&mut v.cpu, &mut v.image, &table);
        assert_eq!((next, v.cpu.trap, v.cpu.completed), (ip + 1, 11, 1));
        assert_eq!((v.cpu.steps, v.cpu.remaining), (0, 10));
        assert_eq!(v.image.read64(addr), Ok(10));
        assert_eq!(v.cpu.gpr, regs);
        assert_eq!(v.cpu.flags(), flags | 1);
        assert_eq!(v.cpu.dirty, 0);
    }
}

#[test]
fn aligned_lse_paths_emit_acquire_release_operations() {
    use super::{Decoder, DecoderOptions, Emit};
    if !super::lse() {
        return;
    }
    for (bytes, word) in [
        (&[0x48, 0x87, 0x33][..], 0xf8e781a5),         // SWPAL
        (&[0xf0, 0x66, 0x0f, 0xc1, 0x33], 0x78e601a5), // LDADDALH
        (&[0x0f, 0xb0, 0x33], 0x08e5fda7),             // CASALB
        (&[0xf0, 0x0f, 0xc7, 0x0b], 0xc8e5fda7),       // CASAL
        (&[0xf0, 0x48, 0x0f, 0xc7, 0x0b], 0x4866fda8), // CASPAL
        (&[0xf0, 0x0f, 0xab, 0x33], 0x38e831a5),       // LDSETALB
        (&[0xf0, 0x0f, 0xb3, 0x33], 0x38e811a5),       // LDCLRALB
        (&[0xf0, 0x0f, 0xbb, 0x33], 0x38e821a5),       // LDEORALB
        (&[0xf0, 0x11, 0x33], 0xb8e801a5),             // ADC via LDADDAL
        (&[0xf0, 0x19, 0x33], 0xb8e801a5),             // SBB via LDADDAL
        (&[0xf0, 0xf7, 0x1b], 0x88e5fda7),             // NEG via CASAL
        (&[0xf0, 0xf7, 0x13], 0xb8e821a5),             // NOT via LDEORAL
    ] {
        let i = Decoder::new(64, bytes, DecoderOptions::NONE).decode();
        let mut e = Emit::default();
        e.instruction(&i, bytes).unwrap();
        assert!(e.words.contains(&word), "{bytes:x?} missing {word:08x}");
    }
}
