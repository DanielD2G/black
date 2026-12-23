use super::*;

impl Emit {
    fn string_access(&mut self, word: u32) {
        if self.tso && diagnostic_fences() {
            self.access(word);
        } else {
            self.faulting(word);
        }
    }

    // Full 128-byte chunks, bounded to two guest pages so that probing both
    // endpoints before the loop suffices. A standalone REP is handled by Vm.
    fn bulk_repeat(&mut self, i: &Instruction) -> bool {
        if self.count == 0 || !matches!(i.mnemonic(), M::Movsb | M::Stosb) {
            return false;
        }
        let movs = i.mnemonic() == M::Movsb;
        self.get(8, 1);
        self.emit(0xd1000509); // sub x9,x8,#1
        self.emit(0xf13ffd3f); // cmp x9,#4095
        let large = self.words.len();
        self.emit(0);
        self.emit(0xf240191f); // tst x8,#127
        let partial = self.words.len();
        self.emit(0);
        self.get(10, USER_FLAGS);
        let backwards = self.words.len();
        self.emit(0);
        let first = self.faults.len();
        if movs {
            self.get(VA, 6);
            self.probe(1, false);
            self.mov(A, PTR);
            self.string_access(0x386968bf); // ldrb wzr,[x5,x9]
        }
        self.get(VA, 7);
        self.probe(1, true);
        self.emit(0x8b0901ae); // add x14,x13,x9
        self.string_access(0x085f7dcf);
        self.string_access(0x08107dcf);
        self.emit(0x35ffffd0);
        let overlap = if movs {
            // Load and store one pair at a time. Only forward distances
            // 1..31 can feed new bytes back into that same pair, even for
            // shared mappings at different addresses (same page offsets).
            self.emit(0xcb0501a6);
            self.emit(0x92402cc6);
            self.emit(0xd10004c6);
            self.emit(0xf1007cdf);
            self.emit(0);
            Some(self.words.len() - 1)
        } else {
            self.get(A, 0);
            self.emit(0x4e010ca0); // dup v0.16b,w5
            None
        };
        let ready = self.words.len();
        self.emit(0);
        let retry = self.words.len();
        self.retry_at(first, retry);
        for (at, op) in [
            (large, 0x54000008),
            (partial, 0x54000001),
            (backwards, 0x3750000a),
        ] {
            self.words[at] = op | ((retry - at) as u32) << 5;
        }
        if let Some(at) = overlap {
            self.words[at] = 0x54000003 | ((retry - at) as u32) << 5;
        }
        self.account();
        self.imm(0, self.ip);
        self.emit(RET);
        let start = self.words.len();
        self.words[ready] = 0x14000000 | (start - ready) as u32;
        for pair in 0..4 {
            if movs {
                self.string_access(0xad4004a0 | pair << 16); // ldp q0,q1,[x5,#offset]
                self.string_access(0xad0005a0 | pair << 16); // stp q0,q1,[x13,#offset]
            } else {
                self.string_access(0xad0001a0 | pair << 16); // stp q0,q0,[x13,#offset]
            }
        }
        if movs {
            self.emit(0x910200a5);
        }
        self.emit(0x910201ad);
        self.emit(0xf1020108); // subs x8,x8,#128
        self.emit(0x54000001 | ((start.wrapping_sub(self.words.len()) as u32 & 0x7ffff) << 5));
        if movs {
            self.rr(0xcb000000, A, A, JIT_BASE);
            self.put(6, A);
        }
        self.rr(0xcb000000, PTR, PTR, JIT_BASE);
        self.put(7, PTR);
        self.put(1, 31);
        self.wrote = false;
        true
    }

    pub(super) fn short_repeat(&mut self, i: &Instruction, previous: &[u8]) -> bool {
        if !(i.has_rep_prefix() || i.has_repne_prefix()) || i.segment_prefix() != R::None {
            return false;
        }
        // MOV ECX, imm32 must be the entire preceding instruction of this very block.
        let [0xb9, a, b, c, d] = previous else {
            return self.bulk_repeat(i);
        };
        let width = i.memory_size().size() as u32;
        let n = u32::from_le_bytes([*a, *b, *c, *d]) as u64 * width as u64;
        if !(1..=64).contains(&n) {
            return n >= 128 && n.is_multiple_of(128) && n <= 4096 && self.bulk_repeat(i);
        }
        let n = n as u32;
        let movs = i.op1_kind() == Op::MemorySegRSI;
        // The normal dispatcher handles backwards copies, destructive overlaps
        // and endpoint faults with RCX/RSI/RDI still at the original REP.
        self.get(10, USER_FLAGS);
        let backwards = self.words.len();
        self.emit(0);
        let first = self.faults.len();
        if movs {
            self.get(VA, 6);
            self.probe(n as usize, false);
            self.mov(A, PTR);
        }
        self.get(VA, 7);
        self.probe(n as usize, true);
        let overlap = if movs {
            self.rr(0xcb000000, B, PTR, A);
            // Two disjoint VAs can alias a shared section. Only the low
            // page offset is invariant across all views of that section.
            self.emit(0x92402cc6); // and x6, x6, #4095
            self.emit(0xf10000df | (n << 10));
            self.emit(0);
            Some(self.words.len() - 1)
        } else {
            self.get(A, 0);
            self.emit(0x4e000ca0 | (width << 16));
            None
        };
        let ready = self.words.len();
        self.emit(0);
        let retry = self.words.len();
        self.retry_at(first, retry);
        self.words[backwards] = 0x3750000a | (((retry - backwards) as u32) << 5);
        if let Some(at) = overlap {
            self.words[at] = 0x54000003 | (((retry - at) as u32) << 5);
        }
        self.account();
        self.imm(0, self.ip);
        self.emit(RET);
        self.words[ready] = 0x14000000 | (self.words.len() - ready) as u32;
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
                    self.string_access(word | (1 << 22) | (A << 5));
                }
                self.string_access(word | (PTR << 5));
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
        self.wrote = false;
        true
    }
}

#[cfg(test)]
mod tests;
