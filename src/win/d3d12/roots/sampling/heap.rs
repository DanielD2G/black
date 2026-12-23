use super::*;
use crate::win::d3d12::pipeline::sampling::{constant_data, raw_data};

#[derive(Clone, Copy, PartialEq)]
struct Input {
    index: usize,
    start: usize,
}

impl Input {
    fn read<'a>(self, tables: &'a Tables, img: &dyn Guest) -> Result<Sample<'a>> {
        tables.plan.sources[self.index].sample(img, &mut &tables.data[self.start..])
    }
}

#[derive(PartialEq)]
pub(super) struct Access {
    ty: u32,
    storage_buffer: bool,
    structured: bool,
    uint4: bool,
    volume: bool,
    raw: Input,
    binding: d3d11::Binding,
    constant: Input,
    word: u32,
    offset: u32,
}

impl InputSignature {
    pub(in crate::win::d3d12) fn heap_sampling(
        &self,
        bindings: &[d3d11::Binding],
        registers: &d3d11::Registers12,
    ) -> Result<SamplingPlan> {
        self.mapped_sampling(BindPoint::Draw, bindings, registers)
    }

    pub(in crate::win::d3d12) fn dispatch_sampling(
        &self,
        bindings: &[d3d11::Binding],
        registers: &d3d11::Registers12,
    ) -> Result<SamplingPlan> {
        if registers.slots.is_empty() && registers.heaps.is_empty() {
            if bindings.iter().any(|b| b.layers == d3d11::Binding::RAW) {
                return self.plan_sources(
                    BindPoint::Dispatch,
                    bindings
                        .iter()
                        .map(|b| self.mapped_source(b.number, 0, BindPoint::Dispatch, Some(b))),
                );
            }
            return self.compute_sampling(bindings.iter().map(|b| b.number));
        }
        self.mapped_sampling(BindPoint::Dispatch, bindings, registers)
    }

    fn mapped_sampling(
        &self,
        point: BindPoint,
        bindings: &[d3d11::Binding],
        registers: &d3d11::Registers12,
    ) -> Result<SamplingPlan> {
        if bindings.len() != registers.slots.len() || bindings.len() > 64 {
            return Err("invalid D3D12 heap register map".into());
        }
        let flags = self.0.words[5];
        let mut sources = Vec::with_capacity(bindings.len());
        let mut inputs = Vec::with_capacity(bindings.len());
        let mut words = 0;
        for (index, (b, &(number, space))) in bindings.iter().zip(&registers.slots).enumerate() {
            inputs.push(Input {
                index,
                start: words,
            });
            if bindings[..index]
                .iter()
                .any(|other| other.number == b.number)
            {
                return Err("duplicate D3D12 physical binding".into());
            }
            if registers.heaps.iter().any(|link| link.number == b.number) {
                sources.push(None);
                continue;
            }
            let source = self.mapped_source(number, space, point, Some(b))?;
            words += match source {
                Source::Constants { count, .. } => count.next_multiple_of(4),
                Source::Static(_) => 0,
                _ => 2,
            };
            sources.push(Some(source));
        }
        let input = |number| {
            bindings
                .iter()
                .position(|b| b.number == number)
                .ok_or("missing D3D12 heap binding")
        };
        let direct_buffers = point == BindPoint::Dispatch
            && bindings
                .iter()
                .any(|b| b.number >= STAGE_SLOTS && b.layers == d3d11::Binding::RAW);
        for link in &registers.heaps {
            let stage = if point == BindPoint::Draw && link.number >= STAGE_SLOTS {
                STAGE_SLOTS
            } else {
                0
            };
            let index = input(link.number)?;
            let raw = input(link.raw)?;
            let constant = input(link.constant)?;
            let ty = match link.number.checked_sub(stage) {
                Some(..SAMPLER_BASE) => 0,
                Some(SAMPLER_BASE..BUFFER_BASE) => 3,
                Some(n)
                    if point == BindPoint::Dispatch
                        && (STAGE_SLOTS..STAGE_SLOTS + 8).contains(&n) =>
                {
                    1
                }
                _ => return Err("unsupported D3D12 direct heap binding".into()),
            };
            let kind = usize::from(ty == 3);
            if !(stage + BUFFER_BASE..stage + BUFFER_BASE + 14).contains(&link.constant)
                || !(stage..stage + SAMPLER_BASE).contains(&link.raw)
                || flags & (0x400 << kind) == 0
                || point == BindPoint::Draw && flags & (if stage == 0 { 2 } else { 32 }) != 0
                || point == BindPoint::Dispatch
                    && ty == 0
                    && bindings[index].layers != 1
                    && bindings[index].layers != u32::MAX - 1
                    && !(bindings[index].layers == d3d11::Binding::RAW
                        && (1..=512).contains(&bindings[index].vectors))
                || sources[index].is_some()
                || !matches!(
                    sources[raw],
                    Some(Source::Raw(_) | Source::Table { ty: 0, .. })
                )
                || !matches!(
                    sources[constant],
                    Some(
                        Source::Constants { .. } | Source::Buffer(_) | Source::Table { ty: 2, .. }
                    )
                )
                || bindings[raw].layers != d3d11::Binding::RAW
                || bindings[raw].vectors != 0
                || link.word / 4 >= bindings[constant].vectors
                || !link.offset.is_multiple_of(4)
                || matches!(sources[constant], Some(Source::Constants {count, ..}) if link.word as usize >= count)
            {
                return Err("unsupported D3D12 heap index inputs or root flags".into());
            }
            sources[index] = Some(Source::Heap(Box::new(Access {
                ty,
                volume: point == BindPoint::Dispatch
                    && ty == 0
                    && bindings[index].layers == u32::MAX - 1,
                storage_buffer: direct_buffers && matches!(ty, 0 | 1)
                    || ty == 1
                        && matches!(
                            bindings[index].layers,
                            d3d11::Binding::FLOAT_BUFFER | d3d11::Binding::SCATTER
                        ),
                structured: ty == 0 && bindings[index].layers == d3d11::Binding::RAW,
                uint4: point == BindPoint::Draw
                    && ty == 0
                    && bindings[index].layers == 1
                    && bindings[index].vectors == d3d11::Binding::UINT4_LANES,
                raw: inputs[raw],
                binding: bindings[raw],
                constant: inputs[constant],
                word: link.word,
                offset: link.offset,
            })));
        }
        self.plan_sources(
            point,
            sources
                .into_iter()
                .map(|s| s.ok_or_else(|| "missing D3D12 heap source".into())),
        )
    }
}

