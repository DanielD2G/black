// What decides which pixels a D3D11 draw covers and how deep they are: its
// position and its discards, as expressions over what is bound. Two draws with
// the same recipe, the same vertices and the same values in it cover the same
// pixels, however different the rest of their shaders is.
//
// Its arithmetic is also marked in both shaders, so that no driver rounds it in
// one way here and in another there.
//
// Registers do not matter, only what they hold. So an operand is named by the
// order in which the expression first asks for it, and the recipe lists where
// each program keeps it.
//
// Engines put several ways to do one thing in a shader and choose with a
// constant that is zero or not. A program then has a recipe for each choice, and
// what it does not choose is no part of it.

#[path = "faded.rs"]
pub(in super::super::super) mod faded;

use super::{
    DISCARD, Form, Lane, Module, NONE, Slicer, UNKNOWN, flags, plain_kill, products, put, study,
};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in super::super::super) enum Operand {
    Value { binding: u32, word: u32 }, // Four bytes of a constant buffer.
    Whole { binding: u32 },            // A constant buffer read at a computed place.
    Object { binding: u32 },           // A texture, a sampler or a structured buffer.
    Attribute { location: u32 },
}

impl Operand {
    // For native/seed11.h.
    fn packed(self) -> [u32; 3] {
        match self {
            Operand::Value { binding, word } => [1, binding, word],
            Operand::Whole { binding } => [2, binding, 0],
            Operand::Object { binding } => [3, binding, 0],
            Operand::Attribute { location } => [4, location, 0],
        }
    }
}

pub(in super::super::super) struct Recipe {
    pub hash: u64,
    pub given: Vec<(Operand, bool)>, // It only holds with these at zero, or not.
    pub operands: Vec<Operand>,
}

impl Recipe {
    // The choices come first, as kinds 5 for zero and 6 for the rest.
    pub(in super::super::super) fn packed(&self) -> Vec<[u32; 3]> {
        let given = self.given.iter().map(|&(operand, zero)| {
            let [_, binding, word] = operand.packed();
            [if zero { 5 } else { 6 }, binding, word]
        });
        given
            .chain(self.operands.iter().map(|o| o.packed()))
            .collect()
    }
}

pub(in super::super::super) struct Recipes {
    pub all: Vec<Recipe>,
    // The shaders with the marks.
    pub vertex: Vec<u32>,
    pub pixel: Vec<u32>,
}

const NESTED: u32 = 400;
// Most of these constants are zero, so the recipes with fewer others come first.
const CHOICES: usize = 8;
const RECIPES: usize = 32;

// The kinds of expression.
const OPERAND: u32 = 1;
const BUILTIN: u32 = 2;
const PART: u32 = 3; // One component of a vertex attribute.
const VARYING: u32 = 4;
const PLACED: u32 = 5; // A constant or an element at a computed place.
const TRUTH: u32 = 6;
const NUMBER: u32 = 7;
const TABLE: u32 = 8;
const COMPUTED: u32 = 9;
const NAME: u32 = 10; // Something within a loop.
const WOVEN: u32 = 11;
const DISCARDS: u32 = 12;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Part {
    Word(u32),
    Expr(u32),
}
use Part::{Expr, Word};

// Every expression once, so that equal ones have the same number.
#[derive(Default)]
struct Pool {
    all: Vec<(u32, Vec<Part>)>,
    known: HashMap<(u32, Vec<Part>), u32>,
    given: Vec<(Operand, bool)>,
}

impl Pool {
    fn add(&mut self, kind: u32, parts: Vec<Part>) -> u32 {
        let next = self.all.len() as u32;
        let key = (kind, parts);
        if let Some(&known) = self.known.get(&key) {
            return known;
        }
        self.all.push(key.clone());
        self.known.insert(key, next);
        next
    }

    fn number(&mut self, bits: u32) -> u32 {
        self.add(NUMBER, vec![Word(bits)])
    }

    fn truth(&mut self, value: bool) -> u32 {
        self.add(TRUTH, vec![Word(value.into())])
    }

    fn operand(&mut self, operand: Operand) -> u32 {
        self.add(OPERAND, operand.packed().map(Word).to_vec())
    }

    fn single(&self, kind: u32, id: u32) -> Option<u32> {
        match &self.all[id as usize] {
            (own, parts) if *own == kind => match parts[..] {
                [Word(bits)] => Some(bits),
                _ => None,
            },
            _ => None,
        }
    }

