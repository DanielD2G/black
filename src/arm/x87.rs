mod environment;
pub(crate) use environment::{AREA, frstor, fsave};
mod math;
mod mmx;
mod number;
pub(crate) mod region;
mod transcendental;
use super::*;
use crate::native::Cpu;

type Raw = [u8; 10];
const C0: u16 = 1 << 8;
const C1: u16 = 1 << 9;
const C2: u16 = 1 << 10;
const C3: u16 = 1 << 14;
const TOP: u16 = 7 << 11;
const INTEGER: u64 = 1 << 63;
const SPECIAL: u16 = 0x7fff;
const INDEFINITE: Raw = [0, 0, 0, 0, 0, 0, 0, 0xc0, 0xff, 0xff];

#[derive(Clone, Default, Debug, PartialEq)]
#[repr(C)]
pub(crate) struct State {
    pub(crate) status: u16,
    pub(crate) used: u8,
    pub(crate) stack: [Raw; 8],
    pub(crate) opcode: u16,
    pub(crate) ip: u64,
    pub(crate) operand: u64,
}

#[inline]
fn split(v: Raw) -> (u64, u16) {
    (
        u64::from_le_bytes(v[..8].try_into().unwrap()),
        u16::from_le_bytes([v[8], v[9]]),
    )
}

#[inline]
fn pack(m: u64, e: u16) -> Raw {
    let ([a, b, c, d, f, g, h, i], [j, k]) = (m.to_le_bytes(), e.to_le_bytes());
    [a, b, c, d, f, g, h, i, j, k]
}

#[inline]
fn normalize(m: u64, e: u16) -> (u64, i32) {
    let shift = m.leading_zeros();
    (m << shift, i32::from(e.max(1)) - shift as i32)
}

#[inline]
fn result(m: u64, e: i32, sign: u16) -> Raw {
    if m == 0 {
        return pack(0, sign);
    }
    let shift = m.leading_zeros() as i32;
    let e = e - shift;
    let m = m << shift;
    if e > 0 {
        pack(m, sign | e as u16)
    } else {
        pack(m.checked_shr((1 - e) as u32).unwrap_or(0), sign)
    }
}

fn remainder(x: Raw, y: Raw) -> (Raw, u16) {
    reduce(x, y, false)
}

#[inline(always)]
fn reduce(x: Raw, y: Raw, nearest: bool) -> (Raw, u16) {
    let (a, xe) = split(x);
    let (b, ye) = split(y);
    let sign = xe & 0x8000;
    let (ex, ey) = (xe & SPECIAL, ye & SPECIAL);
    // Equal normal exponents imply a truncated quotient of zero or one.
    if !nearest && ex == ey && ex != 0 && ex < SPECIAL && (a & b) >= INTEGER {
        return if a >= b {
            (result(a - b, i32::from(ex), sign), C1)
        } else {
            (x, 0)
        };
    }
    if (ex != 0 && a < INTEGER) || (ey != 0 && b < INTEGER) {
        return (INDEFINITE, 1);
    }
    if (ex == SPECIAL && a != INTEGER) || (ey == SPECIAL && b != INTEGER) {
        let quiet = INTEGER >> 1;
        let (value, exp) = if ex == SPECIAL && a != INTEGER {
            (a, xe)
        } else {
            (b, ye)
        };
        let invalid = (ex == SPECIAL && a != INTEGER && a & quiet == 0)
            || (ey == SPECIAL && b != INTEGER && b & quiet == 0);
        return (pack(value | quiet, exp), u16::from(invalid));
    }
    if b == 0 || ex == SPECIAL {
        return (INDEFINITE, 1);
    }
    let flags = if (ex == 0 && a != 0) || ey == 0 { 2 } else { 0 };
    if a == 0 || ey == SPECIAL {
        return (x, flags);
    }
    let (a, ex) = normalize(a, ex);
    let (b, ey) = normalize(b, ey);
    let delta = ex - ey;
    if nearest && delta == -1 && a > b {
        return (result(b - (a - b), ex, sign ^ 0x8000), flags | C1);
    }
    if delta < 0 {
        return (result(a, ex, sign), flags);
    }
    // FPREM performs one reduction per instruction. Large gaps permit 32 to 63 bits.
    let shift = if delta < 64 { delta } else { 32 + (delta & 31) };
    let (q, m) = if shift == 0 {
        if a >= b { (1, a - b) } else { (0, a) }
    } else {
        let wide = u128::from(a) << shift;
        ((wide / u128::from(b)) as u16, (wide % u128::from(b)) as u64)
    };
    let (q, m, sign) = if nearest && delta < 64 && (m > b - m || (m == b - m && q & 1 != 0)) {
        (q.wrapping_add(1), b - m, sign ^ 0x8000)
    } else {
        (q, m, sign)
    };
    let condition = if delta >= 64 {
        C2
    } else {
        ((q & 4) << 6) | ((q & 2) << 13) | ((q & 1) << 9)
    };
    (result(m, ex - shift, sign), flags | condition)
}

