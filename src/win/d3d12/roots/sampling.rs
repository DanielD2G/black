use super::*;
use d3d11::{BUFFER_BASE, SAMPLER_BASE, STAGE_SLOTS};

#[derive(Clone, Copy)]
pub(in crate::win::d3d12) enum RawView {
    Address(u64),
    Table {
        handle: u64,
        serial: u64,
        offset: u64,
        bytes: u32,
        stride: u32,
    },
}

#[derive(Clone, Copy)]
pub(in crate::win::d3d12) enum Sample<'a> {
    Image {
        dimension: u32,
        handle: u64,
        serial: u64,
        format: u32,
        mapping: u32,
    },
    Storage {
        handle: u64,
        serial: u64,
        format: u32,
    },
    StorageBuffer(u64),
    Raw(RawView),
    Sampler([u32; 13]),
    Buffer {
        address: u64,
        size: u32,
    },
    Constants(&'a [u32]),
}

mod heap;
pub(in crate::win::d3d12) mod spirv;

#[derive(PartialEq)]
enum Source {
    Direct(usize),
    Heap(Box<heap::Access>),
    Table {
        slot: usize,
        ty: u32,
        offset: u32,
        // Descriptors left in the range. An unbounded one reaches the end of the heap.
        left: u32,
    },
    Buffer(usize),
    Raw(usize),
    Constants {
        slot: usize,
        first: usize,
        count: usize,
    },
    Static([u32; 13]),
}

#[derive(Clone, Copy, PartialEq)]
enum BindPoint {
    Draw = 0,
    Dispatch = 1,
}

// A descriptor address in the captured data. Table-only plans can walk
// these eight bytes per binding instead of the full Source (including samplers).
#[derive(Clone, Copy, PartialEq)]
struct Place {
    word: u16,
    slot: u8,
    heap: u8,
    offset: u32,
}

#[derive(PartialEq)]
struct Plan {
    sources: Box<[Source]>,
    slots: u64,
    words: usize,
    // Where the captured data has the addresses of descriptors.
    places: Box<[Place]>,
    table_heaps: u8,
    point: BindPoint,
}

#[derive(Clone, Default, PartialEq)]
pub(in crate::win::d3d12) struct SamplingPlan(Option<Arc<Plan>>);

pub(in crate::win::d3d12) struct Tables {
    plan: Arc<Plan>,
    heaps: [HeapKey; 2],
    // Keeps its storage from one list to the next.
    data: Vec<u32>,
}

pub(in crate::win::d3d12) fn sampler(data: &[u32; 13]) -> Result<()> {
    layout::sampler(data, 11)?;
    if (data[0] & !0x15 != 0 && data[0] != 0x55)
        || (data[0] == 0x55 && data[5] == 0)
        || data[1..4].contains(&5)
        || !(-16.0..16.0).contains(&f32::from_bits(data[4]))
        || !f32::from_bits(data[11]).is_finite()
        || !f32::from_bits(data[12]).is_finite()
    {
        return Err("unsupported D3D12 sampling mode".into());
    }
    Ok(())
}

impl InputSignature {
    fn source(&self, number: u32, space: u32, point: BindPoint) -> Result<Source> {
        self.mapped_source(number, space, point, None)
    }

