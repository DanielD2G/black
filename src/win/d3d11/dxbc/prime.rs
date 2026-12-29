// Lets one D3D11 pixel shader serve two passes over the same geometry. The
// first only has to lay down the depth: it computes what decides the discards
// and returns. The second runs all of it.
//
// The part that decides the discards moves to the front of the shader, and a
// push constant says whether to stop there. Both passes then use one pipeline,
// so their vertices agree, and take each discard from one value, so those agree
// as well, whatever the driver does with the arithmetic. The discards of the
// second pass stay where they were: the gradients that follow or precede them
// see the same pixels as before. Only when all four pixels of a quad will be
// discarded does it end early, since then nobody is left to see a gradient.
//
// Some games lay down the depth themselves, but with the shader that lights the
// scene and nowhere to put its color. All that such a draw can do is discard,
// so it gets a shader with nothing but the first part.
//
// D3D shaders work on registers of four lanes, and one that ends up in a
// discard is usually the same that carried the lighting. Lanes are followed one
// by one, or everything would seem to feed the discard.

#[path = "recipe.rs"]
pub(in super::super) mod recipe;

use super::Shader;
use std::collections::HashMap;

pub(in super::super) const DISCARD: u32 = 1; // It can discard.
pub(in super::super) const DEPTH: u32 = 2; // It replaces the depth.
pub(in super::super) const STORE: u32 = 4; // It writes memory.
pub(in super::super) const GRADIENT: u32 = 8; // A discard needs a gradient taken after another.
pub(in super::super) const OTHER: u32 = 16; // Or something this file does not follow.

const NONE: usize = usize::MAX;
const DERIVATIVE_CONTROL: u32 = 51;
const UNKNOWN: Lane = (0, 0);

type Lane = (u32, u8); // A value and one of its components.

#[derive(Default)]
pub(in super::super) struct Study {
    pub flags: u32,
    pub cost: u32,
    pub first_cost: u32, // Of the part that decides the discards.
    pub split: Vec<u32>, // The shader for both passes. Missing when a flag forbids it.
    pub alone: Vec<u32>, // The first part of it, which gives no color.
}

struct Construct {
    head: usize,
    merge: usize,
    next: usize, // The continue target, when it is a loop.
    parent: usize,
}

struct Block {
    first: usize, // Its label. The next block's label ends it.
    end: usize,
    construct: usize, // The one it opens.
    parent: usize,    // The innermost one that it is inside of.
}

struct Module<'a> {
    words: &'a [u32],
    insts: Vec<(u32, usize, usize)>,
    body: usize,
    defs: Vec<usize>,
    home: Vec<usize>, // The block of each instruction.
    blocks: Vec<Block>,
    constructs: Vec<Construct>,
}

impl<'a> Module<'a> {
    fn parse(words: &'a [u32]) -> Option<Self> {
        let bound = *words.get(3)? as usize;
        if bound > 1 << 22 {
            return None;
        }
        let mut m = Module {
            words,
            insts: Vec::with_capacity(words.len() / 4),
            body: NONE,
            defs: vec![NONE; bound],
            home: Vec::new(),
            blocks: Vec::new(),
            constructs: Vec::new(),
        };
        let mut at = 5;
        while at < words.len() {
            let len = (words[at] >> 16) as usize;
            let op = words[at] & 0xffff;
            if len == 0 || at + len > words.len() {
                return None;
            }
            let i = m.insts.len();
            if op == 54 {
                if m.body != NONE {
                    return None; // More than one function.
                }
                m.body = i;
            }
            let result = match op {
                11 | 19..=39 | 248 => 1,
                41..=52 | 54 | 59 => 2,
                0
                | 3..=10
                | 13..=17
                | 56
                | 62
                | 63
                | 71
                | 72
                | 99
                | 224
                | 225
                | 228
                | 246
                | 247
                | 249..=255
                | 4416.. => 0,
                _ => 2,
            };
            if result != 0 {
                *m.defs.get_mut(*words.get(at + result)? as usize)? = i;
            }
            if op == 248 {
                if let Some(last) = m.blocks.last_mut() {
                    last.end = i;
                }
                m.blocks.push(Block {
                    first: i,
                    end: NONE,
                    construct: NONE,
                    parent: NONE,
                });
            }
            m.home.push(m.blocks.len().wrapping_sub(1));
            m.insts.push((op, at, len));
            at += len;
        }
        if m.body == NONE || m.insts.last()?.0 != 56 {
            return None;
        }
        m.blocks.last_mut()?.end = m.insts.len() - 1;
        m.nest()?;
        Some(m)
    }

