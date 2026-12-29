// Cache only the result of analyzing a pair of linked shaders, never a
// program, its layout, or any of the driver's objects.
use super::dxbc::{
    Shader,
    prime::{Study, recipe::faded::Faded},
};
use std::collections::HashMap;
use std::sync::Arc;

// Keep the pairs for the life of the device, up to a byte budget. A game
// can release shaders and create new ones indefinitely.
const LIMIT: usize = 32 << 20;
type Pixels = HashMap<Box<[u32]>, Arc<Prepared>>;

#[derive(Default)]
pub(super) struct Analyses {
    pairs: HashMap<Box<[u32]>, Pixels>,
    bytes: usize,
}

pub(super) struct Prepared {
    pub study: Study,
    pub recipes: Vec<(u64, Vec<[u32; 3]>)>,
    pub faded: Vec<Faded>,
}

impl Prepared {
    fn new(vs: &mut Shader, ps: &mut Shader) -> Self {
        let recipes = vs
            .recipes(ps)
            .into_iter()
            .map(|r| (r.hash, r.packed()))
            .collect();
        Self {
            study: ps.study(),
            recipes,
            faded: vs.faded(ps),
        }
    }
}

impl Analyses {
    fn get(&self, vertex: &[u32], pixel: &[u32]) -> Option<&Arc<Prepared>> {
        self.pairs.get(vertex)?.get(pixel)
    }

    fn remember(&mut self, vertex: &[u32], pixel: &[u32], result: &Arc<Prepared>) {
        let pixels = self.pairs.get(vertex);
        if pixels.is_some_and(|p| p.contains_key(pixel)) {
            return;
        }
        // Charge the retained buffers, plus space for both map entries.
        let mut bytes = size_of_val(pixel)
            + size_of::<Prepared>()
            + 2 * size_of::<(Box<[u32]>, Arc<Prepared>)>();
        if pixels.is_none() {
            bytes += size_of_val(vertex) + 2 * size_of::<(Box<[u32]>, Pixels)>();
        }
        bytes += (result.study.alone.capacity() + result.study.split.capacity()) * 4;
        bytes += result.recipes.capacity() * size_of::<(u64, Vec<[u32; 3]>)>();
        bytes += result
            .recipes
            .iter()
            .map(|(_, words)| words.capacity() * 12)
            .sum::<usize>();
        bytes += result.faded.capacity() * size_of::<Faded>();
        if bytes > LIMIT - self.bytes {
            return;
        }
        self.bytes += bytes;
        self.pairs
            .entry(vertex.into())
            .or_default()
            .insert(pixel.into(), Arc::clone(result));
    }

    pub(super) fn prepare(&mut self, vs: &mut Shader, ps: &mut Shader) -> Arc<Prepared> {
        vs.steady();
        // Linkage and precision decorations are part of the key. Recipes
        // only add missing NoContraction marks and ignore them when tracing
        // expressions. Reusing a marked pair needs no changes to its words.
        if let Some(result) = self.get(&vs.words, &ps.words) {
            return Arc::clone(result);
        }
        let result = Arc::new(Prepared::new(vs, ps));
        self.remember(&vs.words, &ps.words, &result);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_stages_must_match_every_word() {
        let mut cache = Analyses::default();
        let plan = Arc::new(Prepared {
            study: Study::default(),
            recipes: vec![(2, vec![[1, 2, 3]])],
            faded: Vec::new(),
        });
        cache.remember(&[1, 2], &[3, 4], &plan);
        let bytes = cache.bytes;
        assert!(bytes > 0);
        cache.remember(&[1, 2], &[3, 4], &plan);
        assert_eq!(cache.bytes, bytes);
        assert!(Arc::ptr_eq(cache.get(&[1, 2], &[3, 4]).unwrap(), &plan));
        assert!(cache.get(&[1, 5], &[3, 4]).is_none());
        assert!(cache.get(&[1, 2], &[3, 5]).is_none());
        assert!(cache.get(&[3, 4], &[1, 2]).is_none());
    }

    #[test]
    fn a_full_cache_keeps_old_pairs_and_does_not_retain_new_ones() {
        let mut cache = Analyses::default();
        let plan = Arc::new(Prepared {
            study: Study::default(),
            recipes: Vec::new(),
            faded: Vec::new(),
        });
        cache.remember(&[1], &[2], &plan);
        cache.bytes = LIMIT;
        cache.remember(&[1], &[3], &plan);
        cache.remember(&[4], &[3], &plan);
        assert_eq!(cache.bytes, LIMIT);
        assert_eq!(cache.pairs.len(), 1);
        assert!(cache.get(&[1], &[3]).is_none());
        assert!(cache.get(&[1], &[2]).is_some());
        assert_eq!(Arc::strong_count(&plan), 2);
    }
}
