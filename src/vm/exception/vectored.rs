use super::*;
use iced_x86::{Instruction, Mnemonic as M};

const BREAKPOINT: u32 = 0x80000003;

pub(crate) fn instruction_exception(i: &Instruction) -> Option<(u32, u64)> {
    let code = match i.mnemonic() {
        M::Int3 => return Some((BREAKPOINT, i.next_ip() - 1)),
        M::Int if i.immediate8() == 3 => return Some((BREAKPOINT, i.next_ip() - 1)),
        M::Int => match i.immediate8() {
            0x29 => 0xc0000409,
            0x2c => 0xc0000420,
            0x2d => return Some((BREAKPOINT, i.next_ip().wrapping_add(1))),
            _ => 0xc0000005,
        },
        M::Int1 => return Some((0x80000004, i.next_ip())),
        M::Rdpmc => 0xc0000005,
        // The virtual CPUID does not expose RTM, HLE, MONITOR or WAITPKG.
        M::Xbegin
        | M::Xabort
        | M::Xend
        | M::Xtest
        | M::Monitor
        | M::Mwait
        | M::Umwait
        | M::INVALID
        | M::Ud0
        | M::Ud1
        | M::Ud2 => 0xc000001d,
        M::Cli
        | M::Sti
        | M::Hlt
        | M::Clts
        | M::Invd
        | M::Wbinvd
        | M::In
        | M::Out
        | M::Insb
        | M::Insw
        | M::Insd
        | M::Outsb
        | M::Outsw
        | M::Outsd => 0xc0000096,
        _ => return None,
    };
    Some((code, i.ip()))
}

