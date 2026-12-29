type ScanLane = (usize, u8);

const BAD_SCAN: &str = "invalid DXBC mask scan";

fn scan_op<'a>(stream: &mut &'a [u32], code: u32) -> Result<&'a [u32]> {
    let (op, 0, None, args) = instruction(stream)? else {
        return Err(BAD_SCAN.into());
    };
    if op != code {
        return Err(BAD_SCAN.into());
    }
    Ok(args)
}

fn scalar_op<'a>(stream: &mut &'a [u32], code: u32) -> Result<(ScanLane, &'a [u32])> {
    let mut args = scan_op(stream, code)?;
    let (0, r, l) = target(&mut args)? else {
        return Err(BAD_SCAN.into());
    };
    if !l.is_power_of_two() {
        return Err(BAD_SCAN.into());
    }
    Ok(((r, l), args))
}

fn scalar_source(args: &mut &[u32], dst: ScanLane) -> Result<ScanLane> {
    loop_source(args, dst.1.trailing_zeros())
}

fn scan_step(
    stream: &mut &[u32],
    op: u32,
    lhs: ScanLane,
    rhs: Option<ScanLane>,
    suffix: &[u32],
) -> Result<ScanLane> {
    let (dst, mut args) = scalar_op(stream, op)?;
    let first = scalar_source(&mut args, dst)?;
    let second = if rhs.is_some() {
        Some(scalar_source(&mut args, dst)?)
    } else {
        None
    };
    if args != suffix
        || !((first == lhs && second == rhs)
            || (matches!(op, 1 | 87) && Some(first) == rhs && second == Some(lhs)))
    {
        return Err(BAD_SCAN.into());
    }
    Ok(dst)
}

fn scan_break(stream: &mut &[u32], test: ScanLane) -> Result<()> {
    let mut args = scan_op(stream, 3)?;
    if loop_source(&mut args, 0)? != test || !args.is_empty() {
        return Err(BAD_SCAN.into());
    }
    Ok(())
}

fn scan_writes(mut stream: &[u32], temps: usize, inner: bool) -> Result<Vec<u8>> {
    let mut changed = vec![0; temps];
    loop {
        let (op, flags, _, mut args) = instruction(&mut stream)?;
        match (op, flags) {
            (22, 0) if args.is_empty() => return Ok(changed),
            (1 | 30 | 41 | 42 | 59 | 60 | 84 | 85 | 87 | 138 | 139, 0) => (),
            (18 | 21, 0) | (31, 0 | 128) if !inner => continue,
            (32..=37 | 39 | 40 | 43 | 79 | 80 | 83 | 134..=137 | 140 | 141, 0)
            | (
                0 | 14..=17 | 24..=29 | 47 | 49..=52 | 54..=57 | 64..=68 | 71..=73 | 75 | 86 | 129,
                0 | 4,
            ) if !inner => (),
            _ => return Err(BAD_SCAN.into()),
        }
        let (0, r, m) = target(&mut args)? else {
            return Err(BAD_SCAN.into());
        };
        *changed.get_mut(r).ok_or(BAD_SCAN)? |= m;
    }
}

/// The 11 bits of the cursor above its bit index: the same word as a shift and a mask.
fn scan_field(stream: &mut &[u32], cursor: ScanLane) -> Result<()> {
    let (word, args) = scalar_op(stream, 138)?;
    let mut value = args
        .strip_prefix(&[0x4001, 11, 0x4001, 5])
        .ok_or(BAD_SCAN)?;
    if scalar_source(&mut value, word)? != cursor || !value.is_empty() {
        return Err(BAD_SCAN.into());
    }
    Ok(())
}

