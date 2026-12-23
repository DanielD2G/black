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
            .max(1 << 36)
            .checked_next_multiple_of(desc.align)?;
        let end = start.checked_add(desc.size)?;
        (end < STORAGE).then_some((start, end))
    }

    // Pool suballocations are as large as the placed range. This avoids
    // allocating holes and lets placements straddle arbitrary pool boundaries.
    // The original allocation stays alive for aliases until the heap dies.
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
        let key = STORAGE | addr;
        if let Some((&previous, _)) = self.parents.range(..=key).next_back() {
            let block = &self.blocks[&previous];
            let delta = key - previous;
            if delta < block.desc.size {
                return (size <= block.desc.size - delta).then_some((previous, delta));
            }
        }
        if self.parents.range(key..key + size).next().is_some() {
            // An overlapping view would require one buffer spanning distinct
            // bindings. Never return an independent, incoherent alias.
            return None;
        }
        let desc = Description { size, ..h.desc };
        let raw = desc.create(gpu);
        if raw.is_null() {
            return None;
        }
        if let Some(&priority) = self.priorities.get(&heap) {
            unsafe { black_priority12(gpu, raw, std::ptr::null_mut(), priority) };
        }
        self.parents.insert(key, heap);
        self.blocks.insert(
            key,
            Block {
                desc,
                raw,
                gpu: addr,
                guest: 0,
                refs: 0,
                children: 0,
                dirty: Default::default(),
            },
        );
        Some((key, 0))
    }

    pub(super) fn storage_keys(&self, block: &Block) -> Vec<u64> {
        let start = STORAGE | block.gpu;
        self.parents
            .range(start..start + block.desc.size)
            .map(|(&key, _)| key)
            .collect()
    }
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
        let Some((key, local)) = g.memory.backing(g.raw, heap, offset, size) else {
            return Ok(None);
        };
        let block = &g.memory.blocks[&key];
        if block.desc.props[0] != DEFAULT && block.guest == 0 {
            let bytes = block.desc.size;
            let guest = self.virtual_alloc(img, 0, bytes, 0x3000, 4)?;
            if guest == 0 {
                let g = &mut self.gpu12;
                let block = g.memory.blocks.remove(&key).unwrap();
                g.memory.parents.remove(&key);
                unsafe { black_heap_release12(g.raw, block.raw) };
                return Ok(None);
            }
            self.gpu12.memory.blocks.get_mut(&key).unwrap().guest = guest;
        }
        Ok(Some((key, local)))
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