    fn args(&self, inst: usize) -> &'a [u32] {
        let (_, at, len) = self.insts[inst];
        &self.words[at + 1..at + len]
    }

    fn block(&self, label: u32) -> Option<usize> {
        let inst = *self.defs.get(label as usize)?;
        (inst != NONE && self.insts[inst].0 == 248).then(|| self.home[inst])
    }

    // The builder emits a construct between its header and its merge block.
    fn nest(&mut self) -> Option<()> {
        let mut open: Vec<usize> = Vec::new();
        for b in 0..self.blocks.len() {
            while let Some(&c) = open.last()
                && self.constructs[c].merge == b
            {
                open.pop();
            }
            if open.iter().any(|&c| self.constructs[c].merge <= b) {
                return None;
            }
            self.blocks[b].parent = open.last().copied().unwrap_or(NONE);
            let end = self.blocks[b].end;
            if end < self.blocks[b].first + 2 {
                continue;
            }
            let (op, ..) = self.insts[end - 2];
            if !matches!(op, 246 | 247) {
                continue;
            }
            let args = self.args(end - 2);
            let merge = self.block(args[0])?;
            if merge <= b {
                return None;
            }
            let next = if op == 246 {
                self.block(args[1])?
            } else {
                NONE
            };
            self.blocks[b].construct = self.constructs.len();
            open.push(self.constructs.len());
            self.constructs.push(Construct {
                head: b,
                merge,
                next,
                parent: self.blocks[b].parent,
            });
        }
        Some(())
    }

    fn targets(&self, block: usize) -> impl Iterator<Item = u32> + 'a {
        let end = self.blocks[block].end - 1;
        let op = self.insts[end].0;
        let args = self.args(end);
        let one = matches!(op, 249 | 251).then(|| args[usize::from(op == 251)]);
        let rest = match op {
            250 => &args[1..3],
            251 => &args[2..],
            _ => &[],
        };
        let step = if op == 251 { 2 } else { 1 };
        one.into_iter()
            .chain(rest.iter().skip(step - 1).step_by(step).copied())
    }

    // A loop is taken to run four times. Only the ratio between shaders matters.
    fn cost(&self, counts: impl Fn(usize) -> bool) -> u32 {
        let mut total = 0u32;
        for block in &self.blocks {
            let mut weight = 1u32;
            let mut c = block.construct;
            if c == NONE || self.constructs[c].next == NONE {
                c = block.parent;
            }
            while c != NONE {
                if self.constructs[c].next != NONE {
                    weight = weight.saturating_mul(4);
                }
                c = self.constructs[c].parent;
            }
            for i in (block.first..block.end).filter(|&i| counts(i)) {
                let one = match self.insts[i].0 {
                    87..=94 | 96 | 97 => 8,
                    95 | 98 => 4,
                    12 | 136 | 140 | 141 => 2,
                    61 | 109..=118 | 126..=135 | 137..=139 | 142..=152 | 154..=209 => 1,
                    _ => 0,
                };
                total = total.saturating_add(weight.saturating_mul(one));
            }
        }
        total
    }

    // The scalar type of a value and how many of them it has. None for the rest.
    fn shape(&self, id: u32) -> Option<(u32, usize)> {
        let inst = *self.defs.get(id as usize)?;
        if inst == NONE || matches!(self.insts[inst].0, 11 | 19..=39 | 248) {
            return None;
        }
        let ty = self.args(inst)[0];
        let def = *self.defs.get(ty as usize)?;
        match self.insts.get(def)?.0 {
            20..=22 => Some((ty, 1)),
            23 => Some((self.args(def)[1], self.args(def)[2] as usize)),
            _ => None,
        }
    }

    fn width(&self, id: u32) -> usize {
        self.shape(id).map_or(0, |(_, n)| n)
    }
}

#[derive(PartialEq)]
enum Form {
    Each,  // Every component comes from the same one of its operands.
    Whole, // It needs all of them.
    Phi,
    Refused,
}

struct Slicer<'a> {
    m: &'a Module<'a>,
    source: Vec<[Lane; 4]>, // Where each component was computed.
    live: Vec<u8>,
    work: Vec<Lane>,
    kept: Vec<bool>, // By construct.
    first_kill: usize,
    refused: u32,
}

impl<'a> Slicer<'a> {
    fn new(m: &'a Module<'a>, first_kill: usize) -> Self {
        Slicer {
            source: Slicer::copies(m),
            live: vec![0; m.defs.len()],
            work: Vec::new(),
            kept: vec![false; m.constructs.len()],
            first_kill,
            refused: 0,
            m,
        }
    }

