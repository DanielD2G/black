use super::*;

const CREATE: u32 = 120;
const UPDATE: u32 = 121;
const RELEASE: u32 = 122;
// Matches GEOMETRY_BUFFERS in native/geometry.h. Reuse advances the ID by a full table.
const SLOTS: u32 = 8192;

#[derive(Default)]
pub(super) struct Ids {
    issued: u32,
    free: Vec<u32>,
}

impl Ids {
    fn next(&self) -> Result<u32> {
        self.free
            .last()
            .copied()
            .or_else(|| (self.issued < SLOTS).then_some(self.issued + 1))
            .ok_or_else(|| "D3D11 display geometry buffer limit".into())
    }

    pub(super) fn create(
        &mut self,
        client: &mut lab::Client,
        bind: u32,
        usage: u32,
        size: u32,
        data: &[u8],
    ) -> Result<u32> {
        let id = self.next()?;
        client.record(CREATE, &[id, bind, usage, size], data)?;
        if self.free.pop().is_none() {
            self.issued += 1;
        }
        Ok(id)
    }

    pub(super) fn release(&mut self, client: &mut lab::Client, id: u32) -> Result<()> {
        client.record(RELEASE, &[id], &[])?;
        if let Some(next) = id.checked_add(SLOTS) {
            self.free.push(next);
        }
        Ok(())
    }
}

pub(super) fn update(client: &mut lab::Client, id: u32, offset: u32, data: &[u8]) -> Result<()> {
    client.record(UPDATE, &[id, offset], data)
}

#[cfg(feature = "apk")]
pub(in crate::win::d3d11) use receiver::Buffers;

#[cfg(feature = "apk")]
mod receiver {
    use super::*;

    #[derive(Default)]
    struct Slot {
        id: u32,
        native: u32,
        bind: u32,
        usage: u32,
        size: u32,
        initialized: bool,
    }

    impl Slot {
        fn validate_update(&self, offset: u32, len: usize) -> Result<()> {
            if len == 0
                || offset > self.size
                || len > (self.size - offset) as usize
                || self.usage == 1
                || (self.usage == 2 && !self.initialized && len != self.size as usize)
            {
                return Err("invalid D3D11 display geometry update".into());
            }
            Ok(())
        }
    }

    #[derive(Default)]
    pub(in crate::win::d3d11) struct Buffers {
        slots: Vec<Slot>,
        bytes: u32,
    }

    fn index(id: u32) -> usize {
        (id.wrapping_sub(1) % SLOTS) as usize
    }

    fn header<const N: usize>(data: &[u8]) -> Result<([u32; N], &[u8])> {
        let (prefix, body) = data
            .split_at_checked(N * 4)
            .ok_or("truncated D3D11 display geometry record")?;
        let fields = std::array::from_fn(|i| {
            u32::from_le_bytes(prefix[i * 4..i * 4 + 4].try_into().unwrap())
        });
        Ok((fields, body))
    }

    impl Buffers {
        fn slot(&self, id: u32) -> Result<&Slot> {
            self.slots
                .get(index(id))
                .filter(|s| s.native != 0 && s.id == id)
                .ok_or_else(|| "expired D3D11 display geometry buffer".into())
        }

        pub(in crate::win::d3d11) fn resolve(&self, id: u32, bind: u32) -> Result<u32> {
            let entry = self.slot(id)?;
            if !matches!(bind, 1 | 2) || (entry.bind & bind) == 0 {
                return Err("D3D11 display geometry bind mismatch".into());
            }
            Ok(entry.native)
        }

        fn create(&mut self, raw: *mut c_void, data: &[u8]) -> Result<()> {
            let ([id, bind, usage, size], initial) = header(data)?;
            if !(1..=3).contains(&bind)
                || usage > 2
                || !(1..=MAX_BYTES).contains(&size)
                || self.bytes + size > 256 << 20
                || (initial.is_empty() && usage == 1)
                || (!initial.is_empty() && initial.len() != size as usize)
            {
                return Err("invalid D3D11 display geometry description".into());
            }
            if self.slots.len() < SLOTS as usize && id as usize == self.slots.len() + 1 {
                self.slots.push(Slot {
                    id,
                    ..Default::default()
                });
            }
            let dest = self
                .slots
                .get_mut(index(id))
                .filter(|s| id != 0 && s.id == id && s.native == 0)
                .ok_or("invalid D3D11 display geometry ID")?;
            let mut native = 0;
            let src = if initial.is_empty() {
                std::ptr::null()
            } else {
                initial.as_ptr()
            };
            check(
                unsafe { black_gpu_buffer_create(raw, bind, size, src, &mut native) },
                "display geometry buffer",
            )?;
            *dest = Slot {
                id,
                native,
                bind,
                usage,
                size,
                initialized: !initial.is_empty(),
            };
            self.bytes += size;
            Ok(())
        }

