use super::*;
use crate::dxil_spirv::Binding;

impl InputSignature {
    fn spirv_source(&self, b: &Binding) -> Result<Source> {
        let stage = [5, 1, 4, 2, 3, 0][b.stage as usize];
        let data = &self.0.words;
        if stage != 0 && data[5] & (1 << stage) != 0 {
            return Err("D3D12 root signature denies shader access".into());
        }
        // Counter metadata describes the same UAV descriptor as its data.
        let ty = if b.kind == 4 { 1 } else { b.kind };
        if b.heap != 0 {
            let kind = usize::from(ty == 3);
            if data[5] & (0x400 << kind) == 0 {
                return Err(format!(
                    "D3D12 direct heap {kind} not enabled by root signature"
                ));
            }
            return Ok(Source::Direct(kind));
        }
        for (slot, param) in self.0.parameters.iter().enumerate() {
            match param {
                Parameter::Table {
                    visibility, ranges, ..
                } if *visibility == 0 || *visibility == stage => {
                    for r in ranges {
                        if r.ty != ty || r.space != b.space || b.reg < r.base {
                            continue;
                        }
                        let delta = b.reg - r.base;
                        // An array without a size takes what the range holds.
                        let wanted = if b.count == u32::MAX { 1 } else { b.count };
                        if r.count != u32::MAX && (delta >= r.count || wanted > r.count - delta) {
                            continue;
                        }
                        let offset = r
                            .offset
                            .checked_add(delta)
                            .ok_or("D3D12 descriptor table offset overflow")?;
                        return Ok(Source::Table {
                            slot,
                            ty,
                            offset,
                            left: r.left(delta).min(b.count),
                        });
                    }
                }
                Parameter::Address(kind, register)
                    if b.count == 1
                        && b.kind != 4
                        && (ty == 2 || b.descriptor == 7)
                        && kind % 3 == ty
                        && register.matches(b.reg, b.space, stage) =>
                {
                    return Ok(if ty == 2 {
                        Source::Buffer(slot)
                    } else {
                        Source::Raw(slot)
                    });
                }
                Parameter::Constants {
                    register,
                    first,
                    count,
                } if ty == 2 && b.count == 1 && register.matches(b.reg, b.space, stage) => {
                    return Ok(Source::Constants {
                        slot,
                        first: *first,
                        count: *count as usize,
                    });
                }
                _ => {}
            }
        }
        if ty == 3
            && b.count == 1
            && let Some(desc) = self.static_sampler(b.reg, b.space, stage)
        {
            return Ok(Source::Static(desc));
        }
        Err(format!(
            "D3D12 root signature lacks stage={} kind={} space={} register={} count={}",
            b.stage, b.kind, b.space, b.reg, b.count
        ))
    }

    pub(in crate::win::d3d12) fn root_bytes(&self, slot: &Binding) -> Option<u32> {
        if slot.kind != 2 || slot.descriptor != 6 || slot.heap != 0 || slot.count != 1 {
            return None;
        }
        match self.spirv_source(slot).ok()? {
            Source::Constants { count, .. } => Some(count.next_multiple_of(4) as u32 * 4),
            _ => None,
        }
    }

    pub(in crate::win::d3d12) fn spirv_plan(
        &self,
        bindings: &[Binding],
        compute: bool,
    ) -> Result<SamplingPlan> {
        let point = if compute {
            BindPoint::Dispatch
        } else {
            BindPoint::Draw
        };
        let mut plan =
            self.collect_sources(point, bindings.iter().map(|b| self.spirv_source(b)), 256)?;
        if compute && plan.0.is_none() {
            plan.0 = Some(Arc::new(Plan {
                sources: Box::new([]),
                slots: 0,
                words: 0,
                places: Box::new([]),
                table_heaps: 0,
                point,
            }));
        }
        Ok(plan)
    }
}

