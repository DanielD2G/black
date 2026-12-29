//! Keep XMM in v16..v31 as in the other selectors. Upper halves live in
//! Cpu.ymm so a fault, a legacy SSE operation and a linked exit all observe
//! the same state without a spill pass. v4..v7 are transient inputs.
use super::arithmetic::arithmetic;
use super::*;
use crate::jit2::{order, sse};

pub(super) fn lo(r: R) -> u32 {
    debug_assert!(r.is_xmm() || r.is_ymm());
    r.number() as u32 + 16
}

pub(super) fn copy(e: &mut Emit, d: u32, s: u32) {
    if d != s {
        e.emit(rr(0x4ea01c00, d, s, s));
    }
}

pub(super) fn insert(e: &mut Emit, bytes: u32, d: u32, n: u32, s: u32, k: u32) {
    e.emit(0x6e000400 | ((2 * n + 1) * bytes) << 16 | (k * bytes) << 11 | s << 5 | d);
}

fn upper(r: R) -> u32 {
    (offset_of!(Cpu, ymm) + 32 * r.number() + 16) as u32
}

// A preceding high-half store commits the value even on a later fault.
// Reuse its register only across this exact adjacency, with no clobber.
pub(super) fn forwarded(e: &Emit, r: R) -> Option<u32> {
    let last = *e.words.last()?;
    (last & !31 == 0x3d800380 | upper(r) << 6).then_some(last & 31)
}

pub(super) fn high(e: &mut Emit, r: R, v: u32) -> u32 {
    e.emit(0x3dc00380 | upper(r) << 6 | v);
    v
}

pub(super) fn save(e: &mut Emit, r: R, v: u32) {
    e.emit(0x3d800380 | upper(r) << 6 | v);
}

pub(super) fn clear(e: &mut Emit, r: R) {
    if upper(r) < 512 {
        e.emit(0xa9007f9f | upper(r) << 12); // stp xzr,xzr,[x28,#upper]
    } else {
        e.emit(0x4f00e400);
        save(e, r, 0);
    }
}

fn zero_all(e: &mut Emit, all: bool) {
    e.emit(0x4f00e400);
    for n in 0..16 {
        if all {
            e.emit(0x4f00e410 | n);
        }
        e.emit(0x3d800380 | ((offset_of!(Cpu, ymm) as u32 + 16 + n * 32) << 6));
    }
}

fn memory(e: &mut Emit, i: &Instruction, v: u32, h: u32, store: bool) {
    let size = i.memory_size().size();
    let load = u32::from(!store) << 22;
    if size == 16
        && let Some(addr) = e.vector_address.or_else(|| order::operand(i, 16))
    {
        e.access((0x3d800000 | load | v) ^ addr);
        return;
    }
    e.addr(i, 0);
    if size == 32 {
        if store {
            // STP may commit only one half on a cross-page fault.
            e.add_const(1, 0, 31, true);
            same_page(e, 0, 1);
        }
        e.emit(0x8b000360);
        e.fault(0xad000000 | load | h << 10 | v);
    } else {
        let op = match size {
            1 => 0x3c206800,
            2 => 0x7c206800,
            4 => 0xbc206800,
            8 => 0xfc206800,
            16 => 0x3ca06800,
            _ => unreachable!(),
        };
        e.fault(rr(op | load, v, 27, 0));
    }
}

// Load all potentially faulting operands before the first destination write.
// In particular the 256-bit load always targets a temporary pair.
pub(super) fn source(e: &mut Emit, i: &Instruction, k: u32) -> [u32; 2] {
    if i.op_kind(k) == Op::Memory {
        memory(e, i, 4, 5, false);
        [4, 5]
    } else {
        let r = i.op_register(k);
        [lo(r), if r.is_ymm() { high(e, r, 5) } else { 0 }]
    }
}

