include!("ranges.rs");

const BOOL: u32 = CUBE_PTR + 1;
const CONDITIONS: u32 = BOOL + 1;
const BITS: u32 = CONDITIONS + 1;
const NO_BITS: u32 = BITS + 1;
const ONES: u32 = NO_BITS + 1;
const ALL_BITS: u32 = ONES + 1;
const GLSL: u32 = ALL_BITS + 1;

#[derive(Default)]
struct MathTypes {
    derivative_control: bool,
    dp2: bool,
    dp3: bool,
    masks: bool,
    condition: bool,
    uint: bool,
    uint_vector: bool,
    uint_zero: bool,
    signed: u32,
    product: u32,
    fetch: u32,
    array_fetch: u32,
    glsl: bool,
}

impl MathTypes {
    fn declare(&self, words: &mut Vec<u32>, resources: bool, coordinates3: bool) {
        if resources || self.masks || self.uint || self.uint_vector {
            emit(words, 21, &[UINT, 32, 0]);
        }
        if self.uint_zero && !resources {
            emit(words, 43, &[UINT, ZERO, 0]);
        }
        if resources || self.dp2 {
            emit(words, 23, &[UV, FLOAT, 2]);
        }
        if coordinates3 || self.dp3 {
            emit(words, 23, &[DIRECTION, FLOAT, 3]);
        }
        if self.masks || self.uint_vector {
            emit(words, 23, &[BITS, UINT, 4]);
        }
        if self.masks || self.condition {
            emit(words, 20, &[BOOL]);
        }
        if self.masks {
            emit(words, 23, &[CONDITIONS, BOOL, 4]);
            emit(words, 46, &[BITS, NO_BITS]);
            emit(words, 43, &[UINT, ONES, u32::MAX]);
            emit(words, 44, &[BITS, ALL_BITS, ONES, ONES, ONES, ONES]);
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Register {
    value: u32,
    written: u8,
    uniform: u8,
    local_index: u8,
    ceiling: Ceiling,
}

impl Register {
    fn all(value: u32) -> Self {
        Self {
            value,
            written: 15,
            uniform: 15,
            local_index: 0,
            ceiling: Ceiling::default(),
        }
    }

    fn read(self, lanes: u8) -> Result<u32> {
        if lanes & !self.written != 0 {
            return Err("uninitialized DXBC source component".into());
        }
        Ok(self.value)
    }
}

impl Builder {
    fn source(&mut self, src: &mut &[u32], lanes: u8) -> Result<u32> {
        self.operand(src)?.read(lanes)
    }

    fn operand(&mut self, src: &mut &[u32]) -> Result<Register> {
        self.typed_operand(src, false)
    }

    fn typed_operand(&mut self, src: &mut &[u32], integer: bool) -> Result<Register> {
        let token = take(src)?;
        let mut modifier = 0;
        if token >> 31 != 0 {
            let ext = take(src)?;
            if ext & !0xc0 != 1 {
                return Err("unsupported DXBC source modifier".into());
            }
            modifier = ext >> 6;
        }
        let op = token & 0x7fff_ffff;
        let mut result = if op == 0x4002 {
            let value = [take(src)?, take(src)?, take(src)?, take(src)?];
            Register {
                ceiling: Ceiling::exact(value),
                ..Register::all(self.literal(value))
            }
        } else if op == 0x4001 {
            let value = [take(src)?; 4];
            Register {
                ceiling: Ceiling::exact(value),
                ..Register::all(self.literal(value))
            }
        } else if op & !0xffc == 0x208002 {
            let value = self.constant(src)?;
            self.swizzle(op, Register::all(value))?
        } else if matches!(op & !0xffc, 0x4208002 | 0x6208002) {
            let value = self.dynamic_constant(src, op >> 25 == 3)?;
            self.swizzle(op, value)?
        } else if matches!(op & !0xffc, 0x203002 | 0x4203002 | 0x6203002) {
            let slot = take(src)?;
            let value = self.indexed_source(src, Some(slot), op >> 25)?;
            self.swizzle(op, value)?
        } else if matches!(op & !0xffc, 0x109002 | 0x909002 | 0xd09002) {
            let value = self.indexed_source(src, None, op >> 22)?;
            self.swizzle(op, value)?
        } else if op & 3 == 2 && (32..=36).contains(&(op >> 12)) {
            let id = self.thread_ids[(op >> 12) as usize - 32];
            if id.value == 0 {
                return Err("undeclared DXBC thread identifier".into());
            }
            self.swizzle(op, id)?
        } else if op & !0xffffc == 0x100002 {
            let index = take(src)? as usize;
            let value = match (op >> 12) & 255 {
                0 => self.temps.get(index).copied(),
                1 => self.inputs.get(index).map(|&value| Register {
                    value,
                    written: self.input_masks[index],
                    ..Register::default()
                }),
                _ => None,
            }
            .filter(|reg| reg.value != 0)
            .ok_or("uninitialized DXBC source")?;
            self.swizzle(op, value)?
        } else {
            return Err("unsupported DXBC source addressing".into());
        };
        self.group_lanes &= result.uniform;
        if modifier != 0 {
            result.local_index = 0;
            result.ceiling = Ceiling::default();
        }
        if integer && modifier != 0 {
            if modifier != 1 {
                return Err("unsupported DXBC integer modifier".into());
            }
            let ty = self.integer_vector(true);
            let raw = self.op(124, ty, &[result.value]);
            let negated = self.op(126, ty, &[raw]);
            result.value = self.op(124, VECTOR, &[negated]);
            return Ok(result);
        }
        if modifier & 2 != 0 {
            result.value = self.glsl_unary(4, result.value);
        }
        if modifier & 1 != 0 {
            result.value = self.op(127, VECTOR, &[result.value]);
        }
        Ok(result)
    }

    fn swizzle(&mut self, op: u32, reg: Register) -> Result<Register> {
        let swizzle = match (op >> 2) & 3 {
            1 => (op >> 4) & 255,
            2 if op & 0xfc0 == 0 => ((op >> 4) & 3) * 0x55,
            _ => return Err("unsupported DXBC swizzle".into()),
        };
        if swizzle == 0xe4 {
            return Ok(reg);
        }
        let lane = |i: u32| (swizzle >> (i * 2)) & 3;
        let mask = |bits: u8| match bits {
            0 | 15 => bits,
            _ => (0..4).fold(0, |mask, i| mask | ((bits >> lane(i)) & 1) << i),
        };
        let value = self.op(
            79,
            VECTOR,
            &[reg.value, reg.value, lane(0), lane(1), lane(2), lane(3)],
        );
        Ok(Register {
            value,
            written: mask(reg.written),
            uniform: mask(reg.uniform),
            local_index: mask(reg.local_index),
            ceiling: reg.ceiling.pick(lane),
        })
    }

    fn write(&mut self, dst: (u32, usize, u8), value: u32, declared: u64) -> Result<()> {
        let (file, index, lanes) = dst;
        let old = match file {
            0 => *self.temps.get(index).ok_or("invalid DXBC temporary")?,
            2 if index < OUTPUT_COUNT
                && lanes & !self.output_masks[index] == 0
                && declared & (1 << index) != 0 =>
            {
                Register {
                    value: self.outputs[index],
                    written: self.written[index],
                    ..Register::default()
                }
            }
            _ => return Err("invalid DXBC destination".into()),
        };
        let value = if old.written & !lanes == 0 {
            value
        } else {
            let lane = |i: u32| if lanes & (1 << i) == 0 { i } else { i + 4 };
            self.op(
                79,
                VECTOR,
                &[old.value, value, lane(0), lane(1), lane(2), lane(3)],
            )
        };
        let written = old.written | lanes;
        if file == 0 {
            let mut ceiling = old.ceiling;
            ceiling.write(lanes, Ceiling::default());
            self.temps[index] = Register {
                value,
                written,
                uniform: old.uniform & !lanes,
                local_index: old.local_index & !lanes,
                ceiling,
            };
        } else {
            self.outputs[index] = value;
            self.written[index] = written;
        }
        Ok(())
    }

    fn glsl_unary(&mut self, op: u32, value: u32) -> u32 {
        self.math.glsl = true;
        self.op(12, VECTOR, &[GLSL, op, value])
    }

    fn dot_input(&mut self, op: u32, value: u32) -> u32 {
        match op {
            15 => {
                self.math.dp2 = true;
                self.op(79, UV, &[value, value, 0, 1])
            }
            16 => {
                self.math.dp3 = true;
                self.op(79, DIRECTION, &[value, value, 0, 1, 2])
            }
            _ => value,
        }
    }

    fn bitwise(
        &mut self,
        opcode: u32,
        a: Register,
        src: &mut &[u32],
        lanes: u8,
    ) -> Result<(u32, Ceiling)> {
        self.math.masks = true;
        let mut ceiling = Ceiling::default();
        let lhs = self.op(124, BITS, &[a.value]);
        let bits = if opcode == 59 {
            self.op(200, BITS, &[lhs])
        } else {
            let b = self.typed_operand(src, opcode == 30)?;
            ceiling = Ceiling::binary(opcode, a.ceiling, b.ceiling);
            let b = b.read(lanes)?;
            let mut rhs = self.op(124, BITS, &[b]);
            if opcode == 41 {
                let mask = self.literal([31; 4]);
                let mask = self.op(124, BITS, &[mask]);
                rhs = self.op(199, BITS, &[rhs, mask]);
            }
            let code = match opcode {
                1 => 199,  // and
                30 => 128, // iadd
                41 => 196, // ishl
                60 => 197, // or
                _ => 198,  // xor
            };
            self.op(code, BITS, &[lhs, rhs])
        };
        Ok((self.op(124, VECTOR, &[bits]), ceiling))
    }

    fn paired(&mut self, op: u32, src: &mut &[u32], declared: u64) -> Result<()> {
        let [first, second] = paired_targets(src)?;
        let lanes = first.map_or(0, |d| d.2) | second.map_or(0, |d| d.2);
        if op == 77 {
            let angle = self.source(src, lanes)?;
            for (dst, code) in [(first, 13), (second, 14)] {
                if let Some(dst) = dst {
                    let value = self.glsl_unary(code, angle);
                    self.write(dst, value, declared)?;
                }
            }
            return Ok(());
        }
        let ty = self.integer_vector(op != 78);
        let mut operand = || {
            let bits = self.typed_operand(src, true)?.read(lanes)?;
            Ok::<_, String>(self.op(124, ty, &[bits]))
        };
        let a = operand()?;
        let b = operand()?;
        if op == 78 {
            self.math.masks = true;
            let nonzero = self.op(171, CONDITIONS, &[b, NO_BITS]);
            let safe = self.op(169, BITS, &[nonzero, b, ALL_BITS]);
            for (dst, code) in [(first, 134), (second, 137)] {
                if let Some(dst) = dst {
                    let part = self.op(code, BITS, &[a, safe]);
                    let part = self.op(169, BITS, &[nonzero, part, ALL_BITS]);
                    let value = self.op(124, VECTOR, &[part]);
                    self.write(dst, value, declared)?;
                }
            }
            return Ok(());
        }
        // A low-only product wraps at 32 bits and needs no extended result.
        if let Some(high) = first {
            if self.math.product == 0 {
                self.math.product = self.id();
                emit(&mut self.constants, 30, &[self.math.product, ty, ty]);
            }
            let product = self.op(152, self.math.product, &[a, b]);
            for (dst, index) in [(Some(high), 1), (second, 0)] {
                if let Some(dst) = dst {
                    let part = self.op(81, ty, &[product, index]);
                    let bits = self.op(124, VECTOR, &[part]);
                    self.write(dst, bits, declared)?;
                }
            }
        } else if let Some(low) = second {
            let product = self.op(132, ty, &[a, b]);
            let bits = self.op(124, VECTOR, &[product]);
            self.write(low, bits, declared)?;
        }
        Ok(())
    }

    fn integer_math(&mut self, opcode: u32, src: &mut &[u32], declared: u64) -> Result<()> {
        let dst = target(src)?;
        let ty = self.integer_vector(matches!(opcode, 33..=37 | 40 | 42 | 43));
        let first = self.typed_operand(src, true)?;
        let a = first.read(dst.2)?;
        let a = self.op(124, ty, &[a]);
        let mut ceiling = Ceiling::default();
        let value = if opcode == 40 {
            let value = self.op(126, ty, &[a]);
            self.op(124, VECTOR, &[value])
        } else if opcode == 43 {
            self.op(111, VECTOR, &[a])
        } else if matches!(opcode, 134..=137 | 141) {
            let value = self.bit_scan(opcode, a);
            self.op(124, VECTOR, &[value])
        } else {
            let second = self.typed_operand(src, true)?;
            let b = second.read(dst.2)?;
            let b = self.op(124, ty, &[b]);
            ceiling = Ceiling::binary(opcode, first.ceiling, second.ceiling);
            let result = match opcode {
                32..=34 | 39 | 79 | 80 => {
                    self.math.masks = true;
                    let op = match opcode {
                        32 => 170,
                        33 => 175,
                        34 => 177,
                        39 => 171,
                        79 => 176,
                        _ => 174,
                    };
                    let test = self.op(op, CONDITIONS, &[a, b]);
                    self.op(169, BITS, &[test, ALL_BITS, NO_BITS])
                }
                35 => {
                    let c = self.typed_operand(src, true)?.read(dst.2)?;
                    let c = self.op(124, ty, &[c]);
                    let product = self.op(132, ty, &[a, b]);
                    self.op(128, ty, &[product, c])
                }
                36 | 37 | 83 | 84 => {
                    self.math.glsl = true;
                    let op = match opcode {
                        36 => 42, // SMax
                        37 => 39, // SMin
                        83 => 41, // UMax
                        _ => 38,  // UMin
                    };
                    self.op(12, ty, &[GLSL, op, a, b])
                }
                42 | 85 => {
                    let mask = self.literal([31; 4]);
                    let mask = self.op(124, ty, &[mask]);
                    let shift = self.op(199, ty, &[b, mask]);
                    self.op(if opcode == 42 { 195 } else { 194 }, ty, &[a, shift])
                }
                138 | 139 => {
                    let source = self.typed_operand(src, true)?;
                    let value = source.read(dst.2)?;
                    let value = self.op(124, BITS, &[value]);
                    if opcode == 138 {
                        ceiling = Ceiling::extract(first.ceiling, source.ceiling);
                    }
                    self.bitfield_extract(a, b, value, opcode == 139)
                }
                140 => {
                    let insert = self.typed_operand(src, true)?.read(dst.2)?;
                    let base = self.typed_operand(src, true)?;
                    ceiling = Ceiling::insert(first.ceiling, second.ceiling, base.ceiling);
                    let base = base.read(dst.2)?;
                    let insert = self.op(124, BITS, &[insert]);
                    let base = self.op(124, BITS, &[base]);
                    self.bitfield_insert(a, b, insert, base)
                }
                _ => return Err("unsupported DXBC integer opcode".into()),
            };
            self.op(124, VECTOR, &[result])
        };
        self.write(dst, value, declared)?;
        if dst.0 == 0 {
            self.temps[dst.1].ceiling.write(dst.2, ceiling);
        }
        Ok(())
    }

    /// Bit counts and searches. A search that finds no bit returns every bit set.
    fn bit_scan(&mut self, opcode: u32, a: u32) -> u32 {
        match opcode {
            134 => self.op(205, BITS, &[a]), // countbits
            141 => self.op(204, BITS, &[a]), // bfrev
            136 => {
                self.math.glsl = true;
                self.op(12, BITS, &[GLSL, 73, a]) // FindILsb
            }
            _ => {
                self.math.glsl = true;
                self.math.masks = true;
                let find = if opcode == 135 { 75 } else { 74 }; // FindUMsb or FindSMsb
                let bit = self.op(12, BITS, &[GLSL, find, a]);
                // DXBC counts from the most significant bit, GLSL from the least.
                let top = self.literal([31; 4]);
                let top = self.op(124, BITS, &[top]);
                let index = self.op(130, BITS, &[top, bit]);
                let none = self.op(170, CONDITIONS, &[bit, ALL_BITS]);
                self.op(169, BITS, &[none, ALL_BITS, index])
            }
        }
    }

    fn bitfield_extract(&mut self, width: u32, offset: u32, value: u32, signed: bool) -> u32 {
        let low = self.literal([31; 4]);
        let low = self.op(124, BITS, &[low]);
        let width = self.op(199, BITS, &[width, low]);
        let offset = self.op(199, BITS, &[offset, low]);
        if !signed {
            let one = self.literal([1; 4]);
            let one = self.op(124, BITS, &[one]);
            let top = self.op(196, BITS, &[one, width]);
            let mask = self.op(130, BITS, &[top, one]);
            let shifted = self.op(194, BITS, &[value, offset]);
            return self.op(199, BITS, &[shifted, mask]);
        }
        // Move the field against bit 31, then back down with its sign. A field that extends
        // past bit 31 is already there.
        self.math.masks = true;
        self.math.glsl = true;
        let full = self.literal([32; 4]);
        let full = self.op(124, BITS, &[full]);
        let end = self.op(128, BITS, &[width, offset]);
        let end = self.op(12, BITS, &[GLSL, 38, end, full]);
        let left = self.op(130, BITS, &[full, end]);
        // An empty field would shift by 32. Its result is zero whatever the shift.
        let left = self.op(199, BITS, &[left, low]);
        let right = self.op(128, BITS, &[left, offset]);
        let right = self.op(199, BITS, &[right, low]);
        let raised = self.op(196, BITS, &[value, left]);
        let field = self.op(195, BITS, &[raised, right]);
        let some = self.op(171, CONDITIONS, &[width, NO_BITS]);
        self.op(169, BITS, &[some, field, NO_BITS])
    }

    fn bitfield_insert(&mut self, width: u32, offset: u32, insert: u32, base: u32) -> u32 {
        // DXBC masks each lane to five bits and truncates a field that extends past bit 31.
        let low = self.literal([31; 4]);
        let low = self.op(124, BITS, &[low]);
        let width = self.op(199, BITS, &[width, low]);
        let offset = self.op(199, BITS, &[offset, low]);
        let one = self.literal([1; 4]);
        let one = self.op(124, BITS, &[one]);
        let top = self.op(196, BITS, &[one, width]);
        let mask = self.op(130, BITS, &[top, one]);
        let mask = self.op(196, BITS, &[mask, offset]);
        let shifted = self.op(196, BITS, &[insert, offset]);
        let diff = self.op(198, BITS, &[base, shifted]);
        let changed = self.op(199, BITS, &[diff, mask]);
        self.op(198, BITS, &[base, changed])
    }

    fn arithmetic(
        &mut self,
        opcode: u32,
        src: &mut &[u32],
        declared: u64,
        saturate: bool,
        dimension: Option<u32>,
    ) -> Result<()> {
        if saturate && matches!(opcode, 1 | 24 | 27..=30 | 41 | 49 | 57 | 59 | 60 | 87) {
            return Err("invalid DXBC mask saturation".into());
        }
        let dst = target(src)?;
        let lanes = match opcode {
            15 => 3,
            16 => 7,
            17 => 15,
            _ => dst.2,
        };
        let source = self.typed_operand(src, opcode == 30)?;
        let mut ceiling = Ceiling::default();
        let mut value = if matches!(opcode, 69 | 71..=74 | 109 | 126) {
            self.sample(source, opcode, src, dimension)?
        } else if opcode == 45 {
            self.fetch_2d(source, src, dimension)?
        } else {
            let a = source.read(lanes)?;
            match opcode {
                54 => {
                    ceiling = source.ceiling;
                    a
                }
                1 | 30 | 41 | 59 | 60 | 87 => {
                    let value;
                    (value, ceiling) = self.bitwise(opcode, source, src, lanes)?;
                    value
                }
                11 => self.op(207, VECTOR, &[a]), // OpDPdx
                12 => self.op(208, VECTOR, &[a]), // OpDPdy
                122..=125 => {
                    self.math.derivative_control = true;
                    let op = match opcode {
                        122 => 213, // OpDPdxCoarse
                        123 => 210, // OpDPdxFine
                        124 => 214, // OpDPdyCoarse
                        _ => 211,   // OpDPdyFine
                    };
                    self.op(op, VECTOR, &[a])
                }
                27 | 28 => self.float_integer(a, opcode == 27),
                25 => self.glsl_unary(29, a), // exp2
                26 => self.glsl_unary(10, a), // frc
                47 => self.glsl_unary(30, a), // log2
                64 => self.glsl_unary(2, a),  // round_ne
                65 => self.glsl_unary(8, a),  // round_ni
                66 => self.glsl_unary(9, a),  // round_pi
                67 => self.glsl_unary(3, a),  // round_z
                68 => self.glsl_unary(32, a), // rsq
                75 => self.glsl_unary(31, a), // sqrt
                86 => {
                    self.math.uint_vector = true;
                    let bits = self.op(124, BITS, &[a]);
                    self.op(112, VECTOR, &[bits])
                }
                129 => {
                    let one = self.literal([1.0f32.to_bits(); 4]);
                    self.op(136, VECTOR, &[one, a])
                }
                0 | 14..=17 | 24 | 29 | 49..=52 | 55..=57 => {
                    let b = self.source(src, lanes)?;
                    self.binary(opcode, a, b, src, lanes)?
                }
                _ => return Err(format!("unsupported DXBC opcode {opcode}")),
            }
        };
        if saturate {
            self.math.glsl = true;
            let zero = self.literal([0; 4]);
            let one = self.literal([1.0f32.to_bits(); 4]);
            value = self.op(12, VECTOR, &[GLSL, 81, value, zero, one]);
            ceiling = Ceiling::default();
        }
        self.write(dst, value, declared)?;
        if dst.0 == 0 {
            self.temps[dst.1].ceiling.write(dst.2, ceiling);
        }
        if matches!(opcode, 27 | 28 | 54) && dst.0 == 0 {
            self.temps[dst.1].uniform |= source.uniform & dst.2;
            if opcode == 54 && !saturate {
                self.temps[dst.1].local_index |= source.local_index & dst.2;
            }
        }
        Ok(())
    }

    fn binary(&mut self, opcode: u32, a: u32, b: u32, src: &mut &[u32], lanes: u8) -> Result<u32> {
        Ok(match opcode {
            0 => self.op(129, VECTOR, &[a, b]),
            14 => self.op(136, VECTOR, &[a, b]),
            15..=17 => {
                let lhs = self.dot_input(opcode, a);
                let rhs = if a == b {
                    lhs
                } else {
                    self.dot_input(opcode, b)
                };
                let dot = self.op(148, FLOAT, &[lhs, rhs]);
                self.op(80, VECTOR, &[dot; 4])
            }
            24 | 29 | 49 | 57 => {
                self.math.masks = true;
                let cmp = match opcode {
                    24 => 180, // eq
                    29 => 190, // ge
                    49 => 184, // lt
                    _ => 183,  // ne is unordered
                };
                let test = self.op(cmp, CONDITIONS, &[a, b]);
                let bits = self.op(169, BITS, &[test, ALL_BITS, NO_BITS]);
                self.op(124, VECTOR, &[bits])
            }
            50 => {
                let c = self.source(src, lanes)?;
                let mul = self.op(133, VECTOR, &[a, b]);
                self.op(129, VECTOR, &[mul, c])
            }
            51 | 52 => {
                self.math.glsl = true;
                self.op(
                    12,
                    VECTOR,
                    &[GLSL, if opcode == 51 { 79 } else { 80 }, a, b],
                )
            }
            55 => {
                self.math.masks = true;
                let c = self.source(src, lanes)?;
                // MOVC tests raw bits. Negative zero must select the true operand.
                let bits = self.op(124, BITS, &[a]);
                let condition = self.op(171, CONDITIONS, &[bits, NO_BITS]);
                self.op(169, VECTOR, &[condition, b, c])
            }
            _ => self.op(133, VECTOR, &[a, b]),
        })
    }
}

impl Builder {
    fn integer_vector(&mut self, signed: bool) -> u32 {
        if signed {
            if self.math.signed == 0 {
                let scalar = self.id();
                self.math.signed = self.id();
                emit(&mut self.constants, 21, &[scalar, 32, 1]);
                emit(&mut self.constants, 23, &[self.math.signed, scalar, 4]);
            }
            self.math.signed
        } else {
            self.math.uint_vector = true;
            BITS
        }
    }

    fn float_integer(&mut self, a: u32, signed: bool) -> u32 {
        self.math.masks = true;
        self.math.glsl = true;
        let ty = self.integer_vector(signed);
        let (lo, hi, max) = if signed {
            (0xcf000000, 0x4effffff, i32::MAX as u32)
        } else {
            (0, 0x4f7fffff, u32::MAX)
        };
        // Neither positive integer maximum is exactly representable in binary32.
        let low = self.literal([lo; 4]);
        let high = self.literal([hi; 4]);
        let max = self.literal([max; 4]);
        let finite = if signed {
            let nan = self.op(156, CONDITIONS, &[a]);
            let zero = self.literal([0; 4]);
            self.op(169, VECTOR, &[nan, zero, a])
        } else {
            a
        };
        let bounded = self.op(12, VECTOR, &[GLSL, 81, finite, low, high]);
        let int = self.op(if signed { 110 } else { 109 }, ty, &[bounded]);
        let bits = self.op(124, VECTOR, &[int]);
        let overflow = self.op(186, CONDITIONS, &[a, high]);
        self.op(169, VECTOR, &[overflow, max, bits])
    }

    fn discard(&mut self, src: &mut &[u32], nonzero: bool) -> Result<u32> {
        let test = self.condition(src, nonzero)?;
        Ok(self.kill_if(test))
    }

    fn kill_if(&mut self, test: u32) -> u32 {
        self.may_discard = true;
        let kill = self.id();
        let next = self.id();
        emit(&mut self.body, 247, &[next, 0]);
        emit(&mut self.body, 250, &[test, kill, next]);
        emit(&mut self.body, 248, &[kill]);
        emit(&mut self.body, 252, &[]);
        emit(&mut self.body, 248, &[next]);
        next
    }
}

type Destination = (u32, usize, u8);

fn paired_targets(src: &mut &[u32]) -> Result<[Option<Destination>; 2]> {
    let mut destination = || {
        if src.first() == Some(&0xd000) {
            *src = &src[1..];
            Ok(None)
        } else {
            target(src).map(Some)
        }
    };
    let pair = [destination()?, destination()?];
    if pair == [None, None]
        || pair[0]
            .zip(pair[1])
            .is_some_and(|(a, b)| a.0 == b.0 && a.1 == b.1 && a.2 & b.2 != 0)
    {
        return Err("invalid DXBC paired destinations".into());
    }
    Ok(pair)
}
