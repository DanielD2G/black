use super::{Cpu, Program};

pub(super) struct Random(pub u64);

impl Random {
    // SplitMix64, fixed independently of Rust's library and hash seeds.
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn pick(&mut self, options: &[u8]) -> u8 {
        options[self.next() as usize % options.len()]
    }

    fn integer(&mut self) -> u64 {
        let v = self.next();
        match v & 7 {
            0 => 0,
            1 => u64::MAX,
            2 => (1u64 << self.pick(&[7, 15, 31, 63])) - (v >> 3 & 1),
            _ => v.rotate_left(24),
        }
    }

    pub fn state(&mut self, memory: &mut [u8]) -> Cpu {
        for chunk in memory.as_chunks_mut::<8>().0 {
            chunk.copy_from_slice(&self.next().to_le_bytes());
        }
        let mut cpu = Cpu {
            gpr: std::array::from_fn(|_| self.integer()),
            ymm: std::array::from_fn(|_| std::array::from_fn(|_| self.next())),
            remaining: 1,
            mxcsr: 0x1f80,
            x87_control: 0x27f,
            ..Cpu::default()
        };
        cpu.set_flags(self.next());
        // The widest operand is 16 bytes. Even with signed disp8 and a
        // scaled index, [RDI + 8*RSI + disp8] stays in 128..582. Balanced
        // PUSH/POP and [RSP+32] use the separate stack range 760..808.
        cpu.gpr[4] = 768;
        cpu.gpr[6] = self.next() & 15;
        cpu.gpr[7] = 256 + (self.next() & 63);
        cpu
    }

    pub fn program(&mut self) -> Program {
        let taken = self.next() & 1 != 0;
        let mut bytes = Vec::new();
        let n = 4 + self.next() % 21;
        let family = self.next() % 4;
        for _ in 0..n {
            match family {
                0 => self.integer_op(&mut bytes),
                1 => self.vector_op(&mut bytes),
                _ => match self.next() % 10 {
                    0..=3 => self.integer_op(&mut bytes),
                    4..=5 => self.vector_op(&mut bytes),
                    6..=8 => self.memory_op(&mut bytes),
                    _ => {
                        bytes.extend([0x48, 0x39, 0xc8, 0x70 | self.next() as u8 & 15]);
                        // Taken paths skip a cold INT3. Fall-through paths
                        // branch out of the trace on a cold condition.
                        if taken {
                            bytes.extend([1, 0xcc]);
                        } else {
                            bytes.push(127);
                        }
                    }
                },
            }
        }
        Program { bytes, taken }
    }

    fn integer_op(&mut self, b: &mut Vec<u8>) {
        // Never write RSP, RSI or RDI. A REX prefix allows all of R8..R15.
        let r = self.pick(&[0, 1, 2, 3, 5, 8, 9, 10, 11, 12, 13, 14, 15]);
        let s = self.next() as u8 & 15;
        let rm = 0xc0 | (s & 7) << 3 | r & 7;
        let width = 0x40 | self.next() as u8 & 8;
        let rex = width | (s & 8) >> 1 | r >> 3;
        // MOVZX/SX, IMUL and CMOV put the destination in ModRM.reg.
        let reverse = width | (r & 8) >> 1 | s >> 3;
        let reversed_rm = 0xc0 | (r & 7) << 3 | s & 7;
        let imm = self.next() as u8;
        match self.next() % 14 {
            0..=4 => b.extend([
                rex,
                self.pick(&[0x89, 0x01, 0x29, 0x31, 0x21, 0x09, 0x11, 0x19, 0x39, 0x85]),
                rm,
            ]),
            5 => b.extend([rex, 0x83, rm, imm]),
            6 => b.extend([
                rex,
                0xc1,
                0xc0 | self.pick(&[4, 5, 7]) << 3 | r & 7,
                imm & 31,
            ]),
            7 => b.extend([rex, 0xff, 0xc0 | imm & 8 | r & 7]),
            8 => {
                b.extend([0x40 | r >> 3, 0xb8 | r & 7]);
                b.extend((self.integer() as u32).to_le_bytes());
            }
            9 => b.extend([self.pick(&[0x88, 0x00, 0x28, 0x30]), rm]),
            10 => b.extend([0x66, self.pick(&[0x89, 0x01, 0x29]), rm & !4]),
            11 => b.extend([
                reverse,
                0x0f,
                self.pick(&[0xb6, 0xbe, 0xbf, 0xaf]),
                reversed_rm,
            ]),
            12 => b.extend([rex, 0x39, rm, 0x0f, 0x90 | imm & 15, 0xc0 | r & 7]),
            _ => b.extend([rex, 0x85, rm, reverse, 0x0f, 0x40 | imm & 15, reversed_rm]),
        }
    }

    fn memory_op(&mut self, b: &mut Vec<u8>) {
        let reg = (self.next() as u8 & 3) << 3;
        let disp = self.next() as u8;
        match self.next() % 6 {
            0 => b.extend([
                0x48,
                0x89,
                0x44 | reg,
                0x24,
                0x20,
                0x48,
                0x8b,
                0x54,
                0x24,
                0x20,
            ]),
            1 => b.extend([0x50 | reg >> 3, 0x58 | self.next() as u8 & 3]),
            2 => b.extend([0x48, self.pick(&[0x8d, 0x8b, 0x89]), 0x44 | reg, 0xf7, disp]), // [rdi+rsi*8+disp8]
            3 => b.extend([0x0f, self.pick(&[0x10, 0x11]), 0x47 | reg, disp]),
            _ => b.extend([
                self.pick(&[0x40, 0x48]),
                self.pick(&[0x8b, 0x89, 0x01, 0x03, 0x31, 0x33]),
                0x47 | reg,
                disp,
            ]),
        }
    }

    fn vector_op(&mut self, b: &mut Vec<u8>) {
        let (prefix, op) = match self.next() % 6 {
            0 => (0, self.pick(&[0x28, 0x54, 0x56, 0x57, 0xc6])),
            1 => (0, self.pick(&[0x58, 0x59, 0x5c, 0x5d, 0x5f])),
            2 => (0xf3, self.pick(&[0x10, 0x58, 0x59, 0x5b])),
            3 => (0xf2, self.pick(&[0x10, 0x58, 0x59])),
            _ => (
                0x66,
                self.pick(&[0x5b, 0x61, 0x62, 0x6b, 0x70, 0xdb, 0xeb, 0xef, 0xfa, 0xfe]),
            ),
        };
        if prefix != 0 {
            b.push(prefix);
        }
        b.extend([
            0x40 | self.next() as u8 & 5,
            0x0f,
            op,
            0xc0 | self.next() as u8 & 63,
        ]);
        if matches!(op, 0xc6 | 0x70) {
            b.push(self.next() as u8);
        }
    }
}
