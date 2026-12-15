#[cfg(test)]
mod tests;
use super::*;

impl Emit {
    // W9 contains the new IE and PE bits. Only new, unmasked exceptions trap.
    fn mmx_exceptions(&mut self) {
        self.emit(0x0a661d2a);
        self.emit(0x2a0900c6);
        self.put(92, B);
        let skip = self.words.len();
        self.emit(0);
        self.imm(10, 8);
        self.put(TRAP, 10);
        self.imm(10, self.count);
        self.put(DONE, 10);
        self.imm(0, self.ip);
        self.emit(RET);
        self.words[skip] = 0x3400000a | (((self.words.len() - skip) as u32) << 5);
    }

    pub(super) fn mm_to_singles(&mut self) {
        self.get(B, 92);
        self.emit(0x9e6700a0);
        // Every i32 is exact in f64. A saturating i32 roundtrip would miss i32::MAX.
        self.words.extend_from_slice(&[
            0x0f20a401, 0x0e21d800, 0x0e617802, 0x4e61d821, 0x4e62e421, 0x6e31a821, 0x1e260029,
            0x2a2903e9, 0x121b0129,
        ]);
        self.mmx_exceptions();
    }

    pub(super) fn float_pair_to_mm(&mut self, i: &Instruction) -> Result<()> {
        let double = matches!(i.mnemonic(), M::Cvtpd2pi | M::Cvttpd2pi);
        let rounding = matches!(i.mnemonic(), M::Cvtpd2pi | M::Cvtps2pi);
        if i.op1_kind() == Op::Memory {
            if double {
                self.address(i, true)?;
                self.guard_range(16, false, true);
                self.emit(0x3dc001a0);
            } else {
                self.scalar_read(i, 8, 0xfc606800)?;
            }
        } else {
            let slot = xmm_slot(i.op1_register())?;
            self.emit(if double {
                0x3dc00000 | ((slot / 2) << 10)
            } else {
                0xfd400000 | (slot << 10)
            });
        }
        self.get(B, 92);
        // The dispatcher combines FTZ and DAZ into FPCR.FZ. Only DAZ affects inputs here.
        self.words
            .extend_from_slice(&[0x367800a6, 0xd53b440b, 0x37300066, 0x9267f96c, 0xd51b440c]);
        let precision = u32::from(double) << 22;
        let mode = u32::from(rounding) << 29;
        self.round_mm_pair(double, precision, mode);
        self.emit(0x4ea1b800 | precision);
        self.words.extend_from_slice(&[0x36780046, 0xd51b440b]);
        if double {
            self.emit(0x0ea12800);
        }
        self.mmx_exceptions();
        self.emit(0x9e660005);
        Ok(())
    }

    fn round_mm_pair(&mut self, double: bool, precision: u32, mode: u32) {
        // FRINTI/Z first. Only rounded values in [-2^31,2^31) may raise precision.
        self.emit(0x4ea19801 | precision | mode);
        if double {
            self.words.extend_from_slice(&[0xd2f83c05, 0x4e080ca2]);
        } else {
            self.emit(0x4f0665e2);
        }
        self.emit(0x6ea0f843 | precision);
        self.emit(0x6e22e424 | precision);
        self.emit(0x6ea1e463 | precision);
        self.emit(0x4e241c63);
        self.emit(0x4e21e404 | precision);
        // Reduce valid lanes with UMINV and inexact lanes with UMAXV.
        self.words.extend_from_slice(&[
            0x4e641c64, 0x6ee31c41, 0x6e31a863, 0x6e30a884, 0x1e260069, 0x1e26008a, 0x2a2903e9,
            0x12000129, 0x121b014a, 0x2a0a0129, 0x4ea11c20,
        ]);
    }
}
