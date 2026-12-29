use super::*;

fn check_extent(raw: &[u8], base: u32, offset: u32, z: u32, bytes: u64) -> Result<()> {
    let address = base
        .checked_add(offset)
        .filter(|n| n.is_multiple_of(4))
        .ok_or("invalid D3D12 linear UAV extent address")? as usize;
    let size = raw
        .get(address..address + 8)
        .ok_or("D3D12 linear UAV extent outside RAW view")?;
    let w = u32::from_le_bytes(size[..4].try_into().unwrap());
    let h = u32::from_le_bytes(size[4..].try_into().unwrap());
    if z != 1 || u64::from(w) * u64::from(h) > bytes / 4 {
        return Err("D3D12 linear UAV extent exceeds float buffer".into());
    }
    Ok(())
}

impl Dispatch {
    pub(super) fn linear_dispatch(
        &self,
        raw: *mut c_void,
        surfaces: &mut surfaces::Surfaces,
        #[cfg(feature = "lab")] mut remote: Option<&mut lab::Client>,
        samples: &mut Execution<'_>,
        memory: &mut memory::Memory,
    ) -> Result<()> {
        let shader = &self.kernel.shader;
        let limits = storage_limits(raw)?;
        let mut bytes = None;
        let mut base = None;
        let mut descriptor = None;
        let mut records = None;
        let image = samples.image;
        let uploads = samples.uploads;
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
                    (_, roots::Sample::Raw(view)) if shader.scatter.is_some() => {
                        let binding = &shader.bindings[i];
                        records = Some((
                            sampling::raw_data(image, uploads, view, binding)?,
                            binding.vectors * 4,
                        ));
                    }
                    #[cfg(feature = "lab")]
                    (
                        _,
                        roots::Sample::Image {
                            handle,
                            serial,
                            format,
                            ..
                        },
                    ) => {
                        if let Some(client) = &mut remote {
                            let source = surfaces
                                .get_mut(&handle)
                                .ok_or("expired D3D12 shader resource")?;
                            source.check_sample(serial, format, false)?;
                            client.stage_source(raw, source)?;
                            source.view(raw, format)?;
                        }
                    }
                    (_, roots::Sample::StorageBuffer(address)) => {
                        let encoded = image.bytes(address, 64)?;
                        descriptor = Some(address);
                        let mut binding = shader.bindings[i];
                        if binding.layers == d3d11::Binding::SCATTER {
                            binding.layers = d3d11::Binding::RAW;
                        }
                        samples.views.push(memory::BufferRequest {
                            binding,
                            counter: false,
                            encoded: encoded.try_into().unwrap(),
                        });
                    }
                    _ => (),
                }
                Ok(())
            })?;
        let [req] = &samples.views[..] else {
            return Err("expected one storage buffer UAV".into());
        };
        let length = u64::from_le_bytes(req.encoded[32..40].try_into().unwrap());
        let bytes = bytes.ok_or("missing linear RAW upload")?;
        let base = base.ok_or("missing linear base")?;
        match (shader.linear, shader.scatter, records) {
            // The device itself drops the writes past an exactly bounded buffer.
            (Some(_), None, None) if crate::dxil_spirv::bounds() & 1 != 0 => (),
            (Some(offset), None, None) => {
                check_extent(bytes, base, offset, self.groups[2], length)?
            }
            (None, Some(fields), Some(source)) if self.groups[1..] == [1, 1] => {
                let dispatched = self.groups[0]
                    .checked_mul(shader.threads[0])
                    .ok_or("D3D12 scatter dispatch size")?;
                check_scatter(
                    bytes,
                    base,
                    fields,
                    source,
                    (length, req.binding.vectors * 4),
                    dispatched,
                    samples.scatter,
                )?;
            }
            _ => return Err("invalid D3D12 linear or scatter dispatch".into()),
        }
        memory.resolve_into(samples.views, limits, samples.ranges)?;
        let [range] = &samples.ranges[..] else {
            return Err("expected one writable storage buffer".into());
        };
        let mut item = Bound12 {
            resource: memory.storage_ptr(range)?,
            format: range.bytes as u32,
            sampler: [0; 13],
        };
        item.sampler[0] = range.start as u32;
        item.sampler[1] = (range.start >> 32) as u32;
        let addr = descriptor.ok_or("missing D3D12 storage buffer address")?;
        let items = samples.resolve_bound(
            Some(&self.tables),
            &shader.bindings,
            surfaces,
            std::ptr::null_mut(),
            Some((addr, &item)),
        )?;
        submit(raw, self.kernel.id, shader, items, self.groups)
    }
}

#[test]
fn linear_extent_rejects_short_or_wrapping_ranges_and_repeated_depth() {
    let mut raw = [0; 16];
    raw[8..12].copy_from_slice(&53u32.to_le_bytes());
    raw[12..].copy_from_slice(&21u32.to_le_bytes());
    let bytes = 53 * 21 * 4;
    assert!(check_extent(&raw, 4, 4, 1, bytes).is_ok());
    assert!(check_extent(&raw, 4, 4, 2, bytes).is_err());
    assert!(check_extent(&raw, 4, 4, 1, bytes - 4).is_err());
    assert!(check_extent(&raw[..15], 4, 4, 1, bytes).is_err());
    assert!(check_extent(&raw, 1, 4, 1, bytes).is_err());
    assert!(check_extent(&raw, 12, u32::MAX - 3, 1, bytes).is_err());
    assert!(check_extent(&[255; 8], 0, 0, 1, u64::MAX).is_err());
}

