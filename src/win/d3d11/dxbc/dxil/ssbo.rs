const RAW_UAV: u32 = 11 | 4096;
const STRUCT_UAV: u32 = STRUCTURED | 4096;
const COUNTER_UAV: u32 = STRUCT_UAV | 32768;

impl Metadata<'_> {
    fn ssbo(&self, b: &mut Builder, reg: Register, info: &[u64]) -> Result<(u32, u32)> {
        let &[shape, coherent, counter, rov, props] = info else {
            return Err("DXIL SSBO declaration".into());
        };
        if reg.space != 0
            || self.value(coherent)? != Value::Bool(false)
            || self.value(rov)? != Value::Bool(false)
        {
            return Err("unsupported DXIL SSBO flags or space".into());
        }
        let (kind, stride) = match (self.int(shape)?, self.value(counter)?) {
            (11, Value::Bool(false)) if props == 0 => (RAW_UAV, 0),
            (12, Value::Bool(has_counter)) => {
                let &[key, size] = self.node(props, 3)? else {
                    return Err("invalid DXIL SSBO metadata".into());
                };
                let stride = self.int(size)?;
                if self.int(key)? != 1 || !(4..=2048).contains(&stride) || !stride.is_multiple_of(4)
                {
                    return Err("invalid DXIL SSBO stride".into());
                }
                (if has_counter { COUNTER_UAV } else { STRUCT_UAV }, stride)
            }
            _ => return Err("unsupported DXIL SSBO shape".into()),
        };
        storage_block(b, STAGE_SLOTS + reg.slot, stride, true)?;
        if kind == COUNTER_UAV {
            storage_block(b, STAGE_SLOTS + 8 + reg.slot, 0, true)?;
        }
        Ok((kind, stride))
    }
}

#[derive(Clone, Copy)]
enum Access {
    Load,
    Store(u32),
    Atomic(u32, u32),
}

fn ssbo_offset(b: &mut Builder, first: u32, offset: u32) -> u32 {
    if offset == 0 {
        first
    } else {
        let offset = b.uint(offset);
        b.op(128, UINT, &[first, offset])
    }
}

