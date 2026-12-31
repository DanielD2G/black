use super::{Graphics, Result};
use crate::hash::{NumberSet, Numbers};
use std::collections::hash_map::Entry;

impl Graphics {
    /// Private data is ordered by owner first. Even a release of an object
    /// with no data must not visit all the other objects.
    pub(super) fn forget_metadata(&mut self, owner: u64) {
        self.metadata
            .extract_if((owner, 0)..=(owner, u128::MAX), |_, _| true)
            .for_each(drop);
    }
}

/// Vertex, pixel, input layout, hull and domain. Zero denotes an unused slot.
type Key = [u64; 5];

#[derive(Default)]
pub(super) struct Programs {
    by_key: Numbers<Key, u32>,
    by_object: Numbers<u64, NumberSet<Key>>,
}

impl Programs {
    pub(super) fn get_or_create(
        &mut self,
        key: Key,
        create: impl FnOnce() -> Result<u32>,
    ) -> Result<(u32, bool)> {
        match self.by_key.entry(key) {
            Entry::Occupied(entry) => Ok((*entry.get(), false)),
            Entry::Vacant(entry) => {
                let program = create()?;
                entry.insert(program);
                for owner in key {
                    if owner != 0 {
                        self.by_object.entry(owner).or_default().insert(key);
                    }
                }
                Ok((program, true))
            }
        }
    }

    /// An address can be reused as soon as its object dies. Detach each
    /// program from all of its surviving owners before retiring its variants.
    pub(super) fn retire(&mut self, object: u64, mut drop_program: impl FnMut(u32)) {
        let Some(keys) = self.by_object.remove(&object) else {
            return;
        };
        for key in keys {
            let program = self.by_key.remove(&key).unwrap();
            for other in key {
                if other != 0 && other != object {
                    let owners = self.by_object.get_mut(&other).unwrap();
                    owners.remove(&key);
                    if owners.is_empty() {
                        self.by_object.remove(&other);
                    }
                }
            }
            drop_program(program);
        }
    }
}

#[test]
fn retirement_unlinks_shared_parts_once_and_allows_address_reuse() -> Result<()> {
    let mut programs = Programs::default();
    let first = [1, 2, 3, 0, 0];
    assert!(
        programs
            .get_or_create(first, || Err("failed".into()))
            .is_err()
    );
    programs.retire(1, |_| panic!());
    for (key, id) in [
        (first, 1),
        ([1, 4, 3, 0, 0], 2),
        ([5, 2, 6, 0, 0], 3),
        ([1, 0, 0, 0, 0], 4),
    ] {
        assert_eq!(programs.get_or_create(key, || Ok(id))?, (id, true));
        assert_eq!(programs.get_or_create(key, || panic!())?, (id, false));
    }
    let mut gone = Vec::new();
    programs.retire(2, |id| gone.push(id));
    gone.sort_unstable();
    assert_eq!(gone, [1, 3]);
    assert_eq!(programs.get_or_create(first, || Ok(5))?, (5, true));
    programs.retire(6, |_| panic!());
    programs.retire(3, |id| gone.push(id));
    programs.retire(1, |id| gone.push(id));
    gone.sort_unstable();
    assert_eq!(gone, [1, 2, 3, 4, 5]);
    assert!(programs.by_key.is_empty() && programs.by_object.is_empty());
    Ok(())
}

#[test]
fn private_data_removal_includes_both_guid_extremes() {
    let mut gpu = Graphics::default();
    for owner in [0, 1, u64::MAX] {
        for guid in [0, 1, u128::MAX] {
            gpu.metadata.insert((owner, guid), vec![1]);
        }
    }
    gpu.forget_metadata(1);
    gpu.forget_metadata(1);
    assert_eq!(gpu.metadata.len(), 6);
    assert!(gpu.metadata.keys().all(|&(p, _)| p != 1));
    gpu.forget_metadata(u64::MAX);
    assert_eq!(gpu.metadata.len(), 3);
    gpu.forget_metadata(0);
    assert!(gpu.metadata.is_empty());
}

#[test]
fn patch_stages_are_independent_program_owners() -> Result<()> {
    let mut programs = Programs::default();
    let keys = [
        [1, 2, 3, 0, 0],
        [1, 2, 3, 4, 5],
        [1, 2, 3, 6, 5],
        [1, 2, 3, 4, 7],
    ];
    for (id, key) in keys.into_iter().enumerate() {
        assert_eq!(
            programs.get_or_create(key, || Ok(id as u32))?,
            (id as u32, true)
        );
    }
    let mut gone = Vec::new();
    programs.retire(4, |id| gone.push(id));
    gone.sort_unstable();
    assert_eq!(gone, [1, 3]);
    programs.retire(5, |id| gone.push(id));
    assert_eq!(gone, [1, 3, 2]);
    assert_eq!(programs.get_or_create(keys[0], || panic!())?, (0, false));
    assert_eq!(programs.get_or_create(keys[1], || Ok(4))?, (4, true));
    Ok(())
}
