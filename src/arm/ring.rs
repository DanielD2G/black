use super::*;

fn direct(i: &Instruction, dst: R) -> bool {
    i.memory_base().is_gpr64()
        && i.memory_base() != dst.full_register()
        && i.memory_index() == R::None
        && i.segment_prefix() == R::None
        && i.memory_displacement64().cast_signed().unsigned_abs() < 4096
}

fn sse_registers(i: &Instruction) -> bool {
    i.op0_kind() == Op::Register
        && i.op1_kind() == Op::Register
        && i.op0_register().is_xmm()
        && i.op1_register().is_xmm()
        && matches!(
            i.mnemonic(),
            M::Movaps
                | M::Movups
                | M::Movapd
                | M::Movupd
                | M::Movss
                | M::Movsd
                | M::Mulss
                | M::Mulsd
                | M::Addss
                | M::Addsd
                | M::Subss
                | M::Subsd
        )
}

fn independent_step(i: &Instruction, dst: R) -> Option<u32> {
    let reg = i.op0_register();
    if i.op0_kind() != Op::Register
        || !(reg.is_gpr32() || reg.is_gpr64())
        || reg.full_register() == dst.full_register()
    {
        return None;
    }
    let n = match i.mnemonic() {
        M::Inc | M::Dec => 1,
        M::Add | M::Sub => i.try_immediate(1).ok()?,
        _ => return None,
    };
    if n >= 4096 {
        return None;
    }
    let op = if matches!(i.mnemonic(), M::Inc | M::Add) {
        0x11000000
    } else {
        0x51000000
    };
    Some(op | (u32::from(reg.is_gpr64()) << 31) | ((n as u32) << 10) | (9 << 5) | 9)
}

