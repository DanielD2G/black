use crate::{pe::Window, tests::vm};
use iced_x86::Mnemonic::{self, Adc, Neg, Not, Sbb};

fn reference(m: Mnemonic, bits: u32, a: u64, b: u64, flags: u64) -> (u64, u64) {
    let mask = u64::MAX >> (64 - bits);
    if m == Not {
        return (!a & mask, flags);
    }
    let sign = 1u64 << (bits - 1);
    let (a, b, c) = if m == Neg {
        (0, a, 0)
    } else {
        (a, b & mask, i128::from(flags & 1))
    };
    let op = |x: i128, y: i128| if m == Adc { x + y + c } else { x - y - c };
    let signed = |x: u64| i128::from(x ^ sign) - i128::from(sign);
    let full = op(a.into(), b.into());
    let result = full as u64 & mask;
    let carry = !(0..=i128::from(mask)).contains(&full);
    let overflow = !(-i128::from(sign)..i128::from(sign)).contains(&op(signed(a), signed(b)));
    let auxiliary = !(0..16).contains(&op((a & 15).into(), (b & 15).into()));
    let status = flags & !0x8d5
        | u64::from(carry)
        | u64::from((result as u8).count_ones().is_multiple_of(2)) << 2
        | u64::from(auxiliary) << 4
        | u64::from(result == 0) << 6
        | u64::from(result & sign != 0) << 7
        | u64::from(overflow) << 11;
    (result, status)
}

