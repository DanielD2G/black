//! Whole random programs: blocks of integer work ending in every mix of
//! conditional, unconditional, call and loop edges. Each one runs without
//! tier two and in every tier-two mode, which must agree on all state. Some
//! also work on numbers that stay on the x87 stack between blocks.
use super::*;
use crate::{
    jit2::{
        SHIPPED,
        flags::{demand::PRUNE, exits::SEEN},
        order::{self, PRESUME},
        stack::lag::RUNS,
        trace::SHUFFLE,
    },
    vm::Vm,
};

pub(super) const FUEL: u8 = 15;
pub(super) const REGS: [u8; 13] = [0, 1, 2, 3, 6, 7, 8, 9, 10, 11, 12, 13, 14];

pub(super) struct Random(pub(super) u64);

impl Random {
    pub(super) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    pub(super) fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn reg(&mut self) -> u8 {
        REGS[self.below(REGS.len())]
    }
}

#[derive(Default)]
struct Code {
    bytes: Vec<u8>,
    /// Where a rel32 lives and which block it names.
    fixups: Vec<(usize, usize)>,
}

impl Code {
    /// OP r/m, reg with an optional 0F prefix.
    fn rr(&mut self, op: &[u8], wide: bool, reg: u8, rm: u8) {
        self.bytes
            .push(0x40 | u8::from(wide) << 3 | (reg >> 3) << 2 | rm >> 3);
        self.bytes.extend(op);
        self.bytes.push(0xc0 | (reg & 7) << 3 | rm & 7);
    }
    /// Group 1 with imm8.
    fn ri(&mut self, group: u8, wide: bool, rm: u8, value: u8) {
        self.rr(&[0x83], wide, group, rm);
        self.bytes.push(value);
    }
    fn jump(&mut self, op: &[u8], block: usize) {
        self.bytes.extend(op);
        self.fixups.push((self.bytes.len(), block));
        self.bytes.extend([0; 4]);
    }
    /// PUSH, something, and POP into another register.
    fn pushed(&mut self, a: u8, f: impl FnOnce(&mut Self), b: u8) {
        self.bytes.extend([0x40 | a >> 3, 0x50 | a & 7]);
        f(self);
        self.bytes.extend([0x40 | b >> 3, 0x58 | b & 7]);
    }
    /// OP reg, [rsp+disp]
    fn slot(&mut self, op: u8, reg: u8, disp: u8) {
        self.bytes.extend([
            0x48 | (reg >> 3) << 2,
            op,
            0x44 | (reg & 7) << 3,
            0x24,
            disp,
        ]);
    }
    fn stack(&mut self, op: u8, reg: u8, slot: u8) {
        self.slot(op, reg, 0u8.wrapping_sub(16 + slot * 8));
    }
}

fn work(r: &mut Random, c: &mut Code) {
    let (wide, a, b) = (r.next() & 1 != 0, r.reg(), r.reg());
    let imm = r.next() as u8;
    let cc = r.next() as u8 & 15;
    match r.below(18) {
        0 => c.rr(&[0x01], wide, a, b),             // add
        1 => c.rr(&[0x29], wide, a, b),             // sub
        2 => c.rr(&[0x31], wide, a, b),             // xor
        3 => c.rr(&[0x89], wide, a, b),             // mov
        4 => c.ri(imm & 7, wide, b, imm >> 2),      // group 1
        5 => c.rr(&[0x0f, 0x40 | cc], wide, a, b),  // cmovcc
        6 => c.rr(&[0x0f, 0x90 | cc], false, 0, b), // setcc
        7 => c.rr(&[0xff], wide, imm & 1, b),       // inc/dec
        8 => c.rr(&[0x39], wide, a, b),             // cmp
        9 => c.stack(0x89, a, imm & 3),             // mov [rsp-n],a
        10 => c.stack(0x8b, a, imm & 3),            // mov a,[rsp-n]
        11 => c.rr(&[0x0f, 0xb6], false, a, b),     // movzx a,b8
        12 => c.pushed(a, |c| c.rr(&[0x31], wide, a, b), b),
        13 => c.pushed(a, |c| c.pushed(b, |c| c.stack(0x89, a, imm & 3), a), b),
        14 => c.pushed(a, |_| {}, b),
        15 => {
            c.bytes.extend([0x48, 0x83, 0xec, 24]); // sub rsp,24
            c.slot(0x89, a, imm & 8);
            c.pushed(b, |c| c.slot(0x8b, b, 8 + (imm & 8)), a);
            c.bytes.extend([0x48, 0x83, 0xc4, 24]); // add rsp,24
        }
        16 => {
            // push a; sub rsp,n; add rsp,n+8
            c.bytes.extend([0x40 | a >> 3, 0x50 | a & 7]);
            c.ri(5, true, 4, imm & 0x18);
            c.ri(0, true, 4, (imm & 0x18) + 8);
        }
        _ => {
            // push a; lea rsp,[rsp+8]
            c.bytes.extend([0x40 | a >> 3, 0x50 | a & 7]);
            c.bytes.extend([0x48, 0x8d, 0x64, 0x24, 8]);
        }
    }
}

