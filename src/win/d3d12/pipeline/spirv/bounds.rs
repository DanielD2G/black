//! The largest value that an index can have, as far as its own sums tell. A
//! shader reaches most buffers through a shifted byte offset or a clamped
//! element, so moving those past the start of a view cannot wrap. Without the
//! comparison that says so, drivers join the loads of a structure again.
use super::instructions::{GLSL, Ids, ops_from};

// DXIL masks a byte address in a helper that may follow the entry point.
// Match the entire helper body. For any unsigned numerator, both the mask
// and the masked result fit in UINT_MAX / stride.
fn address_mask(words: &[u32], ty: u32) -> bool {
    let mut body = ops_from(words, 0).map(|(_, op)| (op[0] & 65535, &op[1..]));
    if let Some((55, &[a, index])) = body.next()
        && let Some((55, &[b, stride])) = body.next()
        && let Some((248, &[_])) = body.next()
        && let Some((134, &[c, mask, _, by])) = body.next() // UDiv
        && let Some((199, &[d, result, x, y])) = body.next() // BitwiseAnd
        && let Some((254, &[returned])) = body.next()
        && let Some((56, &[])) = body.next()
    {
        return [a, b, c, d] == [ty; 4]
            && by == stride
            && x == index
            && y == mask
            && returned == result;
    }
    false
}

/// How far the largest value of each 32-bit scalar is from the largest of any,
/// which is also what stands for all that it does not know.
#[derive(Default)]
pub(super) struct Bounds(Ids<u32>);

impl Bounds {
    pub(super) fn of(words: &[u32]) -> Self {
        const INT: u8 = 1;
        const CONSTANT: u8 = 2;
        const MASK: u8 = 3;
        let mut bounds = Self(Ids::of(words));
        let mut kinds = Ids::<u8>::of(words);
        let mut glsl = None;
        // A call often comes before its helper. Discover the helpers on the
        // first call that can use a mask, so the bound reaches later sums too.
        let mut functions = ops_from(words, 5).filter(|(_, op)| op[0] == (5 << 16 | 54));
        // Every definition comes before its uses, except for those that a loop
        // carries. OpPhi is not here, so nothing depends on a later value.
        for (_, op) in ops_from(words, 5) {
            let &[head, ty, id, ..] = op else { continue };
            let of = |i: usize| u64::from(bounds.largest(op[i]));
            let fixed = |i: usize| (kinds.get(op[i]) == CONSTANT).then(|| of(i));
            let value = match (head & 65535, op.len()) {
                (11, _) if op[2..] == GLSL => {
                    glsl = Some(op[1]);
                    continue;
                }
                (21, 4) if op[2] == 32 => {
                    kinds.set(op[1], INT);
                    continue;
                }
                _ if kinds.get(ty) != INT => continue,
                (43, 4) => {
                    kinds.set(id, CONSTANT);
                    u64::from(op[3])
                }
                (12, 7) if glsl == Some(op[3]) && op[4] == 38 => of(5).min(of(6)), // UMin
                (57, 6) => {
                    let Some(stride @ 2..) = fixed(5) else {
                        continue;
                    };
                    if kinds.get(op[3]) != MASK {
                        for (at, f) in functions.by_ref() {
                            if address_mask(&words[at + f.len()..], f[1]) {
                                kinds.set(f[2], MASK);
                            }
                            if f[2] == op[3] {
                                break;
                            }
                        }
                    }
                    if kinds.get(op[3]) != MASK {
                        continue;
                    }
                    u64::from(u32::MAX) / stride
                }
                (83 | 124, 4) => of(3), // CopyObject and Bitcast
                (128, 5) => of(3) + of(4),
                (132, 5) => of(3) * of(4),
                (169, 6) => of(4).max(of(5)),
                (194, 5) => of(3) >> fixed(4).unwrap_or(0).min(31),
                (196, 5) => match fixed(4) {
                    Some(by @ 0..=31) => of(3) << by,
                    _ => continue,
                },
                (199, 5) => of(3).min(of(4)),
                _ => continue,
            };
            if let Ok(value) = u32::try_from(value) {
                bounds.0.set(id, u32::MAX - value);
            }
        }
        bounds
    }

    fn largest(&self, id: u32) -> u32 {
        u32::MAX - self.0.get(id)
    }

    /// Whether adding this to the value always gives a larger one.
    pub(super) fn takes(&self, id: u32, more: u32) -> bool {
        let largest = self.largest(id);
        largest != u32::MAX && largest.checked_add(more).is_some()
    }
}

