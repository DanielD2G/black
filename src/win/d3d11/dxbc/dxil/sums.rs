use super::super::super::compute::U3;
use super::super::{FUNCTION, Records, ScalarTypes, group};
use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Term {
    Val(Value),
    Lane,
    Group(u32),
    CbvRow,
    Base(u32),
    Scaled(u32, u32),
    Index,
    RowIndex(u32),
    RawAddress(u32),
    IndexWord(u32),
    Direct(u32),
    View(u32, u32, u32),
    InputPair(u32, bool),
    Component(u32, bool, u32),
    Sum(u32),
    Temp(usize),
}
use Term::*;
#[path = "partition.rs"]
mod partition;

struct Reader<'a> {
    ops: std::vec::IntoIter<(u32, &'a [u64])>,
    terms: Vec<Term>,
    types: &'a ScalarTypes,
    array: group::Shared,
    first: Value,
}

fn int(x: u32) -> Term {
    Val(Value::Int(x))
}
fn byte(x: u32) -> Term {
    Val(Value::Byte(x))
}

impl<'a> Reader<'a> {
    fn take(&mut self, kind: u32) -> Option<&'a [u64]> {
        let (k, a) = self.ops.next()?;
        (k == kind).then_some(a)
    }
    fn check(&mut self, kind: u32, args: &[u64]) -> Option<()> {
        (self.ops.next()? == (kind, args)).then_some(())
    }
    fn get(&self, delta: u64) -> Option<Term> {
        self.terms
            .get(self.terms.len().checked_sub(usize::try_from(delta).ok()?)?)
            .copied()
    }
    fn call_args(&self, a: &[u64]) -> Option<(u32, Vec<Term>)> {
        let &[0, 32768, ty, f, number, ref args @ ..] = a else {
            return None;
        };
        let Val(Value::Int(code)) = self.get(number)? else {
            return None;
        };
        let Val(func) = self.get(f)? else { return None };
        let declared = match func {
            Value::ResourceOp(t, n) if n == code => t,
            Value::Wave(t, n, fp) if n == code && fp == (n == 119) => t,
            Value::FloatOp(t, 4) if code == 54 => t,
            Value::Ssbo(t, n, false) if code == n && matches!(code, 70 | 140) => t,
            Value::Barrier(t) if code == 80 => t,
            Value::IntRawLoad(t) if code == 139 => t,
            Value::IntBufferLoad(t) if code == 59 => t,
            Value::Ssbo(t, 140, true) if code == 140 => t,
            _ => return None,
        };
        if ty != declared {
            return None;
        }
        Some((
            code,
            args.iter().map(|&d| self.get(d)).collect::<Option<_>>()?,
        ))
    }
    fn temp(&mut self) -> Term {
        let v = Temp(self.terms.len());
        self.terms.push(v);
        v
    }
    fn call(&mut self, n: u32, params: &[Term]) -> Option<Term> {
        let a = self.take(34)?;
        let (op, args) = self.call_args(a)?;
        if op != n || args != params {
            return None;
        }
        Some(if op == 80 { int(0) } else { self.temp() })
    }
    fn binary(&mut self, kind: u32, x: Term, y: Term, op: &[u64]) -> Option<Term> {
        let a = self.take(kind)?;
        let &[l, r, ref rest @ ..] = a else {
            return None;
        };
        if self.get(l)? != x || self.get(r)? != y || rest != op {
            return None;
        }
        Some(self.temp())
    }
    fn branch(&mut self, yes: u64, no: u64, test: Term) -> Option<()> {
        let a = self.take(11)?;
        let &[y, n, t] = a else {
            return None;
        };
        (yes == y && no == n && self.get(t)? == test).then_some(())
    }
    fn address(&mut self, index: Term) -> Option<Term> {
        let a = self.take(43)?;
        let &[0, ty, array, zero, i] = a else {
            return None;
        };
        if ty != u64::from(self.array.ty)
            || self.get(array)? != Val(Value::Shared(self.array))
            || self.get(zero)? != int(0)
            || self.get(i)? != index
        {
            return None;
        }
        Some(self.temp())
    }
    fn read(&mut self, addr: Term) -> Option<Term> {
        let a = self.take(20)?;
        let &[p, ty, 3, 0] = a else {
            return None;
        };
        if self.get(p)? != addr || ty != self.types.integer? {
            return None;
        }
        self.temp();
        self.check(3, &[1, self.types.float?, 11])?;
        Some(self.temp())
    }
    fn phi(&mut self, ty: u64, x: Term, a: u64, y: Term, b: u64) -> Option<Term> {
        let args = self.take(16)?;
        let &[t, dx, i, dy, j] = args else {
            return None;
        };
        let decode = |d: u64| {
            if d & 1 == 0 {
                self.get(d >> 1)
            } else if d > 1 {
                Some(Temp(self.terms.len().checked_add((d >> 1) as usize)?))
            } else {
                None
            }
        };
        if (ty, a, b) != (t, i, j) || decode(dx)? != x || decode(dy)? != y {
            return None;
        }
        Some(self.temp())
    }

    // Each wave contributes one partial sum. Check both paths of the wave-count
    // test and the exact induction, including the incoming edges of every phi.
    fn reduction(
        &mut self,
        group: u32,
        channel: u32,
        shared: &mut Option<(Term, Term, Term)>,
        guarded: bool,
        input: Term,
    ) -> Option<()> {
        let block = u64::from(channel) * 6;
        let partial = self.call(119, &[input, byte(0), byte(0)])?;
        let (width, count, mut many) = if let Some(old) = *shared {
            old
        } else {
            let width = self.call(112, &[])?;
            let count = self.binary(2, int(group), width, &[3])?;
            (width, count, int(0))
        };
        let leader = self.call(110, &[])?;
        let test = if guarded {
            if channel == 0 {
                many = self.binary(28, count, int(1), &[34])?;
            }
            self.binary(2, leader, many, &[10])?
        } else {
            leader
        };
        self.branch(block + 1, block + 2, test)?;
        let wave = self.binary(2, Lane, width, &[3])?;
        self.address(wave)?;
        let cast = self.take(3)?;
        let &[1, ptr, 11] = cast else {
            return None;
        };
        if !self
            .types
            .group_pointers
            .contains(&(ptr, self.types.float?))
        {
            return None;
        }
        self.temp();
        let store = self.take(44)?;
        let &[1, v, 3, 0] = store else {
            return None;
        };
        if self.get(v)? != partial {
            return None;
        }
        self.check(11, &[block + 2])?;
        self.call(80, &[int(9)])?;
        let (initial, start, fallback) = if guarded {
            (Val(Value::Literal(0)), int(0), partial)
        } else {
            let first = self.read(Val(self.first))?;
            if channel == 0 {
                many = self.binary(28, count, int(1), &[34])?;
            }
            (first, int(1), first)
        };
        *shared = Some((width, count, many));
        self.branch(block + 3, block + 6, many)?;
        self.check(11, &[block + 4])?;
        let back = Temp(self.terms.len() + 5);
        let next = Temp(self.terms.len() + 6);
        let acc = self.phi(self.types.float?, back, block + 4, initial, block + 3)?;
        let i = self.phi(self.types.integer?, next, block + 4, start, block + 3)?;
        let addr = self.address(i)?;
        let x = self.read(addr)?;
        let sum = self.binary(2, x, acc, &[0, 31])?;
        let inc = self.binary(2, i, int(1), &[0, 1])?;
        if sum != back || inc != next {
            return None;
        }
        let more = self.binary(28, inc, count, &[36])?;
        self.branch(block + 4, block + 5, more)?;
        self.check(11, &[block + 6])?;
        self.phi(self.types.float?, fallback, block + 2, sum, block + 5)?;
        *self.terms.last_mut()? = Sum(channel);
        Some(())
    }
}