fn check_scatter(
    raw: &[u8],
    base: u32,
    [first, count, field]: [u32; 3],
    (records, input_stride): (&[u8], u32),
    (bytes, output_stride): (u64, u32),
    dispatched: u32,
    indices: &mut Vec<u32>,
) -> Result<()> {
    let read = |offset: u32| -> Result<u32> {
        let start = base
            .checked_add(offset)
            .filter(|p| p.is_multiple_of(4))
            .ok_or("invalid D3D12 scatter address")? as usize;
        let data = raw
            .get(start..start + 4)
            .ok_or("D3D12 scatter parameter outside RAW view")?;
        Ok(u32::from_le_bytes(data.try_into().unwrap()))
    };
    let first = read(first)?;
    let count = read(count)?.min(dispatched);
    if !(4..=2048).contains(&input_stride)
        || !(4..=2048).contains(&output_stride)
        || !field.is_multiple_of(4)
        || field > input_stride - 4
        || !records.len().is_multiple_of(input_stride as usize)
        || !bytes.is_multiple_of(u64::from(output_stride))
        || count > 1 << 20
    {
        return Err("invalid D3D12 scatter stride or count".into());
    }
    if count == 0 {
        return Ok(());
    }
    let end = first
        .checked_add(count)
        .ok_or("D3D12 scatter index overflow")?;
    let stride = input_stride as usize;
    let span = records
        .get(first as usize * stride..end as usize * stride)
        .ok_or("D3D12 scatter input outside SRV")?;
    let limit = bytes / u64::from(output_stride);
    // One bit per output for dense work. Sparse views stay bounded by the active inputs.
    let words = limit.div_ceil(32);
    let dense = words <= u64::from(count);
    indices.clear();
    indices
        .try_reserve(words.min(u64::from(count)) as usize)
        .map_err(|_| "D3D12 scatter validation allocation")?;
    if dense {
        indices.resize(words as usize, 0);
    }
    for row in span.chunks_exact(stride) {
        let idx = u32::from_le_bytes(row[field as usize..field as usize + 4].try_into().unwrap());
        if idx == u32::MAX {
            continue;
        }
        if u64::from(idx) >= limit {
            return Err("D3D12 scatter destination outside UAV".into());
        }
        if dense {
            let word = &mut indices[(idx >> 5) as usize];
            let mask = 1 << (idx & 31);
            if *word & mask != 0 {
                return Err("duplicate D3D12 scatter destination".into());
            }
            *word |= mask;
        } else {
            indices.push(idx);
        }
    }
    if !dense {
        indices.sort_unstable();
        if indices.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err("duplicate D3D12 scatter destination".into());
        }
    }
    Ok(())
}

#[test]
fn scatter_checks_only_active_records_and_rejects_collisions() {
    let mut raw = [0; 16];
    raw[8..12].copy_from_slice(&1u32.to_le_bytes());
    raw[12..16].copy_from_slice(&3u32.to_le_bytes());
    let words = [0, 123, 2, 1, 1, 2, 1, u32::MAX, 7, 1];
    let input: Vec<_> = words.into_iter().flat_map(u32::to_le_bytes).collect();
    let check = |r: &[u8], field, threads, bytes| {
        check_scatter(
            r,
            4,
            [4, 8, field],
            (&input, 8),
            (bytes, 32),
            threads,
            &mut Vec::new(),
        )
    };
    assert!(check(&raw, 4, 4, 96).is_ok());
    assert!(check(&raw, 4, 2, 64).is_err());
    assert!(check(&raw, 0, 3, 96).is_err());
    assert!(check(&raw, 8, 3, 96).is_err());
    assert!(check(&raw[..15], 4, 1, 96).is_err());
    raw[12] = 4;
    assert!(check(&raw, 4, 3, 96).is_ok());
    assert!(check(&raw, 4, 4, 96).is_err());
    raw[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(check(&raw, 4, 4, 96).is_err());
}

#[test]
fn scatter_reuses_scratch_across_word_boundaries_and_sparse_ranges() {
    let mut scratch = Vec::new();
    let raw = [0, 0, 0, 0, 6, 0, 0, 0];
    for limit in [66, 1 << 24, 65, 192, 193, 66] {
        let mut run = |last: u32| {
            let values = [0u32, 31, 32, 63, u32::MAX, last];
            let input = values.map(u32::to_le_bytes);
            check_scatter(
                &raw,
                0,
                [0, 4, 0],
                (input.as_flattened(), 4),
                (limit * 32, 32),
                6,
                &mut scratch,
            )
        };
        assert!(run(64).is_ok());
        assert!(run(u32::MAX).is_ok());
        for duplicate in [0, 31, 32, 63] {
            assert_eq!(
                run(duplicate).unwrap_err(),
                "duplicate D3D12 scatter destination"
            );
        }
        assert_eq!(
            run(limit as u32).unwrap_err(),
            "D3D12 scatter destination outside UAV"
        );
        assert!(scratch.capacity() <= 16);
    }
}