    fn mapped_source(
        &self,
        number: u32,
        space: u32,
        point: BindPoint,
        physical: Option<&d3d11::Binding>,
    ) -> Result<Source> {
        let (stage, deny, slot) = match point {
            BindPoint::Draw => match number / STAGE_SLOTS {
                0 => (1, 2, number),
                1 => (5, 32, number - STAGE_SLOTS),
                _ => return Err("invalid D3D12 shader stage".into()),
            },
            BindPoint::Dispatch => (0, 0, number),
        };
        let data = &self.0.words;
        if data[5] & deny != 0 {
            return Err("D3D12 root signature denies shader access".into());
        }
        let (ty, reg) = if slot < SAMPLER_BASE {
            (0, slot)
        } else if slot < BUFFER_BASE {
            (3, slot - SAMPLER_BASE)
        } else if slot < BUFFER_BASE + 14
            || slot == BUFFER_BASE + 14 && (point == BindPoint::Draw || physical.is_some())
        {
            (2, slot - BUFFER_BASE)
        } else if (STAGE_SLOTS..STAGE_SLOTS + 8).contains(&slot) {
            (1, slot - STAGE_SLOTS)
        } else {
            return Err("unsupported D3D12 shader binding".into());
        };
        if point == BindPoint::Dispatch
            && let Some(binding) = physical
        {
            let corresponding = match ty {
                0 => binding.number < SAMPLER_BASE,
                1 => (STAGE_SLOTS..STAGE_SLOTS + 8).contains(&binding.number),
                2 => (BUFFER_BASE..BUFFER_BASE + 14).contains(&binding.number),
                _ => (SAMPLER_BASE..BUFFER_BASE).contains(&binding.number),
            };
            if !corresponding {
                return Err("D3D12 compute binding class mismatch".into());
            }
        }
        for (index, parameter) in self.0.parameters.iter().enumerate() {
            let ranges = match parameter {
                Parameter::Table {
                    visibility, ranges, ..
                } if *visibility == 0 || *visibility == stage => ranges,
                Parameter::Address(3, register)
                    if (point == BindPoint::Draw
                        || physical.is_some_and(|b| b.layers == d3d11::Binding::RAW))
                        && ty == 0
                        && register.matches(reg, space, stage) =>
                {
                    return Ok(Source::Raw(index));
                }
                Parameter::Address(2, register)
                    if ty == 2 && register.matches(reg, space, stage) =>
                {
                    return Ok(Source::Buffer(index));
                }
                Parameter::Constants {
                    register,
                    first,
                    count,
                } if ty == 2 && register.matches(reg, space, stage) => {
                    return Ok(Source::Constants {
                        slot: index,
                        first: *first,
                        count: *count as usize,
                    });
                }
                _ => continue,
            };
            for range in ranges {
                if ty != range.ty || space != range.space {
                    continue;
                }
                let Some(delta) = reg.checked_sub(range.base) else {
                    continue;
                };
                if delta < range.count {
                    let offset = range
                        .offset
                        .checked_add(delta)
                        .ok_or("D3D12 descriptor offset overflow")?;
                    return Ok(Source::Table {
                        slot: index,
                        ty,
                        offset,
                        left: range.left(delta),
                    });
                }
            }
        }
        if ty == 3
            && let Some(desc) = self.static_sampler(reg, space, stage)
        {
            sampler(&desc)?;
            return Ok(Source::Static(desc));
        }
        Err(format!(
            "D3D12 shader binding {number} in space {space} missing from root signature"
        ))
    }

    fn static_sampler(&self, reg: u32, space: u32, stage: u32) -> Option<[u32; 13]> {
        let data = &self.0.words;
        let first = data[4] as usize / 4;
        let s = data[first..first + 13 * data[3] as usize]
            .as_chunks::<13>()
            .0
            .iter()
            .find(|s| s[10] == reg && s[11] == space && (s[12] == 0 || s[12] == stage))?;
        let mut desc = [0; 13];
        desc[..7].copy_from_slice(&s[..7]);
        if s[7] == 2 {
            desc[7..10].fill(1f32.to_bits());
        }
        if s[7] != 0 {
            desc[10] = 1f32.to_bits();
        }
        desc[11..].copy_from_slice(&s[8..10]);
        Some(desc)
    }

    pub(in crate::win::d3d12) fn sampling(
        &self,
        numbers: impl Iterator<Item = (u32, u32)>,
    ) -> Result<SamplingPlan> {
        self.plan(BindPoint::Draw, numbers)
    }

