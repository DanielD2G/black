use super::*;

impl Emit {
    pub(super) fn round_float(
        &mut self,
        i: &Instruction,
        scalar: bool,
        double: bool,
    ) -> Result<()> {
        // FRINTN/M/P/Z select the immediate direction. FRINTI uses MXCSR.RC via FPCR.
        // Bit 3 only affects precision exceptions, which Black does not reflect in MXCSR.
        let mode = usize::from((i.immediate8() & 7).min(4));
        let precision = u32::from(double) << 22;
        if scalar {
            let src = i.op_count() - 2;
            if i.op_kind(src) == Op::Memory {
                self.scalar_source(i, src, 0, double)?;
            } else {
                let index = reg(i.op_register(src))?;
                self.emit(if double {
                    0xfd400000 | (index << 11)
                } else {
                    0xbd400000 | (index << 12)
                });
            }
            let op = [0x1e244000, 0x1e254000, 0x1e24c000, 0x1e25c000, 0x1e27c000][mode];
            self.emit(op | precision);
            return self.conversion_store(i, double);
        }
        let width = self.packed_source(i)?;
        let op = [0x4e218800, 0x4e219800, 0x4ea18800, 0x4ea19800, 0x6ea19800][mode] | precision;
        self.emit(op);
        if width == 32 {
            self.emit(op | (1 << 5) | 1);
            self.emit(0xad000400 | (reg(i.op0_register())? << 15));
            return Ok(());
        }
        self.vstore(i, 0, 0, 16)
    }

    pub(super) fn insert_integer(&mut self, i: &Instruction, bytes: u32) -> Result<()> {
        let src = i.op_count() - 2;
        let lanes = 16 / bytes;
        let lane = i.immediate8() as u32 & (lanes - 1);
        if i.op_kind(src) == Op::Memory {
            self.load(i, src, A)?;
        } else {
            self.get(A, slot(i.op_register(src))?);
        }
        if i.encoding() == EncodingKind::Legacy {
            let index = reg(i.op0_register())? * lanes + lane;
            self.emit(0x39000000 | (bytes.trailing_zeros() << 30) | (index << 10) | A);
            return Ok(());
        }
        self.vload(i, 1, 0, 0, 16)?;
        let imm5 = (lane * 2 + 1) * bytes;
        self.emit(0x4e001c00 | (imm5 << 16) | (A << 5));
        self.vstore(i, 0, 0, 16)
    }

    pub(super) fn insert_ps(&mut self, i: &Instruction) -> Result<()> {
        let src = i.op_count() - 2;
        let imm = i.immediate8() as u32;
        let dst = (imm >> 4) & 3;
        let lane = if i.op_kind(src) == Op::Memory {
            0
        } else {
            imm >> 6
        };
        let zero = imm & 15;
        self.vload(i, src - 1, 0, 0, 16)?;
        self.scalar_source(i, src, 1, false)?;
        if zero == 15 {
            self.emit(0x4f00e400);
        } else {
            if zero & (1 << dst) == 0 {
                self.emit(0x6e040420 | (dst << 19) | (lane << 13));
            }
            for half in 0..2 {
                match (zero >> (half * 2)) & 3 {
                    0 => {}
                    1 => self.emit(0x4e041fe0 | (half << 20)),
                    2 => self.emit(0x4e0c1fe0 | (half << 20)),
                    _ => self.emit(0x4e081fe0 | (half << 20)),
                }
            }
        }
        self.vstore(i, 0, 0, 16)
    }

    pub(super) fn compare_float(&mut self, i: &Instruction, size: usize) -> Result<()> {
        let scalar = matches!(i.mnemonic(), M::Cmpss | M::Vcmpss | M::Cmpsd | M::Vcmpsd);
        let double = matches!(i.mnemonic(), M::Cmppd | M::Vcmppd | M::Cmpsd | M::Vcmpsd);
        let vex = i.encoding() == EncodingKind::VEX;
        let rhs = i.op_count() - 2;
        let memory = i.op_kind(rhs) == Op::Memory;
        let shape = (u32::from(scalar) << 28) | (u32::from(double) << 22);
        // AVX bit 4 distinguishes signaling from quiet predicates with identical result masks.
        let pred = i.immediate8() & if vex { 15 } else { 7 };
        if memory && !scalar {
            self.vector_mem(i, size, false)?;
        }
        for half in 0..size as u32 / 16 {
            self.vload(i, rhs - 1, 0, half, size)?;
            if scalar {
                self.scalar_source(i, rhs, 1, double)?;
            } else if memory {
                self.emit(0x3dc001a1 | (half << 10));
            } else {
                self.vload(i, rhs, 1, half, size)?;
            }
            match pred {
                0 | 4 => self.emit(0x4e21e402 | shape),
                1 | 5 => self.emit(0x6ea0e422 | shape),
                2 | 6 => self.emit(0x6e20e422 | shape),
                3 | 7 | 8 | 12 => {
                    // Ordered = (a < b) | (a >= b). Ordered unequal = (a < b) | (a > b).
                    self.emit(0x6ea0e422 | shape);
                    let strict = u32::from(pred & 8 != 0) << 23;
                    self.emit(0x6e21e403 | shape | strict);
                    self.emit(0x4ea31c42);
                }
                9 | 13 => self.emit(0x6e21e402 | shape),
                10 | 14 => self.emit(0x6ea1e402 | shape),
                11 => self.emit(0x4f00e402),
                15 => self.emit(0x4f07e7e2),
                _ => unreachable!(),
            }
            if matches!(pred, 3..=6 | 8..=10) {
                self.emit(0x6e205842);
            }
            if scalar {
                if !vex {
                    return self.scalar_store(i, double, 2);
                }
                self.emit(if double { 0x6e080440 } else { 0x6e040440 });
                return self.vstore(i, 0, 0, 16);
            }
            self.vstore(i, 2, half, size)?;
        }
        Ok(())
    }
}