impl State {
    fn top(&self) -> usize {
        ((self.status >> 11) & 7) as usize
    }

    fn set_top(&mut self, top: usize) {
        self.status = (self.status & !(TOP | C1)) | (((top & 7) as u16) << 11);
    }

    /// Without what empty registers hold. Tier two never writes that back.
    #[cfg(test)]
    pub(crate) fn occupied(&self) -> Self {
        let mut s = self.clone();
        for (n, slot) in s.stack.iter_mut().enumerate() {
            if s.used >> n & 1 == 0 {
                *slot = [0; 10];
            }
        }
        s
    }

    pub(crate) fn restore(&mut self, data: &[u8]) {
        self.load_fx(&data[256..], true);
    }

    fn load_fx(&mut self, data: &[u8], wide: bool) {
        let mask = if wide { u64::MAX } else { u32::MAX as u64 };
        self.status = u16::from_le_bytes([data[2], data[3]]);
        self.used = data[4];
        self.opcode = u16::from_le_bytes([data[6], data[7]]) & 0x7ff;
        self.ip = u64::from_le_bytes(data[8..16].try_into().unwrap()) & mask;
        self.operand = u64::from_le_bytes(data[16..24].try_into().unwrap()) & mask;
        for i in 0..8 {
            let offset = 32 + i * 16;
            self.stack[(self.top() + i) & 7].copy_from_slice(&data[offset..offset + 10]);
        }
    }

    pub(crate) fn save(&self, data: &mut [u8]) {
        self.store_fx(&mut data[256..], true);
    }

    fn store_fx(&self, data: &mut [u8], wide: bool) {
        let mask = if wide { u64::MAX } else { u32::MAX as u64 };
        data[2..4].copy_from_slice(&self.status.to_le_bytes());
        data[4] = self.used;
        data[5] = 0;
        data[6..8].copy_from_slice(&self.opcode.to_le_bytes());
        data[8..16].copy_from_slice(&(self.ip & mask).to_le_bytes());
        data[16..24].copy_from_slice(&(self.operand & mask).to_le_bytes());
        for i in 0..8 {
            let offset = 32 + i * 16;
            data[offset..offset + 10].copy_from_slice(&self.stack[(self.top() + i) & 7]);
            data[offset + 10..offset + 16].fill(0);
        }
    }

    fn exception(&mut self, control: u16, bits: u16) -> bool {
        self.status |= bits;
        if bits & !control & 0x3f != 0 {
            self.status |= 0x8080;
            true
        } else {
            false
        }
    }
}

const LOAD: u32 = 0;
const STORE: u32 = 1;
const REM: u32 = 2;
const INIT: u32 = 3;
const CLEAR: u32 = 4;
const SAVE: u32 = 5;
const SAVE64: u32 = 6;
const RESTORE: u32 = 7;
const RESTORE64: u32 = 8;
const CONTROL: u32 = 9;
const ENV: u32 = 16;
const ENV_END: u32 = 23;
const MXCSR_MASK: u32 = 0xffff;
type FxArea = [u8; 512];
const _: () = assert!(
    std::mem::offset_of!(State, status) == 0
        && std::mem::offset_of!(State, used) == 2
        && std::mem::offset_of!(State, stack) == 3
);

fn init(cpu: &mut Cpu) {
    // FNINIT and FNSAVE invalidate the tags but MMX can still read the physical slots.
    cpu.x87 = State {
        stack: cpu.x87.stack,
        ..State::default()
    };
    cpu.x87_control = 0x37f;
}

pub(crate) fn fxsave(cpu: &Cpu, data: &mut FxArea, wide: bool) {
    data[..2].copy_from_slice(&(cpu.x87_control as u16).to_le_bytes());
    cpu.x87.store_fx(data, wide);
    data[24..28].copy_from_slice(&(cpu.mxcsr as u32).to_le_bytes());
    data[28..32].copy_from_slice(&MXCSR_MASK.to_le_bytes());
    // Only the low 128 bits belong to FXSAVE. The software tail must remain untouched.
    for (i, reg) in cpu.ymm.iter().enumerate() {
        let offset = 160 + i * 16;
        data[offset..offset + 8].copy_from_slice(&reg[0].to_le_bytes());
        data[offset + 8..offset + 16].copy_from_slice(&reg[1].to_le_bytes());
    }
}

