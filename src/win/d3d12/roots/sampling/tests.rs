use super::*;

#[test]
fn compute_direct_heap_keeps_order_scope_and_runtime_uav_validation() -> Result<()> {
    use d3d11::{Binding, HeapBinding, Registers12};
    let layout = |flags, visible| {
        signature(vec![
            1, 2, 24, 0, 0, flags, 3, visible, 48, 1, visible, 56, 1, 1, 14, 0, 2,
        ])
    };
    let sig = layout(0x43e, 0);
    let image = Binding {
        number: 0,
        layers: 1,
        vectors: 0,
    };
    let bindings = [
        Binding {
            number: 167,
            ..image
        },
        Binding {
            number: 144,
            layers: 0,
            vectors: 1,
        },
        image,
        Binding {
            number: 1,
            layers: Binding::RAW,
            vectors: 0,
        },
    ];
    let src = HeapBinding {
        number: 0,
        raw: 1,
        constant: 144,
        word: 1,
        offset: 4,
    };
    let dst = HeapBinding {
        number: 167,
        offset: 8,
        ..src
    };
    let mut map = Registers12 {
        slots: vec![(167, 0), (158, 0), (0, 0), (1, 1)],
        heaps: vec![src, dst],
    };
    let plan = sig.dispatch_sampling(&bindings, &map)?;
    let mut bad = bindings;
    bad[2].layers = Binding::RAW;
    assert!(sig.dispatch_sampling(&bad, &map).is_err());
    let identity = signature(vec![1, 1, 24, 0, 0, 0, 3, 0, 36, 1, 0]);
    let unmapped = Registers12::default();
    assert!(
        identity
            .dispatch_sampling(&bindings[3..], &unmapped)
            .is_ok()
    );
    bad[3].layers = 1;
    assert!(identity.dispatch_sampling(&bad[3..], &unmapped).is_err());
    for bad in [layout(0x800, 0), layout(0x400, 1), layout(0x400, 5)] {
        assert!(bad.dispatch_sampling(&bindings, &map).is_err());
    }
    for bad in [
        src,
        HeapBinding { word: 2, ..dst },
        HeapBinding { offset: 3, ..dst },
        HeapBinding { constant: 1, ..dst },
        HeapBinding { raw: 167, ..dst },
    ] {
        map.heaps[1] = bad;
        assert!(sig.dispatch_sampling(&bindings, &map).is_err());
    }
    map.heaps[1] = HeapBinding { offset: 12, ..dst };
    assert!(sig.dispatch_sampling(&bindings, &map)? != plan);
    map.heaps[1] = dst;
    map.slots[3] = (1, 0);
    assert!(sig.dispatch_sampling(&bindings, &map).is_err());
    map.slots[3] = (1, 1);
    map.slots[1] = (1, 1);
    assert!(sig.dispatch_sampling(&bindings, &map).is_err());

    let mut img = crate::tests::vm(&[0xc3]).image;
    let base = img.gs + 0x800;
    let raw = img.gs + 0x400;
    let mut uploads = Uploads::default();
    uploads.add(
        17,
        Buffer {
            handle: 0,
            address: raw,
            size: 64,
            srv_serial: Some(3),
            home: None,
        },
        0x1000,
    );
    let mut roots = Roots::default();
    roots.objects.insert(1, object(Signature(sig.0)));
    roots.objects.insert(
        10,
        object(Descriptors(ShaderHeap {
            serial: 11,
            base,
            kind: 0,
            count: 2,
            visible: true,
            node: 0,
        })),
    );
    img.put64(base - 8, 10)?;
    roots.set_heaps(&img, 1, base - 8)?;
    roots.set_signature(0, 1)?;
    assert!(roots.tables(&plan).is_err());
    roots.set_signature(1, 1)?;
    let bound = roots.bound[1].as_mut().unwrap();
    bound.values[0] = 0x1000;
    let Parameter::Constants { first, .. } = bound.layout.parameters[1] else {
        unreachable!()
    };
    bound.constants[first + 1] = 8;
    let tables = roots.tables(&plan)?.unwrap();
    roots.set_heaps(&img, 0, 0)?;
    assert!(roots.tables(&plan).is_err());

    let resolve = |img: &Image| {
        tables.resolve_uploads(&roots, img, &uploads, |i, value| {
            match (i, value) {
                (
                    0,
                    Sample::Storage {
                        handle: 0x300000007,
                        serial: 0x20000000b,
                        format: 28,
                    },
                )
                | (
                    2,
                    Sample::Image {
                        handle: 0x200000005,
                        dimension: 4,
                        ..
                    },
                )
                | (3, Sample::Raw(RawView::Address(0x1000))) => {}
                (1, Sample::Constants(words)) => assert_eq!(words, [0, 8, 0, 0]),
                _ => panic!("incorrect compute descriptor or binding order"),
            }
            Ok(())
        })
    };
    write(&mut img, base, SRV);
    write(&mut img, base + STRIDE, UAV);
    put32(&mut img, raw + 12, 0)?;
    for bad in [0, 2, u32::MAX] {
        put32(&mut img, raw + 16, bad)?;
        assert!(resolve(&img).is_err());
    }
    put32(&mut img, raw + 16, 1)?;
    resolve(&img)?;
    for (at, value) in [(2, 0), (4, 10), (5, 8), (6, 1), (14, 0)] {
        let mut invalid = UAV;
        invalid[at] = value;
        if at == 2 || at == 14 {
            invalid[at + 1] = 0;
        }
        write(&mut img, base + STRIDE, invalid);
        assert!(resolve(&img).is_err());
    }
    write(&mut img, base + STRIDE, UAV);
    put32(&mut img, raw + 12, 1)?;
    assert!(resolve(&img).is_err());
    Ok(())
}

fn signature(words: Vec<u32>) -> InputSignature {
    InputSignature(Arc::new(Layout::from_words(words).unwrap()))
}

#[test]
fn root_mapping_respects_visibility_spaces_and_ranges() {
    let sig = |visibility, space, flags| {
        signature(vec![
            1, 1, 24, 0, 0, flags, 0, visibility, 36, 1, 44, 0, 2, 4, space, 3,
        ])
    };
    let ps = sig(5, 0, 1);
    assert!(matches!(
        ps.source(165, 0, BindPoint::Draw),
        Ok(Source::Table {
            slot: 0,
            ty: 0,
            offset: 4,
            ..
        })
    ));
    for missing in [5, 163, 166, 288, 304, 320] {
        assert!(ps.source(missing, 0, BindPoint::Draw).is_err());
    }
    assert!(sig(1, 0, 1).source(5, 0, BindPoint::Draw).is_ok());
    assert!(sig(0, 0, 1).source(5, 0, BindPoint::Draw).is_ok());
    assert!(sig(0, 1, 1).source(165, 0, BindPoint::Draw).is_err());
    assert!(sig(0, 0, 33).source(165, 0, BindPoint::Draw).is_err());
    assert!(sig(1, 0, 3).source(5, 0, BindPoint::Draw).is_err());
    assert!(sig(4, 0, 1).source(5, 0, BindPoint::Draw).is_err());
    assert!(sig(1, 7, 3).source(5, 7, BindPoint::Draw).is_err());
    assert!(sig(5, 7, 33).source(165, 7, BindPoint::Draw).is_err());
    assert!(sig(1, 7, 1).source(165, 7, BindPoint::Draw).is_err());
    assert!(
        Roots::default()
            .tables(&ps.sampling(std::iter::empty()).unwrap())
            .unwrap()
            .is_none()
    );
}

