use super::*;

pub(super) const ISH: u32 = 0xd5033bbf;
const ISHLD: u32 = 0xd50339bf;

impl Emit {
    // Exclusives and LSE already have their own ordering and retry sequences.
    // Keep all barriers outside fault metadata and out of the monitor window.
    pub(super) fn access(&mut self, word: u32) {
        if !self.tso
            || word & (1 << 26) != 0 && !diagnostic_fences()
            || word & 0x3f000000 == 0x08000000
            || word & 0x3f200c00 == 0x38200000
        {
            self.faulting(word);
            return;
        }
        // Pair, SIMD and ordinary integer transfers encode L at bit 22.
        // Signed integer loads can instead encode it at bit 23.
        let read = word & (1 << 22) != 0 || (word & 0x3e800000 == 0x38800000);
        let full = diagnostic_fences();
        if !read || full {
            self.emit(ISH);
        }
        self.faulting(word);
        if read || full {
            self.emit(if full { ISH } else { ISHLD });
        }
    }

    pub(super) fn indexed(&mut self, opcode: u32) {
        let plain = opcode | (VA << 16) | (JIT_BASE << 5);
        if !self.tso || opcode & 0x3fbfffe0 != 0x38206800 || diagnostic_fences() {
            self.access(plain);
            return;
        }
        let reg = opcode & 31;
        debug_assert_ne!(reg, PTR);
        let size = opcode >> 30;
        let op = if opcode & (1 << 22) == 0 {
            0x089ffc00 // STLR
        } else if std::arch::is_aarch64_feature_detected!("rcpc") {
            0x38bfc000 // LDAPR, allows the x86 store-buffering outcome
        } else {
            0x08dffc00 // LDAR
        };
        // Ordered scalar accesses can fault at an unaligned address. Keep
        // the exact original transfer there, with a barrier and a separate
        // fault PC. Neither path changes NZCV or the faulting guest VA.
        if size != 0 {
            self.emit(0x92400000 | ((size - 1) << 10) | (VA << 5) | PTR);
            self.emit(0xb5000000 | (4 << 5) | PTR); // cbnz x13, unaligned
        }
        self.pointer();
        self.faulting(op | (size << 30) | (PTR << 5) | reg);
        if size != 0 {
            self.emit(0x14000003);
            self.access(plain);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tso_scalar_fault_pcs_track_both_alignment_paths() {
        for size in 0..=3 {
            for read in [true, false] {
                let op = if read { 0x38606805 } else { 0x38206805 } | (size << 30);
                let raw = op | (VA << 16) | (JIT_BASE << 5);
                for mode in 0..=2 {
                    let mut e = Emit {
                        ip: 0x1234,
                        count: 2,
                        tso: mode != 0,
                        ..Default::default()
                    };
                    crate::tso::with_mode(mode, || e.indexed(op));
                    assert!(
                        e.faults
                            .iter()
                            .all(|site| site.ip == 0x1234 && site.completed == 2)
                    );
                    if mode == 1 {
                        assert_eq!(e.faults.len(), if size == 0 { 1 } else { 2 });
                        let ordered = e.words[e.faults[0].word];
                        assert_eq!(ordered >> 30, size);
                        assert_eq!(ordered & 1023, (PTR << 5) | A);
                        let opcode = ordered & 0x3ffffc00;
                        if read {
                            assert!(matches!(opcode, 0x38bfc000 | 0x08dffc00));
                        } else {
                            assert_eq!(opcode, 0x089ffc00);
                        }
                        if size != 0 {
                            assert_eq!(e.words[e.faults[1].word], raw);
                            assert_eq!(
                                e.words[if read { 6 } else { 5 }],
                                if read { ISHLD } else { ISH }
                            );
                        }
                    } else {
                        assert_eq!(e.faults.len(), 1);
                        assert_eq!(e.words[e.faults[0].word], raw);
                        if mode == 2 {
                            assert_eq!(e.words, [ISH, raw, ISH]);
                        } else {
                            assert_eq!(e.words, [raw]);
                        }
                    }
                }
            }
        }
    }
}