impl Vm<'_> {
    #[cold]
    pub(in crate::vm) fn vectored_exception(&mut self, status: u32, pc: u64) -> Result<bool> {
        self.vectored_record(status, pc, None)
    }

    #[cold]
    pub(in crate::vm) fn execute_fault(&mut self, address: u64) -> Result<()> {
        self.blocks += 1;
        if self.vectored_record(0xc0000005, self.ip, Some((8, address)))? {
            Ok(())
        } else {
            Err(format!(
                "non-executable guest address {address:#x} at {:#x} (0xc0000005)",
                self.ip
            ))
        }
    }

    #[cold]
    pub(in crate::vm) fn vectored_record(
        &mut self,
        status: u32,
        pc: u64,
        access: Option<(u8, u64)>,
    ) -> Result<bool> {
        if self.sys.vectored.is_empty() {
            return Ok(false);
        }
        if self.depth >= 16 {
            return Err("vectored exception depth".into());
        }
        // Win64 return address + home space, EXCEPTION_POINTERS, padded EXCEPTION_RECORD, CONTEXT.
        const CONTEXT: usize = 40 + 16 + 160;
        const SIZE: usize = CONTEXT + 1232;
        let sp = (self.cpu.gpr[4] & !15)
            .checked_sub(SIZE as u64)
            .ok_or("exception stack")?;
        let p = self.image.writable(sp, SIZE)?;
        let frame = &mut self.image.mem[p..p + SIZE];
        frame.fill(0);
        frame[40..48].copy_from_slice(&(sp + 56).to_le_bytes());
        frame[48..56].copy_from_slice(&(sp + CONTEXT as u64).to_le_bytes());
        frame[56..60].copy_from_slice(&status.to_le_bytes());
        frame[72..80].copy_from_slice(&pc.to_le_bytes());
        frame[80] = u8::from(status == BREAKPOINT);
        if status == BREAKPOINT && pc == self.ip.wrapping_add(3) {
            frame[88..96].copy_from_slice(&self.cpu.gpr[0].to_le_bytes());
        }
        if matches!(status, 0xc0000005 | 0x80000001) {
            frame[80] = 2;
            if let Some((kind, address)) = access {
                frame[88] = kind;
                frame[96..104].copy_from_slice(&address.to_le_bytes());
            } else {
                frame[96..104].copy_from_slice(&u64::MAX.to_le_bytes());
            }
        }
        self.cpu.exception_context(&mut frame[CONTEXT..], pc);

        let fault = self.ip;
        let original = self.cpu.clone();
        for handler in self.sys.vectored.clone() {
            if !self.sys.vectored.contains(&handler) {
                continue;
            }
            let result = self.call_funclet(sp, handler.1, sp + 40, 0)? as u32;
            self.cpu.gpr = original.gpr;
            self.cpu.ymm = original.ymm;
            self.cpu.mxcsr = original.mxcsr;
            self.cpu.x87_control = original.x87_control;
            self.cpu.x87 = original.x87.clone();
            self.cpu.set_flags(original.flags());
            self.ip = fault;
            if result == u32::MAX {
                let ctx = self.image.offset(sp + CONTEXT as u64, 1232)?;
                self.ip = self.cpu.resume_context(&self.image.mem[ctx..ctx + 1232])?;
                return Ok(true);
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::vm;

    #[test]
    fn vectored_faults_resume_at_the_edited_instruction_pointer() {
        for (op, status, advance) in [
            (&[0xcc][..], 0x80000003, 1u8),
            (&[0xcd, 3], 0x80000003, 1),
            (&[0xcd, 0x2c], 0xc0000420, 2),
            (&[0xcd, 0x2d, 0x90], 0x80000003, 0),
            (&[0xcd, 0x7f], 0xc0000005, 2),
            (&[0x0f, 0x33], 0xc0000005, 2),
            (&[0xc7, 0xf8, 0, 0, 0, 0], 0xc000001d, 6),
            (&[0x66, 0xc7, 0xf8, 0, 0], 0xc000001d, 5),
            (&[0xc6, 0xf8, 7], 0xc000001d, 3),
            (&[0x0f, 0x01, 0xd5], 0xc000001d, 3),
            (&[0x0f, 0x01, 0xd6], 0xc000001d, 3),
            (&[0x0f, 0x01, 0xc8], 0xc000001d, 3),
            (&[0x67, 0x0f, 0x01, 0xc8], 0xc000001d, 4),
            (&[0x0f, 0x01, 0xc9], 0xc000001d, 3),
            (&[0xf2, 0x0f, 0xae, 0xf1], 0xc000001d, 4),
            (&[0xf2, 0x48, 0x0f, 0xae, 0xf1], 0xc000001d, 5),
            (&[0xf1], 0x80000004, 0),
            (&[0x0f, 0x0b], 0xc000001d, 2),
            (&[0x0f, 0xb9, 0xc0], 0xc000001d, 3),
            (&[0x0f, 0xff, 0x07], 0xc000001d, 3),
            (&[0xe4, 0x10], 0xc0000096, 2),
            (&[0xef], 0xc0000096, 1),
            (&[0xfb], 0xc0000096, 1),
            (&[0xf4], 0xc0000096, 1),
        ] {
            let mut code = vec![0xf9];
            code.extend(op);
            code.push(0xc3);
            let callback = code.len() as u64;
            code.extend([
                0x48, 0x8b, 0x11, // mov rdx,[rcx]
                0x8b, 0x02, // mov eax,[rdx]
                0x48, 0x8b, 0x51, 8, // mov rdx,[rcx+8]
                0x48, 0x89, 0x42, 120, // mov [rdx+120],rax
                0x48, 0x83, 0x82, 248, 0, 0, 0, advance, // add [rdx+248],advance
                0x31, 0xc0, 0xff, 0xc8, 0xc3,
            ]);
            let mut v = vm(&code);
            v.sys.vectored.push((1, v.image.entry + callback));
            v.cpu.ymm[0] = [1, 2, 3, 4];
            assert_eq!(v.run(), Ok(status), "{op:x?}");
            assert_eq!(v.cpu.ymm[0], [1, 2, 3, 4]);
            assert_eq!(v.cpu.flags() & 1, 1);
        }
    }

    #[test]
    fn fast_fail_ends_the_guest_and_debug_services_skip_the_marker() {
        let mut v = vm(&[0xcd, 0x29, 0xc3]);
        v.sys.vectored.push((1, 0));
        assert_eq!(v.run(), Ok(0xc0000409));
        for value in [1, 3, 4, 5] {
            let mut v = vm(&[0xb8, value, 0, 0, 0, 0xcd, 0x2d, 0xcc, 0xc3]);
            assert_eq!(v.run(), Ok(value.into()));
        }
    }

    #[test]
    fn search_preserves_fault_state_and_bad_context_fails_closed() {
        let mut v = vm(&[0x0f, 0x0b, 0x31, 0xc0, 0x31, 0xdb, 0xc3]);
        v.sys.vectored.push((1, v.image.entry + 2));
        v.cpu.gpr[0] = 42;
        v.cpu.gpr[3] = 777;
        assert!(v.run().unwrap_err().contains("0xc000001d"));
        assert_eq!((v.ip, v.cpu.gpr[0], v.cpu.gpr[3]), (v.image.entry, 42, 777));
        let mut ctx = [0u8; 1232];
        v.cpu.exception_context(&mut ctx, v.ip);
        ctx[55] = 0xff;
        assert!(v.cpu.resume_context(&ctx).is_err());
        ctx[55] = 0;
        ctx[69] |= 1;
        assert!(v.cpu.resume_context(&ctx).is_err());
    }
}
