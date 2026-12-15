use super::*;

impl Emit {
    pub(super) fn count_branch(&mut self, i: &Instruction) -> Result<()> {
        use iced_x86::Code;
        let short = matches!(
            i.code(),
            Code::Loop_rel8_64_ECX
                | Code::Loopne_rel8_64_ECX
                | Code::Loope_rel8_64_ECX
                | Code::Jecxz_rel8_64
        );
        let test = matches!(i.mnemonic(), M::Jecxz | M::Jrcxz);
        self.get(A, 1);
        if !test {
            self.emit(if short { 0x510004a5 } else { 0xd10004a5 });
            self.put(1, A);
            if matches!(i.mnemonic(), M::Loope | M::Loopne) {
                let cc = self.condition(
                    if i.mnemonic() == M::Loope {
                        Cond::e
                    } else {
                        Cond::ne
                    },
                    None,
                )?;
                self.emit(0x9a9f00a5 | (cc << 12));
            }
        }
        self.emit(if short { 0x710000bf } else { 0xf10000bf });
        self.jcc = Some((
            Branch::Condition(u32::from(!test)),
            i.near_branch_target(),
            i.next_ip(),
        ));
        Ok(())
    }

    fn string_step(&mut self, n: usize) {
        self.get(9, USER_FLAGS);
        self.emit(0xf276013f);
        self.imm(OUT, n as u64);
        self.emit(0xda8704e7); // cneg x7, x7, ne
    }

    fn repeat_ip(&mut self, i: &Instruction) {
        self.imm(OUT, i.next_ip());
        self.imm(10, i.ip());
        self.emit(0x9a871147); // csel x7, x10, x7, ne
    }

    fn stos32(&mut self, i: &Instruction, n: usize, repeat: bool) {
        self.emit(0xb940380c); // ldr w12, [x0, #56] (EDI)
        let skip = if repeat {
            // Even an empty REP STOS zero-extends EDI and ECX on Intel.
            self.mov(STORE_END, 31);
            self.mov(10, VA);
            self.emit(0xb9400808); // ldr w8, [x0, #8] (ECX)
            self.emit(0x7100011f);
            self.emit(0);
            self.words.len() - 1
        } else {
            0
        };
        self.get(A, 0);
        self.mem(A, n, false);
        self.string_step(n);
        self.rr(0x0b000000, 10, VA, OUT);
        if repeat {
            self.emit(0x71000508); // subs w8, w8, #1
            self.words[skip] = 0x54000000 | (((self.words.len() - skip) as u32) << 5);
            self.put(1, 8);
        }
        self.put(7, 10);
        if repeat {
            self.repeat_ip(i);
        }
    }

    pub(super) fn scas32(&mut self, i: &Instruction) -> Result<bool> {
        let repeat = i.has_rep_prefix() || i.has_repne_prefix();
        let n = i.memory_size().size();
        self.emit(0xb940380c); // ldr w12, [x0, #56] (EDI)
        let skip = if repeat {
            self.emit(0xb9400808); // ldr w8, [x0, #8] (ECX)
            self.emit(0x7100011f);
            self.emit(0);
            self.words.len() - 1
        } else {
            0
        };
        self.scalar_read_at(i, n, 0x38606800 | (n.trailing_zeros() << 30) | B);
        self.get(A, 0);
        self.narrow(A, n, false);
        self.string_step(n);
        self.rr(0x0b000000, VA, VA, OUT);
        let mut cmp = *i;
        cmp.set_code(iced_x86::Code::Cmp_rm64_r64);
        self.alu_ready(&cmp, n, None)?;
        if repeat {
            self.repeat_compare(i);
            self.words[skip] = 0x54000000 | (((self.words.len() - skip) as u32) << 5);
            self.put(1, 8);
        }
        self.put(7, VA);
        if repeat {
            self.repeat_ip(i);
        }
        Ok(repeat)
    }

