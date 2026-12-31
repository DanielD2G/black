use super::*;

// Chunks are storage, never COM objects. Their keys are ordered by the GPU
// address of the first byte, in a namespace disjoint from guest handles.
const STORAGE: u64 = 1 << 63;
const EAGER: u64 = 64 << 20;

impl Description {
    pub(super) fn lazy(self, gpu: *mut c_void) -> bool {
        self.size > EAGER.min(unsafe { black_heap_limit12(gpu) })
    }
}

impl Memory {
    pub(super) fn next_range(&self, desc: Description) -> Option<(u64, u64)> {
        let start = self
            .next
            .max(1 << 38)
            .checked_next_multiple_of(desc.align)?;
        let end = start.checked_add(desc.size)?;
        (end < STORAGE).then_some((start, end))
    }

    // Try the containing allocation first. Only the slow path needs to
    // collect all the bindings crossed by a new alias.
    fn containing(&self, addr: u64, size: u64) -> Option<(u64, u64)> {
        let (&key, _) = self.parents.range(..=STORAGE | addr).next_back()?;
        let block = &self.blocks[&key];
        let delta = addr - block.gpu;
        (delta + size <= block.desc.size).then_some((key, delta))
    }

    fn overlaps(&self, addr: u64, size: u64) -> Vec<u64> {
        let key = STORAGE | addr;
        let mut keys = Vec::new();
        if let Some((&prev, _)) = self.parents.range(..key).next_back() {
            let b = &self.blocks[&prev];
            if b.gpu + b.desc.size > addr {
                keys.push(prev);
            }
        }
        keys.extend(self.parents.range(key..key + size).map(|(&k, _)| k));
        keys
    }

    fn install(&mut self, gpu: *mut c_void, heap: u64, block: Block) -> u64 {
        let key = STORAGE | block.gpu;
        if let Some(&priority) = self.priorities.get(&heap) {
            unsafe { black_priority12(gpu, block.raw, std::ptr::null_mut(), priority) };
        }
        if std::env::var_os("BLACK_HEAP_TRACE").is_some() {
            eprintln!(
                "compat heap12 backing size={} heap={heap:#x}",
                block.desc.size
            );
        }
        self.parents.insert(key, heap);
        self.blocks.insert(key, block);
        key
    }

    // Bound speculative storage even if the application starts many upload
    // heaps with a single page and never fills them. Include whole spans
    // allocated on demand. The parent index drops them on heap release.
    fn can_cover_upload(&self, heap: u64, bytes: u64) -> bool {
        let mut total = bytes;
        for (&key, &owner) in &self.parents {
            if owner == heap {
                return false;
            }
            let span = &self.blocks[&key];
            if span.desc.props[0] == UPLOAD {
                total += span.desc.size;
                if total > 4 * EAGER {
                    return false;
                }
            }
        }
        true
    }

    // Tile and image transfers have no guest mapping.
    pub(super) fn backing(
        &mut self,
        gpu: *mut c_void,
        heap: u64,
        offset: u64,
        size: u64,
    ) -> Option<(u64, u64)> {
        let h = &self.blocks[&heap];
        if !h.desc.lazy(gpu) {
            return Some((heap, offset));
        }
        let addr = h.gpu + offset;
        if let Some(found) = self.containing(addr, size) {
            return Some(found);
        }
        if !self.overlaps(addr, size).is_empty() {
            return None;
        }
        let desc = Description { size, ..h.desc };
        let raw = desc.create(gpu);
        if raw.is_null() {
            return None;
        }
        Some((self.install(gpu, heap, Block::span(desc, raw, addr, 0)), 0))
    }

    pub(super) fn storage_keys(&self, block: &Block) -> Vec<u64> {
        let start = STORAGE | block.gpu;
        self.parents
            .range(start..start + block.desc.size)
            .map(|(&key, _)| key)
            .collect()
    }
}

impl Block {
    fn span(desc: Description, raw: *mut c_void, gpu: u64, guest: u64) -> Self {
        Self {
            desc,
            raw,
            gpu,
            guest,
            refs: 0,
            children: 0,
            dirty: Default::default(),
        }
    }
}

