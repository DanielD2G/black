use super::*;
use std::arch::is_aarch64_feature_detected as detected;

impl Emit {
    pub(super) fn sha512(&mut self, i: &Instruction) -> Result<()> {
        if !detected!("sha3") {
            return Err("unsupported".into());
        }
        let dst = reg(i.op0_register())?;
        self.emit(0xad400400 | dst << 15);
        match i.mnemonic() {
            M::Vsha512msg1 => {
                self.vload(i, 1, 2, 0, 16)?;
                self.words.extend_from_slice(&[0xcec08020, 0xcec08041]);
            }
            M::Vsha512msg2 => {
                self.vload(i, 1, 2, 1, 32)?;
                // SHA512SU1 adds a third operand. The second pair depends on the first.
                self.words
                    .extend_from_slice(&[0x6f00e403, 0xce638840, 0xce638801]);
            }
            M::Vsha512rnds2 => {
                self.emit(0xad400c02 | reg(i.op1_register())? << 15);
                self.vload(i, 2, 4, 0, 16)?;
                // Low to high, x86 supplies HG/DC, FE/BA and WK0/WK1. SHA512H
                // needs FG, DE and G+WK1/H+WK0, and computes the first round high.
                self.words.extend_from_slice(&[
                    0x6e014021, 0x4ec27825, 0x6e184402, 0x4ee48400, 0x6e004000, 0x6e034063,
                    0xce658040, 0x4ee18402, 0xce638420, 0x6e004001, 0x6e024040,
                ]);
            }
            _ => unreachable!(),
        }
        self.emit(0xad000400 | dst << 15);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::detected;
    use crate::tests::vm;

    fn rounds(cdgh: [u64; 4], abef: [u64; 4], wk: [u64; 4]) -> [u64; 4] {
        let [mut h, mut g, mut d, mut c] = cdgh;
        let [mut f, mut e, mut b, mut a] = abef;
        for k in &wk[..2] {
            let big0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
            let big1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
            let choice = (e & f) ^ (!e & g);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let t1 = h.wrapping_add(*k).wrapping_add(big1).wrapping_add(choice);
            let t2 = big0.wrapping_add(majority);
            (e, f, g, h) = (d.wrapping_add(t1), e, f, g);
            (a, b, c, d) = (t1.wrapping_add(t2), a, b, c);
        }
        [f, e, b, a]
    }

    fn messages(op: u8, mut src: [u64; 4], rhs: [u64; 4]) -> [u64; 4] {
        let sigma0 = |x: u64| x.rotate_right(1) ^ x.rotate_right(8) ^ (x >> 7);
        let sigma1 = |x: u64| x.rotate_right(19) ^ x.rotate_right(61) ^ (x >> 6);
        for lane in 0..4 {
            let add = if op == 0xcc {
                sigma0(if lane == 3 { rhs[0] } else { src[lane + 1] })
            } else {
                sigma1(if lane >= 2 {
                    src[lane - 2]
                } else {
                    rhs[lane + 2]
                })
            };
            src[lane] = src[lane].wrapping_add(add);
        }
        src
    }

    fn compare(op: u8, dst: u8, lhs: u8, rhs: u8) {
        if !detected!("sha3") {
            return;
        }
        let vex = 0xe2 ^ ((dst & 8) << 4) ^ ((rhs & 8) << 2);
        let modrm = 0xc0 | (dst & 7) << 3 | (rhs & 7);
        let code = [0xc4, vex, 0x7f ^ (lhs << 3), op, modrm, 0xc3];
        let mut v = vm(&code);
        let mut seed = 0x1f28_049e_ca50_0071u64;
        for phase in 0..34 {
            for word in v.cpu.ymm.as_flattened_mut() {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                *word = match phase {
                    0 => 0,
                    1 => u64::MAX,
                    _ => seed,
                };
            }
            let mut expected = v.cpu.ymm;
            let [dest, left, right] = [dst, lhs, rhs].map(|index| expected[usize::from(index)]);
            expected[usize::from(dst)] = if op == 0xcb {
                rounds(dest, left, right)
            } else {
                messages(op, dest, right)
            };
            v.cpu.set_flags(0x8d5);
            let flags = v.cpu.flags();
            v.run().unwrap();
            assert_eq!(v.cpu.ymm, expected, "{code:x?} phase={phase}");
            assert_eq!(v.cpu.flags(), flags);
        }
    }

    #[test]
    fn two_rounds_preserve_inputs_and_handle_aliases() {
        for (dst, lhs, rhs) in [
            (0, 1, 2),
            (14, 8, 9),
            (15, 15, 4),
            (7, 2, 7),
            (3, 9, 9),
            (15, 15, 15),
        ] {
            compare(0xcb, dst, lhs, rhs);
        }
    }

    #[test]
    fn schedule_uses_adjacent_words_across_halves() {
        for op in [0xcc, 0xcd] {
            for (dst, rhs) in [(0, 1), (1, 0), (2, 2), (15, 8), (11, 11)] {
                compare(op, dst, 0, rhs);
            }
        }
    }
}
