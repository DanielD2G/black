mod conversions;
mod lanes;
use crate::tests::vm;

fn halves(a: u128, b: u128) -> [u64; 4] {
    [a as u64, (a >> 64) as u64, b as u64, (b >> 64) as u64]
}

fn lanes(bits: usize, f: impl Fn(usize) -> i64) -> u128 {
    let mask = (1u128 << bits) - 1;
    (0..128 / bits).fold(0, |word, j| word | (((f(j) as u128) & mask) << (bits * j)))
}

fn pair(op: u16, reference: impl Fn(u128, u128) -> u128) {
    let a = [
        0x800080007fff7fff_ffff01017fff8000u128,
        0x007f00ff80010203_000300020001fffe,
    ];
    let b = [
        0x800080007fff7fff_ffff800000007fff,
        0xff1aff527080afdf_0004000300020001,
    ];
    let (left, right) = (halves(a[0], a[1]), halves(b[0], b[1]));
    let lo = reference(a[0], b[0]);
    let hi = reference(a[1], b[1]);
    let map = if op < 256 { 1 } else { 2 };
    for (vex, wide, memory) in [
        (false, false, false),
        (true, false, false),
        (true, true, false),
        (true, true, true),
    ] {
        let mut bytes = if vex {
            vec![0xc4, 0xe0 | map, if wide { 0x7d } else { 0x79 }]
        } else if map == 1 {
            vec![0x66, 0x0f]
        } else {
            vec![0x66, 0x0f, 0x38]
        };
        bytes.extend([op as u8, if memory { 0x03 } else { 0xc1 }, 0xc3]);
        let mut v = vm(&bytes);
        v.cpu.ymm[0] = left;
        v.cpu.ymm[1] = right;
        if memory {
            let p = v.image.gs + 0x400;
            v.cpu.gpr[3] = p;
            for (index, x) in right.into_iter().enumerate() {
                v.image.put64(p + (index * 8) as u64, x).unwrap();
            }
        }
        v.run().unwrap();
        let upper = if wide {
            hi
        } else if vex {
            0
        } else {
            a[1]
        };
        assert_eq!(v.cpu.ymm[0], halves(lo, upper), "{bytes:x?}");
        assert_eq!(v.cpu.ymm[1], right);
    }
}

fn word(x: u128, j: usize) -> i64 {
    ((x >> (16 * j)) as i16) as i64
}
fn byte(x: u128, j: usize) -> i64 {
    ((x >> (8 * j)) as u8) as i64
}
fn dword(x: u128, j: usize) -> i64 {
    ((x >> (32 * j)) as i32) as i64
}

#[test]
fn packed_products_and_pair_reductions() {
    pair(0xf5, |a, b| {
        lanes(32, |j| {
            let product = |k| word(a, k) * word(b, k);
            product(2 * j) + product(2 * j + 1)
        })
    });
    pair(0x3804, |a, b| {
        lanes(16, |j| {
            let product = |k| byte(a, k) * (byte(b, k) as i8 as i64);
            (product(2 * j) + product(2 * j + 1)).clamp(-32768, 32767)
        })
    });
    pair(0xd5, |a, b| lanes(16, |j| word(a, j) * word(b, j)));
    pair(0xe5, |a, b| lanes(16, |j| (word(a, j) * word(b, j)) >> 16));
    pair(0xe4, |a, b| {
        lanes(16, |j| ((word(a, j) & 65535) * (word(b, j) & 65535)) >> 16)
    });
    pair(0x380b, |a, b| {
        lanes(16, |j| (word(a, j) * word(b, j) + 16384) >> 15)
    });
    pair(0x3840, |a, b| lanes(32, |j| dword(a, j) * dword(b, j)));
    pair(0x3828, |a, b| {
        lanes(64, |j| dword(a, 2 * j) * dword(b, 2 * j))
    });
    pair(0xf6, |a, b| {
        lanes(64, |j| {
            (8 * j..8 * j + 8)
                .map(|k| (byte(a, k) - byte(b, k)).abs())
                .sum()
        })
    });
}

#[test]
fn packed_sign_preserves_flags_and_wraps_the_minimum() {
    for (op, bits) in [(0x08, 8), (0x09, 16), (0x0a, 32)] {
        let signed = |v: u128, j: usize| {
            let shift = 128 - bits;
            ((v >> (j * bits) << shift) as i128 >> shift) as i64
        };
        let sign = |a, b| lanes(bits, |j| signed(a, j) * signed(b, j).signum());
        pair(0x3800 | u16::from(op), sign);
        let min = -(1i64 << (bits - 1));
        let data = lanes(bits, |j| [min, -7, 2, -3][j % 4]);
        let control = lanes(bits, |j| [min, 0, -1, 1][j % 4]);
        let mut v = vm(&[0x66, 0x0f, 0x38, op, 0x03, 0xc3]);
        let ptr = v.image.gs + 0x400;
        v.image.put64(ptr, control as u64).unwrap();
        v.image.put64(ptr + 8, (control >> 64) as u64).unwrap();
        v.cpu.gpr[3] = ptr;
        v.cpu.ymm[0] = halves(data, control);
        v.cpu.set_flags(0xcd5);
        let flags = v.cpu.flags();
        v.run().unwrap();
        assert_eq!(v.cpu.flags(), flags);
        assert_eq!(v.cpu.ymm[0], halves(sign(data, control), control));
    }
}

#[test]
fn packed_sign_handles_source_and_destination_aliases() {
    for (op, bits) in [(0x08, 8), (0x09, 16), (0x0a, 32)] {
        let min = -(1i64 << (bits - 1));
        let data = lanes(bits, |j| [min, 0, -3, 7][j % 4]);
        let abs = lanes(bits, |j| [min, 0, 3, 7][j % 4]);
        let mut v = vm(&[0x66, 0x0f, 0x38, op, 0xc0, 0xc3]);
        v.cpu.ymm[0] = halves(data, 1);
        v.run().unwrap();
        assert_eq!(v.cpu.ymm[0], halves(abs, 1));

        let mut v = vm(&[0xc4, 0xe2, 0x75, op, 0xc1, 0xc3]);
        v.cpu.ymm[1] = halves(data, data);
        v.run().unwrap();
        assert_eq!(v.cpu.ymm[0], halves(abs, abs));
        assert_eq!(v.cpu.ymm[1], halves(data, data));

        let mut v = vm(&[0xc4, 0xe2, 0x7d, op, 0xc9, 0xc3]);
        v.cpu.ymm[0] = halves(data, data);
        v.cpu.ymm[1] = halves(data, 0);
        v.run().unwrap();
        assert_eq!(v.cpu.ymm[0], halves(data, data));
        assert_eq!(v.cpu.ymm[1], halves(abs, 0));
    }
}

#[test]
fn packing_saturates_within_each_half() {
    for (op, lo, hi) in [(0x63, -128, 127), (0x67, 0, 255)] {
        pair(op, |a, b| {
            lanes(8, |j| word(if j < 8 { a } else { b }, j & 7).clamp(lo, hi))
        });
    }
    for (op, lo, hi) in [(0x6b, -32768, 32767), (0x382b, 0, 65535)] {
        pair(op, |a, b| {
            lanes(16, |j| {
                dword(if j < 4 { a } else { b }, j & 3).clamp(lo, hi)
            })
        });
    }
    for (op, bits, signed, sub) in [
        (0xdc, 8, false, false),
        (0xdd, 16, false, false),
        (0xec, 8, true, false),
        (0xed, 16, true, false),
        (0xd8, 8, false, true),
        (0xd9, 16, false, true),
        (0xe8, 8, true, true),
        (0xe9, 16, true, true),
    ] {
        let min = if signed { -(1 << (bits - 1)) } else { 0 };
        let max = min + (1 << bits) - 1;
        pair(op, |a, b| {
            lanes(bits, |j| {
                let get = |x: u128| {
                    let raw = (x >> (bits * j)) as i64 & ((1 << bits) - 1);
                    if raw > max { raw - (1 << bits) } else { raw }
                };
                (get(a) + if sub { -get(b) } else { get(b) }).clamp(min, max)
            })
        });
    }
    pair(0x3800, |a, b| {
        lanes(8, |j| {
            let selector = byte(b, j);
            if selector >= 128 {
                0
            } else {
                byte(a, selector as usize & 15)
            }
        })
    });
}

