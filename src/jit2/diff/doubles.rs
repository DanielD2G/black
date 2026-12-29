//! Code as a compiler writes it that does not optimize: every value has a slot
//! in the frame, doubles go through SSE2, and through ST(0) where a function
//! returns one, and RSP moves for every argument. Apart from the REX prefixes
//! the bytes mean the same in both sizes of program.
use super::generate::Random;

/// Bytes below RBP.
pub(in crate::jit2) const FRAME: u8 = 64;
/// From RDI to a valid x87 control word.
pub(in crate::jit2) const CONTROL: i8 = -120;

/// Base register and displacement.
type Place = (u8, i8);

#[derive(Default)]
struct Code {
    bytes: Vec<u8>,
    wide: bool,
    /// Values on the x87 stack, and how many it may hold.
    depth: u32,
    most: u32,
    /// Bytes below the frame.
    down: u8,
    leaf: bool,
    /// Where a rel32 lives, or an address, and the label it names.
    fixups: Vec<(usize, usize, bool)>,
    labels: Vec<usize>,
}

fn below(r: &mut Random, n: u64) -> usize {
    (r.next() % n) as usize
}

impl Code {
    fn put(&mut self, bytes: &[u8]) {
        self.bytes.extend(bytes);
    }

    /// On 64 bits in a 64-bit program.
    fn full(&mut self, bytes: &[u8]) {
        if self.wide {
            self.bytes.push(0x48);
        }
        self.put(bytes);
    }

    fn memory(&mut self, op: &[u8], reg: u8, (base, disp): Place) {
        self.put(op);
        self.bytes.push(0x40 | reg << 3 | base);
        if base == 4 {
            self.bytes.push(0x24);
        }
        self.bytes.push(disp as u8);
    }

    /// Where up to 10 bytes lie. Often the same as last time, and sometimes
    /// a part of it.
    fn place(&self, r: &mut Random) -> Place {
        let n = r.next();
        let k = (n >> 8) as i8 & 7;
        let odd = [0, 0, 0, 0, 0, 4, 4, 2][(n >> 16) as usize & 7];
        match n & 15 {
            0 | 1 if self.leaf => (5, if self.wide { 16 } else { 8 }),
            2 | 3 => (4, (k & 3) * 8 + odd),
            4 | 5 => (7, k * 8 + odd),
            _ => (5, odd - 8 * (2 + k % 5)),
        }
    }

    fn enter(&mut self) {
        self.bytes.push(0x55);
        self.full(&[0x89, 0xe5]);
        self.full(&[0x83, 0xec, FRAME]);
    }

    /// Moves RSP up again and leaves this many values on the x87 stack.
    fn settle(&mut self, r: &mut Random, depth: u32) {
        if self.down != 0 {
            self.full(&[0x83, 0xc4, self.down]);
            self.down = 0;
        }
        while self.depth > depth {
            let sum = self.depth > 1 && depth != 0 && r.next() & 1 != 0;
            self.put(if sum { &[0xde, 0xc1] } else { &[0xdd, 0xd8] });
            self.depth -= 1;
        }
        while self.depth < depth {
            self.put(&[0xd9, if r.next() & 1 != 0 { 0xe8 } else { 0xee }]);
            self.depth += 1;
        }
    }

    /// A conditional jump over one instruction or two.
    fn skip(&mut self, r: &mut Random) {
        let n = r.next();
        self.put(&[0x70 | n as u8 & 15, 0]);
        let start = self.bytes.len();
        let (x, y) = ((n >> 8) as u8 & 3, (n >> 10) as u8 & 3);
        match n >> 12 & 7 {
            0 if self.depth > 1 => self.put(&[0xd9, 0xc9]),
            1 if self.depth > 0 => self.put(&[0xd9, 0xe0]),
            2 | 3 if self.depth > 0 => {
                let (p, op) = (self.place(r), [0xdd, 0xd9][(n >> 16) as usize & 1]);
                self.memory(&[op], 3, p);
                self.memory(&[op], 0, p);
            }
            4 => {
                let p = self.place(r);
                self.memory(&[0xf2, 0x0f, 0x10 | (n >> 16) as u8 & 1], x, p);
            }
            5 => self.put(&[0x31, 0xc0]),
            _ => self.put(&[0xf2, 0x0f, 0x58, 0xc0 | x << 3 | y]),
        }
        self.bytes[start - 1] = (self.bytes.len() - start) as u8;
    }

