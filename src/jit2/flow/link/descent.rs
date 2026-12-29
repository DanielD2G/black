//! Repeat a simple self-call while all stores remain in the host page
//! just written by CALL. An invariant load is repeated in guest order,
//! so even an argument aliasing the evolving stack sees the real bytes.
use super::{Builder, Cpu, Emit, Image, offset_of};
use crate::jit2::{gpr, int, ir};
use iced_x86::{Code, Mnemonic as M, OpKind, Register as R};

pub(super) struct Descent {
    frame: u32,
    saved: u32,
    guard: u32,
    source: Option<u32>,
    body: Vec<u32>,
    replay: Vec<u32>,
}

impl Descent {
    pub(super) fn detect(image: &Image, ip: u64, e: &Emit) -> Option<Self> {
        if !e.unbounded
            || image.mem.on_code_write.is_some()
            || crate::jit2::stats::enabled()
            || !(6..=18).contains(&e.count)
            || e.exits.len() != 2
            || e.return_literal.is_none()
        {
            return None;
        }
        let bytes = image.code(ip).ok()?;
        let region = ir::build(
            ip,
            |p| (p == ip).then(|| bytes[..bytes.len().min(270)].to_vec()),
            |_, _| false,
        );
        let [push, sub, test, je, ops @ .., call] = &region.nodes[..] else {
            return None;
        };
        let saved = push.inst.op0_register();
        let counter = test.inst.op0_register();
        if region.nodes.len() != e.count
            || call.inst.ip() != e.ip
            || call.inst.near_branch_target() != ip
            || push.inst.code() != Code::Push_r64
            || saved == R::RSP
            || sub.inst.mnemonic() != M::Sub
            || sub.inst.op0_register() != R::RSP
            || test.inst.mnemonic() != M::Test
            || test.inst.op1_register() != counter
            || !(counter.is_gpr32() || counter.is_gpr64())
            || counter.full_register() == R::RSP
            || je.inst.mnemonic() != M::Je
            || e.exits[0].ip != je.inst.ip()
            || e.sites.first()?.ip != ip
            || e.sites.last()?.ip != call.inst.ip()
            || !ops
                .iter()
                .any(|n| matches!(n.inst.mnemonic(), M::Add | M::Sub | M::And | M::Xor | M::Or))
        {
            return None;
        }
        let locals = sub.inst.try_immediate(1).ok()?;
        if locals > 240 {
            return None;
        }
        let frame = locals as u32 + 16;
        let mut body = Emit::default();
        let mut replay = Emit::default();
        let mut source = None;
        for (k, n) in ops.iter().enumerate() {
            let i = &n.inst;
            let dst = i.op0_register();
            if !(dst.is_gpr32() || dst.is_gpr64())
                || i.rflags_read() != 0
                || n.uses
                    .iter()
                    .chain(&n.defs)
                    .any(|v| matches!(v.slot, ir::Slot::Gpr(4) | ir::Slot::Xmm(_)))
            {
                return None;
            }
            if n.may_fault {
                // Exactly one original MOV from an unchanged address. The
                // first ordinary iteration already succeeded on this VA.
                let base = i.memory_base();
                let disp = i.memory_displacement64() as i64;
                if k != 0
                    || i.mnemonic() != M::Mov
                    || i.op1_kind() != OpKind::Memory
                    || !base.is_gpr64()
                    || i.memory_index() != R::None
                    || !(-256..256).contains(&disp)
                    || matches!(i.segment_prefix(), R::FS | R::GS)
                    || e.sites.get(1)?.ip != i.ip()
                    || ops.iter().any(|op| {
                        op.defs
                            .iter()
                            .any(|d| d.slot == ir::Slot::Gpr(base.number() as u8))
                    })
                {
                    return None;
                }
                source = Some(gpr(base));
                body.emit(
                    0xb8400080
                        | u32::from(dst.is_gpr64()) << 30
                        | (disp as u32 & 511) << 12
                        | gpr(dst),
                );
                continue;
            }
            if !matches!(
                i.mnemonic(),
                M::Mov | M::Add | M::Sub | M::And | M::Or | M::Xor | M::Inc | M::Dec
            ) {
                return None;
            }
            let mut live = n.live;
            // The last INC/DEC can be replayed from its result. Only the
            // carry from the preceding operation stays live in the loop.
            if matches!(i.mnemonic(), M::Inc | M::Dec)
                && ops[k + 1..].iter().all(|op| {
                    op.inst.rflags_modified() == 0
                        && !op
                            .defs
                            .iter()
                            .any(|d| d.slot == ir::Slot::Gpr(dst.full_register().number() as u8))
                })
            {
                replay.add_const(
                    gpr(dst),
                    gpr(dst),
                    if i.mnemonic() == M::Inc { -1 } else { 1 },
                    dst.is_gpr64(),
                );
                if !int::emit(&mut replay, i, live) {
                    return None;
                }
                live = 0;
            }
            if !int::emit(&mut body, i, live) {
                return None;
            }
        }
        if e.sites.len() != 2 + usize::from(source.is_some())
            || body.words.iter().any(|w| matches!(w & 31, 4 | 5 | 16 | 17))
        {
            return None;
        }
        // The ordinary prefix charges startup once. Repeated frames are
        // hot even when the linked region came from the startup cache.
        #[cfg(test)]
        {
            let off = (offset_of!(Cpu, steps) as u32 / 8) << 10;
            body.words.extend([
                0xf9400381 | off,
                0x91000021 | (e.count as u32) << 10,
                0xf9000381 | off,
            ]);
        }
        Some(Self {
            frame,
            saved: gpr(saved),
            guard: 0x34000000 | u32::from(counter.is_gpr64()) << 31 | gpr(counter),
            source,
            body: body.words,
            replay: replay.words,
        })
    }

    pub(super) fn emit(self, b: &mut Builder, poll: usize) {
        b.words.extend([
            0xaa0103e5, // mov x5,x1: caller's literal, already stored once
            0x8b0c0370, // add x16,x27,x12
            0x92402e11, // and x17,x16,#4095
        ]);
        if let Some(base) = self.source {
            b.words.push(0x8b000364 | base << 16);
        }
        // Check the initial argument once. Subsequent iterations fold
        // the counter test into the backedge without touching NZCV.
        let first = b.words.len();
        b.words.push(self.guard);
        let head = b.words.len();
        b.words.extend([
            0xb9400381 | (offset_of!(Cpu, interrupt) as u32 / 4) << 10,
            0xd1000231 | self.frame << 10, // sub x17,x17,#frame
            0xb5000001,                    // cbnz x1,slow
            0xb7f80011,                    // tbnz x17,#63,slow
            0xf81f8200 | self.saved,       // stur saved,[x16,#-8]
        ]);
        b.words.extend(self.body);
        b.words.push(0xf8000e05 | (512 - self.frame) << 12); // str x5,[x16,#-frame]!
        let back = head.wrapping_sub(b.words.len()) as u32 & 0x7ffff;
        b.words.push(self.guard | 1 << 24 | back << 5); // CBNZ Wn/Xn,head
        let cold = b.words.len();
        for at in [first, head + 2, head + 3] {
            b.words[at] |= ((cold - at) as u32) << 5;
        }
        b.words.push(0xcb1b020c); // sub x12,x16,x27
        b.words.extend(self.replay);
        b.jump(poll);
    }
}
