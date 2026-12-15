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
        let hint = if first.memory_index() == R::None && !self.secondary_read {
            22
        } else {
            25
        };
        self.address(if a < b { first } else { &second }, true)?;
        // A hit for the lower address covers 16 bytes in a single unaliased view.
        self.rr(0xcb000000, PTR, VA, hint);
        self.rr(0xeb000000, 31, PTR, hint + 1);
        let miss = self.words.len();
        self.emit(0);
        self.rr(0x8b000000, PTR, PTR, hint + 2);
        let saved = self.xmm_cache;
        let x = 16 + first.op0_register().number() as u32;
        let y = 16 + second.op0_register().number() as u32;
        let (lo, hi) = if op.is_some() { (0, 1) } else { (x, y) };
        let (lo, hi) = if a < b { (lo, hi) } else { (hi, lo) };
        let ldp = if n == 4 { 0x2d400000 } else { 0x6d400000 };
        self.emit(ldp | PTR << 5 | hi << 10 | lo);
        if let Some(op) = op {
            let opcode = op | (u32::from(n == 8) << 22);
            self.xmm_read(first.op0_register(), n as u8)?;
            self.xmm_read(second.op0_register(), n as u8)?;
            self.rr(opcode, x, x, 0);
            self.rr(opcode, y, y, 1);
            self.scalar_store(first, n == 8, x)?;
        } else {
            self.vstore(first, x, 0, 16)?;
        }
        let done = self.words.len();
        self.emit(0);
        self.words[miss] = 0x54000002 | (((self.words.len() - miss) as u32) << 5);
        self.xmm_cache = saved;
        // Preserve partial progress and fault address on a crossing or cold range.
        for i in [first, &second] {
            self.ip = i.ip();
            self.instruction(i, &[])?;
            self.count += 1;
        }
        // Both paths finish at the original second register store.
        self.words[done] = 0x14000000 | ((self.words.len() - 1 - done) as u32);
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
        self.forwarded = None;
        self.flag_words = None;
        self.nzcv = None;
        self.address(first, true)?;
        let retry = self.memory_guard::<false, false, true>(span as usize, true, 1, true, None);
        self.rr(0xeb000000, 31, VA, STORE_END);
        let dirty = self.words.len();
        self.emit(0);
        let saved = self.xmm_cache;
        for op in &ops[..count] {
            let v = self.xmm_read(op.op1_register(), 16)?;
            let disp = op.memory_displacement64().cast_signed().wrapping_sub(base) as u32;
            self.emit(0x3d8001a0 | ((disp / 16) << 10) | v);
        }
        let done = self.words.len();
        self.emit(0);
        self.words[retry] = 0x14000000 | (self.words.len() - retry) as u32;
        self.words[dirty] = 0x54000003 | (((self.words.len() - dirty) as u32) << 5);
        self.xmm_cache = saved;
        // A failing or executable span must commit each earlier store at its own guest IP.
        for op in &ops[..count] {
            self.ip = op.ip();
            self.instruction(op, &[])?;
            self.count += 1;
            self.continue_after_store(op.next_ip());
        }
        self.words[done] = 0x14000000 | (self.words.len() - done) as u32;
        Ok(true)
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
        self.forwarded = None;
        self.flag_words = None;
        self.nzcv = None;
        let x = self.xmm_read(first.op1_register(), n as u8)?;
        let y = self.xmm_read(second.op1_register(), n as u8)?;
        self.address(if a < b { first } else { &second }, true)?;
        // Both stores must stay inside one previously written page.
        self.rr(0xcb000000, PTR, VA, 22);
        self.rr(0xcb000000, 11, PTR, 28);
        self.emit(0xf100017f | ((4097 - 2 * n as u32) << 10));
        self.emit(0xfa5731a2);
        let miss = self.words.len();
        self.emit(0);
        self.rr(0x8b000000, PTR, PTR, 24);
        let store = if n == 4 { 0xbd0001a0 } else { 0xfd0001a0 };
        self.emit(store | x | ((a > b) as u32) << 10);
        self.emit(store | y | ((b > a) as u32) << 10);
        let done = self.words.len();
        self.emit(0);
        self.words[miss] = 0x54000002 | (((self.words.len() - miss) as u32) << 5);
        // A writable mapping is also readable. Prime its bounds without
        // loading data, then check and commit both stores in guest order.
        self.address(first, true)?;
        self.memory_guard::<false, false, false>(n, false, 1, false, Some(22));
        for op in [first, &second] {
            self.ip = op.ip();
            self.instruction(op, &[])?;
            self.count += 1;
            self.continue_after_store(op.next_ip());
        }
        self.remember_write();
        self.words[done] = 0x14000000 | (self.words.len() - done) as u32;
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

    pub(super) fn sse_move(&mut self, i: &Instruction, width: u8) -> Result<()> {
        if i.op0_kind() == Op::Memory {
            let v = self.xmm_read(i.op1_register(), width)?;
            self.vector_mem(i, width.into(), true)?;
            let store = match width {
                4 => 0xbd0001a0,
                8 => 0xfd0001a0,
                _ => 0x3d8001a0,
            };
            self.emit(store | v);
            return Ok(());
        }
        reg(i.op0_register())?;
        let n = i.op0_register().number();
        let d = 16 + n as u32;
        if i.op1_kind() == Op::Memory {
            // LDR S/D clears the rest of Q, as legacy MOVSS/MOVSD memory loads require.
            if width == 16 {
                self.vload(i, 1, d, 0, 16)?;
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
        if before != 0 && self.words[before - 1] == store {
            self.words.remove(before - 1);
            if memory {
                // On a failed read the old lane must be visible at the faulting IP.
                let (site, offset, alternate) = self.misses.last_mut().unwrap();
                *site -= 1;
                self.cold
                    .insert(*offset + if *alternate { 6 } else { 0 }, store);
            }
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