    // Follows copies through registers. A component that a loop or a branch
    // carries along untouched does not depend on it.
    fn copies(m: &Module) -> Vec<[Lane; 4]> {
        let mut source = vec![[UNKNOWN; 4]; m.defs.len()];
        loop {
            let mut changed = false;
            for (i, &(op, ..)) in m.insts.iter().enumerate() {
                let args = m.args(i);
                let Some(&id) = args.get(1) else { continue };
                if m.defs.get(id as usize) != Some(&i) {
                    continue;
                }
                let mut now = source[id as usize];
                let from = |id: u32, c: usize| match m.width(id) {
                    0 => (id, 0),
                    n if c < n => source[id as usize][c],
                    _ => UNKNOWN,
                };
                for c in 0..m.width(id).min(4) {
                    let own = (id, c as u8);
                    let old = now[c];
                    let new = match op {
                        44 | 80 => {
                            let mut at = c;
                            let mut found = own;
                            for &part in &args[2..] {
                                let n = m.width(part).max(1);
                                if at < n {
                                    found = from(part, at);
                                    break;
                                }
                                at -= n;
                            }
                            found
                        }
                        79 => {
                            let (lane, n) = (args[4 + c], m.width(args[2]));
                            match lane as usize {
                                _ if lane == u32::MAX => own,
                                lane if lane < n => from(args[2], lane),
                                lane => from(args[3], lane - n),
                            }
                        }
                        81 if args.len() == 4 && m.width(args[2]) != 0 => {
                            from(args[2], args[3] as usize)
                        }
                        82 if args.len() == 5 && m.width(args[3]) != 0 => {
                            if args[4] as usize == c {
                                from(args[2], 0)
                            } else {
                                from(args[3], c)
                            }
                        }
                        83 => from(args[2], c),
                        245 if old != own => {
                            let mut all = UNKNOWN;
                            for pair in args[2..].as_chunks::<2>().0 {
                                let one = from(pair[0], c);
                                if all == UNKNOWN {
                                    all = one;
                                } else if one != UNKNOWN && one != all {
                                    all = own;
                                    break;
                                }
                            }
                            all
                        }
                        _ => own,
                    };
                    changed |= new != old;
                    now[c] = new;
                }
                source[id as usize] = now;
            }
            if !changed {
                return source;
            }
        }
    }

    fn from(&self, id: u32, component: usize) -> Lane {
        match self.m.width(id) {
            0 => (id, 0),
            1 => self.source[id as usize][0], // It feeds all of a wider result.
            _ => self.source[id as usize][component],
        }
    }

    fn need(&mut self, id: u32, component: usize) {
        let lane = self.from(id, component);
        if lane == UNKNOWN {
            self.refused |= OTHER;
        } else if self.live[lane.0 as usize] & 1 << lane.1 == 0 {
            self.live[lane.0 as usize] |= 1 << lane.1;
            self.work.push(lane);
        }
    }

    fn need_all(&mut self, id: u32) {
        for component in 0..self.m.width(id).max(1) {
            self.need(id, component);
        }
    }

    fn enter(&mut self, mut construct: usize) {
        while construct != NONE && !self.kept[construct] {
            self.kept[construct] = true;
            let c = &self.m.constructs[construct];
            let (head, merge, next, parent) = (c.head, c.merge, c.next, c.parent);
            let branch = self.m.blocks[head].end - 1;
            if matches!(self.m.insts[branch].0, 250 | 251) {
                self.need(self.m.args(branch)[0], 0);
            }
            // Branches that leave this construct from inside others shape it as well.
            for b in head + 1..merge {
                let leaves = self.m.targets(b).any(|label| {
                    self.m
                        .block(label)
                        .is_none_or(|t| t == merge || next != NONE && (t == next || t == head))
                });
                if self.m.blocks[b].parent == construct {
                    self.bare_branch(b);
                }
                if leaves {
                    self.enter(self.m.blocks[b].parent);
                    self.enter(self.m.blocks[b].construct);
                }
            }
            construct = parent;
        }
    }

    // A conditional branch without a merge block, like the exit of a loop.
    fn bare_branch(&mut self, block: usize) {
        let branch = self.m.blocks[block].end - 1;
        if self.m.blocks[block].construct == NONE && matches!(self.m.insts[branch].0, 250 | 251) {
            self.need(self.m.args(branch)[0], 0);
        }
    }

    fn form(&self, inst: usize) -> Form {
        let args = self.m.args(inst);
        match self.m.insts[inst].0 {
            245 => Form::Phi,
            12 => match args[3] {
                1..=32 | 37..=50 | 53 | 73..=75 | 79..=81 => Form::Each,
                54..=72 => Form::Whole,
                _ => Form::Refused,
            },
            124 if self.m.width(args[1]) != self.m.width(args[2]) => Form::Whole,
            109..=115 | 124 | 126..=142 | 156 | 157 | 164..=191 | 194..=205 | 207..=215 => {
                Form::Each
            }
            61 | 65 | 77 | 78 | 81 | 86..=98 | 100 | 103..=107 | 148..=152 | 154 | 155 => {
                Form::Whole
            }
            _ => Form::Refused,
        }
    }