struct Plan {
    pitch: u32,
    source: u32,
    stores: Vec<(u32, u32)>,
}

impl Reader<'_> {
    fn prove(mut self, group: u32, roots: &[Resource]) -> Option<Plan> {
        let [raw, cb] = roots else { return None };
        if raw.properties != (11, 0) || cb.properties.0 != 13 || cb.properties.1 > 16 {
            return None;
        }
        self.check(1, &[13])?;
        let mut lanes = [None, None];
        let mut input = None;
        let mut stores = Vec::<(u32, u32)>::new();
        let mut pitch = None;
        let mut done = false;
        while let Some(&(k, a)) = self.ops.as_slice().first() {
            if k == 10 && a.is_empty() {
                self.ops.next();
                if !done || self.ops.next().is_some() {
                    return None;
                }
                let (source, volume) = input?;
                let pitch = pitch?;
                if volume != (pitch != 0)
                    || stores.len() != if volume { 1 } else { 2 }
                    || stores.iter().any(|&(offset, _)| offset == source)
                    || !volume && stores[0].0 == stores[1].0
                {
                    return None;
                }
                return Some(Plan {
                    pitch,
                    source,
                    stores,
                });
            }
            let term = match (k, a) {
                (34, _) => {
                    let (code, params) = self.call_args(a)?;
                    if code == 119 && !done {
                        let (offset, volume) = input?;
                        let mut shared = None;
                        for channel in 0..2 {
                            let component = lanes[channel as usize]?;
                            if component != Component(offset, volume, channel) {
                                return None;
                            }
                            self.reduction(group, channel, &mut shared, !volume, component)?;
                        }
                        done = true;
                        continue;
                    }
                    match (code, params.as_slice()) {
                        (
                            217,
                            &[
                                Val(Value::Binding(r)),
                                Val(Value::Int(slot)),
                                Val(Value::Bool(false)),
                            ],
                        ) if r.slot == slot => Val(Value::Unannotated(
                            roots.iter().position(|res| res.reg == r)?,
                        )),
                        (
                            216,
                            &[
                                Val(Value::Unannotated(i)),
                                Val(Value::Properties(kind, data)),
                            ],
                        ) if roots.get(i)?.properties == (kind, data) => Val(Value::Handle(i)),
                        (94, &[Val(Value::Int(axis @ 0..=2))]) => Group(axis),
                        (95, &[Val(Value::Int(0))]) => Lane,
                        (59, &[Val(Value::Handle(1)), Val(Value::Int(0))]) => CbvRow,
                        (
                            139,
                            &[
                                Val(Value::Handle(0)),
                                Base(off),
                                Val(Value::Undef),
                                Val(Value::Byte(1)),
                                Val(Value::Int(4)),
                            ],
                        ) if off.is_multiple_of(4) => RawAddress(off),
                        (
                            218,
                            &[
                                IndexWord(o),
                                Val(Value::Bool(false)),
                                Val(Value::Bool(false)),
                            ],
                        ) => Direct(o),
                        (216, &[Direct(o), Val(Value::Properties(k, d))]) => View(o, k, d),
                        (68, &[View(o, 10, 521), Index, Val(Value::Undef)]) if input.is_none() => {
                            input = Some((o, false));
                            InputPair(o, false)
                        }
                        (
                            66,
                            &[
                                View(o, 4, 521),
                                Val(Value::Int(0)),
                                Lane,
                                Group(1),
                                Group(2),
                                Val(Value::Undef),
                                Val(Value::Undef),
                                Val(Value::Undef),
                            ],
                        ) if input.is_none() => {
                            input = Some((o, true));
                            InputPair(o, true)
                        }
                        (
                            140,
                            &[
                                View(o, HEAP_STRUCTURED_UAV, s @ 4..=2048),
                                Val(Value::Int(0)),
                                Scaled(0, 2),
                                Sum(c),
                                Val(Value::FloatUndef),
                                Val(Value::FloatUndef),
                                Val(Value::FloatUndef),
                                Val(Value::Byte(1)),
                                Val(Value::Int(4)),
                            ],
                        ) if done
                            && c as usize == stores.len()
                            && s.is_multiple_of(4)
                            && !input?.1 =>
                        {
                            pitch = Some(0);
                            stores.push((o, s));
                            self.ops.next();
                            continue;
                        }
                        (
                            69,
                            &[
                                View(o, 4106, 521),
                                RowIndex(p),
                                Val(Value::Undef),
                                Sum(0),
                                Sum(1),
                                Sum(0),
                                Sum(0),
                                Val(Value::Byte(15)),
                            ],
                        ) if done && stores.is_empty() && input?.1 => {
                            pitch = Some(p);
                            stores.push((o, 8));
                            self.ops.next();
                            continue;
                        }
                        _ => return None,
                    }
                }
                (26, &[s, c]) => match (self.get(s)?, c) {
                    (CbvRow, 0) => Base(0),
                    (RawAddress(o), 0) => IndexWord(o),
                    (InputPair(o, v), i @ 0..=1) => {
                        let lane = Component(o, v, i as u32);
                        lanes[i as usize] = Some(lane);
                        lane
                    }
                    _ => return None,
                },
                (2, &[a, b, op]) => match (self.get(a)?, self.get(b)?, op) {
                    (Base(0), Val(Value::Int(o)), 0) => Base(o),
                    (Group(axis), Val(Value::Int(shift @ 0..=15)), 7) => Scaled(axis, shift),
                    (Scaled(0, s), Lane, 0) if 1 << s == group => Index,
                    (Scaled(2, s), Group(1), 0) => RowIndex(1 << s),
                    _ => return None,
                },
                _ => return None,
            };
            self.terms.push(term);
            self.ops.next();
        }
        None
    }
}