    pub(in crate::win::d3d12) fn compute_sampling(
        &self,
        numbers: impl Iterator<Item = u32>,
    ) -> Result<SamplingPlan> {
        self.plan(BindPoint::Dispatch, numbers.map(|number| (number, 0)))
    }

    fn plan(
        &self,
        point: BindPoint,
        numbers: impl Iterator<Item = (u32, u32)>,
    ) -> Result<SamplingPlan> {
        self.plan_sources(
            point,
            numbers.map(|(number, space)| self.source(number, space, point)),
        )
    }

    fn plan_sources(
        &self,
        point: BindPoint,
        inputs: impl Iterator<Item = Result<Source>>,
    ) -> Result<SamplingPlan> {
        self.collect_sources(point, inputs, 64)
    }

    fn collect_sources(
        &self,
        point: BindPoint,
        inputs: impl Iterator<Item = Result<Source>>,
        limit: usize,
    ) -> Result<SamplingPlan> {
        let mut sources = Vec::with_capacity(inputs.size_hint().0.min(limit));
        let mut slots = 0;
        let mut words = 0;
        let mut places = Vec::new();
        let mut table_heaps = 0;
        for input in inputs {
            if sources.len() >= limit {
                return Err("too many D3D12 shader bindings".into());
            }
            let source = input?;
            if let Source::Table {
                slot, ty, offset, ..
            } = source
            {
                let heap = u8::from(ty == 3);
                table_heaps |= 1 << heap;
                // At most 256 bindings and 64 words per root parameter.
                places.push(Place {
                    word: words.try_into().map_err(|_| "D3D12 table plan too large")?,
                    slot: slot
                        .try_into()
                        .map_err(|_| "invalid D3D12 root parameter")?,
                    heap,
                    offset,
                });
            }
            words += source.words();
            match source {
                Source::Table { slot, .. }
                | Source::Buffer(slot)
                | Source::Raw(slot)
                | Source::Constants { slot, .. } => slots |= 1 << slot,
                Source::Direct(_) | Source::Heap(_) | Source::Static(_) => {}
            }
            sources.push(source);
        }
        Ok(SamplingPlan((!sources.is_empty()).then(|| {
            Arc::new(Plan {
                sources: sources.into_boxed_slice(),
                slots,
                words,
                places: places.into(),
                table_heaps,
                point,
            })
        })))
    }
}

// Keep a small set of table snapshots per command list. These are root
// addresses only. Descriptor contents are still read at execution time.
#[derive(Default)]
pub(super) struct TableCache {
    current: Option<Arc<Tables>>,
    single: [Option<(u64, Arc<Tables>)>; 16],
}

impl Bound {
    /// The arguments under another signature. Those with the same kind of
    /// parameter in the same position stay, as they do in Windows drivers.
    pub(super) fn moved(&self, layout: &Arc<Layout>) -> Self {
        use Parameter::*;
        let mut to = Self {
            samples: Default::default(),
            layout: Arc::clone(layout),
            constants: [0; 64],
            values: [0; 64],
        };
        let old = &self.layout.parameters;
        for (i, pair) in old.iter().zip(&layout.parameters).enumerate() {
            match pair {
                (Table { .. }, Table { .. }) => to.values[i] = self.values[i],
                (Address(a, _), Address(b, _)) if a == b => to.values[i] = self.values[i],
                (
                    &Constants { first, count, .. },
                    &Constants {
                        first: start,
                        count: room,
                        ..
                    },
                ) => {
                    let n = count.min(room) as usize;
                    to.constants[start..start + n]
                        .copy_from_slice(&self.constants[first..first + n]);
                }
                _ => {}
            }
        }
        to
    }

    pub(super) fn invalidate(&mut self, slot: usize) {
        let cache = &mut self.samples.current;
        if cache
            .as_ref()
            .is_some_and(|t| t.plan.slots & (1 << slot) != 0)
        {
            *cache = None;
        }
    }
}

impl Plan {
    fn only_tables(&self) -> bool {
        self.places.len() == self.sources.len()
    }

