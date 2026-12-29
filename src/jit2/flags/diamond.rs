//! If-convert short register-only alternatives at the end of a loop. All
//! speculative results stay in temporaries. A short slice or interrupt runs
//! the ordinary trace with the original inputs and its normal exits.
use super::*;
use crate::jit2::stats;
use crate::wow::Decoder;
use iced_x86::DecoderOptions;

pub(super) struct Loop {
    pub at: usize,
    words: Vec<u32>,
    max_slots: u32,
    factor: Option<u64>,
    header: Option<usize>,
    debit: bool,
}

struct Arm {
    values: [u32; 16],
    written: u16,
    steps: u32,
}

struct Builder<'a, T> {
    fetch: &'a mut T,
    body: Emit,
    next: u32,
    head: u64,
    dead: u16,
    factor: Option<u64>,
}

impl<B: AsRef<[u8]>, T: FnMut(u64) -> Option<B>> Builder<'_, T> {
    fn read(&mut self, ip: u64) -> Option<Instruction> {
        let bytes = (self.fetch)(ip)?;
        let i = Decoder::with_ip(64, bytes.as_ref(), ip, DecoderOptions::NONE).decode();
        (!i.is_invalid()).then_some(i)
    }

    fn temp(&mut self) -> Option<u32> {
        let t = self.next;
        self.next += 1;
        (t < 7).then_some(t)
    }

    // Emit a pure arm. A MOV only renames an input. A temporary can be
    // updated in place as long as no other guest name still references it.
    fn arm(&mut self, mut ip: u64) -> Option<Arm> {
        let mut arm = Arm {
            values: std::array::from_fn(|n| if n < 8 { n as u32 + 8 } else { n as u32 + 11 }),
            written: 0,
            steps: 0,
        };
        for _ in 0..8 {
            if ip == self.head {
                return Some(arm);
            }
            let i = self.read(ip)?;
            arm.steps += 1;
            if i.is_jmp_short_or_near() {
                return (i.near_branch_target() == self.head).then_some(arm);
            }
            ip = i.next_ip();
            let dst = i.op0_register();
            let src = i.op1_register();
            if i.op0_kind() != OpKind::Register
                || !dst.is_gpr32()
                || dst == R::ESP
                || i.has_lock_prefix()
            {
                return None;
            }
            let index = dst.number();
            arm.written |= 1 << index;
            let reg = (i.op1_kind() == OpKind::Register && src.is_gpr32())
                .then(|| arm.values[src.number()]);
            if i.mnemonic() == M::Mov {
                arm.values[index] = reg?;
                continue;
            }
            let a = arm.values[index];
            let d = if a < 7 && arm.values.iter().filter(|&&v| v == a).count() == 1 {
                a
            } else {
                self.temp()?
            };
            let word = match i.mnemonic() {
                M::Add | M::Sub | M::And | M::Or | M::Xor => {
                    let opcode = match i.mnemonic() {
                        M::Add => 0x0b000000,
                        M::Sub => 0x4b000000,
                        M::And => 0x0a000000,
                        M::Or => 0x2a000000,
                        _ => 0x4a000000,
                    };
                    opcode | reg? << 16 | a << 5 | d
                }
                M::Rol | M::Ror if i.op1_kind() == OpKind::Immediate8 => {
                    let n = u32::from(i.immediate8());
                    let right = if i.mnemonic() == M::Rol {
                        n.wrapping_neg()
                    } else {
                        n
                    };
                    0x13800000 | a << 16 | (right & 31) << 10 | a << 5 | d
                }
                M::Imul if i.op_count() == 3 => {
                    let factor = i.try_immediate(2).ok()? & 0xffff_ffff;
                    if self.factor.replace(factor).is_some_and(|v| v != factor) {
                        return None;
                    }
                    0x1b067c00 | reg? << 5 | d
                }
                _ => return None,
            };
            // ROR then EOR/ORR/AND has a single shifted-register encoding.
            // Only fold a private rotate in this arm; MOV aliases must keep
            // seeing their own value.
            if matches!(i.mnemonic(), M::Xor | M::Or | M::And)
                && a == d
                && reg != Some(d)
                && let Some(&prev) = self.body.words.last()
                && prev & 0xffe0001f == 0x13800000 | d
            {
                let rotated = (prev >> 5) & 31;
                self.body.words.pop();
                self.body.emit(
                    (word & 0xff00001f) | 3 << 22 | rotated << 16 | (prev & 0x7c00) | reg? << 5,
                );
            } else {
                self.body.emit(word);
            }
            arm.values[index] = d;
        }
        None
    }

    // Require a single live output so committing it cannot destroy an
    // aliased input of another select. Both arms write the same width.
    // A later W write kills an entire old X input, including its top half.
    fn choose(
        &mut self,
        test: &Instruction,
        j: &Instruction,
        yes: Arm,
        no: Arm,
        outer: bool,
        nested: bool,
    ) -> Option<Arm> {
        let reg = test.op0_register();
        let mask = test.try_immediate(1).ok()? & (u64::MAX >> (64 - reg.size() * 8));
        if !mask.is_power_of_two() || matches!(reg, R::AH | R::BH | R::CH | R::DH) {
            return None;
        }
        let bit = mask.trailing_zeros();
        let cc = u32::from(j.condition_code() == C::ne);
        let live = yes.written & !self.dead;
        if live != no.written & !self.dead || live.count_ones() != 1 {
            return None;
        }
        let mut result = Arm {
            values: yes.values,
            written: live,
            steps: 0,
        };
        // TST Wn/Xn,#(1<<bit); CSEL Wd,Wt,Wf,cc
        let wide = reg.is_gpr64();
        self.body.emit(
            if wide { 0xf240001f } else { 0x7200001f }
                | (bit.wrapping_neg() & if wide { 63 } else { 31 }) << 16
                | gpr(reg) << 5,
        );
        for n in 0..16 {
            if live >> n & 1 == 0 {
                continue;
            }
            let d = if outer {
                if n < 8 { n as u32 + 8 } else { n as u32 + 11 }
            } else {
                self.temp()?
            };
            self.body
                .emit(0x1a800000 | no.values[n] << 16 | cc << 12 | yes.values[n] << 5 | d);
            result.values[n] = d;
        }
        // One dispatch per conditional successor and one for loop reentry.
        // The nested test is reached only on the outer fallthrough.
        if outer && !self.body.unbounded {
            if nested {
                self.body.emit(0x9a9d07be | (cc ^ 1) << 12); // cinc x30,x29,cc
            } else {
                self.body.mov(30, 29);
            }
        }
        if crate::jit2::counts_steps() || stats::enabled() {
            // w17 carries the selected path length from an inner choice.
            self.body.imm(16, (yes.steps + 2).into());
            if nested {
                self.body.add_const(17, 17, 2, false);
            } else {
                self.body.imm(17, (no.steps + 2).into());
            }
            self.body.emit(0x1a910211 | cc << 12); // csel w17,w16,w17,cc
        }
        Some(result)
    }

    fn build(&mut self, i: Instruction, outer: bool) -> Option<(Arm, bool)> {
        if i.mnemonic() != M::Test || i.op0_kind() != OpKind::Register || !i.op0_register().is_gpr()
        {
            return None;
        }
        let j = self.read(i.next_ip())?;
        if !j.is_jcc_short_or_near() || !matches!(j.condition_code(), C::e | C::ne) {
            return None;
        }
        let yes = self.arm(j.near_branch_target())?;
        let nested =
            outer && j.next_ip() != self.head && self.read(j.next_ip())?.mnemonic() == M::Test;
        let no = if nested {
            let inner = self.read(j.next_ip())?;
            self.build(inner, false)?.0
        } else {
            self.arm(j.next_ip())?
        };
        Some((self.choose(&i, &j, yes, no, outer, nested)?, nested))
    }
}

