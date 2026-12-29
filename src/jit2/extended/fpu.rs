//! The x87 stack of a region. TOP and the tags are followed while emitting, so
//! a register of the stack is an ARM register with a double and FXCH, FLD ST(i)
//! and pops cost nothing. `State` in `Cpu` is brought up to date before every
//! exit. A fault does it from a `Map` instead, so stores need no write-back.
//!
//! Only the number on top stays out of `State`, as the double it is: a function
//! returns one there, and the next region stores it. See `retire` and `take`.
//!
//! Whatever a double cannot do exactly (80-bit constants, denormals, results
//! out of range, other precisions) runs in arm::x87::region, reached from the
//! slow paths behind the last exit, and comes back. Only an exception the guest
//! unmasked or a stack fault leaves to tier one.
use super::*;
use crate::arm::x87::{State, region as unit};
use crate::jit2::ir::Node;
use unit::{Fast, Map, Round, request};

const BASE: usize = offset_of!(Cpu, x87);
const STATUS: u32 = ((BASE + offset_of!(State, status)) / 2) as u32;
const USED: u32 = (BASE + offset_of!(State, used)) as u32;
const STACK: i64 = (BASE + offset_of!(State, stack)) as i64;
const OPCODE: u32 = ((BASE + offset_of!(State, opcode)) / 2) as u32;
const IP: u32 = ((BASE + offset_of!(State, ip)) / 8) as u32;
const OPERAND: u32 = ((BASE + offset_of!(State, operand)) / 8) as u32;
const CONTROL: u32 = offset_of!(Cpu, x87_control) as u32;
const KEY: u32 = ((offset_of!(Cpu, x87_fast) + offset_of!(Fast, key)) / 8) as u32;
const NATIVE: u32 = ((offset_of!(Cpu, x87_fast) + offset_of!(Fast, native)) / 4) as u32;
const FOREIGN: u32 = ((offset_of!(Cpu, x87_fast) + offset_of!(Fast, foreign)) / 4) as u32;
const GATE: u32 = ((offset_of!(Cpu, x87_fast) + offset_of!(Fast, gate)) / 4) as u32;
const LATE: u32 = ((offset_of!(Cpu, x87_fast) + offset_of!(Fast, late)) / 8) as u32;
const VALUE: u32 = ((offset_of!(Cpu, x87_fast) + offset_of!(Fast, value)) / 8) as u32;
const BOXES: i64 = (offset_of!(Cpu, x87_fast) + offset_of!(Fast, boxes)) as i64;
const _: () = assert!(KEY < 4096 && GATE < 4096 && FOREIGN < 4096);
/// Words of a region after which it ends at the next x87 instruction.
const LIMIT: usize = 5000;
/// Instructions of an unrolled loop.
const LONGEST: usize = 112;

// Zero words of the branches to a slow path.
const B: u32 = 0x1400_0000;
const VS: u32 = 0x5400_0006;
fn cbz(r: u32) -> u32 {
    0xb400_0000 | r
}
fn cbnz(r: u32) -> u32 {
    0xb500_0000 | r
}
fn tbz(r: u32, bit: u32) -> u32 {
    0x3600_0000 | (bit & 32) << 26 | (bit & 31) << 19 | r
}
fn tbnz(r: u32, bit: u32) -> u32 {
    tbz(r, bit) | 1 << 24
}
fn ubfx(d: u32, s: u32, start: u32, width: u32) -> u32 {
    0xd3400000 | start << 16 | (start + width - 1) << 10 | s << 5 | d
}
fn bfi(d: u32, s: u32, start: u32, width: u32) -> u32 {
    0xb3400000 | ((64 - start) & 63) << 16 | (width - 1) << 10 | s << 5 | d
}
fn lsl(d: u32, s: u32, n: u32) -> u32 {
    0xd3400000 | (64 - n) << 16 | (63 - n) << 10 | s << 5 | d
}
fn lsr(d: u32, s: u32, n: u32) -> u32 {
    ubfx(d, s, n, 64 - n)
}
// Bit 62 tells whether the double in `s` is far from both ends of its range:
// an exponent from 0x200 to 0x5ff.
fn window(d: u32, s: u32) -> u32 {
    0xca000400 | s << 16 | s << 5 | d
}
fn bits(x: u32, v: u32) -> u32 {
    0x9e660000 | v << 5 | x
}
fn from_bits(v: u32, x: u32) -> u32 {
    0x9e670000 | x << 5 | v
}
// A logical instruction with `width` ones from bit `start`.
fn ones(op: u32, d: u32, s: u32, start: u32, width: u32) -> u32 {
    op | 1 << 22 | ((64 - start) & 63) << 16 | (width - 1) << 10 | s << 5 | d
}
fn half(r: u32, load: bool, at: u32) -> u32 {
    0x79000380 | u32::from(load) << 22 | at << 10 | r
}
fn word(r: u32, at: u32) -> u32 {
    0xb9400380 | at << 10 | r
}

const AND: u32 = 0x9200_0000;
const ORR: u32 = 0xb200_0000;
const EOR: u32 = 0xd200_0000;

const FADD: u32 = 0x1e602800;
const FSUB: u32 = 0x1e603800;
const FMUL: u32 = 0x1e600800;
const FDIV: u32 = 0x1e601800;
const FSQRT: u32 = 0x1e61c000;
const FNMSUB: u32 = 0x1f608000;
const FACGT: u32 = 0x7ee0ec00;

/// How C1 follows from registers that still hold the operands.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// ARM operation with its operands in order.
    Op(u32, u32, u32, u32),
    Single(u32),
    Double(u32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Rounded {
    #[default]
    Status,
    Zero,
    Bit(u32),
    Of(u32, Way),
}

#[derive(Clone, Copy, Debug)]
enum To {
    Hot(usize),
    Slow(usize),
    Exit(usize),
}

/// An exit taken while `State` is behind. It writes back out of the way.
#[derive(Clone, Debug)]
struct Deferred {
    stack: Stack,
    /// Runs first, while the scratch registers still have their values.
    late: Vec<u32>,
    kind: ExitKind,
    completed: usize,
    ip: u64,
}

#[derive(Clone, Default, Debug)]
pub(in crate::jit2) struct Stack {
    /// `State` was checked for this run of instructions.
    open: bool,
    /// How far TOP moved from the one in `State`, which slots count from.
    top: u32,
    regs: [u32; 8],
    /// Which of the boxes `shorten` fills each register may refer to.
    boxes: [u32; 16],
    /// Registers that may hold a double even if `gate` asks for a box, and the
    /// ones among them that no store of 32 bits rounds. Whatever the unit
    /// computes is boxed, so an operation with one other operand is safe.
    loose: u32,
    short: u32,
    dirty: u8,
    /// Tags: known at all, now, and in `State`, or not known there.
    known: u8,
    used: u8,
    base: u8,
    unsure: u8,
    round: Rounded,
    /// Nothing looked yet at the result of the operation in `round`.
    unchecked: bool,
    /// FPCR and `gate` follow the control word.
    mode: bool,
    /// The control word masks every exception.
    masked: bool,
    /// `State` lacks no late number.
    settled: bool,
    /// Nothing in this region uses vectors except x87 code.
    pub(in crate::jit2) alone: bool,
    /// Vector instructions that are part of it.
    pub(in crate::jit2) vectors: usize,
    /// FPSR started without a precision exception, and may hold one now.
    clean: bool,
    inexact: bool,
    last: Option<(u16, u64)>,
    /// Registers of the current instruction.
    busy: u32,
    /// What the load at this address reads, if it is the next instruction.
    stored: Option<(u64, u32)>,
    /// Write back before every other instruction. Some of them branch.
    pub(in crate::jit2) careful: bool,
    leaked: bool,
    /// Where another instruction starts while `State` is behind.
    mark: Option<usize>,
    bail: Option<(usize, [u64; 3], usize)>,
    slow: Vec<u32>,
    starts: Vec<usize>,
    links: Vec<(bool, usize, To)>,
    exits: Vec<Deferred>,
}

/// What an instruction asks of the stack, in ST(i) before it runs.
#[derive(Default)]
struct Shape {
    need: u8,
    read: u8,
    push: bool,
    pop: u32,
    write: u8,
    free: u8,
    turn: u32,
}

fn st(r: R) -> u32 {
    if r.is_st() { r.number() as u32 } else { 0 }
}

pub(in crate::jit2) fn supports(i: &Instruction) -> bool {
    shape(i).is_some()
}

fn shape(i: &Instruction) -> Option<Shape> {
    let memory = i.op0_kind() == Op::Memory;
    let size = if memory { i.memory_size().size() } else { 0 };
    let dst = st(i.op0_register());
    let other = dst | st(i.op1_register());
    let one = |need: u8| Shape {
        need,
        read: need,
        write: 1,
        ..Shape::default()
    };
    let both = 1 | 1 << other;
    Some(match i.mnemonic() {
        M::Fld | M::Fild if memory && matches!(size, 2 | 4 | 8 | 10) => Shape {
            push: true,
            ..Shape::default()
        },
        M::Fld if !memory => Shape {
            push: true,
            write: 0,
            ..one(1 << other)
        },
        M::Fld1 | M::Fldz | M::Fldpi | M::Fldl2t | M::Fldl2e | M::Fldln2 | M::Fldlg2 => Shape {
            push: true,
            ..Shape::default()
        },
        m @ (M::Fst | M::Fstp | M::Fist | M::Fistp | M::Fisttp)
            if !memory || matches!(size, 2 | 4 | 8 | 10) =>
        {
            Shape {
                need: 1,
                // FSTP ST(0) only pops.
                read: u8::from(memory || dst != 0),
                write: if memory { 0 } else { 1 << dst },
                pop: u32::from(!matches!(m, M::Fst | M::Fist)),
                ..Shape::default()
            }
        }
        M::Fadd | M::Fsub | M::Fsubr | M::Fmul | M::Fdiv | M::Fdivr => Shape {
            write: 1 << dst,
            ..one(if memory { 1 } else { both })
        },
        M::Fiadd | M::Fisub | M::Fisubr | M::Fimul | M::Fidiv | M::Fidivr => one(1),
        M::Faddp | M::Fsubp | M::Fsubrp | M::Fmulp | M::Fdivp | M::Fdivrp => Shape {
            write: 1 << dst,
            pop: 1,
            ..one(both)
        },
        M::Fchs | M::Fabs | M::Fsqrt | M::Frndint | M::Fsin | M::Fcos | M::F2xm1 => one(1),
        M::Fxam | M::Ftst => Shape { write: 0, ..one(1) },
        M::Fprem | M::Fprem1 | M::Fscale => one(3),
        M::Fpatan | M::Fyl2x | M::Fyl2xp1 => Shape {
            write: 2,
            pop: 1,
            ..one(3)
        },
        M::Fcom | M::Fucom | M::Ficom | M::Fcomi | M::Fucomi => Shape {
            write: 0,
            ..one(if memory { 1 } else { both })
        },
        M::Fcomp | M::Fucomp | M::Ficomp | M::Fcomip | M::Fucomip => Shape {
            write: 0,
            pop: 1,
            ..one(if memory { 1 } else { both })
        },
        M::Fcompp | M::Fucompp => Shape {
            write: 0,
            pop: 2,
            ..one(3)
        },
        M::Fxch => Shape {
            write: both,
            ..one(both)
        },
        M::Fcmovb
        | M::Fcmovbe
        | M::Fcmove
        | M::Fcmovu
        | M::Fcmovnb
        | M::Fcmovnbe
        | M::Fcmovne
        | M::Fcmovnu => one(both),
        M::Ffree => Shape {
            free: 1 << dst,
            ..Shape::default()
        },
        M::Fincstp => Shape {
            turn: 1,
            ..Shape::default()
        },
        M::Fdecstp => Shape {
            turn: 7,
            ..Shape::default()
        },
        M::Fnop | M::Fnstsw | M::Fnstcw | M::Fldcw | M::Wait => Shape::default(),
        _ => return None,
    })
}

/// Only general registers and at most one access, and no way out but a fault.
fn plain(i: &Instruction) -> bool {
    use iced_x86::ConditionCode;
    let known = matches!(
        i.mnemonic(),
        M::Mov
            | M::Movzx
            | M::Movsx
            | M::Lea
            | M::Add
            | M::Adc
            | M::Sub
            | M::Sbb
            | M::And
            | M::Or
            | M::Xor
            | M::Cmp
            | M::Test
            | M::Inc
            | M::Dec
            | M::Neg
            | M::Not
            | M::Imul
            | M::Shl
            | M::Shr
            | M::Sar
            | M::Push
            | M::Pop
            | M::Leave
            | M::Cdq
            | M::Cwde
            | M::Sahf
            | M::Nop
    ) || i.condition_code() != ConditionCode::None;
    let general = |r: R| r == R::None || r.is_gpr();
    known
        && i.flow_control() == iced_x86::FlowControl::Next
        && !i.has_lock_prefix()
        && general(i.op0_register())
        && general(i.op1_register())
}

/// A CALL whose target comes next, or the RET of that leaf: a push, and a pop
/// that may bail out before it.
fn inlined(nodes: &[Node]) -> bool {
    let i = &nodes[0].inst;
    nodes.len() > 1
        && (i.flow_control() == iced_x86::FlowControl::Call
            || nodes[0].taken && crate::jit2::trace::near_return(i.code()))
}

/// The run of x87 code goes on after this instruction, which is none.
fn stays(nodes: &[Node]) -> bool {
    let i = &nodes[0].inst;
    // The exit of a branch writes back by itself, see `defer`.
    let near = i.is_jcc_short_or_near() || i.is_jmp_short_or_near();
    plain(i) || near && nodes.len() > 1 || inlined(nodes)
}

/// Neither precision nor rounding matter. A NaN or a denormal can still raise
/// an exception, and only a slow path sees one.
fn moves(i: &Instruction) -> bool {
    match i.mnemonic() {
        M::Fst | M::Fstp => i.op0_kind() != Op::Memory || matches!(i.memory_size().size(), 8 | 10),
        M::Fld
        | M::Fild
        | M::Fld1
        | M::Fldz
        | M::Fxch
        | M::Fchs
        | M::Fabs
        | M::Ffree
        | M::Fincstp
        | M::Fdecstp
        | M::Fnop
        | M::Fnstsw
        | M::Fnstcw
        | M::Fldcw
        | M::Wait => true,
        _ => false,
    }
}

/// Whether anything in the run of x87 code that starts here is no move.
fn computes(nodes: &[Node]) -> bool {
    nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| !n.skip)
        .take_while(|&(n, node)| supports(&node.inst) || stays(&nodes[n..]))
        .any(|(_, n)| supports(&n.inst) && !moves(&n.inst))
}

