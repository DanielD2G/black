const BAD_SEARCH: &str = "unproven DXBC float search";

// Only a straight-line suffix of unsaturated MOVs can prove the value at loop entry.
fn search_literal(mut setup: &[u32], (reg, mask): ScanLane) -> Result<f32> {
    let mut literal = None;
    loop {
        match instruction(&mut setup)? {
            (48, 0, _, []) => return literal.map(f32::from_bits).ok_or_else(|| BAD_SEARCH.into()),
            (54, 0, _, mut args) => {
                let (file, r, lanes) = target(&mut args)?;
                if file == 0 && r == reg && lanes & mask != 0 {
                    literal = match args {
                        [0x4001, word] => Some(*word),
                        [0x4002, words @ ..] if words.len() == 4 => {
                            Some(words[mask.trailing_zeros() as usize])
                        }
                        _ => None,
                    };
                }
            }
            _ => return Err(BAD_SEARCH.into()),
        }
    }
}

fn search_plan(
    setup: &[u32],
    mut scan: &[u32],
    temps: usize,
    budget: &mut u32,
) -> Result<Vec<bool>> {
    let (bound, mut args) = scalar_op(&mut scan, 49)?;
    let counter = scalar_source(&mut args, bound)?;
    let &[0x4001, end] = args else {
        return Err(BAD_SEARCH.into());
    };
    let start = search_literal(setup, counter)?;
    let end = f32::from_bits(end);
    // A unit step between consecutive binary32 integers is exact, including at the endpoints.
    if ![start, end]
        .into_iter()
        .all(|v| v.abs() <= 16777216.0 && v.fract() == 0.0)
    {
        return Err(BAD_SEARCH.into());
    }
    let trips = (end as i32 - start as i32).max(0) as u32;
    *budget = budget.checked_sub(trips).ok_or(BAD_SEARCH)?;
    let (edge, _) = scalar_op(&mut scan, 49)?;
    let test = scan_step(&mut scan, 1, bound, Some(edge), &[])?;
    if bound == edge || [bound, edge, test].contains(&counter) {
        return Err(BAD_SEARCH.into());
    }
    scan_break(&mut scan, test)?;

    let mut changed = vec![0u8; temps];
    for (r, m) in [bound, edge, test] {
        *changed.get_mut(r).ok_or(BAD_SEARCH)? |= m;
    }
    // Each iteration is straight-line and admits at most one explicit-LOD texture read.
    let mut step = None;
    let mut sample = false;
    for i in 0..=16 {
        let (op, flags, _, mut args) = instruction(&mut scan)?;
        match (op, flags) {
            (22, 0) if args.is_empty() => break,
            _ if i == 16 => return Err(BAD_SEARCH.into()),
            (72, 0) if !sample => sample = true,
            (0 | 15 | 50 | 54 | 56 | 64, 0) => (),
            _ => return Err(BAD_SEARCH.into()),
        }
        let (0, r, m) = target(&mut args)? else {
            return Err(BAD_SEARCH.into());
        };
        *changed.get_mut(r).ok_or(BAD_SEARCH)? |= m;
        if r == counter.0 && m & counter.1 != 0 {
            if op != 0 || step.is_some() {
                return Err(BAD_SEARCH.into());
            }
            let a = scalar_source(&mut args, counter)?;
            let b = scalar_source(&mut args, counter)?;
            step = Some(if a == counter {
                b
            } else if b == counter {
                a
            } else {
                return Err(BAD_SEARCH.into());
            });
        }
    }
    let step = step.ok_or(BAD_SEARCH)?;
    if *changed.get(step.0).ok_or(BAD_SEARCH)? & step.1 != 0 || search_literal(setup, step)? != 1.0
    {
        return Err(BAD_SEARCH.into());
    }
    Ok(changed.into_iter().map(|m| m != 0).collect())
}

