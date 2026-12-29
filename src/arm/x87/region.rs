//! Tier two keeps x87 registers as binary64 values in ARM registers. This is
//! what it calls for everything a double cannot hold or compute exactly, with
//! the software unit as the only definition of every result.
//!
//! Such a register holds a normal number, a zero or an infinity. Any other
//! value is boxed: a quiet NaN with the index of an 80-bit entry in `Fast` and
//! the sign of the value. Renames, FXCH, FCHS and FABS work on both forms, and
//! arithmetic on a box gives a NaN, which sends the operation here.
use super::*;

/// Mode and boxes of the current thread. Only alive inside a region.
#[repr(C)]
#[derive(Clone, Debug)]
pub(crate) struct Fast {
    /// Control word and MXCSR that `gate` was computed for and FPCR obeys now,
    /// or `NEVER`.
    pub(crate) key: u64,
    /// FPCR for the rest of the guest, which rounds as MXCSR says.
    pub(crate) native: u32,
    /// FPCR rounds as the control word says until this region restores it.
    pub(crate) foreign: u32,
    /// Exponent bits a loaded float must have some of. Zero sends every load
    /// here: the control word asks for something other than ARM does.
    pub(crate) gate: u32,
    /// Not zero from the end of one run of x87 code to the start of the next
    /// if `State` lacks the number on top of the stack: TOP and the tags do not
    /// count it. Whoever looks at `State` in between calls `settle`, and so
    /// does the end of a flight.
    pub(crate) late: u64,
    /// That number, as a register holds it. No box changes in the meantime.
    pub(crate) value: u64,
    pub(crate) boxes: [Raw; BOXES],
}

impl Default for Fast {
    fn default() -> Self {
        Self {
            key: NEVER,
            native: 0,
            foreign: 0,
            gate: 0,
            late: 0,
            value: 0,
            boxes: [[0; 10]; BOXES],
        }
    }
}

// The first half is more than the registers that can hold a box, so there is
// always a free one. The region fills the others, one for each register.
const BOXES: usize = 64;
pub(crate) const INLINE: usize = BOXES / 2;
pub(crate) const BOX: u64 = 0x7ff8_0000_0000_0000;
pub(crate) const GATE: u32 = 0x7f00_0000;
/// Matches no control word.
pub(crate) const NEVER: u64 = u64::MAX;
/// Status bit of an exception that the next instruction raises.
const PENDING: u16 = 1 << 7;

/// What to do, in the top bits of a request.
pub(crate) const EXEC: u32 = 0;
/// Only the C1 of an operation that already ran, into x5.
pub(crate) const ROUND: u32 = 1 << 29;
/// Follow a new control word and box the registers of the mask in x5. Leaves
/// x5 nonzero if tier two cannot run in this mode at all.
pub(crate) const MODE: u32 = 2 << 29;
/// The region also has SSE code and gives FPCR back itself.
pub(crate) const LOCAL: u32 = 1;
/// Write everything back as x1..x3 describe.
pub(crate) const RECOVER: u32 = 3 << 29;
/// Box the 80-bit value in x5 and x6.
pub(crate) const LOAD: u32 = 4 << 29;
/// Move the number on top of the stack from `State` to x5, as a double if there
/// is one. x6 is not zero if tier one has to look at this. The trampoline does
/// the ordinary ones, and those of SETTLE.
pub(crate) const TAKE: u32 = LOAD | 1;
/// Bring `State` up to date with a late number.
pub(crate) const SETTLE: u32 = LOAD | 2;
/// Leave the 80-bit value of a register in x5 and x6.
pub(crate) const STORE: u32 = 5 << 29;
/// A memory operand of arithmetic, which keeps a signaling NaN.
pub(crate) const OPERAND: u32 = 6 << 29;
/// EXEC of a product whose operands are also in x5 and x6. The trampoline does
/// the ones that round to a double without coming here.
pub(crate) const PRODUCT: u32 = 7 << 29;

/// Set in a request whose result may use the box of its register.
pub(crate) const OWN: u32 = 1 << 16;