impl Function<'_> {
    pub(super) fn ssbo_op(&mut self, op: u32, float: bool, args: &[u64]) -> Result<Option<Value>> {
        let (&handle, args) = args.split_first().ok_or("missing DXIL SSBO operand")?;
        let (slot, kind, stride) = if (self.b.ssbo_srvs || self.b.scatter.is_some())
            && op == 139
            && let Ok(res) = self.handle(handle, Class::Texture)
        {
            let kind = match res.properties {
                (11, 0) => RAW_UAV,
                (STRUCTURED, _) => STRUCT_UAV,
                _ => return Err("unsupported DXIL SSBO read view".into()),
            };
            (res.physical, kind, res.properties.1)
        } else {
            let res = self.handle(handle, Class::Storage)?;
            (
                STAGE_SLOTS + res.physical,
                res.properties.0,
                res.properties.1,
            )
        };
        self.b.math.condition = true;
        let zero = self.b.uint(0);
        let val = |arg| -> Result<Value> { Ok(self.values[self.index(arg)?]) };
        let storage = |slot| {
            self.b
                .resources
                .get(&slot)
                .copied()
                .ok_or("missing DXIL SSBO binding")
        };
        let (buffer, pointer) = storage(slot)?;
        let (addr, field, lanes, store, atomic) = match (op, args) {
            (70, &[inc]) if kind == COUNTER_UAV && val(inc)? == Value::Byte(1) => {
                let (buffer, pointer) = storage(slot + 8)?;
                let length = self.b.op(68, UINT, &[buffer, 0]);
                let one = self.b.uint(1);
                let valid = self.b.op(170, BOOL, &[length, one]);
                let old =
                    self.ssbo_span(buffer, pointer, zero, valid, &[Access::Atomic(234, one)])[0];
                return Ok(Some(Value::Integer(old, false)));
            }
            (78, &[atomic, addr, y, z, v])
                if val(z)? == Value::Undef && matches!(kind, RAW_UAV | STRUCT_UAV) =>
            {
                let op = match val(atomic)? {
                    Value::Int(0) => 234,
                    Value::Int(6) => 237,
                    Value::Int(7) => 239,
                    _ => return Err("unsupported DXIL SSBO atomic".into()),
                };
                (addr, y, 1, None, Some((op, v)))
            }
            (139 | 140, &[addr, field, ref values @ .., mask, align])
                if val(align)? == Value::Int(4) =>
            {
                let Value::Byte(mask @ (1 | 3 | 7 | 15)) = val(mask)? else {
                    return Err("invalid DXIL SSBO mask".into());
                };
                let n = mask.count_ones();
                let data = match (op, values) {
                    (139, []) => None,
                    (140, [_, _, _, _]) => {
                        for &v in &values[n as usize..] {
                            if val(v)?
                                != if float {
                                    Value::FloatUndef
                                } else {
                                    Value::Undef
                                }
                            {
                                return Err("unused DXIL SSBO lane".into());
                            }
                        }
                        Some(values)
                    }
                    _ => return Err("invalid DXIL SSBO data".into()),
                };
                (addr, field, n, data, None)
            }
            _ => return Err("invalid DXIL SSBO operands".into()),
        };
        let field = val(field)?;
        let addr = self.integer(addr, false)?;
        let length = self.b.op(68, UINT, &[buffer, 0]);
        let (first, valid) = match (kind, field) {
            (RAW_UAV, Value::Undef) => {
                let three = self.b.uint(3);
                let low = self.b.op(199, UINT, &[addr, three]);
                let aligned = self.b.op(170, BOOL, &[low, zero]);
                let two = self.b.uint(2);
                (self.b.op(194, UINT, &[addr, two]), aligned)
            }
            (STRUCT_UAV | COUNTER_UAV, Value::Int(field))
                if field.is_multiple_of(4)
                    && field
                        .checked_add(lanes * 4)
                        .is_some_and(|end| end <= stride) =>
            {
                let words = self.b.uint(stride / 4);
                let count = self.b.op(134, UINT, &[length, words]);
                let valid = self.b.op(176, BOOL, &[addr, count]);
                let base = self.b.op(132, UINT, &[addr, words]);
                (ssbo_offset(self.b, base, field / 4), valid)
            }
            _ => return Err("unsupported DXIL SSBO address".into()),
        };
        let mut accesses = [Access::Load; 4];
        let accesses = &mut accesses[..lanes as usize];
        for (lane, access) in accesses.iter_mut().enumerate() {
            *access = if let Some((op, v)) = atomic {
                Access::Atomic(op, self.integer(v, false)?)
            } else if let Some(values) = store {
                let v = values[lane];
                Access::Store(if float {
                    let x = self.scalar(self.index(v)?)?;
                    self.b.op(124, UINT, &[x])
                } else {
                    self.integer(v, false)?
                })
            } else {
                Access::Load
            };
        }
        let words = if kind == RAW_UAV {
            // Raw accesses may straddle the end of the view.
            let mut words = [zero; 4];
            for (lane, access) in accesses.iter().enumerate() {
                let index = ssbo_offset(self.b, first, lane as u32);
                let in_view = self.b.op(176, BOOL, &[index, length]);
                let valid = self.b.op(167, BOOL, &[valid, in_view]);
                words[lane] =
                    self.ssbo_span(buffer, pointer, index, valid, std::slice::from_ref(access))[0];
            }
            words
        } else {
            // The field and all its lanes fit in one complete record.
            self.ssbo_span(buffer, pointer, first, valid, accesses)
        };
        Ok(if atomic.is_some() {
            Some(Value::Integer(words[0], false))
        } else if store.is_some() {
            None
        } else if float {
            let vector = words.map(|x| self.b.op(124, FLOAT, &[x]));
            Some(Value::Row(self.b.op(80, VECTOR, &vector), lanes))
        } else {
            Some(Value::HeapWords(words, lanes))
        })
    }

    fn ssbo_span(
        &mut self,
        buffer: u32,
        pointer: u32,
        first: u32,
        valid: u32,
        accesses: &[Access],
    ) -> [u32; 4] {
        let b = &mut self.b;
        let [active, merge] = [b.id(), b.id()];
        let skip = if matches!(accesses[0], Access::Store(_)) { merge } else { b.id() };
        // Substituting index zero would access unrelated, potentially atomic data.
        emit(&mut b.body, 247, &[merge, 0]);
        emit(&mut b.body, 250, &[valid, active, skip]);
        emit(&mut b.body, 248, &[active]);
        let mut words = [ZERO; 4];
        for (lane, &access) in accesses.iter().enumerate() {
            let index = ssbo_offset(b, first, lane as u32);
            let ptr = b.op(65, pointer, &[buffer, ZERO, index]);
            words[lane] = match access {
                Access::Load => b.op(61, UINT, &[ptr]),
                Access::Store(v) => {
                    emit(&mut b.body, 62, &[ptr, v]);
                    ZERO
                }
                Access::Atomic(op, v) => {
                    let device = b.uint(1);
                    b.op(op, UINT, &[ptr, device, ZERO, v])
                }
            };
        }
        b.heap_store |= !matches!(accesses[0], Access::Load);
        emit(&mut b.body, 249, &[merge]);
        if skip != merge {
            emit(&mut b.body, 248, &[skip]);
            emit(&mut b.body, 249, &[merge]);
        }
        emit(&mut b.body, 248, &[merge]);
        if let Some(flow) = &mut self.flow {
            flow.set_tail(merge);
        }
        if skip != merge {
            for word in &mut words[..accesses.len()] {
                *word = b.op(245, UINT, &[*word, active, ZERO, skip]);
            }
        }
        words
    }
}