/// The lane that ends the loop when it is zero. It is the mask, or the mask with a comparison
/// that ends the loop early. An empty mask ends the loop in both.
fn scan_exit(stream: &mut &[u32], mask: ScanLane, live: &[ScanLane]) -> Result<ScanLane> {
    if stream.first().is_none_or(|token| token & 2047 != 39) {
        return Ok(mask);
    }
    let some = scan_step(stream, 39, mask, None, &[0x4001, 0])?;
    let (24 | 29 | 49 | 57, 0, None, mut args) = instruction(stream)? else {
        return Err(BAD_SCAN.into());
    };
    let (0, r, l) = target(&mut args)? else {
        return Err(BAD_SCAN.into());
    };
    let early = (r, l);
    let both = scan_step(stream, 1, some, Some(early), &[])?;
    if !l.is_power_of_two() || some == early || [some, early, both].iter().any(|v| live.contains(v))
    {
        return Err(BAD_SCAN.into());
    }
    Ok(both)
}

// The inner search can revisit an aligned word after the 16-bit cursor wraps.
// A second empty pass is a cycle only when all inputs depend on the low 16 bits
// or values invariant across the search.
fn scan_word(
    stream: &mut &[u32],
    cursor: ScanLane,
    mask: ScanLane,
    limit: ScanLane,
    n: usize,
) -> Result<()> {
    let mut stale = scan_writes(stream, n, true)?;
    if *stale.get(limit.0).ok_or(BAD_SCAN)? & limit.1 != 0 {
        return Err(BAD_SCAN.into());
    }
    loop {
        let mut peek = *stream;
        let (op, _, _, mut args) = instruction(&mut peek)?;
        let (_, r, m) = target(&mut args)?;
        if r == cursor.0 && m & cursor.1 != 0 {
            return Err(BAD_SCAN.into());
        }
        if op == 30 && args.ends_with(&[0x4001, 32]) {
            let advance = scan_step(stream, 30, cursor, None, &[0x4001, 32])?;
            if advance == mask
                || scan_step(stream, 1, advance, None, &[0x4001, !31])? != cursor
                || !scan_op(stream, 22)?.is_empty()
                || *stale.get(mask.0).ok_or(BAD_SCAN)? & mask.1 != 0
            {
                return Err(BAD_SCAN.into());
            }
            return Ok(());
        }
        // Extract a word index from the low 16 bits. Shader model 5 needs one instruction.
        if op == 138 && m.is_power_of_two() && args.starts_with(&[0x4001, 11, 0x4001, 5]) {
            scan_field(stream, cursor)?;
        } else if op == 85 && m.is_power_of_two() && args.ends_with(&[0x4001, 5]) {
            let word = scan_step(stream, 85, cursor, None, &[0x4001, 5])?;
            let idx = scan_step(stream, 1, word, None, &[0x4001, 2047])?;
            if word != idx {
                return Err(BAD_SCAN.into());
            }
        } else {
            for k in 0..match op {
                59 => 1,
                138 | 139 => 3,
                _ => 2,
            } {
                let token = *args.first().ok_or(BAD_SCAN)?;
                if token == 0x4001 {
                    take(&mut args)?;
                    take(&mut args)?;
                    continue;
                }
                if token == 0x4002 {
                    args = args.get(5..).ok_or(BAD_SCAN)?;
                    continue;
                }
                if token & !0x30 == 0x8010000a {
                    if op != 30 || args.get(1) != Some(&0x41) {
                        return Err(BAD_SCAN.into());
                    }
                    args = &args[2..];
                    let reg = take(&mut args)? as usize;
                    if *stale.get(reg).ok_or(BAD_SCAN)? & (1 << ((token >> 4) & 3)) != 0 {
                        return Err(BAD_SCAN.into());
                    }
                    continue;
                }
                let relative = token & !0xffc == 0x4208002;
                if relative {
                    take(&mut args)?;
                    take(&mut args)?;
                }
                let mut remaining = args;
                for lane in 0..4 {
                    if m & (1 << lane) == 0 {
                        continue;
                    }
                    remaining = args;
                    let loc = loop_source(&mut remaining, if relative { 0 } else { lane })?;
                    if !(op == 41 && k == 1 && !relative && loc == cursor)
                        && *stale.get(loc.0).ok_or(BAD_SCAN)? & loc.1 != 0
                    {
                        return Err(BAD_SCAN.into());
                    }
                }
                args = remaining;
            }
            if !args.is_empty() {
                return Err(BAD_SCAN.into());
            }
            *stream = peek;
        }
        *stale.get_mut(r).ok_or(BAD_SCAN)? &= !m;
    }
}

