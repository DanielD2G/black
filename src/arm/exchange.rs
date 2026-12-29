use super::*;
mod pair8;

pub(super) fn lse() -> bool {
    std::arch::is_aarch64_feature_detected!("lse")
}

impl Emit {
    // LSE returns the old value in A, with B and the incoming carry intact.
    // Recreate the guest flags from that exact value after the atomic access.
    fn lse_update(&mut self, m: M, size: u32) {
        let op = match m {
            M::Xchg => 0x38e781a5, // swpal x7,x5,[x13]
            M::Cmpxchg | M::Cmpxchg8b => {
                self.mov(A, B);
                0x08e5fda7 // casal x5,x7,[x13]
            }
            M::Inc | M::Add | M::Xadd => 0x38e601a5, // ldaddal x6,x5,[x13]
            M::Adc | M::Sbb | M::Sub | M::Dec => {
                self.emit(match m {
                    M::Adc => 0x9a1f00c8, // adc x8,x6,xzr
                    M::Sbb => 0xda0603e8, // sbc x8,xzr,x6
                    _ => 0xcb0603e8,      // neg x8,x6
                });
                0x38e801a5 // ldaddal x8,x5,[x13]
            }
            M::And => {
                self.emit(0xaa2603e8); // mvn x8,x6
                0x38e811a5 // ldclral x8,x5,[x13]
            }
            M::Or => 0x38e631a5,  // ldsetal
            M::Xor => 0x38e621a5, // ldeoral
            M::Not => {
                self.imm(8, u64::MAX);
                0x38e821a5 // ldeoral x8,x5,[x13]
            }
            M::Neg => {
                self.access(0x394001a5 | size);
                // On a miss CASAL supplies the next candidate, including for
                // narrow operands where only the low byte/halfword is stored.
                self.mov(9, A);
                self.rr(0xcb000000, OUT, 31, A);
                self.access(0x08e5fda7 | size);
                self.rr(0xeb000000, 31, A, 9);
                self.emit(0x54ffff81); // b.ne -4
                return;
            }
            _ => unreachable!(),
        };
        self.access(op | size);
    }

    fn atomic_update(
        &mut self,
        m: M,
        width: usize,
        use_lse: bool,
        update: impl Fn(&mut Self) -> u32,
    ) {
        debug_assert!(matches!(width, 1 | 2 | 4 | 8));
        let size = width.trailing_zeros() << 30;
        let join = if width > 1 {
            // LSE and exclusives both require natural alignment. Preserve
            // carry and return before any side effect for an exclusive retry.
            self.emit(0x924001a9 | ((width.trailing_zeros() - 1) << 10));
            let aligned = self.words.len();
            self.emit(0);
            const CONCURRENT: u32 = std::mem::offset_of!(crate::native::Cpu, concurrent) as u32 / 8;
            self.get(9, CONCURRENT);
            let serial = self.words.len();
            self.emit(0);
            self.imm(10, 11);
            self.put(TRAP, 10);
            self.imm(10, self.count);
            self.put(DONE, 10);
            self.imm(0, self.ip);
            self.emit(RET);
            self.words[serial] = 0xb4000009 | (((self.words.len() - serial) as u32) << 5);
            self.emit(0xd5033bbf);
            self.access(0x394001a5 | size);
            let value = update(self);
            self.access(0x390001a0 | size | value);
            let join = self.words.len();
            self.emit(0);
            self.words[aligned] = 0xb4000009 | (((self.words.len() - aligned) as u32) << 5);
            Some(join)
        } else {
            None
        };
        self.select_atomic(
            use_lse,
            m == M::Cmpxchg8b,
            |e| e.lse_update(m, size),
            |e| {
                let retry = e.words.len();
                e.access(0x085ffda5 | size);
                let value = update(e);
                e.access(0x0809fda0 | size | value);
                e.emit(0x35000009 | (((retry.wrapping_sub(e.words.len()) as u32) & 0x7ffff) << 5));
            },
        );
        if let Some(join) = join {
            self.words[join] = 0x14000000 | (self.words.len() - join) as u32;
        }
        self.emit(0xd5033bbf);
        self.wrote = true;
    }