pub(in crate::win::d3d12) enum Resource<'a> {
    /// The arguments that the binding had before. Its elements
    /// come next unless the answer is that they are not needed.
    Same,
    Root(Sample<'a>),
    /// The address of a descriptor, which comes next unless
    /// the answer is that it is not needed.
    Place(u64),
    Array(std::ops::Range<u32>),
    Descriptor([u32; 16]),
    Null([u32; 16]),
    Unusable(String),
}

impl Roots {
    /// The address and size of a bound heap, and the record of its writes.
    pub(in crate::win::d3d12) fn shader_heap(
        &self,
        (handle, serial): (u64, u64),
        kind: u32,
    ) -> Result<(u64, u32, &pages::Written)> {
        let heap = self.live_heap(HeapKey { handle, serial }, kind)?;
        let written = self
            .written
            .get(&heap.base)
            .ok_or("missing D3D12 heap directory")?;
        Ok((heap.base, heap.count, written))
    }
}

fn bind_descriptor<'a>(
    img: &dyn Guest,
    b: &Binding,
    element: u32,
    at: u64,
    null: &mut bool,
    bind: &mut impl FnMut(&Binding, u32, Resource<'a>) -> Result<bool>,
) -> Result<()> {
    let d = words::<16>(img, at)?;
    if matches!(d[0], 1 | 2) && d[2] == 0 && d[3] == 0 {
        let matches = match (b.kind, b.descriptor, d[0], d[5]) {
            (0, 2, 1, 2..=10) | (1, 3, 2, 2..=5 | 8) => true,
            (0, 4, 1, 1) | (1, 5, 2, 1) => !matches!(d[4], 0 | 39),
            (0, 7, 1, 1) | (1 | 4, 7, 2, 1) => matches!(d[4], 0 | 39),
            _ => false,
        };
        if matches {
            if b.count != u32::MAX || !*null {
                bind(b, element, Resource::Null(d))?;
                *null = true;
            }
            return Ok(());
        }
    }
    let mismatch = if b.heap == 0 && b.descriptor == 7 {
        match (b.kind, d[0]) {
            (0, 1) if d[5] == 1 && d[11] != b.stride => Some("D3D12 buffer SRV binding mismatch"),
            (1, 5) if d[1] != b.stride => Some("D3D12 UAV stride or element mismatch"),
            (4, 5) if d[10] == 0 && d[11] == 0 => Some("D3D12 buffer UAV binding mismatch"),
            _ => None,
        }
    } else {
        None
    };
    if let Some(cause) = mismatch {
        // An unbounded table goes over views for other shaders too.
        if b.count == u32::MAX {
            return Ok(());
        }
        bind(b, element, Resource::Unusable(cause.into()))?;
        return Ok(());
    }
    let compatible = match (b.kind, b.descriptor, d[0]) {
        (0, 2, 1) => d[5] != 1,
        (0, 4, 1) => d[5] == 1 && !matches!(d[4], 0 | 39),
        (0, 7, 1) => d[5] == 1 && matches!(d[4], 0 | 39),
        (1, 3, 2) => d[5] != 1,
        (1, 5, 6..=8) | (1, 7, 5) | (2, 6, 3) | (3, 0, 4) => true,
        (4, 7, 5) => d[10] != 0 || d[11] != 0,
        _ => false,
    };
    if !compatible || (d[0] != 4 && d[2] == 0 && d[3] == 0) {
        if b.count == u32::MAX {
            return Ok(());
        }
        let cause = format!(
            "invalid DXIL descriptor kind={} type={} tag={} dimension={} format={}",
            b.kind, b.descriptor, d[0], d[5], d[4]
        );
        bind(b, element, Resource::Unusable(cause))?;
        return Ok(());
    }
    bind(b, element, Resource::Descriptor(d))?;
    Ok(())
}

impl Tables {
    /// The first descriptor of each table, in the order of the registers.
    fn places(&self) -> impl Iterator<Item = u64> {
        (self.plan.places.iter()).map(|place| take_address(&mut &self.data[place.word as usize..]))
    }

