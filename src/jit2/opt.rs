//! Local rewrites along the selected path. Keep a node even when its operation
//! disappears: the guest IP and instruction count still belong to that node.
use super::ir::{Node, Region, Slot};
use iced_x86::{Code, Instruction, Mnemonic as M, OpKind as Op, Register as R};

#[derive(Default)]
struct Facts {
    constants: [Option<u64>; 16],
    // Like the input SSA, zero denotes entry and definition n is node n-1.
    definitions: [usize; 16],
    stack: Option<Stack>,
}

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Reg(R),
    Imm(u64),
}

struct Stack {
    offset: u64,
    bytes: usize,
    value: Source,
    written: bool,
    version: usize,
}

fn wide(r: R) -> bool {
    r.is_gpr32() || r.is_gpr64()
}

fn truncate(r: R, value: u64) -> u64 {
    if r.is_gpr32() {
        value as u32 as u64
    } else {
        value
    }
}

fn zeroing(i: &Instruction) -> bool {
    matches!(i.mnemonic(), M::Sub | M::Xor)
        && i.op1_kind() == Op::Register
        && i.op1_register() == i.op0_register()
}

fn binary(m: M) -> bool {
    matches!(
        m,
        M::Add | M::Sub | M::And | M::Or | M::Xor | M::Cmp | M::Test
    )
}

// A replacement is consumed as IR, never re-encoded. Its length is the length
// of the original instruction, even for a 10-byte MOV r64, imm64.
fn mov(i: &mut Instruction, src: Source) {
    let dst = i.op0_register();
    let mut out = Instruction::default();
    out.set_code_size(i.code_size());
    out.set_len(i.len());
    out.set_next_ip(i.next_ip());
    out.set_op0_register(dst);
    match src {
        Source::Reg(r) => {
            out.set_code(if dst.is_gpr64() {
                Code::Mov_r64_rm64
            } else {
                Code::Mov_r32_rm32
            });
            out.set_op1_register(r);
        }
        Source::Imm(v) if dst.is_gpr64() => {
            out.set_code(Code::Mov_r64_imm64);
            out.set_op1_kind(Op::Immediate64);
            out.set_immediate64(v);
        }
        Source::Imm(v) => {
            out.set_code(Code::Mov_r32_imm32);
            out.set_op1_kind(Op::Immediate32);
            out.set_immediate32(v as u32);
        }
    }
    *i = out;
}

fn immediate(i: &mut Instruction, value: u64) {
    let wide = i.op0_register().is_gpr64();
    if wide && value != value as i32 as u64 {
        return; // ALU immediates sign-extend from 32 bits.
    }
    let (narrow, full) = match i.mnemonic() {
        M::Add => (Code::Add_rm32_imm32, Code::Add_rm64_imm32),
        M::Sub => (Code::Sub_rm32_imm32, Code::Sub_rm64_imm32),
        M::And => (Code::And_rm32_imm32, Code::And_rm64_imm32),
        M::Or => (Code::Or_rm32_imm32, Code::Or_rm64_imm32),
        M::Xor => (Code::Xor_rm32_imm32, Code::Xor_rm64_imm32),
        M::Cmp => (Code::Cmp_rm32_imm32, Code::Cmp_rm64_imm32),
        M::Test => (Code::Test_rm32_imm32, Code::Test_rm64_imm32),
        _ => return,
    };
    i.set_code(if wide { full } else { narrow });
    i.set_op1_kind(if wide {
        Op::Immediate32to64
    } else {
        Op::Immediate32
    });
    i.set_op1_register(R::None);
    i.set_immediate32(value as u32);
}