impl Function<'_> {
    pub(in super::super) fn group_sums(&mut self, records: &Records) -> Result<Vec<(u32, u32)>> {
        if self.b.partition {
            return self.partition_groups(records);
        }
        let Some([width @ (32 | 64), 1, 1]) = self.b.compute_group else {
            return Err("DXIL sum thread group".into());
        };
        let &[array] = self.types.groups.as_slice() else {
            return Err("DXIL sum scratch arrays".into());
        };
        if !self.types.arrays.contains(&(
            u64::from(array.ty),
            8,
            self.types.integer.ok_or("sum type")?,
        )) {
            return Err("DXIL sum scratch type".into());
        }
        let first = array.constant(self.b, self.types.integer.unwrap(), 0)?;
        let mut registers = self.registers();
        if registers != [(1, 1), (158, 0)] {
            return Err("DXIL sum roots".into());
        }
        let r = Reader {
            ops: records.iter(FUNCTION).collect::<Vec<_>>().into_iter(),
            terms: self.values.iter().copied().map(Val).collect(),
            types: &self.types,
            array,
            first,
        };
        let plan = r
            .prove(width, &self.resources)
            .ok_or("unproven DXIL sum graph")?;
        let b = &mut self.b;
        let mut bind = |b: &mut Builder, number, offset| {
            registers.push((number, 0));
            b.heaps.push(HeapBinding {
                number,
                raw: 1,
                constant: 144,
                word: 0,
                offset,
            });
        };
        bind(b, 0, plan.source);
        if plan.pitch == 0 {
            storage_block(b, 0, 8, false)?;
        } else {
            b.declare(88, 5, &mut &[0x107000, 0, 0x5555][..])?;
        }
        for (i, &(offset, stride)) in plan.stores.iter().enumerate() {
            let n = 160 + i as u32;
            bind(b, n, offset);
            storage_block(b, n, stride, true)?;
            if plan.pitch != 0 {
                b.bindings.last_mut().unwrap().layers = Binding::FLOAT_BUFFER;
            }
        }
        plan.emit(b, width)?;
        b.sum_pitch = Some(plan.pitch);
        b.heap_store = true;
        b.heap_words = true;
        self.validate_heaps()?;
        Ok(registers)
    }
}

