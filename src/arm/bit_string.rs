use super::*;

impl Emit {
    pub(super) fn memory_bit(&mut self, i: &Instruction) -> Result<()> {
        let bits = (width(i, 0)? * 8) as u32;
        let write = i.mnemonic() != M::Bt;
        let lock = i.has_lock_prefix();
        self.address(i, false)?;
        if i.op1_kind() == Op::Register {
            // Register indices address a signed bit string. A negative index
            // selects a byte before the base, with the low three bits unchanged.
            self.get(B, slot(i.op1_register())?);
            self.emit(0x934300c8 | ((bits - 1) << 10)); // sbfx x8, x6, #3, #(bits-3)
            self.rr(0x8b000000, VA, VA, 8);
            self.emit(0x924008c6);
        } else {
            let bit = u32::from(i.immediate8()) & (bits - 1);
            self.imm(B, u64::from(bit & 7));
            if bit >= 8 {
                self.emit(0x9100018c | ((bit >> 3) << 10));
            }
        }
        if i.memory_base().is_gpr32()
            || i.memory_index().is_gpr32()
            || i.memory_base() == R::EIP
            || (i.memory_base() == R::None
                && i.memory_index() == R::None
                && i.memory_displ_size() == 4)
        {
            self.narrow(VA, 4, false);
        }
        self.add_segment(i);
        if write {
            if lock {
                self.pointer();
            }
            self.imm(8, 1);
            self.rr(0x9ac02000, 8, 8, B);
            if lock && exchange::lse() {
                // The signed bit address has already selected a single byte.
                // All three return its previous value for the carry flag.
                self.access(match i.mnemonic() {
                    M::Bts => 0x38e831a5, // ldsetalb w8,w5,[x13]
                    M::Btr => 0x38e811a5, // ldclralb
                    M::Btc => 0x38e821a5, // ldeoralb
                    _ => unreachable!(),
                });
                self.emit(0xd5033bbf);
            } else {
                if lock {
                    self.access(0x085ffda5);
                } else {
                    self.mem(A, 1, true);
                }
                let op = match i.mnemonic() {
                    M::Bts => 0xaa000000,
                    M::Btr => 0x8a200000,
                    M::Btc => 0xca000000,
                    _ => unreachable!(),
                };
                self.rr(op, OUT, A, 8);
                if lock {
                    self.access(0x0809fda7);
                    self.words.extend_from_slice(&[0x35ffffa9, 0xd5033bbf]);
                } else {
                    self.mem(OUT, 1, false);
                }
            }
            self.wrote = true;
        } else {
            self.indexed(0x38606805);
        }
        self.rr(0x9ac02400, 9, A, B);
        self.rr(0xaa200000, 9, 31, 9);
        self.get(10, FLAGS);
        self.emit(0xb363012a);
        self.put(FLAGS, 10);
        Ok(())
    }
}
#[cfg(test)]
mod tests;
