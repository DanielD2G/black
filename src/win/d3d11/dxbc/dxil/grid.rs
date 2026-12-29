use super::{FUNCTION, Records, ScalarTypes, Value};

#[derive(Clone, Copy)]
struct Op<'a> {
    kind: u32,
    args: &'a [u64],
    id: usize,
    result: bool,
}

fn absolute(id: usize, delta: u64) -> Option<usize> {
    id.checked_sub(usize::try_from(delta).ok()?)
}

impl Op<'_> {
    fn call(&self, constants: &[Value]) -> Option<Value> {
        let [_, 32768, _, function, ..] = self.args else {
            return None;
        };
        constants.get(absolute(self.id, *function)?).copied()
    }

    fn phi(&self, ty: u64, from: usize, back: usize) -> Option<(usize, usize)> {
        let &[t, init, a, step, b] = self.args else {
            return None;
        };
        if self.kind != 16
            || ty != t
            || from as u64 != a
            || back as u64 != b
            || init & 1 != 0
            || step & 1 == 0
            || step == 1
        {
            return None;
        }
        Some((
            absolute(self.id, init >> 1)?,
            self.id.checked_add((step >> 1) as usize)?,
        ))
    }
}

// DXC emits a post-test on the original counter. Proving -1, +1 and
// termination here lets each Gather use ConstOffset without any dynamic offset.
fn axis(
    constants: &[Value],
    counter: usize,
    seed: usize,
    update: usize,
    latch: &[Op],
    head: usize,
    exit: usize,
) -> Option<()> {
    let [add, test, branch] = latch else {
        return None;
    };
    let &[x, step, 0, 2] = add.args else {
        return None;
    };
    let &[y, bound, 40] = test.args else {
        return None;
    };
    (constants.get(seed) == Some(&Value::Int(u32::MAX))
        && add.kind == 2
        && add.id == update
        && absolute(add.id, x)? == counter
        && constants.get(absolute(add.id, step)?) == Some(&Value::Int(2))
        && test.kind == 28
        && absolute(test.id, y)? == counter
        && constants.get(absolute(test.id, bound)?) == Some(&Value::Int(0))
        && branch.kind == 11
        && branch.args == [head as u64, exit as u64, 1])
    .then_some(())
}

struct Expansion<'a> {
    constants: &'a [Value],
    types: &'a ScalarTypes,
    records: Records,
    map: Vec<Option<usize>>,
    next: usize,
}

impl Expansion<'_> {
    fn copy(&mut self, op: Op, body: bool) -> Option<bool> {
        let mut args = op.args.to_vec();
        let mut gather = false;
        let deps = match (op.kind, op.args) {
            (2, [a, t, _, _, _])
                if !body
                    && Some(*t) == self.types.float
                    && *a <= u32::MAX as u64
                    && *a > i32::MAX as u64 =>
            {
                // A forward reference uses a wrapped 32-bit delta and an explicit type.
                let source = op.id.checked_add((*a as u32).wrapping_neg() as usize)?;
                args.remove(1);
                args[0] = (self.next.checked_sub(self.map.get(source).copied()??)?) as u64;
                1..2
            }
            (2, [_, _, _] | [_, _, _, _]) => 0..2,
            (26, [_, _]) => 0..1,
            (34, _) => {
                match op.call(self.constants)? {
                    Value::ResourceOp(_, 73) => gather = true,
                    Value::ResourceOp(_, 216 | 218 | 139)
                    | Value::IntRawLoad(_)
                    | Value::FloatOp(..) => (),
                    Value::Quad(_, true) | Value::ResourceOp(_, 67) if !body => (),
                    _ => return None,
                }
                3..args.len()
            }
            _ => return None,
        };
        for arg in &mut args[deps] {
            let old = absolute(op.id, *arg)?;
            let source = self.map.get(old).copied()??;
            *arg = self.next.checked_sub(source)? as u64;
        }
        self.records.instruction(op.kind, &args);
        if op.result {
            self.map[op.id] = Some(self.next);
            self.next += 1;
        }
        Some(gather)
    }
}

