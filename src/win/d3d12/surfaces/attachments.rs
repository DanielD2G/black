use super::*;

unsafe extern "C" {
    fn black_join_layers12(
        gpu: *mut c_void,
        slices: *const *mut c_void,
        layers: u32,
        format: u32,
        out: *mut *mut c_void,
    ) -> i32;
    fn black_image_window12(
        gpu: *mut c_void,
        image: *mut c_void,
        mip: u32,
        slice: u32,
        out: *mut *mut c_void,
    ) -> i32;
    fn black_split_layers12(gpu: *mut c_void, array: *mut c_void, slices: *const *mut c_void);
}

impl Reference {
    // Siblings are allocated in consecutive serial order. This also works
    // for a view whose first slice is itself a synthetic sibling.
    pub(in crate::win::d3d12) fn relative(self, index: u32) -> Self {
        if index == 0 {
            return self;
        }
        let serial = self.serial + u64::from(index);
        Self {
            handle: (1 << 63) | serial,
            serial,
        }
    }

    /// Whether it names a slice of an array other than the first.
    pub(in crate::win::d3d12) fn is_sibling(self) -> bool {
        self.handle >> 63 != 0
    }
}

/// Names for the windows of one mip of an image. Each slice has a serial of its
/// own, consecutive like those of siblings, but only those with a view exist.
pub(in crate::win::d3d12) struct Windows {
    pub(super) mip: u32,
    slices: u32,
    pub(super) first: Reference,
}

impl Surface {
    /// Whether a target view of this part of the image needs a window. The first mip
    /// of a plain image and the slices of a split one are surfaces already.
    pub(super) fn windowed(&self, mip: u32) -> bool {
        self.layers == 1
            && !self.raw.is_null()
            && self.desc[9] == 1
            && (mip != 0
                || self.desc[0] == 4
                || self.image_layers() > 1
                || (self.desc[12] & ALLOW_DEPTH != 0 && self.desc[7] >> 16 > 1))
    }
}

impl Graphics {
    /// Creates the windows that an attachment view of this image needs.
    pub(in crate::win::d3d12) fn open_windows(&mut self, view: batch_args::View) -> Result<()> {
        let image = &self.surfaces[&view.resource];
        let depth = image.desc[12] & ALLOW_DEPTH != 0;
        let [format, first, count, mip] = if depth {
            let [format, flags, first, count] = view.fields;
            [format, first, count, flags >> 8]
        } else {
            view.fields
        };
        if !image.windowed(mip) {
            return Ok(());
        }
        let [_, _, _, _, w, _, h, levels, ..] = image.desc;
        let slices = if image.desc[0] == 4 {
            ((levels & 65535) >> mip).max(1)
        } else {
            image.image_layers()
        };
        let mut desc = image.desc;
        desc[0] = 3;
        (desc[4], desc[6]) = ((w >> mip).max(1), (h >> mip).max(1));
        // Not a whole image. What a pass leaves in it may be read through another name.
        desc[7] = 0;
        let (parent, heap, heap_flags) = (image.raw, image.heap, image.heap_flags);
        let windows = self.windows.entry(view.resource).or_default();
        let base = match windows.iter().find(|w| w.mip == mip) {
            Some(w) => w.first,
            None => {
                let serial = self.serial + 1;
                self.serial += u64::from(slices);
                let first = Reference {
                    handle: (1 << 63) | serial,
                    serial,
                };
                windows.push(Windows { mip, slices, first });
                first
            }
        };
        for slice in first..first + count {
            let key = base.relative(slice);
            if let Some(window) = self.surfaces.get(&key.handle) {
                if !depth {
                    window.view(self.raw, format)?;
                }
                continue;
            }
            let mut raw = std::ptr::null_mut();
            vk(
                unsafe { black_image_window12(self.raw, parent, mip, slice, &mut raw) },
                "render target window",
            )?;
            let window = Surface {
                key,
                #[cfg(feature = "lab")]
                snapshot: None,
                raw,
                refs: 1,
                layers: 1,
                desc,
                heap,
                heap_flags,
                placement: None,
                state: if depth { DEPTH_WRITE } else { RENDER_TARGET },
                promoted: Default::default(),
                usage: self.surface_usage.clone(),
            };
            let made = if depth {
                Ok(format)
            } else {
                window.view(self.raw, format)
            };
            self.surfaces.insert(key.handle, window);
            made?;
        }
        Ok(())
    }

    /// Windows die with their image, before it.
    pub(in crate::win::d3d12) fn close_windows(&mut self, image: u64) {
        for w in self.windows.remove(&image).unwrap_or_default() {
            for slice in 0..w.slices {
                if let Some(s) = self.surfaces.remove(&w.first.relative(slice).handle) {
                    unsafe { black_surface_release12(self.raw, s.raw) };
                }
            }
        }
    }

    pub(in crate::win::d3d12) fn color_attachment(
        &self,
        view: batch_args::View,
    ) -> Result<(Reference, u32, u32)> {
        let s = self
            .surfaces
            .get(&view.resource)
            .ok_or("missing D3D12 color target")?;
        let [format, first, count, mip] = view.fields;
        if s.windowed(mip) {
            let windows = self.windows.get(&view.resource);
            let key = windows
                .and_then(|list| list.iter().find(|w| w.mip == mip))
                .filter(|_| view.serial == s.key.serial && target_view(s.desc[8], format))
                .ok_or("invalid or expired D3D12 surface RTV")?
                .first
                .relative(first);
            return Ok((key, format, count));
        }
        let (format, range) = s.color_descriptor(view)?;
        let first = self.surfaces[&s.layer_handle(range.start)?].key;
        Ok((first, format, range.len() as u32))
    }
}

// Only split array attachments need a temporary array. Drop ends the render
// pass and records the scatter even if a later binding or draw fails.
pub(in crate::win::d3d12) struct Attachments {
    gpu: *mut c_void,
    arrays: Vec<(*mut c_void, Vec<*mut c_void>)>,
}
impl Attachments {
    pub(in crate::win::d3d12) fn new(gpu: *mut c_void) -> Self {
        Self {
            gpu,
            arrays: Vec::new(),
        }
    }
    pub(in crate::win::d3d12) fn join(
        &mut self,
        surfaces: &Surfaces,
        key: Reference,
        count: u32,
        format: u32,
    ) -> Result<*mut c_void> {
        let first = &surfaces[&key.handle];
        let mut slices = Vec::with_capacity(count as usize);
        for n in 0..count {
            let next = key.relative(n);
            let slice = surfaces
                .get(&next.handle)
                .filter(|s| s.key == next && s.state == first.state)
                .ok_or("incompatible D3D12 attachment layer state")?;
            slices.push(slice.draw_target()?);
        }
        let mut array = std::ptr::null_mut();
        vk(
            unsafe { black_join_layers12(self.gpu, slices.as_ptr(), count, format, &mut array) },
            "join attachment layers",
        )?;
        self.arrays.push((array, slices));
        Ok(array)
    }
}

impl Drop for Attachments {
    fn drop(&mut self) {
        for (array, slices) in &self.arrays {
            unsafe { black_split_layers12(self.gpu, *array, slices.as_ptr()) };
        }
    }
}
