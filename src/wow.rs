//! 32-bit programs. The translators keep working on the 64-bit registers: a
//! 32-bit instruction never leaves anything in their upper halves, so most of
//! them mean the same once decoded for the other mode. What differs is the
//! size of a stack slot and the arithmetic of an address, which wraps at 4 GiB.
//!
//! Windows itself stays 64-bit. Like WoW64, `bridge` converts every call and
//! callback between the two sets of types, following a table made from the
//! Windows headers.
use iced_x86::{Code, DecoderError, Instruction, OpKind, Register};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

mod bridge;
mod calls;
pub(crate) mod context;
mod gates;
pub(crate) mod layouts;
pub(crate) mod legacy;
mod objects;
mod process;
mod shims;
mod types;
pub(crate) use bridge::{Bridge, attach_gates, gate, is_gate};
#[cfg(test)]
pub(crate) use calls::switch;
pub(crate) use calls::{Leaf, assembly, enter};
pub(crate) use process::{
    attach_thread, follow_fiber, fs, handlers, prepare_process, set_module_tls,
};
pub(crate) use shims::{describes, ordinal};
pub(crate) use types::{STEAM, names};

/// Imported functions, objects and callbacks as the program sees them.
pub(crate) const GATES: u64 = 0xf000_0000;
/// Where the memory of the program ends.
pub(crate) const LIMIT: u64 = 0xf000_0000;

// A process runs one kind of program. Compilers on other threads read this too.
static ENABLED: AtomicBool = AtomicBool::new(false);

/// The runtime library that a 32-bit program finds as msvcrt.dll, and as
/// ucrtbase.dll if it does not bring its own.
pub(crate) const RUNTIME: &[u8] = include_bytes!("wow/msvcrt/msvcrt.bin");

/// Whether the program is a 32-bit one.
#[inline]
pub(crate) fn enabled() -> bool {
    #[cfg(test)]
    if NARROW.get() {
        return true;
    }
    ENABLED.load(Relaxed)
}

#[cfg(test)]
thread_local! {
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static NARROW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run a part of a test as for a 32-bit program. Other tests do not notice.
#[cfg(test)]
pub(crate) fn narrow<T>(part: impl FnOnce() -> T) -> T {
    NARROW.set(true);
    let result = part();
    NARROW.set(false);
    result
}

pub(crate) fn enable(narrow: bool) {
    ENABLED.store(narrow, Relaxed);
}

/// Bytes of a stack slot and of a pointer in memory.
#[inline]
pub(crate) fn word() -> u32 {
    if enabled() { 4 } else { 8 }
}

/// Decodes for the mode of the program, whichever one the caller names.
pub(crate) struct Decoder<'a>(iced_x86::Decoder<'a>, bool);

impl<'a> Decoder<'a> {
    pub(crate) fn with_ip(bits: u32, data: &'a [u8], ip: u64, options: u32) -> Self {
        let narrow = enabled();
        let bits = if narrow { 32 } else { bits };
        Self(iced_x86::Decoder::with_ip(bits, data, ip, options), narrow)
    }

    #[allow(dead_code)]
    pub(crate) fn new(bits: u32, data: &'a [u8], options: u32) -> Self {
        Self::with_ip(bits, data, 0, options)
    }

    #[inline]
    pub(crate) fn decode(&mut self) -> Instruction {
        let mut i = self.0.decode();
        if self.1 {
            widen(&mut i);
        }
        i
    }

    #[inline]
    pub(crate) fn decode_out(&mut self, i: &mut Instruction) {
        *i = self.decode();
    }

    pub(crate) fn can_decode(&self) -> bool {
        self.0.can_decode()
    }

    pub(crate) fn position(&self) -> usize {
        self.0.position()
    }

    pub(crate) fn set_position(&mut self, position: usize) -> Result<(), iced_x86::IcedError> {
        self.0.set_position(position)
    }

    pub(crate) fn ip(&self) -> u64 {
        self.0.ip()
    }

    pub(crate) fn set_ip(&mut self, ip: u64) {
        self.0.set_ip(ip)
    }

    pub(crate) fn last_error(&self) -> DecoderError {
        self.0.last_error()
    }
}

/// The instructions of a decoder until its data ends.
pub(crate) struct Instructions<'a>(Decoder<'a>);

impl Iterator for Instructions<'_> {
    type Item = Instruction;

    fn next(&mut self) -> Option<Instruction> {
        self.0.can_decode().then(|| self.0.decode())
    }
}

impl<'a> IntoIterator for Decoder<'a> {
    type Item = Instruction;
    type IntoIter = Instructions<'a>;

    fn into_iter(self) -> Instructions<'a> {
        Instructions(self)
    }
}

/// Rewrite the parts of a 32-bit instruction that have an equal 64-bit form.
fn widen(i: &mut Instruction) {
    if i.op0_kind() == OpKind::NearBranch32 {
        let target = i.near_branch32();
        i.set_op0_kind(OpKind::NearBranch64);
        i.set_near_branch64(target.into());
        // The three sizes of a branch are neighbours. A call keeps its own,
        // since the size also tells what it pushes.
        let code = i.code();
        let relative = i.is_jcc_short_or_near() || i.is_jmp_short_or_near();
        if relative {
            i.set_code(Code::try_from(code as usize + 1).unwrap());
        } else {
            i.set_code(match code {
                Code::Loop_rel8_32_ECX => Code::Loop_rel8_64_ECX,
                Code::Loope_rel8_32_ECX => Code::Loope_rel8_64_ECX,
                Code::Loopne_rel8_32_ECX => Code::Loopne_rel8_64_ECX,
                Code::Jecxz_rel8_32 => Code::Jecxz_rel8_64,
                other => other,
            });
        }
        return;
    }
    for k in 0..i.op_count() {
        let kind = match i.op_kind(k) {
            OpKind::MemorySegESI => OpKind::MemorySegRSI,
            OpKind::MemorySegEDI => OpKind::MemorySegRDI,
            OpKind::MemoryESEDI => OpKind::MemoryESRDI,
            OpKind::Memory => {
                address(i);
                continue;
            }
            _ => continue,
        };
        i.set_op_kind(k, kind);
    }
}

// A base with a small displacement cannot wrap around unless it already points
// next to an end of the address space, where nothing is mapped. An index can:
// compilers scale negative ones.
fn address(i: &mut Instruction) {
    let base = i.memory_base();
    if !base.is_gpr32() {
        return;
    }
    let disp = i.memory_displacement32() as i32;
    if i.memory_index() == Register::None && disp.unsigned_abs() <= 0x8000 {
        i.set_memory_base(base.full_register());
        i.set_memory_displacement64(disp as i64 as u64);
        if i.memory_displ_size() != 0 {
            i.set_memory_displ_size(8);
        }
    }
}
