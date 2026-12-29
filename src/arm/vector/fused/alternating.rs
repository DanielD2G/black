use crate::tests::vm;

#[test]
fn alternating_fused_addends_keep_one_rounding_in_both_halves() {
    for (base, order) in [
        (0x96, [0, 2, 1]),
        (0xa6, [1, 0, 2]),
        (0xb6, [1, 2, 0]),
        (0x5c, [1, 2, 3]),
    ] {
        let four = base == 0x5c;
        for reverse in [false, true] {
            for double in [false, true] {
                for wide in [false, true] {
                    for mem in [false, true] {
                        for alt in [false, true] {
                            let w = if four { alt } else { double };
                            let prefix = if w { 128 } else { 0 } | if wide { 4 } else { 0 } | 0x71;
                            let rm = if mem {
                                3
                            } else if four && w {
                                0xc3
                            } else {
                                0xc2
                            };
                            let op = base
                                + if four {
                                    2 * u8::from(reverse) + u8::from(double)
                                } else {
                                    u8::from(reverse)
                                };
                            let mut code =
                                vec![0xc4, if four { 0xe3 } else { 0xe2 }, prefix, op, rm];
                            if four {
                                code.push(if w { 0x20 } else { 0x30 })
                            } else if alt {
                                code[4] |= 0x08;
                            }
                            code.push(0xc3);
                            let mut v = vm(&code);
                            let addr = v.image.gs + 0x503;
                            v.cpu.gpr[3] = addr;
                            let dst = usize::from(!four && alt);
                            let [a, b, c] = order.map(|k| if k == 0 { dst } else { k });
                            for phase in 0..6 {
                                let eps = if double {
                                    f64::EPSILON
                                } else {
                                    f32::EPSILON as f64
                                };
                                let data = [
                                    [1. + eps, 1. - eps, 1.],
                                    [-0., 0., -0.],
                                    [1.5, -7.5, 0.125],
                                    [-0.5, 3.25, 7.],
                                    [-1. - eps, 1. - eps, 1.],
                                    [1., -2., 5.],
                                ];
                                let mut regs = [[0u64; 4]; 4];
                                let mut want = [0u64; 4];
                                for lane in 0..if double { 4 } else { 8 } {
                                    let values = data[(phase + lane) % data.len()];
                                    let mut inputs = [0.; 4];
                                    inputs[a] = values[0];
                                    inputs[b] = values[1];
                                    inputs[c] = values[2];
                                    let q = if double { lane } else { lane / 2 };
                                    let encode = |x: f64| {
                                        if double {
                                            x.to_bits()
                                        } else {
                                            ((x as f32).to_bits() as u64) << (32 * (lane % 2))
                                        }
                                    };
                                    for (reg, x) in regs.iter_mut().zip(inputs) {
                                        reg[q] |= encode(x);
                                    }
                                    let z = if (lane % 2 == 0) ^ reverse {
                                        -inputs[c]
                                    } else {
                                        inputs[c]
                                    };
                                    if wide || q < 2 {
                                        want[q] |= encode(if double {
                                            inputs[a].mul_add(inputs[b], z)
                                        } else {
                                            (inputs[a] as f32).mul_add(inputs[b] as f32, z as f32)
                                                as f64
                                        });
                                    }
                                }
                                v.cpu.ymm[..4].copy_from_slice(&regs);
                                if mem {
                                    for (j, word) in
                                        regs[if four && w { 3 } else { 2 }].iter().enumerate()
                                    {
                                        v.image.put64(addr + 8 * j as u64, *word).unwrap();
                                    }
                                }
                                let mut expected = v.cpu.ymm;
                                expected[dst] = want;
                                v.cpu.set_flags(0x8d5);
                                let flags = v.cpu.flags();
                                v.run().unwrap();
                                assert_eq!(v.cpu.ymm, expected, "{code:x?} phase={phase}");
                                assert_eq!(v.cpu.flags(), flags);
                            }
                        }
                    }
                }
            }
        }
    }
}