impl Access {
    pub(super) fn kind(&self) -> usize {
        usize::from(self.ty == 3)
    }

    pub(super) fn resolve(
        &self,
        tables: &Tables,
        img: &dyn Guest,
        uploads: &Uploads,
        heap: Option<ShaderHeap>,
    ) -> Result<Sample<'static>> {
        let heap = heap.ok_or("missing D3D12 direct heap")?;
        let base = match self.constant.read(tables, img)? {
            Sample::Constants(data) => data[self.word as usize],
            Sample::Buffer { address, size } => {
                let len = (self.word + 1)
                    .checked_mul(4)
                    .ok_or("invalid D3D12 heap constant")?;
                let bytes = constant_data(img, uploads, address, size, len)?;
                u32::from_le_bytes(*bytes.last_chunk().unwrap())
            }
            _ => return Err("invalid D3D12 heap constant source".into()),
        };
        let Sample::Raw(view) = self.raw.read(tables, img)? else {
            return Err("invalid D3D12 direct heap index buffer".into());
        };
        let data = raw_data(img, uploads, view, &self.binding)?;
        let offset = base
            .checked_add(self.offset)
            .filter(|v| v.is_multiple_of(4))
            .ok_or("invalid D3D12 heap index offset")? as usize;
        let bytes = data
            .get(offset..offset + 4)
            .ok_or("D3D12 heap index outside RAW view")?;
        let index = u32::from_le_bytes(bytes.try_into().unwrap());
        if index >= heap.count {
            return Err("D3D12 direct descriptor index out of range".into());
        }
        let address = heap
            .base
            .checked_add(STRIDE * u64::from(index))
            .ok_or("D3D12 heap address overflow")?;
        if self.storage_buffer {
            return Ok(Sample::StorageBuffer(address));
        }
        let sample = read_typed_sample(img, address, self.ty, self.uint4)?;
        if self.volume {
            return match sample {
                Sample::Image {
                    dimension: 8,
                    format: RG32_FLOAT,
                    ..
                } => Ok(sample),
                _ => Err("expected D3D12 direct RG32 volume".into()),
            };
        }
        if self.structured {
            return match sample {
                Sample::Raw(RawView::Table {
                    stride: 4..=2048, ..
                }) => Ok(sample),
                _ => Err("expected D3D12 direct structured buffer SRV".into()),
            };
        }
        match sample {
            Sample::Image { dimension: 4, .. } | Sample::Sampler(_) | Sample::Storage { .. } => {
                Ok(sample)
            }
            _ => Err("unsupported D3D12 direct descriptor type".into()),
        }
    }
}
