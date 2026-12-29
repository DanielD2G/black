//! If the continuation overwrites flags before observing them, choose
//! among tiny, pure integer arms with CSEL and execute that prefix once.
use super::{Emit, Image, ir};
use crate::jit2::{fuse, gpr, int};
use iced_x86::{FlowControl, Mnemonic as M};

fn pure(node: &ir::Node) -> bool {
    let i = &node.inst;
    !node.may_fault
        && i.flow_control() == FlowControl::Next
        && i.rflags_read() == 0
        && !i.is_string_instruction()
        && node
            .uses
            .iter()
            .chain(&node.defs)
            .all(|v| !matches!(v.slot, ir::Slot::Mem | ir::Slot::Gpr(4) | ir::Slot::Xmm(_)))
        && matches!(
            i.mnemonic(),
            M::Mov
                | M::Lea
                | M::Add
                | M::Sub
                | M::Not
                | M::And
                | M::Or
                | M::Xor
                | M::Shr
                | M::Shl
                | M::Sar
                | M::Rol
                | M::Ror
                | M::Imul
        )
        && (i.op0_register().is_gpr32() || i.op0_register().is_gpr64())
        && (i.mnemonic() != M::Imul || i.op_count() >= 2)
}

fn region(ip: u64, bytes: &[u8]) -> ir::Region {
    ir::build(ip, |p| (p == ip).then(|| bytes.to_vec()), |_, _| false)
}

pub(super) fn plan(
    image: &Image,
    ret: u64,
    code: &mut Vec<(u64, Vec<u8>)>,
) -> Option<(Vec<u32>, u64)> {
    if code.len() > 4 {
        return None;
    }
    let bytes = image.code(ret).ok()?;
    let tail = region(ret, &bytes[..bytes.len().min(60)]);
    let mut suffix = Emit::default();
    let mut end = None;
    for node in tail.nodes.iter().take(4) {
        if !pure(node) {
            return None;
        }
        let i = &node.inst;
        let kill = matches!(i.mnemonic(), M::Add | M::Sub | M::And | M::Or | M::Xor);
        if !int::emit(&mut suffix, i, if kill { i.rflags_modified() } else { 0 }) {
            return None;
        }
        if kill {
            end = Some(i.next_ip());
            break;
        }
    }
    let end = end?;
    let mut arms = Vec::new();
    let mut outputs = Vec::new();
    for (ip, bytes) in code.iter() {
        let mut arm = region(*ip, bytes);
        arm.nodes.pop()?; // validated RET
        for n in &mut arm.nodes {
            if !pure(n) {
                return None;
            }
            let reg = gpr(n.inst.op0_register());
            if !outputs.contains(&reg) {
                outputs.push(reg);
            }
            n.live = 0;
        }
        arms.push(arm.nodes);
    }
    if outputs.is_empty() || outputs.len() > 2 {
        return None;
    }
    let mut e = Emit::default();
    e.mov(16, 1); // checked slot
    for (j, &r) in outputs.iter().enumerate() {
        e.mov(4 + j as u32, r);
    }
    for (k, arm) in arms.iter().enumerate() {
        if k != 0 {
            for (j, &r) in outputs.iter().enumerate() {
                e.mov(r, 4 + j as u32);
            }
        }
        let start = e.words.len();
        let mut rest = arm.as_slice();
        while let Some((op, tail)) = rest.split_first() {
            if fuse::shifted(&mut e, rest) {
                rest = &rest[3..];
            } else if int::moved(&mut e, rest) {
                rest = &rest[2..];
            } else if op.inst.mnemonic() == M::Lea
                && op.inst.op0_register().is_gpr32()
                && op.inst.memory_base().is_gpr()
                && op.inst.memory_index() == iced_x86::Register::None
            {
                // Truncation to 32 bits allows a temporary in w0 instead
                // of borrowing x6 and x17 for a full-width guest address.
                e.imm(0, op.inst.memory_displacement64() & 0xffff_ffff);
                e.emit(0x0b000000 | gpr(op.inst.memory_base()) << 5 | gpr(op.inst.op0_register()));
                rest = tail;
            } else if int::emit(&mut e, &op.inst, 0) {
                rest = tail;
            } else {
                return None;
            }
        }
        // The accepted scalar instructions have a single Rd. A scratch
        // definition may not destroy saved inputs, the slot, or the result.
        if e.words[start..]
            .iter()
            .any(|w| matches!(w & 31, 4..=7 | 16 | 17 | 29))
        {
            return None;
        }
        #[cfg(test)]
        e.imm(3, arm.len() as u64 + 1);
        if k != 0 {
            e.emit(0xf100021f | (k as u32) << 10);
        } // cmp x16,#slot
        let mut select = |dst, src| {
            if k == 0 {
                e.mov(dst, src);
            } else {
                e.emit(0x9a800000 | dst << 16 | src << 5 | dst);
            }
        };
        for (j, &r) in outputs.iter().enumerate() {
            select(6 + j as u32, r);
        }
        #[cfg(test)]
        select(17, 3);
    }
    for (j, &r) in outputs.iter().enumerate() {
        e.mov(r, 6 + j as u32);
    }
    #[cfg(test)]
    {
        let off = (std::mem::offset_of!(crate::native::Cpu, steps) as u32 / 8) << 10;
        let count = tail.nodes.iter().take_while(|n| n.inst.ip() < end).count() as u32;
        e.words.extend([
            0xf9400381 | off,
            0x8b110021,
            0x91000021 | count << 10,
            0xf9000381 | off,
        ]);
    }
    if !e.exits.is_empty() || !e.sites.is_empty() || e.words.len() > 64 {
        return None;
    }
    e.words.extend(suffix.words);
    code.push((ret, bytes.get(..(end - ret) as usize)?.to_vec()));
    Some((e.words, end))
}
