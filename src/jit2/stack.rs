//! Bound simple stack-relative accesses with a single region entry guard.
//! A rejected proof returns before any effect. The entry probes let
//! flag analysis skip fault edges inside the verified range.
use super::{
    Emit, ExitKind, Instruction, M, OpKind, R,
    ir::{self, Node, Slot},
};

// Keep the guest VA live until the store retires. A separate host base
// also breaks the dependency between consecutive stack adjustments.
pub(super) fn push_return(e: &mut Emit, paired: bool) {
    let word = i64::from(crate::wow::word());
    let size = word.trailing_zeros();
    let at = i64::from(e.lag) - word;
    if !(super::order::flat() && super::order::displaced(e, 12, at, size, 0, 1)) {
        e.emit(0x8b0c0362); // add x2,x27,x12
        e.fault(0x38000041 | size << 30 | (at as u32 & 511) << 12); // stur x1,[x2,#at]
    }
    let to = if paired { e.lag.into() } else { at };
    e.add_const(12, 12, to, true);
    e.lag = 0;
}

// STUR of a register to the stack slot under an address.
fn store_below(base: u32, src: u32) -> u32 {
    let word = if crate::wow::enabled() {
        0xb81fc000
    } else {
        0xf81f8000
    };
    word | base << 5 | src
}

pub(super) fn return_address(e: &mut Emit) {
    let wide = u32::from(!crate::wow::enabled()) << 30;
    e.fault(0xb86c6b60 | wide); // ldr x0,[x27,x12]
}

pub(super) type Maxima = [u64; 16];

pub(super) fn max_index(i: &Instruction, max: &Maxima) -> u64 {
    let idx = i.memory_index();
    if idx == R::None {
        0
    } else {
        max[idx.full_register().number()].saturating_mul(i.memory_index_scale().into())
    }
}

pub(super) fn result(i: &Instruction, max: &Maxima) -> u64 {
    let d = i.op0_register();
    if !d.is_gpr32() && !d.is_gpr64() {
        return u64::MAX;
    }
    let lhs = max[d.full_register().number()];
    let rhs = if i.op1_register().is_gpr() {
        max[i.op1_register().full_register().number()]
    } else {
        i.try_immediate(1).unwrap_or(u64::MAX)
    };
    let n = match i.mnemonic() {
        M::Mov => rhs,
        M::Movzx => {
            let bytes = if i.op1_kind() == OpKind::Memory {
                i.memory_size().size()
            } else {
                i.op1_register().size()
            };
            u64::MAX >> (64 - bytes * 8)
        }
        M::And => lhs.min(rhs),
        M::Or | M::Add => lhs.saturating_add(rhs),
        M::Shl | M::Sal if i.op1_kind() == OpKind::Immediate8 => {
            lhs.saturating_mul(1 << (rhs & 63))
        }
        M::Shr if i.op1_kind() == OpKind::Immediate8 => lhs >> (rhs & (d.size() as u64 * 8 - 1)),
        M::Xor | M::Sub if d == i.op1_register() => 0,
        M::Lea => {
            let base = i.memory_base();
            let b = if base == R::None {
                0
            } else if base.is_gpr() {
                max[base.full_register().number()]
            } else {
                u64::MAX
            };
            b.saturating_add(max_index(i, max))
                .saturating_add(i.memory_displacement64())
        }
        _ => u64::MAX,
    };
    if d.is_gpr32() {
        n.min(u32::MAX as u64)
    } else {
        n
    }
}

fn eligible(i: &Instruction) -> bool {
    i.memory_base() == R::RSP
        && !matches!(i.segment_prefix(), R::FS | R::GS)
        && !i.has_lock_prefix()
        && (i.op0_kind() == OpKind::Memory || i.op1_kind() == OpKind::Memory)
        && (i.op0_register().is_xmm()
            || i.op1_register().is_xmm()
            || matches!(
                i.mnemonic(),
                M::Mov
                    | M::Movzx
                    | M::Movsx
                    | M::Movsxd
                    | M::Cmp
                    | M::Test
                    | M::And
                    | M::Or
                    | M::Xor
                    | M::Add
                    | M::Sub
            ))
}

