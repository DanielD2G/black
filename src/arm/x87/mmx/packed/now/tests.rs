use super::*;
use crate::tests::vm;

fn pair(lo: f32, hi: f32) -> u64 {
    u64::from(lo.to_bits()) | (u64::from(hi.to_bits()) << 32)
}

fn check(op: u8, a: u64, b: u64, expected: u64) {
    for mode in [0xf9, 0x3b, 0x3c, 0xff] {
        if mode == 0xff && a != b {
            continue;
        }
        let mut code = vec![0x0f, 0x0f, mode];
        if mode == 0x3c {
            code.push(0x73);
        }
        code.extend([op, 0xc3]);
        let mut v = vm(&code);
        v.cpu.x87.stack[7] = pack(a, 17);
        v.cpu.x87.stack[1] = pack(b, 23);
        v.cpu.x87.status = TOP | C0 | C2;
        v.cpu.x87.used = 0x40;
        let end = v.image.main_len;
        v.image.mem[end - 8..end].copy_from_slice(&b.to_le_bytes());
        v.cpu.gpr[3] = v.image.base + (end - 8) as u64 - if mode == 0x3c { 6 } else { 0 };
        v.cpu.gpr[6] = 3;
        v.cpu.set_flags(0xad7);
        let flags = v.cpu.flags();
        v.cpu.mxcsr = 0x4004;
        v.run().unwrap();
        assert_eq!(v.cpu.x87.stack[7], pack(expected, 0xffff), "{code:x?}");
        assert_eq!(v.cpu.x87.stack[1], pack(b, 23));
        assert_eq!(v.cpu.x87.used, 255);
        assert_eq!(v.cpu.x87.status, C0 | C2);
        assert_eq!(v.cpu.flags(), flags);
        assert_eq!(v.cpu.mxcsr, 0x4004);
        if mode < 0xc0 {
            v.cpu.gpr[3] += 1;
            v.cpu.x87.status = TOP | C1;
            v.cpu.x87.used = 2;
            let before = v.cpu.x87.clone();
            assert!(v.run().unwrap_err().contains("memory access"), "{code:x?}");
            assert_eq!(v.cpu.x87, before);
        }
    }
}

#[test]
fn arithmetic_horizontal_and_comparison_lanes() {
    let a = pair(3.5, -2.0);
    let b = pair(-4.0, 0.5);
    for (op, value) in [
        (0x8a, pair(5.5, -4.5)),
        (0x8e, pair(5.5, -3.5)),
        (0x90, 0xffff_ffff),
        (0x94, pair(-4.0, -2.0)),
        (0x9a, pair(7.5, -2.5)),
        (0x9e, pair(-0.5, -1.5)),
        (0xa0, 0xffff_ffff),
        (0xa4, pair(3.5, 0.5)),
        (0xaa, pair(-7.5, 2.5)),
        (0xae, pair(1.5, -3.5)),
        (0xb0, 0),
        (0xb4, pair(-14.0, -1.0)),
        (0xbb, pair(0.5, -4.0)),
    ] {
        check(op, a, b, value);
    }
    for (op, value) in [
        (0x8e, pair(5.5, 1.5)),
        (0x90, u64::MAX),
        (0x9a, pair(0.0, -0.0)),
        (0xa0, 0),
        (0xb0, u64::MAX),
        (0xb4, pair(12.25, 4.0)),
        (0xbb, pair(-2.0, 3.5)),
    ] {
        check(op, a, a, value);
    }
}

#[test]
fn horizontal_cancellation_uses_the_low_operand_sign() {
    for x in [1.0, -1.0, f32::MIN_POSITIVE, -f32::MAX] {
        let signs = pair(0.0f32.copysign(x), 0.0f32.copysign(-x));
        check(0xae, pair(x, -x), pair(-x, x), signs);
        check(0x8a, pair(x, x), pair(-x, -x), signs);
        check(0x8e, pair(x, x), pair(-x, x), signs);
    }
}

#[test]
fn signed_zero_denormals_and_overflow() {
    let tiny = f32::from_bits(1);
    let max = f32::MAX;
    check(0x94, pair(-0.0, -tiny), pair(2.0, 0.0), 0);
    check(0xa4, pair(-0.0, -tiny), pair(-2.0, 0.0), 0);
    check(0xb0, pair(-tiny, tiny), 0, u64::MAX);
    check(0x9e, pair(-1.0, -0.0), pair(1.0, 0.0), pair(-0.0, 0.0));
    check(0x9e, pair(max, -max), pair(max, -max), pair(max, -max));
    check(0xb4, pair(max, -max), pair(2.0, 2.0), pair(max, -max));
    check(
        0xb4,
        pair(-f32::MIN_POSITIVE, tiny),
        pair(0.5, max),
        pair(-0.0, 0.0),
    );
    check(
        0x9e,
        pair(1.0, -1.0),
        pair(f32::EPSILON / 2.0, -f32::EPSILON / 2.0),
        pair(1.0, -1.0),
    );
    for op in [0x96, 0x97] {
        check(op, 0, pair(-tiny, 9.0), pair(-max, -max));
        check(op, 0, pair(0.0, -7.0), pair(max, max));
    }
    check(0x96, 0, pair(-max, 5.0), pair(-0.0, -0.0));
    check(0x97, 0, pair(-4.0, 64.0), pair(-0.5, -0.5));
}