impl Stack {
    fn slot(&self, k: u32) -> usize {
        ((self.top + k) & 7) as usize
    }

    fn changed(&self) -> (u8, u8) {
        let (set, clear) = (self.known & self.used, self.known & !self.used);
        (
            set & (!self.base | self.unsure),
            clear & (self.base | self.unsure),
        )
    }

    /// `State` is behind the registers.
    pub(in crate::jit2) fn pending(&self) -> bool {
        self.open
            && (self.dirty != 0
                || self.top != 0
                || self.last.is_some()
                || self.round != Rounded::Status
                || self.inexact
                || self.changed() != (0, 0))
    }

    /// So is this, or FPCR.
    fn behind(&self) -> bool {
        self.pending() || self.mode && !self.alone
    }

    /// The last instruction could go somewhere that expects `State`.
    pub(in crate::jit2) fn strays(&self, words: &[u32]) -> bool {
        self.leaked
            || self.mark.is_some_and(|start| {
                words[start..]
                    .iter()
                    .enumerate()
                    .any(|(n, &w)| crate::jit2::flow::distance(w).is_some_and(|d| n as i64 + d < 0))
            })
    }

    /// The slow paths have to stay in reach of TBZ.
    pub(in crate::jit2) fn is_full(&self, words: usize) -> bool {
        let exits = self
            .exits
            .iter()
            .map(|x| if x.stack.open { 100 } else { 20 });
        words + self.slow.len() + exits.sum::<usize>() > LIMIT
    }

    // Forget everything except the slow paths.
    fn close(&mut self) {
        *self = Self {
            careful: self.careful,
            settled: self.settled,
            alone: self.alone,
            vectors: self.vectors,
            leaked: self.leaked,
            mark: self.mark,
            slow: std::mem::take(&mut self.slow),
            starts: std::mem::take(&mut self.starts),
            links: std::mem::take(&mut self.links),
            exits: std::mem::take(&mut self.exits),
            ..Self::default()
        };
    }

    // Continue from another state. What is already written stays.
    fn resume(&mut self, mut other: Self) {
        other.take_code(self);
        *self = other;
    }

    fn snapshot(&mut self) -> Self {
        let mut written = Self::default();
        written.take_code(self);
        let copy = self.clone();
        self.take_code(&mut written);
        copy
    }

    fn take_code(&mut self, other: &mut Self) {
        self.slow = std::mem::take(&mut other.slow);
        self.starts = std::mem::take(&mut other.starts);
        self.links = std::mem::take(&mut other.links);
        self.exits = std::mem::take(&mut other.exits);
    }

    fn push(&mut self, r: u32) {
        self.top = (self.top + 7) & 7;
        self.put(0, r);
    }

    fn put(&mut self, k: u32, r: u32) {
        let slot = self.slot(k);
        let bit = 1 << slot;
        self.unsure |= bit & !self.known;
        self.known |= bit;
        self.used |= bit;
        self.dirty |= bit;
        self.regs[slot] = r;
    }

    fn free(&mut self, k: u32) {
        let slot = self.slot(k);
        let bit = 1 << slot;
        self.unsure |= bit & !self.known;
        self.known |= bit;
        self.used &= !bit;
        self.dirty &= !bit;
        self.regs[slot] = 0;
    }

    fn pop(&mut self, n: u32) {
        for _ in 0..n {
            self.free(0);
            self.top = (self.top + 1) & 7;
        }
    }

    // Count slots from the current TOP, which `State` holds now.
    fn rebase(&mut self) {
        let n = self.top;
        self.regs.rotate_left(n as usize);
        for mask in [
            &mut self.dirty,
            &mut self.known,
            &mut self.used,
            &mut self.base,
            &mut self.unsure,
        ] {
            *mask = mask.rotate_right(n);
        }
        self.top = 0;
    }

    /// Every box of the region belongs to a register, unless a copy of its last
    /// value still refers to it.
    fn own_box(&mut self, d: u32) -> bool {
        let live = self.live() & !(1 << d);
        let own = 1 << d;
        let free = (0..16).all(|r| live >> r & 1 == 0 || self.boxes[r] & own == 0);
        if free {
            self.boxes[d as usize] |= own;
        }
        free
    }

    fn live(&self) -> u32 {
        let mut mask = self.busy | self.stored.map_or(0, |(_, r)| 1 << r);
        for r in self.regs {
            mask |= 1 << r;
        }
        mask |= match self.round {
            Rounded::Bit(r) => 1 << r,
            Rounded::Of(_, Way::Single(a) | Way::Double(a)) => 1 << a,
            Rounded::Of(_, Way::Op(_, d, a, b)) => 1 << d | 1 << a | 1 << b,
            _ => 0,
        };
        mask
    }
}

/// A slow path while it is written.
struct Slow {
    code: Emit,
    links: Vec<(usize, To)>,
}

impl Slow {
    fn emit(&mut self, word: u32) {
        self.code.words.push(word);
    }

    fn go(&mut self, word: u32, to: To) {
        self.links.push((self.code.words.len(), to));
        self.emit(word);
    }

    /// Branch forward to where `land` is called with the result.
    fn hop(&mut self, word: u32) -> usize {
        self.emit(word);
        self.code.words.len() - 1
    }

    fn land(&mut self, at: usize) {
        let to = self.code.words.len();
        self.code.words[at] = aim(self.code.words[at], at, to);
    }

