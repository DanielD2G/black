use super::*;
use crate::native::Cpu;

impl Emit {
    pub(super) fn step_memory(
        &mut self,
        first: &Instruction,
        d: &mut Decoder<'_>,
        pointers: &mut PointerReads,
    ) -> Result<bool> {
        let reg = first.op0_register();
        if !matches!(first.mnemonic(), M::Inc | M::Dec)
            || first.op0_kind() != Op::Register
            || !(reg.is_gpr32() || reg.is_gpr64())
            || first.has_lock_prefix()
        {
            return Ok(false);
        }
        let pos = d.position();
        let next = d.decode();
        if !matches!(
            next.mnemonic(),
            M::Cmp | M::Add | M::Sub | M::And | M::Or | M::Xor
        ) || next.op0_kind() != Op::Register
            || next.op0_register() != reg
            || next.op1_kind() != Op::Memory
            || next.segment_prefix() != R::None
            || next.has_lock_prefix()
        {
            d.set_position(pos).unwrap();
            d.set_ip(first.next_ip());
            return Ok(false);
        }
        if next.memory_index() != R::None {
            pointers.indexed = Some(true);
        }
        self.get(A, slot(reg)?);
        self.forwarded = None;
        if let Some(previous) = self.flag_words.take() {
            self.fold_flags(first, previous, self.nzcv);
        }
        let step = self.words.len();
        let width = reg.size();
        self.alu_ready(first, width, Some(1))?;
        let mut flags = self.flag_words.take().unwrap();
        debug_assert_eq!(flags.start, step + 1);
        let writes = next.mnemonic() != M::Cmp;
        if writes
            && next.memory_base().full_register() != reg.full_register()
            && next.memory_index().full_register() != reg.full_register()
        {
            // An independent read needs the intermediate register only on a fault.
            debug_assert_eq!(flags.end + 1, self.words.len());
            flags.end = self.words.len();
        }
        self.count += 1;
        self.ip = next.ip();
        self.load(&next, 1, B)?;
        // Recompute the step from A before a refill can fault. Hits use OUT
        // directly and replace every arithmetic flag without consuming CF.
        let (site, offset, alternate) = self.misses.last_mut().unwrap();
        let insert = *offset + if *alternate { 6 } else { 0 };
        self.cold
            .splice(insert..insert, self.words[step..flags.end].iter().copied());
        *site -= flags.len();
        self.words.drain(flags);
        self.mov(A, OUT);
        self.alu_ready(&next, width, None)?;
        if writes {
            self.forwarded = Some((self.words.len(), slot(reg)?, OUT));
        }
        self.count += 1;
        Ok(true)
    }

    pub(super) fn fold_flags(
        &mut self,
        i: &Instruction,
        previous: std::ops::Range<usize>,
        nzcv: Option<M>,
    ) {
        // Only remove an earlier status update after lowering its non-faulting replacement.
        if i.mnemonic() == M::Lea {
            self.flag_words = Some(previous);
            return;
        }
        if i.op0_kind() != Op::Register
            || i.op1_kind() == Op::Memory
            || i.op0_register().is_segment_register()
        {
            return;
        }
        let overwrites_shift = matches!(i.mnemonic(), M::Sal | M::Shl | M::Shr | M::Sar)
            && shift_immediate(i, i.op0_register().size()).is_some_and(|n| n != 0);
        match i.mnemonic() {
            M::Add | M::Sub | M::Neg | M::And | M::Or | M::Xor | M::Test | M::Cmp => {}
            M::Mov | M::Movsx | M::Movzx | M::Movsxd | M::Not => {
                self.flag_words = Some(previous);
                return;
            }
            // Consecutive steps preserve the same incoming CF, including on a CMP miss.
            M::Inc | M::Dec if matches!(nzcv, Some(M::Inc | M::Dec)) => {}
            _ if overwrites_shift => {}
            _ => return,
        }
        let removed = previous.len();
        self.words.copy_within(previous.end.., previous.start);
        self.words.truncate(self.words.len() - removed);
        if let Some(current) = &mut self.flag_words {
            current.start -= removed;
            current.end -= removed;
        }
    }

    // One STP preserves the result byte for PF and operand XOR for AF in a single slot.
    pub(super) fn parity_pair(&mut self, result: u32, xor: u32) {
        self.emit(0x29000000 | ((PARITY * 2) << 15) | (xor << 10) | result)
    }

    pub(super) fn push_flags(&mut self, width: usize) {
        self.get(A, USER_FLAGS);
        self.pack_status(true);
        self.push(A, width);
    }

    pub(super) fn lahf(&mut self) {
        self.imm(A, 2);
        self.pack_status(false);
        self.emit(0x39000405); // strb w5, [x0, #1] (AH)
    }

    fn pack_status(&mut self, full: bool) {
        self.emit(0xa9482408); // ldp x8, x9, [x0, #128] (NZCV, parity)
        if full {
            self.words.extend_from_slice(&[
                0x5280404a, 0x2a0a00a5, // IF and reserved bit 1
                0x531c710a, 0x33150145, // V -> OF
            ]);
        }
        self.words.extend_from_slice(&[
            0x531e7d0a, 0x331a0545, // N,Z -> SF,ZF
            0x2a2803e8, 0x331d7505, // !C -> CF
            0xca49812a, 0x121c014a, 0x2a0a00a5, // bit 4 of (a ^ b ^ result)
            0x4a491129, 0x4a490929, 0x4a490529, 0x2a2903e9, 0x331e0125, // even parity
        ]);
    }

    pub(super) fn sahf(&mut self) {
        self.emit(0x39400405); // ldrb w5, [x0, #1] (AH)
        self.unpack_status(false);
    }

