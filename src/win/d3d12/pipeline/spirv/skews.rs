// D3D12 starts a buffer view at any element and a root view at any word, while
// the device wants aligned offsets. The native side binds the aligned offset
// before the view and pushes one byte per descriptor: the words of a storage
// buffer, or the texels of a texel buffer, that precede the view. A
// specialization constant masks those bytes. It is zero unless some view needs
// them, so the driver removes the sums from the pipeline of aligned views.
use super::{
    bounds::Bounds,
    instructions::{GLSL, Ids, emit, ops_from},
    pages::{SHIFTS, Starts},
};
use crate::hash::{NumberSet, Numbers};

pub(super) const HEAP: u32 = 5;
// Root constants take the bytes before these. A slice may take the first four.
pub(super) const FIRST: u32 = 16;
/// The views of this slot must start where the device wants them.
pub(super) const FIXED: u8 = u8::MAX;
const SPEC_ID: u32 = 12;
const PUSH: u32 = 9;

#[derive(Clone, Copy)]
pub(super) struct Slot {
    pub binding: u32,
    pub count: u32,
    /// Index of its first byte.
    pub at: u32,
}

#[derive(Clone, Copy)]
struct Variable {
    id: u32,
    ty: u32,
    /// Its position in the list of slots.
    slot: usize,
}

#[derive(Default)]
struct Module {
    uint: u32,
    types: usize,
    model: usize,
    first_fn: usize,
    vars: Vec<Variable>,
    // The position of each variable in that list, plus one.
    known: Ids<u32>,
    // Struct, its pointer and the variable of the push constants.
    push: Option<[u32; 3]>,
}

impl Module {
    #[inline]
    fn var(&self, id: u32) -> Option<&Variable> {
        self.vars.get(self.known.get(id).wrapping_sub(1) as usize)
    }
}

fn scan(words: &[u32], slots: &[Slot], starts: &mut Starts) -> Option<Module> {
    let mut m = Module {
        known: Ids::of(words),
        ..Default::default()
    };
    let mut bindings = Numbers::default();
    let mut sets = NumberSet::default();
    let mut pointers = Numbers::default();
    let mut pos = 5;
    while pos < words.len() {
        let n = (words[pos] >> 16) as usize;
        if n == 0 || pos + n > words.len() {
            return None;
        }
        let op = &words[pos..pos + n];
        if m.types == 0 && matches!(op[0] & 65535, 19..=39) {
            m.types = pos;
        }
        match (op[0] & 65535, op) {
            (71, [_, var, 33, b]) => {
                bindings.insert(*var, *b);
            }
            // The other set holds the arrays that carry their own starts.
            (71, [_, var, 34, set]) if *set != 0 => {
                sets.insert(*var);
            }
            (71, [_, array, 6, stride]) => {
                starts.strides.insert(*array, *stride);
            }
            (28..=30, [_, id, inner, ..]) | (32, [_, id, _, inner]) => {
                if let Some(&stride) = starts.strides.get(inner) {
                    starts.strides.entry(*id).or_insert(stride);
                }
                if op[0] & 65535 == 32 && op[2] == PUSH {
                    pointers.insert(*id, *inner);
                }
            }
            (11, [_, id, name @ ..]) if name == GLSL => {
                starts.glsl = *id;
            }
            (14, _) => m.model = pos,
            (21, [_, t, 32, 0]) => m.uint = *t,
            (59, [_, ty, var, PUSH]) => m.push = Some([*pointers.get(ty)?, *ty, *var]),
            (59, [_, ty, var, ..]) if !sets.contains(var) => {
                let slot = bindings
                    .get(var)
                    .and_then(|b| slots.iter().position(|s| s.binding == *b));
                if let Some(slot) = slot {
                    let (id, ty) = (*var, *ty);
                    m.vars.push(Variable { id, ty, slot });
                    m.known.set(id, m.vars.len() as u32);
                }
            }
            (54, _) => {
                m.first_fn = pos;
                break;
            }
            _ => {}
        }
        pos += n;
    }
    (m.first_fn != 0 && m.types != 0 && m.model != 0 && words[1] <= 0x10300).then_some(m)
}

