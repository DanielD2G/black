use super::*;

pub(crate) const WIDE_DIV: u64 = 0x100;

impl crate::native::Cpu {
    #[cold]
    pub(crate) fn wide_division(&mut self) -> Option<u64> {
        let dividend = (u128::from(self.gpr[2]) << 64) | u128::from(self.gpr[0]);
        let (q, r) = if self.trap & 16 != 0 {
            let n = dividend as i128;
            let d = i128::from(self.fault as i64);
            let q = i64::try_from(n.checked_div(d)?).ok()?;
            (q as u64, (n % d) as u64)
        } else {
            let d = u128::from(self.fault);
            let q = u64::try_from(dividend.checked_div(d)?).ok()?;
            (q, (dividend % d) as u64)
        };
        self.gpr[0] = q;
        self.gpr[2] = r;
        Some(self.trap & 15)
    }
}

impl Emit {
    pub(super) fn wide_division_exit(&mut self, i: &Instruction) {
        // Keep the fetched divisor, even for memory operands aliased by the guest.
        self.put(FAULT, B);
        self.imm(
            10,
            WIDE_DIV | (u64::from(i.mnemonic() == M::Idiv) << 4) | i.len() as u64,
        );
    }

    pub(super) fn narrow_division(
        &mut self,
        i: &Instruction,
        width: usize,
        signed: bool,
    ) -> Result<()> {
        self.load(i, 0, B)?;
        if signed {
            self.narrow(B, width, true);
        }
        self.get(A, 0);
        self.narrow(A, 2, width == 1 && signed);
        if width == 2 {
            self.get(8, 2);
            self.rr(0x2a004000, A, A, 8);
            if signed {
                self.narrow(A, 4, true);
            }
        }
        // Check the full quotient before truncating. ARM division by zero returns zero.
        self.rr(if signed { 0x9ac00c00 } else { 0x9ac00800 }, OUT, A, B);
        self.mov(9, OUT);
        self.narrow(9, width, signed);
        self.rr(0xeb000000, 31, OUT, 9);
        self.emit(0x54000041);
        let ok = self.words.len();
        self.emit(0);
        self.imm(10, 2);
        self.put(TRAP, 10);
        self.imm(10, self.count);
        self.put(DONE, 10);
        self.imm(0, self.ip);
        self.emit(RET);
        self.words[ok] = 0xb5000000 | B | ((self.words.len() - ok) as u32) << 5;
        self.rr(0x9b008000 | (A << 10), 8, OUT, B);
        if width == 1 {
            self.store_register(R::AL, 1, OUT)?;
            self.store_register(R::AH, 1, 8)?;
        } else {
            self.store_register(R::AX, 2, OUT)?;
            self.store_register(R::DX, 2, 8)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::vm;

    #[test]
    fn cwd_uses_bit_15_only_and_preserves_the_rest_of_rdx() {
        for ax in [0, 1, 0x7fff, 0x8000, 0xffff] {
            for high in [0, 0x1234_5678_fedc_0000] {
                let mut v = vm(&[0x48, 0x89, 0xf2, 0x66, 0x99, 0xc3]);
                v.cpu.gpr[0] = high | ax;
                v.cpu.gpr[6] = 0xfedc_ba98_1234_abcd;
                v.cpu.set_flags(0xad7);
                assert_eq!(v.run(), Ok(high | ax));
                assert_eq!(
                    v.cpu.gpr[2],
                    0xfedc_ba98_1234_0000 | if ax >= 0x8000 { 65535 } else { 0 }
                );
                assert_eq!(v.cpu.flags(), 0xad7);
            }
        }
    }

    #[test]
    fn divide_uses_both_halves_and_only_commits_representable_results() {
        for signed in [false, true] {
            for memory in [false, true] {
                let mode = (if memory { 0x33 } else { 0xf3 }) | if signed { 8 } else { 0 };
                for (hi, lo, divisor) in [
                    (1, 0, 2),
                    (1, 0, 3),
                    (1, u64::MAX, 0),
                    (2, 0, 2),
                    (u64::MAX, 15, 17),
                    (0, u64::MAX - 17, (-45i64) as u64),
                    (1 << 63, 0, u64::MAX),
                    (u64::MAX, 1 << 63, u64::MAX),
                    (0x4000_0000_7fff_ffff, 0, 0x8000_0000_ffff_ffff),
                ] {
                    let mut v = vm(&[0x48, 0x89, 0xf2, 0x48, 0xf7, mode, 0xc3]);
                    let p = v.image.stack - 24;
                    v.image.put64(p, divisor).unwrap();
                    v.cpu.gpr[0] = lo;
                    v.cpu.gpr[6] = hi;
                    v.cpu.gpr[3] = if memory { p } else { divisor };
                    let result = v.run();
                    let n = (u128::from(hi) << 64) | u128::from(lo);
                    let expected = if signed {
                        let (n, d) = (n as i128, divisor as i64 as i128);
                        n.checked_div(d)
                            .and_then(|q| i64::try_from(q).ok())
                            .map(|q| (q as u64, (n % d) as u64))
                    } else {
                        let d = u128::from(divisor);
                        n.checked_div(d)
                            .and_then(|q| u64::try_from(q).ok())
                            .map(|q| (q, (n % d) as u64))
                    };
                    if let Some((q, r)) = expected {
                        assert_eq!(result, Ok(q));
                        assert_eq!(v.cpu.gpr[2], r);
                        assert_eq!(v.steps, 3);
                    } else {
                        assert!(result.unwrap_err().contains("division"));
                        assert_eq!((v.cpu.gpr[2], v.cpu.gpr[0]), (hi, lo));
                    }
                }
            }
        }
    }

    #[test]
    fn partial_divides_check_range_before_committing_either_register() {
        for bits in [8, 16] {
            let mask = (1_u64 << bits) - 1;
            for signed in [false, true] {
                let extend = |n: u64, size: u32| {
                    let shift = 64 - size;
                    if signed {
                        ((n << shift) as i64) >> shift
                    } else {
                        ((n << shift) >> shift) as i64
                    }
                };
                for mode in [0xf3, 0x33, 0xf0, 0xf4] {
                    if bits == 16 && mode == 0xf4 {
                        continue;
                    }
                    let mut code = vec![0x48, 0x89, 0xfa]; // mov rdx, rdi
                    if bits == 16 {
                        code.push(0x66);
                    }
                    code.extend([
                        if bits == 16 { 0xf7 } else { 0xf6 },
                        mode | if signed { 8 } else { 0 },
                        0xc3,
                    ]);
                    let mut seed = 0x150d_c6eb_ac89_652fu64;
                    for case in 0..75 {
                        seed = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(1);
                        let (n, d) = match case {
                            0 => (0, 0),
                            1 => (mask, 1),
                            2 => (mask + 1, 1),
                            3 => (mask / 2, 1),
                            4 => (mask / 2 + 1, 1),
                            5 => (1 << (2 * bits - 1), mask),
                            6 => (u64::MAX - 7, 3),
                            7 => (0xffff_ff80, 1),
                            8 => (0xffff_8000, 1),
                            9 => (0, 1),
                            10 => (1, mask),
                            _ => (seed, seed.rotate_left(29)),
                        };
                        let ax = 0xabad_cafe_7455_0000 | (n & 0xffff);
                        let dx = 0xfeed_0012_fd44_0000 | ((n >> 16) & 0xffff);
                        let numerator = extend(n, 2 * bits);
                        let divisor = extend(
                            match mode {
                                0xf0 => ax,
                                0xf4 => ax >> 8,
                                _ => d,
                            },
                            bits,
                        );
                        let mut v = vm(&code);
                        v.cpu.gpr[0] = ax;
                        v.cpu.gpr[7] = dx;
                        v.cpu.gpr[3] = d;
                        if mode == 0x33 {
                            let addr = v.image.gs + 0x407;
                            let p = v.image.offset(addr, 2).unwrap();
                            v.image.mem[p..p + 2].copy_from_slice(&(d as u16).to_le_bytes());
                            v.cpu.gpr[3] = addr;
                        }
                        let result = v.run();
                        let q = numerator.checked_div(divisor);
                        if let Some(q) = q.filter(|q| extend(*q as u64, bits) == *q) {
                            let rem = (numerator % divisor) as u64 & mask;
                            let mut a = (ax & !mask) | (q as u64 & mask);
                            let mut b = dx;
                            if bits == 8 {
                                a = (a & !0xff00) | rem << 8;
                            } else {
                                b = (b & !mask) | rem;
                            }
                            assert_eq!(result, Ok(a), "{code:x?} n={numerator} d={divisor}");
                            assert_eq!(v.cpu.gpr[2], b);
                        } else {
                            assert!(result.unwrap_err().contains("division"));
                            assert_eq!((v.cpu.gpr[0], v.cpu.gpr[2]), (ax, dx));
                            assert_eq!(v.ip, v.image.entry + 3);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn unreadable_divisor_faults_before_division() {
        for code in [&[0xf6, 0x33, 0xc3][..], &[0x66, 0xf7, 0x3b, 0xc3]] {
            let mut v = vm(code);
            v.cpu.gpr[3] = 0x7f00_1234_0000;
            v.cpu.gpr[0] = u64::MAX;
            assert!(v.run().unwrap_err().contains("memory access"));
            assert_eq!(v.cpu.gpr[0], u64::MAX);
        }
    }
}