    // Which of the arguments of an instruction are values.
    fn operands(&self, inst: usize) -> impl Iterator<Item = usize> + use<> {
        let (op, _, len) = self.m.insts[inst];
        let (first, literal) = match op {
            12 => (4, NONE),
            81 => (2, 3),
            61 => (2, 3),
            87 | 88 | 91 | 92 | 95 | 98 => (2, 4),
            89 | 90 | 93 | 94 | 96 | 97 => (2, 5),
            _ => (2, NONE),
        };
        let end = if matches!(op, 61 | 81) { 3 } else { len - 1 };
        (first..end).filter(move |&at| at != literal)
    }

    fn follow(&mut self, (id, component): Lane) {
        let inst = self.m.defs[id as usize];
        if inst == NONE {
            self.refused |= OTHER;
            return;
        }
        if inst < self.m.body {
            return; // Types, constants and variables stay as they are.
        }
        let block = self.m.home[inst];
        let args = self.m.args(inst);
        let op = self.m.insts[inst].0;
        if matches!(op, 87 | 89 | 91 | 93 | 105 | 207..=215) && inst > self.first_kill {
            self.refused |= GRADIENT;
        }
        match self.form(inst) {
            Form::Each => {
                for at in self.operands(inst) {
                    self.need(args[at], usize::from(component));
                }
            }
            Form::Whole => {
                if op == 61 {
                    self.load(args[2]);
                }
                for at in self.operands(inst) {
                    if self.m.defs[args[at] as usize] >= self.m.body {
                        self.need_all(args[at]);
                    }
                }
            }
            Form::Phi => {
                let own = self.m.blocks[block].construct;
                if own != NONE && self.m.constructs[own].next != NONE {
                    self.enter(own);
                }
                if let Some(c) = self.m.constructs.iter().position(|c| c.merge == block) {
                    self.enter(c);
                }
                for pair in args[2..].as_chunks::<2>().0 {
                    self.need(pair[0], usize::from(component));
                }
            }
            Form::Refused => self.refused |= OTHER,
        }
        self.enter(self.m.blocks[block].parent);
    }

    // Reading a variable that the shader also writes would need its stores.
    fn load(&mut self, mut pointer: u32) {
        loop {
            let inst = self.m.defs[pointer as usize];
            if inst == NONE {
                self.refused |= OTHER;
                return;
            }
            let args = self.m.args(inst);
            match self.m.insts[inst].0 {
                65 => pointer = args[2],
                59 => {
                    if matches!(args[2], 3 | 6 | 7) && self.stored(pointer) {
                        self.refused |= OTHER;
                    }
                    return;
                }
                _ => {
                    self.refused |= OTHER;
                    return;
                }
            }
        }
    }

    fn stored(&self, variable: u32) -> bool {
        (self.m.body..self.m.insts.len()).any(|i| {
            self.m.insts[i].0 == 62 && {
                let mut pointer = self.m.args(i)[0];
                loop {
                    let inst = self.m.defs[pointer as usize];
                    if inst == NONE || self.m.insts[inst].0 != 65 {
                        break pointer == variable;
                    }
                    pointer = self.m.args(inst)[2];
                }
            }
        })
    }

    fn run(&mut self) {
        while let Some(lane) = self.work.pop() {
            self.follow(lane);
        }
    }

    fn removed(&self, block: usize) -> bool {
        let mut c = self.m.blocks[block].parent;
        while c != NONE {
            if !self.kept[c] {
                return true;
            }
            c = self.m.constructs[c].parent;
        }
        false
    }

    // A block that only follows another one becomes part of it. A construct that
    // is left out joins the blocks around it in the same way.
    fn only_way_in(&self, block: usize) -> Option<usize> {
        let m = self.m;
        if let Some(c) = m.constructs.iter().position(|c| c.merge == block) {
            return (!self.kept[c]).then_some(m.constructs[c].head);
        }
        if (0..m.constructs.len()).any(|c| m.constructs[c].next == block && self.kept[c]) {
            return None; // A loop needs it apart.
        }
        let mut ways = (0..m.blocks.len()).filter(|&b| {
            !self.removed(b) && m.targets(b).any(|label| m.block(label) == Some(block))
        });
        let before = ways.next()?;
        let c = m.blocks[before].construct;
        let straight = m.insts[m.blocks[before].end - 1].0 == 249 && (c == NONE || !self.kept[c]);
        (straight && before < block && ways.next().is_none()).then_some(before)
    }

    // The same sample serves both parts, unless some branch may skip it.
    fn shared(&self, inst: usize) -> bool {
        matches!(self.m.insts[inst].0, 87..=98)
            && self.m.blocks[self.m.home[inst]].parent == NONE
            && self.live[self.m.args(inst)[1] as usize] != 0
    }
}

fn put(out: &mut Vec<u32>, op: u32, args: &[u32]) {
    out.push((args.len() as u32 + 1) << 16 | op);
    out.extend_from_slice(args);
}

