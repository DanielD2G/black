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

/// The places that failed on the processor. The handlers of a program must not
/// hide a mistake of Black.
#[derive(Default)]
pub(super) struct Faults {
    count: u32,
    places: Vec<(u32, u64, u32)>,
}

impl Faults {
    /// How often this place has failed, if that deserves a line: the first
    /// faults of all, and a place that keeps failing.
    fn note(&mut self, status: u32, pc: u64) -> Option<u32> {
        // Breakpoints and guard pages are tools of the program, not errors.
        if status >> 30 != 3 {
            return None;
        }
        self.count = self.count.saturating_add(1);
        let known = self.places.iter_mut().find(|p| (p.0, p.1) == (status, pc));
        let times = match known {
            Some(place) => {
                place.2 = place.2.saturating_add(1);
                place.2
            }
            None => {
                if self.places.len() < 64 {
                    self.places.push((status, pc, 1));
                }
                1
            }
        };
        (self.count <= 8 || times == 1000).then_some(times)
    }
}

fn describe(status: u32, access: Option<(u8, u64)>) -> String {
    let kind = match access {
        None => return format!("code={status:#x}"),
        Some((0, _)) => "read",
        Some((1, _)) => "write",
        Some(_) => "execute",
    };
    let address = access.unwrap().1;
    format!("code={status:#x} {kind}={address:#x}")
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
            self.bad_fetch(address)
        }
    }

    pub(super) fn bad_fetch(&self, address: u64) -> Result<()> {
        Err(format!(
            "non-executable guest address {address:#x} at {:#x} (0xc0000005)",
            self.ip
        ))
    }

    /// Offer an error of the processor to the program. The caller stops when
    /// nobody takes it, and by then the log has it.
    #[cold]
    pub(in crate::vm) fn vectored_record(
        &mut self,
        status: u32,
        pc: u64,
        access: Option<(u8, u64)>,
    ) -> Result<bool> {
        let narrow = crate::wow::enabled();
        if (narrow || !self.sys.vectored.is_empty())
            && let Some(times) = self.exceptions.faults.note(status, pc)
        {
            let site = self.sys.fault_site(&self.image, pc);
            eprintln!(
                "compat fault site={} tid={} depth={} {} times={times}",
                site.unwrap_or_else(|| format!("{pc:#x}")),
                self.image.tid,
                self.depth,
                describe(status, access)
            );
        }
        let taken = if narrow {
            self.raise_fault(status, pc, access)?
        } else {
            let words = match status {
                BREAKPOINT if pc == self.ip.wrapping_add(3) => [self.cpu.gpr[0], 0],
                BREAKPOINT => [0, 0],
                _ => {
                    let (kind, address) = access.unwrap_or((0, u64::MAX));
                    [u64::from(kind), address]
                }
            };
            let count = match status {
                BREAKPOINT => 1,
                0xc0000005 | 0x80000001 => 2,
                _ => 0,
            };
            self.fault_seh(pc, status, &words[..count])?
        };
        if !taken {
            self.uncaught(pc, self.cpu.gpr[4], &describe(status, access), None);
        }
        Ok(taken)
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::vm;

    #[test]
    fn the_first_faults_and_a_place_that_keeps_failing_have_a_line() {
        let mut faults = super::Faults::default();
        for code in [0x80000001, 0x80000003, 0x80000004] {
            assert_eq!(faults.note(code, 1), None);
        }
        assert_eq!(faults.note(0xc0000005, 1), Some(1));
        assert_eq!(faults.note(0xc0000094, 1), Some(1));
        for times in 2..=7 {
            assert_eq!(faults.note(0xc0000005, 1), Some(times));
        }
        assert_eq!(faults.note(0xc0000005, 2), None);
        for _ in 8..1000 {
            assert_eq!(faults.note(0xc0000005, 1), None);
        }
        assert_eq!(faults.note(0xc0000005, 1), Some(1000));
        assert_eq!(faults.note(0xc0000005, 1), None);
    }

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