#[test]
fn descriptor_spaces_share_the_append_cursor_but_not_bindings() {
    for (ty, binding) in [(0, 160), (2, 304), (3, 288)] {
        let mut data = vec![1, 2, 24, 0, 0, 1, 0, 5, 48, 0, 5, 56, 1, 64, 2, 84];
        data.extend([ty, 1, 0, 2, 0]);
        data.extend([ty, 3, 0, 1, 2]);
        data.extend([ty, 1, 0, 0, u32::MAX]);
        let sig = signature(data);
        assert!(matches!(
            sig.source(binding, 0, BindPoint::Draw),
            Ok(Source::Table {
                slot: 1,
                offset: 5,
                ..
            })
        ));
        assert!(sig.source(binding + 1, 0, BindPoint::Draw).is_err());
        for (number, space, expected_slot, expected_offset) in [
            (binding, 1, 1, 2),
            (binding + 2, 1, 1, 4),
            (binding, 2, 0, 0),
        ] {
            assert!(matches!(
                sig.source(number, space, BindPoint::Draw),
                Ok(Source::Table { slot, offset, .. })
                    if slot == expected_slot && offset == expected_offset
            ));
        }
        assert!(sig.source(binding, 3, BindPoint::Draw).is_err());
    }
}

#[test]
fn compute_requires_all_visibility_and_ignores_graphics_denials() {
    let table = |ty, visibility, space| {
        signature(vec![
            1, 1, 24, 0, 0, 0x3e, 0, visibility, 36, 1, 44, ty, 128, 0, space, 3,
        ])
    };
    for (ty, base, count) in [(0, 0, 128), (3, 128, 16), (2, 144, 14), (1, 160, 8)] {
        let sig = table(ty, 0, 0);
        for slot in [0, count - 1] {
            assert!(matches!(
                sig.source(base + slot, 0, BindPoint::Dispatch),
                Ok(Source::Table { ty: kind, offset, .. }) if kind == ty && offset == slot + 3
            ));
        }
        assert!(sig.source(base + count, 0, BindPoint::Dispatch).is_err());
        assert!(sig.source(base, 0, BindPoint::Draw).is_err());
        assert!(
            table(ty, 0, 1)
                .compute_sampling([base].into_iter())
                .is_err()
        );
        for (visibility, space) in [(0, 1), (1, 0), (5, 0)] {
            assert!(
                table(ty, visibility, space)
                    .source(base, 0, BindPoint::Dispatch)
                    .is_err()
            );
        }
    }
    let roots = |visibility, space| {
        let mut data = vec![1, 1, 24, 1, 44, 0, 2, visibility, 36, 0, space];
        data.extend([0, 3, 3, 3, 0, 1, 8, 0, 0, 0x7f7fffff, 0, space, visibility]);
        signature(data)
    };
    for binding in [128, 144] {
        assert!(roots(0, 0).source(binding, 0, BindPoint::Dispatch).is_ok());
        assert!(roots(0, 1).source(binding, 0, BindPoint::Dispatch).is_err());
        assert!(roots(5, 0).source(binding, 0, BindPoint::Dispatch).is_err());
    }
}

const SRV: [u32; 16] = [1, 0, 5, 2, 28, 4, 5768, 0, 0, u32::MAX, 0, 0, 0, 0, 9, 1];
const UAV: [u32; 16] = [2, 0, 7, 3, 28, 4, 0, 0, 0, 0, 0, 0, 0, 0, 11, 2];
const CBV: [u32; 16] = [3, 0, 0x400, 1, 256, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
const LINEAR: [u32; 16] = [4, 0x15, 1, 2, 3, 0, 1, 8, 0, 0, 0, 0, 0, 0x7f7fffff, 0, 0];

fn write(img: &mut Image, addr: u64, data: [u32; 16]) {
    for (i, word) in data.into_iter().enumerate() {
        put32(img, addr + i as u64 * 4, word).unwrap();
    }
}

#[test]
fn float_volume_clears_preserve_slice_ranges_and_reject_unsupported_mips() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let ptr = img.gs + 0x800;
    for format in [2, 10, 16, 26, 34, 41, 54] {
        let mut volume = UAV;
        volume[4..9].copy_from_slice(&[format, 8, 0, 0, 64]);
        write(&mut img, ptr, volume);
        assert_eq!(
            check_uav(&volume, 0x300000007, 0x20000000b, 1).unwrap(),
            [format, 8, 0, 64]
        );
        assert!(read_sample(&img, ptr, 1).is_err());
        volume[7..9].copy_from_slice(&[1, 63]);
        assert_eq!(
            check_uav(&volume, 0x300000007, 0x20000000b, 1).unwrap(),
            [format, 8, 1, 63]
        );
        volume[6] = 1;
        assert!(check_uav(&volume, 0x300000007, 0x20000000b, 1).is_err());
    }
}

#[test]
fn typed_uav_clears_require_a_valid_mip_and_plane() {
    for format in [16, 26, 34, 41, 54] {
        let mut view = UAV;
        view[4] = format;
        for mip in [0, 1, 6, 7, u32::MAX] {
            view[6] = mip;
            for plane in [0, 1] {
                view[7] = plane;
                let desc = check_uav(&view, 0x300000007, 0x20000000b, 7);
                if mip < 7 && plane == 0 {
                    assert_eq!(desc.unwrap(), [format, 4, mip, 1]);
                } else {
                    assert!(desc.is_err());
                }
                assert_eq!(
                    check_uav(&view, 0x300000007, 0x20000000b, 1).is_ok(),
                    mip == 0 && plane == 0
                );
            }
        }
    }
}

#[test]
fn uint4_heap_views_require_matching_type_and_dimension() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let ptr = img.gs + 0x800;
    for (format, dimension, uint4, float) in [
        (RGBA32_UINT, 4, true, false),
        (RGBA32_UINT, 2, false, false),
        (RGBA32_FLOAT, 4, false, true),
        (4, 4, false, false),
    ] {
        let mut data = SRV;
        data[4] = format;
        data[5] = dimension;
        write(&mut img, ptr, data);
        assert_eq!(read_typed_sample(&img, ptr, 0, true).is_ok(), uint4);
        assert_eq!(read_sample(&img, ptr, 0).is_ok(), float);
    }
}