impl Emit {
    pub(super) fn masked_update(
        &mut self,
        load: &Instruction,
        d: &mut Decoder<'_>,
    ) -> Result<bool> {
        use iced_x86::Code;
        if load.code() != Code::Mov_r32_rm32 || load.op1_kind() != Op::Memory {
            return Ok(false);
        }
        let dst = load.op0_register();
        if !direct(load, dst) {
            return Ok(false);
        }
        let pos = d.position();
        let mut ops = [*load; 8];
        let mut len = 1;
        let mut next = |allow_step: bool| {
            loop {
                let op = d.decode();
                if len == ops.len() {
                    return Instruction::default();
                }
                ops[len] = op;
                len += 1;
                if !sse_registers(&op) && !(allow_step && independent_step(&op, dst).is_some()) {
                    return op;
                }
            }
        };
        let mut update = next(true);
        let preload = if update.code() == Code::Mov_r32_rm32
            && update.op1_kind() == Op::Memory
            && update.op0_register() != dst
            && update.op0_register().full_register() != load.memory_base()
            && direct(&update, dst)
        {
            Some(std::mem::replace(&mut update, next(true)))
        } else {
            None
        };
        let mask = next(true);
        let store = next(false);
        let by_one = matches!(update.code(), Code::Inc_rm32 | Code::Dec_rm32);
        let add_mem = update.code() == Code::Add_r32_rm32
            && update.op1_kind() == Op::Memory
            && direct(&update, dst);
        let mask_mem = mask.code() == Code::And_r32_rm32
            && mask.op1_kind() == Op::Memory
            && direct(&mask, dst);
        let mask_reg = mask.mnemonic() == M::And
            && mask.op1_kind() == Op::Register
            && mask.op1_register() != dst;
        let mask_imm = mask.mnemonic() == M::And && mask.try_immediate(1).is_ok();
        let blocked = ops[1..len].iter().any(|op| {
            independent_step(op, dst).is_some()
                && [
                    load.memory_base(),
                    update.memory_base(),
                    mask.memory_base(),
                    mask.op1_register().full_register(),
                    preload.map_or(R::None, |p| p.memory_base()),
                ]
                .contains(&op.op0_register().full_register())
        });
        if blocked
            || self.count + len as u64 > 64
            || preload
                .is_some_and(|p| !by_one || !mask_reg || p.op0_register() != mask.op1_register())
            || update.op0_kind() != Op::Register
            || mask.op0_kind() != Op::Register
            || update.op0_register() != dst
            || mask.op0_register() != dst
            || !(by_one || add_mem)
            || !(mask_imm || mask_reg || mask_mem && by_one)
            || store.code() != Code::Mov_rm32_r32
            || store.op0_kind() != Op::Memory
            || store.op1_register() != dst
            || !direct(&store, dst)
            || store.memory_base() != load.memory_base()
            || store.memory_displacement64() != load.memory_displacement64()
        {
            d.set_position(pos).unwrap();
            d.set_ip(load.next_ip());
            return Ok(false);
        }
        let source = preload
            .as_ref()
            .unwrap_or(if mask_mem { &mask } else { &update });
        let second = preload.is_some() || mask_mem || add_mem;
        let secondary = second && source.memory_base() != load.memory_base();
        self.forwarded = None;
        self.flag_words = None;
        self.nzcv = None;
        self.address(load, true)?;
        // x28 tracks a previously written page relative to x22. A dword
        // must fit both this page and the current unaliased mapping.
        self.rr(0xcb000000, PTR, VA, 22);
        self.rr(0xcb000000, 11, PTR, 28);
        self.emit(0xf13ff57f); // cmp x11, #4093
        self.emit(0xfa5731a2); // ccmp x13, x23, #2, lo
        if second {
            self.address(source, true)?;
            self.emit(if secondary { 0xcb19018b } else { 0xcb16018b });
            self.emit(if secondary { 0xfa5a3162 } else { 0xfa573162 });
        }
        let miss = self.words.len();
        self.emit(0);
        self.emit(0xb86d6b05);
        if second {
            self.emit(if secondary { 0xb86b6b66 } else { 0xb86b6b06 });
        }
        if add_mem {
            self.rr(0x0b000000, A, A, B);
        } else {
            self.emit(if update.mnemonic() == M::Dec {
                0x510004a5
            } else {
                0x110004a5
            });
        }
        if let Some(p) = preload {
            self.put(slot(p.op0_register())?, B);
        } else if mask_imm {
            self.imm(B, u64::from(mask.try_immediate(1).unwrap() as u32));
        } else if mask_reg {
            self.get(B, slot(mask.op1_register())?);
        }
        // No intervening counter is an address or mask input. AND replaces all arithmetic flags.
        for op in &ops[1..len] {
            if let Some(word) = independent_step(op, dst) {
                let reg = slot(op.op0_register())?;
                self.get(9, reg);
                self.emit(word);
                self.put(reg, 9);
            }
        }
        self.rr(0x6a000000, OUT, A, B);
        self.emit(0xd53b4209);
        self.emit(0xd2630129);
        self.put(FLAGS, 9);
        self.parity_pair(OUT, OUT);
        self.put(slot(dst)?, OUT);
        // Only independent, register-only SSE can run after the address checks.
        let xmm = self.xmm_cache;
        for op in ops[..len].iter().filter(|op| sse_registers(op)) {
            self.vector(op)?;
        }
        self.xmm_cache = xmm;
        self.emit(0xb82d6b07);
        let done = self.words.len();
        self.emit(0);
        self.words[miss] = 0x54000002 | (((self.words.len() - miss) as u32) << 5);
        // On a miss the original instructions publish intermediate GPRs,
        // flags, fault IP and store exits in program order.
        for op in &ops[..len] {
            self.ip = op.ip();
            self.secondary_read = secondary && op.ip() == source.ip();
            self.instruction(op, &[])?;
            self.count += 1;
        }
        self.continue_after_store(store.next_ip());
        self.remember_write();
        self.words[done] = 0x14000000 | (self.words.len() - done) as u32;
        Ok(true)
    }
    pub(super) fn remember_write(&mut self) {
        // A second load can replace the primary hint. Only retain pages in
        // that view, above the executable limit and clear of a protection edge.
        self.rr(0xcb000000, 11, VA, 22);
        self.emit(0x9274cd7c); // and x28, x11, #-4096
        self.rr(0x8b000000, 14, 22, 28);
        self.rr(0xeb000000, 31, 11, 23);
        self.emit(0xfa5131c0); // ccmp x14, x17, #0, lo
        self.emit(0xd2f0000f); // mov x15, #1 << 63
        self.rr(0x9a802000, 28, 28, 15);
        self.get(11, 24);
        self.rr(0xcb000000, 11, 11, 14);
        self.emit(0xf13ffd7f); // cmp x11, #4095
        self.rr(0x9a808000, 28, 28, 15);
    }
}

