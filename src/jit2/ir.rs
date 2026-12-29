//! A region is a single path. The other arm of each Jcc leaves the region.
use crate::wow::Decoder;
use iced_x86::{
    Code, ConditionCode, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory,
    Mnemonic as M, OpAccess, OpKind, Register,
};

mod values;
use values::Values;

const MAX_NODES: usize = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(crate) enum Slot {
    Gpr(u8),
    Xmm(u8),
    Flag(u8), // bit index in iced_x86::RflagsBits
    Mem,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(crate) struct Value {
    pub slot: Slot,
    /// Zero denotes the entry value. Node i defines version i + 1.
    pub version: u16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Fusion {
    Jcc,
    Setcc,
    Cmov,
}

#[derive(Debug)]
pub(crate) struct Node {
    pub inst: Instruction,
    /// Subset of inst.rflags_modified() required after this instruction.
    pub live: u32,
    /// Flags that a Jcc leaves to the followed path, and to its side exit.
    pub path: u32,
    pub side: u32,
    /// How a Jcc decides, if not on complete flags.
    pub check: super::flags::Check,
    pub taken: bool,
    pub skip: bool,
    pub uses: Values<4>,
    pub defs: Values<8>,
    /// An adjacent consumer of this CMP/TEST. Both instructions remain in the IR.
    pub fusion: Option<Fusion>,
    /// A fault can leave the region with the pre-instruction state.
    pub may_fault: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Region {
    pub nodes: Vec<Node>,
    /// Next IP on the selected path, including the target of a loop backedge.
    pub end: u64,
}

/// Keep terminal calls, returns and indirect transfers for the emitter, but never
/// decode through them. A missing or invalid instruction stays at the next IP.
pub(crate) fn build<B: AsRef<[u8]>>(
    start: u64,
    mut fetch: impl FnMut(u64) -> Option<B>,
    mut hot: impl FnMut(u64, u64) -> bool,
) -> Region {
    let mut region = Region {
        nodes: Vec::new(),
        end: start,
    };
    let mut visited = [0; MAX_NODES];
    let mut factory = InstructionInfoFactory::new();
    let mut versions = Versions::default();
    'fetch: while let Some(bytes) = fetch(region.end) {
        let start_ip = region.end;
        let mut decoder = Decoder::with_ip(64, bytes.as_ref(), start_ip, DecoderOptions::NONE);
        loop {
            let inst = decoder.decode();
            if inst.is_invalid() {
                // An instruction may straddle the end of this fetch window.
                if region.end != start_ip {
                    continue 'fetch;
                }
                break 'fetch;
            }

            let ip = inst.ip();
            let jcc = inst.is_jcc_short_or_near();
            let jump = inst.is_jmp_short_or_near();
            // NaN is rare. Its parity branch tells nothing about the other side.
            let ordered = parity(&inst) && region.nodes.last().is_some_and(|n| compares(&n.inst));
            let taken = if ordered {
                inst.condition_code() == ConditionCode::np
            } else {
                jcc && hot(ip, inst.near_branch_target())
            };
            region.end = if taken || jump {
                inst.near_branch_target()
            } else {
                inst.next_ip()
            };
            let n = region.nodes.len();
            visited[n] = ip;
            region
                .nodes
                .push(versions.rename(inst, taken, (n + 1) as u16, &mut factory));
            resolve(&mut region.nodes);
            if inst.mnemonic() == M::Pause
                || super::service::terminal(&inst)
                || n + 1 == MAX_NODES
                || visited[..=n].contains(&region.end)
                || (inst.flow_control() != FlowControl::Next && !jcc && !jump)
            {
                break 'fetch;
            }
            if taken || jump || !decoder.can_decode() {
                continue 'fetch;
            }
        }
    }
    analyze(&mut region.nodes);
    region
}

/// A CALL through a register that this path loaded with an address has one
/// destination. Imports keep their form: binding one looks for the register.
fn resolve(nodes: &mut [Node]) {
    let Some((call, past)) = nodes.split_last_mut() else {
        return;
    };
    let r = call.inst.op0_register();
    if call.inst.flow_control() != FlowControl::IndirectCall || !(r.is_gpr32() || r.is_gpr64()) {
        return;
    }
    let slot = Slot::Gpr(r.number() as u8);
    let def = call.uses.iter().find(|v| v.slot == slot);
    let Some(i) = def.and_then(|v| Some(&past.get((v.version as usize).checked_sub(1)?)?.inst))
    else {
        return;
    };
    let target = match i.mnemonic() {
        M::Mov if i.op0_register().is_gpr32() => i.try_immediate(1).map(|v| v as u32 as u64),
        M::Mov if i.op0_register().is_gpr64() => i.try_immediate(1),
        M::Lea if i.is_ip_rel_memory_operand() && i.op0_register().is_gpr64() => {
            Ok(i.ip_rel_memory_address())
        }
        _ => return,
    };
    let (end, code) = if crate::wow::enabled() {
        (crate::wow::GATES, Code::Call_rel32_32)
    } else {
        (crate::pe::IMPORTS, Code::Call_rel32_64)
    };
    if let Ok(target) = target
        && target < end
    {
        call.inst.set_code(code);
        call.inst.set_op0_register(Register::None);
        call.inst.set_op0_kind(OpKind::NearBranch64);
        call.inst.set_near_branch64(target);
    }
}

fn parity(i: &Instruction) -> bool {
    i.is_jcc_short_or_near() && matches!(i.condition_code(), ConditionCode::p | ConditionCode::np)
}

// Sets PF if an operand is NaN.
fn compares(i: &Instruction) -> bool {
    matches!(
        i.mnemonic(),
        M::Comiss
            | M::Comisd
            | M::Ucomiss
            | M::Ucomisd
            | M::Fcomi
            | M::Fcomip
            | M::Fucomi
            | M::Fucomip
    )
}

/// An unwatched write can replace even the next instruction. Return to the
/// dispatcher after committing it, including implicit stack/string writes.
pub(super) fn through_store(region: &mut Region) {
    if let Some(index) = region.nodes.iter().position(|n| {
        n.inst.flow_control() != FlowControl::Next || n.defs.iter().any(|v| v.slot == Slot::Mem)
    }) {
        let n = &region.nodes[index];
        region.end = if n.taken || n.inst.is_jmp_short_or_near() {
            n.inst.near_branch_target()
        } else {
            n.inst.next_ip()
        };
        region.nodes.truncate(index + 1);
        analyze(&mut region.nodes);
    }
}

/// Rebuild dependencies after trace extension changes the order of definitions.
pub(super) fn rename(nodes: &mut [Node]) {
    let mut factory = InstructionInfoFactory::new();
    let mut versions = Versions::default();
    for (index, node) in nodes.iter_mut().enumerate() {
        *node = versions.rename(node.inst, node.taken, (index + 1) as u16, &mut factory);
    }
    analyze(nodes);
}

/// Several turns of a loop in a row.
pub(super) fn repeat(nodes: &mut Vec<Node>, turns: usize) {
    let turn: Vec<_> = nodes.iter().map(|n| (n.inst, n.taken)).collect();
    let mut factory = InstructionInfoFactory::new();
    let mut versions = Versions::default();
    nodes.clear();
    for &(inst, taken) in turn.iter().cycle().take(turn.len() * turns) {
        nodes.push(versions.rename(inst, taken, (nodes.len() + 1) as u16, &mut factory));
    }
    analyze(nodes);
}

/// Re-run on the retained prefix if instruction selection shortens the region.
pub(crate) fn analyze(nodes: &mut [Node]) {
    let mut live = u32::MAX;
    let mut next = None;
    for node in nodes.iter_mut().rev() {
        let i = &node.inst;
        node.fusion = if matches!(i.mnemonic(), M::Cmp | M::Test) {
            next
        } else {
            None
        };
        next = consumer(i);
        let modified = i.rflags_modified();
        node.live = live & modified;
        (node.path, node.side) = (live, u32::MAX);
        // A memory fault (even on a flag writer) observes the old flags.
        // The cold edge of a Jcc must also carry the full architectural state.
        if node.may_fault || i.is_jcc_short_or_near() {
            live = u32::MAX;
        } else {
            if !conditional_flags(i) {
                live &= !modified;
            }
            live |= i.rflags_read();
        }
    }
}

fn consumer(i: &Instruction) -> Option<Fusion> {
    if i.is_jcc_short_or_near() {
        Some(Fusion::Jcc)
    } else if i.condition_code() != ConditionCode::None && i.flow_control() == FlowControl::Next {
        match i.op_count() {
            1 => Some(Fusion::Setcc),
            2 if i.op0_register().is_gpr() => Some(Fusion::Cmov),
            _ => None,
        }
    } else {
        None
    }
}

// A masked CL of zero or an empty REP preserves the incoming flags. iced
// already accounts for immediate shifts with a zero effective count.
pub(super) fn conditional_flags(i: &Instruction) -> bool {
    match i.mnemonic() {
        M::Shl | M::Sal | M::Shr | M::Sar | M::Rcl | M::Rcr | M::Rol | M::Ror => {
            i.op1_register() == Register::CL
        }
        M::Shld | M::Shrd => i.op2_register() == Register::CL,
        _ => i.is_string_instruction() && (i.has_rep_prefix() || i.has_repne_prefix()),
    }
}

#[derive(Default)]
struct Versions {
    gpr: [u16; 16],
    xmm: [u16; 32],
    flags: [u16; 32],
    mem: u16,
}

fn writes(access: OpAccess) -> bool {
    matches!(
        access,
        OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite
    )
}

impl Versions {
    fn rename(
        &mut self,
        inst: Instruction,
        taken: bool,
        version: u16,
        factory: &mut InstructionInfoFactory,
    ) -> Node {
        let info = factory.info(&inst);
        let modified = inst.rflags_modified();
        let mut uses = Values::new();
        let mut defs = Values::new();
        for reg in info.used_registers() {
            let r = reg.register();
            let (slot, old) = if r.is_gpr() {
                let n = r.full_register().number();
                (Slot::Gpr(n as u8), self.gpr[n])
            } else if r.is_vector_register() {
                let n = r.number();
                (Slot::Xmm(n as u8), self.xmm[n])
            } else {
                continue;
            };
            // AL/AH/AX and conditional writes merge with the old full register.
            // EAX writes zero-extend and need no such input.
            if reg.access() != OpAccess::Write || r.is_gpr8() || r.is_gpr16() {
                let input = Value { slot, version: old };
                if !uses.contains(&input) {
                    uses.push(input);
                }
            }
            if writes(reg.access()) {
                let output = Value { slot, version };
                if !defs.contains(&output) {
                    defs.push(output);
                }
            }
        }
        // Commit all register writes together so aliases and address registers
        // always read the version from before the instruction.
        for def in &defs {
            match def.slot {
                Slot::Gpr(n) => self.gpr[n as usize] = version,
                Slot::Xmm(n) => self.xmm[n as usize] = version,
                _ => unreachable!(),
            }
        }

        let memory = info.used_memory();
        if !memory.is_empty() {
            // A store replaces only some bytes of the previous memory state.
            uses.push(Value {
                slot: Slot::Mem,
                version: self.mem,
            });
            if memory.iter().any(|m| writes(m.access())) {
                defs.push(Value {
                    slot: Slot::Mem,
                    version,
                });
                self.mem = version;
            }
        }

        let mut read = inst.rflags_read();
        if conditional_flags(&inst) {
            read |= modified;
        }
        let mut flags = read | modified;
        while flags != 0 {
            let n = flags.trailing_zeros();
            let bit = 1 << n;
            let slot = Slot::Flag(n as u8);
            if read & bit != 0 {
                uses.push(Value {
                    slot,
                    version: self.flags[n as usize],
                });
            }
            if modified & bit != 0 {
                defs.push(Value { slot, version });
                self.flags[n as usize] = version;
            }
            flags &= flags - 1;
        }
        Node {
            inst,
            live: 0,
            path: u32::MAX,
            side: u32::MAX,
            check: Default::default(),
            taken,
            skip: false,
            uses,
            defs,
            fusion: None,
            may_fault: !memory.is_empty()
                || super::service::terminal(&inst)
                || inst.mnemonic() == M::Xgetbv
                || inst.op0_register().is_segment_register()
                || inst.op0_register().is_mm()
                || inst.op1_register().is_mm()
                || matches!(
                    inst.mnemonic(),
                    M::Div | M::Idiv | M::Emms | M::Femms | M::Wait
                )
                || (iced_x86::Code::Fadd_m32fp..=iced_x86::Code::Fcomip_st0_sti)
                    .contains(&inst.code()),
        }
    }
}

#[cfg(test)]
mod tests;
