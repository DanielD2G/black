use super::*;
use crate::tests::vm;
use number::{SIGN, arithmetic, integer, real, to_real};

#[test]
fn fex_x87_constants_and_register_destinations() {
    let mut v = vm(&[
        0xd9, 0xe8, 0xd9, 0xe9, 0xd9, 0xea, 0xd9, 0xeb, 0xd9, 0xec, 0xd9, 0xed, 0xd9, 0xee, 0xc3,
    ]);
    v.run().unwrap();
    assert_eq!(
        v.cpu.x87.stack,
        [
            [0; 10],
            [0; 10],
            pack(0xb17217f7d1cf79ac, 0x3ffe),
            pack(0x9a209a84fbcff799, 0x3ffd),
            pack(0xc90fdaa22168c235, 0x4000),
            pack(0xb8aa3b295c17f0bc, 0x3fff),
            pack(0xd49a784bcd1b8afe, 0x4000),
            integer(1)
        ]
    );
    for (op, a, b, expected) in [
        (0xe1, 1, 2, 1),
        (0xe9, 1, 2, -1),
        (0xf9, 8, 2, 4),
        (0xf1, 2, 8, 4),
        (0xc1, 2, 1, 3),
        (0xc9, 2, 3, 6),
    ] {
        for prefix in [0xdc, 0xde] {
            let mut v = vm(&[0xdb, 3, 0xdb, 0x43, 4, prefix, op, 0xc3]);
            let base = v.image.gs + 0x400;
            v.cpu.gpr[3] = base;
            v.image.put64(base, a | (b << 32)).unwrap();
            v.run().unwrap();
            assert_eq!(v.cpu.x87.stack[7], integer(expected), "{prefix:x} {op:x}");
            assert_eq!(v.cpu.x87.used, if prefix == 0xdc { 192 } else { 128 });
        }
    }
}

#[test]
fn fex_memory_integer_add_and_divide_by_zero() {
    for n in [-2i32, 2] {
        let mut v = vm(&[0xdd, 3, 0xda, 0x43, 8, 0xdb, 0x7b, 12, 0xc3]);
        let base = v.image.gs + 0x403;
        v.cpu.gpr[3] = base;
        v.image.put64(base, 1f64.to_bits()).unwrap();
        v.image.put64(base + 8, n as u64).unwrap();
        v.run().unwrap();
        let p = v.image.offset(base + 12, 10).unwrap();
        assert_eq!(&v.image.mem[p..p + 10], &integer(i64::from(n) + 1));
    }
    let mut v = vm(&[0xd9, 0xee, 0xd9, 0xe8, 0xd8, 0xf1, 0xdf, 0xe0, 0xc3]);
    assert_eq!(v.run().unwrap() & 0x3f, 4);
    assert_eq!(v.cpu.x87.stack[6], pack(INTEGER, SPECIAL));
    let mut v = vm(&[0xd9, 0xee, 0xd9, 0xe8, 0xd8, 0xf1, 0xc3]);
    v.cpu.x87_control &= !4;
    assert_eq!(v.run().unwrap_err(), "unmasked x87 exception");
    assert_eq!(v.cpu.x87.stack[6], integer(1));
}