        pub(in crate::win::d3d11) fn execute(
            &mut self,
            raw: *mut c_void,
            op: u32,
            data: &[u8],
        ) -> Result<()> {
            if raw.is_null() {
                return Err("missing D3D11 display GPU".into());
            }
            match op {
                CREATE => self.create(raw, data),
                UPDATE => {
                    let ([id, offset], bytes) = header(data)?;
                    let slot = self.slot(id)?;
                    slot.validate_update(offset, bytes.len())?;
                    check(
                        unsafe {
                            black_gpu_buffer_update(
                                raw,
                                slot.native,
                                offset,
                                bytes.as_ptr(),
                                bytes.len() as u32,
                            )
                        },
                        "display geometry update",
                    )?;
                    self.slots[index(id)].initialized = true;
                    Ok(())
                }
                RELEASE if data.len() == 4 => {
                    let ([id], _) = header(data)?;
                    let slot = self.slot(id)?;
                    unsafe { black_gpu_buffer_release(raw, slot.native) };
                    self.bytes -= slot.size;
                    self.slots[index(id)] = Slot {
                        id: id.checked_add(SLOTS).unwrap_or(0),
                        ..Default::default()
                    };
                    Ok(())
                }
                _ => Err("invalid D3D11 display geometry record".into()),
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn validates_binding_and_update_ranges() {
            let mut buffers = Buffers::default();
            let slot = Slot {
                id: 1,
                native: 7,
                bind: 2,
                usage: 0,
                size: 8,
                initialized: false,
            };
            assert!(slot.validate_update(0, 8).is_ok());
            assert!(slot.validate_update(1, 7).is_ok());
            for (offset, n) in [(0, 0), (8, 1), (1, 8), (u32::MAX, 1), (0, usize::MAX)] {
                assert!(slot.validate_update(offset, n).is_err());
            }
            buffers.slots.push(slot);
            assert_eq!(buffers.resolve(1, 2).unwrap(), 7);
            for (id, bind) in [(0, 2), (1, 0), (1, 1), (1, 3), (2, 2), (SLOTS + 1, 2)] {
                assert!(buffers.resolve(id, bind).is_err());
            }
        }

        #[cfg(black_mac_vulkan)]
        #[test]
        fn streams_vertex_and_index_buffers_on_vulkan() -> Result<()> {
            let mut gpu = Graphics::default();
            assert!(dxgi::Catalog::default().device(0, &mut gpu.raw)?);
            let mut buffers = Buffers::default();
            let submit = |buffers: &mut Buffers, op, words: &[u32]| {
                let data: Vec<u8> = words.iter().flat_map(|n| n.to_le_bytes()).collect();
                buffers.execute(gpu.raw, op, &data)
            };
            for packet in [
                &[1, 1, 0][..],
                &[0, 1, 0, 4],
                &[1, 0, 0, 4],
                &[1, 4, 0, 4],
                &[1, 1, 3, 4],
                &[1, 1, 1, 4],
                &[1, 1, 0, 0],
                &[1, 1, 0, MAX_BYTES + 1],
                &[1, 1, 0, 8, 123],
            ] {
                assert!(submit(&mut buffers, CREATE, packet).is_err());
            }
            submit(&mut buffers, CREATE, &[1, 1, 2, 8])?;
            submit(&mut buffers, CREATE, &[2, 2, 0, 8, 0, 0])?;
            assert!(submit(&mut buffers, CREATE, &[1, 1, 0, 4]).is_err());
            assert!(submit(&mut buffers, UPDATE, &[1, 0, 0]).is_err());
            submit(&mut buffers, UPDATE, &[1, 0, 100, 200])?;
            submit(&mut buffers, UPDATE, &[1, 4, 300])?;
            assert!(submit(&mut buffers, UPDATE, &[1, 5, 300]).is_err());
            submit(&mut buffers, UPDATE, &[2, 4, 3])?;
            assert_ne!(buffers.resolve(1, 1)?, buffers.resolve(2, 2)?);
            submit(&mut buffers, RELEASE, &[1])?;
            assert!(submit(&mut buffers, RELEASE, &[1]).is_err());
            assert!(submit(&mut buffers, CREATE, &[1, 1, 1, 4, 7]).is_err());
            let id = SLOTS + 1;
            submit(&mut buffers, CREATE, &[id, 3, 1, 4, 7])?;
            assert!(buffers.resolve(1, 1).is_err());
            assert_eq!(buffers.resolve(id, 1)?, buffers.resolve(id, 2)?);
            assert!(submit(&mut buffers, UPDATE, &[id, 0, 100]).is_err());
            assert!(submit(&mut buffers, UPDATE, &[1, 0, 100]).is_err());
            submit(&mut buffers, RELEASE, &[id])?;
            submit(&mut buffers, RELEASE, &[2])?;
            assert_eq!(buffers.bytes, 0);
            Ok(())
        }
    }
}
