//! Flag lifetime on hot edges. An unlinked edge, a budget stop and a fault
//! all expose the complete guest state, even when a linked successor would
//! immediately discard it. Keep the producer as a recipe for those paths.
use super::{
    Cpu, Emit, ExitKind, Flow, Instruction, M, OpKind, R, gpr, int,
    ir::{Node, Region},
    memory, stack,
};
use iced_x86::{ConditionCode as C, InstructionInfoFactory, OpAccess, RflagsBits as F};

mod backedge;
pub(super) mod demand;
mod diamond;
pub(super) mod exits;
mod indirect;
pub(super) use demand::{enabled as pruned, prune};
pub(crate) use exits::Check;
pub(super) use exits::{Order, RAW};
pub(super) use indirect::extend;

const STATUS: u32 = F::CF | F::PF | F::AF | F::ZF | F::SF | F::OF;

// Only count definitely overwritten flags. In particular, a shift by CL,
// an empty REP, or a branch with an unexamined arm cannot kill an input.
fn killed(nodes: &[Node]) -> u32 {
    let mut dead = 0;
    for node in nodes.iter().filter(|n| !n.skip) {
        let i = &node.inst;
        if node.may_fault
            || i.flow_control() != Flow::Next
            || i.is_string_instruction()
            || i.rflags_read() & !dead != 0
        {
            break;
        }
        match i.mnemonic() {
            M::Add
            | M::Sub
            | M::Cmp
            | M::Test
            | M::Xor
            | M::And
            | M::Or
            | M::Neg
            | M::Inc
            | M::Dec
            | M::Stc
            | M::Clc => dead |= i.rflags_modified(),
            M::Mov | M::Movzx | M::Movsx | M::Movsxd | M::Lea | M::Not | M::Nop => (),
            _ => break,
        }
        if dead & STATUS == STATUS {
            break;
        }
    }
    dead
}

// Incoming GPR values that no path can observe before a full overwrite.
// Query the rewritten operands because copy propagation can change a use.
fn unused_inputs(nodes: &[Node]) -> u16 {
    let mut factory = InstructionInfoFactory::new();
    let mut seen = 0;
    let mut dead = 0;
    for n in nodes.iter().filter(|n| !n.skip) {
        let i = &n.inst;
        if n.may_fault || i.flow_control() != Flow::Next || i.is_string_instruction() {
            break;
        }
        let info = factory.info(i);
        for reg in info.used_registers() {
            let r = reg.register();
            if r.is_gpr() && (reg.access() != OpAccess::Write || r.size() < 4) {
                seen |= 1 << r.full_register().number();
            }
        }
        for reg in info.used_registers() {
            let r = reg.register();
            if r.is_gpr() && r.size() >= 4 && reg.access() == OpAccess::Write {
                dead |= !seen & (1 << r.full_register().number());
            }
        }
    }
    dead
}

pub(super) struct Plan {
    backedge: Option<backedge::Loop>,
    diamond: Option<diamond::Loop>,
    pending: Option<Instruction>,
    base: stack::Base,
}

impl Plan {
    pub(super) fn new<B: AsRef<[u8]>>(
        region: &mut Region,
        fetch: &mut impl FnMut(u64) -> Option<B>,
        unbounded: bool,
        metered: bool,
    ) -> Self {
        let plan = Self {
            backedge: if unbounded && memory::in_vm() {
                backedge::Loop::find(region)
            } else {
                None
            },
            diamond: diamond::Loop::find(region, fetch, unbounded),
            pending: None,
            base: stack::Base::default(),
        };
        if !metered {
            exits::plan(&mut region.nodes);
        }
        plan
    }

