//! Whole random programs: blocks of integer work ending in every mix of
//! conditional, unconditional, call and loop edges. Each one runs without
//! tier two and in every tier-two mode, which must agree on all state.
use super::*;
use crate::{
    jit2::{SHIPPED, flags::demand::PRUNE, order::PRESUME, trace::SHUFFLE},
    vm::Vm,
};

const FUEL: u8 = 15;
const REGS: [u8; 13] = [0, 1, 2, 3, 6, 7, 8, 9, 10, 11, 12, 13, 14];

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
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
    fn stack(&mut self, op: u8, reg: u8, slot: u8) {
        self.bytes.extend([
            0x48 | (reg >> 3) << 2,
            op,
            0x44 | (reg & 7) << 3,
            0x24,
            0u8.wrapping_sub(16 + slot * 8),
        ]);
    }
}

fn work(r: &mut Random, c: &mut Code) {
    let (wide, a, b) = (r.next() & 1 != 0, r.reg(), r.reg());
    let imm = r.next() as u8;
    let cc = r.next() as u8 & 15;
    match r.below(12) {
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
        _ => c.rr(&[0x0f, 0xb6], false, a, b),      // movzx a,b8
    }
}

fn program(r: &mut Random) -> Vec<u8> {
    let blocks = 2 + r.below(6);
    let leaves = r.below(3);
    let end = blocks + leaves;
    // Only blocks which spend fuel may be the target of a backward edge.
    let heads: Vec<bool> = (0..blocks).map(|_| r.below(3) != 0).collect();
    let mut c = Code::default();
    let mut starts = vec![];
    let legal = |target: usize, from: usize| {
        if target < blocks && (target > from || heads[target]) {
            target
        } else {
            end
        }
    };
    for n in 0..end {
        starts.push(c.bytes.len());
        if heads.get(n) == Some(&true) {
            c.ri(5, true, FUEL, 1);
            c.jump(&[0x0f, 0x88], end);
        }
        // PF and AF do not survive a call or return. No compiler reads them
        // there, so set them afresh on both sides.
        if n >= blocks {
            c.rr(&[0x85], true, r.reg(), r.reg());
        }
        for _ in 0..r.below(5) {
            work(r, &mut c);
        }
        if n >= blocks {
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
            c.jump(&[0xe8], leaf);
            c.rr(&[0x85], true, r.reg(), r.reg());
        }
        // Zero to three conditionals, mostly on the same flags.
        for _ in 0..r.below(4) {
            if r.below(3) != 0 {
                let (op, a, b) = (r.below(3), r.reg(), r.reg());
                match op {
                    0 => c.rr(&[0x39], r.next() & 1 != 0, a, b),
                    1 => c.rr(&[0x85], r.next() & 1 != 0, a, b),
                    _ => c.ri(7, r.next() & 1 != 0, a, r.next() as u8 & 3),
                }
            }
            let cc = 0x80 | r.next() as u8 & 15;
            // Loops onto the block itself are the common case in games.
            let target = if r.below(3) == 0 { n } else { r.below(blocks) };
            c.jump(&[0x0f, cc], legal(target, n));
        }
        if r.below(3) == 0 {
            let target = r.below(blocks);
            c.jump(&[0xe9], legal(target, n));
        } else if n + 1 == blocks {
            c.jump(&[0xe9], end);
        }
    }
    starts.push(c.bytes.len());
    c.bytes.extend([0x9c, 0x5d, 0xc3]); // pushfq; pop rbp; ret
    for (at, block) in c.fixups {
        let offset = starts[block] as i32 - (at as i32 + 4);
        c.bytes[at..at + 4].copy_from_slice(&offset.to_le_bytes());
    }
    c.bytes
}

/// No tier two, then bounded, coarse (parallel guests) and free running.
fn modes(code: &[u8], threshold: u64) -> [Vm<'static>; 4] {
    [0, 1, 2, 3].map(|mode| {
        let mut v = crate::tests::vm(code);
        v.tier2 = (mode != 0).then(|| Box::new(Flow::new(threshold)));
        v.limit = if mode == 3 { u64::MAX } else { 1_000_000 };
        if mode == 2 {
            v.pretend_threads();
        }
        v
    })
}

#[test]
fn differential_random_programs_agree_in_every_mode() {
    let count = std::env::var("BLACK_FUZZ_PROGRAMS").map_or(1500, |n| n.parse().unwrap());
    let base = std::env::var("BLACK_FUZZ_SEED").map_or(0, |n| n.parse().unwrap());
    for seed in base..base + count {
        let mut r = Random(seed);
        let code = program(&mut r);
        if code.len() > 512 {
            continue;
        }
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
            let results = vms.each_mut().map(|v| {
                for reg in REGS {
                    v.cpu.gpr[reg as usize] = regs[reg as usize];
                }
                v.cpu.gpr[usize::from(FUEL)] = fuel;
                v.cpu.set_flags(flags);
                let result = v.run().map_err(|e| e.to_string());
                // AF is undefined after logic; nothing here reads it.
                v.cpu.gpr[5] &= !0x10;
                (result, v.cpu.gpr, v.ip)
            });
            for (mode, got) in results.iter().enumerate().skip(1) {
                assert_eq!(
                    results[0], *got,
                    "seed={seed} round={round} mode={mode} threshold={threshold} code={code:02x?}"
                );
            }
        }
    }
    SHUFFLE.set(None);
    SHIPPED.set(false);
    PRUNE.set(false);
    PRESUME.set(false);
}
