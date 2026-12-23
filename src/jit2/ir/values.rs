//! A typical instruction reads at most two registers, an index and memory,
//! and writes one result, memory and six flags. Keep those edges in the node.
//! Instructions with more implicit operands retain the complete list.
use super::{Slot, Value};

#[derive(Debug)]
pub(crate) enum Values<const N: usize> {
    Inline { entries: [Value; N], len: u8 },
    Many(Vec<Value>),
}

impl<const N: usize> Values<N> {
    pub(super) fn new() -> Self {
        Self::Inline {
            entries: [Value {
                slot: Slot::Mem,
                version: 0,
            }; N],
            len: 0,
        }
    }

    pub(super) fn push(&mut self, value: Value) {
        match self {
            Self::Inline { entries, len } if usize::from(*len) < N => {
                entries[usize::from(*len)] = value;
                *len += 1;
            }
            Self::Inline { entries, .. } => {
                let mut many = Vec::with_capacity(2 * N);
                many.extend_from_slice(entries);
                many.push(value);
                *self = Self::Many(many);
            }
            Self::Many(many) => many.push(value),
        }
    }
}

impl<const N: usize> std::ops::Deref for Values<N> {
    type Target = [Value];

    fn deref(&self) -> &[Value] {
        match self {
            Self::Inline { entries, len } => &entries[..usize::from(*len)],
            Self::Many(many) => many,
        }
    }
}

impl<'a, const N: usize> IntoIterator for &'a Values<N> {
    type Item = &'a Value;
    type IntoIter = std::slice::Iter<'a, Value>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