fn scan_layout(mut stream: &[u32], n: usize) -> Result<()> {
    let (limit, mut args) = scalar_op(&mut stream, 85)?;
    let packed = scalar_source(&mut args, limit)?;
    if args != [0x4001, 16] || packed == limit {
        return Err(BAD_SCAN.into());
    }
    let mut moves = Vec::new();
    while stream.first().is_some_and(|x| x & 2047 == 54) {
        let mut args = scan_op(&mut stream, 54)?;
        let (0, r, m) = target(&mut args)? else {
            return Err(BAD_SCAN.into());
        };
        for i in 0..4 {
            if m & (1 << i) == 0 {
                continue;
            }
            let dest = (r, 1 << i);
            let from = loop_source(&mut &args[..], i)?;
            if dest == limit
                || from == limit
                || moves.len() >= 2
                || moves.iter().any(|&(d, _)| d == from || d == dest)
            {
                return Err(BAD_SCAN.into());
            }
            moves.push((dest, from));
        }
    }
    if !scan_op(&mut stream, 48)?.is_empty() || moves.len() != 2 {
        return Err(BAD_SCAN.into());
    }
    let (empty, mut cmp) = scalar_op(&mut stream, 32)?;
    let mask = scalar_source(&mut cmp, empty)?;
    if cmp != [0x4001, 0] {
        return Err(BAD_SCAN.into());
    }
    let (offset, mut src) = scalar_op(&mut stream, 1)?;
    let cursor = scalar_source(&mut src, offset)?;
    if src != [0x4001, 65535] || !moves.contains(&(cursor, packed)) || cursor == mask {
        return Err(BAD_SCAN.into());
    }
    let previous = moves.iter().find(|(d, _)| *d == mask).ok_or(BAD_SCAN)?.1;
    let within = scan_step(&mut stream, 80, limit, Some(offset), &[])?;
    let flag = scan_step(&mut stream, 1, empty, Some(within), &[])?;
    if previous == packed
        || [offset, within].contains(&empty)
        || [empty, offset, within, flag]
            .iter()
            .any(|v| [limit, mask, cursor].contains(v))
    {
        return Err(BAD_SCAN.into());
    }
    scan_break(&mut stream, flag)?;
    scan_word(&mut stream, cursor, mask, limit, n)?;
    if scan_step(&mut stream, 54, cursor, None, &[])? != packed || packed == mask {
        return Err(BAD_SCAN.into());
    }
    let exit = scan_exit(&mut stream, mask, &[packed, previous, mask])?;
    scan_break(&mut stream, exit)?;

    let mut used = Vec::with_capacity(6);
    if stream.first().is_some_and(|token| token & 2047 == 136) {
        // Shader model 5 searches for the lowest live bit.
        used.push(scan_step(&mut stream, 136, mask, None, &[])?);
    } else {
        // Nonzero m: m & -m is a power of two, exactly representable by float.
        // Its unbiased exponent selects the one live bit removed by XOR.
        let neg = scan_step(&mut stream, 40, mask, None, &[])?;
        let bit = scan_step(&mut stream, 1, neg, Some(mask), &[])?;
        let value = scan_step(&mut stream, 86, bit, None, &[])?;
        let biased = scan_step(&mut stream, 85, value, None, &[0x4001, 23])?;
        let index = scan_step(&mut stream, 30, biased, None, &[0x4001, (-127i32) as u32])?;
        used.extend([neg, bit, value, biased, index]);
    }
    let index = used[used.len() - 1];
    let (one, mut shift) = scalar_op(&mut stream, 41)?;
    if take(&mut shift)? != 0x4001
        || take(&mut shift)? != 1
        || scalar_source(&mut shift, one)? != index
        || !shift.is_empty()
        || used
            .iter()
            .chain([&one])
            .any(|v| [packed, mask].contains(v))
        || scan_step(&mut stream, 87, mask, Some(one), &[])? != previous
    {
        return Err(BAD_SCAN.into());
    }
    let writes = scan_writes(stream, n, false)?;
    for (r, m) in [packed, previous] {
        if *writes.get(r).ok_or(BAD_SCAN)? & m != 0 {
            return Err(BAD_SCAN.into());
        }
    }
    Ok(())
}

