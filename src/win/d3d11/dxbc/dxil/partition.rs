use super::*;
struct Partition {
    factor: u32,
    threshold: u32,
    offsets: [u32; 2],
}
fn lit(x: f32) -> Term {
    Val(Value::Literal(x.to_bits()))
}
impl Reader<'_> {
    fn extract(&mut self, x: Term, i: u64) -> Option<Term> {
        let &[a, j] = self.take(26)? else { return None };
        (j == i && self.get(a)? == x).then(|| self.temp())
    }
    fn cast_to(&mut self, x: Term, t: u64, kind: u64) -> Option<Term> {
        let &[v, ty, k] = self.take(3)? else {
            return None;
        };
        (ty == t && k == kind && self.get(v)? == x).then(|| self.temp())
    }
    fn scalar_op(&mut self, k: u32, left: Term, op: &[u64]) -> Option<Term> {
        let &[l, r, ref rest @ ..] = self.take(k)? else {
            return None;
        };
        (self.get(l)? == left && rest == op).then_some(self.get(r)?)
    }
    // Two waves or more concatenate disjoint masks. The only consumer is a
    // comparison with zero, so the lane numbering cannot affect either append.
    fn ballot(&mut self, flat: Term, test: Term) -> Option<Term> {
        let wide = self.types.wide?;
        let bits = self.call(116, &[test])?;
        let lo = self.extract(bits, 0)?;
        let hi = self.extract(bits, 1)?;
        let width = self.call(112, &[])?;
        let n = self.binary(2, int(64), width, &[3])?;
        let high = self.cast_to(hi, wide, 1)?;
        let upper = self.binary(2, high, Val(Value::Int64(32)), &[7, 1])?;
        let low = self.cast_to(lo, wide, 1)?;
        let both = self.binary(2, upper, low, &[11])?;
        let leader = self.call(110, &[])?;
        self.branch(1, 2, leader)?;
        let wave = self.binary(2, flat, width, &[3])?;
        let addr = self.address(wave)?;
        let &[p, v, 3, 0] = self.take(44)? else {
            return None;
        };
        if self.get(p)? != addr || self.get(v)? != lo {
            return None;
        }
        self.check(11, &[2])?;
        self.call(80, &[int(9)])?;
        let many = self.binary(28, n, int(1), &[34])?;
        self.branch(3, 6, many)?;
        self.check(11, &[4])?;
        let back = Temp(self.terms.len() + 9);
        let next = Temp(self.terms.len() + 10);
        let zero = Val(Value::Int64(0));
        let acc = self.phi(wide, back, 4, zero, 3)?;
        let i = self.phi(self.types.integer?, next, 4, int(0), 3)?;
        self.address(i)?;
        self.check(20, &[1, self.types.integer?, 3, 0])?;
        let word = self.temp();
        let val = self.cast_to(word, wide, 1)?;
        let shift = if self.get(*self.ops.as_slice().first()?.1.first()?)? == i {
            self.binary(2, i, width, &[2])?
        } else {
            self.binary(2, width, i, &[2])?
        };
        let ext = self.cast_to(shift, wide, 1)?;
        let pos = self.binary(2, ext, Val(Value::Int64(63)), &[10])?;
        let part = self.binary(2, val, pos, &[7])?;
        if self.binary(2, part, acc, &[11])? != back || self.binary(2, i, int(1), &[0, 1])? != next
        {
            return None;
        }
        let more = self.binary(28, next, n, &[36])?;
        self.branch(4, 5, more)?;
        self.check(11, &[6])?;
        let mask = self.phi(wide, both, 2, back, 5)?;
        let lane = self.binary(28, flat, int(0), &[32])?;
        self.branch(7, 10, lane)?;
        self.binary(28, mask, zero, &[32])
    }
    fn partition(mut self, roots: &[Resource]) -> Option<Partition> {
        let [raw, cb] = roots else { return None };
        if raw.properties != (11, 0)
            || cb.properties.0 != 13
            || !(4..=16).contains(&cb.properties.1)
        {
            return None;
        }
        self.check(1, &[11])?;
        let no = Val(Value::Bool(false));
        let undef = Val(Value::Undef);
        let r = self.call(217, &[Val(Value::Binding(raw.reg)), int(1), no])?;
        let c = self.call(217, &[Val(Value::Binding(cb.reg)), int(14), no])?;
        let c = self.call(216, &[c, Val(Value::Properties(13, cb.properties.1))])?;
        let x = self.call(95, &[int(0)])?;
        let y = self.call(95, &[int(1)])?;
        let flat = self.call(96, &[])?;
        let gx = self.call(94, &[int(0)])?;
        let gy = self.call(94, &[int(1)])?;
        let row = self.call(59, &[c, int(0)])?;
        let base = self.extract(row, 0)?;
        let raw = self.call(216, &[r, Val(Value::Properties(11, 0))])?;
        let pair = self.call(139, &[raw, base, undef, byte(3), int(4)])?;
        let tx = self.extract(pair, 0)?;
        let ty = self.extract(pair, 1)?;
        let mut offsets = [0; 2];
        let mut addresses = [base; 2];
        for i in 0..2 {
            let Val(Value::Int(o)) = self.scalar_op(2, base, &[0])? else {
                return None;
            };
            if o < 8 || o % 4 != 0 || o == offsets[0] {
                return None;
            }
            offsets[i] = o;
            addresses[i] = self.temp();
        }
        let a = self.binary(2, tx, gx, &[0])?;
        let b = self.binary(2, ty, gy, &[0])?;
        let u = self.binary(2, a, int(3), &[7])?;
        let v = self.binary(2, b, int(3), &[7])?;
        let u = self.binary(2, u, x, &[0])?;
        let v = self.binary(2, v, y, &[0])?;
        let u = self.cast_to(u, self.types.float?, 5)?;
        let v = self.cast_to(v, self.types.float?, 5)?;
        let u = self.binary(2, u, lit(0.5), &[0, 31])?;
        let v = self.binary(2, v, lit(0.5), &[0, 31])?;
        let Val(Value::Literal(factor)) = self.scalar_op(2, u, &[2, 31])? else {
            return None;
        };
        let u = self.temp();
        let v = self.binary(2, v, Val(Value::Literal(factor)), &[2, 31])?;
        let u = self.binary(2, u, lit(-1.0), &[0, 31])?;
        let v = self.binary(2, v, lit(-1.0), &[0, 31])?;
        let dot = self.call(54, &[u, v, u, v])?;
        let Val(Value::Literal(threshold)) = self.scalar_op(28, dot, &[5, 31])? else {
            return None;
        };
        if !(0.0..=1.0).contains(&f32::from_bits(factor)) || !f32::from_bits(threshold).is_finite()
        {
            return None;
        }
        let test = self.temp();
        let empty = self.ballot(flat, test)?;
        let lo = self.binary(2, a, int(65535), &[10])?;
        let hi = self.binary(2, b, int(16), &[7])?;
        let packed = self.binary(2, lo, hi, &[11])?;
        let raw = if matches!(self.ops.as_slice().first(), Some((34, _))) {
            self.call(216, &[r, Val(Value::Properties(11, 0))])?
        } else {
            raw
        };
        self.branch(9, 8, empty)?;
        for address in addresses {
            let row = self.call(139, &[raw, address, undef, byte(1), int(4)])?;
            let idx = self.extract(row, 0)?;
            let h = self.call(218, &[idx, no, no])?;
            let a = self.take(34)?;
            let (op, args) = self.call_args(a)?;
            if op != 216
                || !matches!(&args[..], [v,Val(Value::Properties(37388 | 36876,4))] if *v==h)
            {
                return None;
            }
            let out = self.temp();
            let id = self.call(70, &[out, byte(1)])?;
            let args = self.take(34)?;
            let (code, values) = self.call_args(args)?;
            if code != 140
                || values
                    != [
                        out,
                        id,
                        int(0),
                        packed,
                        undef,
                        undef,
                        undef,
                        byte(1),
                        int(4),
                    ]
            {
                return None;
            }
            self.check(11, &[10])?;
        }
        self.check(10, &[])?;
        self.ops.next().is_none().then_some(Partition {
            factor,
            threshold,
            offsets,
        })
    }
}
impl Function<'_> {
    pub(super) fn partition_groups(&mut self, records: &Records) -> Result<Vec<(u32, u32)>> {
        let mut regs = self.registers();
        let &[array] = self.types.groups.as_slice() else {
            return Err("DXIL ballot scratch".into());
        };
        let elem = self.types.integer.ok_or("DXIL ballot type")?;
        if self.b.compute_group != Some([8, 8, 1])
            || regs != [(1, 1), (158, 0)]
            || !self.types.arrays.contains(&(u64::from(array.ty), 8, elem))
        {
            return Err("DXIL ballot layout".into());
        }
        let reader = Reader {
            ops: records.iter(FUNCTION).collect::<Vec<_>>().into_iter(),
            terms: self.values.iter().copied().map(Val).collect(),
            types: &self.types,
            array,
            first: Value::Undef,
        };
        let plan = reader
            .partition(&self.resources)
            .ok_or("unproven DXIL ballot partition")?;
        let b = &mut *self.b;
        for (i, &offset) in plan.offsets.iter().enumerate() {
            let number = 160 + i as u32;
            regs.push((number, 0));
            b.heaps.push(HeapBinding {
                number,
                raw: 1,
                constant: 144,
                word: 0,
                offset,
            });
            storage_block(b, number, 4, true)?;
            storage_block(b, number + 8, 0, true)?;
            b.bindings.pop();
        }
        plan.emit(b)?;
        b.heap_store = true;
        b.heap_words = true;
        self.validate_heaps()?;
        Ok(regs)
    }
}
impl Partition {
    fn emit(&self, b: &mut Builder) -> Result<()> {
        b.math.condition = true;
        let mut literal = |bits| {
            let id = b.id();
            emit(&mut b.constants, 43, &[FLOAT, id, bits]);
            id
        };
        let half = literal(0.5f32.to_bits());
        let scale = literal(self.factor);
        let bias = literal((-1.0f32).to_bits());
        let radius = literal(self.threshold);
        let row = b.constant(&mut &[0, 0][..])?;
        let mut group = [0; 2];
        let mut values = [0; 2];
        let shift = b.uint(3);
        for i in 0..2 {
            let offset = b.op(81, FLOAT, &[row, i]);
            let offset = b.op(124, UINT, &[offset]);
            let gid = b.dxil_thread_id(94, i)?;
            let lane = b.dxil_thread_id(95, i)?;
            let tile = b.op(128, UINT, &[offset, gid]);
            group[i as usize] = tile;
            let base = b.op(196, UINT, &[tile, shift]);
            let coord = b.op(128, UINT, &[base, lane]);
            let x = b.op(112, FLOAT, &[coord]);
            let x = b.op(129, FLOAT, &[x, half]);
            let x = b.op(133, FLOAT, &[x, scale]);
            values[i as usize] = b.op(129, FLOAT, &[x, bias]);
        }
        let pair = b.op(80, UV, &values);
        let norm = b.op(148, FLOAT, &[pair, pair]);
        let test = b.op(188, BOOL, &[norm, radius]);
        let one = b.uint(1);
        let bit = b.op(169, UINT, &[test, one, ZERO]);
        let lane = b.dxil_thread_id(96, 0)?;
        let leader = b.op(170, BOOL, &[lane, ZERO]);
        let ptr = b.id();
        let shared = b.id();
        emit(&mut b.constants, 32, &[ptr, 4, UINT]);
        emit(&mut b.variables, 59, &[ptr, shared, 4]);
        let init = b.id();
        let sync = b.id();
        emit(&mut b.body, 247, &[sync, 0]);
        emit(&mut b.body, 250, &[leader, init, sync]);
        emit(&mut b.body, 248, &[init]);
        emit(&mut b.body, 62, &[shared, ZERO]);
        emit(&mut b.body, 249, &[sync]);
        emit(&mut b.body, 248, &[sync]);
        let scope = b.uint(2);
        let sem = b.uint(0x108);
        emit(&mut b.body, 224, &[scope, scope, sem]);
        b.op(241, UINT, &[shared, scope, ZERO, bit]);
        emit(&mut b.body, 224, &[scope, scope, sem]);
        let active = b.id();
        let done = b.id();
        emit(&mut b.body, 247, &[done, 0]);
        emit(&mut b.body, 250, &[leader, active, done]);
        emit(&mut b.body, 248, &[active]);
        let mask = b.op(61, UINT, &[shared]);
        let any = b.op(171, BOOL, &[mask, ZERO]);
        let xmask = b.uint(65535);
        let bits = b.uint(16);
        let low = b.op(199, UINT, &[group[0], xmask]);
        let high = b.op(196, UINT, &[group[1], bits]);
        let value = b.op(197, UINT, &[low, high]);
        let yes = b.id();
        let no = b.id();
        let join = b.id();
        emit(&mut b.body, 247, &[join, 0]);
        emit(&mut b.body, 250, &[any, yes, no]);
        for (slot, label) in [(160, yes), (161, no)] {
            emit(&mut b.body, 248, &[label]);
            let (counter, ptr) = b.resources[&(slot + 8)];
            let address = b.op(65, ptr, &[counter, ZERO, ZERO]);
            let idx = b.op(234, UINT, &[address, one, ZERO, one]);
            let (data, ptr) = b.resources[&slot];
            let len = b.op(68, UINT, &[data, 0]);
            let fits = b.op(176, BOOL, &[idx, len]);
            let write = b.id();
            let end = b.id();
            emit(&mut b.body, 247, &[end, 0]);
            emit(&mut b.body, 250, &[fits, write, end]);
            emit(&mut b.body, 248, &[write]);
            let out = b.op(65, ptr, &[data, ZERO, idx]);
            emit(&mut b.body, 62, &[out, value]);
            emit(&mut b.body, 249, &[end]);
            emit(&mut b.body, 248, &[end]);
            emit(&mut b.body, 249, &[join]);
        }
        emit(&mut b.body, 248, &[join]);
        emit(&mut b.body, 249, &[done]);
        emit(&mut b.body, 248, &[done]);
        Ok(())
    }
}