#[test]
fn memory_width_rounding_and_exception_order() {
    for split in [true, false] {
        for (rc, n) in [(0, -2), (1, -2), (2, -1), (3, -1)] {
            let mut v = vm(&[0xd9, 3, 0xdd, 0x53, 4, 0xdf, 0x53, 12, 0xdb, 0x4b, 14, 0xc3]);
            v.split_stores = split;
            let base = v.image.gs + 0x403;
            v.cpu.gpr[3] = base;
            v.cpu.x87_control |= rc << 10;
            v.image.put64(base, (-1.5f32).to_bits().into()).unwrap();
            v.image.put64(base + 12, u64::MAX).unwrap();
            v.run().unwrap();
            assert_eq!(v.image.read64(base + 4), Ok((-1.5f64).to_bits()));
            assert_eq!(v.image.read64(base + 12), Ok(n as u64));
            assert_eq!(v.cpu.x87.used, 0);
            assert_eq!(v.cpu.x87.status & 0x3f, 32);
        }
    }
    let mut v = vm(&[0xd9, 0xeb, 0xdb, 0x1b, 0xc3]);
    v.cpu.gpr[3] = v.image.gs + 0x400;
    v.cpu.x87_control &= !32;
    v.image.put64(v.cpu.gpr[3], 678).unwrap();
    assert_eq!(v.run().unwrap_err(), "unmasked x87 exception");
    assert_eq!(v.image.read64(v.cpu.gpr[3]), Ok(678));
    assert_eq!(v.cpu.x87.used, 128);
    let mut v = vm(&[0xd9, 0xeb, 0xd9, 0x1b, 0xc3]);
    v.cpu.gpr[3] = 0;
    assert!(v.run().unwrap_err().contains("memory access"));
    assert_eq!(v.cpu.x87.used, 128);
}

#[test]
fn compare_status_flags_and_moves() {
    let mut v = vm(&[
        0xd9, 0xe8, 0xd9, 0xee, 0xdb, 0xf1, 0xda, 0xc1, 0xdf, 0xe9, 0xc3,
    ]);
    v.run().unwrap();
    assert_eq!(v.cpu.flags() & 0x8d5, 64);
    assert_eq!(v.cpu.x87.used, 128);
    assert_eq!(v.cpu.x87.stack[6], integer(1));
    let mut v = vm(&[0xd9, 0xe8, 0xd9, 0xee, 0xde, 0xd9, 0xc3]);
    v.run().unwrap();
    assert_eq!(v.cpu.x87.used, 0);
    assert_eq!(v.cpu.x87.status, C0);
    for (m, ie) in [(0xe9, 0), (0xf1, 1)] {
        let mut v = vm(&[0xd9, 0xe8, 0xdb, 0x2b, 0xdb, m, 0xc3]);
        let base = v.image.gs + 0x400;
        v.cpu.gpr[3] = base;
        let p = v.image.offset(base, 10).unwrap();
        v.image.mem[p..p + 10].copy_from_slice(&INDEFINITE);
        v.run().unwrap();
        assert_eq!(v.cpu.flags() & 0x8d5, 69);
        assert_eq!(v.cpu.x87.status & 1, ie);
    }
}

#[test]
fn precision_control_and_halfway() {
    let a = integer(1 << 53);
    let b = integer(1);
    assert_eq!(
        arithmetic(M::Fadd, a, b, 0x37f),
        (integer((1 << 53) + 1), 0)
    );
    assert_eq!(arithmetic(M::Fadd, a, b, 0x27f), (a, 32));
    assert_eq!(
        arithmetic(M::Fadd, a, b, 0xa7f),
        (integer((1 << 53) + 2), C1 | 32)
    );
    assert_eq!(arithmetic(M::Fsub, a, a, 0x77f), (pack(0, SIGN), 0));
    assert_eq!(number::sqrt(integer(16), 0x37f), (integer(4), 0));
    assert_eq!(
        number::sqrt(integer(2), 0x37f).0,
        pack(0xb504f333f9de6484, 0x3fff)
    );
    assert_eq!(number::to_int(integer(i64::MIN), 8, 0x37f), (1 << 63, 0));
    assert_eq!(number::to_int(integer(32768), 2, 0x37f), (32768, 1));
}

