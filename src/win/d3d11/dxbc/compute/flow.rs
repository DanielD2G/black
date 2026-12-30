use super::*;

/// One way into a merge block, with the registers it leaves.
struct Edge {
    label: u32,
    temps: Vec<Register>,
    outputs: Outputs<u32>,
    written: Outputs<u8>,
}

/// The loop or switch that a break leaves. Only a loop has a next turn.
pub(super) struct Exit {
    merge: u32,
    breaks: Vec<Edge>,
    next: Option<u32>,
    turns: Vec<Edge>,
}

const LONE_UNREACHABLE: u32 = 1 << 16 | 255;

/// A graphics shader leaves a loop after this many turns. No drawing needs so many, and a loop
/// that never ends would take the device away.
const TURNS: u32 = 1 << 16;

impl Builder {
    fn scalar_bits(&mut self, args: &mut &[u32]) -> Result<(u32, bool)> {
        let v = self.operand(args)?;
        let x = self.op(81, FLOAT, &[v.read(1)?, 0]);
        self.math.uint = true;
        Ok((self.op(124, UINT, &[x]), v.uniform & 1 != 0))
    }

    /// The condition of a branch, and whether every invocation agrees on it.
    fn branch_test(&mut self, args: &mut &[u32], nonzero: bool) -> Result<(u32, bool)> {
        let (bits, uniform) = self.scalar_bits(args)?;
        let zero = self.uint(0);
        self.math.condition = true;
        let test = self.op(if nonzero { 171 } else { 170 }, BOOL, &[bits, zero]);
        Ok((test, uniform))
    }

    fn integer(&mut self, op: u32, args: &mut &[u32]) -> Result<()> {
        let dst = target(args)?;
        if op == 78 && take(args)? != 0xd000 {
            return Err("unsupported DXBC division remainder".into());
        }
        let a = self.typed_operand(args, true)?;
        let mut uniform = a.uniform;
        let lhs = a.read(dst.2)?;
        let value = if op == 43 {
            let bits = self.op(124, SIGNED, &[lhs]);
            self.op(111, VECTOR, &[bits])
        } else {
            let b = self.typed_operand(args, true)?;
            uniform &= b.uniform;
            let rhs = b.read(dst.2)?;
            let x = self.op(124, BITS, &[lhs]);
            let y = self.op(124, BITS, &[rhs]);
            let bits = match op {
                30 => self.op(128, BITS, &[x, y]),
                32 => {
                    let equal = self.op(170, CONDITIONS, &[x, y]);
                    self.op(169, BITS, &[equal, ALL_BITS, NO_BITS])
                }
                _ => {
                    let zero = self.op(170, CONDITIONS, &[y, NO_BITS]);
                    let safe = self.op(169, BITS, &[zero, ALL_BITS, y]);
                    let quotient = self.op(134, BITS, &[x, safe]);
                    self.op(169, BITS, &[zero, ALL_BITS, quotient])
                }
            };
            self.op(124, VECTOR, &[bits])
        };
        self.write(dst, value, 0)?;
        self.temps[dst.1].uniform |= uniform & dst.2;
        Ok(())
    }
}

/// Lowers the statements of a graphics shader with any control flow. The caller declares the
/// registers first and stores the outputs of the final return, if anything reaches it.
pub(in super::super) fn graphics(
    b: &mut Builder,
    stream: &mut &[u32],
    shading: Shading,
) -> Result<bool> {
    let mut kernel = Kernel::new();
    kernel.b = std::mem::take(b);
    kernel.shading = Some(shading);
    if kernel.block(stream, 0)? != 62 {
        return Err("DXBC missing return".into());
    }
    *b = kernel.b;
    Ok(!kernel.dead)
}