struct Writer<'a> {
    s: &'a Slicer<'a>,
    bound: u32,
    lanes: HashMap<Lane, u32>, // Each live component on its own.
    whole: HashMap<u32, u32>,  // Results that are more than one component.
    labels: Vec<u32>,          // By block. The first one opens the shader.
    front: Vec<u32>,
    out: Vec<u32>,
}

impl Writer<'_> {
    fn id(&mut self) -> u32 {
        self.bound += 1;
        self.bound - 1
    }

    fn lane(&mut self, id: u32, component: usize) -> u32 {
        let lane = self.s.from(id, component);
        if let Some(&name) = self.lanes.get(&lane) {
            return name;
        }
        // Only a constant can get here.
        let name = match self.s.m.shape(lane.0) {
            Some((ty, n)) if n > 1 => {
                let name = self.id();
                put(&mut self.front, 81, &[ty, name, lane.0, lane.1.into()]);
                name
            }
            _ => lane.0,
        };
        self.lanes.insert(lane, name);
        name
    }

    fn value(&mut self, id: u32) -> u32 {
        let def = self.s.m.defs[id as usize];
        if def < self.s.m.body {
            return id;
        }
        let n = self.s.m.width(id);
        let first = self.s.from(id, 0);
        if n < 2 {
            return self.lane(id, 0);
        }
        if let Some(&name) = self.whole.get(&first.0)
            && self.s.m.width(first.0) == n
            && (0..n).all(|c| self.s.from(id, c) == (first.0, c as u8))
        {
            return name;
        }
        let name = self.id();
        let mut args = vec![self.s.m.args(def)[0], name];
        for c in 0..n {
            let lane = self.lane(id, c);
            args.push(lane);
        }
        put(&mut self.out, 80, &args);
        name
    }

    fn label(&self, id: u32) -> u32 {
        self.s.m.block(id).map_or(0, |b| self.labels[b])
    }

    // Names come first because a loop reads values that follow it.
    fn name_all(&mut self) {
        let (s, m) = (self.s, self.s.m);
        for i in m.body..m.insts.len() {
            let Some(&id) = m.args(i).get(1) else {
                continue;
            };
            if m.defs.get(id as usize) != Some(&i) || s.live[id as usize] == 0 {
                continue;
            }
            let n = m.width(id);
            if s.form(i) == Form::Whole {
                let name = if s.shared(i) { id } else { self.id() };
                self.whole.insert(id, name);
                if n < 2 {
                    self.lanes.insert((id, 0), name);
                    continue;
                }
            }
            for c in (0..4).filter(|c| s.live[id as usize] & 1 << c != 0) {
                let name = self.id();
                self.lanes.insert((id, c), name);
            }
        }
        for b in 0..m.blocks.len() {
            let label = match s.only_way_in(b) {
                Some(before) => self.labels[before],
                None => self.id(),
            };
            self.labels.push(label);
        }
    }

    fn copy(&mut self, i: usize) {
        let (s, m) = (self.s, self.s.m);
        let (op, args) = (m.insts[i].0, m.args(i));
        let id = args[1];
        let form = s.form(i);
        if form == Form::Whole {
            let mut list = args.to_vec();
            list[1] = self.whole[&id];
            for at in s.operands(i) {
                list[at] = self.value(args[at]);
            }
            put(&mut self.out, op, &list);
        }
        let n = m.width(id);
        for c in (0..n).filter(|c| s.live[id as usize] & 1 << c != 0) {
            let ty = m.shape(id).map_or(0, |(ty, _)| ty);
            let name = self.lanes[&(id, c as u8)];
            match form {
                Form::Whole if n == 1 => {}
                Form::Whole => {
                    let whole = self.whole[&id];
                    put(&mut self.out, 81, &[ty, name, whole, c as u32]);
                }
                Form::Phi => {
                    let mut list = vec![ty, name];
                    for pair in args[2..].as_chunks::<2>().0 {
                        let value = self.lane(pair[0], c);
                        list.extend([value, self.label(pair[1])]);
                    }
                    put(&mut self.out, op, &list);
                }
                _ => {
                    let mut list = vec![ty, name];
                    if op == 12 {
                        list.extend_from_slice(&args[2..4]);
                    }
                    for at in s.operands(i) {
                        let value = self.lane(args[at], c);
                        list.push(value);
                    }
                    // A vector times a scalar is a plain product for each component.
                    put(&mut self.out, if op == 142 { 133 } else { op }, &list);
                }
            }
        }
    }

    fn body(&mut self) {
        let (s, m) = (self.s, self.s.m);
        self.name_all();
        for (b, block) in m.blocks.iter().enumerate() {
            if s.removed(b) {
                continue;
            }
            let joined = b == 0 || self.labels[..b].contains(&self.labels[b]);
            if !joined {
                let label = self.labels[b];
                put(&mut self.out, 248, &[label]);
            }
            for i in block.first + 1..block.end {
                let (op, args) = (m.insts[i].0, m.args(i));
                match op {
                    246 | 247 if !s.kept[block.construct] => break,
                    246 => {
                        let list = [&[self.label(args[0]), self.label(args[1])], &args[2..]];
                        put(&mut self.out, op, &list.concat());
                    }
                    247 => {
                        let list = [self.label(args[0]), args[1]];
                        put(&mut self.out, op, &list);
                    }
                    249 if self.label(args[0]) == self.labels[b] => {}
                    249 => {
                        let list = [self.label(args[0])];
                        put(&mut self.out, op, &list);
                    }
                    250 | 251 => {
                        let mut list = args.to_vec();
                        list[0] = self.lane(args[0], 0);
                        list[1] = self.label(args[1]);
                        let mut at = if op == 250 { 2 } else { 3 };
                        while at < args.len() && (op == 251 || at == 2) {
                            list[at] = self.label(args[at]);
                            at += 2;
                        }
                        put(&mut self.out, op, &list);
                    }
                    252 | 255 => put(&mut self.out, op, args),
                    _ if args
                        .get(1)
                        .is_some_and(|&id| m.defs.get(id as usize) == Some(&i))
                        && s.live[args[1] as usize] != 0 =>
                    {
                        self.copy(i);
                    }
                    _ => {}
                }
            }
        }
    }
}