    pub(super) fn select(&mut self, e: &mut Emit, nodes: &[Node]) -> bool {
        if let Some(backedge) = &self.backedge {
            e.ip = nodes[e.count].inst.ip();
            if backedge.select(e, nodes) {
                return true;
            }
        }
        let rest = &nodes[e.count..];
        if rest.len() > 1 && rest[0].inst.flow_control() == Flow::IndirectBranch {
            indirect::enter(e, &rest[0].inst, rest[1].inst.ip(), self.pending.take());
            e.count += 1;
            return true;
        }
        if !e.metered() && rest[0].inst.is_jcc_short_or_near() {
            exits::leave(e, nodes);
            e.count += 1;
            return true;
        }
        // link::build reserves the last dispatch slot for a baseline
        // retry if two distinct direct exits are present. No earlier
        // transfer has spent that slot. Mixed code stops at the first
        // transfer, and publish_once bypasses this prologue in tests.
        let reserved = !e.unbounded
            && !e.coarse
            && !super::counts_steps()
            && rest[0].inst.is_jcc_short_or_near()
            && nodes[..e.count]
                .iter()
                .all(|n| n.inst.flow_control() == Flow::Next)
            && rest[1..].iter().any(|n| {
                !n.skip && n.inst.is_jcc_short_or_near() && n.inst.ip() != rest[0].inst.ip()
            });
        if let Some(i) = self.pending.take() {
            let defer = e.metered()
                && self
                    .diamond
                    .as_mut()
                    .is_some_and(|d| d.defer(nodes, e.count));
            branch(e, i, rest, reserved, defer);
            e.count += 1;
            return true;
        }
        if reserved && memory::in_vm() {
            e.ip = rest[0].inst.ip();
            e.transfer(&rest[0].inst, rest[0].taken);
            e.add_const(30, 30, -1, true);
            e.count += 1;
            return true;
        }
        if let Some(d) = &mut self.diamond {
            if e.count == 0 {
                d.prepare(e, nodes);
            }
            if d.at == e.count {
                d.emit(e);
                // The fast edge has already branched to the header. Only
                // interrupt and budget exits reach this TEST, so compute
                // its flags once instead of emitting another lazy recipe.
                return false;
            }
        }
        if self.base.select(e, rest) {
            #[cfg(test)]
            e.steps(1);
            e.count += 1;
            return true;
        }
        if e.count != 0
            && !nodes[e.count - 1].skip
            && int::bounded_shift(e, &nodes[e.count - 1].inst, &rest[0].inst, rest[0].live)
        {
            e.ip = rest[0].inst.ip();
            #[cfg(test)]
            e.steps(1);
            e.count += 1;
            return true;
        }
        let field = super::fuse::field(e, rest);
        if field != 0 {
            #[cfg(test)]
            e.steps(field as u32);
            e.count += field;
            return true;
        }
        if super::fuse::in_place(e, rest) {
            #[cfg(test)]
            e.steps(2);
            e.count += 2;
            return true;
        }
        if super::fuse::scaled_field(e, rest) {
            #[cfg(test)]
            e.steps(5);
            e.count += 5;
            return true;
        }
        if super::fuse::induction(e, rest) {
            #[cfg(test)]
            e.steps(4);
            e.count += 4;
            return true;
        }
        let n = stack::pairs(e, rest);
        if n != 0 {
            #[cfg(test)]
            e.steps(n as u32);
            e.count += n;
            return true;
        }
        let [producer, jump, successor @ ..] = rest else {
            return false;
        };
        let i = &producer.inst;
        let j = &jump.inst;
        if j.flow_control() == Flow::IndirectBranch
            && !successor.is_empty()
            && indirect::supports(i)
            && !producer.may_fault
            && killed(successor) & i.rflags_modified() == i.rflags_modified()
        {
            self.pending = Some(*i);
            e.ip = i.ip();
            #[cfg(test)]
            e.steps(1);
            e.count += 1;
            return true;
        }
        if !e.metered()
            || !matches!(i.mnemonic(), M::Cmp | M::Test | M::Inc | M::Dec)
            || producer.may_fault
            || jump.skip
            || !j.is_jcc_short_or_near()
            || (matches!(i.mnemonic(), M::Inc | M::Dec)
                && !matches!(j.condition_code(), C::e | C::ne))
            || !i.op0_register().is_gpr()
            || i.op0_kind() != OpKind::Register
            || i.op1_kind() == OpKind::Memory
            || (matches!(i.mnemonic(), M::Inc | M::Dec) && i.op0_register().size() < 4)
            || killed(successor) & i.rflags_modified() != i.rflags_modified()
        {
            return false;
        }
        self.pending = Some(*i);
        e.ip = i.ip();
        #[cfg(test)]
        e.steps(1);
        e.count += 1;
        true
    }
}

fn patch(e: &mut Emit, at: usize) {
    e.words[at] |= ((e.words.len() - at) as u32) << 5;
}

