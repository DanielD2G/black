use super::*;

impl Emit {
    pub(super) fn reciprocal(&mut self, i: &Instruction) -> Result<()> {
        let root = matches!(i.mnemonic(), M::Rsqrtss | M::Vrsqrtss);
        let src = i.op_count() - 1;
        self.vload(i, src - 1, 0, 0, 16)?;
        self.scalar_source(i, src, 1, false)?;
        // RCPSS and RSQRTSS treat denormal inputs as signed zero regardless of DAZ.
        self.words.extend_from_slice(&[
            0x1e260025, 0x531778a6, 0x120100a7, 0x710000df, 0x1a8500e5, 0x1e2700a1,
        ]);
        // MXCSR.RC does not select the estimate. The FP operations leave NZCV intact.
        self.words
            .extend_from_slice(&[0xd53b4409, 0x9268f52a, 0xeb0a013f, 0x54000040, 0xd51b440a]);
        if root {
            self.emit(0x1e21c021);
        }
        self.words
            .extend_from_slice(&[0x1e2e1002, 0x1e211841, 0x54000040, 0xd51b4409, 0x1e260028]);
        if root {
            // Negative normal inputs and negative infinity produce x86 indefinite.
            self.emit(0x2a070108);
        } else {
            self.words
                .extend_from_slice(&[0x53177906, 0x710000df, 0x1a8800e8]);
        }
        self.emit(0x4e041d00);
        self.vstore(i, 0, 0, 16)
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::vm;

    fn expected(raw: u32, root: bool) -> u32 {
        let sign = raw & 0x8000_0000;
        let f = f32::from_bits(raw);
        if f.is_nan() {
            return raw | 0x0040_0000;
        }
        if f.is_subnormal() || f == 0. {
            return sign | 0x7f80_0000;
        }
        if root && f < 0. {
            return 0xffc0_0000;
        }
        let value = 1. / if root { f.sqrt() } else { f };
        if value.is_subnormal() {
            sign
        } else {
            value.to_bits()
        }
    }

    #[test]
    fn scalar_reciprocal_signs_accuracy_and_merge_sources() {
        for vex in [false, true] {
            for opcode in [0x52, 0x53] {
                for rm in [0xc2, 0xc0, 3] {
                    let code = if vex {
                        [0xc5, 0xf2, opcode, rm, 0xc3]
                    } else {
                        [0xf3, 0x0f, opcode, rm, 0xc3]
                    };
                    let mut v = vm(&code);
                    let addr = v.image.gs + 0x505;
                    v.cpu.gpr[3] = addr;
                    let p = v.image.offset(addr, 4).unwrap();
                    let values = [
                        0,
                        1,
                        0x007f_ffff,
                        0x800000,
                        0x3f800000,
                        0x7e800000,
                        0x7f7f_ffff,
                        0x7f800000,
                        0x7fc0abcd,
                        0x7f805432,
                    ];
                    for raw in values
                        .into_iter()
                        .chain((1..255u32).map(|j| (j << 23) | ((j * 0x723d) & 0x7fffff)))
                    {
                        for value in [raw, raw | 0x8000_0000] {
                            let result = expected(value, opcode == 0x52);
                            v.image.mem[p..p + 4].copy_from_slice(&value.to_le_bytes());
                            for rc in 0..4 {
                                v.cpu.ymm[0] = [0x1111_2222_0000_0000 | value as u64, 2, 3, 4];
                                v.cpu.ymm[1] = [0x3333_4444_abc0_0000, 6, 7, 8];
                                v.cpu.ymm[2] = [value as u64, 12, 13, 14];
                                v.cpu.set_flags(0x8d5);
                                let flags = v.cpu.flags();
                                v.cpu.mxcsr = 0x1f80 | rc << 13;
                                let mut want = v.cpu.ymm;
                                if vex {
                                    want[0] = [want[1][0], want[1][1], 0, 0];
                                }
                                want[0][0] = want[0][0] & 0xffff_ffff_0000_0000 | result as u64;
                                v.run().unwrap();
                                assert_eq!(v.cpu.ymm, want, "{code:x?}, {value:#x}, rc={rc}");
                                assert_eq!(v.cpu.flags(), flags);
                                assert_eq!(v.cpu.mxcsr, 0x1f80 | rc << 13);
                            }
                        }
                    }
                }
            }
        }
    }
}