impl Loop {
    pub(super) fn find<B: AsRef<[u8]>>(
        region: &Region,
        fetch: &mut impl FnMut(u64) -> Option<B>,
        unbounded: bool,
    ) -> Option<Self> {
        let nodes = &region.nodes;
        let head = nodes.first()?.inst.ip();
        if !memory::in_vm() || region.end != head || killed(nodes) & STATUS != STATUS {
            return None;
        }
        let at = nodes.windows(2).rposition(|w| {
            !w[0].skip && w[0].inst.mnemonic() == M::Test && w[1].inst.is_jcc_short_or_near()
        })?;
        let mut b = Builder {
            fetch,
            body: Emit {
                unbounded,
                ..Default::default()
            },
            next: 0,
            head,
            dead: unused_inputs(nodes),
            factor: None,
        };
        let (_, nested) = b.build(nodes[at].inst, true)?;
        if b.factor.is_some() && b.next > 6 {
            return None;
        }
        let prior = nodes[..at]
            .iter()
            .rev()
            .take_while(|n| n.inst.flow_control() == Flow::Next)
            .count();
        if crate::jit2::counts_steps() {
            let offset = (std::mem::offset_of!(Cpu, steps) as u32 / 8) << 10;
            b.body.emit(0xf9400390 | offset);
            b.body.emit(0x8b110210);
            b.body.emit(0xf9000390 | offset);
        }
        if stats::enabled() {
            b.body.add_const(17, 17, prior as i64, true);
            b.body.emit(0xf94003f0);
            b.body.emit(stats::LOAD ^ 17);
            b.body.emit(0x8b110000);
            b.body.emit(stats::STORE ^ 17);
        }
        Some(Self {
            at,
            words: b.body.words,
            max_slots: if nested { 3 } else { 2 },
            factor: b.factor,
            header: None,
            debit: false,
        })
    }

