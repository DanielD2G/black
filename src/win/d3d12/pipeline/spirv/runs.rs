// Adreno can issue several neighbouring word loads as a single transaction
// if it sees the same base with small constant offsets. Bring the reads
// together in address order. Keep the scalar type, stride and exact set of
// addresses, including reads at the end of a descriptor.
use super::instructions::{GLSL, Ids, emit, ops_from};
use crate::hash::Numbers;

const NON_UNIFORM: u32 = 5300;
const STORAGE_BUFFER: u32 = 12;

/// A read of one word.
struct Read<'a> {
    at: usize,
    id: u32,
    /// The words of its access after the opcode: type, id, buffer, indices.
    chain: &'a [u32],
    offset: u32,
}

/// Reads in one block from the same descriptor and with the same variable
/// part of their word index. The constant part lives in Read::offset.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Place<'a> {
    buffer: u32,
    lead: &'a [u32],
    terms: Vec<u32>,
    ty: u32,
    block: u32,
}

struct Module<'a> {
    words: &'a [u32],
    /// Where the instruction of each id is.
    of: Ids<u32>,
    /// The first id with the same value. The converter works out the place of
    /// a record again for each of its fields.
    same: Ids<u32>,
    first_fn: usize,
    strides: Numbers<u32, u32>,
    read_only: Vec<u32>,
    apart: Ids<bool>,
    ordered: Vec<u32>,
}

impl<'a> Module<'a> {
    fn new(words: &'a [u32]) -> Self {
        let mut m = Module {
            words,
            of: Ids::of(words),
            same: Ids::of(words),
            first_fn: words.len(),
            strides: Numbers::default(),
            read_only: Vec::new(),
            apart: Ids::of(words),
            ordered: Vec::new(),
        };
        let mut values = Numbers::default();
        let mut glsl = None;
        for (at, op) in ops_from(words, 5) {
            let code = op[0] & 65535;
            // An instruction number like 38 only means UMin in GLSL.std.450.
            let key = match (code, &op[1..]) {
                (11, &[set, ref name @ ..]) if name == GLSL => {
                    glsl = Some(set);
                    continue;
                }
                (128 | 132 | 194 | 196 | 197 | 199, &[ty, id, a, b]) => {
                    Some((id, (code, ty, m.first(a), m.first(b))))
                }
                (12, &[ty, id, set, 38, a, b]) if glsl == Some(set) => {
                    Some((id, (code, ty, m.first(a), m.first(b))))
                }
                (124, &[ty, id, a]) => Some((id, (code, ty, m.first(a), 0))),
                _ => None,
            };
            if let Some((id, key)) = key {
                m.same.set(id, *values.entry(key).or_insert(id));
            }
            match (code, &op[1..]) {
                (71, &[id, 6, stride]) => {
                    m.strides.insert(id, stride);
                }
                (71, &[id, 20 | 21 | 23]) | (72, &[id, 0, 20 | 21 | 23]) => m.ordered.push(id),
                (71, &[id, 24]) | (72, &[id, 0, 24]) => m.read_only.push(id),
                (71, &[id, NON_UNIFORM]) => m.apart.set(id, true),
                (21..=32, &[id, ..]) => m.of.set(id, at as u32),
                (
                    12 | 43 | 57 | 59 | 61 | 65 | 124 | 128 | 132 | 194 | 196 | 197 | 199,
                    &[_, id, ..],
                ) => m.of.set(id, at as u32),
                (54, _) => m.first_fn = m.first_fn.min(at),
                _ => (),
            }
        }
        m
    }

    fn first(&self, id: u32) -> u32 {
        match self.same.get(id) {
            0 => id,
            first => first,
        }
    }

    fn get(&self, id: u32) -> (u32, &'a [u32]) {
        match self.of.get(id) as usize {
            0 => (0, &[]),
            at => {
                let op = self.words[at];
                (op & 65535, &self.words[at + 1..at + (op >> 16) as usize])
            }
        }
    }

