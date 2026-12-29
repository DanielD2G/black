use super::*;
use iced_x86::Code;

pub(super) fn segment(e: &mut Emit, i: &Instruction) {
    let dst = i.op0_register();
    let src = i.op1_register();
    let slot = |r: R| ((offset_of!(Cpu, selectors) / 2 + r.number()) as u32) << 10;
    if src.is_segment_register() {
        e.emit(0x79400381 | slot(src));
        if i.op0_kind() == Op::Memory {
            e.addr(i, 0);
            mem(e, 2, 1, 0, true);
        } else {
            write(e, dst, 1);
        }
        return;
    }
    if i.op1_kind() == Op::Memory {
        e.addr(i, 0);
        mem(e, 2, 1, 0, false);
    } else {
        e.emit(0x53003c01 | gpr(src) << 5);
    }
    // Validate the user descriptor before changing the visible selector or
    // the hidden base. A rejected selector must retry with the original flags.
    e.emit(0xd53b4211);
    if dst == R::SS {
        e.imm(2, 0x53);
        e.emit(0x7100003f | 0x2b << 10);
        e.emit(rr(0x7a401004, 4, 1, 2));
    } else {
        e.emit(0x53027c22); // lsr w2,w1,#2
        e.emit(0x7100005f);
        for val in [8, 10, 12, 20] {
            e.emit(0x7a401844 | val << 16);
        }
    }
    e.emit(0x1a9f17e2);
    e.emit(0xd51b4211);
    guard(e, 0x35000002);
    e.emit(0x79000381 | slot(dst));
    if matches!(dst, R::FS | R::GS) {
        let off = if dst == R::FS {
            offset_of!(Cpu, fs)
        } else {
            offset_of!(Cpu, gs)
        };
        e.emit(0xf900039f | ((off / 8) as u32) << 10);
    }
}

pub(super) fn mxcsr(e: &mut Emit, i: &Instruction) {
    let slot = ((offset_of!(Cpu, mxcsr) / 8) as u32) << 10;
    e.addr(i, 0);
    if matches!(i.mnemonic(), M::Stmxcsr | M::Vstmxcsr) {
        e.emit(0xf9400381 | slot);
        mem(e, 4, 1, 0, true);
    } else {
        mem(e, 4, 1, 0, false);
        e.emit(0xf9000381 | slot);
        // Match flow::abi::enter: x86 RC bits 13:14 swap into 23:22.
        e.emit(0xd53b4402);
        e.emit(0x530d3423); // ubfx w3,w1,#13,#1
        e.emit(0x33090062); // bfi w2,w3,#23,#1
        e.emit(0x530e3823);
        e.emit(0x330a0062);
        e.emit(0x2a412423); // orr w3,w1,w1,lsr #9
        e.emit(0x53061863);
        e.emit(0x33080062);
        e.emit(0xd51b4402);
    }
}

pub(super) fn frame(e: &mut Emit, i: &Instruction) {
    let width = if matches!(i.code(), Code::Enterw_imm16_imm8 | Code::Leavew) {
        2
    } else {
        crate::wow::word() as usize
    };
    let bp = match width {
        2 => R::BP,
        4 => R::EBP,
        _ => R::RBP,
    };
    if i.mnemonic() == M::Leave {
        mem(e, width, 0, 13, false);
        e.add_const(12, 13, width as i64, true);
        write(e, bp, 0);
        return;
    }
    let level = i64::from(i.immediate8_2nd() & 31);
    let locals = i64::from(i.immediate16());
    let w = width as i64;
    e.add_const(0, 12, -w, true);
    e.add_const(1, 0, -level * w - locals, true);
    if locals != 0 || level != 0 {
        // ENTER requires the final address to be writable. A single page
        // suffices to prove this with the first push. Otherwise retry in
        // tier one, which can probe multiple pages without partial writes.
        e.add_const(2, 12, -1, true);
        same_page(e, 1, 2);
    }
    if level > 1 {
        e.add_const(2, 13, -1, true);
        same_page(e, 1, 2);
        e.add_const(2, 13, -(level - 1) * w, true);
        same_page(e, 1, 2);
    }
    mem(e, width, 13, 0, true);
    for n in 1..level {
        e.add_const(2, 13, -n * w, true);
        mem(e, width, 3, 2, false);
        e.add_const(2, 0, -n * w, true);
        mem(e, width, 3, 2, true);
    }
    if level != 0 {
        e.add_const(2, 0, -level * w, true);
        mem(e, width, 0, 2, true);
    }
    e.mov(12, 1);
    write(e, bp, 0);
}

