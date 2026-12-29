use super::{
    bounds::Bounds,
    instructions::{GLSL, Ids, emit},
};
use crate::hash::Numbers;

// A D3D12 heap may have a million addresses even when only a few views
// are resident. Keep descriptor arrays dense on devices with smaller sets.
// The first 4096 words select a page, the next 256 per page select a view.
const DIRECTORY: usize = 4096;
const PAGE: usize = 256;
// D3D12 starts a buffer view at any element, while the device wants aligned
// offsets. A map entry carries the elements that precede the view above the
// array element: words of a storage buffer, texels of a texel buffer.
const SKEW: u32 = 26;
// A sampler heap that shaders can see holds at most 2048 descriptors.
pub(super) const SAMPLERS: u32 = 2048;

/// How a shader finds the array element of a heap index.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Lookup {
    /// Through a directory, for the maps that each draw builds.
    Paged,
    /// One word per index, and a last one for any index past the heap.
    Clamped,
    /// The same, on a device that reads zero past the end of a buffer.
    Flat,
}

pub(super) fn insert(map: &mut Vec<u32>, index: u32, dense: u32) {
    if map.is_empty() {
        map.resize(DIRECTORY, 0);
    }
    let page = index as usize / PAGE;
    if map[page] == 0 {
        map[page] = map.len() as u32;
        map.resize(map.len() + PAGE, 0);
    }
    let word = map[page] as usize + index as usize % PAGE;
    map[word] = dense;
}

// A missing page must never read a directory word as an array element.
pub(super) fn empty_page(map: &mut Vec<u32>) {
    if map.is_empty() {
        map.resize(DIRECTORY, 0);
    }
    let base = map.len() as u32;
    map.resize(map.len() + PAGE, 0);
    for word in &mut map[..DIRECTORY] {
        if *word == 0 {
            *word = base;
        }
    }
}

