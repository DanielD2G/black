use super::*;

impl Emit {
    pub(super) fn short_repeat(
        &mut self,
        i: &Instruction,
        previous: &[u8],
        pages: &mut crate::native::Pages,
        table: &mut crate::native::Dispatch,
    ) -> Result<bool> {
        if !(i.has_rep_prefix() || i.has_repne_prefix()) || i.segment_prefix() != R::None {
            return Ok(false);
        }
        // MOV ECX, imm32 must be the entire preceding instruction of this very block.
        let [0xb9, a, b, c, d] = previous else {
            return Ok(false);
        };
        let width = i.memory_size().size() as u32;
        let n = u32::from_le_bytes([*a, *b, *c, *d]) as u64 * width as u64;
        if !(1..=64).contains(&n) {
            return Ok(false);
        }
        let n = n as u32;
        let movs = i.op1_kind() == Op::MemorySegRSI;
        let kind = if movs { 0 } else { 1 + width.trailing_zeros() };
        let index = kind * 64 + n - 1;
        table.repeat(index as usize, || {
            let mut body = Emit::default();
            body.repeat_body(movs, width, n);
            Ok(pages.publish(&body.words)?.entry(0))
        })?;

        // The shared body preserves x0..x4 and x7 (saved LR); x6 is the success flag.
        self.emit(0x9140a08a);
        self.emit(0xf940014a | (index << 10));
        self.emit(0xb40000aa);
        self.mov(OUT, 30);
        self.emit(0xd63f0140);
        self.mov(30, OUT);
        let skip = self.words.len();
        self.emit(0);
        self.account();
        self.imm(0, self.ip);
        self.emit(RET);
        self.words[skip] = 0xb5000006 | (((self.words.len() - skip) as u32) << 5);
        Ok(true)
    }

    fn repeat_body(&mut self, movs: bool, width: u32, n: u32) {
        self.get(10, USER_FLAGS);
        let backwards = self.words.len();
        self.emit(0);
        if movs {
            self.get(VA, 6);
            self.checked_range::<true>(n as usize, false, 1);
            self.mov(A, PTR);
        }
        self.get(VA, 7);
        let retry = self.checked_range::<true>(n as usize, true, 1);
        self.words[backwards] = 0x3750000a | (((retry - backwards) as u32) << 5);
        // The next dispatch starts at REP itself and uses the full string implementation.
        // Commit no state until both spans, code writes and destructive overlaps are checked.
        self.rr(0xeb000000, 31, VA, STORE_END);
        self.repeat_if_lower(retry);
        if movs {
            self.rr(0xcb000000, B, PTR, A);
            self.emit(0xf10000df | (n << 10));
            self.repeat_if_lower(retry);
        } else {
            self.get(A, 0);
            self.emit(0x4e000ca0 | (width << 16));
        }
        let mut offset = 0;
        for (size, store) in [
            (16, 0x3d800000),
            (8, 0xfd000000),
            (4, 0xbd000000),
            (2, 0x7d000000),
            (1, 0x3d000000),
        ] {
            while offset + size <= n {
                let word = store | ((offset / size) << 10);
                if movs {
                    self.emit(word | (1 << 22) | (A << 5));
                }
                self.emit(word | (PTR << 5));
                offset += size;
            }
        }
        self.emit(0x91000186 | (n << 10));
        if movs {
            self.get(A, 6);
            self.emit(0x910000a5 | (n << 10));
            self.emit(0xa9031805);
        } else {
            self.put(7, B);
        }
        self.put(1, 31);
        self.imm(B, 1);
        self.emit(RET);
    }

    fn repeat_if_lower(&mut self, target: usize) {
        let delta = target.wrapping_sub(self.words.len()) as u32;
        self.emit(0x54000003 | ((delta & 0x7ffff) << 5));
    }
}

#[cfg(test)]
mod tests;