    pub(super) fn pop_flags(&mut self, width: usize) {
        self.get(VA, RSP);
        self.mem(A, width, true);
        self.imm(10, Cpu::UNSUPPORTED_FLAGS);
        self.rr(0x8a000000, 10, 10, A);
        let ok = self.words.len();
        self.emit(0);
        self.imm(10, 6);
        self.put(TRAP, 10);
        self.imm(10, self.count);
        self.put(DONE, 10);
        self.imm(0, self.ip);
        self.emit(RET);
        self.words[ok] = 0xb400000a | (((self.words.len() - ok) as u32) << 5);
        self.imm(10, Cpu::USER_FLAGS);
        self.rr(0x8a000000, 10, 10, A);
        if width == 2 {
            self.emit(0x79000000 | ((USER_FLAGS * 4) << 10) | 10);
        } else {
            self.put(USER_FLAGS, 10);
        }
        self.unpack_status(true);
        self.advance_stack(VA, width as u32);
        self.put(RSP, VA);
    }

    fn unpack_status(&mut self, full: bool) {
        self.emit(0x53061ca9); // SF,ZF
        if full {
            self.words.extend_from_slice(&[
                0x53020528, // N,Z
                0x530b2ca9, 0x33040128, // OF -> V
            ]);
        } else {
            self.get(8, FLAGS);
            self.emit(0x33020528); // bfi w8, w9, #30, #2 keeps V
        }
        self.words.extend_from_slice(&[
            0x2a2503ea, 0x33030148, // !CF -> C
            0x53020949, 0x121c00aa, 0xaa0a8129, // !PF and AF in the high word
            0xa9082408, // stp x8, x9, [x0, #128]
        ]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::vm;

    fn emitted(code: &[u8], fold: bool) -> usize {
        let mut e = Emit::default();
        for i in Decoder::new(64, code, DecoderOptions::NONE) {
            if !fold {
                e.flag_words = None;
                e.nzcv = None;
            }
            e.instruction(&i, &code[i.ip() as usize..i.next_ip() as usize])
                .unwrap();
        }
        e.words.len()
    }

    #[test]
    fn replaces_dead_status_within_register_sequences() {
        let code = [
            0xd3, 0xe8, // shr eax,cl
            0x89, 0xc2, // mov edx,eax
            0x01, 0xd0, // add eax,edx
            0xff, 0xc0, // inc eax
            0x83, 0xf8, 5, // cmp eax,5
            0x0f, 0x94, 0xc2, // sete dl
            0xc3,
        ];
        assert!(emitted(&code, true) + 16 <= emitted(&code, false));
        for count in [0, 1, 2, 31, 32] {
            let mut v = vm(&[&[0xb1, count][..], &code].concat());
            v.cpu.gpr[0] = 9;
            let expected = 2 * (9 >> (count % 32)) + 1;
            assert_eq!(v.run(), Ok(expected));
            assert_eq!(v.cpu.gpr[2], u64::from(expected == 5));
            assert_eq!(v.cpu.flags() & 1, u64::from(expected < 5));
        }
    }

    #[test]
    fn retains_status_for_carry_consumers_and_faults() {
        for next in [
            &[0x11, 0xd0][..],
            &[0xff, 0xc0],
            &[0xd3, 0xe0],
            &[0x03, 0x03],
            &[0x75, 0],
        ] {
            let code = [&[0xd1, 0xe8], next].concat();
            assert_eq!(emitted(&code, true), emitted(&code, false));
        }
        let mut v = vm(&[0xd1, 0xe8, 0x03, 0x03, 0xc3]);
        v.cpu.gpr[0] = 1;
        v.cpu.gpr[3] = 0;
        assert!(v.run().is_err());
        assert_eq!(v.ip, v.image.entry + 2);
        assert_eq!(v.cpu.flags() & 0x45, 0x45);
    }

    #[test]
    fn zero_comparisons_preserve_every_arithmetic_flag_and_the_operand() {
        for (bits, test, cmp) in [
            (8, &[0x84, 0xc0][..], &[0x80, 0x3b, 0][..]),
            (16, &[0x66, 0x85, 0xc0], &[0x66, 0x83, 0x3b, 0]),
            (32, &[0x85, 0xc0], &[0x83, 0x3b, 0]),
            (64, &[0x48, 0x85, 0xc0], &[0x48, 0x83, 0x3b, 0]),
        ] {
            let sign = 1u64 << (bits - 1);
            let mask = sign | (sign - 1);
            for op in [test, cmp] {
                // JA requires both !CF and !ZF.
                let mut v = vm(&[op, &[0x0f, 0x97, 0xc2, 0xc3]].concat());
                let p = v.image.gs + 0x400;
                for x in [0, 1, 3, 0x10, sign - 1, sign, sign + 1, mask] {
                    let raw = x | !mask;
                    v.cpu.gpr[0] = raw;
                    v.cpu.gpr[3] = p;
                    v.cpu.set_flags(0x8d5);
                    v.image.put64(p, raw).unwrap();
                    assert_eq!(v.run(), Ok(raw));
                    let parity = u64::from((x as u8).count_ones().is_multiple_of(2)) << 2;
                    let status = parity | u64::from(x == 0) << 6 | u64::from(x & sign != 0) << 7;
                    assert_eq!(v.cpu.flags() & 0x8d5, status, "op={op:x?} x={x:#x}");
                    assert_eq!(v.cpu.gpr[2] & 255, u64::from(x != 0));
                    assert_eq!(v.image.read64(p), Ok(raw));
                }
            }
        }
    }

    #[test]
    fn dead_zero_comparison_still_faults_before_flags_are_changed() {
        let mut v = vm(&[0x80, 0x3b, 0, 0x31, 0xc0, 0xc3]); // cmp byte [rbx],0; xor eax,eax
        v.cpu.gpr[3] = 0;
        v.cpu.set_flags(0x8d5);
        assert!(v.run().unwrap_err().contains("memory access"));
        assert_eq!(v.ip, v.image.entry);
        assert_eq!(v.cpu.flags() & 0x8d5, 0x8d5);
    }

    #[test]
    fn untaken_branches_keep_next_ip_at_the_arm_immediate_boundary() {
        for delta in [-4096i32, -4095, -127, 0, 127, 4095, 4096] {
            let mut code = vec![0x85, 0xc0, 0x0f, 0x84]; // test eax,eax; je rel32
            code.extend(delta.to_le_bytes());
            code.push(0xc3);
            let mut v = vm(&code);
            v.cpu.gpr[0] = 37;
            assert_eq!(v.run(), Ok(37), "delta={delta}");
        }
    }

    #[test]
    fn near_branches_observe_the_full_flags_and_exit_budget() {
        for cc in 0..16 {
            for flags in [0u64, 1, 4, 0x40, 0x80, 0x800, 0x8d5] {
                let has = |mask| flags & mask != 0;
                let below = has(1);
                let zero = has(0x40);
                let less = has(0x80) != has(0x800);
                let positive = [
                    has(0x800),
                    below,
                    zero,
                    below || zero,
                    has(0x80),
                    has(4),
                    less,
                    less || zero,
                ];
                let taken = positive[(cc >> 1) as usize] != (cc & 1 != 0);
                for disp in [128i32, 255, 4095, 4096, i32::MAX] {
                    let mut code = vec![0x0f, 0x80 | cc];
                    code.extend(disp.to_le_bytes());
                    let mut v = vm(&code);
                    v.cpu.set_flags(flags);
                    v.limit = 1;
                    assert_eq!(v.run().unwrap_err(), "dispatch limit");
                    assert_eq!(
                        v.ip,
                        v.image.entry + 6 + if taken { disp as u64 } else { 0 }
                    );
                    assert_eq!((v.cpu.flags(), v.steps, v.blocks), (flags | 0x202, 1, 1));
                }
            }
        }
    }

    #[test]
    fn near_branches_key_both_exits_by_their_full_guest_address() {
        let code = [0x85, 0xc0, 0x0f, 0x84, 0, 0, 1, 0, 0xb8, 11, 0, 0, 0, 0xc3];
        for chain in [false, true] {
            let mut v = vm(&code);
            let next = v.image.entry + 8;
            let target = next + 65536;
            assert_eq!(
                crate::native::Dispatch::index(next),
                crate::native::Dispatch::index(target)
            );
            v.image.exec.push(target..target + 6);
            v.image
                .put64(target, u64::from_le_bytes([0xb8, 23, 0, 0, 0, 0xc3, 0, 0]))
                .unwrap();
            v.chain = chain;
            for n in [0, 1, 0, 7, 1, 0] {
                v.cpu.gpr[0] = n;
                assert_eq!(v.run(), Ok(if n == 0 { 23 } else { 11 }));
            }
        }
    }

    #[test]
    fn arithmetic_conditions_match_restoring_saved_status() {
        for op in [
            [0x38, 0xd8],
            [0x84, 0xd8],
            [0x84, 0xe4],
            [0x39, 0xd8],
            [0x85, 0xd8],
            [0x01, 0xd8],
            [0x29, 0xd8],
            [0x31, 0xd8],
            [0xff, 0xc8],
            [0xff, 0xc0],
            [0xf7, 0xd8],
        ] {
            for cc in 0..16 {
                let run = |pad: &[u8], a, b| {
                    let code = [&op[..], pad, &[0x70 | cc, 2, 0xb2, 1, 0xc3]].concat();
                    let mut v = vm(&code);
                    v.cpu.gpr[0] = a;
                    v.cpu.gpr[2] = 0;
                    v.cpu.gpr[3] = b;
                    v.cpu.set_flags(a & 1);
                    v.run().unwrap();
                    (v.cpu.gpr[2], v.cpu.flags())
                };
                for (a, b) in [
                    (0, 0),
                    (0, 1),
                    (0x7fff_ffff, 1),
                    (0x8000_0000, 1),
                    (0xffff_ffff, 1),
                ] {
                    assert_eq!(run(&[], a, b), run(&[0x90], a, b), "op={op:x?} cc={cc}");
                }
            }
        }
    }

    #[test]
    fn cpuid_advertises_lahf_and_sahf_in_long_mode() {
        let mut v = vm(&[0x0f, 0xa2, 0xc3]);
        v.cpu.gpr[0] = 0x8000_0001;
        assert_eq!(v.run(), Ok(0));
        assert_eq!(v.cpu.gpr[1] & 1, 1);
        assert_eq!(v.cpu.gpr[2] & (1 << 29), 1 << 29);
    }

    #[test]
    fn lahf_reads_every_parity_byte_and_updates_only_ah() {
        let rax = 0xdead_beef_0123_ff45;
        for byte in 0..=255u64 {
            let mut v = vm(&[0x9f, 0xc3]);
            v.cpu.gpr[0] = rax;
            let status = (byte & 0xc1) | ((byte & 0x20) >> 1);
            let other = Cpu::USER_FLAGS | ((byte & 8) << 8);
            v.cpu.set_flags(status | other);
            v.cpu.parity = byte | (((byte ^ status) & 0x10) << 32);
            let pf = u64::from(byte.count_ones().is_multiple_of(2)) << 2;
            let ah = status | pf | 2;
            assert_eq!(v.run(), Ok((rax & !0xff00) | (ah << 8)), "{byte:#x}");
            assert_eq!(v.cpu.flags(), 0x200 | other | ah);
        }
    }

    #[test]
    fn sahf_accepts_every_ah_and_preserves_rax_overflow_and_control_flags() {
        for byte in 0..=255u64 {
            for other in [0, Cpu::USER_FLAGS | 0x800] {
                let mut v = vm(&[0x9e, 0x9c, 0x5a, 0xc3]); // sahf; pushfq; pop rdx; ret
                let rax = 0xdead_beef_0123_0045 | (byte << 8);
                v.cpu.gpr[0] = rax;
                v.cpu.set_flags(other | (!byte & 0xd5));
                let expected = 0x202 | other | (byte & 0xd5);
                assert_eq!(v.run(), Ok(rax), "{byte:#x}");
                assert_eq!(v.cpu.flags(), expected);
                assert_eq!(v.cpu.gpr[2], expected);
            }
        }
    }

    #[test]
    fn pushfq_popfq_round_trip_user_flags_and_mask_privileged_bits() {
        let bits = [0, 2, 4, 6, 7, 10, 11, 14, 21];
        for pattern in 0..1u32 << bits.len() {
            let mut value = 0u64;
            for (i, bit) in bits.iter().enumerate() {
                value |= u64::from((pattern >> i) & 1) << bit;
            }
            let mut v = vm(&[0x53, 0x9d, 0x9c, 0x58, 0xc3]); // push rbx; popfq; pushfq; pop rax
            v.cpu.gpr[3] = value | 0xffff_ffff_ffd9_b028;
            v.split_stores = pattern & 1 != 0;
            let expected = value | 0x202;
            assert_eq!(v.run(), Ok(expected), "pattern {pattern:#x}");
            assert_eq!(v.cpu.flags(), expected);
            assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
            assert_eq!(v.image.read64(v.image.stack - 8), Ok(expected));
        }
    }

    #[test]
    fn restored_flags_drive_setcc_and_adc() {
        for f in [0, 1, 4, 0x40, 0x80, 0x800, 0x8d5] {
            let mut v = vm(&[
                0x53, 0x9d, 0x9c, 0x5e, // restore and snapshot in RSI
                0x0f, 0x92, 0xc0, 0x0f, 0x9a, 0xc4, // setb al; setp ah
                0x0f, 0x94, 0xc1, 0x0f, 0x98, 0xc5, // sete cl; sets ch
                0x0f, 0x90, 0xc2, 0x48, 0x83, 0xd7, 0, 0xc3, // seto dl; adc rdi,0
            ]);
            v.cpu.gpr[3] = f;
            assert_eq!(v.run(), Ok((f & 1) | ((f & 4) << 6)));
            assert_eq!(v.cpu.gpr[1], ((f & 0x40) >> 6) | ((f & 0x80) << 1));
            assert_eq!(v.cpu.gpr[2], f >> 11);
            assert_eq!(v.cpu.gpr[6], f | 0x202);
            assert_eq!(v.cpu.gpr[7], f & 1);
        }
    }

    #[test]
    fn pushfq_matches_arithmetic_at_all_widths() {
        for (width, prefix) in [(8, &[][..]), (16, &[0x66]), (32, &[]), (64, &[0x48])] {
            let sign = 1u64 << (width - 1);
            let mask = u64::MAX >> (64 - width);
            for (op, carry) in [(0x00, 0), (0x10, 1), (0x18, 1), (0x28, 0), (0x38, 0)] {
                let code = [prefix, &[op + u8::from(width != 8), 0xd8, 0x9c, 0x58, 0xc3]].concat();
                for (a, b) in [
                    (0, 1),
                    (15, 1),
                    (16, 1),
                    (sign - 1, 1),
                    (sign, 1),
                    (mask, mask),
                ] {
                    let sub = op >= 0x18;
                    let math = |a: i128, b: i128| if sub { a - b - carry } else { a + b + carry };
                    let signed = |x: u64| (x ^ sign) as i128 - sign as i128;
                    let total = math(a as i128, b as i128);
                    let out = total as u64 & mask;
                    let expected = 0x202
                        | u64::from(!(0..=mask as i128).contains(&total))
                        | (u64::from((out as u8).count_ones().is_multiple_of(2)) << 2)
                        | ((a ^ b ^ out) & 0x10)
                        | (u64::from(out == 0) << 6)
                        | (u64::from(out & sign != 0) << 7)
                        | (u64::from(math(signed(a), signed(b)) != signed(out)) << 11);
                    let mut v = vm(&code);
                    v.cpu.set_flags(carry as u64);
                    v.cpu.gpr[0] = a;
                    v.cpu.gpr[3] = b;
                    assert_eq!(v.run(), Ok(expected), "{width} {op:#x} {a:#x} {b:#x}");
                    assert_eq!(v.cpu.flags(), expected);
                }
            }
        }
    }

    #[test]
    fn toggling_cpuid_and_restoring_flags_across_arithmetic() {
        let mut v = vm(&[
            0x9c, 0x58, 0x50, // save original flags on stack
            0x35, 0, 0, 0x20, 0, 0x50, 0x9d, // toggle ID through EAX
            0x9c, 0x5b, 0x31, 0xc0,
            0x9d, // read changed flags, clear arithmetic state, restore
            0x9c, 0x58, 0xc3,
        ]);
        v.cpu.set_flags(0x8d5);
        assert_eq!(v.run(), Ok(0xad7));
        assert_eq!(v.cpu.gpr[3], 0x20_0ad7);
        assert_eq!(v.cpu.flags(), 0xad7);
    }

    #[test]
    fn only_nonzero_shifts_replace_status_across_lea() {
        for (op, count, value, flags) in [
            (&[0xc1, 0xe0, 32][..], 1, 1, 0x297),
            (&[0x48, 0xc1, 0xf8, 64], 1, 1, 0x297),
            (&[0xd3, 0xe8], 32, 1, 0x297),
            (&[0xc1, 0xe0, 33], 0, 2, 0x202),
            (&[0x48, 0xc1, 0xe8, 65], 0, 0, 0x247),
            (&[0xd3, 0xf8], 1, 0, 0x247),
        ] {
            let mut v = vm(&[
                &[0xb1, count, 0x83, 0xf8, 5, 0x8d, 0x58, 7][..],
                op,
                &[0xc3],
            ]
            .concat());
            v.cpu.gpr[0] = 1;
            v.run().unwrap();
            assert_eq!(
                (v.cpu.gpr[0], v.cpu.gpr[3], v.cpu.flags()),
                (value, 8, flags),
                "{op:x?}"
            );
        }
    }

    #[test]
    fn arithmetic_immediates_keep_carry_and_overflow() {
        for (op, initial, value, flags) in [
            (&[0x83, 0xc0, 1][..], 0x7fff_ffff, 0x8000_0000u64, 0xa96),
            (&[0x48, 0x83, 0xe8, 1], 0, u64::MAX, 0x297),
            (&[0x48, 0x81, 0xf8, 0xe1, 0x0f, 0, 0], 4065, 4065, 0x246),
            (&[0x48, 0xff, 0xc8], 1, 0, 0x247),
            (&[0xff, 0xc0], 0xffff_ffff, 0, 0x257),
        ] {
            let mut v = vm(&[op, &[0xc3]].concat());
            v.cpu.set_flags(1);
            v.cpu.gpr[0] = initial;
            v.run().unwrap();
            assert_eq!((v.cpu.gpr[0], v.cpu.flags()), (value, flags), "{op:x?}");
        }
    }

    #[test]
    fn auxiliary_carry_tracks_immediate_and_atomic_operations() {
        for (op, value, wanted) in [
            (&[0x83, 0xc0, 1][..], 15, 0x212), // add eax, 1
            (&[0x83, 0xc0, 16], 15, 0x202),
            (&[0xff, 0xc0], 15, 0x213), // inc eax preserves CF
            (&[0xff, 0xc8], 16, 0x217),
            (&[0xf7, 0xd8], 1, 0x297),        // neg eax
            (&[0xf0, 0xff, 0x07], 15, 0x213), // lock inc dword ptr [rdi]
            (&[0xf0, 0xff, 0x0f], 16, 0x217),
            (&[0xf0, 0x01, 0x1f], 15, 0x212), // lock add [rdi], ebx
            (&[0xf0, 0x29, 0x1f], 16, 0x216),
            (&[0xf0, 0x0f, 0xc1, 0x1f], 15, 0x212), // lock xadd [rdi], ebx
        ] {
            let mut v = vm(&[op, &[0x9c, 0x58, 0xc3]].concat());
            let address = v.image.gs + 0x500;
            v.cpu.gpr[7] = address;
            v.image.put64(address, value).unwrap();
            v.cpu.gpr[0] = value;
            v.cpu.gpr[3] = 1;
            v.cpu.set_flags(1);
            assert_eq!(v.run(), Ok(wanted), "{op:x?}");
        }
    }

    #[test]
    fn faults_leave_flags_and_stack_unchanged() {
        for op in [0x9c, 0x9d] {
            let mut v = vm(&[0x48, 0x89, 0xdc, op, 0xc3]);
            v.cpu.set_flags(0x8d5);
            v.cpu.gpr[3] = 16;
            assert!(v.run().is_err());
            assert_eq!(v.cpu.gpr[4], 16);
            assert_eq!(v.cpu.flags(), 0xad7);
        }
        for flag in [1 << 8, 1 << 18] {
            let mut v = vm(&[0x53, 0x9d, 0xc3]);
            v.cpu.set_flags(0x41);
            v.cpu.gpr[3] = flag;
            assert!(v.run().unwrap_err().contains("alignment-check"));
            assert_eq!(v.cpu.gpr[4], v.image.stack - 8);
            assert_eq!(v.cpu.flags(), 0x243);
        }
    }

    #[test]
    fn fresh_flags_and_zero_source_bit_scans_preserve_full_destination() {
        let mut v = vm(&[0x9c, 0x58, 0xc3]);
        assert_eq!(v.run(), Ok(0x202));
        for op in [0xbc, 0xbd] {
            for n in [0, 0x1000] {
                let mut v = vm(&[0x0f, op, 0xc6, 0xc3]);
                v.cpu.gpr[0] = u64::MAX;
                v.cpu.gpr[6] = n;
                assert_eq!(v.run(), Ok(if n == 0 { u64::MAX } else { 12 }));
                assert_eq!(v.cpu.flags() & 0x40 != 0, n == 0);
            }
        }
    }

    #[test]
    fn unconditional_repeat_prefixes_use_the_entire_count() {
        for prefix in [0xf2, 0xf3] {
            for op in [0xa4, 0xaa] {
                for split in [false, true] {
                    let mut v = vm(&[0xb9, 8, 0, 0, 0, prefix, op, 0xc3]);
                    v.split_stores = split;
                    let p = v.image.gs + 0x400;
                    let value = 0x0807060504030201;
                    v.image.put64(p, value).unwrap();
                    v.cpu.gpr[0] = 0xaa;
                    v.cpu.gpr[6] = p;
                    v.cpu.gpr[7] = p + 32;
                    v.run().unwrap();
                    assert_eq!(v.cpu.gpr[1], 0);
                    assert_eq!(v.cpu.gpr[7], p + 40);
                    assert_eq!(
                        v.image.read64(p + 32),
                        Ok(if op == 0xa4 {
                            value
                        } else {
                            0xaaaa_aaaa_aaaa_aaaa
                        })
                    );
                }
            }
        }
    }

    #[test]
    fn direction_controls_overlapping_rep_moves_and_stores() {
        for split in [true, false] {
            let mut v = vm(&[
                0x53, 0x9d, 0xb9, 4, 0, 0, 0, 0xf3, 0xa4, 0xfc, 0x9c, 0x58, 0xc3,
            ]);
            v.split_stores = split;
            let p = v.image.gs + 0x400;
            v.image.put64(p, 0x0807060504030201).unwrap();
            v.cpu.gpr[3] = Cpu::DF | 1;
            v.cpu.gpr[6] = p + 4;
            v.cpu.gpr[7] = p + 3;
            assert_eq!(v.run(), Ok(0x203));
            assert_eq!(v.image.read64(p), Ok(0x0807060505050505));
            assert_eq!(&v.cpu.gpr[6..8], &[p, p - 1]);
            let mut v = vm(&[0xfd, 0xb9, 3, 0, 0, 0, 0xf3, 0x66, 0xab, 0x9c, 0x58, 0xc3]);
            v.split_stores = split;
            let p = v.image.gs + 0x400;
            v.image.put64(p, 0).unwrap();
            v.cpu.gpr[0] = 0x1234;
            v.cpu.gpr[7] = p + 4;
            assert_eq!(v.run().unwrap() & Cpu::DF, Cpu::DF);
            assert_eq!(v.image.read64(p), Ok(0x123412341234));
            assert_eq!(v.cpu.gpr[7], p - 2);
        }
    }

    #[test]
    fn adjacent_steps_discard_only_flags_replaced_without_reading_carry() {
        let chain = [
            0x48, 0xff, 0xca, // dec rdx
            0xff, 0xc7, // inc edi
            0xff, 0xc8, // dec eax
        ];
        assert_eq!(emitted(&chain, true) + 12, emitted(&chain, false));
        for bytes in [
            &[0x01, 0xd0, 0xff, 0xc1][..],               // add eax,edx / inc ecx
            &[0xff, 0xc0, 0x11, 0xd1],                   // inc eax / adc ecx,edx
            &[0xff, 0xc0, 0xff, 0x09],                   // inc eax / dec [rcx]
            &[0xff, 0xc0, 0x0f, 0x92, 0xc1, 0xff, 0xca], // inc eax / setc cl / dec edx
        ] {
            assert_eq!(emitted(bytes, true), emitted(bytes, false));
        }
        for carry in [0, 1] {
            let mut v = vm(&[&chain[..], &[0x9c, 0x58, 0xc3]].concat());
            v.cpu.set_flags(carry);
            v.cpu.gpr[0] = 0x8000_0000;
            v.cpu.gpr[7] = u64::MAX;
            assert_eq!(v.run().unwrap() & 0x8d5, 0x814 | carry);
            assert_eq!(v.cpu.gpr[7], 0);
            assert_eq!(v.cpu.gpr[2], u64::MAX);
        }
    }

    #[test]
    fn step_chain_preserves_carry_and_latest_flags_at_a_compare_fault() {
        for split in [false, true] {
            for (x, carry) in [(0, 1), (1, 0)] {
                let mut v = vm(&[
                    0x83, 0xeb, 1, // sub ebx,1
                    0xff, 0xc0, // inc eax
                    0x48, 0xff, 0xc8, // dec rax
                    0xff, 0xc7, // inc edi
                    0x3b, 0x3e, // cmp edi,[rsi]
                ]);
                v.split_stores = split;
                v.cpu.set_flags(carry ^ 1);
                v.cpu.gpr[0] = u64::MAX;
                v.cpu.gpr[7] = 0x7fff_ffff;
                v.cpu.gpr[3] = x;
                v.cpu.gpr[6] = 0x6700_0000_0000;
                assert!(v.run().is_err());
                assert_eq!(v.ip, v.image.entry + 10);
                assert_eq!((v.cpu.fault, v.cpu.completed), (v.cpu.gpr[6], 4));
                assert_eq!(v.cpu.gpr[0], u64::MAX);
                assert_eq!(v.cpu.gpr[7], 0x8000_0000);
                assert_eq!(v.cpu.flags() & 0x8d5, 0x894 | carry);
            }
        }
    }

    #[test]
    fn step_compare_keeps_updated_indices_and_flags_on_memory_faults() {
        for wide in [false, true] {
            let size = if wide { 8 } else { 4 };
            for decrement in [false, true] {
                for scaled in [false, true] {
                    let mut code = vec![];
                    if wide {
                        code.push(0x48);
                    }
                    code.extend([0xff, if decrement { 0xc8 } else { 0xc0 }]);
                    let fault_ip = code.len() as u64;
                    if wide {
                        code.push(0x48);
                    }
                    if scaled {
                        code.extend([0x3b, 0x04, 0x86]);
                    } else {
                        code.extend([0x3b, 0x06]);
                    }
                    code.extend([0x0f, 0x92, 0xc1, 0x0f, 0xb6, 0xc1, 0xc3]);
                    let mut decoder = Decoder::new(64, &code, 0);
                    let first = decoder.decode();
                    let mut e = Emit::default();
                    let mut pointers = PointerReads::default();
                    assert!(e.step_memory(&first, &mut decoder, &mut pointers).unwrap());
                    assert_eq!(e.count, 2);
                    assert_eq!(pointers.indexed == Some(true), scaled);
                    for (input, flags) in [
                        (0u64, 0),
                        (0x7fff_ffff, 1),
                        (0x8000_0000, 0x8d5),
                        (i64::MAX as u64, 0),
                        (i64::MIN as u64, 1),
                        (u64::MAX, 0x8d5),
                    ] {
                        let updated = if decrement {
                            input.wrapping_sub(1)
                        } else {
                            input.wrapping_add(1)
                        };
                        let updated = if wide {
                            updated
                        } else {
                            u64::from(updated as u32)
                        };
                        for available in [0, size - 1, size, 32] {
                            let run = |split| {
                                let mut v = vm(&code);
                                let offset = v.image.mem.len();
                                v.image.mem.resize(offset + 4096, 0x80);
                                let start = 0x6512_0000_0000u64;
                                v.image.windows.push(crate::pe::Window {
                                    start,
                                    size: 4096,
                                    offset,
                                    protection: 2,
                                });
                                let addr = start + 4096 - available;
                                v.cpu.gpr[0] = input;
                                v.cpu.gpr[6] = if scaled {
                                    addr.wrapping_sub(updated.wrapping_mul(4))
                                } else {
                                    addr
                                };
                                v.cpu.set_flags(flags);
                                v.split_stores = split;
                                let result = v.run();
                                if available < size {
                                    assert!(result.is_err());
                                    assert_eq!(
                                        (v.ip, v.cpu.fault, v.cpu.completed),
                                        (v.image.entry + fault_ip, addr, 1)
                                    );
                                    assert_eq!(v.cpu.gpr[0], updated);
                                    assert_eq!(v.cpu.flags() & 1, flags & 1);
                                } else {
                                    let bound = if wide {
                                        0x8080_8080_8080_8080
                                    } else {
                                        0x8080_8080
                                    };
                                    assert_eq!(result, Ok(u64::from(updated < bound)));
                                }
                                (v.ip, v.cpu)
                            };
                            assert_eq!(run(false), run(true));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn step_memory_defers_register_publication_only_for_independent_reads() {
        for (address, independent) in [
            (&[0x06][..], true),
            (&[0x04, 0x8e], true),
            (&[0x00], false),
            (&[0x04, 0x86], false),
        ] {
            let code = [&[0xff, 0xc8, 0x23][..], address].concat();
            let mut d = Decoder::new(64, &code, 0);
            let first = d.decode();
            let mut e = Emit::default();
            assert!(
                e.step_memory(&first, &mut d, &mut PointerReads::default())
                    .unwrap()
            );
            let store = 0xf9000000 | OUT;
            assert_eq!(
                e.words.iter().filter(|&&w| w == store).count(),
                if independent { 1 } else { 2 }
            );
            assert_eq!(
                e.cold.iter().filter(|&&w| w == store).count(),
                usize::from(independent)
            );
        }
    }

    #[test]
    fn step_memory_writes_match_unfused_reads_on_hits_and_faults() {
        for op in [0x03, 0x2b, 0x23, 0x0b, 0x33] {
            for wide in [false, true] {
                for dec in [false, true] {
                    for indexed in [false, true] {
                        let mut code = vec![0x41, 0x8b, 0x10];
                        if wide {
                            code.push(0x48);
                        }
                        code.extend([0xff, if dec { 0xc8 } else { 0xc0 }]);
                        let fault_ip = code.len() as u64;
                        if wide {
                            code.push(0x48);
                        }
                        code.push(op);
                        if indexed {
                            code.extend([0x04, 0x86]);
                        } else {
                            code.push(0x06);
                        }
                        code.extend([0x48, 0x89, 0xc1, 0xc3]);
                        for (input, flags) in [
                            (1u64, 0),
                            (0, 1),
                            (0x8000_0000, 0x8d5),
                            (i64::MIN as u64, 1),
                            (u64::MAX, 0),
                        ] {
                            let step = if dec {
                                input.wrapping_sub(1)
                            } else {
                                input.wrapping_add(1)
                            };
                            let step = if wide { step } else { u64::from(step as u32) };
                            for fault in [false, true] {
                                let run = |split| {
                                    let mut v = vm(&code);
                                    let p = v.image.gs + 0x480;
                                    v.image.put64(p, 0xff00_0000_7fff_fff0).unwrap();
                                    let address = if fault { 0 } else { p };
                                    v.cpu.gpr[0] = input;
                                    v.cpu.gpr[8] = p;
                                    v.cpu.gpr[6] = if indexed {
                                        address.wrapping_sub(step.wrapping_mul(4))
                                    } else {
                                        address
                                    };
                                    v.cpu.set_flags(flags);
                                    v.split_stores = split;
                                    assert_eq!(v.run().is_err(), fault);
                                    if fault {
                                        assert_eq!(
                                            (v.ip, v.cpu.fault, v.cpu.completed),
                                            (v.image.entry + fault_ip, 0, 2)
                                        );
                                        assert_eq!(v.cpu.gpr[0], step);
                                        assert_eq!(v.cpu.flags() & 1, flags & 1);
                                    } else {
                                        assert_eq!(v.cpu.gpr[0], v.cpu.gpr[1]);
                                    }
                                    (v.ip, v.cpu)
                                };
                                assert_eq!(run(false), run(true), "{code:x?}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn step_memory_rejects_other_operands_and_incomplete_reads() {
        for bytes in [
            &[0xff, 0xc0, 0x3b][..],
            &[0xff, 0xc8, 0x13, 0x06],
            &[0xff, 0xc8, 0x1b, 0x06],
            &[0xff, 0xc8, 0x21, 0x06],
            &[0xff, 0xc8, 0x23, 0x0e],
            &[0xff, 0xc0, 0x3b, 0x0e],
            &[0xff, 0xc0, 0x3b, 0xc0],
            &[0xff, 0xc0, 0x39, 0x06],
            &[0xff, 0xc0, 0x65, 0x3b, 0x06],
            &[0xff, 0xc0, 0x48, 0x3b, 0x06],
            &[0x66, 0xff, 0xc0, 0x66, 0x3b, 0x06],
        ] {
            let mut d = Decoder::new(64, bytes, 0);
            let first = d.decode();
            let mut e = Emit::default();
            assert!(
                !e.step_memory(&first, &mut d, &mut PointerReads::default())
                    .unwrap()
            );
            assert_eq!((d.position(), d.ip()), (first.len(), first.next_ip()));
            assert!(e.words.is_empty() && e.cold.is_empty());
        }
    }

    #[test]
    fn saved_zero_tracks_reads_and_fails_closed_on_unrelated_instructions() {
        for (ops, eligible) in [
            (&[0x8b, 0x0e][..], true),
            (
                &[
                    0x48, 0x63, 0xc8, 0x48, 0x8b, 0x1e, 0xf3, 0x0f, 0x10, 0x04, 0x8b,
                ],
                true,
            ),
            (&[0xf2, 0x0f, 0x10, 0x46, 0x08], true),
            (&[0x48, 0x8d, 0x4e, 0x08], true),
            (&[0x89, 0x06], false),
            (&[0x9f, 0x89, 0xc1], false),
            (&[0xff, 0xc0, 0x89, 0xc1], false),
            (&[0x0f, 0x2f, 0xc1, 0x89, 0xc1], false),
        ] {
            let code = [&[0x83, 0xf8, 1][..], ops, &[0x74, 2]].concat();
            let mut e = Emit::default();
            for i in Decoder::new(64, &code, 0) {
                e.instruction(&i, &[]).unwrap();
            }
            assert_eq!(
                matches!(e.jcc, Some((Branch::SavedZero(true), _, _))),
                eligible,
                "{ops:x?}"
            );
        }
    }

    #[test]
    fn saved_zero_matches_restored_status_for_primary_alternate_and_failed_reads() {
        for cmp in [&[0x85, 0xc0][..], &[0x80, 0x3f, 0]] {
            for branch in [0x74, 0x75] {
                for value in [0, 1, 0x80] {
                    for fault in [false, true] {
                        let run = |pad: &[u8]| {
                            let loads = [
                                0x48, 0x63, 0xc8, 0x48, 0x8b, 0x1e, 0xf3, 0x0f, 0x10, 0x04, 0x8b,
                            ];
                            let prime = [0x47, 0x8b, 0x1c, 0x08]; // mov r11d,[r8+r9]
                            let code = [&prime[..], cmp, &loads, pad, &[branch, 2, 0xb2, 1, 0xc3]]
                                .concat();
                            let mut v = vm(&code);
                            let p = v.image.gs + 0x480;
                            // Seed a distinct indexed view before reading through the primary one.
                            let offset = v.image.mem.len();
                            v.image.mem.resize(offset + 4096, 0);
                            let start = 0x6200_0000_0000;
                            v.image.windows.push(crate::pe::Window {
                                start,
                                offset,
                                size: 4096,
                                protection: 2,
                            });
                            v.cpu.gpr[8] = start;
                            v.cpu.gpr[9] = 0;
                            let address = if fault { 0 } else { p + 16 };
                            v.image.put64(p, address.wrapping_sub(4 * value)).unwrap();
                            v.image.put64(p + 8, value).unwrap();
                            v.image.put64(p + 16, 0x12345678).unwrap();
                            v.cpu.gpr[0] = value;
                            v.cpu.gpr[2] = 0;
                            v.cpu.gpr[6] = p;
                            v.cpu.gpr[7] = p + 8;
                            v.cpu.set_flags(0x8d5);
                            assert_eq!(v.run().is_err(), fault);
                            if fault {
                                assert_eq!(
                                    (v.ip, v.cpu.fault, v.cpu.completed),
                                    (
                                        v.image.entry + prime.len() as u64 + cmp.len() as u64 + 6,
                                        0,
                                        4
                                    )
                                );
                            } else {
                                assert_eq!(
                                    v.cpu.gpr[2],
                                    u64::from((branch == 0x74) != (value == 0))
                                );
                                assert_eq!(v.cpu.ymm[0][0], 0x12345678);
                            }
                            (v.cpu.gpr, v.cpu.flags(), v.cpu.ymm)
                        };
                        assert_eq!(run(&[]), run(&[0x90]));
                    }
                }
            }
        }
    }

    #[test]
    fn saved_zero_loop_back_obeys_block_budget_and_exit() {
        for (branch, x) in [(0x74, 0), (0x75, 1)] {
            for stay in [true, false] {
                let mut v = vm(&[0x85, 0xc0, 0x8b, 0x0e, branch, 0xfa, 0xc3]);
                v.cpu.gpr[0] = x ^ u64::from(!stay);
                v.cpu.gpr[6] = v.image.gs + 0x480;
                v.limit = 5;
                if stay {
                    assert_eq!(v.run().unwrap_err(), "dispatch limit");
                    assert_eq!((v.ip, v.blocks, v.steps), (v.image.entry, 5, 15));
                } else {
                    assert_eq!(v.run().unwrap(), x ^ 1);
                }
            }
        }
    }
}
