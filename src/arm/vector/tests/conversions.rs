use super::*;

fn singles(values: [u32; 8]) -> [u64; 4] {
    std::array::from_fn(|j| values[2 * j] as u64 | (values[2 * j + 1] as u64) << 32)
}

fn narrow(values: [u16; 8], wide: bool) -> [u64; 4] {
    let packed = lanes(16, |j| i64::from(values[j]));
    halves(if wide { packed } else { packed as u64 as u128 }, 0)
}

#[test]
fn f16c_immediate_mxcsr_daz_ftz_and_restore() {
    let src = singles([
        0x3f801000, 0xbf801000, 0x00000001, 0x80000001, 0x7f7fffff, 0xff7fffff, 0x7f800001,
        0x33800000,
    ]);
    for imm in [0, 1, 2, 3, 4, 5, 6, 7, 0xfa] {
        for control in [0u64, 0x2000, 0x4000, 0x6000, 0x8040, 0x8000, 0x40] {
            let rc = if imm & 4 != 0 {
                (control >> 13) as u8 & 3
            } else {
                imm & 3
            };
            let up = rc == 2;
            let down = rc == 1;
            let daz = control & 0x40 != 0;
            let result = [
                0x3c00 + u16::from(up),
                0xbc00 + u16::from(down),
                u16::from(up && !daz),
                0x8000 + u16::from(down && !daz),
                if rc == 0 || up { 0x7c00 } else { 0x7bff },
                if rc == 0 || down { 0xfc00 } else { 0xfbff },
                0x7e00,
                1,
            ];
            for wide in [false, true] {
                let vex = if wide { 0x7d } else { 0x79 };
                let mut v = vm(&[
                    0xc4, 0xe3, vex, 0x1d, 0xc0, imm, 0xc4, 0xe3, 0x79, 0x1d, 0xca, 4, 0xc3,
                ]);
                v.cpu.mxcsr = 0x1f80 | control;
                v.cpu.ymm[0] = src;
                v.cpu.ymm[1] = src;
                v.run().unwrap();
                assert_eq!(v.cpu.ymm[0], narrow(result, wide), "{imm} / {control:x}");
                let restored = ((control >> 13) & 3) as u8;
                assert_eq!(
                    v.cpu.ymm[2][0] as u32,
                    0xbc003c00 + u32::from(restored == 2) + (u32::from(restored == 1) << 16)
                );
            }
        }
    }
}

#[test]
fn f16c_memory_exact_store() {
    for wide in [false, true] {
        let mut v = vm(&[0xc4, 0xe3, if wide { 0x7d } else { 0x79 }, 0x1d, 3, 2, 0xc3]);
        let addr = v.image.gs + 0x411;
        let p = v.image.offset(addr, 24).unwrap();
        v.cpu.gpr[3] = addr;
        v.cpu.ymm[0] = singles([0x3f801000; 8]);
        v.image.mem[p..p + 24].fill(0x55);
        v.run().unwrap();
        let n = if wide { 16 } else { 8 };
        assert_eq!(&v.image.mem[p..p + n], [1, 0x3c].repeat(n / 2));
        assert_eq!(&v.image.mem[p + n..p + 24], vec![0x55; 24 - n]);
    }
}

#[test]
fn bfloat_rne_nan_flush_and_alias() {
    let src = singles([
        0x3f808000, 0x3f818000, 0x7f800001, 0xffa71234, 0x7f7fffff, 0x807fffff, 0x007fffff,
        0xff800000,
    ]);
    for wide in [false, true] {
        for memory in [false, true] {
            let mut v = vm(&[
                0xc4,
                0xe2,
                if wide { 0x7e } else { 0x7a },
                0x72,
                if memory { 3 } else { 0xc0 },
                0xc3,
            ]);
            v.cpu.mxcsr = 0x5f80;
            v.cpu.ymm[0] = src;
            v.cpu.gpr[3] = v.image.gs + 0x411;
            for (j, value) in src.into_iter().enumerate() {
                v.image.put64(v.cpu.gpr[3] + 8 * j as u64, value).unwrap();
            }
            v.run().unwrap();
            assert_eq!(
                v.cpu.ymm[0],
                narrow(
                    [0x3f80, 0x3f82, 0x7fc0, 0xffe7, 0x7f80, 0x8000, 0, 0xff80],
                    wide
                )
            );
            assert_eq!(v.cpu.mxcsr, 0x5f80);
        }
    }
}