#[test]
fn binary64_reference_across_exponents() {
    let mut seed = 0x421f18a84b5137u64;
    let mut sample = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        f64::from_bits(seed)
    };
    for _ in 0..10000 {
        let (x, y) = (sample(), sample());
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        let (a, b) = (real(x.to_bits(), 8).0, real(y.to_bits(), 8).0);
        assert_eq!(to_real(a, 8, 0x37f).0, x.to_bits());
        assert_eq!(to_real(a, 4, 0x37f).0, u64::from((x as f32).to_bits()));
        for (op, want) in [
            (M::Fadd, x + y),
            (M::Fsub, x - y),
            (M::Fmul, x * y),
            (M::Fdiv, x / y),
        ] {
            if want.is_normal() {
                let r = arithmetic(op, a, b, 0x27f).0;
                assert_eq!(to_real(r, 8, 0x37f).0, want.to_bits(), "{x} {op:?} {y}");
            }
        }
    }
}

#[test]
fn fex_scale_extract_and_nearest_remainder() {
    let mut v = vm(&[0xdd, 3, 0xdd, 0x43, 8, 0xd9, 0xfd, 0xd9, 0xf4, 0xc3]);
    let base = v.image.gs + 0x400;
    v.cpu.gpr[3] = base;
    v.image.put64(base, (-6.5f64).to_bits()).unwrap();
    v.image.put64(base + 8, 64f64.to_bits()).unwrap();
    v.run().unwrap();
    assert_eq!(v.cpu.x87.stack[5], integer(1));
    assert_eq!(v.cpu.x87.stack[6], integer(0));
    let mut v = vm(&[0xd9, 0xee, 0xd9, 0xe0, 0xd9, 0xf4, 0xc3]);
    v.run().unwrap();
    assert_eq!(v.cpu.x87.stack[7], pack(INTEGER, SIGN | SPECIAL));
    assert_eq!(v.cpu.x87.stack[6], pack(0, SIGN));
    let mut v = vm(&[0xdb, 3, 0xdb, 0x43, 4, 0xd9, 0xf5, 0xc3]);
    v.cpu.gpr[3] = base;
    v.image.put64(base, 7 | ((-11i64 as u64) << 32)).unwrap();
    v.run().unwrap();
    assert_eq!(v.cpu.x87.stack[6], integer(3));
    assert_eq!(v.cpu.x87.status & (C0 | C1 | C2 | C3), C3);
    for n in 1..100 {
        for d in 1..10 {
            let q = (n as f64 / d as f64).round_ties_even() as i64;
            assert_eq!(reduce(integer(n), integer(d), true).0, integer(n - q * d));
        }
    }
}

#[test]
fn environment_sizes_and_pending_wait() {
    for short in [false, true] {
        for full in [false, true] {
            let mut code = vec![0xd9, 0xee, 0xd9, 0xeb];
            if short {
                code.push(0x66);
            }
            code.extend_from_slice(&[if full { 0xdd } else { 0xd9 }, 0x33]);
            code.extend_from_slice(&[0xd9, 0xe8]);
            if short {
                code.push(0x66);
            }
            code.extend_from_slice(&[if full { 0xdd } else { 0xd9 }, 0x23, 0xc3]);
            let mut v = vm(&code);
            let base = v.image.gs + 0x403;
            v.cpu.gpr[3] = base;
            let p = v.image.offset(base, 109).unwrap();
            v.image.mem[p..p + 109].fill(0xaa);
            v.run().unwrap();
            let step = if short { 2 } else { 4 };
            let len = 7 * step + if full { 80 } else { 0 };
            assert_eq!(v.image.mem[p + len], 0xaa);
            assert_eq!(
                &v.image.mem[p + 2 * step..p + 2 * step + 2],
                &0x4fffu16.to_le_bytes()
            );
            assert_eq!(v.cpu.x87.used, 192);
            assert_eq!(v.cpu.x87.top(), 6);
            assert_eq!(v.cpu.x87.stack[6], pack(0xc90fdaa22168c235, 0x4000));
            assert_eq!(v.cpu.x87.stack[7], integer(0));
        }
    }
    let mut v = vm(&[0x9b, 0xdb, 0xe3, 0xc3]);
    v.cpu.x87.status = 0x8081;
    assert_eq!(v.run().unwrap_err(), "unmasked x87 exception");
}