    fn bits(&self, id: u32) -> Option<u32> {
        self.single(NUMBER, id)
    }

    // The condition behind one of the masks that D3D shaders compare with.
    fn mask(&self, id: u32) -> Option<u32> {
        let (kind, parts) = &self.all[id as usize];
        match parts[..] {
            [Word(169), Expr(test), Expr(yes), Expr(no)]
                if *kind == COMPUTED && self.bits(yes) == Some(!0) && self.bits(no) == Some(0) =>
            {
                Some(test)
            }
            _ => None,
        }
    }

    // Whether this constant is zero in the recipe under way.
    fn zero(&mut self, operand: Operand) -> Option<bool> {
        if let Some(&(_, zero)) = self.given.iter().find(|(o, _)| *o == operand) {
            return Some(zero);
        }
        if self.given.len() == CHOICES {
            return None;
        }
        self.given.push((operand, true));
        Some(true)
    }

    fn hash(&self, id: u32, known: &mut HashMap<u32, u64>, operands: &mut Vec<Operand>) -> u64 {
        if let Some(&hash) = known.get(&id) {
            return hash;
        }
        let (kind, parts) = &self.all[id as usize];
        let hash = match (*kind, &parts[..]) {
            (OPERAND, &[Word(kind), Word(at), Word(word)]) => {
                let place = operands.len() as u64;
                operands.push(match kind {
                    1 => Operand::Value { binding: at, word },
                    2 => Operand::Whole { binding: at },
                    3 => Operand::Object { binding: at },
                    _ => Operand::Attribute { location: at },
                });
                mix(mix(OPERAND.into(), kind.into()), place)
            }
            _ => parts.iter().fold(mix(0x51ab, (*kind).into()), |h, part| {
                let (tag, word) = match *part {
                    Word(word) => (1, word.into()),
                    Expr(id) => (2, self.hash(id, known, operands)),
                };
                mix(mix(h, tag), word)
            }),
        };
        known.insert(id, hash);
        hash
    }
}

fn mix(hash: u64, word: u64) -> u64 {
    let x = (hash ^ word).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x ^ x >> 29
}

fn slicer<'a>(m: &'a Module<'a>, source: &[[Lane; 4]]) -> Slicer<'a> {
    Slicer {
        source: source.to_vec(),
        live: vec![0; m.defs.len()],
        work: Vec::new(),
        kept: vec![false; m.constructs.len()],
        first_kill: NONE,
        refused: 0,
        m,
    }
}

struct Tracer<'a> {
    s: Slicer<'a>,
    decorations: &'a HashMap<(u32, u32), u32>,
    known: HashMap<Lane, u32>,
    woven: HashSet<u32>, // Everything within the parts that weave() took whole.
    depth: u32,
    pool: Pool,
    // For a pixel shader, the one before it and what it leaves in each location.
    vertex: Option<Box<(Tracer<'a>, HashMap<u32, u32>)>>,
}

// A variable and the constant or computed places within it.
struct Place<'a> {
    variable: u32,
    class: u32,
    path: &'a [u32],
}

impl<'a> Tracer<'a> {
    fn new(
        m: &'a Module<'a>,
        source: &[[Lane; 4]],
        decorations: &'a HashMap<(u32, u32), u32>,
    ) -> Self {
        Self {
            s: slicer(m, source),
            decorations,
            known: HashMap::new(),
            woven: HashSet::new(),
            depth: 0,
            pool: Pool::default(),
            vertex: None,
        }
    }

    // The two shaders share their expressions.
    fn varying(&mut self, location: u32, component: u8) -> Option<u32> {
        let (vertex, outputs) = &mut **self.vertex.as_mut()?;
        let value = *outputs.get(&location)?;
        std::mem::swap(&mut vertex.pool, &mut self.pool);
        let found = vertex.value(value, component.into());
        std::mem::swap(&mut vertex.pool, &mut self.pool);
        found
    }

    fn decoration(&self, id: u32, kind: u32) -> Option<u32> {
        self.decorations.get(&(id, kind)).copied()
    }

