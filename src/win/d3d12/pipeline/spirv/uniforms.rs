//! The bytes of a constant buffer that a shader can read. Root views carry no
//! size, and games often bind a 64 KiB view for a block of a few vectors.
use super::instructions::ops;
use crate::hash::Numbers;

/// Declared bytes for each constant buffer, or u32::MAX when it is not a
/// single array of vectors.
pub(super) fn sizes(words: &[u32]) -> Numbers<u32, u32> {
    let mut bindings = Numbers::default();
    let mut strides = Numbers::default();
    let mut offsets = Numbers::default();
    let mut constants = Numbers::default();
    let mut arrays = Numbers::default();
    let mut blocks = Numbers::default();
    let mut pointers = Numbers::default();
    let mut out = Numbers::default();
    for op in ops(words) {
        match (op[0] & 0xffff, &op[1..]) {
            (71, &[id, 33, n]) => {
                bindings.insert(id, n);
            }
            (71, &[id, 6, n]) => {
                strides.insert(id, n);
            }
            (72, &[id, 0, 35, n]) => {
                offsets.insert(id, n);
            }
            (43, &[_, id, n]) => {
                constants.insert(id, n);
            }
            (28, &[id, _, count]) => {
                if let (Some(stride), Some(n)) = (strides.get(&id), constants.get(&count)) {
                    arrays.insert(id, stride * n);
                }
            }
            (30, &[id, member]) => {
                if let (Some(bytes), Some(0)) = (arrays.get(&member), offsets.get(&id)) {
                    blocks.insert(id, *bytes);
                }
            }
            // Uniform storage only.
            (32, &[id, 2, to]) => {
                pointers.insert(id, to);
            }
            (59, &[ty, id, 2, ..]) => {
                if let Some(&n) = bindings.get(&id) {
                    // Several declarations can share a binding. One that
                    // cannot be measured hides the real extent.
                    let bytes = pointers.get(&ty).and_then(|to| blocks.get(to));
                    let bytes = bytes.copied().filter(|b| b % 16 == 0).unwrap_or(u32::MAX);
                    let size: &mut u32 = out.entry(n).or_insert(0);
                    *size = bytes.max(*size);
                }
            }
            (54, _) => break,
            _ => (),
        }
    }
    out
}

#[test]
fn only_a_single_array_of_vectors_has_a_known_size() {
    let module = |rows, member| {
        let mut w = vec![0x07230203, 0x10300, 0, 20, 0];
        for op in [
            &[4 << 16 | 71, 9, 33, 3][..],
            &[4 << 16 | 71, 5, 6, 16],
            &[5 << 16 | 72, 6, 0, 35, member],
            &[4 << 16 | 43, 1, 4, rows],
            &[4 << 16 | 28, 5, 2, 4],
            &[3 << 16 | 30, 6, 5],
            &[4 << 16 | 32, 7, 2, 6],
            &[4 << 16 | 59, 7, 9, 2],
        ] {
            w.extend_from_slice(op);
        }
        w
    };
    assert_eq!(sizes(&module(9, 0)), Numbers::from_iter([(3, 144)]));
    assert_eq!(sizes(&module(9, 16)), Numbers::from_iter([(3, u32::MAX)]));
}