struct Kill {
    branch: usize,
    on: bool, // The branch discards when its condition holds.
}

// A discard straight in the body of the shader, the only kind that is followed.
fn plain_kill(m: &Module, inst: usize) -> Option<Kill> {
    let block = m.home[inst];
    let c = m.constructs.get(m.blocks[block].parent)?;
    let branch = m.blocks[c.head].end - 1;
    let args = m.args(branch);
    if c.parent != NONE || c.next != NONE || m.insts[branch].0 != 250 {
        return None;
    }
    let (yes, no) = (m.block(args[1])?, m.block(args[2])?);
    match (yes == block, no == block) {
        (true, false) if no == c.merge => Some(Kill { branch, on: true }),
        (false, true) if yes == c.merge => Some(Kill { branch, on: false }),
        _ => None,
    }
}

fn flags(m: &Module) -> u32 {
    let mut flags = 0;
    for i in 0..m.insts.len() {
        let args = m.args(i);
        match m.insts[i].0 {
            16 if args[1] == 12 => flags |= DEPTH,
            // FragDepth and SampleMask.
            71 if args[1] == 11 && matches!(args[2], 20 | 22) => flags |= DEPTH,
            62 => {
                let mut inst = m.defs[args[0] as usize];
                while inst != NONE && m.insts[inst].0 == 65 {
                    inst = m.defs[m.args(inst)[2] as usize];
                }
                if inst == NONE || m.insts[inst].0 != 59 || !matches!(m.args(inst)[2], 3 | 6 | 7) {
                    flags |= STORE;
                }
            }
            63 | 99 | 224 | 225 | 227..=242 => flags |= STORE,
            // This translator only discards with OpKill in D3D11 shaders.
            4416.. => flags |= OTHER | DISCARD,
            _ => {}
        }
    }
    flags
}

pub(in super::super) fn study(words: &[u32]) -> Study {
    let mut out = Study::default();
    let Some(m) = Module::parse(words) else {
        out.flags = DISCARD | DEPTH | STORE | OTHER;
        return out;
    };
    out.cost = m.cost(|_| true);
    out.flags = flags(&m);
    let kills: Vec<_> = (m.body..m.insts.len())
        .filter(|&i| m.insts[i].0 == 252)
        .collect();
    let mut s = Slicer::new(&m, kills.first().copied().unwrap_or(NONE));
    let mut tests = Vec::new();
    if !kills.is_empty() {
        out.flags |= DISCARD;
        // Leaving the shader early would skip a discard that follows.
        if (m.body..m.insts.len())
            .any(|i| m.insts[i].0 == 253 && m.blocks[m.home[i]].parent != NONE)
        {
            s.refused |= OTHER;
        }
        for &kill in &kills {
            match plain_kill(&m, kill) {
                Some(kill) => {
                    s.need(m.args(kill.branch)[0], 0);
                    tests.push(kill);
                }
                None => s.refused |= OTHER,
            }
        }
        s.run();
    }
    out.flags |= s.refused;
    let live = |i: usize| {
        m.args(i)
            .get(1)
            .is_some_and(|&id| m.defs.get(id as usize) == Some(&i) && s.live[id as usize] != 0)
    };
    out.first_cost = m.cost(live);
    if out.flags & !DISCARD == 0
        && let Some((split, alone)) = split(&s, &tests)
    {
        out.split = split;
        out.alone = alone;
    }
    out
}