    pub(in crate::win::d3d12) fn fetch_data(&self) {
        fetch::lines(self.data.as_ptr(), self.data.len());
    }

    /// The program's memory lies together, so one address tells the others.
    pub(in crate::win::d3d12) fn fetch_places(&self, img: &dyn Guest) {
        let mut places = self.places();
        let Some(first) = places.next() else { return };
        let Ok(host) = img.bytes(first, STRIDE as usize) else {
            return;
        };
        fetch::line(host.as_ptr());
        for at in places {
            fetch::line(
                host.as_ptr()
                    .wrapping_offset(at.wrapping_sub(first) as isize),
            );
        }
    }

    /// The root arguments of the plan's bindings.
    pub(in crate::win::d3d12) fn data(&self) -> &[u32] {
        &self.data
    }

    pub(in crate::win::d3d12) fn heap_ids(&self) -> [(u64, u64); 2] {
        self.heaps.map(|h| (h.handle, h.serial))
    }

    // Capture root values at recording time, but read descriptor heap contents at execution.
    // The answer of `bind` only matters for a place and for the same arguments.
    // `before` are the arguments of another command with this plan and these heaps.
    pub(in crate::win::d3d12) fn spirv_bindings<'a>(
        &'a self,
        roots: &Roots,
        img: &dyn Guest,
        slots: &[Binding],
        keep_indexed: bool,
        mut before: Option<&[u32]>,
        mut bind: impl FnMut(&Binding, u32, Resource<'a>) -> Result<bool>,
    ) -> Result<()> {
        if slots.len() != self.plan.sources.len() {
            return Err("inconsistent DXIL descriptor layout".into());
        }
        let mut data = &*self.data;
        let mut heaps = [None; 2];
        let mut counted = false;
        let pairs = self.plan.only_tables() && crate::trial::on(crate::trial::TABLES);
        for (source, b) in self.plan.sources.iter().zip(slots) {
            if b.count > 1 && !counted && *stats::ENABLED {
                stats::array(self.plan.point == BindPoint::Dispatch);
                counted = true;
            }
            if keep_indexed && b.count == u32::MAX && matches!(source, Source::Direct(_)) {
                continue;
            }
            if let Some(before) = &mut before {
                if pairs {
                    let (now, rest) = data.split_first_chunk::<2>().unwrap();
                    let (old, others) = before.split_first_chunk::<2>().unwrap();
                    *before = others;
                    if old == now && bind(b, 0, Resource::Same)? {
                        data = rest;
                        continue;
                    }
                } else {
                    let (now, rest) = data.split_at(source.words());
                    let (old, others) = before.split_at(now.len());
                    *before = others;
                    if old == now && bind(b, 0, Resource::Same)? {
                        data = rest;
                        continue;
                    }
                }
            }
            let kind = usize::from(b.kind == 3);
            let heap = match source {
                Source::Table { .. } | Source::Direct(_) => match heaps[kind] {
                    Some(heap) => heap,
                    None => *heaps[kind].insert(roots.live_heap(self.heaps[kind], kind as u32)?),
                },
                _ => {
                    bind(b, 0, Resource::Root(source.sample(img, &mut data)?))?;
                    continue;
                }
            };
            let start = if matches!(source, Source::Direct(_)) {
                heap.base
            } else {
                take_address(&mut data)
            };
            if !heap.range(start, 1) {
                return Err("invalid DXIL descriptor base".into());
            }
            // A single descriptor already passed the full range check.
            // It needs neither the array iterators nor sparse heap state.
            if b.count == 1 {
                if !matches!(source, Source::Table { .. }) || !bind(b, 0, Resource::Place(start))? {
                    bind_descriptor(img, b, 0, start, &mut false, &mut bind)?;
                }
                continue;
            }
            let remaining = heap.count - ((start - heap.base) / STRIDE) as u32;
            let count = if b.count == u32::MAX {
                match source {
                    Source::Table { left, .. } => remaining.min(*left),
                    _ => remaining,
                }
            } else {
                b.count
            };
            if count > remaining {
                return Err(format!(
                    "DXIL heap range exceeds binding {} capacity (count {count})",
                    b.binding
                ));
            }
            let first = heap.count - remaining;
            if keep_indexed && b.count == u32::MAX {
                bind(b, 0, Resource::Array(first..first + count))?;
                continue;
            }
            let written = if b.count == u32::MAX {
                roots.written.get(&heap.base)
            } else {
                None
            };
            let sparse = written.into_iter().flat_map(|w| w.indices(first, count));
            let dense = 0..if written.is_some() { 0 } else { count };
            let mut visited = 0;
            let mut null = false;
            for element in dense.chain(sparse) {
                visited += 1;
                let at = start + u64::from(element) * STRIDE;
                // Long scans would evict the small tables that repeat across draws.
                if (2..=256).contains(&b.count)
                    && matches!(source, Source::Table { .. })
                    && bind(b, element, Resource::Place(at))?
                {
                    continue;
                }
                bind_descriptor(img, b, element, at, &mut null, &mut bind)?;
            }
            if b.count > 1 && *stats::ENABLED {
                stats::read(b.space, start, visited);
            }
        }
        debug_assert!(data.is_empty());
        Ok(())
    }
}

