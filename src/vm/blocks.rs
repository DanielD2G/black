//! The translated blocks of a program, by guest address.
use crate::{arm::Block, hash::Numbers};
use std::collections::hash_map::IntoIter;

const PARTS: usize = 64;

/// A map that grows a part at a time. One map would move hundreds of
/// thousands of blocks at once, while every guest thread waits for the world.
pub(crate) struct Blocks {
    parts: [Numbers<u64, Block>; PARTS],
    len: usize,
    // Of the guest code that the blocks keep to compare.
    source: usize,
}

impl Default for Blocks {
    fn default() -> Self {
        Self {
            parts: std::array::from_fn(|_| Numbers::default()),
            len: 0,
            source: 0,
        }
    }
}

impl Blocks {
    fn part(ip: u64) -> usize {
        (ip ^ (ip >> 6)) as usize % PARTS
    }

    pub fn get(&self, ip: &u64) -> Option<&Block> {
        self.parts[Self::part(*ip)].get(ip)
    }

    pub fn contains_key(&self, ip: &u64) -> bool {
        self.parts[Self::part(*ip)].contains_key(ip)
    }

    pub fn insert(&mut self, ip: u64, block: Block) -> Option<Block> {
        self.source += block.bytes.len();
        let old = self.parts[Self::part(ip)].insert(ip, block);
        self.source -= old.as_ref().map_or(0, |b| b.bytes.len());
        self.len += usize::from(old.is_none());
        old
    }

    pub fn remove(&mut self, ip: &u64) -> Option<Block> {
        let old = self.parts[Self::part(*ip)].remove(ip);
        self.source -= old.as_ref().map_or(0, |b| b.bytes.len());
        self.len -= usize::from(old.is_some());
        old
    }

    pub fn clear(&mut self) {
        self.parts.iter_mut().for_each(Numbers::clear);
        self.len = 0;
        self.source = 0;
    }

    /// Leaves an empty map. The blocks go as the parts are read.
    pub fn take(&mut self) -> impl Iterator<Item = IntoIter<u64, Block>> + use<> {
        let parts = std::mem::take(self).parts.into_iter();
        parts.filter(|p| !p.is_empty()).map(Numbers::into_iter)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&u64, &Block)> {
        self.parts.iter().flatten()
    }

    /// What the map and the guest code in it take, without the code for the host.
    pub fn bytes(&self) -> usize {
        // A table has a slot and a byte of control for each bucket, a power of
        // two. At most seven of every eight count as capacity.
        let buckets = |n: usize| {
            if n == 0 {
                0
            } else {
                (n * 8 / 7).next_power_of_two()
            }
        };
        let slots: usize = self.parts.iter().map(|p| buckets(p.capacity())).sum();
        slots * (size_of::<(u64, Block)>() + 1) + self.source
    }

    pub fn len(&self) -> usize {
        self.len
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl std::ops::Index<&u64> for Blocks {
    type Output = Block;
    fn index(&self, ip: &u64) -> &Block {
        &self.parts[Self::part(*ip)][ip]
    }
}