#[test]
fn init_empties_the_stack_but_keeps_the_physical_registers() {
    for op in [&[0xdb, 0xe3][..], &[0xdd, 0x33], &[0x66, 0xdd, 0x33]] {
        let mut code = op.to_vec();
        code.extend([0x0f, 0xae, 0x07]); // fxsave [rdi]
        code.extend([0x0f, 0x7f, 0x3e, 0xc3]); // movq [rsi], mm7
        let mut v = vm(&code);
        let base = v.image.gs + 0x400;
        v.cpu.gpr[3] = base;
        v.cpu.gpr[6] = base + 112;
        v.cpu.gpr[7] = base + 128;
        v.cpu.x87_control = 0x77f;
        let regs = std::array::from_fn(|i| integer(i as i64 + 1));
        v.cpu.x87 = State {
            status: TOP | C0 | C1 | 0x8081,
            used: 0xf0,
            stack: regs,
            opcode: 0x7ff,
            ip: 0x4007,
            operand: 0x1234,
        };
        v.run().unwrap();
        assert_eq!(v.image.read64(base + 128), Ok(0x37f), "{op:x?}");
        assert_eq!(v.image.read64(base + 112), Ok(split(regs[7]).0), "{op:x?}");
        assert_eq!(v.cpu.x87_control, 0x37f);
        assert_eq!(
            v.cpu.x87,
            State {
                stack: regs,
                used: 255,
                ..State::default()
            }
        );
    }
}

#[test]
fn mmx_fnsave_classifies_occupied_registers() {
    let mut v = vm(&[
        0xdb, 0xe3, 0xd9, 0xeb, 0xd9, 0xe8, 0x0f, 0x6f, 0xef, 0xdd, 0x33, 0xc3,
    ]);
    let base = v.image.gs + 0x400;
    v.cpu.gpr[3] = base;
    v.run().unwrap();
    let p = v.image.offset(base, 108).unwrap();
    let data = &v.image.mem[p..p + 108];
    assert_eq!(u16::from_le_bytes([data[4], data[5]]) & TOP, 0);
    assert_eq!(u16::from_le_bytes([data[8], data[9]]), 0x0955);
    let pi = 0xc90fdaa22168c235;
    assert_eq!(&data[78..88], &pack(pi, 0xffff));
    assert_eq!(&data[88..98], &integer(1));
    assert_eq!(&data[98..108], &pack(pi, 0x4000));
    assert_eq!(v.cpu.x87.used, 0);
    assert_eq!(v.cpu.x87.stack[5], pack(pi, 0xffff));
}

#[test]
fn bcd_roundtrip_negative_zero_and_overflow() {
    let mut v = vm(&[0xdf, 0x23, 0xdf, 0x73, 10, 0xc3]);
    let base = v.image.gs + 0x401;
    v.cpu.gpr[3] = base;
    let p = v.image.offset(base, 20).unwrap();
    let digits = pack(0x0506070801020304, 0x8012);
    v.image.mem[p..p + 10].copy_from_slice(&digits);
    v.run().unwrap();
    assert_eq!(&v.image.mem[p + 10..p + 20], &digits);
    assert_eq!(number::bcd(pack(0, SIGN), 0x37f), (pack(0, SIGN), 0));
    assert_eq!(
        number::bcd(integer(1_000_000_000_000_000_000), 0x37f),
        (INDEFINITE, 1)
    );
}

