use super::super::regions::{Area, Footprint};
use super::*;

unsafe extern "C" {
    fn black_transfer_box12(
        gpu: *mut c_void,
        surface: *mut c_void,
        sub: u32,
        heap: *mut c_void,
        offset: u64,
        pitch: u32,
        rows: u32,
        area: *const Area,
        write: i32,
        upload: *const u8,
    ) -> i32;
}

impl Memory {
    pub(in crate::win::d3d12) fn default_buffer(&self, handle: u64) -> bool {
        self.regions
            .get(&handle)
            .is_some_and(|r| self.blocks[&r.block].desc.props[0] == DEFAULT)
    }
    pub(in crate::win::d3d12) fn region_buffer(
        &self,
        handle: u64,
        f: Footprint,
        upload: bool,
    ) -> Result<Reference> {
        let reference = self.reference(handle)?;
        let r = &self.regions[&handle];
        let kind = self.blocks[&r.block].desc.props[0];
        if !r.range(f.offset, f.len) || kind == if upload { READBACK } else { UPLOAD } {
            return Err("invalid D3D12 texture buffer".into());
        }
        Ok(reference)
    }
    #[allow(clippy::too_many_arguments)]
    pub(in crate::win::d3d12) fn transfer_box(
        &mut self,
        raw: *mut c_void,
        img: &dyn Guest,
        surface: *mut c_void,
        mip: u32,
        buffer: Reference,
        f: Footprint,
        area: Area,
        upload: bool,
    ) -> Result<()> {
        let required = if upload { COPY_SOURCE } else { COPY_DEST };
        let (heap, r) = self.access(buffer, required, required, false)?;
        let start = r.offset + f.offset;
        let data = if heap.desc.props[0] == UPLOAD {
            img.bytes(heap.guest + start, f.len as usize)?.as_ptr()
        } else {
            std::ptr::null()
        };
        vk(
            unsafe {
                black_transfer_box12(
                    raw,
                    surface,
                    mip,
                    heap.raw,
                    start,
                    f.pitch,
                    f.rows,
                    &area,
                    i32::from(upload),
                    data,
                )
            },
            "texture region transfer",
        )?;
        if !upload {
            if heap.desc.props[0] == READBACK {
                heap.mark(start, f.len)
            } else {
                r.checks.write(start, f.len, None)
            }
        }
        Ok(())
    }
}
