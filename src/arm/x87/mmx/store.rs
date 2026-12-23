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
        let boundary = self.crosses_page(8);
        self.emit(0xd201c0a7);
        let mixed = self.words.len();
        self.emit(0);
        self.mem(B, 8, false);
        let done = self.words.len();
        self.emit(0);
        self.words[boundary] = 0x54000008 | (((self.words.len() - boundary) as u32) << 5);
        self.mov(11, VA);
        self.store_selected_bytes(true);
        self.mov(VA, 11);
        self.words[mixed] = 0xb5000007 | (((self.words.len() - mixed) as u32) << 5);
        self.store_selected_bytes(false);
        self.words[empty] = 0xb4000005 | (((self.words.len() - empty) as u32) << 5);
        self.words[done] = 0x14000000 | (self.words.len() - done) as u32;
        Ok(())
    }

    fn store_selected_bytes(&mut self, probe: bool) {
        for j in 0..8 {
            if j != 0 {
                self.adjust_va(1);
            }
            let skip = self.words.len();
            self.emit(0);
            if probe {
                self.probe(1, true);
            } else {
                let data = if j == 0 {
                    B
                } else {
                    self.lsr(OUT, B, j * 8);
                    OUT
                };
                self.mem(data, 1, false);
            }
            self.words[skip] = skip_byte(j, (self.words.len() - skip) as u32);
        }
    }
}