#[test]
fn variable_shifts_clamp_the_full_unsigned_low_qword() {
    let a = 0x8000ffff01007ffe_7654321080000001;
    for (op, bits, left, signed) in [
        (0xf1, 16, true, false),
        (0xf2, 32, true, false),
        (0xf3, 64, true, false),
        (0xd1, 16, false, false),
        (0xd2, 32, false, false),
        (0xd3, 64, false, false),
        (0xe1, 16, false, true),
        (0xe2, 32, false, true),
    ] {
        for count in [0, 1, bits - 1, bits, 256, u64::MAX] {
            let mut v = vm(&[0xc5, 0xfd, op, 0xc9, 0xc3]);
            v.cpu.ymm[0] = halves(a, !a);
            v.cpu.ymm[1] = [count, 3, 4, 5];
            let shift = |x: u128| {
                lanes(bits as usize, |j| {
                    let n = count.min(bits);
                    let lane = (x >> (bits as usize * j)) & ((1u128 << bits) - 1);
                    if left {
                        (lane << n) as i64
                    } else if signed {
                        (((lane << (128 - bits)) as i128) >> (128 - bits + n.min(bits - 1))) as i64
                    } else {
                        (lane >> n) as i64
                    }
                })
            };
            v.run().unwrap();
            assert_eq!(
                v.cpu.ymm[1],
                halves(shift(a), shift(!a)),
                "op={op:x} count={count}"
            );
        }
    }
}

#[test]
fn blends_use_the_sign_bit_of_the_correct_mask_lane() {
    let mask = 0xff0080017fffffff_00800180888800aau128;
    for (op, bits) in [(0x4a, 32), (0x4b, 64), (0x4c, 8)] {
        let mut v = vm(&[0xc4, 0xe3, 0x75, op, 0xc2, 0, 0xc3]);
        v.cpu.ymm[0] = halves(mask, !mask);
        v.cpu.ymm[1] = [0; 4];
        v.cpu.ymm[2] = [u64::MAX; 4];
        let sign = |m: u128| lanes(bits, |j| -(((m >> ((j + 1) * bits - 1)) & 1) as i64));
        v.run().unwrap();
        assert_eq!(v.cpu.ymm[0], halves(sign(mask), sign(!mask)));
    }
    let mut v = vm(&[0x66, 0x0f, 0x38, 0x14, 0xd1, 0xc3]);
    v.cpu.ymm[0] = halves(mask, 0);
    v.cpu.ymm[1] = [u64::MAX; 4];
    v.cpu.ymm[2] = halves(0, mask);
    v.run().unwrap();
    assert_eq!(
        v.cpu.ymm[2],
        halves(0xffffffff00000000_00000000ffffffff, mask)
    );
}

#[test]
fn fused_variants_preserve_one_rounding_and_operand_order() {
    for (base, ix) in [(0x99, [0, 2, 1]), (0xa9, [1, 0, 2]), (0xb9, [1, 2, 0])] {
        for (offset, negative, subtract) in [
            (0, false, false),
            (2, false, true),
            (4, true, false),
            (6, true, true),
        ] {
            let op = base + offset;
            for data in [
                [1.25f64, 2.125, -4.5],
                [1. + f64::EPSILON, 1. - f64::EPSILON, -1.],
                [0., -0., 0.],
            ] {
                let [x, y, z] = ix.map(|j| data[j]);
                let a = if negative { -x } else { x };
                let c = if subtract { -z } else { z };
                let expected = a.mul_add(y, c);
                let mut v = vm(&[0xc4, 0xe2, 0xf1, op, 0xc2, 0xc3]);
                for (idx, x) in data.into_iter().enumerate() {
                    v.cpu.ymm[idx] = [x.to_bits(), 7 + idx as u64, 8, 9];
                }
                v.run().unwrap();
                assert_eq!(
                    v.cpu.ymm[0],
                    [expected.to_bits(), 7, 0, 0],
                    "op={op:x} data={data:?}"
                );
                let mut v = vm(&[0xc4, 0xe2, 0x71, op, 0xc2, 0xc3]);
                for (idx, x) in data.into_iter().enumerate() {
                    v.cpu.ymm[idx] = [((x as f32).to_bits() as u64) | (9 << 32), 7, 8, 9];
                }
                v.run().unwrap();
                let expected = (a as f32).mul_add(y as f32, c as f32);
                assert_eq!(
                    v.cpu.ymm[0],
                    [(expected.to_bits() as u64) | (9 << 32), 7, 0, 0]
                );
                let mut v = vm(&[0xc4, 0xe2, 0xf5, op - 1, 0xc2, 0xc3]);
                for (idx, x) in data.into_iter().enumerate() {
                    v.cpu.ymm[idx] = [x.to_bits(); 4];
                }
                v.run().unwrap();
                assert_eq!(v.cpu.ymm[0], [a.mul_add(y, c).to_bits(); 4]);
            }
        }
    }
}

#[test]
fn fma4_reads_either_memory_position_and_clears_upper_lanes() {
    let pair = |x: f32| (x.to_bits() as u64) * 0x1_0000_0001;
    for (w, rm, imm, mem) in [
        (0xf1, 0xc3, 0x20, 0.),
        (0xf1, 0x03, 0x20, 5.),
        (0x71, 0x03, 0x30, 4.),
    ] {
        let mut v = vm(&[0xc4, 0xe3, w, 0x68, rm, imm, 0xc3]);
        let p = v.image.gs + 0x400;
        v.cpu.gpr[3] = p;
        for j in 0..2 {
            v.image.put64(p + 8 * j, pair(mem)).unwrap();
        }
        v.cpu.ymm[0] = [7; 4];
        v.cpu.ymm[1] = [pair(3.); 4];
        v.cpu.ymm[2] = [pair(4.); 4];
        v.cpu.ymm[3] = [pair(5.); 4];
        v.run().unwrap();
        assert_eq!(v.cpu.ymm[0], [pair(17.), pair(17.), 0, 0]);
    }
}

#[test]
fn vex_scalar_min_and_comparison_keep_x86_nan_and_zero_rules() {
    for (a, b) in [
        (1f32, -1f32),
        (0., -0.),
        (f32::NAN, 3.),
        (2., f32::from_bits(0x7fc12345)),
    ] {
        let mut v = vm(&[0xc5, 0xf2, 0x5d, 0xc2, 0xc3]);
        v.cpu.ymm[1] = [(a.to_bits() as u64) | (7 << 32), 8, 9, 10];
        v.cpu.ymm[2] = [b.to_bits() as u64, 11, 12, 13];
        v.run().unwrap();
        let value = if a < b { a } else { b };
        assert_eq!(
            v.cpu.ymm[0],
            [(value.to_bits() as u64) | (7 << 32), 8, 0, 0]
        );
        let mut v = vm(&[0xc5, 0xf8, 0x2f, 0xc1, 0xc3]);
        v.cpu.ymm[0][0] = a.to_bits() as u64;
        v.cpu.ymm[1][0] = b.to_bits() as u64;
        v.run().unwrap();
        let unordered = a.is_nan() || b.is_nan();
        assert_eq!(
            v.cpu.nzcv,
            (u64::from(a == b || unordered) << 30) | (u64::from(a >= b) << 29)
        );
        assert_eq!((v.cpu.parity as u8).count_ones() % 2, u32::from(!unordered));
    }
}

#[test]
fn extract_and_permute_128_bit_halves() {
    let mut v = vm(&[0xc4, 0xe3, 0x7d, 0x19, 0xc1, 0x01, 0xc3]);
    v.cpu.ymm[0] = [0, 1, 2, 3];
    v.cpu.ymm[1] = [5; 4];
    v.run().unwrap();
    assert_eq!(v.cpu.ymm[1], [2, 3, 0, 0]);
    let mut v = vm(&[0xc4, 0xe3, 0x7d, 0x04, 0xc8, 0x1b, 0xc3]);
    v.cpu.ymm[0] = [1 << 32, 2 | 3 << 32, 4 | 5 << 32, 6 | 7 << 32];
    v.run().unwrap();
    assert_eq!(v.cpu.ymm[1], [3 | 2 << 32, 1, 7 | 6 << 32, 5 | 4 << 32]);
}

fn at_end(v: &mut crate::vm::Vm<'_>, data: &[u8]) {
    let end = v.image.main_len;
    let start = end - data.len();
    v.image.mem[start..end].copy_from_slice(data);
    v.cpu.gpr[3] = v.image.base + start as u64;
}

