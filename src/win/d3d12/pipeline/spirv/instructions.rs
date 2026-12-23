pub(super) fn ops(w: &[u32]) -> impl Iterator<Item = &[u32]> {
    let mut rest = w.get(5..).unwrap_or_default();
    std::iter::from_fn(move || {
        let n = (rest.first()? >> 16) as usize;
        let (op, tail) = rest.split_at_checked(n)?;
        rest = tail;
        (!op.is_empty()).then_some(op)
    })
}

pub(super) fn emit(w: &mut Vec<u32>, code: u32, a: &[u32]) {
    w.push(((a.len() as u32 + 1) << 16) | code);
    w.extend_from_slice(a);
}
