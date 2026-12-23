use super::*;

impl Emit {
    pub(super) fn double_shift(&mut self, i: &Instruction) -> Result<()> {
        let w = width(i, 0)?;
        let bits = w as u32 * 8;
        let left = i.mnemonic() == M::Shld;
        let memory = i.op0_kind() == Op::Memory;
        let sf = if w == 8 { 1 << 31 } else { 0 };
        let mask = if w == 8 { 63 } else { 31 };
        let count = (i.op2_kind() == Op::Immediate8).then(|| u32::from(i.immediate8()) & mask);

        if memory {
            self.load_rmw(i, w)?;
        } else {
            self.get(A, slot(i.op0_register())?);
        }
        let mut skip = None;
        if count.is_none_or(|n| n == 0) {
            self.rr(0x2a000000 | sf, OUT, 31, A);
            if count.is_some() {
                return self.store_rmw(i, w);
            }
            self.get(11, 1);
            self.emit(if w == 8 { 0x1200156b } else { 0x1200116b });
            skip = Some(self.words.len());
            self.emit(0);
        }
        self.get(B, slot(i.op1_register())?);
        if w == 2 {
            // Keep the pair in one W register, including the bit shifted into CF.
            let (hi, lo) = if left { (A, B) } else { (B, A) };
            self.emit(0x53103c00 | hi << 5 | OUT);
            self.emit(0x33003c00 | lo << 5 | OUT);
            if let Some(n) = count {
                let rotate = if left { 32 - n } else { n };
                self.rr(0x13800000 | rotate << 10, OUT, OUT, OUT);
            } else {
                if left {
                    self.rr(0x4b000000, 11, 31, 11);
                }
                self.rr(0x1ac02c00, OUT, OUT, 11);
            }
            if left {
                self.mov(10, OUT);
                self.lsr(OUT, OUT, 16);
            } else {
                self.lsr(10, OUT, 31);
            }
        } else if let Some(n) = count {
            let extr = if w == 8 { 0x93c00000 } else { 0x13800000 };
            if left {
                self.rr(extr | (bits - n) << 10, OUT, A, B);
            } else {
                self.rr(extr | n << 10, OUT, B, A);
            }
        } else {
            let lsl = sf | 0x1ac02000;
            let lsr = sf | 0x1ac02400;
            self.rr(0x4b000000, 8, 31, 11);
            self.rr(if left { lsr } else { lsl }, 9, B, 8);
            self.rr(if left { lsl } else { lsr }, OUT, A, 11);
            self.rr(0x2a000000 | sf, OUT, OUT, 9);
        }

        if memory {
            self.mem(OUT, w, false);
        }
        let flags = self.words.len();
        if w >= 4 {
            if let Some(n) = count {
                self.lsr(10, A, if left { bits - n } else { n - 1 });
            } else {
                if !left {
                    self.emit(0x51000568);
                }
                self.rr(0x1ac02400 | sf, 10, A, 8);
            }
        }
        self.parity_pair(OUT, OUT);
        if w == 2 {
            self.lsl(9, OUT, 48);
            self.rr(0xea000000, 31, 9, 9);
        } else {
            self.rr(0x6a000000 | sf, 31, OUT, OUT);
        }
        self.emit(0xd53b4209);
        self.rr(0xaa200000, 10, 31, 10);
        self.emit(0xb3630149);
        self.rr(0xca000000, 10, A, OUT);
        self.lsr(10, 10, bits - 1);
        self.emit(0xb3640149);
        self.put(FLAGS, 9);
        if memory {
            if let Some(pos) = skip {
                self.emit(0x14000002);
                self.words[pos] = 0x3400000b | (((self.words.len() - pos) as u32) << 5);
                self.mem(OUT, w, false);
            }
            return Ok(());
        }
        if let Some(pos) = skip {
            self.words[pos] = 0x3400000b | (((self.words.len() - pos) as u32) << 5);
        } else {
            self.flag_words = Some(flags..self.words.len());
        }
        self.store_rmw(i, w)
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::vm;

    fn instruction(bits: u32, left: bool, immediate: Option<u8>, modrm: u8) -> Vec<u8> {
        let mut code = vec![0x89, 0xf1]; // mov ecx, esi
        match bits {
            16 => code.push(0x66),
            64 => code.push(0x48),
            _ => {}
        }
        let op = if left { 0xa4 } else { 0xac };
        code.extend([0x0f, op | u8::from(immediate.is_none()), modrm]);
        code.extend(immediate);
        code.push(0xc3);
        code
    }

    #[test]
    fn funnel_shifts_follow_bit_serial_reference() {
        let cases = [
            (u64::MAX, 0),
            (0, 0),
            (1, u64::MAX),
            (0x8021_cafe_c001_8001, 0xbeef_4444_8000_12ab),
        ];
        for bits in [16, 32, 64] {
            let mask = u64::MAX >> (64 - bits);
            let sign = 1 << (bits - 1);
            for left in [false, true] {
                for imm in [
                    None,
                    Some(0),
                    Some(1),
                    Some(15),
                    Some(16),
                    Some(23),
                    Some(32),
                    Some(63),
                    Some(64),
                ] {
                    for modrm in [0xd8, 0xc0, 0x1f] {
                        let code = instruction(bits, left, imm, modrm);
                        let mut v = vm(&code);
                        let addr = v.image.gs + 0x705;
                        for count in 0..=if imm.is_some() { 0 } else { 65 } {
                            let n = imm.unwrap_or(count) & if bits == 64 { 63 } else { 31 };
                            for (a, b) in cases {
                                let mut dest = a & mask;
                                let mut src = if modrm == 0xc0 { dest } else { b & mask };
                                let mut carry = 0;
                                for _ in 0..n {
                                    if left {
                                        carry = dest >> (bits - 1);
                                        dest = ((dest << 1) & mask) | (src >> (bits - 1));
                                        src = ((src << 1) & mask) | carry;
                                    } else {
                                        carry = dest & 1;
                                        dest = (dest >> 1) | ((src & 1) * sign);
                                        src = (src >> 1) | (carry * sign);
                                    }
                                }
                                v.cpu.gpr[0] = a;
                                v.cpu.gpr[3] = b;
                                v.cpu.gpr[6] = 0xffff_0000 | u64::from(count);
                                v.cpu.gpr[7] = addr;
                                v.image.put64(addr, a).unwrap();
                                v.cpu.set_flags(0xcd5);
                                let before = v.cpu.flags();
                                let result = v.run().unwrap();
                                let actual = if modrm == 0x1f {
                                    v.image.read64(addr).unwrap()
                                } else {
                                    result
                                };
                                let high = if modrm == 0x1f || bits == 16 {
                                    a & !mask
                                } else {
                                    0
                                };
                                assert_eq!(actual, high | dest, "{code:x?} {a:x} {b:x} {n}");
                                if n == 0 {
                                    assert_eq!(v.cpu.flags(), before);
                                } else if u32::from(n) <= bits {
                                    let flags = carry
                                        | (u64::from((dest as u8).count_ones().is_multiple_of(2))
                                            << 2)
                                        | (u64::from(dest == 0) << 6)
                                        | (u64::from(dest & sign != 0) << 7)
                                        | (u64::from((a ^ dest) & sign != 0) << 11);
                                    let defined = if n == 1 { 0x8c5 } else { 0xc5 };
                                    assert_eq!(
                                        v.cpu.flags() & defined,
                                        flags & defined,
                                        "{code:x?} {a:x} {b:x} {n}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn fault_preserves_flags_even_for_a_zero_count() {
        for count in [0, 1] {
            let mut v = vm(&instruction(64, true, None, 0x1f));
            v.cpu.gpr[6] = count;
            v.cpu.gpr[7] = 1;
            v.cpu.set_flags(0xcd5);
            let flags = v.cpu.flags();
            assert!(v.run().is_err());
            assert_eq!(v.cpu.flags(), flags);
        }
    }

    #[test]
    fn movnti_obeys_width_and_protection() {
        for wide in [false, true] {
            let mut code = vec![];
            if wide {
                code.push(0x48)
            }
            code.extend([0x0f, 0xc3, 0x07, 0xc3]);
            let mut v = vm(&code);
            let addr = v.image.gs + 0x705;
            v.image.put64(addr, u64::MAX).unwrap();
            v.cpu.gpr[0] = 0x12345678000abcde;
            v.cpu.gpr[7] = addr;
            v.cpu.set_flags(0xcd5);
            let before = v.cpu.flags();
            assert_eq!(v.run(), Ok(0x12345678000abcde));
            assert_eq!(
                v.image.read64(addr).unwrap(),
                if wide {
                    0x12345678000abcde
                } else {
                    0xffffffff000abcde
                }
            );
            assert_eq!(v.cpu.flags(), before);
            v.cpu.gpr[7] = 1;
            assert!(v.run().is_err());
        }
    }
}
