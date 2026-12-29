include!("mask_scan.rs");

fn loop_source(args: &mut &[u32], lane: u32) -> Result<(usize, u8)> {
    let token = take(args)?;
    let from = match token & !0xff0 {
        0x10000a if token & 0xfc0 == 0 => token >> 4,
        0x100006 => token >> (4 + 2 * lane),
        _ => return Err("expected DXBC loop register".into()),
    };
    Ok((take(args)? as usize, 1 << (from & 3)))
}

/// Whether this lane of an instruction receives the counter plus one. It does in an
/// addition to it, and in a copy of a register that already holds that sum.
fn advances(op: u32, args: &[u32], lane: u32, counter: (usize, u8), next: &[(usize, u8)]) -> bool {
    let mut args = args;
    let Ok(source) = loop_source(&mut args, lane) else {
        return false;
    };
    match (op, args) {
        (30, [0x4001, value]) => source == counter && *value == 1,
        (30, [0x4002, values @ ..]) => {
            source == counter && values.len() == 4 && values[lane as usize] == 1
        }
        (54, []) => next.contains(&source),
        _ => false,
    }
}

impl Builder {
    fn counted_loop(
        &mut self,
        stream: &mut &[u32],
        depth: u32,
        enclosing: usize,
        budget: &mut usize,
    ) -> Result<u32> {
        if depth >= 8 {
            return Err("excessive DXBC loop nesting".into());
        }
        if depth == 0
            && self.pixel
            && !self.d3d12
            && matches!(instruction(&mut &stream[..])?, (85, 0, _, _))
        {
            return self.mask_scan(stream, enclosing, budget);
        }
        let (test @ (33 | 34 | 80), 0, _, mut cmp) = instruction(stream)? else {
            return Err("expected DXBC loop comparison".into());
        };
        let flag = target(&mut cmp)?;
        if flag.0 != 0 || !flag.2.is_power_of_two() {
            return Err("expected scalar DXBC loop test".into());
        }
        let lane = flag.2.trailing_zeros();
        let mut limit_register = None;
        let mut bound = |args: &mut &[u32]| -> Result<(u32, u32)> {
            if args.first().is_some_and(|op| op & !0xff0 == 0x10000a) {
                let mut peek = *args;
                limit_register = Some(loop_source(&mut peek, lane)?);
            } else if !args
                .first()
                .is_some_and(|&op| matches!(op, 0x4001 | 0x4002) || op & !0xffc == 0x208002)
            {
                return Err("unsupported DXBC loop bound".into());
            }
            let limit = self.operand(args)?;
            Ok((limit.read(flag.2)?, limit.ceiling.lane(lane)))
        };
        let (counter, (limit, highest)) = if test != 34 {
            (loop_source(&mut cmp, lane)?, bound(&mut cmp)?)
        } else {
            let limit = bound(&mut cmp)?;
            (loop_source(&mut cmp, lane)?, limit)
        };
        if flag.1 == counter.0 && flag.2 & counter.1 != 0
            || counter.0 >= self.temps.len()
            || limit_register.is_some_and(|(r, m)| flag.1 == r && flag.2 & m != 0)
        {
            return Err("invalid DXBC loop counter".into());
        }
        // Implicit texture gradients and derivatives require uniform control flow. Direct3D 11
        // shaders have passed the check of their own compiler, which accepts more bounds than
        // the ones proven here.
        let uniform = self.pixel
            && !self.may_discard
            && depth == 0
            && enclosing == 0
            && self.temps[counter.0].uniform & counter.1 != 0
            && limit_register.is_none_or(|(r, m)| self.temps[r].uniform & m != 0);
        let (3, 128, _, mut br) = instruction(stream)? else {
            return Err("expected DXBC conditional break".into());
        };
        if !cmp.is_empty() || loop_source(&mut br, 0)? != (flag.1, flag.2) || !br.is_empty() {
            return Err("invalid DXBC conditional break".into());
        }
        let mut changed = vec![0u8; self.temps.len()];
        *changed.get_mut(flag.1).ok_or("invalid DXBC loop test")? = flag.2;
        let mut scan = *stream;
        let mut increment = false;
        // The registers that hold the next value of the counter.
        let mut next = Vec::new();
        let mut nested = 0;
        let mut conditional = 0;
        loop {
            let (op, flags, _, mut args) = instruction(&mut scan)?;
            match (op, flags) {
                (31, 0 | 128) if enclosing + conditional < 32 => {
                    conditional += 1;
                    continue;
                }
                (18, 0) if conditional != 0 => continue,
                (21, 0) if conditional != 0 => {
                    conditional -= 1;
                    continue;
                }
                (22, 0) if args.is_empty() => {
                    if nested == 0 {
                        break;
                    }
                    nested -= 1;
                    continue;
                }
                (48, 0) if args.is_empty() => {
                    if depth + nested + 1 >= 8 {
                        return Err("excessive DXBC loop nesting".into());
                    }
                    let mut lookahead = scan;
                    if !matches!(instruction(&mut lookahead)?, (33 | 34 | 80, 0, _, _)) {
                        return Err("expected DXBC loop comparison".into());
                    }
                    nested += 1;
                    continue;
                }
                (3, 128) if nested > 0 => continue,
                _ => {}
            }
            let destinations = match (op, flags) {
                (38 | 77, 0) => paired_targets(&mut args)?,
                (11 | 12 | 69 | 74 | 122..=125, 0 | 4)
                    if uniform && nested == 0 && conditional == 0 || self.pixel && !self.d3d12 =>
                {
                    [Some(target(&mut args)?), None]
                }
                (32..=37 | 39 | 40 | 42 | 43 | 79 | 80 | 83..=85 | 134..=141, 0)
                | (
                    0..=1
                    | 14..=17
                    | 24..=30
                    | 41
                    | 45
                    | 47
                    | 49..=52
                    | 54..=57
                    | 59..=60
                    | 64..=68
                    | 71..=73
                    | 75
                    | 86..=87
                    | 129,
                    0 | 4,
                ) => [Some(target(&mut args)?), None],
                _ => return Err(format!("unsupported DXBC loop opcode {op}")),
            };
            for (file, reg, lanes) in destinations.into_iter().flatten() {
                if file != 0 || reg >= changed.len() {
                    return Err("invalid DXBC loop destination".into());
                }
                if limit_register.is_some_and(|(r, m)| reg == r && lanes & m != 0) {
                    return Err("mutable DXBC loop bound".into());
                }
                changed[reg] |= lanes;
                next.retain(|&(r, m)| r != reg || lanes & m == 0);
                let steady = nested == 0 && conditional == 0 && flags == 0 && !increment;
                let mut steps = false;
                for lane in (0..4).filter(|lane| steady && lanes & 1 << lane != 0) {
                    if advances(op, args, lane, counter, &next) {
                        if (reg, 1 << lane) == counter {
                            steps = true;
                        } else {
                            next.push((reg, 1 << lane));
                        }
                    }
                }
                // A copy of the whole register can write the counter over itself.
                let own = counter.1.trailing_zeros();
                let same = op == 54
                    && flags == 0
                    && loop_source(&mut &args[..], own).is_ok_and(|from| from == counter);
                if reg == counter.0 && lanes & counter.1 != 0 && !same {
                    if !steps {
                        return Err("invalid DXBC loop increment".into());
                    }
                    increment = true;
                }
            }
        }
        if conditional != 0 {
            return Err("unterminated DXBC loop selection".into());
        }
        if !increment || self.body.len() + changed.len() * 7 > 1 << 20 {
            return Err("missing DXBC loop increment or excessive loop size".into());
        }

        self.math.masks = true;
        let ty = self.integer_vector(test != 80);
        let limit = self.op(124, ty, &[limit]);
        let [entry, header, body, next, merge] = std::array::from_fn(|_| self.id());
        let start = self.temps[counter.0]
            .ceiling
            .lane(counter.1.trailing_zeros());
        let patches = self.loop_phis(entry, header, next, changed);
        let value = self.temps[counter.0].read(counter.1)?;
        let value = self.op(124, ty, &[value]);
        let source_lane = counter.1.trailing_zeros();
        let value = if source_lane == lane {
            value
        } else {
            self.op(
                79,
                ty,
                &[
                    value,
                    value,
                    source_lane,
                    source_lane,
                    source_lane,
                    source_lane,
                ],
            )
        };
        // IGE and UGE exit on counter >= limit. ILT swaps the operands and exits on counter > limit.
        let cmp = self.op(
            match test {
                33 => 175,
                80 => 174,
                _ => 173,
            },
            CONDITIONS,
            &[value, limit],
        );
        let result = self.op(169, BITS, &[cmp, ALL_BITS, NO_BITS]);
        let result = self.op(124, VECTOR, &[result]);
        self.write(flag, result, 0)?;
        let done = self.op(81, BOOL, &[cmp, lane]);
        // A few turns over constants become static reads, which can live in constant memory.
        let control = u32::from(self.unroll && highest <= 8);
        emit(&mut self.body, 246, &[merge, next, control]);
        emit(&mut self.body, 250, &[done, merge, body]);
        emit(&mut self.body, 248, &[body]);
        let exit = self.temps.clone();
        // The body only runs while the counter is short of the limit. A signed counter also has
        // to start at zero or above, and must not wrap on the way there.
        let last = match test {
            80 => Some(highest.saturating_sub(1)),
            _ if start > SIGNED || highest > SIGNED => None,
            33 => Some(highest.saturating_sub(1)),
            _ => (highest < SIGNED).then_some(highest),
        };
        if let Some(last) = last {
            self.temps[counter.0].ceiling.set(source_lane, last);
        }
        let mut label = body;
        let mut branches = Vec::new();
        loop {
            let (op, flags, dimension, mut args) = instruction(stream)?;
            if op == 22 {
                break;
            }
            match op {
                18 | 21 | 31 => {
                    label = self.selection((op, flags), &mut args, &mut branches, label, budget)?;
                }
                48 => {
                    label =
                        self.counted_loop(stream, depth + 1, enclosing + branches.len(), budget)?;
                }
                38 | 77 => self.paired(op, &mut args, 0)?,
                32..=37 | 39 | 40 | 42 | 43 | 79 | 80 | 83..=85 | 134..=141 => {
                    self.integer_math(op, &mut args, 0)?
                }
                _ => self.arithmetic(op, &mut args, 0, flags == 4, dimension)?,
            }
            if !args.is_empty() {
                return Err("extra DXBC loop operands".into());
            }
            if self.body.len() > 1 << 20 {
                return Err("excessive DXBC program size".into());
            }
        }
        self.loop_end(patches, exit, header, next, merge);
        Ok(merge)
    }

