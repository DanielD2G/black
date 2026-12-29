//! A closed trace can branch straight to the first reusable instruction.
//! Reconstruct the comparison and any dead temporary on both cold paths.
use super::*;

pub(super) struct Loop {
    rotate: Option<Rotate>,
}

struct Rotate {
    at: usize,
    combine: u32,
    restore: u32,
}

impl Loop {
    pub(super) fn find(region: &mut Region) -> Option<Self> {
        let nodes = &mut region.nodes;
        let [prefix @ .., compare, jump] = &nodes[..] else {
            return None;
        };
        let i = &compare.inst;
        let j = &jump.inst;
        if region.end != nodes[0].inst.ip()
            || !jump.taken
            || !j.is_jcc_short_or_near()
            || matches!(j.condition_code(), C::p | C::np)
            || !matches!(i.mnemonic(), M::Cmp | M::Test)
            || !i.op0_register().is_gpr()
            || i.op1_kind() == OpKind::Memory
            || compare.skip
            || jump.skip
            || prefix.iter().any(|n| n.inst.flow_control() != Flow::Next)
            || killed(nodes) & STATUS != STATUS
        {
            return None;
        }
        Some(Self {
            rotate: Rotate::fold(nodes),
        })
    }

    pub(super) fn select(&self, e: &mut Emit, nodes: &[Node]) -> bool {
        let left = nodes.len() - e.count;
        if let Some(r) = &self.rotate
            && e.count == r.at
        {
            e.emit(r.combine);
        } else if left == 1 {
            let cmp = &nodes[e.count - 1].inst;
            let j = &nodes[e.count].inst;
            let cc = e.cond(j.condition_code()).unwrap();
            #[cfg(test)]
            e.steps(1);
            // Never redirect an asynchronous PC over partially retired
            // instructions. The final CMP is pure and both inputs survive.
            e.emit(0xb9400390 | (std::mem::offset_of!(Cpu, interrupt) as u32 / 4) << 10);
            let irq = e.words.len();
            e.emit(0x35000010); // cbnz w16,replay
            if e.stable_stack != 0 && !e.host_stack {
                e.emit(0x8b0c0367); // refresh the probed stack base
            }
            int::emit(e, cmp, j.rflags_read());
            let delta = e.stable_stack.wrapping_sub(e.words.len());
            e.emit(0x54000000 | (delta as u32 & 0x7ffff) << 5 | cc);
            patch(e, irq);
            if let Some(r) = &self.rotate {
                e.emit(r.restore);
            }
            int::emit(e, cmp, cmp.rflags_modified());
            e.exit(ExitKind::Direct(j.next_ip()), Some(cc ^ 1));
            e.count += 1;
            return true;
        } else if left != 2 {
            return false;
        }
        // Defer the comparison until after the optional trace counters.
        #[cfg(test)]
        e.steps(1);
        e.count += 1;
        true
    }
}

impl Rotate {
    // mov t,a / rol t,k / load a / xor a,t. Use t for the loaded value
    // and EOR a,t,a,ROR #k. A second EOR recovers the rotated copy on
    // exit. The incoming t must die before a read, side exit or fault.
    fn fold(nodes: &mut [Node]) -> Option<Self> {
        let k = nodes.windows(4).rposition(|w| {
            w[0].inst.mnemonic() == M::Mov
                && matches!(w[1].inst.mnemonic(), M::Rol | M::Ror)
                && matches!(
                    w[2].inst.mnemonic(),
                    M::Movsx | M::Movzx | M::Mov | M::Movsxd
                )
                && w[3].inst.mnemonic() == M::Xor
        })?;
        let (copy, rotate, load, xor) = (
            &nodes[k].inst,
            &nodes[k + 1].inst,
            &nodes[k + 2].inst,
            &nodes[k + 3].inst,
        );
        let (t, a) = (copy.op0_register(), copy.op1_register());
        if !(t.is_gpr32() || t.is_gpr64())
            || !a.is_gpr()
            || t.size() != a.size()
            || t == a
            || t.full_register() == R::RSP
            || rotate.op0_register() != t
            || rotate.op1_kind() != OpKind::Immediate8
            || load.op0_register() != a
            || load.op1_kind() != OpKind::Memory
            || load.memory_base() != R::RSP
            || load.memory_index() == t.full_register()
            || xor.op0_register() != a
            || xor.op1_register() != t
            || nodes[k..k + 4]
                .iter()
                .any(|n| n.skip || n.may_fault || n.live != 0)
            || unused_inputs(&nodes[..k]) & (1 << t.number()) == 0
        {
            return None;
        }
        // Use the rewritten instructions, since SSA describes the source
        // before copy propagation. Only independent register ALU may follow.
        for n in &nodes[k + 4..nodes.len() - 1] {
            let i = &n.inst;
            if !matches!(
                i.mnemonic(),
                M::Inc | M::Dec | M::Add | M::Sub | M::Cmp | M::Test
            ) || !i.op0_register().is_gpr()
                || i.op1_kind() == OpKind::Memory
                || [i.op0_register(), i.op1_register()].iter().any(|r| {
                    r.is_gpr()
                        && (r.full_register() == t.full_register()
                            || r.full_register() == a.full_register())
                })
            {
                return None;
            }
        }
        let mut amount = u32::from(rotate.immediate8());
        if rotate.mnemonic() == M::Rol {
            amount = amount.wrapping_neg();
        }
        amount &= t.size() as u32 * 8 - 1;
        let eor = 0x4a000000 | u32::from(t.is_gpr64()) << 31 | gpr(a) << 16 | gpr(t) << 5;
        nodes[k].skip = true;
        nodes[k + 1].skip = true;
        nodes[k + 2].inst.set_op0_register(t);
        Some(Self {
            at: k + 3,
            combine: eor | 3 << 22 | amount << 10 | gpr(a),
            restore: eor | gpr(t),
        })
    }
}
