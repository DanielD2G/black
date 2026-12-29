use super::*;

impl Emit {
    pub(super) fn bit_manipulation(&mut self, i: &Instruction) -> Result<()> {
        let wide = width(i, 0)? == 8;
        let sf = u32::from(wide) << 31;
        let bits = if wide { 64 } else { 32 };
        let m = i.mnemonic();
        if m == M::Mulx {
            self.get(A, 2);
            self.load(i, 2, B)?;
            if wide {
                self.words.extend_from_slice(&[0x9b067ca7, 0x9bc67ca8]);
            } else {
                self.words
                    .extend_from_slice(&[0x9ba67ca7, 0xd360fce8, 0x2a0703e7]);
            }
            // The high product wins when MULX destinations overlap.
            self.put(slot(i.op1_register())?, OUT);
            self.put(slot(i.op0_register())?, 8);
            return Ok(());
        }
        self.load(i, 1, A)?;
        if i.op_count() == 3 {
            self.load(i, 2, B)?;
        }
        match m {
            M::Pdep | M::Pext => {
                // Pick the least significant remaining mask bit each time.
                // PEXT swaps the role of input and output bit positions.
                self.imm(OUT, 0);
                self.imm(9, 1);
                self.emit(0xb4000126); // cbz x6, done
                self.emit(0xcb0603ea);
                self.emit(0x8a06014a);
                let (src, dst) = if m == M::Pdep { (9, 10) } else { (10, 9) };
                self.rr(0xea000000, 31, A, src);
                self.rr(0xaa000000, 8, OUT, dst);
                self.emit(0x9a871107);
                self.emit(0xca0a00c6);
                self.emit(0xd37ff929);
                self.emit(0xb5ffff26); // cbnz x6, next
                self.put(slot(i.op0_register())?, OUT);
                return Ok(());
            }
            M::Andn => {
                self.emit(0x0a2500c7 | sf);
                self.imm(10, 1);
            }
            M::Blsi | M::Blsr | M::Blsmsk => {
                self.emit(if m == M::Blsi { 0x4b0503e8 } else { 0x510004a8 } | sf);
                self.emit(
                    if m == M::Blsmsk {
                        0x4a0800a7
                    } else {
                        0x0a0800a7
                    } | sf,
                );
                self.emit(0x710000bf | sf);
                self.emit(if m == M::Blsi { 0x1a9f17ea } else { 0x1a9f07ea });
            }
            M::Bzhi | M::Bextr => {
                if m == M::Bextr {
                    self.emit(0x53001cc8);
                    self.emit(0x7100011f | (bits << 10));
                    self.emit(0x1ac824a5 | sf);
                    self.emit(0x1a9f30a5 | sf);
                    self.emit(0x53083cc9);
                } else {
                    self.emit(0x53001cc9);
                }
                // Mask lengths beyond the word must not wrap like ARM variable shifts.
                self.emit(0x92800008);
                self.emit(0x1ac92108 | sf);
                self.emit(0x0a2800a8 | sf);
                self.emit(0x7100013f | (bits << 10));
                self.emit(0x1a853107 | sf);
                if m == M::Bzhi {
                    self.emit(0x1a9f27ea);
                } else {
                    self.imm(10, 1);
                }
            }
            _ => unreachable!(),
        }
        self.emit(0x6a0700ff | sf);
        self.emit(0xd53b4209);
        self.emit(0xaa0a7529); // Black stores the inverse of CF.
        self.put(FLAGS, 9);
        self.put(slot(i.op0_register())?, OUT);
        Ok(())
    }
}
#[cfg(test)]
mod tests;