pub(crate) fn fxrstor(cpu: &mut Cpu, data: &FxArea, wide: bool) -> u32 {
    let mxcsr = u32::from_le_bytes(data[24..28].try_into().unwrap());
    if mxcsr & !MXCSR_MASK != 0 {
        return 1;
    }
    cpu.mxcsr = mxcsr.into();
    cpu.x87_control = u16::from_le_bytes([data[0], data[1]]).into();
    cpu.x87.load_fx(data, wide);
    for (i, reg) in cpu.ymm.iter_mut().enumerate() {
        let offset = 160 + i * 16;
        reg[0] = u64::from_le_bytes(data[offset..offset + 8].try_into().unwrap());
        reg[1] = u64::from_le_bytes(data[offset + 8..offset + 16].try_into().unwrap());
    }
    0
}

// The region ABI stages memory through native scratch. This helper never
// dereferences a guest address or embeds a host address in cached code.
pub(crate) unsafe extern "C" fn assist(cpu: &mut Cpu, bits: u64, code: u32, area: *mut u8) {
    let mut raw = [0u8; 10];
    raw[..8].copy_from_slice(&bits.to_le_bytes());
    match code {
        SAVE | SAVE64 => {
            let mut data = [0u8; 512];
            fxsave(cpu, &mut data, code == SAVE64);
            // SAFETY: enter reserves 416 bytes above its fixed frame.
            unsafe { area.copy_from_nonoverlapping(data.as_ptr(), 416) };
        }
        20 | 21 => {
            // FNSTENV stages the image first. The region commits the mask
            // change only after the last guest store has succeeded.
            let control = cpu.x87_control;
            let status = cpu.x87.status;
            unsafe { environment::transfer(cpu, area.cast(), code) };
            cpu.x87_control = control;
            cpu.x87.status = status;
        }
        _ => {
            // Numeric operations read at most eight staged bytes.
            unsafe { math::helper(M::Fcom)(cpu, &mut raw, code) };
        }
    }
}

// The JIT probes the complete operand before entering Rust. Mappings remain stable until return.
unsafe extern "C" fn operation<const OP: u32>(cpu: &mut Cpu, address: *mut Raw, code: u32) -> u32 {
    let code = if OP <= REM { OP } else { code };
    let control = cpu.x87_control as u16;
    let s = &mut cpu.x87;
    let top = s.top();
    match code {
        LOAD => {
            let next = (top + 7) & 7;
            let full = s.used & (1 << next) != 0;
            if full && s.exception(control, 0x41 | C1) {
                return 1;
            }
            s.set_top(next);
            s.stack[next] = if full {
                s.status |= C1;
                INDEFINITE
            } else {
                unsafe { address.read() }
            };
            s.used |= 1 << next;
        }
        STORE => {
            let empty = s.used & (1 << top) == 0;
            if empty && s.exception(control, 0x41) {
                return 1;
            }
            unsafe { address.write(if empty { INDEFINITE } else { s.stack[top] }) };
            s.used &= !(1 << top);
            s.set_top(top + 1);
        }
        REM => {
            let next = (top + 1) & 7;
            let both = (1 << top) | (1 << next);
            let (value, bits) = if s.used & both != both {
                (INDEFINITE, 0x41)
            } else {
                remainder(s.stack[top], s.stack[next])
            };
            s.status &= !(C0 | C1 | C2 | C3);
            if s.exception(control, bits) {
                return 1;
            }
            s.used |= 1 << top;
            s.stack[top] = value;
        }
        INIT => init(cpu),
        CLEAR => s.status &= !0x80ff,
        SAVE | SAVE64 => fxsave(
            cpu,
            unsafe { &mut *address.cast::<FxArea>() },
            code == SAVE64,
        ),
        RESTORE | RESTORE64 => {
            return fxrstor(
                cpu,
                unsafe { &*address.cast::<FxArea>() },
                code == RESTORE64,
            );
        }
        CONTROL => {
            let cw = unsafe { address.cast::<u16>().read_unaligned() };
            cpu.x87_control = u64::from(cw);
            s.exception(cw, s.status & 0x3f);
        }
        ENV..=ENV_END => unsafe { environment::transfer(cpu, address, code) },
        _ => return 1,
    }
    0
}

impl Emit {
    fn stack_slot(&mut self, relative: u32) {
        // w5=status, w6=physical slot, w7=tag mask, w8=occupied slots.
        self.words
            .extend_from_slice(&[0x7945e005, 0x530b34a6, 0x394bc808]);
        if relative != 0 {
            self.emit(0x110000c6 | (relative << 10));
            self.emit(0x120008c6);
        }
        self.words.extend_from_slice(&[0x52800027, 0x1ac620e7]);
    }

