use super::*;

fn tbz(offset: u32) -> u32 {
    let bit = (offset % 8) * 8 + 7;
    0x36000000 | (bit >> 5) << 31 | (bit & 31) << 19 | (A + offset / 8)
}

impl Emit {
    fn forward_mask(&mut self, at: usize, op: u32) {
        let offset = (self.words.len() - at) as u32;
        self.words[at] = if op == 0 {
            0x14000000 | offset
        } else {
            op | (offset << 5)
        };
    }

    fn clear_masked(&mut self, slot: u32) {
        self.emit(0x4f00e404);
        self.emit(0xad001004 | (slot << 15)); // stp q4, q4, [x0, #slot*16]
    }

    pub(super) fn masked_move(&mut self, i: &Instruction, lane: u32) -> Result<()> {
        let write = lane == 1 || i.op0_kind() == Op::Memory;
        let data = if lane == 1 {
            i.op1_register()
        } else if write {
            i.op2_register()
        } else {
            i.op0_register()
        };
        let size = data.size() as u32;
        if !matches!(size, 16 | 32)
            || i.op1_register().size() != data.size()
            || i.memory_size().size() != data.size()
        {
            return Err("invalid masked vector width".into());
        }
        let slot = reg(data)?;
        let mask = reg(if lane == 1 {
            i.op2_register()
        } else {
            i.op1_register()
        })? * 2;
        self.wrote |= write;
        // x5..x8 retain all mask bits, even when the destination aliases the mask.
        for j in 0..size / 8 {
            self.get(A + j, mask + j);
        }
        self.rr(0x8a000000, 9, A, B);
        self.rr(0xaa000000, 10, A, B);
        for j in 2..size / 8 {
            self.rr(0x8a000000, 9, 9, A + j);
            self.rr(0xaa000000, 10, 10, A + j);
        }
        if lane <= 4 {
            self.words.extend_from_slice(&[0x8a098129, 0xaa0a814a]);
        }
        if lane == 1 {
            self.words
                .extend_from_slice(&[0x8a094129, 0xaa0a414a, 0x8a092129, 0xaa0a214a]);
        }
        let empty = self.words.len();
        self.emit(0);
        if lane == 1 {
            let mut implicit = *i;
            implicit.set_memory_base(match i.op0_kind() {
                Op::MemorySegEDI => R::EDI,
                Op::MemorySegRDI => R::RDI,
                _ => return Err("masked byte store address".into()),
            });
            self.address(&implicit, true)?;
        } else {
            self.address(i, true)?;
        }
        let boundary = self.span_guard::<false>(size as usize, write, 1, true);
        let mixed = self.words.len();
        self.emit(0);
        if write {
            self.emit(0xad400400 | (slot << 15));
            self.emit(if size == 32 { 0xad0005a0 } else { 0x3d8001a0 });
        } else {
            if size == 32 {
                self.emit(0xad4005a0);
            } else {
                self.words.extend_from_slice(&[0x3dc001a0, 0x4f00e401]);
            }
            self.emit(0xad000400 | (slot << 15));
        }
        let full_done = self.words.len();
        self.emit(0);
        self.forward_mask(mixed, 0xb6f80009);
        self.masked_lanes(size, lane, slot, write, false);
        let mixed_done = self.words.len();
        self.emit(0);
        self.forward_mask(empty, 0xb6f8000a);
        if write {
            self.mov(VA, 31);
            self.mov(STORE_END, 31);
        } else {
            self.clear_masked(slot);
        }
        let empty_done = self.words.len();
        self.emit(0);

        // The common span failed. Check only selected lanes, staging their backing
        // addresses in v0..v7 so a later fault never partially commits the move.
        let guard = self.words.len();
        self.guard(lane as usize, write);
        if write {
            self.words
                .extend_from_slice(&[0xeb11019f, 0x9a9f27eb, 0xaa0b0129]);
        }
        self.emit(0xd61f0140); // br x10, a local continuation produced by ADR below
        self.forward_mask(boundary, 0);
        if write {
            self.mov(9, 31);
        }
        for j in 0..size / lane {
            if j != 0 {
                self.emit(0x9100018c | (lane << 10));
            }
            let skip = self.words.len();
            self.emit(0);
            self.emit(0x1000004a); // adr x10, .+8
            self.emit(
                0x14000000 | ((guard as u32).wrapping_sub(self.words.len() as u32) & 0x3ffffff),
            );
            self.emit(0x4e081da0 | ((j & 1) << 20) | (j / 2));
            self.forward_mask(skip, tbz(j * lane + lane - 1));
        }
        if write {
            // The normal store exit compares VA < STORE_END to invalidate code links.
            self.mov(VA, 31);
            self.mov(STORE_END, 9);
        }
        self.masked_lanes(size, lane, slot, write, true);
        for at in [empty_done, full_done, mixed_done] {
            self.forward_mask(at, 0);
        }
        Ok(())
    }