// The input was checked by link(). Rewrite only the first index of access
// chains rooted at a runtime descriptor array, never a buffer byte offset.
// The arrays in `direct` hold each descriptor at its heap index. Their size is
// a power of two, and the index wraps around it.
pub(super) fn lower(
    words: &mut Vec<u32>,
    bindings: &[(u32, u32)],
    skewed: &[u32],
    direct: &[(u32, u32)],
    lookup: Lookup,
) -> Result<(), String> {
    if bindings.is_empty() {
        return Ok(());
    }
    let mut vars = Vec::new();
    let mut indexed = Vec::new();
    let mut declarations = Vec::new();
    let mut decorations = Vec::new();
    let mut bound = words[3];
    let mut id = || {
        let value = bound;
        bound += 1;
        value
    };
    let mut uint = 0;
    let mut types = 0;
    let mut first_fn = 0;
    let mut model = 0;
    let mut pos = 5;
    let mut nonuniform = Ids::<bool>::of(words);
    let mut starts = Starts::default();
    while pos < words.len() {
        let n = (words[pos] >> 16) as usize;
        if n == 0 || pos + n > words.len() {
            return Err("invalid SPIR-V heap instruction".into());
        }
        let op = &words[pos..pos + n];
        match (op[0] & 65535, op) {
            (71, [_, var, 33, b]) => {
                if let Some(&(_, table)) = bindings.iter().find(|(slot, _)| slot == b) {
                    indexed.push(*var);
                    if skewed.contains(b) {
                        starts.vars.push(*var);
                    }
                    let size = direct.iter().find(|(binding, _)| binding == b);
                    let map = id();
                    vars.push((*var, map, size.map(|(_, size)| size - 1)));
                    if size.is_none() {
                        emit(&mut decorations, 71, &[map, 34, 1]);
                        emit(&mut decorations, 71, &[map, 33, table]);
                    }
                }
            }
            (71, [_, var, 5300]) => nonuniform.set(*var, true),
            (71, [_, array, 6, stride]) => {
                starts.strides.insert(*array, *stride);
            }
            // A runtime array or a pointer to a block takes the stride inside.
            (29 | 30, [_, id, inner, ..]) | (32, [_, id, _, inner]) => {
                if let Some(&stride) = starts.strides.get(inner) {
                    starts.strides.entry(*id).or_insert(stride);
                }
            }
            (11, [_, id, name @ ..]) if name == GLSL => {
                starts.glsl = *id;
            }
            (14, _) => model = pos,
            (54, _) => {
                first_fn = pos;
                break;
            }
            (21, [_, t, 32, 0]) => uint = *t,
            _ => {}
        }
        if types == 0 && matches!(op[0] & 65535, 19..=39) {
            types = pos;
        }
        pos += n;
    }
    // DescriptorSet may precede Binding.
    let mut at = 5;
    while at < first_fn {
        let n = (words[at] >> 16) as usize;
        if n == 4
            && words[at] & 65535 == 71
            && words[at + 2] == 34
            && indexed.contains(&words[at + 1])
        {
            words[at + 3] = 1;
        }
        at += n;
    }
    if vars.is_empty() {
        return Ok(());
    }
    if first_fn == 0 || types == 0 || words[1] > 0x10300 {
        return Err("unexpected SPIR-V heap module version or section order".into());
    }
    if uint == 0 {
        uint = id();
        emit(&mut declarations, 21, &[uint, 32]);
    }
    let (array, block, ptr, scalar) = (id(), id(), id(), id());
    emit(&mut decorations, 71, &[array, 6, 4]); // ArrayStride
    emit(&mut decorations, 71, &[block, 2]); // Block
    emit(&mut decorations, 72, &[block, 0, 35, 0]); // Offset
    emit(&mut decorations, 72, &[block, 0, 24]); // NonWritable
    emit(&mut declarations, 29, &[array, uint]);
    emit(&mut declarations, 30, &[block, array]);
    emit(&mut declarations, 32, &[ptr, 12, block]);
    emit(&mut declarations, 32, &[scalar, 12, uint]);
    let (zero, shift, mask) = (id(), id(), id());
    for (var, value) in [(zero, 0), (shift, 8), (mask, 255)] {
        emit(&mut declarations, 43, &[uint, var, value]);
    }
    let (skew_shift, skew_mask) = (id(), id());
    let one = id();
    let clamped = lookup == Lookup::Clamped;
    if clamped {
        emit(&mut declarations, 43, &[uint, one, 1]);
    }
    let import = (clamped || !starts.vars.is_empty()) && starts.glsl == 0;
    if import {
        starts.glsl = id();
    }
    if !starts.vars.is_empty() {
        emit(&mut declarations, 43, &[uint, skew_shift, SKEW]);
        emit(&mut declarations, 43, &[uint, skew_mask, (1 << SKEW) - 1]);
        for (i, number) in SHIFTS.into_iter().enumerate() {
            starts.shifts[i] = id();
            emit(&mut declarations, 43, &[uint, starts.shifts[i], number]);
        }
    }
    // A direct array has the mask of its index in place of the map.
    for &(_, map, wrap) in &vars {
        match wrap {
            Some(mask) => emit(&mut declarations, 43, &[uint, map, mask]),
            None => emit(&mut declarations, 59, &[ptr, map, 12]),
        }
    }
    if !starts.vars.is_empty() {
        starts.bounds = Bounds::of(words);
    }
    let mut body = Vec::with_capacity((words.len() - first_fn) * 5 / 4);
    // Up to where the body has what the module had.
    let mut copied = first_fn;
    while pos < words.len() {
        let n = (words[pos] >> 16) as usize;
        if n == 0 || pos + n > words.len() {
            return Err("truncated SPIR-V function".into());
        }
        let op = &words[pos..pos + n];
        if matches!(op[0] & 65535, 65 | 66)
            && n >= 5
            && let Some(&(_, map, wrap)) = vars.iter().find(|var| var.0 == op[3])
        {
            body.extend_from_slice(&words[copied..pos]);
            copied = pos + 5;
            let (idx, element) = (id(), id());
            emit(&mut body, 124, &[uint, idx, op[4]]); // Bitcast signed indices too
            if wrap.is_some() {
                emit(&mut body, 199, &[uint, element, idx, map]);
            } else {
                let offset = match lookup {
                    Lookup::Flat => idx,
                    Lookup::Clamped => {
                        let (words, last, inside) = (id(), id(), id());
                        emit(&mut body, 68, &[uint, words, map, 0]);
                        emit(&mut body, 130, &[uint, last, words, one]);
                        emit(&mut body, 12, &[uint, inside, starts.glsl, 38, idx, last]); // UMin
                        inside
                    }
                    Lookup::Paged => {
                        let (high, low, base_ptr, base, offset) = (id(), id(), id(), id(), id());
                        emit(&mut body, 194, &[uint, high, idx, shift]);
                        emit(&mut body, 199, &[uint, low, idx, mask]);
                        emit(&mut body, 65, &[scalar, base_ptr, map, zero, high]);
                        emit(&mut body, 61, &[uint, base, base_ptr]);
                        emit(&mut body, 128, &[uint, offset, base, low]);
                        offset
                    }
                };
                let element_ptr = id();
                emit(&mut body, 65, &[scalar, element_ptr, map, zero, offset]);
                emit(&mut body, 61, &[uint, element, element_ptr]);
            }
            // MoltenVK splices an inlined load into the argument buffer's
            // member name in OpArrayLength. Materialize the remapped scalar
            // after the page lookup, just as prepare_metal does before linking.
            #[cfg(target_os = "macos")]
            let element = {
                let copy = id();
                emit(&mut body, 83, &[uint, copy, element]);
                copy
            };
            let element = if starts.vars.contains(&op[3]) {
                if n != 5 {
                    return Err("unexpected SPIR-V buffer access chain".into());
                }
                let (skew, plain) = (id(), id());
                emit(&mut body, 194, &[uint, skew, element, skew_shift]);
                emit(&mut body, 199, &[uint, plain, element, skew_mask]);
                starts.values.insert(op[2], (skew, op[1]));
                plain
            } else {
                element
            };
            if nonuniform.get(op[4]) {
                emit(&mut decorations, 71, &[element, 5300]);
            }
            body.extend_from_slice(&op[..4]);
            body.push(element);
        } else if let Some(access) = starts.find(op) {
            body.extend_from_slice(&words[copied..pos]);
            copied = pos + n;
            starts.lower(&mut body, op, access, uint, &mut id);
        }
        pos += n;
    }
    let mut name = Vec::new();
    if import {
        name.extend([6 << 16 | 11, starts.glsl]);
        name.extend(GLSL);
    }
    // The name goes where the memory model is, which comes before the types.
    let model = if import { model } else { types };
    let mut out = Vec::with_capacity(
        words.len() - copied
            + body.len()
            + first_fn
            + name.len()
            + decorations.len()
            + declarations.len(),
    );
    for part in [
        &words[..model],
        &name,
        &words[model..types],
        &decorations,
        &words[types..first_fn],
        &declarations,
        &body,
        &words[copied..],
    ] {
        out.extend_from_slice(part);
    }
    out[3] = bound;
    *words = out;
    Ok(())
}