#[test]
fn fex_transcendentals() {
    let one = integer(1);
    for (op, x, want) in [
        (0xf0, integer(0), integer(0)),
        // FEX D9_F2 is one ulp above the nearest extended value for tan(1).
        (0xf2, one, pack(0xc75922e5f71d2dc5, 0x3fff)),
        (0xfb, one, pack(0xd76aa47848677021, 0x3ffe)),
        (0xfe, one, pack(0xd76aa47848677021, 0x3ffe)),
        (0xff, integer(2), pack(0xd51132ba9b902522, 0xbffd)),
    ] {
        let mut v = vm(&[0xdb, 0x2b, 0xd9, op, 0xc3]);
        let base = v.image.gs + 0x400;
        v.cpu.gpr[3] = base;
        let p = v.image.offset(base, 10).unwrap();
        v.image.mem[p..p + 10].copy_from_slice(&x);
        v.run().unwrap();
        assert_eq!(v.cpu.x87.stack[7], want, "{op:x}");
        if op == 0xf2 {
            assert_eq!(v.cpu.x87.stack[6], one);
        }
        if op == 0xfb {
            assert_eq!(v.cpu.x87.stack[6], pack(0x8a51407da8345c92, 0x3ffe));
        }
    }
    for (op, x, y, want) in [
        (0xf1, 16, 2, integer(8)),
        (0xf9, 15, 2, integer(8)),
        (0xf3, 0, 7, pack(0xc90fdaa22168c235, 0x3fff)),
    ] {
        let mut v = vm(&[0xdb, 3, 0xdb, 0x43, 4, 0xd9, op, 0xc3]);
        let base = v.image.gs + 0x400;
        v.cpu.gpr[3] = base;
        v.image.put64(base, y | (x << 32)).unwrap();
        v.run().unwrap();
        assert_eq!(v.cpu.x87.stack[7], want, "{op:x}");
        assert_eq!(v.cpu.x87.used, 128);
    }
}

#[test]
fn logarithms_agree_on_adjacent_extended_values_at_one() {
    for (x, delta, lo, exp) in [
        (
            pack(INTEGER + 1, 0x3fff),
            pack(INTEGER, 0x3fc0),
            0xb8aa3b295c17f0bb,
            0x3fc0,
        ),
        (
            pack(u64::MAX, 0x3ffe),
            pack(INTEGER, 0xbfbf),
            0xb8aa3b295c17f0bc,
            0xbfbf,
        ),
    ] {
        for y in [1, -1] {
            let e = exp ^ if y < 0 { SIGN } else { 0 };
            for rc in 0..4 {
                let cw = 0x37f | (rc << 10);
                let up = matches!((rc, e & SIGN), (1, SIGN) | (2, 0));
                let expected = pack(lo + u64::from(up), e);
                for (op, input) in [(0xf1, x), (0xf9, delta)] {
                    let mut v = vm(&[0xd9, op, 0xc3]);
                    v.cpu.x87_control = cw;
                    v.cpu.x87.stack[0] = input;
                    v.cpu.x87.stack[1] = integer(y);
                    v.cpu.x87.used = 3;
                    v.run().unwrap();
                    assert_eq!(v.cpu.x87.stack[1], expected, "{op:x} {y} {cw:x}");
                    assert_eq!(v.cpu.x87.used, 2);
                    assert_eq!(v.cpu.x87.status, 0x0820 | if up { C1 } else { 0 });
                }
            }
        }
    }
}

#[test]
fn fex_transcendental_rounding() {
    let x = pack(0x8222_2222_2222_2222, 0x3fff);
    for pc in [0x000, 0x200, 0x300] {
        for rc in 0..4 {
            let cw = pc | (rc << 10) | 0x7f;
            let down = u64::from(rc & 1 != 0);
            let up = u64::from(rc == 2);
            for (m, v) in [
                (M::Fsin, pack(0xd9b11c39ec002fd9 - down, 0x3ffe)),
                (M::Fcos, pack(0x86b5441382debef5 - down, 0x3ffe)),
                (M::Fptan, pack(0xced9f672ba44b549 + up, 0x3fff)),
            ] {
                assert_eq!(transcendental::unary(m, x, cw).0, v, "{m:?} {cw:x}");
            }
            assert_eq!(
                transcendental::binary(M::Fyl2x, integer(64), x, cw).0,
                pack(0xc333333333333333, 0x4001)
            );
            assert_eq!(
                transcendental::binary(M::Fyl2xp1, integer(64), x, cw).0,
                pack(0xc3ed7db72edb35da + up, 0x4001)
            );
        }
    }
}

