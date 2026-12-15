use super::*;

impl Emit {
    pub(super) fn sse4a(&mut self, i: &Instruction) -> Result<()> {
        let dst = reg(i.op0_register())? * 2;
        let insert = i.mnemonic() == M::Insertq;
        self.get(A, dst);
        if insert {
            self.get(B, reg(i.op1_register())? * 2);
        }
        if i.op_count() > 2 {
            let shift = u32::from(i.immediate8_2nd() & 63);
            let len = u32::from(i.immediate8() & 63);
            let width = if len == 0 { 64 } else { len }.min(64 - shift);
            self.emit(if insert {
                0xb34000c5 | (((64 - shift) & 63) << 16) | ((width - 1) << 10)
            } else {
                0xd34000a5 | (shift << 16) | ((shift + width - 1) << 10)
            });
        } else {
            self.get(8, reg(i.op1_register())? * 2 + u32::from(insert));
            // LSRV masks the count to six bits. A zero field length selects all 64 bits.
            self.words
                .extend_from_slice(&[0xcb0803e9, 0x9280000a, 0x9ac9254a, 0xd348fd08]);
            if insert {
                self.words.extend_from_slice(&[
                    0x9ac8214a, 0x9ac820c6, 0x8a2a00a5, 0x8a0a00c6, 0xaa0600a5,
                ]);
            } else {
                self.words.extend_from_slice(&[0x9ac824a5, 0x8a0a00a5]);
            }
        }
        self.put(dst, A);
        self.put(dst + 1, 31);
        Ok(())
    }
}

#[test]
fn bitfields_use_six_bit_selectors_and_read_before_writing() {
    use crate::tests::vm;
    for (length, shift) in [
        (0, 0),
        (1, 63),
        (63, 1),
        (17, 29),
        (0xc7, 0xf9),
        (0xff, 0xff),
        (64, 67),
    ] {
        let selector = 0xc53575c1abfc0000 | u64::from(shift) << 8 | u64::from(length);
        let len = length & 63;
        let offset = shift & 63;
        let mask = if len == 0 {
            u64::MAX
        } else {
            (1u64 << len) - 1
        };
        let a = 0x4b9673a185f1f077u64;
        let b = 0x8add5dc47635c041u64;
        for (prefix, insert) in [(0x66, false), (0xf2, true)] {
            for (immediate, alias) in [(true, false), (false, false), (false, true)] {
                let dst = if alias && !insert { selector } else { a };
                let src = if alias { dst } else { b };
                let mut op = vec![
                    prefix,
                    0x0f,
                    if immediate { 0x78 } else { 0x79 },
                    if alias || immediate && !insert {
                        0xc0
                    } else {
                        0xc1
                    },
                ];
                if immediate {
                    op.extend([length, shift]);
                }
                op.push(0xc3);
                let mut v = vm(&op);
                v.cpu.ymm[0] = [dst, selector, 5, 6];
                let other = [if insert { src } else { selector }, selector, 7, 8];
                v.cpu.ymm[1] = other;
                v.run().unwrap();
                let expected = if insert {
                    (dst & !(mask << offset)) | ((src & mask) << offset)
                } else {
                    (dst >> offset) & mask
                };
                assert_eq!(v.cpu.ymm[0], [expected, 0, 5, 6], "{op:x?}");
                assert_eq!(v.cpu.ymm[1], other);
            }
        }
    }
}

#[test]
fn streaming_scalar_stores_preserve_registers_and_neighboring_bytes() {
    for (prefix, width) in [(0xf3, 4), (0xf2, 8)] {
        let mut v = crate::tests::vm(&[prefix, 0x0f, 0x2b, 0x04, 0x1f, 0xc3]);
        let addr = v.image.gs + 0x403;
        v.cpu.gpr[7] = addr - 3;
        v.cpu.gpr[3] = 3;
        let data = [0x8877665544332211, 1, 2, 3];
        v.cpu.ymm[0] = data;
        let p = v.image.offset(addr - 1, 10).unwrap();
        v.image.mem[p..p + 10].fill(0x55);
        v.run().unwrap();
        let mut expected = [0x55; 10];
        expected[1..=width].copy_from_slice(&data[0].to_le_bytes()[..width]);
        assert_eq!(&v.image.mem[p..p + 10], &expected);
        assert_eq!(v.cpu.ymm[0], data);
        v.cpu.gpr[7] = 0;
        assert!(v.run().unwrap_err().contains("memory access"));
    }
}