// A count of zero changes no flag at all, so it stays a shift by CL.
fn shift(i: &mut Instruction, cl: u64) -> bool {
    let (mask, code) = match i.code() {
        Code::Shl_rm32_CL => (31, Code::Shl_rm32_imm8),
        Code::Shr_rm32_CL => (31, Code::Shr_rm32_imm8),
        Code::Sar_rm32_CL => (31, Code::Sar_rm32_imm8),
        Code::Rol_rm32_CL => (31, Code::Rol_rm32_imm8),
        Code::Ror_rm32_CL => (31, Code::Ror_rm32_imm8),
        Code::Shl_rm64_CL => (63, Code::Shl_rm64_imm8),
        Code::Shr_rm64_CL => (63, Code::Shr_rm64_imm8),
        Code::Sar_rm64_CL => (63, Code::Sar_rm64_imm8),
        Code::Rol_rm64_CL => (63, Code::Rol_rm64_imm8),
        Code::Ror_rm64_CL => (63, Code::Ror_rm64_imm8),
        _ => return false,
    };
    let count = cl as u8 & mask;
    if count != 0 {
        i.set_code(code);
        i.set_op1_register(R::None);
        i.set_op1_kind(Op::Immediate8);
        i.set_immediate8(count);
    }
    count != 0
}

impl Facts {
    fn constant(&self, r: R) -> Option<u64> {
        if r == R::None {
            return Some(0);
        }
        if !wide(r) {
            return None;
        }
        self.constants[r.number()].map(|v| truncate(r, v))
    }

    fn result(&self, i: &Instruction) -> Option<u64> {
        let dst = i.op0_register();
        let m = i.mnemonic();
        if m == M::Lea {
            let addr = if i.is_ip_rel_memory_operand() {
                i.ip_rel_memory_address()
            } else {
                let base = i.memory_base();
                let index = i.memory_index();
                let addr = self
                    .constant(base)?
                    .wrapping_add(
                        self.constant(index)?
                            .wrapping_mul(i.memory_index_scale() as u64),
                    )
                    .wrapping_add(i.memory_displacement64());
                truncate(if base == R::None { index } else { base }, addr)
            };
            return Some(truncate(dst, addr));
        }
        if zeroing(i) {
            return Some(0);
        }
        let rhs = || match i.op1_kind() {
            Op::Register => self.constant(i.op1_register()),
            _ => i.try_immediate(1).ok(),
        };
        let lhs = || self.constant(dst);
        let count = || Some(rhs()? as u32 & (dst.size() as u32 * 8 - 1));
        let v = match m {
            M::Mov => rhs()?,
            M::Add => lhs()?.wrapping_add(rhs()?),
            M::Sub => lhs()?.wrapping_sub(rhs()?),
            M::And => lhs()? & rhs()?,
            M::Or => lhs()? | rhs()?,
            M::Xor => lhs()? ^ rhs()?,
            M::Inc => lhs()?.wrapping_add(1),
            M::Dec => lhs()?.wrapping_sub(1),
            M::Neg => lhs()?.wrapping_neg(),
            M::Not => !lhs()?,
            M::Shl => lhs()? << count()?,
            M::Shr => lhs()? >> count()?,
            M::Sar if dst.is_gpr32() => ((lhs()? as i32) >> count()?) as u64,
            M::Sar => ((lhs()? as i64) >> count()?) as u64,
            M::Rol if dst.is_gpr32() => (lhs()? as u32).rotate_left(count()?) as u64,
            M::Rol => lhs()?.rotate_left(count()?),
            M::Ror if dst.is_gpr32() => (lhs()? as u32).rotate_right(count()?) as u64,
            M::Ror => lhs()?.rotate_right(count()?),
            _ => return None,
        };
        Some(truncate(dst, v))
    }

    fn copy(&self, r: R, past: &[Node]) -> R {
        let version = self.definitions[r.number()];
        if version != 0 {
            let def = &past[version - 1].inst;
            let src = def.op1_register();
            if def.mnemonic() == M::Mov
                && def.op1_kind() == Op::Register
                && wide(src)
                && src.size() >= r.size()
                && self.definitions[src.number()] < version
            {
                return if r.is_gpr32() {
                    src.full_register32()
                } else {
                    src
                };
            }
        }
        r
    }