pub(super) fn unroll(
    records: &Records,
    constants: &[Value],
    types: &ScalarTypes,
    builder: &mut super::Builder,
) -> Option<Records> {
    let mut iter = records.iter(FUNCTION);
    let (1, &[count @ 7..=64]) = iter.next()? else {
        return None;
    };
    let exit = count as usize - 1;
    let pre = exit - 5;
    let after = pre + 1;
    let outer = pre + 2;
    let latch = outer + 1;
    let inner = latch + 1;
    if !matches!(iter.next_back(), Some((10, [])))
        || !matches!(iter.next_back(), Some((11, [a, b, 1])) if *a == inner as u64 && *b == latch as u64)
    {
        return None;
    }
    let mut blocks = vec![Vec::new(); exit + 1];
    let mut current = 0;
    let mut next = constants.len();
    for (k, (kind, args)) in records.iter(FUNCTION).skip(1).enumerate() {
        if k >= 512 || args.len() > 20 {
            return None;
        }
        let mut op = Op {
            kind,
            args,
            id: next,
            result: true,
        };
        op.result = match kind {
            10 | 11 => false,
            2 | 3 | 16 | 26 | 28 => true,
            34 => match op.call(constants)? {
                Value::ResourceOp(_, 67) => false,
                Value::ResourceOp(..)
                | Value::FloatOp(..)
                | Value::Quad(..)
                | Value::IntRawLoad(_)
                | Value::IntBufferLoad(_) => true,
                _ => return None,
            },
            _ => return None,
        };
        next += usize::from(op.result);
        blocks.get_mut(current)?.push(op);
        current += usize::from(kind == 10 || kind == 11);
    }
    if current != exit + 1
        || !matches!(
            blocks[exit].as_slice(),
            [Op {
                kind: 10,
                args: [],
                ..
            }]
        )
    {
        return None;
    }
    let jump = |block: usize, target: usize| matches!(blocks[block].last(), Some(Op { kind: 11, args, .. }) if *args == [target as u64]);
    if !jump(pre, outer) || !jump(outer, inner) || !jump(after, exit) {
        return None;
    }
    let rows = &blocks[outer];
    let cols = &blocks[inner];
    let carries = rows.len().checked_sub(2)?;
    if !(1..=8).contains(&carries) || cols.len() < carries + 5 {
        return None;
    }
    let i = rows[carries];
    let j = cols[carries];
    let (ix, inext) = i.phi(types.integer?, pre, latch)?;
    let (iy, jnext) = j.phi(types.integer?, outer, inner)?;
    axis(constants, i.id, ix, inext, &blocks[latch], outer, after)?;
    axis(
        constants,
        j.id,
        iy,
        jnext,
        &cols[cols.len() - 3..],
        inner,
        latch,
    )?;
    let body = &cols[carries + 1..cols.len() - 3];
    let start = blocks[after][0].id;
    // Both levels must carry the same accumulator from the inner body.
    let mut updates = Vec::new();
    for (x, y) in rows[..carries].iter().zip(cols) {
        let (initial, step) = x.phi(types.float?, pre, latch)?;
        let (seed, back) = y.phi(types.float?, outer, inner)?;
        if initial >= start || seed != x.id || step != back {
            return None;
        }
        let source = body.get(back.checked_sub(body[0].id)?)?;
        if !matches!((source.kind, source.args), (2, [_, _, 0, 31])) {
            return None;
        }
        updates.push((initial, back));
    }
    // Keep the acyclic prefix and expand the four iterations into one block.
    let mut plan = Expansion {
        constants,
        types,
        records: Records::default(),
        map: vec![None; next],
        next: start,
    };
    let tail = &blocks[after][..blocks[after].len() - 1];
    let reduce = tail
        .iter()
        .any(|op| matches!(op.kind, 34) && matches!(op.call(constants), Some(Value::Quad(..))));
    let n = if reduce { count - 1 } else { count - 3 };
    plan.records.instruction(1, &[n]);
    for (block, ops) in blocks[..=pre].iter().enumerate() {
        for op in ops {
            if op.kind == 10 {
                return None;
            }
            if op.kind != 11 {
                plan.records.instruction(op.kind, op.args);
                continue;
            }
            let mut args = op.args.to_vec();
            let n = match args.len() {
                1 => 1,
                3 => 2,
                _ => return None,
            };
            for target in &mut args[..n] {
                match *target as usize {
                    t if t <= pre => (),
                    t if t == exit => *target = (after + 1) as u64,
                    t if block == pre && t == outer => *target = after as u64,
                    _ => return None,
                }
            }
            plan.records.instruction(11, &args);
        }
    }
    for (k, v) in plan.map[..start].iter_mut().enumerate() {
        *v = Some(k);
    }
    let one = constants.iter().position(|v| *v == Value::Int(1))?;
    // Only the phi inputs are visible across iterations. The continuation
    // may use the final reductions, but no other value from the cloned body.
    for x in [ix, one] {
        for y in [iy, one] {
            plan.map[start..].fill(None);
            plan.map[i.id] = Some(x);
            plan.map[j.id] = Some(y);
            for (phi, &(init, _)) in cols.iter().zip(&updates) {
                plan.map[phi.id] = Some(init);
            }
            let mut gather = false;
            for &op in body {
                gather |= plan.copy(op, true)?;
            }
            if !gather {
                return None;
            }
            for (init, source) in &mut updates {
                *init = plan.map[*source]?;
            }
        }
    }
    plan.map[start..].fill(None);
    for (id, old) in updates {
        plan.map[old] = Some(id);
    }
    let tail = if reduce {
        let Some([w, h, 1]) = builder.compute_group else {
            return None;
        };
        if !(w.is_multiple_of(2) && h.is_multiple_of(2)) {
            return None;
        }
        reduction(&mut plan, &blocks, pre, tail)?
    } else {
        tail
    };
    for &op in tail {
        plan.copy(op, false)?;
    }
    plan.records.instruction(11, &[n - 1]);
    plan.records.instruction(10, &[]);
    builder.quad_writer = reduce;
    Some(plan.records)
}