#[cfg(test)]
mod tests {
    use crate::{pe::Window, tests::vm};
    const LOOP: &[u8] = &[
        0x8b, 0x17, // mov edx,[rdi]
        0x8b, 0x07, // mov eax,[rdi]
        0xff, 0xc8, // dec eax
        0x23, 0x06, // and eax,[rsi]
        0x89, 0x07, // mov [rdi],eax
        0xc3,
    ];

    #[test]
    fn masked_updates_agree_with_split_translation_on_hits_misses_and_faults() {
        let run = |split, protection, input: u32, mask: u32, invalid| {
            let mut v = vm(LOOP);
            v.split_stores = split;
            let base = 0x6700_0000_0000;
            let offset = v.image.mem.len();
            v.image.mem.resize(offset + 131072, 0);
            v.image.windows.push(Window {
                start: base,
                size: 131072,
                offset,
                protection,
            });
            v.image.mem[offset..offset + 4].copy_from_slice(&input.to_le_bytes());
            v.image.mem[offset + 65536..offset + 65540].copy_from_slice(&mask.to_le_bytes());
            v.cpu.gpr[7] = base;
            v.cpu.gpr[6] = if invalid { base + 131071 } else { base + 65536 };
            v.cpu.set_flags(0x8d5);
            let result = v.run();
            let value = u32::from_le_bytes(v.image.mem[offset..offset + 4].try_into().unwrap());
            let cpu = &v.cpu;
            (result, v.ip, cpu.gpr, cpu.flags(), cpu.fault, value)
        };
        for (protection, invalid) in [(4, false), (2, false), (0x40, false), (4, true)] {
            for (input, mask) in [
                (0, u32::MAX),
                (1, 0),
                (0x80000000, 127),
                (0x80000001, u32::MAX),
            ] {
                let fast = run(false, protection, input, mask, invalid);
                assert_eq!(fast, run(true, protection, input, mask, invalid));
                if invalid {
                    assert!(fast.0.is_err());
                    assert_eq!(fast.2[0], u64::from(input.wrapping_sub(1)));
                    assert_eq!(fast.3 & 1, 1);
                    assert_eq!(fast.5, input);
                } else if protection == 2 {
                    assert!(fast.0.is_err());
                    assert_eq!(fast.2[0], u64::from(input.wrapping_sub(1) & mask));
                    assert_eq!(fast.5, input);
                } else {
                    assert_eq!(fast.0, Ok(u64::from(input.wrapping_sub(1) & mask)));
                    assert_eq!(fast.5, input.wrapping_sub(1) & mask);
                }
            }
        }
    }
    #[test]
    fn repeated_masked_updates_keep_registers_and_flags_across_a_warm_hit() {
        let run = |split, mask: u32, input: u32| {
            let mut v = vm(&[
                0x8b, 0x07, 0xff, 0xc8, 0x23, 0x06, 0x89, 0x07, 0x8b, 0x47, 4, 0xff, 0xc0, 0x23,
                0x06, 0x89, 0x47, 4, 0x8b, 0x5f, 4, 0x03, 0x5f, 8, 0x83, 0xe3, 127, 0x89, 0x5f, 4,
                0xc3,
            ]);
            v.split_stores = split;
            let base = 0x6700_0000_0000;
            let offset = v.image.mem.len();
            v.image.mem.resize(offset + 8192, 0);
            for (i, start) in [base, base + 0x10000].into_iter().enumerate() {
                v.image.windows.push(Window {
                    start,
                    size: 4096,
                    offset: offset + i * 4096,
                    protection: 4,
                });
            }
            v.image.mem[offset..offset + 4].copy_from_slice(&input.to_le_bytes());
            v.image.mem[offset + 4..offset + 8].copy_from_slice(&input.to_le_bytes());
            v.image.mem[offset + 8..offset + 12].copy_from_slice(&41u32.to_le_bytes());
            v.image.mem[offset + 4096..offset + 4100].copy_from_slice(&mask.to_le_bytes());
            v.cpu.gpr[7] = base;
            v.cpu.gpr[6] = base + 0x10000;
            let result = v.run().unwrap();
            (
                result,
                v.cpu.gpr,
                v.cpu.flags(),
                v.image.mem[offset..offset + 12].to_vec(),
                v.steps,
            )
        };
        for (input, mask) in [
            (0, u32::MAX),
            (1, 0),
            (u32::MAX, 127),
            (0x7fffffff, u32::MAX),
        ] {
            let fused = run(false, mask, input);
            assert_eq!(fused, run(true, mask, input));
            assert_eq!(fused.0, u64::from(input.wrapping_add(1) & mask));
            assert_eq!(fused.1[3], (fused.0 + 41) & 127);
        }
    }