    fn piece(&mut self, r: &mut Random) {
        let n = r.next();
        let k = (n >> 8) as usize & 0xfff;
        let (x, y) = ((n >> 20) as u8 & 3, (n >> 22) as u8 & 3);
        let (a, b) = (
            [0u8, 2, 3][(n >> 24) as usize % 3],
            [0u8, 2, 3][(n >> 32) as usize % 3],
        );
        let room = self.depth < self.most;
        let any = self.depth > 0;
        let two = self.depth > 1;
        let st = (n >> 40) as u32 % self.depth.max(1);
        let other = 1 + (n >> 40) as u32 % self.depth.saturating_sub(1).max(1);
        let (st, other) = (st as u8, other as u8);
        let word = if self.wide { 8 } else { 4 };
        let p = self.place(r);
        match n % 103 {
            0..=6 if room => {
                self.memory(&[[0xdd, 0xdd, 0xd9][k % 3]], 0, p);
                self.depth += 1;
            }
            7 | 8 if room => {
                let (op, reg) = [(0xdb, 0), (0xdf, 0), (0xdf, 5), (0xdb, 5)][k & 3];
                self.memory(&[op], reg, p);
                self.depth += 1;
            }
            9..=16 if any => {
                self.memory(&[[0xdd, 0xdd, 0xd9][k % 3]], 3, p);
                self.depth -= 1;
            }
            17..=20 if any => self.memory(&[[0xdd, 0xdd, 0xd9][k % 3]], 2, p),
            21..=30 if any => {
                // Stored and loaded again, now and then in another size.
                let op = [0xdd, 0xd9][k & 1];
                let pop = !room || k & 2 != 0;
                self.memory(&[op], 2 | u8::from(pop), p);
                self.memory(&[if k & 0x1c == 0 { op ^ 4 } else { op }], 0, p);
                self.depth += u32::from(!pop);
            }
            31..=35 if any => {
                self.memory(&[0xdd], 3, p);
                self.memory(&[0xf2, 0x0f, 0x10], x, p);
                self.depth -= 1;
            }
            36..=39 if room => {
                self.memory(&[0xf2, 0x0f, 0x11], x, p);
                self.memory(&[0xdd], 0, p);
                self.depth += 1;
            }
            40 | 41 if any => {
                self.memory(&[0xdd], 3, p);
                self.memory(&[0x8b], a, p);
                self.memory(&[0x8b], b, (p.0, p.1 + 4));
                self.depth -= 1;
            }
            42..=44 if any && self.down < 24 => {
                self.full(&[0x83, 0xec, 8]);
                self.put(&[0xdd, 0x1c, 0x24]);
                self.down += 8;
                self.depth -= 1;
            }
            45 | 46 if room && self.down >= 8 => {
                self.put(&[0xdd, 0x04, 0x24]);
                self.full(&[0x83, 0xc4, 8]);
                self.down -= 8;
                self.depth += 1;
            }
            47 if self.down >= 8 => {
                self.full(&[0x83, 0xc4, 8]);
                self.down -= 8;
            }
            48..=53 if any => {
                let reg = [0, 1, 4, 5, 6, 7, 2, 3][k >> 1 & 7];
                self.memory(&[[0xdc, 0xd8][k & 1]], reg, p);
                self.depth -= u32::from(reg == 3);
            }
            54..=59 if two => {
                self.put(&[0xde, 0xc0 | [0, 1, 4, 5, 6, 7][k % 6] << 3 | other]);
                self.depth -= 1;
            }
            60..=62 if any => {
                self.put(&[0xd8, 0xc0 | [0, 1, 4, 5, 6, 7][k % 6] << 3 | st]);
            }
            63..=66 if any => match k & 7 {
                0 => self.put(&[0xd9, 0xe0]),
                1 => self.put(&[0xd9, 0xe1]),
                2 => self.put(&[0xd9, 0xfa]),
                3 => self.put(&[0xd9, 0xfc]),
                4 | 5 => self.put(&[0xd9, 0xc8 | st]),
                6 if room => {
                    self.put(&[0xd9, 0xc0 | st]);
                    self.depth += 1;
                }
                _ if room => {
                    self.put(&[0xd9, [0xe8, 0xee, 0xeb, 0xec][k >> 3 & 3]]);
                    self.depth += 1;
                }
                _ => {}
            },
            67..=70 if two => {
                let (op, base, pop) = [
                    (0xdb, 0xf0, 0),
                    (0xdb, 0xe8, 0),
                    (0xdf, 0xf0, 1),
                    (0xdf, 0xe8, 1),
                ][k & 3];
                self.put(&[op, base | other]);
                self.depth -= pop;
                self.skip(r);
            }
            71..=76 => {
                let op = [0x58, 0x59, 0x5c, 0x5e][k & 3];
                self.put(&[0xf2, 0x0f, op, 0xc0 | x << 3 | y]);
            }
            77..=79 => {
                let op = [0x58, 0x59, 0x5c, 0x5e][k & 3];
                self.memory(&[[0xf2, 0xf2, 0xf3][(k >> 2) % 3], 0x0f, op], x, p);
            }
            80..=83 => {
                let prefix = [0xf2, 0xf2, 0xf2, 0xf3][k & 3];
                self.memory(&[prefix, 0x0f, 0x10 | (k >> 2) as u8 & 1], x, p);
            }
            84 => self.put(&[0xf2 | k as u8 & 1, 0x0f, 0x5a, 0xc0 | x << 3 | y]),
            85 => self.put(&[0xf2, 0x0f, 0x2a, 0xc0 | x << 3 | a]),
            86 => self.put(&[0xf2, 0x0f, 0x2c | k as u8 & 1, 0xc0 | a << 3 | x]),
            87 | 88 => {
                self.put(&[0x66, 0x0f, 0x2e | k as u8 & 1, 0xc0 | x << 3 | y]);
                self.skip(r);
            }
            89..=91 => self.memory(&[[0x8b, 0x89, 0x03, 0x3b, 0x01][k % 5]], a, p),
            92 => {
                self.memory(&[0xc7], 0, p);
                self.put(&(r.next() as u32).to_le_bytes());
            }
            93 if self.down >= word && k & 1 != 0 => {
                self.put(&[0x58 | a]);
                self.down -= word;
            }
            93 if self.down < 24 => {
                self.put(&[0x50 | a]);
                self.down += word;
            }
            94 => {
                let op = [0x01, 0x29, 0x31, 0x39, 0x85, 0x89][k % 6];
                self.put(&[op, 0xc0 | b << 3 | a]);
            }
            95 => {
                self.put(&[0x39, 0xc0 | b << 3 | a]);
                self.skip(r);
            }
            96 if any => {
                let (op, reg, pop) = [
                    (0xdb, 3, 1),
                    (0xdf, 7, 1),
                    (0xdb, 1, 1),
                    (0xdd, 1, 1),
                    (0xdf, 3, 1),
                    (0xdb, 2, 0),
                    (0xdf, 1, 1),
                ][k % 7];
                self.memory(&[op], reg, p);
                self.depth -= pop;
            }
            97 => match k & 3 {
                0 => self.memory(&[0xdd], 7, p), // fnstsw
                _ => self.put(&[0xdf, 0xe0]),
            },
            98 => match k & 3 {
                0 => self.memory(&[0xd9], 7, p), // fnstcw
                1 => {
                    self.memory(&[0xd9], 7, p);
                    self.memory(&[0xd9], 5, (7, CONTROL));
                    self.memory(&[0xd9], 5, p);
                }
                _ => self.memory(&[0xd9], 5, (7, CONTROL)),
            },
            99..=101 if two => {
                // Values from before meet in another precision.
                self.memory(&[0xd9], 5, (7, CONTROL));
                let op = [0, 1, 4, 5, 6, 7][k % 6] << 3 | other;
                self.put(&[[0xde, 0xd8, 0xdc][(k >> 4) % 3], 0xc0 | op]);
                self.depth -= u32::from((k >> 4).is_multiple_of(3));
            }
            _ if any => {
                self.memory(&[0xdb], 7, p);
                self.memory(&[0xdb], 5, p);
            }
            _ => self.memory(&[0x8d], a, p),
        }
    }