#[test]
fn locked_arithmetic_matches_widened_values_and_flags() {
    for (bits, prefix) in [(8, &[][..]), (16, &[0x66]), (32, &[]), (64, &[0x48])] {
        let mask = u64::MAX >> (64 - bits);
        let sign = 1u64 << (bits - 1);
        let values = [0, 1, 15, 16, sign - 1, sign, sign + 1, mask - 1, mask];
        let wide = u8::from(bits != 8);
        for (m, opcode, reg) in [
            (Adc, 0x10, 2),
            (Sbb, 0x18, 3),
            (Not, 0xf6, 2),
            (Neg, 0xf6, 3),
        ] {
            let unary = matches!(m, Neg | Not);
            let src = if unary {
                reg
            } else if bits == 8 {
                4
            } else {
                6
            };
            let mut forms = vec![(vec![opcode + wide, src << 3 | 3], unary.then_some(0))];
            if !unary {
                let mut imm = vec![0x80 + wide, reg << 3 | 3];
                let size = (bits / 8).min(4) as usize;
                let value = i32::MIN >> (32 - size * 8);
                imm.extend(&value.to_le_bytes()[..size]);
                forms.push((imm, Some(value as u64)));
                if bits != 8 {
                    forms.push((vec![0x83, reg << 3 | 3, 0xff], Some(u64::MAX)));
                }
            }
            for (form, imm) in forms {
                let code = [&[0xf0], prefix, &form, &[0xc3]].concat();
                let mut v = vm(&code);
                let p = v.image.gs + 0x500;
                v.cpu.gpr[3] = p;
                for a in values {
                    for &b in if imm.is_some() {
                        imm.as_slice()
                    } else {
                        &values
                    } {
                        for input in [0, 1, 0xcd4, 0xcd5] {
                            let high = 0xaabb_ccdd_1122_3344 & !mask;
                            v.image.put64(p, high | a).unwrap();
                            v.cpu.gpr[0] = b << 8;
                            v.cpu.gpr[6] = b;
                            v.cpu.set_flags(input);
                            let (value, flags) = reference(m, bits, a, b, v.cpu.flags());
                            v.run().unwrap();
                            assert_eq!(
                                (v.image.read64(p).unwrap(), v.cpu.flags()),
                                (high | value, flags),
                                "{code:x?} a={a} b={b} input={input}"
                            );
                            assert_eq!((v.cpu.gpr[0], v.cpu.gpr[3], v.cpu.gpr[6]), (b << 8, p, b));
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn faults_preserve_memory_and_flags() {
    for (op, modrm) in [(0x11, 0x33), (0x19, 0x33), (0xf7, 0x1b), (0xf7, 0x13)] {
        for protection in [2, 4] {
            let mut v = vm(&[0xf0, 0x48, op, modrm, 0xc3]);
            let start = 0x5100_0000_0000;
            let offset = v.image.mem.len();
            v.image.mem.resize(offset + 4096, 0xa5);
            v.image.windows.push(Window {
                start,
                offset,
                size: 4096,
                protection,
            });
            v.cpu.gpr[3] = start + if protection == 4 { 4093 } else { 1 };
            v.cpu.gpr[6] = 5;
            v.cpu.set_flags(0xcd5);
            let flags = v.cpu.flags();
            assert!(v.run().is_err());
            assert_eq!(v.cpu.fault, v.cpu.gpr[3]);
            assert_eq!(v.ip, v.image.entry);
            assert_eq!(v.cpu.flags(), flags);
            assert_eq!(&v.image.mem[offset..offset + 4096], &[0xa5; 4096]);
        }
    }
}

#[test]
fn repeated_qword_updates_with_carry() {
    let measure = std::env::var_os("BLACK_MEASURE_LOCKED").is_some();
    let iterations: u32 = if measure { 1_000_000 } else { 256 };
    for (op, modrm) in [
        (0x01, 0x33),
        (0x11, 0x33),
        (0x19, 0x33),
        (0xf7, 0x1b),
        (0xf7, 0x13),
    ] {
        // mov ecx,n; stc; lock op [rbx],...; dec ecx; jnz stc; mov rax,[rbx]; ret
        let mut code = vec![0xb9];
        code.extend(iterations.to_le_bytes());
        code.extend([
            0xf9, 0xf0, 0x48, op, modrm, 0xff, 0xc9, 0x75, 0xf7, 0x48, 0x8b, 3, 0xc3,
        ]);
        let mut v = vm(&code);
        let p = v.image.gs + 0x500;
        v.cpu.gpr[3] = p;
        v.cpu.gpr[6] = 7;
        v.limit = 100_000_000;
        let n = u64::from(iterations);
        let expected = match op {
            0x01 => 123 + 7 * n,
            0x11 => 123 + 8 * n,
            0x19 => 123u64.wrapping_sub(8 * n),
            _ => 123,
        };
        let mut timings = Vec::new();
        for _ in 0..if measure { 8 } else { 1 } {
            v.image.put64(p, 123).unwrap();
            let start = std::time::Instant::now();
            let result = v.run();
            timings.push(start.elapsed().as_nanos());
            assert_eq!(result, Ok(expected));
            assert_eq!(v.image.read64(p), Ok(expected));
        }
        if measure {
            timings[1..].sort_unstable();
            println!(
                "LOCK {op:02x} {modrm:02x}, {iterations} iterations, warm median {} ns",
                timings[4]
            );
        }
    }
}

#[test]
fn lost_reservation_reloads_memory_and_reuses_the_original_carry() {
    use crate::arm::{Decoder, DecoderOptions, Emit, RET};
    use crate::native::{Dispatch, Pages};
    let mut pages = Pages::new();
    let table = Dispatch::new();
    for (op, m) in [(0x11, Adc), (0x19, Sbb)] {
        let code = [0xf0, 0x48, op, 0x33];
        let mut v = vm(&code);
        let p = v.image.gs + 0x500;
        v.image.put64(p, 0x8000_0000_0000_0000).unwrap();
        v.cpu.gpr[3] = p;
        v.cpu.gpr[6] = 0;
        v.cpu.set_flags(1);
        let (expected, flags) = reference(m, 64, v.image.read64(p).unwrap(), 0, v.cpu.flags());
        let i = Decoder::new(64, &code, DecoderOptions::NONE).decode();
        let mut e = Emit::default();
        e.instruction(&i, &code).unwrap();
        let load = e.words.iter().position(|&word| word == 0xc85ffda5).unwrap();
        // CLREX, MOV x5,#1, B past LDAXR. Only the first attempt uses stale data.
        e.words
            .splice(load..load, [0xd5033f5f, 0xd2800025, 0x14000002]);
        e.emit(RET);
        let native = pages.publish(&e.words).unwrap().entry(0);
        native.run(&mut v.cpu, &mut v.image, &table);
        assert_eq!(v.cpu.trap, 0);
        assert_eq!(
            (v.image.read64(p).unwrap(), v.cpu.flags()),
            (expected, flags)
        );
    }
}