    #[test]
    fn masked_store_cannot_reuse_a_writable_page_across_a_protected_edge() {
        let mut v = vm(&[
            0x8b, 7, 0xff, 0xc0, 0x83, 0xe0, 127, 0x89, 7, 0x8b, 6, 0xff, 0xc0, 0x83, 0xe0, 127,
            0x89, 6, 0xc3,
        ]);
        let start = v.image.base + 0x8000;
        v.image.permissions[8] = 4;
        v.image.permissions[9] = 2;
        v.image.readonly_end = start + 8192;
        v.cpu.gpr[7] = start;
        v.cpu.gpr[6] = start + 4093;
        assert!(v.run().unwrap_err().contains("memory access"));
        assert_eq!(
            (v.ip, v.cpu.completed, v.cpu.fault),
            (v.image.entry + 16, 7, start + 4093)
        );
        assert_eq!(v.cpu.gpr[0], 1);
        assert_eq!(v.image.mem[0x8000], 1);
        assert_eq!(v.image.mem[0x8ffd], 0);
    }

    #[test]
    fn interleaved_sse_and_preloaded_masks_keep_precise_faults_after_a_warm_store() {
        let run = |split, bad_mask, readonly| {
            let mut v = vm(&[
                0x8b, 7, 0x0f, 0x28, 0xcc, 0xff, 0xc8, 0x0f, 0x28, 0xc5, 0x23, 6, 0xf3, 0x0f, 0x59,
                0xc1, 0x89, 7, // xmm1 = xmm4, xmm0 = xmm5 * xmm1
                0x8b, 0x45, 0, 0x8b, 0x0b, 0xff, 0xc8, 0x23, 0xc1, 0xf3, 0x0f, 0x58, 0xc8, 0x89,
                0x45, 0, 0xc3,
            ]);
            v.split_stores = split;
            let base = v.image.base + 0x20000;
            v.image.permissions[32] = 4;
            v.image.permissions[33] = 2;
            v.image.readonly_end = base + 8192;
            v.cpu.gpr[7] = base;
            v.cpu.gpr[6] = base + 128;
            v.cpu.gpr[5] = base + if readonly { 4096 } else { 64 };
            v.cpu.gpr[3] = if bad_mask { 1 } else { base + 128 };
            v.image.mem[0x20080] = 127;
            v.cpu.ymm[4] = [2f32.to_bits() as u64, 2, 3, 4];
            v.cpu.ymm[5] = [3f32.to_bits() as u64, 5, 6, 7];
            v.cpu.set_flags(0x8d5);
            let result = v.run();
            if !split && (bad_mask || readonly) {
                let (offset, steps) = if bad_mask { (21, 8) } else { (31, 12) };
                assert_eq!((v.ip, v.cpu.completed), (v.image.entry + offset, steps));
            }
            (
                result,
                v.ip,
                v.cpu.gpr,
                v.cpu.ymm,
                v.cpu.flags(),
                v.cpu.fault,
                v.image.mem[0x20000..0x21004].to_vec(),
                v.steps,
            )
        };
        for (bad_mask, readonly) in [(false, false), (true, false), (false, true)] {
            let fast = run(false, bad_mask, readonly);
            assert_eq!(fast, run(true, bad_mask, readonly));
            assert_eq!(fast.3[0][0], 6f32.to_bits() as u64);
            assert_eq!(
                fast.3[1][0],
                if bad_mask { 2f32 } else { 8f32 }.to_bits() as u64
            );
            assert_eq!(fast.6[0], 127);
            assert_eq!(fast.6[64], if bad_mask || readonly { 0 } else { 127 });
        }
    }
    #[test]
    fn independent_steps_preserve_flags_and_partial_progress() {
        let run = |split, invalid, protected| {
            let mut v = vm(&[
                0x8b, 7, 0xff, 0xc0, 0x83, 0xe0, 127, 0x89, 7, 0x8b, 6, 0x41, 0xff, 0xc0, 0xff,
                0xc8, 0x49, 0x83, 0xe9, 3, 0x23, 0x03, 0x89, 6, 0xc3,
            ]);
            v.split_stores = split;
            let base = v.image.base + 0x20000;
            v.image.readonly_end = base + 8192;
            v.image.permissions[32] = 4;
            v.image.permissions[33] = 2;
            v.cpu.gpr[7] = base;
            v.cpu.gpr[6] = base + if protected { 4096 } else { 16 };
            v.cpu.gpr[3] = if invalid { 1 } else { base + 128 };
            v.cpu.gpr[8] = u64::MAX;
            v.cpu.gpr[9] = 1;
            v.image.mem[0x20080] = 15;
            v.cpu.set_flags(0x8d5);
            let outcome = v.run();
            assert_eq!((v.cpu.gpr[8], v.cpu.gpr[9]), (0, u64::MAX - 1));
            if !split && (invalid || protected) {
                let (delta, done) = if invalid { (20, 8) } else { (22, 9) };
                assert_eq!((v.ip, v.cpu.completed), (v.image.entry + delta, done));
            }
            (
                outcome,
                v.ip,
                v.cpu.gpr,
                v.cpu.flags(),
                v.cpu.fault,
                v.steps,
                v.image.mem[0x20000..0x21010].to_vec(),
            )
        };
        for (invalid, protected) in [(false, false), (true, false), (false, true)] {
            let fused = run(false, invalid, protected);
            assert_eq!(fused, run(true, invalid, protected));
            assert_eq!(fused.2[0], if invalid { u64::from(u32::MAX) } else { 15 });
            assert_eq!(fused.6[16], if invalid || protected { 0 } else { 15 });
        }
    }