#[test]
fn integer_conversions_saturation_and_rounding() {
    check(0x0c, 0, 0xabcd8000_ffff7fff, pair(32767.0, -32768.0));
    check(
        0x0d,
        0,
        0x80000000_7fffffff,
        pair(2147483520.0, -2147483648.0),
    );
    check(0x0d, 0, 0xfefffffd_01000003, pair(16777218.0, -16777218.0));
    check(0x1c, 0, pair(100000.0, -100000.0), 0xffff8000_00007fff);
    check(0x1d, 0, pair(3e9, -3e9), 0x80000000_7fffffff);
    for op in [0x1c, 0x1d] {
        check(op, 0, pair(-19.75, 25.99), 0x00000019_ffffffed);
    }
    let a = 0x80007fff_8000ffff;
    let b = 0x80007fff_00018000;
    check(0xb7, a, b, 0x40003fff_00000001);
    check(0xbf, a, b, 0x80007fff_4001c080);
}

#[test]
fn compressed_newton_factors_survive_an_independent_second_step() {
    let ones = pair(1.0, 1.0);
    check(0xa6, ones, ones, 0x3f7ffffe_3f7ffffe);
    check(0xa7, ones, ones, 0x3f7fffff_3f7fffff);
    check(0xa6, ones, 0x3f800001_3f7fffff, 0x3f7ffdfe_3f80007f);
    check(
        0xb6,
        0x3f800080_3f7ffe00,
        pair(3.0, 3.0),
        0x40400001_403ffffe,
    );
}

#[test]
fn chained_reciprocals_and_square_roots() {
    for sqrt in [false, true] {
        let mut code = vec![0x0f, 0x0f, 0xc8, if sqrt { 0x97 } else { 0x96 }];
        if sqrt {
            code.extend([
                0x0f, 0x6f, 0xd1, 0x0f, 0x0f, 0xd2, 0xb4, 0x0f, 0x0f, 0xc2, 0xa7,
            ]);
        } else {
            code.extend([0x0f, 0x0f, 0xc1, 0xa6]);
        }
        code.extend([0x0f, 0x0f, 0xc1, 0xb6, 0xc3]);
        let mut v = vm(&code);
        for x in [0.1f32, 0.5, 1.0, 2.0, 3.0, 7.0, 17.125, 127.99, 1e-30, 1e30] {
            let x = if sqrt { x } else { -x };
            v.cpu.x87.stack[0] = pack(pair(x, x), 0);
            v.run().unwrap();
            let expected = (if sqrt {
                f64::from(x).sqrt()
            } else {
                f64::from(x)
            })
            .recip() as f32;
            let (bits, exp) = split(v.cpu.x87.stack[0]);
            assert_eq!(exp, 0xffff);
            assert_eq!(bits as u32, (bits >> 32) as u32);
            assert!(
                (bits as u32).abs_diff(expected.to_bits()) <= 1,
                "sqrt={sqrt}, {x} -> {bits:x}, expected {expected}"
            );
        }
    }
}

#[test]
fn femms_and_pending_exception_boundaries() {
    for code in [
        &[0x0f, 0x0e, 0xc3][..],
        &[0x0f, 0x0f, 0x03, 0x9e, 0xc3],
        &[0x0f, 0xf7, 0xc1, 0xc3],
        &[0x0f, 0xe7, 0x03, 0xc3],
    ] {
        let mut v = vm(code);
        v.cpu.x87.used = 0x81;
        v.cpu.x87.status = TOP | 128 | C1;
        v.cpu.x87.stack[0] = pack(37, 4);
        let before = v.cpu.x87.clone();
        assert_eq!(v.run().unwrap_err(), "unmasked x87 exception");
        assert_eq!(v.cpu.x87, before);
    }
    let mut v = vm(&[
        0x0f, 0x0f, 0xc0, 0x9e, 0x0f, 0x0e, 0x0f, 0x0f, 0x03, 0xb4, 0xc3,
    ]);
    v.cpu.x87.status = TOP | C2;
    v.cpu.x87.stack[0] = pack(pair(1.0, 2.0), 3);
    assert!(v.run().unwrap_err().contains("memory access"));
    assert_eq!(v.cpu.x87.status, C2);
    assert_eq!(v.cpu.x87.used, 0);
    assert_eq!(v.cpu.x87.stack[0], pack(pair(2.0, 4.0), 0xffff));
}