#[test]
fn ssbo_metadata_limits() -> Result<()> {
    let reg = Register::new(Class::Storage, 7, 0)?;
    for (stride, ok) in [
        (0, false),
        (4, true),
        (6, false),
        (2048, true),
        (2052, false),
    ] {
        let md = Metadata {
            values: &[
                Value::Int(11),
                Value::Int(12),
                Value::Bool(false),
                Value::Bool(true),
                Value::Int(1),
                Value::Int(stride),
            ],
            nodes: vec![
                (2, &[0, 0]),
                (2, &[0, 1]),
                (2, &[0, 2]),
                (2, &[0, 3]),
                (2, &[0, 4]),
                (2, &[0, 5]),
                (3, &[5, 6]),
            ],
        };
        for invalid in [
            [1, 3, 4, 3, 0],
            [1, 4, 3, 3, 0],
            [1, 3, 3, 4, 0],
            [2, 3, 3, 3, 0],
            [2, 3, 3, 4, 7],
        ] {
            assert!(md.ssbo(&mut Builder::default(), reg, &invalid).is_err());
        }
        let mut b = Builder::default();
        let decl = [2, 3, 4, 3, 7];
        assert!(
            md.ssbo(&mut b, Register { space: 1, ..reg }, &decl)
                .is_err()
        );
        assert_eq!(md.ssbo(&mut b, reg, &decl).is_ok(), ok);
        if ok {
            assert_eq!(b.bindings.len(), 2);
            assert_eq!(b.bindings[1].number, 175);
            assert!(md.ssbo(&mut b, reg, &decl).is_err());
        }
    }
    Ok(())
}

