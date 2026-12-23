//! A barrier makes the waves of a group meet. Adreno runs a group that fits in
//! one wave as that wave, and still stops it at each barrier: a small shader of
//! Ghost of Tsushima took nine times longer for one. The members of such a group
//! already move together, so they only need what the barrier says about memory.
use super::instructions::{emit, ops};

const WORKGROUP: u32 = 2;
const SUBGROUP: u32 = 3;

/// `lanes` is the size of a wave that holds any group with no more members, or
/// zero if the device gives no such promise.
pub(super) fn lower(words: &mut Vec<u32>, lanes: u32) {
    let size = ops(words).find_map(|op| match op {
        // LocalSize
        &[head, _, 17, x, y, z] if head & 65535 == 16 => {
            Some(x.saturating_mul(y).saturating_mul(z))
        }
        _ => None,
    });
    if size.is_none_or(|size| size > lanes) {
        return;
    }
    let scopes: Vec<_> = ops(words)
        .filter(|op| op[0] & 65535 == 43 && op.len() == 4 && op[3] == WORKGROUP)
        .map(|op| op[2])
        .collect();
    let mut code = words[..5].to_vec();
    let wave = code[3];
    let mut found = None;
    for op in ops(words) {
        match (op[0] & 65535, &op[1..]) {
            (43, &[ty, id, _]) if found.is_none() && scopes.contains(&id) => {
                code.extend_from_slice(op);
                emit(&mut code, 43, &[ty, wave, SUBGROUP]);
                code[3] += 1;
                found = Some(ty);
            }
            (224, &[scope, memory, order]) if found.is_some() && scopes.contains(&scope) => {
                emit(&mut code, 224, &[wave, memory, order]);
            }
            _ => code.extend_from_slice(op),
        }
    }
    *words = code;
}

#[test]
fn only_a_group_of_one_wave_waits_for_itself() {
    let module = |size: [u32; 3]| {
        let mut words = vec![0x07230203, 0x10300, 0, 20, 0];
        let [x, y, z] = size;
        for (op, operands) in [
            (16, &[4, 17, x, y, z][..]),
            (21, &[1, 32, 0]),
            (43, &[1, 10, 2]),
            (43, &[1, 11, 264]),
            (43, &[1, 12, 5]),
            (54, &[2, 4, 0, 3]),
            (224, &[10, 10, 11]),
            (225, &[10, 11]),
            (224, &[12, 10, 11]),
        ] {
            emit(&mut words, op, operands);
        }
        words
    };
    for (size, lanes) in [([8, 8, 1], 64), ([1, 64, 1], 64), ([3, 5, 4], 64)] {
        let mut words = module(size);
        lower(&mut words, lanes);
        assert_eq!(words[3], 21);
        let code: Vec<_> = ops(&words).map(|op| (op[0] & 65535, &op[1..])).collect();
        let scope = code.iter().position(|op| *op == (43, &[1, 20, 3][..]));
        assert!(scope.is_some_and(|at| code[at - 1] == (43, &[1, 10, 2][..])));
        // It keeps its order of memory, and the others stay as they are.
        assert_eq!(code[7], (224, &[20, 10, 11][..]));
        assert_eq!(code[8], (225, &[10, 11][..]));
        assert_eq!(code[9], (224, &[12, 10, 11][..]));
    }
    let large = [u32::MAX, u32::MAX, u32::MAX >> 2];
    for (size, lanes) in [
        ([16, 8, 1], 64),
        ([1, 1, 1], 0),
        ([8, 8, 1], 32),
        (large, 64),
    ] {
        let mut words = module(size);
        lower(&mut words, lanes);
        assert_eq!(words, module(size));
    }
}
