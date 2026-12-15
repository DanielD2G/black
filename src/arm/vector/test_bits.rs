use super::*;

impl Emit {
    pub(super) fn test_bits(&mut self, i: &Instruction, size: usize) -> Result<()> {
        if i.op1_kind() == Op::Memory {
            self.checked_vector_mem(i, size, false, i.encoding() == EncodingKind::Legacy)?;
        }
        for half in 0..size as u32 / 16 {
            self.vload(i, 0, 0, half, size)?;
            if i.op1_kind() == Op::Memory {
                self.emit(0x3dc001a1 | (half << 10));
            } else {
                self.vload(i, 1, 1, half, size)?;
            }
            let v = 2 + 2 * half;
            self.rr(0x4e201c00, v, 0, 1);
            self.rr(0x4e601c00, v + 1, 1, 0);
            if half != 0 {
                self.rr(0x4ea01c00, 2, 2, v);
                self.rr(0x4ea01c00, 3, 3, v + 1);
            }
        }
        for v in [2, 3] {
            let regs = (v << 5) | v;
            match i.mnemonic() {
                M::Vtestps => self.emit(0x6f210400 | regs),
                M::Vtestpd => self.emit(0x6f410400 | regs),
                _ => {}
            }
            self.emit(0x6e30a800 | regs);
        }
        // ZF tests (a & b) == 0. Black stores inverted CF, hence (!a & b) != 0.
        // A parity word of one clears both PF and AF.
        self.words.extend_from_slice(&[
            0x0e013c45, 0x0e013c66, 0x710000bf, 0x1a9f17e8, 0x710000df, 0x1a9f07e9, 0x2a080528,
            0x53030908, 0x52800029, 0xa9082408,
        ]);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::vm;
    #[test]
    fn masks_include_both_halves_and_only_sign_bits_for_floating_types() {
        for op in [0x17, 0x0e, 0x0f] {
            for vex in [0, 0x79, 0x7d] {
                if vex == 0 && op != 0x17 {
                    continue;
                }
                for src in [0xc1, 3] {
                    let code = if vex == 0 {
                        [0x66, 0x0f, 0x38, op, src, 0xc3]
                    } else {
                        [0xc4, 0xe2, vex, op, src, 0xc3]
                    };
                    let mut v = vm(&code);
                    let addr = v.image.gs + if vex == 0 { 0x500 } else { 0x505 };
                    let p = v.image.offset(addr, 32).unwrap();
                    v.cpu.gpr[3] = addr;
                    let mask = match op {
                        0x0e => 0x8000_0000_8000_0000,
                        0x0f => 1 << 63,
                        _ => u64::MAX,
                    };
                    for bit in 0..256 {
                        for kind in 0..3 {
                            let mut lhs = [0; 4];
                            let mut rhs = [0u64; 4];
                            rhs[bit / 64] = 1 << (bit % 64);
                            if kind > 0 {
                                lhs = rhs;
                            }
                            if kind == 2 {
                                rhs[(bit / 64 + 1) % 4] = u64::MAX;
                            }
                            let mut flags = 0x41;
                            for j in 0..if vex == 0x7d { 4 } else { 2 } {
                                if lhs[j] & rhs[j] & mask != 0 {
                                    flags &= !0x40;
                                }
                                if !lhs[j] & rhs[j] & mask != 0 {
                                    flags &= !1;
                                }
                            }
                            v.cpu.ymm[0] = lhs;
                            v.cpu.ymm[1] = rhs;
                            for (out, x) in v.image.mem[p..p + 32]
                                .as_chunks_mut::<8>()
                                .0
                                .iter_mut()
                                .zip(rhs)
                            {
                                out.copy_from_slice(&x.to_le_bytes());
                            }
                            let before = v.cpu.ymm;
                            v.cpu.set_flags(0xcd5);
                            v.run().unwrap();
                            assert_eq!(v.cpu.flags(), 0x602 | flags, "{code:x?} bit={bit}");
                            assert_eq!(v.cpu.ymm, before);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn faulting_sources_do_not_touch_results_or_flags() {
        for code in [
            [0xc4, 0xe2, 0x7d, 0x17, 3, 0xc3],
            [0xc4, 0xe2, 0xf5, 0x47, 3, 0xc3],
            [0xc4, 0xe2, 0x49, 0xf7, 3, 0xc3],
        ] {
            let mut v = vm(&code);
            v.cpu.gpr[3] = 0x7300_0000_0000;
            v.cpu.ymm[0] = [1, 2, 3, 4];
            v.cpu.gpr[0] = u64::MAX;
            v.cpu.set_flags(0x8d5);
            let flags = v.cpu.flags();
            assert!(v.run().unwrap_err().contains("memory access"));
            assert_eq!(v.cpu.ymm[0], [1, 2, 3, 4]);
            assert_eq!(v.cpu.gpr[0], u64::MAX);
            assert_eq!(v.cpu.flags(), flags);
        }
    }
}