pub(super) fn moves(e: &mut Emit, i: &Instruction) {
    let (d, s) = (i.op0_register(), i.op1_register());
    if i.op0_kind() == Op::Memory {
        let h = if s.is_ymm() { high(e, s, 5) } else { 0 };
        memory(e, i, lo(s), h, true);
        return;
    }
    if d.is_gpr() {
        let op = if d.is_gpr64() { 0x9e660000 } else { 0x1e260000 };
        e.emit(op | lo(s) << 5 | gpr(d));
        return;
    }
    if s.is_gpr() {
        let op = if s.is_gpr64() { 0x9e670000 } else { 0x1e270000 };
        e.emit(op | gpr(s) << 5 | lo(d));
    } else if i.op_count() == 3 {
        let t = lo(i.op2_register());
        let bytes = if i.mnemonic() == M::Vmovsd { 8 } else { 4 };
        if lo(d) == t && d != s {
            copy(e, 4, t);
            copy(e, lo(d), lo(s));
            insert(e, bytes, lo(d), 0, 4, 0);
        } else {
            copy(e, lo(d), lo(s));
            insert(e, bytes, lo(d), 0, t, 0);
        }
    } else if i.op1_kind() == Op::Memory && d.is_xmm() {
        memory(e, i, lo(d), 0, false);
    } else {
        let [v, h] = source(e, i, 1);
        if i.mnemonic() == M::Vmovq {
            e.emit(0x1e604000 | v << 5 | lo(d));
        } else {
            copy(e, lo(d), v);
        }
        if d.is_ymm() {
            save(e, d, h);
        }
    }
    if d.is_xmm() {
        clear(e, d);
    }
}

fn from_int(e: &mut Emit, i: &Instruction) {
    let (d, a, b) = (i.op0_register(), i.op1_register(), i.op2_register());
    let double = i.mnemonic() == M::Vcvtsi2sd;
    let (s, wide) = if i.op2_kind() == Op::Memory {
        e.addr(i, 0);
        mem(e, i.memory_size().size(), 1, 0, false);
        (1, i.memory_size().size() == 8)
    } else {
        (gpr(b), b.is_gpr64())
    };
    e.emit(0x1e220001 | u32::from(wide) << 31 | u32::from(double) << 22 | s << 5);
    copy(e, lo(d), lo(a));
    insert(e, if double { 8 } else { 4 }, lo(d), 0, 1, 0);
    clear(e, d);
}

fn half(e: &mut Emit, i: &Instruction) {
    let d = i.op0_register();
    let [s, h] = source(e, i, 1);
    if i.mnemonic() == M::Vcvtph2ps {
        if d.is_ymm() {
            e.emit(0x4e217801 | s << 5); // FCVTL2 before overwriting an aliased input
            save(e, d, 1);
        }
        e.emit(0x0e217800 | s << 5 | lo(d));
    } else {
        // Half packing honours DAZ independently of FTZ. Convert with the
        // requested FPCR, then restore it before a possible memory fault.
        e.emit(0xd53b4401);
        e.emit(0x9267f822); // bic x2,x1,#1<<24
        e.emit(0xf9400383 | ((offset_of!(Cpu, mxcsr) / 8) as u32) << 10);
        e.emit(0x53061863);
        e.emit(0x33080062);
        if i.immediate8() & 4 == 0 {
            let rc = [0, 2, 1, 3][(i.immediate8() & 3) as usize];
            e.imm(3, rc);
            e.emit(0x330a0462);
        }
        e.emit(0xd51b4402);
        e.emit(0x0e216801 | s << 5);
        if i.op1_register().is_ymm() {
            e.emit(0x4e216801 | h << 5);
        }
        e.emit(0xd51b4401);
        if i.op0_kind() == Op::Memory {
            memory(e, i, 1, 0, true);
            return;
        }
        copy(e, lo(d), 1);
    }
    if d.is_xmm() {
        clear(e, d);
    }
}