    fn repeat_compare(&mut self, i: &Instruction) {
        self.emit(0x51000508); // sub w8, w8, #1
        self.emit(0x7a400904 | (u32::from(i.has_repne_prefix()) << 12));
    }

    pub(super) fn string_pair32(&mut self, i: &Instruction) -> Result<bool> {
        let repeat = i.has_rep_prefix() || i.has_repne_prefix();
        let n = i.memory_size().size();
        if i.op1_kind() == Op::Register {
            self.stos32(i, n, repeat);
            return Ok(repeat);
        }
        let compare = i.op0_kind() == Op::MemorySegESI;
        let skip = if repeat {
            if !compare {
                self.mov(STORE_END, 31);
            }
            self.get(8, 1);
            self.emit(0x7100011f); // cmp w8, #0
            self.emit(0);
            self.words.len() - 1
        } else {
            0
        };

        // A 32-bit string can wrap either index between elements. Only the
        // source uses a segment override, after zero-extending ESI.
        self.get(VA, 6);
        self.narrow(VA, 4, false);
        self.add_segment(i);
        self.scalar_read_at(i, n, 0x38606800 | (n.trailing_zeros() << 30) | A);
        self.get(VA, 7);
        self.narrow(VA, 4, false);
        if compare {
            self.scalar_read_at(i, n, 0x38606800 | (n.trailing_zeros() << 30) | B);
        } else {
            self.mem(A, n, false);
        }
        self.string_step(n);
        self.get(10, 6);
        self.rr(0x0b000000, 10, 10, OUT);
        self.put(6, 10);
        self.rr(0x0b000000, 10, VA, OUT);
        self.put(7, 10);
        if compare {
            let mut cmp = *i;
            cmp.set_code(iced_x86::Code::Cmp_rm64_r64);
            self.alu_ready(&cmp, n, None)?;
        }
        if repeat {
            if compare {
                self.repeat_compare(i);
            } else {
                self.emit(0x71000508); // subs w8, w8, #1
            }
            self.put(1, 8);
            self.words[skip] = 0x54000000 | (((self.words.len() - skip) as u32) << 5);
            self.repeat_ip(i);
        }
        Ok(repeat)
    }

    pub(super) fn string_load(&mut self, i: &Instruction) -> Result<bool> {
        let xlat = i.mnemonic() == M::Xlatb;
        let short = i.op1_kind() == Op::MemorySegESI || i.memory_base() == R::EBX;
        let repeat = !xlat && (i.has_rep_prefix() || i.has_repne_prefix());
        let n = if xlat { 1 } else { i.op0_register().size() };
        let skip = if repeat {
            self.get(8, 1);
            self.emit(if short { 0x7100011f } else { 0xf100011f });
            self.emit(0);
            self.words.len() - 1
        } else {
            0
        };
        if xlat {
            self.get(VA, 3);
            self.get(B, 0);
            self.emit(0x8b26018c);
        } else {
            self.get(A, 6);
            self.mov(VA, A);
        }
        if short {
            self.narrow(VA, 4, false);
        }
        self.add_segment(i);
        self.scalar_read_at(i, n, 0x38606806 | (n.trailing_zeros() << 30));
        self.store_register(R::RAX, n, B)?;
        if !xlat {
            self.string_step(n);
            self.emit(if short { 0x0b0700a5 } else { 0x8b0700a5 });
            self.put(6, A);
        }
        if repeat {
            // End each step at the original IP while RCX remains, keeping faults
            // restartable and charging the normal block budget for every iteration.
            self.emit(if short { 0x71000508 } else { 0xf1000508 });
            self.put(1, 8);
            self.words[skip] = 0x54000000 | (((self.words.len() - skip) as u32) << 5);
            self.jcc = Some((Branch::Condition(1), i.ip(), i.next_ip()));
        }
        Ok(repeat)
    }
}
#[cfg(test)]
mod tests;
