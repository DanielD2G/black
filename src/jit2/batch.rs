//! Run a loop that converts one array element per turn a batch at a time.
//!
//! Compilers keep such loops scalar when they cannot tell that the arrays are
//! apart, or because SSE2 has no matching operation: swapping the channels of
//! a picture, or widening its bytes. The batch goes in front of the ordinary
//! loop, tests the addresses at run time and leaves every register and flag as
//! the same number of turns would. The last turns always run in the ordinary
//! loop, which is also what completes the instruction flow around it.
//!
//! A fault in a batch leaves at the start of the loop, before any register
//! has changed. The baseline then runs the turns one by one and faults at the
//! exact access. Storing the same elements twice is harmless, because a batch
//! never writes over an element that it still has to read.
use super::{Emit, ExitKind, Instruction, M, OpKind, R, gpr};
use crate::wow::Decoder;
use iced_x86::{Code, DecoderOptions, FlowControl, RflagsBits as F};

// Instructions in front of the jump.
const LONGEST: usize = 12;
const ISHLD: u32 = 0xd50339bf;
const ISHST: u32 = 0xd5033abf;
// v0..v7 hold the elements, v8..v11 narrow data. v12 is scratch, as is v13
// until it and the next two take the constants.
const NARROW: u32 = 8;
const SPARE: u32 = 12;
// x5 and x6 are the host addresses of both arrays.
const FROM: u32 = 5;
const TO: u32 = 6;

