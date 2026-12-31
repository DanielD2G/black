// A table of immediate MOVs can be initialized once instead of storing each element per pixel.
struct Indexed {
    slot: Option<u32>,
    lanes: u8,
    values: Vec<Register>,
    table: Option<(u32, u32, u32, u8)>,
}

impl Builder {
    /// Whether the immediate constant buffer comes next. A shader has at most one.
    fn starts_constants(&self, stream: &[u32]) -> bool {
        stream.first() == Some(&0x1835) && self.indexed.iter().all(|x| x.slot.is_some())
    }

    fn immediate_constants(&mut self, stream: &mut &[u32]) -> Result<()> {
        // CUSTOMDATA stores the total length in its second word, including both header words.
        take(stream)?;
        let count = take(stream)? as usize;
        if !(6..=2 + 4 * 4096).contains(&count)
            || !(count - 2).is_multiple_of(4)
            || count - 2 > stream.len()
        {
            return Err("invalid DXBC immediate constant buffer size".into());
        }
        let (table, rest) = stream.split_at(count - 2);
        *stream = rest;
        let values = table
            .as_chunks::<4>()
            .0
            .iter()
            .map(|v| Register::all(self.literal(*v)))
            .collect();
        self.indexed.push(Indexed {
            slot: None,
            lanes: 15,
            values,
            table: None,
        });
        Ok(())
    }

    fn declare_indexed(&mut self, args: &mut &[u32]) -> Result<()> {
        let slot = take(args)?;
        let count = take(args)? as usize;
        let components = take(args)?;
        if slot >= 4096
            || !(1..=4096).contains(&count)
            || !(1..=4).contains(&components)
            || self.indexed.iter().any(|x| x.slot == Some(slot))
            || count
                + self
                    .indexed
                    .iter()
                    .filter(|x| x.slot.is_some())
                    .map(|x| x.values.len())
                    .sum::<usize>()
                > 4096
        {
            return Err("invalid DXBC indexable temporary declaration".into());
        }
        self.indexed.push(Indexed {
            slot: Some(slot),
            lanes: (1 << components) - 1,
            values: vec![Register::default(); count],
            table: None,
        });
        Ok(())
    }

    fn indexed_literal(&mut self, args: &mut &[u32]) -> Result<()> {
        let lanes = ((take(args)? >> 4) & 15) as u8;
        let slot = take(args)?;
        let index = take(args)? as usize;
        if !matches!(args.first(), Some(0x4001 | 0x4002)) {
            return Err("non-literal DXBC indexed assignment".into());
        }
        let value = self.operand(args)?.value;
        let array = self
            .indexed
            .iter_mut()
            .find(|x| x.slot == Some(slot))
            .ok_or("undeclared DXBC indexable temporary")?;
        let old = array
            .values
            .get_mut(index)
            .ok_or("DXBC indexed store out of range")?;
        if array.table.is_some()
            || lanes == 0
            || lanes & !array.lanes != 0
            || old.written & !lanes != 0
        {
            return Err("unsupported DXBC indexed write".into());
        }
        *old = Register {
            written: lanes,
            uniform: lanes,
            ..Register::all(value)
        };
        Ok(())
    }

    // A MOV in a branch or loop must run at its original position. Use
    // per-invocation storage for the general translator and leave immutable
    // literal tables in the straight-line translator folded as before.
    fn indexed_store(&mut self, args: &mut &[u32]) -> Result<()> {
        let token = take(args)?;
        let mode = token >> 25;
        let mask = ((token >> 4) & 15) as u8;
        let slot = take(args)?;
        let at = self
            .indexed
            .iter()
            .position(|x| x.slot == Some(slot))
            .ok_or("undeclared DXBC indexable temporary")?;
        let length = self.indexed[at].values.len() as u32;
        if mask == 0 || mask & !self.indexed[at].lanes != 0 {
            return Err("invalid DXBC indexed store".into());
        }
        let (id, ptr, count, _) = self.indexed_table(at)?;
        let index = if mode == 0 {
            let index = take(args)?;
            if index >= length {
                return Err("DXBC indexed store out of range".into());
            }
            self.uint(index)
        } else {
            let offset = if mode == 3 { take(args)? } else { 0 };
            let (mut index, _, _) = self.relative_index(args)?;
            if offset != 0 {
                let add = self.uint(offset);
                index = self.op(128, UINT, &[index, add]);
            }
            // Out-of-range writes must not change the zero used for reads.
            let sink = self.uint(length + 1);
            let valid = self.op(176, BOOL, &[index, count]);
            self.op(169, UINT, &[valid, index, sink])
        };
        let mut value = self.source(args, mask)?;
        let address = self.op(65, ptr, &[id, index]);
        if mask != 15 {
            let old = self.op(61, VECTOR, &[address]);
            let lane = |i: u32| if mask & (1 << i) == 0 { i } else { i + 4 };
            value = self.op(
                79,
                VECTOR,
                &[old, value, lane(0), lane(1), lane(2), lane(3)],
            );
        }
        emit(&mut self.body, 62, &[address, value]);
        Ok(())
    }

