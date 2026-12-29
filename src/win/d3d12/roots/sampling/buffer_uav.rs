use super::*;
use d3d11::Binding;
use memory::BufferRequest;
#[cfg(test)]
use memory::{BufferLimits, StorageRange};

pub(in crate::win::d3d12) struct StoragePlan {
    bindings: Vec<Binding>,
    counters: u32,
    slots: [u8; 176],
}

impl StoragePlan {
    pub(in crate::win::d3d12) fn build(
        signature: &InputSignature,
        bindings: &[Binding],
        registers: &[(u32, u32)],
    ) -> Result<(Self, SamplingPlan)> {
        if bindings.len() > 30 || !registers.is_empty() && registers.len() != bindings.len() {
            return Err("unsupported D3D12 compute buffer layout".into());
        }
        let mut uavs = 0u32;
        let mut counters = 0u32;
        let mut reads = 0;
        let mut indices = [u8::MAX; 176];
        let mut physical = Vec::with_capacity(bindings.len());
        for (index, &b) in bindings.iter().enumerate() {
            let valid = match b.number {
                0..=127 => b.layers == Binding::RAW && b.vectors <= 512,
                144..=157 => b.layers == 0 && (1..=4096).contains(&b.vectors),
                160..=167 => b.layers == Binding::RAW && b.vectors <= 512,
                168..=175 => registers.is_empty() && b.layers == Binding::RAW && b.vectors == 0,
                _ => false,
            };
            if !valid || indices[b.number as usize] != u8::MAX {
                return Err("invalid or duplicate D3D12 buffer binding".into());
            }
            indices[b.number as usize] = index as u8;
            if b.number >= STAGE_SLOTS + 8 {
                counters |= 1 << (b.number - STAGE_SLOTS - 8);
                continue;
            }
            if b.number >= STAGE_SLOTS {
                uavs |= 1 << (b.number - STAGE_SLOTS);
            } else if b.number < SAMPLER_BASE {
                reads += 1;
            }
            physical.push(b);
        }
        if uavs == 0
            || counters & !uavs != 0
            || reads + uavs.count_ones() > 8
            || reads != 0 && counters != 0
        {
            return Err("unsupported D3D12 buffer view set".into());
        }
        // A counter is the second storage range of its UAV, not another table entry.
        let point = BindPoint::Dispatch;
        let plan = signature.plan_sources(
            point,
            physical.iter().enumerate().map(|(i, b)| {
                let (number, space) = registers.get(i).copied().unwrap_or((b.number, 0));
                if !registers.is_empty() && registers[..i].contains(&(number, space)) {
                    return Err("duplicate D3D12 compute register".into());
                }
                let source = signature.mapped_source(number, space, point, Some(b))?;
                if b.layers == Binding::RAW && !matches!(source, Source::Table { ty: 0 | 1, .. }) {
                    return Err("D3D12 compute buffer requires a descriptor table".into());
                }
                Ok(source)
            }),
        )?;
        Ok((
            Self {
                bindings: physical,
                counters,
                slots: indices,
            },
            plan,
        ))
    }

    pub(in crate::win::d3d12) fn index(&self, number: u32) -> usize {
        self.slots[number as usize] as usize
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::win::d3d12) fn requests(
        &self,
        tables: &Tables,
        roots: &Roots,
        img: &dyn Guest,
        uploads: &Uploads,
        views: &mut Vec<BufferRequest>,
        pads: &mut pipeline::sampling::Pads,
        mut bind_constant: impl FnMut(usize, *const c_void, u32),
    ) -> Result<()> {
        if tables.plan.sources.len() != self.bindings.len() {
            return Err("incomplete D3D12 buffer binding plan".into());
        }
        let heap = roots.live_heap(tables.heaps[0], 0)?;
        views.clear();
        views.reserve(8);
        let mut data = &*tables.data;
        for (source, &binding) in tables.plan.sources.iter().zip(&self.bindings) {
            if let Source::Table { ty: 0 | 1, .. } = source {
                let addr = take_address(&mut data);
                if !heap.range(addr, 1) {
                    return Err("invalid D3D12 buffer table entry".into());
                }
                let encoded = img.bytes(addr, 64)?;
                views.push(BufferRequest {
                    binding,
                    encoded: encoded.try_into().unwrap(),
                    counter: binding.number >= STAGE_SLOTS
                        && self.counters & (1 << (binding.number - STAGE_SLOTS)) != 0,
                });
            } else {
                let bytes = binding.vectors * 16;
                let ptr = match source.sample(img, &mut data)? {
                    Sample::Buffer { address, size } => {
                        let data =
                            pipeline::sampling::constant_data(img, uploads, address, size, bytes)?;
                        pipeline::sampling::keep(data, pads)
                    }
                    Sample::Constants(values)
                        if std::mem::size_of_val(values) >= bytes as usize =>
                    {
                        values.as_ptr().cast()
                    }
                    _ => return Err("unsupported D3D12 compute constant source".into()),
                };
                bind_constant(self.index(binding.number), ptr, bytes);
            }
        }
        if !data.is_empty() {
            return Err("unexpected D3D12 compute table data".into());
        }
        Ok(())
    }
}