    fn place(&self, pointer: u32) -> Option<Place<'a>> {
        let m = self.s.m;
        let inst = *m.defs.get(pointer as usize)?;
        let args = (inst != NONE).then(|| m.args(inst))?;
        match m.insts[inst].0 {
            59 => Some(Place {
                variable: pointer,
                class: args[2],
                path: &[],
            }),
            65 => {
                let base = m.args(*m.defs.get(args[2] as usize)?);
                (m.insts[m.defs[args[2] as usize]].0 == 59).then_some(Place {
                    variable: args[2],
                    class: base[2],
                    path: &args[3..],
                })
            }
            _ => None,
        }
    }

    fn constant(&self, id: u32) -> Option<u32> {
        let m = self.s.m;
        let inst = *m.defs.get(id as usize)?;
        (inst < m.body && m.insts[inst].0 == 43).then(|| m.args(inst)[2])
    }

    // Four bytes at a fixed place of a constant buffer.
    fn uniform(&self, place: &Place, component: u8) -> Option<Operand> {
        let &[first, at] = place.path else {
            return None;
        };
        if place.class != 2 || self.constant(first)? != 0 {
            return None;
        }
        Some(Operand::Value {
            binding: self.decoration(place.variable, 33)?,
            word: self.constant(at)?.checked_mul(4)? + u32::from(component),
        })
    }

    // What a constant holds, down to its numbers.
    fn table(&mut self, id: u32) -> Option<u32> {
        let m = self.s.m;
        let inst = *m.defs.get(id as usize)?;
        if inst >= m.body {
            return None;
        }
        let args = m.args(inst);
        match m.insts[inst].0 {
            43 if args.len() == 3 => Some(self.pool.number(args[2])),
            44 => {
                let parts: Option<Vec<_>> = args[2..]
                    .iter()
                    .map(|&id| self.table(id).map(Expr))
                    .collect();
                Some(self.pool.add(TABLE, parts?))
            }
            _ => None,
        }
    }

    // `index` gives the expression of a place that is computed.
    fn load(
        &mut self,
        pointer: u32,
        component: u8,
        index: &dyn Fn(&mut Self, u32) -> Option<u32>,
    ) -> Option<u32> {
        let place = self.place(pointer)?;
        let binding = self.decoration(place.variable, 33);
        let own = Word(component.into());
        match place.class {
            1 if place.path.is_empty() => {
                if let Some(builtin) = self.decoration(place.variable, 11) {
                    return Some(self.pool.add(BUILTIN, vec![Word(builtin), own]));
                }
                let location = self.decoration(place.variable, 30)?;
                if self.vertex.is_none() {
                    let base = self.pool.operand(Operand::Attribute { location });
                    return Some(self.pool.add(PART, vec![Expr(base), own]));
                }
                let from = self.varying(location, component)?;
                // Flat, NoPerspective, Centroid and Sample.
                let way = [14, 13, 16, 17]
                    .map(|k| Word(self.decoration(place.variable, k).is_some().into()));
                Some(self.pool.add(VARYING, [&[Expr(from)], &way[..]].concat()))
            }
            0 if place.path.is_empty() => {
                Some(self.pool.operand(Operand::Object { binding: binding? }))
            }
            2 => {
                if let Some(value) = self.uniform(&place, component) {
                    return Some(self.pool.operand(value));
                }
                let &[first, at] = place.path else {
                    return None;
                };
                if self.constant(first)? != 0 || self.constant(at).is_some() {
                    return None;
                }
                let at = index(self, at)?;
                let base = self.pool.operand(Operand::Whole { binding: binding? });
                Some(self.pool.add(PLACED, vec![Expr(base), Expr(at), own]))
            }
            // A table of constants that the shader carries and never writes.
            6 if !self.s.stored(place.variable) => {
                let m = self.s.m;
                let first = *m.args(m.defs[place.variable as usize]).get(3)?;
                let mut parts = vec![Expr(self.table(first)?), own];
                for &at in place.path {
                    parts.push(Expr(index(self, at)?));
                }
                Some(self.pool.add(PLACED, parts))
            }
            12 => {
                let base = self.pool.operand(Operand::Object { binding: binding? });
                let mut parts = vec![Expr(base), own];
                for &at in place.path {
                    parts.push(Expr(index(self, at)?));
                }
                Some(self.pool.add(PLACED, parts))
            }
            _ => None,
        }
    }

    fn value(&mut self, id: u32, component: usize) -> Option<u32> {
        let lane = self.s.from(id, component);
        if lane == UNKNOWN {
            return None;
        }
        if let Some(&known) = self.known.get(&lane) {
            return Some(known);
        }
        if self.depth == NESTED {
            return None;
        }
        self.depth += 1;
        let found = self.compute(lane);
        self.depth -= 1;
        self.known.insert(lane, found?);
        found
    }

    fn compute(&mut self, (id, component): Lane) -> Option<u32> {
        let m = self.s.m;
        let inst = *m.defs.get(id as usize)?;
        if inst == NONE {
            return None;
        }
        let (op, args) = (m.insts[inst].0, m.args(inst));
        if inst < m.body {
            return match op {
                41 | 42 => Some(self.pool.truth(op == 41)),
                43 if args.len() == 3 => Some(self.pool.number(args[2])),
                46 => Some(self.pool.number(0)),
                _ => None,
            };
        }
        let form = self.s.form(inst);
        if op == 61 {
            return self.load(args[2], component, &|t, id| t.value(id, 0));
        }
        let mut parts = vec![Word(op)];
        match form {
            Form::Each => {
                if let Some(short) = self.shortened(op, args, component.into()) {
                    return short;
                }
                if op == 12 {
                    parts.push(Word(args[3]));
                }
                for at in self.s.operands(inst) {
                    parts.push(Expr(self.value(args[at], component.into())?));
                }
            }
            Form::Whole => {
                parts.push(Word(component.into()));
                let values: Vec<_> = self.s.operands(inst).collect();
                for (at, &arg) in args.iter().enumerate().skip(2) {
                    if !values.contains(&at) {
                        parts.push(Word(arg));
                        continue;
                    }
                    for c in 0..m.width(arg).max(1) {
                        parts.push(Expr(self.value(arg, c)?));
                    }
                }
            }
            Form::Phi => {
                let settled = self.settled(inst, component.into());
                return settled.or_else(|| self.weave((id, component)));
            }
            Form::Refused => return None,
        }
        Some(self.pool.add(COMPUTED, parts))
    }

    // A comparison of a constant with zero is a choice. The rest are the exact
    // operations on bits through which a D3D shader uses it. None when it is
    // none of this, and otherwise what computing it gives.
    fn shortened(&mut self, op: u32, args: &[u32], c: usize) -> Option<Option<u32>> {
        match op {
            124 => Some(self.value(args[2], c)),
            // Equal, and its opposite, which a NaN passes as well.
            180 | 183 => {
                let (a, b) = (args[2], args[3]);
                let operand = match (self.choice(a, c), self.choice(b, c)) {
                    (Some(value), None) if self.nothing(b, c) => value,
                    (None, Some(value)) if self.nothing(a, c) => value,
                    _ => return None,
                };
                let zero = self.pool.zero(operand)?;
                Some(Some(self.pool.truth(zero == (op == 180))))
            }
            169 => {
                let test = self.value(args[2], c)?;
                let taken = self.pool.single(TRUTH, test)?;
                Some(self.value(args[if taken != 0 { 3 } else { 4 }], c))
            }
            170 | 171 => {
                let (a, b) = (self.value(args[2], c)?, self.value(args[3], c)?);
                let (x, y) = (self.pool.bits(a), self.pool.bits(b));
                if let (Some(x), Some(y)) = (x, y) {
                    return Some(Some(self.pool.truth((x == y) == (op == 170))));
                }
                let test = match (x, y) {
                    (Some(0), _) => self.pool.mask(b)?,
                    (_, Some(0)) => self.pool.mask(a)?,
                    _ => return None,
                };
                (op == 171).then_some(Some(test))
            }
            197 | 199 => {
                // One side can settle it, even if the other is not followed.
                let sides = [self.value(args[2], c), self.value(args[3], c)];
                let bits = sides.map(|side| side.and_then(|id| self.pool.bits(id)));
                let (settles, passes) = if op == 199 { (0, !0) } else { (!0, 0) };
                if bits.contains(&Some(settles)) {
                    return Some(Some(self.pool.number(settles)));
                }
                let at = bits.iter().position(|&bits| bits == Some(passes))?;
                Some(sides[1 - at])
            }
            200 => {
                let of = self.value(args[2], c)?;
                let bits = self.pool.bits(of)?;
                Some(Some(self.pool.number(!bits)))
            }
            _ => None,
        }
    }

    // A constant that the program sets, before anything computes with it.
    fn choice(&self, id: u32, component: usize) -> Option<Operand> {
        let m = self.s.m;
        let (id, component) = self.s.from(id, component);
        let inst = *m.defs.get(id as usize)?;
        if inst == NONE || inst < m.body || m.insts[inst].0 != 61 {
            return None;
        }
        self.uniform(&self.place(m.args(inst)[2])?, component)
    }

    // A zero of either sign.
    fn nothing(&mut self, id: u32, component: usize) -> bool {
        let value = self.value(id, component);
        value
            .and_then(|id| self.pool.bits(id))
            .is_some_and(|bits| bits << 1 == 0)
    }

    // A branch on a constant leaves what the side taken gives.
    fn settled(&mut self, phi: usize, component: usize) -> Option<u32> {
        let m = self.s.m;
        let merge = m.home[phi];
        let c = m.constructs.iter().find(|c| c.merge == merge)?;
        let branch = m.blocks[c.head].end - 1;
        if c.next != NONE || m.insts[branch].0 != 250 {
            return None;
        }
        let test = self.value(m.args(branch)[0], 0)?;
        let taken = self.pool.single(TRUTH, test)?;
        let first = m.block(m.args(branch)[if taken != 0 { 1 } else { 2 }])?;
        let mut side = if first == merge {
            vec![c.head]
        } else {
            vec![first]
        };
        let mut at = 0;
        while first != merge && at < side.len() {
            for next in m.targets(side[at]).filter_map(|label| m.block(label)) {
                if next != merge && !side.contains(&next) {
                    side.push(next);
                }
            }
            at += 1;
        }
        let pairs = m.args(phi)[2..].as_chunks::<2>().0;
        let mut ways = pairs
            .iter()
            .filter(|pair| m.block(pair[1]).is_some_and(|b| side.contains(&b)));
        let way = ways.next()?;
        ways.next()
            .is_none()
            .then(|| self.value(way[0], component))?
    }

    // What a loop or a branch leaves is no expression. It is named by all the
    // instructions that it needs, in their order, with the branches around them.
    fn weave(&mut self, lane: Lane) -> Option<u32> {
        let m = self.s.m;
        let mut s = slicer(m, &self.s.source);
        s.need(lane.0, lane.1.into());
        s.run();
        if s.refused != 0 {
            return None;
        }
        // Names come first because a loop reads values that follow it.
        let mut names = HashMap::new();
        for i in m.body..m.insts.len() {
            if let Some(&id) = m.args(i).get(1)
                && m.defs.get(id as usize) == Some(&i)
                && s.live[id as usize] != 0
            {
                names.insert(id, names.len() as u32);
            }
        }
        let mut labels = vec![u32::MAX; m.blocks.len()];
        for (at, b) in (0..m.blocks.len()).filter(|&b| !s.removed(b)).enumerate() {
            labels[b] = at as u32;
        }
        let label = |id: u32| m.block(id).map(|b| Word(labels[b]));
        let value = |t: &mut Self, id: u32, component: usize| {
            let (id, component) = s.from(id, component);
            match names.get(&id) {
                Some(&name) => Some(t.pool.add(NAME, vec![Word(name), Word(component.into())])),
                None if m.defs[id as usize] < m.body => t.compute((id, component)),
                None => None,
            }
        };
        let mut parts = Vec::new();
        for (b, block) in m.blocks.iter().enumerate() {
            if labels[b] == u32::MAX {
                continue;
            }
            parts.extend([Word(248), Word(labels[b])]);
            for i in block.first + 1..block.end {
                let (op, args) = (m.insts[i].0, m.args(i));
                match op {
                    // Nothing in this one matters, only where it ends.
                    246 | 247 if !s.kept[block.construct] => {
                        parts.extend([Word(0), label(args[0])?]);
                        break;
                    }
                    246 => parts.extend([Word(op), label(args[0])?, label(args[1])?]),
                    247 | 249 => parts.extend([Word(op), label(args[0])?]),
                    250 => {
                        let test = Expr(value(self, args[0], 0)?);
                        parts.extend([Word(op), test, label(args[1])?, label(args[2])?]);
                    }
                    251 => {
                        let test = Expr(value(self, args[0], 0)?);
                        parts.extend([Word(op), test, label(args[1])?]);
                        for pair in args[2..].as_chunks::<2>().0 {
                            parts.extend([Word(pair[0]), label(pair[1])?]);
                        }
                    }
                    252 | 253 | 255 => parts.push(Word(op)),
                    _ => {}
                }
                let Some(&id) = args.get(1).filter(|id| names.contains_key(id)) else {
                    continue;
                };
                // The load that uses an address tells what is in it.
                if m.defs[id as usize] != i || op == 65 {
                    continue;
                }
                self.woven.insert(id);
                let live = s.live[id as usize];
                parts.extend([Word(op), Word(live.into())]);
                let form = s.form(i);
                if form == Form::Whole && op != 61 {
                    let values: Vec<_> = s.operands(i).collect();
                    for (at, &arg) in args.iter().enumerate().skip(2) {
                        if !values.contains(&at) {
                            parts.push(Word(arg));
                            continue;
                        }
                        for c in 0..m.width(arg).max(1) {
                            parts.push(Expr(value(self, arg, c)?));
                        }
                    }
                    continue;
                }
                if op == 12 {
                    parts.push(Word(args[3]));
                }
                for c in (0..4u8).filter(|c| live & 1 << c != 0) {
                    match form {
                        Form::Whole => {
                            let read = self.load(args[2], c, &|t, id| value(t, id, 0))?;
                            parts.push(Expr(read));
                        }
                        Form::Phi => {
                            for pair in args[2..].as_chunks::<2>().0 {
                                let from = Expr(value(self, pair[0], c.into())?);
                                parts.extend([from, label(pair[1])?]);
                            }
                        }
                        _ => {
                            for at in s.operands(i) {
                                parts.push(Expr(value(self, args[at], c.into())?));
                            }
                        }
                    }
                }
            }
        }
        parts.push(Expr(value(self, lane.0, lane.1.into())?));
        Some(self.pool.add(WOVEN, parts))
    }
}

