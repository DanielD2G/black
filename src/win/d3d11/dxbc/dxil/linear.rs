use super::{FUNCTION, Records, Value};

#[derive(Copy, Clone, PartialEq)]
enum Term {
    Other,
    Thread(u32),
    Size(usize),
    Axis(usize, u32),
    Below(usize, u32),
    Inside(usize),
    Row(usize),
    Index(usize),
}

// Prove a single conditional write to y * width + x. The dispatcher checks
// the same uint2 in the uploaded RAW range against the bound UAV length.
pub(super) fn prove(records: &Records, values: &[Value]) -> Option<usize> {
    use Term::*;
    let mut ops = records.iter(FUNCTION);
    if ops.next() != Some((1, &[3][..])) {
        return None;
    }
    let mut terms = vec![Other; values.len()];
    let mut inside = None;
    let mut stored = false;
    while let Some((k, args)) = ops.next() {
        let id = terms.len();
        let source = |d: u64| id.checked_sub(usize::try_from(d).ok()?).filter(|&i| i < id);
        let term = |d: u64| terms.get(source(d)?).copied();
        let t = match (k, args) {
            (34, &[0, 32768, _, f, _, ref rest @ ..]) => match (*values.get(source(f)?)?, rest) {
                (Value::ResourceOp(_, 93), &[axis]) => match *values.get(source(axis)?)? {
                    Value::Int(i @ 0..=1) => Thread(i),
                    _ => Other,
                },
                (Value::IntRawLoad(_), &[_, addr, _, mask, _])
                    if values.get(source(mask)?) == Some(&Value::Byte(3)) =>
                {
                    Size(source(addr)?)
                }
                (Value::ResourceOp(_, 69), &[_, index, ..])
                    if inside.is_some() && !stored && term(index)? == Index(inside?) =>
                {
                    stored = true;
                    continue;
                }
                (
                    Value::ResourceOp(_, 59 | 62 | 139 | 216 | 217 | 218)
                    | Value::IntBufferLoad(_)
                    | Value::IntRawLoad(_)
                    | Value::FloatOp(..),
                    _,
                ) => Other,
                _ => return None,
            },
            (26, &[v, lane @ 0..=1]) => match term(v)? {
                Size(i) => Axis(i, lane as u32),
                _ => Other,
            },
            (28, &[x, y, 36]) => match (term(x)?, term(y)?) {
                (Thread(a), Axis(i, b)) if a == b => Below(i, a),
                _ => Other,
            },
            (2, [x, y, op, ..]) => match (term(*x)?, term(*y)?, op) {
                (Below(i, a), Below(j, b), 10) if i == j && a != b => Inside(i),
                (Thread(1), Axis(i, 0), 2) | (Axis(i, 0), Thread(1), 2) => Row(i),
                (Thread(0), Row(i), 0) | (Row(i), Thread(0), 0) => Index(i),
                _ => Other,
            },
            (11, &[1, 2, c]) if inside.is_none() => {
                let Inside(i) = term(c)? else { return None };
                inside = Some(i);
                continue;
            }
            (11, &[2]) if stored && ops.next() == Some((10, &[][..])) && ops.next().is_none() => {
                return inside;
            }
            (3 | 26 | 28 | 29, _) => Other,
            _ => return None,
        };
        terms.push(t);
    }
    None
}
