use super::*;
use std::hash::{Hash, Hasher};

/// Finds the equal ones among entries that stay. Whoever adds an entry gives the
/// hash of what tells it apart, which needs neither the entries nor their device.
#[derive(Default)]
pub(super) struct ShaderIndex {
    heads: Vec<u32>,
    // The hash of each entry, and the one before it in its bucket. Zero ends it.
    links: Vec<(u64, u32)>,
}

impl ShaderIndex {
    const BUCKETS: usize = 4096;

    fn hash(key: impl Hash) -> u64 {
        let mut hash = crate::hash::Number::default();
        key.hash(&mut hash);
        hash.finish()
    }

    fn find(&self, hash: u64, same: impl Fn(usize) -> bool) -> Option<usize> {
        let mut id = *self.heads.get(hash as usize % Self::BUCKETS)?;
        while id != 0 {
            let index = id as usize - 1;
            let (other, before) = self.links[index];
            // Equal hashes are not enough: a program chooses its shaders.
            if other == hash && same(index) {
                return Some(index);
            }
            id = before;
        }
        None
    }

    fn add(&mut self, hash: u64) {
        // Only the entries that the budget admits come here.
        const { assert!(MAX_PROGRAMS <= u32::MAX as usize) };
        self.heads.resize(Self::BUCKETS, 0);
        let head = &mut self.heads[hash as usize % Self::BUCKETS];
        self.links.push((hash, *head));
        *head = self.links.len() as u32;
    }
}

/// A pipeline as the program describes it, with its shaders lowered. The device
/// has not seen it yet, and any thread can get this far without it.
pub(in crate::win::d3d12) struct Draft {
    pso: Pso,
    blueprint: Option<spirv::Blueprint>,
    hash: u64,
}

impl Draft {
    pub(in crate::win::d3d12) fn graphics(
        signature: &roots::Named,
        img: &dyn Guest,
        ptr: u64,
        raw: *mut c_void,
        caps: &features::Caps,
    ) -> Result<Self> {
        let (p, blueprint) = Program::parse(signature, img, ptr, raw, caps)?;
        let hash = ShaderIndex::hash((
            &p.signature,
            p.format,
            p.depth_format,
            p.samples,
            &p.raster.mrt.formats,
            &p.raster.mrt.writes,
            p.raster.color,
            p.raster.depth,
            &p.shaders.vertex,
            &p.shaders.pixel,
            &p.tessellation,
        ));
        Ok(Self {
            pso: Pso::Graphics(Arc::new(p)),
            blueprint,
            hash,
        })
    }

    pub(in crate::win::d3d12) fn compute(
        signature: &roots::Named,
        img: &dyn Guest,
        ptr: u64,
        raw: *mut c_void,
    ) -> Result<Self> {
        let (k, blueprint) = Kernel::parse(signature, img, ptr, raw)?;
        Ok(Self {
            hash: ShaderIndex::hash((&k.signature, &k.shader.words)),
            pso: Pso::Compute(Arc::new(k)),
            blueprint,
        })
    }

    /// Leaves less to do for `build`. This too can happen beside the device.
    pub(in crate::win::d3d12) fn prepare(&mut self, raw: *mut c_void, gate: &Arc<recorder::Gate>) {
        if let Some(blueprint) = &mut self.blueprint {
            blueprint.prepare(raw, gate);
        }
    }

    /// Has the device make what it needs of its own.
    pub(in crate::win::d3d12) fn build(&mut self, raw: *mut c_void) -> Result<()> {
        let native = match &mut self.pso {
            Pso::Graphics(p) => Arc::get_mut(p)
                .and_then(|p| p.native.as_mut())
                .map(|native| &mut native.pipeline),
            Pso::Compute(k) => Arc::get_mut(k).and_then(Kernel::native_mut),
        };
        let (Some(native), Some(blueprint)) = (native, &mut self.blueprint) else {
            return Ok(());
        };
        let result = native.build(raw, blueprint);
        if let (Err(_), Some(record)) = (&result, &native.record) {
            eprintln!("compat {record}");
        }
        result
    }
}

impl Pipeline {
    /// Keeps a pipeline, or returns the equal one that came before. None if there
    /// is no more room.
    pub(in crate::win::d3d12) fn keep(&mut self, draft: Draft) -> Option<Pso> {
        let hash = draft.hash;
        match draft.pso {
            Pso::Graphics(program) => self.keep_program(program, hash).map(Pso::Graphics),
            Pso::Compute(kernel) => self.keep_kernel(kernel, hash).map(Pso::Compute),
        }
    }