    fn address(&self, i: &mut Instruction, past: &[Node]) {
        let base = i.memory_base();
        let index = i.memory_index();
        if !base.is_gpr64() || !(index == R::None || index.is_gpr64()) {
            return;
        }
        i.set_memory_base(self.copy(base, past));
        if index != R::None {
            let src = self.copy(index, past);
            if src != R::RSP {
                i.set_memory_index(src);
            }
        }
        let version = self.definitions[base.number()];
        if version == 0 {
            return;
        }
        let lea = &past[version - 1].inst;
        let b = lea.memory_base();
        let x = lea.memory_index();
        // A 32-bit LEA wraps before the outer addition. Do not reassociate it.
        if lea.mnemonic() != M::Lea
            || !lea.op0_register().is_gpr64()
            || !b.is_gpr64()
            || self.definitions[b.number()] >= version
            || (x != R::None
                && (index != R::None || !x.is_gpr64() || self.definitions[x.number()] >= version))
        {
            return;
        }
        let disp = i
            .memory_displacement64()
            .wrapping_add(lea.memory_displacement64());
        if disp != disp as i32 as u64 {
            return;
        }
        i.set_memory_base(b);
        if x != R::None {
            i.set_memory_index(x);
            i.set_memory_index_scale(lea.memory_index_scale());
        }
        i.set_memory_displacement64(disp);
        i.set_memory_displ_size(if disp == 0 { 0 } else { 8 });
    }
}

// Only these operations have a single, unconditional full-width register
// result (or just flags), with no implicit reads beyond the explicit operands.
fn pure(i: &Instruction) -> bool {
    if i.op0_kind() != Op::Register || !wide(i.op0_register()) {
        return false;
    }
    if i.op1_kind() == Op::Memory {
        return i.mnemonic() == M::Lea;
    }
    match i.mnemonic() {
        M::Mov => i.op1_kind() != Op::Register || wide(i.op1_register()),
        M::Inc | M::Dec | M::Neg | M::Not | M::Shl | M::Shr | M::Sar | M::Rol | M::Ror => true,
        m => binary(m),
    }
}

impl Facts {
    // Keep just the last exact RSP slot. A prior read never proves writability.
    // Never remove the first store, even when a later store overwrites it: it
    // can fault, or its value can be observed on a side exit.
    fn access(&mut self, node: &mut Node, version: usize) {
        let i = &mut node.inst;
        if crate::tso::mode() != 0 {
            return;
        }
        let prev = self.stack.take();
        if i.mnemonic() != M::Mov
            || i.memory_base() != R::RSP
            || i.memory_index() != R::None
            || i.segment_prefix() != R::None
            || i.has_lock_prefix()
        {
            return;
        }
        let offset = i.memory_displacement64();
        let bytes = i.memory_size().size();
        if !matches!(bytes, 4 | 8) {
            return;
        }
        let prev = prev.filter(|p| {
            p.offset == offset
                && p.bytes == bytes
                && self.definitions[R::RSP.number()] < p.version
                && match p.value {
                    Source::Reg(r) => self.definitions[r.number()] <= p.version,
                    Source::Imm(_) => true,
                }
        });
        if i.op0_kind() == Op::Memory {
            let r = i.op1_register();
            let value = if wide(r) {
                self.constant(r).map_or(Source::Reg(r), Source::Imm)
            } else if let Ok(imm) = i.try_immediate(1) {
                Source::Imm(imm)
            } else {
                return;
            };
            node.skip = prev.is_some_and(|p| p.written && p.value == value);
            self.stack = Some(Stack {
                offset,
                bytes,
                value,
                written: true,
                version,
            });
        } else if i.op1_kind() == Op::Memory && wide(i.op0_register()) {
            if let Some(p) = prev {
                mov(i, p.value);
                node.may_fault = false;
                self.stack = Some(p);
            } else {
                self.stack = Some(Stack {
                    offset,
                    bytes,
                    value: Source::Reg(i.op0_register()),
                    written: false,
                    version,
                });
            }
        }
    }

