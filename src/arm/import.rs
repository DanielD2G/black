use super::*;
use crate::{
    native::Cpu,
    vm::fast::jit::{Flight, Site},
};
use std::mem::offset_of;

#[derive(Clone, Copy)]
pub(super) enum Call {
    Indirect(u64),
    Thunk,
}

const fn slot_of(offset: usize) -> u32 {
    (offset_of!(Cpu, jit) + offset) as u32 / 8
}

pub(super) const MISS: u32 = slot_of(offset_of!(Flight, miss));
const SITES: u32 = slot_of(offset_of!(Flight, sites));
const CALLS: u32 = slot_of(offset_of!(Flight, calls));
const COUNTER: u32 = slot_of(offset_of!(Flight, counter));

const _: () = assert!(
    offset_of!(Site, ret) == 0
        && offset_of!(Site, target) == 8
        && offset_of!(Site, handler) == 16
        && offset_of!(Site, next) == 24
        && size_of::<Site>() == 32
);

extern "C" fn thunk_return(cpu: &Cpu) -> u64 {
    cpu.fast
        .read(cpu.gpr[4], 8)
        .map_or(0, |p| unsafe { p.cast::<u64>().read_unaligned() })
}

impl Emit {
    // The helper can access the pinned guest mapping directly. Keep the
    // surrounding guest operations ordered even on a trap or declined call.
    pub(super) fn call_helper(&mut self, fence_both: bool) {
        if self.tso && fence_both {
            self.emit(order::ISH);
        }
        self.emit(0xd63f0200); // blr x16
        if self.tso && fence_both {
            self.emit(order::ISH);
        }
    }

