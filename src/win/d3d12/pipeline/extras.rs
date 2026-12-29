use super::surfaces::Reference;
use std::ops::{Deref, DerefMut};

/// The color targets after the first one, with the formats of their views. A
/// state changes for almost every draw, so they lie in it.
#[derive(Clone, Copy, Default)]
pub(in crate::win::d3d12) struct Extras {
    views: [(Reference, u32); Extras::MOST],
    len: u8,
}

impl Extras {
    pub(super) const MOST: usize = 7;

    /// Becomes a copy of `other`, without what lies behind its end.
    pub(super) fn copy(&mut self, other: &Self) {
        self.len = other.len;
        self.copy_from_slice(other);
    }

    /// The caller knows that there is room.
    pub(super) fn push(&mut self, view: (Reference, u32)) {
        self.views[usize::from(self.len)] = view;
        self.len += 1;
    }

    /// Leaves out the targets at the end that nothing is bound to.
    pub(super) fn trim(&mut self) {
        while self.last().is_some_and(|view| view.0.handle == 0) {
            self.len -= 1;
        }
    }

    pub(super) fn clear(&mut self) {
        self.len = 0;
    }
}

impl Deref for Extras {
    type Target = [(Reference, u32)];

    fn deref(&self) -> &Self::Target {
        &self.views[..usize::from(self.len)]
    }
}

impl DerefMut for Extras {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.views[..usize::from(self.len)]
    }
}

impl PartialEq for Extras {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

#[cfg(test)]
impl FromIterator<(Reference, u32)> for Extras {
    fn from_iter<I: IntoIterator<Item = (Reference, u32)>>(views: I) -> Self {
        let mut all = Self::default();
        views.into_iter().for_each(|view| all.push(view));
        all
    }
}

#[test]
fn the_targets_of_a_state_lie_in_it_and_end_with_the_last_that_is_bound() {
    let view = |handle| (Reference { handle, serial: 1 }, 28);
    let mut state = super::State {
        extras: [view(5), view(0), view(6), view(0)].into_iter().collect(),
        ..Default::default()
    };
    let inside = std::ptr::from_ref(&state).cast::<u8>().addr();
    let at = state.extras.as_ptr().addr();
    assert!((inside..inside + size_of_val(&state)).contains(&at));
    state.extras.trim();
    assert_eq!(state.extras.len(), 3);
    // What a longer one left behind does not count.
    let mut short: Extras = std::iter::once(view(7)).collect();
    let one = short;
    short.copy(&state.extras);
    assert!(short == state.extras);
    short.copy(&one);
    assert!(short == one && short.len() == 1);
    short.clear();
    assert!(short.is_empty() && short == Extras::default());
}