#[cfg(test)]
struct Captured {
    tables: Arc<Tables>,
    layout: StoragePlan,
}

#[cfg(test)]
impl Captured {
    fn capture(
        signature: &InputSignature,
        roots: &mut Roots,
        bindings: &[Binding],
    ) -> Result<Self> {
        if !roots.matches(signature, true) {
            return Err("missing D3D12 compute signature".into());
        }
        let (layout, plan) = StoragePlan::build(signature, bindings, &[])?;
        let tables = roots.tables(&plan)?.ok_or("missing D3D12 compute tables")?;
        Ok(Self { tables, layout })
    }

    fn resolve(
        &self,
        roots: &Roots,
        img: &dyn Guest,
        uploads: &Uploads,
        memory: &mut memory::Memory,
        limits: BufferLimits,
    ) -> Result<Vec<StorageRange>> {
        let mut views = Vec::new();
        self.layout.requests(
            &self.tables,
            roots,
            img,
            uploads,
            &mut views,
            &mut Vec::new(),
            |index, ptr, bytes| {
                assert_eq!((index, bytes), (self.layout.index(145), 16));
                assert!(!ptr.is_null());
            },
        )?;
        memory.resolve_buffer_uavs(&views, limits)
    }
}

#[test]
fn storage_table_distinguishes_equal_registers_across_spaces() -> Result<()> {
    let sig = InputSignature(Arc::new(Layout::from_words(vec![
        1, 1, 24, 0, 0, 0, 0, 0, 36, 3, 44, 0, 1, 1, 0, 0, 0, 1, 1, 1, 1, 1, 1, 0, 0, 2,
    ])?));
    let view = |number| Binding {
        number,
        layers: Binding::RAW,
        vectors: 0,
    };
    let bindings = [view(1), view(0), view(160)];
    let slots = [(1, 1), (1, 0), (160, 0)];
    let (layout, plan) = StoragePlan::build(&sig, &bindings, &slots)?;
    assert_eq!(
        [layout.index(0), layout.index(1), layout.index(160)],
        [1, 0, 2]
    );
    assert!(matches!(
        &*plan.0.unwrap().sources,
        [
            Source::Table {
                ty: 0,
                offset: 1,
                ..
            },
            Source::Table {
                ty: 0,
                offset: 0,
                ..
            },
            Source::Table {
                ty: 1,
                offset: 2,
                ..
            },
        ]
    ));
    assert!(StoragePlan::build(&sig, &bindings, &slots[..2]).is_err());
    for bad in [
        [(1, 2), (1, 0), (160, 0)],
        [(1, 0), (1, 0), (160, 0)],
        [(160, 0), (1, 0), (1, 1)],
        [(1, 1), (1, 0), (u32::MAX, 0)],
    ] {
        assert!(StoragePlan::build(&sig, &bindings, &bad).is_err());
    }
    for number in [0, 128, 168, 176, u32::MAX] {
        assert!(StoragePlan::build(&sig, &[view(number), view(0), view(160)], &slots).is_err());
    }
    let direct = InputSignature(Arc::new(Layout::from_words(vec![
        1, 2, 24, 0, 0, 0, 3, 0, 48, 0, 0, 56, 1, 0, 1, 64, 1, 1, 0, 0, 0,
    ])?));
    assert!(matches!(
        direct.mapped_source(1, 0, BindPoint::Dispatch, Some(&bindings[0]))?,
        Source::Raw(0)
    ));
    assert!(StoragePlan::build(&direct, &[view(1), view(160)], &[]).is_err());
    Ok(())
}

