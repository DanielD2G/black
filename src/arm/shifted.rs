use super::*;

impl Emit {
    pub(super) fn shifted_logic(
        &mut self,
        first: &Instruction,
        d: &mut Decoder<'_>,
    ) -> Result<bool> {
        let tmp = first.op0_register();
        let src = first.op1_register();
        if first.mnemonic() != M::Mov
            || first.op0_kind() != Op::Register
            || first.op1_kind() != Op::Register
            || !(tmp.is_gpr32() || tmp.is_gpr64())
            || src == tmp
            || !src.is_gpr()
            || src.size() != tmp.size()
        {
            return Ok(false);
        }
        let pos = d.position();
        let mut sequence = || {
            let shift = d.decode();
            if shift.op0_kind() != Op::Register || shift.op0_register() != tmp {
                return None;
            }
            let mode = match shift.mnemonic() {
                M::Sal | M::Shl => 0,
                M::Shr => 1,
                M::Sar => 2,
                _ => return None,
            };
            let amount = shift_immediate(&shift, tmp.size())?;
            if amount == 0 {
                return None;
            }
            let logic = d.decode();
            if logic.op0_kind() != Op::Register
                || logic.op1_kind() != Op::Register
                || logic.has_lock_prefix()
                || (logic.op0_register(), logic.op1_register()) != (tmp, src)
                    && (logic.op0_register(), logic.op1_register()) != (src, tmp)
            {
                return None;
            }
            let op = match logic.mnemonic() {
                M::Xor => 0xca000000,
                M::Or => 0xaa000000,
                M::And => 0xea000000,
                _ => return None,
            };
            Some((logic, op, mode << 22 | amount << 10))
        };
        let Some((logic, op, shift)) = sequence() else {
            d.set_position(pos).unwrap();
            d.set_ip(first.next_ip());
            return Ok(false);
        };
        let mask = if tmp.is_gpr32() { 0x7fffffff } else { u32::MAX };
        let previous = self.flag_words.take();
        self.saved_zero = None;
        let dst = slot(logic.op0_register())?;
        self.get(OUT, slot(src)?);
        if logic.op0_register() == tmp {
            self.rr(op & mask | shift, OUT, OUT, OUT);
        } else {
            // The shifted value survives in the guest when the original register is overwritten.
            self.rr(0xaa000000 & mask | shift, B, 31, OUT);
            self.put(slot(tmp)?, B);
            self.rr(op & mask, OUT, OUT, B);
        }
        self.alu_status(&logic, 0, OUT, mask);
        self.put(dst, OUT);
        if let Some(previous) = previous {
            self.fold_flags(&logic, previous, None);
        }
        self.forwarded = Some((self.words.len(), dst, OUT));
        self.ip = logic.ip();
        self.count += 3;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::vm;

    #[test]
    fn shifted_operands_match_individual_operations() {
        let run = |bytes: &[u8], split, input: u64| {
            let mut v = vm(bytes);
            v.split_stores = split;
            v.cpu.gpr[0] = !input;
            v.cpu.gpr[2] = input;
            v.run().unwrap();
            (v.cpu.gpr, v.cpu.flags(), v.steps)
        };
        for wide in [false, true] {
            for shift in [0xe0, 0xe8, 0xf8] {
                for op in [0x31, 0x09, 0x21] {
                    for dst in [0xd0, 0xc2] {
                        let mut code = vec![0x83, 0xf9, 0x07];
                        for ins in [&[0x89, 0xd0][..], &[0xc1, shift, 13], &[op, dst]] {
                            if wide {
                                code.push(0x48);
                            }
                            code.extend_from_slice(ins);
                        }
                        code.push(0xc3);
                        for input in [0, 1, 0x8a5711339ab71234u64, u64::MAX] {
                            assert_eq!(run(&code, false, input), run(&code, true, input));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn shifted_logic_requires_a_complete_sequence_without_aliases() {
        for (tail, fuse) in [
            (&[0xc1, 0xe0, 13, 0x31, 0xd0][..], true),
            (&[0xc1, 0xe0, 13, 0x31, 0xc2], true),
            (&[0xc1, 0xe0, 32, 0x31, 0xd0], false),
            (&[0xd3, 0xe0, 0x31, 0xd0], false),
            (&[0xc1, 0xe0, 13, 0x31, 0xc0], false),
            (&[0xc1, 0xe0, 13, 0x31, 0x10], false),
            (&[0xc1, 0xe0, 13], false),
            (&[], false),
        ] {
            let bytes = [&[0x89, 0xd0][..], tail].concat();
            let mut d = Decoder::with_ip(64, &bytes, 0x8000, DecoderOptions::NONE);
            let first = d.decode();
            let mut e = Emit::default();
            assert_eq!(e.shifted_logic(&first, &mut d).unwrap(), fuse);
            let pos = if fuse { bytes.len() } else { 2 };
            assert_eq!((d.position(), d.ip()), (pos, 0x8000 + pos as u64));
            assert_eq!(e.count, if fuse { 3 } else { 0 });
        }
    }
}
