struct Selection {
    merge: u32,
    false_edge: Option<usize>,
    predecessor: u32,
    temps: Vec<Register>,
    outputs: [u32; OUTPUT_COUNT],
    written: [u8; OUTPUT_COUNT],
}

impl Builder {
    fn selection(
        &mut self,
        instruction: (u32, u32),
        args: &mut &[u32],
        branches: &mut Vec<Selection>,
        label: u32,
        budget: &mut usize,
    ) -> Result<u32> {
        match instruction {
            (31, control @ (0 | 128)) if branches.len() < 32 => {
                *budget = budget
                    .checked_sub(self.temps.len() + self.written.len())
                    .ok_or("excessive DXBC branch state")?;
                let test = self.condition(args, control != 0)?;
                let (branch, yes) = self.begin_selection(label, test);
                branches.push(branch);
                Ok(yes)
            }
            (18, 0) => {
                let branch = branches.last_mut().ok_or("unmatched DXBC else")?;
                self.otherwise(branch, label)
            }
            (21, 0) => {
                let branch = branches.pop().ok_or("unmatched DXBC endif")?;
                Ok(self.end_selection(branch, label))
            }
            _ => Err("invalid DXBC selection".into()),
        }
    }

    fn condition(&mut self, args: &mut &[u32], nonzero: bool) -> Result<u32> {
        let value = self.source(args, 1)?;
        let lane = self.op(81, FLOAT, &[value, 0]);
        let bits = self.op(124, UINT, &[lane]);
        let zero = self.uint(0);
        self.math.condition = true;
        Ok(self.op(if nonzero { 171 } else { 170 }, BOOL, &[bits, zero]))
    }

    fn begin_selection(&mut self, predecessor: u32, test: u32) -> (Selection, u32) {
        let yes = self.id();
        let merge = self.id();
        emit(&mut self.body, 247, &[merge, 0]);
        emit(&mut self.body, 250, &[test, yes, merge]);
        let branch = Selection {
            merge,
            false_edge: Some(self.body.len() - 1),
            predecessor,
            temps: self.temps.clone(),
            outputs: self.outputs,
            written: self.written,
        };
        emit(&mut self.body, 248, &[yes]);
        (branch, yes)
    }

    fn otherwise(&mut self, branch: &mut Selection, label: u32) -> Result<u32> {
        let patch = branch.false_edge.take().ok_or("duplicate DXBC else")?;
        let no = self.id();
        self.body[patch] = no;
        emit(&mut self.body, 249, &[branch.merge]);
        emit(&mut self.body, 248, &[no]);
        // The else arm starts from the entry snapshot. Save the true exit for the merge.
        std::mem::swap(&mut self.temps, &mut branch.temps);
        std::mem::swap(&mut self.outputs, &mut branch.outputs);
        std::mem::swap(&mut self.written, &mut branch.written);
        branch.predecessor = label;
        Ok(no)
    }

    fn end_selection(&mut self, branch: Selection, label: u32) -> u32 {
        emit(&mut self.body, 249, &[branch.merge]);
        emit(&mut self.body, 248, &[branch.merge]);
        let join = |builder: &mut Self, a: u32, b: u32, written: u8| {
            if written == 0 {
                0
            } else if a == b {
                a
            } else {
                builder.op(245, VECTOR, &[a, branch.predecessor, b, label])
            }
        };
        for (i, a) in branch.temps.into_iter().enumerate() {
            let b = self.temps[i];
            let written = a.written & b.written;
            let shared = if a.value == b.value { written } else { 0 };
            self.temps[i] = Register {
                value: join(self, a.value, b.value, written),
                written,
                uniform: shared & a.uniform & b.uniform,
                local_index: shared & a.local_index & b.local_index,
                ceiling: a.ceiling.zip(b.ceiling, u32::max),
            };
        }
        for i in 0..self.written.len() {
            self.written[i] &= branch.written[i];
            self.outputs[i] = join(self, branch.outputs[i], self.outputs[i], self.written[i]);
        }
        branch.merge
    }
}

impl Builder {
    // Each arm assigns the same output lanes and returns. Join the assigned value
    // once, so the normal epilogue handles all declared outputs.
    fn return_switch(
        &mut self,
        args: &mut &[u32],
        stream: &mut &[u32],
        declared: u32,
    ) -> Result<()> {
        let input = self.source(args, 1)?;
        let scalar = self.op(81, FLOAT, &[input, 0]);
        self.math.uint = true;
        let selector = self.op(124, UINT, &[scalar]);
        let mut labels = vec![selector, 0];
        let mut arms = Vec::new();
        let mut output = None;
        loop {
            let arm = instruction(stream)?;
            if matches!(arm, (23, 0, None, [])) {
                break;
            }
            if arms.len() >= 64 {
                return Err("excessive DXBC switch size".into());
            }
            let label = self.id();
            match arm {
                (6, 0, None, [0x4001, key])
                    if !labels[2..]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .any(|pair| pair[0] == *key) =>
                {
                    labels.extend_from_slice(&[*key, label]);
                }
                (10, 0, None, []) if labels[1] == 0 => labels[1] = label,
                _ => return Err("invalid DXBC switch label".into()),
            }
            let (54, 0, None, mut mov) = instruction(stream)? else {
                return Err("expected DXBC switch move".into());
            };
            let dest = target(&mut mov)?;
            if dest.0 != 2
                || output.is_some_and(|other| other != dest)
                || !matches!(instruction(stream)?, (62, 0, None, []))
            {
                return Err("invalid DXBC switch return".into());
            }
            output = Some(dest);
            arms.push((label, mov));
        }
        if labels[1] == 0 || labels.len() == 2 || !matches!(instruction(stream)?, (62, 0, None, []))
        {
            return Err("incomplete DXBC return switch".into());
        }
        let dst = output.ok_or("empty DXBC switch")?;
        let merge = self.id();
        emit(&mut self.body, 247, &[merge, 0]);
        emit(&mut self.body, 251, &labels);
        let mut values = Vec::with_capacity(arms.len() * 2);
        for (label, mut mov) in arms {
            emit(&mut self.body, 248, &[label]);
            let value = self.source(&mut mov, dst.2)?;
            if !mov.is_empty() {
                return Err("extra DXBC switch operands".into());
            }
            values.extend_from_slice(&[value, label]);
            emit(&mut self.body, 249, &[merge]);
        }
        emit(&mut self.body, 248, &[merge]);
        let value = self.op(245, VECTOR, &values);
        self.write(dst, value, declared)
    }
}