#[test]
fn pinsr_truncates_and_preserves_unselected_lanes() {
    let before = 0x0908070605040302_1112131415161718u128;
    let x = 0xfedcba9876543210u64;
    for (bytes, legacy, vex) in [
        (
            1,
            &[0x66, 0x0f, 0x3a, 0x20][..],
            &[0xc4, 0xe3, 0x71, 0x20][..],
        ),
        (2, &[0x66, 0x0f, 0xc4], &[0xc5, 0xf1, 0xc4]),
        (4, &[0x66, 0x0f, 0x3a, 0x22], &[0xc4, 0xe3, 0x71, 0x22]),
        (
            8,
            &[0x66, 0x48, 0x0f, 0x3a, 0x22],
            &[0xc4, 0xe3, 0xf1, 0x22],
        ),
    ] {
        let mask = (1u128 << (8 * bytes)) - 1;
        for lane in 0..16 / bytes {
            let shift = lane * 8 * bytes;
            let expected = (before & !(mask << shift)) | ((x as u128 & mask) << shift);
            for (prefix, source) in [(legacy, 0), (vex, 1)] {
                for memory in [false, true] {
                    let mut code = prefix.to_vec();
                    code.extend([if memory { 3 } else { 0xc3 }, 0xf0 | lane as u8, 0xc3]);
                    let mut v = vm(&code);
                    v.cpu.ymm[0] = [u64::MAX; 4];
                    v.cpu.ymm[source] = halves(before, !before);
                    v.cpu.gpr[3] = x;
                    if memory {
                        at_end(&mut v, &x.to_le_bytes()[..bytes]);
                    }
                    v.run().unwrap();
                    let upper = if source == 0 { !before } else { 0 };
                    assert_eq!(v.cpu.ymm[0], halves(expected, upper), "{code:x?}");
                    if source != 0 {
                        assert_eq!(v.cpu.ymm[source], halves(before, !before));
                    }
                    if memory {
                        let prior = v.cpu.ymm[0];
                        v.cpu.gpr[3] += 1;
                        assert!(v.run().unwrap_err().contains("memory access"));
                        assert_eq!(v.cpu.ymm[0], prior);
                    }
                }
            }
        }
    }
    let mut v = vm(&[0xc4, 0xe3, 0xf9, 0x22, 0xc3, 1, 0xc3]);
    v.cpu.ymm[0] = [1, 2, 3, 4];
    v.cpu.gpr[3] = x;
    v.run().unwrap();
    assert_eq!(v.cpu.ymm[0], [1, x, 0, 0]);
}

#[test]
fn insertps_selects_before_zeroing_and_ignores_memory_source_lane_bits() {
    let left = 0x11223344_aabbccdd_00112233_ffeeddcc;
    let right = 0x12345678_ddccbbaa_33221100_eeddccbb;
    for (vex, memory) in [(false, false), (true, false), (true, true)] {
        for high in 0..16 {
            let imm = (high << 4) | ((high + 7) % 16);
            let mut code = if vex {
                vec![0xc4, 0xe3, 0x71]
            } else {
                vec![0x66, 0x0f, 0x3a]
            };
            code.extend([
                0x21,
                if memory {
                    3
                } else if vex {
                    0xc0
                } else {
                    0xc1
                },
                imm,
                0xc3,
            ]);
            let mut v = vm(&code);
            v.cpu.ymm[usize::from(vex)] = halves(left, !left);
            v.cpu.ymm[usize::from(!vex)] = halves(right, !right);
            if memory {
                at_end(&mut v, &right.to_le_bytes()[..4]);
            }
            let source = if memory { 0 } else { imm as usize >> 6 };
            let result = lanes(32, |j| {
                if imm & (1 << j) != 0 {
                    0
                } else if j == (high & 3) as usize {
                    dword(right, source)
                } else {
                    dword(left, j)
                }
            });
            v.run().unwrap();
            assert_eq!(
                v.cpu.ymm[0],
                halves(result, if vex { 0 } else { !left }),
                "{code:x?}"
            );
            if memory {
                v.cpu.gpr[3] += 1;
                assert!(v.run().unwrap_err().contains("memory access"));
            }
        }
    }
}

fn predicate(imm: u8, a: f64, b: f64) -> bool {
    let nan = a.is_nan() || b.is_nan();
    [
        a == b,
        a < b,
        a <= b,
        nan,
        a != b,
        nan || a >= b,
        nan || a > b,
        !nan,
        nan || a == b,
        nan || a < b,
        nan || a <= b,
        false,
        !nan && a != b,
        a >= b,
        a > b,
        true,
    ][(imm & 15) as usize]
}

#[test]
fn float_compare_masks_cover_all_predicates_and_aliases() {
    let cases = [
        (0., -0.),
        (-1., 2.),
        (f64::INFINITY, 3.),
        (f64::NEG_INFINITY, f64::NEG_INFINITY),
        (f64::NAN, 1.),
        (-2., f64::NAN),
        (f64::NAN, f64::NAN),
        (7., 7.),
    ];
    for (kind, legacy) in [(0, 0), (1, 0x66), (2, 0xf3), (3, 0xf2)] {
        let scalar = kind >= 2;
        let double = kind & 1 != 0;
        let step = if double { 8 } else { 4 };
        for (vex, wide) in [(false, false), (true, false), (true, true)] {
            if scalar && wide {
                continue;
            }
            let len = if scalar {
                step
            } else if wide {
                32
            } else {
                16
            };
            for pred in 0..if vex { 32 } else { 8 } {
                for memory in [false, true] {
                    let mut code = if vex {
                        vec![0xc5, (if wide { 0xf4 } else { 0xf0 }) | kind]
                    } else if legacy == 0 {
                        vec![0x0f]
                    } else {
                        vec![legacy, 0x0f]
                    };
                    let rhs = if memory {
                        3
                    } else if vex {
                        0xc0
                    } else {
                        0xc1
                    };
                    code.extend([0xc2, rhs, pred | if vex { 0xe0 } else { 0xf8 }, 0xc3]);
                    let mut v = vm(&code);
                    for start in (0..cases.len()).step_by(len / step) {
                        let mut left = [0u64; 4];
                        let mut right = [0u64; 4];
                        let mut want = [0u64; 4];
                        for j in 0..32 / step {
                            let (a, b) = cases[(j + start) % cases.len()];
                            let bits = |x: f64| {
                                if double {
                                    x.to_bits()
                                } else {
                                    (x as f32).to_bits() as u64
                                }
                            };
                            let k = j * step / 8;
                            let shift = (j * step % 8) * 8;
                            left[k] |= bits(a) << shift;
                            right[k] |= bits(b) << shift;
                            let value = if j * step < len {
                                if predicate(pred, a, b) {
                                    u64::MAX >> (64 - step * 8)
                                } else {
                                    0
                                }
                            } else if vex && k >= 2 {
                                0
                            } else {
                                bits(a)
                            };
                            want[k] |= value << shift;
                        }
                        v.cpu.ymm[usize::from(vex)] = left;
                        v.cpu.ymm[usize::from(!vex)] = right;
                        if memory {
                            at_end(&mut v, &right.map(u64::to_le_bytes).as_flattened()[..len]);
                        }
                        let before = v.cpu.flags();
                        v.run().unwrap();
                        assert_eq!(v.cpu.ymm[0], want, "{code:x?} start {start}");
                        assert_eq!(v.cpu.ymm[1], if vex { left } else { right });
                        assert_eq!(v.cpu.flags(), before);
                    }
                    if memory {
                        let prior = v.cpu.ymm[0];
                        v.cpu.gpr[3] += 1;
                        assert!(v.run().unwrap_err().contains("memory access"));
                        assert_eq!(v.cpu.ymm[0], prior);
                    }
                }
            }
        }
    }
}