fn broadcast(e: &mut Emit, i: &Instruction, bytes: u32) {
    let d = i.op0_register();
    let s = source(e, i, 1)[0];
    if bytes == 16 {
        copy(e, lo(d), s);
    } else {
        e.emit(0x4e000400 | bytes << 16 | s << 5 | lo(d));
    }
    if d.is_ymm() {
        save(e, d, lo(d));
    } else {
        clear(e, d);
    }
}

fn lane(e: &mut Emit, i: &Instruction) {
    let (d, a) = (i.op0_register(), i.op1_register());
    let upper = i.immediate8() & 1 != 0;
    if matches!(i.mnemonic(), M::Vextractf128 | M::Vextracti128) {
        let s = if upper { high(e, a, 4) } else { lo(a) };
        if i.op0_kind() == Op::Memory {
            memory(e, i, s, 0, true);
        } else {
            copy(e, lo(d), s);
            clear(e, d);
        }
    } else {
        let b = source(e, i, 2)[0];
        let (l, h) = if upper {
            (lo(a), b)
        } else {
            (b, high(e, a, 5))
        };
        save(e, d, h);
        copy(e, lo(d), l);
    }
}

pub(super) fn emit(e: &mut Emit, i: &Instruction, live: u32) -> bool {
    let m = i.mnemonic();
    let d = i.op0_register();
    match m {
        M::Vpextrb | M::Vpextrw | M::Vpextrd | M::Vpextrq | M::Vextractps => element(e, i, false),
        M::Vpinsrb | M::Vpinsrw | M::Vpinsrd | M::Vpinsrq => element(e, i, true),
        M::Vpmaddubsw
        | M::Vpmulhrsw
        | M::Vpsignb
        | M::Vpsignw
        | M::Vpsignd
        | M::Vpsllvd
        | M::Vpsllvq
        | M::Vpsrlvd
        | M::Vpsrlvq
        | M::Vpsravd => super::arithmetic::packed(e, i),
        M::Vperm2f128 | M::Vperm2i128 => permute_halves(e, i),
        M::Vblendvps | M::Vblendvpd | M::Vpblendvb => blend(e, i),
        M::Vpabsb | M::Vpabsw | M::Vpabsd => abs(e, i),
        M::Vmovmskps | M::Vmovmskpd | M::Vpmovmskb => movemask(e, i),
        M::Vpsllw
        | M::Vpslld
        | M::Vpsllq
        | M::Vpsrlw
        | M::Vpsrld
        | M::Vpsrlq
        | M::Vpsraw
        | M::Vpsrad
        | M::Vpslldq
        | M::Vpsrldq => shift(e, i),
        M::Vzeroupper | M::Vzeroall => zero_all(e, m == M::Vzeroall),
        M::Vmovups
        | M::Vmovaps
        | M::Vmovupd
        | M::Vmovapd
        | M::Vmovdqa
        | M::Vmovdqu
        | M::Vlddqu
        | M::Vmovss
        | M::Vmovsd
        | M::Vmovd
        | M::Vmovq => moves(e, i),
        M::Vcvtsi2sd | M::Vcvtsi2ss => from_int(e, i),
        M::Vcvtph2ps | M::Vcvtps2ph => half(e, i),
        M::Vbroadcastss | M::Vpbroadcastd => broadcast(e, i, 4),
        M::Vbroadcastsd | M::Vpbroadcastq => broadcast(e, i, 8),
        M::Vpbroadcastb => broadcast(e, i, 1),
        M::Vpbroadcastw => broadcast(e, i, 2),
        M::Vbroadcastf128 | M::Vbroadcasti128 => broadcast(e, i, 16),
        M::Vextractf128 | M::Vextracti128 | M::Vinsertf128 | M::Vinserti128 => lane(e, i),
        M::Vcvttss2si | M::Vcvttsd2si | M::Vcvtss2si | M::Vcvtsd2si => {
            let src = source(e, i, 1)[0];
            let m = match m {
                M::Vcvttss2si => M::Cvttss2si,
                M::Vcvttsd2si => M::Cvttsd2si,
                M::Vcvtss2si => M::Cvtss2si,
                _ => M::Cvtsd2si,
            };
            sse::to_int(e, m, src, d);
        }
        _ => return arithmetic(e, i, live),
    }
    true
}

