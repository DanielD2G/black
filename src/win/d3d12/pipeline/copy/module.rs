// A small SPIR-V evaluator for straight shaders: scalar and vector arithmetic,
// constant buffers and forward branches. Unknown values propagate until
// something depends on them. Unknown instructions stop the run.
use std::cell::Cell;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Io {
    Location(u32),
    Builtin(u32),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Scalar {
    Bits(u32),
    Input(Io, u32),
    Texel {
        image: u32,
        sampler: u32,
        uv: [(u32, u32); 2],
        component: u32,
    },
    Unknown,
}

#[derive(Debug, PartialEq)]
pub(super) enum Fault {
    Unsupported,
    Limit,
}

type Result<T> = std::result::Result<T, Fault>;
pub(super) type Outputs = HashMap<(Io, u32), Scalar>;

#[derive(Clone, PartialEq, Debug)]
enum Type {
    Scalar,
    Vector(u32),
    Array {
        element: u32,
        stride: u32,
    },
    Struct {
        members: Vec<u32>,
        offsets: Vec<u32>,
    },
    Pointer(u32),
    Opaque,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    Input(Io),
    Output(Io),
    Uniform(u32),
    Resource(u32),
}

#[derive(Clone, Debug)]
enum Value {
    Vector([Scalar; 4], u32),
    // For a uniform, the byte offset. For an interface variable, a component.
    Pointer { place: Place, ty: u32, at: Scalar },
    Resource(u32),
    Sampled(u32, u32),
}

#[derive(Clone, PartialEq, Debug)]
pub(super) struct Module {
    words: Vec<u32>,
    code: usize,
    types: HashMap<u32, Type>,
    constants: HashMap<u32, u32>,
    nulls: HashMap<u32, u32>,
    composites: HashMap<u32, Vec<u32>>,
    variables: HashMap<u32, (Place, u32)>,
    labels: HashMap<u32, usize>,
    glsl: u32,
    plain: bool,
}

const STEPS: u32 = 4096;

fn instructions(
    words: &[u32],
    mut at: usize,
) -> impl Iterator<Item = Result<(usize, u32, &[u32])>> {
    std::iter::from_fn(move || {
        let &head = words.get(at)?;
        let start = at;
        let len = (head >> 16) as usize;
        let Some(inst) = words.get(at..at + len).filter(|_| len != 0) else {
            at = words.len();
            return Some(Err(Fault::Unsupported));
        };
        at += len;
        Some(Ok((start, head & 0xffff, &inst[1..])))
    })
}

impl Module {
    pub(super) fn parse(words: &[u32]) -> Result<Self> {
        let mut m = Self {
            words: words.to_vec(),
            code: 0,
            types: HashMap::new(),
            constants: HashMap::new(),
            nulls: HashMap::new(),
            composites: HashMap::new(),
            variables: HashMap::new(),
            labels: HashMap::new(),
            glsl: 0,
            plain: true,
        };
        let mut places = HashMap::new();
        let mut bindings = HashMap::new();
        let mut offsets = HashMap::new();
        let mut strides = HashMap::new();
        let mut shaded = Vec::new();
        let mut functions = 0;
        for inst in instructions(words, 5) {
            let (at, op, args) = inst?;
            match (op, args) {
                (11, &[id, ..]) => m.glsl = id,
                (71, &[id, 30, n]) => {
                    places.insert(id, Io::Location(n));
                }
                (71, &[id, 11, n]) => {
                    places.insert(id, Io::Builtin(n));
                }
                (71, &[id, 33, n]) => {
                    bindings.insert(id, n);
                }
                // A component offset inside a location is not modelled.
                (71, &[_, 31, _]) => return Err(Fault::Unsupported),
                (71, &[id, 13 | 14 | 16 | 17]) => shaded.push(id),
                (71, &[id, 6, n]) => {
                    strides.insert(id, n);
                }
                (72, &[id, member, 35, n]) => {
                    offsets.insert((id, member), n);
                }
                // Builtins inside a block would need member places.
                (72, &[_, _, 11, _]) => return Err(Fault::Unsupported),
                (20..=22, &[id, ..]) => {
                    if op != 20 && args.get(1) != Some(&32) {
                        return Err(Fault::Unsupported);
                    }
                    m.types.insert(id, Type::Scalar);
                }
                (23, &[id, _, n]) => {
                    m.types.insert(id, Type::Vector(n));
                }
                (28, &[id, element, _]) | (29, &[id, element]) => {
                    let stride = strides.get(&id).copied().unwrap_or(0);
                    m.types.insert(id, Type::Array { element, stride });
                }
                (30, &[id, ref members @ ..]) => {
                    let offsets = (0..members.len() as u32)
                        .map(|i| offsets.get(&(id, i)).copied().unwrap_or(0))
                        .collect();
                    let members = members.to_vec();
                    m.types.insert(id, Type::Struct { members, offsets });
                }
                (32, &[id, _, ty]) => {
                    m.types.insert(id, Type::Pointer(ty));
                }
                (19 | 25 | 26 | 27 | 33, &[id, ..]) => {
                    m.types.insert(id, Type::Opaque);
                }
                (41, &[_, id]) => {
                    m.constants.insert(id, 1);
                }
                (42, &[_, id]) => {
                    m.constants.insert(id, 0);
                }
                (43, &[_, id, value]) => {
                    m.constants.insert(id, value);
                }
                (44, &[_, id, ref parts @ ..]) => {
                    m.composites.insert(id, parts.to_vec());
                }
                (1 | 46, &[ty, id]) => {
                    m.nulls.insert(id, ty);
                }
                (48..=52, _) => return Err(Fault::Unsupported),
                (59, &[ty, id, class]) => {
                    let Some(&Type::Pointer(ty)) = m.types.get(&ty) else {
                        return Err(Fault::Unsupported);
                    };
                    let io = places.get(&id).copied();
                    let binding = bindings.get(&id).copied();
                    let place = match (class, io, binding) {
                        (1, Some(io), _) => Place::Input(io),
                        (3, Some(io), _) => Place::Output(io),
                        (2, _, Some(b)) => Place::Uniform(b),
                        (0, _, Some(b)) => Place::Resource(b),
                        _ => return Err(Fault::Unsupported),
                    };
                    m.variables.insert(id, (place, ty));
                }
                (54, _) => {
                    functions += 1;
                    m.code = at;
                }
                (248, &[id]) => {
                    m.labels.insert(id, at);
                }
                _ => (),
            }
        }
        if functions != 1 {
            return Err(Fault::Unsupported);
        }
        m.plain = !shaded.iter().any(|id| m.variables.contains_key(id));
        Ok(m)
    }

    // Flat, linear, centroid and per-sample inputs change what a pixel reads.
    pub(super) fn plain_inputs(&self) -> bool {
        self.plain
    }

    fn components(&self, ty: u32) -> Result<u32> {
        match self.types.get(&ty) {
            Some(Type::Scalar) => Ok(1),
            Some(Type::Vector(n)) if *n <= 4 => Ok(*n),
            _ => Err(Fault::Unsupported),
        }
    }

    pub(super) fn run(
        &self,
        input: &dyn Fn(Io, u32) -> Option<u32>,
        uniform: &dyn Fn(u32, u32, u32) -> Option<u32>,
        out: &mut Outputs,
    ) -> Result<()> {
        let mut values: HashMap<u32, Value> = HashMap::new();
        let steps = Cell::new(0);
        let (mut at, mut block, mut previous) = (self.code, 0, 0);
        loop {
            let next = self.block(
                at,
                (&mut block, previous),
                &mut values,
                (input, uniform),
                out,
                &steps,
            )?;
            let Some(label) = next else { return Ok(()) };
            previous = block;
            at = *self.labels.get(&label).ok_or(Fault::Unsupported)?;
        }
    }

    fn value(&self, values: &HashMap<u32, Value>, id: u32) -> Result<Value> {
        if let Some(v) = values.get(&id) {
            return Ok(v.clone());
        }
        let one = |s| {
            let mut v = [Scalar::Unknown; 4];
            v[0] = s;
            Value::Vector(v, 1)
        };
        if let Some(&bits) = self.constants.get(&id) {
            return Ok(one(Scalar::Bits(bits)));
        }
        if let Some(&ty) = self.nulls.get(&id) {
            return Ok(Value::Vector([Scalar::Bits(0); 4], self.components(ty)?));
        }
        if let Some(parts) = self.composites.get(&id) {
            let mut v = [Scalar::Unknown; 4];
            for (dst, &part) in v.iter_mut().zip(parts) {
                *dst = self.scalar(values, part)?;
            }
            return Ok(Value::Vector(v, parts.len().min(4) as u32));
        }
        if let Some(&(place, ty)) = self.variables.get(&id) {
            return Ok(match place {
                Place::Resource(b) => Value::Resource(b),
                _ => Value::Pointer {
                    place,
                    ty,
                    at: Scalar::Bits(0),
                },
            });
        }
        Err(Fault::Unsupported)
    }

    fn scalar(&self, values: &HashMap<u32, Value>, id: u32) -> Result<Scalar> {
        match self.value(values, id)? {
            Value::Vector(v, 1) => Ok(v[0]),
            _ => Err(Fault::Unsupported),
        }
    }

    fn vector(&self, values: &HashMap<u32, Value>, id: u32) -> Result<([Scalar; 4], u32)> {
        match self.value(values, id)? {
            Value::Vector(v, n) => Ok((v, n)),
            _ => Err(Fault::Unsupported),
        }
    }

    fn access(&self, values: &HashMap<u32, Value>, args: &[u32]) -> Result<Value> {
        let Value::Pointer {
            place,
            mut ty,
            mut at,
        } = self.value(values, args[0])?
        else {
            return Err(Fault::Unsupported);
        };
        for &index in &args[1..] {
            let index = self.scalar(values, index)?;
            let (step, inner) = match self.types.get(&ty).ok_or(Fault::Unsupported)? {
                // Interface variables count components, blocks count bytes.
                Type::Vector(_) => (
                    if matches!(place, Place::Uniform(_)) {
                        4
                    } else {
                        1
                    },
                    None,
                ),
                Type::Array { element, stride } if *stride != 0 => (*stride, Some(*element)),
                Type::Struct { members, offsets } => {
                    let Scalar::Bits(i) = index else {
                        return Err(Fault::Unsupported);
                    };
                    let member = *members.get(i as usize).ok_or(Fault::Unsupported)?;
                    if let Scalar::Bits(v) = &mut at {
                        *v = v.wrapping_add(offsets[i as usize]);
                    }
                    ty = member;
                    continue;
                }
                _ => return Err(Fault::Unsupported),
            };
            at = match (at, index) {
                (Scalar::Bits(a), Scalar::Bits(i)) => {
                    Scalar::Bits(a.wrapping_add(i.wrapping_mul(step)))
                }
                _ => Scalar::Unknown,
            };
            ty = inner.unwrap_or(0);
        }
        Ok(Value::Pointer { place, ty, at })
    }

    #[allow(clippy::type_complexity)]
    fn block(
        &self,
        start: usize,
        (block, previous): (&mut u32, u32),
        values: &mut HashMap<u32, Value>,
        (input, uniform): (
            &dyn Fn(Io, u32) -> Option<u32>,
            &dyn Fn(u32, u32, u32) -> Option<u32>,
        ),
        out: &mut Outputs,
        steps: &Cell<u32>,
    ) -> Result<Option<u32>> {
        let mut entered = false;
        for inst in instructions(&self.words, start) {
            let (_, op, args) = inst?;
            steps.set(steps.get() + 1);
            if steps.get() > STEPS {
                return Err(Fault::Limit);
            }
            let value = match (op, args) {
                (54 | 247 | 317 | 0 | 8, _) => continue,
                (248, &[id]) if !entered => {
                    *block = id;
                    entered = true;
                    continue;
                }
                (249, &[label]) => return Ok(Some(label)),
                (250, &[condition, yes, no, ..]) => {
                    let Scalar::Bits(v) = self.scalar(values, condition)? else {
                        return Err(Fault::Unsupported);
                    };
                    return Ok(Some(if v != 0 { yes } else { no }));
                }
                (253, _) => return Ok(None),
                (245, &[_, _, ref pairs @ ..]) => {
                    let source = pairs
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .find(|p| p[1] == previous)
                        .ok_or(Fault::Unsupported)?[0];
                    self.value(values, source)?
                }
                (61, &[ty, _, pointer, ..]) => match self.value(values, pointer)? {
                    Value::Resource(b) => Value::Resource(b),
                    Value::Pointer { place, at, .. } => {
                        let n = self.components(ty)?;
                        let mut v = [Scalar::Unknown; 4];
                        for (c, dst) in v.iter_mut().enumerate().take(n as usize) {
                            let Scalar::Bits(at) = at else { break };
                            let c = c as u32;
                            *dst = match place {
                                Place::Input(io) => input(io, at + c)
                                    .map_or(Scalar::Input(io, at + c), Scalar::Bits),
                                Place::Uniform(b) => uniform(b, at.wrapping_add(4 * c), 4)
                                    .map_or(Scalar::Unknown, Scalar::Bits),
                                Place::Output(io) => {
                                    out.get(&(io, at + c)).copied().unwrap_or(Scalar::Unknown)
                                }
                                Place::Resource(_) => return Err(Fault::Unsupported),
                            };
                        }
                        Value::Vector(v, n)
                    }
                    _ => return Err(Fault::Unsupported),
                },
                (62, &[pointer, object, ..]) => {
                    let Value::Pointer {
                        place: Place::Output(io),
                        at: Scalar::Bits(at),
                        ..
                    } = self.value(values, pointer)?
                    else {
                        return Err(Fault::Unsupported);
                    };
                    let (v, n) = self.vector(values, object)?;
                    for (c, &s) in v.iter().enumerate().take(n as usize) {
                        out.insert((io, at + c as u32), s);
                    }
                    continue;
                }
                (65 | 66, &[_, _, ref path @ ..]) if !path.is_empty() => {
                    self.access(values, path)?
                }
                (86, &[_, _, image, sampler]) => {
                    match (self.value(values, image)?, self.value(values, sampler)?) {
                        (Value::Resource(i), Value::Resource(s)) => Value::Sampled(i, s),
                        _ => return Err(Fault::Unsupported),
                    }
                }
                // The only level is zero, so any implicit or explicit level reads it.
                (87, &[_, _, image, uv] | &[_, _, image, uv, 0])
                | (88, &[_, _, image, uv, 2, _]) => {
                    let Value::Sampled(image, sampler) = self.value(values, image)? else {
                        return Err(Fault::Unsupported);
                    };
                    let (v, n) = self.vector(values, uv)?;
                    let place = |s| match s {
                        Scalar::Input(Io::Location(l), c) => Some((l, c)),
                        _ => None,
                    };
                    match (n, place(v[0]), place(v[1])) {
                        (2, Some(a), Some(b)) => Value::Vector(
                            std::array::from_fn(|c| Scalar::Texel {
                                image,
                                sampler,
                                uv: [a, b],
                                component: c as u32,
                            }),
                            4,
                        ),
                        _ => return Err(Fault::Unsupported),
                    }
                }
                (80, &[_, _, ref parts @ ..]) => {
                    let mut v = [Scalar::Unknown; 4];
                    let mut n = 0;
                    for &part in parts {
                        let (p, count) = self.vector(values, part)?;
                        for &s in &p[..count as usize] {
                            *v.get_mut(n).ok_or(Fault::Unsupported)? = s;
                            n += 1;
                        }
                    }
                    Value::Vector(v, n as u32)
                }
                (81, &[_, _, composite, i]) => {
                    let (v, n) = self.vector(values, composite)?;
                    if i >= n {
                        return Err(Fault::Unsupported);
                    }
                    let mut one = [Scalar::Unknown; 4];
                    one[0] = v[i as usize];
                    Value::Vector(one, 1)
                }
                (79, &[_, _, a, b, ref picks @ ..]) if picks.len() <= 4 => {
                    let ((a, n), (b, _)) = (self.vector(values, a)?, self.vector(values, b)?);
                    let mut v = [Scalar::Unknown; 4];
                    for (dst, &i) in v.iter_mut().zip(picks) {
                        let source = if i < n {
                            a.get(i as usize)
                        } else {
                            b.get(i.wrapping_sub(n) as usize)
                        };
                        *dst = source.copied().unwrap_or(Scalar::Unknown);
                    }
                    Value::Vector(v, picks.len() as u32)
                }
                (142, &[_, _, vector, scalar]) => {
                    let ((v, n), s) = (self.vector(values, vector)?, self.scalar(values, scalar)?);
                    lanes(n, |i| apply(133, &[v[i], s]))?
                }
                (148, &[_, _, a, b]) => {
                    let ((a, n), (b, _)) = (self.vector(values, a)?, self.vector(values, b)?);
                    let mut sum = apply(133, &[a[0], b[0]])?;
                    for i in 1..n as usize {
                        sum = apply(129, &[sum, apply(133, &[a[i], b[i]])?])?;
                    }
                    lanes(1, |_| Ok(sum))?
                }
                (12, &[_, _, set, call, ref operands @ ..]) if set == self.glsl => {
                    self.lanes(values, operands, |s| extended(call, s))?
                }
                (
                    109..=111 | 112 | 124 | 126..=136 | 156 | 157 | 164..=199,
                    &[_, _, ref operands @ ..],
                ) => self.lanes(values, operands, |s| apply(op, s))?,
                _ => return Err(Fault::Unsupported),
            };
            values.insert(args[1], value);
        }
        Err(Fault::Unsupported)
    }

    fn lanes(
        &self,
        values: &HashMap<u32, Value>,
        operands: &[u32],
        f: impl Fn(&[Scalar]) -> Result<Scalar>,
    ) -> Result<Value> {
        let mut inputs = [([Scalar::Unknown; 4], 1); 3];
        if operands.is_empty() || operands.len() > 3 {
            return Err(Fault::Unsupported);
        }
        for (dst, &id) in inputs.iter_mut().zip(operands) {
            *dst = self.vector(values, id)?;
        }
        let used = &inputs[..operands.len()];
        let n = used.iter().map(|v| v.1).max().unwrap();
        lanes(n, |i| {
            let mut s = [Scalar::Unknown; 3];
            for (dst, (v, count)) in s.iter_mut().zip(used) {
                *dst = v[if *count == 1 { 0 } else { i }];
            }
            f(&s[..used.len()])
        })
    }
}

fn lanes(n: u32, f: impl Fn(usize) -> Result<Scalar>) -> Result<Value> {
    let mut v = [Scalar::Unknown; 4];
    for (i, dst) in v.iter_mut().enumerate().take(n as usize) {
        *dst = f(i)?;
    }
    Ok(Value::Vector(v, n))
}

fn known(operands: &[Scalar]) -> Option<[u32; 3]> {
    let mut bits = [0; 3];
    for (dst, s) in bits.iter_mut().zip(operands) {
        let Scalar::Bits(v) = s else { return None };
        *dst = *v;
    }
    Some(bits)
}

fn apply(op: u32, operands: &[Scalar]) -> Result<Scalar> {
    if op == 169
        && let [Scalar::Bits(condition), yes, no] = *operands
    {
        return Ok(if condition != 0 { yes } else { no });
    }
    let Some([a, b, _]) = known(operands) else {
        return Ok(Scalar::Unknown);
    };
    let (x, y) = (f32::from_bits(a), f32::from_bits(b));
    let (i, j) = (a as i32, b as i32);
    let unordered = x.is_nan() || y.is_nan();
    let float = |v: f32| v.to_bits();
    Ok(Scalar::Bits(match op {
        109 => x as u32,
        110 => x as i32 as u32,
        111 => float(i as f32),
        112 => float(a as f32),
        124 => a,
        126 => i.wrapping_neg() as u32,
        127 => float(-x),
        128 => a.wrapping_add(b),
        129 => float(x + y),
        130 => a.wrapping_sub(b),
        131 => float(x - y),
        132 => a.wrapping_mul(b),
        133 => float(x * y),
        136 => float(x / y),
        156 => x.is_nan().into(),
        157 => x.is_infinite().into(),
        164 | 170 => (a == b).into(),
        165 | 171 => (a != b).into(),
        166 => a | b,
        167 => a & b,
        168 => (a == 0).into(),
        172 => (a > b).into(),
        173 => (i > j).into(),
        174 => (a >= b).into(),
        175 => (i >= j).into(),
        176 => (a < b).into(),
        177 => (i < j).into(),
        178 => (a <= b).into(),
        179 => (i <= j).into(),
        180 => (x == y).into(),
        181 => (unordered || x == y).into(),
        182 => (!unordered && x != y).into(),
        183 => (x != y).into(),
        184 => (x < y).into(),
        185 => (unordered || x < y).into(),
        186 => (x > y).into(),
        187 => (unordered || x > y).into(),
        188 => (x <= y).into(),
        189 => (unordered || x <= y).into(),
        190 => (x >= y).into(),
        191 => (unordered || x >= y).into(),
        194 => a.wrapping_shr(b),
        195 => i.wrapping_shr(b) as u32,
        196 => a.wrapping_shl(b),
        197 => a | b,
        198 => a ^ b,
        199 => a & b,
        _ => return Err(Fault::Unsupported),
    }))
}

fn extended(call: u32, operands: &[Scalar]) -> Result<Scalar> {
    let Some([a, b, c]) = known(operands) else {
        return Ok(Scalar::Unknown);
    };
    let [x, y, z] = [a, b, c].map(f32::from_bits);
    let (i, j, k) = (a as i32, b as i32, c as i32);
    Ok(Scalar::Bits(match call {
        3 => x.trunc().to_bits(),
        4 => x.abs().to_bits(),
        8 => x.floor().to_bits(),
        9 => x.ceil().to_bits(),
        10 => (x - x.floor()).to_bits(),
        31 => x.sqrt().to_bits(),
        37 | 79 => x.min(y).to_bits(),
        38 => a.min(b),
        39 => i.min(j) as u32,
        40 | 80 => x.max(y).to_bits(),
        41 => a.max(b),
        42 => i.max(j) as u32,
        43 | 81 => x.max(y).min(z).to_bits(),
        44 => a.max(b).min(c),
        45 => i.max(j).min(k) as u32,
        50 => x.mul_add(y, z).to_bits(),
        _ => return Err(Fault::Unsupported),
    }))
}
