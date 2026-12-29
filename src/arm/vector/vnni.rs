use super::*;

const U: u32 = 1 << 29;

impl Emit {
    pub(super) fn vnni_extended(&mut self, i: &Instruction) -> Result<()> {
        let (words, lhs, rhs) = match i.mnemonic() {
            M::Vpdpbssd | M::Vpdpbssds => (false, 0, 0),
            M::Vpdpbsud | M::Vpdpbsuds => (false, 0, U),
            M::Vpdpbuud | M::Vpdpbuuds => (false, U, U),
            M::Vpdpwsud | M::Vpdpwsuds => (true, 0, U),
            M::Vpdpwusd | M::Vpdpwusds => (true, U, 0),
            M::Vpdpwuud | M::Vpdpwuuds => (true, U, U),
            _ => unreachable!(),
        };
        let saturate = matches!(
            i.mnemonic(),
            M::Vpdpbssds | M::Vpdpbsuds | M::Vpdpbuuds | M::Vpdpwsuds | M::Vpdpwusds | M::Vpdpwuuds
        );
        let acc = reg(i.op0_register())?;
        self.emit_pairs(i, i.op0_register().size(), 2, false, |e, half| {
            e.emit(0x3dc00002 | ((acc + half) << 10));
            if words {
                e.vnni_words(lhs, rhs, saturate);
            } else {
                e.vnni_bytes(lhs, rhs, saturate);
            }
            2
        })
    }

    fn vnni_bytes(&mut self, lhs: u32, rhs: u32, saturate: bool) {
        let dot = if lhs == rhs {
            std::arch::is_aarch64_feature_detected!("dotprod").then_some(0x4e819402 | lhs)
        } else {
            // USDOT takes its unsigned input first.
            std::arch::is_aarch64_feature_detected!("i8mm").then_some(0x4e809c22)
        };
        if let Some(op) = dot {
            if !saturate {
                self.emit(op);
                return;
            }
            self.words.extend_from_slice(&[0x4f000403, op | 1]);
        } else {
            if lhs == rhs {
                self.words
                    .extend_from_slice(&[0x0e21c003 | lhs, 0x4e21c004 | lhs]);
            } else {
                self.words.extend_from_slice(&[
                    0x0f08a403, 0x2f08a424, 0x4e649c63, 0x4f08a400, 0x6f08a421, 0x4e619c04,
                ]);
            }
            self.words
                .extend_from_slice(&[0x4e602863 | lhs, 0x4e602884 | lhs, 0x4ea4bc63]);
        }
        self.emit(if saturate {
            0x4ea30c42 | lhs
        } else {
            0x4ea38442
        });
    }