fn edge_search_plan(mut scan: &[u32], temps: usize) -> Result<(Vec<bool>, ScanLane)> {
    let (bound, args) = scalar_op(&mut scan, 49)?;
    let varying = |op: u32| op & !0x30 == 0x10100a;
    let (mut coordinate, positive) = match args {
        [a, _, _, _] if varying(*a) => (&args[2..], false),
        [_, _, b, _] if varying(*b) => (&args[..2], true),
        _ => return Err(BAD_SEARCH.into()),
    };
    let axis = scalar_source(&mut coordinate, bound)?;
    let (threshold, args) = scalar_op(&mut scan, 49)?;
    let [0x4001, cutoff, _, _] = args else {
        return Err(BAD_SEARCH.into());
    };
    let edge = scalar_source(&mut &args[2..], threshold)?;
    let active = scan_step(&mut scan, 1, bound, Some(threshold), &[])?;
    let (cross, args) = scalar_op(&mut scan, 24)?;
    let &[0x10000a, color, 0x4001, 0] = args else {
        return Err(BAD_SEARCH.into());
    };
    let test = scan_step(&mut scan, 1, active, Some(cross), &[])?;
    scan_break(&mut scan, test)?;

    let (uv, color) = (axis.0, color as usize);
    let mut sample = scan_op(&mut scan, 72)?;
    if target(&mut sample)? != (0, color, 15)
        || !matches!(sample, [0x100046, r, 0x107e46 | 0x107e16, _, 0x106000, _, 0x4001, 0] if *r as usize == uv)
    {
        return Err(BAD_SEARCH.into());
    }
    let mut advance = scan_op(&mut scan, 50)?;
    if target(&mut advance)? != (0, uv, 3) {
        return Err(BAD_SEARCH.into());
    }
    let &[0x208046, _, _, 0x4002, x, y, _, _, 0x100046, r] = advance else {
        return Err(BAD_SEARCH.into());
    };
    let (step, other) = match axis.1 {
        1 => (f32::from_bits(x), f32::from_bits(y)),
        2 => (f32::from_bits(y), f32::from_bits(x)),
        _ => return Err(BAD_SEARCH.into()),
    };
    let (update, args) = scalar_op(&mut scan, 54)?;
    if r as usize != uv
        || color == uv
        || bound == threshold
        || active == cross
        || !f32::from_bits(*cutoff).is_finite()
        || !step.is_finite()
        || step == 0.0
        || (step > 0.0) != positive
        || other != 0.0
        || edge != (uv, 4)
        || update != edge
        || args != [0x10001a, color as u32]
        || !scan_op(&mut scan, 22)?.is_empty()
    {
        return Err(BAD_SEARCH.into());
    }
    let mut changed = vec![false; temps];
    for (reg, lanes) in [bound, threshold, active, cross, test] {
        if (reg == uv && lanes & 7 != 0) || (reg == color && lanes & 1 != 0) {
            return Err(BAD_SEARCH.into());
        }
        *changed.get_mut(reg).ok_or(BAD_SEARCH)? = true;
    }
    *changed.get_mut(uv).ok_or(BAD_SEARCH)? = true;
    *changed.get_mut(color).ok_or(BAD_SEARCH)? = true;
    Ok((changed, axis))
}

impl Builder {
    fn float_search(
        &mut self,
        setup: &[u32],
        stream: &mut &[u32],
        budget: &mut u32,
    ) -> Result<u32> {
        let (changed, axis) = match search_plan(setup, stream, self.temps.len(), budget) {
            Ok(changed) => (changed, None),
            Err(_) => {
                let (changed, axis) =
                    edge_search_plan(stream, self.temps.len()).map_err(|_| BAD_SEARCH)?;
                (changed, Some(axis))
            }
        };
        let [entry, header, body, next, merge] = std::array::from_fn(|_| self.id());
        let patches = self.loop_phis(entry, header, next, changed);
        let guard = if let Some((reg, mask)) = axis {
            let initial = self.id();
            emit(&mut self.constants, 42, &[BOOL, initial]);
            let stalled = self.op(245, BOOL, &[initial, entry, 0, next]);
            let patch = self.body.len() - 2;
            let lane = mask.trailing_zeros();
            let before = self.op(81, FLOAT, &[self.temps[reg].read(mask)?, lane]);
            Some((reg, lane, before, patch, stalled))
        } else {
            None
        };
        let mut exit = None;
        loop {
            let (op, _, dimension, mut args) = instruction(stream)?;
            match op {
                22 => break,
                3 => {
                    let mut done = self.condition(&mut args, false)?;
                    if let Some((_, _, _, _, stalled)) = guard {
                        done = self.op(166, BOOL, &[done, stalled]);
                    }
                    emit(&mut self.body, 246, &[merge, next, 0]);
                    emit(&mut self.body, 250, &[done, merge, body]);
                    emit(&mut self.body, 248, &[body]);
                    exit = Some(self.temps.clone());
                }
                _ => self.arithmetic(op, &mut args, 0, false, dimension)?,
            }
            if !args.is_empty() {
                return Err("extra DXBC float search operands".into());
            }
        }
        if let Some((reg, lane, before, patch, _)) = guard {
            // An unchanged coordinate would repeat the same explicit-LOD sample and exit test forever.
            let after = self.op(81, FLOAT, &[self.temps[reg].value, lane]);
            self.body[patch] = self.op(180, BOOL, &[before, after]);
        }
        self.loop_end(patches, exit.ok_or(BAD_SEARCH)?, header, next, merge);
        Ok(merge)
    }
}