pub(super) fn movemask(e: &mut Emit, i: &Instruction) {
    let r = i.op1_register();
    let d = gpr(i.op0_register());
    let bits = match i.mnemonic() {
        M::Movmskps | M::Vmovmskps => 4,
        M::Movmskpd | M::Vmovmskpd => 2,
        _ => 16,
    };
    for n in 0..=u32::from(r.is_ymm()) {
        let v = if n == 0 { lo(r) } else { high(e, r, 4) };
        match bits {
            4 => {
                e.emit(0x6f210400 | v << 5);
                e.emit(0x6f611400);
            }
            2 => e.emit(0x6f410400 | v << 5),
            _ => {
                e.emit(0x6f090400 | v << 5);
                e.emit(0x6f191400);
                e.emit(0x6f321400);
                e.emit(0x6f641400);
            }
        }
        e.emit(0x0e013c00);
        e.emit(0x0e113c01);
        e.emit(rr(0x2a000000 | bits << 9, if n == 0 { d } else { 0 }, 0, 1));
        if n != 0 {
            e.emit(rr(0x2a000000 | bits << 10, d, d, 0));
        }
    }
}

pub(super) fn shift(e: &mut Emit, i: &Instruction) {
    let m = i.mnemonic();
    let d = i.op0_register();
    let vex = i.encoding() == iced_x86::EncodingKind::VEX;
    let a = i.op_register(u32::from(vex));
    let left = matches!(
        m,
        M::Psllw | M::Pslld | M::Psllq | M::Vpsllw | M::Vpslld | M::Vpsllq | M::Vpslldq
    );
    let signed = matches!(m, M::Psraw | M::Psrad | M::Vpsraw | M::Vpsrad);
    let bits: u32 = match m {
        M::Psllw | M::Psrlw | M::Psraw | M::Vpsllw | M::Vpsrlw | M::Vpsraw => 16,
        M::Psllq | M::Psrlq | M::Vpsllq | M::Vpsrlq => 64,
        M::Vpslldq | M::Vpsrldq => 128,
        _ => 32,
    };
    let immediate = i.op2_kind() == Op::Immediate8;
    let count = u32::from(i.immediate8());
    if !immediate {
        let s = source(e, i, i.op_count() - 1)[0];
        e.emit(0x9e660000 | s << 5);
        // Saturate the unsigned 64-bit count before NEON sees its low byte.
        e.emit(0xd53b4202);
        e.imm(1, bits.into());
        e.emit(0xeb01001f);
        e.emit(0x9a813000);
        e.emit(0xd51b4202);
        if !left {
            e.emit(0xcb0003e0);
        }
        e.emit(0x4e000c01 | (bits / 8) << 16);
    }
    for n in 0..=u32::from(d.is_ymm()) {
        let (x, out) = if n == 0 {
            (lo(a), lo(d))
        } else {
            (high(e, a, 6), 6)
        };
        if !immediate {
            let op = if signed { 0x4e204400 } else { 0x6e204400 };
            e.emit(rr(op | (bits.trailing_zeros() - 3) << 22, out, x, 1));
        } else if count == 0 {
            copy(e, out, x);
        } else if bits == 128 {
            e.emit(0x4f00e400);
            if count >= 16 {
                copy(e, out, 0);
            } else if left {
                e.emit(rr(0x6e000000 | (16 - count) << 11, out, 0, x));
            } else {
                e.emit(rr(0x6e000000 | count << 11, out, x, 0));
            }
        } else if count >= bits && !signed {
            e.emit(0x4f00e400 | out);
        } else {
            let (op, imm) = if left {
                (0x4f005400, bits + count)
            } else {
                (
                    if signed { 0x4f000400 } else { 0x6f000400 },
                    2 * bits - count.min(bits),
                )
            };
            e.emit(op | imm << 16 | x << 5 | out);
        }
        if n != 0 {
            save(e, d, out);
        }
    }
    if vex && d.is_xmm() {
        clear(e, d);
    }
}

