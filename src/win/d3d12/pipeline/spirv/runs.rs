// A shader reads a structure from a buffer one word at a time, because the
// offset is only known to be a multiple of four. Some compilers issue every
// one of those reads and wait for each, so a dispatch spends more time on its
// constants than on its work. Read words that are close together with a single
// vector instead.
//
// The array of vectors has a stride of one word, which SPIR-V validation
// rejects because its elements overlap. Only use it on a device that takes any
// word as the start of a vector and bounds each component by itself.
use super::instructions::{emit, ops};
use crate::hash::Numbers;
use std::collections::BTreeMap;

const NON_UNIFORM: u32 = 5300;
const STORAGE_BUFFER: u32 = 12;

/// A read of one word.
struct Read {
    at: usize,
    id: u32,
    /// Its words after the opcode: type, id, buffer, indices.
    chain: Vec<u32>,
    offset: u32,
}

/// Words of one buffer that nobody writes, at fixed distances of each other
/// and in one block. A second variable for a buffer that the shader writes
/// would have to be declared as an alias of the first, and so would the first.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    buffer: u32,
    lead: Vec<u32>,
    terms: Vec<Term>,
    ty: u32,
    block: u32,
}

/// Part of an index that is not a constant.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Term {
    Id(u32),
    /// Bytes to words.
    Shifted(Vec<Term>),
}

struct Module<'a> {
    ops: Vec<&'a [u32]>,
    /// The instruction of each id.
    of: Numbers<u32, usize>,
    strides: Numbers<u32, u32>,
    read_only: Vec<u32>,
    apart: Vec<u32>,
}

impl<'a> Module<'a> {
    fn new(words: &'a [u32]) -> Self {
        let mut m = Module {
            ops: ops(words).collect(),
            of: Numbers::default(),
            strides: Numbers::default(),
            read_only: Vec::new(),
            apart: Vec::new(),
        };
        for (i, op) in m.ops.iter().enumerate() {
            match (op[0] & 65535, &op[1..]) {
                (71, &[id, 6, stride]) => {
                    m.strides.insert(id, stride);
                }
                (71, &[id, 24]) | (72, &[id, 0, 24]) => m.read_only.push(id),
                (71, &[id, NON_UNIFORM]) => m.apart.push(id),
                (21..=32, &[id, ..]) => {
                    m.of.insert(id, i);
                }
                (43 | 59 | 61 | 65 | 124 | 128 | 194, &[_, id, ..]) => {
                    m.of.insert(id, i);
                }
                _ => (),
            }
        }
        m
    }

    fn get(&self, id: u32) -> (u32, &'a [u32]) {
        self.of.get(&id).map_or((0, &[]), |&i| {
            let op = self.ops[i];
            (op[0] & 65535, &op[1..])
        })
    }

    fn split(&self, id: u32, depth: u32) -> (Vec<Term>, u32) {
        let other = || (vec![Term::Id(id)], 0);
        if depth == 0 {
            return other();
        }
        match self.get(id) {
            (43, &[_, _, n]) => (Vec::new(), n),
            (124, &[_, _, a]) => self.split(a, depth - 1),
            (128, &[_, _, a, b]) => {
                let (mut terms, n) = self.split(a, depth - 1);
                let (more, k) = self.split(b, depth - 1);
                terms.extend(more);
                terms.sort();
                (terms, n.wrapping_add(k))
            }
            (194, &[_, _, a, by]) if matches!(self.get(by), (43, &[_, _, 2])) => {
                let (terms, n) = self.split(a, depth - 1);
                // The sum of the bytes can wrap only where nothing is in bounds.
                if n % 4 == 0 && n < 1 << 31 {
                    (vec![Term::Shifted(terms)], n / 4)
                } else {
                    other()
                }
            }
            _ => other(),
        }
    }

    /// The struct of a storage buffer that is an array of words, the element
    /// type of that array, and the array of descriptors if there is one.
    fn words(&self, buffer: u32) -> Option<(u32, u32, Option<u32>)> {
        let (59, &[pointer, _, STORAGE_BUFFER]) = self.get(buffer) else {
            return None;
        };
        let (32, &[_, _, mut block]) = self.get(pointer) else {
            return None;
        };
        let mut array = None;
        if let (28 | 29, &[_, element, ..]) = self.get(block) {
            array = Some(block);
            block = element;
        }
        let (30, &[_, member]) = self.get(block) else {
            return None;
        };
        let (29, &[_, word]) = self.get(member) else {
            return None;
        };
        let scalar = matches!(self.get(word), (21, &[_, 32, _]) | (22, &[_, 32]));
        (scalar && self.strides.get(&member) == Some(&4)).then_some((block, word, array))
    }