impl Kernel {
    /// Lowers instructions up to the one that closes the block and returns its opcode. A case
    /// label also starts the next block, so it stays in the stream.
    pub(super) fn block(&mut self, stream: &mut &[u32], depth: u32) -> Result<u32> {
        if depth > 32 {
            return Err("excessive DXBC nesting".into());
        }
        loop {
            if starts_case(stream) {
                return Ok(6);
            }
            let (op, flags, dimension, mut args) = instruction(stream)?;
            match (op, flags) {
                (18 | 21 | 22 | 23, 0) if args.is_empty() => return Ok(op),
                (62, 0) if args.is_empty() && depth == 0 => return Ok(op),
                (2 | 7 | 62, 0) if args.is_empty() => {
                    self.leave(op)?;
                    return self.skip(stream, depth);
                }
                (3 | 8, 0 | 128) => self.leave_if(op, &mut args, flags != 0)?,
                (58, 0) => {}
                (31, 0 | 128) => self.conditional(stream, depth + 1, &mut args, flags != 0)?,
                (48, 0) if args.is_empty() => self.repeat(stream, depth + 1)?,
                (76, 0) => self.switch(stream, depth + 1, &mut args)?,
                _ => {
                    let step = (op, flags, dimension);
                    match self.shading {
                        Some(_)
                            if op == 54
                                && args.first().is_some_and(|word| {
                                    matches!(word & !0xf0, 0x203002 | 0x4203002 | 0x6203002)
                                }) =>
                        {
                            if flags != 0 {
                                return Err("unsupported DXBC indexed write modifier".into());
                            }
                            self.b.indexed_store(&mut args)?;
                        }
                        Some(shading) => {
                            self.label = self.b.operation(step, &mut args, self.label, &shading)?;
                        }
                        None => {
                            let start = args;
                            self.b.group_lanes = 15;
                            self.step(step, &mut args)?;
                            self.keep_uniform(op, start)?;
                        }
                    }
                }
            }
            if !args.is_empty() || self.b.body.len() > 1 << 20 {
                return Err(format!("invalid DXBC operands or program size at {op}"));
            }
            if self.dead {
                return self.skip(stream, depth);
            }
        }
    }

    fn step(
        &mut self,
        (op, flags, dimension): (u32, u32, Option<u32>),
        args: &mut &[u32],
    ) -> Result<()> {
        match (op, flags) {
            (78, 0) if args.get(2) != Some(&0xd000) => self.b.paired(op, args, 0),
            (30 | 32 | 43 | 78, 0) => self.b.integer(op, args),
            (61, 0 | 2) => {
                // The kernel predeclares uint2. Reuse it for OpImageQuerySizeLod.
                self.b.math.fetch = U2;
                self.b.resinfo_2d(args, 0, flags == 2, dimension)
            }
            (163, 0) => self.image_load(args, dimension),
            (164, 0) => self.image_store(args),
            (33..=37 | 39..=40 | 42 | 79..=80 | 83..=85 | 134..=141, 0) => {
                self.b.integer_math(op, args, 0)
            }
            (38 | 77 | 81, 0) => self.b.paired(op, args, 0),
            (27..=28 | 41 | 45, 0) => self.b.arithmetic(op, args, 0, false, dimension),
            (165..=168, 0) => self.buffer_access(op, args, dimension),
            (173 | 176 | 180, 0) => {
                self.label = self.b.structured_memory(op, args, 0, self.label, None)?;
                Ok(())
            }
            // The compiler of the shader only accepts a wait where every invocation of the group
            // arrives, even in a loop.
            (190, 3) if !self.divergent_exit => {
                self.barrier(true);
                Ok(())
            }
            // It accepts the memory barrier alone anywhere. Shaders still count on a group that
            // runs in step, so this waits as well where all of them are known to arrive.
            (190, 2) => {
                self.barrier(!self.varying && !self.divergent_exit);
                Ok(())
            }
            (
                0..=1
                | 14..=17
                | 24..=26
                | 29
                | 47
                | 49..=52
                | 54..=57
                | 59..=60
                | 64..=68
                | 71..=72
                | 75
                | 86..=87
                | 129,
                0 | 4,
            ) => self.b.arithmetic(op, args, 0, flags == 4, dimension),
            _ => Err(format!(
                "unsupported DXBC compute opcode {op}, flags {flags:#x}"
            )),
        }
    }

    /// A result is the same for the whole group if all that it comes from is.
    fn keep_uniform(&mut self, op: u32, args: &[u32]) -> Result<()> {
        // Other invocations write what these load.
        let shared = |i: usize| matches!(args.get(i).map(|x| x >> 12 & 255), Some(30 | 31));
        if matches!(op, 163 | 180) || matches!(op, 165 | 167) && shared(args.len().wrapping_sub(2))
        {
            return Ok(());
        }
        let lanes = match (op, self.b.group_lanes) {
            // These mix the lanes of their operands.
            (15..=17 | 45 | 61 | 71..=72 | 165 | 167, lanes) if lanes != 15 => 0,
            (_, lanes) => lanes,
        };
        for (file, reg, mask) in destinations(op, args)?.into_iter().flatten() {
            if file == 0 {
                self.b.temps[reg].uniform |= mask & lanes;
            }
        }
        Ok(())
    }