// Joins every discard of the shader.
fn join(out: &mut Vec<u32>, w: &mut Writer, bool_type: u32, tests: &[(u32, bool)]) -> Option<u32> {
    let mut any = None;
    for &(condition, on) in tests {
        let mut test = condition;
        if !on {
            test = w.id();
            put(out, 168, &[bool_type, test, condition]);
        }
        any = Some(match any {
            None => test,
            Some(other) => {
                let both = w.id();
                put(out, 166, &[bool_type, both, other, test]);
                both
            }
        });
    }
    any
}

// Ends the shader, with a discard if there is a test and it holds.
fn finish(out: &mut Vec<u32>, w: &mut Writer, test: Option<u32>) {
    if let Some(test) = test {
        let [kill, done] = std::array::from_fn(|_| w.id());
        put(out, 247, &[done, 0]);
        put(out, 250, &[test, kill, done]);
        put(out, 248, &[kill]);
        put(out, 252, &[]);
        put(out, 248, &[done]);
    }
    put(out, 253, &[]);
}

// The results of the arithmetic that a driver may contract.
fn products(words: &[u32]) -> impl Iterator<Item = u32> {
    let mut at = 0;
    std::iter::from_fn(move || {
        while at < words.len() {
            let first = at;
            at += (words[first] >> 16) as usize;
            if matches!(
                words[first] & 0xffff,
                127 | 129 | 131 | 133 | 136 | 140..=148
            ) {
                return Some(words[first + 2]);
            }
        }
        None
    })
}

// Makes every output of a vertex shader the same in any pipeline that has it.
fn steady(words: &mut Vec<u32>) {
    let Some(m) = Module::parse(words) else {
        return;
    };
    let mut marks = Vec::new();
    for i in 0..m.body {
        let args = m.args(i);
        if m.insts[i].0 == 71 && args[1] == 18 {
            return;
        }
        if m.insts[i].0 == 59 && args[2] == 3 {
            put(&mut marks, 71, &[args[1], 18]);
        }
    }
    if let Some(at) = (0..m.body).find(|&i| matches!(m.insts[i].0, 19..=39)) {
        let at = m.insts[at].1;
        words.splice(at..at, marks);
    }
}

// Drops the names and the decorations of what is gone.
fn tidy(words: &[u32]) -> Option<Vec<u32>> {
    let m = Module::parse(words)?;
    let mut out = words[..5].to_vec();
    for (i, &(op, at, len)) in m.insts.iter().enumerate() {
        let gone = |id: u32| m.defs.get(id as usize).is_none_or(|&at| at == NONE);
        if !matches!(op, 5 | 6 | 71 | 72) || !gone(m.args(i)[0]) {
            out.extend_from_slice(&words[at..at + len]);
        }
    }
    Some(out)
}

