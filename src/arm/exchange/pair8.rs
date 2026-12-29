use super::*;

impl Emit {
    pub(in crate::arm) fn exchange8(&mut self, i: &Instruction, use_lse: bool) -> Result<()> {
        self.address(i, true)?;
        self.pointer();
        self.emit(0xa9402806); // LDP x6, x10, [x0] (RAX, RCX)
        self.emit(0xa9411c0b); // LDP x11, x7, [x0, #16] (RDX, RBX)
        self.emit(0xb3607d66); // BFI x6, x11, #32, #32
        self.emit(0xb3607d47); // BFI x7, x10, #32, #32
        self.atomic_update(M::Cmpxchg8b, 8, use_lse, |e| {
            e.rr(0xeb000000, 31, A, B);
            e.emit(0x9a8500e8); // CSEL x8, x7, x5, EQ
            8
        });
        self.rr(0xeb000000, 31, A, B);
        self.pair_zero_flag();
        // Only a mismatch writes EDX:EAX and thus clears their upper halves.
        let equal = self.words.len();
        self.emit(0);
        self.lsr(B, A, 32);
        self.narrow(A, 4, false);
        self.put(0, A);
        self.put(2, B);
        self.words[equal] = 0x54000000 | (((self.words.len() - equal) as u32) << 5);
        self.saved_zero = Some(self.words.len());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::vm;

    // The process entry point starts with RCX = RDX = 0.
    const LOAD_ARGS: [u8; 6] = [0x48, 0x89, 0xf1, 0x48, 0x89, 0xfa];
    const EXPECTED: u64 = 0xffff_ffff_8000_0000;
    const DESIRED: u64 = 0x5152_5354_4142_4344;
    const INPUT: [u64; 4] = [
        0x4141_4141_8000_0000,
        0xffff_ffff_5152_5354,
        0x4141_4141_ffff_ffff,
        0xffff_ffff_4142_4344,
    ];

    #[test]
    fn prefixes_alignment_and_both_halves_of_the_comparison() {
        for prefix in [&[][..], &[0xf0], &[0x66], &[0xf2], &[0xf3], &[0xf0, 0x66]] {
            let mut code = LOAD_ARGS.to_vec();
            code.extend(prefix);
            code.extend([0x41, 0x0f, 0xc7, 0x0f, 0x41, 0x0f, 0x94, 0xc6, 0xc3]);
            let mut v = vm(&code);
            for offset in (0..16).chain([63, 0xaff]) {
                let p = v.image.gs + 0x500 + offset;
                for old in [EXPECTED, EXPECTED ^ 1, EXPECTED ^ (1 << 63), DESIRED, 0] {
                    for flags in [0, 0xcd5] {
                        v.cpu.gpr[..4].copy_from_slice(&INPUT);
                        v.cpu.gpr[6..8].copy_from_slice(&INPUT[1..3]);
                        v.cpu.gpr[14] = 0;
                        v.cpu.gpr[15] = p;
                        v.cpu.set_flags(flags);
                        let before = v.cpu.flags();
                        v.image.put64(p - 8, u64::MAX).unwrap();
                        v.image.put64(p, old).unwrap();
                        v.image.put64(p + 8, 0x1234).unwrap();

                        v.run().unwrap();
                        let equal = old == EXPECTED;
                        let mut regs = INPUT;
                        if !equal {
                            regs[0] = old & 0xffff_ffff;
                            regs[2] = old >> 32;
                        }
                        assert_eq!(&v.cpu.gpr[..4], &regs, "{prefix:x?} {p:#x} {old:#x}");
                        assert_eq!(v.cpu.gpr[14], u64::from(equal));
                        assert_eq!(v.cpu.flags(), (before & !0x40) | (u64::from(equal) << 6));
                        assert_eq!(v.image.read64(p - 8), Ok(u64::MAX));
                        assert_eq!(v.image.read64(p), Ok(if equal { DESIRED } else { old }));
                        assert_eq!(v.image.read64(p + 8), Ok(0x1234));
                    }
                }
            }
        }
    }

    #[test]
    fn address_uses_original_accumulator_before_the_failed_compare() {
        let mut v = vm(&[0x48, 0x89, 0xfa, 0xf0, 0x0f, 0xc7, 0x08, 0xc3]);
        let p = v.image.gs + 0x500;
        v.cpu.gpr[0] = p;
        v.cpu.gpr[7] = u64::MAX;
        v.image.put64(p, DESIRED).unwrap();
        v.run().unwrap();
        assert_eq!(v.cpu.gpr[0], DESIRED & 0xffff_ffff);
        assert_eq!(v.cpu.gpr[2], DESIRED >> 32);
        assert_eq!(v.cpu.flags() & 0x40, 0);
        assert_eq!(v.image.read64(p), Ok(DESIRED));
    }

    #[test]
    fn both_match_and_mismatch_require_write_access_to_the_entire_operand() {
        for (offset, page) in [(0x20100, 32), (0x2fffd, 48)] {
            for old in [EXPECTED, DESIRED] {
                let mut code = LOAD_ARGS.to_vec();
                code.extend([0xf0, 0x41, 0x0f, 0xc7, 0x0f, 0xc3]);
                let mut v = vm(&code);
                let p = v.image.base + offset;
                v.image.mem[offset as usize..offset as usize + 8]
                    .copy_from_slice(&old.to_le_bytes());
                let start = v.image.base + page * 4096;
                v.image.protect_pages(start, start + 65536, 2);
                v.image.readonly_end = v.image.gs + 4096;
                v.cpu.gpr[..4].copy_from_slice(&INPUT);
                v.cpu.gpr[6..8].copy_from_slice(&INPUT[1..3]);
                v.cpu.gpr[15] = p;
                v.cpu.set_flags(if old == EXPECTED { 0 } else { 0xcd5 });
                let flags = v.cpu.flags();
                assert!(v.run().is_err());
                assert_eq!(
                    (v.ip, v.cpu.fault, v.cpu.completed),
                    (v.image.entry + 6, p, 2)
                );
                assert_eq!(&v.cpu.gpr[..4], &INPUT);
                assert_eq!(v.cpu.flags(), flags);
                assert_eq!(v.image.read64(p), Ok(old));
            }
        }
    }

    #[test]
    fn failed_exclusive_store_recomputes_both_comparison_and_result() {
        use super::{Decoder, DecoderOptions, Emit, RET};
        use crate::native::{Dispatch, Pages};
        let code = [0xf0, 0x41, 0x0f, 0xc7, 0x0f];
        let i = Decoder::new(64, &code, DecoderOptions::NONE).decode();
        for (old, stale) in [(EXPECTED, 0xaa1f03e5), (DESIRED, 0xaa0603e5)] {
            let mut v = vm(&code);
            let p = v.image.gs + 0x500;
            v.cpu.gpr[..4].copy_from_slice(&INPUT);
            v.cpu.gpr[15] = p;
            v.cpu.set_flags(0xcd5);
            let flags = v.cpu.flags();
            v.image.put64(p, old).unwrap();

            let mut e = Emit::default();
            e.exchange8(&i, false).unwrap();
            let load = e.words.iter().position(|&word| word == 0xc85ffda5).unwrap();
            // CLREX then use zero or EDX:EAX instead of the first LDAXR.
            e.words.splice(load..load, [0xd5033f5f, stale, 0x14000002]);
            e.emit(RET);
            let native = Pages::new().publish(&e.words).unwrap().entry(0);
            native.run(&mut v.cpu, &mut v.image, &Dispatch::new());
            assert_eq!(v.cpu.trap, 0);
            assert_eq!(v.image.read64(p), Ok(DESIRED));
            if old == EXPECTED {
                assert_eq!(&v.cpu.gpr[..4], &INPUT);
                assert_eq!(v.cpu.flags(), flags);
            } else {
                assert_eq!(v.cpu.gpr[0], DESIRED & 0xffff_ffff);
                assert_eq!(v.cpu.gpr[2], DESIRED >> 32);
                assert_eq!(v.cpu.flags(), flags & !0x40);
            }
        }
    }

    #[test]
    fn repeated_locked_increment_crosses_the_low_dword() {
        let measure = std::env::var_os("BLACK_MEASURE_LOCKED").is_some();
        let n: u32 = if measure { 500_000 } else { 64 };
        let mut code = vec![0x31, 0xc0, 0x41, 0xb8];
        code.extend(n.to_le_bytes());
        // Retry ECX:EBX = EDX:EAX + 1 until the exchange succeeds, n times.
        code.extend([
            0x89, 0xc3, 0x89, 0xd1, 0x83, 0xc3, 1, 0x83, 0xd1, 0, 0xf0, 0x41, 0x0f, 0xc7, 0x0f,
            0x75, 0xef, 0x41, 0xff, 0xc8, 0x75, 0xea, 0xc3,
        ]);
        let initial = 0x1234_5678_ffff_fffe;
        let expected = initial + u64::from(n);
        for offset in [0, 7, 63] {
            let mut v = vm(&code);
            // Keep the small mixed-page correctness case. For timing, separate
            // the operand from the code watch on hosts with 16 KiB pages.
            let p = v.image.gs + if measure { 0x10500 } else { 0x500 } + offset;
            v.cpu.gpr[15] = p;
            v.limit = 100_000_000;
            let mut times = Vec::new();
            for _ in 0..if measure { 8 } else { 1 } {
                v.image.put64(p, initial).unwrap();
                let start = std::time::Instant::now();
                v.run().unwrap();
                times.push(start.elapsed().as_nanos());
                assert_eq!(v.image.read64(p), Ok(expected));
                assert_eq!(v.cpu.gpr[0], (expected - 1) & 0xffff_ffff);
                assert_eq!(v.cpu.gpr[2], (expected - 1) >> 32);
            }
            if measure {
                times[1..].sort_unstable();
                println!(
                    "LOCK CMPXCHG8B offset={offset} increments={n} warm_median_ns={}",
                    times[4]
                );
            }
        }
    }

    #[test]
    fn repeated_locked_increment_crosses_the_low_qword() {
        let measure = std::env::var_os("BLACK_MEASURE_LOCKED").is_some();
        let n: u32 = if measure { 500_000 } else { 64 };
        let mut code = vec![0x31, 0xc0, 0x41, 0xb8];
        code.extend(n.to_le_bytes());
        // Retry RCX:RBX = RDX:RAX + 1 until CMPXCHG16B succeeds.
        code.extend([
            0x48, 0x89, 0xc3, 0x48, 0x89, 0xd1, 0x48, 0x83, 0xc3, 1, 0x48, 0x83, 0xd1, 0, 0xf0,
            0x49, 0x0f, 0xc7, 0x0f, 0x75, 0xeb, 0x41, 0xff, 0xc8, 0x75, 0xe6, 0xc3,
        ]);
        let initial = 0x1234_5678_9abc_def0_ffff_ffff_ffff_fffeu128;
        let expected = initial + u128::from(n);
        let mut v = vm(&code);
        let p = v.image.gs + if measure { 0x10500 } else { 0x500 };
        v.cpu.gpr[15] = p;
        v.limit = 100_000_000;
        let mut times = Vec::new();
        for _ in 0..if measure { 8 } else { 1 } {
            v.image.put64(p, initial as u64).unwrap();
            v.image.put64(p + 8, (initial >> 64) as u64).unwrap();
            let start = std::time::Instant::now();
            v.run().unwrap();
            times.push(start.elapsed().as_nanos());
            assert_eq!(v.image.read64(p), Ok(expected as u64));
            assert_eq!(v.image.read64(p + 8), Ok((expected >> 64) as u64));
            assert_eq!(v.cpu.gpr[0], (expected - 1) as u64);
            assert_eq!(v.cpu.gpr[2], ((expected - 1) >> 64) as u64);
        }
        if measure {
            times[1..].sort_unstable();
            println!("LOCK CMPXCHG16B increments={n} warm_median_ns={}", times[4]);
        }
    }
}