#[test]
fn sampled_views_reject_missing_and_incompatible_descriptors() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let ptr = img.gs + 0x800;
    let mut packed = SRV;
    packed[4] = R11G11B10_FLOAT;
    write(&mut img, ptr, packed);
    assert!(matches!(
        read_sample(&img, ptr, 0),
        Ok(Sample::Image { format: 26, .. })
    ));
    let mut scalar = UAV;
    scalar[4] = R32_FLOAT;
    write(&mut img, ptr, scalar);
    assert!(matches!(
        read_sample(&img, ptr, 1),
        Ok(Sample::Storage {
            format: R32_FLOAT,
            ..
        })
    ));
    assert!(check_uav(&scalar, 0x300000007, 0x20000000b, 1).is_ok());
    for (index, bad) in [(4, 39), (4, 40), (4, 42), (5, 5), (6, 1), (7, 1)] {
        let mut invalid = scalar;
        invalid[index] = bad;
        write(&mut img, ptr, invalid);
        assert!(read_sample(&img, ptr, 1).is_err());
    }
    let mut packed_uav = UAV;
    packed_uav[4] = R11G11B10_FLOAT;
    write(&mut img, ptr, packed_uav);
    assert!(read_sample(&img, ptr, 1).is_err());
    let mut volume = SRV;
    volume[5] = 8;
    volume[11] = 0xfeed;
    write(&mut img, ptr, volume);
    assert!(matches!(
        read_sample(&img, ptr, 0),
        Ok(Sample::Image { dimension: 8, .. })
    ));
    let mut line = SRV;
    line[5] = 2;
    line[11] = 0xfeed;
    write(&mut img, ptr, line);
    assert!(matches!(
        read_sample(&img, ptr, 0),
        Ok(Sample::Image { dimension: 2, .. })
    ));
    line[10] = 1;
    write(&mut img, ptr, line);
    assert!(read_sample(&img, ptr, 0).is_err());
    volume[10] = 1;
    write(&mut img, ptr, volume);
    assert!(read_sample(&img, ptr, 0).is_err());
    for (index, invalid) in [
        (0, 0),
        (0, 2),
        (4, 27),
        (5, 5),
        (6, 0),
        (6, 0x1007),
        (8, 1),
        (9, 2),
        (10, 1),
        (11, 1),
    ] {
        let mut srv = SRV;
        srv[index] = invalid;
        write(&mut img, ptr, srv);
        assert!(read_sample(&img, ptr, 0).is_err());
    }
    let mut red = SRV;
    red[6] = 0x1000;
    write(&mut img, ptr, red);
    assert!(matches!(
        read_sample(&img, ptr, 0),
        Ok(Sample::Image {
            mapping: 0x1000,
            ..
        })
    ));
    let mut volume_uav = UAV;
    volume_uav[4..9].copy_from_slice(&[61, 8, 0, 0, 64]);
    write(&mut img, ptr, volume_uav);
    assert!(matches!(
        read_sample(&img, ptr, 1),
        Err(reason) if reason.contains("unsupported D3D12 Texture3D UAV")
    ));
    for (index, invalid) in [(0, 1), (4, 27), (4, 29), (4, 87), (5, 5), (6, 1), (7, 1)] {
        let mut uav = UAV;
        uav[index] = invalid;
        write(&mut img, ptr, uav);
        assert!(read_sample(&img, ptr, 1).is_err());
    }
    for index in [2, 14] {
        let mut uav = UAV;
        uav[index..index + 2].fill(0);
        write(&mut img, ptr, uav);
        assert!(read_sample(&img, ptr, 1).is_err());
    }
    for (index, invalid) in [(0, 1), (2, 1), (4, 0), (4, 257), (4, 65536 + 256)] {
        let mut cbv = CBV;
        cbv[index] = invalid;
        write(&mut img, ptr, cbv);
        assert!(read_sample(&img, ptr, 2).is_err());
    }
    for (index, invalid) in [
        (0, 1),
        (1, 0x95),
        (2, 5),
        (5, f32::NAN.to_bits()),
        (12, f32::INFINITY.to_bits()),
    ] {
        let mut state = LINEAR;
        state[index] = invalid;
        write(&mut img, ptr, state);
        assert!(read_sample(&img, ptr, 3).is_err());
    }
}

fn object(contents: Contents) -> Item {
    Item { refs: 1, contents }
}

fn shared_layout(roots: &mut Roots, img: &mut Image, base: u64) -> Result<InputSignature> {
    img.put64(base - 8, 10)?;
    let heap = ShaderHeap {
        serial: 3,
        base,
        kind: 0,
        count: 8,
        visible: true,
        node: 0,
    };
    roots.objects.insert(10, object(Descriptors(heap)));
    roots.set_heaps(img, 1, base - 8)?;
    let mut words = vec![1, 2, 24, 0, 0, 1, 0, 0, 48, 1, 0, 56, 3, 68, 0, 0, 1];
    words.extend([0, 1, 0, 0, 0]);
    words.extend([1, 2, 0, 1, u32::MAX]);
    words.extend([1, 1, 0, 0, u32::MAX]);
    let sig = signature(words);
    roots
        .objects
        .insert(1, object(Signature(Arc::clone(&sig.0))));
    Ok(sig)
}

