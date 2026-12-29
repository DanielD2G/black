// D3D12 packs integer and float elements into one signature register. Some
// Vulkan compilers reject a location that mixes both numeric types, although
// the module is valid. Give the integers a free location of their own, and
// apply the same move to the writer and the reader of each interface.
use super::instructions::ops;
use crate::hash::Numbers;
use std::collections::BTreeMap;

const LOCATIONS: u32 = 32;
const INPUT: u32 = 1;
const OUTPUT: u32 = 3;

struct Varying {
    decoration: usize, // word index of the location literal
    location: u32,
    component: u32,
    span: u32,
    integer: bool,
}

fn varyings(words: &[u32], stage: u32, storage: u32) -> Vec<Varying> {
    let mut locations = Numbers::default();
    let mut components = Numbers::default();
    let mut patch = Vec::new();
    let mut types = Numbers::default();
    let mut constants = Numbers::default();
    let mut found = Vec::new();
    let mut at = 5;
    for op in ops(words) {
        match (op[0] & 65535, &op[1..]) {
            (71, &[id, 30, n]) => {
                locations.insert(id, (at + 3, n));
            }
            (71, &[id, 31, n]) => {
                components.insert(id, n);
            }
            (71, &[id, 15]) => patch.push(id),
            (21..=23 | 28 | 32, [id, rest @ ..]) => {
                types.insert(*id, (op[0] & 65535, rest));
            }
            (43, &[_, id, n]) => {
                constants.insert(id, n);
            }
            (59, &[ty, id, class, ..]) if class == storage => {
                if let Some(&(decoration, location)) = locations.get(&id) {
                    // Control inputs and outputs and evaluation and geometry inputs hold one
                    // element per vertex, which takes no locations.
                    let mut vertices =
                        !patch.contains(&id) && matches!((stage, storage), (3, _) | (2 | 4, INPUT));
                    let mut span = 1u32;
                    let mut ty = types.get(&ty).and_then(|(_, a)| a.get(1)).copied();
                    let integer = loop {
                        match ty.and_then(|ty| types.get(&ty)).copied() {
                            Some((28, &[element, count])) => {
                                if !std::mem::take(&mut vertices) {
                                    let count = constants.get(&count).copied().unwrap_or(1);
                                    span = span.saturating_mul(count);
                                }
                                ty = Some(element);
                            }
                            Some((23, a)) => ty = a.first().copied(),
                            Some((op, _)) => break Some(op == 21),
                            None => break None,
                        }
                    };
                    if let Some(integer) = integer {
                        found.push(Varying {
                            decoration,
                            location,
                            component: components.get(&id).copied().unwrap_or(0),
                            span,
                            integer,
                        });
                    }
                }
            }
            (54, _) => break,
            _ => (),
        }
        at += op.len();
    }
    found
}

// Locations to move, or nothing when both sides disagree about a type.
fn moves(writer: &[Varying], reader: &[Varying]) -> BTreeMap<u32, u32> {
    let all = || writer.iter().chain(reader);
    let mut used = 0u64;
    for v in all() {
        for n in v.location..v.location.saturating_add(v.span).min(64) {
            used |= 1 << n;
        }
    }
    let mut moved = BTreeMap::new();
    for v in all().filter(|v| v.integer) {
        let covers = |o: &&Varying| {
            o.location < v.location.saturating_add(v.span)
                && v.location < o.location.saturating_add(o.span)
        };
        let conflict = writer.iter().any(|w| {
            reader.iter().any(|r| {
                (w.location, w.component) == (r.location, r.component)
                    && w.location == v.location
                    && (w.integer, w.span) != (r.integer, r.span)
            })
        });
        if conflict || moved.contains_key(&v.location) || all().filter(covers).all(|o| o.integer) {
            continue;
        }
        let span = all()
            .filter(|o| o.integer && o.location == v.location)
            .map(|o| o.span)
            .max()
            .unwrap_or(1);
        let free = (0..LOCATIONS.saturating_sub(span - 1))
            .find(|&n| (n..n + span).all(|n| used & (1 << n) == 0));
        if let Some(free) = free {
            for n in free..free + span {
                used |= 1 << n;
            }
            moved.insert(v.location, free);
        }
    }
    moved
}

