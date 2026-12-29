// Which constants leave what a program draws at zero, each on its own.
//
// Games go on drawing what has faded away, sometimes over the whole screen, and
// its opacity is a constant by then. Blending a zero gives back what was there,
// so native/faded11.h leaves such a draw out.
//
// A zero goes through products, copies, clamps and interpolation as it is, and
// a sum needs both of its sides to be zero. Whatever is not followed here is
// taken for something else.

use super::super::STORE;
use super::{Lane, Module, NONE, Operand, Side, Tracer, UNKNOWN, flags};
use std::collections::HashMap;

/// With this constant at zero, these components of an output are zero as well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub(in super::super::super::super) struct Faded {
    pub output: u32,
    pub components: u32,
    pub binding: u32, // Or ALWAYS, when it takes no constant.
    pub word: u32,
}

pub(in super::super::super::super) const ALWAYS: u32 = u32::MAX;

const NESTED: u32 = 400;
const CONSTANTS: usize = 8;

type Constants = Vec<(u32, u32)>;

// None for what is zero in any case.
#[derive(Clone)]
struct Zero(Option<Constants>);

impl Zero {
    const NEVER: Self = Self(Some(Vec::new()));
    const ALWAYS: Self = Self(None);

    // Of a product.
    fn either(self, other: Self) -> Self {
        let (Some(mut all), Some(more)) = (self.0, other.0) else {
            return Self::ALWAYS;
        };
        for one in more {
            if all.len() < CONSTANTS && !all.contains(&one) {
                all.push(one);
            }
        }
        Self(Some(all))
    }

    // Of a sum.
    fn both(self, other: Self) -> Self {
        match (self.0, other.0) {
            (None, rest) | (rest, None) => Self(rest),
            (Some(mut all), Some(more)) => {
                all.retain(|one| more.contains(one));
                Self(Some(all))
            }
        }
    }
}

struct Follower<'a> {
    t: Tracer<'a>,
    known: HashMap<Lane, Zero>,
    depth: u32,
    // For a pixel shader, the one before it and what it leaves in each location.
    vertex: Option<Box<(Follower<'a>, HashMap<u32, u32>)>>,
}

