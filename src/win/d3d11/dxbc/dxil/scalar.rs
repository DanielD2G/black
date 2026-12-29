use super::super::{DIRECTION, GLSL, UINT, UV};
use super::{BOOL, FLOAT, Function, Result, Value, emit};

#[derive(Default)]
pub(super) struct ScalarTypes {
    pub(super) wide: Option<u64>,
    pub(super) float: Option<u64>,
    pub(super) integer: Option<u64>,
    pub(super) boolean: Option<u64>,
    pub(super) byte_ptr: Option<u64>,
    pub(super) group_pointers: Vec<(u64, u64)>,
    pub(super) groups: Vec<super::group::Shared>,
    pub(super) grid_offset: Option<u32>,
    pub(super) sample_offset: u32,
    pub(super) exchange: super::flow::Exchange,
    pub(super) quad_batch: Option<super::group::QuadBatch>,
    pub(super) quad: Option<[super::group::Shared; 2]>,
    pub(super) arrays: Vec<(u64, u64, u64)>,
}

impl Value {
    pub(super) fn is_integer(self) -> bool {
        matches!(self, Self::Int(_) | Self::Integer(..))
    }
}

impl Function<'_> {
    fn integer_type(&mut self, signed: bool) -> u32 {
        if !signed {
            self.b.math.uint = true;
            return UINT;
        }
        if self.signed == 0 {
            self.signed = self.b.id();
            emit(&mut self.b.constants, 21, &[self.signed, 32, 1]);
        }
        self.signed
    }

    fn constant(&mut self, ty: u32, bits: u32) -> u32 {
        let id = self.b.id();
        emit(&mut self.b.constants, 43, &[ty, id, bits]);
        id
    }

    pub(super) fn integer(&mut self, relative: u64, signed: bool) -> Result<u32> {
        let index = self.index(relative)?;
        let ty = self.integer_type(signed);
        match self.values[index] {
            Value::Int(n) => Ok(self.constant(ty, n)),
            Value::Integer(id, sign) if sign == signed => Ok(id),
            Value::HeapIndex(index) if self.b.guarded_heap || self.vertex_heap() => {
                let id = self.heap_words(index, 1)?[0];
                if !self.b.guarded_heap {
                    return Ok(self.b.op(124, ty, &[id]));
                }
                Ok(if signed {
                    self.b.op(124, ty, &[id])
                } else {
                    id
                })
            }
            Value::Integer(id, _) => Ok(self.b.op(124, ty, &[id])),
            _ => Err("DXIL i32 operand".into()),
        }
    }

    pub(super) fn cast(&mut self, source: u64, target: u64, op: u64) -> Result<Value> {
        let index = self.index(source)?;
        let input = self.values[index];
        let float = Some(target) == self.types.float;
        let integer = Some(target) == self.types.integer;
        let boolean = Some(target) == self.types.boolean;
        match op {
            0 if boolean && input.is_integer() => {
                let x = self.integer(source, false)?;
                let one = self.constant(UINT, 1);
                let zero = self.constant(UINT, 0);
                let low = self.b.op(199, UINT, &[x, one]);
                self.b.math.condition = true;
                Ok(Value::Condition(self.b.op(171, BOOL, &[low, zero])))
            }
            1 | 2 if integer && matches!(input, Value::Condition(_) | Value::Bool(_)) => {
                let test = self.condition(source)?;
                let ty = self.integer_type(false);
                let yes = self.constant(ty, if op == 2 { u32::MAX } else { 1 });
                let no = self.constant(ty, 0);
                Ok(Value::Integer(self.b.op(169, ty, &[test, yes, no]), false))
            }
            3 | 4 | 11 if integer => {
                let value = self.scalar(index)?;
                let signed = op == 4;
                let ty = self.integer_type(signed);
                let instruction = match op {
                    3 => 109, // OpConvertFToU
                    4 => 110, // OpConvertFToS
                    _ => 124, // OpBitcast
                };
                Ok(Value::Integer(self.b.op(instruction, ty, &[value]), signed))
            }
            5 | 6 if float && matches!(input, Value::Condition(_) | Value::Bool(_)) => {
                let test = self.condition(source)?;
                let yes = self.constant(FLOAT, if op == 6 { -1.0f32 } else { 1.0f32 }.to_bits());
                let no = self.constant(FLOAT, 0);
                Ok(Value::Float(self.b.op(169, FLOAT, &[test, yes, no])))
            }
            5 | 6 | 11 if float => {
                let value = self.integer(source, op == 6)?;
                let instruction = match op {
                    5 => 112, // OpConvertUToF
                    6 => 111, // OpConvertSToF
                    _ => 124,
                };
                Ok(Value::Float(self.b.op(instruction, FLOAT, &[value])))
            }
            _ => Err(format!(
                "unsupported DXIL cast opcode={op} target={}",
                if float {
                    "f32"
                } else if integer {
                    "i32"
                } else if boolean {
                    "i1"
                } else {
                    "other"
                }
            )),
        }
    }

    pub(super) fn float_op(&mut self, opcode: u32, args: &[u64]) -> Result<u32> {
        let mut operands = [0; 8];
        for (dst, &src) in operands.iter_mut().zip(args) {
            *dst = self.scalar(self.index(src)?)?;
        }
        let a = operands[0];
        match (opcode, args.len()) {
            (83..=86, 1) => {
                if !self.b.pixel
                    || self.discarded
                    || self.flow.as_ref().is_some_and(|f| !f.in_entry_block())
                {
                    return Err("DXIL derivatives require uniform fragment control flow".into());
                }
                self.b.math.derivative_control = true;
                let derivative = match opcode {
                    83 => 213, // OpDPdxCoarse
                    84 => 214, // OpDPdyCoarse
                    85 => 210, // OpDPdxFine
                    _ => 211,  // OpDPdyFine
                };
                Ok(self.b.op(derivative, FLOAT, &[a]))
            }
            (6 | 12..=29, 1) => {
                let op = match opcode {
                    6 => 4,   // FAbs
                    12 => 14, // Cos
                    13 => 13, // Sin
                    14 => 15, // Tan
                    15 => 17, // Acos
                    16 => 16, // Asin
                    17 => 18, // Atan
                    18 => 20, // Cosh
                    19 => 19, // Sinh
                    20 => 21, // Tanh
                    21 => 29, // Exp2
                    22 => 10, // Fract
                    23 => 30, // Log2
                    24 => 31, // Sqrt
                    25 => 32, // InverseSqrt
                    26 => 2,  // RoundEven
                    27 => 8,  // Floor
                    28 => 9,  // Ceil
                    _ => 3,   // Trunc
                };
                self.b.math.glsl = true;
                Ok(self.b.op(12, FLOAT, &[GLSL, op, a]))
            }
            (7, 1) => {
                if self.clamp[0] == 0 {
                    self.clamp = [
                        self.constant(FLOAT, 0),
                        self.constant(FLOAT, 1.0f32.to_bits()),
                    ];
                }
                let [zero, one] = self.clamp;
                self.b.math.glsl = true;
                Ok(self.b.op(12, FLOAT, &[GLSL, 81, a, zero, one]))
            }
            (35 | 36, 2) => {
                let op = if opcode == 35 { 80 } else { 79 }; // NMax, NMin
                self.b.math.glsl = true;
                Ok(self.b.op(12, FLOAT, &[GLSL, op, a, operands[1]]))
            }
            (54, 4) | (55, 6) | (56, 8) => {
                let ty = match opcode {
                    54 => {
                        self.b.math.dp2 = true;
                        UV
                    }
                    55 => {
                        self.b.math.dp3 = true;
                        DIRECTION
                    }
                    _ => super::VECTOR,
                };
                let (left, right) = operands[..args.len()].split_at(args.len() / 2);
                let lhs = self.b.op(80, ty, left);
                let rhs = if left == right {
                    lhs
                } else {
                    self.b.op(80, ty, right)
                };
                Ok(self.b.op(148, FLOAT, &[lhs, rhs]))
            }
            _ => Err(format!(
                "unsupported DXIL float intrinsic {opcode} with {} operands",
                args.len()
            )),
        }
    }

    pub(super) fn minmax(&mut self, a: u64, b: u64, op: u32) -> Result<Value> {
        let compare = match op {
            37 => 173, // IMax
            38 => 177, // IMin
            39 => 172, // UMax
            40 => 176, // UMin
            _ => return Err(format!("unsupported DXIL binary intrinsic {op}")),
        };
        let signed = op < 39;
        let ty = self.integer_type(signed);
        let lhs = self.integer(a, signed)?;
        let rhs = self.integer(b, signed)?;
        self.b.math.condition = true;
        let predicate = self.b.op(compare, BOOL, &[lhs, rhs]);
        let id = self.b.op(169, ty, &[predicate, lhs, rhs]);
        Ok(Value::Integer(id, signed))
    }

    pub(super) fn binary_integer(&mut self, a: u64, b: u64, op: u64) -> Result<Value> {
        let code = match op {
            0 => 128,
            1 => 130,
            2 => 132,
            3 => 134,
            5 => 137,
            4 | 6 => 135,
            7 => 196,
            8 => 194,
            9 => 195,
            10 => 199,
            11 => 197,
            12 => 198,
            _ => return Err(format!("unsupported DXIL integer operation {op}")),
        };
        let signed = matches!(op, 4 | 6 | 9);
        let ty = self.integer_type(signed);
        let lhs = self.integer(a, signed)?;
        let rhs = self.integer(b, signed && op != 9)?;
        let mut id = self.b.op(code, ty, &[lhs, rhs]);
        if op == 6 {
            // Vulkan does not define a remainder with a negative operand.
            let whole = self.b.op(132, ty, &[id, rhs]);
            id = self.b.op(130, ty, &[lhs, whole]);
        }
        Ok(Value::Integer(id, signed))
    }

    pub(super) fn compare_integer(&mut self, a: u64, b: u64, pred: u64) -> Result<Value> {
        let code = match pred {
            32 => 170,
            33 => 171,
            34 => 172,
            35 => 174,
            36 => 176,
            37 => 178,
            38 => 173,
            39 => 175,
            40 => 177,
            41 => 179,
            _ => return Err(format!("unsupported DXIL integer comparison {pred}")),
        };
        let lhs = self.integer(a, pred >= 38)?;
        let rhs = self.integer(b, pred >= 38)?;
        self.b.math.condition = true;
        Ok(Value::Condition(self.b.op(code, BOOL, &[lhs, rhs])))
    }
}
