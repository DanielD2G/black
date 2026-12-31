impl Builder {
    // Device scope, relaxed ordering: Interlocked does not fence unrelated accesses.
    fn atomic_word(&mut self, op: u32, ptr: u32, value: u32, compare: Option<u32>) -> Result<u32> {
        let device = self.uint(1);
        let code = match op {
            173 | 180 => 234, // AtomicIAdd
            176 => 239,       // AtomicUMax
            177 => 237,       // AtomicUMin
            184 => 229,       // AtomicExchange
            185 => {
                // Equal and unequal semantics, then value and comparator.
                let expected = compare.ok_or("missing DXBC atomic comparator")?;
                return Ok(self.op(230, UINT, &[ptr, device, ZERO, ZERO, value, expected]));
            }
            _ => return Err("unsupported DXBC atomic operation".into()),
        };
        Ok(self.op(code, UINT, &[ptr, device, ZERO, value]))
    }

    fn structured_memory(
        &mut self,
        opcode: u32,
        src: &mut &[u32],
        declared: u64,
        label: u32,
        dimension: Option<u32>,
    ) -> Result<u32> {
        let load = opcode == 167;
        let atomic = matches!(opcode, 173 | 176 | 177 | 180 | 184 | 185);
        let dst = if load || matches!(opcode, 180 | 184 | 185) {
            let dest = target(src)?;
            if atomic && !dest.2.is_power_of_two() {
                return Err("DXBC atomic operation needs a scalar destination".into());
            }
            Some(dest)
        } else {
            None
        };
        let (slot, mask) = if load {
            (*src.last().ok_or("missing DXBC pixel load")?, 0)
        } else if atomic && take(src)? == 0x11e000 {
            (take(src)?, 1)
        } else if !atomic {
            let (30, slot, mask @ (1 | 3 | 7 | 15)) = target(src)? else {
                return Err("unsupported DXBC structured store mask".into());
            };
            (slot as u32, mask)
        } else {
            return Err("invalid DXBC atomic target".into());
        };
        if slot as usize >= CS_UAVS || self.pixel && !(1..=7).contains(&slot) {
            return Err("invalid DXBC structured buffer slot".into());
        }
        let number = STAGE_SLOTS + slot + if self.pixel { STAGE_SLOTS } else { 0 };
        let words = self
            .bindings
            .iter()
            .find(|b| b.number == number && b.layers == Binding::RAW && b.vectors != 0)
            .ok_or("missing DXBC structured UAV")?
            .vectors;
        let (id, pointer) = self.resources[&(STAGE_SLOTS + slot)];
        self.math.masks = true;
        let address = self
            .typed_operand(src, true)?
            .read(if atomic { 3 } else { 1 })?;
        let address = self.op(124, BITS, &[address]);
        let index = self.op(81, UINT, &[address, 0]);
        let stride = self.uint(words);
        let length = self.op(68, UINT, &[id, 0]);
        let count = self.op(134, UINT, &[length, stride]);
        let mut valid = self.op(176, BOOL, &[index, count]);
        let mut swizzle = 0;
        let mut lanes = u32::from(mask);
        let offset = if atomic {
            let field = self.op(81, UINT, &[address, 1]);
            let low = self.uint(3);
            let unaligned = self.op(199, UINT, &[field, low]);
            let aligned = self.op(170, BOOL, &[unaligned, ZERO]);
            let shift = self.uint(2);
            let word = self.op(194, UINT, &[field, shift]);
            let within = self.op(176, BOOL, &[word, stride]);
            valid = self.op(167, BOOL, &[valid, aligned]);
            valid = self.op(167, BOOL, &[valid, within]);
            word
        } else {
            if take(src)? != 0x4001 {
                return Err("unsupported DXBC structured field".into());
            }
            let field = take(src)?;
            if let Some(dest) = dst {
                swizzle = take(src)?;
                if swizzle & !0xff0 != 0x11e006
                    || take(src)? != slot
                    || dimension.is_some_and(|d| d != (12 | (words << 7)))
                {
                    return Err("invalid DXBC structured load".into());
                }
                lanes = (0..4)
                    .filter(|i| dest.2 & (1 << i) != 0)
                    .fold(0, |bits, i| bits | (1 << (swizzle >> (4 + 2 * i) & 3)));
            }
            if !field.is_multiple_of(4) || field / 4 + (32 - lanes.leading_zeros()) > words {
                return Err("DXBC structured field outside element".into());
            }
            self.uint(field / 4)
        };
        // DXBC compare-exchange gives the comparison before the new value.
        // Keep both operands outside the bounds branch, even when they alias dst.
        let compare = if opcode == 185 {
            let v = self.typed_operand(src, true)?.read(1)?;
            let bits = self.op(124, BITS, &[v]);
            Some(self.op(81, UINT, &[bits, 0]))
        } else {
            None
        };
        let data = if load {
            None
        } else {
            let data = self.typed_operand(src, true)?.read(mask)?;
            Some(self.op(124, BITS, &[data]))
        };
        let active = self.id();
        let merge = self.id();
        emit(&mut self.body, 247, &[merge, 0]);
        emit(&mut self.body, 250, &[valid, active, merge]);
        emit(&mut self.body, 248, &[active]);
        let start = self.op(132, UINT, &[index, stride]);
        let first = self.op(128, UINT, &[start, offset]);
        let mut values = [ZERO; 4];
        while lanes != 0 {
            let lane = lanes.trailing_zeros();
            lanes &= lanes - 1;
            let index = if lane == 0 {
                first
            } else {
                let delta = self.uint(lane);
                self.op(128, UINT, &[first, delta])
            };
            let ptr = self.op(65, pointer, &[id, ZERO, index]);
            if let Some(data) = data {
                let value = self.op(81, UINT, &[data, lane]);
                if atomic {
                    let old = self.atomic_word(opcode, ptr, value, compare)?;
                    values = [old; 4];
                } else {
                    emit(&mut self.body, 62, &[ptr, value]);
                }
            } else {
                values[lane as usize] = self.op(61, UINT, &[ptr]);
            }
        }
        let result = dst.map(|_| self.op(80, BITS, &values));
        emit(&mut self.body, 249, &[merge]);
        emit(&mut self.body, 248, &[merge]);
        if let (Some(dst), Some(result)) = (dst, result) {
            let value = self.op(245, BITS, &[result, active, NO_BITS, label]);
            let value = self.op(124, VECTOR, &[value]);
            let value = if load {
                self.swizzle(swizzle, Register::all(value))?.value
            } else {
                value
            };
            self.write(dst, value, declared)?;
        }
        Ok(merge)
    }
}
