//! Region compiler. The register assignment is shared by every side exit.
pub(crate) mod aot;
mod batch;
mod compiler;
#[cfg(test)]
mod diff;
mod extended;
mod flags;
pub(crate) mod flow;
mod fuse;
pub(crate) mod import;
mod int;
mod ir;
mod memory;
mod opt;
mod order;
pub(crate) mod physical;
#[cfg(test)]
mod real;
mod repeat;
mod schedule;
pub(crate) mod service;
mod sse;
mod stack;
pub(crate) mod stats;
mod trace;
mod vectors;

thread_local! {
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static UNBOUNDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Keep optimized code running across Win32 calls and hot loops once guest
/// threads run in parallel. BLACK_N2_PARALLEL=0 restores the old routing.
pub(crate) fn parallel() -> bool {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var("BLACK_N2_PARALLEL").as_deref() != Ok("0"));
    *ON
}

// Unit tests count guest instructions in the emitted code itself. That keeps
// apart words which ship next to each other, so a test which looks for faults
// between them asks for the shipped code instead.
#[cfg(test)]
thread_local! {
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    pub(super) static SHIPPED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn counts_steps() -> bool {
    #[cfg(test)]
    return !SHIPPED.get();
    #[cfg(not(test))]
    false
}

pub(super) fn unbounded() -> bool {
    UNBOUNDED.get()
}

// Code for concurrent guest threads. The order mode already belongs to every
// compiler job and cache key.
fn coarse() -> bool {
    !unbounded() && crate::tso::mode() != 0 && parallel()
}

pub(super) fn with_unbounded<T>(enabled: bool, f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            UNBOUNDED.set(self.0);
        }
    }
    let _restore = Restore(UNBOUNDED.replace(enabled));
    f()
}

pub(crate) use aot::private_home;

use crate::native::Cpu;
use iced_x86::{
    ConditionCode as C, FlowControl as Flow, Instruction, Mnemonic as M, OpKind, Register as R,
};
use std::mem::offset_of;