impl Plan {
    fn emit(&self, b: &mut Builder, width: u32) -> Result<()> {
        b.math.condition = true;
        let lane = b.dxil_thread_id(95, 0)?;
        let one = b.uint(1);
        let (pair, addresses, valid) = if self.pitch == 0 {
            let gx = b.dxil_thread_id(94, 0)?;
            let global = b.dxil_thread_id(93, 0)?;
            let (data, ptr) = b.resources[&0];
            let first = b.op(196, UINT, &[global, one]);
            let second = b.op(128, UINT, &[first, one]);
            let n = b.op(68, UINT, &[data, 0]);
            let mut ok = b.op(176, BOOL, &[second, n]);
            let mut components = [0; 2];
            for (v, i) in components.iter_mut().zip([first, second]) {
                let index = b.op(169, UINT, &[ok, i, ZERO]);
                let word = b.op(65, ptr, &[data, ZERO, index]);
                let x = b.op(61, UINT, &[word]);
                *v = b.op(124, FLOAT, &[x]);
            }
            for slot in [160, 161] {
                let size = b.op(68, UINT, &[b.resources[&slot].0, 0]);
                let fits = b.op(176, BOOL, &[gx, size]);
                ok = b.op(167, BOOL, &[ok, fits]);
            }
            (b.op(80, UV, &components), [(160, gx), (161, gx)], ok)
        } else {
            let y = b.dxil_thread_id(94, 1)?;
            let z = b.dxil_thread_id(94, 2)?;
            let pitch = b.uint(self.pitch);
            let base = b.op(132, UINT, &[z, pitch]);
            let i = b.op(128, UINT, &[base, y]);
            let first = b.op(196, UINT, &[i, one]);
            let second = b.op(128, UINT, &[first, one]);
            let n = b.op(68, UINT, &[b.resources[&160].0, 0]);
            let valid = b.op(176, BOOL, &[second, n]);
            let img = b.op(61, VOLUME, &[b.resources[&0].0]);
            let size = b.op(103, U3, &[img, ZERO]);
            let mut pos = [lane, y, z];
            for (axis, v) in pos.iter_mut().enumerate() {
                let extent = b.op(81, UINT, &[size, axis as u32]);
                let fits = b.op(176, BOOL, &[*v, extent]);
                *v = b.op(169, UINT, &[fits, *v, ZERO]);
            }
            let xyz = b.op(80, U3, &pos);
            let pixel = b.op(95, VECTOR, &[img, xyz, 2, ZERO]);
            (
                b.op(79, UV, &[pixel, pixel, 0, 1]),
                [(160, first), (160, second)],
                valid,
            )
        };
        // The source makes identical stores from each lane. Reduce both channels in
        // one balanced tree, with all lanes present at every workgroup barrier.
        let n = b.uint(width);
        let array = b.id();
        let ptr = b.id();
        let elem = b.id();
        let scratch = b.id();
        emit(&mut b.constants, 28, &[array, UV, n]);
        emit(&mut b.constants, 32, &[ptr, 4, array]);
        emit(&mut b.constants, 32, &[elem, 4, UV]);
        emit(&mut b.variables, 59, &[ptr, scratch, 4]);
        let mine = b.op(65, elem, &[scratch, lane]);
        emit(&mut b.body, 62, &[mine, pair]);
        let scope = b.uint(2);
        let semantics = b.uint(0x108);
        let mut half = width / 2;
        while half != 0 {
            emit(&mut b.body, 224, &[scope, scope, semantics]);
            let offset = b.uint(half);
            let mut active = b.op(176, BOOL, &[lane, offset]);
            if half == 1 {
                active = b.op(167, BOOL, &[active, valid]);
            }
            let add = b.id();
            let join = b.id();
            emit(&mut b.body, 247, &[join, 0]);
            emit(&mut b.body, 250, &[active, add, join]);
            emit(&mut b.body, 248, &[add]);
            let other = b.op(128, UINT, &[lane, offset]);
            let right = b.op(65, elem, &[scratch, other]);
            let x = b.op(61, UV, &[mine]);
            let y = b.op(61, UV, &[right]);
            let sum = b.op(129, UV, &[x, y]);
            if half == 1 {
                for (index, (slot, word)) in addresses.into_iter().enumerate() {
                    let v = b.op(81, FLOAT, &[sum, index as u32]);
                    let u = b.op(124, UINT, &[v]);
                    let (data, ty) = b.resources[&slot];
                    let out = b.op(65, ty, &[data, ZERO, word]);
                    emit(&mut b.body, 62, &[out, u]);
                }
            } else {
                emit(&mut b.body, 62, &[mine, sum]);
            }
            emit(&mut b.body, 249, &[join]);
            emit(&mut b.body, 248, &[join]);
            half /= 2;
        }
        Ok(())
    }
}