#[test]
fn restores_sse_rounding_after_a_chain_and_before_a_memory_fault() {
    let mut v = vm(&[
        0x0f, 0x0f, 0xc1, 0x9e, 0x0f, 0x0f, 0xc2, 0xb4, 0xf3, 0x0f, 0x58, 0xc1, 0xc3,
    ]);
    v.cpu.x87.stack[0] = pack(pair(1.0, -1.0), 0);
    v.cpu.x87.stack[1] = pack(pair(f32::EPSILON / 2.0, -f32::EPSILON / 2.0), 0);
    v.cpu.x87.stack[2] = pack(pair(1.0, 1.0), 0);
    v.cpu.ymm[0][0] = pair(1.0, 0.0);
    v.cpu.ymm[1][0] = pair(f32::EPSILON / 2.0, 0.0);
    v.cpu.mxcsr = 0x5f80;
    v.run().unwrap();
    assert_eq!(v.cpu.x87.stack[0], pack(pair(1.0, -1.0), 0xffff));
    assert_eq!(v.cpu.ymm[0][0], pair(1.0 + f32::EPSILON, 0.0));

    let mut v = vm(&[0x0f, 0x0f, 0xc1, 0x9e, 0x0f, 0x0f, 0x03, 0xb4, 0xc3]);
    v.cpu.x87.stack[0] = pack(pair(1.0, 2.0), 17);
    v.cpu.x87.stack[1] = pack(pair(3.0, 4.0), 9);
    assert!(v.run().unwrap_err().contains("memory access"));
    assert_eq!(v.cpu.x87.stack[0], pack(pair(4.0, 6.0), 0xffff));
    assert_eq!(v.cpu.x87.used, 255);
}

#[test]
fn mixed_rounding_modes_fxsave_and_return_to_x87() {
    let mut v = vm(&[
        0x0f, 0x0f, 0xc1, 0x0d, // pi2fd mm0,mm1
        0x0f, 0x0f, 0xc2, 0x9e, // pfadd mm0,mm2
        0x0f, 0x0f, 0xd9, 0x0d, // pi2fd mm3,mm1
        0x0f, 0x0f, 0xe1, 0x0d, // pi2fd mm4,mm1
        0x0f, 0xae, 0x03, 0x0f, 0x0e, 0x0f, 0xae, 0x06, 0xd9, 0xe8, 0xc3,
    ]);
    let save = v.image.gs + 0x410;
    v.cpu.gpr[3] = save;
    v.cpu.gpr[6] = save + 512;
    v.cpu.mxcsr = 0x7f80;
    v.cpu.x87.stack[1] = pack(0xfefffffd_01000003, 4);
    v.cpu.x87.stack[2] = pack(pair(1.5, -1.5), 5);
    v.cpu.x87.status = TOP | C2;
    v.run().unwrap();
    let p = v.image.offset(save, 1024).unwrap();
    assert_eq!(v.image.mem[p + 4], 255);
    assert_eq!(v.image.mem[p + 516], 0);
    assert_eq!(
        v.image.read64(save + 32).unwrap(),
        pair(16777220.0, -16777220.0)
    );
    assert_eq!(&v.image.mem[p + 40..p + 42], &[255, 255]);
    for reg in [3, 4] {
        assert_eq!(
            v.cpu.x87.stack[reg],
            pack(pair(16777218.0, -16777218.0), 0xffff)
        );
    }
    assert_eq!(v.cpu.x87.stack[7], pack(INTEGER, 0x3fff));
    assert_eq!(v.cpu.x87.used, 0x80);
    assert_eq!(v.cpu.x87.status & TOP, TOP);
    assert_eq!(v.cpu.mxcsr, 0x7f80);
}

#[test]
#[ignore = "timing run"]
fn pfadd_chain_benchmark() {
    let count = 1_000_000u32;
    let mut code = vec![0xb9];
    code.extend(count.to_le_bytes());
    for _ in 0..4 {
        code.extend([0x0f, 0x0f, 0xc1, 0x9e]);
    }
    code.extend([0xff, 0xc9, 0x75, 0xec, 0xc3]);
    let mut v = vm(&code);
    v.limit = 100_000_000;
    v.cpu.x87.stack[1] = pack(pair(0.25, -0.25), 0);
    let mut times = Vec::new();
    for _ in 0..8 {
        v.cpu.x87.stack[0] = pack(0, 0);
        let start = std::time::Instant::now();
        v.run().unwrap();
        times.push(start.elapsed().as_nanos());
        assert_eq!(
            v.cpu.x87.stack[0],
            pack(pair(count as f32, -(count as f32)), 0xffff)
        );
    }
    times[1..].sort_unstable();
    println!("{} PFADD, warm median {} ns", 4 * count, times[4]);
}