    // Heap identity belongs to this capture. Descriptor contents still
    // belong to execution time, even for two draws at the same address.
    fn capture_tables(
        &self,
        roots: &Roots,
        bound: &Bound,
        heaps: &mut [HeapKey; 2],
        data: &mut Vec<u32>,
    ) -> Result<()> {
        let mut ranges = [(0, 0); 2];
        for i in 0..2 {
            if self.table_heaps & (1 << i) != 0 {
                heaps[i] = roots.heaps[i];
                let h = roots.live_heap(heaps[i], i as u32)?;
                ranges[i] = (h.base, h.count);
            }
        }
        data.resize(self.words, 0);
        for (place, pair) in self.places.iter().zip(data.as_chunks_mut::<2>().0) {
            let (base, count) = ranges[place.heap as usize];
            let addr = table_address(base, count, bound.values[place.slot as usize], place.offset)?;
            pair[0] = addr as u32;
            pair[1] = (addr >> 32) as u32;
        }
        Ok(())
    }
}

#[inline]
fn table_address(base: u64, count: u32, table: u64, offset: u32) -> Result<u64> {
    // A table that was never set starts with the heap.
    let table = if table == 0 { base | GPU } else { table };
    let addr = (table ^ GPU)
        .checked_add(u64::from(offset) * STRIDE)
        .ok_or("D3D12 descriptor address overflow")?;
    let distance = addr.wrapping_sub(base);
    if table & GPU == 0
        || addr < base
        || !distance.is_multiple_of(STRIDE)
        || distance / STRIDE >= u64::from(count)
    {
        return Err("D3D12 sampled descriptor out of range".into());
    }
    Ok(addr)
}

impl Roots {
    #[inline]
    pub(in crate::win::d3d12) fn bind_table(
        &mut self,
        stage: usize,
        slot: usize,
        value: u64,
    ) -> Result<()> {
        // A range can reach past the heap, and a table that no shader reads can
        // hold anything. Each draw checks the descriptors that it uses.
        let Some(bound) = self.bound[stage]
            .as_mut()
            .filter(|b| matches!(b.layout.parameters.get(slot), Some(Parameter::Table { .. })))
        else {
            return Err("Missing D3D12 root signature or invalid parameter index".into());
        };
        // Some games pass handles that no heap can have. The previous table stays.
        if value & GPU == 0 || value >> 63 != 0 {
            return Ok(());
        }
        if bound.values[slot] != value {
            bound.values[slot] = value;
            bound.invalidate(slot);
        }
        Ok(())
    }

    /// Leaves tables that a command used for another one.
    pub(in crate::win::d3d12) fn salvage(&mut self, tables: Arc<Tables>) {
        self.spare.give(tables, |_| ());
    }

    pub(super) fn live_heap(&self, key: HeapKey, kind: u32) -> Result<ShaderHeap> {
        let heap = self.heap(key.handle)?;
        if heap.serial != key.serial || !heap.visible || heap.kind != kind {
            return Err("expired D3D12 shader descriptor heap".into());
        }
        Ok(heap)
    }

