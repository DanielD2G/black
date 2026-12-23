//! The translated blocks of a program, by guest address.
use crate::arm::Block;
use std::collections::HashMap;

const PARTS: usize = 64;

/// A map that grows a part at a time. One map would move hundreds of
/// thousands of blocks at once, while every guest thread waits for the world.
pub(crate) struct Blocks([HashMap<u64, Block>; PARTS]);

impl Default for Blocks {
    fn default() -> Self {
        Self(std::array::from_fn(|_| HashMap::new()))
    }
}

impl Blocks {
    fn part(ip: u64) -> usize {
        (ip ^ (ip >> 6)) as usize % PARTS
    }

    pub fn get(&self, ip: &u64) -> Option<&Block> {
        self.0[Self::part(*ip)].get(ip)
    }

    pub fn contains_key(&self, ip: &u64) -> bool {
        self.0[Self::part(*ip)].contains_key(ip)
    }

    pub fn insert(&mut self, ip: u64, block: Block) -> Option<Block> {
        self.0[Self::part(ip)].insert(ip, block)
    }

    pub fn remove(&mut self, ip: &u64) -> Option<Block> {
        self.0[Self::part(*ip)].remove(ip)
    }

    pub fn clear(&mut self) {
        self.0.iter_mut().for_each(HashMap::clear);
    }

    pub fn iter(&self) -> impl Iterator<Item = (&u64, &Block)> {
        self.0.iter().flatten()
    }

    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    pub fn len(&self) -> usize {
        self.0.iter().map(HashMap::len).sum()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl std::ops::Index<&u64> for Blocks {
    type Output = Block;
    fn index(&self, ip: &u64) -> &Block {
        &self.0[Self::part(*ip)][ip]
    }
}