/// What compilers put in front of a branch besides CMP and TEST of registers.
fn decision(r: &mut Random, c: &mut Code) {
    let (wide, a, b) = (r.next() & 1 != 0, r.reg(), r.reg());
    let imm = r.next() as u8;
    let bit = 1 << (imm & 7);
    let slot = 0xf0 - (imm & 3) * 8;
    if r.below(2) == 0 {
        return rarer(r, c);
    }
    match r.below(12) {
        0 => c.rr(&[0x84], false, a, a), // test r8,r8
        1 => c.rr(&[0x38], false, a, b), // cmp r8,r8
        2 => {
            c.rr(&[0xf6], false, 0, a); // test r8,imm
            c.bytes.push(if wide { bit } else { imm });
        }
        3 => {
            c.rr(&[0x80], false, 7, a); // cmp r8,imm
            c.bytes.push(imm & 3);
        }
        4 => c.ri(4, wide, a, imm & 15),      // and
        5 => c.rr(&[0x09], wide, a, b),       // or
        6 => c.rr(&[0x01], wide, a, b),       // add
        7 => c.ri(5, wide, a, imm & 3),       // sub
        8 => c.rr(&[0xff], wide, imm & 1, a), // inc/dec
        9 => c.stack(0x39, a, imm & 3),       // cmp [rsp-n],a
        10 => c.stack(0x3b, a, imm & 3),      // cmp a,[rsp-n]
        _ => {
            c.bytes.extend([0x80 | u8::from(wide), 0x7c, 0x24, slot]);
            c.bytes
                .extend([imm & 1, 0, 0, 0][..if wide { 4 } else { 1 }].iter());
        }
    }
}

