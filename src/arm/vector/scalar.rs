use super::*;

pub(super) fn scalar_op(m: M) -> Option<u32> {
    Some(match m {
        M::Mulsd | M::Mulss => 0x1e200800,
        M::Divsd | M::Divss => 0x1e201800,
        M::Addsd | M::Addss => 0x1e202800,
        M::Subsd | M::Subss => 0x1e203800,
        _ => return None,
    })
}

impl Emit {
    pub(in crate::arm) fn scalar_load_pair(
        &mut self,
        first: &Instruction,
        d: &mut Decoder<'_>,
    ) -> Result<bool> {
        let op = match first.mnemonic() {
            M::Movss | M::Movsd => None,
            M::Mulss | M::Mulsd => Some(0x1e200800),
            M::Addss | M::Addsd => Some(0x1e202800),
            _ => return Ok(false),
        };
        if first.op1_kind() != Op::Memory
            || !first.op0_register().is_xmm()
            || !first.memory_base().is_gpr64()
            || first.segment_prefix() != R::None
        {
            return Ok(false);
        }
        let pos = d.position();
        let second = d.decode();
        let n = first.memory_size().size();
        let a = first.memory_displacement64().cast_signed();
        let b = second.memory_displacement64().cast_signed();
        if second.code() != first.code()
            || second.op1_kind() != Op::Memory
            || second.op0_register() == first.op0_register()
            || first.memory_base() != second.memory_base()
            || first.memory_index() != second.memory_index()
            || first.memory_index_scale() != second.memory_index_scale()
            || second.segment_prefix() != R::None
            || a.abs_diff(b) != n as u64
        {
            d.set_position(pos).unwrap();
            d.set_ip(first.next_ip());
            return Ok(false);
        }
        self.flag_words = None;
        self.nzcv = None;
        self.address(first, true)?;
        self.forwarded = None;
        // Share address generation but retire each guest lane before the next load.
        for i in [first, &second] {
            if i.ip() == second.ip() {
                self.adjust_va(b - a);
            }
            self.ip = i.ip();
            let r = i.op0_register();
            let v = 16 + r.number() as u32;
            let load = if n == 4 { 0xbc606800 } else { 0xfc606800 };
            if let Some(op) = op {
                self.xmm_read(r, n as u8)?;
                self.indexed(load);
                self.rr(op | (u32::from(n == 8) << 22), v, v, 0);
                self.scalar_store(i, n == 8, v)?;
                self.xmm_cache[r.number()] = XmmCache {
                    valid: n as u8,
                    zero_from: None,
                };
            } else {
                self.indexed(load | v);
                self.vstore(i, v, 0, 16)?;
                self.xmm_cache[r.number()] = XmmCache {
                    valid: 16,
                    zero_from: Some(n as u8),
                };
            }
            self.count += 1;
        }
        Ok(true)
    }

    pub(in crate::arm) fn vector_stores(
        &mut self,
        first: &Instruction,
        d: &mut Decoder<'_>,
    ) -> Result<bool> {
        if !matches!(
            first.mnemonic(),
            M::Movaps | M::Movups | M::Movapd | M::Movupd | M::Movdqa | M::Movdqu
        ) || first.op0_kind() != Op::Memory
            || !first.op1_register().is_xmm()
            || !first.memory_base().is_gpr64()
            || first.segment_prefix() != R::None
        {
            return Ok(false);
        }
        let start = d.position();
        let mut ops = [*first; 8];
        let mut count = 1;
        let mut span = 16;
        let base = first.memory_displacement64().cast_signed();
        while count < ops.len() && self.count + (count as u64) < 64 && d.can_decode() {
            let pos = d.position();
            let op = d.decode();
            let disp = op.memory_displacement64().cast_signed().wrapping_sub(base);
            if op.code() != first.code()
                || op.op0_kind() != Op::Memory
                || op.memory_base() != first.memory_base()
                || op.memory_index() != first.memory_index()
                || op.memory_index_scale() != first.memory_index_scale()
                || op.segment_prefix() != R::None
                || !(span..=496).contains(&disp)
                || disp % 16 != 0
            {
                d.set_position(pos).unwrap();
                d.set_ip(op.ip());
                break;
            }
            span = disp + 16;
            ops[count] = op;
            count += 1;
        }
        if count < 3 {
            d.set_position(start).unwrap();
            d.set_ip(first.next_ip());
            return Ok(false);
        }
        self.sse_stores(&ops[..count])?;
        Ok(true)
    }