// Reuse just the address for two unproved accesses. Both fault sites
// remain in program order. Between the accesses the guest index may
// change only when x7 contains the plain relocated stack pointer.
#[derive(Default)]
pub(super) struct Base {
    second: Option<(usize, usize, bool)>,
}

impl Base {
    pub(super) fn select(&mut self, e: &mut Emit, nodes: &[Node]) -> bool {
        let mut i = nodes[0].inst;
        if e.stable_stack != 0 || !Self::scalar(&i) {
            return false;
        }
        let indexed = if let Some((at, from, indexed)) = self.second
            && e.count == at
            && !e.words[from..].iter().any(|word| word & 31 == 7)
        {
            indexed
        } else {
            let idx = i.memory_index();
            if !idx.is_gpr64()
                || i.memory_displacement64() != 0
                || i.memory_index_scale() as usize != i.memory_size().size()
            {
                return false;
            }
            let mut stable = true;
            let mut next = None;
            for (n, pair) in nodes.windows(2).take(24).enumerate() {
                for def in &pair[0].defs {
                    if def.slot == Slot::Gpr(4) {
                        return false;
                    }
                    if def.slot == Slot::Gpr(idx.number() as u8) {
                        stable = false;
                    }
                }
                let j = &pair[1].inst;
                if pair[1].skip {
                    continue;
                }
                if Self::scalar(j) {
                    let offset = j.memory_displacement64();
                    let bytes = j.memory_size().size() as u64;
                    let same = stable
                        && j.memory_index() == idx
                        && j.memory_index_scale() == i.memory_index_scale();
                    if offset == 0
                        && j.memory_index().is_gpr64()
                        && j.memory_index_scale() as u64 == bytes
                    {
                        next = Some((n + 1, false));
                    } else if same
                        && bytes != 0
                        && offset < 4096 * bytes
                        && offset.is_multiple_of(bytes)
                    {
                        next = Some((n + 1, true));
                    }
                    break;
                }
                if j.flow_control() != iced_x86::FlowControl::Next
                    && !j.is_jcc_short_or_near()
                    && !j.is_jmp_short_or_near()
                    || pair[1].may_fault
                    || j.is_string_instruction()
                {
                    return false;
                }
            }
            let Some((distance, indexed)) = next else {
                return false;
            };
            e.emit(0x8b0c0367); // add x7,x27,x12
            if indexed {
                e.emit(
                    0x8b0000e7
                        | super::gpr(idx) << 16
                        | i.memory_index_scale().trailing_zeros() << 10,
                );
            }
            self.second = Some((e.count + distance, e.words.len(), indexed));
            indexed
        };
        if indexed {
            i.set_memory_index(R::None);
        }
        e.ip = i.ip();
        e.host_stack = true;
        let emitted = super::int::emit(e, &i, nodes[0].live);
        e.host_stack = false;
        emitted
    }

    fn scalar(i: &Instruction) -> bool {
        eligible(i)
            && !i.op0_register().is_xmm()
            && !i.op1_register().is_xmm()
            && matches!(i.memory_size().size(), 1 | 2 | 4 | 8)
            && (0..i.op_count())
                .all(|k| i.op_kind(k) != OpKind::Register || i.op_register(k).is_gpr())
    }
}

fn stack_register(i: &Instruction) -> bool {
    matches!(i.mnemonic(), M::Push | M::Pop)
        && i.op0_kind() == OpKind::Register
        && i.op0_register().size() == crate::wow::word() as usize
        && i.op0_register().full_register() != R::RSP
}