    fn transfer_extended(&mut self, store: bool) -> usize {
        self.stack_slot(if store { 0 } else { 7 });
        self.emit(0x6a07011f); // tst w8, w7
        let exception = self.words.len();
        self.emit(0);
        // x9 = &cpu.x87.stack[slot]. Touch exactly ten bytes at the probed pointer.
        self.words
            .extend_from_slice(&[0x8b0608c9, 0x8b090409, 0x910bcd29]);
        if store {
            self.words.extend_from_slice(&[0xf940012a, 0x7940112b]);
            self.access(0xf90001aa);
            self.access(0x790011ab);
            self.words.extend_from_slice(&[0x0a270108, 0x110004c6]);
        } else {
            self.access(0xf94001aa);
            self.access(0x794011ab);
            self.words
                .extend_from_slice(&[0xf900012a, 0x7900112b, 0x2a070108]);
        }
        self.words
            .extend_from_slice(&[0x331508c5, 0x121678a5, 0x7905e005, 0x390bc808]);
        let done = self.words.len();
        self.emit(0);
        self.words[exception] =
            0x54000000 | (((done + 1 - exception) as u32) << 5) | u32::from(!store);
        done
    }

    fn x87_site(&mut self, bytes: &[u8], memory: bool) {
        const BASE: usize = std::mem::offset_of!(Cpu, x87);
        const OPCODE: u32 = ((BASE + std::mem::offset_of!(State, opcode)) / 2) as u32;
        const IP: u32 = ((BASE + std::mem::offset_of!(State, ip)) / 8) as u32;
        const OPERAND: u32 = ((BASE + std::mem::offset_of!(State, operand)) / 8) as u32;
        let op = bytes
            .windows(2)
            .find(|b| matches!(b[0], 0xd8..=0xdf))
            .unwrap();
        self.imm(10, u64::from(u16::from_be_bytes([op[0] & 7, op[1]])));
        self.emit(0x7900000a | OPCODE << 10);
        self.imm(10, self.ip);
        self.put(IP, 10);
        if memory {
            self.put(OPERAND, VA);
        }
    }

