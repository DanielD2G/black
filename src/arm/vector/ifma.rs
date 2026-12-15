use super::*;

impl Emit {
    pub(super) fn ifma(&mut self, i: &Instruction) -> Result<()> {
        let acc = reg(i.op0_register())?;
        let high = i.mnemonic() == M::Vpmadd52huq;
        self.emit_pairs(i, i.op0_register().size(), 2, false, |e, half| {
            e.emit(0x3dc00003 | ((acc + half) << 10));
            if high {
                // Shifting each input left by 12 removes the unused bits. UMULH
                // then gives bits 40..103 of the unsigned 52-by-52 product.
                e.words.extend_from_slice(&[
                    0x4f4c5400, 0x4f4c5421, 0x9e660005, 0x9e660026, 0x4e183c07, 0x4e183c28,
                    0x9bc67ca5, 0x9bc87ce7, 0x9e6700a2, 0x4e181ce2,
                ]);
            } else {
                // Only the low 20 bits of the two cross products survive above bit 31.
                e.words.extend_from_slice(&[
                    0x4ea00822, 0x4ea09c42, 0x4ea2bc42, 0x0ea12800, 0x0ea12821, 0x2ea13842,
                    0x2ea18002, 0x4f4c5442,
                ]);
            }
            e.emit(0x6f741443); // usra v3.2d, v2.2d, #12
            3
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::vm;

    const MASK: u64 = (1 << 52) - 1;

    #[test]
    fn ifma_masks_both_operands_then_wraps_the_full_accumulator() {
        let words = [
            0,
            1,
            1 << 26,
            MASK,
            u64::MAX,
            !MASK,
            0xfeed_abcd_1234_5678,
            0x7654_3210_dead_beef,
            MASK - 1,
            (1 << 51) + 1,
            0x5555_5555_5555_5555,
            0xaaaa_aaaa_aaaa_aaaa,
        ];
        for (op, shift) in [(0xb4, 0), (0xb5, 52)] {
            for wide in [false, true] {
                for (dst, lhs, rhs) in [
                    (0u8, 1u8, 2u8),
                    (1, 1, 2),
                    (2, 1, 2),
                    (0, 2, 2),
                    (1, 1, 1),
                    (15, 14, 13),
                    (0, 1, 3),
                    (1, 1, 3),
                ] {
                    let memory = rhs == 3;
                    let rex = 0xe2 ^ ((dst & 8) << 4) ^ ((rhs & 8) << 2);
                    let vex = 0x81 | ((!lhs & 15) << 3) | (u8::from(wide) << 2);
                    let mode = if memory { 0 } else { 0xc0 } | ((dst & 7) << 3) | (rhs & 7);
                    let code = [0xc4, rex, vex, op, mode, 0xc3];
                    let mut v = vm(&code);
                    let addr = v.image.gs + 0x401;
                    v.cpu.gpr[3] = addr;
                    for phase in 0..words.len() {
                        for (r, values) in v.cpu.ymm.iter_mut().enumerate() {
                            *values =
                                std::array::from_fn(|j| words[(phase + r * 3 + j) % words.len()]);
                        }
                        let a = v.cpu.ymm[lhs as usize];
                        let b = v.cpu.ymm[rhs as usize];
                        if memory {
                            for (j, x) in b.into_iter().enumerate() {
                                v.image.put64(addr + 8 * j as u64, x).unwrap();
                            }
                        }
                        let mut expected = v.cpu.ymm;
                        let acc = &mut expected[dst as usize];
                        for j in 0..4 {
                            let product = u128::from(a[j] & MASK) * u128::from(b[j] & MASK);
                            acc[j] = if wide || j < 2 {
                                acc[j].wrapping_add((product >> shift) as u64 & MASK)
                            } else {
                                0
                            };
                        }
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

    #[test]
    fn ifma_checks_the_whole_memory_operand_before_writing_the_destination() {
        for op in [0xb4, 0xb5] {
            for (vex, size) in [(0xf1, 16), (0xf5, 32)] {
                for short in [false, true] {
                    let mut v = vm(&[0xc4, 0xe2, vex, op, 0x03, 0xc3]);
                    let p = v.image.main_len - size;
                    v.image.mem[p..p + size].fill(0xff);
                    v.cpu.gpr[3] = v.image.base + p as u64 + u64::from(short);
                    v.cpu.ymm[0] = [u64::MAX; 4];
                    v.cpu.ymm[1] = [MASK; 4];
                    if short {
                        assert!(v.run().unwrap_err().contains("memory access"));
                        assert_eq!(v.cpu.ymm[0], [u64::MAX; 4]);
                    } else {
                        v.run().unwrap();
                        let mut result = [0; 4];
                        result[..size / 8].fill(if op == 0xb4 { 0 } else { MASK - 2 });
                        assert_eq!(v.cpu.ymm[0], result);
                    }
                }
            }
        }
    }
}
