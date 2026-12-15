use super::*;
use iced_x86::Code;

const RBP: u32 = 5;

impl Emit {
    pub(super) fn pop_operand(&mut self, i: &Instruction) -> Result<()> {
        let width = i.stack_pointer_increment() as usize;
        self.get(VA, RSP);
        self.mem(A, width, true);
        if i.op0_register().is_segment_register() {
            self.narrow(A, 2, false);
            self.set_selector(i.op0_register())?;
            self.advance_stack(VA, width as u32);
            self.put(RSP, VA);
            return Ok(());
        }
        if i.op0_kind() == Op::Register {
            if i.op0_register() != R::RSP {
                self.advance_stack(VA, width as u32);
                self.put(RSP, VA);
            }
            return self.store_register(i.op0_register(), width, A);
        }
        // POP addresses memory with the incremented RSP, but a fault must leave RSP unchanged.
        self.advance_stack(B, width as u32);
        let mut dst = *i;
        if matches!(i.memory_base(), R::RSP | R::ESP) {
            dst.set_memory_displacement64(i.memory_displacement64().wrapping_add(width as u64));
        }
        self.store(&dst, A)?;
        self.put(RSP, B);
        Ok(())
    }

    pub(super) fn frame(&mut self, i: &Instruction) -> Result<()> {
        let width = match i.code() {
            Code::Enterw_imm16_imm8 | Code::Leavew => 2,
            Code::Enterq_imm16_imm8 | Code::Leaveq => 8,
            _ => return Err("unsupported stack frame width".into()),
        };
        if i.mnemonic() == M::Leave {
            self.get(VA, RBP);
            self.mem(A, width, true);
            self.emit(0x91000000 | ((width as u32) << 10) | (VA << 5) | VA);
            self.put(RSP, VA);
            return self.store_register(R::BP, width, A);
        }
        let level = i.immediate8_2nd() & 31;
        let locals = i.immediate16();
        if level == 0 {
            self.get(VA, RSP);
            self.frame_sub(VA, width);
            self.memory_guard::<false, true, false>(width, true, 1, false, None);
            self.mov(B, VA);
            if locals != 0 {
                self.mov(8, PTR);
                self.mov(9, STORE_END);
                self.frame_locals(locals, true);
                self.mov(PTR, 8);
                self.mov(STORE_END, 9);
                self.get(VA, RSP);
                self.frame_sub(VA, width);
            }
            self.get(A, RBP);
            self.emit(0x39000000 | (width.trailing_zeros() << 30) | (PTR << 5) | A);
            self.wrote = true;
            self.put(RSP, B);
            return self.store_register(R::BP, width, VA);
        }

        // Validate without writes. The second walk copies in push order: a display
        // entry can alias a word saved by the same ENTER, even through another view.
        self.frame_display::<true>(width, level);
        self.frame_locals(locals, true);
        self.frame_display::<false>(width, level);
        self.frame_locals(locals, false);
        self.put(RSP, B);
        self.store_register(R::BP, width, 8)?;
        // The regular store exit tests VA < STORE_END. OUT aggregates all pushes.
        self.mov(VA, 31);
        self.mov(STORE_END, OUT);
        Ok(())
    }

    fn frame_sub(&mut self, reg: u32, width: usize) {
        self.emit(0xd1000000 | ((width as u32) << 10) | (reg << 5) | reg);
    }

    fn frame_locals(&mut self, locals: u16, probe: bool) {
        if locals != 0 {
            self.imm(11, u64::from(locals));
            self.rr(0xcb000000, B, B, 11);
            if probe {
                // ENTER probes the final stack address for write access without storing there.
                self.mov(VA, B);
                self.memory_guard::<false, true, false>(1, true, 1, false, None);
            }
        }
    }

    fn frame_push<const CHECK: bool>(&mut self, width: usize, src: u32) {
        self.frame_sub(B, width);
        self.mov(VA, B);
        if CHECK {
            self.memory_guard::<false, true, false>(width, true, 1, false, None);
        } else {
            self.mem(src, width, false);
            self.rr(0xeb000000, 31, VA, STORE_END);
            self.emit(0x9a9f2400 | (OUT << 5) | OUT); // csinc x7, x7, xzr, hs
        }
    }

    fn frame_display<const CHECK: bool>(&mut self, width: usize, level: u8) {
        self.get(B, RSP);
        self.get(A, RBP);
        if !CHECK {
            self.imm(OUT, 0);
        }
        self.frame_push::<CHECK>(width, A);
        if level > 1 {
            self.imm(9, u64::from(level - 1));
            let start = self.words.len();
            self.frame_sub(A, width);
            self.mov(VA, A);
            if CHECK {
                self.guard(width, false);
            } else {
                self.mem(8, width, true);
            }
            self.frame_push::<CHECK>(width, 8);
            self.emit(0xd1000529); // sub x9, x9, #1
            let back = (start.wrapping_sub(self.words.len()) as u32) & 0x7ffff;
            self.emit(0xb5000009 | (back << 5));
        }
        if !CHECK {
            self.get(8, RSP);
            self.frame_sub(8, width);
        }
        self.frame_push::<CHECK>(width, 8);
    }
}

#[cfg(test)]
mod tests;