    pub(in crate::win::d3d12) fn tables(
        &mut self,
        plan: &SamplingPlan,
    ) -> Result<Option<Arc<Tables>>> {
        let Some(plan) = &plan.0 else {
            return Ok(None);
        };
        let bound = self.bound[plan.point as usize]
            .as_ref()
            .ok_or(match plan.point {
                BindPoint::Draw => "missing D3D12 graphics root signature",
                BindPoint::Dispatch => "missing D3D12 compute root signature",
            })?;
        let cache = &bound.samples;
        if let Some(cached) = cache.current.as_ref()
            && Arc::ptr_eq(&cached.plan, plan)
        {
            return Ok(Some(Arc::clone(cached)));
        }
        let single = if plan.slots.is_power_of_two() {
            let slot = plan.slots.trailing_zeros() as usize;
            if matches!(
                bound.layout.parameters.get(slot),
                Some(Parameter::Table { .. })
            ) {
                let value = bound.values[slot];
                let i = ((value / STRIDE) as usize) & 15;
                if let Some((old, entry)) = &cache.single[i]
                    && *old == value
                    && Arc::ptr_eq(&entry.plan, plan)
                {
                    let tables = Arc::clone(entry);
                    self.bound[plan.point as usize]
                        .as_mut()
                        .unwrap()
                        .samples
                        .current = Some(Arc::clone(&tables));
                    return Ok(Some(tables));
                }
                Some((i, value))
            } else {
                None
            }
        } else {
            None
        };
        let mut tables = self.spare.take().unwrap_or_else(|| {
            Arc::new(Tables {
                plan: Arc::clone(plan),
                heaps: Default::default(),
                data: Vec::with_capacity(plan.words),
            })
        });
        let Tables {
            plan: known,
            heaps,
            data,
        } = Arc::get_mut(&mut tables).unwrap();
        if !Arc::ptr_eq(known, plan) {
            known.clone_from(plan);
        }
        *heaps = Default::default();
        if plan.only_tables() && crate::trial::on(crate::trial::TABLES) {
            plan.capture_tables(self, bound, heaps, data)?;
        } else {
            data.clear();
            data.reserve(plan.words);
            let mut live = [None; 2];
            for source in &plan.sources {
                let addr = match *source {
                    Source::Table {
                        slot, ty, offset, ..
                    } => {
                        let heap = u32::from(ty == 3);
                        let i = heap as usize;
                        let h = if let Some(h) = live[i] {
                            h
                        } else {
                            heaps[i] = self.heaps[i];
                            let h = self.live_heap(heaps[i], heap)?;
                            live[i] = Some(h);
                            h
                        };
                        table_address(h.base, h.count, bound.values[slot], offset)?
                    }
                    Source::Raw(slot) => {
                        // The draw resolves the address, which can be null.
                        bound.values[slot]
                    }
                    Source::Buffer(slot) => bound.values[slot],
                    Source::Constants { first, count, .. } => {
                        // DXBC uniforms use four lanes. Padding must not alias the next root parameter.
                        let end = data.len() + count.next_multiple_of(4);
                        data.extend_from_slice(&bound.constants[first..first + count]);
                        data.resize(end, 0);
                        continue;
                    }
                    Source::Direct(i) => {
                        heaps[i] = self.heaps[i];
                        live[i] = Some(self.live_heap(heaps[i], i as u32)?);
                        continue;
                    }
                    Source::Heap(ref access) => {
                        let i = access.kind();
                        heaps[i] = self.heaps[i];
                        if live[i].is_none() {
                            live[i] = Some(self.live_heap(heaps[i], i as u32)?);
                        }
                        continue;
                    }
                    Source::Static(_) => continue,
                };
                data.extend([addr as u32, (addr >> 32) as u32]);
            }
        }
        let cache = &mut self.bound[plan.point as usize].as_mut().unwrap().samples;
        if let Some((i, value)) = single {
            cache.single[i] = Some((value, Arc::clone(&tables)));
        }
        cache.current = Some(Arc::clone(&tables));
        Ok(Some(tables))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::win::d3d12) struct ClearView {
    volume_mip: u32,
    pub(in crate::win::d3d12) desc: [u32; 4],
}

fn check_uav(data: &[u32; 16], resource: u64, serial: u64, levels: u32) -> Result<[u32; 4]> {
    let long = |i: usize| u64::from(data[i]) | u64::from(data[i + 1]) << 32;
    if data[0] != 2 || long(2) != resource || long(14) != serial {
        return Err(format!(
            "D3D12 UAV clear descriptor mismatch: resource={resource:x} serial={serial:x} found={data:x?}"
        ));
    }
    match data[4..10] {
        [format, 8, mip, first, count, _] if mip < levels => Ok([format, 8, first, count]),
        [format, 4, mip, 0, ..] if mip < levels => Ok([format, 4, mip, 1]),
        [format, 5, mip, first, count, 0] if mip < levels => Ok([format, 5, first, count]),
        _ => Err(format!("invalid D3D12 UAV clear view {data:x?}")),
    }
}

impl Roots {
    // The CPU descriptor is complete, and is read while recording. Programs
    // clear with a GPU handle whose heap is not bound.
    pub(in crate::win::d3d12) fn clear_view(
        &self,
        call: &batch_args::UavClear,
        key: surfaces::Reference,
        levels: u32,
    ) -> Result<ClearView> {
        self.cpu_range(0, call.host, 1)?;
        let desc = check_uav(&call.view, key.handle, key.serial, levels)?;
        Ok(ClearView {
            volume_mip: if matches!(desc[1], 5 | 8) {
                call.view[6]
            } else {
                0
            },
            desc,
        })
    }
}

impl ClearView {
    pub(in crate::win::d3d12) fn mip(&self) -> u32 {
        if self.desc[1] == 4 {
            self.desc[2]
        } else {
            self.volume_mip
        }
    }
}

fn read_sample(img: &dyn Guest, addr: u64, ty: u32) -> Result<Sample<'static>> {
    read_typed_sample(img, addr, ty, false)
}