    /// Box the double in x5 in what belongs to register `d` and continue at
    /// `back`. A denormal, an infinity or a NaN continues here. Uses x3, x6,
    /// x16 and x17.
    fn wrap(&mut self, d: u32, back: To) {
        self.emit(ubfx(6, 5, 52, 11));
        self.emit(lsl(3, 5, 1));
        let zero = self.hop(cbz(3));
        self.emit(0x910004c3); // add x3,x6,#1
        self.emit(ones(AND, 3, 3, 1, 10));
        let other = self.hop(cbz(3));
        self.emit(lsl(3, 5, 11));
        self.emit(ones(ORR, 3, 3, 63, 1));
        self.emit(0x91400cc6); // add x6,x6,#0x3000
        self.emit(0x913000c6); // add x6,x6,#0xc00
        self.land(zero);
        self.fill(d, back);
        self.land(other);
    }

    /// Continue at `back` with the right result of an ARM operation, whether
    /// `d` holds it already or not.
    fn redo(&mut self, ask: u32, (op, d, x, y): (u32, u32, u32, u32), back: To) {
        // Far from both ends the double is still what x87 would give, even if a
        // wider exponent would have moved the rounding.
        self.emit(bits(5, d));
        self.emit(lsl(6, 5, 1));
        let zero = self.hop(cbz(6));
        self.emit(lsr(6, 6, 53));
        self.emit(0x510008c6); // sub w6,w6,#2
        self.emit(0x511ff0c5); // sub w5,w6,#0x7fc
        self.emit(rr(0x0a200000, 5, 5, 6)); // bic w5,w5,w6
        self.go(tbnz(5, 31), back);
        let other = self.hop(B);
        self.land(zero);
        // Exact with a zero factor, or if both operands cancel.
        self.emit(bits(5, x));
        match op {
            FMUL => {
                self.emit(lsl(5, 5, 1));
                self.go(cbz(5), back);
                self.emit(bits(5, y));
            }
            FADD | FSUB => {
                self.emit(bits(6, y));
                self.emit(rr(0xca000000, 5, 5, 6));
            }
            _ => {}
        }
        self.emit(lsl(5, 5, 1));
        self.go(cbz(5), back);
        self.land(other);
        if op == FMUL {
            self.emit(bits(5, x));
            self.emit(bits(6, y));
            self.call(unit::PRODUCT | ask, None);
            self.emit(from_bits(d, 5));
            self.go(B, back);
        } else {
            self.call(ask, Some(back));
        }
    }

    /// Box the mantissa in x3 and the exponent in x6 with the sign of x5.
    fn fill(&mut self, d: u32, back: To) {
        let n = unit::INLINE + d as usize;
        self.code.add_const(16, 28, BOXES + 10 * n as i64, true);
        self.emit(0xf9000203); // str x3,[x16]
        self.emit(0x79001206); // strh w6,[x16,#8]
        self.code.imm(6, unit::BOX | n as u64);
        self.emit(lsr(5, 5, 63));
        self.emit(bfi(6, 5, 63, 1));
        self.emit(from_bits(d, 6));
        self.go(B, back);
    }

    /// Leave if the guest unmasked an exception, see `unmasked`. Uses x3.
    fn check_masks(&mut self, leave: Option<usize>) {
        let Some(label) = leave else { return };
        self.emit(half(3, true, CONTROL / 2));
        self.emit(ubfx(3, 3, 0, 6));
        self.emit(ones(EOR, 3, 3, 0, 6));
        self.go(cbnz(3), To::Slow(label));
    }

    /// Have the unit run a request and continue at `to`, or here. Only x2,
    /// x16 and x17 change, besides what the request does.
    fn call(&mut self, request: u32, to: Option<To>) {
        self.code.imm(16, request.into());
        match to {
            Some(to) => self.go(0x10000011, to), // adr x17,to
            None => self.emit(0x10000011 | 3 << 5),
        }
        self.emit(0xf94003e2 | (crate::jit2::flow::X87 / 8) << 10); // ldr x2,[sp,#x87]
        self.emit(0xd61f0040); // br x2
    }
}

fn aim(word: u32, from: usize, to: usize) -> u32 {
    let d = to.wrapping_sub(from) as u32;
    match word >> 24 {
        0x14 => word | d & 0x3ff_ffff,
        0x36 | 0x37 | 0xb6 | 0xb7 => word | (d & 0x3fff) << 5,
        _ => word | (d & 0x7ffff) << 5,
    }
}

/// Leave in w2 which of its tags, with TOP in w16, are not as they should be.
fn wrong_tags(e: &mut Emit, need: u8, empty: u8) {
    e.emit(0x2a022042); // orr w2,w2,w2,lsl #8
    e.emit(rr(0x1ac02400, 2, 2, 16)); // lsr w2,w2,w16
    if need != 0 {
        e.imm(3, need.into());
        e.emit(rr(0x4a000000, 2, 2, 3));
    }
    e.imm(3, (need | empty).into());
    e.emit(rr(0x0a000000, 2, 2, 3));
}

impl Emit {
    /// What the exit needs to know to write the stack back.
    pub(in crate::jit2) fn held_state(&self, leave: bool) -> [u64; 3] {
        let s = &self.fpu;
        let (set, clear) = s.changed();
        Map {
            regs: std::array::from_fn(|n| {
                if s.dirty >> n & 1 != 0 {
                    s.regs[n] as u8
                } else {
                    0
                }
            }),
            set,
            clear,
            top: s.top as u8,
            round: match s.round {
                Rounded::Status => Round::Status,
                Rounded::Zero => Round::Zero,
                Rounded::Bit(r) => Round::Bit(r as u8),
                Rounded::Of(request, _) => Round::Of(request),
            },
            inexact: s.inexact,
            last: s.last,
            leave,
            completed: self.count as u16,
        }
        .pack()
    }

    fn label(&mut self) -> usize {
        self.fpu.starts.push(usize::MAX);
        self.fpu.starts.len() - 1
    }

    fn go(&mut self, word: u32, slow: usize) {
        self.fpu
            .links
            .push((false, self.words.len(), To::Slow(slow)));
        self.emit(word);
    }

    fn slow(&mut self, label: usize, f: impl FnOnce(&mut Slow)) {
        let mut s = Slow {
            code: Emit::default(),
            links: Vec::new(),
        };
        f(&mut s);
        let at = self.fpu.slow.len();
        self.fpu.starts[label] = at;
        self.fpu
            .links
            .extend(s.links.iter().map(|&(n, to)| (true, at + n, to)));
        self.fpu.slow.extend(s.code.words);
    }

    fn here(&self) -> To {
        To::Hot(self.words.len())
    }

    /// Leave the region when `State` is behind, or with `late` to do.
    pub(in crate::jit2) fn defer(&mut self, op: u32, kind: ExitKind, late: &[u32]) -> bool {
        if !self.fpu.behind() && late.is_empty() {
            return false;
        }
        if !matches!(kind, ExitKind::Direct(_) | ExitKind::Bail(_)) {
            self.fpu.leaked = true;
            return false;
        }
        let stack = self.fpu.snapshot();
        let n = self.fpu.exits.len();
        self.fpu.exits.push(Deferred {
            stack,
            late: late.to_vec(),
            kind,
            completed: self.count,
            ip: self.ip,
        });
        self.fpu.links.push((false, self.words.len(), To::Exit(n)));
        self.emit(op);
        true
    }

    /// Put the slow paths behind the last exit. False if they are too far.
    pub(in crate::jit2) fn finish_fpu(&mut self) -> bool {
        let deferred = std::mem::take(&mut self.fpu.exits);
        if self.fpu.slow.is_empty() && deferred.is_empty() {
            return true;
        }
        self.tail = self.words.len();
        // The linker looks for the terminal exit at the end.
        let terminal = self.exits.pop();
        let (ip, count) = (self.ip, self.count);
        let mut starts = Vec::with_capacity(deferred.len());
        for exit in deferred {
            starts.push(self.words.len());
            self.words.extend(exit.late);
            self.fpu.resume(exit.stack);
            (self.ip, self.count) = (exit.ip, exit.completed);
            self.retire();
            self.leave_mode();
            self.exit(exit.kind, None);
        }
        (self.ip, self.count) = (ip, count);
        self.exits.extend(terminal);
        let tail = self.words.len();
        self.words.append(&mut self.fpu.slow);
        let mut reached = true;
        for (slow, at, to) in std::mem::take(&mut self.fpu.links) {
            let from = if slow { tail + at } else { at };
            let to = match to {
                To::Hot(at) => at,
                To::Slow(label) => tail + self.fpu.starts[label],
                To::Exit(n) => starts[n],
            };
            // The linker puts the terminal transfer in between.
            let short = self.words[from] & 0x7e00_0000 == 0x3600_0000;
            reached &= !short || from.abs_diff(to) < 8192 - 1024;
            self.words[from] = aim(self.words[from], from, to);
        }
        reached
    }

    /// Leave to tier one at this instruction, with nothing of it done.
    fn give_up(&mut self) -> usize {
        let map = self.held_state(true);
        if let Some((count, same, label)) = self.fpu.bail
            && (count, same) == (self.count, map)
        {
            return label;
        }
        let label = self.label();
        self.fpu.bail = Some((self.count, map, label));
        let ip = self.ip;
        self.slow(label, |s| {
            for (r, v) in [(0, ip), (1, map[0]), (2, map[1]), (3, map[2])] {
                s.code.imm(r, v);
            }
            s.code.imm(16, unit::RECOVER.into());
            s.emit(0xf94007f1); // ldr x17,[sp,#8]
            s.emit(0xf94003e4 | (crate::jit2::flow::X87 / 8) << 10); // ldr x4,[sp,#x87]
            s.emit(0xd61f0080); // br x4
        });
        label
    }

    fn fresh(&mut self) -> u32 {
        let end = if self.packed_limits { 14 } else { 16 };
        let live = self.fpu.live();
        let r = (2..end).find(|r| live >> r & 1 == 0).unwrap();
        self.fpu.busy |= 1 << r;
        self.fpu.boxes[r as usize] = 0;
        self.fpu.loose &= !(1 << r);
        self.fpu.short &= !(1 << r);
        r
    }

    fn call_unit(&mut self, request: u32) {
        self.imm(16, request.into());
        self.emit(0x10000011 | 3 << 5); // adr x17,after
        self.emit(0xf94003e2 | (crate::jit2::flow::X87 / 8) << 10);
        self.emit(0xd61f0040);
    }

