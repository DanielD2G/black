use super::*;

fn overlaps(a: Range<usize>, b: Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

impl System {
    #[cold]
    pub(crate) fn unwind_ex(&self, cpu: &mut Cpu, image: &mut Image, ret: u64) -> Result<u64> {
        let [frame, target, record, result] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4];
        let top = stack_top(image, image.teb, sp, 56).ok_or("invalid RtlUnwindEx stack")?;
        if frame <= sp || frame >= top || !frame.is_multiple_of(8) {
            return Err("invalid RtlUnwindEx target frame".into());
        }
        if image.read64(sp + 48)? != 0 {
            return Err("unsupported RtlUnwindEx history table".into());
        }
        let addr = image.read64(sp + 40)?;
        if !addr.is_multiple_of(16) {
            return Err("unaligned RtlUnwindEx context".into());
        }
        let dst = image.writable(addr, CONTEXT_SIZE)?;
        let output = dst..dst + CONTEXT_SIZE;
        image.code(target)?;
        let destination = self
            .lookup_function(image, target)
            .ok_or("missing RtlUnwindEx target function")?;
        let mut stack = Stack {
            sp: sp + 8,
            top,
            regs: cpu.gpr,
        };
        let mut ymm = cpu.ymm;
        let mut pc = ret;
        for _ in 0..256 {
            image.code(pc)?;
            let function = self
                .lookup_function(image, pc)
                .ok_or("missing RtlUnwindEx frame metadata")?;
            let mut out = Details::new(self, image, function.0, stack.sp, 2);
            stack.regs[4] = stack.sp;
            let mut caller = Stack {
                sp: stack.sp,
                top,
                regs: stack.regs,
            };
            let mut next_ymm = ymm;
            let next = caller
                .walk(
                    image,
                    pc,
                    Some(function),
                    Some(&mut next_ymm),
                    Some(&mut out),
                )
                .ok_or("invalid RtlUnwindEx metadata")?;
            if out.machine {
                return Err("unsupported RtlUnwindEx machine frame".into());
            }
            if out.handler != 0 {
                return Err("unsupported RtlUnwindEx unwind handler".into());
            }
            // The establisher identifies the destination before its own saves are popped.
            if out.frame == frame {
                if function != destination {
                    return Err("RtlUnwindEx target outside destination function".into());
                }
                let (flags, jump) =
                    exception(image, record, output.clone(), frame, stack.sp, target)?;
                cpu.gpr = stack.regs;
                cpu.ymm = ymm;
                if let Some(p) = jump {
                    cpu.load_jump(image.mem[p..p + 256].try_into().unwrap());
                }
                cpu.gpr[0] = result;
                if let Some(p) = flags {
                    image.mem[p] |= 2;
                }
                write_context(&mut image.mem[output], cpu, &cpu.gpr, target);
                return Ok(target);
            }
            if out.frame > frame || caller.sp <= stack.sp || caller.sp > frame {
                return Err("unreachable RtlUnwindEx target frame".into());
            }
            stack = caller;
            ymm = next_ymm;
            pc = next;
        }
        Err("RtlUnwindEx frame limit".into())
    }
}

