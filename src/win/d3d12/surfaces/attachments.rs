use super::*;

unsafe extern "C" {
    fn black_join_layers12(
        gpu: *mut c_void,
        slices: *const *mut c_void,
        layers: u32,
        format: u32,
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
}

impl Graphics {
    pub(in crate::win::d3d12) fn color_attachment(
        &self,
        view: batch_args::View,
    ) -> Result<(Reference, u32, u32)> {
        let s = self
            .surfaces
            .get(&view.resource)
            .ok_or("missing D3D12 color target")?;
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