    // Only registers modified by the loop and defined on entry need a back edge.
    fn loop_phis(
        &mut self,
        entry: u32,
        header: u32,
        next: u32,
        changed: Vec<u8>,
    ) -> Vec<(usize, usize)> {
        emit(&mut self.body, 249, &[entry]);
        emit(&mut self.body, 248, &[entry]);
        emit(&mut self.body, 249, &[header]);
        emit(&mut self.body, 248, &[header]);
        let mut patches = Vec::new();
        for (i, changed) in changed.into_iter().enumerate() {
            let reg = self.temps[i];
            if changed != 0 && reg.written != 0 {
                let value = self.op(245, VECTOR, &[reg.value, entry, 0, next]);
                patches.push((i, self.body.len() - 2));
                // A loop that only changes XY can still carry a known zero mip in W.
                let mut ceiling = reg.ceiling;
                ceiling.write(changed, Ceiling::default());
                self.temps[i] = Register {
                    value,
                    ceiling,
                    written: reg.written,
                    ..Register::default()
                };
            }
        }
        patches
    }

    fn loop_end(
        &mut self,
        patches: Vec<(usize, usize)>,
        exit: Vec<Register>,
        header: u32,
        next: u32,
        merge: u32,
    ) {
        for (reg, patch) in patches {
            self.body[patch] = self.temps[reg].value;
        }
        self.temps = exit;
        emit(&mut self.body, 249, &[next]);
        emit(&mut self.body, 248, &[next]);
        emit(&mut self.body, 249, &[header]);
        emit(&mut self.body, 248, &[merge]);
    }
}