#[test]
fn draw_resolves_repeated_b0_t0_and_s0_in_different_spaces() -> Result<()> {
    let mut words = vec![2, 4, 24, 1, 208, 1];
    words.extend([2, 5, 72, 1, 5, 84, 0, 5, 96, 0, 5, 104]);
    words.extend([0, 0, 0, 0, 1, 3]);
    words.extend([3, 112, 1, 184]);
    words.extend([0, 1, 0, 0, 0, 0]);
    words.extend([0, 1, 0, 2, 0, u32::MAX]);
    words.extend([2, 1, 0, 2, 0, u32::MAX]);
    words.extend([3, 1, 0, 0, 0, 0]);
    words.extend([0, 3, 3, 3, 0, 1, 8, 0, 0, 0x7f7fffff, 0, 2, 5]);
    let sig = signature(words);
    let t0 = STAGE_SLOTS;
    let s0 = STAGE_SLOTS + SAMPLER_BASE;
    let b0 = STAGE_SLOTS + BUFFER_BASE;
    for number in [t0, s0, b0] {
        assert!(sig.sampling([(number, 3)].into_iter()).is_err());
        assert!(
            sig.sampling([(number - STAGE_SLOTS, 2)].into_iter())
                .is_err()
        );
    }
    let bindings = [
        (b0, 1),
        (b0, 0),
        (b0, 2),
        (t0, 2),
        (t0, 0),
        (s0, 2),
        (s0, 0),
    ];
    let plan = sig.sampling(bindings.into_iter())?;
    let mut roots = Roots::default();
    let mut img = crate::tests::vm(&[0xc3]).image;
    let images = img.gs + 0x800;
    let samplers = images + 3 * STRIDE;
    for (kind, base, count) in [(0, images, 3), (1, samplers, 1)] {
        let handle = u64::from(kind) + 10;
        let heap = ShaderHeap {
            serial: handle,
            base,
            kind,
            count,
            visible: true,
            node: 0,
        };
        roots.objects.insert(handle, object(Descriptors(heap)));
        img.put64(images - 16 + 8 * u64::from(kind), handle)?;
    }
    roots.set_heaps(&img, 2, images - 16)?;
    roots.objects.insert(1, object(Signature(sig.0)));
    roots.set_signature(0, 1)?;
    let bound = roots.bound[0].as_mut().unwrap();
    bound.values[0] = 0x1000;
    bound.constants[2..5].copy_from_slice(&[3, 5, 7]);
    bound.values[2] = GPU | images;
    bound.values[3] = GPU | samplers;
    let captured = roots.tables(&plan)?.unwrap();
    let mut other = SRV;
    other[2] = 99;
    write(&mut img, images, SRV);
    write(&mut img, images + STRIDE, other);
    write(&mut img, images + 2 * STRIDE, CBV);
    write(&mut img, samplers, LINEAR);
    let mut seen = 0;
    captured.resolve(&roots, &img, |i, value| {
        match (i, value) {
            (0, Sample::Constants(data)) => assert_eq!(data, &[3, 5, 7, 0]),
            (1, Sample::Buffer { address, .. }) => assert_eq!(address, 0x1000),
            (2, Sample::Buffer { address, .. }) => assert_eq!(address, 0x100000400),
            (3, Sample::Image { handle, .. }) => assert_eq!(handle, 0x200000063),
            (4, Sample::Image { handle, .. }) => assert_eq!(handle, 0x200000005),
            (5, Sample::Sampler(desc)) => assert_eq!(desc[0], 0),
            (6, Sample::Sampler(desc)) => assert_eq!(&desc, &LINEAR[1..14]),
            _ => panic!("resource resolved to a different type"),
        }
        seen += 1;
        Ok(())
    })?;
    assert_eq!(seen, bindings.len());
    Ok(())
}

#[test]
fn dispatch_and_draw_keep_distinct_tables_for_the_same_binding_numbers() -> Result<()> {
    let mut g = Graphics::default();
    g.recording = true;
    let mut img = crate::tests::vm(&[0xc3]).image;
    let base = img.gs + 0x800;
    let sig = shared_layout(&mut g.roots, &mut img, base)?;
    let draw = sig.sampling([(160, 0), (144, 0)].into_iter())?;
    let dispatch = sig.compute_sampling([160, 144].into_iter())?;
    let bind = |g: &mut Graphics, stage, offset, constant| -> Result<()> {
        g.roots.set_signature(stage, 1)?;
        let mut cpu = Cpu::default();
        cpu.gpr[8] = GPU | (base + offset);
        let (table, value) = if stage == 0 {
            (
                "SetGraphicsRootDescriptorTable",
                "SetGraphicsRoot32BitConstant",
            )
        } else {
            (
                "SetComputeRootDescriptorTable",
                "SetComputeRoot32BitConstant",
            )
        };
        g.bind_from_image(&img, &cpu, Method::parse(table).unwrap())?;
        cpu.gpr[2] = 1;
        cpu.gpr[8] = constant;
        g.bind_from_image(&img, &cpu, Method::parse(value).unwrap())
    };
    bind(&mut g, 0, 0, 12)?;
    let graphics = g.roots.tables(&draw)?.unwrap();
    assert!(g.roots.tables(&dispatch).is_err());
    bind(&mut g, 1, STRIDE, 34)?;
    let compute = g.roots.tables(&dispatch)?.unwrap();
    bind(&mut g, 1, STRIDE, 35)?;
    let changed = g.roots.tables(&dispatch)?.unwrap();
    assert!(!Arc::ptr_eq(&compute, &changed));
    assert!(Arc::ptr_eq(&graphics, &g.roots.tables(&draw)?.unwrap()));
    bind(&mut g, 0, STRIDE, 56)?;
    assert!(Arc::ptr_eq(&changed, &g.roots.tables(&dispatch)?.unwrap()));
    g.roots.set_heaps(&img, 0, 0)?;
    assert!(g.roots.tables(&dispatch).is_err() && g.roots.tables(&draw).is_err());
    write(&mut img, base, SRV);
    write(&mut img, base + 4 * STRIDE, UAV);
    for (tables, expected) in [(graphics, 12), (compute, 34), (changed, 35)] {
        let mut seen = 0;
        tables.resolve(&g.roots, &img, |i, sample| {
            match (i, sample) {
                (
                    0,
                    Sample::Image {
                        handle: 0x200000005,
                        ..
                    },
                ) if expected == 12 => {}
                (
                    0,
                    Sample::Storage {
                        handle: 0x300000007,
                        serial: 0x20000000b,
                        format: 28,
                    },
                ) if expected != 12 => {}
                (1, Sample::Constants(data)) => assert_eq!(data, &[expected, 0, 0, 0]),
                _ => panic!("unexpected descriptor"),
            }
            seen += 1;
            Ok(())
        })?;
        assert_eq!(seen, 2);
    }
    Ok(())
}

#[test]
fn tables_of_a_list_that_ended_keep_nothing_of_it() -> Result<()> {
    let mut roots = Roots::default();
    let mut img = crate::tests::vm(&[0xc3]).image;
    let base = img.gs + 0x800;
    let sig = shared_layout(&mut roots, &mut img, base)?;
    // An image and constants, or only the constants.
    let plans = [
        sig.sampling([(160, 0), (144, 0)].into_iter())?,
        sig.sampling([(144, 0)].into_iter())?,
    ];
    let record = |roots: &mut Roots, plan: usize, constant| -> Result<Arc<Tables>> {
        roots.reset();
        roots.set_heaps(&img, 1, base - 8)?;
        roots.set_signature(0, 1)?;
        let bound = roots.bound[0].as_mut().unwrap();
        bound.values[0] = GPU | base;
        bound.constants[0] = constant;
        let tables = roots.tables(&plans[plan])?.unwrap();
        // Leaves the command as the only owner.
        roots.reset();
        Ok(tables)
    };
    let expected = [record(&mut roots, 0, 5)?, record(&mut roots, 1, 5)?];
    assert!(expected[0].data.len() > expected[1].data.len());
    roots.spare = Arc::new(stock::Depot::new(256)).open();
    for (first, then) in [(0, 1), (1, 0), (0, 0)] {
        let used = record(&mut roots, first, 7)?;
        let place = Arc::as_ptr(&used);
        roots.salvage(used);
        let again = record(&mut roots, then, 5)?;
        assert_eq!(Arc::as_ptr(&again), place);
        assert!(Arc::ptr_eq(&again.plan, &expected[then].plan));
        assert!(again.heaps == expected[then].heaps);
        assert_eq!(again.data, expected[then].data);
        // One that a second command has stays as it is.
        roots.salvage(Arc::clone(&again));
        let next = record(&mut roots, then, 8)?;
        assert!(!Arc::ptr_eq(&next, &again) && again.data == expected[then].data);
    }
    Ok(())
}

