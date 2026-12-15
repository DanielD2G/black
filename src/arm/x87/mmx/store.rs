#[cfg(test)]
mod tests;
use super::*;

fn skip_byte(index: u32, words: u32) -> u32 {
    let bit = 8 * index + 7;
    0x36000000 | ((bit >> 5) << 31) | ((bit & 31) << 19) | (words << 5) | A
}

impl Emit {
    pub(super) fn maskmovq(&mut self, i: &Instruction) -> Result<()> {
        let mut address = *i;
        address.set_memory_base(match i.op0_kind() {
            Op::MemorySegEDI => R::EDI,
            Op::MemorySegRDI => R::RDI,
            _ => return Err("invalid MASKMOVQ address".into()),
        });
        self.wrote = true;
        self.emit(0x91000009 | ((BASE as u32) << 10));
        self.emit(0xf8400125 | mm_disp(i.op2_register()));
        self.emit(0xf8400126 | mm_disp(i.op1_register()));
        self.emit(0x9201c0a5);
        let empty = self.words.len();
        self.emit(0);
        self.address(&address, true)?;
        let boundary = self.span_guard::<false>(8, true, 1, true);
        self.emit(0xd201c0a7);
        self.emit(0xb5000067);
        self.emit(0xf90001a6);
        let full_done = self.words.len();
        self.emit(0);
        self.store_selected_bytes(false);
        let mixed_done = self.words.len();
        self.emit(0);
        self.words[empty] = 0xb4000005 | (((self.words.len() - empty) as u32) << 5);
        self.mov(VA, 31);
        self.mov(STORE_END, 31);
        let empty_done = self.words.len();
        self.emit(0);

        // Across mappings, validate all selected bytes before committing any.
        // D0..D7 hold their host addresses. X9 accumulates executable writes.
        let guard = self.words.len();
        self.guard(1, true);
        self.words
            .extend_from_slice(&[0xeb11019f, 0x9a9f27eb, 0xaa0b0129, 0xd61f0140]);
        self.words[boundary] = 0x14000000 | (self.words.len() - boundary) as u32;
        self.mov(9, 31);
        for j in 0..8 {
            if j != 0 {
                self.emit(0x9100058c);
            }
            self.emit(skip_byte(j, 4));
            self.emit(0x1000004a); // adr x10, .+8
            self.emit(0x14000000 | (guard.wrapping_sub(self.words.len()) as u32 & 0x3ffffff));
            self.emit(0x9e6701a0 | j);
        }
        self.mov(VA, 31);
        self.mov(STORE_END, 9);
        self.store_selected_bytes(true);
        for at in [full_done, mixed_done, empty_done] {
            self.words[at] = 0x14000000 | (self.words.len() - at) as u32;
        }
        Ok(())
    }

    fn store_selected_bytes(&mut self, staged: bool) {
        for j in 0..8 {
            let skip = self.words.len();
            self.emit(0);
            if staged {
                self.emit(0x9e66000d | (j << 5));
            }
            let data = if j == 0 {
                B
            } else {
                self.lsr(OUT, B, j * 8);
                OUT
            };
            let offset = if staged { 0 } else { j << 10 };
            self.emit(0x39000000 | offset | (PTR << 5) | data);
            self.words[skip] = skip_byte(j, (self.words.len() - skip) as u32);
        }
    }
}
