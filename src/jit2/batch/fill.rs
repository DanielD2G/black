//! A counted loop of contiguous stores of the same XMM. Pair stores and
//! amortize the back edge. Keep all architectural state until the last
//! store succeeds, just like the conversion batches.
use super::*;

pub(super) struct Fill {
    pointer: Instruction,
    countdown: Instruction,
    source: R,
    bytes: u32,
}

impl Fill {
    pub(super) fn new(nodes: &[Instruction]) -> Option<Self> {
        let first = nodes.first()?;
        let base = first.memory_base();
        let source = first.op1_register();
        if !base.is_gpr64() || base == R::RSP || !source.is_xmm() || source.number() >= 16 {
            return None;
        }
        let (mut pointer, mut countdown) = (None, None);
        let mut moved = [0; 16];
        let mut bytes = 0;
        for i in nodes {
            if i.op0_kind() == OpKind::Memory {
                if !matches!(
                    i.mnemonic(),
                    M::Movaps | M::Movapd | M::Movdqa | M::Movups | M::Movupd | M::Movdqu
                ) || i.op1_register() != source
                    || i.memory_base() != base
                    || array(i, &moved)?.offset != i64::from(bytes)
                {
                    return None;
                }
                bytes += 16;
            } else {
                let (r, delta) = update(i)?;
                if r == base && i.mnemonic() == M::Add && pointer.is_none() {
                    pointer = Some(*i);
                    moved[number(base)] = delta;
                } else if r.full_register() != base
                    && r.full_register() != R::RSP
                    && pointer.is_some()
                    && countdown.is_none()
                    && matches!(i.mnemonic(), M::Dec | M::Sub)
                    && delta == -1
                {
                    countdown = Some(*i);
                } else {
                    return None;
                }
            }
        }
        if !matches!(bytes, 16 | 32 | 64 | 128) || moved[number(base)] != i64::from(bytes) {
            return None;
        }
        Some(Self {
            pointer: pointer?,
            countdown: countdown?,
            source,
            bytes,
        })
    }

    pub(super) fn emit(&self, e: &mut Emit, start: u64) {
        let ptr = gpr(self.pointer.op0_register());
        let counter = self.countdown.op0_register();
        let wide = counter.is_gpr64();
        let n = 512 / self.bytes;
        // Leave the final iteration to the ordinary path. Do not touch NZCV.
        e.emit(0x51000410 | (u32::from(wide) << 31) | gpr(counter) << 5);
        e.emit(0xd340fe10 | n.trailing_zeros() << 16);
        let short = e.words.len();
        e.emit(0xb4000010);
        e.emit(0x8b000360 | ptr << 16 | TO);
        // Only combine naturally aligned stores. Unaligned accesses take
        // the normal path, including the program's fault behavior.
        e.emit(0x92400cd0); // and x16,x6,#15
        let unaligned = e.words.len();
        e.emit(0xb5000010);
        let v = 16 + self.source.number() as u32;
        for pair in 0..16 {
            e.raw_access(0xad000000 | (2 * pair) << 15 | v << 10 | TO << 5 | v);
        }
        e.add_const(ptr, ptr, i64::from(512 - self.bytes), true);
        e.add_const(gpr(counter), gpr(counter), 1 - i64::from(n), wide);
        // Reproduce the final ADD's carry as well as the countdown flags.
        for i in [&self.pointer, &self.countdown] {
            let done = e.select(i, i.rflags_modified(), false);
            debug_assert!(done);
        }
        e.ip = start;
        #[cfg(test)]
        e.steps(n * (self.bytes / 16 + 3));
        e.exit(ExitKind::Direct(start), None);
        patch(e, short);
        patch(e, unaligned);
    }
}