    /// Returns whether a shift lost its dependence on the earlier flags.
    fn rewrite(&mut self, node: &mut Node, past: &[Node]) -> bool {
        let i = &mut node.inst;
        let m = i.mnemonic();
        let fixed = i.op_count() == 2
            && i.op1_register() == R::CL
            && self.constants[1].is_some_and(|cl| shift(i, cl));
        if (m == M::Lea || m == M::Mov || binary(m))
            && (i.op0_kind() == Op::Memory || i.op1_kind() == Op::Memory)
        {
            self.address(i, past);
        }
        let mut local = pure(i);
        if !local {
            self.access(node, past.len() + 1);
            local = pure(&node.inst);
        }
        let i = &mut node.inst;
        let dst = i.op0_register();
        let mut result = None;
        if local {
            // Preserve zeroing idioms and TEST r,r even when r has a known alias.
            if i.op1_kind() == Op::Register
                && wide(i.op1_register())
                && i.op1_register() != dst
                && (m == M::Mov || binary(m))
            {
                let src = self.copy(i.op1_register(), past);
                i.set_op1_register(src);
                if binary(m)
                    && let Some(v) = self.constant(src)
                {
                    immediate(i, v);
                }
            }
            result = self.result(i);
            if let Some(v) = result
                && node.live == 0
                && (m != M::Mov || i.op1_kind() == Op::Register)
            {
                mov(i, Source::Imm(v));
            }
            if i.mnemonic() == M::Mov && dst.is_gpr64() && i.op1_register() == dst {
                node.skip = true;
            }
        }
        if node.skip {
            return fixed;
        }
        for def in &node.defs {
            if let Slot::Gpr(n) = def.slot {
                let n = n as usize;
                self.definitions[n] = past.len() + 1;
                self.constants[n] = result;
            }
        }
        fixed
    }
}

fn propagate(nodes: &mut [Node]) -> bool {
    let mut facts = Facts::default();
    let mut fixed = false;
    for n in 0..nodes.len() {
        let (past, rest) = nodes.split_at_mut(n);
        if !rest[0].skip {
            fixed |= facts.rewrite(&mut rest[0], past);
        }
    }
    fixed
}

fn bit(r: R) -> u16 {
    if r.is_gpr() {
        1 << r.full_register().number()
    } else {
        0
    }
}

fn eliminate(nodes: &mut [Node]) {
    // A bit means a later write kills the whole register before any read,
    // possible fault or exit. Read the rewritten operands, not the input SSA.
    let mut dead = 0;
    for node in nodes.iter_mut().rev().filter(|n| !n.skip) {
        let i = &node.inst;
        if node.may_fault || !pure(i) {
            dead = 0;
            continue;
        }
        let dst = bit(i.op0_register());
        let m = i.mnemonic();
        let flags_only = matches!(m, M::Cmp | M::Test);
        if node.live == 0 && (flags_only || dead & dst != 0) {
            node.skip = true;
            continue;
        }
        if zeroing(i) {
            dead |= dst;
            continue;
        }
        if matches!(m, M::Mov | M::Lea) {
            dead |= dst;
        } else {
            dead &= !dst;
        }
        dead &= if m == M::Lea {
            !(bit(i.memory_base()) | bit(i.memory_index()))
        } else {
            !bit(i.op1_register())
        };
    }
}

/// Run after selecting the executable prefix. The SSA uses and definitions
/// describe the original instructions. Emission consumes inst, live and skip.
pub(crate) fn optimize(region: &mut Region) {
    if propagate(&mut region.nodes) {
        // Flags that a shift by CL could have kept may be dead now.
        super::ir::analyze(&mut region.nodes);
        propagate(&mut region.nodes);
    }
    eliminate(&mut region.nodes);
    if super::trace::hot() {
        coalesce(&mut region.nodes);
    }
}

// On a promoted trace, eliminate redundant copies of identical XMM values.
// Version zero is different for each input register. Preserve the value
// numbers across faults and side exits: those paths never rejoin this trace.
fn coalesce(nodes: &mut [Node]) {
    let mut values = std::array::from_fn::<_, 32, _>(|i| i);
    for (k, n) in nodes.iter_mut().enumerate().filter(|(_, n)| !n.skip) {
        let i = &n.inst;
        let d = i.op0_register();
        let s = i.op1_register();
        if d.is_xmm()
            && s.is_xmm()
            && i.encoding() == iced_x86::EncodingKind::Legacy
            && matches!(
                i.mnemonic(),
                M::Movaps | M::Movups | M::Movapd | M::Movupd | M::Movdqa | M::Movdqu
            )
        {
            n.skip = values[d.number()] == values[s.number()];
            values[d.number()] = values[s.number()];
        } else {
            for def in &n.defs {
                if let Slot::Xmm(r) = def.slot {
                    // Even a multi-result instruction defines distinct values.
                    values[r as usize] = (k + 1) * 32 + r as usize;
                }
            }
        }
    }
}

pub(super) mod operands;
pub(super) mod pairs;
pub(super) mod range;

#[cfg(test)]
mod tests;