// Only the decoration of a fragment input selects how a value is interpolated.
// One compiler refuses a pair whose writer has two flat outputs in a location
// when the fragment shader reads only one of them.
fn drop_flat(words: &mut Vec<u32>) {
    let mut at = 5;
    let mut end = 5;
    while let Some(&op) = words.get(at) {
        let len = (op >> 16) as usize;
        if op & 65535 == 54 || len == 0 || at + len > words.len() {
            break;
        }
        if op != 3 << 16 | 71 || words[at + 2] != 14 {
            words.copy_within(at..at + len, end);
            end += len;
        }
        at += len;
    }
    words.drain(end..at);
}

pub(super) fn lower(code: &mut [(u32, Vec<u32>)]) {
    for (stage, words) in code.iter_mut() {
        if matches!(stage, 1..=4) {
            drop_flat(words);
        }
    }
    let order: Vec<_> = [1, 3, 4, 2, 0]
        .iter()
        .filter_map(|&stage| code.iter().position(|(s, _)| *s == stage))
        .collect();
    for pair in order.windows(2) {
        let side = |i: usize, storage| varyings(&code[i].1, code[i].0, storage);
        let mut sides = [
            (pair[0], side(pair[0], OUTPUT)),
            (pair[1], side(pair[1], INPUT)),
        ];
        let moved = moves(&sides[0].1, &sides[1].1);
        for (_, side) in &mut sides {
            for v in side.iter_mut().filter(|v| v.integer) {
                if let Some(&location) = moved.get(&v.location) {
                    v.location = location;
                }
            }
        }
        // Keep array rows contiguous. A reader can use just part of an array
        // declared by the writer, so move overlapping ranges as one unit.
        if sides[1]
            .1
            .iter()
            .any(|v| v.location.saturating_add(v.span) > 28)
        {
            let mut ranges = Vec::new();
            for (i, (_, side)) in sides.iter().enumerate() {
                for v in side {
                    ranges.push((v.location, v.location.saturating_add(v.span), i == 1));
                }
            }
            ranges.sort_unstable();
            let mut groups: Vec<(u32, u32, bool)> = Vec::new();
            for (start, end, read) in ranges {
                if let Some(last) = groups.last_mut()
                    && start < last.1
                {
                    last.1 = last.1.max(end);
                    last.2 |= read;
                } else {
                    groups.push((start, end, read));
                }
            }
            groups.sort_by_key(|g| !g.2);
            for (_, side) in &mut sides {
                for v in side {
                    let mut base = 0;
                    for &(start, end, _) in &groups {
                        if (start..end).contains(&v.location) {
                            v.location = base + (v.location - start);
                            break;
                        }
                        base += end - start;
                    }
                }
            }
        }
        for (stage, side) in sides {
            for v in side {
                code[stage].1[v.decoration] = v.location;
            }
        }
    }
    // Nothing reads what the last stage of a depth pass writes, but its compiler
    // still sees the mixture.
    if let Some(&last) = order.last()
        && let (stage @ 1..=4, words) = &mut code[last]
    {
        let written = varyings(words, *stage, OUTPUT);
        let moved = moves(&written, &[]);
        for v in written.iter().filter(|v| v.integer) {
            if let Some(&location) = moved.get(&v.location) {
                words[v.decoration] = location;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{super::instructions::emit, *};

    // Three variables: float3 and int in one location, float4 in the next. Per-vertex
    // interfaces wrap each type in an array.
    fn module(storage: u32, vertices: bool, reads_float: bool) -> Vec<u32> {
        let mut w = vec![0x07230203, 0x10300, 0, 40, 0];
        for (id, location) in [(20, 4), (21, 4), (22, 5)] {
            emit(&mut w, 71, &[id, 30, location]);
        }
        emit(&mut w, 71, &[21, 31, 3]);
        emit(&mut w, 22, &[1, 32]);
        emit(&mut w, 21, &[2, 32, 1]);
        emit(&mut w, 23, &[3, 1, 3]);
        emit(&mut w, 43, &[2, 4, 4]);
        for (i, ty) in [(0, 3), (1, 2), (2, 3)] {
            let ty = if vertices {
                emit(&mut w, 28, &[10 + i, ty, 4]);
                10 + i
            } else {
                ty
            };
            emit(&mut w, 32, &[30 + i, storage, ty]);
            if i != 0 || reads_float {
                emit(&mut w, 59, &[30 + i, 20 + i, storage]);
            }
        }
        emit(&mut w, 54, &[1, 25, 0, 26]);
        w
    }

    fn locations(w: &[u32]) -> Vec<u32> {
        ops(w)
            .filter(|op| op[0] & 65535 == 71 && op[2] == 30)
            .map(|op| op[3])
            .collect()
    }

    #[test]
    fn sparse_links_keep_the_shared_high_register_in_range() {
        for (writer, reader) in [(1, 3), (3, 4), (4, 2), (2, 0), (1, 0)] {
            let high = |storage, vertices| {
                let mut words = module(storage, vertices, true);
                words[16] = 31;
                words
            };
            let mut code = [
                (writer, high(OUTPUT, writer == 3)),
                (reader, high(INPUT, reader != 0)),
            ];
            lower(&mut code);
            let location = locations(&code[1].1)[2];
            assert!(location < 28);
            assert_eq!(locations(&code[0].1)[2], location);
        }
    }

    #[test]
    fn separates_integers_from_floats_on_both_sides() {
        // The reader ignores the float, so only the writer shows the mixture.
        let mut code = [
            (1, module(OUTPUT, false, true)),
            (0, module(INPUT, false, false)),
        ];
        lower(&mut code);
        assert_eq!(locations(&code[0].1), [4, 0, 5]);
        assert_eq!(locations(&code[1].1), [4, 0, 5]);
        let before = code[0].1.clone();
        lower(&mut code);
        assert_eq!(code[0].1, before);
    }

    #[test]
    fn separates_what_a_depth_pass_writes_for_nobody() {
        for (stage, vertices) in [(1, false), (3, true), (4, false), (2, false)] {
            let mut code = [(stage, module(OUTPUT, vertices, true))];
            lower(&mut code);
            assert_eq!(locations(&code[0].1), [4, 0, 5]);
        }
    }

    #[test]
    fn only_the_fragment_input_keeps_flat() {
        let shader = || {
            let mut w = module(OUTPUT, false, true);
            w.splice(5..5, [3 << 16 | 71, 20, 14]);
            w
        };
        let mut code = [(1, shader()), (0, shader())];
        lower(&mut code);
        assert_eq!(code[1].1, shader());
        assert_eq!(code[0].1.len() + 3, code[1].1.len());
        assert!(!ops(&code[0].1).any(|op| op.len() == 3 && op[2] == 14));
    }

    #[test]
    fn vertex_arrays_take_no_extra_locations() {
        let mut code = [
            (1, module(OUTPUT, false, true)),
            (3, module(INPUT, true, true)),
        ];
        lower(&mut code);
        assert_eq!(locations(&code[0].1), [4, 0, 5]);
        assert_eq!(locations(&code[1].1), [4, 0, 5]);
    }

    #[test]
    fn keeps_interfaces_that_disagree_or_do_not_mix() {
        let original = module(OUTPUT, false, true);
        let mut reader = module(INPUT, false, true);
        // The reader declares the integer as the first lane of a float vector.
        for op in 5..reader.len() - 3 {
            if reader[op] == 4 << 16 | 59 && reader[op + 2] == 21 {
                reader[op + 1] = 30;
            }
        }
        let mut code = [(1, original.clone()), (0, reader)];
        lower(&mut code);
        assert_eq!(code[0].1, original);
    }
}
