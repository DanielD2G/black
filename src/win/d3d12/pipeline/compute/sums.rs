use super::*;

pub(super) fn validate(shader: &d3d11::ComputeShader, pitch: u32) -> Result<()> {
    use d3d11::Binding;
    let [raw, cb, source, outputs @ ..] = shader.bindings.as_slice() else {
        return Err("missing D3D12 sum bindings".into());
    };
    let shape = |b: &Binding| (b.number, b.vectors, b.layers);
    let valid = match (pitch, outputs) {
        (0, [x, y]) => {
            shape(source) == (0, 2, Binding::RAW)
                && matches!(shape(x), (160, 1..=512, Binding::RAW))
                && matches!(shape(y), (161, 1..=512, Binding::RAW))
        }
        (1..=32768, [out]) => {
            pitch.is_power_of_two()
                && shape(source) == (0, 0, u32::MAX - 1)
                && shape(out) == (160, 2, Binding::FLOAT_BUFFER)
        }
        _ => false,
    };
    if !valid
        || shape(raw) != (1, 0, Binding::RAW)
        || shape(cb) != (144, 1, 0)
        || !matches!(shader.threads, [32 | 64, 1, 1])
        || shader.linear.is_some()
        || shader.scatter.is_some()
        || shader.window.is_some()
    {
        return Err("invalid D3D12 sum layout".into());
    }
    Ok(())
}

#[cfg(feature = "ssbo-dxil")]
impl Dispatch {
    pub(super) fn sum_dispatch(
        &self,
        raw: *mut c_void,
        surfaces: &mut surfaces::Surfaces,
        #[cfg(feature = "lab")] mut remote: Option<&mut lab::Client>,
        samples: &mut Execution<'_>,
        memory: &mut memory::Memory,
        pitch: u32,
    ) -> Result<()> {
        let shader = &self.kernel.shader;
        let [x, y, z] = self.groups;
        let width = shader.threads[0];
        let limits = storage_limits(raw)?;
        let output_bytes = if pitch == 0 {
            if y != 1 || z != 1 || shader.bindings[3..].iter().any(|b| x > b.vectors) {
                return Err("invalid D3D12 sum group offset".into());
            }
            u64::from(x) * 4
        } else {
            if x != 1 || y > pitch {
                return Err("invalid D3D12 sum row pitch".into());
            }
            (u64::from(z.saturating_sub(1)) * u64::from(pitch) + u64::from(y)) * 8
        };
        samples.transition();
        samples.views.clear();
        let image = samples.image;
        let mut items = [Bound12 {
            resource: std::ptr::null(),
            format: 0,
            sampler: [0; 13],
        }; 3];
        self.tables
            .resolve_uploads(samples.roots, image, samples.uploads, |i, sample| {
                match (i, sample) {
                    (0, roots::Sample::Raw(_))
                    | (1, roots::Sample::Constants(_) | roots::Sample::Buffer { .. }) => (),
                    (
                        2,
                        roots::Sample::Image {
                            handle,
                            serial,
                            dimension: 8,
                            format: RG32_FLOAT,
                            mapping: roots::IDENTITY,
                        },
                    ) if pitch != 0 => {
                        let source = surfaces
                            .get_mut(&handle)
                            .ok_or("expired D3D12 sum source")?;
                        if !source.matches_binding(8, shader.bindings[i].layers)
                            || !source
                                .copy_extent(0)
                                .is_some_and(|[w, h, d]| w >= width && h >= y && d >= z)
                        {
                            return Err("D3D12 sum volume too small".into());
                        }
                        #[cfg(feature = "lab")]
                        if let Some(client) = &mut remote {
                            source.check_sample(serial, RG32_FLOAT, false)?;
                            client.stage_source(raw, source)?;
                            source.view(raw, RG32_FLOAT)?;
                        }
                        items[0].resource =
                            source.sampled(serial, RG32_FLOAT, false, std::ptr::null_mut())?;
                        items[0].format = RG32_FLOAT;
                    }
                    (2.., roots::Sample::StorageBuffer(addr)) if i != 2 || pitch == 0 => {
                        let encoded = image.bytes(addr, 64)?;
                        let mut binding = shader.bindings[i];
                        let encoded: &[u8; 64] = encoded.try_into().unwrap();
                        if i == 2 {
                            binding.layers = d3d11::Binding::FLOAT_BUFFER;
                            let count = u32::from_le_bytes(encoded[40..44].try_into().unwrap());
                            if u64::from(count) < u64::from(x) * u64::from(width) {
                                return Err("D3D12 sum input too small".into());
                            }
                        } else if u64::from_le_bytes(encoded[32..40].try_into().unwrap())
                            < output_bytes
                        {
                            return Err("D3D12 sum output too small".into());
                        }
                        samples.views.push(memory::BufferRequest {
                            binding,
                            counter: false,
                            encoded: *encoded,
                        });
                    }
                    _ => return Err("D3D12 sum descriptor class mismatch".into()),
                }
                Ok(())
            })?;
        memory.resolve_into(samples.views, limits, samples.ranges)?;
        for range in samples.ranges.iter() {
            let index = match range.binding {
                0 => 0,
                160 => 1,
                161 => 2,
                _ => return Err("unexpected D3D12 sum buffer".into()),
            };
            let item = &mut items[index];
            item.resource = memory.storage_ptr(range)?;
            item.format = range.bytes as u32;
            item.sampler[0] = range.start as u32;
            item.sampler[1] = (range.start >> 32) as u32;
        }
        let items = &items[..shader.bindings.len() - 2];
        if items
            .iter()
            .any(|item| item.resource.is_null() || item.format == 0)
        {
            return Err("incomplete D3D12 sum descriptors".into());
        }
        // The first two bindings only compute descriptor indices on the CPU.
        submit(raw, self.kernel.id, shader, items, self.groups)
    }
}