    fn vnni_words(&mut self, lhs: u32, rhs: u32, saturate: bool) {
        if lhs == rhs {
            self.words.extend_from_slice(&[0x2e61c003, 0x6e61c004]);
        } else {
            self.words.extend_from_slice(&[
                0x0f10a403 | lhs,
                0x0f10a424 | rhs,
                0x4ea49c63,
                0x4f10a400 | lhs,
                0x4f10a421 | rhs,
                0x4ea19c04,
            ]);
        }
        if saturate {
            // Mixed products fit i32, but their pair sum can overflow before
            // cancellation by the accumulator. Narrow only after the 64-bit add.
            let u = lhs & rhs;
            self.words.extend_from_slice(&[
                0x4ea02863 | u,
                0x4ea02884 | u,
                0x0ea21063 | u,
                0x4ea21084 | u,
                0x0ea14862 | u,
                0x4ea14882 | u,
            ]);
        } else {
            self.words.extend_from_slice(&[0x4ea4bc63, 0x4ea38442]);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::vm;

    fn lane(x: u32, bits: u32, signed: bool) -> i64 {
        if signed {
            ((x << (32 - bits)) as i32 >> (32 - bits)) as i64
        } else {
            i64::from(x) & ((1i64 << bits) - 1)
        }
    }

    fn dot(a: u32, b: u32, c: u32, op: u8, prefix: u8) -> u32 {
        let bits = if op < 0xd2 { 8 } else { 16 };
        let mut result = lane(c, 32, prefix != 0);
        for j in 0..32 / bits {
            result += lane(a >> (bits * j), bits, prefix & 2 != 0)
                * lane(b >> (bits * j), bits, prefix & 1 != 0);
        }
        match (op & 1, prefix) {
            (0, _) => result as u32,
            (_, 0) => result.min(u32::MAX as i64) as u32,
            _ => result.clamp(i32::MIN as i64, i32::MAX as i64) as u32,
        }
    }

    fn check_dot(op: u8, prefix: u8, wide: bool, dst: u8, lhs: u8, rhs: u8) {
        let memory = rhs == 3;
        let rex = 0xe2 ^ ((dst & 8) << 4) ^ ((rhs & 8) << 2);
        let vex = ((!lhs & 15) << 3) | prefix | (u8::from(wide) << 2);
        let modrm = if memory { 0 } else { 0xc0 } | ((dst & 7) << 3) | (rhs & 7);
        let code = [0xc4, rex, vex, op, modrm, 0xc3];
        let mut v = vm(&code);
        v.cpu.ymm[dst as usize] = [
            0x7fffffff_80000000,
            0x7fffffff_80000000,
            0x80000000_7fffffff,
            0xfffffffe_00000001,
        ];
        v.cpu.ymm[rhs as usize] = [
            0xffffffff_ffffffff,
            0x80008000_7fff7fff,
            0xffffffff_ffffffff,
            0xefcd6789_abcdfbad,
        ];
        v.cpu.ymm[lhs as usize] = [
            0x80008000_7fff7fff,
            0xffffffff_ffffffff,
            0x80808080_7f7f7f7f,
            0xf15a0034_8101ef22,
        ];
        let a = v.cpu.ymm[lhs as usize];
        let b = v.cpu.ymm[rhs as usize];
        if memory {
            v.cpu.ymm[rhs as usize] = [0; 4];
            let addr = v.image.gs + 0x411;
            v.cpu.gpr[3] = addr;
            for (j, x) in b.into_iter().enumerate() {
                v.image.put64(addr + j as u64 * 8, x).unwrap();
            }
        }
        let mut expected = v.cpu.ymm;
        for (j, x) in expected[dst as usize].iter_mut().enumerate() {
            let part = |shift: u32| {
                u64::from(dot(
                    (a[j] >> shift) as u32,
                    (b[j] >> shift) as u32,
                    (*x >> shift) as u32,
                    op,
                    prefix,
                ))
            };
            *x = if wide || j < 2 {
                part(0) | (part(32) << 32)
            } else {
                0
            };
        }
        v.cpu.set_flags(0x8d5);
        let flags = v.cpu.flags();
        v.run().unwrap();
        assert_eq!(v.cpu.ymm, expected, "{code:x?}");
        assert_eq!(v.cpu.flags(), flags);
    }

    #[test]
    fn vnni_extended_preserves_full_products_until_final_saturation() {
        for (base, prefixes) in [(0x50, [0, 2, 3]), (0xd2, [0, 1, 2])] {
            for prefix in prefixes {
                for op in [base, base + 1] {
                    for wide in [false, true] {
                        for (dst, lhs, rhs) in [
                            (0, 1, 2),
                            (1, 1, 2),
                            (2, 1, 2),
                            (0, 1, 1),
                            (1, 1, 1),
                            (15, 14, 13),
                            (0, 1, 3),
                            (1, 1, 3),
                        ] {
                            check_dot(op, prefix, wide, dst, lhs, rhs);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn vnni_extended_checks_all_lanes_before_writeback() {
        for op in [0x51, 0xd3] {
            for (vex, size) in [(0x72, 16), (0x76, 32)] {
                let mut v = vm(&[0xc4, 0xe2, vex, op, 3, 0xc3]);
                v.cpu.gpr[3] = v.image.base + v.image.main_len as u64 - size + 1;
                v.cpu.ymm[0] = [u64::MAX; 4];
                v.cpu.ymm[1] = [u64::MAX; 4];
                v.image.mem[v.image.main_len - size as usize..v.image.main_len].fill(1);
                assert!(v.run().unwrap_err().contains("memory access"));
                assert_eq!(v.cpu.ymm[0], [u64::MAX; 4]);
            }
        }
    }
}