// Which value each output of a vertex shader gets. The position has no location.
fn outputs(t: &Tracer) -> Option<(u32, HashMap<u32, u32>)> {
    let m = t.s.m;
    let mut position = None;
    let mut rest = HashMap::new();
    for i in (m.body..m.insts.len()).filter(|&i| m.insts[i].0 == 62) {
        let (pointer, value) = (m.args(i)[0], m.args(i)[1]);
        let place = t.place(pointer)?;
        // One store of the whole output, always reached.
        if place.class != 3 || !place.path.is_empty() || m.blocks[m.home[i]].parent != NONE {
            return None;
        }
        let before = match t.decoration(pointer, 11) {
            Some(0) => position.replace(value),
            Some(_) => return None, // Clip distances and layers.
            None => rest.insert(t.decoration(pointer, 30)?, value),
        };
        if before.is_some() {
            return None;
        }
    }
    Some((position?, rest))
}

// Forbids to contract the arithmetic that was followed.
fn exact(m: &Module, followed: &HashSet<u32>) -> Vec<u32> {
    let marked = |id: u32| (0..m.body).any(|i| m.insts[i].0 == 71 && *m.args(i) == [id, 42]);
    let mut marks = Vec::new();
    for id in products(&m.words[m.insts[m.body].1..]) {
        if followed.contains(&id) && !marked(id) {
            put(&mut marks, 71, &[id, 42]);
        }
    }
    let mut words = m.words.to_vec();
    if let Some(at) = (0..m.body).find(|&i| matches!(m.insts[i].0, 19..=39)) {
        let at = m.insts[at].1;
        words.splice(at..at, marks);
    }
    words
}

