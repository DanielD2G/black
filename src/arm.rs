mod adx;
mod bit_string;
mod bmi;
pub(crate) mod branches;
mod counter;
pub(crate) mod division;
mod double_shift;
mod exchange;
mod flags;
pub(crate) mod fragment;
mod frame;
pub(crate) mod gate;
mod import;
pub(crate) mod inspect;
mod order;
mod relative;
mod repeat;
mod ring;
mod segments;
mod shifted;
pub(crate) mod vector;
pub(crate) mod x87;
mod xsave;
use crate::native::{FaultSite, Native};
use crate::pe::Result;
use crate::wow::Decoder;
use iced_x86::{
    ConditionCode as Cond, DecoderOptions, Instruction, Mnemonic as M, OpKind as Op, Register as R,
};

const FLAGS: u32 = 16;
const PARITY: u32 = 17;
const USER_FLAGS: u32 = std::mem::offset_of!(crate::native::Cpu, user_flags) as u32 / 8;
const FAULT: u32 = 19;
const DONE: u32 = 20;
const TRAP: u32 = 21;
const RSP: u32 = 4;
const RET: u32 = 0xd65f03c0;
const A: u32 = 5;
const B: u32 = 6;
const OUT: u32 = 7;
const VA: u32 = 12;
const PTR: u32 = 13;
// JIT ABI: x0 Cpu, x4 Dispatch, x12 guest VA, x27 BASE, x20/x21 budget/steps.
// x13 holds BASE + VA for instructions without register-offset addressing.
// A2 can allocate x19, x22..x26, x28 (callee-saved), x1..x3 across ordinary instructions
// only (helper calls use AAPCS64). x18 belongs to the platform.
const JIT_BASE: u32 = 27;
const CF: u64 = 1 << 29;

pub struct Block {
    pub(crate) mixed: std::cell::OnceCell<Box<Native>>,
    pub code: Native,
    pub bytes: Box<[u8]>,
    pub count: u32,
    pub slots: u32,
}

impl Block {
    // A watched store exits before it mutates memory. Only its retry and
    // writable mixed pages need a version that ends at the first store.
    // Keep this version unlinked, for exactly the lifetime of these bytes.
    pub(crate) fn through_store(
        &self,
        ip: u64,
        pages: &mut crate::native::Pages,
        table: &mut crate::native::Dispatch,
    ) -> Result<&Native> {
        if let Some(code) = self.mixed.get() {
            return Ok(code);
        }
        let (_, block) = translate(ip, &self.bytes, true, pages, table, &Default::default())?
            .next()
            .ok_or("missing store retry translation")?;
        Ok(self.mixed.get_or_init(|| Box::new(block.code)))
    }
}
#[derive(Clone, Copy, Default)]
struct XmmCache {
    valid: u8,
    zero_from: Option<u8>,
}

#[derive(Clone, Copy)]
enum Branch {
    Condition(u32),
    SavedZero(bool),
}

impl Branch {
    fn word(self, offset: u32, invert: bool) -> u32 {
        let op = match self {
            Self::Condition(cc) => 0x54000000 | (cc ^ u32::from(invert)),
            Self::SavedZero(set) => 0x36f00009 | (u32::from(set ^ invert) << 24),
        };
        op | (offset << 5)
    }
}

#[derive(Default)]
struct Emit {
    tso: bool,
    words: Vec<u32>,
    faults: Vec<FaultSite>,
    wrote: bool,
    dispatch: bool,
    pause: bool,
    entry: u64,
    jcc: Option<(Branch, u64, u64)>,
    counted: Option<u64>,
    saved_zero: Option<usize>,
    direct: Option<u64>,
    indirect_call: Option<import::Call>,
    register_jump: bool,
    ip: u64,
    count: u64,
    flag_words: Option<std::ops::Range<usize>>,
    nzcv: Option<M>,
    forwarded: Option<(usize, u32, u32)>,
    // V16..23 mirror MMX writes only between consecutive packed operations.
    mmx_chain: Option<(usize, u8)>,
    x87_checked: bool,
    // For a trace, where no other vector operation checks that its operand is aligned.
    unaligned: bool,
    // Valid low bytes of XMM0..15 mirrored in caller-saved V16..31 within this block.
    xmm_cache: [XmmCache; 16],
    xmm_address: Option<(u64, R, R, u32, i64)>,
}

fn shift_immediate(i: &Instruction, w: usize) -> Option<u32> {
    let mask = if w == 8 { 63 } else { 31 };
    i.try_immediate(1).ok().map(|n| n as u32 & mask)
}

fn high(r: R) -> bool {
    matches!(r, R::AH | R::BH | R::CH | R::DH)
}
fn slot(r: R) -> Result<u32> {
    if !r.is_gpr() {
        return Err(format!("register {r:?}"));
    }
    Ok(r.full_register().number() as u32)
}
fn width(i: &Instruction, k: u32) -> Result<usize> {
    let w = match i.op_kind(k) {
        Op::Register => i.op_register(k).size(),
        Op::Memory => i.memory_size().size(),
        _ => return Err("expected integer operand".into()),
    };
    if !matches!(w, 1 | 2 | 4 | 8) {
        return Err(format!("width {w}"));
    }
    Ok(w)
}

