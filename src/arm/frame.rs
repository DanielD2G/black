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
            if !matches!(i.op0_register(), R::RSP | R::ESP) {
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

    // Both endpoints are checked before the first store, so a fault in the
    // middle leaves nothing behind.
    pub(super) fn push_all(&mut self) {
        self.get(VA, RSP);
        self.frame_sub(VA, 32);
        self.probe(32, true);
        self.get(B, RSP);
        for reg in (0..8).rev() {
            if reg == RSP {
                self.mov(A, B);
            } else {
                self.get(A, reg);
            }
            self.mem(A, 4, false);
            self.emit(0x91001000 | VA << 5 | VA); // add x12, x12, #4
        }
        self.frame_sub(B, 32);
        self.put(RSP, B);
    }

    // The saved ESP is skipped.
    pub(super) fn pop_all(&mut self) {
        self.get(VA, RSP);
        self.probe(32, false);
        for reg in (0..8).rev() {
            if reg != RSP {
                self.mem(A, 4, true);
                self.put(reg, A);
            }
            self.emit(0x91001000 | VA << 5 | VA);
        }
        self.put(RSP, VA);
    }

    pub(super) fn frame(&mut self, i: &Instruction) -> Result<()> {
        let width = match i.code() {
            Code::Enterw_imm16_imm8 | Code::Leavew => 2,
            Code::Enterd_imm16_imm8 | Code::Leaved => 4,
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
            self.mov(B, VA);
            if locals != 0 {
                self.probe(width, true);
                self.frame_locals(locals, true);
                self.get(VA, RSP);
                self.frame_sub(VA, width);
            }
            self.get(A, RBP);
            self.mem(A, width, false);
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
                self.probe(1, true);
            }
        }
    }

    fn frame_push<const CHECK: bool>(&mut self, width: usize, src: u32) {
        self.frame_sub(B, width);
        self.mov(VA, B);
        if CHECK {
            self.probe(width, true);
        } else {
            self.mem(src, width, false);
        }
    }

    fn frame_display<const CHECK: bool>(&mut self, width: usize, level: u8) {
        self.get(B, RSP);
        self.get(A, RBP);
        self.frame_push::<CHECK>(width, A);
        if level > 1 {
            self.imm(9, u64::from(level - 1));
            let start = self.words.len();
            self.frame_sub(A, width);
            self.mov(VA, A);
            self.mem(8, width, true);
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