    /// Skips code that nothing reaches, up to the instruction that closes the block.
    fn skip(&mut self, stream: &mut &[u32], depth: u32) -> Result<u32> {
        let mut nested = 0;
        loop {
            if nested == 0 && starts_case(stream) {
                return Ok(6);
            }
            match instruction(stream)?.0 {
                31 | 48 | 76 => nested += 1,
                21..=23 if nested != 0 => nested -= 1,
                op @ (18 | 21..=23) if nested == 0 => return Ok(op),
                62 if depth == 0 && nested == 0 => {
                    // The block of the return that follows ends itself.
                    if self.b.body.pop() != Some(LONE_UNREACHABLE) {
                        return Err("invalid DXBC return".into());
                    }
                    return Ok(62);
                }
                _ => {}
            }
        }
    }

    fn label(&mut self, label: u32) {
        emit(&mut self.b.body, 248, &[label]);
        self.label = label;
        self.dead = false;
    }

    fn edge(&mut self) -> Result<Edge> {
        self.merge_budget = self
            .merge_budget
            .checked_sub(self.b.temps.len())
            .ok_or("excessive DXBC branches")?;
        Ok(Edge {
            label: self.label,
            temps: self.b.temps.clone(),
            outputs: self.b.outputs,
            written: self.b.written,
        })
    }

    /// The edge of a loop that ran out of turns. Whatever the shader did not write by then is
    /// zero, so the edge takes nothing from the ones that leave where the shader says.
    fn last_turn(&mut self) -> Result<Edge> {
        let mut edge = self.edge()?;
        let zero = self.b.literal([0; 4]);
        for reg in &mut edge.temps {
            if reg.written == 0 {
                reg.value = zero;
            }
            reg.written = 15;
        }
        for (value, written) in edge.outputs.iter_mut().zip(edge.written.iter_mut()) {
            if *written == 0 {
                *value = zero;
            }
            *written = 15;
        }
        Ok(edge)
    }

    fn restore(&mut self, edge: &Edge) {
        self.b.temps.clone_from(&edge.temps);
        self.b.outputs = edge.outputs;
        self.b.written = edge.written;
    }

    fn branch(&mut self, merge: u32, parents: &mut Vec<Edge>) -> Result<()> {
        emit(&mut self.b.body, 249, &[merge]);
        parents.push(self.edge()?);
        Ok(())
    }

    /// The enclosing block that a break or a continue goes to, and its list of edges.
    fn exit(&mut self, op: u32) -> Result<(u32, &mut Vec<Edge>)> {
        let next = matches!(op, 7 | 8);
        let exit = self
            .exits
            .iter_mut()
            .rev()
            .find(|exit| !next || exit.next.is_some())
            .ok_or("DXBC jump outside a loop or switch")?;
        Ok(match exit.next {
            Some(label) if next => (label, &mut exit.turns),
            _ => (exit.merge, &mut exit.breaks),
        })
    }

    /// An unconditional break, continue or return.
    fn leave(&mut self, op: u32) -> Result<()> {
        if op == 62 {
            self.divergent_exit |= self.varying;
            if self.shading.is_some() {
                let b = &mut self.b;
                if b.output_masks
                    .iter()
                    .zip(b.written.iter())
                    .any(|(mask, w)| mask & !w != 0)
                {
                    return Err("unwritten DXBC output components".into());
                }
                b.export()?;
            }
            emit(&mut self.b.body, 253, &[]);
        } else {
            let edge = self.edge()?;
            let (target, edges) = self.exit(op)?;
            edges.push(edge);
            emit(&mut self.b.body, 249, &[target]);
        }
        self.dead = true;
        Ok(())
    }

    fn leave_if(&mut self, op: u32, args: &mut &[u32], nonzero: bool) -> Result<()> {
        let (test, _) = self.b.branch_test(args, nonzero)?;
        let edge = self.edge()?;
        let (target, edges) = self.exit(op)?;
        edges.push(edge);
        let stay = self.b.id();
        emit(&mut self.b.body, 250, &[test, target, stay]);
        self.label(stay);
        Ok(())
    }

