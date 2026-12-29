use super::*;

unsafe extern "C" {
    fn black_surface_alias12(g: *mut c_void, before: *mut c_void, after: *mut c_void) -> i32;
}

// The guest sees a tightly packed heap (layout::allocation). Vulkan optimal
// images may have unrelated tilings, so move their raw blocks through that
// same heap, never through a format-converting blit.
impl Graphics {
    pub(in crate::win::d3d12) fn alias_barrier(
        &mut self,
        before: u64,
        after: u64,
    ) -> CallResult<()> {
        let placed = |id| self.surfaces.get(&id).filter(|s| s.placement.is_some());
        let mut src = placed(before);
        let dst = placed(after);
        // Buffers never leave the guest heap. No name at all means any image.
        if src.is_none() && dst.is_none() && (before, after) != (0, 0) {
            return self.record(Command::GlobalUav);
        }
        // There are no bytes to move to an image that already holds its own.
        // Naming it twice says so, and still makes it the owner.
        if let (Some(a), Some(b)) = (src, dst)
            && (a.raw == b.raw || a.placement.unwrap().0 != b.placement.unwrap().0)
        {
            src = dst;
        }
        self.record(Command::Alias(Box::new([
            src.map(|s| s.key),
            dst.map(|s| s.key),
        ])))
    }

    /// Images inside the guest heap already share its memory, so only their
    /// ownership changes. Reports whether that was the whole barrier.
    fn hand_over(&mut self, keys: &[Option<surfaces::Reference>; 2]) -> Result<bool> {
        let mut images = [Vec::new(), Vec::new()];
        for (key, images) in keys.iter().zip(&mut images) {
            let Some(key) = key else { continue };
            let s = self
                .surfaces
                .get(&key.handle)
                .filter(|s| s.key == *key)
                .ok_or("expired D3D12 placed texture")?;
            for layer in 0..s.layers {
                images.push(self.surfaces[&s.layer_handle(layer)?].raw);
            }
        }
        let [before, after] = images;
        let null = std::ptr::null_mut();
        let pairs: Vec<_> = if before.is_empty() && after.is_empty() {
            vec![(null, null)]
        } else if after.is_empty() {
            before.into_iter().map(|b| (b, null)).collect()
        } else {
            let first = before.first().copied().unwrap_or(null);
            after.into_iter().map(|a| (first, a)).collect()
        };
        for (before, after) in pairs {
            match unsafe { black_surface_alias12(self.raw, before, after) } {
                1 => return Ok(keys[0] == keys[1]),
                code => vk(code, "alias barrier")?,
            }
        }
        // The previous owner may share the image and have left it in a state
        // that hides it from shaders.
        if let Some(key) = &keys[1] {
            for layer in 0..self.surfaces[&key.handle].layers {
                let s = &self.surfaces[&key.handle];
                self.surfaces[&s.layer_handle(layer)?].show(self.raw);
            }
        }
        Ok(true)
    }

    pub(in crate::win::d3d12) fn switch_alias(
        &mut self,
        keys: &[Option<surfaces::Reference>; 2],
    ) -> Result<()> {
        vk(unsafe { black_gpu_global_uav12(self.raw) }, "alias barrier")?;
        if self.hand_over(keys)? {
            return Ok(());
        }
        for (i, key) in keys.iter().enumerate() {
            let Some(key) = key else { continue };
            let s = self
                .surfaces
                .get(&key.handle)
                .filter(|s| s.key == *key)
                .ok_or("expired D3D12 placed texture")?;
            let (heap, offset) = s.placement.unwrap();
            let (size, _) = layout::allocation(&s.desc).ok_or("invalid D3D12 alias layout")?;
            let (heap, mut offset) = self
                .memory
                .backing(self.raw, heap, offset, size)
                .ok_or("D3D12 alias backing allocation failed")?;
            let block = self.memory.blocks.get_mut(&heap).unwrap();
            if block.raw.is_null() {
                if i == 1 {
                    // No earlier alias has published bytes for this texture-only heap.
                    continue;
                }
                vk(
                    unsafe {
                        black_heap_create12(self.raw, DEFAULT, block.desc.size, 1, &mut block.raw)
                    },
                    "alias storage",
                )?;
            }
            for layer in 0..s.layers {
                let slice = &self.surfaces[&s.layer_handle(layer)?];
                for sub in 0..slice.image_layers() * (slice.desc[7] >> 16) {
                    let [w, h, d] = slice
                        .copy_extent(sub)
                        .ok_or("unsupported placed image layout")?;
                    let (pitch, rows) =
                        layout::packed_rows(slice.desc[8], w, h).ok_or("invalid placed image")?;
                    let region = [sub, 0, 0, 0, w, h, d];
                    vk(
                        unsafe {
                            tiles::black_tile12(
                                self.raw,
                                slice.raw,
                                std::ptr::null_mut(),
                                block.raw,
                                offset,
                                region.as_ptr(),
                                i32::from(i == 0),
                            )
                        },
                        "alias image transfer",
                    )?;
                    offset += u64::from(pitch) * u64::from(rows) * u64::from(d);
                }
            }
        }
        Ok(())
    }
}