    /// Something that is not in `supports` comes next.
    pub(in crate::jit2) fn before_other(&mut self, nodes: &[Node]) {
        let whole = x87::whole(&nodes[0].inst);
        if !self.fpu.open {
            if whole {
                self.settle_late();
            }
            return;
        }
        let start = self.words.len();
        self.verify();
        let stays = stays(nodes);
        if !stays && !whole {
            self.retire();
            self.leave_mode();
        } else if self.fpu.careful || !stays {
            self.write_back(true);
            self.leave_mode();
        }
        self.fpu.vectors += vectors(&self.words[start..]);
        if !stays {
            self.fpu.close();
        }
        self.fpu.mark = self.fpu.behind().then_some(self.words.len());
    }

    pub(in crate::jit2) fn close_fpu(&mut self) {
        let start = self.words.len();
        self.verify();
        self.retire();
        self.leave_mode();
        self.fpu.vectors += vectors(&self.words[start..]);
        self.fpu.close();
    }

    /// The run ends here. What it leaves on top of the stack stays a double, or
    /// a box, for the next one to take.
    fn retire(&mut self) {
        let f = &mut self.fpu;
        let slot = f.slot(0);
        if f.dirty >> slot & 1 == 0 {
            // `State` already has it.
            return self.write_back(true);
        }
        let r = f.regs[slot];
        f.pop(1);
        self.write_back(true);
        self.emit(0xfd000380 | VALUE << 10 | r); // str d,[x28,#value]
        self.emit(0xf900039c | LATE << 10); // str x28,[x28,#late]
        self.fpu.settled = false;
    }

    /// Bring `State` up to date with what the code before left.
    fn settle_late(&mut self) {
        if std::mem::replace(&mut self.fpu.settled, true) {
            return;
        }
        self.emit(0xf9400383 | LATE << 10); // ldr x3,[x28,#late]
        let slow = self.label();
        self.go(cbnz(3), slow);
        let back = self.here();
        self.slow(slow, |s| s.call(unit::SETTLE, Some(back)));
    }

    /// Start with the number on top of the stack in a register and not in
    /// `State`, where it hardly ever is.
    fn take(&mut self) {
        let leave = self.give_up();
        let d = self.fresh();
        let slow = self.label();
        self.emit(0xf9400383 | LATE << 10); // ldr x3,[x28,#late]
        self.go(cbz(3), slow);
        self.emit(0xfd400380 | VALUE << 10 | d); // ldr d,[x28,#value]
        self.emit(0xf900039f | LATE << 10); // str xzr,[x28,#late]
        let back = self.here();
        self.slow(slow, |s| {
            s.call(unit::TAKE, None);
            s.go(cbnz(6), To::Slow(leave));
            s.emit(from_bits(d, 5));
            s.go(B, back);
        });
        let f = &mut self.fpu;
        // Whoever left it had another mode and other registers.
        f.loose |= 1 << d;
        f.boxes[d as usize] = u32::MAX;
        f.settled = true;
        f.known |= 0x80;
        f.push(d);
    }

    // x4 is the address of a slot, from TOP in w16.
    fn slot_address(&mut self, n: u32) {
        let mut r = 16;
        if n != 0 {
            self.add_const(4, 16, n.into(), false);
            self.emit(ubfx(4, 4, 0, 3));
            r = 4;
        }
        self.emit(0x8b000804 | r << 16 | r << 5); // add x4,xr,xr,lsl #2
        self.emit(0x8b040784); // add x4,x28,x4,lsl #1
        self.add_const(4, 4, STACK, true);
    }

    /// The 80-bit form of a register in x5 and w6. Uses x3.
    fn extended(&mut self, r: u32) {
        self.emit(bits(5, r));
        self.emit(window(6, 5));
        let slow = self.label();
        self.go(tbz(6, 62), slow);
        self.emit(ubfx(6, 5, 52, 11));
        self.emit(lsr(3, 5, 63));
        self.emit(0x91400cc6); // add x6,x6,#0x3000
        self.emit(0x913000c6); // add x6,x6,#0xc00
        self.emit(bfi(6, 3, 15, 1));
        self.emit(lsl(5, 5, 11));
        self.emit(ones(ORR, 5, 5, 63, 1));
        let back = self.here();
        self.slow(slow, |s| {
            s.emit(lsl(6, 5, 1));
            let value = s.hop(cbnz(6));
            s.emit(lsr(6, 5, 48));
            s.emit(0xd2800005);
            s.go(B, back);
            s.land(value);
            s.call(unit::STORE | r << 21, Some(back));
        });
    }

    /// A register for the 80-bit value in x5 and w6. Uses x3.
    fn shorten(&mut self, d: u32) {
        let slow = self.label();
        self.emit(0x110800c3); // add w3,w6,#0x200
        self.emit(ubfx(3, 3, 10, 5));
        self.emit(ones(EOR, 3, 3, 4, 1));
        self.emit(0xaa05d463); // orr x3,x3,x5,lsl #53
        self.go(cbnz(3), slow);
        self.go(tbz(5, 63), slow);
        if self.fpu.mode {
            self.emit(word(3, GATE));
            self.go(cbz(3), slow);
        }
        self.emit(ones(EOR, 6, 6, 10, 1));
        self.emit(ubfx(5, 5, 11, 52));
        self.emit(bfi(5, 6, 52, 11));
        self.emit(lsr(6, 6, 15));
        self.emit(bfi(5, 6, 63, 1));
        self.emit(from_bits(d, 5));
        let back = self.here();
        let gated = self.fpu.mode;
        if !gated {
            self.fpu.loose |= 1 << d;
        }
        let free = self.fpu.own_box(d);
        self.slow(slow, |s| {
            let value = s.hop(cbnz(5));
            s.emit(ubfx(3, 6, 0, 15));
            let special = s.hop(cbnz(3));
            let gate = gated.then(|| {
                s.emit(word(3, GATE));
                s.hop(cbz(3))
            });
            s.emit(lsl(5, 6, 48));
            s.emit(from_bits(d, 5));
            s.go(B, back);
            s.land(value);
            s.land(special);
            if let Some(gate) = gate {
                s.land(gate);
            }
            let unit = free.then(|| {
                let n = unit::INLINE + d as usize;
                let denormal = s.hop(tbz(5, 63));
                s.emit(0x110004c3); // add w3,w6,#1
                s.emit(ubfx(3, 3, 1, 14));
                let special = s.hop(cbz(3));
                s.code.add_const(3, 28, BOXES + 10 * n as i64, true);
                s.emit(0xf9000065); // str x5,[x3]
                s.emit(ubfx(5, 6, 0, 15));
                s.emit(0x79001065); // strh w5,[x3,#8]
                s.code.imm(5, unit::BOX | n as u64);
                s.emit(lsr(6, 6, 15));
                s.emit(bfi(5, 6, 63, 1));
                s.emit(from_bits(d, 5));
                s.go(B, back);
                [denormal, special]
            });
            for at in unit.into_iter().flatten() {
                s.land(at);
            }
            s.call(unit::LOAD | d << 17, Some(back));
        });
    }

    /// C1 of the last operation into bit 9 of w1. Uses x3, x5 and x6.
    fn direction(&mut self, request: u32, way: Way) {
        let clear = bfi(1, 31, 9, 1);
        let set = bfi(1, 6, 9, 1);
        let exact = self.label();
        let unknown = self.label();
        let toward = self.label();
        let mut rounds = false;
        match way {
            Way::Double(a) => {
                self.emit(bits(5, a));
                self.emit(window(6, 5));
                self.go(tbz(6, 62), exact);
                self.emit(clear);
            }
            Way::Single(a) => {
                self.emit(0x1e624000 | a << 5);
                self.emit(0x1e260005);
                self.emit(ubfx(6, 5, 23, 8));
                self.emit(0x110008c6); // add w6,w6,#2
                self.emit(ones(AND, 6, 6, 2, 6));
                self.go(cbz(6), exact);
                self.emit(0x1e22c000);
                self.emit(rr(FACGT, 0, 0, a));
                self.emit(bits(6, 0));
                self.emit(set);
            }
            Way::Op(op, d, a, b) => {
                rounds = true;
                self.emit(0xd53b4406); // mrs x6,fpcr
                self.emit(ubfx(6, 6, 22, 2));
                self.go(cbnz(6), toward);
                // Not so small that the residue could be a denormal.
                let sources: &[u32] = if op == FSQRT { &[a] } else { &[a, b] };
                for &r in sources {
                    self.emit(bits(5, r));
                    self.emit(window(6, 5));
                    self.go(tbz(6, 62), exact);
                }
                self.emit(bits(5, d));
                self.emit(window(6, 5));
                self.go(tbz(6, 62), unknown);
                // v0 is what the result lacks, or for a quotient or a root the
                // opposite with the sign of the dividend.
                match op {
                    FMUL => self.emit(rr(FNMSUB, 0, a, b) | d << 10),
                    FDIV => self.emit(rr(FNMSUB, 0, d, b) | a << 10),
                    FSQRT => self.emit(rr(FNMSUB, 0, d, d) | a << 10),
                    _ => {
                        self.emit(rr(FSUB, 1, d, a));
                        self.emit(rr(FSUB, 0, d, 1));
                        self.emit(rr(FSUB, 0, a, 0));
                        if op == FADD {
                            self.emit(rr(FSUB, 1, b, 1));
                            self.emit(rr(FADD, 0, 0, 1));
                        } else {
                            self.emit(rr(FADD, 1, b, 1));
                            self.emit(rr(FSUB, 0, 0, 1));
                        }
                    }
                }
                self.emit(bits(6, 0));
                match op {
                    FDIV => {
                        self.emit(bits(5, a));
                        self.emit(rr(0xca200000, 5, 5, 6)); // eon
                    }
                    FSQRT => self.emit(rr(0xaa200000, 5, 31, 6)), // mvn
                    _ => self.emit(rr(0xca000000, 5, 5, 6)),
                }
                self.emit(lsl(6, 6, 1));
                self.emit(cbz(6) | 2 << 5);
                self.emit(lsr(6, 5, 63));
                self.emit(set);
            }
        }
        let back = self.here();
        let ask = move |s: &mut Slow| {
            s.call(unit::ROUND | request, None);
            s.emit(lsr(6, 5, 9));
            s.emit(set);
            s.go(B, back);
        };
        // A zero, or a store of any double, is exact.
        self.slow(exact, |s| match way {
            Way::Double(a) => {
                s.emit(bits(5, a));
                s.emit(ubfx(5, 5, 0, 63));
                s.code.imm(6, 0x7ff0 << 48);
                s.emit(rr(0xcb000000, 5, 6, 5));
                let boxed = s.hop(tbnz(5, 63));
                s.emit(clear);
                s.go(B, back);
                s.land(boxed);
                ask(s);
            }
            Way::Single(a) | Way::Op(FSQRT, _, a, _) => {
                s.emit(bits(5, a));
                s.emit(lsl(5, 5, 1));
                let value = s.hop(cbnz(5));
                s.emit(clear);
                s.go(B, back);
                s.land(value);
                ask(s);
            }
            // Nothing rounds with a zero either, except for a boxed operand.
            Way::Op(_, _, a, b) => {
                s.emit(bits(5, b));
                s.emit(ubfx(5, 5, 0, 63));
                s.emit(bits(6, a));
                s.emit(ubfx(6, 6, 0, 63));
                let first = s.hop(cbz(6));
                let value = s.hop(cbnz(5));
                s.emit(rr(0xaa000000, 5, 31, 6)); // mov x5,x6
                s.land(first);
                s.code.imm(6, 0x7ff0 << 48);
                s.emit(rr(0xcb000000, 5, 6, 5));
                let boxed = s.hop(tbnz(5, 63));
                s.emit(clear);
                s.go(B, back);
                s.land(value);
                s.land(boxed);
                ask(s);
            }
        });
        self.slow(unknown, ask);
        if rounds {
            self.slow(toward, |s| {
                s.emit(half(5, true, CONTROL / 2));
                s.emit(ubfx(5, 5, 10, 2));
                s.emit(ones(EOR, 5, 5, 0, 2));
                let up = s.hop(cbnz(5));
                s.emit(clear);
                s.go(B, back);
                s.land(up);
                ask(s);
            });
        } else {
            self.fpu.starts[toward] = 0;
        }
    }