#[test]
#[ignore = "ARM64 microbenchmark, pass --ignored --nocapture"]
fn capture_cost() -> Result<()> {
    use std::{hint::black_box, time::Instant};
    const N: u32 = 500_000;
    fn measure(
        roots: &mut Roots,
        plan: SamplingPlan,
        mut update: impl FnMut(&mut Roots, u32),
        label: &str,
    ) -> Result<()> {
        for changed in [false, true] {
            let mut timings = [0.; 5];
            for ns in &mut timings {
                let start = Instant::now();
                for i in 0..N {
                    if changed {
                        update(roots, i);
                    }
                    black_box(roots.tables(black_box(&plan))?);
                }
                *ns = start.elapsed().as_nanos() as f64 / f64::from(N);
            }
            timings.sort_by(f64::total_cmp);
            eprintln!("{label} changed={changed}: {:.2} ns/call", timings[2]);
        }
        Ok(())
    }
    let sig = signature(vec![1, 2, 24, 0, 0, 1, 2, 5, 48, 1, 1, 56, 0, 0, 0, 0, 4]);
    let mut roots = Roots::default();
    roots
        .objects
        .insert(1, object(Signature(Arc::clone(&sig.0))));
    roots.set_signature(0, 1)?;
    roots.bound[0].as_mut().unwrap().values[0] = 0x1000;
    for slots in [&[304][..], &[144], &[304, 144]] {
        let plan = sig.sampling(slots.iter().map(|&slot| (slot, 0)))?;
        measure(
            &mut roots,
            plan,
            |roots, i| {
                let bound = roots.bound[0].as_mut().unwrap();
                bound.values[0] = 0x1000 + 256 * u64::from(i);
                bound.constants[2] = i;
                bound.invalidate(usize::from(slots.len() == 1 && slots[0] == 144));
            },
            &format!("{slots:?}"),
        )?;
    }
    let mut img = crate::tests::vm(&[0xc3]).image;
    let base = img.gs + 0x800;
    let sig = shared_layout(&mut roots, &mut img, base)?;
    for (point, label) in [
        (BindPoint::Draw, "SRV + constants"),
        (BindPoint::Dispatch, "UAV + constants"),
    ] {
        let stage = point as usize;
        roots.set_signature(stage, 1)?;
        roots.bound[stage].as_mut().unwrap().values[0] = base | GPU;
        let plan = sig.plan(point, [(160, 0), (144, 0)].into_iter())?;
        measure(
            &mut roots,
            plan,
            |roots, i| {
                let bound = roots.bound[stage].as_mut().unwrap();
                bound.values[0] = GPU | (base + u64::from(i & 1) * STRIDE);
                bound.constants[1] = i;
                bound.invalidate(0);
            },
            label,
        )?;
    }
    Ok(())
}

#[test]
fn root_cbv_and_inline_constants_use_per_draw_values() -> Result<()> {
    let mut g = Graphics::default();
    g.recording = true;
    let mut img = crate::tests::vm(&[0xc3]).image;
    let layout = |space| {
        signature(vec![
            1, 3, 24, 0, 0, 1, 2, 5, 60, 1, 1, 68, 1, 0, 80, 0, space, 0, space, 3, 1, 0, 1,
        ])
    };
    for slot in [144, 304] {
        assert!(layout(1).source(slot, 0, BindPoint::Draw).is_err());
    }
    let sig = layout(0);
    for missing in [0, 160, 158, 318] {
        assert!(sig.source(missing, 0, BindPoint::Draw).is_err());
    }
    let plan = sig.sampling([(304, 0), (144, 0)].into_iter())?;
    g.roots
        .objects
        .insert(1, object(Signature(Arc::clone(&sig.0))));
    g.roots.set_signature(0, 1)?;
    assert!(g.roots.tables(&plan).is_ok());
    g.roots.bound[0].as_mut().unwrap().values[0] = 0x1000;
    let mut cpu = Cpu::default();
    cpu.gpr[2] = 1;
    cpu.gpr[4] = img.gs + 0x800;
    cpu.gpr[8] = 2;
    cpu.gpr[9] = img.gs + 0x900;
    img.put64(cpu.gpr[4] + 40, 1)?;
    img.put64(cpu.gpr[9], 0x700000005)?;
    g.bind_from_image(
        &img,
        &cpu,
        Method::parse("SetGraphicsRoot32BitConstants").unwrap(),
    )?;
    let captured = g.roots.tables(&plan)?.unwrap();
    // Slot one has three constants. Even the in-range prefix must stay unchanged.
    g.current = 9;
    g.lists.insert(
        9,
        CommandList {
            late: true,
            ..Default::default()
        },
    );
    for n in [2, 9] {
        let mut packets = Vec::new();
        Packet::constants(
            Method::SetGraphicsRoot32BitConstants,
            1,
            2,
            n,
            |_| 99,
            |packet| packets.push(packet),
        );
        g.replay(9, packets.into_iter())?;
        assert!(Arc::ptr_eq(&captured, &g.roots.tables(&plan)?.unwrap()));
    }
    g.bind_from_image(
        &img,
        &cpu,
        Method::parse("SetGraphicsRoot32BitConstants").unwrap(),
    )?;
    cpu.gpr[2] = 2;
    cpu.gpr[9] = 0;
    g.bind_from_image(
        &img,
        &cpu,
        Method::parse("SetGraphicsRoot32BitConstant").unwrap(),
    )?;
    assert!(Arc::ptr_eq(&captured, &g.roots.tables(&plan)?.unwrap()));
    cpu.gpr[2] = 1;
    g.bind_from_image(
        &img,
        &cpu,
        Method::parse("SetGraphicsRoot32BitConstant").unwrap(),
    )?;
    let changed = g.roots.tables(&plan)?.unwrap();
    assert!(!Arc::ptr_eq(&captured, &changed));
    let both = sig.sampling([(144, 0), (145, 0), (304, 0)].into_iter())?;
    g.roots
        .tables(&both)?
        .unwrap()
        .resolve(&g.roots, &img, |i, v| {
            match (i, v) {
                (0, Sample::Constants(data)) => assert_eq!(data, &[2, 5, 7, 0]),
                (1, Sample::Constants(data)) => assert_eq!(data, &[2, 0, 0, 0]),
                (
                    2,
                    Sample::Buffer {
                        address: 0x1000, ..
                    },
                ) => {}
                _ => panic!("unexpected root parameter"),
            }
            Ok(())
        })?;
    g.roots.reset();
    for (draw, head) in [(&captured, 0), (&changed, 2)] {
        let mut constants = None;
        let mut buffer = None;
        draw.resolve(&g.roots, &img, |i, sample| {
            match (i, sample) {
                (0, Sample::Buffer { address, size }) => buffer = Some((address, size)),
                (1, Sample::Constants(data)) => constants = Some(data),
                _ => panic!("unexpected root parameter"),
            }
            Ok(())
        })?;
        assert_eq!(buffer, Some((0x1000, u32::MAX)));
        assert_eq!(constants.unwrap(), &[head, 5, 7, 0]);
    }
    Ok(())
}

