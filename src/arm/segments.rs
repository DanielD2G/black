use super::*;
use crate::native::Cpu;
use std::mem::offset_of;

const FS: u32 = offset_of!(Cpu, fs) as u32 / 8;
const GS: u32 = offset_of!(Cpu, gs) as u32 / 8;
const PROCESSOR: u32 = offset_of!(Cpu, processor) as u32 / 8;

fn selector(reg: R) -> u32 {
    debug_assert!(reg.is_segment_register());
    offset_of!(Cpu, selectors) as u32 / 2 + reg.number() as u32
}

impl Emit {
    pub(super) fn add_segment(&mut self, i: &Instruction) {
        let base = match i.segment_prefix() {
            R::FS => FS,
            R::GS => GS,
            _ => return,
        };
        self.get(11, base);
        self.rr(0x8b000000, VA, VA, 11);
    }

    fn require_segment(&mut self) {
        let valid = self.words.len();
        self.emit(0);
        self.put(FAULT, A);
        self.imm(10, 10);
        self.put(TRAP, 10);
        self.imm(10, self.count);
        self.put(DONE, 10);
        self.imm(0, self.ip);
        self.emit(RET);
        self.words[valid] = 0x54000000 | (((self.words.len() - valid) as u32) << 5);
    }

    pub(super) fn fsgsbase(&mut self, i: &Instruction) -> Result<()> {
        let base = match i.mnemonic() {
            M::Rdfsbase | M::Wrfsbase => FS,
            _ => GS,
        };
        if matches!(i.mnemonic(), M::Rdfsbase | M::Rdgsbase) {
            self.get(A, base);
            return self.store(i, A);
        }
        self.load(i, 0, A)?;
        if i.op0_register().is_gpr64() {
            // The guest uses 48-bit canonical addresses, without LA57.
            self.emit(0x9340bca6); // sbfx x6, x5, #0, #48
            self.rr(0xeb000000, 31, B, A);
            self.require_segment();
        }
        self.put(base, A);
        Ok(())
    }

    pub(super) fn read_selector(&mut self, reg: R) {
        self.emit(0x79400000 | selector(reg) << 10 | A);
    }

    pub(super) fn selector_operand(&mut self, i: &Instruction) -> Result<()> {
        if i.op1_kind() == Op::Memory {
            self.scalar_read(i, 2, 0x78606800 | A)?;
        } else {
            self.emit(0x79400000 | slot(i.op1_register())? << 12 | A);
        }
        Ok(())
    }

    fn user_descriptor(&mut self, allow_null: bool) {
        // The Windows x64 user GDT has readable code at 20h/30h and
        // writable data at 28h/50h. Ignore RPL, but retain the LDT bit.
        self.lsr(B, A, 2);
        self.emit(0x710000df | (0x20 >> 2) << 10);
        for descriptor in [0x28, 0x30, 0x50] {
            self.emit(0x7a4018c4 | (descriptor >> 2) << 16); // ccmp w6, #imm, #4, ne
        }
        if allow_null {
            self.emit(0x7a4018c4);
        }
    }

    pub(super) fn set_selector(&mut self, reg: R) -> Result<()> {
        match reg {
            R::SS => {
                self.imm(B, 0x53);
                self.emit(0x710000bf | 0x2b << 10);
                self.emit(0x7a4610a4); // ccmp w5, w6, #4, ne
            }
            R::ES | R::DS | R::FS | R::GS => self.user_descriptor(true),
            _ => return Err("invalid segment destination".into()),
        }
        self.require_segment();
        self.emit(0x79000000 | selector(reg) << 10 | A);
        // Reloading a flat descriptor also replaces the hidden base, even
        // when the visible selector was unchanged. WRFSBASE/WRGSBASE do not.
        if matches!(reg, R::FS | R::GS) {
            self.put(if reg == R::FS { FS } else { GS }, 31);
        }
        Ok(())
    }

    pub(super) fn segment_limit(&mut self, i: &Instruction) -> Result<()> {
        self.selector_operand(i)?;
        self.user_descriptor(false);
        self.get(9, FLAGS);
        self.emit(0x1a9f17e7); // cset w7, eq
        self.emit(0xb36200e9); // bfi x9, x7, #30, #1
        self.put(FLAGS, 9);
        let invalid = self.words.len();
        self.emit(0);
        self.imm(OUT, u64::from(u32::MAX));
        self.emit(0x710000df | (0x30 >> 2) << 10);
        self.emit(0x1a8703e7); // csel w7, wzr, w7, eq
        // Windows stores the logical processor number in the compatibility
        // TEB descriptor's limit. Black exposes a single processor group.
        self.get(8, PROCESSOR);
        self.lsl(8, 8, 14);
        self.emit(0xb2760d08); // orr x8, x8, #0x3c00
        self.emit(0x710000df | (0x50 >> 2) << 10);
        self.emit(0x9a870107); // csel x7, x8, x7, eq
        self.store(i, OUT)?;
        self.words[invalid] = 0x54000001 | (((self.words.len() - invalid) as u32) << 5);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
