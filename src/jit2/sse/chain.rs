//! Within a register-only run, keep low scalar results in v4..v13.
//! The XMM file retains the high lanes, including through register copies.
//! Merge before a change of width, another consumer, a fault or an exit.
use super::*;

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