/// Other widths and operands, results in a register or in memory, and
/// operations which take a copy or a shift with them.
fn rarer(r: &mut Random, c: &mut Code) {
    let (wide, a, b) = (r.next() & 1 != 0, r.reg(), r.reg());
    let (imm, bit) = (r.next() as u8, r.below(32));
    let slot = 0xf0 - (imm & 3) * 8;
    // AH to BH need an instruction without REX.
    let (low, high) = (a & 3, 4 | b & 3);
    match r.below(18) {
        0 => c
            .bytes
            .extend([0xf6, 0xc0 | high, if wide { 1 << (bit & 7) } else { imm }]),
        1 => c.bytes.extend([0x80, 0xf8 | high, imm & 3]),
        2 => c
            .bytes
            .extend([[0x38, 0x3a, 0x84][r.below(3)], 0xc0 | low << 3 | high]),
        3 => c.bytes.extend([0x84, 0xc0 | (high * 9)]),
        4 => {
            c.bytes.push(0x66);
            c.rr(&[[0x39, 0x85][r.below(2)]], false, a, [a, b][r.below(2)]);
        }
        5 => {
            c.bytes.push(0x66);
            c.ri(7, false, a, imm & 3);
        }
        6 => {
            // test r,imm32 of one bit
            c.rr(&[0xf7], wide, 0, a);
            c.bytes.extend((1u32 << bit).to_le_bytes());
        }
        7 => {
            c.bytes.extend([0xf6, 0x44, 0x24, slot]);
            c.bytes.push(if wide { 1 << (bit & 7) } else { imm });
        }
        8 => {
            c.bytes.extend([0xf7, 0x44, 0x24, slot]);
            c.bytes.extend((1u32 << bit).to_le_bytes());
        }
        9 => c.bytes.extend([0x66, 0x83, 0x7c, 0x24, slot, imm & 3]),
        10 => c.stack([0x03, 0x2b, 0x23, 0x0b, 0x33, 0x85][r.below(6)], a, imm & 3),
        11 => c.stack([0x01, 0x29, 0x21, 0x09, 0x31][r.below(5)], a, imm & 3),
        12 => {
            c.rr(&[0x89], wide, a, b);
            c.ri([0, 1, 4, 5, 6][r.below(5)], wide, b, imm & 7);
        }
        13 => {
            // shl, then an operation that can take it as its operand
            c.rr(&[0xc1], wide, 4, b);
            c.bytes.push(imm & 31);
            c.rr(&[[0x01, 0x09, 0x31, 0x21, 0x29][r.below(5)]], wide, b, a);
        }
        14 => {
            // lea b,[rax+n], then a step
            c.bytes.extend([0x48, 0x8d, 0x40 | (b & 3) << 3, imm & 15]);
            c.rr(&[0xff], true, imm >> 7, b & 3);
        }
        15 => c.rr(&[[0x31, 0x29, 0x30, 0x28][r.below(4)]], wide, a, a),
        16 => c.rr(&[[0x11, 0x19][r.below(2)]], wide, a, b),
        _ => c.rr(&[0xf7], wide, 3, a), // neg
    }
}

/// Looks at the flags that the block before this one left.
fn reader(r: &mut Random, c: &mut Code) {
    let (wide, a, b) = (r.next() & 1 != 0, r.reg(), r.reg());
    let cc = r.next() as u8 & 15;
    match r.below(4) {
        0 | 1 => c.rr(&[0x0f, 0x90 | cc], false, 0, a), // setcc
        2 => c.rr(&[0x0f, 0x40 | cc], wide, a, b),      // cmovcc
        _ => c.rr(&[[0x11, 0x19][r.below(2)]], wide, a, b), // adc or sbb
    }
}

/// One lane: an integer, zero or NaN.
fn float(r: &mut Random, c: &mut Code, x: u8) {
    match r.below(4) {
        0 => c.bytes.extend([0x66, 0x0f, 0x76, 0xc0 | (x * 9)]), // pcmpeqd x,x
        1 => c.bytes.extend([0x0f, 0x57, 0xc0 | (x * 9)]),       // xorps x,x
        _ => {
            c.bytes.push(0xf2);
            c.rr(&[0x0f, 0x2a], r.next() & 1 != 0, x, r.reg()); // cvtsi2sd x,r
        }
    }
}

/// x87 code. What it leaves on its stack has to get past the exits.
fn stacked(r: &mut Random, c: &mut Code) {
    let slot = 0xf0 - r.below(4) as u8 * 8;
    match r.below(6) {
        0 | 1 => c.bytes.extend([0xdb, 0x44, 0x24, slot]), // fild dword [rsp-n]
        2 | 3 => c.bytes.extend([0xdb, 0x5c, 0x24, slot]), // fistp dword [rsp-n]
        4 => c
            .bytes
            .extend([[0xd8, 0xc1], [0xd8, 0xc9], [0xd9, 0xe0]][r.below(3)]), // fadd, fmul, fchs
        _ => c.bytes.extend([0xd9, [0xe8, 0xee, 0xc9][r.below(3)]]), // fld1, fldz, fxch
    }
}