#[test]
fn ssbo_operands_limits() -> Result<()> {
    let mut b = Builder::default();
    let mut f = super::fragment(&mut b);
    f.b.pixel = false;
    f.b.ssbo = true;
    f.b.compute_group = Some([1, 1, 1]);
    storage_block(f.b, STAGE_SLOTS, 8, true)?;
    f.resources.push(Resource {
        reg: Register::new(Class::Storage, 0, 0)?,
        range: Some(0),
        physical: 0,
        properties: (STRUCT_UAV, 8),
    });
    f.values = vec![
        Value::Handle(0),
        Value::Int(0),
        Value::Int(4),
        Value::Byte(1),
        Value::Byte(3),
        Value::Byte(5),
        Value::Int(u32::MAX - 3),
        Value::Undef,
        Value::Byte(255),
    ];
    assert!(f.ssbo_op(70, false, &[9, 6]).is_err());
    assert!(f.ssbo_op(78, false, &[9, 8, 8, 2, 2, 7]).is_err());
    for args in [
        [9, 8, 7, 5, 7],
        [9, 8, 8, 4, 7],
        [9, 8, 3, 6, 7],
        [9, 8, 7, 6, 8],
        [9, 8, 2, 6, 7],
    ] {
        assert!(f.ssbo_op(139, false, &args).is_err());
    }
    assert!(f.ssbo_op(140, false, &[9, 8, 8, 7, 7, 2, 2, 6, 7]).is_err());
    assert!(f.ssbo_op(139, false, &[9, 8, 7, 6, 7]).is_ok());
    let counts = |mut words: &[u32]| {
        let mut totals = [0; 4];
        while let Some(&first) = words.first() {
            if let Some(i) = [250, 61, 62, 245].iter().position(|&op| op == first & 65535) {
                totals[i] += 1;
            }
            words = &words[(first >> 16) as usize..];
        }
        totals
    };
    let start = f.b.body.len();
    f.ssbo_op(139, false, &[9, 8, 8, 5, 7])?;
    assert_eq!(counts(&f.b.body[start..]), [1, 2, 0, 2]);
    let start = f.b.body.len();
    f.ssbo_op(140, false, &[9, 8, 8, 7, 7, 2, 2, 5, 7])?;
    assert_eq!(counts(&f.b.body[start..]), [1, 0, 2, 0]);
    let start = f.b.body.len();
    f.ssbo_op(78, false, &[9, 8, 8, 7, 2, 7])?;
    assert_eq!(counts(&f.b.body[start..]), [1, 0, 0, 1]);
    assert!(f.ssbo_op(78, false, &[9, 8, 8, 3, 2, 7]).is_err());
    assert!(f.ssbo_op(78, false, &[9, 8, 8, 7, 8, 7]).is_err());
    f.resources[0].properties = (RAW_UAV, 0);
    assert!(f.ssbo_op(78, false, &[9, 8, 8, 8, 2, 7]).is_err());
    let start = f.b.body.len();
    f.ssbo_op(139, false, &[9, 8, 2, 5, 7])?;
    assert_eq!(counts(&f.b.body[start..]), [2, 2, 0, 2]);
    let start = f.b.body.len();
    f.ssbo_op(140, false, &[9, 8, 2, 7, 7, 2, 2, 5, 7])?;
    assert_eq!(counts(&f.b.body[start..]), [2, 0, 2, 0]);
    f.resources[0].properties = (COUNTER_UAV, 8);
    assert!(f.ssbo_op(70, false, &[9, 6]).is_err());
    storage_block(f.b, STAGE_SLOTS + 8, 0, true)?;
    assert!(f.ssbo_op(70, false, &[9, 1]).is_err());
    assert!(f.ssbo_op(70, false, &[9, 6]).is_ok());
    Ok(())
}

impl Function<'_> {
    pub(super) fn linear_store(&mut self, args: &[u64]) -> Result<()> {
        let &[h, x, y, r, g, b, a, mask] = args else {
            return Err("DXIL float buffer operands".into());
        };
        let res = self.handle(h, Class::Storage)?;
        if self.b.linear.is_none()
            || res.properties != (4106, 265)
            || res.physical != 0
            || self.values[self.index(y)?] != Value::Undef
            || self.values[self.index(mask)?] != Value::Byte(15)
            || [g, b, a] != [r; 3]
        {
            return Err("unsupported DXIL float buffer store".into());
        }
        let (buffer, pointer) = self.b.resources[&STAGE_SLOTS];
        let index = self.integer(x, false)?;
        let val = self.scalar(self.index(r)?)?;
        let bits = self.b.op(124, UINT, &[val]);
        let length = self.b.op(68, UINT, &[buffer, 0]);
        let valid = self.b.op(176, BOOL, &[index, length]);
        self.ssbo_span(buffer, pointer, index, valid, &[Access::Store(bits)]);
        Ok(())
    }
}