/// Moves accesses past the elements that precede an unaligned view.
#[derive(Default)]
pub(super) struct Starts {
    vars: Vec<u32>,
    pub(super) glsl: u32,
    pub(super) shifts: [u32; 4],
    pub(super) strides: Numbers<u32, u32>,
    // Block pointers, texel pointers and loaded texel buffers with their skew
    // and the pointer type that led to them.
    pub(super) values: Numbers<u32, (u32, u32)>,
    pub(super) bounds: Bounds,
}

// The most elements that can precede a view: a pushed byte of words, each with
// four elements of one byte.
const MOST: u32 = 255 * 4;

/// The skew of a storage buffer counts words. Its bit five is two bytes more,
/// where a structure of halves starts in the middle of a word. The numbers are
/// the place of that bit, the shifts for two and four elements, and the mask of
/// the halves that the words make.
pub(super) const SHIFTS: [u32; 4] = [5, 1, 2, 62];

/// An access that has to move: the operand that indexes the buffer, or zero for
/// its length, the elements before the view and the pointer that led to it.
#[derive(Clone, Copy)]
pub(super) struct Access {
    index: usize,
    skew: u32,
    pointer: u32,
}

impl Starts {
    /// Whether this instruction has to move. A load passes on what it loads.
    #[inline]
    pub(super) fn find(&mut self, op: &[u32]) -> Option<Access> {
        // The operand that names the buffer, then the one that indexes it.
        let (at, index) = match (op[0] & 65535, op.len()) {
            (61, 4..) if !self.values.is_empty() => {
                if let Some(&value) = self.values.get(&op[3]) {
                    self.values.insert(op[2], value);
                }
                return None;
            }
            (65 | 66, 6..) => (3, 5),
            (60 | 95 | 98 | 313 | 320, 5..) => (3, 4),
            (99, 4..) => (1, 2),
            (68, 5) | (104, 4) => (3, 0),
            _ => return None,
        };
        let &(skew, pointer) = self.values.get(&op[at])?;
        Some(Access {
            index,
            skew,
            pointer,
        })
    }