#[test]
fn broadcasts_read_one_element_and_clear_or_duplicate_the_high_half() {
    let src = 0xffeeddcc_bbaa9988_77665544_7fc04321u128;
    for (op, size) in [
        (0x78, 1),
        (0x79, 2),
        (0x58, 4),
        (0x59, 8),
        (0x18, 4),
        (0x19, 8),
        (0x1a, 16),
        (0x5a, 16),
    ] {
        let mut expected = [0u8; 16];
        for lane in expected.chunks_exact_mut(size) {
            lane.copy_from_slice(&src.to_le_bytes()[..size]);
        }
        let lo = u128::from_le_bytes(expected);
        for wide in [true, false] {
            if !wide && (size == 16 || op == 0x19) {
                continue;
            }
            let want = halves(lo, if wide { lo } else { 0 });
            let vex = if wide { 0x7d } else { 0x79 };
            if size != 16 {
                for source in [0xc0, 0xc1] {
                    let mut v = vm(&[0xc4, 0xe2, vex, op, source, 0xc3]);
                    v.cpu.ymm[0] = halves(!src, u128::MAX);
                    v.cpu.ymm[(source & 1) as usize] = halves(src, 123);
                    let other = v.cpu.ymm[1];
                    v.run().unwrap();
                    assert_eq!(v.cpu.ymm[0], want);
                    assert_eq!(v.cpu.ymm[1], other);
                }
            }
            for overrun in [false, true] {
                let mut v = vm(&[0xc4, 0x62, vex, op, 0x3b, 0xc3]);
                let end = v.image.main_len;
                v.image.mem[end - size..end].copy_from_slice(&src.to_le_bytes()[..size]);
                v.cpu.gpr[3] = v.image.base + (end - size) as u64 + u64::from(overrun);
                v.cpu.ymm[15] = [23; 4];
                let result = v.run();
                if overrun {
                    assert!(result.is_err());
                    assert_eq!(v.cpu.ymm[15], [23; 4]);
                } else {
                    result.unwrap();
                    assert_eq!(v.cpu.ymm[15], want);
                }
            }
        }
    }
}

#[test]
fn sse_mix_reuses_the_low_lane_and_only_commits_the_final_scalar() {
    let bytes = [
        0x0f, 0x28, 0xd0, // movaps xmm2,xmm0
        0xf3, 0x0f, 0x59, 0xd1, // mulss xmm2,xmm1
        0xf3, 0x0f, 0x58, 0xd1, // addss xmm2,xmm1
        0xf3, 0x0f, 0x59, 0xd2, // mulss xmm2,xmm2
    ];
    let mut out = super::Emit::default();
    for i in iced_x86::Decoder::new(64, &bytes, 0) {
        out.vector(&i).unwrap();
    }
    assert_eq!(out.words.len(), 7);
    let mut v = vm(&[&bytes[..], &[0xc3]].concat());
    v.cpu.ymm[0] = [0xdeadbeef_40000000, 2, 3, 4];
    v.cpu.ymm[1][0] = 3f32.to_bits().into();
    v.cpu.ymm[2] = [5, 6, 7, 8];
    v.run().unwrap();
    assert_eq!(v.cpu.ymm[2], [0xdeadbeef_42a20000, 2, 7, 8]);
}

#[test]
fn sse_scalar_chain_reloads_only_the_requested_width_and_commits_before_faults() {
    for (prefix, load) in [(0xf3, 0xbd40d010), (0xf2, 0xfd406810)] {
        let code = [
            prefix, 0x0f, 0x59, 0xc1, // muls[sd] xmm0,xmm1
            prefix, 0x0f, 0x58, 0xc2, // adds[sd] xmm0,xmm2
            prefix, 0x0f, 0x59, 0x03, // muls[sd] xmm0,[rbx]
            0xc3,
        ];
        let mut out = super::Emit::default();
        for i in iced_x86::Decoder::new(64, &code[..8], 0) {
            out.vector(&i).unwrap();
        }
        assert_eq!(out.words[0], load);
        assert_eq!(out.words.len(), 6);
        let bits = |x: f64| {
            if prefix == 0xf3 {
                0x12345678_00000000 | u64::from((x as f32).to_bits())
            } else {
                x.to_bits()
            }
        };
        let mut v = vm(&code);
        v.cpu.gpr[3] = 0;
        v.cpu.ymm[0] = [bits(1.5), 2, 3, 4];
        v.cpu.ymm[1][0] = bits(-2.0);
        v.cpu.ymm[2][0] = bits(0.25);
        assert!(v.run().unwrap_err().contains("memory access"));
        assert_eq!(v.ip, v.image.entry + 8);
        assert_eq!(v.cpu.ymm[0], [bits(-2.75), 2, 3, 4]);
    }
}

#[test]
fn sse_scalar_moves_use_exact_memory_spans_and_preserve_upper_registers() {
    for (prefix, width) in [(0xf3, 4), (0xf2, 8)] {
        let bits = |x: f64| {
            if width == 4 {
                u64::from((x as f32).to_bits())
            } else {
                x.to_bits()
            }
        };
        let code = [
            prefix, 0x44, 0x0f, 0x10, 0x3b, // movs[sd] xmm15,[rbx]
            prefix, 0x41, 0x0f, 0x10, 0xc7, // movs[sd] xmm0,xmm15
            prefix, 0x0f, 0x59, 0x03, // muls[sd] xmm0,[rbx]
            prefix, 0x41, 0x0f, 0x58, 0xc7, // adds[sd] xmm0,xmm15
            prefix, 0x41, 0x0f, 0x5e, 0xc7, // divs[sd] xmm0,xmm15
            0x0f, 0x28, 0xc8, // movaps xmm1,xmm0
            prefix, 0x0f, 0x11, 0x03, // movs[sd] [rbx],xmm0
            0xc3,
        ];
        let mut v = vm(&code);
        let end = v.image.main_len;
        let p = end - width;
        v.cpu.gpr[3] = v.image.base + p as u64;
        v.image.mem[p..end].copy_from_slice(&bits(3.0).to_le_bytes()[..width]);
        v.cpu.ymm[0] = [u64::MAX, 2, 3, 4];
        v.cpu.ymm[1] = [5, 6, 7, 8];
        v.cpu.ymm[15] = [9, 10, 11, 12];
        v.run().unwrap();
        let low = bits(4.0) | if width == 4 { 0xffffffff_00000000 } else { 0 };
        assert_eq!(v.cpu.ymm[15], [bits(3.0), 0, 11, 12]);
        assert_eq!(v.cpu.ymm[0], [low, 2, 3, 4]);
        assert_eq!(v.cpu.ymm[1], [low, 2, 7, 8]);
        assert_eq!(&v.image.mem[p..end], &bits(4.0).to_le_bytes()[..width]);
    }
}

#[test]
fn sse_reloads_after_widening_or_packed_writes() {
    let mut v = vm(&[
        0xf3, 0x0f, 0x5c, 0xc0, // subss xmm0,xmm0
        0xf2, 0x0f, 0x58, 0xc0, // addsd xmm0,xmm0
        0x0f, 0x28, 0xc8, // movaps xmm1,xmm0
        0x0f, 0x57, 0xc0, // xorps xmm0,xmm0
        0xf2, 0x0f, 0x58, 0xc1, // addsd xmm0,xmm1
        0xc3,
    ]);
    v.cpu.ymm[0] = [0x40000000_3f800000, 2, 3, 4];
    v.run().unwrap();
    assert_eq!(v.cpu.ymm[0], [4f64.to_bits(), 0, 3, 4]);
    assert_eq!(v.cpu.ymm[1], [4f64.to_bits(), 2, 0, 0]);
}

#[test]
fn sse_fault_retains_completed_scalar_writes() {
    for op in [0x10, 0x11, 0x59] {
        let mut v = vm(&[
            0xf3, 0x0f, 0x10, 0xc1, // movss xmm0,xmm1
            0xf3, 0x0f, 0x59, 0xc1, // mulss xmm0,xmm1
            0xf3, 0x0f, op, 0x03, 0xc3,
        ]);
        v.cpu.gpr[3] = v.image.base + v.image.main_len as u64 - 3;
        v.cpu.ymm[0] = [0xfeedface_00000000, 2, 3, 4];
        v.cpu.ymm[1][0] = 3f32.to_bits().into();
        assert!(v.run().unwrap_err().contains("memory access"));
        assert_eq!(v.ip, v.image.entry + 8);
        assert_eq!(v.cpu.ymm[0], [0xfeedface_41100000, 2, 3, 4]);
    }
}

#[test]
fn roundss_in_place_is_a_scalar_load_floor_and_store() {
    let bytes = [0x66, 0x0f, 0x3a, 0x0a, 0xc0, 9, 0xc3];
    let mut v = vm(&bytes);
    v.cpu.ymm[0] = [0xfeedface_bfa00000, 2, 3, 4];
    v.run().unwrap();
    assert_eq!(v.cpu.ymm[0], [0xfeedface_c0000000, 2, 3, 4]);
    let mut out = super::Emit::default();
    let i = iced_x86::Decoder::new(64, &bytes, 0).decode();
    out.vector(&i).unwrap();
    assert_eq!(out.words, [0xbd40d000, 0x1e254000, 0xbd00d000]);
}

