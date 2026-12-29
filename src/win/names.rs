//! Where the functions are that programs ask for by name. Some ask for thousands
//! while they start.
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

#[derive(Default)]
pub(super) struct Names {
    imported: HashMap<Rc<str>, u64>,
    /// The imports from here on are not in the table yet.
    next: u64,
    /// The functions that nobody imports.
    pub(super) dynamic: HashMap<Rc<str>, u64>,
}

impl Names {
    /// The first import with that name. A library adds its own after those that
    /// there are.
    pub(super) fn imported(&mut self, all: &BTreeMap<u64, Rc<str>>, name: &str) -> Option<u64> {
        for (&at, name) in all.range(self.next..) {
            self.imported.entry(name.clone()).or_insert(at);
            self.next = at + 1;
        }
        self.imported.get(name).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_brings_new_names_and_does_not_move_the_old_ones() {
        let mut all = BTreeMap::from([(16, "a.dll!one".into()), (32, "a.dll!two".into())]);
        let mut names = Names::default();
        assert_eq!(names.imported(&all, "a.dll!two"), Some(32));
        assert_eq!(names.imported(&all, "b.dll!one"), None);
        all.extend([(48, "a.dll!two".into()), (64, "b.dll!one".into())]);
        assert_eq!(names.imported(&all, "a.dll!two"), Some(32));
        assert_eq!(names.imported(&all, "b.dll!one"), Some(64));
        assert_eq!(names.imported(&all, "a.dll!one"), Some(16));
    }
}
