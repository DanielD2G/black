#[cfg(test)]
mod tests;
use super::*;

impl Emit {
    pub(super) fn now_fpcr(&mut self, m: M, chained_reg: bool) -> u32 {
        // 3DNow! ignores MXCSR. Distinct save registers identify the rounding
        // mode so adjacent register ops can share it without crossing a fault.
        let (saved, mode) = if m == M::Pi2fd {
            (7, 7 << 22)
        } else {
            (8, 1 << 24)
        };
        let restore = 0xd51b4400 | saved;
        if chained_reg && self.words.last() == Some(&restore) {
            self.words.pop();
        } else {
            self.emit(0xd53b4400 | saved);
            self.imm(10, mode);
            self.emit(0xd51b440a);
        }
        restore
    }

    pub(super) fn mmx_float(&mut self, m: M) -> Result<()> {
        match m {
            M::Pi2fd => self.emit(0x0e21d822),
            M::Pfcmpeq => self.emit(0x0e21e402),
            M::Pfcmpgt => self.emit(0x2ea1e402),
            M::Pfcmpge => self.emit(0x2e21e402),
            M::Pfmin | M::Pfmax => {
                self.emit(if m == M::Pfmin {
                    0x0ea1f402
                } else {
                    0x0e21f402
                });
                // Both min and max canonicalize either signed zero to +0.
                self.words.extend_from_slice(&[0x0f000403, 0x0e23d442]);
            }
            M::Pfadd | M::Pfsub | M::Pfsubr | M::Pfacc | M::Pfnacc | M::Pfpnacc => {
                let (left, right) = match m {
                    M::Pfsubr => (1, 0),
                    M::Pfacc | M::Pfnacc | M::Pfpnacc => {
                        self.words.extend_from_slice(&[0x0e811803, 0x0e815801]);
                        if m == M::Pfpnacc {
                            self.words.extend_from_slice(&[0x1e214024, 0x6e040481]);
                        }
                        (3, 1)
                    }
                    _ => (0, 1),
                };
                let add = matches!(m, M::Pfadd | M::Pfacc | M::Pfpnacc);
                self.rr(if add { 0x0e20d400 } else { 0x0ea0d400 }, 2, left, right);
                // Exact cancellation of nonzero operands retains the first operand's sign.
                self.rr(0x2e20ec00, 4, left, right);
                self.emit(0x0ea0e803 | (left << 5));
                self.words
                    .extend_from_slice(&[0x0e241c63, 0x0f3f5463, 0x0ea31c42]);
                self.saturate_now();
            }
            M::Pfmul => {
                self.emit(0x2e21dc02);
                self.saturate_now();
            }
            M::Pfrcp | M::Pfrsqrt => {
                self.emit(0x1e2e1003);
                if m == M::Pfrsqrt {
                    // 1/sqrt(abs(x)), with the input sign restored even for -0.
                    self.words.extend_from_slice(&[
                        0x1e20c024, 0x1e21c084, 0x1e241862, 0x2f210421, 0x2f3f5422,
                    ]);
                } else {
                    self.emit(0x1e211862);
                }
                self.emit(0x0e040442);
                self.saturate_now();
            }
            M::Pfrcpit1 | M::Pfrsqit1 | M::Pfrcpit2 => self.refine_now(m),
            _ => return Err("unsupported 3DNow! operation".into()),
        }
        Ok(())
    }

    fn saturate_now(&mut self) {
        // Subtract one ULP from either infinity to obtain the signed largest normal.
        self.words
            .extend_from_slice(&[0x0f0767e3, 0x0f215444, 0x2ea48c63, 0x0ea38442]);
    }

    fn refine_now(&mut self, m: M) {
        self.words.extend_from_slice(&[0x0e617800, 0x0e617821]);
        if m == M::Pfrcpit2 {
            // AMD 26569, PFRCPIT2 expands bit 22 into eight omitted fraction bits.
            self.words
                .extend_from_slice(&[0x4f4c5403, 0x4f780463, 0x6f744460, 0x6e61dc02, 0x0e616842]);
            self.saturate_now();
        } else {
            // FRECPS/FRSQRTS compute 2 - a*b or (3 - a*b)/2. Account for
            // the one's complement before rounding to a 32-bit significand.
            let sqrt = m == M::Pfrsqit1;
            self.emit(if sqrt { 0x4ee1fc02 } else { 0x4e61fc02 });
            self.imm(A, (1023 - 31 - u64::from(sqrt)) << 52);
            self.words
                .extend_from_slice(&[0x4e080ca3, 0x4ee3d442, 0x6f6b2442]);
            // Keep the low 23 fraction bits and rebias the exponent of the positive correction.
            self.words.extend_from_slice(&[
                0x0ea12843, 0x0f388442, 0x0f026404, 0x0ea48442, 0x0f295463, 0x2f374462,
            ]);
        }
    }
}