#[test]
fn floating_round_modes_and_exact_memory_spans() {
    let samples = [
        2.5,
        -3.5,
        1.75,
        -0.25,
        -0.0,
        f64::NAN,
        f64::INFINITY,
        -1.125,
    ];
    for op in 8..=11 {
        let scalar = op >= 10;
        let lane = if op & 1 == 0 { 4 } else { 8 };
        let bits = |x: f64| {
            if lane == 4 {
                (x as f32).to_bits() as u64
            } else {
                x.to_bits()
            }
        };
        for (vex, wide) in [(false, false), (true, false), (true, true)] {
            if scalar && wide {
                continue;
            }
            let width = if scalar {
                lane
            } else if wide {
                32
            } else {
                16
            };
            let prefix = match (vex, scalar, wide) {
                (false, _, _) => [0x66, 0x0f, 0x3a],
                (true, true, _) => [0xc4, 0xe3, 0x71],
                (true, _, true) => [0xc4, 0xe3, 0x7d],
                _ => [0xc4, 0xe3, 0x79],
            };
            for imm in [0, 9, 2, 11, 4, 0xff] {
                for operand in [0xc0, 0xc2, 0x03] {
                    let mut code = prefix.to_vec();
                    code.extend([op, operand, imm, 0xc3]);
                    let mut v = vm(&code);
                    let end = v.image.main_len;
                    v.cpu.gpr[3] = v.image.base + (end - width) as u64;
                    for rc in 0..4 {
                        let mode = if imm & 4 == 0 { imm & 3 } else { rc };
                        v.cpu.mxcsr = 0x1f80 | (u64::from(rc) << 13);
                        for group in samples.chunks_exact(width / lane) {
                            let mut source = [0x55u8; 32];
                            let mut expected = if vex {
                                [0u8; 32]
                            } else if operand == 0xc0 {
                                source
                            } else {
                                [0xabu8; 32]
                            };
                            if scalar && vex {
                                expected[lane..16].fill(0xcd);
                            }
                            for (k, &x) in group.iter().enumerate() {
                                let y = match mode {
                                    0 => x.round_ties_even(),
                                    1 => x.floor(),
                                    2 => x.ceil(),
                                    _ => x.trunc(),
                                };
                                let range = k * lane..(k + 1) * lane;
                                source[range.clone()]
                                    .copy_from_slice(&bits(x).to_le_bytes()[..lane]);
                                expected[range].copy_from_slice(&bits(y).to_le_bytes()[..lane]);
                            }
                            let words = |a: [u8; 32]| {
                                std::array::from_fn(|j| {
                                    u64::from_le_bytes(a[8 * j..8 * j + 8].try_into().unwrap())
                                })
                            };
                            v.cpu.ymm[0] = if operand == 0xc0 {
                                words(source)
                            } else {
                                words([0xab; 32])
                            };
                            v.cpu.ymm[1] = words([0xcd; 32]);
                            v.cpu.ymm[2] = words(source);
                            v.image.mem[end - width..end].copy_from_slice(&source[..width]);
                            v.run().unwrap();
                            assert_eq!(
                                v.cpu.ymm[0],
                                words(expected),
                                "{code:x?} rc={rc} {group:?}"
                            );
                            assert_eq!(v.cpu.ymm[1], words([0xcd; 32]));
                            assert_eq!(v.cpu.ymm[2], words(source));
                        }
                    }
                    if operand == 0x03 {
                        let old = v.cpu.ymm[0];
                        v.cpu.gpr[3] += 1;
                        assert!(v.run().unwrap_err().contains("memory access"));
                        assert_eq!(v.cpu.ymm[0], old);
                    }
                }
            }
        }
    }
}

#[test]
fn signed_and_unsigned_widening_uses_the_exact_source_span() {
    let src = 0xfedcba98_000180ff_7780ff12_80017f80u128;
    let high = 0x12345678_12345678_12345678_12345678u128;
    for (op, (from, to)) in [(1, 2), (1, 4), (1, 8), (2, 4), (2, 8), (4, 8)]
        .into_iter()
        .enumerate()
    {
        for signed in [true, false] {
            for (vex, wide) in [(false, false), (true, false), (true, true)] {
                let n = (if wide { 32 } else { 16 }) / to;
                let size = n * from;
                let mut bytes = [0u8; 32];
                if !vex {
                    bytes[16..].copy_from_slice(&high.to_le_bytes());
                }
                for (input, output) in src.to_le_bytes()[..size]
                    .chunks_exact(from)
                    .zip(bytes.chunks_exact_mut(to))
                {
                    if signed && input[from - 1] >= 128 {
                        output.fill(255);
                    }
                    output[..from].copy_from_slice(input);
                }
                let want = bytes
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|b| u64::from_le_bytes(*b))
                    .collect::<Vec<_>>();
                for mode in [0xc0, 0xc1, 0x03] {
                    let mut code = if vex {
                        vec![0xc4, 0xe2, if wide { 0x7d } else { 0x79 }]
                    } else {
                        vec![0x66, 0x0f, 0x38]
                    };
                    code.extend([(if signed { 0x20 } else { 0x30 }) + op as u8, mode, 0xc3]);
                    let mut v = vm(&code);
                    v.cpu.ymm[0] = halves(if mode == 0xc0 { src } else { 0 }, high);
                    v.cpu.ymm[1] = halves(src, !high);
                    let end = v.image.main_len;
                    v.image.mem[end - size..end].copy_from_slice(&src.to_le_bytes()[..size]);
                    v.cpu.gpr[3] = v.image.base + (end - size) as u64;
                    v.run().unwrap();
                    assert_eq!(v.cpu.ymm[0].as_slice(), want, "{code:x?}");
                    assert_eq!(v.cpu.ymm[1], halves(src, !high));
                    if mode == 0x03 {
                        v.cpu.gpr[3] += 1;
                        v.cpu.ymm[0] = [93; 4];
                        assert!(v.run().is_err());
                        assert_eq!(v.cpu.ymm[0], [93; 4]);
                    }
                }
            }
        }
    }
}

#[test]
fn rounded_unsigned_averages_do_not_wrap_lanes() {
    for (op, bits) in [(0xe0, 8), (0xe3, 16)] {
        pair(op, |a, b| {
            let mask = (1u128 << bits) - 1;
            lanes(bits, |n| {
                let l = (a >> (n * bits)) & mask;
                let r = (b >> (n * bits)) & mask;
                (l + r).div_ceil(2) as i64
            })
        });
    }
}

#[test]
fn alternating_vector_arithmetic_and_duplicate_lanes() {
    let packed = |values: [f32; 8]| {
        std::array::from_fn::<_, 4, _>(|i| {
            u64::from(values[2 * i].to_bits()) | (u64::from(values[2 * i + 1].to_bits()) << 32)
        })
    };
    let left = packed([1., 2., 3., 4., 5., 6., 7., 8.]);
    let right = packed([9., 10., 11., 12., 13., 14., 15., 16.]);
    for (prefix, op, expected) in [
        (0xf2, 0xd0, packed([-8., 12., -8., 16., -8., 20., -8., 24.])),
        (0xf3, 0x12, packed([9., 9., 11., 11., 13., 13., 15., 15.])),
        (0xf3, 0x16, packed([10., 10., 12., 12., 14., 14., 16., 16.])),
        (0x66, 0xd0, [-8.0f64, 12., -8., 16.].map(f64::to_bits)),
    ] {
        let (a, b) = if prefix == 0x66 {
            (
                [1.0f64, 2., 3., 4.].map(f64::to_bits),
                [9.0f64, 10., 11., 12.].map(f64::to_bits),
            )
        } else {
            (left, right)
        };
        for mode in 0..3 {
            let vex = match prefix {
                0x66 => 0xf9,
                0xf2 => 0xfb,
                _ => 0xfa,
            };
            let code = if mode == 0 {
                [prefix, 0x0f, op, 0xc1, 0xc3]
            } else {
                [0xc5, vex | if mode == 2 { 4 } else { 0 }, op, 0xc1, 0xc3]
            };
            let mut v = vm(&code);
            v.cpu.ymm[0] = a;
            v.cpu.ymm[1] = b;
            v.run().unwrap();
            let mut want = expected;
            if mode == 0 {
                want[2..].copy_from_slice(&a[2..]);
            }
            if mode == 1 {
                want[2..].fill(0);
            }
            assert_eq!(v.cpu.ymm[0], want, "{code:x?}");
            assert_eq!(v.cpu.ymm[1], b);
        }
    }
}

