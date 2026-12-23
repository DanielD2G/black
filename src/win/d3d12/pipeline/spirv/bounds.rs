//! The largest value that an index can have, as far as its own sums tell. A
//! shader reaches most buffers through a shifted byte offset or a clamped
//! element, so moving those past the start of a view cannot wrap. Without the
//! comparison that says so, drivers join the loads of a structure again.
use super::instructions::ops;
use crate::hash::{NumberSet, Numbers};

/// Holds the 32-bit scalars whose largest value is less than any.
#[derive(Default)]
pub(super) struct Bounds(Numbers<u32, u32>);

impl Bounds {
    pub(super) fn of(words: &[u32]) -> Self {
        let mut largest: Numbers<u32, u32> = Numbers::default();
        let mut ints = NumberSet::default();
        let mut constants = NumberSet::default();
        let mut glsl = None;
        // Every definition comes before its uses, except for those that a loop
        // carries. OpPhi is not here, so nothing depends on a later value.
        for op in ops(words) {
            let &[head, ty, id, ..] = op else { continue };
            let of = |i: usize| u64::from(largest.get(&op[i]).copied().unwrap_or(u32::MAX));
            let fixed = |i: usize| constants.contains(&op[i]).then(|| of(i));
            let value = match (head & 65535, op.len()) {
                (11, _) if op.get(2) == Some(&u32::from_le_bytes(*b"GLSL")) => {
                    glsl = Some(op[1]);
                    continue;
                }
                (21, 4) if op[2] == 32 => {
                    ints.insert(op[1]);
                    continue;
                }
                _ if !ints.contains(&ty) => continue,
                (43, 4) => {
                    constants.insert(id);
                    u64::from(op[3])
                }
                (12, 7) if glsl == Some(op[3]) && op[4] == 38 => of(5).min(of(6)), // UMin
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
            if let Ok(value) = u32::try_from(value)
                && value < u32::MAX
            {
                largest.insert(id, value);
            }
        }
        Self(largest)
    }

    /// Whether adding this to the value always gives a larger one.
    pub(super) fn takes(&self, id: u32, more: u32) -> bool {
        self.0
            .get(&id)
            .is_some_and(|value| value.checked_add(more).is_some())
    }
}

#[test]
fn only_sums_that_cannot_wrap_are_bounded() {
    use super::instructions::emit;
    const INT: u32 = 2;
    let mut words = vec![0x07230203, 0x10300, 0, 100, 0];
    let list: &[(u32, &[u32])] = &[
        (11, &[1, u32::from_le_bytes(*b"GLSL"), 0]),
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
    let value = |id: u32| bounds.0.get(&id).copied();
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
