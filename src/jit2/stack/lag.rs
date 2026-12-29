//! Parallel guests get no proof about their stack, so each push, pop and
//! adjustment would move RSP by itself. A run of them uses displacements from
//! where RSP was instead, and moves it once behind the last one. In between
//! RSP is x12 plus `Emit::lag`. Fault sites carry the difference, and nothing
//! that can leave the region may stand there.
use super::super::{
    Emit, Flow, Instruction, M, OpKind, R, gpr, int,
    ir::{Node, Slot, Value},
    order,
    vectors::Bases,
};
use iced_x86::Code;

#[cfg(test)]
thread_local! {
    /// How many runs this thread has compiled.
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    pub(in crate::jit2) static RUNS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// Does not know about RSP, or its operand already counts from x12.
    Plain,
    /// `push_return` stores and moves RSP by itself.
    Call,
    Push,
    Pop,
    /// Adds a constant to RSP, and nothing looks at its flags.
    Adjust(i32),
    /// Gives RSP a value that does not depend on the old one.
    Replace,
}

/// How far RSP is from x12 before each node, and one more for the end.
#[derive(Debug)]
pub(in crate::jit2) struct Plan {
    steps: Vec<(i32, Step)>,
    next: usize,
}

fn is_stack(r: R) -> bool {
    r.full_register() == R::RSP
}

/// A plain [rsp + displacement].
fn slot(i: &Instruction) -> bool {
    i.memory_base() == R::RSP
        && i.memory_index() == R::None
        && !matches!(i.segment_prefix(), R::FS | R::GS)
}

fn registers(i: &Instruction, f: impl Fn(R) -> bool) -> bool {
    (0..i.op_count()).any(|k| i.op_kind(k) == OpKind::Register && f(i.op_register(k)))
}

// Selectors that only compute or access memory. One that leaves the region
// after all makes `emit_region` start again without a plan.
fn stays(i: &Instruction) -> bool {
    i.flow_control() == Flow::Next
        && !i.has_lock_prefix()
        && !i.is_string_instruction()
        && !registers(i, |r| !(r.is_gpr() || r.is_xmm()))
        && (matches!(
            i.mnemonic(),
            M::Mov
                | M::Movzx
                | M::Movsx
                | M::Movsxd
                | M::Lea
                | M::Add
                | M::Sub
                | M::And
                | M::Or
                | M::Xor
                | M::Inc
                | M::Dec
                | M::Neg
                | M::Not
                | M::Cmp
                | M::Test
                | M::Shl
                | M::Shr
                | M::Sar
                | M::Imul
                | M::Cdq
                | M::Cqo
                | M::Cdqe
                | M::Cwde
                | M::Nop
                | M::Movss
                | M::Movsd
                | M::Movaps
                | M::Movups
                | M::Movapd
                | M::Movupd
                | M::Movdqa
                | M::Movdqu
                | M::Movd
                | M::Movq
                | M::Addss
                | M::Addsd
                | M::Subss
                | M::Subsd
                | M::Mulss
                | M::Mulsd
                | M::Divss
                | M::Divsd
                | M::Xorps
                | M::Xorpd
                | M::Pxor
                | M::Cvtsi2ss
                | M::Cvtsi2sd
                | M::Cvtss2sd
                | M::Cvtsd2ss
        ) || i.condition_code() != iced_x86::ConditionCode::None)
}

// What a node does while RSP is `lag` bytes from x12, and the distance behind
// it. None if it needs RSP itself.
fn step(node: &Node, lag: i32) -> Option<(Step, i32)> {
    let i = &node.inst;
    let word = crate::wow::word() as i32;
    let near = |at: i32| (-256..256).contains(&at);
    let to_stack = i.op0_kind() == OpKind::Register && is_stack(i.op0_register());
    // The optimizer can put RSP in place of a register that the uses name.
    let touches = |r: &[Value]| r.iter().any(|v| v.slot == Slot::Gpr(4));
    let uses = touches(&node.uses)
        || touches(&node.defs)
        || registers(i, is_stack)
        || is_stack(i.memory_base())
        || is_stack(i.memory_index());
    // The value of a push, or the target of a call.
    let other = match i.op0_kind() {
        OpKind::Register => i.op0_register().is_gpr() && !to_stack,
        OpKind::Memory => slot(i) || !is_stack(i.memory_base()) && !is_stack(i.memory_index()),
        _ => true,
    };
    match i.mnemonic() {
        M::Push if i.stack_pointer_increment() == -word => {
            return (near(lag - word) && other).then_some((Step::Push, lag - word));
        }
        M::Pop if i.stack_pointer_increment() == word => {
            let other = i.op0_kind() == OpKind::Register && other;
            return (near(lag) && other).then_some((Step::Pop, lag + word));
        }
        // The linker looks for the exact code of a call through a table.
        M::Call if i.memory_index() == R::None => {
            return (lag != 0 && near(lag - word) && other).then_some((Step::Call, 0));
        }
        M::Leave if lag != 0 => return Some((Step::Replace, 0)),
        M::Add | M::Sub | M::Lea | M::Mov
            if to_stack && i.op0_register().size() == word as usize =>
        {
            let by = match i.mnemonic() {
                M::Add if node.live == 0 => i.try_immediate(1).ok().map(|n| n as i64),
                M::Sub if node.live == 0 => {
                    i.try_immediate(1).ok().map(|n| (n as i64).wrapping_neg())
                }
                M::Lea if slot(i) => Some(i.memory_displacement64() as i64),
                _ => None,
            };
            if let Some(by) = by {
                let to = by.checked_add(lag.into())?;
                return (-4095..=4095)
                    .contains(&to)
                    .then_some((Step::Adjust(by as i32), to as i32));
            }
            let fresh = match i.mnemonic() {
                M::Lea => !is_stack(i.memory_base()) && !is_stack(i.memory_index()),
                M::Mov => i.op1_kind() == OpKind::Register && !is_stack(i.op1_register()),
                _ => false,
            };
            return (lag != 0 && fresh).then_some((Step::Replace, 0));
        }
        _ => (),
    }
    if lag == 0 || !stays(i) {
        return None;
    }
    if !uses {
        return Some((Step::Plain, lag));
    }
    // Nor does it change the uses when it takes RSP out of a copy.
    (copies(i) || slot(i) && !registers(i, is_stack)).then_some((Step::Plain, lag))
}

