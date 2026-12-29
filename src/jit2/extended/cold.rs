//! Reuse the register-file NEON selectors for less frequent packed operations.
//! The fragment is inlined in the trace and uses the same fault table. In
//! particular, partially completed gathers leave the updated mask in Cpu.
use super::*;

pub(super) fn supports(i: &Instruction) -> bool {
    matches!(
        i.mnemonic(),
        M::Vfmaddps
            | M::Vfmaddpd
            | M::Vfmsubps
            | M::Vfmsubpd
            | M::Psadbw
            | M::Vpsadbw
            | M::Vpermilps
            | M::Vpermilpd
            | M::Vblendps
            | M::Vblendpd
            | M::Vpermps
            | M::Vpermd
            | M::Vpermq
            | M::Vpermpd
            | M::Pcmpistri
            | M::Pcmpestri
            | M::Pcmpestri64
            | M::Pcmpistrm
            | M::Pcmpestrm
            | M::Aeskeygenassist
            | M::Pclmulqdq
            | M::Vinsertps
            | M::Insertps
            | M::Addsubps
            | M::Addsubpd
            | M::Vaddsubps
            | M::Vaddsubpd
            | M::Vpalignr
            | M::Vpblendw
            | M::Vpblendd
            | M::Vdpps
            | M::Vmaskmovps
            | M::Vmaskmovpd
            | M::Vpmaskmovd
            | M::Vpmaskmovq
            | M::Vmovhlps
            | M::Vmovlhps
            | M::Vptest
            | M::Vtestps
            | M::Vtestpd
            | M::Vgatherdps
            | M::Vgatherdpd
            | M::Vpgatherdd
            | M::Vpgatherdq
            | M::Rcpss
            | M::Rsqrtss
            | M::Mpsadbw
            | M::Phminposuw
            | M::Sha1msg1
            | M::Sha1msg2
            | M::Sha1nexte
            | M::Sha1rnds4
            | M::Sha256msg1
            | M::Sha256msg2
            | M::Sha256rnds2
    ) || i.op0_register().is_mm()
        || i.op1_register().is_mm()
}

pub(super) fn snapshot(e: &mut Emit, load: bool) {
    let l = u32::from(load) << 22;
    // Slots 0..15 and the pair NZCV/parity are contiguous.
    if !load {
        e.emit(0xd53b4205);
    }
    for (slot, reg) in [8, 10, 12, 14, 19, 21, 23, 25, 5].into_iter().enumerate() {
        let pair = if slot == 8 { 29 } else { reg + 1 };
        e.emit(0xa9000380 | l | (slot as u32) << 16 | pair << 10 | reg);
    }
    if load {
        e.emit(0xd51b4205);
    }
    for n in 0..16 {
        e.emit(0x3d800380 | l | (offset_of!(Cpu, ymm) as u32 + n * 32) << 6 | (16 + n));
    }
}

// The operand that a memory one stands in for, as it is in v4 and v5.
const LOADED: [u32; 2] = [4, 5];

/// Many fragments only move vectors in and out of `Cpu` and work on v0 to v7,
/// which no guest register uses. Those need no snapshot: the low halves are in
/// their registers already, and only the upper ones have to come from memory.
fn direct(e: &mut Emit, i: &Instruction) -> bool {
    let mut op = *i;
    let mut loaded = None;
    let last = i.op_count() - 1;
    let k = last - u32::from(i.op_kind(last) == Op::Immediate8);
    if (0..=last).any(|n| n != k && i.op_kind(n) == Op::Memory) {
        return false;
    }
    if i.op_kind(k) == Op::Memory {
        let size = i.memory_size().size();
        // A short operand is no vector, and a mask leaves out elements that may
        // not be there. A legacy one has to be aligned, which nothing here checks
        // for the operations that have a selector of their own either.
        let masked = matches!(
            i.mnemonic(),
            M::Vmaskmovps | M::Vmaskmovpd | M::Vpmaskmovd | M::Vpmaskmovq
        );
        if !matches!(size, 16 | 32) || masked {
            return false;
        }
        let vectors = (0..=last).filter(|&n| n != k && i.op_kind(n) == Op::Register);
        let used = vectors.fold(0u32, |m, n| m | 1 << (i.op_register(n).number() & 31));
        let first = if size == 32 { R::YMM0 } else { R::XMM0 };
        let free = (!used).trailing_zeros();
        op.set_op_kind(k, Op::Register);
        op.set_op_register(k, first + free);
        loaded = Some(free);
    }
    let Some((mut words, sites)) = crate::arm::fragment::packed(&op) else {
        return false;
    };
    if !sites.is_empty() {
        return false;
    }
    let file = offset_of!(Cpu, ymm) as u32 / 16;
    for word in &mut words {
        let rd = *word & 31;
        let (index, base) = ((*word >> 10 & 4095).wrapping_sub(file), *word >> 5 & 31);
        let transfer = matches!(*word & 0xffc0_0000, 0x3dc0_0000 | 0x3d80_0000);
        let clobbers = loaded.is_some() && LOADED.contains(&rd);
        if transfer {
            let load = *word & 1 << 22 != 0;
            if base != 0 || index >= 32 || rd > 7 || load && clobbers {
                return false;
            }
            let (r, upper) = (index / 2, index % 2 != 0);
            let from = loaded.filter(|&free| free == r);
            if from.is_some() && !load {
                return false;
            }
            let moved = |d: u32, s: u32| rr(0x4ea01c00, d, s, s);
            if from.is_some() {
                *word = moved(rd, LOADED[usize::from(upper)]);
            } else if upper {
                *word |= 28 << 5;
            } else if load {
                *word = moved(rd, 16 + r);
            } else {
                *word = moved(16 + r, rd);
            }
        } else {
            // Vector arithmetic only, with nothing from or to a general register.
            let vector = matches!(*word & 0x9f00_0000, 0x0e00_0000 | 0x0f00_0000);
            let general = *word & 0xbfe0_8400 == 0x0e00_0400 && *word >> 11 & 15 != 0;
            if !vector || general || rd > 7 || clobbers {
                return false;
            }
        }
    }
    if loaded.is_some() {
        super::vector::source(e, i, k);
    }
    for word in words {
        e.emit(word);
    }
    true
}

pub(super) fn packed(e: &mut Emit, i: &Instruction) -> bool {
    if direct(e, i) {
        return true;
    }
    let Some((words, mut sites)) = crate::arm::fragment::packed(i) else {
        return false;
    };
    if i.op0_register().is_mm() || i.op1_register().is_mm() {
        super::x87::status(e);
    }
    snapshot(e, false);
    e.mov(0, 28);
    let memory = !sites.is_empty();
    if memory {
        e.emit(0xf9006ffc); // str x28,[sp,#216]
        for site in &mut sites {
            site.word += e.words.len();
            site.completed = e.count as u64;
        }
        e.sites.extend(sites);
    }
    for word in words {
        e.emit(word);
    }
    if memory {
        e.emit(0xf9006fff);
    }
    snapshot(e, true);
    true
}

#[cfg(test)]
pub(in crate::jit2) fn is_direct(i: &Instruction) -> bool {
    direct(&mut Emit::default(), i)
}