    /// Bring `State` up to date, or only its status word (left in w1). The
    /// registers stay valid.
    fn write_back(&mut self, all: bool) {
        if !self.fpu.pending() {
            if !all {
                self.emit(half(1, true, STATUS));
            }
            return;
        }
        let (set, clear) = self.fpu.changed();
        let dirty = if all { self.fpu.dirty } else { 0 };
        let tags = all && (set | clear) != 0;
        let top = self.fpu.top;
        let round = self.fpu.round;
        let status = top != 0 || round != Rounded::Status || self.fpu.inexact;
        if status || tags || dirty != 0 || !all {
            self.emit(half(1, true, STATUS));
        }
        if tags || dirty != 0 || top != 0 {
            self.emit(ubfx(16, 1, 11, 3));
        }
        // The unit reads the registers of the last operation, not `State`.
        match round {
            Rounded::Status => {}
            Rounded::Zero => self.emit(bfi(1, 31, 9, 1)),
            Rounded::Bit(r) => {
                self.emit(bits(6, r));
                self.emit(bfi(1, 6, 9, 1));
            }
            Rounded::Of(request, way) => {
                let keep = tags || dirty != 0 || top != 0;
                self.direction(request, way);
                if keep {
                    // A slow path may have used it for its request.
                    self.emit(ubfx(16, 1, 11, 3));
                }
            }
        }
        for n in (0..8).filter(|n| dirty >> n & 1 != 0) {
            self.extended(self.fpu.regs[n as usize]);
            self.emit(ubfx(16, 1, 11, 3));
            self.slot_address(n);
            self.emit(0xf9000085); // str x5,[x4]
            self.emit(0x79001086); // strh w6,[x4,#8]
        }
        if tags {
            self.emit(0x39400382 | USED << 10);
            for (mask, op) in [(set, 0x2a000000), (clear, 0x0a200000)] {
                if mask != 0 {
                    self.imm(3, u64::from(mask) * 0x101);
                    self.emit(rr(0x1ac02000, 3, 3, 16)); // lsl w3,w3,w16
                    self.emit(ubfx(3, 3, 8, 8));
                    self.emit(rr(op, 2, 2, 3));
                }
            }
            self.emit(0x39000382 | USED << 10);
        }
        if self.fpu.inexact {
            self.emit(tbnz(1, 5) | 4 << 5);
            self.emit(0xd53b4426); // mrs x6,fpsr
            self.emit(ubfx(6, 6, 4, 1));
            self.emit(bfi(1, 6, 5, 1));
        }
        if top != 0 {
            self.add_const(16, 16, top.into(), false);
            self.emit(bfi(1, 16, 11, 3));
        }
        if status {
            self.emit(half(1, false, STATUS));
        }
        let f = &mut self.fpu;
        f.round = Rounded::Status;
        f.inexact = false;
        f.rebase();
        if all {
            f.dirty = 0;
            f.base = f.used;
            f.unsure = 0;
            if let Some((opcode, ip)) = f.last.take() {
                self.imm(5, opcode.into());
                self.emit(half(5, false, OPCODE));
                self.imm(5, ip);
                self.emit(0xf9000385 | IP << 10);
            }
        }
    }

    /// What the next instructions, up to the first branch, ask of slots that
    /// nothing is known about: occupied, empty, or occupied and in a register.
    fn demand(&self, nodes: &[Node]) -> [u8; 3] {
        let f = &self.fpu;
        let (mut top, mut known) = (f.top, f.known);
        let loaded = (0..8).fold(0u8, |m, n| m | u8::from(f.regs[n] != 0) << n);
        let mut have = loaded;
        let (mut need, mut empty, mut read) = (0u8, 0u8, 0u8);
        for (n, node) in nodes.iter().enumerate().filter(|(_, n)| !n.skip) {
            let i = &node.inst;
            let Some(s) = shape(i) else {
                if plain(i) || inlined(&nodes[n..]) {
                    continue;
                }
                break;
            };
            let start = top;
            let at = |mask: u8| mask.rotate_left(start);
            need |= at(s.need) & !known;
            known |= at(s.need);
            read |= at(s.read) & !have;
            have |= at(s.read) | at(s.write);
            known |= at(s.write) | at(s.free);
            if s.push {
                top = (top + 7) & 7;
                let bit = 1 << top;
                empty |= bit & !known;
                known |= bit;
                have |= bit;
            }
            for _ in 0..s.pop {
                known |= 1 << top;
                have &= !(1 << top);
                top = (top + 1) & 7;
            }
            have &= !at(s.free);
            top = (top + s.turn) & 7;
        }
        // `State` is behind for a slot in a register, even if a pop on the way
        // to its next use empties it. Such a use is a stack fault.
        [need, empty, read & !loaded]
    }

    /// Check the tags the next instructions need, and load what they read. TOP
    /// is only known when the code runs.
    fn enter(&mut self, nodes: &[Node]) {
        let first = !self.fpu.open;
        let mut top = false;
        if first {
            self.fpu.open = true;
            // Before the loads, which box what they read if the mode asks for
            // it. This also leaves if the guest unmasked an exception.
            if computes(nodes) {
                self.follow_mode();
            }
            top = self.demand(nodes)[0] & 1 != 0;
            if top {
                self.take();
            } else {
                self.settle_late();
            }
        }
        let [need, empty, read] = self.demand(nodes);
        if (!first || top) && need | empty | read == 0 {
            return;
        }
        self.emit(half(1, true, STATUS));
        if first && !top {
            let label = self.give_up();
            self.go(tbnz(1, 7), label);
        }
        if need | read != 0 {
            self.emit(ubfx(16, 1, 11, 3));
        }
        if need | empty != 0 {
            let label = self.give_up();
            self.emit(0x39400382 | USED << 10);
            if need != 0 {
                wrong_tags(self, need, empty);
                self.go(cbnz(2), label);
            } else {
                // Where most runs start there is nothing on the stack.
                let slow = self.label();
                self.go(cbnz(2), slow);
                let back = self.here();
                self.slow(slow, |s| {
                    s.emit(ubfx(16, 1, 11, 3));
                    wrong_tags(&mut s.code, need, empty);
                    s.go(cbnz(2), To::Slow(label));
                    s.go(B, back);
                });
            }
            let f = &mut self.fpu;
            f.known |= need | empty;
            f.used = f.used & !empty | need;
            f.base = f.base & !empty | need;
        }
        for n in (0..8).filter(|n| read >> n & 1 != 0) {
            self.slot_address(n);
            self.emit(0xf9400085); // ldr x5,[x4]
            self.emit(0x79401086); // ldrh w6,[x4,#8]
            let d = self.fresh();
            self.shorten(d);
            self.fpu.regs[n as usize] = d;
            if read >> n > 1 {
                self.emit(ubfx(16, 1, 11, 3));
            }
        }
    }

    /// From here on ARM rounds as the control word says, or every register is
    /// boxed.
    fn follow_mode(&mut self) {
        if self.fpu.mode {
            return;
        }
        self.fpu.mode = true;
        self.fpu.masked = true;
        self.emit(half(5, true, CONTROL / 2));
        self.emit(word(6, (offset_of!(Cpu, mxcsr) / 4) as u32));
        self.emit(0xf9400383 | KEY << 10); // ldr x3,[x28,#key]
        self.emit(bfi(5, 6, 16, 16));
        self.emit(rr(0xca000000, 5, 5, 3));
        let slow = self.label();
        self.go(cbnz(5), slow);
        let mask = self.fpu.regs.iter().fold(0u64, |m, &r| m | 1 << r) & !1;
        if mask != 0 {
            // Loaded before, so they may still need a box.
            self.emit(word(3, GATE));
            self.go(cbz(3), slow);
            self.fpu.loose &= !(mask as u32);
        }
        let back = self.here();
        let leave = self.give_up();
        let local = if self.fpu.alone { 0 } else { unit::LOCAL };
        self.slow(slow, |s| {
            crate::jit2::import::ensure_fp(&mut s.code.words);
            s.code.imm(5, mask);
            s.call(unit::MODE | local, None);
            s.go(cbnz(5), To::Slow(leave));
            s.go(B, back);
        });
    }