    fn merge(&mut self, merge: u32, parents: Vec<Edge>) {
        self.label(merge);
        let Some(first) = parents.first() else {
            self.b.body.push(LONE_UNREACHABLE);
            self.dead = true;
            return;
        };
        let mut sources = Vec::with_capacity(2 * parents.len());
        let mut join = |b: &mut Builder, value: &dyn Fn(&Edge) -> u32| {
            let same = value(first);
            if parents.iter().all(|edge| value(edge) == same) {
                return same;
            }
            sources.clear();
            for edge in &parents {
                sources.extend_from_slice(&[value(edge), edge.label]);
            }
            b.op(245, VECTOR, &sources)
        };
        for (i, &reg) in first.temps.iter().enumerate() {
            let written = parents
                .iter()
                .fold(reg.written, |m, edge| m & edge.temps[i].written);
            self.b.temps[i] = if written == 0 {
                Register::default()
            } else {
                let value = join(&mut self.b, &|edge| edge.temps[i].value);
                if value == reg.value {
                    Register { written, ..reg }
                } else {
                    Register {
                        value,
                        written,
                        ..Register::default()
                    }
                }
            };
        }
        for i in 0..OUTPUT_COUNT {
            let written = parents.iter().fold(15, |m, edge| m & edge.written[i]);
            self.b.written[i] = written;
            self.b.outputs[i] = if written == 0 {
                0
            } else {
                join(&mut self.b, &|edge| edge.outputs[i])
            };
        }
    }

    fn conditional(
        &mut self,
        stream: &mut &[u32],
        depth: u32,
        args: &mut &[u32],
        nonzero: bool,
    ) -> Result<()> {
        let (condition, uniform) = self.b.branch_test(args, nonzero)?;
        let yes = self.b.id();
        let no = self.b.id();
        let merge = self.b.id();
        emit(&mut self.b.body, 247, &[merge, 0]);
        emit(&mut self.b.body, 250, &[condition, yes, no]);
        let initial = self.edge()?;
        let varying = self.varying;
        self.varying |= !uniform;
        let mut parents = Vec::with_capacity(2);
        let mut empty = false;
        for label in [yes, no] {
            self.label(label);
            if label == no {
                self.restore(&initial);
            }
            let end = if empty {
                21
            } else {
                self.block(stream, depth)?
            };
            if !self.dead {
                self.branch(merge, &mut parents)?;
            }
            match end {
                18 if label == yes => {}
                21 => empty = true,
                _ => return Err("invalid DXBC conditional end".into()),
            }
        }
        self.varying = varying;
        self.merge(merge, parents);
        Ok(())
    }

    fn switch(&mut self, stream: &mut &[u32], depth: u32, args: &mut &[u32]) -> Result<()> {
        let (selector, _) = self.b.scalar_bits(args)?;
        let merge = self.b.id();
        emit(&mut self.b.body, 247, &[merge, 0]);
        let position = self.b.body.len();
        let mut cases = vec![selector, merge];
        let initial = self.edge()?;
        let varying = std::mem::replace(&mut self.varying, true);
        self.exits.push(Exit {
            merge,
            breaks: Vec::new(),
            next: None,
            turns: Vec::new(),
        });
        let mut end = 0;
        while end != 23 {
            if !starts_case(stream) {
                if !matches!(instruction(stream)?, (23, 0, None, [])) {
                    return Err("invalid DXBC case".into());
                }
                break;
            }
            let label = self.b.id();
            // Several values can share one arm.
            while starts_case(stream) {
                if cases.len() > 128 {
                    return Err("too many DXBC cases".into());
                }
                match instruction(stream)? {
                    (6, 0, None, [0x4001, n])
                        if !cases[2..]
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .any(|case| case[0] == *n) =>
                    {
                        cases.extend_from_slice(&[*n, label])
                    }
                    (10, 0, None, []) if cases[1] == merge => cases[1] = label,
                    _ => return Err("invalid DXBC case".into()),
                }
            }
            self.label(label);
            self.restore(&initial);
            end = self.block(stream, depth)?;
            if !self.dead || !matches!(end, 6 | 23) {
                return Err("unsupported DXBC case terminator".into());
            }
        }
        let mut parents = self.exits.pop().unwrap().breaks;
        if cases[1] == merge {
            parents.push(initial);
        }
        let mut dispatch = Vec::with_capacity(cases.len() + 1);
        emit(&mut dispatch, 251, &cases);
        self.b.body.splice(position..position, dispatch);
        self.varying = varying;
        self.merge(merge, parents);
        Ok(())
    }

