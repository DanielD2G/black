use super::pipeline::Pso;
use std::sync::Arc;

const WIDTH: usize = 32;
type Leaf<T> = Arc<[(u64, T)]>;

/// The live pipelines. Recorders hold snapshots, so each change copies what it
/// touches. A game can create ten thousand, and a copied entry costs a write to the
/// memory of its pipeline. Hence two levels of parts, the last with a few entries.
#[derive(Clone)]
pub(in crate::win::d3d12) struct Table<T>([Arc<[Leaf<T>; WIDTH]>; WIDTH]);
pub(in crate::win::d3d12) type PsoTable = Table<Pso>;

impl<T> Default for Table<T> {
    fn default() -> Self {
        let leaf: Leaf<T> = Arc::new([]);
        let branch = Arc::new(std::array::from_fn(|_| Arc::clone(&leaf)));
        Self(std::array::from_fn(|_| Arc::clone(&branch)))
    }
}

impl<T: Clone> Table<T> {
    // The keys come from Black's own allocator, in multiples of a small number.
    fn place(key: u64) -> (usize, usize) {
        let mixed = (key >> 4).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 54;
        (mixed as usize / WIDTH, mixed as usize % WIDTH)
    }

    fn leaf_mut(&mut self, key: u64) -> &mut Leaf<T> {
        let (branch, leaf) = Self::place(key);
        &mut Arc::make_mut(&mut self.0[branch])[leaf]
    }

    pub(in crate::win::d3d12) fn contains_key(&self, key: &u64) -> bool {
        self.get(*key).is_some()
    }

    pub(in crate::win::d3d12) fn get(&self, key: u64) -> Option<&T> {
        let (branch, leaf) = Self::place(key);
        let mut entries = self.0[branch][leaf].iter();
        entries.find(|(k, _)| *k == key).map(|(_, value)| value)
    }

    pub(super) fn insert(&mut self, key: u64, value: T) {
        let leaf = self.leaf_mut(key);
        let others = leaf.iter().filter(|(k, _)| *k != key).cloned();
        *leaf = others.chain([(key, value)]).collect();
    }

    pub(super) fn remove(&mut self, key: &u64) {
        let leaf = self.leaf_mut(*key);
        *leaf = leaf.iter().filter(|(k, _)| k != key).cloned().collect();
    }
}

#[test]
fn changes_reach_the_table_and_no_snapshot() {
    let key = |i: u64| 0x7ff0_0000_0000 + i * 64;
    let mut table = Table::default();
    for i in 0..10_000 {
        table.insert(key(i), i);
    }
    let before = table.clone();
    for i in (0..10_000).step_by(2) {
        table.remove(&key(i));
    }
    table.insert(key(1), 7);
    table.remove(&key(10_000));
    for i in 0..10_000 {
        assert_eq!(before.get(key(i)), Some(&i));
        let left = (i % 2 != 0).then_some(if i == 1 { 7 } else { i });
        assert_eq!(table.get(key(i)).copied(), left);
        assert_eq!(table.contains_key(&key(i)), left.is_some());
    }
}

#[test]
fn a_change_copies_few_entries() {
    let mut table = Table::default();
    for i in 0..10_000u64 {
        table.insert(0x7ff0_0000_0000 + i * 64, ());
    }
    let largest = table.0.iter().flat_map(|branch| branch.iter());
    assert!(largest.map(|leaf| leaf.len()).max() <= Some(40));
}