pub(super) fn flags(e: &mut Emit, i: &Instruction) {
    let m = i.mnemonic();
    let width = match m {
        M::Pushf | M::Popf => 2,
        M::Pushfd | M::Popfd => 4,
        _ => 8,
    };
    let slot = ((offset_of!(Cpu, user_flags) / 8) as u32) << 10;
    if matches!(m, M::Pushf | M::Pushfd | M::Pushfq | M::Lahf) {
        e.emit(0xd53b4201);
        if m == M::Lahf {
            e.imm(0, 2);
        } else {
            e.emit(0xf9400380 | slot);
            e.imm(2, 0x202);
            e.emit(0x2a020000);
            e.emit(0x531c7022);
            e.emit(0x33150040);
        }
        e.emit(0x531e7c22);
        e.emit(0x331a0440);
        e.emit(0x2a2103e1);
        e.emit(0x331d7420);
        e.emit(0xca5d83a2);
        e.emit(0x121c0042);
        e.emit(0x2a020000);
        e.parity();
        e.emit(0x2a3003f0);
        e.emit(0x331e0200);
        if m == M::Lahf {
            e.emit(0xb3781c08);
        } else {
            e.add_const(1, 12, -(width as i64), true);
            mem(e, width, 0, 1, true);
            e.mov(12, 1);
        }
    } else {
        if m == M::Sahf {
            e.emit(0x53083d00);
            e.emit(0xd53b4201);
        } else {
            mem(e, width, 0, 12, false);
            e.imm(2, Cpu::UNSUPPORTED_FLAGS);
            e.emit(0x0a020002);
            guard(e, 0x34000002);
            e.imm(2, Cpu::USER_FLAGS);
            e.emit(0x0a020002);
            if width == 2 {
                e.emit(0x79000382 | slot << 2);
            } else {
                e.emit(0xf9000382 | slot);
            }
            e.add_const(12, 12, width as i64, true);
            e.emit(0x530b2c01);
            e.emit(0x53040c21); // lsl w1,w1,#28
        }
        e.emit(0x53061c02);
        e.emit(0x33020441);
        e.emit(0x2a2003e2);
        e.emit(0x33030041);
        e.emit(0x5302085d);
        e.emit(0x121c0002);
        e.emit(0xaa0283bd);
        e.emit(0xd51b4201);
    }
}

// Emit the VM's own CPUID answers as constants. No callable host address in
// cached code. The virtual processor and AVX policy are per-execution inputs.
pub(super) fn cpuid(e: &mut Emit) {
    let mut done = Vec::new();
    e.emit(0xd53b4211); // mrs x17,nzcv
    e.emit(0xd5033bbf); // dmb ish
    for leaf in [0, 1, 4, 7, 0xb, 0xd, 0x80000000, 0x80000001] {
        e.imm(0, u64::from(leaf));
        e.emit(0x6b00011f); // cmp w8,w0
        let next = e.words.len();
        e.emit(0x54000001);
        let count = match leaf {
            4 => crate::win::CACHES.len(),
            7 => 1,
            0xb | 0xd => 3,
            _ => 0,
        };
        for sub in 0..count.max(1) {
            let skip = e.words.len();
            if count != 0 && !(leaf == 0xb && sub == 2) {
                e.emit(0x7100013f | (sub as u32) << 10);
                e.emit(0x54000001);
            }
            let a = crate::vm::cpuid_result(leaf, sub as u32, 0, false);
            let b = crate::vm::cpuid_result(leaf, sub as u32, 0, true);
            if a != b {
                e.emit(0x39400380 | (offset_of!(Cpu, avx) as u32) << 10);
                e.emit(0x7100001f);
            }
            for ((x, y), r) in a.into_iter().zip(b).zip([8, 11, 9, 10]) {
                if leaf == 0xb && sub == 2 && r == 9 {
                    e.emit(0x12001d29); // and w9,w9,#255
                } else if leaf == 0xb && r == 10 {
                    e.emit(0xb940038a | ((offset_of!(Cpu, processor) / 4) as u32) << 10);
                } else {
                    e.imm(r, u64::from(x));
                    if x != y {
                        e.imm(1, u64::from(y));
                        e.emit(rr(0x1a800000, r, r, 1));
                    }
                    if leaf == 1 && r == 11 {
                        e.emit(0xb9400381 | ((offset_of!(Cpu, processor) / 4) as u32) << 10);
                        e.emit(0x2a01616b);
                    }
                }
            }
            done.push(e.words.len());
            e.emit(0x14000000);
            if count != 0 && !(leaf == 0xb && sub == 2) {
                let delta = e.words.len() - skip - 1;
                e.words[skip + 1] |= (delta as u32) << 5;
            }
        }
        let delta = e.words.len() - next;
        e.words[next] |= (delta as u32) << 5;
    }
    for r in 8..12 {
        e.mov(r, 31);
    }
    for word in done {
        let delta = e.words.len() - word;
        e.words[word] |= delta as u32;
    }
    e.emit(0xd51b4211);
}
