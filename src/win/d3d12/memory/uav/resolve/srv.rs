use super::*;

fn srv(m: &Memory, number: u32, handle: u64, first: u32, stride: u32) -> Result<BufferRequest> {
    let raw = u32::from(stride == 0);
    let desc = [
        39 * raw,
        1,
        5768,
        u32::MAX,
        first,
        0,
        4,
        stride,
        raw,
        u32::MAX,
    ];
    let mut encoded = [0u8; 64];
    encoded[0] = 1;
    encoded[8..16].copy_from_slice(&handle.to_le_bytes());
    for (dst, word) in encoded[16..56].as_chunks_mut::<4>().0.iter_mut().zip(desc) {
        *dst = word.to_le_bytes();
    }
    encoded[56..].copy_from_slice(&m.srv_serial(handle, &desc)?.to_le_bytes());
    Ok(BufferRequest {
        binding: d3d11::Binding {
            number,
            layers: d3d11::Binding::RAW,
            vectors: stride / 4,
        },
        counter: false,
        encoded,
    })
}

#[test]
fn mixed_storage_uses_original_heap_and_element_widths() -> Result<()> {
    let mut m = Memory::uav_fixture();
    let mut heap = m.blocks.remove(&3).unwrap();
    heap.desc.size = ALIGN * 2;
    m.blocks.insert(33, heap);
    let region = m.regions.get_mut(&3).unwrap();
    region.offset = ALIGN;
    region.block = 33;
    let mut views = vec![
        srv(&m, 0, 3, 16, 196)?,
        srv(&m, 1, 3, 16, 116)?,
        srv(&m, 2, 3, 16, 80)?,
        srv(&m, 3, 3, 16, 4)?,
        srv(&m, 127, 3, 16, 0)?,
        request(&m, 0, 2)?,
        request(&m, 1, 0)?,
    ];
    let mut ranges = Vec::new();
    let limits = BufferLimits { slots: 8, ..LIMITS };
    assert!(
        m.resolve_into(&views, BufferLimits { slots: 7, ..LIMITS }, &mut ranges)
            .is_err()
    );
    assert!(m.touched.is_empty());
    m.resolve_into(&views, limits, &mut ranges)?;
    assert_eq!(ranges.len(), 8);
    for (range, (binding, width)) in
        ranges
            .iter()
            .zip([(0, 196), (1, 116), (2, 80), (3, 4), (127, 4)])
    {
        assert_eq!(
            (range.binding, range.heap, range.start, range.bytes),
            (binding, 33, ALIGN + 16 * width, 4 * width)
        );
    }
    assert_eq!(ranges[6].binding, 168);
    assert_eq!(m.touched, [3, 1, 2]);
    assert_eq!(m.regions[&3].state, NON_PIXEL_SHADER_RESOURCE);
    assert_eq!(m.regions[&1].state, 8);
    m.decay();
    views.truncate(5);
    for number in 4..8 {
        views.push(srv(&m, number, 3, 16, 0)?);
    }
    assert!(
        m.resolve_into(
            &views,
            BufferLimits {
                slots: 16,
                ..LIMITS
            },
            &mut ranges
        )
        .is_err()
    );
    assert!(m.touched.is_empty());
    m.resolve_into(&views[..8], limits, &mut ranges)?;
    assert_eq!(m.touched, [3]);
    Ok(())
}