// Pair only instructions proved non-faulting by the entry probes. The
// unproved path must retire the first RSP change even if the second access
// faults. AArch64 forbids LDP with identical destination registers.
pub(super) fn pairs(e: &mut Emit, nodes: &[Node]) -> usize {
    let first = &nodes[0].inst;
    if !stack_register(first) {
        return 0;
    }
    // Fold a dead-flags frame allocation into PUSH's commit. Even if the
    // store faults, RSP still denotes the caller's stack. No speculative
    // access to the reserved (possibly unmapped) local area is needed.
    if first.mnemonic() == M::Push
        && let Some(frame) = nodes.get(1)
        && !frame.skip
        && frame.live == 0
        && frame.inst.mnemonic() == M::Sub
        && frame.inst.op0_register().full_register() == R::RSP
        && frame.inst.op0_register().size() == crate::wow::word() as usize
        && let Ok(size @ 1..=4087) = frame.inst.try_immediate(1)
    {
        e.ip = first.ip();
        e.emit(0x8b0c0366); // add x6,x27,x12
        e.fault(store_below(6, super::gpr(first.op0_register()))); // stur reg,[x6,#-8]
        let word = i64::from(crate::wow::word());
        e.add_const(12, 12, -(size as i64 + word), true);
        return 2;
    }
    // A pair is not an ordered sequence of two independent x86 stack
    // operations. Keep each instruction until the frame is proven private.
    if crate::tso::mode() != 0 || nodes[0].may_fault {
        return 0;
    }
    let pop = first.mnemonic() == M::Pop;
    let mut count = 0;
    for pair in nodes.as_chunks::<2>().0.iter().take(32) {
        if pair.iter().any(|n| {
            n.skip
                || n.may_fault
                || !stack_register(&n.inst)
                || n.inst.mnemonic() != first.mnemonic()
        }) {
            break;
        }
        let a = super::gpr(pair[0].inst.op0_register());
        let b = super::gpr(pair[1].inst.op0_register());
        if pop && a == b {
            break;
        }
        if count == 0 {
            e.emit(0x8b0c0366);
        } // add x6,x27,x12
        let word = if pop {
            0x29400000 | count << 15 | b << 10 | a
        } else {
            0x29000000 | ((126 - count) << 15) | a << 10 | b
        };
        e.ip = pair[0].inst.ip();
        let wide = u32::from(!crate::wow::enabled()) << 31;
        e.fault(word | wide | 6 << 5);
        count += 2;
    }
    if count != 0 {
        e.add_const(
            12,
            12,
            i64::from(first.stack_pointer_increment()) * i64::from(count),
            true,
        );
    }
    count as usize
}