    fn target(&mut self, op: &[u8], label: usize, address: bool) {
        self.put(op);
        self.fixups.push((self.bytes.len(), label, address));
        self.put(&[0; 4]);
    }

    /// Doubles go on the stack and one comes back in ST(0), or nothing does.
    fn call(&mut self, r: &mut Random, label: usize, result: bool, most: u32) {
        self.settle(r, self.depth.min(most));
        for _ in 0..below(r, 3) {
            let n = r.next();
            match n % 3 {
                0 if self.depth > 0 => {
                    self.full(&[0x83, 0xec, 8]);
                    self.put(&[0xdd, 0x1c, 0x24]);
                    self.depth -= 1;
                }
                1 => {
                    self.put(&[0x50]);
                    if !self.wide {
                        self.put(&[0x52]);
                    }
                }
                _ => {
                    self.full(&[0x83, 0xec, 8]);
                    self.put(&[0xf2, 0x0f, 0x11, 0x04 | (n >> 8) as u8 & 0x18, 0x24]);
                }
            }
            self.down += 8;
        }
        if below(r, 3) != 0 {
            self.target(&[0xe8], label, false);
        } else if self.wide {
            self.target(&[0x48, 0x8d, 0x05], label, false); // lea rax,[rip+leaf]
            self.put(&[0xff, 0xd0]);
        } else {
            self.target(&[0xb8], label, true); // mov eax,leaf
            self.put(&[0xff, 0xd0]);
        }
        let depth = self.depth;
        self.settle(r, depth);
        // PF and AF do not survive a call or a return.
        self.put(&[0x85, 0xc0]);
        if result {
            self.depth += 1;
            let p = self.place(r);
            let n = r.next();
            if n & 3 != 0 {
                self.memory(&[0xdd], 3, p);
                self.depth -= 1;
            }
            match n & 3 {
                1 => self.memory(&[0xf2, 0x0f, 0x10], (n >> 8) as u8 & 3, p),
                2 => {
                    self.memory(&[0xdd], 0, p);
                    self.depth += 1;
                }
                _ => {}
            }
        }
    }