    // SSE code or another region comes next. A region without SSE code leaves
    // FPCR to whoever loads the vectors.
    fn leave_mode(&mut self) {
        if !self.fpu.mode || self.fpu.alone {
            return;
        }
        self.fpu.mode = false;
        self.emit(word(3, FOREIGN));
        let slow = self.label();
        self.go(cbnz(3), slow);
        let back = self.here();
        self.slow(slow, |s| {
            s.emit(word(3, NATIVE));
            s.emit(0xb900039f | FOREIGN << 10); // str wzr,[x28,#foreign]
            s.emit(0xd51b4403); // msr fpcr,x3
            s.go(B, back);
        });
    }

    /// Where to go from a slow path that raises an exception, unless they are
    /// known to be masked.
    fn unmasked(&mut self) -> Option<usize> {
        (!self.fpu.masked).then(|| self.give_up())
    }

    fn count_inexact(&mut self) {
        if !self.fpu.clean {
            self.fpu.clean = true;
            self.emit(half(1, true, STATUS));
            self.emit(tbnz(1, 5) | 2 << 5);
            self.emit(0xd51b443f); // msr fpsr,xzr
        }
    }

    /// Box a register that came from memory if the mode asks for it.
    fn settle(&mut self, r: u32) {
        if !self.fpu.mode || self.fpu.loose >> r & 1 == 0 {
            return;
        }
        self.fpu.loose &= !(1 << r);
        let slow = self.label();
        self.emit(word(3, GATE));
        self.go(cbz(3), slow);
        let back = self.here();
        let own = self.fpu.own_box(r);
        let local = if self.fpu.alone { 0 } else { unit::LOCAL };
        self.slow(slow, |s| {
            s.emit(bits(5, r));
            if own {
                s.wrap(r, back);
                // What the region before left may have its box already.
                s.emit(lsl(3, 5, 12));
                let infinity = s.hop(cbz(3));
                s.go(tbnz(6, 0), back);
                s.land(infinity);
            }
            s.code.imm(5, 1 << r);
            s.call(unit::MODE | local, Some(back));
        });
    }

    /// A number in memory at x0. The address stays there.
    fn operand(&mut self, size: usize, integer: bool, keep: bool) -> u32 {
        let d = self.fresh();
        self.fpu.loose |= 1 << d;
        if size < 8 {
            self.fpu.short |= u32::from(size == 2 || !integer) << d;
        }
        if integer && size < 8 {
            mem(self, size, 5, 0, false);
            self.emit(if size == 2 { 0x93403ca5 } else { 0x93407ca5 }); // sxt x5,w5
            self.emit(0x9e620000 | 5 << 5 | d); // scvtf d,x5
            return d;
        }
        let slow = self.label();
        let m = if integer { M::Fild } else { M::Fld };
        // Arithmetic looks at a signaling NaN itself.
        let how = if keep || integer {
            unit::OPERAND
        } else {
            unit::EXEC
        };
        let own = self.fpu.mode && self.fpu.own_box(d);
        let ask = how | request(m, size, d, 0, 0) | if own { unit::OWN } else { 0 };
        if integer {
            mem(self, size, 5, 0, false);
            // A double holds 54 bits with the sign.
            self.emit(0x9375fca6); // asr x6,x5,#53
            self.emit(0x910004c6);
            self.emit(lsr(6, 6, 1));
            self.go(cbnz(6), slow);
            self.emit(0x9e620000 | 5 << 5 | d); // scvtf d,x5
            let back = self.here();
            self.slow(slow, |s| {
                if own {
                    s.emit(word(3, GATE));
                    let fits = s.hop(cbnz(3));
                    s.emit(0x937ffca3); // asr x3,x5,#63
                    s.emit(rr(0xca000000, 6, 5, 3));
                    s.emit(rr(0xcb000000, 6, 6, 3));
                    s.emit(0xdac010c4); // clz x4,x6
                    s.emit(rr(0x9ac02000, 3, 6, 4)); // lsl x3,x6,x4
                    s.code.imm(6, 16383 + 63);
                    s.emit(rr(0xcb000000, 6, 6, 4));
                    s.fill(d, back);
                    s.land(fits);
                }
                s.call(ask, Some(back));
            });
            return d;
        }
        let leave = self.unmasked();
        if size == 4 {
            self.fault(rr(0xbc606800, d, 27, 0)); // ldr s,[x27,x0]
            self.emit(0x1e260005 | d << 5);
            self.emit(0x4a0504a6); // eor w6,w5,w5,lsl #1
            self.go(tbz(6, 30), slow);
            let exact = self.here();
            self.emit(0x1e22c000 | d << 5 | d);
            let back = self.here();
            self.slow(slow, |s| {
                // Any float but a denormal, an infinity or a NaN.
                s.emit(0x531f78a6); // lsl w6,w5,#1
                s.go(cbz(6), exact);
                s.emit(ubfx(6, 5, 23, 8));
                s.emit(0x110004c6); // add w6,w6,#1
                s.emit(ones(AND, 6, 6, 1, 7));
                s.go(cbnz(6), exact);
                s.check_masks(leave);
                s.call(ask, Some(back));
            });
        } else {
            self.fault(rr(0xfc606800, d, 27, 0)); // ldr d,[x27,x0]
            self.emit(bits(5, d));
            self.emit(window(6, 5));
            self.go(tbz(6, 62), slow);
            let back = self.here();
            self.slow(slow, |s| {
                s.emit(lsl(6, 5, 1));
                s.go(cbz(6), back);
                s.emit(ubfx(6, 5, 52, 11));
                s.emit(0x910004c6);
                s.emit(ones(AND, 6, 6, 1, 10));
                s.go(cbnz(6), back);
                s.check_masks(leave);
                s.call(ask, Some(back));
            });
        }
        d
    }

    fn arithmetic(&mut self, m: M, a: u32, b: u32) -> u32 {
        let (op, x, y) = match m {
            M::Fadd => (FADD, a, b),
            M::Fmul => (FMUL, a, b),
            M::Fsub => (FSUB, a, b),
            M::Fsubr => (FSUB, b, a),
            M::Fdiv => (FDIV, a, b),
            M::Fdivr => (FDIV, b, a),
            _ => (FSQRT, a, a),
        };
        let root = op == FSQRT;
        if root || self.fpu.loose >> b & 1 != 0 {
            self.settle(a);
        }
        let d = self.fresh();
        self.emit(if root {
            op | a << 5 | d
        } else {
            rr(op, d, x, y)
        });
        let own = if self.fpu.own_box(d) { unit::OWN } else { 0 };
        let ask = own | request(m, 0, d, a, if root { 0 } else { b });
        self.fpu.round = Rounded::Of(ask, Way::Op(op, d, x, y));
        self.fpu.inexact = true;
        self.fpu.unchecked = true;
        d
    }

    /// Check the last operation, unless something did.
    fn verify(&mut self) {
        if std::mem::take(&mut self.fpu.unchecked)
            && let Rounded::Of(ask, Way::Op(op, d, x, y)) = self.fpu.round
        {
            self.emit(bits(5, d));
            self.emit(window(5, 5));
            let slow = self.label();
            self.go(tbz(5, 62), slow);
            let back = self.here();
            self.slow(slow, |s| s.redo(ask, (op, d, x, y), back));
        }
    }

    /// Compare for the status word or, with `live`, for EFLAGS.
    fn compare(&mut self, m: M, a: u32, b: u32, live: Option<u32>) {
        let zero = m == M::Ftst;
        let ask = request(m, 0, 0, a, if zero { 0 } else { b });
        let slow = self.label();
        if live.is_none() {
            self.emit(0xd53b4203); // mrs x3,nzcv
        }
        self.emit(if zero {
            0x1e602008 | a << 5 // fcmp d,#0
        } else {
            0x1e602000 | b << 16 | a << 5
        });
        self.go(VS, slow);
        let back;
        if live.is_some() {
            self.imm(29, 1);
            self.emit(0xd53b4205);
            self.emit(ones(AND, 5, 5, 29, 2));
            self.emit(0xd51b4205);
            back = self.here();
            self.fpu.round = Rounded::Zero;
        } else {
            self.emit(0x1a9f57e5); // cset w5,mi
            self.emit(0x1a9f17e6); // cset w6,eq
            self.emit(half(1, true, STATUS));
            self.emit(bfi(1, 5, 8, 3));
            self.emit(bfi(1, 6, 14, 1));
            self.emit(half(1, false, STATUS));
            back = self.here();
            self.emit(0xd51b4203);
            self.fpu.round = Rounded::Status;
        }
        self.slow(slow, |s| s.call(ask, Some(back)));
    }

    /// The integer of register `a` in x5, and a register with its C1.
    fn round_to_integer(&mut self, a: u32, size: usize, truncate: bool) {
        self.count_inexact();
        let r = self.fresh();
        let slow = self.label();
        // Anything above rounds out of range in some mode.
        let limit = match size {
            2 => 32767f64,
            4 => 2147483647f64,
            _ => 4611686018427387904f64,
        };
        self.emit(bits(5, a));
        self.emit(ubfx(5, 5, 0, 63));
        self.imm(6, limit.to_bits());
        self.emit(rr(0xcb000000, 6, 6, 5));
        self.go(tbnz(6, 63), slow);
        if !truncate {
            self.emit(half(6, true, CONTROL / 2));
            self.emit(ubfx(6, 6, 10, 2));
            self.emit(cbz(6) | 5 << 5);
            self.emit(ones(EOR, 6, 6, 0, 2));
            self.go(cbnz(6), slow);
        }
        self.emit(0x9e780005 | a << 5); // fcvtzs x5,d
        if !truncate {
            self.emit(B | 2);
            self.emit(0x9e600005 | a << 5); // fcvtns x5,d
        }
        self.emit(0x9e620000 | 5 << 5 | r);
        self.emit(rr(FACGT, r, r, a));
        let back = self.here();
        let m = if truncate { M::Fisttp } else { M::Fist };
        let ask = request(m, size, r, a, 0);
        self.slow(slow, |s| s.call(ask, Some(back)));
        self.fpu.round = Rounded::Bit(r);
        self.fpu.inexact = true;
    }