use crate::native::FaultSite;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExitKind {
    Direct(u64),
    Call { target: Option<u64>, ret: u64 },
    Return,
    Indirect,
    Bail(u64),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Exit {
    pub word: usize,
    pub kind: ExitKind,
    completed: u64,
    pub ip: u64,
}

#[derive(Clone, Default, Debug)]
pub(crate) struct Emit {
    pub words: Vec<u32>,
    pub sites: Vec<FaultSite>,
    pub exits: Vec<Exit>,
    /// What x87 code holds in registers at some of the sites.
    pub held: Vec<crate::native::faults::Held>,
    /// First word of the slow paths behind the last exit, or zero.
    pub tail: usize,
    /// A side exit is a TBZ, or none may be one.
    near: bool,
    far: bool,
    /// Only x87 code uses vectors, and it needs none of the guest.
    pub x87_only: bool,
    fpu: Box<extended::fpu::Stack>,
    pub ip: u64,
    pub count: usize,
    return_literal: Option<usize>,
    vector_address: Option<u32>,
    vector_source: Option<u32>,
    vector_load: Option<u32>,
    default_rounding: bool,
    finite_operand: bool,
    bounded_conversion: bool,
    broadcast_lane: Option<(u32, u32)>,
    zeros: sse::Zeros,
    x87_opcode: u16,
    startup: bool,
    /// The next access of this instruction may drop its acquire semantics.
    chained: bool,
    unbounded: bool,
    /// Count one slot per poll instead of one per block, see `metered`.
    coarse: bool,
    stack_access: bool,
    /// RSP is this far from x12, see `stack::lag`.
    lag: i32,
    /// Something left the region before RSP was exact.
    late: bool,
    stable_stack: usize,
    packed_limits: bool,
    host_stack: bool,
    recursive_return: bool,
    /// Addresses of its instructions for `flow::check`.
    pub path: Vec<u64>,
}

pub(crate) fn gpr(r: R) -> u32 {
    debug_assert!(r.is_gpr());
    let n = r.full_register().number() as u32;
    n + if n < 8 { 8 } else { 11 }
}

impl Emit {
    fn emit(&mut self, word: u32) {
        // x7 can be borrowed as a relocated stack base up to the first
        // possible temporary definition. A false positive costs one ADD.
        if word & 31 == 7 {
            self.host_stack = false;
        }
        self.words.push(word);
    }

    fn imm(&mut self, d: u32, v: u64) {
        let (op, bits) = if v <= 0xffff {
            (0xd2800000, v)
        } else if v >> 32 == 0 && (v >> 16 == 0xffff || v as u16 == u16::MAX) {
            (0x12800000, u64::from(!(v as u32)))
        } else if !v >> 32 == 0 || v as u32 == u32::MAX {
            (0x92800000, !v)
        } else {
            (0xd2800000, v)
        };
        let shift = bits.trailing_zeros() & 48;
        let half = (bits >> shift) as u16;
        let mut rest = bits ^ (u64::from(half) << shift);
        if rest != 0 {
            let edge = v & !v.rotate_left(1);
            if edge.is_power_of_two() {
                self.emit(
                    0xb24003e0
                        | (edge.trailing_zeros().wrapping_neg() & 63) << 16
                        | (v.count_ones() - 1) << 10
                        | d,
                );
                return;
            }
        }
        self.emit(op | shift << 17 | u32::from(half) << 5 | d);
        while rest != 0 {
            let s = rest.trailing_zeros() & 48;
            self.emit(0xf2800000 | s << 17 | u32::from((v >> s) as u16) << 5 | d);
            rest &= !(0xffffu64 << s);
        }
    }

    fn mov(&mut self, d: u32, s: u32) {
        if d != s {
            self.emit(0xaa0003e0 | s << 16 | d);
        }
    }

    fn add_const(&mut self, d: u32, s: u32, delta: i64, wide: bool) {
        let sf = u32::from(wide) << 31;
        let n = delta.unsigned_abs();
        if n == 0 && wide {
            self.mov(d, s);
        } else if n <= 4095 || (n & 4095 == 0 && n < 1 << 24) {
            let imm = if n <= 4095 {
                n as u32
            } else {
                (n >> 12) as u32 | 1 << 12
            };
            self.emit(sf | 0x11000000 | u32::from(delta < 0) << 30 | imm << 10 | s << 5 | d);
        } else {
            self.imm(17, delta as u64);
            self.emit(sf | 0x0b110000 | s << 5 | d);
        }
    }

    // Calculate the unrelocated VA. Address-size truncation precedes FS/GS.
    fn addr(&mut self, i: &Instruction, d: u32) {
        let (b, x) = (i.memory_base(), i.memory_index());
        let wide = !(b.is_gpr32() || x.is_gpr32());
        let disp = i.memory_displacement64();
        if i.is_ip_rel_memory_operand() || (b == R::None && x == R::None) {
            self.imm(d, disp);
        } else {
            let base = if b == R::None { 31 } else { gpr(b) };
            let delta = if wide {
                disp as i64
            } else {
                disp as i32 as i64
            };
            if x != R::None {
                self.emit(
                    u32::from(wide) << 31
                        | 0x0b000000
                        | gpr(x) << 16
                        | i.memory_index_scale().trailing_zeros() << 10
                        | base << 5
                        | d,
                );
                if delta != 0 {
                    self.add_const(d, d, delta, wide);
                }
            } else {
                self.add_const(d, base, delta, wide);
            }
        }
        if i.mnemonic() != M::Lea && matches!(i.segment_prefix(), R::FS | R::GS) {
            let off = if i.segment_prefix() == R::FS {
                offset_of!(Cpu, fs)
            } else {
                offset_of!(Cpu, gs)
            };
            self.emit(0xf9400391 | (off as u32 / 8) << 10);
            self.emit(0x8b110000 | d << 5 | d);
        }
    }

    fn stack_index(&self, i: &Instruction) -> Option<u32> {
        (self.host_stack
            && self.stack_access
            && i.memory_index().is_gpr64()
            && i.memory_index_scale() == 1
            && i.memory_displacement64() == 0)
            .then(|| gpr(i.memory_index()))
    }

    fn fault(&mut self, word: u32) {
        self.access(word);
    }

    fn access(&mut self, word: u32) {
        order::access(self, word);
    }

    fn raw_access(&mut self, word: u32) {
        if self.fpu.pending() {
            self.held.push((self.words.len(), self.held_state(false)));
        }
        self.sites.push(FaultSite {
            word: self.words.len(),
            ip: self.ip,
            completed: self.count as u64,
            stack: self.lag,
        });
        self.emit(word);
    }

    /// Every block spends its own dispatch slot. Only a deterministic schedule
    /// needs that. Real threads stop on the interrupt word, and their budget
    /// just bounds a flight, so it is enough to count where a cycle must pass:
    /// backward edges, calls and indirect transfers.
    fn metered(&self) -> bool {
        !self.unbounded && !self.coarse && memory::in_vm()
    }

    // Unit tests compare the baseline dispatcher's exact step diagnostics.
    // No guest instruction counter is emitted by the production translator.
    #[cfg(test)]
    fn steps(&mut self, n: u32) {
        if memory::in_vm() && counts_steps() {
            let offset = (offset_of!(Cpu, steps) as u32 / 8) << 10;
            self.emit(0xf9400390 | offset);
            self.emit(0x91000210 | n << 10);
            self.emit(0xf9000390 | offset);
        }
    }

    fn exit(&mut self, kind: ExitKind, cc: Option<u32>) {
        self.exit_on(cc.map_or(0x14000000, |c| 0x54000000 | c), kind, &[]);
    }

    /// Leave on any branch. `late` is what only this exit needs, so it goes out
    /// of the way of the followed path.
    fn exit_on(&mut self, op: u32, kind: ExitKind, late: &[u32]) {
        #[cfg(test)]
        if matches!(
            kind,
            ExitKind::Call { .. } | ExitKind::Return | ExitKind::Indirect
        ) {
            self.steps(1);
        }
        self.late |= self.lag != 0;
        if self.defer(op, kind, late) {
            return;
        }
        self.exits.push(Exit {
            word: self.words.len(),
            kind,
            completed: self.count as u64,
            ip: self.ip,
        });
        self.emit(op);
    }

    fn bail_if(&mut self, cc: u32) {
        self.exit(ExitKind::Bail(self.ip), Some(cc));
    }

    fn parity(&mut self) {
        self.emit(0x4a5d13b0); // eor w16,w29,w29,lsr #4
        self.emit(0x4a500a10);
        self.emit(0x4a500610);
    }

    fn cond(&mut self, c: C) -> Option<u32> {
        Some(match c {
            C::e => 0,
            C::ne => 1,
            C::ae => 2,
            C::b => 3,
            C::s => 4,
            C::ns => 5,
            C::o => 6,
            C::no => 7,
            C::a => 8,
            C::be => 9,
            C::ge => 10,
            C::l => 11,
            C::g => 12,
            C::le => 13,
            C::p | C::np => {
                self.parity();
                self.emit(0x7200021f);
                u32::from(c == C::np)
            }
            _ => return None,
        })
    }

    fn transfer(&mut self, i: &Instruction, taken: bool) -> bool {
        let target = i.near_branch_target();
        let next = i.next_ip();
        #[cfg(test)]
        if matches!(
            i.flow_control(),
            Flow::ConditionalBranch | Flow::UnconditionalBranch
        ) {
            self.steps(1);
        }
        if matches!(
            i.mnemonic(),
            M::Loop | M::Loope | M::Loopne | M::Jrcxz | M::Jecxz
        ) {
            use iced_x86::Code::*;
            let wide = matches!(
                i.code(),
                Loop_rel8_64_RCX | Loope_rel8_64_RCX | Loopne_rel8_64_RCX | Jrcxz_rel8_64
            );
            let zero = matches!(i.mnemonic(), M::Jrcxz | M::Jecxz);
            if !zero {
                self.add_const(9, 9, -1, wide);
            }
            // Skip the side exit without touching the input Z or any other flag.
            self.emit(0x34000049 | u32::from(wide) << 31 | u32::from(zero) << 24);
            self.exit(
                ExitKind::Direct(target),
                match i.mnemonic() {
                    M::Loope => Some(0),
                    M::Loopne => Some(1),
                    _ => None,
                },
            );
            return true;
        }
        if i.is_jcc_short_or_near() {
            let c = i.condition_code();
            let cc = if matches!(c, C::p | C::np) {
                self.parity();
                self.emit(0x36000050 | u32::from((c == C::np) == taken) << 24);
                None
            } else {
                Some(self.cond(c).unwrap() ^ u32::from(taken))
            };
            self.exit(ExitKind::Direct(if taken { next } else { target }), cc);
            return true;
        }
        if i.is_jmp_short_or_near() {
            return true;
        }
        if matches!(
            i.code(),
            iced_x86::Code::Retnq
                | iced_x86::Code::Retnq_imm16
                | iced_x86::Code::Retnd
                | iced_x86::Code::Retnd_imm16
        ) {
            let word = crate::wow::word();
            stack::return_address(self);
            let n = i64::from(word)
                + if i.op_count() == 0 {
                    0
                } else {
                    i.immediate16() as i64
                };
            self.add_const(12, 12, n, true);
            self.exit(ExitKind::Return, None);
            return true;
        }
        if !matches!(i.mnemonic(), M::Call | M::Jmp) {
            return false;
        }
        let dest = match i.op0_kind() {
            OpKind::NearBranch64 => Some(target),
            OpKind::Register if i.op0_register().size() == crate::wow::word() as usize => {
                self.mov(0, gpr(i.op0_register()));
                None
            }
            OpKind::Memory if i.memory_size().size() == crate::wow::word() as usize => {
                self.addr(i, 6);
                let wide = u32::from(!crate::wow::enabled()) << 30;
                self.fault(0xb8666b60 | wide); // x6 retains the guest slot for a watched table
                None
            }
            _ => return false,
        };
        if i.mnemonic() == M::Call {
            // A single PC-relative load replaces up to four dependent MOVs.
            // The linker places the guest continuation after the cold exits.
            self.return_literal = Some(self.words.len());
            self.emit(0x58000001);
            stack::push_return(self, false);
            self.exit(
                ExitKind::Call {
                    target: dest,
                    ret: next,
                },
                None,
            );
        } else {
            self.exit(ExitKind::Indirect, None);
        }
        true
    }

    fn select(&mut self, i: &Instruction, live: u32, taken: bool) -> bool {
        self.ip = i.ip();
        if service::terminal(i) {
            service::emit(self, i);
            return true;
        }
        if i.flow_control() != Flow::Next {
            return self.transfer(i, taken);
        }
        if extended::emit(self, i, live) || i.mnemonic() == M::Nop {
            return true;
        }
        if i.is_string_instruction() {
            return repeat::emit(self, i) || repeat::read(self, i);
        }
        if i.op0_register().is_xmm()
            || i.op1_register().is_xmm()
            || matches!(
                i.mnemonic(),
                M::Cvttss2si | M::Cvttsd2si | M::Cvtss2si | M::Cvtsd2si
            )
        {
            return sse::emit(self, i, live);
        }
        int::emit(self, i, live)
    }
}

#[cfg(test)]
pub(crate) fn compile(
    start: u64,
    fetch: impl FnMut(u64) -> Option<Vec<u8>>,
    hot: impl FnMut(u64, u64) -> bool,
) -> Option<Emit> {
    compile_region(start, fetch, hot, false)
}

fn compile_region<B: AsRef<[u8]>>(
    start: u64,
    mut fetch: impl FnMut(u64) -> Option<B>,
    mut hot: impl FnMut(u64, u64) -> bool,
    mixed: bool,
) -> Option<Emit> {
    let measured = stats::enabled();
    let begin = measured.then(std::time::Instant::now);
    // Select once on the normal path. Only a rejected operation needs a
    // fresh decode, since optimization may have killed a prefix definition
    // that is still observable at the boundary with tier one.
    fn build<B: AsRef<[u8]>>(
        start: u64,
        mixed: bool,
        fetch: &mut impl FnMut(u64) -> Option<B>,
        hot: &mut impl FnMut(u64, u64) -> bool,
    ) -> ir::Region {
        let mut region = ir::build(start, &mut *fetch, &mut *hot);
        if mixed {
            ir::through_store(&mut region);
        } else {
            schedule::loads(&mut region);
            flags::extend(&mut region, &mut *fetch, &mut *hot);
            trace::extend(&mut region, &mut *fetch, &mut *hot);
            extended::fpu::unroll(start, &mut region);
        }
        region
    }
    let region = build(start, mixed, &mut fetch, &mut hot);
    if region.nodes.is_empty() {
        return None;
    }
    let mut plan = Plan::default();
    let mut e = emit_region(start, region, &mut fetch, mixed, &mut plan);
    while e.is_none() && std::mem::take(&mut plan.retry) {
        let region = build(start, mixed, &mut fetch, &mut hot);
        e = emit_region(start, region, &mut fetch, mixed, &mut plan);
    }
    let (e, bytes) = e?;
    if let Some(t) = begin {
        stats::compiled(&e, t.elapsed(), bytes);
    }
    Some(e)
}

/// What an attempt to emit a region found out for the next one.
#[derive(Default)]
struct Plan {
    retry: bool,
    /// An instruction has no selector. Look for it before optimizing.
    preflight: bool,
    /// Something branches between two x87 instructions.
    careful: bool,
    /// Something else than x87 code uses vectors.
    vectors: bool,
    /// RSP has to be exact at every instruction.
    exact: bool,
    /// Exits may be out of reach of TBZ.
    far: bool,
}

/// Words from which a region counts as far. TBZ reaches twice as many, and the
/// linker adds its own ones between a branch and where it goes.
const FAR: usize = 4096;

fn emit_region<B: AsRef<[u8]>>(
    start: u64,
    mut region: ir::Region,
    mut fetch: impl FnMut(u64) -> Option<B>,
    mixed: bool,
    plan: &mut Plan,
) -> Option<(Emit, usize)> {
    let measured = stats::enabled();
    let mut e = Emit {
        // A cached loop may remain linked for the entire flight. Treat
        // closed traces as hot immediately, just like fresh translations.
        startup: stats::is_startup() && region.end != start,
        unbounded: !mixed && unbounded(),
        coarse: !mixed && coarse(),
        far: plan.far,
        ..Default::default()
    };
    // Truncate before optimization. A later unsupported instruction must not
    // make a write in the executable prefix look dead.
    let mut split = false;
    if plan.preflight
        && let Some(n) = region
            .nodes
            .iter()
            .position(|n| !e.select(&n.inst, n.live, n.taken))
    {
        let stop = region.nodes[n].inst;
        if measured {
            stats::cut(stop.code());
        }
        split = n != 0 && region.nodes[n - 1].inst.flow_control() == Flow::Next;
        region.end = stop.ip();
        region.nodes.truncate(n);
        ir::analyze(&mut region.nodes);
    }
    if region.nodes.is_empty() {
        return None;
    }
    e.words.clear();
    e.sites.clear();
    e.exits.clear();
    e.return_literal = None;
    e.fpu.careful = plan.careful;
    opt::optimize(&mut region);
    e.fpu.alone = !plan.vectors && extended::fpu::alone(&region.nodes);
    let local_loop = region.end == start;
    if !mixed {
        batch::emit(&mut e, start, &mut fetch);
    }
    let stack = if mixed {
        0
    } else {
        memory::prove_stack(&mut e, &mut region.nodes)
    };
    if !mixed {
        flags::prune(&mut region, &mut fetch);
    }
    if local_loop
        && region
            .nodes
            .iter()
            .any(|n| matches!(n.inst.mnemonic(), M::Cvttps2dq | M::Cvtps2dq))
        && !region.nodes.iter().any(|n| n.inst.is_string_instruction())
    {
        // Legacy arithmetic uses v0..v3. Reserve v14 and v15 across
        // this loop, with no REP bulk copies to overwrite the constants.
        e.emit(0x4f0665ee); // movi v14.4s,#0xcf,lsl #24 (-2^31 as f32)
        e.emit(0x4f04640f); // movi v15.4s,#0x80,lsl #24 (integer indefinite)
        e.packed_limits = true;
        if e.stable_stack != 0 {
            e.stable_stack = e.words.len();
        }
    }
    let mut bases = vectors::Bases::plan(&mut e, &region);
    let mut flags = flags::Plan::new(&mut region, &mut fetch, e.unbounded, e.metered());
    let mut lag = stack::lag::Plan::new(&mut e, &mut region.nodes, mixed || plan.exact);
    let mut last = 0;
    let mut lanes = sse::Lanes::default();
    let mut full = None;
    let mut seen = 0;
    while e.count < region.nodes.len() && !e.fpu.strays(&e.words) {
        let last_index = e.count;
        e.zeros.follow(&region.nodes[seen..last_index]);
        seen = last_index;
        e.late |= !lag.settle(&mut e, &mut bases);
        if e.late {
            break;
        }
        e.stack_access = stack >> last_index & 1 != 0;
        e.chained = order::chained(&region.nodes[last_index..]);
        let n = &region.nodes[last_index];
        let x87 =
            (iced_x86::Code::Fadd_m32fp..=iced_x86::Code::Fcomip_st0_sti).contains(&n.inst.code());
        let stacked = x87 && extended::fpu::supports(&n.inst);
        if !stacked && !n.skip {
            // The write-back uses the registers that `prepare` sets up.
            let start = e.words.len();
            e.before_other(&region.nodes[last_index..]);
            if e.words.len() != start {
                bases.forget();
            }
        }
        e.vector_address = bases.prepare(&mut e, &mut region.nodes[last_index..]);
        let n = &region.nodes[last_index];
        if x87 {
            let bytes = fetch(n.inst.ip())?;
            let pair = bytes
                .as_ref()
                .get(..n.inst.len())?
                .windows(2)
                .find(|b| matches!(b[0], 0xd8..=0xdf))?;
            e.x87_opcode = u16::from_be_bytes([pair[0] & 7, pair[1]]);
        }
        if stacked {
            if e.fpu.is_full(e.words.len()) {
                // Close to the reach of a TBZ. The state is complete here.
                full = Some(n.inst.ip());
                break;
            }
            lanes.flush(&mut e);
            e.x87(&region.nodes[last_index..]);
            #[cfg(test)]
            e.steps(1);
            e.count += 1;
            continue;
        }
        if fuse::shifted(&mut e, &region.nodes[last_index..]) {
            #[cfg(test)]
            e.steps(3);
            e.count += 3;
            continue;
        }
        if int::moved(&mut e, &region.nodes[last_index..]) {
            #[cfg(test)]
            e.steps(2);
            e.count += 2;
            continue;
        }
        let n = &region.nodes[e.count];
        let flow = n.inst.flow_control();
        // Both GPR fusions above are register-only. Before any other
        // instruction, commit pending lanes unless this run consumes it.
        let scalar = !n.skip && lanes.select(&mut e, &n.inst);
        if scalar {
            e.ip = n.inst.ip();
        } else if !n.skip {
            lanes.flush(&mut e);
        }
        if (measured || e.startup) && (flow != Flow::Next || service::terminal(&n.inst)) {
            let count = e.count + 1 - last;
            stats::count(&mut e, count);
            last = e.count + 1;
        }
        if !n.skip && !scalar && lag.emit(&mut e, n) {
            #[cfg(test)]
            e.steps(1);
            e.count += 1;
            continue;
        }
        if !n.skip && !scalar && flags.select(&mut e, &region.nodes) {
            continue;
        }
        let inlined = trace::inline(&mut e, &region.nodes);
        if !n.skip
            && !scalar
            && !inlined
            && !(n.inst.is_string_instruction() && repeat::fixed(&mut e, &region.nodes))
            && !e.select(&n.inst, n.live, n.taken)
        {
            plan.retry = !plan.preflight;
            plan.preflight = true;
            return None;
        }
        if e.metered()
            && (flow == Flow::ConditionalBranch || inlined)
            && e.count + 1 < region.nodes.len()
        {
            // The untaken side exit above consumes this dispatch slot.
            // Budget the followed block independently even inside a trace.
            e.emit(0xb500005e); // cbnz x30,+8
            e.exit(ExitKind::Direct(region.nodes[e.count + 1].inst.ip()), None);
            e.emit(0xd10007de); // sub x30,x30,#1
        }
        #[cfg(test)]
        if flow == Flow::Next && !n.inst.is_string_instruction() {
            e.steps(1);
        }
        e.count += 1;
    }
    if e.late || e.count == region.nodes.len() && !lag.settle(&mut e, &mut bases) {
        plan.retry = !plan.exact;
        plan.exact = true;
        return None;
    }
    lanes.flush(&mut e);
    if e.fpu.strays(&e.words) {
        plan.retry = !plan.careful;
        plan.careful = true;
        return None;
    }
    e.close_fpu();
    e.x87_only = e.fpu.alone;
    if (measured || e.startup) && last < e.count {
        let count = e.count - last;
        stats::count(&mut e, count);
    }
    if let Some(ip) = full {
        e.exit(ExitKind::Direct(ip), None);
    } else if !service::terminal(&region.nodes.last()?.inst)
        && !matches!(
            region.nodes.last()?.inst.flow_control(),
            Flow::Call | Flow::IndirectCall | Flow::IndirectBranch | Flow::Return
        )
    {
        // An unsupported instruction inside a basic block completes this
        // dispatch slot in tier one, including address-size string operations.
        e.exit(
            if split {
                ExitKind::Bail(region.end)
            } else {
                ExitKind::Direct(region.end)
            },
            None,
        );
    }
    if !e.was_alone() {
        plan.retry = !plan.vectors;
        plan.vectors = true;
        return None;
    }
    let linked = e.finish_fpu();
    if e.near && e.words.len() > FAR {
        plan.retry = true;
        plan.far = true;
        return None;
    }
    if !linked {
        return None;
    }
    if flow::check::enabled() && !mixed {
        e.path = region.nodes[..e.count]
            .iter()
            .map(|n| n.inst.ip())
            .collect();
        for n in 1..e.count {
            // `schedule::loads` swapped a product and a load.
            if e.path[n] == e.path[n - 1] && region.nodes[n].inst.mnemonic() == M::Imul {
                e.path[n] += region.nodes[n].inst.len() as u64;
            }
        }
    }
    let bytes = if measured {
        region.nodes.iter().map(|n| n.inst.len()).sum()
    } else {
        0
    };
    Some((e, bytes))
}

#[cfg(test)]
pub(crate) fn supports(i: &Instruction) -> bool {
    Emit::default().select(i, i.rflags_modified(), false)
}