#[test]
fn stage_visibility_arrays_and_uav_counters() -> Result<()> {
    for (stage, visibility) in [5, 1, 4, 2, 3, 0].into_iter().enumerate() {
        let sig = InputSignature(Arc::new(Layout::from_words(vec![
            1,
            1,
            24,
            0,
            0,
            0,
            0,
            visibility,
            36,
            2,
            44,
            0,
            3,
            1,
            4,
            7,
            1,
            4,
            2,
            5,
            u32::MAX,
        ])?));
        let b = Binding {
            stage: stage as u32,
            kind: 1,
            space: 5,
            reg: 3,
            count: 3,
            descriptor: 7,
            ..Default::default()
        };
        for kind in [1, 4] {
            assert!(matches!(
                sig.spirv_source(&Binding { kind, ..b })?,
                Source::Table {
                    slot: 0,
                    ty: 1,
                    offset: 11,
                    left: 3
                }
            ));
        }
        let unsized_array = Binding {
            count: u32::MAX,
            ..b
        };
        assert!(matches!(
            sig.spirv_source(&unsized_array)?,
            Source::Table {
                offset: 11,
                left: 3,
                ..
            }
        ));
        assert!(sig.spirv_source(&Binding { count: 4, ..b }).is_err());
        assert!(sig.spirv_source(&Binding { space: 4, ..b }).is_err());
        if stage != 5 {
            assert!(sig.spirv_source(&Binding { stage: 5, ..b }).is_err());
        }
    }
    let bank = Binding {
        stage: 0,
        count: 32768,
        descriptor: 2,
        ..Default::default()
    };
    for count in [32767, 32768, u32::MAX] {
        let sig = InputSignature(Arc::new(Layout::from_words(vec![
            1, 1, 24, 0, 0, 0, 0, 5, 36, 1, 44, 0, count, 0, 0, 0,
        ])?));
        if count == 32767 {
            assert!(sig.spirv_source(&bank).is_err());
        } else {
            assert!(matches!(
                sig.spirv_source(&bank)?,
                Source::Table { left: 32768, .. }
            ));
        }
    }
    Ok(())
}

