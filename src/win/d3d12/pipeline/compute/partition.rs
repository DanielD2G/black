use super::*;
use d3d11::Binding;

const fn buffer(number: u32, vectors: u32) -> Binding {
    Binding {
        number,
        vectors,
        layers: Binding::RAW,
    }
}
pub(super) const PHYSICAL: [Binding; 5] = [
    Binding {
        number: 144,
        vectors: 1,
        layers: 0,
    },
    buffer(160, 1),
    buffer(161, 1),
    buffer(168, 0),
    buffer(169, 0),
];
pub(super) fn validate(shader: &d3d11::ComputeShader) -> Result<()> {
    if shader.threads != [8, 8, 1]
        || shader.bindings != [buffer(1, 0), PHYSICAL[0], PHYSICAL[1], PHYSICAL[2]]
        || shader.sum_pitch.is_some()
        || shader.scatter.is_some()
        || shader.linear.is_some()
        || shader.window.is_some()
    {
        return Err("invalid DXIL partition layout".into());
    }
    Ok(())
}
#[cfg(feature = "ssbo-dxil")]
impl Dispatch {
    pub(super) fn partition_dispatch(
        &self,
        raw: *mut c_void,
        samples: &mut Execution<'_>,
        memory: &mut memory::Memory,
    ) -> Result<()> {
        let limits = storage_limits(raw)?;
        let image = samples.image;
        let uploads = samples.uploads;
        let shader = &self.kernel.shader;
        let mut bytes = None;
        let mut base = None;
        samples.transition();
        samples.views.clear();
        self.tables
            .resolve_uploads(samples.roots, image, uploads, |i, s| {
                match (i, s) {
                    (0, roots::Sample::Raw(view)) => {
                        bytes = Some(sampling::raw_data(
                            image,
                            uploads,
                            view,
                            &shader.bindings[0],
                        )?)
                    }
                    (1, roots::Sample::Constants(values)) => base = values.first().copied(),
                    (1, roots::Sample::Buffer { address, size }) => {
                        let data = sampling::constant_data(image, uploads, address, size, 16)?;
                        base = Some(u32::from_le_bytes(data[..4].try_into().unwrap()));
                    }
                    (2 | 3, roots::Sample::StorageBuffer(addr)) => {
                        let p = image.offset(addr, 64)?;
                        samples.views.push(memory::BufferRequest {
                            binding: shader.bindings[i],
                            counter: true,
                            encoded: image.mem[p..p + 64].try_into().unwrap(),
                        });
                    }
                    _ => return Err("invalid D3D12 partition descriptor".into()),
                }
                Ok(())
            })?;
        let base = base.ok_or("missing partition constant")? as usize;
        let mut origin = [0u8; 16];
        origin[..8].copy_from_slice(
            bytes
                .and_then(|data| data.get(base..base + 8))
                .ok_or("missing partition origin")?,
        );
        memory.resolve_into(samples.views, limits, samples.ranges)?;
        let mut items = [Bound12 {
            resource: std::ptr::null(),
            format: 0,
            sampler: [0; 13],
        }; 5];
        items[0].resource = origin.as_ptr().cast();
        items[0].format = 16;
        for range in samples.ranges.iter() {
            let i = PHYSICAL
                .iter()
                .position(|b| b.number == range.binding)
                .ok_or("unexpected partition view")?;
            let item = &mut items[i];
            item.resource = memory.storage_ptr(range)?;
            item.format = range.bytes as u32;
            item.sampler[0] = range.start as u32;
            item.sampler[1] = (range.start >> 32) as u32;
        }
        if items.iter().any(|v| v.resource.is_null() || v.format == 0) {
            return Err("incomplete partition bindings".into());
        }
        submit(raw, self.kernel.id, shader, &items, self.groups)
    }
}