/// An instruction with its operands moved to registers `a` and `b` (or x5 for
/// memory) and its result to `d`.
pub(crate) const fn request(m: M, size: usize, d: u32, a: u32, b: u32) -> u32 {
    let index = if b != 0 { 1 << 13 } else { 0 };
    m as u32 | (size as u32) << 9 | index | d << 17 | a << 21 | b << 25
}

/// The part of the state a region holds elsewhere, as three immediates.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(crate) struct Map {
    /// Register of each slot to write, counted from TOP in `State`.
    pub(crate) regs: [u8; 8],
    /// Slots that became occupied and empty.
    pub(crate) set: u8,
    pub(crate) clear: u8,
    /// How far TOP moved.
    pub(crate) top: u8,
    pub(crate) round: Round,
    /// FPSR may hold a precision exception.
    pub(crate) inexact: bool,
    pub(crate) last: Option<(u16, u64)>,
    /// The region leaves by itself, not by a fault.
    pub(crate) leave: bool,
    pub(crate) completed: u16,
}

/// Where C1 comes from.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(crate) enum Round {
    #[default]
    Status,
    Zero,
    /// Nonzero bits in a register.
    Bit(u8),
    /// The direction in which this request rounded.
    Of(u32),
}

impl Map {
    pub(crate) fn pack(&self) -> [u64; 3] {
        let regs = self
            .regs
            .iter()
            .rev()
            .fold(0, |n, &r| n << 4 | u64::from(r));
        let (kind, round) = match self.round {
            Round::Status => (0, 0),
            Round::Zero => (1, 0),
            Round::Bit(r) => (2, r.into()),
            Round::Of(request) => (3, request),
        };
        let (opcode, ip) = self.last.unwrap_or_default();
        [
            regs | u64::from(self.set) << 32
                | u64::from(self.clear) << 40
                | u64::from(self.top) << 48
                | kind << 52
                | u64::from(self.inexact) << 54
                | u64::from(self.last.is_some()) << 55
                | u64::from(self.leave) << 56,
            u64::from(opcode) | u64::from(self.completed) << 16 | u64::from(round) << 32,
            ip,
        ]
    }

    fn unpack([a, b, ip]: [u64; 3]) -> Self {
        let round = (b >> 32) as u32;
        Self {
            regs: std::array::from_fn(|i| (a >> (4 * i) & 15) as u8),
            set: (a >> 32) as u8,
            clear: (a >> 40) as u8,
            top: (a >> 48 & 7) as u8,
            round: match a >> 52 & 3 {
                0 => Round::Status,
                1 => Round::Zero,
                2 => Round::Bit(round as u8),
                _ => Round::Of(round),
            },
            inexact: a >> 54 & 1 != 0,
            last: (a >> 55 & 1 != 0).then_some((b as u16, ip)),
            leave: a >> 56 & 1 != 0,
            completed: (b >> 16) as u16,
        }
    }
}

/// Registers at the call, as the trampoline in `abi` stores them.
#[repr(C)]
pub(crate) struct Saved {
    x: [u64; 18],
    counter: u64,
    nzcv: u64,
    fpsr: u64,
    fpcr: u64,
    v: [[u64; 2]; 32],
}
pub(crate) const SAVED: usize = size_of::<Saved>();
const _: () = assert!(SAVED == 176 + 512);

impl Saved {
    // Same assignment as jit2::physical.
    fn v(&mut self, r: u32) -> &mut u64 {
        &mut self.v[r as usize + if r < 8 { 0 } else { 14 }][0]
    }
}

fn decode(boxes: &[Raw; BOXES], bits: u64) -> Raw {
    if bits << 1 > 0xffe0 << 48 {
        // Whole fields: a byte written alone would delay the next read.
        let (m, e) = split(boxes[bits as usize % BOXES]);
        pack(m, e ^ (bits >> 48) as u16 & number::SIGN)
    } else {
        number::real(bits, 8).0
    }
}

/// The double equal to `v`, if there is one a register may hold.
fn double(v: Raw) -> Option<u64> {
    let (m, e) = split(v);
    let sign = u64::from(e & number::SIGN) << 48;
    let e = e & SPECIAL;
    if m == 0 && e == 0 {
        return Some(sign);
    }
    if e == SPECIAL {
        return (m == INTEGER).then_some(sign | 0x7ff0 << 48);
    }
    let exp = i32::from(e) - 15360;
    (m >= INTEGER && m & 0x7ff == 0 && (1..2047).contains(&exp))
        .then_some(sign | (exp as u64) << 52 | (m << 1) >> 12)
}