unsafe extern "C" {
    fn black_heap_used12(heap: *const c_void) -> i32;
    fn black_heap_preserve12(
        g: *mut c_void,
        dst: *mut c_void,
        offset: u64,
        src: *mut c_void,
    ) -> i32;
}

impl System {
    pub(super) fn placed_backing12(
        &mut self,
        img: &mut Image,
        heap: u64,
        offset: u64,
        size: u64,
    ) -> Result<Option<(u64, u64)>> {
        let g = &mut self.gpu12;
        let m = &g.memory;
        let h = &m.blocks[&heap];
        if !h.desc.lazy(g.raw) {
            return Ok(Some((heap, offset)));
        }
        let addr = h.gpu + offset;
        if let Some(found) = m.containing(addr, size) {
            return Ok(Some(found));
        }
        let keys = m.overlaps(addr, size);
        let mut start = addr;
        let mut end = addr + size;
        for &key in &keys {
            // A sparse binding points at the original device memory.
            if m.reserved.values().any(|r| r.uses_storage(key)) {
                return Ok(None);
            }
            let b = &m.blocks[&key];
            start = start.min(b.gpu);
            end = end.max(b.gpu + b.desc.size);
        }
        let desc = Description {
            size: end - start,
            ..h.desc
        };
        let limit = unsafe { black_heap_limit12(g.raw) };
        if desc.size > limit {
            return Ok(None);
        }
        let kind = desc.props[0];
        let (base, bytes, mut range) = (h.gpu, h.desc.size, h.guest);
        let fresh = range == 0 && keys.is_empty() && desc.direct(g.raw);
        let direct = fresh && desc.size == bytes;
        // A growing upload at the start of a heap otherwise needs two copies
        // and a new buffer for every extension. Try one direct mapping before
        // the first address escapes. Keep large or sparse reservations lazy.
        if fresh
            && kind == UPLOAD
            && offset == 0
            && desc.size < bytes
            && bytes <= limit.min(2 * EAGER)
            && m.can_cover_upload(heap, bytes)
        {
            let whole = h.desc;
            self.trim_uploads12(img)?;
            let guest = self.virtual_alloc(img, 0, bytes, 0x3000, 4)?;
            if guest != 0 {
                let mut raw = std::ptr::null_mut();
                if self.map_host12(img, kind, guest, bytes, &mut raw) == 0 {
                    if std::env::var_os("BLACK_HEAP_TRACE").is_some() {
                        eprintln!("compat heap12 direct upload size={bytes} heap={heap:#x}");
                    }
                    let block = Block::span(whole, raw, base, guest);
                    let g = &mut self.gpu12;
                    return Ok(Some((g.memory.install(g.raw, heap, block), 0)));
                }
                self.virtual_free(img, guest, 0, 0x8000)?;
            }
        }
        // A partial placement can grow in either direction while mapped.
        // Reserve the addresses once, committing only the pages in use.
        // A whole host-visible heap can still use a single direct mapping.
        let (guest, raw) = if direct {
            let Some(storage) = self.guest_storage12(img, desc, std::ptr::null_mut(), desc.size)?
            else {
                return Ok(None);
            };
            storage
        } else {
            let mut guest = 0;
            if kind != DEFAULT {
                if range == 0 {
                    range = self.virtual_alloc(img, 0, bytes, 0x2000, 4)?;
                    if range == 0 {
                        return Ok(None);
                    }
                    self.gpu12.memory.blocks.get_mut(&heap).unwrap().guest = range;
                }
                guest = self.virtual_alloc(img, range + (start - base), desc.size, 0x1000, 4)?;
                if guest == 0 {
                    return Ok(None);
                }
            }
            let raw = desc.create(self.gpu12.raw);
            if raw.is_null() {
                return Ok(None);
            }
            (guest, raw)
        };
        let block = Block::span(desc, raw, start, guest);
        let g = &mut self.gpu12;
        if !keys.is_empty() {
            if kind != UPLOAD
                && let Err(err) = g.preserve_spans(img, &block, &keys)
            {
                unsafe { black_heap_release12(g.raw, raw) };
                return Err(err);
            }
            let m = &mut g.memory;
            for &key in &keys {
                m.parents.remove(&key);
                let old = m.blocks.remove(&key).unwrap();
                unsafe { black_heap_release12(g.raw, old.raw) };
            }
            g.pipeline.forget();
        }
        let m = &mut g.memory;
        let key = m.install(g.raw, heap, block);
        if !keys.is_empty() {
            for &(base, id) in m.addresses.range((start, 0)..(end, 0)) {
                let r = m.regions.get_mut(&id).unwrap();
                r.block = key;
                r.checks.shift(base - start - r.offset);
                r.offset = base - start;
                let upload = g.uploads.handles.get(&id).copied().unwrap_or(0);
                if upload != 0 {
                    let buffer = g.uploads.slots[upload as usize - 1].as_mut().unwrap();
                    buffer.home = buffer.home.map(|_| (raw as usize, r.offset));
                }
                g.converter
                    .index
                    .buffers
                    .add(base, id, &m.blocks[&key], r, upload);
            }
        }
        Ok(Some((key, addr - start)))
    }