impl Emit {
    fn emit(&mut self, v: u32) {
        self.words.push(v)
    }
    fn imm(&mut self, d: u32, v: u64) {
        if v <= 0xffff {
            self.emit(0xd2800000 | (v as u32) << 5 | d);
            return;
        }
        let (op, bits) = if v >> 32 == 0 && (v >> 16 == 0xffff || v as u16 == u16::MAX) {
            (0x12800000, u64::from(!(v as u32)))
        } else if !v >> 32 == 0 || v as u32 == u32::MAX {
            (0x92800000, !v)
        } else {
            (0xd2800000, v)
        };
        let start = bits.trailing_zeros() & 48;
        let first = (bits >> start) as u16;
        let mut rest = bits ^ (u64::from(first) << start);
        if rest != 0 {
            // A single circular run of ones is an ORR immediate with a 64-bit element.
            let edge = v & !v.rotate_left(1);
            if edge.is_power_of_two() {
                let rotation = edge.trailing_zeros().wrapping_neg() & 63;
                self.emit(0xb24003e0 | rotation << 16 | (v.count_ones() - 1) << 10 | d);
                return;
            }
        }
        self.emit(op | start << 17 | u32::from(first) << 5 | d);
        while rest != 0 {
            let shift = rest.trailing_zeros() & 48;
            let part = (v >> shift) as u16;
            self.emit(0xf2800000 | shift << 17 | u32::from(part) << 5 | d);
            rest &= !(0xffffu64 << shift);
        }
    }
    fn rr(&mut self, op: u32, d: u32, a: u32, b: u32) {
        self.emit(op | (b << 16) | (a << 5) | d)
    }
    fn mov(&mut self, d: u32, a: u32) {
        self.rr(0xaa000000, d, 31, a)
    }
    fn get(&mut self, d: u32, slot: u32) {
        if let Some((at, saved, src)) = self.forwarded.take()
            && at == self.words.len()
            && saved == slot
        {
            // A forwarded ALU result is already in the indirect branch register.
            if d != OUT || src != OUT {
                self.mov(d, src);
            }
            return;
        }
        self.emit(0xf9400000 | slot << 10 | d)
    }
    fn put(&mut self, slot: u32, v: u32) {
        self.emit(0xf9000000 | slot << 10 | v)
    }
    // ADC and SBB save their status after the register: STR x9,[FLAGS] and the parity STP,
    // which only read registers and write other slots.
    fn ends_with_store(&self, saved: u32, src: u32) -> bool {
        const XOR: u32 = 31 << 10;
        let store = |slot: u32, v: u32| 0xf9000000 | slot << 10 | v;
        let parity = 0x29000000 | (PARITY * 2) << 15 | src;
        match *self.words {
            [.., last] if last == store(saved, src) => true,
            [.., result, flags, pair] => {
                result == store(saved, src) && flags == store(FLAGS, 9) && pair & !XOR == parity
            }
            _ => false,
        }
    }
    fn narrow(&mut self, d: u32, n: usize, signed: bool) {
        if n < 8 {
            self.emit(
                if signed { 0x93400000 } else { 0xd3400000 }
                    | ((n as u32 * 8 - 1) << 10)
                    | (d << 5)
                    | d,
            )
        }
    }
    fn lsl(&mut self, d: u32, a: u32, s: u32) {
        self.emit(0xd3400000 | ((64 - s) << 16) | ((63 - s) << 10) | (a << 5) | d)
    }
    fn lsr(&mut self, d: u32, a: u32, s: u32) {
        self.emit(0xd340fc00 | (s << 16) | (a << 5) | d)
    }
    fn address(&mut self, i: &Instruction, linear: bool) -> Result<()> {
        if i.is_ip_rel_memory_operand() {
            self.imm(VA, i.ip_rel_memory_address())
        } else {
            let base = i.memory_base();
            let idx = i.memory_index();
            let disp = i.memory_displacement64() as i64;
            if base != R::None && disp.unsigned_abs() < 4096 {
                self.get(VA, slot(base)?);
                if disp != 0 {
                    let op = if disp > 0 { 0x91000000 } else { 0xd1000000 };
                    self.emit(op | (disp.unsigned_abs() as u32) << 10 | (VA << 5) | VA);
                }
            } else {
                self.imm(VA, disp as u64);
                if base != R::None {
                    self.get(11, slot(base)?);
                    self.rr(0x8b000000, VA, VA, 11)
                }
            }
            if idx != R::None {
                self.get(11, slot(idx)?);
                self.rr(
                    0x8b000000 | (i.memory_index_scale().trailing_zeros() << 10),
                    VA,
                    VA,
                    11,
                )
            }
            if base.is_gpr32() || idx.is_gpr32() {
                self.narrow(VA, 4, false)
            }
        }
        if linear {
            self.add_segment(i);
        }
        Ok(())
    }
    // Every guest access that can trap has its own PC. CPU loads and spills do not.
    fn faulting(&mut self, word: u32) {
        self.faults.push(FaultSite {
            word: self.words.len(),
            ip: self.ip,
            completed: self.count,
            stack: 0,
        });
        self.emit(word);
    }
    // Speculation is confined to a side-effect-free prefix. A signal there
    // resumes at the ordinary implementation, which has precise guest PCs.
    fn retry_at(&mut self, first: usize, target: usize) {
        for site in &mut self.faults[first..] {
            site.completed = u64::MAX;
            site.ip = target.wrapping_sub(site.word) as u64;
        }
    }
    fn pointer(&mut self) {
        self.rr(0x8b000000, PTR, JIT_BASE, VA);
    }
    fn alignment(&mut self, align: usize) {
        if self.unaligned {
            return;
        }
        self.emit(0xf240019f | ((align.trailing_zeros() - 1) << 10));
        let ok = self.words.len();
        self.emit(0);
        self.memory_fault();
        self.words[ok] = 0x54000000 | (((self.words.len() - ok) as u32) << 5);
    }
    fn memory_fault(&mut self) {
        self.imm(10, 1);
        self.put(TRAP, 10);
        self.imm(10, self.count);
        self.emit(0xa909a80c); // stp x12, x10, [x0, #152] (fault, completed)
        self.imm(0, self.ip);
        self.emit(RET);
    }
    // Multi-access instructions and Rust helpers must validate both endpoints
    // before the first architectural effect. All spans are shorter than a page.
    // An exclusive write-back probes write access without losing a concurrent update.
    fn probe(&mut self, len: usize, write: bool) {
        debug_assert!((1..=4096).contains(&len));
        self.pointer();
        for off in [0, len - 1].into_iter().take(if len == 1 { 1 } else { 2 }) {
            if write {
                let ptr = if off == 0 {
                    PTR
                } else {
                    self.emit(0x91000000 | ((off as u32) << 10) | (PTR << 5) | 14);
                    14
                };
                self.access(0x085f7c0f | ptr << 5); // ldxrb w15, [ptr]
                self.access(0x08107c0f | ptr << 5); // stxrb w16, w15, [ptr]
                self.emit(0x35ffffd0); // cbnz w16, retry
            } else {
                self.access(0x3940001f | ((off as u32) << 10) | (PTR << 5));
            }
        }
    }
    fn mem(&mut self, reg: u32, n: usize, load: bool) {
        self.wrote |= !load;
        let opcode = if load { 0x38606800 } else { 0x38206800 };
        self.indexed(opcode | (n.trailing_zeros() << 30) | reg);
    }
    fn scalar_read(&mut self, i: &Instruction, n: usize, load: u32) -> Result<()> {
        if i.memory_size().size() != n {
            return Err("scalar width mismatch".into());
        }
        self.address(i, true)?;
        self.indexed(load);
        Ok(())
    }
    fn load(&mut self, i: &Instruction, k: u32, d: u32) -> Result<()> {
        match i.op_kind(k) {
            Op::Register if high(i.op_register(k)) => {
                let byte = slot(i.op_register(k))? * 8 + 1;
                self.emit(0x39400000 | (byte << 10) | d)
            }
            Op::Register => {
                self.get(d, slot(i.op_register(k))?);
                self.narrow(d, width(i, k)?, false)
            }
            Op::Memory => {
                let n = width(i, k)?;
                self.scalar_read(i, n, 0x38606800 | (n.trailing_zeros() << 30) | d)?;
            }
            Op::NearBranch64 => self.imm(d, i.near_branch_target()),
            _ => self.imm(d, i.try_immediate(k).map_err(|_| "invalid operand")?),
        }
        Ok(())
    }
    fn store_register(&mut self, reg: R, n: usize, v: u32) -> Result<()> {
        let s = slot(reg)?;
        if high(reg) {
            self.emit(0x39000000 | ((s * 8 + 1) << 10) | v)
        } else if n < 4 {
            self.emit(0x39000000 | (n.trailing_zeros() << 30) | ((s * 8 / (n as u32)) << 10) | v)
        } else {
            self.narrow(v, n, false);
            self.put(s, v)
        }
        Ok(())
    }
    fn store(&mut self, i: &Instruction, v: u32) -> Result<()> {
        let n = width(i, 0)?;
        match i.op0_kind() {
            Op::Register => self.store_register(i.op0_register(), n, v)?,
            Op::Memory => {
                self.address(i, true)?;
                self.mem(v, n, false)
            }
            _ => return Err("invalid destination".into()),
        }
        Ok(())
    }
    fn rotate_carry(&mut self, i: &Instruction, left: bool) -> Result<()> {
        let bits = width(i, 0)? as u32 * 8;
        let mask = if bits == 64 { 63 } else { 31 };
        self.load(i, 0, A)?;
        let immediate = (i.op1_kind() == Op::Immediate8)
            .then(|| (u32::from(i.immediate8()) & mask) % (bits + 1));
        if immediate == Some(0) {
            return self.store(i, A);
        }
        let mut skip = None;
        if immediate.is_none() {
            self.load(i, 1, B)?;
            self.emit(if bits == 64 { 0x120014c6 } else { 0x120010c6 });
            if bits < 32 {
                self.imm(8, u64::from(bits + 1));
                self.rr(0x1ac00800, 9, B, 8);
                self.rr(0x1b008000 | (B << 10), B, 9, 8);
            }
            self.mov(OUT, A);
            skip = Some(self.words.len());
            self.emit(0);
            self.imm(11, u64::from(bits));
            self.rr(0xcb000000, 11, 11, B);
        }
        self.get(10, FLAGS);
        self.rr(0xaa200000, 8, 31, 10);
        self.emit(0xd3400000 | (29 << 16) | (29 << 10) | (8 << 5) | 8);
        // Form the wrapped half with the carry already inserted. This also covers a 65-bit rotation.
        if left {
            if let Some(n) = immediate {
                self.lsr(9, A, bits - n);
                if n != 1 {
                    self.lsl(8, 8, bits - 1);
                    self.rr(0xaa400000 | (1 << 10), 8, 8, A);
                    self.lsr(8, 8, bits - n);
                }
                self.rr(0xaa000000 | (n << 10), OUT, 8, A);
            } else {
                self.lsl(8, 8, bits - 1);
                self.rr(0xaa400000 | (1 << 10), 8, 8, A);
                self.rr(0x9ac02400, 8, 8, 11);
                self.rr(0x9ac02400, 9, A, 11);
                self.rr(0x9ac02000, OUT, A, B);
                self.rr(0xaa000000, OUT, OUT, 8);
            }
            self.rr(0xca400000 | ((bits - 1) << 10), 11, 9, OUT);
        } else {
            if immediate != Some(1) {
                self.rr(0xaa000000 | (1 << 10), 8, 8, A);
            }
            if let Some(n) = immediate {
                self.lsl(8, 8, bits - n);
                self.rr(0xaa400000 | (n << 10), OUT, 8, A);
                self.lsr(9, A, n - 1);
            } else {
                self.rr(0x9ac02000, 8, 8, 11);
                self.rr(0x9ac02400, OUT, A, B);
                self.rr(0xaa000000, OUT, OUT, 8);
                self.emit(0xd1000400 | (B << 5) | 11);
                self.rr(0x9ac02400, 9, A, 11);
            }
            self.lsr(11, OUT, bits - 1);
            self.rr(0xca400000 | ((bits - 2) << 10), 11, 11, OUT);
        }
        self.rr(0xaa200000, 9, 31, 9);
        self.emit(0xb363012a);
        self.emit(0xb364016a);
        self.finish_rotate(i, skip, 10, OUT)
    }

    fn finish_rotate(
        &mut self,
        i: &Instruction,
        skip: Option<usize>,
        flags: u32,
        result: u32,
    ) -> Result<()> {
        if i.op0_kind() == Op::Memory {
            self.mem(result, width(i, 0)?, false);
            self.put(FLAGS, flags);
            if let Some(pos) = skip {
                self.emit(0x14000002);
                self.words[pos] = 0xb4000006 | (((self.words.len() - pos) as u32) << 5);
                self.mem(result, width(i, 0)?, false);
            }
            Ok(())
        } else {
            self.put(FLAGS, flags);
            if let Some(pos) = skip {
                self.words[pos] = 0xb4000006 | (((self.words.len() - pos) as u32) << 5);
            }
            self.store(i, result)
        }
    }

