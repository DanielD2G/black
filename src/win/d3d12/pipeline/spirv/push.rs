// dxil-spirv emits a register CBV as a Block of std140 vec4 rows. Turn a
// short block of root words into a push constant, preserving its row stride.
// Keep the uniform path for other layouts, dynamic arrays, or large roots.
use super::instructions::{emit, ops, ops_from};

pub(super) fn lower(words: &mut Vec<u32>, binding: u32, offset: u32, bytes: u32) -> Option<()> {
    if bytes == 0 || bytes > 128 - offset || words[1] >= 0x10400 {
        return None;
    }
    let globals: Vec<_> = ops(words).take_while(|w| w[0] & 65535 != 54).collect();
    let first_fn = 5 + globals.iter().map(|w| w.len()).sum::<usize>();
    let find = |opcode: u32, id: u32| {
        globals
            .iter()
            .find_map(|w| (w[0] & 65535 == opcode && w.get(1) == Some(&id)).then(|| &w[2..]))
    };
    let variable = globals.iter().find_map(|w| match (w[0] & 65535, &w[1..]) {
        (71, [id, 33, b]) if *b == binding => Some(*id),
        _ => None,
    })?;
    let ptr = globals.iter().find_map(|w| match (w[0] & 65535, &w[1..]) {
        (59, [ptr, id, 2]) if *id == variable => Some(*ptr),
        _ => None,
    })?;
    let &[2, structure] = find(32, ptr)? else {
        return None;
    };
    let &[array] = find(30, structure)? else {
        return None;
    };
    let &[vector, len] = find(28, array)? else {
        return None;
    };
    let &[scalar, 4] = find(23, vector)? else {
        return None;
    };
    if find(22, scalar) != Some(&[32][..]) && !matches!(find(21, scalar), Some([32, _])) {
        return None;
    }
    let mut stride = false;
    let mut rows = None;
    for op in &globals {
        match (op[0] & 65535, &op[1..]) {
            (71, [id, 6, 16]) if *id == array => stride = true,
            (43, [_, id, n]) if *id == len => rows = Some(*n),
            (59, [_, _, 9]) => return None,
            (5 | 59 | 71, _) => (),
            (_, operands) if operands.contains(&variable) => return None,
            _ => (),
        }
    }
    let mut chains = Vec::new();
    let mut pointers = std::collections::BTreeMap::new();
    let block = words[3];
    let base = block + 1;
    let mut next = block + 2;
    for (at, op) in ops_from(words, first_fn) {
        match (op[0] & 65535, &op[1..]) {
            (65 | 66, [ty, _, id, ..]) if *id == variable => {
                let &[2, element] = find(32, *ty)? else {
                    return None;
                };
                if element != vector && element != scalar {
                    return None;
                }
                let &mut (pointer, _) = pointers.entry(*ty).or_insert_with(|| {
                    next += 1;
                    (next - 1, element)
                });
                chains.push((at, pointer));
            }
            (_, operands) if operands.contains(&variable) => return None,
            _ => (),
        }
    }
    if !stride || rows? > bytes / 16 || chains.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(words.len() + 9 + 10 + 4 * pointers.len());
    out.extend_from_slice(&words[..5]);
    out[3] = next;
    let mut decorated = false;
    for op in globals {
        match (op[0] & 65535, &op[1..]) {
            (71, [id, 33 | 34, _]) if *id == variable => continue,
            (19..=39, _) if !decorated => {
                emit(&mut out, 71, &[block, 2]);
                emit(&mut out, 72, &[block, 0, 35, offset]);
                decorated = true;
            }
            (59, [_, id, 2]) if *id == variable => {
                emit(&mut out, 30, &[block, array]);
                emit(&mut out, 32, &[base, 9, block]);
                emit(&mut out, 59, &[base, variable, 9]);
                for &(ty, element) in pointers.values() {
                    emit(&mut out, 32, &[ty, 9, element]);
                }
                continue;
            }
            _ => (),
        }
        out.extend_from_slice(op);
    }
    // Of the functions, only the types of those chains change.
    let mut copied = first_fn;
    for (at, pointer) in chains {
        out.extend_from_slice(&words[copied..=at]);
        out.push(pointer);
        copied = at + 2;
    }
    out.extend_from_slice(&words[copied..]);
    *words = out;
    Some(())
}

#[test]
fn short_cbv_moves_to_an_offset_without_consuming_a_descriptor() {
    let mut words = vec![0x07230203, 0x10300, 0, 13, 0];
    emit(&mut words, 71, &[9, 33, 6]);
    emit(&mut words, 71, &[9, 34, 0]);
    emit(&mut words, 71, &[5, 6, 16]);
    emit(&mut words, 21, &[1, 32, 0]);
    emit(&mut words, 43, &[1, 2, 2]);
    emit(&mut words, 43, &[1, 3, 0]);
    emit(&mut words, 23, &[4, 1, 4]);
    emit(&mut words, 28, &[5, 4, 2]);
    emit(&mut words, 30, &[6, 5]);
    emit(&mut words, 32, &[7, 2, 6]);
    emit(&mut words, 32, &[8, 2, 4]);
    emit(&mut words, 59, &[7, 9, 2]);
    emit(&mut words, 54, &[11, 12, 0, 11]);
    emit(&mut words, 65, &[8, 10, 9, 3, 3]);
    let original = words.clone();
    assert_eq!(lower(&mut words, 6, 0, 16), None);
    assert_eq!(lower(&mut words, 6, 112, 32), None);
    assert_eq!(words, original);
    assert_eq!(lower(&mut words, 6, 48, 32), Some(()));
    assert!(!ops(&words).any(|op| op[0] & 65535 == 71 && op[1] == 9));
    assert!(ops(&words).any(|op| op[0] & 65535 == 72 && op[1..] == [13, 0, 35, 48]));
    assert!(ops(&words).any(|op| op[0] & 65535 == 59 && op[1..] == [14, 9, 9]));
}