    /// The bits to store in x5, or a single in v0. A load that comes `next`
    /// gets a register with them, as if it had read them back.
    fn store_real(&mut self, a: u32, size: usize, next: Option<u64>) {
        let slow = self.label();
        let ask = request(M::Fst, size, 0, a, 0);
        if size == 4 {
            self.follow_mode();
            self.count_inexact();
            if self.fpu.short >> a & 1 == 0 {
                self.settle(a);
            }
        }
        let leave = self.unmasked();
        let copy = next.map(|ip| {
            let d = self.fresh();
            self.fpu.stored = Some((ip, d));
            self.fpu.loose |= 1 << d;
            self.fpu.short |= u32::from(size == 4) << d;
            let own = self.fpu.mode && self.fpu.own_box(d);
            let own = if own { unit::OWN } else { 0 };
            // The store never leaves a signaling NaN, and if it faults C1 has
            // to be the one from before.
            (d, own | unit::OPERAND | request(M::Fld, size, d, 0, 0))
        });
        // A single as a double again, or the double itself.
        let read = |d: u32| match size {
            4 => 0x1e22c000 | d,
            _ => 0x1e604000 | a << 5 | d,
        };
        if size == 4 {
            self.emit(0x1e624000 | a << 5); // fcvt s0,d
        }
        if let Some((d, _)) = copy {
            self.emit(read(d));
        }
        if size == 4 {
            self.emit(0x1e260005);
            self.emit(0x4a0504a6); // eor w6,w5,w5,lsl #1
            self.go(tbz(6, 30), slow);
        } else {
            self.emit(bits(5, a));
            self.emit(window(6, 5));
            self.go(tbz(6, 62), slow);
        }
        let back = self.here();
        let mut slow = slow;
        let unchecked = std::mem::take(&mut self.fpu.unchecked);
        if unchecked && let Rounded::Of(ask, Way::Op(op, d, x, y)) = self.fpu.round {
            // What is in the middle of the range here was fine there.
            debug_assert_eq!(d, a);
            let again = self.label();
            self.slow(slow, |s| s.redo(ask, (op, d, x, y), To::Slow(again)));
            slow = again;
        }
        self.slow(slow, |s| {
            if size == 4 {
                if unchecked {
                    s.emit(0x1e624000 | a << 5);
                    if let Some((d, _)) = copy {
                        s.emit(read(d));
                    }
                    s.emit(0x1e260005);
                }
                // As `window` for a double. Only the ends are left.
                s.emit(ubfx(6, 5, 23, 8));
                s.emit(0x110008c6); // add w6,w6,#2
                s.emit(ones(AND, 6, 6, 2, 6));
                s.go(cbnz(6), back);
                s.emit(bits(6, a));
                s.emit(lsl(6, 6, 1));
                s.go(cbz(6), back);
                s.call(ask, None);
                s.emit(0x1e2700a0); // fmov s0,w5
                if let Some((d, load)) = copy {
                    s.emit(read(d));
                    s.emit(ubfx(6, 5, 23, 8));
                    s.emit(0x110004c6); // add w6,w6,#1
                    s.emit(ones(AND, 6, 6, 1, 7));
                    s.go(cbnz(6), back);
                    s.emit(0x531f78a6); // lsl w6,w5,#1
                    s.go(cbz(6), back);
                    s.call(load, Some(back));
                } else {
                    s.go(B, back);
                }
            } else {
                if unchecked {
                    if let Some((d, _)) = copy {
                        s.emit(read(d));
                    }
                    s.emit(bits(5, a));
                }
                // Only a box, the one NaN, is not the value itself.
                s.emit(ubfx(6, 5, 0, 63));
                s.code.imm(3, 0x7ff0 << 48);
                s.emit(rr(0xcb000000, 6, 3, 6));
                s.go(tbz(6, 63), back);
                s.check_masks(leave);
                if let Some((d, load)) = copy {
                    s.call(ask, None);
                    s.emit(from_bits(d, 5));
                    s.emit(ubfx(6, 5, 52, 11));
                    s.emit(0x910004c6);
                    s.emit(ones(AND, 6, 6, 1, 10));
                    s.go(cbnz(6), back);
                    s.emit(lsl(6, 5, 1));
                    s.go(cbz(6), back);
                    s.call(load, Some(back));
                } else {
                    s.call(ask, Some(back));
                }
            }
        });
        if size == 4 {
            self.fpu.round = Rounded::Of(ask, Way::Single(a));
            self.fpu.inexact = true;
        } else {
            self.fpu.round = Rounded::Of(ask, Way::Double(a));
        }
    }

    fn st(&self, k: u32) -> u32 {
        let r = self.fpu.regs[self.fpu.slot(k)];
        debug_assert_ne!(r, 0);
        r
    }

    /// Emit one instruction of `supports`, the first of `nodes`.
    pub(in crate::jit2) fn x87(&mut self, nodes: &[Node]) {
        let start = self.words.len();
        self.instruction(nodes);
        self.fpu.vectors += vectors(&self.words[start..]);
    }

    fn instruction(&mut self, nodes: &[Node]) {
        let i = &nodes[0].inst;
        self.ip = i.ip();
        self.fpu.mark = None;
        let m = i.mnemonic();
        // A store looks at the result as closely.
        let stored = matches!(m, M::Fst | M::Fstp)
            && i.op0_kind() == Op::Memory
            && i.memory_size().size() <= 8
            && matches!(self.fpu.round, Rounded::Of(_, Way::Op(_, d, ..))
                if d == self.fpu.regs[self.fpu.slot(0)]);
        if !stored {
            self.verify();
        }
        match m {
            M::Fnstcw => {
                x87::precise(self, i);
                return;
            }
            M::Wait if self.fpu.open => return,
            _ => {}
        }
        let s = shape(i).unwrap();
        let f = &self.fpu;
        let at = |mask: u8| mask.rotate_left(f.top);
        let mut touched = at(s.need);
        if s.push {
            touched |= at(0x80);
        }
        let loaded = (0..8).fold(0u8, |m, n| m | u8::from(f.regs[n] != 0) << n);
        if !f.open || touched & !f.known != 0 || at(s.read) & !loaded != 0 {
            self.enter(nodes);
        }
        let f = &self.fpu;
        if at_top(f, s.need) & !f.used != 0 || s.push && at_top(f, 0x80) & f.used != 0 {
            // A stack fault for certain.
            let label = self.give_up();
            self.go(B, label);
            self.fpu.close();
            return;
        }
        if !self.fpu.masked && !moves(i) {
            self.follow_mode();
        }
        self.operate(nodes, &s);
        self.fpu.busy = 0;
    }

    /// Whether only x87 code used vectors, as `alone` promised.
    pub(in crate::jit2) fn was_alone(&self) -> bool {
        !self.fpu.alone || self.fpu.vectors == vectors(&self.words)
    }