    fn keep_program(&mut self, mut program: Arc<Program>, hash: u64) -> Option<Arc<Program>> {
        let known = self
            .graphics_index
            .find(hash, |i| self.programs[i].same(&program));
        if let Some(known) = known {
            return Some(Arc::clone(&self.programs[known]));
        }
        let extra = program.native.as_ref().map_or(0, |n| {
            n.extra.iter().map(|(_, words)| words.len()).sum::<usize>()
        });
        let bytes = (extra + program.shaders.vertex.len() + program.shaders.pixel.len()) * 4
            + program
                .tessellation
                .as_ref()
                .map_or(0, |patch| patch.bytes());
        #[cfg(feature = "lab")]
        let source = program
            .source
            .as_ref()
            .map_or(0, |[vs, ps]| vs.len() + ps.len());
        #[cfg(not(feature = "lab"))]
        let source = 0;
        if !self.budget.reserve(self.programs.len(), bytes, source) {
            return None;
        }
        Arc::get_mut(&mut program)?.raster.program = self.programs.len() as u32 + 1;
        self.graphics_index.add(hash);
        self.programs.push(Arc::clone(&program));
        Some(program)
    }

    fn keep_kernel(&mut self, mut kernel: Arc<Kernel>, hash: u64) -> Option<Arc<Kernel>> {
        let known = self
            .compute_index
            .find(hash, |i| self.kernels[i].same(&kernel));
        if let Some(known) = known {
            return Some(Arc::clone(&self.kernels[known]));
        }
        let bytes = kernel.shader.words.len() * 4;
        #[cfg(feature = "lab")]
        let source = kernel.source.as_ref().map_or(0, |cs| cs.len());
        #[cfg(not(feature = "lab"))]
        let source = 0;
        if !self.budget.reserve(self.kernels.len(), bytes, source) {
            return None;
        }
        Arc::get_mut(&mut kernel)?.id = self.kernels.len() as u32 + 1;
        self.compute_index.add(hash);
        self.kernels.push(Arc::clone(&kernel));
        Some(kernel)
    }
}

impl Program {
    fn same(&self, other: &Self) -> bool {
        self.format == other.format
            && self.raster.color == other.raster.color
            && self.depth_format == other.depth_format
            && self.samples == other.samples
            && self.raster.lines == other.raster.lines
            && self.raster.depth_clamp == other.raster.depth_clamp
            && self.raster.cull == other.raster.cull
            && self.raster.ccw == other.raster.ccw
            && self.raster.depth == other.raster.depth
            && self.raster.bias == other.raster.bias
            && self.stencil == other.stencil
            && self.raster.mrt == other.raster.mrt
            && self.signature == other.signature
            && self.plan == other.plan
            && self.shaders == other.shaders
            && self.tessellation == other.tessellation
            && self.native == other.native
    }
}

#[test]
fn index_confirms_collisions_and_finds_every_entry() {
    let mut index = ShaderIndex::default();
    assert_eq!(index.find(7, |_| true), None);
    // Entries come in pairs with one hash, and many hashes share a bucket.
    let hash = |i: usize| (i as u64 / 2) << 8;
    for i in 0..MAX_PROGRAMS {
        assert_eq!(index.find(hash(i), |at| at == i), None);
        index.add(hash(i));
    }
    for i in [0, 1, 2, 128, 129, MAX_PROGRAMS / 2, MAX_PROGRAMS - 1] {
        assert_eq!(index.find(hash(i), |at| at == i), Some(i));
        assert_eq!(index.find(hash(i), |_| false), None);
    }
    assert_eq!(index.find(hash(MAX_PROGRAMS), |_| true), None);
}

#[test]
fn index_hash_depends_on_every_word_of_a_shader() {
    let shader: Vec<u32> = (0..100).collect();
    let hash = ShaderIndex::hash(&shader);
    assert_eq!(hash, ShaderIndex::hash(shader.clone()));
    for i in 0..shader.len() {
        let mut other = shader.clone();
        other[i] ^= 1 << (i % 32);
        assert_ne!(hash, ShaderIndex::hash(&other));
    }
    assert_ne!(hash, ShaderIndex::hash(&shader[..99]));
}