    fn push(&mut self, v: u32, width: usize) {
        self.get(VA, RSP);
        self.emit(0xd1000000 | ((width as u32) << 10) | (VA << 5) | VA);
        self.mem(v, width, false);
        self.put(RSP, VA)
    }
    fn advance_stack(&mut self, dest: u32, bytes: u32) {
        if bytes < 4096 {
            self.emit(0x91000000 | (bytes << 10) | (VA << 5) | dest);
        } else {
            self.imm(10, bytes as u64);
            self.rr(0x8b000000, dest, VA, 10);
        }
    }
    // Store !CF in C, like AArch64 SUBS, so unsigned conditions can use HI/LS directly.
    fn condition(&mut self, c: Cond, nzcv: Option<M>) -> Result<u32> {
        let nzcv = if nzcv == Some(M::Comiss) {
            // FCMP sets V on unordered. Signed predicates include it on the less side.
            match c {
                Cond::b => return Ok(11),
                Cond::ae => return Ok(10),
                Cond::be => return Ok(13),
                Cond::a => return Ok(12),
                Cond::p => return Ok(6),
                Cond::np => return Ok(7),
                _ => None,
            }
        } else {
            nzcv
        };
        if matches!(c, Cond::p | Cond::np) {
            self.get(9, PARITY);
            for s in [4, 2, 1] {
                self.rr(0xca400000 | (s << 10), 9, 9, 9)
            }
            self.emit(0xf240013f);
            return Ok(u32::from(c == Cond::np));
        }
        let carry = matches!(c, Cond::b | Cond::ae | Cond::be | Cond::a);
        if nzcv.is_none() || carry && !matches!(nzcv, Some(M::Cmp | M::Sub | M::Neg)) {
            self.get(9, FLAGS);
            self.emit(0xd51b4209);
        }
        Ok(match c {
            Cond::o => 6,
            Cond::no => 7,
            Cond::b => 3,
            Cond::ae => 2,
            Cond::e => 0,
            Cond::ne => 1,
            Cond::be => 9,
            Cond::a => 8,
            Cond::s => 4,
            Cond::ns => 5,
            Cond::l => 11,
            Cond::ge => 10,
            Cond::le => 13,
            Cond::g => 12,
            _ => return Err("invalid condition".into()),
        })
    }
    fn load_rmw(&mut self, i: &Instruction, w: usize) -> Result<()> {
        self.address(i, true)?;
        self.mem(A, w, true);
        Ok(())
    }
    fn store_rmw(&mut self, i: &Instruction, w: usize) -> Result<()> {
        if i.op0_kind() == Op::Memory {
            self.mem(OUT, w, false);
            Ok(())
        } else if w == 4 {
            // The W-register ALU operation already cleared the upper half.
            self.put(slot(i.op0_register())?, OUT);
            Ok(())
        } else {
            self.store_register(i.op0_register(), w, OUT)
        }
    }
    fn alu(&mut self, i: &Instruction) -> Result<()> {
        let m = i.mnemonic();
        let w = width(i, 0)?;
        if i.op0_kind() == Op::Memory && !matches!(m, M::Cmp | M::Test) {
            self.load_rmw(i, w)?;
        } else if w == 4 && i.op0_kind() == Op::Register {
            self.get(A, slot(i.op0_register())?);
        } else {
            self.load(i, 0, A)?;
        }
        if (m == M::Cmp && i.try_immediate(1).is_ok_and(|x| x == 0))
            || (m == M::Test
                && i.op0_kind() == Op::Register
                && i.op0_register() == i.op1_register())
        {
            // TEST r,r and CMP r,0 both clear CF and OF. Keep the unshifted byte for PF.
            let status = self.words.len();
            if w < 4 {
                self.lsl(OUT, A, (8 - w) as u32 * 8);
                self.emit(0xf100001f | (OUT << 5));
            } else {
                self.emit(if w == 4 { 0x7100001f } else { 0xf100001f } | (A << 5));
            }
            self.emit(0xd53b4209);
            self.put(FLAGS, 9);
            self.parity_pair(A, A);
            self.flag_words = Some(status..self.words.len());
            self.nzcv = Some(M::Cmp);
            return Ok(());
        }
        let immediate = match m {
            M::Inc | M::Dec if w >= 4 => Some(1),
            M::Add | M::Sub | M::Cmp if w >= 4 => {
                i.try_immediate(1).ok().filter(|&n| n < 4096 && n & 16 == 0)
            }
            _ => None,
        };
        match m {
            _ if immediate.is_some() => {}
            M::Inc | M::Dec => self.imm(B, 1),
            M::Neg => {
                self.mov(B, A);
                self.mov(A, 31)
            }
            M::Not => {
                self.rr(if w == 4 { 0x2a200000 } else { 0xaa200000 }, OUT, 31, A);
                return self.store_rmw(i, w);
            }
            _ if w == 4 && i.op1_kind() == Op::Register => self.get(B, slot(i.op1_register())?),
            _ => self.load(i, 1, B)?,
        }
        self.alu_ready(i, w, immediate)
    }
    fn load_carry(&mut self, add: bool) {
        self.get(9, FLAGS);
        if add {
            self.emit(0xd2630129); // guest CF is the inverse of the stored C bit
        }
        self.emit(0xd51b4209);
    }
    fn alu_ready(&mut self, i: &Instruction, w: usize, immediate: Option<u64>) -> Result<()> {
        self.alu_result::<false>(i, w, immediate)
    }
    fn alu_result<const STORED: bool>(
        &mut self,
        i: &Instruction,
        w: usize,
        immediate: Option<u64>,
    ) -> Result<()> {
        let m = i.mnemonic();
        let aux = match m {
            M::And | M::Or | M::Xor | M::Test => OUT,
            M::Inc | M::Dec if w >= 4 => A,
            M::Neg if w >= 4 => B,
            _ if w >= 4 && i.try_immediate(1).is_ok_and(|value| value & 16 == 0) => A,
            _ => {
                self.rr(0x4a000000, 14, A, B);
                14
            }
        };
        if matches!(m, M::Adc | M::Sbb) {
            let add = m == M::Adc;
            if !STORED {
                self.load_carry(add);
            }
            if w < 4 {
                // Align the narrow sign bit with bit 63. Fill the low bits so one
                // carry or borrow propagates to the aligned field and leaves zeros below.
                let bits = w as u32 * 8;
                self.lsl(A, A, 64 - bits);
                self.lsl(B, B, 64 - bits);
                self.emit(if add { 0xda9f33e8 } else { 0xda9f23e8 });
                self.emit(0xaa4800c6 | (bits << 10));
            }
            let op = if add { 0x3a000000 } else { 0x7a000000 };
            self.rr(op | if w == 4 { 0 } else { 1 << 31 }, OUT, A, B);
            self.emit(0xd53b4209);
            if add {
                self.emit(0xd2630129);
            }
            if w < 4 {
                self.lsr(OUT, OUT, (8 - w) as u32 * 8);
            }
            if !STORED {
                self.store_rmw(i, w)?;
            }
            self.put(FLAGS, 9);
            self.parity_pair(OUT, aux);
            return Ok(());
        }
        let shift = if w < 4 { (8 - w) as u32 * 8 } else { 0 };
        if shift != 0 {
            self.lsl(A, A, shift);
            self.lsl(B, B, shift)
        }
        let op = match m {
            M::Add | M::Inc => 0xab000000,
            M::Sub | M::Cmp | M::Dec | M::Neg => 0xeb000000,
            M::And | M::Test => 0xea000000,
            M::Xor => 0xca000000,
            M::Or => 0xaa000000,
            _ => unreachable!(),
        };
        let size_mask = if w == 4 { 0x7fff_ffff } else { u32::MAX };
        if let Some(value) = immediate {
            let opcode = if matches!(m, M::Add | M::Inc) {
                0xb1000000
            } else {
                0xf1000000
            };
            self.emit((opcode & size_mask) | ((value as u32) << 10) | (A << 5) | OUT);
        } else {
            self.rr(op & size_mask, OUT, A, B);
        }
        // A read can succeed on a read-only page. Commit flags only after the store.
        let memory = i.op0_kind() == Op::Memory && !matches!(m, M::Cmp | M::Test);
        if memory && !STORED {
            if shift != 0 {
                self.lsr(11, OUT, shift);
                self.mem(11, w, false);
            } else {
                self.mem(OUT, w, false);
            }
        }
        self.alu_status(i, shift, aux, size_mask);
        if !STORED && !memory && !matches!(m, M::Cmp | M::Test) {
            self.store_rmw(i, w)?
        }
        Ok(())
    }
    fn alu_status(&mut self, i: &Instruction, shift: u32, aux: u32, size_mask: u32) {
        let m = i.mnemonic();
        let status = self.words.len();
        if matches!(m, M::Xor | M::Or) {
            self.rr(0xea000000 & size_mask, 31, OUT, OUT)
        }
        self.emit(0xd53b4209);
        if matches!(m, M::Inc | M::Dec) {
            self.get(10, FLAGS);
            self.emit(0xd35d754a);
            self.emit(0xb3630149)
        } else if !matches!(m, M::Cmp | M::Sub | M::Neg) {
            self.emit(0xd2630129)
        }
        self.put(FLAGS, 9);
        if shift != 0 {
            self.lsr(OUT, OUT, shift)
        }
        self.parity_pair(OUT, aux);
        if shift == 0 && i.op0_kind() == Op::Register {
            self.flag_words = Some(status..self.words.len());
        }
        if i.op0_kind() == Op::Register || matches!(m, M::Cmp | M::Test) {
            self.nzcv = Some(m);
        }
    }
    fn account(&mut self) {
        // A relaxed, aligned load pairs with the scheduler's atomic stop word.
        // Leave NZCV and x9 intact until the guest branch has selected its IP.
        const INTERRUPT: u32 = std::mem::offset_of!(crate::native::Cpu, interrupt) as u32;
        self.emit(0xb9400010 | ((INTERRUPT / 4) << 10)); // ldr w16,[x0,#interrupt]
        self.emit(0x910002b5 | (self.count as u32) << 10);
        self.emit(0xd1000694);
    }
    // Only the bucket address is constant. Its tag and RX pointer can change on every exit.
    fn primary(&mut self, target: Option<u64>) -> usize {
        if let Some(ip) = target {
            let offset =
                (crate::native::Dispatch::index(ip) * size_of::<crate::native::Link>()) as u32;
            if offset < 512 {
                self.emit(0xa9402c8a | ((offset >> 3) << 15)); // ldp x10,x11,[x4,#offset]
            } else if offset < 4096 {
                self.emit(0x91000089 | (offset << 10));
                self.emit(0xa9402d2a);
            } else if offset & 4095 < 512 {
                self.emit(0x91400089 | ((offset >> 12) << 10));
                self.emit(0xa9402d2a | (((offset & 4095) >> 3) << 15));
            } else {
                self.imm(9, u64::from(offset));
                self.rr(0x8b000000, 9, 4, 9);
                self.emit(0xa9402d2a);
            }
        } else {
            self.emit(0xd3402ce9);
            self.rr(0x8b001000, 9, 4, 9);
            self.emit(0xa9402d2a);
        }
        self.rr(0xeb000000, 31, OUT, 10);
        let miss = self.words.len();
        self.emit(0);
        self.emit(0);
        self.emit(0xd61f0160);
        miss
    }
    fn loop_back(&mut self, start: usize) {
        self.emit(0x35000050); // cbnz w16, exit (preserve the unused budget)
        let delta = (start.wrapping_sub(self.words.len()) as u32) & 0x7ffff;
        self.emit(0xb5000014 | (delta << 5));
        self.imm(0, self.entry);
        self.emit(RET);
    }
    fn finish(&mut self, start: usize) {
        self.account();
        if std::mem::take(&mut self.pause) {
            // Native guest threads have already executed YIELD. Only the
            // cooperative scheduler needs a host return for each PAUSE.
            const CONCURRENT: u32 = std::mem::offset_of!(crate::native::Cpu, concurrent) as u32 / 8;
            self.get(10, CONCURRENT);
            let linked = self.words.len();
            self.emit(0);
            self.imm(10, 4);
            self.put(TRAP, 10);
            self.mov(0, OUT);
            self.emit(RET);
            self.words[linked] = 0xb500000a | (((self.words.len() - linked) as u32) << 5);
        }
        if self.dispatch {
            self.mov(0, OUT);
            self.emit(RET);
            return;
        }
        if !self.wrote && self.direct == Some(self.entry) {
            self.direct = None;
            self.loop_back(start);
            return;
        }
        if let Some((cc, target, next)) = self.jcc
            && target == self.entry
        {
            debug_assert!(!self.wrote);
            let leave = self.words.len();
            self.emit(0);
            self.loop_back(start);
            self.words[leave] = cc.word((self.words.len() - leave) as u32, true);
            self.jcc = None;
            self.counted = None;
            self.imm(OUT, next);
            self.direct = Some(next);
        }
        let counted = self.counted.take();
        let first = self.jcc.take().map(|(cc, target, next)| {
            let taken = self.words.len();
            self.emit(0);
            if let Some(pc) = counted {
                self.count_side(pc, false);
            }
            self.imm(OUT, next);
            let stop = self.words.len();
            self.emit(0);
            self.emit(0);
            let miss = self.primary(Some(next));
            self.words[taken] = cc.word((self.words.len() - taken) as u32, false);
            if let Some(pc) = counted {
                self.count_side(pc, true);
            }
            self.imm(OUT, target);
            self.direct = Some(target);
            (stop, miss)
        });
        let budget = self.words.len();
        self.emit(0);
        self.emit(0);
        let call = self.indirect_call.take();
        if let Some(site) = call {
            self.import_call(site);
        }
        let target = self.direct.take();
        let miss = self.primary(target);
        let secondary = self.words.len();
        // On a tag miss, try Dispatch::secondary and reuse the non-null check above.
        self.rr(0xca403000, 9, OUT, OUT);
        self.emit(0xd3402d29);
        self.rr(0x8b001000, 9, 4, 9);
        self.emit(0x91404129); // add x9, x9, #16, lsl #12
        self.emit(0xa9402d2a);
        self.rr(0xeb000000, 31, OUT, 10);
        self.emit(0x54ffff00);
        if std::mem::take(&mut self.register_jump) {
            // A guard thunk jumps to the import in a register. Try it only
            // after both guest links miss, leaving linked jumps untouched.
            let skip = self.words.len();
            self.emit(0);
            self.import_call(import::Call::Thunk);
            self.put(import::MISS, A);
            self.words[skip] = 0xb6f80007 | (((self.words.len() - skip) as u32) << 5); // tbz x7,#63
        } else if call.is_some() {
            // Only a real link miss can request training. Guest calls that
            // already chain to native code never escape just to fill a slot.
            self.put(import::MISS, A);
        }
        let end = self.words.len();
        for (stop, tag) in first.into_iter().chain([(budget, miss)]) {
            self.words[stop] = 0x35000010 | (((end - stop) as u32) << 5);
            self.words[stop + 1] = 0xb4000014 | (((end - stop - 1) as u32) << 5);
            self.words[tag] = 0x54000001 | (((secondary - tag) as u32) << 5);
            self.words[tag + 1] = 0xb400000b | (((end - tag - 1) as u32) << 5);
        }
        self.mov(0, OUT);
        self.emit(RET)
    }
    fn instruction(&mut self, i: &Instruction, bytes: &[u8]) -> Result<bool> {
        let previous_flags = self.flag_words.take();
        let nzcv = self.nzcv.take();
        let saved_zero = self.saved_zero.take() == Some(self.words.len());
        let mut result = None;
        if i.has_lock_prefix()
            && !matches!(
                i.mnemonic(),
                M::Cmpxchg
                    | M::Cmpxchg8b
                    | M::Cmpxchg16b
                    | M::Bts
                    | M::Btr
                    | M::Btc
                    | M::Xchg
                    | M::Xadd
                    | M::Adc
                    | M::Sbb
                    | M::Neg
                    | M::Not
                    | M::Inc
                    | M::Dec
                    | M::Add
                    | M::Sub
                    | M::And
                    | M::Or
                    | M::Xor
            )
        {
            return Err("atomic access".into());
        }
        let m = i.mnemonic();
        match m {
            M::Emms | M::Femms | M::Cvtpi2ps | M::Cvtpi2pd | M::Movq2dq | M::Movdq2q => {
                self.mmx(i)?
            }
            _ if i.op0_register().is_mm() || i.op1_register().is_mm() => self.mmx(i)?,
            _ if i.op0_register().is_vector_register()
                || i.op1_register().is_vector_register()
                || matches!(
                    m,
                    M::Vzeroupper
                        | M::Vzeroall
                        | M::Cvttsd2si
                        | M::Cvttss2si
                        | M::Vcvttsd2si
                        | M::Vcvttss2si
                        | M::Cvtsd2si
                        | M::Cvtss2si
                        | M::Vcvtsd2si
                        | M::Vcvtss2si
                ) =>
            {
                self.vector(i)?
            }
            M::Fld
            | M::Fst
            | M::Fild
            | M::Fist
            | M::Fistp
            | M::Fisttp
            | M::Fld1
            | M::Fldz
            | M::Fldpi
            | M::Fldl2t
            | M::Fldl2e
            | M::Fldln2
            | M::Fldlg2
            | M::Fxch
            | M::Fabs
            | M::Fchs
            | M::Frndint
            | M::Fsqrt
            | M::Ffreep
            | M::Fnop
            | M::Fxam
            | M::Ftst
            | M::Fcom
            | M::Fcomp
            | M::Fcompp
            | M::Ficom
            | M::Ficomp
            | M::Fucom
            | M::Fucomp
            | M::Fucompp
            | M::Fcomi
            | M::Fcomip
            | M::Fucomi
            | M::Fucomip
            | M::Fcmovb
            | M::Fcmovbe
            | M::Fcmove
            | M::Fcmovu
            | M::Fcmovnb
            | M::Fcmovnbe
            | M::Fcmovne
            | M::Fcmovnu
            | M::Fadd
            | M::Faddp
            | M::Fiadd
            | M::Fmul
            | M::Fmulp
            | M::Fimul
            | M::Fsub
            | M::Fsubp
            | M::Fisub
            | M::Fsubr
            | M::Fsubrp
            | M::Fisubr
            | M::Fdiv
            | M::Fdivp
            | M::Fidiv
            | M::Fdivr
            | M::Fdivrp
            | M::Fidivr
            | M::Fstp
            | M::Fprem
            | M::Fprem1
            | M::Fsin
            | M::Fcos
            | M::Fsincos
            | M::Fptan
            | M::Fpatan
            | M::Fyl2x
            | M::Fyl2xp1
            | M::F2xm1
            | M::Wait
            | M::Fldenv
            | M::Fldcw
            | M::Fnstenv
            | M::Frstor
            | M::Fnsave
            | M::Fscale
            | M::Fxtract
            | M::Fbld
            | M::Fbstp
            | M::Ffree
            | M::Fincstp
            | M::Fdecstp
            | M::Fnstsw
            | M::Fninit
            | M::Fnclex
            | M::Fxsave
            | M::Fxsave64
            | M::Fxrstor
            | M::Fxrstor64 => {
                self.xmm_cache = Default::default();
                self.x87(i, bytes)?;
                if matches!(m, M::Fxrstor | M::Fxrstor64) {
                    self.imm(OUT, i.next_ip());
                    self.dispatch = true;
                    return Ok(true);
                }
            }
            M::Fnstcw => {
                self.get(A, 93);
                self.store(i, A)?;
            }
            M::Sfence => self.emit(0xd5033abf),
            M::Clflush | M::Clflushopt | M::Clwb => {
                // Black maps coherent RAM only. Check the addressed byte even when no line is dirty.
                self.address(i, true)?;
                self.mem(31, 1, true);
                self.emit(0xd5033b9f); // dsb ish
            }
            M::Serialize => {
                self.words.extend_from_slice(&[0xd5033b9f, 0xd5033fdf]); // dsb ish, isb
                self.imm(OUT, i.next_ip());
                self.dispatch = true;
                return Ok(true);
            }
            M::Clzero => {
                self.get(VA, 0);
                let and = if i.code() == iced_x86::Code::Clzerod {
                    0x121a6400
                } else {
                    0x927ae400
                };
                self.emit(and | VA << 5 | VA);
                self.pointer();
                for pair in 0..4 {
                    self.access(0xa9007c1f | pair << 16 | PTR << 5);
                }
                self.wrote = true;
            }
            M::Mfence => self.emit(0xd5033bbf),
            M::Xsave | M::Xsave64 | M::Xrstor | M::Xrstor64 => return self.xsave(i),
            M::Lfence => self.emit(0xd50339bf),
            M::Pause => {
                self.emit(0xd503203f);
                self.imm(OUT, i.next_ip());
                self.pause = true;
                self.direct = Some(i.next_ip());
                return Ok(true);
            }
            M::Stmxcsr | M::Vstmxcsr => {
                self.get(A, 92);
                self.store(i, A)?;
            }
            M::Ldmxcsr | M::Vldmxcsr => {
                self.load(i, 0, A)?;
                self.put(92, A);
                self.imm(OUT, i.next_ip());
                self.dispatch = true;
                return Ok(true);
            }
            M::Cmpxchg8b => self.exchange8(i, exchange::lse())?,
            M::Cmpxchg16b => self.exchange16(i)?,
            M::Prefetch
            | M::Prefetchw
            | M::Prefetchwt1
            | M::Prefetchit0
            | M::Prefetchit1
            | M::Prefetchnta
            | M::Prefetcht0
            | M::Prefetcht1
            | M::Prefetcht2
            | M::Nop
            | M::Reservednop
            | M::Cldemote
            | M::Endbr64 => {}
            // CPUID.7.0:ECX does not advertise CET shadow stacks.
            M::Rdsspd | M::Rdsspq => {}
            // The undefined 16-bit form follows the Zen+ behaviour used by FEX.
            M::Bswap if i.op0_register().is_gpr16() => self.store(i, 31)?,
            M::Bswap | M::Movbe => {
                self.load(i, u32::from(m == M::Movbe), A)?;
                self.emit(match width(i, 0)? {
                    8 => 0xdac00ca7,
                    4 => 0x5ac008a7,
                    2 if m == M::Movbe => 0x5ac004a7,
                    _ => return Err("byte reversal width".into()),
                });
                self.store(i, OUT)?;
            }
            M::Rdfsbase | M::Rdgsbase | M::Wrfsbase | M::Wrgsbase => self.fsgsbase(i)?,
            M::Lsl => self.segment_limit(i)?,
            // UMIP is disabled and the guest has a null LDTR.
            M::Sldt => self.store(i, 31)?,
            M::Smsw => {
                self.imm(A, 0x8005_0033);
                if i.op0_kind() == Op::Memory {
                    self.address(i, true)?;
                    self.mem(A, 2, false);
                } else if i.op0_register().is_gpr32() {
                    // FEX Secondary/07_XX_04 preserves bits 63..32 on this register form.
                    self.emit(0xb9000000 | slot(i.op0_register())? << 11 | A);
                } else {
                    self.store(i, A)?;
                }
            }
            M::Mov if i.op1_register().is_segment_register() => {
                self.read_selector(i.op1_register());
                self.store(i, A)?;
            }
            M::Mov if i.op0_register().is_segment_register() => {
                self.selector_operand(i)?;
                self.set_selector(i.op0_register())?;
            }
            M::Mov | M::Movnti | M::Movsx | M::Movsxd | M::Movzx => {
                self.load(i, 1, A)?;
                if matches!(m, M::Movsx | M::Movsxd) {
                    self.narrow(A, width(i, 1)?, true)
                }
                if i.op0_register().is_gpr32() && matches!(m, M::Mov | M::Movzx) {
                    self.put(slot(i.op0_register())?, A);
                } else {
                    self.store(i, A)?;
                }
                result = Some(A);
            }
            M::Lea => {
                self.address(i, false)?;
                self.store(i, VA)?;
                result = Some(VA);
            }
            M::Adcx | M::Adox => self.adx(i)?,
            M::Adc
            | M::Sbb
            | M::Neg
            | M::Not
            | M::Inc
            | M::Dec
            | M::Add
            | M::Sub
            | M::And
            | M::Or
            | M::Xor
                if i.has_lock_prefix() =>
            {
                if i.op0_kind() != Op::Memory {
                    return Err("lock destination".into());
                }
                self.locked_alu(i, width(i, 0)?, exchange::lse())?;
            }
            M::Adc
            | M::Sbb
            | M::Inc
            | M::Dec
            | M::Neg
            | M::Not
            | M::Cmp
            | M::Test
            | M::Add
            | M::Sub
            | M::And
            | M::Xor
            | M::Or => {
                self.alu(i)?;
                if !matches!(m, M::Cmp | M::Test) {
                    result = Some(OUT);
                }
            }
            M::Xchg if i.op0_kind() == Op::Register && i.op1_kind() == Op::Register => {
                self.load(i, 0, A)?;
                self.load(i, 1, B)?;
                self.store_register(i.op0_register(), width(i, 0)?, B)?;
                self.store_register(i.op1_register(), width(i, 1)?, A)?;
            }
            M::Xchg => self.swap_memory(i)?,
            M::Cmpxchg | M::Xadd => self.exchange_partial(i)?,
            M::Cqo => {
                self.get(OUT, 0);
                self.emit(0x937ffce9);
                self.put(2, 9)
            }
            M::Cwd => {
                self.get(OUT, 0);
                self.emit(0x130f3ce9);
                self.store_register(R::DX, 2, 9)?;
            }
            M::Cdq => {
                self.get(OUT, 0);
                self.emit(0x131f7ce9);
                self.put(2, 9)
            }
            M::Cbw | M::Cwde => {
                self.get(A, 0);
                if m == M::Cwde {
                    self.emit(0x13003ca7);
                    self.put(0, OUT);
                } else {
                    self.narrow(A, 1, true);
                    self.store_register(R::AX, 2, A)?;
                }
            }
            M::Cdqe => {
                self.get(A, 0);
                self.narrow(A, 4, true);
                self.put(0, A)
            }
            M::Div | M::Idiv if width(i, 0)? < 4 => {
                self.narrow_division(i, width(i, 0)?, m == M::Idiv)?
            }
            M::Idiv if width(i, 0)? == 4 => {
                self.load(i, 0, B)?;
                self.narrow(B, 4, true);
                self.get(A, 0);
                self.narrow(A, 4, false);
                self.get(8, 2);
                self.rr(0xaa000000 | (32 << 10), A, A, 8);
                self.rr(0x9ac00c00, OUT, A, B);
                self.emit(0xeb27c0ff);
                self.emit(0x54000041);
                let ok = self.words.len();
                self.emit(0);
                self.imm(10, 2);
                self.put(TRAP, 10);
                self.imm(10, self.count);
                self.put(DONE, 10);
                self.imm(0, self.ip);
                self.emit(RET);
                self.words[ok] = 0xb5000006 | ((self.words.len() - ok) as u32) << 5;
                self.rr(0x1b008000 | (A << 10), 8, OUT, B);
                self.narrow(OUT, 4, false);
                self.put(0, OUT);
                self.put(2, 8)
            }
            M::Idiv if width(i, 0)? == 8 => {
                self.get(A, 0);
                self.load(i, 0, B)?;
                self.get(8, 2);
                self.emit(0x937ffca9);
                self.rr(0xeb000000, 31, 8, 9);
                let bad = self.words.len();
                self.emit(0);
                self.emit(0);
                self.rr(0x9ac00c00, OUT, A, B);
                self.rr(0x9b008000 | (A << 10), 8, OUT, B);
                self.imm(9, 1 << 63);
                self.rr(0xca000000, 9, A, 9);
                self.emit(0x910004ca);
                self.rr(0xaa000000, 9, 9, 10);
                let ok = self.words.len();
                self.emit(0);
                self.words[bad] = 0x54000001 | ((self.words.len() - bad) as u32) << 5;
                self.words[bad + 1] = 0xb4000006 | ((self.words.len() - bad - 1) as u32) << 5;
                self.wide_division_exit(i);
                self.put(TRAP, 10);
                self.imm(10, self.count);
                self.put(DONE, 10);
                self.imm(0, self.ip);
                self.emit(RET);
                self.words[ok] = 0xb5000009 | ((self.words.len() - ok) as u32) << 5;
                self.put(0, OUT);
                self.put(2, 8)
            }
            M::Andn
            | M::Bextr
            | M::Blsi
            | M::Blsmsk
            | M::Blsr
            | M::Bzhi
            | M::Mulx
            | M::Pdep
            | M::Pext => self.bit_manipulation(i)?,
            M::Shld | M::Shrd => {
                self.double_shift(i)?;
                result = Some(OUT);
            }
            M::Sarx | M::Shlx | M::Shrx | M::Rorx => {
                let wide = width(i, 0)? == 8;
                if i.op1_kind() == Op::Register {
                    self.get(A, slot(i.op1_register())?);
                } else {
                    self.load(i, 1, A)?;
                }
                if m == M::Rorx {
                    let count = u32::from(i.immediate8()) & if wide { 63 } else { 31 };
                    let op = if wide { 0x93c00000 } else { 0x13800000 };
                    self.rr(op | (count << 10), OUT, A, A);
                } else {
                    self.get(B, slot(i.op2_register())?);
                    let op = match m {
                        M::Shlx => 0x1ac02000,
                        M::Shrx => 0x1ac02400,
                        _ => 0x1ac02800,
                    };
                    self.rr(op | (u32::from(wide) << 31), OUT, A, B);
                }
                self.put(slot(i.op0_register())?, OUT);
                result = Some(OUT);
            }
            M::Rcl | M::Rcr => self.rotate_carry(i, m == M::Rcl)?,
            M::Rol | M::Ror if matches!(width(i, 0)?, 4 | 8) => {
                let wide = width(i, 0)? == 8;
                self.load(i, 0, A)?;
                self.load(i, 1, B)?;
                self.imm(9, if wide { 63 } else { 31 });
                self.rr(0x8a000000, B, B, 9);
                let skip = self.words.len();
                self.emit(0);
                if m == M::Rol {
                    self.rr(0xcb000000, B, 31, B)
                }
                self.rr(if wide { 0x9ac02c00 } else { 0x1ac02c00 }, A, A, B);
                let sign = if wide { 63 } else { 31 };
                self.lsr(8, A, sign);
                if m == M::Rol {
                    self.mov(9, A)
                } else {
                    self.lsr(9, A, sign - 1)
                }
                self.rr(0xca000000, 11, 8, 9);
                self.rr(0xaa200000, 9, 31, if m == M::Rol { 9 } else { 8 });
                self.get(10, FLAGS);
                self.emit(0xb363012a);
                self.emit(0xb364016a);
                self.finish_rotate(i, Some(skip), 10, A)?
            }
            M::Rol | M::Ror => {
                let bits = width(i, 0)? as u32 * 8;
                let left = m == M::Rol;
                self.load(i, 0, A)?;
                if bits == 8 {
                    self.rr(0x2a000000 | (8 << 10), A, A, A);
                }
                if bits <= 16 {
                    self.rr(0x2a000000 | (16 << 10), A, A, A);
                }
                let mut skip = None;
                if i.op1_kind() == Op::Immediate8 {
                    let n = u32::from(i.immediate8()) & if bits == 64 { 63 } else { 31 };
                    if n == 0 {
                        self.store(i, A)?;
                        return Ok(false);
                    }
                    let rotate = if left { n.wrapping_neg() } else { n } & (bits - 1);
                    self.emit(if bits == 64 { 0x93c500a7 } else { 0x138500a7 } | (rotate << 10));
                } else {
                    self.load(i, 1, B)?;
                    self.emit(if bits == 64 { 0x120014c6 } else { 0x120010c6 });
                    if left {
                        self.emit(0x4b0603e6);
                    }
                    self.emit(if bits == 64 { 0x9ac62ca7 } else { 0x1ac62ca7 });
                    skip = Some(self.words.len());
                    self.emit(0);
                }
                self.get(9, FLAGS);
                if left {
                    self.mov(10, OUT);
                } else {
                    self.lsr(10, OUT, bits - 1);
                }
                self.rr(0xaa200000, 8, 31, 10);
                self.emit(0xb3630109);
                self.lsr(8, OUT, bits - if left { 1 } else { 2 });
                self.rr(0xca000000, 8, 8, 10);
                self.emit(0xb3640109);
                self.finish_rotate(i, skip, 9, OUT)?;
            }
            M::Sal | M::Shl | M::Shr | M::Sar => {
                let w = width(i, 0)?;
                let bits = w as u32 * 8;
                let sf = if w == 8 { 1 << 31 } else { 0 };
                let left = matches!(m, M::Sal | M::Shl);
                let memory = i.op0_kind() == Op::Memory;
                if memory {
                    self.load_rmw(i, w)?;
                } else if w >= 4 {
                    self.get(A, slot(i.op0_register())?);
                } else {
                    self.load(i, 0, A)?;
                }
                let count = shift_immediate(i, w);
                let fixed = count.filter(|&n| w >= 4 && n != 0);
                if let Some(n) = fixed {
                    let code = if m == M::Sar { 0x13000000 } else { 0x53000000 };
                    let wide = if w == 8 { 0x80400000 } else { 0 };
                    let rotate = if left {
                        n.wrapping_neg() & (bits - 1)
                    } else {
                        n
                    };
                    let end = if left { bits - 1 - n } else { bits - 1 };
                    self.emit(code | wide | rotate << 16 | end << 10 | A << 5 | OUT);
                } else {
                    if let Some(n) = count {
                        self.imm(B, u64::from(n));
                    } else {
                        self.get(B, 1);
                        self.emit(if w == 8 { 0x120014c6 } else { 0x120010c6 });
                    }
                    if m == M::Sar && w < 4 {
                        self.narrow(A, w, true);
                    }
                    self.rr(
                        sf | match m {
                            M::Sal | M::Shl => 0x1ac02000,
                            M::Shr => 0x1ac02400,
                            _ => 0x1ac02800,
                        },
                        OUT,
                        A,
                        B,
                    );
                }
                if memory {
                    self.mem(OUT, w, false);
                }
                let status = self.words.len();
                if fixed.is_none() {
                    self.emit(0);
                }
                self.parity_pair(OUT, OUT);
                if w < 4 {
                    self.lsl(9, OUT, 64 - bits);
                    self.rr(0xea000000, 31, 9, 9);
                } else {
                    self.rr(0x6a000000 | sf, 31, OUT, OUT);
                }
                self.emit(0xd53b4209);
                if let Some(n) = fixed {
                    self.lsr(10, A, if left { bits - n } else { n - 1 });
                } else {
                    if left && w >= 4 {
                        self.rr(0x4b000000, 8, 31, B);
                    } else if left {
                        self.imm(8, bits as u64);
                        self.rr(0xcb000000, 8, 8, B)
                    } else {
                        self.emit(0xd10004c8)
                    }
                    self.rr(0x1ac02400 | sf, 10, A, 8);
                }
                self.rr(0xaa200000, 10, 31, 10);
                self.emit(0xb3630149);
                if m != M::Sar {
                    self.rr(0xca000000, 10, A, OUT);
                    self.lsr(10, 10, bits - 1);
                    self.emit(0xb3640149);
                }
                self.put(FLAGS, 9);
                if fixed.is_none() {
                    self.words[status] = 0xb4000006 | ((self.words.len() - status) as u32) << 5;
                }
                if !memory {
                    self.flag_words = Some(status..self.words.len());
                }
                if !memory {
                    self.store_rmw(i, w)?;
                    result = Some(OUT);
                }
            }
            M::Mul | M::Imul if i.op_count() == 1 && matches!(width(i, 0)?, 1 | 2 | 4) => {
                let w = width(i, 0)?;
                let signed = m == M::Imul;
                self.load(i, 0, B)?;
                self.get(A, 0);
                if w == 4 {
                    self.rr(if signed { 0x9b207c00 } else { 0x9ba07c00 }, OUT, A, B);
                } else {
                    self.narrow(A, w, signed);
                    if signed {
                        self.narrow(B, w, true);
                    }
                    self.rr(0x9b007c00, OUT, A, B);
                }
                // Compare the full product with its low byte, word or dword extended by CMP.
                let extend = w.trailing_zeros() | (u32::from(signed) << 2);
                self.rr(0xeb200000 | (extend << 13), 31, OUT, OUT);
                self.imm(9, CF);
                self.imm(10, 1 << 28);
                self.rr(0x9a800000, 11, 9, 10);
                self.put(FLAGS, 11);
                if w == 1 {
                    self.store_register(R::AX, 2, OUT)?;
                } else {
                    self.lsr(8, OUT, w as u32 * 8);
                    self.store_register(R::DX, w, 8)?;
                    self.store_register(R::AX, w, OUT)?;
                }
            }
            M::Mul | M::Imul if i.op_count() == 1 && width(i, 0)? == 8 => {
                self.get(A, 0);
                self.load(i, 0, B)?;
                self.rr(0x9b007c00, OUT, A, B);
                self.rr(if m == M::Imul { 0x9b407c00 } else { 0x9bc07c00 }, 8, A, B);
                if m == M::Imul {
                    self.emit(0x937ffce9)
                } else {
                    self.mov(9, 31)
                }
                self.rr(0xeb000000, 31, 8, 9);
                self.imm(9, CF);
                self.imm(10, 1 << 28);
                self.rr(0x9a800000, 11, 9, 10);
                self.put(FLAGS, 11);
                self.put(0, OUT);
                self.put(2, 8)
            }
            M::Imul if i.op_count() >= 2 => {
                let w = width(i, 0)?;
                self.load(i, i.op_count() - 2, A)?;
                self.load(i, i.op_count() - 1, B)?;
                self.narrow(A, w, true);
                self.narrow(B, w, true);
                self.rr(0x9b007c00, OUT, A, B);
                if w == 8 {
                    self.rr(0x9b407c00, 8, A, B);
                    self.emit(0x937ffce9);
                    self.rr(0xeb000000, 31, 8, 9)
                } else {
                    self.mov(9, OUT);
                    self.narrow(9, w, true);
                    self.rr(0xeb000000, 31, OUT, 9)
                }
                self.imm(8, CF);
                self.imm(9, 1 << 28);
                self.rr(0x9a800000, 10, 8, 9);
                self.put(FLAGS, 10);
                self.store(i, OUT)?;
                result = Some(OUT);
            }
            M::Div if matches!(width(i, 0)?, 4 | 8) => {
                let w = width(i, 0)?;
                self.get(A, 0);
                self.load(i, 0, B)?;
                self.get(8, 2);
                if w == 4 {
                    self.narrow(A, 4, false);
                    self.narrow(8, 4, false);
                    self.rr(0xaa000000 | (32 << 10), A, A, 8);
                    self.rr(0xeb000000, 31, 8, B);
                    self.emit(0x54000042);
                } else {
                    self.emit(0xb5000048)
                }
                let ok = self.words.len();
                self.emit(0);
                if w == 8 {
                    self.wide_division_exit(i);
                } else {
                    self.imm(10, 2);
                }
                self.put(TRAP, 10);
                self.imm(10, self.count);
                self.put(DONE, 10);
                self.imm(0, self.ip);
                self.emit(RET);
                self.words[ok] = 0xb5000006 | ((self.words.len() - ok) as u32) << 5;
                self.emit(0x9ac608a7);
                self.emit(0x9b0694e8);
                self.put(0, OUT);
                self.put(2, 8);
            }
            M::Crc32 if std::arch::is_aarch64_feature_detected!("crc") => {
                let dest = slot(i.op0_register())?;
                let width = width(i, 1)?;
                let op = match width {
                    1 => 0x1ac05000,
                    2 => 0x1ac05400,
                    4 => 0x1ac05800,
                    8 => 0x9ac05c00,
                    _ => return Err("invalid CRC32 width".into()),
                };
                if i.op1_kind() == Op::Register && !high(i.op1_register()) {
                    self.get(B, slot(i.op1_register())?);
                } else {
                    self.load(i, 1, B)?;
                }
                self.get(A, dest);
                self.rr(op, OUT, A, B);
                self.put(dest, OUT);
                result = Some(OUT);
            }
            M::Popcnt => {
                self.load(i, 1, A)?;
                self.words.extend_from_slice(&[
                    0x9e6700a0, 0x0e205800, 0x0e31b800,
                    0x9e660007, // fmov, cnt v0.8b, addv, fmov
                    0x710000ff, 0xd53b4208,
                    0x52800029, // Count is nonnegative. CMP clears guest CF, PF is always clear.
                ]);
                self.put(FLAGS, 8);
                self.put(PARITY, 9);
                self.store(i, OUT)?
            }
            M::Tzcnt | M::Lzcnt => {
                let w = width(i, 0)?;
                let sf = if w == 8 { 1 << 31 } else { 0 };
                self.load(i, 1, A)?;
                if m == M::Tzcnt {
                    if w == 2 {
                        self.emit(0x321000a5);
                    }
                    self.emit(0x5ac000a5 | sf);
                }
                self.emit(0x5ac010a7 | sf);
                if m == M::Lzcnt && w == 2 {
                    self.emit(0x510040e7);
                }
                // CF marks a zero input, ZF marks a zero count.
                self.imm(9, CF);
                self.emit(0x710000ff | ((w as u32 * 8) << 10));
                self.emit(0x9a8903e9);
                self.emit(0xb2620128);
                self.emit(0x710000ff);
                self.emit(0x9a890109);
                self.put(FLAGS, 9);
                self.store(i, OUT)?;
            }
            M::Bsr | M::Bsf => {
                self.load(i, 1, A)?;
                self.rr(0xea000000, 31, A, A);
                self.emit(0xd53b4209);
                self.put(FLAGS, 9);
                // A zero source leaves the destination undefined. Keep it intact at all widths.
                let zero = self.words.len();
                self.emit(0);
                if m == M::Bsf {
                    self.emit(0xdac000a5)
                }
                self.emit(0xdac010a7);
                if m == M::Bsr {
                    self.imm(8, 63);
                    self.rr(0xca000000, OUT, OUT, 8)
                }
                self.store(i, OUT)?;
                self.words[zero] = 0x54000000 | (((self.words.len() - zero) as u32) << 5);
            }
            M::Bt | M::Btr | M::Bts | M::Btc if i.op0_kind() == Op::Memory => {
                self.memory_bit(i)?;
            }
            M::Bt | M::Btr | M::Bts | M::Btc if i.op0_kind() == Op::Register => {
                let w = width(i, 0)?;
                self.load(i, 0, A)?;
                self.load(i, 1, B)?;
                self.imm(8, (w * 8 - 1) as u64);
                self.rr(0x8a000000, B, B, 8);
                self.rr(0x9ac02400, 9, A, B);
                self.rr(0xaa200000, 9, 31, 9);
                self.get(10, FLAGS);
                self.emit(0xb3400000 | (35 << 16) | (9 << 5) | 10);
                self.put(FLAGS, 10);
                if m != M::Bt {
                    self.imm(8, 1);
                    self.rr(0x9ac02000, 8, 8, B);
                    self.rr(
                        match m {
                            M::Btr => 0x8a200000,
                            M::Bts => 0xaa000000,
                            _ => 0xca000000,
                        },
                        OUT,
                        A,
                        8,
                    );
                    self.store(i, OUT)?
                }
            }
            M::Pushf => self.push_flags(2),
            M::Pushfd => self.push_flags(4),
            M::Pushfq => self.push_flags(8),
            M::Popf => self.pop_flags(2),
            M::Popfd => self.pop_flags(4),
            M::Popfq => self.pop_flags(8),
            M::Pushad => self.push_all(),
            M::Popad => self.pop_all(),
            M::Lahf => self.lahf(),
            M::Sahf => self.sahf(),
            M::Stc | M::Clc | M::Cmc => {
                self.get(9, FLAGS);
                self.emit(match m {
                    M::Stc => 0x9262f929,
                    M::Clc => 0xb2630129,
                    _ => 0xd2630129,
                });
                self.put(FLAGS, 9);
            }
            M::Cld | M::Std => {
                self.get(9, USER_FLAGS);
                self.emit(if m == M::Std { 0xb2760129 } else { 0x9275f929 });
                self.put(USER_FLAGS, 9);
            }
            M::Push if matches!(i.stack_pointer_increment(), -2 | -4 | -8) => {
                if i.op0_register().is_segment_register() {
                    self.read_selector(i.op0_register());
                } else {
                    self.load(i, 0, A)?;
                }
                self.push(A, -i.stack_pointer_increment() as usize)
            }
            M::Pop if matches!(i.stack_pointer_increment(), 2 | 4 | 8) => self.pop_operand(i)?,
            M::Enter | M::Leave => self.frame(i)?,
            M::Ret => {
                self.get(VA, RSP);
                let word = crate::wow::word();
                self.mem(OUT, word as usize, true);
                let extra = if i.op_count() == 1 {
                    i.immediate16() as u32
                } else {
                    0
                };
                self.advance_stack(VA, word + extra);
                self.put(RSP, VA);
                return Ok(true);
            }
            M::Scasb | M::Scasw | M::Scasd | M::Scasq if i.op1_kind() == Op::MemoryESEDI => {
                if self.scas32(i)? {
                    return Ok(true);
                }
            }
            _ if matches!(
                (i.op0_kind(), i.op1_kind()),
                (Op::MemorySegESI, Op::MemoryESEDI) | (Op::MemoryESEDI, Op::MemorySegESI)
            ) || (i.op0_kind() == Op::MemoryESEDI
                && matches!(m, M::Stosb | M::Stosw | M::Stosd | M::Stosq)) =>
            {
                if self.string_pair32(i)? {
                    return Ok(true);
                }
            }
            M::Lodsb | M::Lodsw | M::Lodsd | M::Lodsq | M::Xlatb => {
                if self.string_load(i)? {
                    return Ok(true);
                }
            }
            M::Loop | M::Loope | M::Loopne | M::Jecxz | M::Jrcxz => {
                self.count_branch(i)?;
                return Ok(true);
            }
            M::Call | M::Jmp if !crate::vm::far_transfer(i) => {
                self.load(i, 0, OUT)?;
                if i.op0_kind() == Op::NearBranch64 {
                    self.direct = Some(i.near_branch_target());
                }
                if m == M::Call {
                    if i.op0_kind() != Op::NearBranch64
                        && i.next_ip() != 0
                        && !crate::wow::enabled()
                    {
                        self.indirect_call = Some(import::Call::Indirect(i.next_ip()));
                    }
                    self.imm(A, i.next_ip());
                    self.push(A, crate::wow::word() as usize)
                } else if i.is_ip_rel_memory_operand() {
                    self.indirect_call = Some(import::Call::Thunk);
                } else if i.ip() == self.entry
                    && i.op0_kind() == Op::Register
                    && !crate::wow::enabled()
                {
                    self.register_jump = true;
                }
                return Ok(true);
            }
            _ if i.is_jcc_short_or_near() => {
                let target = i.near_branch_target();
                let next = i.next_ip();
                // Keep distinct link lookups for forward exits, including rel32.
                if target == self.entry || target > next {
                    let cc = match i.condition_code() {
                        Cond::e | Cond::ne if saved_zero => {
                            Branch::SavedZero(i.condition_code() == Cond::e)
                        }
                        cond => Branch::Condition(self.condition(cond, nzcv)?),
                    };
                    self.jcc = Some((cc, target, next));
                    self.counted = Some(i.ip());
                    return Ok(true);
                }
                let distance = next.abs_diff(target);
                self.imm(A, target);
                if distance < 4096 {
                    let op = if next < target {
                        0xd1000000
                    } else {
                        0x91000000
                    };
                    self.emit(op | ((distance as u32) << 10) | (A << 5) | B);
                } else {
                    self.imm(B, next);
                }
                let c = self.condition(i.condition_code(), nzcv)?;
                self.rr(0x9a800000 | (c << 12), OUT, A, B);
                self.count_choice(i.ip(), c);
                return Ok(true);
            }
            _ if i.condition_code() != Cond::None
                && i.op_count() == 1
                && i.op0_kind() != Op::NearBranch64 =>
            {
                let c = self.condition(i.condition_code(), nzcv)?;
                self.rr(0x9a800400 | ((c ^ 1) << 12), OUT, 31, 31);
                self.store(i, OUT)?
            }
            _ if i.condition_code() != Cond::None
                && i.op_count() == 2
                && i.op0_register().is_gpr() =>
            {
                self.load(i, 1, A)?;
                self.load(i, 0, B)?;
                let c = self.condition(i.condition_code(), None)?;
                self.rr(0x9a800000 | (c << 12), OUT, A, B);
                self.store(i, OUT)?
            }
            m if crate::wow::legacy::supports(m) => {
                self.imm(10, 12);
                self.put(TRAP, 10);
                self.imm(10, self.count);
                self.put(DONE, 10);
                self.imm(0, self.ip);
                self.emit(RET);
            }
            _ => return Err("unsupported".into()),
        }
        if let Some(previous) = previous_flags {
            self.fold_flags(i, previous, nzcv);
        }
        // CMP and TEST saved Z in bit 30 of x9. These moves leave x9 intact.
        if (saved_zero || matches!(nzcv, Some(M::Cmp | M::Test)))
            && i.op0_kind() == Op::Register
            && matches!(
                m,
                M::Mov | M::Movsx | M::Movsxd | M::Movzx | M::Lea | M::Movss | M::Movsd
            )
        {
            self.saved_zero = Some(self.words.len());
        }
        // Only unconditional stores may forward. A conditional path might skip its last STR.
        // Nothing after the STR may write its source or its slot.
        self.forwarded = match result {
            Some(src) if i.op0_kind() == Op::Register && i.op0_register().size() >= 4 => {
                let saved = slot(i.op0_register())?;
                debug_assert!(self.ends_with_store(saved, src), "{i}");
                Some((self.words.len(), saved, src))
            }
            _ => None,
        };
        Ok(false)
    }
}