    fn reads(&self) -> BTreeMap<Place, Vec<Read>> {
        let mut found: BTreeMap<Place, Vec<Read>> = BTreeMap::new();
        let mut block = 0;
        for (at, op) in self.ops.iter().enumerate() {
            match (op[0] & 65535, &op[1..]) {
                (248, &[id]) => block = id,
                (61, &[ty, id, pointer]) => {
                    let (65, chain) = self.get(pointer) else {
                        continue;
                    };
                    let &[_, _, buffer, ref indices @ ..] = chain else {
                        continue;
                    };
                    let Some((fields, word, array)) = self.words(buffer) else {
                        continue;
                    };
                    let Some((&index, lead)) = indices.split_last() else {
                        continue;
                    };
                    let fixed =
                        self.read_only.contains(&fields) || self.read_only.contains(&buffer);
                    if !fixed || word != ty || lead.len() != 1 + usize::from(array.is_some()) {
                        continue;
                    }
                    let (terms, offset) = self.split(index, 16);
                    let place = Place {
                        buffer,
                        lead: lead.to_vec(),
                        terms,
                        ty,
                        block,
                    };
                    found.entry(place).or_default().push(Read {
                        at,
                        id,
                        chain: chain.to_vec(),
                        offset,
                    });
                }
                _ => (),
            }
        }
        found
    }
}

/// What the module gains before its first function.
struct Globals {
    next: u32,
    code: Vec<u32>,
    decorations: Vec<u32>,
    uint: Option<u32>,
    constants: Numbers<u32, u32>,
    vectors: Numbers<(u32, u32), u32>,
    /// Pointers to the buffer and to the vector, by descriptor array and width.
    types: Numbers<(u32, u32), (u32, u32)>,
    /// Variables by buffer and width.
    buffers: BTreeMap<(u32, u32), u32>,
}

impl Globals {
    fn id(&mut self) -> u32 {
        self.next += 1;
        self.next - 1
    }

    fn constant(&mut self, n: u32) -> Option<u32> {
        let uint = self.uint?;
        if let Some(&id) = self.constants.get(&n) {
            return Some(id);
        }
        let id = self.id();
        emit(&mut self.code, 43, &[uint, id, n]);
        self.constants.insert(n, id);
        Some(id)
    }

    /// The variable, the pointer and the vector to read `n` words of `buffer`.
    fn buffer(&mut self, m: &Module, buffer: u32, n: u32) -> Option<(u32, u32, u32)> {
        let (block, word, array) = m.words(buffer)?;
        let vector = match self.vectors.get(&(word, n)) {
            Some(&id) => id,
            None => {
                let id = self.id();
                emit(&mut self.code, 23, &[id, word, n]);
                self.vectors.insert((word, n), id);
                id
            }
        };
        let key = (array.unwrap_or(block), n);
        let (to_buffer, to_vector) = match self.types.get(&key) {
            Some(&ids) => ids,
            None => {
                let [run, fields, to_buffer, to_vector] = [(); 4].map(|()| self.id());
                emit(&mut self.code, 29, &[run, vector]);
                emit(&mut self.code, 30, &[fields, run]);
                let mut top = fields;
                if let Some(array) = array {
                    let (kind, shape) = m.get(array);
                    top = self.id();
                    let shape: Vec<_> = [top, fields].iter().chain(&shape[2..]).copied().collect();
                    emit(&mut self.code, kind, &shape);
                }
                emit(&mut self.code, 32, &[to_buffer, STORAGE_BUFFER, top]);
                emit(&mut self.code, 32, &[to_vector, STORAGE_BUFFER, vector]);
                emit(&mut self.decorations, 71, &[run, 6, 4]);
                emit(&mut self.decorations, 71, &[fields, 2]);
                emit(&mut self.decorations, 72, &[fields, 0, 35, 0]);
                self.types.insert(key, (to_buffer, to_vector));
                (to_buffer, to_vector)
            }
        };
        let variable = match self.buffers.get(&(buffer, n)) {
            Some(&id) => id,
            None => {
                let id = self.id();
                emit(&mut self.code, 59, &[to_buffer, id, STORAGE_BUFFER]);
                for op in m
                    .ops
                    .iter()
                    .filter(|op| op[0] & 65535 == 71 && op[1] == buffer)
                {
                    let copy: Vec<_> = [id].iter().chain(&op[2..]).copied().collect();
                    emit(&mut self.decorations, 71, &copy);
                }
                self.buffers.insert((buffer, n), id);
                id
            }
        };
        Some((variable, to_vector, vector))
    }
}