pub(super) fn prove(e: &mut Emit, nodes: &mut [Node], start: u64, end: u64) -> u128 {
    if end <= start {
        return 0;
    }
    let mut max = [u64::MAX; 16];
    let mut rsp = 0i64;
    let mut writes = false;
    let mut pairs = false;
    let mut mask = 0u128;
    let (mut low, mut high) = (0i64, 0i64);
    for (n, node) in nodes.iter().enumerate() {
        if node.skip {
            continue;
        }
        let i = &node.inst;
        if stack_register(i) {
            let delta = i64::from(i.stack_pointer_increment());
            low = low.min(rsp + delta);
            high = high.max(rsp + delta);
            rsp += delta;
            mask |= 1 << n;
            writes |= delta < 0;
            pairs |= n > 0
                && stack_register(&nodes[n - 1].inst)
                && nodes[n - 1].inst.mnemonic() == i.mnemonic();
        } else if node.may_fault && eligible(i) {
            let off = (i.memory_displacement64() as i64).wrapping_add(rsp);
            let idx = max_index(i, &max);
            if off.unsigned_abs() <= 65536 && idx <= 65536 {
                low = low.min(off);
                high = high.max(off + idx as i64 + i.memory_size().size() as i64);
                mask |= 1 << n;
                writes |=
                    i.op0_kind() == OpKind::Memory && !matches!(i.mnemonic(), M::Cmp | M::Test);
            }
        }
        let bound = result(i, &max);
        for def in &node.defs {
            if let Slot::Gpr(r) = def.slot {
                if r == 4 {
                    continue;
                }
                max[r as usize] = if i.op0_register().is_gpr()
                    && i.op0_register().full_register().number() == r as usize
                {
                    bound
                } else {
                    u64::MAX
                };
            }
        }
        if !stack_register(i) && node.defs.iter().any(|d| d.slot == Slot::Gpr(4)) {
            break;
        }
    }
    // Only pay for range probes when a loop can reuse them, there is
    // straight-line stack work, or a run of pushes/pops can use pairs.
    let last = nodes.last().unwrap();
    let next = if last.taken || last.inst.is_jmp_short_or_near() {
        last.inst.near_branch_target()
    } else {
        last.inst.next_ip()
    };
    if (!pairs
        && next != nodes[0].inst.ip()
        && nodes
            .iter()
            .any(|n| n.inst.flow_control() != iced_x86::FlowControl::Next))
        || mask.count_ones() < 2
        || high <= low
        || (high - low) as u64 > end.saturating_sub(start)
    {
        return 0;
    }
    e.ip = nodes[0].inst.ip();
    let first = start.wrapping_add_signed(-low);
    let shift = if first & 4095 == 0 { 12 } else { 0 };
    e.imm(16, first >> shift);
    e.emit(0xcb100190 | shift << 10); // sub x16,x12,x16,lsl #shift
    e.imm(17, end - high as u64 - first);
    e.emit(0xcb100231); // sub x17,x17,x16
    e.emit(0xaa110210);
    e.emit(0xb6f80050);
    e.exit(ExitKind::Bail(e.ip), None);
    // Probe the actual mapping, including intervening pages. No guest
    // state has changed yet. While this nonconcurrent chain runs, only
    // dispatcher reentry can change page permissions. Recheck after it.
    e.emit(0x8b0c0367); // add x7,x27,x12
    for offset in (low..high - 1).step_by(4096).chain([high - 1]) {
        let base = if offset == 0 {
            7 << 5
        } else {
            e.add_const(1, 7, offset, true);
            1 << 5
        };
        if writes && std::arch::is_aarch64_feature_detected!("lse") {
            // Atomic OR with zero checks write permission without clobbering
            // a concurrent update or spinning on the exclusive monitor.
            e.access(0x383f301f | base); // stsetb wzr,[base]
        } else if writes {
            e.access(0x085f7c02 | base); // ldxrb w2,[base]
            e.access(0x08037c02 | base); // stxrb w3,w2,[base]
            e.emit(0x35ffffc3);
        } else {
            e.access(0x3940001f | base);
        }
    }
    for (n, node) in nodes.iter_mut().enumerate() {
        if mask >> n & 1 != 0 {
            node.may_fault = false;
        }
    }
    ir::analyze(nodes);
    if !nodes
        .iter()
        .any(|n| n.defs.iter().any(|d| d.slot == Slot::Gpr(4)))
    {
        e.host_stack = true;
        e.stable_stack = e.words.len();
    }
    mask
}

pub(super) mod lag;
#[cfg(test)]
mod tests;

#[test]
fn indexed_access_guard_checks_endpoints_before_mutation() {
    use super::{Cpu, compile, flow, memory};
    let mut image = crate::pe::Image::parse(&crate::tests::pe(&[0xc3])).unwrap();
    // and eax,15; shl eax,4; mov edx,[rsp+rax-4]; mov [rsp+rax+8],edx
    let bytes = b"\x83\xe0\x0f\xc1\xe0\x04\x8b\x54\x04\xfc\x89\x54\x04\x08";
    let e = memory::with_image(&image, || {
        compile(
            0,
            |ip| Some(bytes.get(ip as usize..)?.to_vec()),
            |_, _| false,
        )
    })
    .unwrap();
    assert_ne!(e.stable_stack, 0);
    assert_eq!(e.words.iter().filter(|&&w| w == 0x8b0c0367).count(), 1);
    assert_eq!(e.exits.len(), 2);
    let p = flow::publish_once(&e);
    let first = image.readonly_end + 4;
    let last = image.base + image.main_len as u64 - 252;
    for rsp in [first - 1, first, last, last + 1, u64::MAX] {
        let mut c = Cpu::default();
        c.gpr[0] = 0xdeadbeef;
        c.gpr[4] = rsp;
        let ok = (first..=last).contains(&rsp);
        let before = c.clone();
        if ok {
            image.put64(rsp + 236, 0x1234).unwrap();
        }
        let ip = memory::run(&mut image, &mut c, |b, c| unsafe { p.run(c, b) }).unwrap();
        if ok {
            assert_eq!(ip, bytes.len() as u64);
            assert_eq!(c.gpr[2], 0x1234);
            assert_eq!(image.read64(rsp + 244).unwrap() >> 32, 0x1234);
        } else {
            assert_eq!(ip, 0);
            assert_eq!(c, before);
        }
    }
}