impl Builder {
    fn mask_scan(
        &mut self,
        stream: &mut &[u32],
        enclosing: usize,
        budget: &mut usize,
    ) -> Result<u32> {
        scan_layout(stream, self.temps.len())?;
        self.scan_loop(stream, false, enclosing, budget)
    }

    fn scan_loop(
        &mut self,
        stream: &mut &[u32],
        inner: bool,
        enclosing: usize,
        budget: &mut usize,
    ) -> Result<u32> {
        let [entry, header, body, next, merge] = std::array::from_fn(|_| self.id());
        let mut changed = vec![0u8; self.temps.len()];
        let mut look = *stream;
        let mut nested = 0;
        loop {
            let (op, _, _, mut args) = instruction(&mut look)?;
            match op {
                3 | 18 | 21 | 31 => continue,
                48 => nested += 1,
                22 if nested == 0 => break,
                22 => nested -= 1,
                _ => *changed.get_mut(target(&mut args)?.1).ok_or(BAD_SCAN)? = 15,
            }
        }
        if self.body.len() + changed.len() * 7 > 1 << 20 {
            return Err("excessive DXBC loop size".into());
        }
        let patches = self.loop_phis(entry, header, next, changed);
        let guard = if inner {
            let zero = self.uint(0);
            let count = self.op(245, UINT, &[zero, entry, 0, next]);
            Some((count, self.body.len() - 2))
        } else {
            None
        };
        emit(&mut self.body, 246, &[merge, next, 0]);
        emit(&mut self.body, 249, &[body]);
        emit(&mut self.body, 248, &[body]);
        let mut exit = None;
        let mut label = body;
        let mut branches = Vec::new();
        loop {
            let (op, flags, dim, mut args) = instruction(stream)?;
            match op {
                3 => {
                    let mut done = self.condition(&mut args, false)?;
                    if let Some((count, patch)) = guard {
                        // One initial partial word, then a full circuit of 2048 aligned words.
                        // The mask is still empty by then, which ends the outer loop as well.
                        // Cutting it with a discard would cost every pixel its early depth test.
                        let max = self.uint(1 + (1 << 16) / 32);
                        let looped = self.op(170, BOOL, &[count, max]);
                        done = self.op(166, BOOL, &[done, looped]);
                        let one = self.uint(1);
                        let inc = self.op(128, UINT, &[count, one]);
                        self.body[patch] = inc;
                    }
                    label = self.id();
                    emit(&mut self.body, 250, &[done, merge, label]);
                    emit(&mut self.body, 248, &[label]);
                    exit = Some(self.temps.clone());
                }
                48 if !inner => label = self.scan_loop(stream, true, enclosing, budget)?,
                18 | 21 | 31 if op != 31 || enclosing + branches.len() < 32 => {
                    label = self.selection((op, flags), &mut args, &mut branches, label, budget)?
                }
                22 if branches.is_empty() => break,
                22 | 31 | 48 => return Err(BAD_SCAN.into()),
                32..=37 | 39 | 40 | 42 | 43 | 79 | 80 | 83..=85 | 134..=141 => {
                    self.integer_math(op, &mut args, 0)?
                }
                _ => self.arithmetic(op, &mut args, 0, flags == 4, dim)?,
            }
            if !args.is_empty() || self.body.len() > 1 << 20 {
                return Err(BAD_SCAN.into());
            }
        }
        self.loop_end(patches, exit.ok_or(BAD_SCAN)?, header, next, merge);
        Ok(merge)
    }
}
