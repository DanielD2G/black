use super::*;
use std::arch::is_aarch64_feature_detected as detected;

impl Emit {
    pub(super) fn crypto(&mut self, i: &Instruction, size: usize) -> Result<()> {
        let m = i.mnemonic();
        let available = match m {
            M::Pclmulqdq | M::Vpclmulqdq => detected!("pmull"),
            M::Sha1msg1
            | M::Sha1msg2
            | M::Sha1nexte
            | M::Sha1rnds4
            | M::Sha256msg1
            | M::Sha256msg2
            | M::Sha256rnds2 => detected!("sha2"),
            _ => detected!("aes"),
        };
        if !available {
            return Err("unsupported".into());
        }
        let rhs = match m {
            M::Vaesdec | M::Vaesdeclast | M::Vaesenc | M::Vaesenclast | M::Vpclmulqdq => 2,
            _ => 1,
        };
        self.emit_pairs(
            i,
            size,
            rhs,
            i.encoding() == EncodingKind::Legacy,
            |e, _| e.crypto_lane(m, i.immediate8()),
        )
    }

    fn crypto_lane(&mut self, m: M, imm: u8) -> u32 {
        match m {
            M::Aesdec
            | M::Vaesdec
            | M::Aesdeclast
            | M::Vaesdeclast
            | M::Aesenc
            | M::Vaesenc
            | M::Aesenclast
            | M::Vaesenclast => {
                // AESE/AESD XOR before substitution. AES-NI applies the key last.
                self.emit(0x4f00e402);
                self.emit(
                    if matches!(m, M::Aesenc | M::Vaesenc | M::Aesenclast | M::Vaesenclast) {
                        0x4e284840
                    } else {
                        0x4e285840
                    },
                );
                match m {
                    M::Aesenc | M::Vaesenc => self.emit(0x4e286800),
                    M::Aesdec | M::Vaesdec => self.emit(0x4e287800),
                    _ => {}
                }
                self.emit(0x6e211c00);
            }
            M::Aesimc | M::Vaesimc => self.emit(0x4e287820),
            M::Aeskeygenassist | M::Vaeskeygenassist => {
                self.words.extend_from_slice(&[0x4f00e402, 0x4e284841]);
                // Undo ShiftRows while selecting the second and fourth substituted words.
                self.imm(A, u64::from_le_bytes([4, 1, 14, 11, 1, 14, 11, 4]));
                self.imm(B, u64::from_le_bytes([12, 9, 6, 3, 9, 6, 3, 12]));
                self.words
                    .extend_from_slice(&[0x9e6700a2, 0x4e181cc2, 0x4e020020]);
                if imm != 0 {
                    self.imm(A, u64::from(imm) << 32);
                    self.words.extend_from_slice(&[0x4e080ca2, 0x6e221c00]);
                }
            }
            M::Pclmulqdq | M::Vpclmulqdq => {
                match imm & 0x11 {
                    1 => self.emit(0x6e004000),
                    16 => self.emit(0x6e014021),
                    _ => {}
                }
                self.emit(if imm & 0x11 == 0x11 {
                    0x4ee1e000
                } else {
                    0x0ee1e000
                });
            }
            M::Sha1msg1 => self.words.extend_from_slice(&[0x6e004022, 0x6e221c00]),
            M::Sha1nexte => self
                .words
                .extend_from_slice(&[0x4e1c0400, 0x5e280800, 0x6e002000, 0x4ea18400]),
            M::Sha1msg2 | M::Sha1rnds4 => {
                // SHA-1 state and message words are reversed between x86 and ARM.
                self.words
                    .extend_from_slice(&[0x4ea00800, 0x6e004000, 0x4ea00821, 0x6e014021]);
                if m == M::Sha1msg2 {
                    self.emit(0x5e281820);
                } else {
                    let (k, op) = match imm & 3 {
                        0 => (0x5a827999, 0x5e010040),
                        1 => (0x6ed9eba1, 0x5e011040),
                        2 => (0x8f1bbcdc, 0x5e012040),
                        _ => (0xca62c1d6, 0x5e011040),
                    };
                    self.imm(A, k);
                    self.words
                        .extend_from_slice(&[0x4e040ca3, 0x4ea38421, 0x4f00e402, op]);
                }
                self.words.extend_from_slice(&[0x4ea00800, 0x6e004000]);
            }
            M::Sha256msg1 => self.emit(0x5e282820),
            M::Sha256msg2 => {
                self.words.extend_from_slice(&[
                    0x4e1c0402, 0x4ec17842, 0x6e006000, 0x4f00e403, 0x5e026003,
                ]);
                return 3;
            }
            M::Sha256rnds2 => {
                // ZIP the CDGH and ABEF inputs, then take C,D,G,H after four ARM rounds.
                // Those words contain A,B,E,F after two rounds irrespective of XMM0[127:64].
                self.words.extend_from_slice(&[
                    0x4ec07822, 0x4ec03823, 0x4ea00842, 0x4ea00863, 0x3dc03404, 0x4ea21c40,
                    0x5e044060, 0x5e045043, 0x4ec07860, 0x4ea00800,
                ]);
            }
            _ => unreachable!(),
        }
        0
    }
}

#[cfg(test)]
mod tests;
