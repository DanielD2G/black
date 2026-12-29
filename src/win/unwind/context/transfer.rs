use super::*;

impl Cpu {
    pub(crate) fn restore_unwind_jump(
        &mut self,
        image: &mut Image,
        ctx: u64,
        record: u64,
        frame: u64,
        target: u64,
    ) -> Result<()> {
        let p = image.offset(record, 40)?;
        let addr = image.read64(record + 32)?;
        let buf = image.offset(addr, 256)?;
        let dst = image.writable(ctx, CONTEXT_SIZE)?;
        let overlaps = |a: Range<usize>, b: Range<usize>| a.start < b.end && b.start < a.end;
        if overlaps(buf..buf + 256, dst..dst + CONTEXT_SIZE) || overlaps(buf..buf + 256, p..p + 40)
        {
            return Err("aliased RtlUnwindEx jump buffer".into());
        }
        if image.read32(record + 24)? != 1
            || image.read64(addr)? != frame
            || image.read64(addr + 16)? != image.read64(ctx + 152)?
            || image.read64(addr + 80)? != target
            || image.read32(addr + 88)? > 0xffff
        {
            return Err("invalid RtlUnwindEx longjmp target".into());
        }
        self.resume_context(&image.mem[dst..dst + CONTEXT_SIZE])?;
        self.load_jump(image.mem[buf..buf + 256].try_into().unwrap());
        self.exception_context(&mut image.mem[dst..dst + CONTEXT_SIZE], target);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case() -> crate::vm::Vm<'static> {
        let mut image = crate::tests::vm(&[0x90; 128]).image;
        let dir = 0x98 + 112 + 24;
        image.mem[dir..dir + 8].copy_from_slice(&((12u64 << 32) | 0x1100).to_le_bytes());
        super::super::super::tests::record(&mut image.mem[0x1100..], 0x1000, 0x1080, 0x1140);
        image.mem[0x1140..0x1148].copy_from_slice(&[1, 5, 2, 0, 5, 0x62, 1, 0xc0]);
        let frame = (image.stack - 4096) & !15;
        let sp = frame - 80;
        let mut cpu = Cpu::default();
        cpu.gpr[1] = frame;
        cpu.gpr[2] = image.entry + 88;
        cpu.gpr[4] = sp;
        cpu.gpr[8] = frame + 128;
        cpu.gpr[12] = 0x4321;
        cpu.ymm[15] = [1, 2, 3, 4];
        for (at, value) in [
            (sp + 40, frame + 1024),
            (sp + 48, 0),
            (sp + 64, 0x1234),
            (sp + 72, image.entry + 32),
            (frame + 56, 0x9999),
            (frame + 64, crate::pe::RETURN),
            (frame + 128, 0x1c0000027),
            (frame + 136, 0),
            (frame + 152, 0),
        ] {
            image.put64(at, value).unwrap();
        }
        let mut vm = crate::vm::Vm::new(image);
        *vm.cpu = cpu;
        vm
    }

    #[test]
    fn resume_stops_before_restoring_the_target_frames_saves() {
        let mut vm = case();
        let frame = vm.cpu.gpr[1];
        let ret = vm.image.entry + 16;
        let target = vm.cpu.gpr[2];
        vm.unwind_seh(ret, true).unwrap();
        assert_eq!(vm.ip, target);
        assert_eq!(
            [vm.cpu.gpr[0], vm.cpu.gpr[4], vm.cpu.gpr[12]],
            [0, frame, 0x1234]
        );
        assert_eq!(vm.image.read64(frame + 128), Ok(0x3c0000027));
        assert_eq!(vm.image.read64(frame + 1024 + 216), Ok(0x1234));
        assert_eq!(vm.image.read64(frame + 1024 + 248), Ok(target));
    }

    #[test]
    fn history_chain_and_arbitrary_exception_code_are_accepted() {
        let mut vm = case();
        let sp = vm.cpu.gpr[4];
        let record = vm.cpu.gpr[8];
        vm.image.put64(sp + 48, record + 256).unwrap();
        vm.image.put64(record + 8, record + 192).unwrap();
        vm.image.put64(record, 0x80000000e0000123).unwrap();
        vm.unwind_seh(vm.image.entry + 16, true).unwrap();
        assert_eq!(vm.image.read64(record), Ok(0x2e0000123));
    }

    #[test]
    fn aliased_or_unaligned_outputs_do_not_change_the_record() {
        let mut vm = case();
        let sp = vm.cpu.gpr[4];
        let record = vm.cpu.gpr[8];
        for address in [record, record + 257] {
            vm.image.put64(sp + 40, address).unwrap();
            assert!(vm.unwind_seh(vm.image.entry + 16, true).is_err());
            assert_eq!(vm.image.read64(record), Ok(0x1c0000027));
            assert_eq!(vm.cpu.gpr[4], sp);
        }
    }

    #[test]
    fn machine_frame_leads_to_the_destination() {
        let mut vm = case();
        let frame = vm.cpu.gpr[1];
        let ret = vm.image.entry + 16;
        vm.image.mem[0x1140..0x1148].copy_from_slice(&[1, 1, 1, 0, 1, 10, 0, 0]);
        vm.image.put64(frame - 72, ret).unwrap();
        vm.image.put64(frame - 48, frame).unwrap();
        vm.image.put64(frame, crate::pe::RETURN).unwrap();
        vm.image.put64(frame + 24, frame + 80).unwrap();
        vm.unwind_seh(ret, true).unwrap();
        assert_eq!(vm.cpu.gpr[4], frame);
    }

    #[test]
    fn longjmp_publishes_saved_controls_and_preserves_ymm_high_halves() {
        let mut vm = case();
        let frame = vm.cpu.gpr[1];
        let target = vm.cpu.gpr[2];
        let buf = frame + 384;
        let ret = vm.image.entry + 16;
        for (at, value) in [
            (frame + 128, 0x80000026),
            (frame + 152, 1),
            (frame + 160, buf),
            (buf, frame),
            (buf + 16, frame),
            (buf + 80, target),
            (buf + 88, 0x27f00005f80),
            (buf + 240, 0x8765),
            (buf + 248, 0xabcd),
        ] {
            vm.image.put64(at, value).unwrap();
        }
        vm.unwind_seh(ret, true).unwrap();
        assert_eq!(vm.ip, target);
        assert_eq!(vm.cpu.ymm[15], [0x8765, 0xabcd, 3, 4]);
        assert_eq!(vm.cpu.mxcsr, 0x5f80);
        assert_eq!(vm.cpu.x87_control, 0x27f);
        let ctx = frame + 1024;
        assert_eq!(vm.image.read64(ctx + 48).unwrap() >> 32, 0x5f80);
        assert_eq!(vm.image.read64(ctx + 280).unwrap() as u32, 0x5f80);
        assert_eq!(vm.image.read64(ctx + 256).unwrap() as u16, 0x27f);
        assert_eq!(vm.image.read64(ctx + 656), Ok(0x8765));
    }
}
