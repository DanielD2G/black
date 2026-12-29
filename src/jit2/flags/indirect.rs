//! A constant jump register is a known successor even though the instruction
//! is indirect. Trace its destination through the normal fetch callback, so
//! all looked-ahead bytes participate in validation and page tracking.
use super::*;
use crate::jit2::ir::{self, Slot};

pub(in crate::jit2) fn extend<B: AsRef<[u8]>>(
    region: &mut Region,
    fetch: &mut impl FnMut(u64) -> Option<B>,
    hot: &mut impl FnMut(u64, u64) -> bool,
) {
    let Some((last, prior)) = region.nodes.split_last() else {
        return;
    };
    if !memory::in_vm()
        || last.inst.mnemonic() != M::Jmp
        || last.inst.op0_kind() != OpKind::Register
        || !last.inst.op0_register().is_gpr64()
        || region.nodes.len() >= 128
    {
        return;
    }
    let dest = last.inst.op0_register();
    let slot = Slot::Gpr(dest.number() as u8);
    let Some(def) = prior
        .iter()
        .rev()
        .find(|n| n.defs.iter().any(|d| d.slot == slot))
    else {
        return;
    };
    let i = &def.inst;
    if i.op0_kind() != OpKind::Register
        || !i.op0_register().is_gpr()
        || i.op0_register().full_register() != dest
        || i.op0_register().size() < 4
    {
        return;
    }
    let target = match i.mnemonic() {
        M::Mov => {
            let Ok(value) = i.try_immediate(1) else {
                return;
            };
            value
        }
        M::Lea if i.is_ip_rel_memory_operand() => i.ip_rel_memory_address(),
        _ => return,
    };
    let target = if i.op0_register().is_gpr32() {
        target as u32 as u64
    } else {
        target
    };
    if region.nodes.iter().any(|n| n.inst.ip() == target) {
        return;
    }
    let tail = ir::build(target, fetch, hot);
    if tail.nodes.is_empty()
        || tail.nodes.len() + region.nodes.len() > 128
        || tail
            .nodes
            .last()
            .is_some_and(|n| n.inst.flow_control() == Flow::Call)
        || killed(&tail.nodes) == 0
    {
        return;
    }
    let edge = region.nodes.len() - 1;
    region.nodes.extend(tail.nodes);
    region.end = tail.end;
    ir::rename(&mut region.nodes);
    // The edge may return on interrupt or budget exhaustion. Retain the
    // complete incoming flag definition until selection can place replay.
    region.nodes[edge].may_fault = true;
    ir::analyze(&mut region.nodes);
}

pub(super) fn supports(i: &Instruction) -> bool {
    matches!(
        i.mnemonic(),
        M::Inc | M::Dec | M::Add | M::Sub | M::Neg | M::Xor | M::And | M::Or | M::Test | M::Cmp
    ) && i.op0_kind() == OpKind::Register
        && i.op0_register().is_gpr()
        && i.op1_kind() != OpKind::Memory
}

// The instruction itself records the operation, immediates and unchanged
// physical operand registers. A guard runs before any operand is destroyed.
// Replay only on an observable exit. The body uses the non-flag-setting form.
pub(super) fn enter(e: &mut Emit, j: &Instruction, target: u64, recipe: Option<Instruction>) {
    e.ip = j.ip();
    #[cfg(test)]
    e.steps(1);
    // The statically resolved target is inside this finite trace. The
    // terminal transfer (or its local backedge) handles interruption.
    if e.unbounded || e.coarse {
        if let Some(i) = recipe {
            int::emit(e, &i, 0);
        }
        return;
    }
    let poll = target <= j.ip();
    if poll {
        e.emit(0xb9400390 | (std::mem::offset_of!(Cpu, interrupt) as u32 / 4) << 10);
        e.emit(0x35000050); // cbnz w16,replay
    }
    let hot = e.words.len();
    e.emit(0xb500001e);
    if let Some(i) = recipe {
        int::emit(e, &i, i.rflags_modified());
    }
    e.exit(ExitKind::Direct(target), None);
    patch(e, hot);
    e.add_const(30, 30, -1, true);
    if let Some(i) = recipe {
        int::emit(e, &i, 0);
    }
}