#[test]
fn draw_captures_heap_identity_and_addresses_but_reads_contents_at_execute() -> Result<()> {
    let mut g = Graphics::default();
    g.recording = true;
    let mut img = crate::tests::vm(&[0xc3]).image;
    let start = img.gs + 0x800;
    let ptr = start - 16;
    let texture = start;
    let sampler = start + 0x400;
    for (kind, base) in [(0, texture), (1, sampler)] {
        let handle = 10 + u64::from(kind);
        img.put64(ptr + u64::from(kind) * 8, handle)?;
        let h = ShaderHeap {
            serial: handle + 1,
            base,
            kind,
            count: 8,
            visible: true,
            node: 0,
        };
        g.roots.objects.insert(handle, object(Descriptors(h)));
    }
    let mut data = vec![2, 2, 24, 1, 136, 1, 0, 5, 48, 0, 0, 56, 2, 64, 1, 112];
    data.extend([2, 2, 0, 0, 0, 3]);
    data.extend([0, u32::MAX, 4, 0, 0, u32::MAX]);
    data.extend([3, 1, 3, 0, 0, 1]);
    data.extend([0x15, 3, 3, 3, 0, 1, 8, 2, 0, 0x7f7fffff, 5, 0, 5]);
    let sig = signature(data);
    g.roots
        .objects
        .insert(1, object(Signature(Arc::clone(&sig.0))));
    g.roots.set_signature(0, 1)?;
    g.roots.set_heaps(&img, 2, ptr)?;
    for slot in [160, 144, 306, 308] {
        assert!(sig.source(slot, 0, BindPoint::Draw).is_err());
    }
    let plan = sig.sampling([(165, 0), (291, 0), (293, 0), (305, 0)].into_iter())?;
    assert!(g.roots.tables(&plan).is_ok());
    let bind = |g: &mut Graphics, img: &Image, slot, base| {
        let mut cpu = Cpu::default();
        cpu.gpr[2] = slot;
        cpu.gpr[8] = base | GPU;
        g.bind_from_image(
            img,
            &cpu,
            Method::parse("SetGraphicsRootDescriptorTable").unwrap(),
        )
    };
    bind(&mut g, &img, 0, texture)?;
    bind(&mut g, &img, 1, sampler)?;
    let captured = g.roots.tables(&plan)?.unwrap();
    bind(&mut g, &img, 0, texture)?;
    assert!(Arc::ptr_eq(&captured, &g.roots.tables(&plan)?.unwrap()));
    bind(&mut g, &img, 0, texture + 2 * STRIDE)?;
    assert!(g.roots.tables(&plan).is_err());
    bind(&mut g, &img, 0, texture + STRIDE)?;
    let changed = g.roots.tables(&plan)?.unwrap();
    assert!(!Arc::ptr_eq(&captured, &changed));
    g.roots.set_heaps(&img, 0, 0)?;
    assert!(g.roots.tables(&plan).is_err());
    write(&mut img, texture + 6 * STRIDE, SRV);
    write(&mut img, texture + 4 * STRIDE, CBV);
    write(&mut img, sampler + STRIDE, LINEAR);
    assert!(changed.resolve(&g.roots, &img, |_, _| Ok(())).is_err());
    let mut seen = 0;
    captured.resolve(&g.roots, &img, |index, value| {
        assert_eq!(index, seen);
        match (index, value) {
            (
                0,
                Sample::Image {
                    handle: 0x200000005,
                    serial: 0x100000009,
                    format: 28,
                    dimension: 4,
                    mapping: IDENTITY,
                },
            ) => {}
            (1, Sample::Sampler(desc)) => assert_eq!(&desc, &LINEAR[1..14]),
            (2, Sample::Sampler(desc)) => assert_eq!(desc[7..11], [1f32.to_bits(); 4]),
            (
                3,
                Sample::Buffer {
                    address: 0x100000400,
                    size: 256,
                },
            ) => {}
            _ => panic!("unexpected descriptor"),
        }
        seen += 1;
        Ok(())
    })?;
    assert_eq!(seen, 4);
    assert_eq!(
        captured.resolve(&g.roots, &img, |_, _| Err("stop".into())),
        Err("stop".into())
    );
    let Descriptors(h) = &mut g.roots.objects.get_mut(&10).unwrap().contents else {
        unreachable!()
    };
    h.serial += 1;
    assert!(captured.resolve(&g.roots, &img, |_, _| Ok(())).is_err());
    g.roots.objects.remove(&10);
    assert!(captured.resolve(&g.roots, &img, |_, _| Ok(())).is_err());
    Ok(())
}

