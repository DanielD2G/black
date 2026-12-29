use super::*;

const SAVED: [usize; 9] = [3, 4, 5, 6, 7, 12, 13, 14, 15];

impl Cpu {
    // Both import paths see RSP before the return address is popped.
    pub(super) fn saved_jump(&self, ret: u64) -> [[u8; 8]; 32] {
        let mut data = [[0; 8]; 32];
        data[0] = self.gpr[2].to_le_bytes();
        for (i, reg) in SAVED.iter().enumerate() {
            data[i + 1] = self.gpr[*reg].to_le_bytes();
        }
        data[2] = (self.gpr[4] + 8).to_le_bytes();
        data[10] = ret.to_le_bytes();
        data[11] = ((self.x87_control << 32) | self.mxcsr).to_le_bytes();
        for (i, reg) in self.ymm[6..].iter().enumerate() {
            data[12 + 2 * i] = reg[0].to_le_bytes();
            data[13 + 2 * i] = reg[1].to_le_bytes();
        }
        data
    }

    pub(crate) fn load_jump(&mut self, bytes: &[u8; 256]) {
        let read = |i: usize| u64::from_le_bytes(bytes.as_chunks::<8>().0[i]);
        self.mxcsr = read(11) & 0xffff;
        self.x87_control = (read(11) >> 32) & 0xffff;
        for (i, reg) in SAVED.iter().enumerate() {
            self.gpr[*reg] = read(i + 1);
        }
        for (i, reg) in self.ymm[6..].iter_mut().enumerate() {
            reg[0] = read(12 + 2 * i);
            reg[1] = read(13 + 2 * i);
        }
    }
}

impl Vm<'_> {
    #[cold]
    pub(super) fn unwind_jump(&mut self, ret: u64) -> Result<()> {
        let frame = self.cpu.gpr[1];
        let target = self.cpu.gpr[2];
        let record = self.cpu.gpr[8];
        let result = self.cpu.gpr[9];
        self.image.offset(record, 40)?;
        if self.image.read64(record)? != 0x80000026 || self.image.read64(record + 24)? as u32 != 1 {
            return Err("unsupported RtlUnwind exception".into());
        }
        let addr = self.image.read64(record + 32)?;
        self.image.offset(addr, 256)?;
        let saved_sp = self.image.read64(addr + 16)?;
        if self.image.read64(addr)? != frame
            || self.image.read64(addr + 80)? != target
            || frame == 0
            || self.depth >= 16
        {
            return Err("invalid RtlUnwind longjmp target".into());
        }
        self.image.code(target)?;
        let Some(cleanups) = self
            .sys
            .jump_plan(&self.image, &self.cpu, ret, saved_sp, target)
        else {
            self.sys
                .report_jump_failure(&self.image, &self.cpu, ret, target, saved_sp);
            return Err("unsupported RtlUnwind longjmp frame".into());
        };
        let stack = (self.cpu.gpr[4].checked_sub(56).ok_or("RtlUnwind stack")? & !15) + 8;
        self.image.writable(stack, 40)?;
        self.run_cleanups(stack, cleanups)?;
        if self.image.read64(addr + 16)? != saved_sp || self.image.read64(addr + 80)? != target {
            return Err("changed RtlUnwind longjmp target".into());
        }
        self.restore_jump(addr, result)
    }

    fn restore_jump(&mut self, addr: u64, result: u64) -> Result<()> {
        let base = self.image.offset(addr, 256)?;
        let saved: &[u8; 256] = self.image.mem[base..base + 256].try_into().unwrap();
        let words = saved.as_chunks::<8>().0;
        let target = u64::from_le_bytes(words[10]);
        self.image.code(target)?;
        self.image.offset(u64::from_le_bytes(words[2]), 8)?;
        self.cpu.load_jump(saved);
        self.cpu.gpr[0] = result;
        self.ip = target;
        Ok(())
    }

    pub(super) fn jump_context(&mut self, ret: u64, restore: bool) -> Result<()> {
        let addr = self.cpu.gpr[1];
        let arg = self.cpu.gpr[2];
        if restore {
            return self.restore_jump(addr, u64::from((arg as u32).max(1)));
        }
        let p = self.image.writable(addr, 256)?;
        self.image.mem[p..p + 256].copy_from_slice(self.cpu.saved_jump(ret).as_flattened());
        self.cpu.gpr[4] += 8;
        self.cpu.gpr[0] = 0;
        self.ip = ret;
        Ok(())
    }
}

