use super::*;
use std::borrow::Cow;

impl Memory {
    pub(in crate::win::d3d12) fn argument_slice(
        &self,
        handle: u64,
        offset: u64,
        size: u64,
    ) -> Result<UploadSlice> {
        let reference = self.reference(handle)?;
        let r = &self.regions[&handle];
        if !offset.is_multiple_of(4)
            || !r.range(offset, size)
            || self.blocks[&r.block].desc.props[0] == READBACK
        {
            return Err("D3D12 indirect argument range".into());
        }
        Ok(UploadSlice {
            reference,
            offset,
            size,
        })
    }
}

impl UploadSlice {
    pub(in crate::win::d3d12) fn prefix(&self, size: u64) -> Self {
        debug_assert!(size <= self.size);
        Self { size, ..*self }
    }

    // A readback already reserves at least ALIGN bytes. Fetch both fields
    // in it when they belong to the same validated buffer and fit together.
    pub(in crate::win::d3d12) fn with_counter(&self, count: &Self) -> Option<(Self, usize, usize)> {
        if count.size != 4
            || count.reference.handle != self.reference.handle
            || count.reference.serial != self.reference.serial
        {
            return None;
        }
        let offset = self.offset.min(count.offset);
        let end = self
            .offset
            .checked_add(self.size)?
            .max(count.offset.checked_add(4)?);
        let size = end - offset;
        (size <= ALIGN).then(|| {
            (
                Self {
                    offset,
                    size,
                    ..*self
                },
                (self.offset - offset) as usize,
                (count.offset - offset) as usize,
            )
        })
    }

    pub(in crate::win::d3d12) fn local(&self, memory: &Memory) -> bool {
        memory
            .regions
            .get(&self.reference.handle)
            .is_some_and(|region| {
                region.serial == self.reference.serial
                    && memory.blocks[&region.block].desc.props[0] == DEFAULT
            })
    }

    fn access<'a>(&self, memory: &'a mut Memory) -> Result<(&'a Block, &'a mut Region)> {
        memory
            .access(self.reference, 0x200, 0x200, false)
            .map_err(|e| {
                if e == "released D3D12 copy buffer" {
                    "stale D3D12 indirect argument buffer".to_string()
                } else {
                    e
                }
            })
    }

    pub(in crate::win::d3d12) fn device_view(
        &self,
        memory: &mut Memory,
        image: &dyn Guest,
    ) -> Result<indirect::View> {
        let (block, r) = self.access(memory)?;
        let offset = r.offset + self.offset;
        let upload = if block.desc.props[0] == UPLOAD {
            image
                .bytes(block.guest + offset, self.size as usize)?
                .as_ptr()
        } else {
            std::ptr::null()
        };
        Ok(indirect::View {
            heap: block.raw,
            offset,
            upload,
        })
    }

    pub(in crate::win::d3d12) fn arguments<'a>(
        &self,
        raw: *mut c_void,
        memory: &mut Memory,
        image: &'a dyn Guest,
    ) -> Result<Cow<'a, [u8]>> {
        let (block, r) = self.access(memory)?;
        if block.desc.props[0] == UPLOAD {
            return Ok(Cow::Borrowed(self.read(memory, image)?));
        }
        // DEFAULT buffers may have been populated by earlier GPU work in this very list.
        // Read only the requested range, retiring the staging allocation even on failure.
        if self.size > 64 << 20 {
            return Err("D3D12 indirect readback exceeds 64 MiB".into());
        }
        let mut bytes = vec![0u8; self.size as usize];
        let mut staging = std::ptr::null_mut();
        unsafe {
            vk(
                black_heap_create12(
                    raw,
                    READBACK,
                    self.size.next_multiple_of(ALIGN),
                    0,
                    &mut staging,
                ),
                "create indirect staging",
            )?;
            let result = (|| {
                vk(
                    black_heap_copy12(
                        raw,
                        staging,
                        0,
                        block.raw,
                        r.offset + self.offset,
                        self.size,
                        std::ptr::null(),
                    ),
                    "copy indirect arguments",
                )?;
                vk(black_gpu_submit12(raw, 0), "submit indirect arguments")?;
                vk(black_gpu_complete(raw, 1), "wait for indirect arguments")?;
                vk(
                    black_heap_read12(raw, staging, 0, bytes.as_mut_ptr(), bytes.len()),
                    "read indirect arguments",
                )?;
                // Leave a valid command buffer even if the count or all work dimensions are zero.
                vk(
                    black_gpu_global_uav12(raw),
                    "resume after indirect arguments",
                )
            })();
            black_heap_release12(raw, staging);
            result?;
        }
        Ok(Cow::Owned(bytes))
    }
}

#[test]
fn indirect_device_views_validate_state_serial_and_placed_offsets() -> Result<()> {
    let image = crate::tests::vm(&[0xc3]).image;
    let mut memory = Memory::uav_fixture();
    memory.regions.get_mut(&1).unwrap().offset = 512;
    let args = memory.argument_slice(1, 12, 68)?;
    assert!(args.local(&memory));
    let view = args.device_view(&mut memory, &image)?;
    assert_eq!(view.offset, 524);
    assert!(view.upload.is_null());
    assert_eq!(memory.regions[&1].state, 0x200);
    assert!(memory.argument_slice(5, 0, 4).is_err());
    assert!(memory.argument_slice(1, 1, 4).is_err());
    assert!(memory.argument_slice(1, 8192, 4).is_err());
    memory.decay();
    memory.regions.get_mut(&1).unwrap().state = COPY_DEST;
    assert!(args.device_view(&mut memory, &image).is_ok());
    memory.regions.get_mut(&1).unwrap().serial += 1;
    assert!(!args.local(&memory));
    assert!(matches!(args.device_view(&mut memory, &image), Err(e)
        if e == "stale D3D12 indirect argument buffer"));
    Ok(())
}

#[test]
fn indirect_counter_and_rows_share_only_a_small_validated_buffer() {
    let view = |handle, serial, offset, size| UploadSlice {
        reference: Reference { handle, serial },
        offset,
        size,
    };
    let args = view(1, 2, 256, 108);
    for (counter, start, len) in [
        (192, 192, 172),
        (256, 256, 108),
        (368, 256, 116),
        (252 + ALIGN, 256, ALIGN),
    ] {
        let (span, row, n) = args.with_counter(&view(1, 2, counter, 4)).unwrap();
        assert_eq!((span.offset, span.size), (start, len));
        assert_eq!(row as u64 + start, 256);
        assert_eq!(n as u64 + start, counter);
    }
    assert!(args.with_counter(&view(2, 2, 192, 4)).is_none());
    assert!(args.with_counter(&view(1, 3, 192, 4)).is_none());
    assert!(args.with_counter(&view(1, 2, 256 + ALIGN, 4)).is_none());
    assert!(args.with_counter(&view(1, 2, u64::MAX, 4)).is_none());
}