    /// Frees what the device keeps of released upload blocks above its limit.
    pub(super) fn trim_uploads12(&mut self, img: &mut Image) -> Result<()> {
        loop {
            match unsafe { black_upload_evict12(self.gpu12.raw) } {
                0 => return Ok(()),
                1 => {} // another thread took the range, which is never used again
                guest => {
                    self.virtual_free(img, guest, 0, 0x8000)?;
                }
            }
        }
    }

    pub(super) fn free_storage12(&mut self, img: &mut Image, block: Block) -> Result<()> {
        let gpu = self.gpu12.raw;
        let parked = !block.raw.is_null()
            && unsafe { black_upload_park12(gpu, block.raw, block.guest) } != 0;
        if !block.raw.is_null() {
            unsafe { black_heap_release12(gpu, block.raw) };
        }
        if block.guest != 0 && !parked {
            self.virtual_free(img, block.guest, 0, 0x8000)?;
        }
        if parked {
            self.trim_uploads12(img)
        } else {
            Ok(())
        }
    }
}

impl Graphics {
    // Only growth across a previously used binding needs synchronization.
    // Finish its writes and publish old readbacks before retiring any storage.
    fn preserve_spans(&mut self, img: &mut Image, dst: &Block, keys: &[u64]) -> Result<()> {
        if !keys
            .iter()
            .any(|k| unsafe { black_heap_used12(self.memory.blocks[k].raw) != 0 })
        {
            return Ok(());
        }
        if self.busy() {
            // A future queue wait can outlive all the work submitted so far.
            let driving = self.queue.drives(self.queue.between());
            let result = self.complete(true);
            self.queue.drives(driving);
            result?;
        }
        self.memory.publish_readbacks(self.raw, img, true)?;
        for key in keys {
            let src = &self.memory.blocks[key];
            vk(
                unsafe { black_heap_preserve12(self.raw, dst.raw, src.gpu - dst.gpu, src.raw) },
                "grow placed buffer",
            )?;
        }
        if dst.desc.props[0] == DEFAULT {
            vk(
                unsafe { black_gpu_submit12(self.raw, 0) },
                "submit placed buffer copy",
            )?;
            vk(
                unsafe { black_gpu_complete(self.raw, 1) },
                "wait for placed buffer copy",
            )?;
        }
        Ok(())
    }
}

#[test]
fn covering_a_prefix_respects_existing_spans_and_the_total_upload_limit() {
    let mut memory = Memory::default();
    let bytes = EAGER * 2;
    let span = |kind, base| {
        let desc = Description {
            size: bytes,
            props: [kind, 0, 0, 1, 1],
            align: ALIGN,
            flags: 0,
        };
        Block::span(desc, std::ptr::null_mut(), base, 0)
    };
    let gpu = std::ptr::null_mut();
    memory.install(gpu, 1, span(DEFAULT, 0));
    memory.install(gpu, 2, span(UPLOAD, bytes));
    assert!(!memory.can_cover_upload(2, bytes));
    assert!(memory.can_cover_upload(3, bytes));
    let third = memory.install(gpu, 3, span(UPLOAD, bytes * 2));
    assert!(!memory.can_cover_upload(4, bytes));
    memory.parents.remove(&third);
    memory.blocks.remove(&third);
    assert!(memory.can_cover_upload(4, bytes));
}