#[derive(Clone, Copy, PartialEq)]
enum Fact {
    Unknown,
    Thread(u32),
    Parity(u32),
    Swap(usize, u32),
    Flipped(u32),
    Both,
    Half(u32),
    Mask,
    Predicate,
    Sample,
    Uniform,
    Row,
    Tile,
}

fn reduction<'a>(
    plan: &mut Expansion,
    blocks: &[Vec<Op>],
    pre: usize,
    tail: &'a [Op<'a>],
) -> Option<&'a [Op<'a>]> {
    use Fact::*;
    if !matches!(pre, 2 | 4) {
        return None;
    }
    let header = pre - 2;
    let fallback = pre - 1;
    let active = pre + 1;
    let constants = plan.constants;
    let mut facts = vec![Unknown; plan.map.len()];
    let mut condition = None;
    let mut writers = [0; 2];
    // The optional diamond tests whether diagonal reads invert both parity bits.
    // For even X and Y group sizes this always selects the original coordinates.
    let mut identity = false;
    for (i, ops) in blocks.iter().enumerate().take(active + 1) {
        for op in ops {
            let id = op.id;
            let val = |arg| constants.get(absolute(id, arg)?).copied();
            let fact = |arg| facts.get(absolute(id, arg)?).copied();
            let call = if op.kind == 34 {
                op.call(constants)?
            } else {
                Value::Entry
            };
            let f = match (op.kind, op.args, call) {
                (11, &[2, 1, d], _) if i == 0 && header == 2 && fact(d) == Some(Both) => {
                    identity = true;
                    continue;
                }
                (11, &[a, b, d], _)
                    if i == header
                        && a == fallback as u64
                        && b == pre as u64
                        && fact(d) == Some(Predicate) =>
                {
                    condition = Some(absolute(id, d)?);
                    continue;
                }
                (11, &[2], _) if i == 1 && header == 2 => continue,
                (11, &[to], _) if i == fallback && to as usize == blocks.len() - 1 => continue,
                (11, [_], _) if i == pre || i == active => continue,
                (11, _, _) => return None,
                (34, &[_, _, _, _, _, axis], Value::ResourceOp(_, 93)) => {
                    let Value::Int(lane @ 0..=1) = val(axis)? else {
                        return None;
                    };
                    Thread(lane)
                }
                (2, &[x, k, 10], _) if i == 0 && val(k) == Some(Value::Int(1)) => {
                    let Thread(lane) = fact(x)? else { return None };
                    Parity(lane)
                }
                (34, &[_, _, _, _, _, x, d], Value::Quad(_, false))
                    if val(d) == Some(Value::Byte(2)) =>
                {
                    Swap(absolute(id, x)?, 2)
                }
                (28, &[x, y, 33], _) if fact(y)? == Swap(absolute(id, x)?, 2) => {
                    let Parity(axis) = fact(x)? else { return None };
                    Flipped(axis)
                }
                (2, &[x, y, 10], _) if fact(x)? == Flipped(0) && fact(y)? == Flipped(1) => Both,
                (16, &[_, _, 1, d, 0], _) if i == header && identity && d & 1 == 0 => fact(d >> 1)?,
                (2, &[x, k, 8], _) if val(k) == Some(Value::Int(1)) && i == header => {
                    let Thread(lane) = fact(x)? else { return None };
                    Half(lane)
                }
                (34, &[_, _, _, _, _, _, _, x, y, ..], Value::ResourceOp(_, 66))
                    if fact(x)? == Half(0) && fact(y)? == Half(1) =>
                {
                    Sample
                }
                (26, &[x, 0], _) if fact(x)? == Sample => Mask,
                (28, &[x, z, 1, ..], _)
                    if fact(x)? == Mask && val(z) == Some(Value::Literal(0)) =>
                {
                    Predicate
                }
                // The guarded profile only admits RAW reads relative to the root constant.
                (34, _, Value::ResourceOp(_, 139)) => Uniform,
                (26, &[x, _], _) if fact(x)? == Uniform => Uniform,
                (34, &[_, _, _, _, _, x, d], Value::Quad(_, true)) if i == active => {
                    let Value::Byte(axis @ 0..=1) = val(d)? else {
                        return None;
                    };
                    Swap(absolute(id, x)?, axis)
                }
                (2, &[x, y, 0, 31], _) if i == active => {
                    reduced(fact(x)?, absolute(id, y)?, fact(y)?)
                }
                (34, &[_, _, _, _, _, _, x, y, _, r, g, b, a, _], Value::ResourceOp(_, 67))
                    if i == active || i == fallback =>
                {
                    if fact(x)? != Half(0) || fact(y)? != Half(1) {
                        return None;
                    }
                    let mode = usize::from(i == active);
                    for c in [r, g, b, a] {
                        if fact(c)? != [Uniform, Tile][mode] {
                            return None;
                        }
                    }
                    writers[mode] += 1;
                    continue;
                }
                (34, _, Value::ResourceOp(_, 67)) => return None,
                _ => Unknown,
            };
            if op.result {
                facts[id] = f
            }
        }
    }
    if writers != [2, 2] || header == 2 && !identity {
        return None;
    }
    let split = tail
        .iter()
        .position(|op| op.kind == 34 && matches!(op.call(constants), Some(Value::Quad(_, true))))?;
    let (scale, ops) = tail.split_at(split);
    if scale.is_empty() || scale.len() > 8 {
        return None;
    }
    for &op in scale {
        if op.kind != 2 || !matches!(op.args, [_, _, _, 2, 31]) {
            return None;
        }
        plan.copy(op, false)?;
    }
    // Both branches join before the first exchange. Bypass lanes carry zero
    // through all exchanges and skip the stores after the final reduction.
    plan.records.instruction(11, &[(active + 1) as u64]);
    let zero = constants.iter().position(|v| *v == Value::Literal(0))?;
    let prev = scale
        .iter()
        .map(|op| plan.map[op.id])
        .collect::<Option<Vec<_>>>()?;
    plan.map[blocks[pre][0].id..].fill(None);
    for (op, old) in scale.iter().zip(prev) {
        plan.records.instruction(
            16,
            &[
                plan.types.float?,
                ((plan.next - zero) * 2) as u64,
                fallback as u64,
                ((plan.next - old) * 2) as u64,
                active as u64,
            ],
        );
        plan.map[op.id] = Some(plan.next);
        plan.next += 1;
    }
    let mut next = 0;
    for &op in ops {
        if !matches!((op.kind, op.args), (2, [_, _, 0, 31]))
            && !(op.kind == 34 && matches!(op.call(constants), Some(Value::Quad(_, true))))
        {
            break;
        }
        plan.copy(op, false)?;
        next += 1;
    }
    if ops[next..]
        .iter()
        .any(|op| op.kind == 34 && matches!(op.call(constants), Some(Value::Quad(..))))
    {
        return None;
    }
    plan.records.instruction(
        11,
        &[
            (active + 3) as u64,
            (active + 2) as u64,
            (plan.next - condition?) as u64,
        ],
    );
    Some(&ops[next..])
}

fn reduced(exchange: Fact, source: usize, input: Fact) -> Fact {
    use Fact::*;
    if exchange == Swap(source, 0) {
        Row
    } else if exchange == Swap(source, 1) && input == Row {
        Tile
    } else {
        Unknown
    }
}

#[test]
fn quad_reduction_requires_the_same_operand_on_both_axes() {
    use Fact::*;
    assert!(reduced(Swap(4, 0), 4, Unknown) == Row);
    assert!(reduced(Swap(9, 1), 9, Row) == Tile);
    for (other, source, input) in [
        (Swap(4, 1), 9, Row),
        (Swap(9, 1), 9, Unknown),
        (Swap(9, 2), 9, Row),
        (Swap(9, 0), 9, Row),
    ] {
        assert!(reduced(other, source, input) != Tile);
    }
}