#[test]
fn register_pairs_require_probes_and_commit_stack_in_guest_order() {
    use super::{Cpu, compile, flow, memory};
    let mut image = crate::pe::Image::parse(&crate::tests::pe(&[0xc3])).unwrap();
    let bytes = b"\x50\x51\x52\x53\x5e\x5f\x41\x58\x41\x59";
    let build = || {
        compile(
            0,
            |ip| Some(bytes.get(ip as usize..)?.to_vec()),
            |_, _| false,
        )
        .unwrap()
    };
    let unproved = build();
    assert_eq!(unproved.sites.len(), 8);
    let e = memory::with_image(&image, build);
    assert_eq!(
        e.words
            .iter()
            .filter(|&&w| w & 0xffc00000 == 0xa9000000)
            .count(),
        2
    );
    assert_eq!(
        e.words
            .iter()
            .filter(|&&w| w & 0xffc00000 == 0xa9400000)
            .count(),
        2
    );
    let code = flow::publish_once(&e);
    let sp = image.readonly_end + 64;
    let mut c = Cpu::default();
    c.set_flags(0x8d5);
    c.gpr[..5].copy_from_slice(&[11, 22, 33, 44, sp]);
    let ip = memory::run(&mut image, &mut c, |b, c| unsafe { code.run(c, b) }).unwrap();
    assert_eq!(ip, bytes.len() as u64);
    assert_eq!(c.gpr[4], sp);
    assert_eq!(&c.gpr[6..10], &[44, 33, 22, 11]);
    assert_eq!(c.flags() & 0x8d5, 0x8d5);
    assert_eq!(c.steps, 8);
    for (n, v) in [11, 22, 33, 44].into_iter().enumerate() {
        assert_eq!(image.read64(sp - 8 * (n as u64 + 1)).unwrap(), v);
    }
    c.gpr[4] = image.readonly_end + 8;
    let old = c.clone();
    let ip = memory::run(&mut image, &mut c, |b, c| unsafe { code.run(c, b) }).unwrap();
    assert_eq!(ip, 0);
    assert_eq!(old, c);
}

#[test]
fn unproved_indexed_access_keeps_each_fault_site_and_reloads_a_changed_index() {
    use super::{Cpu, compile, flow};
    let cases: &[(&[u8], usize)] = &[
        (b"\x89\x04\x8c\x89\x54\x8c\x04", 1),     // consecutive slots
        (b"\x89\x04\x8c\xff\xc1\x89\x14\x8c", 1), // changed index
        (b"\x89\x04\x8c\xff\xc1\x89\x54\x8c\x04", 2),
        (b"\x89\x04\x8c\x48\x83\xc4\x04\x89\x14\x8c", 1), // changed rsp
    ];
    for &(bytes, second) in cases {
        let e = compile(
            0,
            |ip| Some(bytes.get(ip as usize..)?.to_vec()),
            |_, _| false,
        )
        .unwrap();
        assert_eq!(e.sites.len(), 2);
        assert_eq!(e.sites[0].ip, 0);
        assert_eq!(
            e.sites[1].ip,
            (bytes.len() - 3 - usize::from(bytes.last() == Some(&4))) as u64
        );
        if bytes.len() <= 7 {
            assert!(e.words.contains(&0x8b0c0367));
        }
        let code = flow::publish_once(&e);
        let mut c = Cpu::default();
        c.gpr[0] = 13;
        c.gpr[2] = 19;
        c.gpr[4] = 4;
        let mut values = [0u32; 5];
        let ip = unsafe { code.run(&mut c, values.as_mut_ptr().cast()) };
        assert_eq!(ip, bytes.len() as u64);
        assert_eq!((values[1], values[1 + second]), (13, 19));
    }
}