#[test]
fn expand_bfloat_and_half_even_odd_broadcast() {
    let data = [
        0x0001u16, 0x8000, 0x3c00, 0x4000, 0xbc00, 0x7c00, 0x7e01, 0xfc00,
    ];
    let expanded = [
        0x33800000, 0x80000000, 0x3f800000, 0x40000000, 0xbf800000, 0x7f800000, 0x7fc02000,
        0xff800000,
    ];
    for wide in [false, true] {
        for (op, prefix) in [
            (0xb0, 0x78),
            (0xb0, 0x79),
            (0xb0, 0x7a),
            (0xb0, 0x7b),
            (0xb1, 0x79),
            (0xb1, 0x7a),
        ] {
            let mut v = vm(&[0xc4, 0xe2, prefix | if wide { 4 } else { 0 }, op, 3, 0xc3]);
            v.cpu.mxcsr = 0xffc0;
            v.cpu.ymm[0] = [u64::MAX; 4];
            v.cpu.gpr[3] = v.image.gs + 0x411;
            let p = v.image.offset(v.cpu.gpr[3], 32).unwrap();
            for j in 0..16 {
                v.image.mem[p + 2 * j..p + 2 * j + 2]
                    .copy_from_slice(&data[(j + j / 8) % 8].to_le_bytes());
            }
            let expected = singles(std::array::from_fn(|j| {
                if !wide && j >= 4 {
                    return 0;
                }
                let k = if op == 0xb1 {
                    0
                } else {
                    (2 * j + usize::from(matches!(prefix, 0x78 | 0x7b)) + j / 4) % 8
                };
                if prefix >= 0x7a {
                    (data[k] as u32) << 16
                } else {
                    expanded[k]
                }
            }));
            v.run().unwrap();
            assert_eq!(v.cpu.ymm[0], expected, "{op:x} {prefix:x} {wide}");
        }
    }
}

#[test]
fn memory_conversions_guard_the_entire_source_before_committing() {
    for (op, prefix, width) in [
        (0xb1, 0x7d, 2),
        (0xb1, 0x7e, 2),
        (0xb0, 0x79, 16),
        (0xb0, 0x7f, 32),
        (0x72, 0x7e, 32),
    ] {
        let mut v = vm(&[0xc4, 0xe2, prefix, op, 3, 0xc3]);
        let p = v.image.mem.len();
        v.image.mem.resize(p + 4096, 0);
        let page = 0x6f40_0010_0000;
        v.image.windows.push(crate::pe::Window {
            start: page,
            size: 4096,
            offset: p,
            protection: 2,
        });
        v.cpu.gpr[3] = page + 4096 - width;
        v.cpu.ymm[0] = [u64::MAX; 4];
        v.run().unwrap();
        assert_eq!(v.cpu.ymm[0], [0; 4]);
        v.cpu.gpr[3] += 1;
        v.cpu.ymm[0] = [u64::MAX; 4];
        assert!(v.run().unwrap_err().contains("memory access"));
        assert_eq!(v.cpu.ymm[0], [u64::MAX; 4]);
    }
}

#[test]
fn directed_half_matches_mxcsr_for_boundaries_and_random_bits() {
    let mut seed = 0x9e3779b9u32;
    for mode in 1..=3 {
        let mut directed = vm(&[0xc4, 0xe3, 0x7d, 0x1d, 0xc1, mode, 0xc3]);
        let mut reference = vm(&[0xc4, 0xe3, 0x7d, 0x1d, 0xc1, 4, 0xc3]);
        for round in 0..4 {
            for control in [0, 0x40, 0x8000, 0x8040] {
                directed.cpu.mxcsr = 0x1f80 | control | (round << 13);
                reference.cpu.mxcsr = 0x1f80 | control | (u64::from(mode) << 13);
                for batch in 0..32 {
                    let input = match batch {
                        0 => [
                            0, 0x80000000, 0x7f800000, 0xff800000, 0x7f800001, 0xff800001,
                            0x7fc12345, 0xffc12345,
                        ],
                        1 => [
                            1, 0x80000001, 0x007fffff, 0x807fffff, 0x33800001, 0xb3800001,
                            0x32ffffff, 0xb2ffffff,
                        ],
                        2 => [
                            0x477fe000, 0xc77fe000, 0x477fe001, 0xc77fe001, 0x477ff000, 0xc77ff000,
                            0x7f7fffff, 0xff7fffff,
                        ],
                        _ => std::array::from_fn(|_| {
                            seed ^= seed << 13;
                            seed ^= seed >> 17;
                            seed ^= seed << 5;
                            seed
                        }),
                    };
                    directed.cpu.ymm[0] = singles(input);
                    reference.cpu.ymm[0] = singles(input);
                    directed.run().unwrap();
                    reference.run().unwrap();
                    assert_eq!(
                        directed.cpu.ymm[1], reference.cpu.ymm[1],
                        "mode={mode}, mxcsr={:x}, {input:x?}",
                        directed.cpu.mxcsr
                    );
                }
            }
        }
    }
}