    // Do arithmetic in words modulo 2^32. In particular, (byte + 4) >> 2
    // need not equal (byte >> 2) + 1 when the byte offset wraps.
    fn split(&self, id: u32, depth: u32) -> (Vec<u32>, u32) {
        let other = || (vec![self.first(id)], 0);
        if depth == 0 {
            return other();
        }
        match self.get(id) {
            (43, &[_, _, n]) => (Vec::new(), n),
            // A packed pair of 16-bit additions cannot carry between lanes.
            (124, &[_, _, a])
                if self
                    .get(a)
                    .1
                    .first()
                    .is_some_and(|&ty| matches!(self.get(ty), (21 | 22, &[_, 32, ..]))) =>
            {
                self.split(a, depth - 1)
            }
            (128, &[_, _, a, b]) => {
                let (mut terms, n) = self.split(a, depth - 1);
                let (more, k) = self.split(b, depth - 1);
                if !more.is_empty() {
                    terms.extend(more);
                    terms.sort();
                }
                (terms, n.wrapping_add(k))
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

    /// The reads that may have a neighbour, with those of one place together
    /// and from its lowest word to its highest.
    fn reads(&self) -> Vec<(Place<'a>, Read<'a>)> {
        let mut loads = Vec::new();
        let mut block = 0;
        for (at, op) in ops_from(self.words, self.first_fn) {
            match (op[0] & 65535, &op[1..]) {
                // Stop at blocks, calls, writes, barriers and atomics.
                (57 | 62..=64 | 99 | 224..=242 | 248 | 318 | 319 | 5614 | 5615 | 6035, _) => {
                    block += 1
                }
                (61, &[ty, id, pointer]) => {
                    if let (65, chain @ &[_, _, buffer, _, ..]) = self.get(pointer) {
                        loads.push((buffer, block, at, ty, id, chain));
                    }
                }
                _ => (),
            }
        }
        loads.sort_unstable_by_key(|&(buffer, block, at, ..)| (buffer, block, at));
        let mut found = Vec::new();
        for near in loads.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
            if near.len() == 1 {
                continue;
            }
            let (buffer, block, ..) = near[0];
            let Some((fields, word, array)) = self.words(buffer) else {
                continue;
            };
            if (!self.read_only.contains(&fields) && !self.read_only.contains(&buffer))
                || self.ordered.contains(&fields)
                || self.ordered.contains(&buffer)
                || near.iter().any(|x| self.ordered.contains(&x.5[1]))
            {
                continue;
            }
            for &(_, _, at, ty, id, chain) in near {
                let Some((&index, lead)) = chain[3..].split_last() else {
                    continue;
                };
                if word != ty || lead.len() != 1 + usize::from(array.is_some()) {
                    continue;
                }
                let Some(&index_ty) = self.get(index).1.first() else {
                    continue;
                };
                if !matches!(self.get(index_ty), (21, &[_, 32, 0])) {
                    continue;
                }
                let (terms, offset) = self.split(index, 10);
                let place = Place {
                    buffer,
                    lead,
                    terms,
                    ty,
                    block,
                };
                let read = Read {
                    at,
                    id,
                    chain,
                    offset,
                };
                found.push((place, read));
            }
        }
        found.sort_unstable_by(|(p, r), (q, s)| {
            p.cmp(q)
                .then_with(|| (r.offset, r.at).cmp(&(s.offset, s.at)))
        });
        found
    }
}

pub(super) fn lower(words: &mut Vec<u32>) {
    let m = Module::new(words);
    let reads = m.reads();
    let mut uint = None;
    let mut ids = Numbers::default();
    let mut next = words[3];
    let mut fresh = || {
        let n = next;
        next += 1;
        n
    };
    let mut types = Vec::new();
    let mut dec = Vec::new();
    let mut changes = Vec::new();
    let mut code = Vec::new();
    if reads.len() < 2 {
        return;
    }
    for (_, op) in ops_from(&words[..m.first_fn], 5) {
        match (op[0] & 65535, &op[1..]) {
            (21, &[ty, 32, 0]) => uint = Some(ty),
            (43, &[ty, id, v]) if Some(ty) == uint => {
                ids.insert(v, id);
            }
            _ => (),
        }
    }
    let Some(uint) = uint else { return };
    for same in reads.chunk_by(|a, b| a.0 == b.0) {
        let mut rest = same;
        while let Some((place, r)) = rest.first() {
            let n = rest.partition_point(|(_, s)| s.offset - r.offset < 4);
            let (run, tail) = rest.split_at(n);
            rest = tail;
            if n == 1
                || run[n - 1].1.offset == r.offset
                || run.windows(2).all(|pair| pair[0].1.at + 4 == pair[1].1.at)
            {
                continue;
            }
            // The earliest load already has a valid pointer. Other pointers
            // may be defined later, so form fresh ones from its index.
            let first = &run.iter().min_by_key(|(_, r)| r.at).unwrap().1;
            let index = first.chain[first.chain.len() - 1];
            let start = code.len();
            let mut fetches = Vec::with_capacity(4 * n);
            for (_, read) in run {
                let ptr = if read.at == first.at {
                    read.chain[1]
                } else {
                    let delta = read.offset.wrapping_sub(first.offset);
                    let by = *ids.entry(delta).or_insert_with(|| {
                        let k = fresh();
                        emit(&mut types, 43, &[uint, k, delta]);
                        k
                    });
                    let address = fresh();
                    emit(&mut code, 128, &[uint, address, index, by]);
                    let ptr = fresh();
                    code.push((place.lead.len() as u32 + 5) << 16 | 65);
                    code.extend([read.chain[0], ptr, place.buffer]);
                    code.extend_from_slice(place.lead);
                    code.push(address);
                    if m.apart.get(read.chain[1]) {
                        emit(&mut dec, 71, &[ptr, NON_UNIFORM]);
                    }
                    changes.push((read.at, 0..0));
                    ptr
                };
                emit(&mut fetches, 61, &[place.ty, read.id, ptr]);
            }
            code.extend_from_slice(&fetches);
            changes.push((first.at, start..code.len()));
        }
    }
    if changes.is_empty() {
        return;
    }
    let mut out = Vec::with_capacity(words.len() + code.len());
    out.extend_from_slice(&words[..5]);
    out[3] = next;
    for (_, op) in ops_from(&words[..m.first_fn], 5) {
        if !dec.is_empty() && matches!(op[0] & 65535, 71 | 72) {
            out.append(&mut dec);
        }
        out.extend_from_slice(op);
    }
    out.extend_from_slice(&types);
    changes.sort_unstable_by_key(|(at, _)| *at);
    let mut copied = m.first_fn;
    for (at, body) in changes {
        out.extend_from_slice(&words[copied..at]);
        out.extend_from_slice(&code[body]);
        copied = at + (words[at] >> 16) as usize;
    }
    out.extend_from_slice(&words[copied..]);
    *words = out;
}

#[cfg(test)]
mod tests {
    use super::{super::instructions::ops, *};

    const WORD: u32 = 1;
    const BUFFER: u32 = 20;

    /// Read from (base >> 2) + offsets and consume each result separately.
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
        emit(&mut w, 194, &[WORD, 27, 26, 11]);
        for i in 0..offsets.len() as u32 {
            let id = 60 + 10 * i;
            emit(&mut w, 128, &[WORD, id + 1, 27, 30 + i]);
            emit(&mut w, 65, &[5, id + 2, BUFFER, 10, id + 1]);
            emit(&mut w, 61, &[WORD, id + 3, id + 2]);
            emit(&mut w, 400, &[id + 3]);
        }
        emit(&mut w, 253, &[]);
        emit(&mut w, 56, &[]);
        w
    }

    #[test]
    fn equal_products_are_one_place() {
        // Each read multiplies the index of its record again.
        let mut w = module(0x10300, true, &[0, 1, 2, 3]);
        let mut out = w[..5].to_vec();
        out[3] = 300;
        out.extend([6 << 16 | 11, 6]);
        out.extend(GLSL);
        for op in ops(&w) {
            if let (128, &[ty, id, base, by]) = (op[0] & 65535, &op[1..])
                && base == 27
            {
                emit(&mut out, 12, &[ty, id + 100, 6, 38, base, 11]);
                emit(&mut out, 132, &[ty, id + 140, id + 100, 11]);
                emit(&mut out, 128, &[ty, id, id + 140, by]);
            } else {
                out.extend_from_slice(op);
            }
        }
        w = out;
        let before = w.clone();
        let mut foreign = before.clone();
        foreign[9] = u32::from_le_bytes(*b".XYZ");
        let original = foreign.clone();
        lower(&mut foreign);
        assert_eq!(foreign, original);
        lower(&mut w);
        assert_ne!(w, before);
        assert!(adjacent(&w, &[63, 73, 83, 93]));
    }

    fn all(w: &[u32], code: u32) -> Vec<Vec<u32>> {
        ops(w)
            .filter(|op| op[0] & 65535 == code)
            .map(|op| op[1..].to_vec())
            .collect()
    }

    fn adjacent(w: &[u32], reads: &[u32]) -> bool {
        ops(w)
            .collect::<Vec<_>>()
            .windows(reads.len())
            .any(|group| {
                group
                    .iter()
                    .zip(reads)
                    .all(|(op, id)| op[0] & 65535 == 61 && op[2] == *id)
            })
    }

    #[test]
    fn neighbouring_loads_share_the_first_address_and_keep_their_ids() {
        let mut w = module(0x10300, true, &[6, 4, 7, 5, 10, 12, 50]);
        lower(&mut w);
        assert!(adjacent(&w, &[73, 93, 63, 83]));
        assert!(adjacent(&w, &[103, 113]));
        assert_eq!(all(&w, 61).len(), 7);
        assert_eq!(all(&w, 400).len(), 7);
        // The first read is two words after the start. Check all the
        // displacements relative to it, including a gap with no load.
        for (id, offset, base) in [(73, -2i32, 61), (93, -1, 61), (83, 1, 61), (113, 2, 101)] {
            let ptr = all(&w, 61).iter().find(|op| op[1] == id).unwrap()[2];
            let idx = all(&w, 65).iter().find(|op| op[1] == ptr).unwrap()[4];
            let adds = all(&w, 128);
            let sum = adds.iter().find(|op| op[1] == idx).unwrap();
            assert_eq!(sum[2], base);
            assert_eq!(
                all(&w, 43).iter().find(|op| op[1] == sum[3]).unwrap()[2],
                offset as u32
            );
        }
        let again = w.clone();
        lower(&mut w);
        assert_eq!(w, again);
    }

    #[test]
    fn the_original_scalar_descriptor_and_non_uniform_access_survive() {
        let a = module(0x10400, true, &[0, 1]);
        let mut w = a[..5].to_vec();
        emit(&mut w, 71, &[72, NON_UNIFORM]);
        w.extend_from_slice(&a[5..]);
        lower(&mut w);
        assert!(adjacent(&w, &[63, 73]));
        let ptr = all(&w, 61)[1][2];
        assert!(all(&w, 71).contains(&vec![ptr, NON_UNIFORM]));
        for code in [15, 23, 29, 30, 32, 59] {
            assert_eq!(all(&w, code), all(&a, code));
        }
    }

    #[test]
    fn leaves_words_far_apart_and_buffers_that_the_shader_writes() {
        for (read_only, offsets) in [(true, [0, 4, 8]), (false, [0, 1, 2]), (true, [0, 0, 0])] {
            let mut w = module(0x10300, read_only, &offsets);
            let old = w.clone();
            lower(&mut w);
            assert_eq!(w, old);
        }
    }

    #[test]
    fn loads_cannot_cross_synchronization_or_side_effects() {
        let a = module(0x10300, true, &[0, 1]);
        for code in [57, 62, 99, 224, 225, 234, 248] {
            let mut w = a[..5].to_vec();
            for op in ops(&a) {
                w.extend_from_slice(op);
                if op[0] & 65535 == 400 && op[1] == 63 {
                    emit(&mut w, code, &[120]);
                }
            }
            let old = w.clone();
            lower(&mut w);
            assert_eq!(w, old);
        }
    }

    #[test]
    fn a_carry_across_packed_lanes_changes_the_index() {
        let a = module(0x10300, true, &[0, 1]);
        let mut w = a[..5].to_vec();
        for op in ops(&a) {
            match (op[0] & 65535, &op[1..]) {
                (21, _) => {
                    w.extend_from_slice(op);
                    emit(&mut w, 21, &[16, 16, 0]);
                    emit(&mut w, 23, &[17, 16, 2]);
                }
                (128, &[ty, id, base, by]) => {
                    // At base = 65535 the two indices are 65535 and 0.
                    emit(&mut w, 124, &[17, id + 3, base]);
                    emit(&mut w, 124, &[17, id + 4, by]);
                    emit(&mut w, 128, &[17, id + 5, id + 3, id + 4]);
                    emit(&mut w, 124, &[ty, id, id + 5]);
                }
                _ => w.extend_from_slice(op),
            }
        }
        let old = w.clone();
        lower(&mut w);
        assert_eq!(w, old);
    }

    #[test]
    fn preserves_wrapping_byte_offsets_and_wide_indices() {
        let a = module(0x10300, true, &[0, 4]);
        let mut w = a[..5].to_vec();
        for op in ops(&a) {
            if let (128, &[ty, id, _, by]) = (op[0] & 65535, &op[1..]) {
                emit(&mut w, 128, &[ty, id - 1, 26, by]);
                emit(&mut w, 194, &[ty, id, id - 1, 11]);
            } else {
                w.extend_from_slice(op);
            }
        }
        let old = w.clone();
        lower(&mut w);
        assert_eq!(w, old);
        let mut w = module(0x10300, true, &[0, 1]);
        let mut out = w[..5].to_vec();
        for op in ops(&w) {
            if op[0] & 65535 == 21 {
                emit(&mut out, 21, &[WORD, 64, 0]);
            } else {
                out.extend_from_slice(op);
            }
        }
        w = out.clone();
        lower(&mut w);
        assert_eq!(w, out);
    }
}