#[test]
fn rejects_malformed_incompatible_and_stale_srvs_before_committing() -> Result<()> {
    let mut m = Memory::uav_fixture();
    let raw = srv(&m, 127, 3, 16, 0)?;
    let write = request(&m, 0, 0)?;
    let mut invalid = vec![
        srv(&m, 0, 4, 0, 4)?,
        srv(&m, 128, 3, 0, 4)?,
        srv(&m, 0, 3, 4, 0)?,
    ];
    for (at, word) in [
        (0, 2),
        (4, 1),
        (8, 0),
        (8, 1),
        (16, 0),
        (20, 4),
        (24, 5769),
        (32, 1),
        (36, u32::MAX),
        (40, 0),
        (40, 2048),
        (44, 16),
        (48, 0),
        (56, 0),
        (60, 0),
    ] {
        let mut bad = raw;
        bad.encoded[at..at + 4].copy_from_slice(&word.to_le_bytes());
        invalid.push(bad);
    }
    let mut typed = raw;
    typed.encoded[16..20].copy_from_slice(&41u32.to_le_bytes());
    typed.encoded[48..52].fill(0);
    invalid.push(typed);
    let mut counter = raw;
    counter.counter = true;
    invalid.push(counter);
    let mut layers = raw;
    layers.binding.layers = 1;
    invalid.push(layers);
    let mut stride = srv(&m, 0, 3, 16, 196)?;
    stride.binding.vectors = 29;
    invalid.push(stride);
    for bad in invalid {
        assert!(m.resolve_buffer_uavs(&[write, bad], LIMITS).is_err());
    }
    assert!(m.resolve_buffer_uavs(&[raw, raw], LIMITS).is_err());
    assert!(
        m.resolve_buffer_uavs(
            &[raw],
            BufferLimits {
                bytes: 15,
                ..LIMITS
            }
        )
        .is_err()
    );
    for offset in [1, ALIGN, u64::MAX] {
        m.regions.get_mut(&3).unwrap().offset = offset;
        assert!(m.resolve_buffer_uavs(&[raw], LIMITS).is_err());
    }
    let region = m.regions.get_mut(&3).unwrap();
    region.offset = 0;
    region.serial += 1;
    assert!(m.resolve_buffer_uavs(&[write, raw], LIMITS).is_err());
    m.regions.remove(&3);
    assert!(m.resolve_buffer_uavs(&[write, raw], LIMITS).is_err());
    assert!(m.touched.is_empty());
    assert_eq!(m.regions[&1].state, 0);
    Ok(())
}

#[test]
fn storage_rejects_read_write_aliases_in_both_orders() -> Result<()> {
    let mut m = Memory::uav_fixture();
    let write = request(&m, 0, 2)?;
    m.regions.get_mut(&3).unwrap().block = 1;
    for read in [srv(&m, 1, 3, 0, 0)?, srv(&m, 1, 1, 16, 0)?] {
        for batch in [[write, read], [read, write]] {
            assert!(m.resolve_buffer_uavs(&batch, LIMITS).is_err());
        }
    }
    m.regions.get_mut(&3).unwrap().block = 2;
    let counter_alias = srv(&m, 1, 3, 1024, 0)?;
    assert!(
        m.resolve_buffer_uavs(&[counter_alias, write], LIMITS)
            .is_err()
    );
    assert!(m.touched.is_empty());
    m.regions.get_mut(&3).unwrap().block = 1;
    let adjacent = srv(&m, 1, 3, 16, 0)?;
    m.resolve_buffer_uavs(&[adjacent, write], LIMITS)?;
    Ok(())
}

#[test]
fn srv_state_combines_promoted_reads_but_respects_explicit_transitions() -> Result<()> {
    let mut m = Memory::uav_fixture();
    let read = srv(&m, 0, 1, 0, 4)?;
    let reference = m.reference(1)?;
    m.access(reference, COPY_SOURCE, COPY_SOURCE, false)?;
    m.resolve_buffer_uavs(&[read], LIMITS)?;
    assert_eq!(m.regions[&1].state, COPY_SOURCE | NON_PIXEL_SHADER_RESOURCE);
    m.decay();
    assert_eq!(m.regions[&1].state, 0);
    let image = crate::tests::vm(&[0xc3]).image;
    let mut before = 0;
    for after in [COPY_DEST, 8, 0x80, COPY_SOURCE, 0xc0, GENERIC_READ, 0x40] {
        let op = m
            .transition(1, before, after)?
            .ok_or("missing transition")?;
        m.execute(std::ptr::null_mut(), &image, &op, 0, std::ptr::null_mut())?;
        // Like Windows, a read in another explicit state runs and keeps that state.
        assert!(m.resolve_buffer_uavs(&[read], LIMITS).is_ok());
        assert_eq!(m.regions[&1].state, after);
        before = after;
    }
    Ok(())
}