/// A comparison of floats, usually with its test for NaN ahead of the branch.
fn floats(r: &mut Random, c: &mut Code, cc: u8, target: usize) {
    float(r, c, 0);
    float(r, c, 1);
    let op = 0x2e | r.next() as u8 & 1;
    if r.below(4) == 0 {
        c.bytes
            .extend([0x66, 0x0f, op, 0x44, 0x24, 0xf0 - r.below(4) as u8 * 8]);
    } else {
        c.bytes.extend([0x66, 0x0f, op, 0xc1]); // (u)comisd
    }
    if r.below(4) == 0 {
        c.rr(&[0x89], false, r.reg(), r.reg());
    }
    let parity = 0x7a | r.next() as u8 & 1;
    match r.below(4) {
        0 => (),
        1 => c.bytes.extend([parity, 0]),
        _ => {
            c.bytes.extend([parity, 3]);
            let a = r.reg();
            c.rr(&[0x31], false, a, a);
        }
    }
    c.jump(&[0x0f, cc], target);
}

/// Numbers on the x87 stack where a block starts. TOP is 8 less this.
const DEPTH: usize = 2;

/// Go on with this many numbers.
fn level(r: &mut Random, c: &mut Code, depth: &mut usize, wanted: usize) {
    while *depth > wanted {
        *depth -= 1;
        match r.below(3) {
            0 => c.bytes.extend([0xdd, 0xd8]),             // fstp st
            1 => c.bytes.extend([0xdd, 0x5c, 0x24, 0xf0]), // fstp qword [rsp-16]
            _ => c.bytes.extend([0xd9, 0x5c, 0x24, 0xe8]), // fstp dword [rsp-24]
        }
    }
    while *depth < wanted {
        *depth += 1;
        c.bytes.extend([0xdf, 0x6c, 0x24, 0xf0]); // fild qword [rsp-16]
    }
}

/// Something with the numbers on the x87 stack.
fn number(r: &mut Random, c: &mut Code, depth: &mut usize) {
    let wanted = (*depth).clamp(2, 6);
    level(r, c, depth, wanted);
    let (n, st) = (r.next(), r.below(*depth) as u8);
    let one_of = |bytes: &[u8]| bytes[n as usize % bytes.len()];
    // The slots of `work`, or a place that nothing else uses.
    let slot = 0u8.wrapping_sub(16 + 8 * r.below(4) as u8);
    let near = |op: u8, group: u8| vec![op, 0x44 | group << 3, 0x24, slot];
    let far = |op: u8, group: u8| vec![op, 0x84 | group << 3, 0x24, 0, 0xff, 0xff, 0xff];
    let (bytes, change) = match r.below(28) {
        0 | 1 => (near(0xdd, 0), 1),                       // fld qword
        2 => (near(0xd9, 0), 1),                           // fld dword
        3 => (near(one_of(&[0xdb, 0xdf]), 0), 1),          // fild
        4 => (vec![0xd9, 0xc0 | st], 1),                   // fld st(i)
        5 => (vec![0xd9, 0xe8 + n as u8 % 7], 1),          // fld1 to fldz
        6 | 7 => (near(0xdd, 3), -1),                      // fstp qword
        8 => (near(0xd9, 3), -1),                          // fstp dword
        9 => (near(0xdb, 7), -1),                          // fstp tbyte
        10 => (near(one_of(&[0xdd, 0xd9]), 2), 0),         // fst
        11 => (vec![0xde, 0xc1 | n as u8 & 0x28], -1),     // faddp, fsubp...
        12 => (vec![0xd8, 0xc0 | n as u8 & 0x28 | st], 0), // fadd, fsub...
        13 => (vec![0xdc, 0xc8 | st], 0),                  // fmul st(i),st
        14 => (near(one_of(&[0xd8, 0xdc, 0xda]), 1), 0),   // fmul, fimul
        15 => (vec![0xd9, 0xc8 | st], 0),                  // fxch
        16 => (vec![0xd9, one_of(&[0xe0, 0xe1, 0xfa, 0xfc, 0xfe])], 0), // fchs to fsin
        17 => (vec![0xdf, 0xe8 | st], -1),                 // fucomip
        // fcom st(i); fnstsw ax; and eax,0x7f00
        18 => (vec![0xd8, 0xd0 | st, 0xdf, 0xe0, 0x25, 0, 0x7f, 0, 0], 0),
        19 => (vec![0xd9, 0xf4], 1), // fxtract
        20 => (vec![0xdb, 0xe2], 0), // fnclex
        21 => (far(0xd9, 6), 0),     // fnstenv
        // fnsave; frstor. Only tier one has them.
        22 => ([far(0xdd, 6), far(0xdd, 4)].concat(), 0),
        // SSE code rounds as MXCSR says: cvtsi2sd xmm0,ecx; cvtsi2sd xmm1,eax;
        // divsd xmm0,xmm1; movq rdx,xmm0
        23..=25 => {
            let mut bytes = vec![0xf2, 0x0f, 0x2a, 0xc1, 0xf2, 0x0f, 0x2a, 0xc8];
            bytes.extend([0xf2, 0x0f, 0x5e, 0xc1, 0x66, 0x48, 0x0f, 0x7e, 0xc2]);
            (bytes, 0)
        }
        // stmxcsr [rsp-8]; xor dword [rsp-8],n; ldmxcsr [rsp-8]
        26 => {
            let mut bytes = vec![0x0f, 0xae, 0x5c, 0x24, 0xf8, 0x81, 0x74, 0x24, 0xf8];
            bytes.extend([
                0x40 * (n as u8 >> 7),
                one_of(&[0x20, 0x40, 0x60, 0x80]),
                0,
                0,
            ]);
            bytes.extend([0x0f, 0xae, 0x54, 0x24, 0xf8]);
            (bytes, 0)
        }
        _ => {
            let top = (8 - *depth) as u8;
            let mut bytes = vec![0x0f, 0x7e, 0xc1 | top << 3]; // movd ecx,mm(top)
            bytes.extend([0x0f, 0x6e, 0xc0, 0x0f, 0xfe, 0xc0]); // movd mm0,eax; paddd mm0,mm0
            bytes.extend([0x0f, 0x7e, 0xc0, 0x0f, 0x77]); // movd eax,mm0; emms
            bytes.extend([0xd9, 0xe8, 0xd9, 0xeb]); // fld1; fldpi
            *depth = 0;
            (bytes, 2)
        }
    };
    c.bytes.extend(bytes);
    *depth = depth.wrapping_add_signed(change);
}