    pub(in crate::arm) fn adjust_va(&mut self, delta: i64) {
        let op = if delta > 0 { 0x91000000 } else { 0xd1000000 };
        self.emit(op | (delta.unsigned_abs() as u32) << 10 | VA << 5 | VA);
    }

    fn sse_stores(&mut self, ops: &[Instruction]) -> Result<()> {
        self.flag_words = None;
        self.nzcv = None;
        self.address(&ops[0], true)?;
        self.forwarded = None;
        let mut last = ops[0].memory_displacement64();
        for op in ops {
            self.ip = op.ip();
            let disp = op.memory_displacement64();
            if disp != last {
                self.adjust_va(disp.wrapping_sub(last).cast_signed());
            }
            last = disp;
            let width = op.memory_size().size() as u8;
            let v = self.xmm_read(op.op1_register(), width)?;
            self.store_lane(width, v);
            self.count += 1;
            self.wrote = false;
        }
        Ok(())
    }

    fn store_lane(&mut self, width: u8, v: u32) {
        self.wrote = true;
        let store = match width {
            4 => 0xbc206800,
            8 => 0xfc206800,
            _ => 0x3ca06800,
        };
        self.indexed(store | v);
    }

    pub(in crate::arm) fn store_pair(
        &mut self,
        first: &Instruction,
        d: &mut Decoder<'_>,
    ) -> Result<bool> {
        if !matches!(first.mnemonic(), M::Movss | M::Movsd)
            || first.op0_kind() != Op::Memory
            || !first.op1_register().is_xmm()
            || !first.memory_base().is_gpr64()
            || first.memory_index() != R::None
            || first.segment_prefix() != R::None
        {
            return Ok(false);
        }
        let pos = d.position();
        let second = d.decode();
        let n = first.memory_size().size();
        let a = first.memory_displacement64().cast_signed();
        let b = second.memory_displacement64().cast_signed();
        if second.code() != first.code()
            || second.op0_kind() != Op::Memory
            || first.memory_base() != second.memory_base()
            || first.memory_index() != second.memory_index()
            || second.segment_prefix() != R::None
            || a.abs_diff(b) != n as u64
        {
            d.set_position(pos).unwrap();
            d.set_ip(first.next_ip());
            return Ok(false);
        }
        self.sse_stores(&[*first, second])?;
        Ok(true)
    }

    pub(super) fn xmm_read(&mut self, r: R, width: u8) -> Result<u32> {
        let slot = reg(r)?;
        let n = r.number();
        let v = 16 + n as u32;
        if self.xmm_cache[n].valid < width {
            let load = match width {
                4 => 0xbd400000 | (slot << 12),
                8 => 0xfd400000 | (slot << 11),
                _ => 0x3dc00000 | (slot << 10),
            };
            self.emit(load | v);
            self.xmm_cache[n] = XmmCache {
                valid: width,
                zero_from: None,
            };
        }
        Ok(v)
    }

    // X12 survives adjacent legacy SIMD moves and cached register operations.
    // An IP gap ends the sequence, including fused instructions and GPR writes.
    fn sse_address(&mut self, i: &Instruction) -> Result<()> {
        let base = i.memory_base();
        let index = i.memory_index();
        let scale = i.memory_index_scale();
        let disp = i.memory_displacement64().cast_signed();
        if !base.is_gpr64() || i.segment_prefix() != R::None {
            return self.address(i, true);
        }
        if let Some((next, b, x, k, previous)) = self.xmm_address
            && (next, b, x, k) == (i.ip(), base, index, scale)
            && previous.abs_diff(disp) < 4096
        {
            if disp != previous {
                self.adjust_va(disp - previous);
            }
        } else {
            self.address(i, true)?;
        }
        self.xmm_address = Some((i.next_ip(), base, index, scale, disp));
        Ok(())
    }