pub(super) fn string_store(i: &Instruction) -> bool {
    i.op0_kind() == Op::MemoryESRDI
        && matches!(
            i.mnemonic(),
            M::Movsb | M::Movsw | M::Movsd | M::Movsq | M::Stosb | M::Stosw | M::Stosd | M::Stosq
        )
}

pub(super) fn translate(
    ip: u64,
    bytes: &[u8],
    split_stores: bool,
    pages: &mut crate::native::Pages,
    _table: &mut crate::native::Dispatch,
    cache: &crate::vm::blocks::Blocks,
) -> Result<impl DoubleEndedIterator<Item = (u64, Block)> + use<>> {
    let batch = compile(ip, bytes, split_stores, Some((pages, cache)))?;
    let code = pages.publish(&batch.words)?;
    pages.scratch = batch.words;
    pages.scratch.clear();
    Ok(batch.blocks.into_iter().map(move |block| block.bind(&code)))
}

#[derive(Clone)]
struct Emitted {
    address: u64,
    offset: usize,
    bytes: Box<[u8]>,
    count: u32,
    slots: u32,
    faults: Vec<FaultSite>,
    exit: usize,
}

impl Emitted {
    fn bind(self, code: &crate::native::Publication) -> (u64, Block) {
        (
            self.address,
            Block {
                mixed: Default::default(),
                code: code.entry_with_ip(self.address, self.offset, self.faults, self.exit),
                bytes: self.bytes,
                count: self.count,
                slots: self.slots,
            },
        )
    }
}