    fn operate(&mut self, nodes: &[Node], s: &Shape) {
        let i = &nodes[0].inst;
        let m = i.mnemonic();
        let memory = i.op0_kind() == Op::Memory;
        let size = if memory { i.memory_size().size() } else { 0 };
        let dst = st(i.op0_register());
        let other = dst | st(i.op1_register());
        match m {
            M::Wait => return,
            M::Fnstsw => {
                self.write_back(false);
                if memory {
                    self.addr(i, 0);
                    mem(self, 2, 1, 0, true);
                } else {
                    write(self, i.op0_register(), 1);
                }
                return;
            }
            M::Fldcw => {
                if matches!(self.fpu.round, Rounded::Of(..)) {
                    // It depends on the old one.
                    self.write_back(false);
                }
                self.addr(i, 0);
                mem(self, 2, 5, 0, false);
                self.emit(ubfx(6, 5, 0, 6));
                self.emit(ones(EOR, 6, 6, 0, 6));
                let label = self.give_up();
                self.go(cbnz(6), label);
                self.leave_mode();
                self.emit(0xf9000385 | (CONTROL / 8) << 10);
                self.fpu.mode = false;
                self.fpu.masked = true;
                return;
            }
            M::Fnop | M::Ffree => {}
            M::Fld if size == 10 => {
                self.addr(i, 0);
                mem(self, 8, 5, 0, false);
                self.add_const(4, 0, 8, true);
                mem(self, 2, 6, 4, false);
                let d = self.fresh();
                self.shorten(d);
                self.fpu.round = Rounded::Zero;
                self.fpu.push(d);
            }
            M::Fld if matches!(self.fpu.stored, Some((ip, _)) if ip == i.ip()) => {
                // The last store left its address in x0 and in `State`.
                let (_, d) = self.fpu.stored.take().unwrap();
                self.fpu.round = Rounded::Zero;
                self.fpu.push(d);
                self.fpu.last = Some((self.x87_opcode, i.ip()));
                return;
            }
            M::Fld | M::Fild if memory => {
                self.addr(i, 0);
                let d = self.operand(size, m == M::Fild, false);
                self.fpu.round = Rounded::Zero;
                self.fpu.push(d);
            }
            M::Fld => {
                let r = self.st(other);
                self.fpu.round = Rounded::Zero;
                self.fpu.push(r);
            }
            M::Fld1 | M::Fldz => {
                let d = self.fresh();
                self.emit(d | if m == M::Fld1 { 0x1e6e1000 } else { 0x2f00e400 });
                self.fpu.loose |= 1 << d;
                self.fpu.short |= 1 << d;
                self.fpu.round = Rounded::Zero;
                self.fpu.push(d);
            }
            M::Fldpi | M::Fldl2t | M::Fldl2e | M::Fldln2 | M::Fldlg2 => {
                let d = self.fresh();
                self.call_unit(request(m, 0, d, 0, 0));
                self.fpu.round = Rounded::Zero;
                self.fpu.push(d);
            }
            M::Fst | M::Fstp | M::Fist | M::Fistp | M::Fisttp if memory => {
                let a = self.st(0);
                if size == 10 {
                    self.addr(i, 0);
                    self.add_const(4, 0, 9, true);
                    self.emit(rr(0xca000000, 4, 0, 4));
                    self.emit(lsr(4, 4, 12));
                    let label = self.give_up();
                    self.go(cbnz(4), label);
                    self.extended(a);
                    mem(self, 8, 5, 0, true);
                    self.add_const(4, 0, 8, true);
                    mem(self, 2, 6, 4, true);
                    self.fpu.round = Rounded::Zero;
                } else {
                    // A fault still sees the state from before.
                    let before = (self.fpu.round, self.fpu.inexact);
                    let real = matches!(m, M::Fst | M::Fstp);
                    if real {
                        // Reading it back raises what the load does, which has
                        // to find room for it.
                        let f = &self.fpu;
                        let room = s.pop != 0 || at_top(f, 0x80) & f.known & !f.used != 0;
                        let next = reads_back(nodes).filter(|_| room);
                        self.store_real(a, size, next);
                    } else {
                        self.round_to_integer(a, size, m == M::Fisttp);
                    }
                    let after = (self.fpu.round, self.fpu.inexact);
                    (self.fpu.round, self.fpu.inexact) = before;
                    self.addr(i, 0);
                    if real && size == 4 {
                        self.fault(rr(0xbc206800, 0, 27, 0)); // str s0,[x27,x0]
                    } else {
                        mem(self, size, 5, 0, true);
                    }
                    (self.fpu.round, self.fpu.inexact) = after;
                }
            }
            M::Fst | M::Fstp => {
                self.fpu.round = Rounded::Zero;
                if dst != 0 {
                    let r = self.st(0);
                    self.fpu.put(dst, r);
                }
            }
            M::Fxch => {
                let (a, b) = (self.st(0), self.st(other));
                self.fpu.round = Rounded::Zero;
                self.fpu.put(other, a);
                self.fpu.put(0, b);
            }
            M::Fincstp | M::Fdecstp => self.fpu.round = Rounded::Zero,
            M::Fchs | M::Fabs => {
                let a = self.st(0);
                let d = self.fresh();
                let op = if m == M::Fchs { 0x1e614000 } else { 0x1e60c000 };
                self.emit(op | a << 5 | d);
                self.fpu.boxes[d as usize] = self.fpu.boxes[a as usize];
                self.fpu.loose |= (self.fpu.loose >> a & 1) << d;
                self.fpu.short |= (self.fpu.short >> a & 1) << d;
                self.fpu.round = Rounded::Zero;
                self.fpu.put(0, d);
            }
            M::Fsqrt => {
                self.follow_mode();
                self.count_inexact();
                let a = self.st(0);
                let d = self.arithmetic(m, a, 0);
                self.fpu.put(0, d);
            }
            M::Frndint => self.round_to_integral(),
            M::Fxam => {
                let a = self.st(0);
                self.call_unit(request(m, 0, 0, a, 0));
                self.fpu.round = Rounded::Status;
            }
            M::Fprem
            | M::Fprem1
            | M::Fscale
            | M::Fsin
            | M::Fcos
            | M::F2xm1
            | M::Fpatan
            | M::Fyl2x
            | M::Fyl2xp1 => {
                // Boxes the result only if it has to.
                self.follow_mode();
                let a = self.st(0);
                let b = if s.need & 2 != 0 { self.st(1) } else { 0 };
                let d = self.fresh();
                let own = if self.fpu.own_box(d) { unit::OWN } else { 0 };
                self.call_unit(own | request(m, 0, d, a, b));
                self.fpu.round = Rounded::Status;
                self.fpu.put(s.pop, d);
            }
            M::Ftst => {
                let a = self.st(0);
                self.compare(m, a, 0, None);
            }
            M::Fcom
            | M::Fcomp
            | M::Fcompp
            | M::Fucom
            | M::Fucomp
            | M::Fucompp
            | M::Ficom
            | M::Ficomp
            | M::Fcomi
            | M::Fcomip
            | M::Fucomi
            | M::Fucomip => {
                let a = self.st(0);
                let b = if memory {
                    self.addr(i, 0);
                    self.operand(size, matches!(m, M::Ficom | M::Ficomp), true)
                } else if matches!(m, M::Fcompp | M::Fucompp) {
                    self.st(1)
                } else {
                    self.st(other)
                };
                let quiet = matches!(
                    m,
                    M::Fucom | M::Fucomp | M::Fucompp | M::Fucomi | M::Fucomip
                );
                let flags = matches!(m, M::Fcomi | M::Fcomip | M::Fucomi | M::Fucomip);
                let op = match (flags, quiet) {
                    (false, false) => M::Fcom,
                    (false, true) => M::Fucom,
                    (true, false) => M::Fcomi,
                    (true, true) => M::Fucomi,
                };
                self.compare(op, a, b, flags.then_some(nodes[0].live));
            }
            M::Fcmovb
            | M::Fcmovbe
            | M::Fcmove
            | M::Fcmovu
            | M::Fcmovnb
            | M::Fcmovnbe
            | M::Fcmovne
            | M::Fcmovnu => {
                use iced_x86::ConditionCode as C;
                let (a, b) = (self.st(0), self.st(other));
                let d = self.fresh();
                let c = match m {
                    M::Fcmovb => C::b,
                    M::Fcmovnb => C::ae,
                    M::Fcmovbe => C::be,
                    M::Fcmovnbe => C::a,
                    M::Fcmove => C::e,
                    M::Fcmovne => C::ne,
                    M::Fcmovu => C::p,
                    _ => C::np,
                };
                let parity = matches!(c, C::p | C::np);
                if parity {
                    self.emit(0xd53b4203);
                }
                let cc = self.cond(c).unwrap();
                self.emit(rr(0x1e600c00, d, b, a) | cc << 12);
                self.fpu.boxes[d as usize] =
                    self.fpu.boxes[a as usize] | self.fpu.boxes[b as usize];
                self.fpu.loose |= ((self.fpu.loose >> a | self.fpu.loose >> b) & 1) << d;
                if parity {
                    self.emit(0xd51b4203);
                }
                self.fpu.round = Rounded::Zero;
                self.fpu.put(0, d);
            }
            _ => {
                self.follow_mode();
                self.count_inexact();
                let (op, integer) = match m {
                    M::Fadd | M::Faddp => (M::Fadd, false),
                    M::Fsub | M::Fsubp => (M::Fsub, false),
                    M::Fsubr | M::Fsubrp => (M::Fsubr, false),
                    M::Fmul | M::Fmulp => (M::Fmul, false),
                    M::Fdiv | M::Fdivp => (M::Fdiv, false),
                    M::Fdivr | M::Fdivrp => (M::Fdivr, false),
                    M::Fiadd => (M::Fadd, true),
                    M::Fisub => (M::Fsub, true),
                    M::Fisubr => (M::Fsubr, true),
                    M::Fimul => (M::Fmul, true),
                    M::Fidiv => (M::Fdiv, true),
                    _ => (M::Fdivr, true),
                };
                let (a, b) = if memory {
                    self.addr(i, 0);
                    let b = self.operand(size, integer, true);
                    (self.st(0), b)
                } else if dst != 0 {
                    (self.st(dst), self.st(0))
                } else {
                    (self.st(0), self.st(other))
                };
                let d = self.arithmetic(op, a, b);
                self.fpu.put(dst, d);
            }
        }
        if s.free != 0 {
            self.fpu.free(dst);
        }
        self.fpu.pop(s.pop);
        self.fpu.top = (self.fpu.top + s.turn) & 7;
        self.fpu.last = Some((self.x87_opcode, i.ip()));
        if memory {
            self.emit(0xf9000380 | OPERAND << 10);
        }
    }

    fn round_to_integral(&mut self) {
        self.follow_mode();
        self.count_inexact();
        let a = self.st(0);
        self.settle(a);
        let d = self.fresh();
        let r = self.fresh();
        self.emit(0x1e674000 | a << 5 | d); // frintx
        self.emit(rr(FACGT, r, d, a));
        self.emit(bits(5, a));
        self.emit(window(6, 5));
        let slow = self.label();
        self.go(tbz(6, 62), slow);
        let back = self.here();
        self.slow(slow, |s| {
            s.emit(ubfx(6, 5, 52, 11));
            s.emit(0x511ffcc6); // sub w6,w6,#0x7ff
            s.go(cbnz(6), back);
            s.call(request(M::Frndint, 0, d, a, 0), None);
            s.emit(half(5, true, STATUS));
            s.emit(ubfx(5, 5, 9, 1));
            s.emit(from_bits(r, 5));
            s.go(B, back);
        });
        self.fpu.round = Rounded::Bit(r);
        self.fpu.inexact = true;
        self.fpu.put(0, d);
    }
}

/// The address of a load that follows a store to the same place.
fn reads_back(nodes: &[Node]) -> Option<u64> {
    let [a, b, ..] = nodes else {
        return None;
    };
    let place = |i: &Instruction| {
        (
            i.memory_segment(),
            i.memory_base(),
            i.memory_index(),
            i.memory_index_scale(),
            i.memory_displacement64(),
            i.memory_size(),
        )
    };
    (!b.skip
        && b.inst.mnemonic() == M::Fld
        && b.inst.op0_kind() == Op::Memory
        && place(&a.inst) == place(&b.inst))
    .then(|| b.inst.ip())
}

// Instructions that make a region load the vectors, see jit2::import.
fn vectors(words: &[u32]) -> usize {
    let simd = |w: &&u32| matches!((*w >> 25) & 15, 6 | 7 | 14 | 15);
    words.iter().filter(simd).count()
}

/// Repeat a loop of x87 code. Only its first turn has to look at `State`, and
/// only the last one writes it.
pub(in crate::jit2) fn unroll(start: u64, region: &mut crate::jit2::ir::Region) {
    let nodes = &mut region.nodes;
    let turns = (LONGEST / nodes.len().max(1)).min(8);
    if region.end != start || turns < 2 || !alone(nodes) {
        return;
    }
    let Some((last, body)) = nodes.split_last() else {
        return;
    };
    let near = |i: &Instruction| i.is_jcc_short_or_near() || i.is_jmp_short_or_near();
    if !near(&last.inst)
        || body
            .iter()
            .any(|n| n.inst.flow_control() != iced_x86::FlowControl::Next && !near(&n.inst))
    {
        return;
    }
    crate::jit2::ir::repeat(nodes, turns);
}

/// Whether a region could be `alone`.
pub(in crate::jit2) fn alone(nodes: &[Node]) -> bool {
    let x87 = |n: &Node| supports(&n.inst);
    let branch = |i: &Instruction| i.flow_control() != iced_x86::FlowControl::Next;
    nodes.iter().any(x87)
        && nodes
            .iter()
            .all(|n| n.skip || x87(n) || plain(&n.inst) || branch(&n.inst))
}

fn at_top(f: &Stack, mask: u8) -> u8 {
    mask.rotate_left(f.top)
}