// The hot branch only needs its predicate. A side exit, including the last slot in
// a slice, replays the original operation for the other flags. INC/DEC
// use non-setting ADD/SUB and CBZ so replay still sees the incoming carry.
fn branch(e: &mut Emit, i: Instruction, rest: &[Node], reserved: bool, defer: bool) {
    let j = &rest[0];
    e.ip = j.inst.ip();
    #[cfg(test)]
    e.steps(1);
    let r = i.op0_register();
    let d = gpr(r);
    let wide = r.is_gpr64();
    let condition = j.inst.condition_code();
    let predicate = |e: &mut Emit| e.cond(condition).unwrap() ^ u32::from(!j.taken);
    let zero = matches!(condition, C::e | C::ne);
    let nz = u32::from((condition == C::ne) == j.taken);
    let inc = matches!(i.mnemonic(), M::Inc | M::Dec);
    let test = i.mnemonic() == M::Test;
    let op = if inc {
        e.add_const(d, d, if i.mnemonic() == M::Inc { 1 } else { -1 }, wide);
        0x34000000 | u32::from(wide) << 31 | nz << 24 | d
    } else if test
        && zero
        && let Ok(mask) = i.try_immediate(1)
        && (mask & (u64::MAX >> (64 - 8 * r.size()))).is_power_of_two()
    {
        let bit = mask.trailing_zeros()
            + if matches!(r, R::AH | R::BH | R::CH | R::DH) {
                8
            } else {
                0
            };
        0x36000000 | nz << 24 | (bit & 32) << 26 | (bit & 31) << 19 | d
    } else if zero
        && r.size() >= 4
        && ((test && i.op1_register() == r) || (!test && i.try_immediate(1).ok() == Some(0)))
    {
        0x34000000 | u32::from(wide) << 31 | nz << 24 | d
    } else {
        int::emit(e, &i, j.inst.rflags_read());
        0x54000000 | predicate(e)
    };
    let check = e.metered() && !reserved;
    if check {
        e.emit(0xb400005e); // cbz x30,replay
    }
    let hot = e.words.len();
    e.emit(op);
    if inc {
        e.add_const(d, d, if i.mnemonic() == M::Inc { -1 } else { 1 }, wide);
    }
    if !check && zero && nz == 1 && !inc {
        // The only side exit is equality. TEST or equal operands of CMP
        // yield zero with PF set and AF clear. A register or bit branch
        // left NZCV untouched, whereas B.NE already observed the compare.
        e.mov(29, 31);
        if test || op & 0xff000000 != 0x54000000 {
            e.emit(0x6b1f03ff); // cmp wzr,wzr
        }
    } else {
        int::emit(e, &i, i.rflags_modified());
    }
    let side = if j.taken {
        j.inst.next_ip()
    } else {
        j.inst.near_branch_target()
    };
    if check {
        let cc = if matches!(condition, C::p | C::np) {
            // Parity evaluation uses TST and would overwrite the recovered
            // NZCV. Branch on bit zero of the folded byte instead.
            e.parity();
            e.emit(0x36000050 | u32::from((condition == C::p) == j.taken) << 24);
            None
        } else {
            Some(predicate(e))
        };
        e.exit(ExitKind::Direct(rest[1].inst.ip()), cc);
    }
    e.exit(ExitKind::Direct(side), None);
    patch(e, hot);
    if e.metered() && !defer {
        e.add_const(30, 30, -1, true);
    }
}

#[cfg(test)]
pub(super) const CASES: &[&[u8]] = &[
    b"\xc1\xc0\x07\x31\xc8",
    b"\xb8\xab\xcd\xef\x01\x35\x12\x34\x56\x78",
    b"\x89\xc2\x83\xe2\x03\xc1\xe2\x04",
    b"\x0f\xb6\xd0\xc1\xe2\x0a",
    b"\x39\xc8\x74\x02\x31\xd2\x83\xc3\x0f",
    b"\x39\xc8\x7c\x02\x31\xd2\x83\xc3\x0f",
    b"\x39\xc8\x76\x02\x31\xd2\x83\xc3\x0f",
    b"\x39\xc8\x7a\x02\x31\xd2\x83\xc3\x0f",
    b"\xa8\x04\x75\x02\x01\xda\x85\xc9",
    b"\xff\xc0\x75\x02\x29\xd3\x01\xca",
    b"\xff\xc9\x74\x02\x11\xd3\x31\xca",
    b"\x8d\x50\x0a\x83\xc2\x06\x85\xc9",
    b"\x89\xc2\xff\xca\x0f\x9a\xc4",
    b"\x89\xc2\xff\xc8\x01\xca\xff\xca\x83\xfa\x01",
    b"\x89\xc2\xff\xc0\x01\xc2\xff\xc2\x83\xfa\x01",
];

#[cfg(test)]
mod tests;
