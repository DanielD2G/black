use super::*;

#[test]
fn integer_horizontal_pairs_wrap_or_saturate() {
    for op in [1, 2, 3, 5, 6, 7] {
        let bits = if op & 3 == 2 { 32 } else { 16 };
        pair(0x3800 + op, |a, b| {
            let get = |k| {
                let x = if k < 128 / bits { a } else { b };
                if bits == 16 {
                    word(x, k % 8)
                } else {
                    dword(x, k % 4)
                }
            };
            lanes(bits, |j| {
                let (x, y) = (get(2 * j), get(2 * j + 1));
                let result = if op < 4 { x + y } else { x - y };
                if op & 3 == 3 {
                    result.clamp(-32768, 32767)
                } else {
                    result
                }
            })
        });
    }
}

fn packed(map: u8, op: u8, mask: u8, reference: impl Fn(u128, u128, usize) -> u128) {
    let a = [
        0x573217af561b6214_89ffabc441648041,
        0x2338128890530184_4adb7c505f1b026a,
    ];
    let b = [
        0x01234567fedcba98_7181433556732867,
        0x456a789abcdfe541_0bd91374ed7acb67,
    ];
    let mut v = vm(&[0xc4, 0xe0 | map, 0x7d, op, 0xc9, mask, 0xc3]);
    v.cpu.ymm[0] = halves(a[0], a[1]);
    v.cpu.ymm[1] = halves(b[0], b[1]);
    let expected = halves(reference(a[0], b[0], 0), reference(a[1], b[1], 1));
    v.run().unwrap();
    assert_eq!(v.cpu.ymm[0], halves(a[0], a[1]));
    assert_eq!(v.cpu.ymm[1], expected, "{op:x} {mask:x}");
}

#[test]
fn immediate_blends_and_shuffle_handle_aliased_rhs() {
    for mask in [0, 1, 0x35, 0x4c, 0x81, 0xad, 0xfe, 0xff] {
        for (op, bits) in [(0x0e, 16), (0x0c, 32), (0x02, 32), (0x0d, 64)] {
            packed(3, op, mask, |a, b, half| {
                lanes(bits, |j| {
                    let bit = j + if bits == 16 { 0 } else { half * (128 / bits) };
                    let source = if mask & (1 << bit) != 0 { b } else { a };
                    (source >> (j * bits)) as i64
                })
            });
        }
        packed(1, 0xc6, mask, |a, b, half| {
            lanes(64, |j| {
                let select = (mask >> (2 * half + j)) & 1;
                ((if j == 0 { a } else { b }) >> (64 * select)) as i64
            })
        });
    }
}

#[test]
fn align_and_sad_keep_independent_128_bit_windows() {
    for shift in [0, 1, 7, 15, 16, 17, 31, 32, 255] {
        packed(3, 0x0f, shift, |a, b, _| {
            lanes(8, |i| match i + usize::from(shift) {
                k @ 0..16 => byte(b, k),
                k @ 16..32 => byte(a, k - 16),
                _ => 0,
            })
        });
    }
    for mask in 0..64 {
        packed(3, 0x42, mask, |a, b, half| {
            let select = usize::from(mask >> (half * 3));
            lanes(16, |i| {
                (0..4)
                    .map(|k| (byte(a, (select & 4) + i + k) - byte(b, (select & 3) * 4 + k)).abs())
                    .sum()
            })
        });
    }
}

#[test]
fn minpos_selects_first_unsigned_tie_and_clears_other_words() {
    for j in 0..8 {
        let row = lanes(16, |k| if k >= j { 0x8123 } else { 0xffff });
        let mut v = vm(&[0xc4, 0xe2, 0x79, 0x41, 0xc0, 0xc3]);
        v.cpu.ymm[0] = halves(row, u128::MAX);
        v.run().unwrap();
        assert_eq!(v.cpu.ymm[0], [0x8123 | ((j as u64) << 16), 0, 0, 0]);
    }
}

#[test]
fn dot_masks_precede_reduction_and_repeat_per_half() {
    let low = [2.0f32, f32::NAN, 3., 4.];
    let high = [8.0f32, 11., -2., 1.];
    let pack = |a: [f32; 4]| lanes(32, |j| i64::from(a[j].to_bits()));
    let mut v = vm(&[0xc4, 0xe3, 0x7d, 0x40, 0xc9, 0xd5, 0xc3]);
    v.cpu.ymm[0] = halves(pack(low), pack(high));
    v.cpu.ymm[1] = [0x4000000040000000; 4];
    v.run().unwrap();
    assert_eq!(
        v.cpu.ymm[1],
        halves(pack([18., 0., 18., 0.]), pack([14., 0., 14., 0.]))
    );
    let mut v = vm(&[0xc4, 0xe3, 0x79, 0x41, 0xc9, 0x2e, 0xc3]);
    v.cpu.ymm[0] = [f64::NAN.to_bits(), 3f64.to_bits(), 5, 6];
    v.cpu.ymm[1] = [4f64.to_bits(); 4];
    v.run().unwrap();
    assert_eq!(v.cpu.ymm[1], [0, 12f64.to_bits(), 0, 0]);
}

#[test]
fn packed_double_minmax_select_second_for_ties_and_nan() {
    let nan = 0x7ff8_0000_0000_0043;
    for (op, expected) in [(0x5d, -9f64), (0x5f, 7f64)] {
        let mut v = vm(&[0xc5, 0xfd, op, 0xc9, 0xc3]);
        v.cpu.ymm[0] = [0, nan, 4f64.to_bits(), 7f64.to_bits()];
        v.cpu.ymm[1] = [1 << 63, 0, nan, (-9f64).to_bits()];
        v.run().unwrap();
        assert_eq!(v.cpu.ymm[1], [1 << 63, 0, nan, expected.to_bits()]);
    }
}

