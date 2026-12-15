use super::*;

impl Emit {
    pub(super) fn vnni(&mut self, i: &Instruction) -> Result<()> {
        let size = i.op0_register().size();
        let acc = reg(i.op0_register())?;
        let saturate = matches!(i.mnemonic(), M::Vpdpbusds | M::Vpdpwssds);
        self.emit_pairs(i, size, 2, false, |e, half| {
            e.emit(0x3dc00002 | ((acc + half) << 10));
            if matches!(i.mnemonic(), M::Vpdpbusd | M::Vpdpbusds) {
                e.dot_bytes(saturate, std::arch::is_aarch64_feature_detected!("i8mm"));
            } else {
                e.words.extend_from_slice(&[0x0e61c003, 0x4e61c004]);
                if saturate {
                    // Two (-32768)^2 products sum to +2^31. Widen before
                    // reduction and saturate only after adding the accumulator.
                    e.words.extend_from_slice(&[
                        0x4ea02863, 0x4ea02884, 0x0ea21063, 0x4ea21084, 0x0ea14862, 0x4ea14882,
                    ]);
                } else {
                    e.words.extend_from_slice(&[0x4ea4bc63, 0x4ea38442]);
                }
            }
            2
        })
    }

    fn dot_bytes(&mut self, saturate: bool, i8mm: bool) {
        if i8mm {
            if !saturate {
                self.emit(0x4e819c02);
                return;
            }
            self.words.extend_from_slice(&[0x4f000403, 0x4e819c03]);
        } else {
            self.words.extend_from_slice(&[
                0x2f08a403, 0x0f08a424, 0x4e649c63, 0x4e602863, 0x6f08a400, 0x4f08a421, 0x4e619c00,
                0x4e602800, 0x4ea0bc63,
            ]);
        }
        self.emit(if saturate { 0x4ea30c42 } else { 0x4ea38442 });
    }
}