/// Notes the words in an element of every slot that this shader reads, or
/// `FIXED` if some instruction reads it in a way that has no sum. A slot starts
/// at the same place for every stage, so all of them have to agree on it.
pub(super) fn survey(words: &[u32], slots: &[Slot], units: &mut [u8]) {
    let mut starts = Starts::default();
    let Some(m) = scan(words, slots, &mut starts) else {
        units.fill(FIXED);
        return;
    };
    let strides = &starts.strides;
    // No later unit is larger, so a slot stays fixed.
    for &Variable { ty, slot, .. } in &m.vars {
        let unit = match strides.get(&ty) {
            None => 1,
            Some(stride @ (1 | 2 | 4 | 8 | 16)) => stride.div_ceil(4) as u8,
            Some(_) => FIXED,
        };
        units[slot] = unit.max(units[slot]);
    }
    for (_, op) in ops_from(words, m.first_fn) {
        match op[0] & 65535 {
            65 | 66 => {
                if let Some(&Variable { ty, slot, .. }) = op.get(3).and_then(|id| m.var(*id)) {
                    // One index selects a descriptor or is the texel buffer's.
                    let array = slots[slot].count > 1;
                    let buffer = strides.contains_key(&ty);
                    if op.len() != if array { 5 } else { 6 } || !array && !buffer {
                        units[slot] = FIXED;
                    }
                }
            }
            // Calls, copies, selections and merges of a pointer or image.
            57 | 63 | 64 | 67 | 70 | 83 | 169 | 245 => {
                for var in op[1..].iter().filter_map(|id| m.var(*id)) {
                    units[var.slot] = FIXED;
                }
            }
            _ => {}
        }
    }
}

/// Adds the pushed starts to every access of these slots. `base` is the byte
/// offset of the pushed bytes and `total` their number.
pub(super) fn lower(words: &mut Vec<u32>, slots: &[Slot], base: u32, total: u32) {
    push(words, slots, base, total, false);
}

/// One whole word per table, before the packed bytes of the buffer views.
pub(super) fn tables(words: &mut Vec<u32>, slots: &[Slot], base: u32) {
    push(words, slots, base, slots.len() as u32 * 4, true);
}

