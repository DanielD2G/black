use super::*;

type Incoming = (u32, Vec<Register>);

impl Builder {
    pub(super) fn scalar_bits(&mut self, args: &mut &[u32]) -> Result<u32> {
        let v = self.source(args, 1)?;
        let x = self.op(81, FLOAT, &[v, 0]);
        Ok(self.op(124, UINT, &[x]))
    }

    fn integer(&mut self, op: u32, args: &mut &[u32]) -> Result<()> {
        let dst = target(args)?;
        if op == 78 && take(args)? != 0xd000 {
            return Err("unsupported DXBC division remainder".into());
        }
        let a = self.operand(args)?;
        let mut uniform = a.uniform;
        let lhs = a.read(dst.2)?;
        let value = if op == 43 {
            let bits = self.op(124, SIGNED, &[lhs]);
            self.op(111, VECTOR, &[bits])
        } else {
            let b = self.operand(args)?;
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

impl Kernel {
    pub(super) fn block(&mut self, stream: &mut &[u32], depth: u32) -> Result<u32> {
        if depth > 32 {
            return Err("excessive DXBC compute nesting".into());
        }
        loop {
            let (op, flags, dimension, mut args) = instruction(stream)?;
            match (op, flags) {
                (2 | 18 | 21 | 62, 0) if args.is_empty() => return Ok(op),
                (58, 0) => {}
                (30 | 32 | 43 | 78, 0) => self.b.integer(op, &mut args)?,
                (31, 0 | 128) => self.conditional(stream, depth + 1, &mut args, flags != 0)?,
                (76, 0) => self.switch(stream, depth + 1, &mut args)?,
                (164, 0) => self.image_store(&mut args)?,
                (33..=37 | 39..=40 | 42 | 79..=80 | 83..=85, 0) => {
                    self.b.integer_math(op, &mut args, 0)?
                }
                (38 | 81, 0) => self.b.paired(op, &mut args, 0)?,
                (41, 0) => self.b.arithmetic(op, &mut args, 0, false, dimension)?,
                (165..=168, 0) => self.buffer_access(op, &mut args, dimension)?,
                (190, 3) if depth == 0 && !self.divergent_exit => self.barrier(),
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
                    | 72
                    | 75
                    | 86..=87
                    | 129,
                    0 | 4,
                ) => self.b.arithmetic(op, &mut args, 0, flags == 4, dimension)?,
                _ => {
                    return Err(format!(
                        "unsupported DXBC compute opcode {op}, flags {flags:#x}"
                    ));
                }
            }
            if !args.is_empty() || self.b.body.len() > 1 << 20 {
                return Err(format!(
                    "invalid DXBC compute operands or program size at {op}"
                ));
            }
        }
    }

    fn label(&mut self, label: u32) {
        emit(&mut self.b.body, 248, &[label]);
        self.label = label;
    }

    fn branch(&mut self, merge: u32, parents: &mut Vec<Incoming>) -> Result<()> {
        self.merge_budget = self
            .merge_budget
            .checked_sub(self.b.temps.len())
            .ok_or("excessive DXBC compute branches")?;
        emit(&mut self.b.body, 249, &[merge]);
        parents.push((self.label, self.b.temps.clone()));
        Ok(())
    }

    fn merge(&mut self, merge: u32, parents: Vec<Incoming>) -> Result<()> {
        let Some((_, first)) = parents.first() else {
            return Err("unreachable DXBC compute merge".into());
        };
        self.label(merge);
        let mut sources = Vec::with_capacity(2 * parents.len());
        for (i, &reg) in first.iter().enumerate() {
            let written = parents
                .iter()
                .fold(reg.written, |m, (_, regs)| m & regs[i].written);
            self.b.temps[i] = if written == 0 {
                Register::default()
            } else if parents.iter().all(|(_, regs)| regs[i].value == reg.value) {
                Register { written, ..reg }
            } else {
                sources.clear();
                for (label, regs) in &parents {
                    sources.extend_from_slice(&[regs[i].value, *label]);
                }
                Register {
                    value: self.b.op(245, VECTOR, &sources),
                    written,
                    ..Register::default()
                }
            };
        }
        Ok(())
    }

    fn conditional(
        &mut self,
        stream: &mut &[u32],
        depth: u32,
        args: &mut &[u32],
        nonzero: bool,
    ) -> Result<()> {
        let value = self.b.operand(args)?;
        let x = self.b.op(81, FLOAT, &[value.read(1)?, 0]);
        let bits = self.b.op(124, UINT, &[x]);
        let condition = self
            .b
            .op(if nonzero { 171 } else { 170 }, BOOL, &[bits, ZERO]);
        let yes = self.b.id();
        let no = self.b.id();
        let merge = self.b.id();
        emit(&mut self.b.body, 247, &[merge, 0]);
        emit(&mut self.b.body, 250, &[condition, yes, no]);
        let initial = self.b.temps.clone();
        let mut parents = Vec::with_capacity(2);
        let mut empty = false;
        for label in [yes, no] {
            self.label(label);
            if label == no {
                self.b.temps.clone_from(&initial);
            }
            let mut end = if empty {
                21
            } else {
                self.block(stream, depth)?
            };
            if end == 62 {
                self.divergent_exit |= depth != 1 || value.uniform & 1 == 0;
                emit(&mut self.b.body, 253, &[]);
                let (next, 0, None, []) = instruction(stream)? else {
                    return Err("invalid DXBC after conditional return".into());
                };
                end = next;
            } else {
                self.branch(merge, &mut parents)?;
            }
            match end {
                18 if label == yes => {}
                21 => empty = true,
                _ => return Err("invalid DXBC conditional end".into()),
            }
        }
        self.merge(merge, parents)
    }

    fn switch(&mut self, stream: &mut &[u32], depth: u32, args: &mut &[u32]) -> Result<()> {
        let selector = self.b.scalar_bits(args)?;
        let merge = self.b.id();
        let header = self.label;
        emit(&mut self.b.body, 247, &[merge, 0]);
        let position = self.b.body.len();
        let mut cases = vec![selector, merge];
        let mut parents = Vec::new();
        let initial = self.b.temps.clone();
        loop {
            let token = instruction(stream)?;
            if matches!(token, (23, 0, None, [])) {
                break;
            }
            if cases.len() > 128 {
                return Err("too many DXBC compute cases".into());
            }
            let label = self.b.id();
            match token {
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
                _ => return Err("invalid DXBC compute case".into()),
            }
            self.label(label);
            self.b.temps.clone_from(&initial);
            match self.block(stream, depth)? {
                2 => self.branch(merge, &mut parents)?,
                62 => {
                    self.divergent_exit = true;
                    emit(&mut self.b.body, 253, &[]);
                }
                _ => return Err("unsupported DXBC compute case terminator".into()),
            }
        }
        if cases[1] == merge {
            parents.push((header, initial));
        }
        let mut dispatch = Vec::with_capacity(cases.len() + 1);
        emit(&mut dispatch, 251, &cases);
        self.b.body.splice(position..position, dispatch);
        self.merge(merge, parents)
    }
}