fn split(s: &Slicer, kills: &[Kill]) -> Option<(Vec<u32>, Vec<u32>)> {
    let m = s.m;
    let mut w = Writer {
        s,
        bound: m.words[3],
        lanes: HashMap::new(),
        whole: HashMap::new(),
        labels: Vec::new(),
        front: Vec::new(),
        out: Vec::new(),
    };
    if kills.is_empty() {
        let entry = w.id();
        w.labels.push(entry);
    } else {
        w.body();
    }
    let find = |op: u32, rest: &[u32]| {
        (0..m.body).find_map(|i| {
            let args = m.args(i);
            (m.insts[i].0 == op && &args[1..] == rest).then(|| args[0])
        })
    };
    if (0..m.body).any(|i| m.insts[i].0 == 59 && m.args(i)[2] == 9) {
        return None; // The push constants are taken.
    }
    let mut types = Vec::new();
    let mut ty = |w: &mut Writer, op: u32, rest: &[u32]| {
        find(op, rest).unwrap_or_else(|| {
            let id = w.id();
            put(&mut types, op, &[&[id], rest].concat());
            id
        })
    };
    let uint = ty(&mut w, 21, &[32, 0]);
    let bool_type = ty(&mut w, 20, &[]);
    let float = ty(&mut w, 22, &[32]);
    let [
        block,
        block_pointer,
        pointer,
        variable,
        zero,
        at,
        value,
        first,
        lay,
        whole,
        nothing,
        something,
    ] = std::array::from_fn(|_| w.id());
    put(&mut types, 30, &[block, uint]);
    put(&mut types, 32, &[block_pointer, 9, block]);
    put(&mut types, 32, &[pointer, 9, uint]);
    put(&mut types, 59, &[block_pointer, variable, 9]);
    put(&mut types, 43, &[uint, zero, 0]);
    put(&mut types, 43, &[float, nothing, 0]);
    put(&mut types, 43, &[float, something, 1f32.to_bits()]);

    let tests: Vec<_> = kills
        .iter()
        .map(|kill| (w.lane(m.args(kill.branch)[0], 0), kill.on))
        .collect();
    let mut out = Vec::with_capacity(m.words.len() + w.out.len() + 128);
    // Decorations end where the types begin. Earlier offsets into them stay valid.
    let annotations = (0..m.body).find(|&i| matches!(m.insts[i].0, 19..=39))?;
    out.extend_from_slice(&m.words[..5]);
    let has_control = (0..m.body).any(|i| m.insts[i].0 == 17 && m.args(i) == [DERIVATIVE_CONTROL]);
    if !kills.is_empty() && !has_control {
        put(&mut out, 17, &[DERIVATIVE_CONTROL]);
    }
    out.extend_from_slice(&m.words[5..m.insts[annotations].1]);
    put(&mut out, 71, &[block, 2]);
    put(&mut out, 72, &[block, 0, 35, 0]);
    // Another pipeline decides the same discards, and it must not round otherwise.
    for id in products(&w.front).chain(products(&w.out)) {
        put(&mut out, 71, &[id, 42]);
    }
    out.extend_from_slice(&m.words[m.insts[annotations].1..m.insts[m.body].1]);
    out.extend_from_slice(&types);
    let label = m.blocks[0].first;
    out.extend_from_slice(&m.words[m.insts[m.body].1..m.insts[label].1]);
    put(&mut out, 248, &[w.labels[0]]);
    let mut start = label + 1;
    while m.insts[start].0 == 59 {
        let (_, at, len) = m.insts[start];
        out.extend_from_slice(&m.words[at..at + len]);
        start += 1;
    }
    out.append(&mut w.front);
    out.append(&mut w.out);
    let mut alone = out.clone();
    let any = join(&mut alone, &mut w, bool_type, &tests);
    finish(&mut alone, &mut w, any);
    put(&mut alone, 56, &[]);
    alone[3] = w.bound;
    put(&mut out, 65, &[pointer, at, variable, zero]);
    put(&mut out, 61, &[uint, value, at]);
    put(&mut out, 171, &[bool_type, first, value, zero]);
    let any = join(&mut out, &mut w, bool_type, &tests);
    let rest = m.args(label)[0];
    let next = if any.is_some() { whole } else { rest };
    put(&mut out, 247, &[next, 0]);
    put(&mut out, 250, &[first, lay, next]);
    put(&mut out, 248, &[lay]);
    finish(&mut out, &mut w, any);
    if let Some(mut test) = any {
        put(&mut out, 248, &[whole]);
        // First along the row and then down the column, which reaches all four.
        for derivative in [210, 211] {
            let [stays, slope, bits, same, both] = std::array::from_fn(|_| w.id());
            put(&mut out, 169, &[float, stays, test, nothing, something]);
            put(&mut out, derivative, &[float, slope, stays]);
            put(&mut out, 124, &[uint, bits, slope]);
            put(&mut out, 170, &[bool_type, same, bits, zero]);
            put(&mut out, 167, &[bool_type, both, test, same]);
            test = both;
        }
        let kill = w.id();
        put(&mut out, 247, &[rest, 0]);
        put(&mut out, 250, &[test, kill, rest]);
        put(&mut out, 248, &[kill]);
        put(&mut out, 252, &[]);
    }
    put(&mut out, 248, &[rest]);
    for i in start..m.insts.len() {
        let (_, at, len) = m.insts[i];
        if s.shared(i) {
            continue;
        }
        let first = out.len();
        out.extend_from_slice(&m.words[at..at + len]);
        if let Some(k) = kills.iter().position(|kill| kill.branch == i) {
            out[first + 1] = tests[k].0;
        }
    }
    out[3] = w.bound;
    Some((out, tidy(&alone)?))
}

impl Shader {
    pub(in super::super) fn study(&self) -> Study {
        study(&self.words)
    }

    /// What decides the pixels of a draw with this vertex shader. It also makes
    /// both shaders decide them in the same way as any other two with this recipe.
    pub(in super::super) fn recipes(&mut self, pixel: &mut Shader) -> Vec<recipe::Recipe> {
        let Some(found) = recipe::recipes(&self.words, &pixel.words) else {
            return Vec::new();
        };
        self.words = found.vertex;
        pixel.words = found.pixel;
        found.all
    }

    /// What leaves the color of a draw with this vertex shader at zero.
    pub(in super::super) fn faded(&self, pixel: &Shader) -> Vec<recipe::faded::Faded> {
        recipe::faded::faded(&self.words, &pixel.words)
    }

    // Two pipelines with this vertex shader give the same vertices.
    pub(in super::super) fn steady(&mut self) {
        steady(&mut self.words);
    }
}

#[cfg(test)]
#[path = "prime_tests.rs"]
mod tests;