#[test]
fn pixel_raw_srv_and_remapped_b14_keep_their_shader_registers() -> Result<()> {
    let sig = signature(vec![1, 2, 24, 0, 0, 1, 3, 5, 48, 1, 5, 56, 1, 1, 14, 0, 2]);
    assert!(matches!(
        sig.source(161, 1, BindPoint::Draw)?,
        Source::Raw(0)
    ));
    assert!(matches!(
        sig.source(318, 0, BindPoint::Draw)?,
        Source::Constants {
            slot: 1,
            count: 2,
            ..
        }
    ));
    assert!(sig.source(161, 0, BindPoint::Draw).is_err());
    assert!(sig.source(304, 0, BindPoint::Draw).is_err());
    assert!(sig.source(158, 0, BindPoint::Dispatch).is_err());
    let mut img = crate::tests::vm(&[0xc3]).image;
    let ptr = img.gs + 0x800;
    let raw = [1, 0, 5, 0, 39, 1, 5768, 0, 4, 0, 8, 0, 1, 0, 9, 0];
    write(&mut img, ptr, raw);
    assert!(matches!(
        read_sample(&img, ptr, 0)?,
        Sample::Raw(RawView::Table {
            handle: 5,
            serial: 9,
            offset: 16,
            bytes: 32,
            stride: 0
        })
    ));
    let mut structured = raw;
    structured[4] = 0;
    structured[8] = 1;
    structured[11] = 32;
    structured[12] = 0;
    write(&mut img, ptr, structured);
    assert!(matches!(
        read_sample(&img, ptr, 0)?,
        Sample::Raw(RawView::Table {
            offset: 32,
            bytes: 256,
            stride: 32,
            ..
        })
    ));
    for (i, v) in [
        (8, u32::MAX),
        (10, u32::MAX),
        (11, 0),
        (11, 3),
        (11, 2052),
        (12, 1),
    ] {
        let mut bad = structured;
        bad[i] = v;
        if i == 8 {
            bad[9] = u32::MAX;
        }
        write(&mut img, ptr, bad);
        assert!(read_sample(&img, ptr, 0).is_err());
    }
    for (slot, value) in [
        (4, 41),
        (6, 0),
        (8, 3),
        (9, u32::MAX),
        (10, 0),
        (10, u32::MAX),
        (11, 4),
        (12, 0),
        (14, 0),
    ] {
        let mut bad = raw;
        bad[slot] = value;
        write(&mut img, ptr, bad);
        assert!(read_sample(&img, ptr, 0).is_err());
    }
    Ok(())
}

#[test]
fn direct_vertex_heaps_respect_visibility_and_stage_boundaries() -> Result<()> {
    use d3d11::{Binding, HeapBinding, Registers12};
    let layout = |flags, stage| {
        signature(vec![
            1, 2, 24, 0, 0, flags, 3, stage, 48, 1, stage, 56, 1, 1, 14, 0, 2,
        ])
    };
    let bindings = [
        Binding {
            number: 0,
            vectors: 24,
            layers: Binding::RAW,
        },
        Binding {
            number: 144,
            vectors: 1,
            layers: 0,
        },
        Binding {
            number: 1,
            vectors: 0,
            layers: Binding::RAW,
        },
        Binding {
            number: 161,
            vectors: 0,
            layers: Binding::RAW,
        },
    ];
    let mut registers = Registers12 {
        slots: vec![(0, 0), (158, 0), (1, 1), (161, 1)],
        heaps: vec![HeapBinding {
            number: 0,
            raw: 1,
            constant: 144,
            word: 0,
            offset: 0,
        }],
    };
    for (flags, stage, ok) in [
        (0x400, 1, true),
        (0x420, 1, true),
        (0x402, 0, false),
        (0x400, 5, false),
        (0x800, 1, false),
    ] {
        registers.slots.truncate(3);
        assert_eq!(
            layout(flags, stage)
                .heap_sampling(&bindings[..3], &registers)
                .is_ok(),
            ok
        );
    }
    registers.slots.push((161, 1));
    layout(0x400, 0).heap_sampling(&bindings, &registers)?;
    registers.heaps[0].raw = 161;
    assert!(
        layout(0x400, 0)
            .heap_sampling(&bindings, &registers)
            .is_err()
    );
    Ok(())
}

#[test]
fn direct_texture_indices_are_checked_against_live_uploads_and_captured_heaps() -> Result<()> {
    use d3d11::{Binding, HeapBinding, Registers12};
    let layout = |flags| {
        signature(vec![
            1, 2, 24, 0, 0, flags, 3, 5, 48, 1, 5, 56, 1, 1, 14, 0, 2,
        ])
    };
    let sig = layout(0x400);
    let bindings = [
        Binding {
            number: 160,
            vectors: 0,
            layers: 0,
        },
        Binding {
            number: 304,
            vectors: 1,
            layers: 0,
        },
        Binding {
            number: 161,
            vectors: 0,
            layers: Binding::RAW,
        },
    ];
    let mut registers = Registers12 {
        slots: vec![(160, 0), (318, 0), (161, 1)],
        heaps: vec![HeapBinding {
            number: 160,
            raw: 161,
            constant: 304,
            word: 1,
            offset: 4,
        }],
    };
    for flags in [0, 0x800, 0x420] {
        assert!(layout(flags).heap_sampling(&bindings, &registers).is_err());
    }
    let plan = sig.heap_sampling(&bindings, &registers)?;
    let good = registers.heaps[0];
    for bad in [
        HeapBinding { raw: 160, ..good },
        HeapBinding {
            constant: 160,
            ..good
        },
        HeapBinding { offset: 2, ..good },
        HeapBinding { word: 2, ..good },
    ] {
        registers.heaps[0] = bad;
        assert!(sig.heap_sampling(&bindings, &registers).is_err());
    }
    let mut img = crate::tests::vm(&[0xc3]).image;
    let base = img.gs + 0x800;
    let raw = img.gs + 0x400;
    let mut uploads = Uploads::default();
    uploads.add(
        17,
        Buffer {
            handle: 0,
            address: raw,
            size: 64,
            srv_serial: Some(3),
            home: None,
        },
        0x1000,
    );
    let mut roots = Roots::default();
    roots
        .objects
        .insert(1, object(Signature(Arc::clone(&sig.0))));
    roots.objects.insert(
        10,
        object(Descriptors(ShaderHeap {
            serial: 11,
            base,
            kind: 0,
            count: 2,
            visible: true,
            node: 0,
        })),
    );
    roots.set_signature(0, 1)?;
    let bound = roots.bound[0].as_mut().unwrap();
    bound.values[0] = 0x1000;
    let Parameter::Constants { first, .. } = bound.layout.parameters[1] else {
        unreachable!()
    };
    bound.constants[first + 1] = 8;
    assert!(roots.tables(&plan).is_err());
    img.put64(base - 8, 10)?;
    roots.set_heaps(&img, 1, base - 8)?;
    let captured = roots.tables(&plan)?.unwrap();
    roots.set_heaps(&img, 0, 0)?;
    assert!(roots.tables(&plan).is_err());
    write(&mut img, base + STRIDE, SRV);
    write(&mut img, base, CBV);
    let resolve = |roots: &Roots, img: &Image| {
        captured.resolve_uploads(roots, img, &uploads, |i, sample| {
            match (i, sample) {
                (
                    0,
                    Sample::Image {
                        handle: 0x200000005,
                        ..
                    },
                )
                | (2, Sample::Raw(RawView::Address(0x1000))) => {}
                (1, Sample::Constants(data)) => assert_eq!(data, [0, 8, 0, 0]),
                _ => panic!("wrong direct descriptor"),
            }
            Ok(())
        })
    };
    for bad in [0, 2, u32::MAX] {
        put32(&mut img, raw + 12, bad)?;
        assert!(resolve(&roots, &img).is_err());
    }
    put32(&mut img, raw + 12, 1)?;
    resolve(&roots, &img)?;
    let Descriptors(h) = &mut roots.objects.get_mut(&10).unwrap().contents else {
        unreachable!()
    };
    h.serial += 1;
    assert!(resolve(&roots, &img).is_err());
    Ok(())
}

