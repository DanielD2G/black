use super::*;

pub(super) enum Length {
    Implicit,
    Dword,
    Qword,
}

impl Emit {
    // SHRN packs each comparison into four identical bits per byte, or eight per word.
    // This lets CLZ find either end directly, without an x86-style movemask.
    fn string_validity(&mut self, length: Length, word: u32) {
        if matches!(length, Length::Implicit) {
            self.emit(0x4e209802 | (word << 22)); // cmeq v2, v0, #0
            self.emit(0x4e209823 | (word << 22));
            self.words.extend_from_slice(&[
                0x0f0c8442, 0x0f0c8463, // shrn v2/v3.8b, v2/v3.8h, #4
                0x9e660045, 0x9e660066, // fmov x5/x6, d2/d3
                0xd10004a8, 0xd10004c9, 0x8a250105, 0x8a260126, // (zeroes - 1) & !zeroes
            ]);
        } else {
            let wide = u32::from(matches!(length, Length::Qword)) << 31;
            self.emit(0x92800009); // x9 = -1
            for (d, slot) in [(A, 0), (B, 2)] {
                self.get(d, slot);
                self.emit(0x7100001f | wide | (d << 5));
                self.rr(0x5a805400 | wide, d, d, d); // cneg if negative
                // Compare unsigned before shifting, saturating even INT_MIN to a full mask.
                self.emit(0x7100001f | wide | ((16 >> word) << 10) | (d << 5));
                self.lsl(d, d, 2 + word);
                self.rr(0x9ac02000, d, 9, d);
                self.rr(0xda802000, d, 9, d); // csinv d, x9, d, hs
            }
        }
    }

    fn string_membership(&mut self, mode: u8, word: u32, implicit: bool) {
        let ranges = mode & 4 != 0;
        let advance = (1 + u32::from(ranges)) << word;
        // For implicit equal-any a leading NUL cannot match a valid text lane.
        // Seed the accumulator directly so a one-character set never enters the loop.
        let seed = implicit && !ranges;
        if seed {
            self.emit(0x4e000402 | (1 << (16 + word)));
            self.emit(0x6e228c22 | (word << 22));
        } else {
            self.emit(0x4f00e402);
        }
        if seed || ranges {
            self.lsr(8, A, 4 << word); // An incomplete range does not participate.
        } else {
            self.mov(8, A);
        }
        let empty = self.words.len();
        self.emit(0);
        let body = self.words.len();
        let lane = if seed { 3 } else { 1 };
        self.emit(0x4e000403 | (lane << (16 + word)));
        if ranges {
            self.emit(0x4e000404 | (3 << (16 + word)));
            let compare = (if mode & 2 == 0 {
                0x6e203c00
            } else {
                0x4e203c00
            }) | (word << 22);
            self.rr(compare, 3, 1, 3);
            self.rr(compare, 4, 4, 1);
            self.emit(0x4e241c63);
        } else {
            self.emit(0x6e238c23 | (word << 22)); // cmeq v3, v1, v3
        }
        self.emit(0x6e000000 | (advance << 11)); // ext v0, v0, v0, #advance
        self.emit(0x4ea31c42); // orr v2, v2, v3
        self.lsr(8, 8, advance * 4);
        let delta = body.wrapping_sub(self.words.len()) as u32;
        self.emit(0xb5000008 | ((delta & 0x7ffff) << 5));
        self.words[empty] = 0xb4000008 | (((self.words.len() - empty) as u32) << 5);
        self.words
            .extend_from_slice(&[0x0f0c8442, 0x9e660047, 0x8a0600e7]);
    }

    fn string_ordered(&mut self, word: u32) {
        self.emit(0x92800007);
        self.mov(8, A);
        self.mov(9, B);
        self.emit(0x9280000a);
        let empty = self.words.len();
        self.emit(0);
        let body = self.words.len();
        self.emit(0x4e000402 | (1 << (16 + word)));
        self.emit(0x6e228c22 | (word << 22));
        // x9 tracks valid text lanes. Past the physical register boundary (x10),
        // a partial match survives. Inside the register a missing text lane fails.
        self.words
            .extend_from_slice(&[0x0f0c8442, 0x9e66004b, 0x8a09016b, 0xaa2a016b, 0x8a0b00e7]);
        let mismatch = self.words.len();
        self.emit(0);
        self.emit(0x6e000000 | (1 << (11 + word)));
        self.emit(0x6e010021 | (1 << (11 + word)));
        for r in 8..=10 {
            self.lsr(r, r, 4 << word);
        }
        let delta = body.wrapping_sub(self.words.len()) as u32;
        self.emit(0xb5000008 | ((delta & 0x7ffff) << 5));
        self.words[empty] = 0xb4000008 | (((self.words.len() - empty) as u32) << 5);
        self.words[mismatch] = 0xb4000007 | (((self.words.len() - mismatch) as u32) << 5);
    }