pub(super) fn lower(words: &mut Vec<u32>) {
    let m = Module::new(words);
    let mut g = Globals {
        next: words[3],
        code: Vec::new(),
        decorations: Vec::new(),
        uint: None,
        constants: Numbers::default(),
        vectors: Numbers::default(),
        types: Numbers::default(),
        buffers: BTreeMap::new(),
    };
    for op in &m.ops {
        match (op[0] & 65535, &op[1..]) {
            (21, &[id, 32, 0]) => g.uint = Some(id),
            (23, &[id, word, n]) => {
                g.vectors.insert((word, n), id);
            }
            (43, &[ty, id, n]) if Some(ty) == g.uint => {
                g.constants.insert(n, id);
            }
            _ => (),
        }
    }
    // What comes before an instruction, and what takes its place.
    let mut before: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
    let mut instead: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
    for (place, mut reads) in m.reads() {
        reads.sort_by_key(|r| (r.offset, r.at));
        let mut rest = &reads[..];
        while let Some(low) = rest.first().map(|r| r.offset) {
            let near = rest.partition_point(|r| r.offset - low < 4);
            let (run, tail) = rest.split_at(near);
            rest = tail;
            let n = run[near - 1].offset - low + 1;
            let first = run.iter().min_by_key(|r| r.at).unwrap();
            if n == 1 {
                continue;
            }
            let Some((buffer, pointer, vector)) = g.buffer(&m, place.buffer, n) else {
                return;
            };
            let code = before.entry(first.at).or_default();
            let mut index = first.chain[first.chain.len() - 1];
            if first.offset != low {
                let (Some(back), Some(uint)) = (g.constant(low.wrapping_sub(first.offset)), g.uint)
                else {
                    return;
                };
                let sum = g.id();
                emit(code, 128, &[uint, sum, index, back]);
                index = sum;
            }
            let (chain, value) = (g.id(), g.id());
            let mut args = vec![pointer, chain, buffer];
            args.extend(&place.lead);
            args.push(index);
            emit(code, 65, &args);
            emit(code, 61, &[vector, value, chain]);
            // A descriptor that differs between invocations stays marked so.
            if run.iter().any(|r| m.apart.contains(&r.chain[1])) {
                emit(&mut g.decorations, 71, &[chain, NON_UNIFORM]);
                emit(&mut g.decorations, 71, &[value, NON_UNIFORM]);
            }
            for r in run {
                let out = instead.entry(r.at).or_default();
                emit(out, 81, &[place.ty, r.id, value, r.offset - low]);
            }
        }
    }
    if instead.is_empty() {
        return;
    }
    let listed = words[1] >= 0x10400;
    let mut code = words[..5].to_vec();
    code.reserve(words.len() + g.code.len() + g.decorations.len());
    code[3] = g.next;
    let (mut decorated, mut declared) = (false, false);
    for (at, op) in m.ops.iter().enumerate() {
        match op[0] & 65535 {
            71 | 72 if !decorated => {
                code.extend_from_slice(&g.decorations);
                decorated = true;
            }
            54 if !declared => {
                code.extend_from_slice(&g.code);
                declared = true;
            }
            // From SPIR-V 1.4 an entry point lists every variable.
            15 if listed => {
                let args: Vec<_> = op[1..].iter().chain(g.buffers.values()).copied().collect();
                emit(&mut code, 15, &args);
                continue;
            }
            _ => (),
        }
        if let Some(more) = before.get(&at) {
            code.extend_from_slice(more);
        }
        code.extend_from_slice(instead.get(&at).map_or(op, |v| v));
    }
    *words = code;
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORD: u32 = 1;
    const BUFFER: u32 = 20;

    /// Reads words of one buffer at `base + offsets`, with the bytes shifted
    /// down as the converter does it, and stores each with an opcode of its own.
    fn module(version: u32, read_only: bool, offsets: &[u32]) -> Vec<u32> {
        let mut w = vec![0x07230203, version, 0, 200, 0];
        emit(&mut w, 15, &[5, 9, 0x6e69616d, 0, BUFFER]);
        emit(&mut w, 71, &[2, 6, 4]);
        emit(&mut w, 71, &[3, 2]);
        emit(&mut w, 72, &[3, 0, 35, 0]);
        if read_only {
            emit(&mut w, 72, &[3, 0, 24]);
        }
        emit(&mut w, 71, &[BUFFER, 33, 7]);
        emit(&mut w, 21, &[WORD, 32, 0]);
        emit(&mut w, 29, &[2, WORD]);
        emit(&mut w, 30, &[3, 2]);
        emit(&mut w, 32, &[4, 12, 3]);
        emit(&mut w, 32, &[5, 12, WORD]);
        emit(&mut w, 43, &[WORD, 10, 0]);
        emit(&mut w, 43, &[WORD, 11, 2]);
        for (i, n) in offsets.iter().enumerate() {
            emit(&mut w, 43, &[WORD, 30 + i as u32, *n]);
        }
        emit(&mut w, 59, &[4, BUFFER, 12]);
        emit(&mut w, 54, &[7, 9, 0, 8]);
        emit(&mut w, 248, &[25]);
        emit(&mut w, 1, &[WORD, 26]); // An index that nobody knows.
        for i in 0..offsets.len() as u32 {
            let id = 60 + 10 * i;
            emit(&mut w, 128, &[WORD, id, 26, 30 + i]);
            emit(&mut w, 194, &[WORD, id + 1, id, 11]);
            emit(&mut w, 65, &[5, id + 2, BUFFER, 10, id + 1]);
            emit(&mut w, 61, &[WORD, id + 3, id + 2]);
            emit(&mut w, 400, &[id + 3]);
        }
        emit(&mut w, 253, &[]);
        emit(&mut w, 56, &[]);
        w
    }

    fn all(w: &[u32], code: u32) -> Vec<Vec<u32>> {
        ops(w)
            .filter(|op| op[0] & 65535 == code)
            .map(|op| op[1..].to_vec())
            .collect()
    }

    #[test]
    fn neighbours_share_one_read_that_starts_at_the_lowest() {
        let mut w = module(0x10300, true, &[24, 16, 28, 20, 40, 48, 200]);
        lower(&mut w);
        // Four words, then two with a gap between them, and one alone.
        let widths: Vec<_> = all(&w, 23).iter().map(|v| v[2]).collect();
        assert_eq!(widths, [4, 3]);
        assert_eq!(all(&w, 61).len(), 3);
        let parts: Vec<_> = all(&w, 81).iter().map(|e| (e[1], e[3])).collect();
        assert_eq!(
            parts,
            [(63, 2), (73, 0), (83, 3), (93, 1), (103, 0), (113, 2)]
        );
        // The first read asked for byte 24 and the run starts two words before.
        let back = all(&w, 43).iter().find(|c| c[2] == -2i32 as u32).unwrap()[1];
        let sum = all(&w, 128).iter().find(|s| s[3] == back).unwrap().clone();
        assert_eq!(sum[2], 61);
        assert_eq!(all(&w, 65)[1][3..], [10, sum[1]]);
        // Both variables name the same descriptor, and every value is defined once.
        assert_eq!(all(&w, 71).iter().filter(|d| d[1..] == [33, 7]).count(), 3);
        assert_eq!(all(&w, 400).len(), 7);
        assert_eq!(all(&w, 15)[0].len(), 5);
        let again = w.clone();
        lower(&mut w);
        assert_eq!(w, again);
    }

    #[test]
    fn an_entry_point_lists_the_new_variables_where_it_must() {
        let mut w = module(0x10400, true, &[0, 4]);
        lower(&mut w);
        assert_eq!(all(&w, 15)[0].len(), 6);
    }

    #[test]
    fn leaves_words_far_apart_and_buffers_that_the_shader_writes() {
        for (read_only, offsets) in [(true, [0, 16, 32]), (false, [0, 4, 8]), (true, [0, 0, 1])] {
            let mut w = module(0x10300, read_only, &offsets);
            let before = w.clone();
            lower(&mut w);
            assert_eq!(w, before);
        }
    }
}