#[test]
fn sparse_heap_keeps_gpu_indices_and_captured_constants() -> Result<()> {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let base = image.gs + 0x800;
    let sig = InputSignature(Arc::new(Layout::from_words(vec![
        1, 1, 24, 0, 0, 0x400, 1, 0, 36, 2, 1, 1,
    ])?));
    let mut roots = Roots::default();
    let heap = ShaderHeap {
        serial: 1,
        base,
        kind: 0,
        count: 4,
        visible: true,
        node: 0,
    };
    for (key, contents) in [(1, Signature(sig.0.clone())), (2, Descriptors(heap))] {
        roots.objects.insert(key, Item { refs: 1, contents });
    }
    image.put64(base - 8, 2)?;
    roots.set_signature(1, 1)?;
    roots.set_heaps(&image, 1, base - 8)?;
    let b = Binding {
        stage: 5,
        kind: 2,
        space: 1,
        reg: 2,
        count: 1,
        descriptor: 6,
        ..Default::default()
    };
    let heap_binding = Binding {
        stage: 5,
        kind: 0,
        heap: 1,
        count: u32::MAX,
        descriptor: 2,
        binding: 1,
        ..Default::default()
    };
    let slots = [b, heap_binding];
    let plan = sig.spirv_plan(&slots, true)?;
    assert!(
        sig.spirv_source(&Binding {
            kind: 3,
            ..heap_binding
        })
        .is_err()
    );
    roots.bound[1].as_mut().unwrap().constants[0] = 3;
    let tables = roots.tables(&plan)?.unwrap();
    roots.bound[1].as_mut().unwrap().constants[0] = 0;
    roots.bound[1].as_mut().unwrap().invalidate(0);
    let addr = base + 3 * STRIDE;
    image.put64(addr, 1)?;
    image.put64(addr + 8, 123)?;
    image.put64(addr + 16, 28 | 4 << 32)?;
    let mut seen = Vec::new();
    tables.spirv_bindings(
        &roots,
        &image,
        &slots,
        false,
        None,
        |slot, index, resource| {
            match resource {
                Resource::Root(Sample::Constants(values)) => assert_eq!(values, &[3, 0, 0, 0]),
                Resource::Descriptor(d) => assert_eq!(d[2], 123),
                _ => panic!("unexpected root binding"),
            }
            seen.push((slot.binding, index));
            Ok(true)
        },
    )?;
    assert_eq!(seen, [(0, 0), (1, 3)]);
    // Retaining set one must still emit changing root data in set zero.
    let next = roots.tables(&plan)?.unwrap();
    assert_eq!(tables.heap_ids(), next.heap_ids());
    let mut emitted = 0;
    next.spirv_bindings(&roots, &image, &slots, true, None, |_, _, resource| {
        let Resource::Root(Sample::Constants(words)) = resource else {
            panic!("unexpected write to retained set")
        };
        assert_eq!(words, &[0; 4]);
        emitted += 1;
        Ok(true)
    })?;
    assert_eq!(emitted, 1);
    roots.objects.remove(&2);
    assert!(
        tables
            .spirv_bindings(&roots, &image, &slots, false, None, |_, _, _| Ok(false))
            .is_err()
    );
    Ok(())
}

#[test]
fn sliding_tables_only_read_new_elements() -> Result<()> {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let base = image.gs + 0x800;
    let mut roots = Roots::default();
    let heap = ShaderHeap {
        serial: 1,
        base,
        kind: 0,
        count: 9,
        visible: true,
        node: 0,
    };
    roots.objects.insert(
        2,
        Item {
            refs: 1,
            contents: Descriptors(heap),
        },
    );
    for i in 0..9 {
        let addr = base + i * STRIDE;
        image.put64(addr, 1)?;
        image.put64(addr + 8, i + 10)?;
        image.put64(addr + 16, 28 | 4 << 32)?;
    }
    let sig = InputSignature(Arc::new(Layout::from_words(vec![
        1, 1, 24, 0, 0, 0, 0, 5, 36, 1, 44, 0, 8, 0, 0, 0,
    ])?));
    let slots = [Binding {
        count: 8,
        descriptor: 2,
        ..Default::default()
    }];
    let mut tables = Tables {
        plan: sig.spirv_plan(&slots, false)?.0.unwrap(),
        heaps: [
            HeapKey {
                handle: 2,
                serial: 1,
            },
            HeapKey::default(),
        ],
        data: vec![],
    };
    let mut cache = [0; 9];
    let mut reads = 0;
    for draw in 0..128 {
        let first = draw / 64;
        let start = base + first * STRIDE;
        tables.data = vec![start as u32, (start >> 32) as u32];
        let mut seen = Vec::new();
        tables.spirv_bindings(&roots, &image, &slots, false, None, |_, element, source| {
            let i = first as usize + element as usize;
            match source {
                Resource::Place(at) => {
                    assert_eq!(at, base + i as u64 * STRIDE);
                    if cache[i] == 0 {
                        return Ok(false);
                    }
                }
                Resource::Descriptor(d) => {
                    reads += 1;
                    cache[i] = d[2];
                }
                _ => panic!("unexpected binding"),
            }
            seen.push(cache[i]);
            Ok(true)
        })?;
        assert_eq!(
            seen,
            (10 + first as u32..18 + first as u32).collect::<Vec<_>>()
        );
    }
    assert_eq!(reads, 9);
    Ok(())
}

