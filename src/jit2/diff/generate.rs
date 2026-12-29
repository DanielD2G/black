use super::{Cpu, Decoder, Program, compile, entry, exits};
use iced_x86::{DecoderOptions, InstructionInfoFactory, Mnemonic as M, OpAccess, Register as R};

pub(super) struct Random(pub u64);

/// Whether the bytes of `p`, made for 64 bits, keep to its data in 32, where a
/// REX prefix is an INC or DEC. Tier two has to take all of them.
pub(super) fn fits(p: &Program) -> bool {
    let mut factory = InstructionInfoFactory::new();
    let mut count = 0;
    for i in Decoder::with_ip(64, &p.bytes, entry(), DecoderOptions::NONE) {
        if i.mnemonic() == M::Int3 {
            continue;
        }
        count += 1;
        let info = factory.info(&i);
        let kept = |r: R| match r.full_register() {
            R::RSI | R::RDI => true,
            R::RSP => match i.mnemonic() {
                M::Push | M::Pop | M::Lea => false,
                M::Add | M::Sub => !(8..=32).contains(&i.immediate8to32()),
                _ => true,
            },
            _ => false,
        };
        let moves = |access| !matches!(access, OpAccess::Read | OpAccess::CondRead);
        if i.is_invalid()
            || (info.used_registers().iter()).any(|r| kept(r.register()) && moves(r.access()))
            || (info.used_memory().iter())
                .any(|m| !matches!(m.base().full_register(), R::RDI | R::RSP))
        {
            return false;
        }
    }
    let region = compile(entry(), |ip| p.fetch(ip), |_, _| p.taken);
    region.is_some_and(|e| e.count == count)
}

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
        if crate::wow::enabled() {
            // No 32-bit instruction leaves anything above.
            cpu.gpr = cpu.gpr.map(|r| r & 0xffff_ffff);
        }
        cpu
    }

    pub fn program(&mut self) -> Program {
        let taken = self.next() & 1 != 0;
        let mut bytes = Vec::new();
        let n = 4 + self.next() % 21;
        let family = self.next() % 7;
        let mut depth = 0;
        for _ in 0..n {
            match family {
                0 => self.integer_op(&mut bytes),
                1 => self.vector_op(&mut bytes),
                4 => self.branches(&mut bytes, taken),
                5 => match self.next() % 8 {
                    0 => self.integer_op(&mut bytes),
                    1 => self.branches(&mut bytes, taken),
                    _ => self.stack_op(&mut bytes, &mut depth),
                },
                6 => match self.next() % 8 {
                    0 => self.vector_op(&mut bytes),
                    1 => self.stack_op(&mut bytes, &mut depth),
                    2..=4 => self.scalar_op(&mut bytes),
                    _ => self.comparison(&mut bytes, taken),
                },
                _ => match self.next() % 10 {
                    0..=3 => self.integer_op(&mut bytes),
                    4..=5 => self.vector_op(&mut bytes),
                    6..=8 => self.memory_op(&mut bytes),
                    _ => {
                        bytes.extend([0x48, 0x39, 0xc8]);
                        Self::leave(&mut bytes, taken, self.next() as u8 & 15);
                    }
                },
            }
        }
        Program { bytes, taken }
    }

    /// Taken paths skip a cold INT3. Fall-through paths branch out of the
    /// program on a cold condition.
    fn leave(b: &mut Vec<u8>, taken: bool, cc: u8) {
        if taken {
            b.extend([0x70 | cc, 1, 0xcc]);
        } else {
            b.extend([0x0f, 0x80 | cc, 0, 16, 0, 0]);
        }
    }

    /// Anything that sets flags, and branches on those that have a meaning.
    fn branches(&mut self, b: &mut Vec<u8>, taken: bool) {
        let list = exits::PRODUCERS;
        let producer = list[self.next() as usize % list.len()];
        // Nobody knows what comes before.
        let undefined = exits::undefined(producer, !0);
        b.extend(producer);
        for _ in 0..1 + self.next() % 2 {
            if self.next() & 7 == 0 {
                b.extend([0x89, 0xc2 | (self.next() as u8 & 1) << 3]); // mov edx,eax or ecx
            }
            let cc = self.next() as u8 & 15;
            if exits::reads(cc) & undefined == 0 {
                Self::leave(b, taken, cc);
            }
        }
    }

    /// Doubles which may be equal or NaN, and one or two branches on them.
    fn comparison(&mut self, b: &mut Vec<u8>, taken: bool) {
        let (x, y) = (self.next() as u8 & 3, self.next() as u8 & 3);
        match self.next() % 4 {
            0 => b.extend([0x66, 0x0f, 0x76, 0xc0 | (x * 9)]), // pcmpeqd x,x
            1 => b.extend([0x0f, 0x57, 0xc0 | (x * 9)]),       // xorps x,x
            _ => {}
        }
        if self.next() & 3 == 0 {
            b.push(0x66);
        }
        b.extend([0x0f, 0x2e | self.next() as u8 & 1]);
        if self.next() & 3 == 0 {
            b.extend([0x47 | x << 3, self.next() as u8 & 0x78]); // [rdi+n]
        } else {
            b.extend([0xc0 | x << 3 | y]);
        }
        let copy = self.next() & 3 == 0;
        if copy {
            b.extend([0x89, 0xda]); // mov edx,ebx
        }
        if self.next() & 3 != 0 {
            // Right behind a comparison a trace stays where nothing is NaN.
            let ordered = if copy { self.next() & 1 != 0 } else { taken };
            Self::leave(b, taken, 10 | u8::from(ordered));
        }
        Self::leave(b, taken, [2, 3, 4, 5, 6, 7][self.next() as usize % 6]);
    }

    /// Scalar floats, also from and to memory.
    fn scalar_op(&mut self, b: &mut Vec<u8>) {
        let (x, r) = (self.next() as u8 & 3, self.next() as u8 & 3);
        b.push(self.pick(&[0xf2, 0xf2, 0xf3]));
        match self.next() % 4 {
            0 => b.extend([0x0f, self.pick(&[0x10, 0x11]), 0x47 | x << 3, r << 3]),
            1 => b.extend([0x0f, 0x2a, 0xc0 | x << 3 | r]), // cvtsi2sd x,r
            2 => b.extend([
                0x0f,
                self.pick(&[0x58, 0x59, 0x5c, 0x5a]),
                0x47 | x << 3,
                r << 3,
            ]),
            _ => b.extend([
                0x0f,
                self.pick(&[0x10, 0x58, 0x59, 0x5c, 0x5e, 0x51]),
                0xc0 | x << 3 | r,
            ]),
        }
    }

    /// Pushes, pops, slots and adjustments. `depth` is how far RSP is below its
    /// first value, which keeps all of them in the upper half of the memory.
    fn stack_op(&mut self, b: &mut Vec<u8>, depth: &mut i32) {
        let r = self.pick(&[0, 1, 2, 3]);
        let slot = 8 * (self.next() as u8 % 12);
        let by = 8 * (1 + self.next() as u8 % 4);
        let down = *depth <= 0 || *depth < 128 && self.next() & 1 != 0;
        let moved = match self.next() % 10 {
            0 | 1 => {
                b.push(if down { 0x50 } else { 0x58 } | r); // push or pop
                8
            }
            2 => {
                b.extend([0x48, 0x83, if down { 0xec } else { 0xc4 }, by]); // sub or add
                by
            }
            3 => {
                let to = if down { by.wrapping_neg() } else { by };
                b.extend([0x48, 0x8d, 0x64, 0x24, to]); // lea rsp,[rsp+n]
                by
            }
            n => {
                let at = [0x44 | r << 3, 0x24, slot];
                match n {
                    4 => b.extend([0x48, 0x89]), // mov [rsp+n],r
                    5 => b.push(0x8b),
                    6 => b.push(self.pick(&[0x01, 0x03, 0x2b, 0x33])),
                    7 => b.extend([0xf2, 0x0f, 0x10 | by >> 3 & 1]), // movsd
                    8 => b.extend([0x48, 0x8d]),                     // lea r,[rsp+n]
                    _ => b.extend([0x83, 0x7c, 0x24, slot, by >> 3 & 1]), // cmp dword [rsp+n],m
                }
                if n < 9 {
                    b.extend(at);
                }
                0
            }
        };
        *depth += if down { 1 } else { -1 } * i32::from(moved);
    }

    pub(super) fn integer_op(&mut self, b: &mut Vec<u8>) {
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
        match self.next() % 15 {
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
            // mov ecx,imm; shift r,cl
            13 => {
                b.extend([0xb9, imm, 0, 0, 0, rex, 0xd3]);
                b.push(0xc0 | self.pick(&[0, 1, 4, 5, 7]) << 3 | r & 7);
            }
            _ => b.extend([rex, 0x85, rm, reverse, 0x0f, 0x40 | imm & 15, reversed_rm]),
        }
    }

    pub(super) fn memory_op(&mut self, b: &mut Vec<u8>) {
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

    pub(super) fn vector_op(&mut self, b: &mut Vec<u8>) {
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