    /// One function, with `inner` as the one it may call.
    fn function(&mut self, r: &mut Random, result: bool, inner: Option<(usize, bool)>) {
        self.labels.push(self.bytes.len());
        let depth = u32::from(result);
        if below(r, 4) == 0 {
            // Too small for a frame.
            self.put(&[0x85, 0xd2]);
            if result {
                let at = if self.wide { 8 } else { 4 };
                self.memory(&[0xdd], 0, (4, at));
                match below(r, 4) {
                    0 => self.put(&[0xd9, 0xfa]),
                    1 => self.memory(&[0xdc], 1, (4, at)),
                    2 => self.put(&[0xd9, 0xe1]),
                    _ => {}
                }
            }
            self.put(&[0xc3]);
            return;
        }
        self.enter();
        self.put(&[0x85, 0xd2]);
        (self.depth, self.most, self.down, self.leaf) = (0, 4, 0, true);
        for _ in 0..below(r, 7) {
            self.piece(r);
        }
        if let Some((label, result)) = inner
            && below(r, 3) == 0
        {
            self.call(r, label, result, 1);
            for _ in 0..below(r, 4) {
                self.piece(r);
            }
        }
        while self.depth != depth {
            let (p, op) = (self.place(r), [0xdd, 0xd9][below(r, 2)]);
            let up = self.depth < depth;
            self.memory(&[op], if up { 0 } else { 3 }, p);
            self.depth = self.depth.wrapping_add_signed(if up { 1 } else { -1 });
        }
        if r.next() & 1 != 0 {
            self.full(&[0x89, 0xec]);
            self.put(&[0x5d]);
        } else {
            self.put(&[0xc9]);
        }
        self.put(&[0xc3]);
        self.leaf = false;
    }

    /// The bytes, for a program that starts at `base`.
    fn finish(mut self, base: u64) -> Vec<u8> {
        for (at, label, address) in self.fixups {
            let to = self.labels[label] as i64;
            let value = to
                + if address {
                    base as i64
                } else {
                    -(at as i64 + 4)
                };
            self.bytes[at..at + 4].copy_from_slice(&(value as u32).to_le_bytes());
        }
        self.bytes
    }
}