#[cfg(test)]
thread_local! {
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    pub(super) static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// BLACK_N2_LOOPS=0 keeps every loop at one element per turn.
pub(super) fn enabled() -> bool {
    #[cfg(test)]
    if OFF.get() {
        return false;
    }
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var("BLACK_N2_LOOPS").as_deref() != Ok("0"));
    *ON
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Array {
    base: R,
    offset: i64,
    bytes: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Left(u32),
    Right(u32),
    Arithmetic(u32),
    Rotate(u32), // to the right
    Reverse,
    Not,
    Negate,
    // A lane-wise operation with a constant.
    Constant(u32, u64),
}

#[derive(Debug)]
struct Plan {
    from: Array,
    signed: bool,
    to: Array,
    value: R,
    steps: Vec<Step>,
    // Every update of a pointer or of the counter, in program order.
    updates: Vec<Instruction>,
    counter: R,
    // Instructions per turn, to compare the exact number of steps.
    #[cfg(test)]
    turns: u32,
}

fn number(r: R) -> usize {
    r.full_register().number()
}

// The first eight 8-bit names cover AH..BH, which are not a low lane.
fn low(r: R, of: R) -> bool {
    r.is_gpr() && !matches!(r, R::AH | R::BH | R::CH | R::DH) && r.full_register() == of
}

// The change to a 64-bit register, or to the 32-bit register of a counter.
fn update(i: &Instruction) -> Option<(R, i64)> {
    let r = i.op0_register();
    if i.op0_kind() != OpKind::Register || !(r.is_gpr64() || r.is_gpr32()) || i.has_lock_prefix() {
        return None;
    }
    let delta = match i.mnemonic() {
        M::Lea => {
            if !r.is_gpr64() || i.memory_base() != r || i.memory_index() != R::None {
                return None;
            }
            i.memory_displacement64() as i64
        }
        M::Inc => 1,
        M::Dec => -1,
        M::Add => i.try_immediate(1).ok()? as i64,
        M::Sub => (i.try_immediate(1).ok()? as i64).checked_neg()?,
        _ => return None,
    };
    (delta.unsigned_abs() < 1 << 20).then_some((r, delta))
}

fn step(i: &Instruction, bits: u32) -> Option<Step> {
    let constant = || i.try_immediate(1).ok();
    let count = || Some(constant()? as u32 & (bits - 1));
    Some(match i.mnemonic() {
        M::Shl | M::Sal => Step::Left(count()?),
        M::Shr => Step::Right(count()?),
        M::Sar => Step::Arithmetic(count()?),
        M::Ror => Step::Rotate(count()?),
        M::Rol => Step::Rotate((bits - count()?) & (bits - 1)),
        M::Bswap => Step::Reverse,
        M::Not => Step::Not,
        M::Neg => Step::Negate,
        M::And => Step::Constant(0x4e201c00, constant()?),
        M::Or => Step::Constant(0x4ea01c00, constant()?),
        M::Xor => Step::Constant(0x6e201c00, constant()?),
        M::Add => Step::Constant(0x4ea08400, constant()?),
        M::Sub => Step::Constant(0x6ea08400, constant()?),
        _ => return None,
    })
}

fn array(i: &Instruction, moved: &[i64; 16]) -> Option<Array> {
    let base = i.memory_base();
    if !base.is_gpr64()
        || base == R::RSP
        || i.memory_index() != R::None
        || matches!(i.segment_prefix(), R::FS | R::GS)
    {
        return None;
    }
    let offset = moved[number(base)].checked_add(i.memory_displacement64() as i64)?;
    (offset.unsigned_abs() < 1 << 20).then_some(Array {
        base,
        offset,
        bytes: i.memory_size().size() as u32,
    })
}

mod fill;

fn detect<B: AsRef<[u8]>>(
    start: u64,
    fetch: &mut impl FnMut(u64) -> Option<B>,
) -> Option<Vec<Instruction>> {
    let mut ip = start;
    let mut nodes = Vec::with_capacity(LONGEST);
    loop {
        let bytes = fetch(ip)?;
        let i = Decoder::with_ip(64, bytes.as_ref(), ip, DecoderOptions::NONE).decode();
        if matches!(i.code(), Code::Jne_rel8_64 | Code::Jne_rel32_64) {
            if i.near_branch_target() != start {
                return None;
            }
            break;
        }
        if i.is_invalid() || i.flow_control() != FlowControl::Next || nodes.len() == LONGEST {
            return None;
        }
        ip = i.next_ip();
        nodes.push(i);
    }
    Some(nodes)
}

impl Plan {
    fn new(nodes: &[Instruction]) -> Option<Self> {
        let mut moved = [0i64; 16];
        let mut value = None;
        let (mut from, mut to, mut signed) = (None, None, false);
        let mut steps = Vec::new();
        let mut updates = Vec::new();
        // The last instructions to define ZF, and CF which INC and DEC keep.
        let (mut counter, mut carry) = (None, true);
        for i in nodes {
            let r = i.op0_register();
            if i.op0_kind() == OpKind::Memory {
                let (mut target, v) = (array(i, &moved)?, value?);
                target.bytes = i.op1_register().size() as u32;
                if i.mnemonic() != M::Mov
                    || i.op1_kind() != OpKind::Register
                    || !low(i.op1_register(), v)
                    || to.replace(target).is_some()
                {
                    return None;
                }
                continue;
            }
            if i.op_count() == 2 && i.op1_kind() == OpKind::Memory && i.mnemonic() != M::Lea {
                let wide = r.is_gpr64() && i.memory_size().size() == 8;
                signed = matches!(i.mnemonic(), M::Movsx);
                if !matches!(i.mnemonic(), M::Mov | M::Movzx | M::Movsx)
                    || !(r.is_gpr32() || wide)
                    || moved[number(r)] != 0
                    || i.memory_base() == r.full_register()
                    || from.replace(array(i, &moved)?).is_some()
                {
                    return None;
                }
                value = Some(r.full_register());
                continue;
            }
            if i.mnemonic() == M::Nop {
                continue;
            }
            if value == Some(r.full_register()) {
                let bits = if from?.bytes == 8 { 64 } else { 32 };
                if to.is_some() || r.size() * 8 != bits {
                    return None;
                }
                steps.push(step(i, bits as u32)?);
                if i.rflags_modified() != 0 {
                    (counter, carry) = (None, false);
                }
                continue;
            }
            let (r, delta) = update(i)?;
            moved[number(r)] += delta;
            updates.push(*i);
            if i.rflags_modified() & F::ZF != 0 {
                carry |= i.rflags_modified() & F::CF != 0;
                counter = Some(r);
            } else if counter.is_some_and(|c| c.full_register() == r.full_register()) {
                return None; // LEA of the counter after its flags
            }
        }
        let (from, to, value, counter) = (from?, to?, value?, counter?);
        let full = counter.full_register();
        let alone = |r: R| r != full && r != value;
        // Only the counter may be a 32-bit register, and it only counts.
        let plain = updates.iter().all(|i| {
            let r = i.op0_register();
            if r.full_register() == full {
                r == counter && i.mnemonic() != M::Lea
            } else {
                r.is_gpr64() && r != R::RSP
            }
        });
        let bits = if from.bytes == 8 { 8 } else { 4 };
        let constants = steps
            .iter()
            .filter(|s| matches!(s, Step::Constant(..)))
            .count();
        (carry
            && plain
            && full != R::RSP
            && moved[number(full)] == -1
            && alone(from.base)
            && alone(to.base)
            && to.bytes <= bits
            && (to.bytes == 8) == (from.bytes == 8)
            && moved[number(from.base)] == i64::from(from.bytes)
            && moved[number(to.base)] == i64::from(to.bytes)
            && constants <= 3)
            .then_some(Self {
                from,
                signed,
                to,
                value,
                steps,
                updates,
                counter,
                #[cfg(test)]
                turns: nodes.len() as u32 + 1,
            })
    }

    fn wide(&self) -> bool {
        self.from.bytes == 8
    }

    // Eight vectors of elements.
    fn count(&self) -> u32 {
        if self.wide() { 16 } else { 32 }
    }

    fn emit(&self, e: &mut Emit, start: u64) {
        let count = self.count();
        let (load, store) = (count * self.from.bytes, count * self.to.bytes);
        let wide = u32::from(self.counter.is_gpr64()) << 31;
        let mut ordinary = Vec::new();
        // Leave at least one turn, whose jump then falls through or repeats.
        e.emit(0x51000410 | wide | gpr(self.counter) << 5); // sub w16,counter,#1
        e.emit(0xd340fe10 | count.trailing_zeros() << 16); // lsr x16,x16,#count
        ordinary.push(e.words.len());
        e.emit(0xb4000010); // cbz x16,ordinary
        for (reg, array) in [(FROM, self.from), (TO, self.to)] {
            e.emit(0x8b000360 | gpr(array.base) << 16 | reg); // add reg,x27,base
            e.add_const(reg, reg, array.offset, true);
        }
        // The arrays may be as close as one batch. Reject a little more than
        // that, so that one power of two covers both directions.
        let span = (load + store).next_power_of_two();
        e.emit(0xcb0500d0); // sub x16,x6,x5
        e.add_const(16, 16, i64::from(span - load), true);
        e.emit(0xd340fe10 | span.trailing_zeros() << 16); // lsr x16,x16,#span
        let near = e.words.len();
        e.emit(0xb4000010); // cbz x16,near
        let body = e.words.len();
        self.batch(e);
        #[cfg(test)]
        e.steps(count * self.turns);
        e.exit(ExitKind::Direct(start), None);
        patch(e, near);
        if load == store {
            // Converting in place is safe while no part of a batch can fault
            // after another part was stored.
            e.emit(0xcb0500d0); // sub x16,x6,x5
            ordinary.push(e.words.len());
            e.emit(0xb5000010); // cbnz x16,ordinary
            e.add_const(16, TO, i64::from(store - 1), true);
            e.emit(0xca060210); // eor x16,x16,x6
            e.emit(0xd34cfe10); // lsr x16,x16,#12
            ordinary.push(e.words.len());
            e.emit(0xb5000010); // cbnz x16,ordinary
            let delta = body.wrapping_sub(e.words.len()) as u32 & 0x3ffffff;
            e.emit(0x14000000 | delta);
        } else {
            ordinary.push(near);
            e.words[near] &= !(0x7ffff << 5);
        }
        for at in ordinary {
            patch(e, at);
        }
    }

    fn batch(&self, e: &mut Emit) {
        let count = self.count();
        let wide = self.wide();
        let ordered = crate::tso::mode() != 0;
        self.load(e);
        // Like the ordered loads and stores of the ordinary loop, for the
        // batch as a whole: after all earlier accesses, before all later ones.
        if ordered {
            e.emit(ISHLD);
        }
        self.widen(e);
        let mut constant = 13;
        for s in &self.steps {
            if let Step::Constant(_, value) = *s {
                let value = if wide { value } else { value & 0xffff_ffff };
                e.imm(16, value);
                e.emit(if wide { 0x4e080e00 } else { 0x4e040e00 } | constant); // dup vN,x16
                constant += 1;
            }
        }
        constant = 13;
        for s in &self.steps {
            for v in 0..8 {
                s.emit(e, v, wide, constant);
            }
            constant += u32::from(matches!(s, Step::Constant(..)));
        }
        // The value register still shows the last element after the loop.
        e.emit(if wide { 0x4e183c00 } else { 0x0e1c3c00 } | 7 << 5 | gpr(self.value));
        let source = self.narrow(e);
        if ordered {
            e.emit(ISHST);
        }
        for pair in 0..count * self.to.bytes / 32 {
            let v = source + 2 * pair;
            // stp q,q,[x6,#32*pair]
            e.raw_access(0xad000000 | (2 * pair) << 15 | (v + 1) << 10 | TO << 5 | v);
        }
        // All turns but the last only move the registers. The last one also
        // leaves the flags.
        for i in &self.updates {
            let (r, delta) = update(i).unwrap();
            let delta = delta * i64::from(count - 1);
            e.add_const(gpr(r), gpr(r), delta, r.is_gpr64());
        }
        let ip = e.ip;
        for i in &self.updates {
            let done = e.select(i, i.rflags_modified(), false);
            debug_assert!(done);
        }
        e.ip = ip;
    }

    fn load(&self, e: &mut Emit) {
        let first = if self.from.bytes < 4 { NARROW } else { 0 };
        for pair in 0..self.count() * self.from.bytes / 32 {
            let v = first + 2 * pair;
            // ldp q,q,[x5,#32*pair]
            e.raw_access(0xad400000 | (2 * pair) << 15 | (v + 1) << 10 | FROM << 5 | v);
        }
    }

    fn widen(&self, e: &mut Emit) {
        let sign = if self.signed { 0x0f00a400 } else { 0x2f00a400 };
        // [su]shll and [su]shll2, both without a shift
        let mut both = |size: u32, from: u32, to: u32| {
            e.emit(sign | size << 19 | from << 5 | to);
            e.emit(sign | 1 << 30 | size << 19 | from << 5 | (to + 1));
        };
        match self.from.bytes {
            1 => {
                for n in 0..2 {
                    both(1, NARROW + n, SPARE);
                    both(2, SPARE, 4 * n);
                    both(2, SPARE + 1, 4 * n + 2);
                }
            }
            2 => (0..4).for_each(|n| both(2, NARROW + n, 2 * n)),
            _ => {}
        }
    }

    fn narrow(&self, e: &mut Emit) -> u32 {
        if self.to.bytes >= 4 {
            return 0;
        }
        for n in 0..4 {
            // uzp1 v.8h
            e.emit(0x4e401800 | (2 * n + 1) << 16 | (2 * n) << 5 | (NARROW + n));
        }
        if self.to.bytes == 1 {
            for n in 0..2 {
                let from = NARROW + 2 * n;
                e.emit(0x4e001800 | (from + 1) << 16 | from << 5 | (NARROW + n)); // uzp1 v.16b
            }
        }
        NARROW
    }
}

impl Step {
    fn emit(self, e: &mut Emit, v: u32, wide: bool, constant: u32) {
        let bits = if wide { 64 } else { 32 };
        let (rd, rn) = (v, v << 5);
        let right = |op: u32, n: u32| op | (2 * bits - n) << 16 | rn;
        match self {
            Self::Left(0) | Self::Right(0) | Self::Arithmetic(0) | Self::Rotate(0) => {}
            Self::Left(n) => e.emit(0x4f005400 | (bits + n) << 16 | rn | rd),
            Self::Right(n) => e.emit(right(0x6f000400, n) | rd),
            Self::Arithmetic(n) => e.emit(right(0x4f000400, n) | rd),
            Self::Rotate(n) => {
                e.emit(right(0x6f000400, n) | SPARE); // ushr
                e.emit(0x6f005400 | (2 * bits - n) << 16 | rn | SPARE); // sli
                e.emit(0x4ea01c00 | SPARE << 16 | SPARE << 5 | rd); // mov
            }
            Self::Reverse if wide => e.emit(0x4e200800 | rn | rd), // rev64
            Self::Reverse => e.emit(0x6e200800 | rn | rd),         // rev32
            Self::Not => e.emit(0x6e205800 | rn | rd),
            Self::Negate => e.emit(if wide { 0x6ee0b800 } else { 0x6ea0b800 } | rn | rd),
            Self::Constant(op, _) => {
                // Only additions and subtractions have a lane size.
                let size = u32::from(wide && op & 0x400 == 0x400 && op & 0x8000 != 0) << 22;
                e.emit(op | size | constant << 16 | rn | rd);
            }
        }
    }
}

// Aim an earlier CBZ or CBNZ at the next word.
fn patch(e: &mut Emit, at: usize) {
    e.words[at] |= ((e.words.len() - at) as u32) << 5;
}

/// Emit the batch in front of a region that starts with such a loop.
pub(super) fn emit<B: AsRef<[u8]>>(
    e: &mut Emit,
    start: u64,
    fetch: &mut impl FnMut(u64) -> Option<B>,
) {
    // A schedule that counts every block cannot skip any.
    if !(e.coarse || e.unbounded) || crate::tso::mode() > 1 || !enabled() {
        return;
    }
    let Some(nodes) = detect(start, fetch) else {
        return;
    };
    if let Some(plan) = Plan::new(&nodes) {
        e.ip = start;
        plan.emit(e, start);
    } else if let Some(fill) = fill::Fill::new(&nodes) {
        e.ip = start;
        fill.emit(e, start);
    }
}

#[cfg(test)]
mod tests;
