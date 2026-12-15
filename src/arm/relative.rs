use super::*;
use iced_x86::Code;

impl Emit {
    pub(super) fn relative_lookup(
        &mut self,
        first: &Instruction,
        d: &mut Decoder<'_>,
    ) -> Result<bool> {
        if first.memory_base() != R::RIP {
            return Ok(false);
        }
        let pos = d.position();
        let base = first.op0_register();
        let mut load = d.decode();
        let widen = match load.code() {
            Code::Cdqe => Some((R::RAX, R::EAX)),
            Code::Movsxd_r64_rm32 if load.op1_kind() == Op::Register => {
                Some((load.op0_register(), load.op1_register()))
            }
            _ => None,
        };
        if widen.is_some() {
            load = d.decode();
        }
        let dst = load.op0_register().full_register();
        let idx = load.memory_index();
        let add = d.decode();
        if !matches!(load.code(), Code::Mov_r32_rm32 | Code::Movsxd_r64_rm32)
            || load.op1_kind() != Op::Memory
            || load.memory_base() != base
            || !idx.is_gpr64()
            || load.segment_prefix() != R::None
            || base == dst
            || widen.is_some_and(|(to, from)| {
                self.count > 60 || to != idx || to == base || from.full_register() == base
            })
            || !matches!(add.code(), Code::Add_r64_rm64 | Code::Add_rm64_r64)
            || add.op0_register() != dst
            || add.op1_register() != base
            || add.has_lock_prefix()
        {
            d.set_position(pos).unwrap();
            d.set_ip(first.next_ip());
            return Ok(false);
        }
        self.flag_words = None;
        self.nzcv = None;
        let index = if idx == base {
            B
        } else {
            if let Some((_, from)) = widen {
                self.get(11, slot(from)?);
                self.narrow(11, 4, true);
            } else {
                self.get(11, slot(idx)?);
            }
            11
        };
        self.forwarded = None;
        let origin = first.ip_rel_memory_address();
        self.imm(B, origin);
        self.put(slot(base)?, B);
        self.count += 1;
        if widen.is_some() {
            self.put(slot(idx)?, 11);
            self.count += 1;
        }
        self.ip = load.ip();
        let disp = load.memory_displacement64();
        let address = if disp == 0 {
            B
        } else {
            self.imm(VA, origin.wrapping_add(disp));
            VA
        };
        self.rr(
            0x8b000000 | (load.memory_index_scale().trailing_zeros() << 10),
            VA,
            address,
            index,
        );
        // A fault must see both the base and any sign extension. Both read paths preserve B.
        let op = if load.mnemonic() == M::Movsxd {
            0xb8a06800
        } else {
            0xb8606800
        };
        self.scalar_read_at(&load, 4, op | A);
        self.count += 1;
        self.ip = add.ip();
        self.alu_ready(&add, 8, None)?;
        self.forwarded = Some((self.words.len(), slot(dst)?, OUT));
        self.count += 1;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::vm;

    fn lookup(signed: bool, scale: u8, disp: i32) -> Vec<u8> {
        let mut code = vec![0x48, 0x8d, 0x1d, 0x39, 0, 0, 0];
        if signed {
            code.extend([0x48, 0x63]);
        } else {
            code.push(0x8b);
        }
        code.extend([0x84, 3 | scale << 6]);
        code.extend(disp.to_le_bytes());
        code.extend([0x48, 0x01, 0xd8, 0xc3]);
        code
    }

    #[test]
    fn indexed_offsets_keep_flags_high_halves_and_overlapping_inputs() {
        for signed in [false, true] {
            for (shift, disp) in [(0, i32::MAX), (1, -0x8000), (2, 0), (3, i32::MIN)] {
                let code = lookup(signed, shift, disp);
                for value in [0, 0x7fff_ffff, 0x8000_0000, 0xffff_ffffu32] {
                    let run = |split| {
                        let mut v = vm(&code);
                        v.split_stores = split;
                        let origin = v.image.entry + 64;
                        let index = 16u64.wrapping_sub((i64::from(disp) >> shift) as u64);
                        v.cpu.gpr[0] = index;
                        let addr = origin + (16 << shift);
                        v.image.put64(addr, u64::from(value)).unwrap();
                        let delta = if signed {
                            value.cast_signed() as u64
                        } else {
                            u64::from(value)
                        };
                        v.cpu.set_flags(0x8d5);
                        assert_eq!(v.run(), Ok(origin.wrapping_add(delta)));
                        assert_eq!(v.cpu.gpr[3], origin);
                        assert_eq!(v.steps, 4);
                        v.cpu
                    };
                    assert_eq!(run(false), run(true));
                }
            }
        }
    }

    #[test]
    fn relative_reads_fault_after_the_lea_with_unchanged_index_and_flags() {
        for signed in [false, true] {
            let code = lookup(signed, 0, 0);
            for available in 0..4 {
                let run = |split| {
                    let mut v = vm(&code);
                    v.split_stores = split;
                    let origin = v.image.entry + 64;
                    let target = 0x56ab_0000_0000u64;
                    let offset = v.image.mem.len();
                    v.image.mem.resize(offset + 65536, 0x80);
                    v.image.windows.push(crate::pe::Window {
                        start: target,
                        size: 65536,
                        offset,
                        protection: 4,
                    });
                    let fault = target + 65536 - available;
                    v.cpu.gpr[0] = fault - origin;
                    v.cpu.set_flags(0x8d5);
                    assert!(v.run().is_err());
                    assert_eq!(v.ip, v.image.entry + 7);
                    assert_eq!((v.cpu.fault, v.cpu.completed), (fault, 1));
                    assert_eq!(v.cpu.gpr[3], origin);
                    assert_eq!(v.cpu.gpr[0], fault - origin);
                    assert_eq!(v.cpu.flags(), 0xad7);
                    v.cpu
                };
                assert_eq!(run(false), run(true));
            }
        }
    }

    #[test]
    fn truncated_or_incompatible_lookahead_does_not_consume_the_load() {
        let code = lookup(false, 2, 4096);
        for n in 7..code.len() - 1 {
            let mut d = Decoder::new(64, &code[..n], DecoderOptions::NONE);
            let first = d.decode();
            let mut e = Emit::default();
            assert!(!e.relative_lookup(&first, &mut d).unwrap());
            assert_eq!((d.position(), d.ip(), e.count), (7, 7, 0));
            assert!(e.words.is_empty());
        }
        for (offset, byte) in [
            (7, 0x89),
            (8, 0x9c),
            (9, 0x8a),
            (14, 0x40),
            (15, 0x29),
            (16, 0xc0),
        ] {
            let mut invalid = code.clone();
            invalid[offset] = byte;
            let mut d = Decoder::new(64, &invalid, DecoderOptions::NONE);
            let first = d.decode();
            let mut e = Emit::default();
            assert!(!e.relative_lookup(&first, &mut d).unwrap(), "{offset}");
            assert_eq!((d.position(), d.ip(), e.count), (7, 7, 0));
            assert!(e.words.is_empty());
        }
        let mut d = Decoder::new(64, &code, DecoderOptions::NONE);
        let first = d.decode();
        let mut e = Emit::default();
        assert!(e.relative_lookup(&first, &mut d).unwrap());
        assert_eq!(e.count, 3);
        assert_eq!(d.decode().mnemonic(), M::Ret);
    }

    #[test]
    fn fused_indirect_jump_reloads_modified_offsets_for_each_execution() {
        let mut code = vec![0x83, 0xe0, 3];
        let mut sequence = lookup(false, 2, 0);
        sequence.pop();
        code.extend(sequence);
        code.extend([0xff, 0xe0]);
        code.resize(99, 0);
        code.extend([0xb8, 0x76, 0, 0, 0, 0xc3, 0xb8, 0x99, 0, 0, 0, 0xc3]);
        for split in [false, true] {
            let mut v = vm(&code);
            v.split_stores = split;
            let table = v.image.entry + 67;
            for (offset, expected) in [(32, 0x76), (38, 0x99), (32, 0x76)] {
                v.image.put64(table + 4, offset).unwrap();
                v.cpu.gpr[0] = u64::MAX - 2;
                assert_eq!(v.run(), Ok(expected));
                assert_eq!(v.cpu.gpr[3], table);
            }
        }
    }

    #[test]
    fn relative_reads_use_signed_indices_and_publish_them_on_faults() {
        for extension in [&[0x48, 0x98][..], &[0x48, 0x63, 0xc6], &[0x48, 0x63, 0xc0]] {
            for (scale, disp, input) in [
                (0, 48, -8i32),
                (1, 0, 21),
                (2, 72, -6),
                (3, 0, i32::MIN),
                (1, 0, i32::MAX),
            ] {
                for signed in [false, true] {
                    let mut code = lookup(signed, scale, disp);
                    code.splice(7..7, extension.iter().copied());
                    let mut d = Decoder::new(64, &code, 0);
                    let first = d.decode();
                    let mut e = Emit {
                        count: 60,
                        ..Default::default()
                    };
                    assert!(e.relative_lookup(&first, &mut d).unwrap());
                    assert_eq!((e.count, d.decode().mnemonic()), (64, M::Ret));
                    let run = |split| {
                        let mut v = vm(&code);
                        v.split_stores = split;
                        let origin = v.image.entry + 64;
                        let idx = i64::from(input);
                        let offset = (idx << scale) + i64::from(disp);
                        let target = origin.wrapping_add_signed(offset);
                        let value = 0x8000_0001u32;
                        let valid = (0..=128).contains(&offset);
                        if valid {
                            v.image.put64(target, u64::from(value)).unwrap();
                        }
                        v.cpu.gpr[0] = 0x1234_0000_dead_beef;
                        v.cpu.gpr[6] = 0xbadd_cafe_0000_0000 | u64::from(input as u32);
                        if extension.last() != Some(&0xc6) {
                            v.cpu.gpr[0] = v.cpu.gpr[6];
                        }
                        v.cpu.set_flags(0x8d5);
                        let result = v.run();
                        if valid {
                            let offset = if signed {
                                i64::from(value.cast_signed())
                            } else {
                                i64::from(value)
                            };
                            assert_eq!(result, Ok(origin.wrapping_add_signed(offset)));
                            assert_eq!(v.steps, 5);
                        } else {
                            assert!(result.is_err());
                            assert_eq!(
                                (v.ip, v.cpu.fault, v.cpu.completed),
                                (v.image.entry + 7 + extension.len() as u64, target, 2)
                            );
                            assert_eq!((v.cpu.gpr[0], v.cpu.flags()), (idx as u64, 0xad7));
                        }
                        assert_eq!(v.cpu.gpr[3], origin);
                        v.cpu
                    };
                    assert_eq!(run(false), run(true));
                }
            }
        }
    }

    #[test]
    fn signed_index_lookahead_stays_within_budget_and_preserves_base_aliases() {
        for (extension, count) in [
            (&[0x48, 0x98][..], 61),
            (&[0x48, 0x63, 0xd0], 0),
            (&[0x48, 0x63, 0xc3], 0),
            (&[0x48, 0x63, 0xd8], 0),
            (&[0x48, 0x63, 0x02], 0),
        ] {
            let mut code = lookup(false, 2, 0);
            code.splice(7..7, extension.iter().copied());
            for len in 7..=code.len() {
                let mut d = Decoder::new(64, &code[..len], 0);
                let first = d.decode();
                let mut e = Emit {
                    count,
                    ..Default::default()
                };
                assert!(!e.relative_lookup(&first, &mut d).unwrap());
                assert_eq!((d.position(), d.ip(), e.count), (7, 7, count));
                assert!(e.words.is_empty());
            }
        }
    }
}