#[test]
fn captured_uav_checks_live_table_and_virtual_counter() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let base = img.gs + 0x800;
    let sig = InputSignature(Arc::new(Layout::from_words(vec![
        1, 2, 24, 0, 0, 0, 0, 0, 48, 1, 0, 56, 1, 68, 1, 0, 4, 1, 4, 0, 0, 0,
    ])?));
    let mut roots = Roots::default();
    let mut heap = ShaderHeap {
        serial: 11,
        base,
        kind: 0,
        count: 4,
        visible: true,
        node: 0,
    };
    let object = |contents| Item { refs: 1, contents };
    roots
        .objects
        .insert(1, object(Signature(Arc::clone(&sig.0))));
    roots.objects.insert(10, object(Descriptors(heap)));
    let raw = Binding {
        number: 160,
        vectors: 0,
        layers: Binding::RAW,
    };
    let table = Binding {
        number: 163,
        vectors: 2,
        ..raw
    };
    let counter = Binding { number: 171, ..raw };
    let cbv = Binding {
        number: 145,
        vectors: 1,
        layers: 0,
    };
    let layout = [counter, raw, cbv, table];
    assert!(Captured::capture(&sig, &mut roots, &layout).is_err());
    img.put64(base - 8, 10)?;
    roots.set_heaps(&img, 1, base - 8)?;
    roots.set_signature(1, 1)?;
    roots.bound[1].as_mut().unwrap().values[0] = GPU | base;
    for bad in [
        [counter, raw],
        [raw, raw],
        [cbv, cbv],
        [table, Binding { number: 172, ..raw }],
        [raw, Binding { number: 164, ..raw }],
    ] {
        assert!(Captured::capture(&sig, &mut roots, &bad).is_err());
    }
    let captured = Captured::capture(&sig, &mut roots, &layout)?;
    assert_eq!(captured.layout.index(171), 0);
    assert_eq!(captured.layout.index(160), 1);
    assert_eq!(captured.layout.index(145), 2);
    assert_eq!(captured.layout.index(163), 3);
    let no_counter = Captured::capture(&sig, &mut roots, &layout[1..])?;
    let limits = BufferLimits {
        alignment: 64,
        bytes: 8192,
        slots: 3,
    };
    let uploads = Uploads::default();
    let mut m = memory::Memory::uav_fixture();
    roots.reset();
    let write = |img: &mut Image, index: u64, view: [u8; 64]| -> Result<()> {
        let p = img.writable(base + index * STRIDE, 64)?;
        img.mem[p..p + 64].copy_from_slice(&view);
        Ok(())
    };
    write(
        &mut img,
        0,
        m.buffer_uav(1, 0, [39, 1, 0, 0, 16, 0, 0, 0, 1, 0])?,
    )?;
    assert!(
        captured
            .resolve(&roots, &img, &uploads, &mut m, limits)
            .is_err()
    );
    write(
        &mut img,
        3,
        m.buffer_uav(1, 2, [0, 1, 8, 0, 8, 8, 4096, 0, 0, 0])?,
    )?;
    assert!(
        no_counter
            .resolve(&roots, &img, &uploads, &mut m, limits)
            .is_err()
    );
    let ranges = captured.resolve(&roots, &img, &uploads, &mut m, limits)?;
    assert_eq!(
        ranges
            .iter()
            .map(|r| (r.binding, r.start, r.bytes))
            .collect::<Vec<_>>(),
        [(160, 0, 64), (163, 64, 64), (171, 4096, 4)]
    );
    write(
        &mut img,
        3,
        m.buffer_uav(1, 2, [0, 1, 16, 0, 8, 8, 4096, 0, 0, 0])?,
    )?;
    assert_eq!(
        captured.resolve(&roots, &img, &uploads, &mut m, limits)?[1].start,
        128
    );
    heap.serial += 1;
    roots.objects.insert(10, object(Descriptors(heap)));
    assert!(
        captured
            .resolve(&roots, &img, &uploads, &mut m, limits)
            .is_err()
    );
    Ok(())
}