// A shader, where its values come from, and what the recipes went through.
struct Side<'a> {
    m: &'a Module<'a>,
    source: Vec<[Lane; 4]>,
    decorations: HashMap<(u32, u32), u32>,
}

impl<'a> Side<'a> {
    fn new(m: &'a Module<'a>) -> Self {
        Self {
            m,
            source: Slicer::copies(m),
            decorations: (0..m.body)
                .filter(|&i| m.insts[i].0 == 71)
                .map(|i| m.args(i))
                .map(|args| ((args[0], args[1]), args.get(2).copied().unwrap_or(1)))
                .collect(),
        }
    }
}

// The recipe for some choices. It adds to `given` those that it had to make.
fn follow(
    v: &Side,
    p: &Side,
    kills: &[usize],
    given: &mut Vec<(Operand, bool)>,
    seen: &mut [HashSet<u32>; 2],
) -> Option<Recipe> {
    let mut first = Tracer::new(v.m, &v.source, &v.decorations);
    let mut second = Tracer::new(p.m, &p.source, &p.decorations);
    first.pool.given = std::mem::take(given);
    let start = outputs(&first).and_then(|(position, rest)| {
        let at: Option<Vec<_>> = (0..4).map(|c| first.value(position, c).map(Expr)).collect();
        Some((at?, rest))
    });
    second.pool = std::mem::take(&mut first.pool);
    let (mut parts, rest) = start.unwrap_or_default();
    let mut whole = !parts.is_empty();
    second.vertex = Some(Box::new((first, rest)));
    for &kill in kills {
        if !whole {
            break;
        }
        let test = plain_kill(p.m, kill)
            .and_then(|k| Some((second.value(p.m.args(k.branch)[0], 0)?, k.on)));
        match test {
            None => whole = false,
            // It never discards.
            Some((test, on)) if second.pool.single(TRUTH, test) == Some((!on).into()) => {}
            Some((test, on)) => parts.extend([Expr(test), Word(on.into())]),
        }
    }
    *given = second.pool.given.clone();
    if !whole {
        return None;
    }
    let all = second.pool.add(DISCARDS, parts);
    let mut operands = Vec::new();
    let hash = second.pool.hash(all, &mut HashMap::new(), &mut operands);
    let (first, _) = *second.vertex.take()?;
    for (seen, t) in seen.iter_mut().zip([&first, &second]) {
        seen.extend(t.known.keys().map(|lane| lane.0));
        seen.extend(&t.woven);
    }
    Some(Recipe {
        hash,
        given: given.clone(),
        operands,
    })
}