#[test]
fn only_sums_that_cannot_wrap_are_bounded() {
    use super::instructions::emit;
    const INT: u32 = 2;
    let mut words = vec![0x07230203, 0x10300, 0, 100, 0];
    let [a, b, c, end] = GLSL;
    let list: &[(u32, &[u32])] = &[
        (11, &[1, a, b, c, end]),
        (21, &[INT, 32, 0]),
        (21, &[3, 64, 0]),
        (43, &[INT, 10, 2]),
        (43, &[INT, 11, 30678335]),
        (43, &[INT, 12, 35]),
        (43, &[INT, 13, u32::MAX]),
        (43, &[INT, 14, 200]),
        (61, &[INT, 20, 5]), // Any value.
        (194, &[INT, 21, 20, 10]),
        (128, &[INT, 22, 21, 12]),
        (12, &[INT, 23, 1, 38, 20, 11]),
        (132, &[INT, 24, 23, 12]),
        (128, &[INT, 25, 24, 12]),
        (128, &[INT, 26, 20, 10]),       // Can wrap.
        (128, &[INT, 27, 10, 13]),       // Takes one from it.
        (132, &[INT, 28, 24, 12]),       // More than 32 bits.
        (194, &[INT, 29, 20, 20]),       // By an unknown amount, even none.
        (12, &[INT, 30, 1, 41, 20, 11]), // UMax
        (132, &[3, 31, 10, 10]),
        (199, &[INT, 32, 20, 14]),
        (196, &[INT, 33, 32, 10]),
        (124, &[INT, 34, 33]),
        (169, &[INT, 35, 5, 34, 21]),
        (169, &[INT, 36, 5, 34, 20]),
        (196, &[INT, 37, 32, 14]), // By more than a word has.
        (245, &[INT, 38, 10, 5, 38, 6]),
    ];
    for (op, args) in list {
        emit(&mut words, *op, args);
    }
    let bounds = Bounds::of(&words);
    let value = |id: u32| Some(bounds.largest(id)).filter(|&value| value != u32::MAX);
    assert_eq!(value(21), Some(u32::MAX >> 2));
    assert_eq!(value(22), Some((u32::MAX >> 2) + 35));
    assert_eq!(value(25), Some(30678335 * 35 + 35));
    assert_eq!([32, 33, 34].map(value), [200, 800, 800].map(Some));
    assert_eq!(value(35), Some(u32::MAX >> 2));
    for id in [13, 20, 26, 27, 28, 29, 30, 31, 36, 37, 38] {
        assert_eq!(value(id), None, "{id}");
    }
    assert!(bounds.takes(22, 1020) && !bounds.takes(20, 0));
    assert!(!bounds.takes(10, u32::MAX - 1));
}

#[test]
fn address_mask_requires_the_returned_and_and_a_known_stride() {
    use super::instructions::emit;
    let mut w = vec![0x07230203, 0x10300, 0, 100, 0];
    emit(&mut w, 21, &[1, 32, 0]);
    for (id, value) in [(2, 0), (3, 1), (4, 4), (5, u32::MAX)] {
        emit(&mut w, 43, &[1, id, value]);
    }
    emit(&mut w, 61, &[1, 6, 7]);
    for (id, stride) in [(10, 2), (11, 3), (12, 4), (13, 6)] {
        emit(&mut w, 57, &[1, id, 20, 6, stride]);
    }
    emit(&mut w, 57, &[1, 14, 30, 6, 4]);
    // The next word follows a guarded index. Its addition may only
    // reuse the bound if the sum cannot wrap.
    emit(&mut w, 128, &[1, 15, 12, 3]);
    emit(&mut w, 128, &[1, 16, 12, 5]);
    emit(&mut w, 128, &[1, 17, 14, 3]);
    emit(&mut w, 54, &[1, 20, 0, 8]);
    emit(&mut w, 55, &[1, 21]);
    emit(&mut w, 55, &[1, 22]);
    emit(&mut w, 248, &[23]);
    let analyze = |divisor, mask, result| {
        let mut module = w.clone();
        emit(&mut module, 134, &[1, 24, 5, divisor]);
        emit(&mut module, 199, &[1, 25, 21, mask]);
        emit(&mut module, 254, &[result]);
        emit(&mut module, 56, &[]);
        Bounds::of(&module)
    };
    let bounds = analyze(22, 24, 25);
    assert_eq!(bounds.largest(12), u32::MAX / 4);
    assert_eq!(bounds.largest(15), u32::MAX / 4 + 1);
    assert!(!bounds.takes(16, 1));
    assert!(!bounds.takes(17, 1));
    assert!(!analyze(22, 24, 21).takes(15, 1));
    assert!(bounds.takes(12, 1020));
    for id in [10, 11, 13, 14] {
        assert!(!bounds.takes(id, 1020));
    }
    // Dividing by the index, masking with another value, or returning
    // the input instead of the masked result gives no such guarantee.
    assert!(!analyze(21, 24, 25).takes(12, 1020));
    assert!(!analyze(22, 5, 25).takes(12, 1020));
    assert!(!analyze(22, 24, 21).takes(12, 1020));
}