/// What register `d` of a request holds for `v`.
fn encode(cpu: &mut Cpu, saved: &mut Saved, v: Raw, own: Option<u32>) -> u64 {
    if cpu.x87_fast.gate != 0
        && let Some(bits) = double(v)
    {
        return bits;
    }
    let (m, e) = split(v);
    let sign = u64::from(e & number::SIGN) << 48;
    let positive = pack(m, e & SPECIAL);
    if let Some(d) = own {
        let n = INLINE + d as usize;
        cpu.x87_fast.boxes[n] = positive;
        return BOX | n as u64 | sign;
    }
    // Every register that may hold a box, live or not.
    let mut taken = 0u64;
    for r in 0..16 {
        let bits = *saved.v(r);
        if bits << 1 > 0xffe0 << 48 {
            taken |= 1 << (bits % BOXES as u64);
        }
    }
    let free = (!taken).trailing_zeros() as usize;
    debug_assert!(free < INLINE);
    cpu.x87_fast.boxes[free] = positive;
    BOX | free as u64 | sign
}

// Returns whether the trampoline loads the new FPCR, and whether it stays until
// the next code that needs the vectors or FPCR.
fn mode(cpu: &mut Cpu, saved: &mut Saved, local: bool) -> u32 {
    let cw = cpu.x87_control as u16;
    let masked = cw & 0x3f == 0x3f;
    let double = cw & 0x300 == 0x200;
    // Both count the modes from the other end.
    let rounding = |rc: u64| (rc & 1) << 23 | (rc & 2) << 21;
    let native = saved.fpcr & !(3 << 22) | rounding(cpu.mxcsr >> 13);
    let fpcr = native & !(3 << 22) | rounding(u64::from(cw >> 10));
    let foreign = masked && double && fpcr != native;
    cpu.x87_fast.gate = if masked && double { GATE } else { 0 };
    cpu.x87_fast.native = native as u32;
    cpu.x87_fast.foreign = u32::from(foreign && local);
    cpu.x87_fast.key = if masked && !(foreign && local) {
        u64::from(cw) | (cpu.mxcsr & 0xffff) << 16
    } else {
        NEVER
    };
    saved.fpcr = if foreign { fpcr } else { native };
    if foreign && !local && cpu.jit.saved_vectors == 0 {
        // Whatever needs the vectors next also needs the other FPCR, and
        // loads both.
        for n in 0..16 {
            let q = match n {
                0..=5 => n + 16,
                6..=13 => n + 2,
                _ => n + 16,
            };
            cpu.ymm[n][..2].copy_from_slice(&saved.v[q]);
        }
        cpu.jit.saved_vectors = 1;
    }
    let mask = std::mem::replace(&mut saved.x[5], u64::from(!masked));
    if cpu.x87_fast.gate == 0 {
        for r in (0..16).filter(|r| mask >> r & 1 != 0) {
            let bits = *saved.v(r);
            if bits << 1 <= 0xffe0 << 48 {
                let raw = decode(&cpu.x87_fast.boxes, bits);
                *saved.v(r) = encode(cpu, saved, raw, None);
            }
        }
    }
    match (foreign, local) {
        (false, _) => 0,
        (true, true) => 1,
        (true, false) => 3,
    }
}

/// Put a late number where everybody but a region looks for it.
#[inline]
pub(crate) fn settle(cpu: &mut Cpu) {
    if cpu.x87_fast.late != 0 {
        push(cpu);
    }
}

#[cold]
fn push(cpu: &mut Cpu) {
    let raw = decode(&cpu.x87_fast.boxes, cpu.x87_fast.value);
    cpu.x87_fast.late = 0;
    let s = &mut cpu.x87;
    let (top, c1) = ((s.top() + 7) & 7, s.status & C1);
    s.set_top(top);
    s.status |= c1;
    s.used |= 1 << top;
    s.stack[top] = raw;
}