#[test]
fn adjacent_scalar_stores_preserve_order_and_commit_visible_stores_before_faults() {
    for (prefix, width) in [(0xf3, 4u8), (0xf2, 8)] {
        for reverse in [false, true] {
            let (a, b) = if reverse { (width, 0) } else { (0, width) };
            let run = |split, border: bool, high_writable: bool| {
                let mut v = vm(&[
                    prefix, 0x0f, 0x11, 0x47, a, prefix, 0x0f, 0x11, 0x4f, b, prefix, 0x0f, 0x11,
                    0x56, a, prefix, 0x0f, 0x11, 0x5e, b, 0xc3,
                ]);
                v.split_stores = split;
                let base = v.image.base + 0x2f000;
                let ro = if high_writable {
                    base - 65536 + 4096
                } else {
                    base + 4096
                };
                v.image.protect_pages(ro, ro + 65536, 2);
                let warm = base + if high_writable { 4096 } else { 0 };
                v.cpu.gpr[7] = warm + 128;
                v.cpu.gpr[6] = if border {
                    base + 4096 - u64::from(width)
                } else {
                    warm + 256
                };
                v.cpu.set_flags(0x8d5);
                for i in 0..4 {
                    v.cpu.ymm[i] = [0x1111111111111111 * (1 + i as u64), 2, 3, 4];
                }
                let result = v.run();
                if border {
                    let second_fault = high_writable == reverse;
                    assert!(result.is_err());
                    assert_eq!(v.ip, v.image.entry + if second_fault { 15 } else { 10 });
                    assert_eq!(
                        v.cpu.fault,
                        v.cpu.gpr[6] + u64::from(if second_fault { b } else { a })
                    );
                    if !split {
                        assert_eq!(v.cpu.completed, if second_fault { 3 } else { 2 });
                    }
                } else {
                    result.unwrap();
                }
                assert_eq!(v.cpu.flags(), 0xad7);
                (v.cpu.ymm, v.image.mem[0x2f000..0x31000].to_vec())
            };
            for high in [true, false] {
                for border in [true, false] {
                    assert_eq!(run(false, border, high), run(true, border, high));
                }
            }
        }
    }
}

#[test]
fn strided_vector_stores_commit_in_order_across_permissions_and_aliases() {
    let run = |split, alias, gap| {
        let mut bytes = Vec::new();
        for i in 0..4 {
            bytes.extend([0xf3, 0x0f, 0x7f, 0x44 | (i << 3), 0x1f, i * 32]);
        }
        bytes.push(0xc3);
        let mut v = vm(&bytes);
        v.split_stores = split;
        let start = 0x6_0000_0000 - 4160;
        let lo = start + 64;
        let offset = v.image.mem.offset(lo);
        if alias {
            v.image
                .test_shared_views(&[(lo - 61440, 0, 65536, 4), (lo + 4096, 0, 65536, 2)]);
        } else {
            crate::arm::test_region(&mut v.image, lo, 4096, 4, 0);
            crate::arm::test_region(&mut v.image, lo + 4096, 65536, 2, 0);
        }
        v.cpu.gpr[7] = start + 4096 - gap;
        v.cpu.gpr[3] = 16;
        for i in 0..4 {
            v.cpu.ymm[i] = [0x1111111111111111 * (i as u64 + 1), 15 + i as u64, 2, 3];
        }
        v.cpu.set_flags(0xad7);
        let result = v.run();
        if gap == 0 {
            assert!(result.is_err());
            assert_eq!((v.ip, v.cpu.fault), (v.image.entry + 12, start + 4176));
            if !split {
                assert_eq!(v.cpu.completed, 2);
            }
        } else {
            assert!(result.is_ok());
        }
        (
            result,
            v.cpu.gpr,
            v.cpu.ymm,
            v.cpu.flags(),
            v.steps,
            v.image.mem[offset..].to_vec(),
        )
    };
    for gap in [0, 64, 96, 256] {
        for alias in [true, false] {
            let fast = run(false, alias, gap);
            assert_eq!(fast, run(true, alias, gap));
        }
    }
}

#[test]
fn scalar_reload_fault_publishes_the_preceding_lane() {
    for (prefix, width) in [(0xf3, 4), (0xf2, 8)] {
        for indexed in [false, true] {
            for offset in [16, 4096 - width, 4097 - width] {
                let mut bytes = vec![
                    0x41, 0x8b, 0x00, 0xf3, 0xf, 0x10, 0x24, 0x1e, prefix, 0xf, 0x58, 0xc1, prefix,
                    0xf, 0x59,
                ];
                bytes.extend(if indexed {
                    &[0x04, 0x1f][..]
                } else {
                    &[0x07][..]
                });
                bytes.push(0xc3);
                let mut v = vm(&bytes);
                let base = crate::arm::TEST_PAGE;
                let p = crate::arm::test_region(&mut v.image, base, 4096, 2, 0);
                crate::arm::test_region(&mut v.image, base + 65536, 4096, 2, 0);
                let bits = |x: f64| {
                    if width == 4 {
                        u64::from((x as f32).to_bits())
                    } else {
                        x.to_bits()
                    }
                };
                let hi = if width == 4 { 0xfedc_ba98_0000_0000 } else { 0 };
                v.cpu.ymm[0] = [bits(1.5) | hi, 8, 11, 12];
                v.cpu.ymm[1] = [bits(2.), 9, 13, 14];
                v.cpu.gpr[8] = base;
                v.cpu.gpr[7] = base + if indexed { 0 } else { offset };
                v.cpu.gpr[3] = offset;
                v.cpu.gpr[6] = base + 65536 + 64 - offset;
                let address = p + offset as usize;
                let n = (4096 - offset as usize).min(8);
                v.image.mem[address..address + n].copy_from_slice(&bits(2.).to_le_bytes()[..n]);
                let fault = offset + width > 4096;
                assert_eq!(v.run().is_err(), fault);
                assert_eq!(
                    v.cpu.ymm[0],
                    [bits(if fault { 3.5 } else { 7. }) | hi, 8, 11, 12]
                );
                if fault {
                    assert_eq!(
                        (v.ip, v.cpu.fault, v.cpu.completed),
                        (v.image.entry + 12, base + offset, 3)
                    );
                }
            }
        }
    }
}

#[test]
fn scalar_then_full_copy_keeps_the_source_upper_lanes_and_fault_order() {
    for (p, width) in [(0xf3, 4), (0xf2, 8)] {
        let bits = |x: f64| {
            if width == 4 {
                0x89ab_cdef_0000_0000 | u64::from((x as f32).to_bits())
            } else {
                x.to_bits()
            }
        };
        for next in [0x28, 0x10] {
            for fault in [false, true] {
                let mut v = vm(&[
                    p, 0x44, 0x0f, 0x59, 0x3c, 0x2e, // muls[sd] xmm15,[rsi+rbp]
                    0x41, 0x0f, next, 0xcf, // mov[au]ps xmm1,xmm15
                    0xc3,
                ]);
                let end = v.image.main_len;
                v.image.mem[end - width..end].copy_from_slice(&bits(2.).to_le_bytes()[..width]);
                v.cpu.gpr[6] = v.image.base + (end - width) as u64;
                v.cpu.gpr[5] = u64::from(fault);
                v.cpu.ymm[1] = [5, 6, 7, 8];
                v.cpu.ymm[15] = [bits(-3.5), 2, 3, 4];
                assert_eq!(v.run().is_err(), fault);
                if fault {
                    assert_eq!((v.ip, v.cpu.completed), (v.image.entry, 0));
                    assert_eq!(v.cpu.ymm[15], [bits(-3.5), 2, 3, 4]);
                    assert_eq!(v.cpu.ymm[1], [5, 6, 7, 8]);
                } else {
                    assert_eq!(v.cpu.ymm[15], [bits(-7.), 2, 3, 4]);
                    assert_eq!(v.cpu.ymm[1], [bits(-7.), 2, 7, 8]);
                }
            }
        }
    }
}

