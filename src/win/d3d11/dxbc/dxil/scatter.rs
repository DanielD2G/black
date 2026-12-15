impl Function<'_> {
    pub(super) fn scatter_load(&mut self, args: &[u64], float: bool) -> Result<Option<Value>> {
        if self.b.scatter.is_none() {
            return Ok(None);
        }
        let Some(&handle) = args.first() else {
            return Err("missing scatter resource".into());
        };
        if self
            .handle(handle, Class::Texture)
            .is_ok_and(|r| r.properties == (11, 0))
        {
            return Ok(None);
        }
        self.ssbo_op(139, float, args)
    }

    // Follow the actual source of the sentinel test. Every UAV load and store
    // must use the very same SSA value, which the dispatcher checks for uniqueness.
    pub(super) fn prove_scatter(&self, records: &super::Records, start: usize) -> Option<[u32; 3]> {
        #[derive(Clone, Copy, PartialEq)]
        enum Term {
            Other,
            Thread,
            WordRow(u32),
            Word(u32),
            Below(u32),
            Source(u32),
            IndexRow(u32, u32),
            Index(u32, u32),
            Skip(usize),
        }
        use Term::*;
        let mut terms = vec![Other; start];
        let mut count = None;
        let mut index = None;
        let mut writes = 0;
        let mut ops = records.iter(super::FUNCTION);
        if ops.next() != Some((1, &[4][..])) {
            return None;
        }
        while let Some((k, args)) = ops.next() {
            let id = terms.len();
            let src = |d: u64| id.checked_sub(usize::try_from(d).ok()?).filter(|&i| i < id);
            let term = |d: u64| terms.get(src(d)?).copied();
            let val = |d: u64| self.values.get(src(d)?).copied();
            let kind = |d: u64| {
                let Value::Handle(i) = val(d)? else {
                    return None;
                };
                Some(self.resources.get(i)?.properties.0)
            };
            let t = match (k, args) {
                (34, &[0, 32768, _, f, _, ref rest @ ..]) => match (val(f)?, rest) {
                    (Value::ResourceOp(_, 93), &[a]) if val(a)? == Value::Int(0) => Thread,
                    (Value::IntRawLoad(_), &[h, a, _, m, _])
                        if kind(h)? == 11 && val(m)? == Value::Byte(1) =>
                    {
                        let Value::HeapAddress(144, 0, delta) = val(a)? else {
                            return None;
                        };
                        WordRow(delta)
                    }
                    (Value::IntRawLoad(_), &[h, a, field, m, _])
                        if kind(h)? == STRUCTURED && val(m)? == Value::Byte(1) =>
                    {
                        let (Source(first), Value::Int(offset)) = (term(a)?, val(field)?) else {
                            return None;
                        };
                        IndexRow(first, offset)
                    }
                    (Value::ResourceOp(_, 139), &[h, a, ..])
                        if kind(h)? == STRUCTURED && matches!(term(a)?, Source(_)) =>
                    {
                        Other
                    }
                    (Value::ResourceOp(_, 139) | Value::IntRawLoad(_), &[h, a, ..])
                        if index.is_some() && kind(h)? == STRUCT_UAV && src(a) == index =>
                    {
                        Other
                    }
                    (Value::Ssbo(_, 140, _), &[h, a, ..])
                        if kind(h)? == STRUCT_UAV && src(a) == index && index.is_some() =>
                    {
                        writes += 1;
                        continue;
                    }
                    (
                        Value::ResourceOp(_, 62 | 216 | 217 | 218)
                        | Value::IntBufferLoad(_)
                        | Value::FloatOp(..),
                        _,
                    ) => Other,
                    _ => return None,
                },
                (26, &[row, 0]) => match term(row)? {
                    WordRow(d) => Word(d),
                    IndexRow(d, f) => Index(d, f),
                    _ => Other,
                },
                (28, &[x, y, 36]) => match (term(x)?, term(y)?) {
                    (Thread, Word(d)) => Below(d),
                    _ => Other,
                },
                (28, &[x, y, 32])
                    if val(y)? == Value::Int(u32::MAX) && matches!(term(x)?, Index(..)) =>
                {
                    Skip(src(x)?)
                }
                (2, [a, b, 0]) => match (term(*a)?, term(*b)?) {
                    (Thread, Word(d)) | (Word(d), Thread) if count.is_some() => Source(d),
                    _ => Other,
                },
                (11, &[1, 3, test]) if count.is_none() => {
                    let Below(n) = term(test)? else { return None };
                    count = Some(n);
                    continue;
                }
                (11, &[3, 2, test]) if count.is_some() && index.is_none() => {
                    let Skip(i) = term(test)? else { return None };
                    index = Some(i);
                    continue;
                }
                (11, &[3])
                    if writes > 0
                        && ops.next() == Some((10, &[][..]))
                        && ops.next().is_none()
                        && self.values.len() == id =>
                {
                    let Index(first, field) = terms[index?] else {
                        return None;
                    };
                    return Some([first, count?, field]);
                }
                (2 | 3 | 26 | 28 | 29, _) => Other,
                _ => return None,
            };
            terms.push(t);
        }
        None
    }
}

impl Function<'_> {
    // A short-circuit Boolean merge hides values computed only after the first
    // test. Give the inner selection its own exit so those IDs still dominate.
    pub(super) fn nested_scatter(&self, records: &super::Records) -> Result<super::Records> {
        let mut result = super::Records::default();
        let mut block = 0;
        for (op, args) in records.iter(super::FUNCTION) {
            match (block, op, args) {
                (0, 1, [4]) => result.instruction(1, &[5]),
                (0, 11, [1, 3, test]) => {
                    result.instruction(11, &[1, 4, *test]);
                    block = 1
                }
                (1, 11, [3, 2, _]) => {
                    result.instruction(11, args);
                    block = 2
                }
                (2, 11, [3]) => {
                    result.instruction(11, args);
                    result.instruction(11, &[4]);
                    block = 3
                }
                (3, 10, []) => {
                    result.instruction(op, args);
                    block = 4
                }
                (_, 1 | 10 | 11 | 16, _) | (3.., _, _) => {
                    return Err("unsupported DXIL scatter graph".into());
                }
                _ => result.instruction(op, args),
            }
        }
        if block != 4 {
            return Err("incomplete DXIL scatter".into());
        }
        Ok(result)
    }
}
