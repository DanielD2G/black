use super::*;
use iced_x86::{Code, CodeSize, Instruction};

fn offset_width(i: &Instruction) -> Option<usize> {
    use Code::*;
    if i.code_size() != CodeSize::Code64 {
        return None;
    }
    match i.code() {
        Call_m1616 | Jmp_m1616 | Retfw | Retfw_imm16 => Some(2),
        Call_m1632 | Jmp_m1632 | Retfd | Retfd_imm16 => Some(4),
        Call_m1664 | Jmp_m1664 | Retfq | Retfq_imm16 | Iretq => Some(8),
        _ => None,
    }
}

pub(crate) fn far_transfer(i: &Instruction) -> bool {
    offset_width(i).is_some()
}

impl Vm<'_> {
    fn interrupt_return64(&mut self) -> Result<()> {
        let start = self.image.offset(self.cpu.gpr[4], 40)?;
        let slot = |n: usize| {
            let p = start + n * 8;
            u64::from_le_bytes(self.image.mem[p..p + 8].try_into().unwrap())
        };
        let (target, cs, flags, rsp, ss) =
            (slot(0), slot(1) as u16, slot(2), slot(3), slot(4) as u16);
        let current = self.cpu.selectors.context();
        if cs != 0x33 || ss != 0x2b || cs != current[0] || ss != current[5] {
            return Err("unsupported interrupt return selectors".into());
        }
        if target >= 1 << 47 || rsp >= 1 << 47 {
            return Err("invalid interrupt return user address".into());
        }
        const NT: u64 = 1 << 14;
        const RF: u64 = 1 << 16;
        const VM: u64 = 1 << 17;
        if self.cpu.user_flags & NT != 0 || flags & (Cpu::UNSUPPORTED_FLAGS | NT | RF | VM) != 0 {
            return Err("unsupported interrupt return flags".into());
        }
        self.image.code(target)?;
        self.cpu.set_flags(flags);
        self.cpu.gpr[4] = rsp;
        self.ip = target;
        Ok(())
    }

    pub(super) fn far_branch(&mut self, i: &Instruction) -> Result<()> {
        let width = offset_width(i).ok_or("invalid far transfer")?;
        if i.code() == Code::Iretq {
            return self.interrupt_return64();
        }
        let ret = i.mnemonic() == Mnemonic::Retf;
        let sp = self.cpu.gpr[4];
        let source = if ret {
            sp
        } else {
            i.virtual_address(0, 0, |reg, _, _| {
                if reg.is_segment_register() {
                    Some(self.cpu.segment_base(reg))
                } else if reg.is_gpr() {
                    Some(self.cpu.gpr[reg.full_register().number()])
                } else {
                    None
                }
            })
            .ok_or("invalid far pointer address")?
        };

        // In memory CS occupies two bytes. A stack frame has two full operand-sized slots.
        let frame = width * 2;
        let pos = self
            .image
            .offset(source, if ret { frame } else { width + 2 })?;
        let mut offset = [0; 8];
        offset[..width].copy_from_slice(&self.image.mem[pos..pos + width]);
        let target = u64::from_le_bytes(offset);
        let selector = u16::from_le_bytes(
            self.image.mem[pos + width..pos + width + 2]
                .try_into()
                .unwrap(),
        );
        let cs = self.cpu.selectors.context()[0];
        // CALL and JMP retain CPL in CS.RPL. A same-level RETF must pop RPL = CPL.
        if cs != 0x33 || (if ret { selector } else { selector | 3 }) != cs {
            return Err(format!("unsupported far code selector {selector:#x}"));
        }
        if target >= 1 << 47 {
            return Err(format!("invalid far user address {target:#x}"));
        }
        self.image.code(target)?;

        if ret {
            self.cpu.gpr[4] = sp
                .checked_add(i.stack_pointer_increment() as u64)
                .ok_or("far return stack overflow")?;
        } else if i.mnemonic() == Mnemonic::Call {
            let next = sp
                .checked_sub(frame as u64)
                .ok_or("far call stack underflow")?;
            let pos = self.image.writable(next, frame)?;
            let slots = &mut self.image.mem[pos..pos + frame];
            slots[..width].copy_from_slice(&i.next_ip().to_le_bytes()[..width]);
            slots[width..].copy_from_slice(&u64::from(cs).to_le_bytes()[..width]);
            if self
                .image
                .touches_code(next, frame as u64, self.cpu.watch_end)
            {
                self.clear_links(profile::Flush::Store);
            }
            self.cpu.gpr[4] = next;
        }
        self.ip = target;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