#[test]
fn transcendental_boundaries() {
    let cw = 0x37f;
    for op in [M::Fsin, M::Fcos, M::Fptan, M::Fsincos] {
        assert_eq!(transcendental::unary(op, pack(INTEGER, SPECIAL), cw).2, 1);
        assert_eq!(transcendental::unary(op, pack(INTEGER, 0x403e), cw).2, C2);
    }
    let mut v = vm(&[0xdb, 0x2b, 0xd9, 0xfb, 0xc3]);
    let base = v.image.gs + 0x400;
    v.cpu.gpr[3] = base;
    let p = v.image.offset(base, 10).unwrap();
    let x = pack(INTEGER, 0x403e);
    v.image.mem[p..p + 10].copy_from_slice(&x);
    v.run().unwrap();
    assert_eq!(v.cpu.x87.stack[7], x);
    assert_eq!(v.cpu.x87.used, 128);
    assert_eq!(v.cpu.x87.status & C2, C2);
    for e in [0, 1, 0x3fb0, 0x3fdc, 0x3fff, 0x403d, 0x7ffe, 0x7fff] {
        for sign in [0, SIGN] {
            for m in [INTEGER, INTEGER + 1, u64::MAX] {
                let x = pack(m, e | sign);
                for op in [M::Fsin, M::Fcos, M::Fptan, M::F2xm1] {
                    let (v, _, _) = transcendental::unary(op, x, cw);
                    assert!(!number::invalid(v));
                }
                for y in [
                    integer(0),
                    integer(1),
                    integer(-1),
                    pack(INTEGER, SPECIAL),
                    x,
                ] {
                    for op in [M::Fpatan, M::Fyl2x, M::Fyl2xp1] {
                        let (v, _) = transcendental::binary(op, x, y, cw);
                        assert!(!number::invalid(v));
                    }
                }
            }
        }
    }
}

#[test]
fn transcendental_reference_across_quadrants() {
    let cw = 0x37f;
    let raw = |v: f64| real(v.to_bits(), 8).0;
    let check = |v: Raw, want: f64| {
        let rounded = to_real(v, 8, cw).0;
        assert!(
            rounded.abs_diff(want.to_bits()) <= 2,
            "{} vs {want}",
            f64::from_bits(rounded)
        );
    };
    for n in -256..=256 {
        let x = f64::from(n) / 32.0;
        let y = 1.25 - x;
        let a = raw(x);
        let b = raw(y);
        for (op, want) in [(M::Fsin, x.sin()), (M::Fcos, x.cos()), (M::Fptan, x.tan())] {
            check(transcendental::unary(op, a, cw).0, want);
        }
        check(transcendental::binary(M::Fpatan, a, b, cw).0, y.atan2(x));
        if x > 0.0 {
            check(transcendental::binary(M::Fyl2x, a, b, cw).0, y * x.log2());
        }
        if x > -1.0 {
            check(
                transcendental::binary(M::Fyl2xp1, a, b, cw).0,
                y * (1.0 + x).log2(),
            );
        }
        if x.abs() <= 1.0 {
            check(
                transcendental::unary(M::F2xm1, a, cw).0,
                (x * std::f64::consts::LN_2).exp_m1(),
            );
        }
    }
}

