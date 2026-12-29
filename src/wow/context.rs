//! The registers of a thread as a 32-bit program reads and writes them.
use super::bridge::{Bridge, Frame};
use crate::arm::x87;
use crate::native::Cpu;
use crate::pe::Result;

pub(crate) const SIZE: usize = 716;
const X86: u32 = 0x1_0000;
pub(super) const CONTROL: u32 = 1;
pub(super) const INTEGER: u32 = 2;
const SEGMENTS: u32 = 4;
const FLOATING: u32 = 8;
const EXTENDED: u32 = 0x20;
pub(super) const FULL: u32 = X86 | CONTROL | INTEGER | SEGMENTS;
/// What Windows calls CONTEXT_ALL without the debug registers.
pub(super) const ALL: u32 = X86 | CONTROL | INTEGER | SEGMENTS | FLOATING | EXTENDED;

const FLAGS: usize = 0;
const FLOAT: usize = 0x1c;
const EFLAGS: usize = 0xc0;
const FX: usize = 0xcc;

/// Where each register goes, by its number in the instruction set.
const INTEGERS: [(usize, usize); 6] = [
    (7, 0x9c),
    (6, 0xa0),
    (3, 0xa4),
    (2, 0xa8),
    (1, 0xac),
    (0, 0xb0),
];
const EBP: usize = 0xb4;
const EIP: usize = 0xb8;
const ESP: usize = 0xc4;
const SELECTORS: [(usize, u32); 4] = [(0x8c, 0x2b), (0x90, 0x53), (0x94, 0x2b), (0x98, 0x2b)];

fn word(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}

fn put(data: &mut [u8], at: usize, value: u64) {
    data[at..at + 4].copy_from_slice(&(value as u32).to_le_bytes());
}

/// The parts that the program asked for in the flags of the structure.
pub(super) fn requested(data: &[u8]) -> u32 {
    let flags = word(data, FLAGS);
    if flags & X86 == 0 { 0 } else { flags & !X86 }
}

pub(super) fn save(data: &mut [u8], cpu: &Cpu, ip: u64, parts: u32) {
    if parts & CONTROL != 0 {
        put(data, EBP, cpu.gpr[5]);
        put(data, EIP, ip);
        put(data, 0xbc, 0x23);
        put(data, EFLAGS, cpu.flags());
        put(data, ESP, cpu.gpr[4]);
        put(data, 0xc8, 0x2b);
    }
    if parts & INTEGER != 0 {
        for (register, at) in INTEGERS {
            put(data, at, cpu.gpr[register]);
        }
    }
    if parts & SEGMENTS != 0 {
        for (at, value) in SELECTORS {
            put(data, at, value.into());
        }
    }
    if parts & FLOATING != 0 {
        let area = &mut data[FLOAT..FLOAT + x87::AREA];
        x87::fsave(cpu, area.try_into().unwrap());
        put(data, FLOAT + x87::AREA, 0);
    }
    if parts & EXTENDED != 0 {
        let area: &mut [u8; 512] = (&mut data[FX..FX + 512]).try_into().unwrap();
        x87::fxsave(cpu, area, false);
        // A 32-bit program has half of the registers.
        area[160 + 8 * 16..160 + 16 * 16].fill(0);
    }
}

pub(super) fn load(data: &[u8], cpu: &mut Cpu, ip: &mut u64, parts: u32) -> Result<()> {
    if parts & CONTROL != 0 {
        let flags = word(data, EFLAGS).into();
        if flags & Cpu::UNSUPPORTED_FLAGS != 0 {
            return Err("unsupported x86 trap or alignment-check flag".into());
        }
        cpu.set_flags(flags);
        cpu.gpr[5] = word(data, EBP).into();
        cpu.gpr[4] = word(data, ESP).into();
        *ip = word(data, EIP).into();
    }
    if parts & INTEGER != 0 {
        for (register, at) in INTEGERS {
            cpu.gpr[register] = word(data, at).into();
        }
    }
    // The second area has the same x87 registers and goes last, as in Windows.
    if parts & FLOATING != 0 {
        x87::frstor(cpu, data[FLOAT..FLOAT + x87::AREA].try_into().unwrap());
    }
    if parts & EXTENDED != 0 {
        let high: [_; 8] = cpu.ymm[8..].try_into().unwrap();
        let area = data[FX..FX + 512].try_into().unwrap();
        if x87::fxrstor(cpu, area, false) != 0 {
            return Err("reserved MXCSR bits in a thread context".into());
        }
        cpu.ymm[8..].copy_from_slice(&high);
    }
    Ok(())
}

impl Bridge {
    /// Copy the context of a stopped thread. Inside a call to Windows the
    /// program sees where that call returns.
    pub(crate) fn thread_context(
        &mut self,
        tid: u32,
        cpu: &mut Cpu,
        ip: &mut u64,
        data: &mut [u8],
        set: bool,
    ) -> Result<()> {
        let parts = requested(data);
        let call = match self.threads.get_mut(&tid) {
            Some(thread) if !thread.narrow => match thread.frames.last_mut() {
                Some(Frame::Call(call)) => Some(call),
                _ => None,
            },
            _ => None,
        };
        let Some(call) = call else {
            if set {
                load(data, cpu, ip, parts)?;
            } else {
                save(data, cpu, *ip, parts);
            }
            return Ok(());
        };
        if !set {
            save(data, cpu, call.ret.into(), parts);
            if parts & CONTROL != 0 {
                // A collector that reads the stack from here needs the arguments.
                put(data, ESP, call.stack + 4);
            }
            return Ok(());
        }
        // The registers that Windows is using stay as they are. The rest of
        // them take effect when the call returns.
        if parts & CONTROL != 0 {
            cpu.gpr[5] = word(data, EBP).into();
            let (ret, stack) = (word(data, EIP), u64::from(word(data, ESP)) - 4);
            if (ret, stack) != (call.ret, call.stack) {
                (call.ret, call.stack, call.clear) = (ret, stack, 0);
                call.repeat = None;
            }
        }
        if parts & INTEGER != 0 {
            for (register, at) in INTEGERS {
                if matches!(register, 3 | 6 | 7) {
                    cpu.gpr[register] = word(data, at).into();
                }
            }
        }
        Ok(())
    }
}