fn take(cpu: &mut Cpu, saved: &mut Saved) {
    let s = &mut cpu.x87;
    let top = s.top();
    let leave = s.status & PENDING != 0 || s.used >> top & 1 == 0;
    saved.x[6] = leave.into();
    if leave {
        return;
    }
    let (raw, c1) = (s.stack[top], s.status & C1);
    s.used &= !(1 << top);
    s.set_top(top + 1);
    s.status |= c1;
    saved.x[5] = double(raw).unwrap_or_else(|| encode(cpu, saved, raw, None));
}

/// The opposite of `settle`, for checks: what the region before could have
/// left. A number no double holds goes to box `n`.
pub(crate) fn unsettle(cpu: &mut Cpu, n: usize) {
    let s = &mut cpu.x87;
    let (top, c1) = (s.top(), s.status & C1);
    if s.status & PENDING != 0 || s.used >> top & 1 == 0 {
        return;
    }
    let raw = s.stack[top];
    s.used &= !(1 << top);
    s.set_top(top + 1);
    s.status |= c1;
    cpu.x87_fast.late = 1;
    cpu.x87_fast.value = double(raw).unwrap_or_else(|| {
        let (m, e) = split(raw);
        cpu.x87_fast.boxes[n] = pack(m, e & SPECIAL);
        BOX | n as u64 | u64::from(e & number::SIGN) << 48
    });
}

/// Run a request on a stack of its own. Returns C1.
fn exec(cpu: &mut Cpu, saved: &mut Saved, request: u32, commit: bool) -> u16 {
    let field = |at: u32| request >> at & 15;
    let (d, a, b) = (field(17), field(21), field(25));
    let code = request & 0xffff;
    let m = M::try_from((code & 0x1ff) as usize).unwrap();
    let own = (request & OWN != 0).then_some(d);
    let cw = cpu.x87_control as u16;
    let read = |saved: &mut Saved, cpu: &Cpu, r: u32| match r {
        0 => [0; 10],
        _ => decode(&cpu.x87_fast.boxes, *saved.v(r)),
    };
    // The usual ones need no stack. Every exception is masked here.
    match m {
        M::Fadd | M::Fsub | M::Fsubr | M::Fmul | M::Fdiv | M::Fdivr | M::Fsqrt => {
            let x = read(saved, cpu, a);
            let (v, f) = if m == M::Fsqrt {
                number::sqrt(x, cw)
            } else {
                let y = read(saved, cpu, b);
                number::arithmetic(m, x, y, cw)
            };
            if commit {
                cpu.x87.status = cpu.x87.status & !C1 | f;
                let bits = encode(cpu, saved, v, own);
                *saved.v(d) = bits;
                saved.x[5] = bits;
            }
            return f & C1;
        }
        M::Fst | M::Fist | M::Fisttp => {
            let x = read(saved, cpu, a);
            let size = (code >> 9 & 15) as usize;
            let (n, f) = match m {
                M::Fst => number::to_real(x, size, cw),
                M::Fist => number::to_int(x, size, cw),
                _ => number::to_int(x, size, cw | 0xc00),
            };
            if commit {
                // A store that faults now has to leave the C1 of the
                // instruction before.
                cpu.x87.status |= f & !C1;
                saved.x[5] = n;
                if m != M::Fst {
                    *saved.v(d) = u64::from(f & C1 != 0);
                }
            }
            return f & C1;
        }
        M::Fcom | M::Fucom | M::Ftst | M::Fcomi | M::Fucomi => {
            let (x, y) = (read(saved, cpu, a), read(saved, cpu, b));
            let (cc, f) = math::compare(x, y, matches!(m, M::Fucom | M::Fucomi));
            if commit {
                let status = cpu.x87.status & !C1 | f;
                if matches!(m, M::Fcomi | M::Fucomi) {
                    cpu.x87.status = status;
                    // Same as Cpu::set_flags. Parity lives in x15 here.
                    let f = u64::from(cc >> 8);
                    saved.nzcv = (f & 0xc0) << 24 | (!f & 1) << 29;
                    saved.x[15] = u64::from(f & 4 == 0);
                } else {
                    cpu.x87.status = status & !(C0 | C2 | C3) | cc;
                }
            }
            return 0;
        }
        M::Fprem => {
            let (x, y) = (read(saved, cpu, a), read(saved, cpu, b));
            let (v, f) = remainder(x, y);
            cpu.x87.status = cpu.x87.status & !(C0 | C1 | C2 | C3) | f;
            *saved.v(d) = encode(cpu, saved, v, own);
            return 0;
        }
        _ => {}
    }
    let mut s = State {
        status: cpu.x87.status & !TOP,
        ..State::default()
    };
    for (slot, r) in [(0, a), (1, b)] {
        if r != 0 {
            s.stack[slot] = decode(&cpu.x87_fast.boxes, *saved.v(r));
            s.used |= 1 << slot;
        }
    }
    let mut area = [0; 10];
    area[..8].copy_from_slice(&saved.x[5].to_le_bytes());
    unsafe { math::step(&mut s, cw, 0, &mut area, code, &mut None) };
    let c1 = s.status & C1;
    if !commit {
        return c1;
    }
    let top = s.top();
    cpu.x87.status = s.status & !TOP | cpu.x87.status & TOP;
    if d != 0 {
        let bits = encode(cpu, saved, s.stack[top], own);
        *saved.v(d) = bits;
        saved.x[5] = bits;
    }
    c1
}