#[test]
fn restores_guest_stack_nonvolatile_registers_and_zero_result() {
    let mut vm = crate::tests::vm(&[0xc3]);
    let addr = vm.image.stack - 512;
    vm.cpu.gpr[1] = addr;
    vm.cpu.gpr[4] = vm.image.stack - 16;
    vm.cpu.gpr[12] = 44;
    vm.cpu.ymm[9] = [3, 4, 1, 2];
    vm.jump_context(vm.image.entry, false).unwrap();
    vm.cpu.gpr[4] -= 128;
    vm.cpu.gpr[12] = 55;
    vm.cpu.ymm[9] = [0; 4];
    vm.jump_context(0, true).unwrap();
    assert_eq!(vm.ip, vm.image.entry);
    assert_eq!(vm.cpu.gpr[4], vm.image.stack - 8);
    assert_eq!(vm.cpu.gpr[12], 44);
    assert_eq!(vm.cpu.ymm[9], [3, 4, 0, 0]);
    assert_eq!(vm.cpu.gpr[0], 1);
}

#[test]
fn unwind_validates_longjump_record_before_changing_context() {
    let mut vm = crate::tests::vm(&[0xc3]);
    let sp = vm.image.stack - 1024;
    let addr = sp + 64;
    let record = sp + 384;
    let target = vm.image.entry;
    vm.cpu.gpr[1] = addr;
    vm.cpu.gpr[2] = sp;
    vm.cpu.gpr[4] = sp - 8;
    vm.cpu.gpr[15] = 81;
    vm.jump_context(target, false).unwrap();
    vm.cpu.gpr[15] = 11;
    vm.cpu.gpr[4] = sp - 8;
    vm.cpu.gpr[1] = sp;
    vm.cpu.gpr[2] = target;
    vm.cpu.gpr[8] = record;
    vm.cpu.gpr[9] = 0x1_0000_0123;
    vm.image.put64(record + 32, addr).unwrap();
    vm.image.put64(record + 24, 1).unwrap();
    vm.image.put64(record, 0xc0000005).unwrap();
    assert!(vm.unwind_jump(target).is_err());
    vm.image.put64(record, 0x80000026).unwrap();
    vm.image.put64(record + 24, 2).unwrap();
    assert!(vm.unwind_jump(target).is_err());
    vm.image.put64(record + 24, 1).unwrap();
    vm.cpu.gpr[2] += 1;
    assert!(vm.unwind_jump(target).is_err());
    vm.cpu.gpr[2] = target;
    vm.image.put64(addr + 16, sp - 16).unwrap();
    assert!(vm.unwind_jump(target).is_err());
    assert_eq!(vm.cpu.gpr[15], 11);
    vm.image.put64(addr + 16, sp).unwrap();
    vm.unwind_jump(target).unwrap();
    assert_eq!(vm.cpu.gpr[15], 81);
    assert_eq!(vm.cpu.gpr[0], 0x1_0000_0123);
    assert_eq!(vm.cpu.gpr[4], sp);
    assert_eq!(vm.ip, target);

    vm.enable_profile();
    vm.image
        .imports
        .insert(crate::pe::IMPORTS, "kernel32.dll!RtlUnwind".into());
    vm.ip = crate::pe::IMPORTS;
    vm.cpu.gpr[4] = sp - 8;
    vm.image.put64(sp - 8, target).unwrap();
    vm.image.put64(sp, RETURN).unwrap();
    assert_eq!(vm.dispatch(), Ok(0x1_0000_0123));
    assert_eq!(vm.calls, 1);
}