fn read_typed_sample(img: &dyn Guest, addr: u64, ty: u32, uint4: bool) -> Result<Sample<'static>> {
    let data = words::<16>(img, addr)?;
    if uint4 && (ty, data[0], data[4], data[5]) != (0, 1, RGBA32_UINT, 4) {
        return Err("expected D3D12 Texture2D<uint4> SRV".into());
    }
    match (ty, data[0]) {
        (0, 1) | (1, 2) => {
            let handle = u64::from(data[2]) | (u64::from(data[3]) << 32);
            let serial = u64::from(data[14]) | (u64::from(data[15]) << 32);
            let format = data[4];
            if ty == 1 {
                if data[5] == 8 {
                    return Err("unsupported D3D12 Texture3D UAV access".into());
                }
                if matches!(
                    format,
                    R10G10B10A2_UNORM
                        | R11G11B10_FLOAT
                        | RG8_UNORM
                        | RG16_FLOAT
                        | R16_FLOAT
                        | R16_UNORM
                        | RGBA16_UNORM
                        | 61
                ) {
                    return Err(format!("unsupported D3D12 UAV access for format {format}"));
                }
                if handle == 0
                    || serial == 0
                    || !matches!(data[4..8], [RGBA8 | R32_FLOAT | RG32_FLOAT, 4, 0, 0])
                {
                    return Err("invalid D3D12 Texture2D UAV".into());
                }
                return Ok(Sample::Storage {
                    handle,
                    serial,
                    format,
                });
            }
            if data[5] == 1 {
                let first = u64::from(data[8]) | (u64::from(data[9]) << 32);
                let stride = data[11];
                let width = match (format, stride, data[12]) {
                    (39, 0, 1) if first.is_multiple_of(4) => 4,
                    (0, 4..=2048, 0) if stride.is_multiple_of(4) => stride,
                    _ => return Err("invalid D3D12 buffer SRV format or stride".into()),
                };
                if handle == 0 || serial == 0 || data[6] != IDENTITY || data[10] == 0 {
                    return Err("invalid D3D12 buffer SRV".into());
                }
                return Ok(Sample::Raw(RawView::Table {
                    handle,
                    serial,
                    offset: first
                        .checked_mul(u64::from(width))
                        .ok_or("D3D12 SRV offset overflow")?,
                    bytes: data[10]
                        .checked_mul(width)
                        .ok_or("D3D12 SRV range overflow")?,
                    stride,
                }));
            }
            if handle == 0
                || serial == 0
                || !uint4 && !super::super::layout::sampled_view(format)
                || !matches!(
                    data[5..12],
                    [4, _, _, 0, u32::MAX, 0, 0] | [2 | 8, _, _, 0, u32::MAX, 0, _]
                )
                || data[6] >> 12 != 1
                || (0..4).any(|i| (data[6] >> (3 * i)) & 7 > 5)
            {
                return Err(format!("invalid D3D12 texture shader resource {data:x?}"));
            }
            Ok(Sample::Image {
                dimension: data[5],
                handle,
                serial,
                format,
                mapping: data[6],
            })
        }
        (2, 3) => {
            let address = u64::from(data[2]) | (u64::from(data[3]) << 32);
            let size = data[4];
            if address == 0
                || !address.is_multiple_of(256)
                || !(256..=65536).contains(&size)
                || !size.is_multiple_of(256)
                || address.checked_add(u64::from(size)).is_none()
            {
                return Err("invalid D3D12 constant buffer descriptor".into());
            }
            Ok(Sample::Buffer { address, size })
        }
        (3, 4) => {
            let desc = data[1..14].try_into().unwrap();
            sampler(&desc)?;
            Ok(Sample::Sampler(desc))
        }
        _ => Err("D3D12 sampled descriptor type mismatch".into()),
    }
}