fn push(words: &mut Vec<u32>, slots: &[Slot], base: u32, total: u32, tables: bool) {
    let mut starts = Starts::default();
    let Some(mut m) = scan(words, slots, &mut starts).filter(|m| !m.vars.is_empty()) else {
        return;
    };
    let mut bound = words[3];
    let mut id = || {
        bound += 1;
        bound - 1
    };
    let (mut decorations, mut declarations) = (Vec::new(), Vec::new());
    let mut uint = m.uint;
    if uint == 0 {
        uint = id();
        emit(&mut declarations, 21, &[uint, 32, 0]);
    }
    let mut constants = Numbers::default();
    let mut number = |value: u32, out: &mut Vec<u32>, id: &mut dyn FnMut() -> u32| {
        *constants.entry(value).or_insert_with(|| {
            let key = id();
            emit(out, 43, &[uint, key, value]);
            key
        })
    };
    let (mask, array, scalar) = (id(), id(), id());
    let length = number(total.div_ceil(4), &mut declarations, &mut id);
    if !tables {
        emit(&mut decorations, 71, &[mask, 1, SPEC_ID]);
        emit(&mut declarations, 50, &[uint, mask, 0]);
    }
    emit(&mut decorations, 71, &[array, 6, 4]);
    emit(&mut declarations, 28, &[array, uint, length]);
    emit(&mut declarations, 32, &[scalar, PUSH, uint]);
    // A shader has a single push block. Extend the one that it has, after every
    // type that the new member needs.
    let [block, pointer, push] = m.push.unwrap_or_else(|| [id(), id(), id()]);
    let mut members = vec![block];
    let mut globals = Vec::with_capacity(m.first_fn);
    let mut pos = 5;
    while pos < m.first_fn {
        let n = (words[pos] >> 16) as usize;
        let op = &words[pos..pos + n];
        if !tables && pos == m.model && starts.glsl == 0 {
            starts.glsl = id();
            globals.extend([6 << 16 | 11, starts.glsl]);
            globals.extend(GLSL);
        }
        if pos == m.types {
            globals.append(&mut decorations);
        }
        match (op[0] & 65535, op) {
            (30, [_, id, inner @ ..]) if m.push.is_some() && *id == block => members.extend(inner),
            (32, [_, id, ..]) if m.push.is_some() && *id == pointer => {}
            (59, [_, _, id, ..]) if m.push.is_some() && *id == push => {}
            _ => globals.extend(op),
        }
        pos += n;
    }
    let member = members.len() as u32 - 1;
    members.push(array);
    let mut layout = Vec::new();
    if m.push.is_none() {
        emit(&mut layout, 71, &[block, 2]);
    }
    emit(&mut layout, 72, &[block, member, 35, base]);
    emit(&mut declarations, 30, &members);
    emit(&mut declarations, 32, &[pointer, PUSH, block]);
    emit(&mut declarations, 59, &[pointer, push, PUSH]);
    if tables {
        let mut nonuniform = Ids::<bool>::of(words);
        for (_, op) in ops_from(words, 5).take_while(|(pos, _)| *pos < m.first_fn) {
            if let [code, var, 5300] = op
                && code & 65535 == 71
            {
                nonuniform.set(*var, true);
            }
        }
        let member = number(member, &mut declarations, &mut id);
        let mut body = Vec::new();
        let mut copied = m.first_fn;
        for (pos, op) in ops_from(words, m.first_fn) {
            if matches!(op[0] & 65535, 65 | 66)
                && op.len() >= 5
                && let Some(var) = m.var(op[3])
            {
                let word = number(slots[var.slot].at / 4, &mut declarations, &mut id);
                let [chain, first, index, sum] = [(); 4].map(|_| id());
                body.extend_from_slice(&words[copied..pos]);
                emit(&mut body, 65, &[scalar, chain, push, member, word]);
                emit(&mut body, 61, &[uint, first, chain]);
                emit(&mut body, 124, &[uint, index, op[4]]);
                emit(&mut body, 128, &[uint, sum, first, index]);
                if nonuniform.get(op[4]) {
                    emit(&mut layout, 71, &[sum, 5300]);
                }
                body.extend_from_slice(&op[..4]);
                body.push(sum);
                copied = pos + 5;
            }
        }
        finish(words, bound, globals, layout, declarations, body, copied);
        return;
    }
    starts.shifts = SHIFTS.map(|value| number(value, &mut declarations, &mut id));
    let [member, three, eight] =
        [member, 3, 8].map(|value| number(value, &mut declarations, &mut id));
    let shifts = [0, 8, 16, 24].map(|value| number(value, &mut declarations, &mut id));

    starts.bounds = Bounds::of(words);
    m.vars.sort_unstable_by_key(|var| var.id);
    for (i, var) in m.vars.iter().enumerate() {
        m.known.set(var.id, i as u32 + 1);
    }
    let mut body = Vec::with_capacity((words.len() - m.first_fn) * 5 / 4);
    // Up to where the body has what the module had.
    let mut copied = m.first_fn;
    let mut entered = true;
    let mut used = vec![false; m.vars.len()];
    for (pos, op) in ops_from(words, m.first_fn) {
        let code = op[0] & 65535;
        if code == 54 {
            entered = false;
        } else if !entered && !matches!(code, 8 | 55 | 59 | 248 | 317) {
            // The first block dominates the function. Variables come before.
            entered = true;
            body.extend_from_slice(&words[copied..pos]);
            copied = pos;
            used.fill(false);
            for (_, op) in ops_from(words, pos).take_while(|(_, op)| op[0] & 65535 != 56) {
                for id in &op[1..] {
                    let at = m.known.get(*id);
                    if at != 0 {
                        used[at as usize - 1] = true;
                    }
                }
            }
            let mut loaded = Numbers::default();
            for (&Variable { id: var, ty, slot }, _) in
                m.vars.iter().zip(&used).filter(|(_, used)| **used)
            {
                if slots[slot].count > 1 {
                    continue;
                }
                let start = *loaded.entry(slot).or_insert_with(|| {
                    let at = slots[slot].at;
                    let word = number(at / 4, &mut declarations, &mut id);
                    let [chain, value, moved, start] = [(); 4].map(|()| id());
                    emit(&mut body, 65, &[scalar, chain, push, member, word]);
                    emit(&mut body, 61, &[uint, value, chain]);
                    let shift = shifts[at as usize % 4];
                    emit(&mut body, 194, &[uint, moved, value, shift]);
                    emit(&mut body, 199, &[uint, start, moved, mask]);
                    start
                });
                starts.values.insert(var, (start, ty));
            }
        }
        let array = (matches!(code, 65 | 66) && op.len() == 5)
            .then(|| m.var(op[3]))
            .flatten();
        if let Some(&Variable { slot, .. }) = array {
            body.extend_from_slice(&words[copied..pos]);
            copied = pos;
            // The byte of the selected descriptor.
            let first = number(slots[slot].at, &mut declarations, &mut id);
            let [index, at, word, lane, shift, chain, value, moved, start] = [(); 9].map(|()| id());
            emit(&mut body, 124, &[uint, index, op[4]]);
            emit(&mut body, 128, &[uint, at, index, first]);
            emit(&mut body, 194, &[uint, word, at, starts.shifts[2]]);
            emit(&mut body, 199, &[uint, lane, at, three]);
            emit(&mut body, 132, &[uint, shift, lane, eight]);
            emit(&mut body, 65, &[scalar, chain, push, member, word]);
            emit(&mut body, 61, &[uint, value, chain]);
            emit(&mut body, 194, &[uint, moved, value, shift]);
            emit(&mut body, 199, &[uint, start, moved, mask]);
            starts.values.insert(op[2], (start, op[1]));
        } else if let Some(access) = starts.find(op) {
            body.extend_from_slice(&words[copied..pos]);
            copied = pos + op.len();
            starts.lower(&mut body, op, access, uint, &mut id);
        }
    }
    finish(words, bound, globals, layout, declarations, body, copied);
}

