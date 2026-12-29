//! Order guest data without changing the number of fault sites. AArch64
//! acquire/release instructions can fault on unaligned normal memory where
//! x86 permits the access. Keep the original instruction in that case.
//!
//! Most guest accesses are aligned, and an ordered load or store is far
//! cheaper than a barrier. Parallel code therefore starts with the ordered
//! form. The first unaligned access that faults names its instruction here,
//! and the owner rebuilds that region with a barrier at this site only.
use super::{
    Emit,
    ir::{Node, Slot},
};
use iced_x86::{FlowControl, Instruction, Mnemonic as M, OpKind, Register};
use std::{
    collections::HashSet,
    sync::{
        LazyLock, RwLock,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

const ISH: u32 = 0xd5033bbf;
const ISHLD: u32 = 0xd50339bf;
const ISHST: u32 = 0xd5033abf;
const RCPC: u8 = 1;
const RCPC2: u8 = 2;

// Part of the AOT key. The baseline uses LDAR/STLR.
pub(crate) fn features() -> u8 {
    u8::from(std::arch::is_aarch64_feature_detected!("rcpc"))
        | (u8::from(std::arch::is_aarch64_feature_detected!("rcpc2")) << 1)
}

pub(super) fn access(e: &mut Emit, word: u32) {
    let aligned = presumed(e);
    emit(e, word, aligned, crate::tso::mode());
}

static UNALIGNED: LazyLock<RwLock<HashSet<u64>>> = LazyLock::new(RwLock::default);
static COUNT: AtomicUsize = AtomicUsize::new(0);
// A guest with this many unaligned instructions gains nothing from guessing.
const LIMIT: usize = 4096;

#[cfg(test)]
thread_local! {
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    pub(super) static PRESUME: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static FLAT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// BLACK_TSO_ALIGNED=0 keeps a barrier at every access of unknown alignment.
pub(crate) fn presume() -> bool {
    #[cfg(test)]
    return PRESUME.get();
    #[cfg(not(test))]
    {
        static ENABLED: LazyLock<bool> =
            LazyLock::new(|| std::env::var("BLACK_TSO_ALIGNED").as_deref() != Ok("0"));
        *ENABLED && super::parallel()
    }
}

pub(super) fn presumed(e: &Emit) -> bool {
    crate::tso::mode() == 1
        && presume()
        && features() & RCPC != 0
        && super::memory::in_vm()
        && match COUNT.load(Relaxed) {
            0 => true,
            LIMIT.. => false,
            _ => !is_unaligned(e.ip),
        }
}

pub(super) fn is_unaligned(ip: u64) -> bool {
    COUNT.load(Relaxed) != 0 && UNALIGNED.read().unwrap().contains(&ip)
}

pub(super) fn unaligned(ip: u64) {
    let mut seen = UNALIGNED.write().unwrap();
    seen.insert(ip);
    COUNT.store(seen.len(), Relaxed);
}

#[cfg(test)]
pub(super) fn set_flat(on: bool) {
    FLAT.set(on);
}

/// x27 is zero, so a guest address needs no conversion.
pub(super) fn flat() -> bool {
    #[cfg(test)]
    return FLAT.get();
    #[cfg(not(test))]
    crate::pe::arena::flat()
}

/// In flat memory LDR and STR take a plain [base + displacement] as it is.
/// XOR the result into the opcode with an unsigned offset: LDUR and STUR have
/// one of its bits clear.
pub(super) fn operand(i: &Instruction, bytes: u32) -> Option<u32> {
    let base = i.memory_base();
    if !flat()
        || !base.is_gpr64()
        || i.memory_index() != Register::None
        || matches!(i.segment_prefix(), Register::FS | Register::GS)
    {
        return None;
    }
    let disp = i.memory_displacement64() as i64;
    let scale = i64::from(bytes);
    let offset = if (0..4096 * scale).contains(&disp) && disp % scale == 0 {
        ((disp / scale) as u32) << 10
    } else if (-256..256).contains(&disp) {
        1 << 24 | (disp as u32 & 511) << 12
    } else {
        return None;
    };
    Some(offset | super::gpr(base) << 5)
}

/// Whether ordered accesses take a displacement in this region.
pub(super) fn displaces() -> bool {
    crate::tso::mode() == 1
        && presume()
        && features() & (RCPC | RCPC2) == RCPC | RCPC2
        && super::memory::in_vm()
        && !super::memory::stable_mapping()
}

/// Scalar [base + signed imm9]. One address ADD serves both the guest
/// displacement and the host base.
pub(super) fn displaced(e: &mut Emit, base: u32, disp: i64, size: u32, opc: u32, rt: u32) -> bool {
    if !(-256..256).contains(&disp)
        || disp == 0
        || (opc != 0 && rt == 31)
        || rt == 17
        || features() & RCPC2 == 0
        || !presumed(e)
    {
        return false;
    }
    let base = if flat() {
        base
    } else {
        e.emit(0x8b000371 | base << 16); // add x17,x27,base
        17
    };
    if opc != 0 && std::mem::take(&mut e.chained) {
        // LDUR
        e.raw_access(
            0x38000000 | size << 30 | opc << 22 | (disp as u32 & 511) << 12 | base << 5 | rt,
        );
        return true;
    }
    e.raw_access(0x19000000 | size << 30 | opc << 22 | (disp as u32 & 511) << 12 | base << 5 | rt);
    true
}

/// The first of two loads needs no acquire semantics when the second one is
/// the next guest access, takes its address from the first and is ordered
/// itself. The address dependency orders the pair, and the second load orders
/// everything after it, so the first precedes that too. No exit may separate
/// them: its path would run without the second load.
pub(super) fn chained(nodes: &[Node]) -> bool {
    let load = &nodes[0].inst;
    let dst = load.op0_register();
    if crate::tso::mode() != 1
        || nodes[0].skip
        || !matches!(load.mnemonic(), M::Mov | M::Movzx | M::Movsx | M::Movsxd)
        || load.op1_kind() != OpKind::Memory
        || !(dst.is_gpr32() || dst.is_gpr64())
    {
        return false;
    }
    // Registers with a syntactic dependency on the loaded value.
    let mut from = 1u16 << dst.full_register().number();
    let has = |from: u16, r: Register| r.is_gpr() && from & 1 << r.full_register().number() != 0;
    for n in &nodes[1..] {
        let i = &n.inst;
        if n.uses.iter().chain(&n.defs).any(|v| v.slot == Slot::Mem) {
            return !n.skip
                && loads_first(i)
                && (has(from, i.memory_base()) || has(from, i.memory_index()));
        }
        if n.may_fault || i.flow_control() != FlowControl::Next {
            return false;
        }
        let d = i.op0_register();
        let wide = d.is_gpr32() || d.is_gpr64();
        let keeps = !n.skip
            && wide
            && match i.mnemonic() {
                M::Mov | M::Movzx | M::Movsx | M::Movsxd => has(from, i.op1_register()),
                M::Lea => has(from, i.memory_base()) || has(from, i.memory_index()),
                M::Add => has(from, d) || has(from, i.op1_register()),
                _ => false,
            };
        for def in &n.defs {
            if let Slot::Gpr(r) = def.slot {
                from &= !(1 << r);
            }
        }
        if keeps {
            from |= 1 << d.full_register().number();
        }
    }
    false
}

// The first access is a scalar integer load. Vector loads carry no order.
fn loads_first(i: &Instruction) -> bool {
    match i.mnemonic() {
        M::Mov | M::Movzx | M::Movsx | M::Movsxd => {
            i.op1_kind() == OpKind::Memory && i.op0_register().is_gpr()
        }
        M::Cmp | M::Test | M::Add | M::Sub | M::And | M::Or | M::Xor | M::Inc | M::Dec => true,
        M::Call | M::Jmp => {
            i.op0_kind() == OpKind::Memory && i.memory_size().size() == crate::wow::word() as usize
        }
        _ => false,
    }
}

/// The caller has proved natural alignment of the final host address.
/// Like access(), may use IP1 (x17) for an indexed scalar address.
pub(super) fn aligned(e: &mut Emit, word: u32) {
    emit(e, word, true, crate::tso::mode());
}

fn emit(e: &mut Emit, word: u32, aligned: bool, mode: u8) {
    // V (bit 26) selects the SIMD/FP register file for both single
    // and paired transfers. GPR pairs and LSE stay on the scalar path.
    if mode == 0 || mode == 1 && word & (1 << 26) != 0 {
        return e.raw_access(word);
    }

    // Permission probes in stack and REP use a fixed CBNZ -8 retry.
    // Keep the exclusive pair adjacent even in diagnostic mode. These
    // probes write back the same byte and are not guest operations.
    if matches!(word & !0x3e0, 0x085f7c02 | 0x08037c02) {
        return e.raw_access(word | 0x8000); // LDAXRB / STLXRB
    }

    let scalar = word & 0x3e000000 == 0x38000000;
    let atomic = word & 0x3f000000 == 0x08000000 || word & 0x3f200c00 == 0x38200000;
    if mode == 2 || atomic {
        // LOCK (including failed CAS) is a full fence. LSE opcodes
        // share the scalar register-offset major encoding.
        e.emit(ISH);
        e.raw_access(word);
        e.emit(ISH);
        return;
    }

    if scalar && word & (3 << 22) != 0 && std::mem::take(&mut e.chained) {
        return e.raw_access(word);
    }
    let load = if scalar {
        let opc = (word >> 22) & 3; // includes sign-extending loads
        if (aligned || word >> 30 == 0) && scalar_access(e, word, opc, features()) {
            return;
        }
        opc != 0
    } else {
        // Q stores have bit 23 set. Pairs use the same L bit as SIMD.
        word & (1 << 22) != 0
    };
    // All earlier loads already order later loads and stores. Only
    // StoreStore remains at a store, leaving StoreLoad relaxed as on x86.
    if !load {
        e.emit(ISHST);
    }
    e.raw_access(word);
    if load {
        e.emit(ISHLD);
    }
}

fn scalar_access(e: &mut Emit, word: u32, opc: u32, caps: u8) -> bool {
    let size = word >> 30;
    let rt = word & 31;
    let rn = (word >> 5) & 31;
    // Acquire semantics can be lost when the destination is ZR.
    if opc != 0 && rt == 31 {
        return false;
    }
    let (mut index, mut rn) = (None, rn);
    let offset = if word & (1 << 24) != 0 {
        let bytes = ((word >> 10) & 4095) << size;
        if bytes > 255 {
            return false;
        }
        bytes
    } else if word & 0x00200c00 == 0 {
        // LDUR/STUR already have a signed, unscaled imm9.
        (word >> 12) & 511
    } else if word & 0x0020ec00 == 0x00206800 {
        let rm = (word >> 16) & 31;
        // Only the guest data and relocated stack selectors reserve IP1.
        // Never destroy an input, including when Rt aliases an address.
        if !matches!(rn, 7 | 27) || rm == 17 || rt == 17 {
            return false;
        }
        let shift = if word & (1 << 12) != 0 { size } else { 0 };
        if rn == 27 && shift == 0 && flat() {
            rn = rm;
        } else {
            index = Some(0x8b000011 | rm << 16 | shift << 10 | rn << 5);
        }
        0
    } else {
        return false; // writeback or a different index extension
    };
    let op = if offset == 0 && opc < 2 {
        match opc {
            0 => 0x089ffc00,                     // STLR
            _ if caps & RCPC != 0 => 0x38bfc000, // LDAPR
            _ => 0x08dffc00,                     // LDAR
        }
    } else {
        if caps & RCPC2 == 0 {
            return false;
        }
        0x19000000 | opc << 22 | offset << 12 // STLUR / LDAPUR, including signed loads
    };
    let base = if let Some(add) = index {
        e.emit(add);
        17
    } else {
        rn
    };
    e.raw_access(op | size << 30 | base << 5 | rt);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(mode: u8, word: u32, expected: &[u32], site: usize) {
        let mut e = Emit {
            ip: 0x1234,
            count: 7,
            ..Emit::default()
        };
        e.emit(0xd503201f);
        crate::tso::with_mode(mode, || access(&mut e, word));
        assert_eq!(&e.words[1..], expected, "input {word:08x}");
        assert_eq!(e.sites.len(), 1);
        let s = e.sites[0];
        assert_eq!((s.word, s.ip, s.completed), (site + 1, e.ip, 7));
    }

    #[test]
    fn simd_transfers_keep_fault_metadata_in_both_policies() {
        for word in [
            0x3cee6b60, 0x3dc000e0, 0xad4004a0, 0x3caf6b60, 0x3d800000, 0xad0004c0, 0xbd4000c0,
            0xfd0000c0,
        ] {
            check(1, word, &[word], 0);
            check(2, word, &[ISH, word, ISH], 1);
        }
    }

    #[test]
    fn barriers_keep_the_real_fault_site() {
        for word in [
            0xf86c6b60, // RET
            0x798000e8, // LDRSH Xt
            0xb8a66b68, // LDRSW (register offset)
            0x394000bf, // REP read probe, WZR
            0xa94004c0, // POP pair
        ] {
            check(1, word, &[word, ISHLD], 0);
        }
        for word in [0xf81f8041, 0xb8266b68, 0xa90004c0] {
            check(1, word, &[ISHST, word], 1);
        }
        for word in [0x38666b68, 0xf81f8041, 0xad4004a0, 0xad0004c0, 0x38e100c0] {
            check(0, word, &[word], 0);
            check(2, word, &[ISH, word, ISH], 1);
        }
    }

    #[test]
    fn ordered_opcodes_preserve_size_sign_scale_and_base() {
        for (word, caps, expected) in [
            (0x38666b68, 0, &[0x8b060371, 0x08dffe28][..]),
            (0x38666b68, RCPC, &[0x8b060371, 0x38bfc228]),
            (0x38266b68, RCPC, &[0x8b060371, 0x089ffe28]),
            (0xf86678e8, 0, &[0x8b060cf1, 0xc8dffe28]),
            (0x794000e8, RCPC, &[0x78bfc0e8]),
            (0x385ff0e8, RCPC2, &[0x195ff0e8]),
            (0x398014e8, RCPC2, &[0x198050e8]),
            (0x39c014e8, RCPC2, &[0x19c050e8]),
            (0xb98004e8, RCPC2, &[0x998040e8]),
            (0x390014e8, RCPC2, &[0x190050e8]),
            (0xf81f80e8, RCPC2, &[0xd91f80e8]),
        ] {
            let mut e = Emit::default();
            assert!(scalar_access(&mut e, word, (word >> 22) & 3, caps));
            assert_eq!(e.words, expected, "input {word:08x}");
            assert_eq!(e.sites.len(), 1);
            assert_eq!(e.sites[0].word, expected.len() - 1);
        }
        // No partial address calculation when signed loads or displacement
        // addressing require a feature unavailable on this host.
        for word in [0x38a66b68, 0x38e66b68, 0x385ff0e8, 0xf81f80e8] {
            let mut e = Emit::default();
            assert!(!scalar_access(&mut e, word, (word >> 22) & 3, RCPC));
            assert!(e.words.is_empty() && e.sites.is_empty());
        }
    }

    #[test]
    fn flat_memory_uses_the_guest_address_as_it_is() {
        if features() & (RCPC | RCPC2) != RCPC | RCPC2 {
            return;
        }
        FLAT.set(true);
        for (word, expected) in [
            (0xf8666b68, &[0xf8bfc0c8][..]),         // ldr x8,[x27,x6]
            (0x38266b68, &[0x089ffcc8]),             // strb w8,[x27,x6]
            (0xf86c6b60, &[0xf8bfc180]),             // RET
            (0xf86678e8, &[0x8b060cf1, 0xf8bfc228]), // another base
            (0xf8667b68, &[0x8b060f71, 0xf8bfc228]), // scaled
        ] {
            let mut e = Emit::default();
            assert!(scalar_access(&mut e, word, (word >> 22) & 3, features()));
            assert_eq!(e.words, expected, "input {word:08x}");
            assert_eq!(e.sites[0].word, expected.len() - 1);
        }
        PRESUME.set(true);
        crate::tso::with_mode(1, || {
            super::super::memory::with_bounds((0, 0), || {
                let mut e = Emit::default();
                assert!(displaced(&mut e, 6, 16, 3, 1, 8));
                assert!(displaced(&mut e, 12, -8, 3, 0, 1));
                assert_eq!(e.words, [0xd94100c8, 0xd91f8181]);
                assert_eq!(e.sites.len(), 2);
            });
        });
        PRESUME.set(false);
        FLAT.set(false);
    }

    #[test]
    fn flat_memory_needs_no_address_register_for_a_plain_operand() {
        // The access is the first instruction of each region.
        for (code, expected) in [
            (&b"\xf2\x0f\x10\x4d\xf8"[..], 0xfc5f_81b1u32), // movsd xmm1,[rbp-8]: ldur d17,[x13,#-8]
            (b"\xf3\x0f\x11\x4d\x03", 0xbc00_31b1),         // movss [rbp+3],xmm1: stur s17,[x13,#3]
            (b"\x0f\x29\x50\x10", 0x3d80_0512), // movaps [rax+16],xmm2: str q18,[x8,#16]
            (b"\x66\x0f\x2f\x40\x08", 0xfd40_0500), // comisd xmm0,[rax+8]: ldr d0,[x8,#8]
            (b"\x8b\x8a\x04\x02\0\0", 0xb942_0549), // mov ecx,[rdx+516]: ldr w9,[x10,#516]
            (b"\x88\x4b\xff", 0x381f_f169),     // mov [rbx-1],cl: sturb w9,[x11,#-1]
        ] {
            FLAT.set(true);
            let e = crate::jit2::compile(
                0,
                |ip| Some(code.get(ip as usize..)?.to_vec()),
                |_, _| false,
            );
            FLAT.set(false);
            let e = e.unwrap();
            assert_eq!(e.words[0], expected, "{code:02x?}: {:08x?}", e.words);
            assert_eq!(e.sites[0].word, 0);
        }
    }

    #[test]
    fn only_proven_alignment_allows_wide_acquire_release() {
        let mut e = Emit::default();
        crate::tso::with_mode(1, || {
            access(&mut e, 0xf94000c0);
            aligned(&mut e, 0xf94000c0);
            aligned(&mut e, 0xf90000c0);
        });
        let load = if features() & RCPC != 0 {
            0xf8bfc0c0
        } else {
            0xc8dffcc0
        };
        assert_eq!(e.words, [0xf94000c0, ISHLD, load, 0xc89ffcc0]);
        for word in [
            0x38716b68, // index x17
            0x38666b71, // target w17
            0x38666a28, // base x17
            0x394400e8, // +256 exceeds signed imm9
        ] {
            check(1, word, &[word, ISHLD], 0);
        }
        check(1, 0x38266b71, &[ISHST, 0x38266b71], 1); // data w17
    }

    // Which loads of a region lose their acquire semantics.
    fn chains(bytes: &[u8]) -> Vec<bool> {
        let e = crate::tso::with_mode(1, || {
            crate::jit2::compile(
                0x1000,
                |ip| bytes.get(ip as usize - 0x1000..).map(<[u8]>::to_vec),
                |_, _| false,
            )
            .unwrap()
        });
        e.sites
            .iter()
            .filter(|s| e.words[s.word] & 0x3b00_0000 != 0x3a00_0000)
            .map(|s| {
                let w = e.words[s.word];
                // LDR, LDUR and LDR (register) without a barrier behind them.
                let plain =
                    w >> 24 & 0x3f == 0x39 || w >> 24 & 0x3f == 0x38 && w >> 10 & 0x3f != 0x30;
                plain && e.words.get(s.word + 1) != Some(&ISHLD)
            })
            .collect()
    }

    #[test]
    fn only_the_address_of_the_next_ordered_load_replaces_acquire() {
        if features() & (RCPC | RCPC2) != RCPC | RCPC2 {
            return;
        }
        for (bytes, expected) in [
            // mov rax,[rcx+8] / mov edx,[rax+16]
            (
                &[0x48, 0x8b, 0x41, 8, 0x8b, 0x50, 16][..],
                &[true, false][..],
            ),
            // Three in a row: only the last one has to order the rest.
            (
                &[0x48, 0x8b, 0x41, 8, 0x48, 0x8b, 0x40, 8, 0x8b, 0x50, 16],
                &[true, true, false],
            ),
            // mov rax,[rcx] / lea rax,[rax+rdx*8] / mov edx,[rax]
            (
                &[0x48, 0x8b, 1, 0x48, 0x8d, 4, 0xd0, 0x8b, 0x10],
                &[true, false],
            ),
            // The second address does not depend on the first load.
            (&[0x48, 0x8b, 0x41, 8, 0x8b, 0x51, 16], &[false, false]),
            // xor eax,eax replaces the loaded value.
            (
                &[0x48, 0x8b, 0x41, 8, 0x31, 0xc0, 0x8b, 0x50, 16],
                &[false, false],
            ),
            // test eax,eax / jz between them: the exit lacks the second load.
            (
                &[0x48, 0x8b, 0x41, 8, 0x85, 0xc0, 0x74, 32, 0x8b, 0x50, 16],
                &[false, false],
            ),
            // A vector load carries no order for what follows.
            (&[0x48, 0x8b, 0x41, 8, 0x0f, 0x10, 0x40, 16], &[false]),
        ] {
            let found = chains(bytes);
            assert_eq!(found[..expected.len()], *expected, "{bytes:02x?}");
        }
        // mov rax,[rcx+8] / mov [rax+16],edx. A store orders nothing after it.
        assert!(!chains(&[0x48, 0x8b, 0x41, 8, 0x89, 0x50, 16])[0]);
    }

    #[test]
    fn atomic_rmw_and_fixed_exclusive_retries() {
        for word in [0x38e100c0, 0xf8e180c0, 0x88e0fcc2, 0x4860fcc2, 0x383f30ff] {
            check(1, word, &[ISH, word, ISH], 1);
        }
        for mode in [1, 2] {
            check(mode, 0x085f7ce2, &[0x085ffce2], 0);
            check(mode, 0x08037ce2, &[0x0803fce2], 0);
        }
    }

    // cargo test --locked --profile iterate --lib jit2::order::tests::copies -- --ignored --nocapture
    #[test]
    #[ignore = "ARM64 copy timing, excludes compilation and publication"]
    fn copies() {
        use crate::jit2::{Cpu, flow};
        use std::time::Instant;

        #[repr(align(16))]
        struct Buffer([u8; 64]);

        const N: u64 = 1 << 19;
        for (width, offset, load, store) in [
            (1, 0, 0x38696b68, 0x382a6b68),
            (8, 0, 0xf8696b68, 0xf82a6b68),
            (8, 1, 0xf8696b68, 0xf82a6b68),
            (16, 1, 0x3ce96b60, 0x3caa6b60),
        ] {
            let code = [0, 1, 2].map(|mode| {
                let mut e = Emit::default();
                e.imm(7, N);
                let top = e.words.len();
                let select = if offset == 0 { aligned } else { access };
                crate::tso::with_mode(mode, || {
                    select(&mut e, load);
                    select(&mut e, store);
                });
                e.emit(0xd10004e7); // sub x7,x7,#1
                let delta = top.wrapping_sub(e.words.len()) as u32;
                e.emit(0xb5000007 | (delta & 0x7ffff) << 5);
                flow::publish_once(&e)
            });
            let mut times = [[0.; 9]; 3];
            for pass in 0..10 {
                for k in 0..3 {
                    let mode = (pass + k) % 3;
                    let mut cpu = Cpu::default();
                    cpu.gpr[1] = offset as u64;
                    cpu.gpr[2] = offset as u64 + 32;
                    let mut buf = Buffer(std::array::from_fn(|i| (i * 17 + 0x87) as u8));
                    let mut expected = buf.0;
                    expected.copy_within(offset..offset + width, offset + 32);
                    let start = Instant::now();
                    // Both operands lie within the buffer, even at offset one.
                    unsafe { code[mode].run(&mut cpu, buf.0.as_mut_ptr()) };
                    let elapsed = start.elapsed();
                    assert_eq!(buf.0, expected);
                    if pass != 0 {
                        times[mode][pass - 1] = elapsed.as_secs_f64() * 1e9 / N as f64;
                    }
                }
            }
            let ns = times.map(|mut t| {
                t.sort_by(f64::total_cmp);
                t[4]
            });
            eprintln!("width={width} offset={offset} ns/copy [off, ordered, full]={ns:.3?}");
        }
    }

    // Only this thread compiles with the guess.
    #[test]
    fn only_sites_reported_unaligned_rebuild_with_a_barrier() {
        PRESUME.set(true);
        // L: MOV RAX,[RCX+RDX] / MOV [RCX+RDX+3],EAX / ADD RBX,RAX
        //    INC RDX / CMP EDX,64 / JNE L / RET.
        let code =
            b"\x48\x8b\x04\x11\x89\x44\x11\x03\x48\x01\xc3\x48\xff\xc2\x83\xfa\x40\x75\xed\xc3";
        let build = |image: &crate::pe::Image| {
            crate::tso::with_mode(1, || {
                super::super::memory::with_image(image, || {
                    super::super::compile(
                        image.entry,
                        |p| Some(image.code(p).ok()?.to_vec()),
                        |_, _| false,
                    )
                    .unwrap()
                })
            })
        };
        let vm = crate::tests::vm(code);
        let before = build(&vm.image);
        let fences = |e: &Emit| {
            e.words
                .iter()
                .filter(|w| matches!(**w, ISHLD | ISHST))
                .count()
        };
        let guessed = fences(&before);
        if features() & RCPC != 0 {
            assert_eq!(guessed, 0);
        }
        for ip in [vm.image.entry, vm.image.entry + 4] {
            unaligned(ip);
        }
        assert!(is_unaligned(vm.image.entry) && !is_unaligned(vm.image.entry + 8));
        let after = build(&vm.image);
        if features() & RCPC != 0 {
            assert_eq!(fences(&after), guessed + 2);
        }
        PRESUME.set(false);
    }
}
