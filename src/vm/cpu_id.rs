use super::*;

impl Vm<'_> {
    pub(super) fn processor_id(&self) -> u64 {
        u64::from(self.sys.sync.current_processor(self.image.tid))
    }

    pub(super) fn random_word(&mut self, dst: iced_x86::Register) -> Result<()> {
        let mut bytes = [0; 8];
        let mut valid = self.sys.fill_random(&mut bytes[..dst.size()]).is_ok();
        let mut value = u64::from_le_bytes(bytes);
        if let Some(tape) = &mut self.benchmark {
            valid = tape.sample(self.ip, u64::from(valid))? != 0;
            value = tape.sample(self.ip, value)?;
        }
        let reg = &mut self.cpu.gpr[dst.full_register().number()];
        if !valid {
            value = 0;
        }
        *reg = match dst.size() {
            2 => (*reg & !0xffff) | (value & 0xffff),
            4 => value as u32 as u64,
            _ => value,
        };
        self.cpu.set_flags(self.cpu.user_flags | u64::from(valid));
        Ok(())
    }

    pub(super) fn cpuid(&mut self) {
        let id = self.processor_id() as u32;
        let cores = crate::win::logical_processors();
        let g = &mut self.cpu.gpr;
        let sub = g[1] as u32;
        let result = match g[0] as u32 {
            0 => [0xd, 0x756e6547, 0x6c65746e, 0x49656e69],
            1 => {
                let topology = u32::from(cores > 1) << 28;
                let (ecx, edx) = if self.avx {
                    (0x3c00_0000, 0x0600_0000)
                } else {
                    (0, 0)
                };
                [
                    0x600,
                    id << 24 | cores << 16,
                    ecx | (1 << 23) | (1 << 30),
                    edx | topology | (1 << 24) | (1 << 4),
                ]
            }
            4 => crate::win::CACHES
                .get(sub as usize)
                .map_or([0; 4], |&(level, ty, kib)| {
                    // Windows numbers unified/instruction/data as 0/1/2. CPUID uses 3/2/1.
                    [
                        (cores - 1) << 26 | (1 << 8) | u32::from(level) << 5 | (3 - ty),
                        (7 << 22) | 63,
                        2 * kib - 1,
                        0,
                    ]
                }),
            7 if sub == 0 => [0, 1, 1 << 22, 0],
            0xb => match sub {
                0 => [0, 1, 1 << 8, id],
                1 => [
                    cores.next_power_of_two().trailing_zeros(),
                    cores,
                    (2 << 8) | 1,
                    id,
                ],
                _ => [0, 0, sub & 255, id],
            },
            0xd if self.avx => match sub {
                0 => [7, 832, 832, 0],
                2 => [256, 576, 0, 0],
                _ => [0; 4],
            },
            0x80000000 => [0x80000001, 0, 0, 0],
            0x80000001 => [0, 0, 1 | (1 << 5), (1 << 29) | (1 << 27)],
            _ => [0; 4],
        };
        [g[0], g[3], g[1], g[2]] = result.map(u64::from);
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::vm;

    #[test]
    fn advertised_abm_matches_counts_and_flags_at_each_operand_width() {
        let mut info = vm(&[0x0f, 0xa2, 0xc3]);
        for (leaf, bit) in [(1, 23), (0x8000_0001, 5)] {
            info.cpu.gpr[0] = leaf;
            info.run().unwrap();
            assert_ne!(info.cpu.gpr[1] & (1 << bit), 0);
        }
        for bits in [16u32, 32, 64] {
            for op in [0xbd, 0xb8] {
                let mut code = vec![0xf3];
                if bits != 32 {
                    code.push(if bits == 16 { 0x66 } else { 0x48 });
                }
                code.extend([0x0f, op, 0xc3, 0xc3]);
                let mut v = vm(&code);
                let mask = u64::MAX >> (64 - bits);
                for x in [0, 1, 10, 1 << (bits - 1), mask] {
                    v.cpu.gpr[0] = 0;
                    v.cpu.gpr[3] = x | !mask;
                    v.cpu.set_flags(0x8d5);
                    let result = if op == 0xbd {
                        x.leading_zeros() - (64 - bits)
                    } else {
                        x.count_ones()
                    };
                    assert_eq!(v.run(), Ok(result.into()));
                    let flags = u64::from(op == 0xbd && x == 0) | (u64::from(result == 0) << 6);
                    assert_eq!(v.cpu.flags() & if op == 0xbd { 0x41 } else { 0x8d5 }, flags);
                }
            }
        }
    }

    #[test]
    fn random_word_replay_preserves_high_word_and_reports_unavailable_values() {
        for opcode in [0xf0, 0xf8] {
            for (prefix, width) in [(0x66, 2), (0x40, 4), (0x48, 8)] {
                let mut v = vm(&[prefix, 0x0f, 0xc7, opcode, 0xc3]);
                let pc = v.image.entry;
                for valid in [0, 1] {
                    let value = 0xa0b1_c2d3_e4f5_6789;
                    v.cpu.gpr[0] = u64::MAX;
                    v.cpu.set_flags(0xcd5);
                    v.benchmark = Some(super::ClockTrace {
                        replay: true,
                        values: vec![(pc, valid), (pc, value)],
                        pos: 0,
                    });
                    let expected = value * valid;
                    let result = match width {
                        2 => expected | !0xffff,
                        4 => expected & 0xffff_ffff,
                        _ => expected,
                    };
                    assert_eq!(v.run(), Ok(result));
                    assert_eq!(v.cpu.flags(), 0x602 | valid);
                }
                v.benchmark = None;
                v.run().unwrap();
                assert_eq!(v.cpu.flags() & 0x8d5, 1);
            }
        }
    }

    #[test]
    fn machine_status_preserves_destination_widths_and_neighbors() {
        for (bytes, expected) in [
            (&[0x48, 0xf, 1, 0xe0, 0xc3][..], 0x8005_0033),
            (&[0xf, 1, 0xe0, 0xc3][..], 0x4142_4344_8005_0033),
            (&[0x66, 0xf, 1, 0xe0, 0xc3][..], 0x4142_4344_4546_0033),
        ] {
            let mut v = vm(bytes);
            v.cpu.gpr[0] = 0x4142_4344_4546_4748;
            v.cpu.set_flags(0xcd5);
            assert_eq!(v.run(), Ok(expected));
            assert_eq!(v.cpu.flags(), 0xed7);
        }
        let mut v = vm(&[0x0f, 1, 0x20, 0xc3]);
        let p = v.image.stack - 8;
        v.cpu.gpr[0] = p;
        v.image.put64(p, u64::MAX).unwrap();
        assert_eq!(v.run(), Ok(p));
        assert_eq!(v.image.read64(p), Ok(0xffff_ffff_ffff_0033));
    }

    #[test]
    fn cache_operations_require_readable_memory_and_preserve_flags() {
        for code in [
            &[0x0f, 0xae, 0x38, 0xc3][..],
            &[0x66, 0x0f, 0xae, 0x38, 0xc3][..],
            &[0x66, 0x0f, 0xae, 0x30, 0xc3][..],
        ] {
            let mut v = vm(code);
            let p = v.image.stack - 8;
            v.image.put64(p, 42).unwrap();
            v.cpu.gpr[0] = p + 7;
            v.cpu.set_flags(0xcd5);
            assert_eq!(v.run(), Ok(p + 7));
            assert_eq!(v.image.read64(p), Ok(42));
            assert_eq!(v.cpu.flags(), 0xed7);
            v.cpu.gpr[0] = 0;
            assert!(v.run().unwrap_err().contains("memory access"));
        }
    }

    #[test]
    fn amd64_system_info_matches_long_mode_and_processor_topology() {
        for avx in [false, true] {
            let mut v = vm(&[0xc3]);
            v.avx = avx;
            v.cpu.gpr[0] = 0x8000_0000;
            v.cpuid();
            assert!(v.cpu.gpr[0] >= 0x8000_0001);
            v.cpu.gpr[0] = 0x8000_0001;
            v.cpuid();
            assert_ne!(v.cpu.gpr[2] & (1 << 29), 0);
            v.cpu.gpr[0] = 1;
            v.cpuid();
            let family = (v.cpu.gpr[0] >> 8) & 15;
            let cores = (v.cpu.gpr[3] >> 16) & 255;
            let out = v.image.stack - 512;
            for name in ["GetSystemInfo", "GetNativeSystemInfo"] {
                v.image
                    .imports
                    .insert(crate::pe::IMPORTS, format!("kernel32.dll!{name}").into());
                v.image.put64(out, 0).unwrap();
                v.cpu.gpr[1] = out;
                v.invoke(crate::pe::IMPORTS).unwrap();
                assert_eq!(v.image.read64(out).unwrap() as u16, 9);
                assert_eq!(v.image.read64(out + 32), Ok(cores | (8664 << 32)));
                assert_eq!((v.image.read64(out + 40).unwrap() >> 32) & 0xffff, family);
            }
        }
    }

    #[test]
    fn topology_caches_and_xstate_agree_with_guest() {
        let mut v = vm(&[0xc3]);
        let cores = u64::from(crate::win::logical_processors());
        let mut leaf = |n, sub, avx| {
            v.avx = avx;
            v.cpu.gpr[0] = n;
            v.cpu.gpr[1] = sub;
            v.cpuid();
            let g = &v.cpu.gpr;
            [g[0], g[3], g[1], g[2]]
        };
        assert_eq!(leaf(0, 0, false)[0], 13);
        assert_eq!(leaf(1, 0, false)[1] >> 16, cores);
        assert_eq!(leaf(1, 0, false)[2] & (7 << 26), 0);
        assert_eq!(leaf(1, 0, true)[2] & (7 << 26), 7 << 26);
        for (i, ty, level, kib) in [(0, 2, 1, 32), (1, 1, 1, 32), (2, 3, 2, 512)] {
            let [a, b, c, _] = leaf(4, i, false);
            assert_eq!((a >> 26) + 1, cores);
            assert_eq!((a & 31, (a >> 5) & 7), (ty, level));
            assert_eq!(((b >> 22) + 1) * ((b & 4095) + 1) * (c + 1), kib * 1024);
        }
        assert_eq!(leaf(4, 3, false), [0; 4]);
        assert_eq!(leaf(7, 0, false), [0, 1, 1 << 22, 0]);
        assert_eq!(leaf(7, 1, false), [0; 4]);
        assert_eq!(leaf(11, 1, false)[1], cores);
        assert_eq!(leaf(11, 2, false)[1], 0);
        assert_eq!(leaf(13, 0, false), [0; 4]);
        assert_eq!(leaf(13, 0, true), [7, 832, 832, 0]);
        assert_eq!(leaf(13, 1, true), [0; 4]);
        assert_eq!(leaf(13, 2, true), [256, 576, 0, 0]);
        assert_eq!(leaf(13, 3, true), [0; 4]);
    }

    #[test]
    fn rdpid_timestamp_and_apic_follow_thread_affinity() {
        let mut v = vm(&[
            0xf3, 0x41, 0x0f, 0xc7, 0xf8, // rdpid r8
            0x0f, 0x01, 0xf9, // rdtscp
            0x49, 0x89, 0xc9, // mov r9, rcx
            0xb8, 1, 0, 0, 0, 0x0f, 0xa2, 0xc3,
        ]);
        let id = u64::from(crate::win::logical_processors() - 1);
        v.image.imports.insert(
            crate::pe::IMPORTS,
            "kernel32.dll!SetThreadAffinityMask".into(),
        );
        v.cpu.gpr[1] = u64::MAX - 1;
        v.cpu.gpr[2] = 1 << id;
        assert_ne!(v.invoke(crate::pe::IMPORTS).unwrap(), 0);
        v.cpu.gpr[8] = u64::MAX;
        v.cpu.set_flags(0x8d5);
        let flags = v.cpu.flags();
        assert_eq!(v.run(), Ok(0x600));
        assert_eq!([v.cpu.gpr[8], v.cpu.gpr[9], v.cpu.gpr[3] >> 24], [id; 3]);
        assert_eq!(v.cpu.flags(), flags);
    }

    #[test]
    fn zero_only_the_addressed_guest_cache_line() {
        for short in [false, true] {
            let mut code = vec![];
            if short {
                code.push(0x67)
            }
            code.extend([0x0f, 0x01, 0xfc, 0x0f, 0x01, 0xe8, 0x66, 0x0f, 0xc8, 0xc3]);
            let mut v = vm(&code);
            let start = if short { 0x1234_0000 } else { 0x6f40_0010_0000 };
            let p = v.image.mem.len();
            v.image.mem.resize(p + 4096, 0xaa);
            v.image.windows.push(crate::pe::Window {
                start,
                size: 4096,
                offset: p,
                protection: 4,
            });
            let value = start + 127 + if short { 1 << 40 } else { 0 };
            v.cpu.gpr[0] = value;
            v.cpu.set_flags(0xcd5);
            let before = v.cpu.flags();
            assert_eq!(v.run(), Ok(value & !65535));
            assert_eq!(v.cpu.flags(), before);
            assert_eq!(v.image.mem[p + 63], 0xaa);
            assert_eq!(v.image.mem[p + 64..p + 128], [0; 64]);
            assert_eq!(v.image.mem[p + 128], 0xaa);
            v.cpu.gpr[0] = start + 4096;
            assert!(v.run().unwrap_err().contains("memory access"));
        }
    }
}
