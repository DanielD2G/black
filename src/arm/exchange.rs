use super::*;
mod pair8;

impl Emit {
    pub(super) fn atomic_update(
        &mut self,
        width: usize,
        prepare: impl FnOnce(&mut Self),
        update: impl Fn(&mut Self) -> u32,
    ) {
        debug_assert!(matches!(width, 1 | 2 | 4 | 8));
        prepare(self);
        let size = width.trailing_zeros() << 30;
        let join = if width > 1 {
            // Only the VM owner can write guest memory. Parallel lanes exclude stores.
            // A split operand cannot use LDAXR. Preserve carry across the alignment test.
            self.emit(0x924001a9 | ((width.trailing_zeros() - 1) << 10));
            let aligned = self.words.len();
            self.emit(0);
            self.emit(0xd5033bbf);
            self.emit(0x394001a5 | size);
            let value = update(self);
            self.emit(0x390001a0 | size | value);
            let join = self.words.len();
            self.emit(0);
            self.words[aligned] = 0xb4000009 | (((self.words.len() - aligned) as u32) << 5);
            Some(join)
        } else {
            None
        };
        let retry = self.words.len();
        self.emit(0x085ffda5 | size);
        let value = update(self);
        self.emit(0x0809fda0 | size | value);
        self.emit(0x35000009 | (((retry.wrapping_sub(self.words.len()) as u32) & 0x7ffff) << 5));
        if let Some(join) = join {
            self.words[join] = 0x14000000 | (self.words.len() - join) as u32;
        }
        self.emit(0xd5033bbf);
        self.wrote = true;
    }

    pub(super) fn exchange_alignment(&mut self, width: usize) {
        if width > 1 {
            self.emit(0xf24001bf | ((width.trailing_zeros() - 1) << 10));
            let jump = self.words.len();
            self.emit(0);
            self.put(FAULT, VA);
            self.imm(10, 3);
            self.put(TRAP, 10);
            self.imm(10, self.count);
            self.put(DONE, 10);
            self.imm(0, self.ip);
            self.emit(RET);
            self.words[jump] = 0x54000000 | ((self.words.len() - jump) as u32) << 5;
        }
    }
    pub(super) fn locked_alu(&mut self, i: &Instruction, w: usize) -> Result<()> {
        let m = i.mnemonic();
        if matches!(m, M::Inc | M::Dec) {
            self.imm(B, 1);
        } else if i.op_count() == 2 {
            self.load(i, 1, B)?;
        }
        self.address(i, true)?;
        self.memory_guard::<false, true, false>(w, true, 1, false, None);
        if matches!(m, M::Adc | M::Sbb) {
            self.load_carry(m == M::Adc);
        }
        let op = match m {
            M::Adc => 0x1a000000,
            M::Sbb => 0x5a000000,
            M::Neg => 0x6b000000,
            M::Not => 0x2a200000,
            M::Inc | M::Add => 0x0b000000,
            M::Dec | M::Sub => 0x4b000000,
            M::And => 0x0a000000,
            M::Or => 0x2a000000,
            M::Xor => 0x4a000000,
            _ => unreachable!(),
        };
        // ADC and SBC preserve the incoming carry across failed exclusive stores.
        let op = op | if w == 8 { 1 << 31 } else { 0 };
        self.atomic_update(
            w,
            |_| {},
            |e| {
                if matches!(m, M::Neg | M::Not) {
                    e.rr(op, OUT, 31, A);
                } else {
                    e.rr(op, OUT, A, B);
                }
                OUT
            },
        );
        if m == M::Not {
            return Ok(());
        }
        if m == M::Neg {
            if w < 4 {
                let shift = (8 - w) as u32 * 8;
                self.rr(0xeb000000 | (shift << 10), 31, 31, A);
            }
            self.alu_status(i, 0, A, u32::MAX);
            return Ok(());
        }
        // Publish flags only for the successful iteration, without another store.
        self.alu_result::<true>(i, w, None)
    }

    pub(super) fn exchange_partial(&mut self, i: &Instruction) -> Result<()> {
        let w = width(i, 0)?;
        let add = i.mnemonic() == M::Xadd;
        let mem = i.op0_kind() == Op::Memory;
        self.load(i, 1, OUT)?;
        if add {
            self.mov(B, OUT);
        } else {
            self.get(B, 0);
            self.narrow(B, w, false);
        }
        if mem {
            debug_assert!(w < 4);
            let locked = i.has_lock_prefix();
            self.address(i, true)?;
            self.memory_guard::<false, true, false>(w, true, 1, false, None);
            let update = |e: &mut Self| {
                if add {
                    e.emit(0x0b0700a8);
                } else {
                    // CMPXCHG is a write on both paths, even when comparison fails.
                    e.emit(0x6b0500df);
                    e.emit(0x1a8500e8);
                }
                8
            };
            if locked {
                self.atomic_update(w, |_| {}, update);
            } else {
                let size = w.trailing_zeros() << 30;
                self.emit(0x394001a5 | size);
                update(self);
                self.emit(0x390001a8 | size);
            }
            self.wrote = true;
        } else {
            self.load(i, 0, A)?;
        }

        self.rr(0x4a000000, 14, A, B);
        let shift = if w < 4 { (8 - w) as u32 * 8 } else { 0 };
        let (lhs, rhs) = if shift != 0 {
            self.lsl(10, B, shift);
            self.lsl(11, A, shift);
            (10, 11)
        } else {
            (B, A)
        };
        let op = if add { 0xab000000 } else { 0xeb000000 };
        self.rr(if w == 4 { op & 0x7fff_ffff } else { op }, 8, lhs, rhs);
        self.emit(0xd53b4209);
        if add {
            self.emit(0xd2630129);
        }
        self.put(FLAGS, 9);
        if shift != 0 {
            self.lsr(8, 8, shift);
        }
        self.parity_pair(8, 14);

        if add {
            self.store_register(i.op1_register(), w, A)?;
            if !mem {
                self.store_register(i.op0_register(), w, 8)?;
            }
        } else {
            // A failed comparison leaves all 64 bits of a 32-bit destination
            // unchanged. Success likewise leaves the full accumulator intact.
            let equal = self.words.len();
            self.emit(0);
            self.store_register(R::RAX, w, A)?;
            self.words[equal] =
                0x54000000 | (((self.words.len() - equal + usize::from(!mem)) as u32) << 5);
            if !mem {
                let done = self.words.len();
                self.emit(0);
                self.store_register(i.op0_register(), w, OUT)?;
                self.words[done] = 0x14000000 | (self.words.len() - done) as u32;
            }
        }
        Ok(())
    }
}
#[cfg(test)]
mod locked_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod contended_tests;