pub(crate) struct Batch {
    words: Vec<u32>,
    blocks: Vec<Emitted>,
}

impl Batch {
    pub(crate) fn publish_one(&self, pages: &mut crate::native::Pages) -> Result<Block> {
        let [block] = self.blocks.as_slice() else {
            return Err("expected one detached block".into());
        };
        let code = pages.publish(&self.words)?;
        Ok(block.clone().bind(&code).1)
    }
}

type Local<'a> = (&'a mut crate::native::Pages, &'a crate::vm::blocks::Blocks);

pub(crate) fn diagnostic_fences() -> bool {
    crate::tso::mode() == 2
}

// Detached compilation emits just the requested block. Speculative successors
// need the dispatcher's current cache and remaining page capacity.
pub(crate) fn compile(
    ip: u64,
    bytes: &[u8],
    split_stores: bool,
    mut local: Option<Local<'_>>,
) -> Result<Batch> {
    let mut d = Decoder::with_ip(64, bytes, ip, DecoderOptions::NONE);
    let mut e = Emit {
        tso: crate::tso::mode() != 0,
        words: local
            .as_mut()
            .map(|(p, _)| std::mem::take(&mut p.scratch))
            .unwrap_or_default(),
        ..Default::default()
    };
    let mut blocks = Vec::new();
    loop {
        let start = d.position();
        let address = d.ip();
        e.entry = address;
        e.x87_checked = false;
        e.mmx_chain = None;
        let offset = e.words.len();
        let mut previous = start;
        let mut slots = 1;
        let mut end = start;
        let mut jump = false;
        let mut follow = false;
        e.count = 0;
        e.wrote = false;
        e.dispatch = false;
        e.flag_words = None;
        e.nzcv = None;
        e.saved_zero = None;
        e.forwarded = None;
        e.xmm_cache = Default::default();
        e.xmm_address = None;
        while d.can_decode() && e.count < 64 {
            let i = d.decode();
            e.ip = i.ip();
            if crate::vm::strings::compare(&i) {
                follow = true;
                break;
            }
            if string_store(&i) {
                e.flag_words = None;
                e.nzcv = None;
                e.forwarded = None;
                e.xmm_cache = Default::default();
                if split_stores || !e.short_repeat(&i, &bytes[previous..end]) {
                    follow = true;
                    break;
                }
                if e.tso && diagnostic_fences() {
                    e.emit(order::ISH);
                }
                // A fused REP joins two former cache entries. Keep their combined weight.
                slots += 1;
                // Keep the dispatcher's convention of excluding REP from translated steps.
                previous = end;
                end = d.position();
                if e.words.len() - offset >= 960 {
                    follow = true;
                    break;
                }
                continue;
            }
            if !split_stores
                && i.code() == iced_x86::Code::Lea_r64_m
                && e.count <= 61
                && e.words.len() - offset <= 800
                && e.relative_lookup(&i, &mut d)?
            {
                previous = end;
                end = d.position();
                continue;
            }
            if !split_stores
                && e.count <= 61
                && e.words.len() - offset <= 300
                && (e.shifted_logic(&i, &mut d)? || e.vector_stores(&i, &mut d)?)
            {
                previous = end;
                end = d.position();
                continue;
            }
            if !split_stores
                && e.count <= 62
                && e.words.len() - offset <= 700
                && (e.step_memory(&i, &mut d)?
                    || e.scalar_load_pair(&i, &mut d)?
                    || e.store_pair(&i, &mut d)?)
            {
                previous = end;
                end = d.position();
                continue;
            }
            if !split_stores
                && e.count <= 60
                && e.words.len() - offset <= 640
                && e.masked_update(&i, &mut d)?
            {
                previous = end;
                end = d.position();
                continue;
            }
            previous = end;
            let checkpoint = e.words.len();
            let prev_write = e.wrote;
            let pending = e.faults.len();
            match e.instruction(&i, &bytes[end..d.position()]) {
                Ok(branch) => jump = branch,
                Err(reason) if start == 0 && end == start => return Err(format!("{reason}: {i}")),
                Err(_) => {
                    e.wrote = prev_write;
                    e.faults.truncate(pending);
                    e.words.truncate(checkpoint);
                    break;
                }
            }
            end = d.position();
            e.count += 1;
            if jump || (e.wrote && split_stores) || e.words.len() - offset >= 960 {
                follow = !jump || i.mnemonic() == M::Call;
                break;
            }
            if e.wrote {
                e.wrote = false;
            }
        }
        follow |= e.count == 64 && !jump;
        // A truncated lookahead must not create a shorter block than a fresh decode.
        if end == start || (start != 0 && !jump && !d.can_decode()) {
            e.words.truncate(offset);
            break;
        }
        if !jump {
            e.direct = Some(ip + end as u64);
            e.imm(OUT, ip + end as u64)
        }
        if !split_stores && matches!(e.jcc, Some((_, target, _)) if target == address) {
            e.scalar_loop(offset, &bytes[start..end]);
        }
        e.finish(offset);
        // All finish paths end in RET. The handler supplies x0 and skips the normal accounting.
        let exit = e.words.len() - 1;
        debug_assert_eq!(e.words[exit], RET);
        blocks.push(Emitted {
            address,
            offset,
            bytes: bytes[start..end].into(),
            count: e.count as u32,
            slots,
            faults: std::mem::take(&mut e.faults),
            exit,
        });
        let Some((pages, cache)) = &local else { break };

        // Successors are speculative until their bytes are validated.
        if !follow
            || !pages.pack
            || split_stores
            || blocks.len() == 16
            || !pages.room_for_next(&e.words, blocks.len())
            || !d.can_decode()
            || cache.contains_key(&d.ip())
        {
            break;
        }
        e.words
            .resize(e.words.len().next_multiple_of(4), 0xd503201f);
    }
    Ok(Batch {
        words: e.words,
        blocks,
    })
}

#[cfg(test)]
mod coverage;
#[cfg(test)]
mod numeric_tests;

// End isolated 4 KiB test regions at a host boundary, including 16 KiB Macs.
#[cfg(test)]
const TEST_PAGE: u64 = 0x6_0000_0000 - 4096;

#[cfg(test)]
fn test_region(
    image: &mut crate::pe::Image,
    start: u64,
    size: u64,
    protection: u64,
    byte: u8,
) -> usize {
    let offset = image.mem.offset(start);
    image.protect_pages(start, start + size, 4);
    image.mem[offset..offset + size as usize].fill(byte);
    image.protect_pages(start, start + size, protection);
    image.windows.push(crate::pe::Window {
        start,
        size,
        offset,
        protection,
    });
    offset
}

#[test]
fn retained_baseline_block_size() {
    assert!(size_of::<Block>() <= 56, "{}", size_of::<Block>());
}