/// A whole program: blocks that jump to each other, and functions. RSI counts
/// down on every way back. What it leaves in EAX are the flags.
pub(in crate::jit2) fn program(seed: u64, wide: bool, base: u64) -> Vec<u8> {
    let r = &mut Random(seed);
    let mut c = Code {
        wide,
        ..Code::default()
    };
    let blocks = 2 + below(r, 6);
    let leaves = below(r, 4);
    let end = blocks + leaves;
    let level = below(r, 3) as u32;
    let results: Vec<_> = (0..leaves).map(|_| below(r, 4) != 0).collect();
    // Only blocks which count down may be the target of a way back.
    let heads: Vec<_> = (0..blocks).map(|_| below(r, 3) != 0).collect();
    let legal = |target: usize, from: usize| {
        if target < blocks && (target > from || heads[target]) {
            target
        } else {
            end
        }
    };
    c.enter();
    // Only a double sometimes has to round. Nobody reads that it did.
    c.put(&[0xd9, 0xeb, 0xd9, 0xe8, 0xde, 0xc1, 0xdd, 0xd8]); // fldpi; fld1; faddp; fstp st(0)
    c.settle(r, level);
    for (n, &head) in heads.iter().enumerate() {
        c.labels.push(c.bytes.len());
        c.most = 6;
        if head {
            c.put(&[0x83, 0xee, 1]);
            c.target(&[0x0f, 0x88], end, false);
        }
        for _ in 0..below(r, 7) {
            c.piece(r);
        }
        if leaves != 0 && r.next() & 1 != 0 {
            let leaf = below(r, leaves as u64);
            c.call(r, blocks + leaf, results[leaf], 2);
            for _ in 0..below(r, 5) {
                c.piece(r);
            }
        }
        for _ in 0..below(r, 3) {
            c.settle(r, level);
            let k = r.next();
            match k % 3 {
                0 if level > 1 => c.put(&[0xdb, 0xe9]), // fucomi st,st(1)
                1 => c.put(&[0x66, 0x0f, 0x2e, 0xc0 | (k >> 8) as u8 & 0x1b]), // ucomisd
                _ => c.put(&[0x39, 0xc0 | [0, 2, 3][(k >> 8) as usize % 3] << 3 | 2]),
            }
            // A loop on the block itself is the most common one.
            let to = if below(r, 3) == 0 {
                n
            } else {
                below(r, blocks as u64)
            };
            c.target(&[0x0f, 0x80 | (k >> 16) as u8 & 15], legal(to, n), false);
            for _ in 0..below(r, 3) {
                c.piece(r);
            }
        }
        c.settle(r, level);
        if below(r, 3) == 0 {
            let to = legal(below(r, blocks as u64), n);
            c.target(&[0xe9], to, false);
        } else if n + 1 == blocks {
            c.target(&[0xe9], end, false);
        }
    }
    for n in 0..leaves {
        let inner = (n == 0 && leaves > 1).then(|| (blocks + 1, results[1]));
        c.function(r, results[n], inner);
    }
    c.labels.push(c.bytes.len());
    // leave; pushf; pop rax; push rdx; pop rdx; ret
    c.put(&[0xc9, 0x9c, 0x58, 0x52, 0x5a, 0xc3]);
    c.finish(base)
}

/// One path that ends after its last byte, with this many values on the x87
/// stack before it. RCX is there for a loop.
pub(in crate::jit2) fn path(seed: u64, wide: bool, depth: u32, repeat: bool, base: u64) -> Vec<u8> {
    let r = &mut Random(seed);
    let mut c = Code {
        wide,
        depth,
        most: 7,
        ..Code::default()
    };
    for _ in 0..1 + below(r, if repeat { 6 } else { 14 }) {
        c.piece(r);
    }
    if repeat {
        c.settle(r, depth);
        c.put(&[0xff, 0xc9]); // dec ecx
        let back = -(c.bytes.len() as i64 + 6);
        c.put(&[0x0f, 0x85]);
        c.put(&(back as u32).to_le_bytes());
    } else if below(r, 3) != 0 {
        let result = below(r, 4) != 0;
        c.call(r, 0, result, 2);
        for _ in 0..below(r, 8) {
            c.piece(r);
        }
        c.target(&[0xe9], 1, false);
        c.function(r, result, None);
        c.labels.push(c.bytes.len());
    }
    c.finish(base)
}
