//! A cheap hasher for maps keyed by Black's own numbers: import addresses,
//! thread ids, handles. Not for keys an outside party can choose, since equal
//! hashes are easy to construct.
use std::hash::{BuildHasherDefault, Hasher};

pub(crate) type Numbers<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<Number>>;
pub(crate) type NumberSet<K> = std::collections::HashSet<K, BuildHasherDefault<Number>>;

#[derive(Default)]
pub(crate) struct Number(u64);

impl Hasher for Number {
    #[inline]
    fn write_u64(&mut self, value: u64) {
        // The map uses both ends of the hash. Folding the wide product lets
        // every key bit reach both, even for keys that differ by a multiple of 16.
        let wide = u128::from(self.0 ^ value ^ 0x243f_6a88_85a3_08d3)
            * u128::from(0x9e37_79b9_7f4a_7c15_u64);
        self.0 = wide as u64 ^ (wide >> 64) as u64;
    }
    #[inline]
    fn write_u32(&mut self, value: u32) {
        self.write_u64(u64::from(value));
    }
    #[inline]
    fn write_u8(&mut self, value: u8) {
        self.write_u64(u64::from(value));
    }
    #[inline]
    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }
    fn write(&mut self, bytes: &[u8]) {
        for part in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..part.len()].copy_from_slice(part);
            self.write_u64(u64::from_le_bytes(word));
        }
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hash::Hash;

    fn hash(key: impl Hash) -> u64 {
        let mut state = Number::default();
        key.hash(&mut state);
        state.finish()
    }

    // The bucket comes from the low bits and the tag from the top seven.
    #[test]
    fn import_addresses_spread_over_buckets_and_tags() {
        for step in [1, 8, 16, 4096, 1 << 32] {
            let mut buckets = vec![0u32; 1024];
            let mut tags = [0u32; 128];
            for i in 0..4096u64 {
                let h = hash(crate::pe::IMPORTS + i * step);
                buckets[(h & 1023) as usize] += 1;
                tags[(h >> 57) as usize] += 1;
            }
            assert!(*buckets.iter().max().unwrap() <= 20, "step {step}");
            assert!(*tags.iter().max().unwrap() <= 96, "step {step}");
        }
    }

    #[test]
    fn compound_keys_depend_on_every_part_and_its_order() {
        assert_ne!(hash((1u32, 2u64)), hash((2u32, 1u64)));
        assert_ne!(hash((1u32, 2u64)), hash((1u32, 3u64)));
        assert_ne!(hash("jit"), hash("wake"));
        let mut map = Numbers::<(u32, u64), u64>::default();
        for tid in 0..64 {
            for ip in 0..256 {
                *map.entry((tid, ip * 16)).or_default() += ip;
            }
        }
        assert_eq!(map.len(), 64 * 256);
        assert!((0..64).all(|tid| map[&(tid, 4080)] == 255));
    }
}
