use super::*;
use crate::tests::vm;

fn reference(x: f64, rc: u64) -> (u32, u64) {
    let y = match rc {
        0 => x.round_ties_even(),
        1 => x.floor(),
        2 => x.ceil(),
        _ => x.trunc(),
    };
    if !(i32::MIN as f64..=i32::MAX as f64).contains(&y) {
        (0x80000000, 1)
    } else {
        (y as i32 as u32, if x == y { 0 } else { 32 })
    }
}

#[test]
fn pairs_match_scalar_rounding_and_flags() {
    for double in [false, true] {
        for truncate in [false, true] {
            for memory in [false, true] {
                let mut code = vec![];
                if double {
                    code.push(0x66);
                }
                code.extend([
                    0x0f,
                    if truncate { 0x2c } else { 0x2d },
                    if memory { 0x3b } else { 0xf9 },
                    0xc3,
                ]);
                let mut v = vm(&code);
                let start = v.image.main_len - if double { 16 } else { 8 };
                v.cpu.gpr[3] = v.image.base + start as u64;
                v.cpu.set_flags(0xad7);
                let flags = v.cpu.flags();
                for rc in 0..4 {
                    for (a, b) in [
                        (1.5, -2.5),
                        (2.5, -1.5),
                        (0., -0.),
                        (f64::NAN, 2.25),
                        (f64::INFINITY, f64::NEG_INFINITY),
                        (2147483647.5, -2147483648.5),
                        (2147483647., -2147483648.),
                        (2147483648., -2147483649.),
                        (-2147483648.75, 2147483647.75),
                        (f64::from_bits(0x7ff0000000000001), f64::MAX),
                        (1.99, -0.01),
                    ] {
                        let (a, b, data) = if double {
                            (a, b, [a.to_bits(), b.to_bits(), 7, 8])
                        } else {
                            let (x, y) = (a as f32, b as f32);
                            (
                                f64::from(x),
                                f64::from(y),
                                [
                                    u64::from(x.to_bits()) | (u64::from(y.to_bits()) << 32),
                                    u64::MAX,
                                    7,
                                    8,
                                ],
                            )
                        };
                        let mode = if truncate { 3 } else { rc };
                        let (lo, f1) = reference(a, mode);
                        let (hi, f2) = reference(b, mode);
                        v.cpu.ymm[1] = data;
                        v.image.mem[start..start + 8].copy_from_slice(&data[0].to_le_bytes());
                        if double {
                            v.image.mem[start + 8..start + 16]
                                .copy_from_slice(&data[1].to_le_bytes());
                        }
                        let mxcsr = 0x1f84 | (rc << 13);
                        v.cpu.mxcsr = mxcsr;
                        v.cpu.x87.status = TOP | C2;
                        v.cpu.x87.used = 0;
                        v.run().unwrap();
                        assert_eq!(
                            v.cpu.x87.stack[7],
                            pack(u64::from(lo) | (u64::from(hi) << 32), 0xffff),
                            "{code:x?} rc={rc} x={a} y={b}"
                        );
                        assert_eq!(
                            v.cpu.mxcsr,
                            mxcsr | f1 | f2,
                            "{code:x?} rc={rc} x={a} y={b}"
                        );
                        assert_eq!(v.cpu.x87.status, C2);
                        assert_eq!(v.cpu.x87.used, 255);
                        assert_eq!(v.cpu.ymm[1], data);
                        assert_eq!(v.cpu.flags(), flags);
                    }
                }
                if memory {
                    v.cpu.gpr[3] += 1;
                    v.cpu.x87.status = TOP;
                    v.cpu.x87.used = 3;
                    v.cpu.x87.stack[7] = pack(99, 8);
                    v.cpu.mxcsr = 0x1f80;
                    assert!(v.run().unwrap_err().contains("memory access"));
                    assert_eq!(v.cpu.x87.stack[7], pack(99, 8));
                    assert_eq!(v.cpu.x87.status, TOP);
                    assert_eq!(v.cpu.x87.used, 3);
                    assert_eq!(v.cpu.mxcsr, 0x1f80);
                }
            }
        }
    }
}