/// None when something in it is not followed, whatever the choices.
pub(in super::super::super) fn recipes(vertex: &[u32], pixel: &[u32]) -> Option<Recipes> {
    let (v, p) = (Module::parse(vertex)?, Module::parse(pixel)?);
    let kills: Vec<_> = (p.body..p.insts.len())
        .filter(|&i| p.insts[i].0 == 252)
        .collect();
    if !kills.is_empty() && study(pixel).flags != DISCARD || flags(&p) & !DISCARD != 0 {
        return None;
    }
    let (v, p) = (Side::new(&v), Side::new(&p));
    let mut seen = [HashSet::new(), HashSet::new()];
    let mut all = Vec::new();
    let mut open = VecDeque::from([Vec::new()]);
    for _ in 0..RECIPES {
        let Some(mut given) = open.pop_front() else {
            break;
        };
        let settled = given.len();
        all.extend(follow(&v, &p, &kills, &mut given, &mut seen));
        // Each choice that it made can also go the other way.
        for at in settled..given.len() {
            let mut other = given[..=at].to_vec();
            other[at].1 = false;
            open.push_back(other);
        }
    }
    (!all.is_empty()).then(|| Recipes {
        all,
        vertex: exact(v.m, &seen[0]),
        pixel: exact(p.m, &seen[1]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(path: &std::path::Path) -> Vec<u32> {
        let bytes = std::fs::read(path).unwrap();
        let (words, _) = bytes.as_chunks::<4>();
        words.iter().map(|&w| u32::from_le_bytes(w)).collect()
    }

    #[test]
    fn marks_what_decides_the_pixel() {
        let (vertex, pixel) = super::super::tests::pair();
        let r = recipes(&vertex, &pixel).unwrap();
        assert_eq!(
            r.all[0].operands.first(),
            Some(&Operand::Attribute { location: 0 })
        );
        assert!(r.vertex.len() > vertex.len() && r.pixel.len() > pixel.len());
        // Marking twice changes nothing.
        let again = recipes(&r.vertex, &r.pixel).unwrap();
        assert_eq!(again.all[0].hash, r.all[0].hash);
        assert_eq!(again.all[0].operands, r.all[0].operands);
        assert_eq!((again.vertex, again.pixel), (r.vertex, r.pixel));
    }

    // The hash with `new` in the place of `old`, once, in the pixel shader.
    fn changed(pixel: &[u32], old: &[u32], new: &[u32]) -> u64 {
        let mut pixel = pixel.to_vec();
        if !old.is_empty() {
            let at = pixel.windows(old.len()).position(|w| w == old).unwrap();
            pixel[at..at + old.len()].copy_from_slice(new);
        }
        let (vertex, _) = super::super::tests::pair();
        recipes(&vertex, &pixel).unwrap().all[0].hash
    }

    #[test]
    fn a_table_counts_by_what_it_holds() {
        let pixel = super::super::tests::table();
        let usual = changed(&pixel, &[], &[]);
        assert_eq!(usual, changed(&pixel, &[], &[]));
        // One of its numbers, and the place that is read.
        assert_ne!(usual, changed(&pixel, &[0x3e80_0000], &[0x3e80_0001]));
        assert_ne!(usual, changed(&pixel, &[21, 1], &[21, 0]));
    }

    // By whether the constant is zero.
    fn chosen(way: u32) -> [u64; 2] {
        let (vertex, _) = super::super::tests::pair();
        let found = recipes(&vertex, &super::super::tests::choice(way)).unwrap();
        let place = Operand::Value {
            binding: 7,
            word: 6,
        };
        [true, false].map(|zero| {
            let fits = |r: &&Recipe| r.given.iter().all(|&(o, z)| o == place && z == zero);
            let mut fitting = found.all.iter().filter(fits);
            let hash = fitting.next().unwrap().hash;
            assert!(fitting.next().is_none());
            hash
        })
    }

    #[test]
    fn what_a_constant_does_not_choose_is_no_part_of_it() {
        let [zero, other] = chosen(0);
        assert_eq!(zero, other);
        for way in 1..3 {
            let of = chosen(way);
            assert_eq!(of[0], zero);
            assert_ne!(of[1], zero);
        }
        assert_eq!(chosen(1), chosen(2));
    }

    #[test]
    fn a_table_that_is_written_has_no_recipe() {
        let (vertex, _) = super::super::tests::pair();
        let mut pixel = super::super::tests::table();
        let end = pixel.len() - 2;
        pixel.splice(end..end, [3 << 16 | 62, 105, 21]);
        assert!(recipes(&vertex, &pixel).is_none());
    }

    #[test]
    fn a_loop_counts_by_its_steps() {
        let pixel = super::super::tests::walk();
        let usual = changed(&pixel, &[], &[]);
        // Its sum, its test, the turns it takes and what enters it.
        assert_ne!(usual, changed(&pixel, &[36, 20, 30], &[36, 30, 30]));
        assert_ne!(usual, changed(&pixel, &[5 << 16 | 176], &[5 << 16 | 178]));
        assert_ne!(usual, changed(&pixel, &[15, 4], &[15, 5]));
        assert_ne!(
            usual,
            changed(
                &pixel,
                &[4 << 16 | 250, 37, 39, 38],
                &[4 << 16 | 250, 37, 38, 39]
            )
        );
        // The sum is marked, or two compilers could round it in two ways.
        let (vertex, _) = super::super::tests::pair();
        let marked = recipes(&vertex, &pixel).unwrap().pixel;
        assert!(marked.windows(3).any(|w| w == [3 << 16 | 71, 41, 42]));
    }

    #[test]
    fn the_names_within_a_loop_do_not_count() {
        let pixel = super::super::tests::walk();
        let mut other = pixel.clone();
        let body = Module::parse(&pixel).map(|m| m.insts[m.body].1).unwrap();
        for w in &mut other[body..] {
            *w = match *w {
                36 => 77,
                33 => 78,
                39 => 79,
                w => w,
            };
        }
        assert_ne!(pixel, other);
        assert_eq!(changed(&pixel, &[], &[]), changed(&other, &[], &[]));
    }

    // What faded.rs finds in the same programs.
    #[test]
    #[ignore]
    fn faded_of_a_frame() {
        let folder = std::path::PathBuf::from(std::env::var("BLACK_DUMP11").unwrap());
        for program in 1..2000 {
            let file = |kind| folder.join(format!("{program}.{kind}.spv"));
            if file("vs").exists() && file("ps").exists() {
                let found = faded::faded(&words(&file("vs")), &words(&file("ps")));
                println!("{program} {found:?}");
            }
        }
    }

    // The programs of a frame that BLACK_DUMP11 left, for tools that read it.
    #[test]
    #[ignore]
    fn recipes_of_a_frame() {
        let folder = std::path::PathBuf::from(std::env::var("BLACK_DUMP11").unwrap());
        let mut text = String::new();
        for program in 1.. {
            let file = |kind| folder.join(format!("{program}.{kind}.spv"));
            if !file("vs").exists() || !file("ps").exists() {
                if program > 20000 {
                    break;
                }
                continue;
            }
            let Some(found) = recipes(&words(&file("vs")), &words(&file("ps"))) else {
                text += &format!("{program} none\n");
                continue;
            };
            for r in found.all {
                let of = (&r.given, &r.operands);
                text += &format!("{program} {:016x} {:?} | {:?}\n", r.hash, of.0, of.1);
            }
        }
        std::fs::write(folder.join("recipes.txt"), text).unwrap();
    }
}