    fn repeat(&mut self, stream: &mut &[u32], depth: u32) -> Result<()> {
        let (changed, outputs) = loop_writes(stream, self.b.temps.len())?;
        self.merge_budget = self
            .merge_budget
            .checked_sub(changed.len())
            .ok_or("excessive DXBC loops")?;
        let [entry, header, body, next, merge] = std::array::from_fn(|_| self.b.id());
        let patches = self.b.loop_phis(entry, header, next, changed);
        let mut exports = Vec::new();
        for i in (0..OUTPUT_COUNT).filter(|i| outputs & 1 << i != 0) {
            if self.b.written[i] != 0 {
                let value = self.b.outputs[i];
                self.b.outputs[i] = self.b.op(245, VECTOR, &[value, entry, 0, next]);
                exports.push((i, self.b.body.len() - 2));
            }
        }
        let mut exit = Exit {
            merge,
            breaks: Vec::new(),
            next: Some(next),
            turns: Vec::new(),
        };
        let mut count = None;
        if self.shading.is_some() {
            self.label = header;
            let zero = self.b.uint(0);
            let turn = self.b.op(245, UINT, &[zero, entry, 0, next]);
            count = Some((turn, self.b.body.len() - 2));
            let limit = self.b.uint(TURNS);
            self.b.math.condition = true;
            let over = self.b.op(174, BOOL, &[turn, limit]);
            exit.breaks.push(self.last_turn()?);
            emit(&mut self.b.body, 246, &[merge, next, 0]);
            emit(&mut self.b.body, 250, &[over, merge, body]);
        } else {
            emit(&mut self.b.body, 246, &[merge, next, 0]);
            emit(&mut self.b.body, 249, &[body]);
        }
        self.label(body);
        self.exits.push(exit);
        // An invocation that breaks or continues leaves the others behind.
        let varying = std::mem::replace(&mut self.varying, true);
        if self.block(stream, depth)? != 22 {
            return Err("invalid DXBC loop end".into());
        }
        let mut exit = self.exits.pop().unwrap();
        if !self.dead {
            self.branch(next, &mut exit.turns)?;
        }
        self.merge(next, exit.turns);
        // The back edge exists even if no turn ends. The registers then keep their own value.
        let dead = std::mem::take(&mut self.dead);
        if dead {
            self.b.body.pop();
        }
        for (i, patch) in patches {
            let own = self.b.body[patch - 3];
            self.b.body[patch] = if dead { own } else { self.b.temps[i].value };
        }
        for (i, patch) in exports {
            let own = self.b.body[patch - 3];
            self.b.body[patch] = if dead { own } else { self.b.outputs[i] };
        }
        if let Some((turn, patch)) = count {
            let one = self.b.uint(1);
            self.b.body[patch] = self.b.op(128, UINT, &[turn, one]);
        }
        emit(&mut self.b.body, 249, &[header]);
        self.varying = varying;
        self.merge(merge, exit.breaks);
        Ok(())
    }
}

fn starts_case(stream: &[u32]) -> bool {
    stream
        .first()
        .is_some_and(|token| matches!(token & 2047, 6 | 10))
}

/// The registers that an instruction writes. Every opcode that writes one names it first, and
/// no other operand has a write mask.
fn destinations(op: u32, mut args: &[u32]) -> Result<[Option<Destination>; 2]> {
    if matches!(op, 38 | 77 | 78 | 81) {
        return paired_targets(&mut args);
    }
    let writes = args
        .first()
        .is_some_and(|&x| x == 0xc001 || x & !0xf0 == 0x100002 || x & !0xf0 == 0x102002);
    Ok([writes.then(|| target(&mut args)).transpose()?, None])
}

/// The temporaries and the outputs that the rest of the loop writes.
fn loop_writes(mut stream: &[u32], temps: usize) -> Result<(Vec<u8>, u64)> {
    let mut changed = vec![0u8; temps];
    let mut outputs = 0;
    let mut nested = 0;
    loop {
        let (op, _, _, args) = instruction(&mut stream)?;
        match op {
            48 => nested += 1,
            22 if nested == 0 => return Ok((changed, outputs)),
            22 => nested -= 1,
            _ => {}
        }
        for (file, reg, lanes) in destinations(op, args)?.into_iter().flatten() {
            match file {
                0 => {
                    *changed
                        .get_mut(reg)
                        .ok_or("invalid DXBC loop destination")? |= lanes
                }
                2 => outputs |= 1 << reg,
                _ => {}
            }
        }
    }
}

#[test]
fn loop_writes_keep_depth_separate_from_color_zero() {
    let (_, mask) = loop_writes(&[0x04000036, 0xc001, 0x4001, 0, 0x01000016], 0).unwrap();
    assert_eq!(mask, 1u64 << 32);
}
