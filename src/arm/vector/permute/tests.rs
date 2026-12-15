use crate::tests::vm;

fn pack(dwords: [u32; 8]) -> [u64; 4] {
    std::array::from_fn(|i| u64::from(dwords[2 * i]) | u64::from(dwords[2 * i + 1]) << 32)
}

fn data(seed: u32) -> [u32; 8] {
    std::array::from_fn(|i| {
        let x = seed.wrapping_add(i as u32 * 479).wrapping_mul(2654435761);
        x ^ (x >> 16)
    })
}

#[test]
fn variable_permutations_mask_indices_and_keep_local_lanes_separate() {
    for op in [0x0c, 0x0d, 0x16, 0x36] {
        for wide in [false, true] {
            let local = op < 0x10;
            if !wide && !local {
                continue;
            }
            for dst in [0, 1, 2] {
                for source in [0xc2, 3] {
                    let vex = if wide { 0x75 } else { 0x71 };
                    let code = [0xc4, 0xe2, vex, op, source | dst << 3, 0xc3];
                    let mut v = vm(&code);
                    let addr = v.image.gs + 0x40b;
                    let p = v.image.offset(addr, 32).unwrap();
                    v.cpu.gpr[3] = addr;
                    for seed in 0..64 {
                        let input = data(seed);
                        let control = data(42_011 + seed);
                        let (a, b) = if local {
                            (input, control)
                        } else {
                            (control, input)
                        };
                        v.cpu.ymm[0] = [u64::MAX; 4];
                        v.cpu.ymm[1] = pack(a);
                        v.cpu.ymm[2] = pack(b);
                        for (i, x) in b.iter().enumerate() {
                            v.image.mem[p + 4 * i..p + 4 * i + 4].copy_from_slice(&x.to_le_bytes());
                        }
                        let result = std::array::from_fn(|i| {
                            if !wide && i >= 4 {
                                return 0;
                            }
                            let index = match op {
                                0x0c => (i & 4) + (control[i] as usize & 3),
                                0x0d => (i & 5) + (control[i & !1] as usize & 2),
                                _ => control[i] as usize & 7,
                            };
                            input[index]
                        });
                        let mut expected = v.cpu.ymm;
                        expected[dst as usize] = pack(result);
                        v.cpu.set_flags(0x8d5);
                        let flags = v.cpu.flags();
                        v.run().unwrap();
                        assert_eq!(v.cpu.ymm, expected, "{code:x?} seed={seed}");
                        assert_eq!(v.cpu.flags(), flags);
                    }
                }
            }
        }
    }
}

#[test]
fn all_immediate_selectors_preserve_aliased_sources_until_both_halves_are_ready() {
    let a = pack(data(11));
    let b = pack(data(37));
    for mask in 0..=255u8 {
        let mut code = Vec::new();
        for (dst, vex, op, src) in [
            (3, 0x75, 6, 0xc2),
            (4, 0x75, 0x46, 3),
            (5, 0x79, 5, 0xc1),
            (6, 0x7d, 5, 3),
            (7, 0xfd, 1, 0xc1),
            (8, 0xfd, 0, 3),
            (2, 0x75, 0x46, 0xc2),
            (1, 0xfd, 0, 0xc1),
        ] {
            let ext = if dst == 8 { 0x63 } else { 0xe3 };
            code.extend([0xc4, ext, vex, op, src | (dst & 7) << 3, mask]);
        }
        code.push(0xc3);
        let mut v = vm(&code);
        let addr = v.image.gs + 0x403;
        let p = v.image.offset(addr, 32).unwrap();
        for (i, x) in b.iter().enumerate() {
            v.image.mem[p + 8 * i..p + 8 * i + 8].copy_from_slice(&x.to_le_bytes());
        }
        v.cpu.gpr[3] = addr;
        v.cpu.ymm[1] = a;
        v.cpu.ymm[2] = b;
        v.cpu.ymm[5] = [u64::MAX; 4];
        let mut expected = v.cpu.ymm;
        for j in 0..4 {
            let selector = mask as usize >> (2 * j);
            let half = mask as usize >> (4 * (j / 2));
            let local = (j & 2) | ((mask as usize >> j) & 1);
            let joined = if half & 8 != 0 {
                0
            } else {
                [a, b][(half >> 1) & 1][(half & 1) * 2 + j % 2]
            };
            for d in [2, 3, 4] {
                expected[d][j] = joined;
            }
            expected[5][j] = if j < 2 { a[local] } else { 0 };
            expected[6][j] = b[local];
            expected[7][j] = a[selector & 3];
            expected[8][j] = b[selector & 3];
            expected[1][j] = a[selector & 3];
        }
        v.run().unwrap();
        assert_eq!(v.cpu.ymm, expected, "mask={mask:#x}");
    }
}