    pub(super) fn lower(
        &self,
        body: &mut Vec<u32>,
        op: &[u32],
        access: Access,
        uint: u32,
        id: &mut impl FnMut() -> u32,
    ) {
        let Access {
            index,
            skew,
            pointer,
        } = access;
        // Texel buffers count texels and have no stride.
        let shift = |k: usize| self.shifts[k];
        let bias = match self.strides.get(&pointer) {
            None | Some(4) => skew,
            Some(2) => {
                let [twice, words, half, bias] = [(); 4].map(|()| id());
                emit(body, 196, &[uint, twice, skew, shift(1)]);
                emit(body, 199, &[uint, words, twice, shift(3)]);
                emit(body, 194, &[uint, half, skew, shift(0)]);
                emit(body, 197, &[uint, bias, words, half]);
                bias
            }
            Some(&stride) => {
                let (code, by) = match stride {
                    1 => (196, shift(2)),
                    8 => (194, shift(1)),
                    _ => (194, shift(2)),
                };
                let bias = id();
                emit(body, code, &[uint, bias, skew, by]);
                bias
            }
        };
        if index == 0 {
            let total = id();
            body.extend([op[0], op[1], total]);
            body.extend_from_slice(&op[3..]);
            emit(body, 130, &[op[1], op[2], total, bias]);
            return;
        }
        // An index past the end must not wrap into the elements before the view.
        let (plain, sum) = (id(), id());
        emit(body, 124, &[uint, plain, op[index]]);
        emit(body, 128, &[uint, sum, plain, bias]);
        let moved = if self.bounds.takes(op[index], MOST) {
            sum
        } else {
            let moved = id();
            emit(body, 12, &[uint, moved, self.glsl, 41, sum, plain]); // UMax
            moved
        };
        body.extend_from_slice(&op[..index]);
        body.push(moved);
        body.extend_from_slice(&op[index + 1..]);
    }
}

#[test]
fn sparse_heap_lookup_does_not_allocate_unused_pages() {
    let mut map = Vec::new();
    for (index, value) in [(0, 2), (999998, 0), (999999, 1), (511, 3)] {
        insert(&mut map, index, value);
    }
    assert_eq!(map.len(), DIRECTORY + 3 * PAGE);
    for (i, value) in [(0, 2), (999998, 0), (999999, 1), (511, 3)] {
        assert_eq!(map[map[i >> 8] as usize + (i & 255)], value);
    }
}

#[test]
fn a_structure_of_halves_starts_in_the_middle_of_a_word() {
    let mut starts = Starts {
        shifts: [101, 102, 103, 104],
        ..Default::default()
    };
    starts.strides.insert(3, 2);
    let access = Access {
        index: 5,
        skew: 20,
        pointer: 3,
    };
    let (mut body, mut last) = (Vec::new(), 200);
    let chain = [6 << 16 | 65, 10, 11, 12, 13, 30];
    starts.lower(&mut body, &chain, access, 7, &mut || {
        last += 1;
        last
    });
    for (words, half) in (0..32).flat_map(|words| [(words, 0), (words, 1)]) {
        let mut values: Numbers<u32, u32> = (101..).zip(SHIFTS).collect();
        values.extend([(20, words | half << 5), (30, 1000)]);
        let mut rest = &body[..];
        while rest[0] & 65535 != 65 {
            let (op, next) = rest.split_at((rest[0] >> 16) as usize);
            let value = |at: usize| values[&op[at]];
            let result = match op[0] & 65535 {
                12 => value(5).max(value(6)),
                124 => value(3),
                128 => value(3) + value(4),
                194 => value(3) >> value(4),
                196 => value(3) << value(4),
                197 => value(3) | value(4),
                199 => value(3) & value(4),
                code => panic!("unexpected instruction {code}"),
            };
            values.insert(op[2], result);
            rest = next;
        }
        assert_eq!(values[&rest[5]], 1000 + 2 * words + half);
    }
}