pub(super) fn program(r: &mut Random, numbers: bool) -> Vec<u8> {
    let blocks = 2 + r.below(6);
    let leaves = r.below(3);
    let x87 = !numbers && r.below(5) == 0;
    let end = blocks + leaves;
    // Only blocks which spend fuel may be the target of a backward edge.
    let heads: Vec<bool> = (0..blocks).map(|_| r.below(3) != 0).collect();
    let mut c = Code::default();
    let mut starts = vec![];
    let mut depth = 0;
    let base = if numbers { DEPTH } else { 0 };
    level(r, &mut c, &mut depth, base);
    let stack = |r: &mut Random, c: &mut Code, depth: &mut usize, wanted: usize| {
        for _ in 0..if numbers { r.below(6) } else { 0 } {
            if r.below(4) == 0 {
                work(r, c);
            } else {
                number(r, c, depth);
            }
        }
        level(r, c, depth, wanted);
    };
    let legal = |target: usize, from: usize| {
        if target < blocks && (target > from || heads[target]) {
            target
        } else {
            end
        }
    };
    for n in 0..end {
        starts.push(c.bytes.len());
        if n < blocks && r.below(3) == 0 {
            reader(r, &mut c);
        }
        if heads.get(n) == Some(&true) {
            c.ri(5, true, FUEL, 1);
            c.jump(&[0x0f, 0x88], end);
        }
        // PF and AF do not survive a call or return. No compiler reads them
        // there, so set them afresh on both sides.
        if n >= blocks {
            c.rr(&[0x85], true, r.reg(), r.reg());
        }
        if x87 && r.below(3) == 0 {
            // emms keeps the precision of a double, fninit does not.
            c.bytes
                .extend([[0x0f, 0x77], [0xdb, 0xe3]][usize::from(r.below(4) == 0)]);
        }
        for _ in 0..r.below(5) {
            if x87 && r.next() & 1 != 0 {
                stacked(r, &mut c);
            } else {
                work(r, &mut c);
            }
        }
        // A leaf returns a number.
        let result = usize::from(numbers && n >= blocks);
        stack(r, &mut c, &mut depth, base + result);
        if n >= blocks {
            depth = base;
            if r.next() & 1 != 0 {
                // A conditional skips one increment.
                c.bytes.extend([0x70 | r.next() as u8 & 15, 3]);
                c.rr(&[0xff], true, 0, r.reg());
            }
            c.bytes.push(0xc3);
            continue;
        }
        if leaves != 0 && r.below(3) == 0 {
            let leaf = blocks + r.below(leaves);
            if r.next() & 1 != 0 {
                c.jump(&[0xe8], leaf);
            } else {
                // The same call through a register: lea r11,[rip+leaf]; call r11
                c.jump(&[0x4c, 0x8d, 0x1d], leaf);
                c.bytes.extend([0x41, 0xff, 0xd3]);
            }
            c.rr(&[0x85], true, r.reg(), r.reg());
            depth += usize::from(numbers);
            stack(r, &mut c, &mut depth, base);
        }
        // Zero to three conditionals, mostly on the same flags.
        for _ in 0..r.below(4) {
            // Most branches ask for zero.
            let cc = 0x80 | [r.next() as u8 & 15, 4, 5][r.below(3)];
            // Loops onto the block itself are the common case in games.
            let target = if r.below(3) == 0 { n } else { r.below(blocks) };
            let target = legal(target, n);
            let kind = r.below(6);
            if kind == 0 {
                floats(r, &mut c, cc, target);
                continue;
            } else if r.below(16) == 0 {
                // bt a,n; jc or jnc over the exit. Only CF has a meaning
                // on both ways, so they start with an ADC or SBB.
                c.rr(&[0x0f, 0xba], r.next() & 1 != 0, 4, r.reg());
                c.bytes.push(r.next() as u8);
                c.bytes.extend([0x72 | cc & 1, 8]);
                c.rr(&[0x11], r.next() & 1 != 0, r.reg(), r.reg());
                c.jump(&[0xe9], target);
                c.rr(&[0x19], r.next() & 1 != 0, r.reg(), r.reg());
                continue;
            }
            if x87 && r.next() & 1 != 0 {
                stacked(r, &mut c);
            }
            if kind < 3 {
                decision(r, &mut c);
            } else if r.below(3) != 0 {
                let (op, a, b) = (r.below(3), r.reg(), r.reg());
                match op {
                    0 => c.rr(&[0x39], r.next() & 1 != 0, a, b),
                    1 => c.rr(&[0x85], r.next() & 1 != 0, a, b),
                    _ => c.ri(7, r.next() & 1 != 0, a, r.next() as u8 & 3),
                }
            }
            c.jump(&[0x0f, cc], target);
            if numbers && r.below(3) == 0 {
                stack(r, &mut c, &mut depth, base);
            }
        }
        if r.below(3) == 0 {
            let target = r.below(blocks);
            c.jump(&[0xe9], legal(target, n));
        } else if n + 1 == blocks {
            c.jump(&[0xe9], end);
        }
    }
    starts.push(c.bytes.len());
    if numbers && r.below(4) == 0 {
        c.bytes.extend([0x8b, 0x04, 0x25, 0, 0, 0, 0]); // mov eax,[0]
    }
    c.bytes.extend([0x9c, 0x5d, 0xc3]); // pushfq; pop rbp; ret
    for (at, block) in c.fixups {
        let offset = starts[block] as i32 - (at as i32 + 4);
        c.bytes[at..at + 4].copy_from_slice(&offset.to_le_bytes());
    }
    c.bytes
}