#[test]
fn scalar_comparisons_keep_flags_for_every_condition_and_cached_operand() {
    for double in [false, true] {
        for vex in [false, true] {
            for op in [0x2e, 0x2f] {
                let mut code = vec![if double { 0xf2 } else { 0xf3 }, 0x0f, 0x59, 0xc2];
                for cc in 0..16 {
                    if vex {
                        code.extend([0xc5, if double { 0xf9 } else { 0xf8 }]);
                    } else {
                        if double {
                            code.push(0x66);
                        }
                        code.push(0x0f);
                    }
                    code.extend([op, 0xc1, 0x0f, 0x90 | cc, 0x47, cc]);
                }
                code.extend([0x0f, 0x28, 0xd8, 0xc3]);
                for (a, b, status) in [
                    (-1., 0., 1u8),
                    (-0., 0., 0x40),
                    (1., 0., 0),
                    (f64::INFINITY, f64::INFINITY, 0x40),
                    (f64::NAN, 0., 0x45),
                    (0., f64::NAN, 0x45),
                ] {
                    let value = |x: f64| {
                        if double {
                            x.to_bits()
                        } else {
                            u64::from((x as f32).to_bits())
                        }
                    };
                    let mut v = vm(&code);
                    let output = v.image.gs + 0x400;
                    v.cpu.gpr[7] = output;
                    v.cpu.ymm[0] = [value(a), 2, 3, 4];
                    v.cpu.ymm[1] = [value(b), 5, 6, 7];
                    v.cpu.ymm[2][0] = value(1.);
                    v.cpu.set_flags(0x8d5);
                    v.run().unwrap();
                    assert_eq!(v.cpu.flags() & 0x8d5, u64::from(status));
                    let cf = status & 1;
                    let zf = status >> 6 & 1;
                    let pf = status >> 2 & 1;
                    let want = [
                        0,
                        1,
                        cf,
                        cf ^ 1,
                        zf,
                        zf ^ 1,
                        cf | zf,
                        (cf | zf) ^ 1,
                        0,
                        1,
                        pf,
                        pf ^ 1,
                        0,
                        1,
                        zf,
                        zf ^ 1,
                    ];
                    let p = v.image.offset(output, 16).unwrap();
                    assert_eq!(v.image.mem[p..p + 16], want);
                    assert_eq!(v.cpu.ymm[1], [value(b), 5, 6, 7]);
                    assert_eq!(v.cpu.ymm[3], [value(a), 2, 0, 0]);
                }
            }
        }
    }
}

#[test]
fn scalar_compare_fault_keeps_the_previous_result_and_flags() {
    let mut v = vm(&[
        0xf3, 0x0f, 0x58, 0xc1, // addss xmm0,xmm1
        0x0f, 0x2e, 0x07, // ucomiss xmm0,[rdi]
        0x76, 0x02, 0xff, 0xc0, 0xc3,
    ]);
    v.cpu.ymm[0] = [0x3f800000, 2, 3, 4];
    v.cpu.ymm[1][0] = 0x3f800000;
    v.cpu.gpr[7] = v.image.base + v.image.main_len as u64 - 3;
    v.cpu.set_flags(0x8d5);
    assert!(v.run().unwrap_err().contains("memory access"));
    assert_eq!(
        (v.ip, v.cpu.completed, v.cpu.fault),
        (v.image.entry + 4, 1, v.cpu.gpr[7])
    );
    assert_eq!(v.cpu.flags() & 0x8d5, 0x8d5);
    assert_eq!(v.cpu.ymm[0], [0x40000000, 2, 3, 4]);
}

#[test]
fn adjacent_scalar_reads_match_individual_loads_on_hits_crossings_and_faults() {
    for (prefix, width) in [(0xf3, 4u8), (0xf2, 8)] {
        for opcode in [0x10, 0x58, 0x59] {
            for reverse in [false, true] {
                let (a, b) = if reverse { (width, 0) } else { (0, width) };
                let run = |split: bool, boundary: bool, high: u64| {
                    let mut v = vm(&[
                        prefix, 0x0f, 0x10, 0x14, 0x1f, // warm the indexed read hint
                        prefix, 0x44, 0x0f, opcode, 0x7c, 0x1e, a, prefix, 0x44, 0x0f, opcode,
                        0x44, 0x1e, b, 0x45, 0x0f, 0x28, 0xc8, // movaps xmm9,xmm8
                        0xc3,
                    ]);
                    v.split_stores = split;
                    let base = crate::arm::TEST_PAGE;
                    let offset = crate::arm::test_region(&mut v.image, base, 4096, 2, 0);
                    crate::arm::test_region(&mut v.image, base + 4096, 4096, 2, 0);
                    let bits = |x: f64| {
                        if width == 4 {
                            u64::from((x as f32).to_bits())
                        } else {
                            x.to_bits()
                        }
                    };
                    let p = if boundary {
                        base + 4096 - u64::from(width)
                    } else {
                        base + 125
                    };
                    let lo = offset + (p - base) as usize;
                    let hi = lo + width as usize;
                    for (dst, value) in [(lo, 3.0), (hi, -1.25)] {
                        let n = width as usize;
                        v.image.mem[dst..dst + n].copy_from_slice(&bits(value).to_le_bytes()[..n]);
                    }
                    v.image.protect_pages(base + 4096, base + 8192, high);
                    v.cpu.gpr[3] = 32;
                    v.cpu.gpr[7] = base;
                    v.cpu.gpr[6] = p - 32;
                    v.cpu.ymm[8] = [bits(-0.5), 2, 3, 4];
                    v.cpu.ymm[15] = [bits(2.0), 6, 7, 8];
                    v.cpu.ymm[9] = [9, 10, 11, 12];
                    v.cpu.set_flags(0xad7);
                    let result = v.run();
                    if boundary && high == 1 {
                        let completed = if reverse { 1 } else { 2 };
                        assert!(result.is_err());
                        assert_eq!(v.ip, v.image.entry + if reverse { 5 } else { 12 });
                        assert_eq!(v.cpu.fault, base + 4096);
                        assert_eq!(v.cpu.completed, completed);
                        assert_eq!(v.cpu.ymm[8], [bits(-0.5), 2, 3, 4]);
                    } else {
                        result.unwrap();
                        assert_eq!(&v.cpu.ymm[9][..2], &v.cpu.ymm[8][..2]);
                    }
                    assert_eq!(v.cpu.flags(), 0xad7);
                    assert_eq!(&v.cpu.ymm[8][2..], &[3, 4]);
                    assert_eq!(&v.cpu.ymm[15][2..], &[7, 8]);
                    assert_eq!(&v.cpu.ymm[9][2..], &[11, 12]);
                    (v.cpu.ymm, v.steps)
                };
                for (boundary, high) in [(false, 2), (true, 2), (true, 1)] {
                    assert_eq!(run(false, boundary, high), run(true, boundary, high));
                }
            }
        }
    }
}

#[test]
fn scalar_read_pair_requires_adjacent_legacy_operands_and_distinct_destinations() {
    for (second, accept) in [
        (&[0xf3, 0x0f, 0x10, 0x4b, 4][..], true),
        (&[0xf3, 0x0f, 0x10, 0x43, 4], false),
        (&[0xf3, 0x0f, 0x10, 0x4b, 8], false),
        (&[0xf3, 0x0f, 0x10, 0x4e, 4], false),
        (&[0xf2, 0x0f, 0x10, 0x4b, 4], false),
        (&[0x65, 0xf3, 0x0f, 0x10, 0x4b, 4], false),
        (&[0xc5, 0xfa, 0x10, 0x4b, 4], false),
    ] {
        let bytes = [&[0xf3, 0x0f, 0x10, 0x03][..], second].concat();
        let mut d = crate::wow::Decoder::new(64, &bytes, 0);
        let first = d.decode();
        let mut e = super::Emit::default();
        assert_eq!(e.scalar_load_pair(&first, &mut d).unwrap(), accept);
        assert_eq!(e.count, if accept { 2 } else { 0 });
        assert_eq!(d.position(), if accept { bytes.len() } else { 4 });
        assert_eq!(d.ip(), d.position() as u64);
    }
}

