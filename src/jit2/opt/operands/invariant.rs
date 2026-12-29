//! Lift a packed run's load set only when its input and every store can
//! be bounded relative to loop-invariant registers. Treat the guest return
//! slot as a store too. Unrecognized operations keep the ordinary run.
use super::{Range, packed};
use crate::jit2::{
    M, OpKind as Op, R,
    ir::{Node, Slot},
};
use iced_x86::{Code, EncodingKind};

fn writes(n: &Node, r: R) -> bool {
    n.defs.iter().any(|v| v.slot == Slot::Gpr(r.number() as u8))
}

fn invariant(nodes: &[Node], at: usize, r: R) -> Option<R> {
    let r = if let Some(n) = nodes[..at].iter().rfind(|n| writes(n, r)) {
        let i = &n.inst;
        if i.mnemonic() != M::Mov || i.op0_register() != r || !i.op1_register().is_gpr64() {
            return None;
        }
        i.op1_register()
    } else {
        r
    };
    (!nodes.iter().any(|n| writes(n, r))).then_some(r)
}

fn index_bound(prior: &[Node], r: R) -> Option<i64> {
    if r == R::None {
        return Some(0);
    }
    let i = &prior.iter().rfind(|n| writes(n, r))?.inst;
    let mut scale = 1u64;
    let mut op = i;
    if i.mnemonic() == M::Shl && i.op1_kind() == Op::Immediate8 {
        scale = 1u64.checked_shl(u32::from(i.immediate8()))?;
        op = &prior.iter().rev().filter(|n| writes(n, r)).nth(1)?.inst;
    }
    if op.mnemonic() != M::And || !(op.op0_register().is_gpr32() || op.op0_register().is_gpr64()) {
        return None;
    }
    let bound = op.try_immediate(1).ok()?.checked_mul(scale)?;
    (bound <= 4096).then_some(bound as i64)
}

pub(super) fn prove(
    nodes: &[Node],
    start: usize,
    end: usize,
    mut read: Range,
    write: Option<Range>,
) -> Option<(Range, Vec<Range>)> {
    read.base = invariant(nodes, start, read.base)?;
    let mut stores = Vec::new();
    if let Some(mut w) = write {
        w.base = invariant(nodes, start, w.base)?;
        stores.push(w);
    }
    let mut pushed = false;
    for (k, n) in nodes.iter().enumerate() {
        if (start..end).contains(&k) || n.skip {
            continue;
        }
        let i = &n.inst;
        if i.encoding() != EncodingKind::Legacy {
            return None;
        }
        if i.code() == Code::Call_rel32_64 && !pushed {
            stores.push(Range {
                base: R::RSP,
                lo: -8,
                hi: 0,
            });
            pushed = true;
            continue;
        }
        if i.code() == Code::Retnq && n.taken && pushed {
            pushed = false;
            continue;
        }
        // No scalar lane temporaries, REP or extended instructions may
        // overwrite the hoisted v8..v13 values.
        if writes(n, R::RSP)
            || !(packed(n)
                || i.is_jcc_short_or_near()
                || i.is_jmp_short_or_near()
                || matches!(
                    i.mnemonic(),
                    M::Mov
                        | M::Movzx
                        | M::Movsx
                        | M::And
                        | M::Add
                        | M::Sub
                        | M::Xor
                        | M::Or
                        | M::Shr
                        | M::Shl
                        | M::Cmp
                        | M::Test
                        | M::Inc
                        | M::Dec
                        | M::Lea
                        | M::Nop
                        | M::Cvtsi2ss
                        | M::Cvtsi2sd
                        | M::Movss
                        | M::Addps
                        | M::Addpd
                ))
        {
            return None;
        }
        if n.defs.iter().any(|v| v.slot == Slot::Mem) {
            if i.op0_kind() != Op::Memory
                || !i.memory_base().is_gpr64()
                || matches!(i.segment_prefix(), R::FS | R::GS)
            {
                return None;
            }
            let base = invariant(nodes, k, i.memory_base())?;
            let lo = i.memory_displacement64() as i64;
            let hi = lo
                + index_bound(&nodes[..k], i.memory_index())? * i64::from(i.memory_index_scale())
                + i.memory_size().size() as i64;
            if hi - lo > 1024 || stores.len() >= 5 {
                return None;
            }
            stores.push(Range { base, lo, hi });
        }
    }
    (!pushed).then_some((read, stores))
}