    fn masked_lanes(&mut self, size: u32, lane: u32, slot: u32, write: bool, staged: bool) {
        if !write {
            self.clear_masked(slot);
        }
        let word = 0x39000009 | (lane.ilog2() << 30);
        for j in 0..size / lane {
            let skip = self.words.len();
            self.emit(0);
            if staged {
                self.emit(0x4e083c0d | ((j & 1) << 20) | ((j / 2) << 5));
            }
            let mem = word | (PTR << 5) | if staged { 0 } else { j << 10 };
            let reg = word | ((slot * 16 / lane + j) << 10);
            let (from, to) = if write { (reg, mem) } else { (mem, reg) };
            self.emit(from | 0x400000);
            self.emit(to);
            self.forward_mask(skip, tbz(j * lane + lane - 1));
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::vm;

    fn bits(bytes: &[u8; 32]) -> [u64; 4] {
        std::array::from_fn(|j| u64::from_le_bytes(bytes[j * 8..][..8].try_into().unwrap()))
    }

    fn mask(lane: usize, active: usize) -> [u64; 4] {
        let mut data = [0xff; 32];
        for (j, v) in data.chunks_exact_mut(lane).enumerate() {
            if (active >> j) & 1 == 0 {
                v[lane - 1] = 0x7f;
            } else {
                v.fill(0);
                v[lane - 1] = 0x80;
            }
        }
        bits(&data)
    }

    fn instruction(op: u8, lane: usize, width: usize, store: bool) -> [u8; 6] {
        let vex = if lane == 8 && op == 0x8c { 0xf1 } else { 0x71 };
        [
            0xc4,
            0xe2,
            vex | if width == 32 { 4 } else { 0 },
            op + 2 * u8::from(store),
            3,
            0xc3,
        ]
    }

    #[test]
    fn byte_stores_use_implicit_destination_and_check_only_selected_bytes() {
        for code in [
            &[0x66, 0x0f, 0xf7, 0xc1, 0xc3][..],
            &[0xc4, 0xe1, 0x79, 0xf7, 0xc1, 0xc3],
        ] {
            let mut v = vm(code);
            let data = std::array::from_fn(|j| j as u8 + 1);
            v.cpu.ymm[0] = bits(&data);
            for active in [0, 0xaaaa, 0x55ff, 0x8001, 0xffff] {
                let base = v.image.gs + 0x401;
                v.cpu.gpr[7] = base;
                v.cpu.ymm[1] = mask(1, active);
                let p = v.image.offset(base, 32).unwrap();
                v.image.mem[p..p + 32].fill(0x55);
                v.run().unwrap();
                for (j, &x) in data.iter().enumerate() {
                    assert_eq!(
                        v.image.mem[p + j],
                        if active >> j & 1 == 1 { x } else { 0x55 }
                    );
                }
                assert_eq!(v.cpu.gpr[7], base);
                assert_eq!(v.cpu.ymm[0], bits(&data));
                assert_eq!(v.cpu.ymm[1], mask(1, active));
            }
            let p = v.image.mem.len();
            v.image.mem.resize(p + 4096, 0x55);
            let page = 0x6f40_0010_0000;
            v.image.windows.push(crate::pe::Window {
                start: page,
                size: 4096,
                offset: p,
                protection: 4,
            });
            v.cpu.gpr[7] = page + 4083;
            v.cpu.ymm[1] = mask(1, 0x1001);
            v.run().unwrap();
            assert_eq!(v.image.mem[p + 4083], 1);
            assert_eq!(v.image.mem[p + 4095], 13);
            v.image.mem[p + 4083] = 0x55;
            v.cpu.ymm[1] = mask(1, 0x2001);
            assert!(v.run().unwrap_err().contains("memory access"));
            assert_eq!(v.image.mem[p + 4083], 0x55);
        }
    }

    #[test]
    fn byte_store_truncates_edi_before_adding_gs() {
        let mut v = vm(&[0x65, 0x67, 0xc4, 0xe1, 0x79, 0xf7, 0xc1, 0xc3]);
        v.cpu.gpr[7] = 0x1234_0000_0400;
        v.cpu.ymm[0] = [0x42; 4];
        v.cpu.ymm[1] = mask(1, 1);
        let p = v.image.gs + 0x400;
        v.image.put64(p, 0).unwrap();
        v.run().unwrap();
        assert_eq!(v.image.read64(p), Ok(0x42));
        assert_eq!(v.cpu.gpr[7], 0x1234_0000_0400);
    }

    #[test]
    fn every_mask_for_all_four_families_widths_and_directions() {
        let source: [u8; 32] = std::array::from_fn(|i| i as u8 + 1);
        let dest = [0xaa; 32];
        for (op, lane) in [(0x2c, 4), (0x2d, 8), (0x8c, 4), (0x8c, 8)] {
            for width in [16, 32] {
                for store in [false, true] {
                    let code = instruction(op, lane, width, store);
                    let mut v = vm(&code);
                    let base = v.image.gs + 0x403;
                    let p = v.image.offset(base, 32).unwrap();
                    v.cpu.gpr[3] = base;
                    v.cpu.set_flags(0x8d5);
                    let flags = v.cpu.flags();
                    for active in 0..1 << (width / lane) {
                        let m = mask(lane, active);
                        v.cpu.ymm[0] = bits(if store { &source } else { &dest });
                        v.cpu.ymm[1] = m;
                        v.image.mem[p..p + 32].copy_from_slice(if store { &dest } else { &source });
                        let mut expected = if store { dest } else { [0; 32] };
                        for j in 0..width {
                            if active >> (j / lane) & 1 != 0 {
                                expected[j] = source[j];
                            }
                        }
                        v.run().unwrap();
                        assert_eq!(v.cpu.flags(), flags);
                        assert_eq!(v.cpu.ymm[1], m);
                        assert_eq!(
                            v.cpu.ymm[0],
                            bits(if store { &source } else { &expected }),
                            "{code:x?} {active:x}"
                        );
                        assert_eq!(
                            &v.image.mem[p..p + 32],
                            if store { &expected } else { &source },
                            "{code:x?} {active:x}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn disabled_lanes_skip_either_protected_page_without_partial_commit() {
        let page = 0x6f40_0010_0000;
        for lane in [4, 8] {
            for store in [false, true] {
                for prefix in [false, true] {
                    for fault in [false, true] {
                        let mut v = vm(&instruction(0x8c, lane, 32, store));
                        let offset = v.image.mem.len();
                        v.image.mem.resize(offset + 8192, 0x55);
                        for i in 0..2 {
                            v.image.windows.push(crate::pe::Window {
                                start: page + i * 4096,
                                size: 4096,
                                offset: offset + i as usize * 4096,
                                protection: if (i == 0) == prefix {
                                    4
                                } else if store {
                                    2
                                } else {
                                    1
                                },
                            });
                        }
                        let n = 16 / lane;
                        let first = (1 << n) - 1;
                        let mut active = if prefix { first } else { first << n };
                        if fault {
                            active |= if prefix { 1 << n } else { 1 };
                        }
                        v.cpu.gpr[3] = page + 4096 - 16;
                        let initial = [0x1122334455667788; 4];
                        v.cpu.ymm[0] = initial;
                        v.cpu.ymm[1] = mask(lane, active);
                        let p = offset + 4096 - 16;
                        let mut expected = [0x55; 32];
                        let mut loaded = [0; 4];
                        if fault {
                            assert!(v.run().unwrap_err().contains("memory access"));
                            assert_eq!(v.cpu.fault, v.cpu.gpr[3] + if prefix { 16 } else { 0 });
                        } else {
                            v.run().unwrap();
                            let begin = if prefix { 0 } else { 2 };
                            for j in begin..begin + 2 {
                                if store {
                                    expected[8 * j..8 * j + 8]
                                        .copy_from_slice(&initial[j].to_le_bytes());
                                } else {
                                    loaded[j] = 0x5555555555555555;
                                }
                            }
                        }
                        assert_eq!(&v.image.mem[p..p + 32], &expected);
                        assert_eq!(v.cpu.ymm[0], if store || fault { initial } else { loaded });
                    }
                }
            }
        }
    }

    #[test]
    fn aliased_mask_is_snapshotted_and_all_disabled_never_faults() {
        for store in [false, true] {
            let mut code = instruction(0x2c, 4, 32, store);
            code[2] = 0x7d;
            let mut v = vm(&code);
            v.cpu.gpr[3] = u64::MAX - 7;
            v.cpu.ymm[0] = mask(4, 0);
            v.run().unwrap();
            assert_eq!(v.cpu.ymm[0], if store { mask(4, 0) } else { [0; 4] });
            let base = v.image.gs + 0x403;
            v.cpu.gpr[3] = base;
            v.cpu.ymm[0] = mask(4, 0x55);
            let p = v.image.offset(base, 32).unwrap();
            v.image.mem[p..p + 32].fill(0x33);
            v.run().unwrap();
            assert_eq!(
                v.cpu.ymm[0],
                if store {
                    mask(4, 0x55)
                } else {
                    [0x33333333; 4]
                }
            );
            for j in 0..4 {
                assert_eq!(
                    v.image.read64(base + j * 8).unwrap(),
                    if store {
                        0x3333333380000000
                    } else {
                        0x3333333333333333
                    }
                );
            }
        }
    }

    #[test]
    fn indexed_store_invalidates_rewritten_executable_code() {
        for split in [false, true] {
            let mut v = vm(&[
                0xb9, 3, 0, 0, 0, 0xc4, 0xc2, 0x5d, 0x2e, 0x04,
                0x8b, // vmaskmovps [r11+rcx*4], ymm4, ymm0
                0xb8, 17, 0, 0, 0, 0xc3,
            ]);
            v.split_stores = split;
            v.cpu.gpr[11] = v.image.entry;
            v.cpu.ymm[0] = [42; 4];
            v.cpu.ymm[4] = mask(4, 1);
            assert_eq!(v.run(), Ok(42));
        }
    }
}