fn take_address(words: &mut &[u32]) -> u64 {
    let ([lo, hi], rest) = words.split_first_chunk::<2>().unwrap();
    *words = rest;
    u64::from(*lo) | (u64::from(*hi) << 32)
}

impl Source {
    /// How many words it takes from the captured data.
    fn words(&self) -> usize {
        match self {
            Source::Table { .. } | Source::Buffer(_) | Source::Raw(_) => 2,
            Source::Constants { count, .. } => count.next_multiple_of(4),
            Source::Direct(_) | Source::Heap(_) | Source::Static(_) => 0,
        }
    }

    fn sample<'a>(&self, img: &dyn Guest, data: &mut &'a [u32]) -> Result<Sample<'a>> {
        Ok(match *self {
            Source::Table { ty, .. } => read_sample(img, take_address(data), ty)?,
            Source::Raw(_) => Sample::Raw(RawView::Address(take_address(data))),
            Source::Buffer(_) => Sample::Buffer {
                address: take_address(data),
                size: u32::MAX,
            },
            Source::Constants { count, .. } => {
                let (values, remaining) = data.split_at(count.next_multiple_of(4));
                *data = remaining;
                Sample::Constants(values)
            }
            Source::Static(desc) => Sample::Sampler(desc),
            Source::Direct(_) | Source::Heap(_) => return Err("recursive D3D12 heap index".into()),
        })
    }
}

impl Tables {
    #[cfg(test)]
    fn resolve<'a>(
        &'a self,
        roots: &Roots,
        img: &dyn Guest,
        bind: impl FnMut(usize, Sample<'a>) -> Result<()>,
    ) -> Result<()> {
        self.resolve_uploads(roots, img, &Uploads::default(), bind)
    }

    pub(in crate::win::d3d12) fn resolve_uploads<'a>(
        &'a self,
        roots: &Roots,
        img: &dyn Guest,
        uploads: &Uploads,
        mut bind: impl FnMut(usize, Sample<'a>) -> Result<()>,
    ) -> Result<()> {
        let mut live = [None; 2];
        for (kind, &key) in self.heaps.iter().enumerate() {
            if key.handle != 0 {
                live[kind] = Some(roots.live_heap(key, kind as u32)?);
            }
        }
        // Command lists capture table handles, while descriptors may change before execution.
        let mut data = &*self.data;
        for (i, source) in self.plan.sources.iter().enumerate() {
            let value = match source {
                Source::Heap(access) => access.resolve(self, img, uploads, live[access.kind()])?,
                _ => source.sample(img, &mut data)?,
            };
            bind(i, value)?;
        }
        debug_assert!(data.is_empty());
        Ok(())
    }
}

#[cfg(any(test, feature = "ssbo-dxil"))]
pub(super) mod buffer_uav;
#[cfg(test)]
mod tests;