fn finish(
    words: &mut Vec<u32>,
    bound: u32,
    globals: Vec<u32>,
    layout: Vec<u32>,
    declarations: Vec<u32>,
    body: Vec<u32>,
    copied: usize,
) {
    // The offset of the new member goes with the other decorations.
    let types = first_type(&globals);
    let mut out = Vec::with_capacity(
        words.len() - copied + body.len() + 5 + globals.len() + layout.len() + declarations.len(),
    );
    out.extend_from_slice(&words[..5]);
    out[3] = bound;
    for part in [
        &globals[..types],
        &layout,
        &globals[types..],
        &declarations,
        &body,
        &words[copied..],
    ] {
        out.extend_from_slice(part);
    }
    *words = out;
}

fn first_type(globals: &[u32]) -> usize {
    let mut at = 0;
    while at < globals.len() && !matches!(globals[at] & 65535, 19..=39) {
        at += ((globals[at] >> 16) as usize).max(1);
    }
    at
}

#[cfg(test)]
fn module(tail: &[(u32, &[u32])]) -> Vec<u32> {
    // A block of 8-byte elements, bound at 7 of the first set.
    let head: &[(u32, &[u32])] = &[
        (17, &[1]),
        (14, &[0, 1]),
        (71, &[2, 34, 0]),
        (71, &[2, 33, 7]),
        (71, &[3, 6, 8]),
        (19, &[5]),
        (33, &[6, 5]),
        (21, &[7, 32, 0]),
        (23, &[8, 7, 2]),
        (29, &[3, 8]),
        (30, &[4, 3]),
        (32, &[11, 12, 4]),
        (32, &[12, 12, 8]),
        (43, &[7, 13, 0]),
        (59, &[11, 2, 12]),
        (54, &[5, 1, 0, 6]),
        (248, &[14]),
    ];
    let mut words = vec![0x07230203, 0x10300, 0, 40, 0];
    for (op, args) in head.iter().chain(tail) {
        emit(&mut words, *op, args);
    }
    words
}

#[test]
fn pushed_starts_move_every_access_and_fold_to_nothing() {
    let slots = [Slot {
        binding: 7,
        count: 1,
        at: 2,
    }];
    let mut words = module(&[
        (68, &[7, 16, 2, 0]),
        (65, &[12, 17, 2, 13, 16]),
        (61, &[8, 18, 17]),
        (253, &[]),
        (56, &[]),
    ]);
    let mut units = [0];
    survey(&words, &slots, &mut units);
    assert_eq!(units, [2], "words in an element");
    lower(&mut words, &slots, 32, 3);
    let mut ops = Vec::new();
    let mut pos = 5;
    while pos < words.len() {
        let n = (words[pos] >> 16) as usize;
        ops.push((words[pos] & 65535, words[pos + 1..pos + n].to_vec()));
        pos += n;
    }
    let find = |code: u32| ops.iter().filter(move |o| o.0 == code).map(|o| &o.1);
    // Without a value for this constant the mask is zero and so is the start.
    let mask = find(50).next().unwrap();
    assert_eq!((find(50).count(), mask[2]), (1, 0));
    assert!(find(71).any(|o| o[..] == [mask[1], 1, SPEC_ID]));
    assert!(find(72).any(|o| o[2..] == [35, 32]), "after the constants");
    let start = find(199).find(|o| o[3] == mask[1]).unwrap()[1];
    // The start counts words, and this shader indexes pairs of them.
    let biases: Vec<_> = find(194).filter(|o| o[2] == start).map(|o| o[1]).collect();
    assert_eq!(biases.len(), 2, "the length and the element");
    let length = find(68).next().unwrap()[1];
    assert!(find(130).any(|o| o[1..] == [16, length, biases[0]]));
    let sum = find(128).find(|o| o[3] == biases[1]).unwrap()[1];
    let moved = find(12).find(|o| o[4] == sum).unwrap()[1];
    assert!(find(65).any(|o| o[..] == [12, 17, 2, 13, moved]));
}

#[test]
fn one_stage_that_cannot_move_a_view_fixes_it_for_all() {
    let slots = [Slot {
        binding: 7,
        count: 1,
        at: 0,
    }];
    let good = module(&[(68, &[7, 16, 2, 0]), (253, &[]), (56, &[])]);
    let copied = module(&[(83, &[11, 16, 2]), (253, &[]), (56, &[])]);
    for order in [[&good, &copied], [&copied, &good]] {
        let mut units = [0];
        for words in order {
            survey(words, &slots, &mut units);
        }
        assert_eq!(units, [FIXED]);
    }
    let mut other = good.clone();
    let slots = [Slot {
        binding: 6,
        ..slots[0]
    }];
    let mut units = [0];
    survey(&other, &slots, &mut units);
    lower(&mut other, &slots, 16, 4);
    assert_eq!((units, &other), ([0], &good), "a slot of another stage");
}
