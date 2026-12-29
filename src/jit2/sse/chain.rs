//! Within a register-only run, keep low scalar results in v4..v13.
//! The XMM file retains the high lanes, including through register copies.
//! Merge before a change of width, another consumer, a fault or an exit.
use super::*;
use crate::jit2::ir::{Node, Slot};
use iced_x86::FlowControl;

/// Registers with nothing but zeros above their low 4 or 8 bytes. A scalar
/// result of ARM clears the rest of its register, so there it needs no merge.
#[derive(Clone, Copy, Default, Debug)]
pub(in crate::jit2) struct Zeros {
    four: u32,
    eight: u32,
}

impl Zeros {
    pub(super) fn above(&self, width: u32, r: u32) -> bool {
        (if width == 4 { self.four } else { self.eight }) & 1 << r != 0
    }

    /// Take over what these instructions leave. Nothing enters a region in the
    /// middle, so it holds on every path that gets there.
    pub(in crate::jit2) fn follow(&mut self, nodes: &[Node]) {
        for n in nodes {
            let after = self.after(n);
            for def in &n.defs {
                if let Slot::Xmm(r) = def.slot {
                    self.set(16 + u32::from(r), (false, false));
                }
            }
            if let Some((r, zeros)) = after {
                self.set(r, zeros);
            }
            if !matches!(
                n.inst.flow_control(),
                FlowControl::Next
                    | FlowControl::ConditionalBranch
                    | FlowControl::UnconditionalBranch
            ) || crate::jit2::extended::uses_snapshot(&n.inst)
            {
                *self = Self::default();
            }
        }
    }

    /// `d` got a copy of `s`, ahead of what `follow` finds in the instruction.
    pub(in crate::jit2) fn copied(&mut self, d: u32, s: u32) {
        self.set(d, self.get(s));
    }

    fn get(&self, r: u32) -> (bool, bool) {
        (self.above(4, r), self.above(8, r))
    }

    fn set(&mut self, r: u32, (four, eight): (bool, bool)) {
        self.four = self.four & !(1 << r) | u32::from(four) << r;
        self.eight = self.eight & !(1 << r) | u32::from(eight) << r;
    }

    fn after(&self, n: &Node) -> Option<(u32, (bool, bool))> {
        let i = &n.inst;
        let (a, b) = (i.op0_register(), i.op1_register());
        // A skipped instruction leaves its register as it was.
        if n.skip || !a.is_xmm() || i.encoding() != EncodingKind::Legacy {
            return None;
        }
        let d = xmm(a);
        let load = i.op1_kind() == OpKind::Memory;
        let zeros = match i.mnemonic() {
            M::Xorps | M::Xorpd | M::Pxor if a == b => (true, true),
            M::Movss if load => (true, true),
            M::Movd => (true, true),
            M::Movsd if load => (false, true),
            M::Movq => (false, true),
            M::Movaps | M::Movups | M::Movapd | M::Movupd | M::Movdqa | M::Movdqu if !load => {
                self.get(xmm(b))
            }
            // The rest keeps what it had.
            M::Addss
            | M::Subss
            | M::Mulss
            | M::Divss
            | M::Sqrtss
            | M::Cvtsd2ss
            | M::Cvtsi2ss
            | M::Movss => self.get(d),
            M::Addsd
            | M::Subsd
            | M::Mulsd
            | M::Divsd
            | M::Sqrtsd
            | M::Cvtss2sd
            | M::Cvtsi2sd
            | M::Movsd => (false, self.above(8, d)),
            _ => return None,
        };
        Some((d, zeros))
    }
}

#[derive(Default)]
pub(in crate::jit2) struct Lanes {
    pending: u32,
    width: u32,
}

impl Lanes {
    fn read(&self, r: u32) -> u32 {
        if self.pending & (1 << r) != 0 {
            r - 12
        } else {
            r
        }
    }

    pub(in crate::jit2) fn flush(&mut self, e: &mut Emit) {
        while self.pending != 0 {
            let r = self.pending.trailing_zeros();
            insert(e, self.width, r, 0, r - 12, 0);
            self.pending &= self.pending - 1;
        }
    }

    pub(in crate::jit2) fn select(&mut self, e: &mut Emit, i: &Instruction) -> bool {
        let m = i.mnemonic();
        let a = i.op0_register();
        let b = i.op1_register();
        if !a.is_xmm() || a.number() >= 10 || i.encoding() != EncodingKind::Legacy {
            return false;
        }
        let d = xmm(a);
        let bit = 1 << d;
        if matches!(m, M::Xorps | M::Xorpd | M::Pxor) && a == b {
            self.pending &= !bit;
            e.emit(rr(0x6e201c00, d, d, d));
            return true;
        }
        if matches!(m, M::Cvtsi2ss | M::Cvtsi2sd) && b.is_gpr() && self.pending & bit == 0 {
            return super::emit(e, i, 0);
        }
        if !b.is_xmm() {
            return false;
        }
        let s = xmm(b);
        if matches!(
            m,
            M::Movaps | M::Movups | M::Movdqa | M::Movdqu | M::Movapd | M::Movupd
        ) {
            copy(e, d, s);
            if self.pending & (1 << s) != 0 {
                copy(e, d - 12, s - 12);
                self.pending |= bit;
            } else {
                self.pending &= !bit;
            }
            return true;
        }
        let double = matches!(m, M::Addsd | M::Mulsd | M::Subsd | M::Divsd | M::Sqrtsd);
        let width = if double { 8 } else { 4 };
        if self.width != width {
            self.flush(e);
            self.width = width;
        }
        let src = self.read(s);
        let precision = u32::from(double) << 22;
        let out = d - 12;
        if let Some(op) = float::scalar_op(m) {
            if self.pending & bit == 0 && e.zeros.above(width, d) {
                e.emit(rr(op | precision, d, d, src));
                return true;
            }
            e.emit(rr(op | precision, out, self.read(d), src));
        } else if matches!(m, M::Sqrtss | M::Sqrtsd) {
            float::sqrt(e, out, src, true, double);
        } else {
            return false;
        }
        self.pending |= bit;
        true
    }
}