fn exception(
    image: &Image,
    record: u64,
    output: Range<usize>,
    frame: u64,
    sp: u64,
    target: u64,
) -> Result<(Option<usize>, Option<usize>)> {
    if record == 0 {
        return Ok((None, None));
    }
    let p = image.offset(record, 32)?;
    let header = image.read64(record)?;
    let count = image.read64(record + 24)? as u32;
    if header >> 32 > 1 || image.read64(record + 8)? != 0 {
        return Err("unsupported RtlUnwindEx exception chain or flags".into());
    }
    let flags = image.writable(record + 4, 4)?;
    let (len, jump) = match (header as u32, count) {
        (0xc0000027, 0) => (32, None),
        (0x80000026, 1) => {
            image.offset(record, 40)?;
            let addr = image.read64(record + 32)?;
            let buf = image.offset(addr, 256)?;
            let words = image.mem[buf..buf + 256].as_chunks::<8>().0;
            if u64::from_le_bytes(words[0]) != frame
                || u64::from_le_bytes(words[2]) != sp
                || u64::from_le_bytes(words[10]) != target
                || u64::from_le_bytes(words[11]) & 0xffff0000 != 0
            {
                return Err("invalid RtlUnwindEx longjmp target".into());
            }
            if overlaps(buf..buf + 256, output.clone()) || overlaps(buf..buf + 256, p..p + 40) {
                return Err("aliased RtlUnwindEx jump buffer".into());
            }
            (40, Some(buf))
        }
        _ => return Err("unsupported RtlUnwindEx exception record".into()),
    };
    if overlaps(p..p + len, output) {
        return Err("aliased RtlUnwindEx exception record".into());
    }
    Ok((Some(flags), jump))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case() -> (Image, System, Cpu) {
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
        let sys = System::new(&image);
        (image, sys, cpu)
    }

    #[test]
    fn resume_stops_before_restoring_the_target_frames_saves() {
        let (mut image, sys, mut cpu) = case();
        let frame = cpu.gpr[1];
        let ret = image.entry + 16;
        let target = cpu.gpr[2];
        assert_eq!(sys.unwind_ex(&mut cpu, &mut image, ret), Ok(target));
        assert_eq!([cpu.gpr[0], cpu.gpr[4], cpu.gpr[12]], [0, frame, 0x1234]);
        assert_eq!(image.read64(frame + 128), Ok(0x3c0000027));
        assert_eq!(image.read64(frame + 1024 + 216), Ok(0x1234));
        assert_eq!(image.read64(frame + 1024 + 248), Ok(target));
    }

    #[test]
    fn rejected_transfers_leave_context_record_and_live_registers_untouched() {
        let (mut image, sys, mut cpu) = case();
        let frame = cpu.gpr[1];
        let ret = image.entry + 16;
        let record = cpu.gpr[8];
        let p = image.offset(frame, 3072).unwrap();
        image.mem[p + 1024..p + 3072].fill(0xa5);
        for (at, value) in [
            (record + 8, record),
            (record + 24, 2),
            (record, 0x2c0000027),
            (cpu.gpr[4] + 40, record),
            (cpu.gpr[4] + 40, frame + 1025),
            (cpu.gpr[4] + 48, 1),
            (cpu.gpr[4] + 72, image.entry + 200),
        ] {
            let old = image.read64(at).unwrap();
            image.put64(at, value).unwrap();
            let before = image.mem[p..p + 3072].to_vec();
            let regs = cpu.gpr;
            let ymm = cpu.ymm;
            assert!(sys.unwind_ex(&mut cpu, &mut image, ret).is_err());
            assert_eq!(cpu.gpr, regs);
            assert_eq!(cpu.ymm, ymm);
            assert_eq!(image.mem[p..p + 3072], before);
            image.put64(at, old).unwrap();
        }
    }

    #[test]
    fn machine_frame_is_not_a_normal_call() {
        let (mut image, sys, mut cpu) = case();
        let frame = cpu.gpr[1];
        let ret = image.entry + 16;
        image.mem[0x1140..0x1148].copy_from_slice(&[1, 1, 1, 0, 1, 10, 0, 0]);
        image.put64(frame - 72, ret).unwrap();
        image.put64(frame - 48, frame).unwrap();
        assert_eq!(
            sys.unwind_ex(&mut cpu, &mut image, ret),
            Err("unsupported RtlUnwindEx machine frame".into())
        );
        assert_eq!(cpu.gpr[4], frame - 80);
        assert_eq!(image.read64(frame + 128), Ok(0x1c0000027));
    }

    #[test]
    fn longjmp_publishes_saved_controls_and_preserves_ymm_high_halves() {
        let (mut image, sys, mut cpu) = case();
        let frame = cpu.gpr[1];
        let target = cpu.gpr[2];
        let buf = frame + 384;
        let ret = image.entry + 16;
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
            image.put64(at, value).unwrap();
        }
        assert_eq!(sys.unwind_ex(&mut cpu, &mut image, ret), Ok(target));
        assert_eq!(cpu.ymm[15], [0x8765, 0xabcd, 3, 4]);
        assert_eq!(cpu.mxcsr, 0x5f80);
        assert_eq!(cpu.x87_control, 0x27f);
        let ctx = frame + 1024;
        assert_eq!(image.read64(ctx + 48).unwrap() >> 32, 0x5f80);
        assert_eq!(image.read64(ctx + 280).unwrap() as u32, 0x5f80);
        assert_eq!(image.read64(ctx + 256).unwrap() as u16, 0x27f);
        assert_eq!(image.read64(ctx + 656), Ok(0x8765));
    }
}