    pub(super) fn sse_move(&mut self, i: &Instruction, width: u8) -> Result<()> {
        if i.op0_kind() == Op::Memory {
            let v = self.xmm_read(i.op1_register(), width)?;
            if i.memory_size().size() != width as usize {
                return Err("scalar width mismatch".into());
            }
            self.sse_address(i)?;
            self.store_lane(width, v);
            return Ok(());
        }
        reg(i.op0_register())?;
        let n = i.op0_register().number();
        let d = 16 + n as u32;
        if i.op1_kind() == Op::Memory {
            // LDR S/D clears the rest of Q, as legacy MOVSS/MOVSD memory loads require.
            if width == 16 {
                if i.memory_size().size() != 16 {
                    return Err("vector width mismatch".into());
                }
                self.sse_address(i)?;
                self.indexed(0x3ce06800 | d);
            } else {
                self.scalar_source(i, 1, d, width == 8)?;
            }
            self.xmm_cache[n] = XmmCache {
                valid: 16,
                zero_from: (width < 16).then_some(width),
            };
            return self.vstore(i, d, 0, 16);
        }
        reg(i.op1_register())?;
        let from = i.op1_register().number();
        if from == n {
            return Ok(());
        }
        let source = self.xmm_cache[from];
        if source.valid >= width {
            let s = 16 + from as u32;
            self.rr(0x4ea01c00, d, s, s);
        } else if width == 16
            && matches!(source.valid, 4 | 8)
            && let Some(&store) = self.words.last()
            && store
                == Self::lane_store_word(i.op1_register(), source.valid == 8, 16 + from as u32)?
        {
            // Read the untouched upper lanes before the narrow store to avoid a partial reload.
            self.words.pop();
            self.vload(i, 1, d, 0, 16)?;
            let insert = if source.valid == 8 {
                0x6e080400
            } else {
                0x6e040400
            };
            self.emit(insert | ((16 + from as u32) << 5) | d);
            self.emit(store);
        } else {
            self.vload(i, 1, d, 0, 16)?;
        }
        self.xmm_cache[n] = XmmCache {
            valid: width,
            zero_from: if width == 16 { source.zero_from } else { None },
        };
        if width == 16 {
            self.vstore(i, d, 0, 16)
        } else {
            self.scalar_store(i, width == 8, d)
        }
    }

    pub(super) fn sse_arithmetic(&mut self, i: &Instruction) -> Result<()> {
        let m = i.mnemonic();
        let double = matches!(m, M::Mulsd | M::Addsd | M::Subsd | M::Divsd);
        let width = if double { 8 } else { 4 };
        let d = self.xmm_read(i.op0_register(), width)?;
        let n = i.op0_register().number();
        // A scalar result clears the rest of Q. Reuse the full mirror only when
        // the guest already has zeros above that lane.
        let whole = i.op1_kind() == Op::Register
            && self.xmm_cache[n]
                .zero_from
                .is_some_and(|start| start <= width);
        let store = if whole {
            0x3d800000 | (reg(i.op0_register())? << 10) | d
        } else {
            Self::scalar_store_word(i, double, d)?
        };
        let before = self.words.len();
        let memory = i.op1_kind() == Op::Memory;
        let s = if memory {
            self.scalar_source(i, 1, 0, double)?;
            0
        } else {
            self.xmm_read(i.op1_register(), width)?
        };
        if !memory && before != 0 && self.words[before - 1] == store {
            self.words.remove(before - 1);
        }
        let op = scalar_op(m).unwrap();
        self.rr(op | (u32::from(double) << 22), d, d, s);
        self.xmm_cache[n] = XmmCache {
            valid: if whole { 16 } else { width },
            zero_from: whole.then_some(width),
        };
        self.emit(store);
        Ok(())
    }
}