    pub(super) fn x87(&mut self, i: &Instruction, bytes: &[u8]) -> Result<()> {
        // Arithmetic exits the block on unmasked exceptions. Loading control or
        // environment state can instead leave an exception pending for the next wait.
        match i.mnemonic() {
            M::Fnstsw | M::Fxsave | M::Fxsave64 => {}
            M::Fninit | M::Fnclex | M::Fnstenv | M::Fnsave => self.x87_checked = true,
            M::Fxrstor | M::Fxrstor64 => self.x87_checked = false,
            m => {
                if !self.x87_checked {
                    self.pending_x87();
                }
                self.x87_checked = !matches!(m, M::Fldcw | M::Fldenv | M::Frstor);
            }
        }
        let mut write = false;
        let mut memory = false;
        let code = match i.mnemonic() {
            m @ (M::Fxsave | M::Fxsave64 | M::Fxrstor | M::Fxrstor64) => {
                let write = matches!(m, M::Fxsave | M::Fxsave64);
                self.address(i, true)?;
                self.alignment(16);
                self.probe(512, write);
                self.wrote |= write;
                match m {
                    M::Fxsave => SAVE,
                    M::Fxsave64 => SAVE64,
                    M::Fxrstor => RESTORE,
                    _ => RESTORE64,
                }
            }
            M::Fld | M::Fstp if i.op0_kind() == Op::Memory && i.memory_size().size() == 10 => {
                let write = i.mnemonic() == M::Fstp;
                self.address(i, true)?;
                self.probe(10, write);
                self.wrote |= write;
                if write { STORE } else { LOAD }
            }
            M::Fprem => REM,
            M::Wait => return Ok(()),
            M::Fldcw => {
                self.address(i, true)?;
                self.probe(2, false);
                memory = true;
                CONTROL
            }
            m @ (M::Fldenv | M::Fnstenv | M::Frstor | M::Fnsave) => {
                let size = i.memory_size().size();
                write = matches!(m, M::Fnstenv | M::Fnsave);
                memory = true;
                let layout = match size {
                    14 => 0,
                    28 => 1,
                    94 => 2,
                    108 => 3,
                    _ => return Err("unsupported x87 layout".into()),
                };
                self.address(i, true)?;
                self.probe(size, write);
                self.wrote |= write;
                ENV | layout | (u32::from(write) << 2)
            }
            M::Fincstp | M::Fdecstp => {
                self.x87_site(bytes, false);
                let delta = if i.mnemonic() == M::Fincstp { 1 } else { 7 };
                self.words.extend_from_slice(&[
                    0x7945e005,
                    0x530b34a6,
                    0x110000c6 | (delta << 10),
                    0x331508c5,
                    0x121678a5,
                    0x7905e005,
                ]);
                return Ok(());
            }
            M::Fninit => INIT,
            M::Fnclex => CLEAR,
            M::Ffree if (R::ST0..=R::ST7).contains(&i.op0_register()) => {
                self.x87_site(bytes, false);
                self.stack_slot(i.op0_register().number() as u32);
                self.words.extend_from_slice(&[0x0a270108, 0x390bc808]);
                return Ok(());
            }
            M::Fnstsw => {
                self.get(A, 94);
                return self.store(i, A);
            }
            M::Fnop => {
                self.x87_site(bytes, false);
                return Ok(());
            }
            m => {
                memory = i.op0_kind() == Op::Memory;
                let size = if memory { i.memory_size().size() } else { 0 };
                if memory {
                    if !matches!(size, 2 | 4 | 8) && !matches!(m, M::Fbld | M::Fbstp) {
                        return Err("unsupported x87 width".into());
                    }
                    write = matches!(
                        m,
                        M::Fst | M::Fstp | M::Fist | M::Fistp | M::Fisttp | M::Fbstp
                    );
                    self.address(i, true)?;
                    self.probe(size, write);
                    self.wrote |= write;
                }
                let reg = |r: R| {
                    if (R::ST0..=R::ST7).contains(&r) {
                        r.number() as u32
                    } else {
                        0
                    }
                };
                let dst = reg(i.op0_register());
                let index = dst | reg(i.op1_register());
                m as u32 | (size as u32) << 9 | index << 13 | (u32::from(dst != 0) << 16)
            }
        };
        write |= matches!(code, STORE | SAVE | SAVE64);
        memory |= matches!(code, LOAD | STORE | SAVE | SAVE64 | RESTORE | RESTORE64);
        let numeric = code <= REM || code > ENV_END;
        if numeric {
            self.x87_site(bytes, memory);
        }
        let transfer = matches!(code, LOAD | STORE).then(|| self.transfer_extended(write));
        self.words
            .extend_from_slice(&[0xa9bd07e0, 0xa9010fe2, 0xa9027be4]);
        self.mov(1, if memory { PTR } else { 31 });
        self.imm(2, code as u64);
        let helper: unsafe extern "C" fn(&mut Cpu, *mut Raw, u32) -> u32 = match code {
            LOAD => operation::<LOAD>,
            STORE => operation::<STORE>,
            REM => operation::<REM>,
            _ if code > ENV_END => math::helper(i.mnemonic()),
            _ => operation::<{ u32::MAX }>,
        };
        self.imm(16, helper as *const () as u64);
        self.call_helper(memory);
        self.mov(A, 0);
        self.words
            .extend_from_slice(&[0xa9427be4, 0xa9410fe2, 0xa8c307e0]);
        if numeric || matches!(code, RESTORE | RESTORE64) {
            let skip = self.words.len();
            self.emit(0);
            self.imm(10, if numeric { 5 } else { 7 });
            self.put(TRAP, 10);
            self.imm(10, self.count);
            self.put(DONE, 10);
            self.imm(0, self.ip);
            self.emit(RET);
            self.words[skip] = 0x34000000 | (((self.words.len() - skip) as u32) << 5) | A;
        }
        if let Some(done) = transfer {
            self.words[done] = 0x14000000 | (self.words.len() - done) as u32;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::vm;

    fn integer(n: u64) -> Raw {
        result(n, 0x403e, 0)
    }

    #[test]
    fn exact_remainder_and_quotient() {
        for n in [
            0,
            1,
            2,
            3,
            7,
            19,
            32767,
            (1 << 53) + 1,
            (1 << 63) + 3,
            u64::MAX,
        ] {
            for d in [1, 2, 3, 5, 32769, 1 << 63, u64::MAX] {
                let q = n / d;
                let bits = ((q & 1) << 9) | ((q & 2) << 13) | ((q & 4) << 6);
                for sx in [0, 128] {
                    for sy in [0, 128] {
                        let (mut x, mut y, mut r) = (integer(n), integer(d), integer(n % d));
                        x[9] |= sx;
                        y[9] |= sy;
                        r[9] |= sx;
                        assert_eq!(remainder(x, y), (r, bits as u16));
                    }
                }
            }
        }
        let (mut a, b) = (pack(INTEGER, 0x7ffe), integer(3));
        let mut count = 0;
        loop {
            let (r, status) = remainder(a, b);
            a = r;
            count += 1;
            if status & C2 == 0 {
                break;
            }
            assert!(count < 520);
        }
        assert!(count > 1);
        assert_eq!(a, integer(2));
    }

    #[test]
    fn special_values_and_denormals() {
        let infinity = pack(INTEGER, SPECIAL);
        let one = integer(1);
        let tiny = pack(3, 0);
        assert_eq!(remainder(tiny, pack(2, 0)), (pack(1, 0), 2 | C1));
        assert_eq!(
            remainder(pack(INTEGER + 1, 1), pack(INTEGER, 1)),
            (pack(1, 0), C1)
        );
        assert_eq!(remainder(one, infinity), (one, 0));
        assert_eq!(remainder(infinity, one), (INDEFINITE, 1));
        assert_eq!(remainder(one, [0; 10]), (INDEFINITE, 1));
        assert_eq!(remainder(pack(1, 100), one), (INDEFINITE, 1));
        assert_eq!(
            remainder(pack(INTEGER + 7, SPECIAL), one),
            (pack(INTEGER + (INTEGER >> 1) + 7, SPECIAL), 1)
        );
    }

    #[test]
    fn translated_stack_round_trip() {
        for split in [false, true] {
            let mut v = vm(&[
                0xdb, 0x2b, 0xdb, 0x6b, 10, 0xd9, 0xf8, 0xdf, 0xe0, 0xdb, 0x7b, 20, 0xdd, 0xc0,
                0xd9, 0xf7, 0xc3,
            ]);
            v.split_stores = split;
            let base = v.image.gs + 0x403;
            v.cpu.gpr[3] = base;
            v.cpu.gpr[0] = 0x123456789abc0000;
            let p = v.image.offset(base, 32).unwrap();
            v.image.mem[p..p + 10].copy_from_slice(&integer(7));
            v.image.mem[p + 10..p + 20].copy_from_slice(&integer(u64::MAX));
            v.image.mem[p + 20..p + 32].fill(0xaa);
            assert_eq!(
                v.run(),
                Ok(0x123456789abc3000 | remainder(integer(u64::MAX), integer(7)).1 as u64)
            );
            assert_eq!(&v.image.mem[p + 20..p + 30], &integer(u64::MAX % 7));
            assert_eq!(&v.image.mem[p + 30..p + 32], &[0xaa; 2]);
            assert_eq!(v.cpu.x87.top(), 0);
            assert_eq!(v.cpu.x87.used, 0);
        }
    }

    #[test]
    fn extended_transfers_match_helper_for_every_top_tag_and_mask() {
        for store in [false, true] {
            for top in 0..8 {
                for used in [0, 0x55, 0xaa, 0xff] {
                    for masked in [true, false] {
                        let mut v = vm(&[0xdb, if store { 0x3b } else { 0x2b }, 0xc3]);
                        let addr = v.image.gs + 0x401;
                        let p = v.image.offset(addr - 1, 12).unwrap();
                        let stack = std::array::from_fn(|i| pack(INTEGER + i as u64, 0x4001));
                        let mut expected = Cpu {
                            x87_control: 0x37e | u64::from(masked),
                            x87: State {
                                status: (top << 11) | C3 | C1 | C0,
                                used,
                                stack,
                                ..State::default()
                            },
                            ..Cpu::default()
                        };
                        v.cpu.x87 = expected.x87.clone();
                        v.cpu.x87_control = expected.x87_control;
                        v.cpu.gpr[3] = addr;
                        v.cpu.set_flags(0x8d5);
                        let mut value = pack(0x8877665544332211, 0xffff);
                        v.image.mem[p..p + 12].fill(0xa5);
                        v.image.mem[p + 1..p + 11].copy_from_slice(&value);
                        let status = unsafe {
                            if store {
                                operation::<STORE>(&mut expected, &mut value, STORE)
                            } else {
                                operation::<LOAD>(&mut expected, &mut value, LOAD)
                            }
                        };
                        let result = v.run();
                        if status == 0 {
                            result.unwrap();
                        } else {
                            assert_eq!(result.unwrap_err(), "unmasked x87 exception");
                        }
                        assert_eq!(v.cpu.x87.status, expected.x87.status);
                        assert_eq!(v.cpu.x87.stack, expected.x87.stack);
                        assert_eq!(v.cpu.x87.used, expected.x87.used);
                        assert_eq!(v.cpu.x87.operand, addr);
                        assert_eq!(v.cpu.flags() & 0x8d5, 0x8d5);
                        assert_eq!(&v.image.mem[p + 1..p + 11], &value);
                        assert_eq!((v.image.mem[p], v.image.mem[p + 11]), (0xa5, 0xa5));
                    }
                }
            }
        }
    }

    #[test]
    fn faults_and_unmasked_exceptions_preserve_stack() {
        let mut v = vm(&[0xdb, 0x2b, 0xdb, 0x39, 0xc3]);
        v.cpu.gpr[3] = v.image.gs + 0x400;
        v.cpu.gpr[1] = 0;
        assert!(v.run().unwrap_err().contains("memory access"));
        assert_eq!(v.cpu.x87.used, 128);
        let mut v = vm(&[0xdb, 0x2b, 0xdb, 0x2b, 0xd9, 0xf8, 0xc3]);
        v.cpu.gpr[3] = v.image.gs + 0x400;
        v.cpu.x87_control &= !1;
        assert_eq!(v.run().unwrap_err(), "unmasked x87 exception");
        assert_eq!(v.cpu.x87.used, 192);
        let mut v = vm(&[0xd9, 0xf8, 0xdb, 0xe2, 0xdb, 0xe3, 0xdf, 0xe0, 0xc3]);
        v.cpu.gpr[0] = 0;
        assert_eq!(v.run(), Ok(0));
        assert_eq!(v.cpu.x87_control, 0x37f);
    }

    #[test]
    fn full_and_empty_stack_tags() {
        let mut code = [0xdb, 0x2b].repeat(9);
        code.extend_from_slice(&[0xdf, 0xe0, 0xdd, 0xc1, 0xd9, 0xf6, 0xc3]);
        let mut v = vm(&code);
        v.cpu.gpr[0] = 0;
        v.cpu.gpr[3] = v.image.gs + 0x400;
        assert_eq!(v.run(), Ok(0x3841 | u64::from(C1)));
        assert_eq!(v.cpu.x87.top(), 6);
        assert_eq!(v.cpu.x87.used, 0xfe);
        assert_eq!(v.cpu.x87.stack[7], INDEFINITE);
        let mut v = vm(&[0xdb, 0x3b, 0xdd, 0x7b, 10, 0xc3]);
        let base = v.image.gs + 0x400;
        v.cpu.gpr[3] = base;
        v.run().unwrap();
        let p = v.image.offset(base, 12).unwrap();
        assert_eq!(&v.image.mem[p..p + 10], &INDEFINITE);
        assert_eq!(&v.image.mem[p + 10..p + 12], &0x0841u16.to_le_bytes());
    }

    #[test]
    fn partial_reductions_repeat_while_c2_is_set() {
        let mut v = vm(&[
            0xdb, 0x2b, 0xdb, 0x6b, 10, 0xd9, 0xf8, 0xdf, 0xe0, 0xf6, 0xc4, 4, 0x75, 0xf7, 0xdb,
            0x7b, 20, 0xc3,
        ]);
        let base = v.image.gs + 0x400;
        v.cpu.gpr[3] = base;
        let p = v.image.offset(base, 30).unwrap();
        v.image.mem[p..p + 10].copy_from_slice(&integer(3));
        v.image.mem[p + 10..p + 20].copy_from_slice(&pack(INTEGER, 0x7ffe));
        v.run().unwrap();
        assert_eq!(&v.image.mem[p + 20..p + 30], &integer(2));
        assert_eq!(v.cpu.x87.status & C2, 0);
        assert_eq!(v.cpu.x87.used, 0x80);
    }

    #[test]
    fn fxsave_stack_mask_and_software_tail() {
        for split in [false, true] {
            let mut v = vm(&[
                0x48, 0x81, 0xec, 0x18, 2, 0, 0, // sub rsp, 218h
                0x0f, 0xae, 0x44, 0x24, 0x10, // fxsave [rsp+10h]
                0x8b, 0x44, 0x24, 0x2c, 0x8b, 0x54, 0x24, 0x28, 0x48, 0x81, 0xc4, 0x18, 2, 0, 0,
                0xc3,
            ]);
            v.split_stores = split;
            v.cpu.mxcsr = 0x5fc0;
            let p = v.image.offset(v.image.stack - 0x208, 512).unwrap();
            v.image.mem[p..p + 512].fill(0xab);
            assert_eq!(v.run(), Ok(MXCSR_MASK.into()));
            assert_eq!(v.cpu.gpr[2], 0x5fc0);
            assert_eq!(&v.image.mem[p + 32..p + 416], &[0; 384]);
            assert_eq!(&v.image.mem[p + 464..p + 512], &[0xab; 48]);
        }
    }

    #[test]
    fn fxsave_x87_guest_pointers_and_tag_order() {
        let mut v = vm(&[
            0x41, 0xdb, 0x2e, // fld tbyte [r14]
            0x48, 0x0f, 0xae, 0x03, // fxsave64 [rbx]
            0x0f, 0xae, 0x06, // fxsave [rsi]
            0xdb, 0xe3, 0x48, 0x0f, 0xae, 0x0b, 0xc3,
        ]);
        let wide = v.image.gs + 0x410;
        let legacy = wide + 512;
        let operand = legacy + 512;
        v.cpu.gpr[3] = wide;
        v.cpu.gpr[6] = legacy;
        v.cpu.gpr[14] = operand;
        let p = v.image.offset(operand, 10).unwrap();
        v.image.mem[p..p + 10].copy_from_slice(&integer(37));
        v.run().unwrap();
        for (area, mask) in [(wide, u64::MAX), (legacy, u32::MAX as u64)] {
            assert_eq!(v.image.read64(area + 8), Ok(v.image.entry & mask));
            assert_eq!(v.image.read64(area + 16), Ok(operand & mask));
            let p = v.image.offset(area, 512).unwrap();
            assert_eq!(v.image.mem[p + 4], 0x80);
            assert_eq!(&v.image.mem[p + 6..p + 8], &0x32eu16.to_le_bytes());
            assert_eq!(&v.image.mem[p + 32..p + 42], &integer(37));
        }
        assert_eq!(v.cpu.x87.ip, v.image.entry);
        assert_eq!(v.cpu.x87.operand, operand);
        assert_eq!(v.cpu.x87.top(), 7);
        assert_eq!(v.cpu.x87.stack[7], integer(37));
    }

    #[test]
    fn fxrstor_restores_all_xmm_and_preserves_upper_lanes() {
        let mut v = vm(&[0x0f, 0xae, 0x0b, 0x0f, 0xae, 0x06, 0xc3]);
        let base = v.image.gs + 0x410;
        v.cpu.gpr[3] = base;
        v.cpu.gpr[6] = base + 512;
        let p = v.image.offset(base, 1024).unwrap();
        v.image.mem[p..p + 2].copy_from_slice(&0x77fu16.to_le_bytes());
        v.image.mem[p + 24..p + 28].copy_from_slice(&0x3f80u32.to_le_bytes());
        for (i, reg) in v.cpu.ymm.iter_mut().enumerate() {
            let n = i as u64;
            *reg = [0, 0, n + 66, n + 83];
            let off = p + 160 + 16 * i;
            v.image.mem[off..off + 8].copy_from_slice(&(n + 1).to_le_bytes());
            v.image.mem[off + 8..off + 16].copy_from_slice(&(!n).to_le_bytes());
        }
        v.run().unwrap();
        assert_eq!(v.cpu.x87_control, 0x77f);
        assert_eq!(v.cpu.mxcsr, 0x3f80);
        for (i, reg) in v.cpu.ymm.iter().enumerate() {
            let n = i as u64;
            assert_eq!(*reg, [n + 1, !n, n + 66, n + 83]);
        }
        assert_eq!(
            &v.image.mem[p + 160..p + 416],
            &v.image.mem[p + 672..p + 928]
        );
    }

    #[test]
    fn fx_rejects_unaligned_truncated_readonly_and_invalid_mxcsr() {
        for op in [0x03, 0x0b] {
            for short in [false, true] {
                let mut v = vm(&[0x0f, 0xae, op, 0xc3]);
                let base = if short {
                    v.image.base + v.image.main_len as u64 - 496
                } else {
                    v.image.gs + 0x418
                };
                v.cpu.gpr[3] = base;
                let original = v.image.read64(base).unwrap();
                assert!(v.run().unwrap_err().contains("memory access"));
                assert_eq!(v.cpu.fault, base);
                assert_eq!(v.cpu.mxcsr, 0x1f80);
                assert_eq!(v.image.read64(base), Ok(original));
            }
        }
        let mut v = vm(&[0x0f, 0xae, 0x03, 0xc3]);
        v.cpu.gpr[3] = crate::arm::TEST_PAGE;
        crate::arm::test_region(&mut v.image, v.cpu.gpr[3], 4096, 2, 0);
        assert!(v.run().unwrap_err().contains("memory access"));
        let mut v = vm(&[0x48, 0x0f, 0xae, 0x0b, 0xc3]);
        let addr = v.image.gs + 0x400;
        v.cpu.gpr[3] = addr;
        v.image.put64(addr + 24, u64::MAX).unwrap();
        v.cpu.ymm[15] = [37; 4];
        v.cpu.x87.used = 0xff;
        assert_eq!(v.run().unwrap_err(), "invalid MXCSR in FXRSTOR");
        assert_eq!(v.cpu.x87_control, 0x27f);
        assert_eq!(v.cpu.x87.used, 0xff);
        assert_eq!(v.cpu.mxcsr, 0x1f80);
        assert_eq!(v.cpu.ymm[15], [37; 4]);
    }

    #[test]
    fn context_maps_logical_stack_and_physical_tags() {
        let mut state = State {
            status: (7 << 11) | C2,
            used: 0x81,
            ..Default::default()
        };
        state.stack[7] = integer(17);
        state.stack[0] = integer(33);
        let mut data = [0; 1232];
        state.save(&mut data);
        assert_eq!(data[260], 0x81);
        assert_eq!(&data[288..298], &integer(17));
        assert_eq!(&data[304..314], &integer(33));
        let mut copy = State::default();
        copy.restore(&data);
        assert_eq!(state, copy);
    }
}

#[cfg(test)]
mod tests_math;