    // Put one invariant multiply factor before the loop. Checked integer
    // prefixes only use single-destination instructions, so a later x6
    // definition is conservatively recognized from Rd below.
    pub(super) fn prepare(&mut self, e: &mut Emit, nodes: &[Node]) {
        if let Some(factor) = self.factor
            && e.host_stack
            && e.stable_stack == e.words.len()
            && nodes[..self.at].iter().all(|n| {
                matches!(
                    n.inst.mnemonic(),
                    M::Mov
                        | M::Movzx
                        | M::Lea
                        | M::Cmp
                        | M::Test
                        | M::Add
                        | M::Sub
                        | M::And
                        | M::Or
                        | M::Xor
                        | M::Inc
                        | M::Dec
                        | M::Rol
                        | M::Ror
                ) || n.inst.is_jcc_short_or_near()
            })
        {
            e.imm(6, factor);
            self.header = Some(e.words.len());
        }
    }

    // Fold a preceding dispatch debit into the tentative subtraction.
    // No instruction in the gap may fault, read the counter or side-exit.
    pub(super) fn defer(&mut self, nodes: &[Node], jump: usize) -> bool {
        self.debit = jump < self.at
            && nodes[jump + 1..self.at].iter().all(|n| {
                !n.may_fault && matches!(n.inst.mnemonic(), M::Mov | M::Movzx | M::Lea | M::Nop)
            });
        self.debit
    }

    pub(super) fn emit(&self, e: &mut Emit) {
        self.fast(e);
        if self.debit {
            e.add_const(30, 30, -1, true);
        }
    }

    fn fast(&self, e: &mut Emit) {
        if e.stable_stack == 0 || !e.host_stack {
            return;
        }
        // TEST replaces all incoming arithmetic flags. Its slow path
        // recomputes them and the loop header kills them on a fast edge.
        // Reuse x29 for the tentative budget before committing x30.
        if stats::enabled() {
            // Four counter accesses plus path length selection. The test
            // build already selects that length for exact step accounting.
            let counters = if crate::jit2::counts_steps() {
                5
            } else {
                5 + 3 * (self.max_slots as usize - 1)
            };
            stats::instrumentation(counters);
        }
        let guard = e.words.len();
        e.emit(0xb9400390 | (std::mem::offset_of!(Cpu, interrupt) as u32 / 4) << 10);
        e.emit(0x35000010);
        if !e.unbounded {
            e.emit(0xf10003dd | (self.max_slots + u32::from(self.debit)) << 10); // subs x29,x30,#slots
            e.emit(0x54000009); // b.ls slow (keep the last-slot retry)
        }
        if let Some(factor) = self.factor
            && self
                .header
                .is_none_or(|at| e.words[at..guard].iter().any(|w| w & 31 == 6))
        {
            e.imm(6, factor);
        }
        for &word in &self.words {
            e.emit(word);
        }
        let delta = self
            .header
            .unwrap_or(e.stable_stack)
            .wrapping_sub(e.words.len());
        e.emit(0x14000000 | delta as u32 & 0x03ff_ffff);
        patch(e, guard + 1);
        if !e.unbounded {
            patch(e, guard + 3);
        }
    }
}