    fn indexed_table(&mut self, at: usize) -> Result<(u32, u32, u32, u8)> {
        self.math.uint = true;
        Ok(if let Some(table) = self.indexed[at].table {
            table
        } else {
            let n = self.indexed[at].values.len() as u32;
            let count = self.uint(n);
            let mutable = self.general && self.indexed[at].slot.is_some();
            let length = self.uint(n + 1 + u32::from(mutable));
            let zero = self.literal([0; 4]);
            let ty = self.id();
            let ptr = self.id();
            let element_ptr = self.id();
            let init = self.id();
            let id = self.id();
            let array = &mut self.indexed[at];
            if mutable {
                // The initializer also covers lanes not written on a given path.
                array.values.fill(Register {
                    written: array.lanes,
                    ..Register::all(zero)
                });
            }
            let written = array.values.iter().fold(15, |mask, x| mask & x.written);
            if written == 0 {
                return Err("uninitialized DXBC indexed component".into());
            }
            emit(&mut self.constants, 28, &[ty, VECTOR, length]);
            emit(&mut self.constants, 32, &[ptr, 6, ty]);
            emit(&mut self.constants, 32, &[element_ptr, 6, VECTOR]);
            self.constants
                .extend([((n + 4 + u32::from(mutable)) << 16) | 44, ty, init]);
            self.constants.extend(array.values.iter().map(|v| v.value));
            self.constants.push(zero);
            if mutable {
                self.constants.push(zero);
            }
            emit(&mut self.variables, 59, &[ptr, id, 6, init]);
            let table = (id, element_ptr, count, written);
            array.table = Some(table);
            table
        })
    }

    fn indexed_source(
        &mut self,
        args: &mut &[u32],
        slot: Option<u32>,
        mode: u32,
    ) -> Result<Register> {
        let at = self
            .indexed
            .iter()
            .position(|x| x.slot == slot)
            .ok_or("undeclared DXBC indexed source")?;
        if mode == 0 {
            let index = take(args)? as usize;
            if slot.is_none() && index >= self.indexed[at].values.len() {
                return Ok(Register::all(self.literal([0; 4])));
            }
            if self.general && slot.is_some() {
                if index >= self.indexed[at].values.len() {
                    return Err("DXBC indexed load out of range".into());
                }
                let (id, ptr, _, written) = self.indexed_table(at)?;
                let index = self.uint(index as u32);
                let address = self.op(65, ptr, &[id, index]);
                return Ok(Register {
                    value: self.op(61, VECTOR, &[address]),
                    written,
                    ..Register::default()
                });
            }
            return self.indexed[at]
                .values
                .get(index)
                .copied()
                .filter(|v| v.value != 0)
                .ok_or_else(|| "uninitialized DXBC indexed source".into());
        }
        let offset = if mode == 3 { take(args)? } else { 0 };
        let (mut index, uniform, highest) = self.relative_index(args)?;
        if offset != 0 {
            let add = self.uint(offset);
            index = self.op(128, UINT, &[index, add]);
        }
        let (id, element_ptr, count, written) = self.indexed_table(at)?;
        // Redirect negative and oversized indices to a zero sentinel before the access.
        if !within(highest, offset, self.indexed[at].values.len() as u32) {
            let valid = self.op(176, BOOL, &[index, count]);
            index = self.op(169, UINT, &[valid, index, count]);
        }
        let address = self.op(65, element_ptr, &[id, index]);
        Ok(Register {
            value: self.op(61, VECTOR, &[address]),
            written,
            uniform: if uniform && !(self.general && slot.is_some()) {
                written
            } else {
                0
            },
            local_index: 0,
            ceiling: Ceiling::default(),
        })
    }

    fn relative_index(&mut self, args: &mut &[u32]) -> Result<(u32, bool, u32)> {
        let token = take(args)?;
        let lane = (token >> 4) & 3;
        let number = take(args)? as usize;
        let reg = match token & !0x30 {
            0x10000a => *self.temps.get(number).ok_or("DXBC index register")?,
            0x10100a if number < self.inputs.len() => Register {
                value: self.inputs[number],
                written: self.input_masks[number],
                ..Register::default()
            },
            _ => return Err("unsupported DXBC relative index".into()),
        };
        let value = reg.read(1 << lane)?;
        self.math.uint = true;
        self.math.condition = true;
        let scalar = self.op(81, FLOAT, &[value, lane]);
        let index = self.op(124, UINT, &[scalar]);
        let uniform = reg.uniform & (1 << lane) != 0;
        Ok((index, uniform, reg.ceiling.lane(lane)))
    }
}