#[test]
fn resolves_descriptor_written_by_create_shader_resource_view() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let mut cpu = Cpu::default();
    let device = img.gs + 0x800;
    sys.gpu12.objects[Device as usize] = Object {
        address: device,
        refs: 1,
    };
    sys.gpu12.memory = Memory::uav_fixture();
    let desc = img.stack - 256;
    let iid = desc + 64;
    let out = desc + 96;
    put_words(&mut img, desc, &[0, 2, 1, 0])?;
    img.put64(iid, Heap.iid() as u64)?;
    img.put64(iid + 8, (Heap.iid() >> 64) as u64)?;
    cpu.gpr[1] = device;
    cpu.gpr[2] = desc;
    cpu.gpr[8] = iid;
    cpu.gpr[9] = out;
    assert_eq!(sys.root_call("CreateDescriptorHeap", &cpu, &mut img)?, 0);
    cpu.gpr[1] = img.read64(out)?;
    cpu.gpr[2] = out;
    sys.root_call("GetCPUDescriptorHandleForHeapStart", &cpu, &mut img)?;
    let base = img.read64(out)?;
    for (index, stride) in [0, 116].into_iter().enumerate() {
        let raw = u32::from(stride == 0);
        put_words(
            &mut img,
            desc,
            &[39 * raw, 1, 5768, u32::MAX, 16, 0, 4, stride, raw, u32::MAX],
        )?;
        let handle = base + 64 * index as u64;
        cpu.gpr[1] = device;
        cpu.gpr[2] = 3;
        cpu.gpr[8] = desc;
        cpu.gpr[9] = handle;
        sys.root_call("CreateShaderResourceView", &cpu, &mut img)?;
        let start = img.offset(handle, 64)?;
        let req = BufferRequest {
            binding: d3d11::Binding {
                number: index as u32,
                layers: d3d11::Binding::RAW,
                vectors: stride / 4,
            },
            counter: false,
            encoded: img.mem[start..start + 64].try_into().unwrap(),
        };
        assert_eq!(
            req.encoded,
            srv(&sys.gpu12.memory, index as u32, 3, 16, stride)?.encoded
        );
        let ranges = sys.gpu12.memory.resolve_buffer_uavs(&[req], LIMITS)?;
        assert_eq!(ranges[0].start, 16 * u64::from(stride.max(4)));
    }
    Ok(())
}

#[cfg(all(feature = "ssbo-dxil", feature = "wave-dxil", feature = "guarded-dxil"))]
#[test]
fn paired_float_views_are_distinct_from_float_or_structured_views() -> Result<()> {
    let mut m = Memory::uav_fixture();
    let mut input = srv(&m, 0, 3, 32, 8)?;
    input.binding.layers = d3d11::Binding::FLOAT_BUFFER;
    input.encoded[16..20].copy_from_slice(&16u32.to_le_bytes());
    input.encoded[44..48].fill(0);
    let desc = [16, 1, 32, 0, 16, 0, 0, 0, 0, 0];
    let output = BufferRequest {
        binding: d3d11::Binding {
            number: 160,
            vectors: 2,
            layers: d3d11::Binding::FLOAT_BUFFER,
        },
        counter: false,
        encoded: m.buffer_uav(1, 0, desc)?,
    };
    assert!(m.buffer_uav(1, 2, desc).is_err());
    for i in [0, 1] {
        for field in [0, 1, 2, 3] {
            let mut bad = [input, output];
            match field {
                0 => bad[i].binding.layers = d3d11::Binding::RAW,
                1 => bad[i].binding.vectors = 1,
                2 => bad[i].encoded[if i == 0 { 56 } else { 16 }] ^= 1,
                _ => bad[i].counter = true,
            }
            assert!(m.resolve_buffer_uavs(&bad, LIMITS).is_err());
            assert!(m.touched.is_empty());
        }
    }
    let ranges = m.resolve_buffer_uavs(&[input, output], LIMITS)?;
    assert_eq!((ranges[0].start, ranges[0].bytes), (256, 32));
    assert_eq!((ranges[1].start, ranges[1].bytes), (256, 128));
    Ok(())
}