#[test]
fn clear_view_needs_only_the_cpu_descriptor() -> Result<()> {
    let base = 0x800;
    let mut roots = Roots::default();
    let heap = ShaderHeap {
        serial: 11,
        base,
        kind: 0,
        count: 2,
        visible: false,
        node: 0,
    };
    roots.ranges.insert(base, heap);
    let key = surfaces::Reference {
        handle: 17,
        serial: 13,
    };
    let descriptor = [2, 0, 17, 0, RGBA32_FLOAT, 5, 0, 2, 1, 0, 0, 0, 0, 0, 13, 0];
    let clear = |view| batch_args::UavClear {
        host: base,
        resource: key.handle,
        view,
        values: [0; 4],
        integer: false,
        rects: Vec::new(),
    };
    let view = roots.clear_view(&clear(descriptor), key, 1)?;
    assert_eq!(view.desc, [RGBA32_FLOAT, 5, 2, 1]);
    for (field, value) in [(0, 1), (2, 18), (5, 7), (6, 1), (14, 12)] {
        let mut bad = descriptor;
        bad[field] = value;
        assert!(roots.clear_view(&clear(bad), key, 1).is_err());
    }
    let mut outside = clear(descriptor);
    outside.host += 2 * STRIDE;
    assert!(roots.clear_view(&outside, key, 1).is_err());
    Ok(())
}

#[test]
fn buffer_uav_copies_both_identities_but_never_dispatches_as_an_image() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut g = Graphics::default();
    g.memory = memory::Memory::uav_fixture();
    let src = img.gs + 0x800;
    let dst = src + STRIDE;
    for (base, visible) in [(src, false), (dst, true)] {
        g.roots.ranges.insert(
            base,
            ShaderHeap {
                base,
                visible,
                serial: 1,
                kind: 0,
                count: 1,
                node: 0,
            },
        );
    }
    let desc = dst + STRIDE;
    let mut cpu = Cpu::default();
    cpu.gpr[2] = 1;
    cpu.gpr[4] = img.stack;
    cpu.gpr[8] = 2;
    cpu.gpr[9] = desc;
    img.put64(img.stack + 40, src)?;
    write(
        &mut img,
        desc,
        [0, 1, 2, 0, 3, 96, 4096, 0, 0, u32::MAX, 0, 0, 0, 0, 0, 0],
    );
    let op = "CreateUnorderedAccessView";
    g.descriptor_write(&mut img, &cpu, op)?;
    let expected = [5, 96, 1, 0, 7, 1, 192, 0, 288, 0, 2, 0, 7, 2, 4096, 0];
    assert_eq!(words::<16>(&img, src)?, expected);
    for (data, counter, ptr) in [
        (0, 2, desc),
        (1, 0, desc),
        (1, 2, 0),
        (1, 3, desc),
        (3, 2, desc),
    ] {
        cpu.gpr[2] = data;
        cpu.gpr[8] = counter;
        cpu.gpr[9] = ptr;
        assert!(g.descriptor_write(&mut img, &cpu, op).is_err());
        assert_eq!(words::<16>(&img, src)?, expected);
    }
    cpu.gpr[2] = 1;
    cpu.gpr[8] = dst;
    cpu.gpr[9] = src;
    img.put64(img.stack + 40, 0)?;
    g.descriptor_write(&mut img, &cpu, "CopyDescriptorsSimple")?;
    assert_eq!(words::<16>(&img, dst)?, expected);
    for ty in 0..4 {
        assert!(read_sample(&img, dst, ty).is_err());
    }
    assert!(check_uav(&expected, 1, 0x100000007, 1).is_err());
    cpu.gpr[8] = 0;
    cpu.gpr[9] = desc;
    img.put64(img.stack + 40, src)?;
    write(
        &mut img,
        desc,
        [39, 1, 4, 0, 10, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0],
    );
    g.descriptor_write(&mut img, &cpu, op)?;
    assert_eq!(
        words::<16>(&img, src)?,
        [5, 0, 1, 0, 7, 1, 16, 0, 40, 0, 0, 0, 0, 0, 0, 0]
    );
    assert_eq!(words::<16>(&img, dst)?, expected);
    cpu.gpr[2] = 0;
    g.descriptor_write(&mut img, &cpu, op)?;
    assert_eq!(words::<2>(&img, src)?, [2, 0]);
    Ok(())
}

#[test]
fn repeated_descriptor_tables_preserve_addresses_bounds_and_deltas() -> Result<()> {
    use super::spirv::Resource;
    use crate::dxil_spirv::Binding;
    let mut image = crate::tests::vm(&[0xc3]).image;
    let base = image.gs + 0x800;
    let mut roots = Roots::default();
    let sig = shared_layout(&mut roots, &mut image, base)?;
    roots.set_signature(0, 1)?;
    let offsets = [2, 0, 2, 7, 3, 0, 1];
    let sources = offsets.into_iter().map(|offset| {
        Ok(Source::Table {
            slot: 0,
            ty: 0,
            offset,
            left: 1,
        })
    });
    let plan = sig.collect_sources(BindPoint::Draw, sources, 256)?;
    let tables = roots.tables(&plan)?.unwrap();
    assert!(tables.plan.only_tables());
    let mut previous = tables.data.clone();
    for (i, pair) in previous.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        if i % 2 == 0 {
            pair[0] ^= 64;
        }
    }
    let slots: Vec<_> = (0..offsets.len())
        .map(|i| Binding {
            binding: i as u32,
            count: 1,
            descriptor: 2,
            ..Default::default()
        })
        .collect();
    let mut checked = Vec::new();
    tables.spirv_bindings(
        &roots,
        &image,
        &slots,
        false,
        Some(&previous),
        |b, element, r| {
            let i = b.binding as usize;
            assert_eq!((i, element), (checked.len(), 0));
            match r {
                Resource::Same => assert_eq!(i % 2, 1),
                Resource::Place(p) => {
                    assert_eq!(i % 2, 0);
                    assert_eq!(p, base + u64::from(offsets[i]) * STRIDE);
                }
                _ => panic!("unexpected descriptor read"),
            }
            checked.push(i);
            Ok(true)
        },
    )?;
    assert_eq!(checked.len(), offsets.len());
    for bad in [base + 1, base + STRIDE, base - STRIDE] {
        roots.bind_table(0, 0, GPU | bad)?;
        assert!(roots.tables(&plan).is_err());
    }
    roots.bind_table(0, 0, GPU | base)?;
    assert_eq!(roots.tables(&plan)?.unwrap().data, tables.data);
    Ok(())
}