impl<'a> Follower<'a> {
    fn new(side: &'a Side<'a>, vertex: Option<(Follower<'a>, HashMap<u32, u32>)>) -> Self {
        Self {
            t: Tracer::new(side.m, &side.source, &side.decorations),
            known: HashMap::new(),
            depth: 0,
            vertex: vertex.map(Box::new),
        }
    }

    fn of(&mut self, id: u32, component: usize) -> Zero {
        let lane = self.t.s.from(id, component);
        if lane == UNKNOWN || self.depth == NESTED {
            return Zero::NEVER;
        }
        if let Some(known) = self.known.get(&lane) {
            return known.clone();
        }
        // What a loop carries around asks for itself.
        self.known.insert(lane, Zero::NEVER);
        self.depth += 1;
        let found = self.compute(lane).unwrap_or(Zero::NEVER);
        self.depth -= 1;
        self.known.insert(lane, found.clone());
        found
    }

    // The bits of a constant of the shader.
    fn number(&self, id: u32, component: usize) -> Option<u32> {
        let (id, _) = self.t.s.from(id, component);
        let m = self.t.s.m;
        let inst = *m.defs.get(id as usize)?;
        if inst >= m.body {
            return None;
        }
        match (m.insts[inst].0, m.args(inst)) {
            (43, &[_, _, bits]) => Some(bits),
            (46, _) => Some(0),
            _ => None,
        }
    }

    fn compute(&mut self, (id, component): Lane) -> Option<Zero> {
        let m = self.t.s.m;
        let inst = *m.defs.get(id as usize)?;
        if inst == NONE {
            return None;
        }
        let c = usize::from(component);
        if inst < m.body {
            return (self.number(id, c)? << 1 == 0).then_some(Zero::ALWAYS);
        }
        let args = m.args(inst);
        Some(match m.insts[inst].0 {
            61 => return self.load(args[2], component),
            // The bits stay as they are.
            124 if m.width(args[1]) != m.width(args[2]) => return None,
            124 | 127 => self.of(args[2], c),
            129 | 131 => self.of(args[2], c).both(self.of(args[3], c)),
            133 | 199 => self.of(args[2], c).either(self.of(args[3], c)),
            142 => self.of(args[2], c).either(self.of(args[3], 0)),
            148 => (0..m.width(args[2])).fold(Zero::ALWAYS, |all, c| {
                all.both(self.of(args[2], c).either(self.of(args[3], c)))
            }),
            169 => self.of(args[3], c).both(self.of(args[4], c)),
            245 => {
                let pairs = args[2..].as_chunks::<2>().0;
                pairs
                    .iter()
                    .fold(Zero::ALWAYS, |all, pair| all.both(self.of(pair[0], c)))
            }
            12 => match args[3] {
                // Rounding, the magnitude, the sign and a square root.
                1..=4 | 6 | 8..=10 | 31 => self.of(args[4], c),
                37 | 79 => self.bounded(args, c, |bound| bound >= 0.0),
                40 | 80 => self.bounded(args, c, |bound| bound <= 0.0),
                43 | 81 => {
                    let [low, high] = [5, 6].map(|at| self.number(args[at], c).map(f32::from_bits));
                    (low? <= 0.0 && high? >= 0.0).then(|| self.of(args[4], c))?
                }
                46 => {
                    let rest = self.of(args[5], c).either(self.of(args[6], c));
                    self.of(args[4], c).both(rest)
                }
                50 => {
                    let product = self.of(args[4], c).either(self.of(args[5], c));
                    product.both(self.of(args[6], c))
                }
                _ => return None,
            },
            _ => return None,
        })
    }

    // The least or the greatest of two, where a zero may win over the other one.
    fn bounded(&mut self, args: &[u32], c: usize, wins: fn(f32) -> bool) -> Zero {
        let sides = [args[4], args[5]];
        for (one, other) in [(0, 1), (1, 0)] {
            if self
                .number(sides[one], c)
                .map(f32::from_bits)
                .is_some_and(wins)
            {
                return self.of(sides[other], c);
            }
        }
        self.of(sides[0], c).both(self.of(sides[1], c))
    }

    fn load(&mut self, pointer: u32, component: u8) -> Option<Zero> {
        let place = self.t.place(pointer)?;
        if let Some(Operand::Value { binding, word }) = self.t.uniform(&place, component) {
            return Some(Zero(Some(vec![(binding, word)])));
        }
        if place.class != 1
            || !place.path.is_empty()
            || self.t.decoration(place.variable, 11).is_some()
        {
            return None;
        }
        // What is zero in every corner is zero between them.
        let location = self.t.decoration(place.variable, 30)?;
        let (vertex, outputs) = &mut **self.vertex.as_mut()?;
        Some(vertex.of(*outputs.get(&location)?, component.into()))
    }

    // The value that each location gets, where there is one store of all of it.
    fn outputs(&self) -> HashMap<u32, u32> {
        let m = self.t.s.m;
        let mut found: HashMap<u32, Option<u32>> = HashMap::new();
        for i in (m.body..m.insts.len()).filter(|&i| m.insts[i].0 == 62) {
            let (pointer, value) = (m.args(i)[0], m.args(i)[1]);
            let Some(place) = self.t.place(pointer).filter(|place| place.class == 3) else {
                continue;
            };
            let Some(location) = self.t.decoration(place.variable, 30) else {
                continue;
            };
            let whole = place.path.is_empty()
                && m.blocks[m.home[i]].parent == NONE
                // The second color of a blend that takes two.
                && self.t.decoration(place.variable, 32).unwrap_or(0) == 0
                && self.t.decoration(place.variable, 31).unwrap_or(0) == 0;
            found
                .entry(location)
                .and_modify(|value| *value = None)
                .or_insert(whole.then_some(value));
        }
        found
            .into_iter()
            .filter_map(|(at, value)| Some((at, value?)))
            .collect()
    }
}

pub(in super::super::super::super) fn faded(vertex: &[u32], pixel: &[u32]) -> Vec<Faded> {
    let (Some(v), Some(p)) = (Module::parse(vertex), Module::parse(pixel)) else {
        return Vec::new();
    };
    if (flags(&v) | flags(&p)) & STORE != 0 {
        return Vec::new();
    }
    let (v, p) = (Side::new(&v), Side::new(&p));
    let first = Follower::new(&v, None);
    let given = first.outputs();
    let mut second = Follower::new(&p, Some((first, given)));
    let mut outputs: Vec<_> = second.outputs().into_iter().collect();
    outputs.sort_unstable();
    let mut all: Vec<Faded> = Vec::new();
    for (output, value) in outputs {
        let from = all.len();
        for c in 0..p.m.width(value).min(4) {
            let constants = match second.of(value, c).0 {
                None => vec![(ALWAYS, 0)],
                Some(constants) => constants,
            };
            for (binding, word) in constants {
                let known = all[from..]
                    .iter_mut()
                    .find(|f| (f.binding, f.word) == (binding, word));
                match known {
                    Some(f) => f.components |= 1 << c,
                    None => all.push(Faded {
                        output,
                        components: 1 << c,
                        binding,
                        word,
                    }),
                }
            }
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::super::super::tests::{
        COLOR, FLOAT, HALF, INPUT, ONE, VECTOR, ZERO, walk, with_constants,
    };
    use super::*;

    const NOTHING: u32 = 115; // As a number.
    const RESULT: u32 = 60;

    // What `code` makes of the input, in 21, and of a row of constants, in 31.
    fn shader(code: &[(u32, &[u32])]) -> Vec<u32> {
        let mut body: Vec<(u32, &[u32])> = vec![
            (248, &[20]),
            (61, &[VECTOR, 21, INPUT]),
            (65, &[114, 30, 113, ZERO, ONE]),
            (61, &[VECTOR, 31, 30]),
        ];
        body.extend(code);
        body.extend([(62, &[COLOR, RESULT][..]), (253, &[])]);
        with_constants(&body)
    }

    // The components that each word of the row leaves at zero, in both shaders.
    fn found(vertex: &[(u32, &[u32])], pixel: &[(u32, &[u32])]) -> Vec<(u32, u32)> {
        let all = faded(&shader(vertex), &shader(pixel));
        assert!(all.iter().all(|f| f.output == 0));
        assert!(
            all.iter()
                .all(|f| f.binding == 7 || (f.binding, f.word) == (ALWAYS, 0))
        );
        let word = |f: &Faded| {
            if f.binding == ALWAYS {
                ALWAYS
            } else {
                f.word - 4
            }
        };
        all.iter().map(|f| (word(f), f.components)).collect()
    }

    const EACH: [(u32, u32); 4] = [(0, 1), (1, 2), (2, 4), (3, 8)];
    const COPY: (u32, &[u32]) = (83, &[VECTOR, RESULT, 21]);
    const PRODUCT: (u32, &[u32]) = (133, &[VECTOR, 50, 21, 31]);

    #[test]
    fn follows_a_zero_to_the_color() {
        let pixel = |code: &[(u32, &[u32])]| found(&[COPY], code);
        assert_eq!(pixel(&[COPY]), []);
        assert_eq!(pixel(&[(133, &[VECTOR, RESULT, 21, 31])]), EACH);
        // Its opacity scales all of it.
        let opacity = (81, &[FLOAT, 40, 31, 3][..]);
        assert_eq!(
            pixel(&[opacity, (142, &[VECTOR, RESULT, 21, 40])]),
            [(3, 15)]
        );
        // Either of two.
        let twice = pixel(&[opacity, PRODUCT, (142, &[VECTOR, RESULT, 50, 40])]);
        assert_eq!(twice, [(0, 1), (3, 15), (1, 2), (2, 4)]);
    }

    #[test]
    fn a_sum_needs_both_sides() {
        let pixel = |code: &[(u32, &[u32])]| found(&[COPY], code);
        assert_eq!(pixel(&[PRODUCT, (129, &[VECTOR, RESULT, 50, 21])]), []);
        assert_eq!(pixel(&[PRODUCT, (129, &[VECTOR, RESULT, 50, 31])]), EACH);
        assert_eq!(pixel(&[PRODUCT, (131, &[VECTOR, RESULT, 31, 50])]), EACH);
        // One that the shader has at zero anyway.
        let half = (80, &[VECTOR, 51, NOTHING, NOTHING, HALF, NOTHING][..]);
        assert_eq!(
            pixel(&[PRODUCT, half, (129, &[VECTOR, RESULT, 50, 51])]),
            [(0, 1), (1, 2), (3, 8)]
        );
    }

    #[test]
    fn a_limit_lets_a_zero_through_or_not() {
        let limits = (80, &[VECTOR, 51, NOTHING, HALF, NOTHING, HALF][..]);
        let limited = |kind: u32, from: u32| {
            found(
                &[COPY],
                &[PRODUCT, limits, (12, &[VECTOR, RESULT, 9, kind, from, 51])],
            )
        };
        assert_eq!(limited(37, 50), EACH);
        assert_eq!(limited(40, 50), [(0, 1), (2, 4)]);
        assert_eq!(limited(40, 21), []);
        let clamped = |low, high| {
            let bounds = (80, &[VECTOR, 51, low, low, low, low][..]);
            let other = (80, &[VECTOR, 52, high, high, high, high][..]);
            found(
                &[COPY],
                &[
                    PRODUCT,
                    bounds,
                    other,
                    (12, &[VECTOR, RESULT, 9, 43, 50, 51, 52]),
                ],
            )
        };
        assert_eq!(clamped(NOTHING, HALF), EACH);
        assert_eq!(clamped(HALF, HALF), []);
    }

    #[test]
    fn goes_on_in_the_vertex_shader() {
        let scaled = (133, &[VECTOR, RESULT, 21, 31][..]);
        assert_eq!(found(&[scaled], &[COPY]), EACH);
        assert_eq!(found(&[scaled], &[(129, &[VECTOR, RESULT, 21, 31])]), EACH);
        let zero = (80, &[VECTOR, RESULT, NOTHING, HALF, HALF, NOTHING][..]);
        assert_eq!(found(&[zero], &[COPY]), [(ALWAYS, 0b1001)]);
    }

    #[test]
    fn a_loop_or_a_store_ends_it() {
        let plain = shader(&[COPY]);
        assert_eq!(faded(&plain, &walk()), []);
        let scaled = [(133, &[VECTOR, RESULT, 21, 31][..]), (99, &[21, 21, 21])];
        assert_eq!(faded(&plain, &shader(&scaled[..1])).len(), 4);
        assert_eq!(faded(&plain, &shader(&scaled)), []);
        assert_eq!(faded(&shader(&scaled), &shader(&scaled[..1])), []);
    }
}
