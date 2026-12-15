use super::*;

impl Emit {
    pub(super) fn adx(&mut self, i: &Instruction) -> Result<()> {
        let dst = slot(i.op0_register())?;
        let wide = i.op0_register().is_gpr64();
        let adcx = i.mnemonic() == M::Adcx;
        self.get(A, dst);
        if i.op1_kind() == Op::Register {
            self.get(B, slot(i.op1_register())?);
        } else {
            self.load(i, 1, B)?;
        }

        // CF is stored as !C, OF as V. Both chains use the unsigned carry of ADCS.
        self.get(9, FLAGS);
        if adcx {
            self.emit(0x2a2903e8); // mvn w8, w9
        } else {
            self.lsl(8, 9, 1);
        }
        self.emit(0xd51b4208); // msr nzcv, x8
        self.rr(if wide { 0xba000000 } else { 0x3a000000 }, OUT, A, B);
        if adcx {
            self.emit(0x1a9f27e8); // cset w8, cc
            self.emit(0x33030109); // bfi w9, w8, #29, #1
        } else {
            self.emit(0x1a9f37e8); // cset w8, cs
            self.emit(0x33040109); // bfi w9, w8, #28, #1
        }
        self.put(FLAGS, 9);
        self.put(dst, OUT);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::vm;

    fn instruction(prefix: u8, wide: bool, modrm: u8) -> Vec<u8> {
        let mut code = vec![prefix];
        if wide {
            code.push(0x48);
        }
        code.extend([0x0f, 0x38, 0xf6, modrm, 0xc3]);
        code
    }

    #[test]
    fn widths_aliasing_memory_and_independent_flags() {
        for (prefix, flag) in [(0x66, 1), (0xf3, 0x800)] {
            for wide in [false, true] {
                let bits = if wide { 64 } else { 32 };
                let mask = u64::MAX >> (64 - bits);
                let values = [0, 1, mask >> 1, (mask >> 1) + 1, mask - 1, u64::MAX];
                for modrm in [0xc3, 0xc0, 0x03] {
                    let code = instruction(prefix, wide, modrm);
                    let mut v = vm(&code);
                    let addr = v.image.gs + 0x705;
                    for a in values {
                        for b in values {
                            let rhs = if modrm == 0xc0 { a } else { b };
                            v.image.put64(addr, b).unwrap();
                            for flags in [0, 1, 0x800, 0x801, 0x4d4, 0x4d5, 0xcd4, 0xcd5] {
                                v.cpu.gpr[0] = a;
                                v.cpu.gpr[3] = if modrm == 3 { addr } else { b };
                                v.cpu.set_flags(flags);
                                let saved = v.cpu.flags();
                                let sum = u128::from(a & mask)
                                    + u128::from(rhs & mask)
                                    + u128::from(flags & flag != 0);
                                let expected = (saved & !flag) | ((sum >> bits) as u64 * flag);
                                assert_eq!(
                                    v.run(),
                                    Ok(sum as u64 & mask),
                                    "{code:x?} {a:x} {rhs:x} {flags:x}"
                                );
                                assert_eq!(
                                    v.cpu.flags(),
                                    expected,
                                    "{code:x?} {a:x} {rhs:x} {flags:x}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn interleaved_chains_consume_carry_and_overflow_separately() {
        let mut v = vm(&[
            0x48, 0x83, 0xf8, 1, // cmp rax, 1
            0x66, 0x48, 0x0f, 0x38, 0xf6, 0xc3, // adcx rax, rbx
            0xf3, 0x48, 0x0f, 0x38, 0xf6, 0xf7, // adox rsi, rdi
            0x66, 0x4c, 0x0f, 0x38, 0xf6, 0xc1, // adcx r8, rcx
            0xf3, 0x4c, 0x0f, 0x38, 0xf6, 0xc9, // adox r9, rcx
            0x0f, 0x92, 0xc1, // setc cl
            0x0f, 0x90, 0xc2, // seto dl
            0xc3,
        ]);
        for cf in [false, true] {
            for of in [false, true] {
                v.cpu.gpr[0] = 0;
                v.cpu.gpr[3] = if cf { u64::MAX } else { 0 };
                v.cpu.gpr[6] = u64::MAX;
                v.cpu.gpr[7] = u64::from(of);
                v.cpu.gpr[8] = u64::MAX;
                v.cpu.gpr[9] = u64::MAX;
                assert_eq!(v.run(), Ok(u64::from(!cf)));
                assert_eq!(v.cpu.gpr[6], u64::MAX.wrapping_add(u64::from(of)));
                assert_eq!(v.cpu.gpr[8], u64::MAX.wrapping_add(u64::from(cf)));
                assert_eq!(v.cpu.gpr[9], u64::MAX.wrapping_add(u64::from(of)));
                assert_eq!(v.cpu.gpr[1], u64::from(cf));
                assert_eq!(v.cpu.gpr[2], u64::from(of));
                assert_eq!(v.cpu.flags() & 0xd4, 0x94);
            }
        }
    }

    #[test]
    fn invalid_read_preserves_destination_and_flags() {
        for prefix in [0x66, 0xf3] {
            for wide in [false, true] {
                let mut v = vm(&instruction(prefix, wide, 3));
                v.cpu.gpr[0] = u64::MAX;
                v.cpu.set_flags(0xcd5);
                let saved = v.cpu.flags();
                assert!(v.run().unwrap_err().contains("memory access"));
                assert_eq!(v.cpu.gpr[0], u64::MAX);
                assert_eq!(v.cpu.flags(), saved);
            }
        }
    }
}