/// `mov r,rsp`
fn copies(i: &Instruction) -> bool {
    let (d, s) = (i.op0_register(), i.op1_register());
    i.mnemonic() == M::Mov
        && i.op0_kind() == OpKind::Register
        && i.op1_kind() == OpKind::Register
        && is_stack(s)
        && !is_stack(d)
        && (d.is_gpr32() || d.is_gpr64())
        && d.size() == s.size()
}

impl Plan {
    /// Leaves the displacements of the operands relative to x12.
    pub(in crate::jit2) fn new(e: &mut Emit, nodes: &mut [Node], off: bool) -> Self {
        let mut steps = vec![];
        if !off && order::displaces() {
            steps.resize(nodes.len() + 1, (0, Step::Plain));
        }
        let mut lag = 0;
        // The first node behind the last one that had to do with RSP.
        let mut last = 0;
        for n in 0..steps.len().saturating_sub(1) {
            if nodes[n].skip {
                steps[n].0 = lag;
                continue;
            }
            let mut found = step(&nodes[n], lag);
            if found.is_none() && lag != 0 {
                steps[last..n].iter_mut().for_each(|s| s.0 = 0);
                lag = 0;
                found = step(&nodes[n], 0);
            }
            let Some((step, to)) = found else {
                last = n + 1;
                continue;
            };
            steps[n] = (lag, step);
            let i = &mut nodes[n].inst;
            if lag != 0 && copies(i) {
                // `lea r,[rsp]` counts from x12 like any other operand, also
                // where a selector takes it together with what follows.
                i.set_code(if i.op0_register().is_gpr64() {
                    Code::Lea_r64_m
                } else {
                    Code::Lea_r32_m
                });
                i.set_op1_register(R::None);
                i.set_op1_kind(OpKind::Memory);
                i.set_memory_base(R::RSP);
            }
            if lag != 0 && slot(i) && !matches!(step, Step::Adjust(_)) {
                let at = i.memory_displacement64().wrapping_add_signed(lag.into());
                i.set_memory_displacement64(at);
                i.set_memory_displ_size(if at == 0 { 0 } else { 8 });
                last = n + 1;
            }
            if step != Step::Plain {
                last = n + 1;
            }
            lag = to;
        }
        if let Some(rest) = steps.get_mut(last..) {
            rest.iter_mut().for_each(|s| s.0 = 0);
        }
        e.lag = 0;
        Self { steps, next: 0 }
    }

    /// Move RSP if the run is over. False if the last selector took nodes
    /// that this plan counted on.
    pub(in crate::jit2) fn settle(&mut self, e: &mut Emit, bases: &mut Bases) -> bool {
        if self.steps.is_empty() {
            return true;
        }
        let taken = &self.steps[self.next.min(e.count)..e.count];
        if taken.iter().any(|s| *s != (e.lag, Step::Plain)) {
            return false;
        }
        self.next = e.count + 1;
        let lag = self.steps[e.count].0;
        if e.lag != lag {
            debug_assert_eq!(lag, 0);
            e.move_stack();
            // Later displacements do not count from the same x12.
            bases.forget();
        }
        true
    }

    /// Emit a node that moves RSP.
    pub(in crate::jit2) fn emit(&mut self, e: &mut Emit, node: &Node) -> bool {
        let Some(&(_, step)) = self.steps.get(e.count) else {
            return false;
        };
        let i = &node.inst;
        let word = crate::wow::word() as i32;
        let (size, bits) = (word.trailing_zeros(), word as u32 * 8);
        match step {
            Step::Plain | Step::Call => return false,
            Step::Push => {
                e.ip = i.ip();
                let s = int::read(e, i, 0, 0);
                let at = e.lag - word;
                if !order::displaced(e, 12, at.into(), size, 0, s) {
                    e.add_const(6, 12, at.into(), true);
                    int::memory(e, 6, bits, s, false);
                }
                e.lag = at;
            }
            Step::Pop => {
                e.ip = i.ip();
                let d = gpr(i.op0_register());
                if !order::displaced(e, 12, e.lag.into(), size, 1, d) {
                    let mut from = 12;
                    if e.lag != 0 {
                        e.add_const(6, 12, e.lag.into(), true);
                        from = 6;
                    }
                    int::memory(e, from, bits, d, true);
                }
                e.lag += word;
            }
            Step::Adjust(by) => e.lag += by,
            Step::Replace => {
                if !e.select(i, node.live, false) {
                    return false;
                }
                e.lag = 0;
            }
        }
        true
    }
}

impl Emit {
    pub(in crate::jit2) fn move_stack(&mut self) {
        #[cfg(test)]
        RUNS.set(RUNS.get() + 1);
        self.add_const(12, 12, self.lag.into(), !crate::wow::enabled());
        self.lag = 0;
    }
}