    pub(super) fn swap_memory(&mut self, i: &Instruction) -> Result<()> {
        let w = width(i, 0)?;
        self.load(i, 1, OUT)?;
        self.address(i, true)?;
        self.pointer();
        self.atomic_update(M::Xchg, w, lse(), |_| OUT);
        self.store_register(i.op1_register(), w, A)
    }

    fn select_atomic(
        &mut self,
        use_lse: bool,
        pair: bool,
        lse: impl FnOnce(&mut Self),
        exclusive: impl FnOnce(&mut Self),
    ) {
        if !use_lse {
            exclusive(self);
        } else if pair && cfg!(target_vendor = "apple") {
            // Apple cores penalize a failed CAS in the single-writer retry
            // loop. Keep LSE for contended pairs. A cached block can run in
            // both modes, so select at execution time, preserving NZCV.
            self.get(
                9,
                std::mem::offset_of!(crate::native::Cpu, concurrent) as u32 / 8,
            );
            let serial = self.words.len();
            self.emit(0);
            lse(self);
            let end = self.words.len();
            self.emit(0);
            self.words[serial] = 0xb4000009 | (((self.words.len() - serial) as u32) << 5);
            exclusive(self);
            self.words[end] = 0x14000000 | (self.words.len() - end) as u32;
        } else {
            lse(self);
        }
    }

    pub(super) fn exchange16(&mut self, i: &Instruction) -> Result<()> {
        self.address(i, true)?;
        self.pointer();
        self.exchange_alignment(16);
        self.select_atomic(
            lse(),
            true,
            |e| {
                e.emit(0xa9402406); // ldp x6,x9,[x0] (RAX, RCX)
                e.emit(0xa9412007); // ldp x7,x8,[x0,#16] (RDX, RBX)
                e.mov(10, 6);
                e.mov(11, 7);
                e.access(0x4866fda8); // caspal x6,x7,x8,x9,[x13]
                e.emit(0xeb0a00df); // cmp x6,x10
                e.emit(0xfa4b00e0); // ccmp x7,x11,#0,eq
                e.put(0, 6);
                e.put(2, 7);
            },
            |e| {
                e.emit(0xa9402807); // ldp x7,x10,[x0]
                e.emit(0xa9412408); // ldp x8,x9,[x0,#16]
                // Store back on mismatch to validate both halves of the pair.
                e.access(0xc87f99a5);
                e.words
                    .extend_from_slice(&[0xeb0700bf, 0xfa4800c0, 0x9a85012e, 0x9a86014f]);
                e.access(0xc82bbdae);
                e.emit(0x35ffff4b);
                e.put(0, 5);
                e.put(2, 6);
            },
        );
        self.emit(0xd5033bbf);
        self.pair_zero_flag();
        self.saved_zero = Some(self.words.len());
        self.wrote = true;
        Ok(())
    }

    fn pair_zero_flag(&mut self) {
        // Keep Z in x9 bit 30 for a following JZ/JNZ. Other guest flags
        // still come from the pre-exchange value, never the host CMP.
        self.get(9, FLAGS);
        self.emit(0x1a9f17ea); // cset w10,eq
        self.emit(0xb3620149); // bfi x9,x10,#30,#1
        self.put(FLAGS, 9);
    }

    fn exchange_alignment(&mut self, width: usize) {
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
    pub(super) fn locked_alu(&mut self, i: &Instruction, w: usize, use_lse: bool) -> Result<()> {
        let m = i.mnemonic();
        if matches!(m, M::Inc | M::Dec) {
            self.imm(B, 1);
        } else if i.op_count() == 2 {
            self.load(i, 1, B)?;
        }
        self.address(i, true)?;
        self.pointer();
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
        self.atomic_update(m, w, use_lse, |e| {
            if matches!(m, M::Neg | M::Not) {
                e.rr(op, OUT, 31, A);
            } else {
                e.rr(op, OUT, A, B);
            }
            OUT
        });
        if m == M::Not {
            return Ok(());
        }
        if m == M::Neg {
            self.mov(B, A);
            self.mov(A, 31);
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
            self.address(i, true)?;
            self.pointer();
            self.atomic_update(i.mnemonic(), w, lse(), |e| {
                if add {
                    e.rr(0x8b000000, 8, A, B);
                } else {
                    // A failed CMPXCHG also requires write permission.
                    e.rr(0xeb000000, 31, B, A);
                    e.emit(0x9a8500e8);
                }
                8
            });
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