    // A regular indirect CALL has already pushed x5. A rel32 CALL to an
    // IAT thunk pushed it in the previous block, possibly at another site.
    // Read its frame without turning a speculative read into a guest trap.
    pub(super) fn import_call(&mut self, site: Call) {
        let unreadable = if matches!(site, Call::Thunk) {
            self.emit(0xf9000fe7); // str x7,[sp,#24]
            self.imm(16, thunk_return as *const () as u64);
            let full = self.tso && diagnostic_fences();
            self.call_helper(full);
            if self.tso && !full {
                self.emit(0xd50339bf); // dmb ishld after the guest return-address load
            }
            self.mov(A, 0);
            self.words.extend_from_slice(&[0xa9411ffe, 0xa94013e0]); // restore x30,x7 and x0,x4
            self.emit(0);
            Some(self.words.len() - 1)
        } else {
            None
        };
        self.get(9, SITES);
        let disabled = self.words.len();
        self.emit(0);
        if let Call::Indirect(ret) = site {
            let offset = (Site::index(ret) * size_of::<Site>()) as u32;
            if offset >= 4096 {
                self.emit(0x91400129 | ((offset >> 12) << 10));
            }
            if offset & 4095 != 0 {
                self.emit(0x91000129 | ((offset & 4095) << 10));
            }
        } else {
            const _: () = assert!(crate::vm::fast::jit::SLOTS == 2048);
            if *crate::vm::fast::options::SITES {
                self.emit(0xca452caa); // eor x10,x5,x5,lsr #11 (Site::index)
                self.emit(0xd340294a); // ubfx x10,x10,#0,#11
            } else {
                self.emit(0xd34028aa); // ubfx x10,x5,#0,#11
            }
            self.rr(0x8b001400, 9, 9, 10); // add x9,x9,x10,lsl #5
        }
        self.emit(0xa9402d2a); // ldp x10,x11,[x9]  return IP, target
        self.rr(0xeb000000, 31, A, 10);
        self.emit(0xfa4b00e0); // ccmp x7,x11,#0,eq
        if *crate::vm::fast::options::SITE_PAIRS {
            const _: () = assert!(crate::vm::fast::jit::SLOTS * size_of::<Site>() == 65536);
            self.emit(0x540000c0); // b.eq hit
            self.emit(0x91404129); // add x9,x9,#16,lsl #12
            self.emit(0xa9402d2a); // ldp x10,x11,[x9]
            self.rr(0xeb000000, 31, A, 10);
            self.emit(0xfa4b00e0); // ccmp x7,x11,#0,eq
        }
        let mismatch = self.words.len();
        self.emit(0);

        // Invocation::run already saved the invariant entry registers.
        // Only this site's metadata changes between native calls.
        self.emit(0xa9412d30); // ldp x16,x11,[x9,#16]  handler, continuation
        self.get(17, COUNTER);
        self.emit(0xa9022fe9); // stp x9,x11,[sp,#32]
        self.emit(0xb4000091); // cbz x17, invoke (including the leading barrier)
        self.mov(1, OUT);
        self.mov(2, 16);
        self.mov(16, 17);
        self.call_helper(true);
        self.mov(9, 0);
        self.words
            .extend_from_slice(&[0xa9422fe7, 0xf9400bfe, 0xa94013e0]);
        let failed = self.words.len();
        self.emit(0);

        self.get(VA, RSP);
        self.get(10, CALLS);
        self.advance_stack(VA, 8);
        self.emit(0x9100054a); // add x10,x10,#1
        self.put(RSP, VA);
        self.put(CALLS, 10);
        self.emit(0xf1000694); // subs x20,x20,#1
        let exhausted = self.words.len();
        self.emit(0);
        self.get(9, (offset_of!(Cpu, dirty) / 8) as u32);
        self.emit(0xb5000049); // cbnz x9, exit
        self.emit(0xd61f0160); // br x11, no return-link lookup
        self.words[exhausted] = 0x54000000 | (((self.words.len() - exhausted) as u32) << 5);
        // x7 now holds the saved site, stable throughout this invocation.
        self.emit(0xf94000e0); // ldr x0,[x7]  return IP
        self.emit(RET);

        // A declined call has no effects. Keep the pushed frame for dispatch.
        self.words[failed] = 0x35000009 | (((self.words.len() - failed) as u32) << 5);
        self.emit(0xf94004e0); // ldr x0,[x7,#8]  original target
        self.emit(RET);
        let normal = self.words.len();
        if let Some(at) = unreadable {
            self.words[at] = 0xb4000005 | (((normal - at) as u32) << 5);
        }
        self.words[disabled] = 0xb4000009 | (((normal - disabled) as u32) << 5);
        self.words[mismatch] = 0x54000001 | (((normal - mismatch) as u32) << 5);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLR: u32 = 0xd63f0200;
    const ISH: u32 = 0xd5033bbf;
    const ISHLD: u32 = 0xd50339bf;

    #[test]
    fn tso_covers_both_import_routes_and_the_thunk_stack_read() {
        for mode in 0..=2 {
            let tso = mode != 0;
            for site in [Call::Thunk, Call::Indirect(0x1000)] {
                let mut e = Emit {
                    tso,
                    ..Default::default()
                };
                crate::tso::with_mode(mode, || e.import_call(site));
                let words = &e.words;
                let branch = words.iter().position(|&w| w == 0xb4000091).unwrap();
                let call = words.iter().rposition(|&w| w == BLR).unwrap();
                assert_eq!(branch + 4, call - usize::from(tso));
                assert_eq!(words[call - 1] == ISH, tso);
                assert_eq!(words[call + 1] == ISH, tso);
                if matches!(site, Call::Thunk) {
                    let thunk = words.iter().position(|&w| w == BLR).unwrap();
                    assert!(thunk < branch);
                    assert_eq!(words[thunk - 1] == ISH, mode == 2);
                    assert_eq!(words[thunk + 1] == ISH, mode == 2);
                    assert_eq!(words[thunk + 1] == ISHLD, mode == 1);
                }
            }
        }
    }

    #[test]
    fn tso_orders_only_helpers_that_touch_guest_memory() {
        for (bytes, memory) in [
            (&[0xdb, 0xe3][..], false),  // fninit
            (&[0xd9, 0x07], true),       // fld dword [rdi]
            (&[0xd9, 0x1f], true),       // fstp dword [rdi]
            (&[0x0f, 0xae, 0x27], true), // xsave [rdi]
            (&[0x0f, 0xae, 0x2f], true), // xrstor [rdi]
        ] {
            let i = Decoder::with_ip(64, bytes, 0, DecoderOptions::NONE).decode();
            for tso in [false, true] {
                let mut e = Emit {
                    tso,
                    ..Default::default()
                };
                e.instruction(&i, bytes).unwrap();
                let call = e.words.iter().position(|&w| w == BLR).unwrap();
                assert_eq!(e.words[call - 1] == ISH, tso && memory, "{i}");
                assert_eq!(e.words[call + 1] == ISH, tso && memory, "{i}");
            }
        }
    }
}