/// Bring `State` up to date. This is also what the inline write-back does.
fn recover(cpu: &mut Cpu, saved: &mut Saved) {
    let map = Map::unpack([saved.x[1], saved.x[2], saved.x[3]]);
    let c1 = match map.round {
        Round::Status => cpu.x87.status & C1,
        Round::Zero => 0,
        Round::Bit(r) => u16::from(*saved.v(r.into()) != 0) << 9,
        Round::Of(request) => exec(cpu, saved, request, false),
    };
    let top = cpu.x87.top();
    for (n, &r) in map.regs.iter().enumerate().filter(|(_, r)| **r != 0) {
        cpu.x87.stack[(top + n) & 7] = decode(&cpu.x87_fast.boxes, *saved.v(r.into()));
    }
    let s = &mut cpu.x87;
    s.used = s.used & !map.clear.rotate_left(top as u32) | map.set.rotate_left(top as u32);
    s.set_top(top + usize::from(map.top));
    s.status |= c1;
    if map.inexact {
        s.status |= (saved.fpsr as u16 & 16) << 1;
    }
    if let Some((opcode, ip)) = map.last {
        s.opcode = opcode;
        s.ip = ip;
    }
    if map.leave {
        cpu.trap = 1;
        cpu.fault = 0;
        cpu.completed = map.completed.into();
    }
}

pub(crate) unsafe extern "C" fn assist(cpu: &mut Cpu, saved: &mut Saved, request: u32) -> u32 {
    let field = |at: u32| request >> at & 15;
    let own = (request & OWN != 0).then_some(field(17));
    match request & 7 << 29 {
        EXEC => {
            exec(cpu, saved, request, true);
        }
        ROUND => saved.x[5] = exec(cpu, saved, request, false).into(),
        MODE => return mode(cpu, saved, request & LOCAL != 0),
        RECOVER => recover(cpu, saved),
        LOAD if request == TAKE => take(cpu, saved),
        LOAD if request == SETTLE => settle(cpu),
        LOAD => {
            let raw = pack(saved.x[5], saved.x[6] as u16);
            *saved.v(field(17)) = encode(cpu, saved, raw, None);
        }
        STORE => {
            let (m, e) = split(decode(&cpu.x87_fast.boxes, *saved.v(field(21))));
            saved.x[5] = m;
            saved.x[6] = e.into();
        }
        OPERAND => {
            let m = M::try_from((request & 0x1ff) as usize).unwrap();
            let mut bits = saved.x[5];
            let size = (request >> 9 & 15) as usize;
            let (raw, f) = unsafe { math::input((&raw mut bits).cast(), size, m) };
            cpu.x87.status |= f;
            *saved.v(field(17)) = encode(cpu, saved, raw, own);
        }
        _ => unreachable!(),
    }
    0
}