/// No tier two, then bounded, coarse (parallel guests), free running and in
/// slices of a few blocks. The last two are bounded and free running for a
/// guest that really runs in parallel.
fn modes(code: &[u8], threshold: u64) -> [Vm<'static>; 7] {
    [0, 1, 2, 3, 4, 5, 6].map(|mode| {
        let mut v = crate::tests::vm(code);
        v.tier2 = (mode != 0).then(|| Box::new(Flow::new(threshold)));
        v.limit = if mode == 3 || mode == 6 {
            u64::MAX
        } else {
            1_000_000
        };
        if mode == 2 || mode > 4 {
            v.pretend_threads();
        }
        if mode > 4 {
            // Nothing is known about the stack of such a guest.
            v.image.mem.on_code_write = Some(std::rc::Rc::new(|| {}));
        }
        v
    })
}

#[test]
fn differential_random_programs_agree_in_every_mode() {
    agree(false);
}

#[test]
fn differential_random_programs_agree_on_the_x87_stack() {
    agree(true);
}

fn agree(numbers: bool) {
    let count = std::env::var("BLACK_FUZZ_PROGRAMS").map_or(1500, |n| n.parse().unwrap());
    let base = std::env::var("BLACK_FUZZ_SEED").map_or(0, |n| n.parse().unwrap());
    SEEN.set(Default::default());
    // Runs of stack operations that each mode has compiled.
    let mut runs = [0; 7];
    let mut done = [0; 2];
    for seed in base..base + count {
        let mut r = Random(seed);
        let code = program(&mut r, numbers);
        let threshold = [0, 0, 2, 8][r.below(4)];
        // Other thresholds compile on a pool, with real predictions.
        let shipped = threshold == 0;
        SHUFFLE.set(shipped.then(|| r.next()));
        SHIPPED.set(shipped);
        PRUNE.set(shipped && r.next() & 3 != 0);
        PRESUME.set(shipped && r.next() & 3 != 0);
        let mut vms = modes(&code, threshold);
        for round in 0..3 {
            let small = r.next() & 1 != 0;
            let regs: [u64; 16] =
                std::array::from_fn(|_| if small { r.next() & 3 } else { r.next() });
            let flags = r.next() & 0x8d5;
            let fuel = 1 + r.next() % 200;
            let slices = r.next();
            // Doubles as games compute them, then the other precisions.
            let control = [0x27f, 0x27f, 0x37f, 0x07f, 0xa7f][if numbers { r.below(5) } else { 0 }];
            let mut mode = 0;
            let results = vms.each_mut().map(|v| {
                let before = RUNS.get();
                for reg in REGS {
                    v.cpu.gpr[reg as usize] = regs[reg as usize];
                }
                v.cpu.gpr[usize::from(FUEL)] = fuel;
                v.cpu.ymm = Default::default();
                v.cpu.x87 = Default::default();
                v.cpu.x87_control = control;
                v.cpu.set_flags(flags);
                if mode == 4 {
                    v.limit = v.blocks + 1;
                }
                let mut result = v.run();
                let mut slices = Random(slices);
                while mode == 4 && result == Err("dispatch limit".into()) {
                    result = v.run_on(1 + slices.next() % 6);
                }
                // AF is undefined after logic; nothing here reads it.
                v.cpu.gpr[5] &= !0x10;
                runs[mode] += RUNS.get() - before;
                mode += 1;
                let mut x87 = v.cpu.x87.occupied();
                // Precision: a double may have to round first.
                x87.status &= !32;
                let unit = (x87, v.cpu.x87_control);
                (result, v.cpu.gpr, v.ip, v.cpu.ymm, unit)
            });
            done[usize::from(results[0].0.is_ok())] += 1;
            for (mode, got) in results.iter().enumerate().skip(1) {
                assert_eq!(
                    results[0], *got,
                    "seed={seed} round={round} mode={mode} threshold={threshold} code={code:02x?}"
                );
            }
            if results[0].0.is_err() {
                // It cannot run again after a fault.
                break;
            }
        }
    }
    println!("exits without and with flags to build: {:?}", SEEN.get());
    // Every way to leave comes up, also with flags to build on it.
    if !numbers && count >= 1500 {
        assert!(SEEN.get()[..5].iter().flatten().all(|&n| n > 20));
    }
    SHUFFLE.set(None);
    SHIPPED.set(false);
    PRUNE.set(false);
    PRESUME.set(false);
    if order::features() & 3 == 3 {
        // Only guests that really run in parallel get them.
        assert!(runs[5..].iter().all(|&n| n >= count / 2), "{runs:?}");
    }
    println!("ends with a fault and without: {done:?}");
}