#[test]
fn memory_permutations_fault_before_any_destination_write() {
    for bytes in [
        &[0xc4, 0xe3, 0x75, 6, 3, 0x88][..],
        &[0xc4, 0xe3, 0x75, 0x46, 3, 0x10],
        &[0xc4, 0xe3, 0xfd, 0, 3, 0],
        &[0xc4, 0xe2, 0x75, 0x16, 3],
        &[0xc4, 0xe2, 0x75, 0x36, 3],
        &[0xc4, 0xe2, 0x71, 0x0d, 3],
        &[0xc4, 0xe2, 0x71, 0x0c, 3],
        &[0xc4, 0xe3, 0x79, 5, 3, 0],
    ] {
        let mut v = vm(&[bytes, &[0xc3]].concat());
        let start = 0x6d01_0020_0000;
        let offset = v.image.mem.len();
        v.image.mem.resize(offset + 4096, 0);
        v.image.windows.push(crate::pe::Window {
            start,
            size: 4096,
            offset,
            protection: 4,
        });
        let n = if bytes[2] & 4 != 0 { 32 } else { 16 };
        v.cpu.gpr[3] = start + 4097 - n;
        v.cpu.ymm[0] = pack(data(3));
        v.cpu.ymm[1] = pack(data(7));
        let before = v.cpu.ymm;
        assert!(v.run().unwrap_err().contains("memory access"));
        assert_eq!(v.cpu.ymm, before, "{bytes:x?}");
    }
}

#[test]
fn all_dword_shuffle_masks_keep_legacy_upper_halves_and_clear_vex_tails() {
    let a = data(57);
    let b = data(931);
    for mask in 0..=255u8 {
        let code = [
            0x66, 0x0f, 0x70, 0xd9, mask, 0xc5, 0xf9, 0x70, 0x23, mask, 0xc5, 0xfd, 0x70, 0xe9,
            mask, 0xc4, 0xe3, 0x7d, 4, 0x33, mask, 0xc5, 0xf0, 0xc6, 0xf9, mask, 0x0f, 0xc6, 0xc1,
            mask, 0x0f, 0xc6, 0xc9, mask, 0xc3,
        ];
        let mut v = vm(&code);
        let addr = v.image.gs + 0x403;
        let p = v.image.offset(addr, 32).unwrap();
        for (j, word) in b.iter().enumerate() {
            v.image.mem[p + 4 * j..p + 4 * j + 4].copy_from_slice(&word.to_le_bytes());
        }
        v.cpu.gpr[3] = addr;
        v.cpu.ymm[..8].fill(pack(b));
        v.cpu.ymm[1] = pack(a);
        let mut expected = v.cpu.ymm;
        let select = |i: usize| (i & 4) | ((mask as usize >> (2 * (i & 3))) & 3);
        expected[0] = pack(std::array::from_fn(|i| match i {
            0 | 1 => b[select(i)],
            2 | 3 => a[select(i)],
            _ => b[i],
        }));
        expected[1] = pack(std::array::from_fn(
            |i| if i < 4 { a[select(i)] } else { a[i] },
        ));
        expected[3] = pack(std::array::from_fn(
            |i| if i < 4 { a[select(i)] } else { b[i] },
        ));
        expected[4] = pack(std::array::from_fn(
            |i| if i < 4 { b[select(i)] } else { 0 },
        ));
        expected[5] = pack(std::array::from_fn(|i| a[select(i)]));
        expected[6] = pack(std::array::from_fn(|i| b[select(i)]));
        expected[7] = pack(std::array::from_fn(
            |i| if i < 4 { a[select(i)] } else { 0 },
        ));
        v.run().unwrap();
        assert_eq!(v.cpu.ymm, expected, "mask={mask:#x}");
    }
}