#[test]
fn zero_extended_scalar_chains_keep_a_single_full_store_and_survive_faults() {
    for prefix in [0xf3, 0xf2] {
        let bits = |x: f64| {
            if prefix == 0xf3 {
                u64::from((x as f32).to_bits())
            } else {
                x.to_bits()
            }
        };
        let bytes = [
            prefix, 0x0f, 0x10, 0x03, prefix, 0x0f, 0x59, 0xc0, 0x0f, 0x28, 0xc8, prefix, 0x0f,
            0x58, 0xc8, prefix, 0x0f, 0x59, 0x0e,
        ];
        let mut e = super::Emit::default();
        for i in iced_x86::Decoder::new(64, &bytes[..15], 0) {
            e.vector(&i).unwrap();
        }
        for n in 0..2 {
            let store = 0x3d800000 | ((13 + 2 * n) << 10) | (16 + n);
            assert_eq!(e.words.iter().filter(|&&word| word == store).count(), 1);
            assert_eq!(e.xmm_cache[n as usize].valid, 16);
        }
        let mut v = vm(&bytes);
        let src = v.image.gs + 0x480;
        v.image.put64(src, bits(1.5)).unwrap();
        v.cpu.gpr[3] = src;
        v.cpu.gpr[6] = 0;
        v.cpu.ymm[0] = [u64::MAX, 12, 13, 14];
        v.cpu.ymm[1] = [u64::MAX, 22, 23, 24];
        assert!(v.run().is_err());
        assert_eq!(
            (v.ip, v.cpu.fault, v.cpu.completed),
            (v.image.entry + 15, 0, 4)
        );
        assert_eq!(v.cpu.ymm[0], [bits(2.25), 0, 13, 14]);
        assert_eq!(v.cpu.ymm[1], [bits(4.5), 0, 23, 24]);
    }
}

#[test]
fn scalar_zero_proof_does_not_cover_narrower_writes_or_partial_moves() {
    for partial in [false, true] {
        let mut bytes = vec![0xf2, 0x0f, 0x10, 0x03];
        if partial {
            bytes.extend([0xf3, 0x0f, 0x10, 0xc2]);
        }
        bytes.extend([0xf3, 0x0f, 0x58, 0xc0, 0x0f, 0x28, 0xc8, 0xc3]);
        let mut v = vm(&bytes);
        let src = v.image.gs + 0x480;
        v.image.put64(src, 0x12345678_3f800000).unwrap();
        v.cpu.gpr[3] = src;
        v.cpu.ymm[0] = [0, 2, 3, 4];
        v.cpu.ymm[1] = [0, 6, 7, 8];
        v.cpu.ymm[2] = [0x99887766_40400000, 10, 11, 12];
        v.run().unwrap();
        let expected = if partial {
            0x12345678_40c00000
        } else {
            0x12345678_40000000
        };
        assert_eq!(v.cpu.ymm[0], [expected, 0, 3, 4]);
        assert_eq!(v.cpu.ymm[1], [expected, 0, 7, 8]);
    }
}

#[test]
#[ignore = "timing run"]
fn f16c_conversion_benchmark() {
    let iterations = 1_000_000u32;
    for imm in [0, 1, 4] {
        let mut code = vec![0xb9];
        code.extend(iterations.to_le_bytes());
        code.extend([
            0xc4, 0xe3, 0x7d, 0x1d, 0xc1, imm, 0xff, 0xc9, 0x75, 0xf6, 0xc3,
        ]);
        let mut v = vm(&code);
        v.limit = 100_000_000;
        v.cpu.ymm[0] = [0x3f801fff_bf801fffu64; 4];
        let expected = if imm == 1 { 0x3c00bc01 } else { 0x3c01bc01u64 };
        let packed = expected | (expected << 32);
        let mut timings = Vec::new();
        for _ in 0..8 {
            v.cpu.ymm[1] = [u64::MAX; 4];
            let start = std::time::Instant::now();
            v.run().unwrap();
            timings.push(start.elapsed().as_nanos());
            assert_eq!(v.cpu.ymm[1], [packed, packed, 0, 0]);
        }
        timings[1..].sort_unstable();
        println!(
            "vcvtps2ph ymm imm={imm}, {iterations} iterations, warm median {} ns",
            timings[4]
        );
    }
}

#[test]
fn vnni_dot_accumulates_before_saturation() {
    let a = [
        0xffffffffffffffff_8000800080008000u128,
        0x7fff7fff7fff7fff_8000800080008000,
    ];
    let b = [
        0x808080807f7f7f7f_8000800080008000u128,
        0x800080007fff7fff_8000800080008000,
    ];
    let accum = [
        0x800000007fffffff_ffffffff00000000u128,
        0x800000007fffffff_800000007fffffff,
    ];
    for op in 0x50..=0x53 {
        for wide in [false, true] {
            for (modrm, prefix, initial) in [
                (0xc1, 0x69, accum),
                (3, 0x69, accum),
                (0xc1, 0x79, a),
                (0xc0, 0x69, b),
            ] {
                let mut v = vm(&[
                    0xc4,
                    0xe2,
                    prefix | if wide { 4 } else { 0 },
                    op,
                    modrm,
                    0xc3,
                ]);
                v.cpu.ymm[0] = halves(initial[0], initial[1]);
                v.cpu.ymm[1] = halves(b[0], b[1]);
                v.cpu.ymm[2] = halves(a[0], a[1]);
                v.cpu.gpr[3] = v.image.gs + 0x411;
                for (j, value) in v.cpu.ymm[1].into_iter().enumerate() {
                    v.image.put64(v.cpu.gpr[3] + 8 * j as u64, value).unwrap();
                }
                let reference = |h: usize| {
                    lanes(32, |j| {
                        let products: i64 = if op < 0x52 {
                            (4 * j..4 * j + 4)
                                .map(|k| byte(a[h], k) * (byte(b[h], k) as i8 as i64))
                                .sum()
                        } else {
                            (2 * j..2 * j + 2)
                                .map(|k| word(a[h], k) * word(b[h], k))
                                .sum()
                        };
                        let result = products + dword(initial[h], j);
                        if op & 1 == 1 {
                            result.clamp(i32::MIN as i64, i32::MAX as i64)
                        } else {
                            result
                        }
                    })
                };
                v.run().unwrap();
                assert_eq!(
                    v.cpu.ymm[0],
                    halves(reference(0), if wide { reference(1) } else { 0 }),
                    "{op:x} {modrm:x} {prefix:x}"
                );
            }
        }
    }
}

#[test]
fn unaligned_store_fault_preserves_the_entire_vector() {
    for (width, code) in [
        (16, [0xf3, 0x0f, 0x7f, 0x07, 0xc3]),
        (32, [0xc5, 0xfe, 0x7f, 0x07, 0xc3]),
    ] {
        for available in 1..width {
            let mut v = vm(&code);
            let base = crate::arm::TEST_PAGE;
            let offset = crate::arm::test_region(&mut v.image, base, 4096, 4, 0x55);
            crate::arm::test_region(&mut v.image, base + 4096, 4096, 2, 0x55);
            v.cpu.gpr[7] = base + 4096 - available;
            v.cpu.ymm[0] = [0x1234; 4];
            assert!(v.run().is_err());
            assert_eq!((v.ip, v.cpu.fault), (v.image.entry, v.cpu.gpr[7]));
            assert_eq!(
                &v.image.mem[offset + 4064..offset + 4128],
                &[0x55; 64],
                "width {width}, available {available}"
            );
        }
    }
}

#[test]
fn packed_register_chain_spills_before_the_next_memory_fault() {
    let mut v = vm(&[
        0xf3, 0x0f, 0x6f, 0x06, // movdqu xmm0,[rsi]
        0x66, 0x0f, 0xfe, 0xc1, // paddd xmm0,xmm1
        0x66, 0x0f, 0xef, 0xc2, // pxor xmm0,xmm2
        0xf3, 0x0f, 0x7f, 0x07, // movdqu [rdi],xmm0
        0xc3,
    ]);
    let start = v.image.gs + 0x1800;
    v.cpu.gpr[6] = start;
    v.cpu.gpr[7] = v.image.base + v.image.main_len as u64;
    v.image.put64(start, 0x7fff_ffff_ffff_ffff).unwrap();
    v.image.put64(start + 8, 0).unwrap();
    v.cpu.ymm[0] = [0, 0, 17, 19];
    v.cpu.ymm[1] = [1, 13, 0, 0];
    v.cpu.ymm[2] = [7, 42, 0, 0];
    assert!(v.run().is_err());
    assert_eq!(v.ip, v.image.entry + 12);
    assert_eq!(v.cpu.completed, 3);
    assert_eq!(v.cpu.ymm[0], [0x7fff_ffff_0000_0007, 39, 17, 19]);
}