#[test]
fn input_denormals_depend_on_daz_only() {
    for control in [0, 0x40, 0x8000, 0x8040] {
        for double in [false, true] {
            let mut v = if double {
                vm(&[0x66, 0x0f, 0x2d, 0xc1, 0xc3])
            } else {
                vm(&[0x0f, 0x2d, 0xc1, 0xc3])
            };
            let mxcsr = 0x5f80 | control;
            v.cpu.mxcsr = mxcsr;
            v.cpu.ymm[1] = [1, 0, 0, 0];
            v.run().unwrap();
            let expected = u64::from(control & 0x40 == 0);
            assert_eq!(v.cpu.x87.stack[0], pack(expected, 0xffff), "{control:x}");
            assert_eq!(v.cpu.mxcsr, mxcsr | expected << 5);
        }
    }
}

#[test]
fn unmasked_simd_faults_precede_destination_and_tag_writes() {
    for (op, x, exception) in [
        (0x2c, u64::from(f32::NAN.to_bits()), 1),
        (0x2d, u64::from(1.5f32.to_bits()), 32),
        (0x2a, 16777217, 32),
    ] {
        let mut v = vm(&[0x0f, op, 0xc0, 0xc3]);
        let mxcsr = 0x1f80 & !(exception << 7);
        v.cpu.mxcsr = mxcsr;
        v.cpu.x87.status = TOP | C2;
        v.cpu.x87.used = 3;
        v.cpu.x87.stack[0] = pack(x, 99);
        v.cpu.ymm[0] = [x, 2, 3, 4];
        v.run().unwrap_err();
        assert_eq!(v.cpu.trap, 8);
        assert_eq!(v.ip, v.image.entry);
        assert_eq!(v.cpu.mxcsr, mxcsr | exception);
        assert_eq!(v.cpu.x87.stack[0], pack(x, 99));
        assert_eq!(v.cpu.ymm[0], [x, 2, 3, 4]);
        assert_eq!(v.cpu.x87.used, 3);
        assert_eq!(v.cpu.x87.status, TOP | C2);
    }
}

#[test]
fn memory_ints_preserve_pending_x87_and_upper_xmm() {
    for (rc, a, b) in [
        (0, 16777216., -16777216.),
        (1, 16777216., -16777218.),
        (2, 16777218., -16777216.),
        (3, 16777216., -16777216.),
    ] {
        let mut v = vm(&[0x0f, 0x2a, 0x03, 0xc3]);
        v.cpu.gpr[3] = v.image.gs + 0x401;
        v.image.put64(v.cpu.gpr[3], 0xfeffffff01000001).unwrap();
        v.cpu.ymm[0] = [1, 2, 3, 4];
        v.cpu.mxcsr = 0x1f80 | (rc << 13);
        v.cpu.x87.status = TOP | 128;
        v.run().unwrap();
        assert_eq!(
            v.cpu.ymm[0],
            [
                u64::from((a as f32).to_bits()) | (u64::from((b as f32).to_bits()) << 32),
                2,
                3,
                4
            ]
        );
        assert_eq!(v.cpu.mxcsr, 0x1fa0 | (rc << 13));
        assert_eq!(v.cpu.x87.status, TOP | 128);
        assert_eq!(v.cpu.x87.used, 0);
    }
}

#[test]
fn int_limits_and_sticky_state() {
    for (x, expected) in [(i32::MIN, 0), (i32::MAX, 32), (0, 0), (16777217, 32)] {
        let mut v = vm(&[0x0f, 0x2a, 0xc1, 0xc3]);
        v.cpu.x87.stack[1] = pack(u64::from(x as u32), 123);
        v.cpu.mxcsr = 0x1f01;
        v.run().unwrap();
        assert_eq!(v.cpu.ymm[0][0], u64::from((x as f32).to_bits()));
        assert_eq!(v.cpu.mxcsr, 0x1f01 | expected);
        assert_eq!(v.cpu.x87.stack[1], pack(u64::from(x as u32), 123));
    }
}

#[test]
fn aligned_double_load_and_x87_fault_priority() {
    for pending in [0, 128] {
        let mut v = vm(&[0x66, 0x0f, 0x2d, 0x03, 0xc3]);
        v.cpu.gpr[3] = v.image.gs + 0x401;
        v.cpu.x87.status = TOP | pending;
        v.cpu.x87.stack[0] = pack(9, 3);
        v.run().unwrap_err();
        assert_eq!(v.cpu.trap, if pending == 0 { 1 } else { 5 });
        assert_eq!(v.cpu.x87.stack[0], pack(9, 3));
        assert_eq!(v.cpu.x87.status, TOP | pending);
        assert_eq!(v.cpu.x87.used, 0);
    }
}
