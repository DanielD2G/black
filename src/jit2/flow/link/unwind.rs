//! A successful RET establishes readability up to the end of its page.
//! Use that proof for repeated, register-only recursive epilogues. A page
//! crossing or a different return word runs the original, faultable body.
use super::{Builder, Cpu, Emit, Image, branch, offset_of};
use crate::jit2::{fuse, gpr, int, ir};
use iced_x86::{Code, Mnemonic as M, Register as R};

pub(super) struct Unwind {
    frame: u32,
    saved: u32,
    ops: Vec<u32>,
    replay: Vec<u32>,
}

impl Unwind {
    pub(super) fn detect(image: &Image, ip: u64, e: &Emit) -> Option<Self> {
        if !e.unbounded
            || image.mem.on_code_write.is_some()
            || crate::jit2::stats::enabled()
            || !(3..=16).contains(&e.count)
            || e.exits.len() != 1
            || e.sites.len() != 2
        {
            return None;
        }
        // Restrict to the contiguous instructions already watched by the
        // ordinary region, including the POP and RET fault sites.
        let bytes = image.code(ip).ok()?;
        let region = ir::build(
            ip,
            |p| (p == ip).then(|| bytes[..bytes.len().min(240)].to_vec()),
            |_, _| false,
        );
        let [ops @ .., add, pop, ret] = &region.nodes[..] else {
            return None;
        };
        let saved = pop.inst.op0_register();
        if region.nodes.len() != e.count
            || ret.inst.ip() != e.ip
            || ret.inst.code() != Code::Retnq
            || pop.inst.code() != Code::Pop_r64
            || e.sites[0].ip != pop.inst.ip()
            || e.sites[1].ip != ret.inst.ip()
            || saved == R::RSP
            || add.inst.mnemonic() != M::Add
            || add.inst.op0_register() != R::RSP
        {
            return None;
        }
        let locals = add.inst.try_immediate(1).ok()?;
        if locals > 504 || locals % 8 != 0 {
            return None;
        }
        let frame = locals as u32 + 16;
        for n in ops {
            let i = &n.inst;
            let dst = i.op0_register();
            if !matches!(
                i.mnemonic(),
                M::Mov
                    | M::Add
                    | M::Sub
                    | M::And
                    | M::Or
                    | M::Xor
                    | M::Rol
                    | M::Ror
                    | M::Shr
                    | M::Shl
                    | M::Sar
                    | M::Not
            ) || !(dst.is_gpr32() || dst.is_gpr64())
                || n.may_fault
                || i.rflags_read() != 0
                || n.uses
                    .iter()
                    .chain(&n.defs)
                    .any(|v| matches!(v.slot, ir::Slot::Gpr(4) | ir::Slot::Mem | ir::Slot::Xmm(_)))
            {
                return None;
            }
        }
        // ADD RSP overwrites every arithmetic flag. Apply the same shifted
        // operand fusion as the main selector to the validated prefix.
        let mut body = Emit::default();
        let mut rest = ops;
        while let Some((n, tail)) = rest.split_first() {
            if fuse::in_place(&mut body, rest) {
                rest = &rest[2..];
            } else if int::emit(&mut body, &n.inst, 0) {
                rest = tail;
            } else {
                return None;
            }
        }
        // This subset writes only Rd and never has a second result. Keep
        // the tag, saved register, host cursor and byte count live.
        if body.words.iter().any(|w| matches!(w & 31, 5 | 6 | 16 | 17)) {
            return None;
        }
        #[cfg(test)]
        {
            let off = (offset_of!(Cpu, steps) as u32 / 8) << 10;
            body.words.extend([
                0xf9400381 | off,
                0x91000021 | (e.count as u32) << 10,
                0xf9000381 | off,
            ]);
        }
        let mut replay = Emit::default();
        replay.emit(0xcb1b020c); // sub x12,x16,x27
        replay.add_const(12, 12, -i64::from(frame), true);
        if !int::emit(&mut replay, &add.inst, add.inst.rflags_modified()) {
            return None;
        }
        replay.add_const(12, 12, 16, true);
        Some(Self {
            frame,
            saved: gpr(saved),
            ops: body.words,
            replay: replay.words,
        })
    }

    pub(super) fn emit(self, b: &mut Builder, poll: usize) {
        // x0 is the guest tag checked by the first ordinary RET. Count
        // only bytes following that word on the very same 4 KiB page.
        b.words.extend([
            0xaa0003e5, // mov x5,x0
            0x8b0c0370, // add x16,x27,x12
            0xcb1003f1, // neg x17,x16
            0x92402e31, // and x17,x17,#4095
        ]);
        let head = b.words.len();
        // For short epilogues one page check covers a pair. Keep the
        // interrupt check, the full RET tag and the commit per frame: a
        // miss in either half must leave x16 at the next unread frame.
        let batch = if self.ops.len() <= 8 { 2 } else { 1 };
        b.words.push(0xf1000231 | (self.frame * batch) << 10);
        let short = b.words.len();
        b.words.push(0x54000003); // b.lo,replay
        let mut slots = [0; 2];
        let misses = &mut slots[..batch as usize];
        for miss in misses.iter_mut() {
            b.words.extend([
                0xb9400383 | (offset_of!(Cpu, interrupt) as u32 / 4) << 10,
                0xa9400606 | ((self.frame - 16) / 8) << 15, // ldp x6,x1,[x16,#locals]
            ]);
            *miss = b.words.len();
            b.words.extend([
                0x35000003, // cbnz w3,replay
                0xca050021, // eor x1,x1,x5
                0xb5000001, // cbnz x1,replay
            ]);
            b.words.extend(&self.ops);
            b.words.push(0xaa0603e0 | self.saved);
            b.words.push(0x91000210 | self.frame << 10);
        }
        b.jump(head);
        let cold = b.words.len();
        b.words[short] = branch(b.words[short], short * 4, cold * 4).unwrap();
        for &miss in misses.iter() {
            for at in [miss, miss + 2] {
                b.words[at] |= ((cold - at) as u32) << 5;
            }
        }
        // Even an immediate miss follows one successful frame. Rebuild
        // flags from its exact stack ADD before polling or taking a fault.
        b.words.extend(self.replay);
        b.jump(poll);
    }
}