    fn string_mask(&mut self, word: u32, expand: bool, vex: bool) {
        self.emit(0x9e6700e2); // fmov d2, x7
        if word == 0 {
            // Interleave low and high nibbles, then sign-extend each to one byte.
            self.words
                .extend_from_slice(&[0x2f0c0443, 0x4e033842, 0x4f0c5442, 0x4f0c0442]);
        }
        if expand {
            if word != 0 {
                self.emit(0x4e023842); // zip1 v2.16b, v2.16b, v2.16b
            }
            self.emit(0x3d803402);
        } else {
            self.imm(8, 0x8040201008040201);
            self.words.extend_from_slice(&[0x4e080d03, 0x4e231c42]);
            if word == 0 {
                self.words.extend_from_slice(&[0x4e22bc42; 3]); // addp into two bytes
            } else {
                self.emit(0x0e31b842); // addv b2, v2.8b
            }
            self.words.extend_from_slice(&[0x0e023c48, 0xa90d7c08]);
        }
        if vex {
            self.emit(0xa90e7c1f);
        }
    }

    pub(super) fn compare_strings(
        &mut self,
        i: &Instruction,
        length: Length,
        index: bool,
    ) -> Result<()> {
        let mode = i.immediate8();
        let word = u32::from(mode & 1);
        self.vload(i, 0, 0, 0, 16)?;
        self.vload(i, 1, 1, 0, 16)?;
        let implicit = matches!(length, Length::Implicit);
        self.string_validity(length, word);
        match mode & 12 {
            0 | 4 => self.string_membership(mode, word, implicit),
            8 => {
                self.emit(0x6e218c02 | (word << 22));
                // Equal-each accepts two invalid lanes but rejects exactly one invalid lane.
                self.words.extend_from_slice(&[
                    0x0f0c8442, 0x9e660047, 0xaa0600a8, 0x8a0600a9, 0x8a0900e7, 0xaa2800e7,
                ]);
            }
            _ => self.string_ordered(word),
        }
        match mode & 0x30 {
            0x10 => self.emit(0xaa2703e7),
            0x30 => self.emit(0xca0600e7),
            _ => {}
        }
        // Pack SF, ZF, inverted CF and bit zero (OF). A parity source of 1 clears PF.
        self.words.extend_from_slice(&[
            0xd37ffca8, 0x93c6fd08, 0x2a2803e8, 0xf10000ff, 0x1a9f17e9, 0x2a080528, 0x53030908,
            0x330400e8, 0xd2800029, 0xa9082408,
        ]);
        if !index {
            self.string_mask(word, mode & 0x40 != 0, i.encoding() == EncodingKind::VEX);
        } else {
            if mode & 0x40 != 0 {
                self.emit(0xdac010e8); // clz x8, x7
                self.imm(9, (16 >> word) - 1);
                self.emit(0x4b480128 | ((2 + word) << 10));
                self.imm(9, 16 >> word);
                self.emit(0x1a891108); // csel w8, w8, w9, ne
            } else {
                self.words.extend_from_slice(&[0xdac000e7, 0xdac010e8]);
                self.lsr(8, 8, 2 + word);
            }
            self.put(1, 8);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::vm;

    #[test]
    fn pcmpistri_highest_match_reads_unaligned_r8_and_sets_flags() {
        let bytes = [0x66, 0x41, 0x0f, 0x3a, 0x63, 0x00, 0x40, 0xc3];
        let mut v = vm(&bytes);
        let p = v.image.gs + 0x401;
        v.cpu.gpr[8] = p;
        v.cpu.ymm[0][0] = u64::from_le_bytes(*b":;\0abcde");
        v.image.put64(p, u64::from_le_bytes(*b":a;bcd;:")).unwrap();
        v.image
            .put64(p + 8, u64::from_le_bytes(*b"abc;d\0::"))
            .unwrap();
        assert_eq!(v.run(), Ok(0));
        assert_eq!(v.cpu.gpr[1], 11);
        assert_eq!(v.cpu.nzcv, 0xd0000000);
        assert_eq!(v.cpu.parity, 1);
        assert_eq!(v.steps, 2);
    }

    #[test]
    fn pcmpistri_implicit_membership_ends_and_condition_codes() {
        for n in 0..=16 {
            let mut v = vm(&[
                0xc4, 0xe3, 0x79, 0x63, 0xc1, 0x40, // vpcmpistri xmm0,xmm1,40h
                0x0f, 0x92, 0xc0, 0x0f, 0x94, 0xc4, // setc al, setz ah
                0x0f, 0x98, 0xc3, 0x0f, 0x90, 0xc7, // sets bl, seto bh
                0x0f, 0x9a, 0xc2, 0x0f, 0x9b, 0xc6, // setp dl, setnp dh
                0xc3,
            ]);
            let mut a = [b'x'; 16];
            let mut b = [b'y'; 16];
            if n < 16 {
                a[n] = 0;
            }
            if n != 0 {
                a[n - 1] = b'!';
                b[n - 1] = b'!';
            }
            for (reg, bytes) in [a, b].into_iter().enumerate() {
                v.cpu.ymm[reg][0] = u64::from_le_bytes(bytes[..8].try_into().unwrap());
                v.cpu.ymm[reg][1] = u64::from_le_bytes(bytes[8..].try_into().unwrap());
            }
            assert_eq!(v.run(), Ok(u64::from(n != 0)));
            assert_eq!(v.cpu.gpr[1], if n == 0 { 16 } else { n as u64 - 1 });
            assert_eq!(v.cpu.gpr[2], 0x100);
            assert_eq!(v.cpu.gpr[3], u64::from(n < 16) | (u64::from(n == 1) << 8));
        }
    }

    #[test]
    fn pcmpistrm_ordered_match_ends_at_register_not_embedded_nul() {
        for text in [0x7878787878787878, 0x0078787878787878] {
            let mut v = vm(&[0x66, 0x0f, 0x3a, 0x62, 0xd8, 0x0c, 0xc3]);
            v.cpu.ymm[3][0] = 0x7978;
            v.cpu.ymm[0] = [0x7878787878787878, text, 7, 8];
            v.run().unwrap();
            let expected = if text >> 56 == 0 { 0 } else { 1 << 15 };
            assert_eq!(v.cpu.ymm[0], [expected, 0, 7, 8]);
        }
    }

    fn reference(a: &[i32], b: &[i32], lanes: usize, mode: u8) -> u32 {
        let mut result = 0;
        for j in 0..lanes {
            let matched = match mode & 12 {
                0 => b.get(j).is_some_and(|x| a.contains(x)),
                4 => b.get(j).is_some_and(|x| {
                    a.as_chunks::<2>()
                        .0
                        .iter()
                        .any(|pair| pair[0] <= *x && *x <= pair[1])
                }),
                8 => a.get(j) == b.get(j),
                _ => a
                    .iter()
                    .take(lanes - j)
                    .enumerate()
                    .all(|(k, x)| b.get(j + k) == Some(x)),
            };
            let invert = mode & 0x30 == 0x10 || (mode & 0x30 == 0x30 && j < b.len());
            result |= u32::from(matched != invert) << j;
        }
        result
    }

    #[test]
    fn pcmpstr_all_controls_and_lengths() {
        let left = [-4, 3, 91, 95, 34, 0, 77, 91, 2, 3, 6, 7, 42, 0, -4, 3];
        let right = [-4, 3, 91, 95, 34, 34, 0, 91, 42, 3, 0, 7, 0, 42, -4, 3];
        for mode in 0..128u8 {
            let bits = if mode & 1 == 0 { 8 } else { 16 };
            let lanes = 128 / bits;
            let pack = |input: [i32; 16]| {
                let mut data = [0u64; 4];
                for (i, x) in input.into_iter().take(lanes).enumerate() {
                    data[i * bits / 64] |= ((x as u64) & ((1 << bits) - 1)) << (i * bits % 64);
                }
                data[2..].fill(u64::MAX);
                data
            };
            let signed = |x: i32| {
                if mode & 2 == 0 {
                    x & ((1 << bits) - 1)
                } else {
                    x
                }
            };
            for (op, wide, vex, memory, rax, rdx, n, m) in [
                (0x63, false, false, false, 0, 0, 5, 6),
                (0x62, false, true, true, 0, 0, 5, 6),
                (0x60, false, false, false, 0x100000002, 0x2fffffffd, 2, 3),
                (0x61, false, true, true, 0x80000000, 0xfffffff9, lanes, 7),
                (
                    0x60,
                    true,
                    true,
                    false,
                    0x100000002,
                    0x2fffffffd,
                    lanes,
                    lanes,
                ),
                (0x61, true, false, true, (-4i64) as u64, 1 << 63, 4, lanes),
                (0x60, true, false, true, 0, 0, 0, 0),
            ] {
                let prefix = match (vex, wide) {
                    (false, false) => vec![0x66, 0x0f, 0x3a],
                    (false, true) => vec![0x66, 0x48, 0x0f, 0x3a],
                    (true, false) => vec![0xc4, 0xe3, 0x79],
                    (true, true) => vec![0xc4, 0xe3, 0xf9],
                };
                // Vm::run clears RCX and RDX at entry. Initialize both in the guest.
                let mut code = vec![0x48, 0x89, 0xf1, 0x48, 0x89, 0xfa];
                code.extend(prefix);
                code.extend([op, if memory { 3 } else { 0xc1 }, mode, 0xc3]);
                let mut v = vm(&code);
                v.cpu.gpr[0] = rax;
                v.cpu.gpr[6] = u64::MAX;
                v.cpu.gpr[7] = rdx;
                v.cpu.ymm[0] = pack(left);
                v.cpu.ymm[1] = pack(right);
                if memory {
                    let p = v.image.base + v.image.main_len as u64 - 16;
                    v.cpu.gpr[3] = p;
                    v.image.put64(p, v.cpu.ymm[1][0]).unwrap();
                    v.image.put64(p + 8, v.cpu.ymm[1][1]).unwrap();
                }
                let mask = reference(&left.map(signed)[..n], &right.map(signed)[..m], lanes, mode);
                let flags = (u64::from(n < lanes) << 31)
                    | (u64::from(m < lanes) << 30)
                    | (u64::from(mask == 0) << 29)
                    | (u64::from(mask & 1) << 28);
                assert_eq!(v.run(), Ok(rax), "{code:x?}");
                assert_eq!(v.steps, 4, "{code:x?}");
                assert_eq!(v.cpu.gpr[2], rdx);
                assert_eq!(v.cpu.ymm[1], pack(right));
                assert_eq!(v.cpu.nzcv, flags, "{code:x?}");
                assert_eq!(v.cpu.parity, 1);
                if op & 1 != 0 {
                    let index = if mask == 0 {
                        lanes as u64
                    } else if mode & 0x40 != 0 {
                        mask.ilog2().into()
                    } else {
                        mask.trailing_zeros().into()
                    };
                    assert_eq!(v.cpu.gpr[1], index, "{code:x?}");
                    assert_eq!(v.cpu.ymm[0], pack(left));
                } else {
                    let mut out = if mode & 0x40 != 0 {
                        pack(std::array::from_fn(|j| -((mask >> j) as i32 & 1)))
                    } else {
                        [u64::from(mask), 0, u64::MAX, u64::MAX]
                    };
                    if vex {
                        out[2..].fill(0);
                    }
                    assert_eq!(v.cpu.ymm[0], out, "{code:x?}");
                    assert_eq!(v.cpu.gpr[1], u64::MAX);
                }
            }
        }
    }

    #[test]
    fn pcmpstr_fault_does_not_commit_partial_state() {
        for op in 0x60..=0x63 {
            let mut v = vm(&[0xb9, 123, 0, 0, 0, 0x66, 0x0f, 0x3a, op, 0x03, 0x40, 0xc3]);
            let p = v.image.base + v.image.main_len as u64 - 15;
            v.cpu.gpr[3] = p;
            v.cpu.ymm[0] = [7; 4];
            v.cpu.nzcv = 0x10000000;
            v.cpu.parity = 22;
            assert!(v.run().unwrap_err().contains("memory access"));
            assert_eq!(v.cpu.fault, p);
            assert_eq!(v.cpu.gpr[1], 123);
            assert_eq!(v.cpu.ymm[0], [7; 4]);
            assert_eq!((v.cpu.nzcv, v.cpu.parity), (0x10000000, 22));
        }
    }
}
