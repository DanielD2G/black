use super::super::{GLSL, UINT};
use super::{BOOL, FLOAT, FUNCTION, Function, Records, Result, ScalarTypes, Value, emit};

#[derive(Clone, Copy)]
struct Op<'a> {
    id: usize,
    kind: u32,
    args: &'a [u64],
}
impl<'a> Op<'a> {
    fn source(&self, delta: u64) -> Option<usize> {
        self.id
            .checked_sub(usize::try_from(delta).ok()?)
            .filter(|&i| i < self.id)
    }
    fn intrinsic(&self, values: &[Value]) -> Option<(Value, u32, &'a [u64])> {
        let &[0, 32768, ty, f, number, ref rest @ ..] = self.args else {
            return None;
        };
        let &Value::Int(code) = values.get(self.source(number)?)? else {
            return None;
        };
        let call = *values.get(self.source(f)?)?;
        let t = match call {
            Value::ResourceOp(t, op) if op == code => t,
            Value::IntRawLoad(t) if code == 139 => t,
            Value::IntBufferLoad(t) if code == 59 => t,
            Value::FloatOp(t, 1) if matches!(code, 7 | 27 | 28) && rest.len() == 1 => t,
            Value::FloatOp(t, 2) if code == 35 && rest.len() == 2 => t,
            _ => return None,
        };
        (ty == t && self.kind == 34).then_some((call, code, rest))
    }
    fn phi(&self, ty: u64, a: u64, b: u64) -> Option<(usize, usize)> {
        let &[t, p, x, q, y] = self.args else {
            return None;
        };
        if self.kind != 16 || (t, x, y) != (ty, a, b) {
            return None;
        }
        let decode = |d: u64| {
            if d & 1 != 0 && d > 1 {
                self.id.checked_add((d >> 1) as usize)
            } else {
                self.source(d >> 1)
            }
        };
        Some((decode(p)?, decode(q)?))
    }
    fn cmp(&self, code: u64) -> Option<(usize, usize)> {
        let &[a, b, c] = self.args else { return None };
        (self.kind == 28 && c == code).then_some((self.source(a)?, self.source(b)?))
    }
    fn step(&self, values: &[Value], index: usize) -> bool {
        let &[x, one, 0, 2] = self.args else {
            return false;
        };
        self.kind == 2
            && self.source(x) == Some(index)
            && self.source(one).and_then(|i| values.get(i)) == Some(&Value::Int(1))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Term {
    Unknown,
    Thread(u32),
    Coord(u32, bool),
    Raw(usize),
    Lane(usize, u32),
    Scaled(u32, bool, usize),
    Sat(u32, bool, usize),
    Product(u32, bool, [usize; 2]),
    Rounded(u32, bool, [usize; 2]),
    Limit(u32, bool, [usize; 2]),
}

// Each axis has bounds floor(N*saturate(t*s)) and ceil(N*saturate((t+1)*s)).
// The two RAW addresses are kept for the per-dispatch proof.
fn term(op: Op, values: &[Value], terms: &[Term]) -> Option<Term> {
    use Term::*;
    let get = |a| terms.get(op.source(a)?).copied();
    let literal = |a| values.get(op.source(a)?).copied();
    Some(match (op.kind, op.args) {
        (34, _) => match op.intrinsic(values)? {
            (_, 93, &[axis]) => {
                let Value::Int(k @ 0..=1) = literal(axis)? else {
                    return None;
                };
                Thread(k)
            }
            (Value::ResourceOp(_, 139), 139, &[_, addr, _, mask, _])
                if literal(mask) == Some(Value::Byte(3)) =>
            {
                Raw(op.source(addr)?)
            }
            (_, 7, &[x]) => {
                let Scaled(ax, hi, s) = get(x)? else {
                    return None;
                };
                Sat(ax, hi, s)
            }
            (_, code @ (27 | 28), &[x]) => {
                let Product(ax, hi, p) = get(x)? else {
                    return None;
                };
                if hi != (code == 28) {
                    return None;
                }
                Rounded(ax, hi, p)
            }
            (_, 59 | 217 | 216, _) => Unknown,
            _ => return None,
        },
        (26, &[x, lane @ 0..=1]) => {
            if let Raw(addr) = get(x)? {
                Lane(addr, lane as u32)
            } else {
                Unknown
            }
        }
        (3, &[x, _, 5]) => {
            let Thread(ax) = get(x)? else { return None };
            Coord(ax, false)
        }
        (3, &[x, _, 4]) => {
            let Rounded(ax, hi, p) = get(x)? else {
                return None;
            };
            Limit(ax, hi, p)
        }
        (2, [_, _, 0]) => Unknown,
        (2, &[x, one, 0, 31]) if literal(one) == Some(Value::Literal(1f32.to_bits())) => {
            let Coord(ax, false) = get(x)? else {
                return None;
            };
            Coord(ax, true)
        }
        (2, &[x, y, 2, 31]) => match (get(x)?, get(y)?) {
            (Lane(s, k), Coord(ax, hi)) | (Coord(ax, hi), Lane(s, k)) if k == ax => {
                Scaled(ax, hi, s)
            }
            (Lane(n, k), Sat(ax, hi, s)) | (Sat(ax, hi, s), Lane(n, k)) if k == ax => {
                Product(ax, hi, [n, s])
            }
            _ => return None,
        },
        _ => return None,
    })
}

pub(super) struct Window {
    linear: Records,
    params: [usize; 2],
    axes: [(usize, usize); 2],
    load: [usize; 8],
    store: [usize; 9],
}

fn handle(
    ops: &[Op],
    values: &[Value],
    base: usize,
    next: usize,
    out: &mut Records,
    kind: u32,
) -> Option<usize> {
    let [setup @ .., read, extract, heap, annotation] = ops else {
        return None;
    };
    if let [raw] = setup {
        let (_, 216, &[_, props]) = raw.intrinsic(values)? else {
            return None;
        };
        if values.get(raw.source(props)?) != Some(&Value::Properties(11, 0)) {
            return None;
        }
    } else if !setup.is_empty() {
        return None;
    }
    let (Value::IntRawLoad(_), _, _) = read.intrinsic(values)? else {
        return None;
    };
    let (_, 218, [1, _, _]) = heap.intrinsic(values)? else {
        return None;
    };
    let (_, 216, &[1, props]) = annotation.intrinsic(values)? else {
        return None;
    };
    if extract.kind != 26
        || extract.args != [1, 0]
        || values.get(annotation.source(props)?) != Some(&Value::Properties(kind, 265))
    {
        return None;
    }
    for (i, op) in ops.iter().enumerate() {
        let mut args = op.args.to_vec();
        if op.kind == 34 {
            for arg in &mut args[3..] {
                let old = op.source(*arg)?;
                let new = if old < base {
                    old
                } else {
                    next.checked_add(old.checked_sub(ops[0].id)?)?
                };
                *arg = (next + i).checked_sub(new)? as u64;
            }
        }
        out.instruction(op.kind, &args);
    }
    Some(next + ops.len() - 1)
}

pub(super) fn prove(records: &Records, values: &[Value], types: &ScalarTypes) -> Option<Window> {
    let mut iter = records.iter(FUNCTION);
    if iter.next() != Some((1, &[9][..])) {
        return None;
    }
    let mut blocks: [Vec<Op>; 9] = Default::default();
    let mut b = 0;
    let mut id = values.len();
    for (i, (kind, args)) in iter.enumerate() {
        if i >= 128 || args.len() > 16 {
            return None;
        }
        let op = Op { id, kind, args };
        blocks.get_mut(b)?.push(op);
        if matches!(kind, 10 | 11) {
            b += 1
        } else if kind != 34 || op.intrinsic(values)?.1 != 67 {
            id += 1
        }
    }
    if b != 9 {
        return None;
    }
    let [entry, x_pre, finish, exit, outer, y_pre, back, latch, inner] = &blocks;
    let [prefix @ .., x_test, x_branch] = entry.as_slice() else {
        return None;
    };
    let [result, dst @ .., store, ret] = exit.as_slice() else {
        return None;
    };
    let [total, x, y_test, y_branch] = outer.as_slice() else {
        return None;
    };
    let [carry, x_add, x_cmp, x_next] = latch.as_slice() else {
        return None;
    };
    let [sum, y, src @ .., load, extract, max, y_add, y_cmp, y_next] = inner.as_slice() else {
        return None;
    };
    let jump = |ops: &[Op], to| matches!(ops, [op] if op.kind == 11 && op.args == [to]);
    let cond = |op: &Op, a, b| op.kind == 11 && op.args == [a, b, 1];
    let (f, t) = (types.float?, types.integer?);
    let (xl, xh) = x_test.cmp(38)?;
    let (yl, yh) = y_test.cmp(38)?;
    let (zero, last) = result.phi(f, 0, 2)?;
    if !jump(x_pre, 4)
        || !jump(finish, 3)
        || !jump(y_pre, 8)
        || !jump(back, 7)
        || !cond(x_branch, 3, 1)
        || !cond(y_branch, 7, 5)
        || !cond(x_next, 4, 2)
        || !cond(y_next, 8, 6)
        || ret.kind != 10
        || !ret.args.is_empty()
        || values.get(zero) != Some(&Value::Literal(0))
        || last != carry.id
        || total.phi(f, 7, 1)? != (carry.id, zero)
        || x.phi(t, 7, 1)? != (x_add.id, xl)
        || carry.phi(f, 4, 6)? != (total.id, max.id)
        || sum.phi(f, 8, 5)? != (max.id, total.id)
        || y.phi(t, 8, 5)? != (y_add.id, yl)
        || !x_add.step(values, x.id)
        || !y_add.step(values, y.id)
        || x_cmp.cmp(40)? != (x.id, xh)
        || y_cmp.cmp(40)? != (y.id, yh)
    {
        return None;
    }
    let (_, 66, &[1, mip, cx, cy, z, ox, oy, oz]) = load.intrinsic(values)? else {
        return None;
    };
    let (_, 35, &[1, prev]) = max.intrinsic(values)? else {
        return None;
    };
    let (_, 67, &[1, dx, dy, unused, r, g, bl, a, mask]) = store.intrinsic(values)? else {
        return None;
    };
    if load.source(cx)? != x.id
        || load.source(cy)? != y.id
        || extract.kind != 26
        || extract.args != [1, 0]
        || max.source(prev)? != sum.id
        || [r, g, bl, a]
            .iter()
            .any(|&d| store.source(d) != Some(result.id))
    {
        return None;
    }
    let mut linear = Records::default();
    linear.instruction(1, &[1]);
    let mut facts = vec![Term::Unknown; values.len()];
    for &op in prefix {
        facts.push(term(op, values, &facts)?);
        linear.instruction(op.kind, op.args);
    }
    let axes = [(xl, xh), (yl, yh)];
    let Term::Limit(0, false, params) = *facts.get(xl)? else {
        return None;
    };
    if facts
        .iter()
        .any(|term| matches!(term, Term::Limit(_,_,p) if *p!=params))
    {
        return None;
    }
    let out = [store.source(dx)?, store.source(dy)?];
    for (i, (lo, hi)) in axes.into_iter().enumerate() {
        if *facts.get(lo)? != Term::Limit(i as u32, false, params)
            || *facts.get(hi)? != Term::Limit(i as u32, true, params)
            || *facts.get(out[i])? != Term::Thread(i as u32)
        {
            return None;
        }
    }
    let n = facts.len();
    let input = handle(src, values, n, n, &mut linear, 2)?;
    let target = handle(dst, values, n, input + 1, &mut linear, 4098)?;
    linear.instruction(10, &[]);
    let c = |op: &Op, d| op.source(d).filter(|&k| k < values.len());
    Some(Window {
        linear,
        params,
        axes,
        load: [
            input,
            c(load, mip)?,
            0,
            0,
            c(load, z)?,
            c(load, ox)?,
            c(load, oy)?,
            c(load, oz)?,
        ],
        store: [
            target,
            out[0],
            out[1],
            c(store, unused)?,
            0,
            0,
            0,
            0,
            c(store, mask)?,
        ],
    })
}

impl Window {
    pub(super) fn emit(mut self, f: &mut Function<'_>) -> Result<()> {
        if !matches!(f.b.compute_group, Some([_, _, 1])) {
            return Err("DXIL window group depth".into());
        }
        f.b.window = Some([0; 2]);
        f.run(&self.linear, &[], &[])?;
        let mut offsets = [0; 2];
        for (out, idx) in offsets.iter_mut().zip(self.params) {
            let Some(&Value::HeapAddress(144, 0, offset)) = f.values.get(idx) else {
                return Err("DXIL window address".into());
            };
            *out = offset;
        }
        f.b.window = Some(offsets);
        if f.values.len() != self.store[0] + 1 {
            return Err("invalid DXIL window operands".into());
        }
        let mut start = [0; 2];
        let mut extent = [0; 2];
        let mut last = [0; 2];
        let n = f.values.len();
        let one = f.b.uint(1);
        for (axis, (lo, hi)) in self.axes.into_iter().enumerate() {
            start[axis] = f.integer((n - lo) as u64, false)?;
            let end = f.integer((n - hi) as u64, false)?;
            last[axis] = end;
            let diff = f.b.op(130, UINT, &[end, start[axis]]);
            extent[axis] = f.b.op(128, UINT, &[diff, one]);
        }
        // Flatten the inclusive x-outer, y-inner scan without reordering any FMax.
        // The CPU checks the two scale/extent pairs before each dispatch.
        let b = &mut f.b;
        b.math.glsl = true;
        b.math.condition = true;
        let zero = b.uint(0);
        let init = b.id();
        emit(&mut b.constants, 43, &[FLOAT, init, 0]);
        let area = b.op(132, UINT, &extent);
        let limit = b.uint(256);
        let bound = b.op(12, UINT, &[GLSL, 38, area, limit]);
        let [next_x, next_y] = std::array::from_fn(|_| b.id());
        let [pre, head, body, step, exit, next, updated] = std::array::from_fn(|_| b.id());
        emit(&mut b.body, 249, &[pre]);
        emit(&mut b.body, 248, &[pre]);
        emit(&mut b.body, 249, &[head]);
        emit(&mut b.body, 248, &[head]);
        let index = b.op(245, UINT, &[zero, pre, next, step]);
        let acc = b.op(245, FLOAT, &[init, pre, updated, step]);
        let x = b.op(245, UINT, &[start[0], pre, next_x, step]);
        let y = b.op(245, UINT, &[start[1], pre, next_y, step]);
        let test = b.op(176, BOOL, &[index, bound]);
        emit(&mut b.body, 246, &[exit, step, 0]);
        emit(&mut b.body, 250, &[test, body, exit]);
        emit(&mut b.body, 248, &[body]);
        for (i, coord) in [x, y].into_iter().enumerate() {
            self.load[2 + i] = f.values.len();
            f.values.push(Value::Integer(coord, false));
        }
        let load = self.load.map(|k| (f.values.len() - k) as u64);
        let Value::Row(v, 1) = f.resource_op(66, &load)? else {
            return Err("DXIL window input".into());
        };
        let b = &mut f.b;
        let pixel = b.op(81, FLOAT, &[v, 0]);
        emit(&mut b.body, 12, &[FLOAT, updated, GLSL, 80, pixel, acc]);
        emit(&mut b.body, 249, &[step]);
        emit(&mut b.body, 248, &[step]);
        let wrap = b.op(170, BOOL, &[y, last[1]]);
        let inc_x = b.op(128, UINT, &[x, one]);
        let inc_y = b.op(128, UINT, &[y, one]);
        emit(&mut b.body, 169, &[UINT, next_x, wrap, inc_x, x]);
        emit(&mut b.body, 169, &[UINT, next_y, wrap, start[1], inc_y]);
        emit(&mut b.body, 128, &[UINT, next, index, one]);
        emit(&mut b.body, 249, &[head]);
        emit(&mut b.body, 248, &[exit]);
        self.store[4..8].fill(f.values.len());
        f.values.push(Value::Float(acc));
        let store = self.store.map(|k| (f.values.len() - k) as u64);
        f.compute_store(&store)
    }
}

#[test]
fn window_edges_require_unit_steps_and_backward_or_forward_phi_sources() {
    let values = [Value::Int(1), Value::Int(2)];
    let op = |kind, args| Op { id: 8, kind, args };
    assert!(op(2, &[2, 8, 0, 2]).step(&values, 6));
    assert!(!op(2, &[2, 7, 0, 2]).step(&values, 6));
    assert!(!op(2, &[1, 8, 0, 2]).step(&values, 6));
    assert!(!op(2, &[2, 8, 1, 2]).step(&values, 6));
    let phi = op(16, &[3, 7, 7, 8, 1]);
    assert_eq!(phi.phi(3, 7, 1), Some((11, 4)));
    assert!(phi.phi(3, 1, 7).is_none());
    assert!(op(16, &[3, 1, 7, 8, 1]).phi(3, 7, 1).is_none());
    assert!(op(16, &[3, 0, 7, 8, 1]).phi(3, 7, 1).is_none());
    let values = [
        Value::FloatOp(3, 2),
        Value::Int(35),
        Value::Int(36),
        Value::Int(66),
    ];
    assert!(
        op(34, &[0, 32768, 3, 8, 7, 1, 2])
            .intrinsic(&values)
            .is_some()
    );
    assert!(
        op(34, &[0, 32768, 3, 8, 6, 1, 2])
            .intrinsic(&values)
            .is_none()
    );
    assert!(
        op(34, &[0, 32768, 3, 8, 5, 1, 2])
            .intrinsic(&values)
            .is_none()
    );
}
