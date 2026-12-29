//! Inline direct leaves on the selected path, retaining guest stack effects,
//! faults, and a budget boundary for every CALL and RET.
use super::{
    Emit, ExitKind, Flow, OpKind,
    ir::{self, Node, Region},
    memory,
};
use iced_x86::Code;
use std::cell::Cell;

mod profile;
pub(crate) use profile::Prediction;
pub(super) use profile::Profile;
#[cfg(test)]
pub(super) use profile::SHUFFLE;

thread_local! {
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static HOT: Cell<bool> = const { Cell::new(false) };
}

// The worker may compile several independent jobs on the same thread.
pub(super) fn specialize<T>(hot: bool, f: impl FnOnce() -> T) -> T {
    let old = HOT.replace(hot);
    let result = f();
    HOT.set(old);
    result
}

pub(super) fn hot() -> bool {
    HOT.get()
}

pub(super) fn extend<B: AsRef<[u8]>>(
    region: &mut Region,
    fetch: &mut impl FnMut(u64) -> Option<B>,
    hot: &mut impl FnMut(u64, u64) -> bool,
) {
    if crate::tso::order_bulk() || !memory::in_vm() {
        return;
    }
    // Stay within the u128 stack proof and the region's SSA budget.
    const LIMIT: usize = 128;
    let deep = self::hot();
    for _ in 0..if deep { 4 } else { 1 } {
        let Some(call) = region.nodes.last().map(|n| n.inst) else {
            break;
        };
        if call.flow_control() != Flow::Call
            || call.op0_kind() != OpKind::NearBranch64
            || region.nodes.len() + 2 >= LIMIT
            || !deep
                && region
                    .nodes
                    .iter()
                    .any(|n| n.inst.ip() == call.near_branch_target())
        {
            break;
        }
        let mut leaf = ir::build(call.near_branch_target(), &mut *fetch, |_, _| false);
        if leaf.nodes.len() > if deep { 96 } else { 80 }
            || region.nodes.len() + leaf.nodes.len() >= LIMIT
            || !leaf
                .nodes
                .last()
                .is_some_and(|n| near_return(n.inst.code()))
            || leaf.nodes[..leaf.nodes.len() - 1]
                .iter()
                .any(|n| n.inst.flow_control() != Flow::Next || n.inst.is_string_instruction())
        {
            break;
        }
        // The normal prefix check may cut at the first unsupported instruction.
        // Never inline half of a leaf: preserve terminal call handling then.
        let mut probe = Emit::default();
        if leaf
            .nodes
            .iter()
            .any(|n| !probe.select(&n.inst, n.live, false))
        {
            break;
        }
        let tail = ir::build(call.next_ip(), &mut *fetch, &mut *hot);
        if tail.nodes.is_empty()
            || !probe.select(&tail.nodes[0].inst, tail.nodes[0].live, tail.nodes[0].taken)
        {
            break;
        }
        let count = region.nodes.len();
        // Mark the paired RET so that a loop whose entry is the call
        // continuation can end in a guarded direct backedge.
        leaf.nodes.last_mut().unwrap().taken = true;
        region.nodes.extend(leaf.nodes);
        region.end = tail.end;
        for n in tail.nodes {
            if region.nodes.len() == LIMIT
                || region.nodes[..count]
                    .iter()
                    .any(|p| p.inst.ip() == n.inst.ip())
            {
                region.end = n.inst.ip();
                break;
            }
            region.nodes.push(n);
        }
        ir::rename(&mut region.nodes);
        if region
            .nodes
            .last()
            .is_some_and(|n| n.inst.flow_control() == Flow::Return)
        {
            break;
        }
    }
}

pub(super) fn near_return(code: Code) -> bool {
    matches!(code, Code::Retnq | Code::Retnd)
}

// Only a private, uninterrupted, register-only leaf can forward the
// stored return address. In particular a bounded CALL can stop with
// RSP pointing at the just-written word, even if the leaf is empty.
fn paired(e: &Emit, tail: &[Node]) -> bool {
    if crate::tso::mode() != 0 || !e.unbounded || !memory::stable_mapping() {
        return false;
    }
    for n in tail {
        if near_return(n.inst.code()) && n.taken {
            return true;
        }
        if n.may_fault
            || n.inst.flow_control() != Flow::Next
            || n.inst.is_string_instruction()
            || n.uses
                .iter()
                .chain(&n.defs)
                .any(|v| matches!(v.slot, ir::Slot::Gpr(4) | ir::Slot::Mem))
        {
            return false;
        }
    }
    false
}

pub(super) fn inline(e: &mut Emit, nodes: &[Node]) -> bool {
    let next = nodes.get(e.count + 1);
    let i = &nodes[e.count].inst;
    match i.flow_control() {
        Flow::Call if next.is_some() => {
            debug_assert_eq!(i.near_branch_target(), next.unwrap().inst.ip());
            e.ip = i.ip();
            e.imm(1, i.next_ip());
            super::stack::push_return(e, paired(e, &nodes[e.count + 1..]));
        }
        Flow::Return if nodes[e.count].taken => {
            let call = nodes[..e.count]
                .iter()
                .rposition(|n| n.inst.flow_control() == Flow::Call)
                .unwrap();
            let target = nodes[call].inst.next_ip();
            debug_assert!(next.is_none_or(|n| n.inst.ip() == target));
            e.ip = i.ip();
            if !paired(e, &nodes[call + 1..]) {
                super::stack::return_address(e);
                e.imm(1, target);
                e.emit(0xca010000); // eor x0,x0,x1 (preserve NZCV)
                e.emit(0xb4000040); // cbz x0,+8
                e.exit(ExitKind::Bail(e.ip), None);
                e.add_const(12, 12, crate::wow::word().into(), true);
            }
            if next.is_none() {
                #[cfg(test)]
                e.steps(1);
                e.exit(ExitKind::Direct(target), None);
                return true;
            }
        }
        _ => return false,
    }
    #[cfg(test)]
    e.steps(1);
    true
}

#[cfg(test)]
mod tests;