#[test]
fn scalar_sqrt_and_half_moves_can_overwrite_second_source() {
    for (prefix, op, expected) in [
        (0xf8, 0x16, [1, 9, 0, 0]),
        (0xf8, 0x12, [10, 2, 0, 0]),
        (0xfb, 0x51, [3f64.to_bits(), 2, 0, 0]),
        (0xfa, 0x51, [0x12345678_40400000, 2, 0, 0]),
    ] {
        let mut v = vm(&[0xc5, prefix, op, 0xc9, 0xc3]);
        v.cpu.ymm[0] = [
            if prefix == 0xfa {
                0x12345678_00000000
            } else {
                1
            },
            2,
            3,
            4,
        ];
        let value = match prefix {
            0xfb => 9f64.to_bits(),
            0xfa => u64::from(9f32.to_bits()),
            _ => 9,
        };
        v.cpu.ymm[1] = [value, 10, 11, 12];
        v.run().unwrap();
        assert_eq!(v.cpu.ymm[1], expected);
    }
}

#[test]
fn packed_loads_validate_width_and_alignment_before_writeback() {
    for (code, width, align) in [
        (&[0xc5, 0xfb, 0x12, 0x03, 0xc3][..], 8, 1),
        (&[0xc5, 0xff, 0x12, 0x03, 0xc3], 32, 1),
        (&[0xf2, 0x0f, 0xf0, 0x03, 0xc3], 16, 1),
        (&[0xc5, 0xff, 0xf0, 0x03, 0xc3], 32, 1),
        (&[0x66, 0x0f, 0x38, 0x2a, 0x03, 0xc3], 16, 16),
        (&[0xc4, 0xe2, 0x7d, 0x2a, 0x03, 0xc3], 32, 32),
        (&[0x66, 0x0f, 0x38, 0x01, 0x03, 0xc3], 16, 16),
        (&[0xc4, 0xe2, 0x7d, 0x01, 0x03, 0xc3], 32, 1),
        (&[0x66, 0x0f, 0x3a, 0x0c, 0x03, 0, 0xc3], 16, 16),
        (&[0xc4, 0xe3, 0x7d, 0x0c, 0x03, 0, 0xc3], 32, 1),
        (&[0xc5, 0xfa, 0x51, 0x03, 0xc3], 4, 1),
        (&[0xc5, 0xfb, 0x51, 0x03, 0xc3], 8, 1),
    ] {
        for available in [width, width + 1, width - 1] {
            let mut v = vm(code);
            let end = v.image.main_len;
            v.cpu.gpr[3] = v.image.base + (end - available) as u64;
            v.cpu.ymm[0] = [23, 24, 25, 26];
            if available >= width && available % align == 0 {
                v.run().unwrap();
            } else {
                assert!(v.run().unwrap_err().contains("memory access"), "{code:x?}");
                assert_eq!(v.ip, v.image.entry);
                assert_eq!(v.cpu.ymm[0], [23, 24, 25, 26]);
            }
        }
    }
}

#[test]
fn vex_half_moves_read_and_write_exactly_eight_bytes() {
    for prefix in [0xf8, 0xf9] {
        for op in [0x12, 0x16] {
            let mut v = vm(&[0xc5, prefix, op, 0x0b, 0xc5, prefix, op + 1, 0x03, 0xc3]);
            let p = v.image.base + v.image.main_len as u64 - 8;
            v.cpu.gpr[3] = p;
            v.image.put64(p, 11).unwrap();
            v.cpu.ymm[0] = [1, 2, 3, 4];
            v.cpu.ymm[1] = [5, 6, 7, 8];
            v.run().unwrap();
            assert_eq!(v.cpu.ymm[0], [1, 2, 3, 4]);
            assert_eq!(
                v.cpu.ymm[1],
                if op == 0x12 {
                    [11, 2, 0, 0]
                } else {
                    [1, 11, 0, 0]
                }
            );
            assert_eq!(v.image.read64(p).unwrap(), if op == 0x12 { 1 } else { 2 });
        }
    }
}

#[test]
fn scalar_sqrt_preserves_nan_payload_and_uses_negative_indefinite() {
    for (double, bits, expected) in [
        (false, 0xbf80_0000, 0xffc0_0000),
        (false, 0x8000_0000, 0x8000_0000),
        (false, 0x7fc0_0021, 0x7fc0_0021),
        (true, (-4f64).to_bits(), 0xfff8_0000_0000_0000),
        (true, 1 << 63, 1 << 63),
        (true, 0xfff0_0000_0000_0001, 0xfff8_0000_0000_0001),
    ] {
        for vex in [false, true] {
            let mut code = [0xc5, if double { 0xfb } else { 0xfa }, 0x51, 0xc1, 0xc3];
            if !vex {
                code[..2].copy_from_slice(&[if double { 0xf2 } else { 0xf3 }, 0x0f]);
            }
            let mut v = vm(&code);
            v.cpu.ymm[0] = [0xabcd_0123_0000_0000, 4, 5, 6];
            v.cpu.ymm[1][0] = bits;
            v.run().unwrap();
            let low = if double {
                expected
            } else {
                expected | 0xabcd_0123_0000_0000
            };
            let upper = if vex { [0, 0] } else { [5, 6] };
            assert_eq!(v.cpu.ymm[0], [low, 4, upper[0], upper[1]]);
        }
    }
}