#[test]
fn lookups_and_unaligned_views_move_the_index() -> Result<(), String> {
    let ops: &[(u32, &[u32])] = &[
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
        (29, &[9, 4]),
        (32, &[10, 12, 9]),
        (32, &[11, 12, 4]),
        (32, &[12, 12, 8]),
        (43, &[7, 13, 0]),
        (59, &[10, 2, 12]),
        (54, &[5, 1, 0, 6]),
        (248, &[14]),
        (65, &[11, 15, 2, 13]),
        (68, &[7, 16, 15, 0]),
        (65, &[12, 17, 15, 13, 16]),
        (61, &[8, 18, 17]),
        (253, &[]),
        (56, &[]),
    ];
    let module = |skewed: &[u32], direct: &[(u32, u32)], lookup| {
        let mut words = vec![0x07230203, 0x10300, 0, 19, 0];
        for (code, operands) in ops {
            emit(&mut words, *code, operands);
        }
        lower(&mut words, &[(7, 8)], skewed, direct, lookup)?;
        let mut list = Vec::new();
        let mut rest = &words[5..];
        while let Some(&op) = rest.first() {
            let (inst, next) = rest.split_at((op >> 16) as usize);
            list.push((op & 65535, inst[1..].to_vec()));
            rest = next;
        }
        Ok::<_, String>(list)
    };
    // Aligned devices keep the accesses as they are.
    let plain = module(&[], &[], Lookup::Paged)?;
    assert!(plain.contains(&(65, vec![12, 17, 15, 13, 16])));
    assert!(!plain.iter().any(|(code, _)| *code == 12));

    // A flat map takes a single load, and only the clamped one reads its length.
    let loads = |list: &[(u32, Vec<u32>)]| list.iter().filter(|(code, _)| *code == 61).count();
    let flat = module(&[], &[], Lookup::Flat)?;
    let clamped = module(&[], &[], Lookup::Clamped)?;
    assert_eq!([&plain, &flat, &clamped].map(|m| loads(m)), [3, 2, 2]);
    assert!(!flat.iter().any(|(code, _)| *code == 12));
    let min = clamped.iter().find(|(code, _)| *code == 12);
    let min = &min.ok_or("missing clamp")?.1;
    assert_eq!(min[3], 38);
    assert!(clamped.iter().any(|(c, w)| *c == 130 && w[1] == min[5]));
    assert!(clamped.iter().any(|(c, w)| *c == 65 && w[4..] == [min[1]]));

    // A direct array needs no map at all.
    let direct = module(&[], &[(7, SAMPLERS)], Lookup::Flat)?;
    assert_eq!(loads(&direct), 1);
    assert!(!direct.iter().any(|(c, w)| *c == 71 && w[1..] == [33, 8]));
    let last = direct.iter().find(|(c, w)| *c == 43 && w[2] == 2047);
    let last = last.ok_or("missing last sampler")?.1[1];
    assert!(direct.iter().any(|(c, w)| *c == 199 && w[3] == last));

    let list = module(&[7], &[], Lookup::Paged)?;
    let find = |code: u32, at: usize, id: u32| {
        let found = list.iter().find(|(c, w)| *c == code && w[at] == id);
        found
            .map(|(_, w)| w.clone())
            .ok_or(format!("missing {code} {id}"))
    };
    let length = find(130, 1, 16)?;
    assert_eq!(find(68, 1, length[2])?[2..], [15, 0]);
    let halved = find(194, 1, length[3])?; // uint2 elements hold two words
    let access = find(65, 1, 17)?;
    assert_eq!(access[..4], [12, 17, 15, 13]);
    let moved = find(12, 1, access[4])?;
    assert_eq!(moved[3], 41);
    let sum = find(128, 1, moved[4])?;
    assert_eq!(find(124, 1, sum[2])?[2], 16);
    assert_eq!(find(194, 1, sum[3])?[2], halved[2]);
    assert!(list.iter().any(|(code, w)| *code == 11 && w[0] == moved[2]));
    Ok(())
}