#[test]
fn places_skip_what_a_draw_brings_itself() -> Result<()> {
    let sig = InputSignature(Arc::new(Layout::from_words(vec![
        1, 1, 24, 0, 0, 0, 0, 5, 36, 1, 44, 0, 8, 0, 0, 0,
    ])?));
    let table = |slot| Source::Table {
        slot,
        ty: 0,
        offset: 0,
        left: 1,
    };
    // Five constants take the place of eight.
    let constants = Source::Constants {
        slot: 1,
        first: 0,
        count: 5,
    };
    let sources = [table(0), constants, Source::Buffer(2), table(3), table(0)];
    let plan = sig.collect_sources(BindPoint::Draw, sources.into_iter().map(Ok), 256)?;
    let mut data = vec![0x40, 1];
    data.extend([7; 8]);
    data.extend([0x9000, 0, 0x80, 1, 0x40, 1]);
    let tables = Tables {
        plan: plan.0.unwrap(),
        heaps: Default::default(),
        data,
    };
    assert_eq!(tables.data.len(), tables.plan.words);
    assert_eq!(
        tables.places().collect::<Vec<_>>(),
        [0x1_0000_0040, 0x1_0000_0080, 0x1_0000_0040]
    );
    Ok(())
}

#[test]
fn single_table_checks_the_heap_and_reads_live_descriptors() -> Result<()> {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let base = image.gs + 0x800;
    let at = base + STRIDE;
    let (roots, sig) = Roots::staged(
        vec![1, 1, 24, 0, 0, 0, 0, 5, 36, 1, 44, 0, 1, 0, 0, 0],
        base,
        2,
    )?;
    let slots = [Binding {
        count: 1,
        descriptor: 2,
        ..Default::default()
    }];
    let mut tables = Tables {
        plan: sig.spirv_plan(&slots, false)?.0.unwrap(),
        heaps: roots.heaps,
        data: vec![at as u32, (at >> 32) as u32],
    };
    image.put64(at, 1)?;
    image.put64(at + 16, 28 | 4 << 32)?;
    for handle in [9, 0, 42] {
        image.put64(at + 8, handle)?;
        let mut seen = Vec::new();
        tables.spirv_bindings(&roots, &image, &slots, false, None, |_, index, value| {
            assert_eq!(index, 0);
            match value {
                Resource::Place(addr) => seen.push(addr),
                Resource::Descriptor(d) if handle != 0 => seen.push(u64::from(d[2])),
                Resource::Null(_) if handle == 0 => seen.push(0),
                _ => panic!("wrong descriptor"),
            }
            Ok(false)
        })?;
        assert_eq!(seen, [at, handle]);
    }
    for invalid in [base - STRIDE, at + 1, at + STRIDE] {
        tables.data = vec![invalid as u32, (invalid >> 32) as u32];
        assert!(
            tables
                .spirv_bindings(&roots, &image, &slots, false, None, |_, _, _| panic!(
                    "invalid address reached the cache"
                ))
                .is_err()
        );
    }
    Ok(())
}