pub(super) fn abs(e: &mut Emit, i: &Instruction) {
    let op = match i.mnemonic() {
        M::Pabsb | M::Vpabsb => 0x4e20b800,
        M::Pabsw | M::Vpabsw => 0x4e60b800,
        _ => 0x4ea0b800,
    };
    let d = i.op0_register();
    let [s, h] = source(e, i, 1);
    e.emit(op | s << 5 | lo(d));
    if d.is_ymm() {
        e.emit(op | h << 5 | 6);
        save(e, d, 6);
    } else if i.encoding() == iced_x86::EncodingKind::VEX {
        clear(e, d);
    }
}

pub(super) fn blend(e: &mut Emit, i: &Instruction) {
    let vex = i.encoding() == iced_x86::EncodingKind::VEX;
    let d = i.op0_register();
    let a = i.op_register(u32::from(vex));
    let mask = if vex { i.op3_register() } else { R::XMM0 };
    let [b, bh] = source(e, i, 1 + u32::from(vex));
    let op = match i.mnemonic() {
        M::Blendvps | M::Vblendvps => 0x4f210400,
        M::Blendvpd | M::Vblendvpd => 0x4f410400,
        _ => 0x4f090400,
    };
    e.emit(op | lo(mask) << 5);
    e.emit(rr(0x6e601c00, 0, b, lo(a)));
    copy(e, lo(d), 0);
    if d.is_ymm() {
        let ah = high(e, a, 6);
        let mh = high(e, mask, 7);
        e.emit(op | mh << 5);
        e.emit(rr(0x6e601c00, 0, bh, ah));
        save(e, d, 0);
    } else if vex {
        clear(e, d);
    }
}

pub(super) fn element(e: &mut Emit, i: &Instruction, put: bool) {
    let bytes = match i.mnemonic() {
        M::Pinsrb | M::Vpinsrb | M::Pextrb | M::Vpextrb => 1,
        M::Pinsrw | M::Vpinsrw | M::Pextrw | M::Vpextrw => 2,
        M::Pinsrq | M::Vpinsrq | M::Pextrq | M::Vpextrq => 8,
        _ => 4,
    };
    let lane = u32::from(i.immediate8()) & (16 / bytes - 1);
    let imm = ((2 * lane + 1) * bytes) << 16;
    let d = i.op0_register();
    if put {
        let k = i.op_count() - 2;
        let s = if i.op_kind(k) == Op::Memory {
            e.addr(i, 0);
            mem(e, bytes as usize, 1, 0, false);
            1
        } else {
            gpr(i.op_register(k))
        };
        copy(e, lo(d), lo(i.op_register(k - 1)));
        e.emit(0x4e001c00 | imm | s << 5 | lo(d));
        if k == 2 {
            clear(e, d);
        }
    } else {
        let out = if d.is_gpr() { gpr(d) } else { 1 };
        let op = if bytes == 8 { 0x4e003c00 } else { 0x0e003c00 };
        e.emit(op | imm | lo(i.op1_register()) << 5 | out);
        if i.op0_kind() == Op::Memory {
            e.addr(i, 0);
            mem(e, bytes as usize, out, 0, true);
        }
    }
}

fn permute_halves(e: &mut Emit, i: &Instruction) {
    let (d, a) = (i.op0_register(), i.op1_register());
    let [b, bh] = source(e, i, 2);
    let mask = i.immediate8();
    let regs = [lo(a), high(e, a, 6), b, bh];
    if mask & 0x88 != 0 {
        e.emit(0x4f00e400);
    }
    let select = |n: u8| {
        if n & 8 != 0 {
            0
        } else {
            regs[(n & 3) as usize]
        }
    };
    save(e, d, select(mask >> 4));
    copy(e, lo(d), select(mask));
}