    #[test]
    fn ring_steps_must_not_modify_any_address_or_mask_input() {
        use super::{Decoder, DecoderOptions, Emit};
        let eligible = |bytes: &[u8]| {
            let mut d = Decoder::with_ip(64, bytes, 4096, DecoderOptions::NONE);
            let first = d.decode();
            let matched = Emit::default().masked_update(&first, &mut d).unwrap();
            if !matched {
                assert_eq!((d.ip(), d.position()), (first.next_ip(), first.len()));
            }
            matched
        };
        for (reg, expected) in [(0xc0, false), (0xc1, true), (0xc6, false), (0xc7, false)] {
            assert_eq!(
                eligible(&[0x8b, 7, 0xff, reg, 0xff, 0xc8, 0x23, 6, 0x89, 7]),
                expected
            );
        }
        assert!(!eligible(&[
            0x8b, 7, 0xff, 0xc3, 0xff, 0xc8, 0x23, 0xc3, 0x89, 7
        ]));
        assert!(!eligible(&[
            0x8b, 7, 0x8b, 0x1e, 0xff, 0xc3, 0xff, 0xc8, 0x23, 0xc3, 0x89, 7
        ]));
        assert!(!eligible(&[
            0x8b, 7, 0x48, 0xff, 0xc6, 0x8b, 0x1e, 0xff, 0xc8, 0x23, 0xc3, 0x89, 7
        ]));
        assert!(!eligible(&[
            0x8b, 7, 0xff, 0xc8, 0x23, 6, 0xff, 0xc1, 0x89, 7
        ]));
        assert!(!eligible(&[
            0x8b, 7, 0xff, 0xc8, 0x83, 0xd1, 2, 0x23, 6, 0x89, 7
        ]));
    }
}
