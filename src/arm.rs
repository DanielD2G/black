mod adx;
mod bit_string;
mod bmi;
mod counter;
pub(crate) mod division;
mod double_shift;
mod exchange;
mod flags;
mod frame;
pub(crate) mod inspect;
mod relative;
mod repeat;
mod ring;
mod segments;
mod shifted;
mod vector;
pub(crate) mod x87;
mod xsave;
use crate::native::Native;
use crate::pe::Result;
use iced_x86::{
    ConditionCode as Cond, Decoder, DecoderOptions, Instruction, Mnemonic as M, OpKind as Op,
    Register as R,
};

const FLAGS: u32 = 16;
const PARITY: u32 = 17;
const USER_FLAGS: u32 = std::mem::offset_of!(crate::native::Cpu, user_flags) as u32 / 8;
const FAULT: u32 = 19;
const DONE: u32 = 20;
const TRAP: u32 = 21;
const DIRTY: u32 = 90;
const RSP: u32 = 4;
const RET: u32 = 0xd65f03c0;
const A: u32 = 5;
const B: u32 = 6;
const OUT: u32 = 7;
const VA: u32 = 12;
const PTR: u32 = 13;
const STORE_END: u32 = 17;
const CF: u64 = 1 << 29;

pub struct Block {
    pub code: Native,
    pub bytes: Vec<u8>,
    pub count: u64,
    pub slots: usize,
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
    words: Vec<u32>,
    cold: Vec<u32>,
    secondary_read: bool,
    misses: Vec<(usize, usize, bool)>,
    wrote: bool,
    dispatch: bool,
    entry: u64,
    jcc: Option<(Branch, u64, u64)>,
    saved_zero: Option<usize>,
    direct: Option<u64>,
    ip: u64,
    count: u64,
    flag_words: Option<std::ops::Range<usize>>,
    nzcv: Option<M>,
    forwarded: Option<(usize, u32, u32)>,
    // V16..23 mirror MMX writes only between consecutive packed operations.
    mmx_chain: Option<(usize, u8)>,
    x87_checked: bool,
    // Valid low bytes of XMM0..15 mirrored in caller-saved V16..31 within this block.
    xmm_cache: [XmmCache; 16],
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
    // x0..x3 hold CPU, arena, length and virtual base. Guest pointers never become branch targets.
    fn guard(&mut self, n: usize, write: bool) {
        self.guard_range(n, write, false)
    }
    fn guard_range(&mut self, n: usize, write: bool, aligned: bool) {
        self.checked_range::<false>(n, write, if aligned { n } else { 1 });
    }
    fn checked_range<const REPEAT: bool>(&mut self, n: usize, write: bool, align: usize) -> usize {
        self.span_guard::<REPEAT>(n, write, align, false)
    }
    fn span_guard<const REPEAT: bool>(
        &mut self,
        n: usize,
        write: bool,
        align: usize,
        fallback: bool,
    ) -> usize {
        self.memory_guard::<REPEAT, false, false>(n, write, align, fallback, None)
    }
    fn memory_guard<const REPEAT: bool, const RMW: bool, const BATCH: bool>(
        &mut self,
        n: usize,
        write: bool,
        align: usize,
        fallback: bool,
        read_hint: Option<u32>,
    ) -> usize {
        debug_assert!(align.is_power_of_two());
        debug_assert!(
            read_hint.is_none() || (matches!(n, 1 | 2 | 4 | 8 | 16) && !write && !REPEAT && !RMW)
        );
        let alignment = if align > 1 {
            self.emit(0xf240019f | ((align.trailing_zeros() - 1) << 10));
            self.emit(0);
            self.words.len() - 1
        } else {
            0
        };
        self.rr(0xcb000000, PTR, VA, 3);
        let in_main = if n == 1 {
            self.rr(0xeb000000, 31, PTR, 2);
            0x54000003 // b.lo
        } else {
            self.emit(0xd1000000 | (n as u32) << 10 | (2 << 5) | 11);
            self.rr(0xeb000000, 31, PTR, 11);
            0x54000009 // b.ls
        };
        let jump = self.words.len();
        self.emit(0);
        // Hash 64 KiB chunks as in Dispatch::sync. Verify the full range on every collision.
        self.emit(if write { 0x9140908e } else { 0x9140808e });
        self.emit(0xca4c2d8f);
        self.emit(0xd35069ef);
        self.emit(0xf86f79ce);
        let missing = self.words.len();
        self.emit(0);
        let alias = BATCH.then(|| {
            debug_assert!(fallback && n <= 512);
            // Only disjoint sparse views have a nonzero hint span.
            self.emit(0xf94019cf); // ldr x15, [x14, #48]
            self.emit(0);
            self.words.len() - 1
        });
        self.emit(0xa94045d0);
        self.emit(0xcb10018d);
        if n != 1 {
            self.emit(0xd1000231 | ((n as u32) << 10));
        }
        self.emit(0xeb1101bf);
        if let Some(base) = read_hint {
            self.emit(0xa9430000 | ((base + 2) << 10) | (14 << 5) | (base + 1));
        } else {
            // Load backing offset and executable limit as a pair. Keep x17 live until store exit.
            self.emit(0xa94145d0);
        }
        self.emit(if write { 0xf94015ce } else { 0xf94011ce });
        let miss = in_main ^ 1;
        self.emit(miss | (((missing.wrapping_sub(self.words.len()) as u32) & 0x7ffff) << 5));
        if write && (REPEAT || RMW) {
            self.emit(0x9140a08e);
            self.emit(0x912801ce);
            self.emit(0xf86f79ce);
            if REPEAT {
                self.emit(0xb500006e);
            } else {
                // A hash collision alone does not imply a restricted alias at VA.
                self.emit(0xb40000ee);
                self.emit(0xa9402dca);
                self.rr(0xcb000000, 10, VA, 10);
                self.rr(0xeb000000, 31, 10, 11);
                self.emit(0x540000a3);
                self.emit(0xf94015ce);
                self.emit(0xb5ffff6e);
            }
        }
        if let Some(base) = read_hint {
            self.mov(base, 16);
            self.rr(0x8b000000, base + 2, 1, base + 2);
        } else {
            self.emit(0x8b1001ad);
        }
        let found = self.words.len();
        self.emit(0);
        let fault = self.words.len();
        if let Some(alias) = alias {
            self.words[alias] = 0xb400000f | (((fault - alias) as u32) << 5);
        }
        self.words[missing] = 0xb400000e | (((fault - missing) as u32) << 5);
        if align > 1 {
            self.words[alignment] = 0x54000001 | (((fault - alignment) as u32) << 5);
        }
        if fallback {
            self.emit(0);
        } else if REPEAT {
            self.imm(B, 0);
            self.emit(RET);
        } else {
            self.imm(10, 1);
            self.put(TRAP, 10);
            self.imm(10, self.count);
            self.emit(0xa909a80c); // stp x12, x10, [x0, #152] (fault, completed)
            self.imm(0, self.ip);
            self.emit(RET);
        }
        self.words[jump] = in_main | (((self.words.len() - jump) as u32) << 5);
        if let Some(base) = read_hint {
            self.mov(base, 3);
            self.emit(0xd1003c40 | (base + 1)); // sub span, x2, #15
            self.mov(base + 2, 1);
        }
        if write {
            // The stack and heap usually lie above every read-only main page.
            self.emit(0xa94c4410);
            self.emit(0xeb10019f);
            let fast = self.words.len();
            self.emit(0);
            self.emit(0xf9416c10);
            self.emit(0xd34cfdae);
            self.emit(0x386e6a0f);
            if n > 1 {
                self.emit(0x910001ae | (((n - 1) as u32) << 10));
                self.emit(0xd34cfdce);
                self.emit(0x386e6a0e);
                self.emit(0x2a0e01ef);
            }
            // PAGE_READONLY and PAGE_EXECUTE_READ use bits 1 and 5.
            self.emit(0x7203e1ff);
            self.emit(
                0x54000001
                    | (((fault as u32).wrapping_sub(self.words.len() as u32) & 0x7ffff) << 5),
            );
            // Sign-extend PAGE_EXECUTE_READWRITE to the limit compared by the store exit.
            self.emit(0x934619f1);
            self.words[fast] = 0x54000002 | (((self.words.len() - fast) as u32) << 5);
        }
        self.words[found] = 0x14000000 | (self.words.len() - found) as u32;
        if read_hint == Some(22) {
            self.emit(0xd2f0001c); // Invalidate the writable page on every primary refill.
        }
        if read_hint.is_none() {
            self.rr(0x8b000000, PTR, 1, PTR);
        }
        fault
    }
    fn mem(&mut self, reg: u32, n: usize, load: bool) {
        self.wrote |= !load;
        self.guard(n, !load);
        let opcode = if load { 0x39400000 } else { 0x39000000 };
        self.emit(opcode | (n.trailing_zeros() << 30) | (PTR << 5) | reg);
    }
    fn scalar_read(&mut self, i: &Instruction, n: usize, load: u32) -> Result<()> {
        if i.memory_size().size() != n {
            return Err("scalar width mismatch".into());
        }
        self.address(i, true)?;
        self.scalar_read_at(i, n, load);
        Ok(())
    }
    fn scalar_read_at(&mut self, i: &Instruction, n: usize, load: u32) {
        let hint = if i.memory_index() == R::None && !self.secondary_read {
            22
        } else {
            25
        };
        self.rr(0xcb000000, PTR, VA, hint);
        self.rr(0xeb000000, 31, PTR, hint + 1);
        // Keep both the alternate read and the full mapping check off the hit path.
        let alternate =
            hint == 25 && (i.op0_register().is_xmm() || i.memory_index() != R::None && n >= 4);
        self.misses
            .push((self.words.len(), self.cold.len(), alternate));
        self.emit(0);
        std::mem::swap(&mut self.words, &mut self.cold);
        if alternate {
            // An indexed read in the primary view need not evict a second stream.
            self.emit(0xb40000da); // cbz x26, refill
            self.rr(0xcb000000, PTR, VA, 22);
            self.rr(0xeb000000, 31, PTR, 23);
            self.emit(0x54000062); // b.hs to the normal refill
            self.emit(load | (PTR << 16) | (24 << 5));
            self.emit(0);
        }
        self.memory_guard::<false, false, false>(n, false, 1, false, Some(hint));
        self.emit(0);
        std::mem::swap(&mut self.words, &mut self.cold);
        self.emit(load | (PTR << 16) | ((hint + 2) << 5));
    }
    fn append_misses(&mut self) {
        let base = self.words.len();
        self.words.append(&mut self.cold);
        let mut end = self.words.len();
        for (site, offset, alternate) in self.misses.drain(..).rev() {
            let target = base + offset;
            if alternate {
                let back = (site + 2).wrapping_sub(target + 5) as u32;
                self.words[target + 5] = 0x14000000 | (back & 0x3ffffff);
            }
            self.words[site] = 0x54000002 | (((target - site) as u32) << 5);
            let back = (site + 1).wrapping_sub(end - 1) as u32;
            self.words[end - 1] = 0x14000000 | (back & 0x3ffffff);
            end = target;
        }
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
        self.put(FLAGS, 10);
        if let Some(pos) = skip {
            self.words[pos] = 0x34000006 | (((self.words.len() - pos) as u32) << 5);
        }
        self.store(i, OUT)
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
    fn pop_return(&mut self, first: &Instruction, d: &mut Decoder<'_>) -> Result<bool> {
        use iced_x86::Code;
        let pos = d.position();
        let pops = [*first, d.decode(), d.decode()];
        let ret = d.decode();
        if pops
            .iter()
            .any(|i| i.code() != Code::Pop_r64 || i.op0_register() == R::RSP)
            || ret.code() != Code::Retnq
        {
            d.set_position(pos).unwrap();
            d.set_ip(first.next_ip());
            return Ok(false);
        }
        self.get(VA, RSP);
        let miss = self.memory_guard::<false, false, true>(32, false, 1, true, None);
        for j in [0, 2] {
            let rhs = if j == 0 { B } else { OUT };
            self.emit(0xa9400000 | ((j as u32) << 15) | (rhs << 10) | (PTR << 5) | A);
            self.put(slot(pops[j].op0_register())?, A);
            if j == 0 {
                self.put(slot(pops[1].op0_register())?, B);
            }
        }
        self.emit(0x91000000 | (32 << 10) | (VA << 5) | VA);
        self.put(RSP, VA);
        let done = self.words.len();
        self.emit(0);

        // Partial or overlapping stacks must retain the exact fault PC and each preceding write.
        self.words[miss] = 0x14000000 | ((self.words.len() - miss) as u32);
        for i in pops.iter().chain([&ret]) {
            self.ip = i.ip();
            self.instruction(i, &[])?;
            self.count += 1;
        }
        self.words[done] = 0x14000000 | ((self.words.len() - done) as u32);
        Ok(true)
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
        // Preserve PTR, VA and STORE_END through the ALU and check permission before changing flags.
        self.address(i, true)?;
        self.memory_guard::<false, true, false>(w, true, 1, false, None);
        self.emit(0x39400000 | (w.trailing_zeros() << 30) | (PTR << 5) | A);
        Ok(())
    }
    fn store_rmw(&mut self, i: &Instruction, w: usize) -> Result<()> {
        if i.op0_kind() == Op::Memory {
            self.emit(0x39000000 | (w.trailing_zeros() << 30) | (PTR << 5) | OUT);
            self.wrote = true;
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
            self.put(FLAGS, 9);
            self.parity_pair(OUT, aux);
            if !STORED {
                self.store_rmw(i, w)?;
            }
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
        self.alu_status(i, shift, aux, size_mask);
        if !STORED && !matches!(m, M::Cmp | M::Test) {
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
        // Native::run keeps the block budget in x20 and the instruction count in x21 across links.
        self.emit(0x910002b5 | (self.count as u32) << 10);
        self.emit(0xd1000694);
    }
    fn continue_after_store(&mut self, next: u64) {
        // A write below the last executable byte must leave the block before decoding continues.
        self.rr(0xeb000000, 31, VA, STORE_END);
        let skip = self.words.len();
        self.emit(0);
        self.account();
        self.imm(9, 1);
        self.put(DIRTY, 9);
        self.imm(0, next);
        self.emit(RET);
        self.words[skip] = 0x54000002 | ((self.words.len() - skip) as u32) << 5;
        self.wrote = false;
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
        // The target is in this same block. x20 still bounds every iteration.
        let delta = (start.wrapping_sub(self.words.len()) as u32) & 0x7ffff;
        self.emit(0xb5000014 | (delta << 5));
        self.imm(0, self.entry);
        self.emit(RET);
    }
    fn finish(&mut self, start: usize) {
        self.account();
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
            self.imm(OUT, next);
            self.direct = Some(next);
        }
        let dirty = self.wrote.then(|| {
            self.rr(0xeb000000, 31, VA, STORE_END);
            self.emit(0x9a9f27e9);
            self.put(DIRTY, 9);
            self.emit(0);
            self.words.len() - 1
        });
        let first = self.jcc.take().map(|(cc, target, next)| {
            debug_assert!(dirty.is_none());
            let taken = self.words.len();
            self.emit(0);
            self.imm(OUT, next);
            let stop = self.words.len();
            self.emit(0);
            let miss = self.primary(Some(next));
            self.words[taken] = cc.word((self.words.len() - taken) as u32, false);
            self.imm(OUT, target);
            self.direct = Some(target);
            (stop, miss)
        });
        let budget = self.words.len();
        self.emit(0);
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
        let end = self.words.len();
        for (stop, tag) in first.into_iter().chain([(budget, miss)]) {
            self.words[stop] = 0xb4000014 | (((end - stop) as u32) << 5);
            self.words[tag] = 0x54000001 | (((secondary - tag) as u32) << 5);
            self.words[tag + 1] = 0xb400000b | (((end - tag - 1) as u32) << 5);
        }
        if let Some(p) = dirty {
            self.words[p] = 0x54000003 | (((end - p) as u32) << 5);
        }
        self.mov(0, OUT);
        self.emit(RET)
    }
    fn exchange(&mut self, i: &Instruction) -> Result<()> {
        let m = i.mnemonic();
        let width = if m == M::Cmpxchg16b { 16 } else { width(i, 0)? };
        let wide = width == 8;
        self.get(B, 0);
        if i.op_count() == 2 {
            self.load(i, 1, OUT)?;
        }
        self.address(i, true)?;
        self.memory_guard::<false, true, false>(width, true, 1, false, None);
        if m == M::Cmpxchg16b {
            self.exchange_alignment(width);
            self.get(7, 0);
            self.get(8, 2);
            self.get(9, 3);
            self.get(10, 1);
            // Store back even on mismatch so a successful exclusive pair validates both halves.
            for op in [
                0xc87f99a5, 0xeb0700bf, 0xfa4800c0, 0x9a85012e, 0x9a86014f, 0xc82bbdae, 0x35ffff4b,
                0xd5033bbf, 0xd53b4209, 0x92620129,
            ] {
                self.emit(op);
            }
            self.get(10, FLAGS);
            self.emit(0x9261f94a);
            self.emit(0xaa09014a);
            self.put(FLAGS, 10);
            self.put(0, 5);
            self.put(2, 6);
            self.wrote = true;
            return Ok(());
        }
        let logic = matches!(m, M::And | M::Or | M::Xor | M::Add | M::Sub);
        if logic || m == M::Xadd {
            self.mov(B, OUT);
        }
        self.atomic_update(
            width,
            |_| {},
            |e| {
                let sf = if wide { 1 << 31 } else { 0 };
                match m {
                    M::Xchg => {}
                    M::Cmpxchg => {
                        e.emit(sf | 0x6b0500c8);
                        e.emit(0x9a8500ea);
                        return 10;
                    }
                    M::Inc => e.emit(sf | 0x310004a7),
                    M::Dec => e.emit(sf | 0x710004a7),
                    _ => {
                        let op = match m {
                            M::And => 0x6a000000,
                            M::Or => 0x2a000000,
                            M::Xor => 0x4a000000,
                            M::Add | M::Xadd => 0x2b000000,
                            M::Sub => 0x6b000000,
                            _ => unreachable!(),
                        };
                        e.rr(op | sf, OUT, A, B);
                    }
                }
                OUT
            },
        );
        if logic {
            if matches!(m, M::Or | M::Xor) {
                self.rr(if wide { 0xea000000 } else { 0x6a000000 }, 31, OUT, OUT);
            }
            self.emit(0xd53b4209);
            if m != M::Sub {
                self.emit(0xd2630129);
            }
            self.put(FLAGS, 9);
            if matches!(m, M::Add | M::Sub) {
                self.rr(0x4a000000, 14, A, B);
                self.parity_pair(OUT, 14);
            } else {
                self.parity_pair(OUT, OUT);
            }
            self.wrote = true;
            return Ok(());
        }
        if matches!(m, M::Inc | M::Dec) {
            self.emit(0xd53b4209);
            self.get(10, FLAGS);
            self.emit(0xd35d754a);
            self.emit(0xb3630149);
            self.put(FLAGS, 9);
            self.parity_pair(OUT, A);
            self.wrote = true;
            return Ok(());
        }
        if m == M::Xadd {
            self.emit(0xd53b4209);
            self.emit(0xd2630129);
            self.put(FLAGS, 9);
            self.rr(0x4a000000, 14, A, B);
            self.parity_pair(OUT, 14);
            self.put(slot(i.op1_register())?, A);
            self.wrote = true;
            return Ok(());
        }
        if m == M::Xchg {
            if width < 4 {
                self.store_register(i.op1_register(), width, A)?;
            } else {
                self.put(slot(i.op1_register())?, A);
            }
            self.wrote = true;
            return Ok(());
        }
        self.emit(0xd53b4209);
        self.rr(0x4a000000, 14, A, B);
        self.emit(0x9a8500c5);
        self.put(0, A);
        self.put(FLAGS, 9);
        self.parity_pair(8, 14);
        self.wrote = true;
        Ok(())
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
                self.guard(1, false);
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
                self.guard(64, true);
                for pair in 0..4 {
                    self.emit(0xa9007c1f | pair << 16 | PTR << 5);
                }
                self.wrote = true;
            }
            M::Mfence => self.emit(0xd5033bbf),
            M::Xsave | M::Xsave64 | M::Xrstor | M::Xrstor64 => return self.xsave(i),
            M::Lfence => self.emit(0xd50339bf),
            M::Pause => {
                self.emit(0xd503203f);
                self.imm(OUT, i.next_ip());
                self.imm(10, 4);
                self.put(TRAP, 10);
                self.dispatch = true;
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
            M::Cmpxchg8b => self.exchange8(i)?,
            M::Cmpxchg16b => self.exchange(i)?,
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
                let w = width(i, 0)?;
                if w < 4 || matches!(m, M::Adc | M::Sbb | M::Neg | M::Not) {
                    self.locked_alu(i, w)?;
                } else {
                    self.exchange(i)?;
                }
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
            M::Xchg if i.op0_kind() == Op::Memory => self.exchange(i)?,
            M::Cmpxchg | M::Xadd if i.op0_kind() == Op::Memory && matches!(width(i, 0)?, 4 | 8) => {
                self.exchange(i)?
            }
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
                self.put(FLAGS, 10);
                self.words[skip] = 0xb4000006 | ((self.words.len() - skip) as u32) << 5;
                self.store(i, A)?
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
                self.put(FLAGS, 9);
                if let Some(pos) = skip {
                    self.words[pos] = 0x34000006 | (((self.words.len() - pos) as u32) << 5);
                }
                self.store(i, OUT)?;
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
                if memory {
                    self.store_rmw(i, w)?;
                } else if w >= 4 {
                    self.put(slot(i.op0_register())?, OUT);
                    result = Some(OUT);
                } else {
                    self.store_register(i.op0_register(), w, OUT)?;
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
            M::Pushf | M::Pushfq => self.push_flags(if m == M::Pushf { 2 } else { 8 }),
            M::Popf | M::Popfq => self.pop_flags(if m == M::Popf { 2 } else { 8 }),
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
            M::Push if matches!(i.stack_pointer_increment(), -2 | -8) => {
                if i.op0_register().is_segment_register() {
                    self.read_selector(i.op0_register());
                } else {
                    self.load(i, 0, A)?;
                }
                self.push(A, -i.stack_pointer_increment() as usize)
            }
            M::Pop if matches!(i.stack_pointer_increment(), 2 | 8) => self.pop_operand(i)?,
            M::Enter | M::Leave => self.frame(i)?,
            M::Ret => {
                self.get(VA, RSP);
                self.mem(OUT, 8, true);
                let extra = if i.op_count() == 1 {
                    i.immediate16() as u32
                } else {
                    0
                };
                self.advance_stack(VA, 8 + extra);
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
                    self.imm(A, i.next_ip());
                    self.push(A, 8)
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
            _ => return Err("unsupported".into()),
        }
        if let Some(previous) = previous_flags {
            self.fold_flags(i, previous, nzcv);
        }
        // CMP and TEST saved Z in bit 30 of x9. These moves leave x9 intact
        // on both read paths, even when the mapping checks overwrite NZCV.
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
        self.forwarded = match result {
            Some(src) if i.op0_kind() == Op::Register && i.op0_register().size() >= 4 => {
                let saved = slot(i.op0_register())?;
                debug_assert_eq!(self.words.last(), Some(&(0xf9000000 | saved << 10 | src)));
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

#[derive(Default)]
struct PointerReads {
    base: Option<R>,
    indexed: Option<bool>,
}

impl PointerReads {
    fn secondary(&mut self, i: &Instruction, d: &mut Decoder<'_>, count: u64) -> bool {
        if self.indexed == Some(true) {
            return false;
        }
        if i.memory_index() != R::None {
            self.indexed = Some(true);
            return false;
        }
        if i.code() == iced_x86::Code::Mov_r64_rm64 && i.op1_kind() == Op::Memory {
            self.base = Some(i.op0_register());
            return false;
        }
        if self.base != Some(i.memory_base())
            || !i.op0_register().is_xmm()
            || i.op1_kind() != Op::Memory
        {
            return false;
        }
        // Leave the second range to indexed streams. Scan once, only on a pointer use.
        !*self.indexed.get_or_insert_with(|| {
            let pos = d.position();
            let ip = d.ip();
            let indexed = d
                .iter()
                .take(63 - count as usize)
                .take_while(|next| next.flow_control() == iced_x86::FlowControl::Next)
                .any(|next| next.memory_index() != R::None);
            d.set_position(pos).unwrap();
            d.set_ip(ip);
            indexed
        })
    }
}

pub(super) fn translate(
    ip: u64,
    bytes: &[u8],
    split_stores: bool,
    pages: &mut crate::native::Pages,
    table: &mut crate::native::Dispatch,
    cache: &std::collections::HashMap<u64, Block>,
) -> Result<impl DoubleEndedIterator<Item = (u64, Block)> + use<>> {
    let mut d = Decoder::with_ip(64, bytes, ip, DecoderOptions::NONE);
    let mut e = Emit {
        words: std::mem::take(&mut pages.scratch),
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
        let mut pointers = PointerReads::default();
        while d.can_decode() && e.count < 64 {
            let i = d.decode();
            e.ip = i.ip();
            e.secondary_read = pointers.secondary(&i, &mut d, e.count);
            if crate::vm::strings::compare(&i) {
                follow = true;
                break;
            }
            if string_store(&i) {
                e.flag_words = None;
                e.nzcv = None;
                e.forwarded = None;
                e.xmm_cache = Default::default();
                if split_stores || !e.short_repeat(&i, &bytes[previous..end], pages, table)? {
                    follow = true;
                    break;
                }
                // A fused REP joins two former cache entries. Keep their combined weight.
                slots += 1;
                // Keep the dispatcher's convention of excluding REP from translated steps.
                previous = end;
                end = d.position();
                if e.words.len() - offset + e.cold.len() >= 960 {
                    follow = true;
                    break;
                }
                continue;
            }
            if !split_stores
                && i.code() == iced_x86::Code::Pop_r64
                && e.count <= 60
                && e.words.len() - offset + e.cold.len() <= 700
                && e.pop_return(&i, &mut d)?
            {
                end = d.position();
                jump = true;
                break;
            }
            if !split_stores
                && i.code() == iced_x86::Code::Lea_r64_m
                && e.count <= 61
                && e.words.len() - offset + e.cold.len() <= 800
                && e.relative_lookup(&i, &mut d)?
            {
                pointers.indexed = Some(true);
                previous = end;
                end = d.position();
                continue;
            }
            if !split_stores
                && e.count <= 61
                && e.words.len() - offset + e.cold.len() <= 300
                && (e.shifted_logic(&i, &mut d)? || e.vector_stores(&i, &mut d)?)
            {
                previous = end;
                end = d.position();
                continue;
            }
            if !split_stores
                && e.count <= 62
                && e.words.len() - offset + e.cold.len() <= 700
                && (e.step_memory(&i, &mut d, &mut pointers)?
                    || e.scalar_load_pair(&i, &mut d)?
                    || e.store_pair(&i, &mut d)?)
            {
                previous = end;
                end = d.position();
                continue;
            }
            if !split_stores
                && e.count <= 60
                && e.words.len() - offset + e.cold.len() <= 640
                && e.masked_update(&i, &mut d)?
            {
                previous = end;
                end = d.position();
                continue;
            }
            previous = end;
            let checkpoint = e.words.len();
            let prev_write = e.wrote;
            let pending = (e.misses.len(), e.cold.len());
            match e.instruction(&i, &bytes[end..d.position()]) {
                Ok(branch) => jump = branch,
                Err(reason) if start == 0 && end == start => return Err(format!("{reason}: {i}")),
                Err(_) => {
                    e.wrote = prev_write;
                    e.misses.truncate(pending.0);
                    e.cold.truncate(pending.1);
                    e.words.truncate(checkpoint);
                    break;
                }
            }
            end = d.position();
            e.count += 1;
            if jump || (e.wrote && split_stores) || e.words.len() - offset + e.cold.len() >= 960 {
                follow = !jump || i.mnemonic() == M::Call;
                break;
            }
            if e.wrote {
                e.continue_after_store(i.next_ip())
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
        e.append_misses();
        blocks.push((address, offset, bytes[start..end].to_vec(), e.count, slots));

        // Calls and interpreted string operations still exit through the normal dispatcher.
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
    let code = pages.publish(&e.words)?;
    e.words.clear();
    pages.scratch = e.words;
    Ok(blocks
        .into_iter()
        .map(move |(ip, offset, bytes, count, slots)| {
            (
                ip,
                Block {
                    code: code.entry(offset),
                    bytes,
                    count,
                    slots,
                },
            )
        }))
}

#[cfg(test)]
mod coverage;
#[cfg(test)]
mod numeric_tests;