#[test]
fn stack_moves_and_examination() {
    let mut v = vm(&[
        0xd9, 0xe8, 0xd9, 0xeb, 0xd9, 0xc1, 0xd9, 0xc9, 0xd9, 0xfc, 0xd9, 0xe0, 0xdd, 0xd2, 0xdf,
        0xc0, 0xdd, 0xd8, 0xd9, 0xe5, 0xc3,
    ]);
    v.run().unwrap();
    assert_eq!(v.cpu.x87.used, 128);
    assert_eq!(v.cpu.x87.stack[7], integer(-3));
    assert_eq!(v.cpu.x87.status & (C0 | C1 | C2 | C3), C1 | C2);
    for (op, bit) in [(0xc1, 1), (0xc9, 64), (0xd1, 65), (0xd9, 4)] {
        for flags in [0, 1, 4, 64, 69] {
            for prefix in [0xda, 0xdb] {
                let mut v = vm(&[0xd9, 0xe8, 0xd9, 0xee, prefix, op, 0xc3]);
                v.cpu.set_flags(flags);
                v.run().unwrap();
                let take = (flags & bit != 0) ^ (prefix == 0xdb);
                assert_eq!(v.cpu.x87.stack[6], integer(i64::from(take)));
                assert_eq!(v.cpu.flags() & 69, flags);
            }
        }
    }
}

#[test]
fn fex_invalid_integer_stores_and_negative_sqrt() {
    for (prefix, modrm, size) in [(0xdf, 0x1b, 2), (0xdb, 0x1b, 4), (0xdf, 0x3b, 8)] {
        for x in [INDEFINITE, pack(INTEGER, SPECIAL), pack(INTEGER, 0x403e)] {
            let mut v = vm(&[0xdb, 0x2b, prefix, modrm, 0xc3]);
            let base = v.image.gs + 0x403;
            v.cpu.gpr[3] = base;
            let p = v.image.offset(base, 10).unwrap();
            v.image.mem[p..p + 10].copy_from_slice(&x);
            v.run().unwrap();
            assert_eq!(v.cpu.x87.status & 0x3f, 1);
            assert_eq!(v.cpu.x87.used, 0);
            assert_eq!(
                &v.image.mem[p..p + size],
                &(1u64 << (size * 8 - 1)).to_le_bytes()[..size]
            );
            assert_eq!(&v.image.mem[p + size..p + 10], &x[size..]);
        }
    }
    let mut v = vm(&[0xd9, 0xe8, 0xd9, 0xe0, 0xd9, 0xfa, 0xc3]);
    v.run().unwrap();
    assert_eq!(v.cpu.x87.stack[7], INDEFINITE);
    assert_eq!(v.cpu.x87.status & 0x3f, 1);
}

#[test]
fn pending_error_precedes_access_and_does_not_change_site() {
    for bytes in [
        [0xd9, 3],
        [0xdb, 0x3b],
        [0xd9, 0xe8],
        [0xd9, 0xf8],
        [0xd9, 0xd0],
    ] {
        let mut v = vm(&[bytes[0], bytes[1], 0xc3]);
        v.cpu.gpr[3] = 0;
        v.cpu.x87.status = 0x8081;
        let saved = v.cpu.x87.clone();
        assert_eq!(v.run().unwrap_err(), "unmasked x87 exception");
        assert_eq!(v.cpu.x87, saved);
    }
    let mut v = vm(&[0xdb, 0xe2, 0xd9, 0xe8, 0xc3]);
    v.cpu.x87.status = 0x8081;
    v.run().unwrap();
    assert_eq!(v.cpu.x87.stack[7], integer(1));
}

#[test]
fn unmask_sticky_exception_delivers_at_next_waiting_instruction() {
    for op in [[0x9b, 0x90], [0xd9, 0xe8], [0xd9, 0x2b]] {
        let mut v = vm(&[0xd9, 0x2b, 0xdf, 0xe0, op[0], op[1], 0xc3]);
        v.cpu.gpr[3] = v.image.gs + 0x403;
        v.image.put64(v.cpu.gpr[3], 0x37e).unwrap();
        v.cpu.x87.status = 1;
        assert_eq!(v.run().unwrap_err(), "unmasked x87 exception");
        assert_eq!(v.cpu.gpr[0] & 0xffff, 0x8081);
        assert_eq!(v.cpu.x87_control, 0x37e);
        assert_eq!(v.cpu.x87.used, 0);
    }
}
