use super::*;

impl Pipeline {
    pub(in crate::win::d3d12) fn clear_state(
        &mut self,
        roots: &roots::Roots,
        pso: u64,
    ) -> Result<()> {
        // Unlike Reset, ClearState preserves the ranges needed by earlier draws.
        self.state = Arc::new(State {
            program: (pso != 0).then(|| roots.pipeline(pso)).transpose()?,
            ..State::default()
        });
        self.bound = BoundOutputs::default();
        Ok(())
    }
}

impl State {
    fn bind_vertex(
        &mut self,
        slot: usize,
        (stream, limit, binding): (Stream, u32, memory::Reference),
    ) {
        self.streams[slot] = stream;
        self.limits[slot] = limit;
        self.local[slot] = binding;
        self.local_slots =
            (self.local_slots & !(1 << slot)) | (u32::from(stream.id == LOCAL) << slot);
    }
}

impl Graphics {
    pub(in crate::win::d3d12) fn vertex_view(
        &mut self,
        slot: usize,
        va: u64,
        size: u32,
        stride: u32,
    ) -> Result<()> {
        let view = self.vertex_input(va, size, stride)?;
        self.pipeline.change().bind_vertex(slot, view);
        Ok(())
    }

    pub(in crate::win::d3d12) fn vertex_views(
        &mut self,
        first: usize,
        views: &[[u32; 4]],
    ) -> Result<()> {
        if views.len() > 1
            && let Some((base, id, binding)) = self.common_vertex_buffer(views)
        {
            let state = self.pipeline.change();
            for (i, &[lo, hi, size, stride]) in views.iter().enumerate() {
                let offset = ((u64::from(lo) | u64::from(hi) << 32) - base) as u32;
                state.bind_vertex(
                    first + i,
                    (Stream { id, offset, stride }, offset + size, binding),
                );
            }
            return Ok(());
        }
        let mut inputs = [Default::default(); STREAMS];
        for (out, &[lo, hi, size, stride]) in inputs.iter_mut().zip(views) {
            *out = self.vertex_input(u64::from(lo) | u64::from(hi) << 32, size, stride)?;
        }
        let state = self.pipeline.change();
        for (i, &view) in inputs[..views.len()].iter().enumerate() {
            state.bind_vertex(first + i, view);
        }
        Ok(())
    }

    fn common_vertex_buffer(&self, views: &[[u32; 4]]) -> Option<(u64, u32, memory::Reference)> {
        let shared = self.roots.index.as_ref()?;
        let (mut start, mut end) = (u64::MAX, 0);
        for &[lo, hi, size, stride] in views {
            let va = u64::from(lo) | u64::from(hi) << 32;
            if va == 0 || size == 0 || stride > 2048 {
                return None;
            }
            start = start.min(va);
            end = end.max(va.checked_add(size.into())?);
        }
        self.memory
            .inputs
            .common_input(&shared.index.buffers, start, end, LOCAL)
    }

    fn vertex_input(
        &self,
        va: u64,
        size: u32,
        stride: u32,
    ) -> Result<(Stream, u32, memory::Reference)> {
        // A view without an address or bytes binds nothing.
        let (stream, limit, binding) = if va == 0 || size == 0 {
            (Stream::default(), 0, memory::Reference::default())
        } else {
            let invalid = || {
                format!(
                    "Invalid D3D12 vertex buffer view: address={va:#x} size={size} stride={stride}"
                )
            };
            // With no stride every vertex reads the same element.
            if stride > 2048 {
                return Err(invalid());
            }
            // Only the elements need alignment: a half-float one takes two bytes. A view may
            // end past its buffer, where reads return zero.
            let whole = self.input(va, size, 1);
            let size = match whole {
                Some(_) => size,
                None => self.input_room(va).ok_or_else(invalid)?.min(size),
            };
            let (id, offset, binding) = whole
                .or_else(|| self.input(va, size, 1))
                .ok_or_else(invalid)?;
            (Stream { id, offset, stride }, offset + size, binding)
        };
        Ok((stream, limit, binding))
    }

    pub(in crate::win::d3d12) fn index_view(
        &mut self,
        va: u64,
        size: u32,
        format: u32,
    ) -> Result<()> {
        let (index, count, binding) = if va == 0 && size == 0 {
            (Index::default(), 0, memory::Reference::default())
        } else {
            let width = match format {
                57 => 2,
                42 => 4,
                _ => return Err("D3D12 index format".into()),
            };
            if !size.is_multiple_of(width) {
                return Err("Invalid D3D12 index buffer view".into());
            }
            let (id, offset, binding) = self
                .input(va, size, width)
                .ok_or("Invalid D3D12 index buffer view")?;
            (
                Index {
                    id,
                    offset,
                    format,
                    base: 0,
                },
                size / width,
                binding,
            )
        };
        let state = self.pipeline.change();
        state.index = index;
        state.index_count = count;
        state.local[STREAMS] = binding;

        Ok(())
    }
    pub(in crate::win::d3d12) fn check_attachments(&mut self) -> Result<()> {
        let state = &self.pipeline.state;
        let program = state.graphics();
        let first = match state.target {
            Some(Output::Primary(resource)) if self.is(Target, resource) => {
                Some((self.swap.format(), 1))
            }
            Some(Output::Surface(_, format, samples, _)) => Some((format, samples)),
            None => None,
            _ => return Err("D3D12 draw requires the active render target view".into()),
        };
        let samples = first
            .map(|(_, samples)| samples)
            .or_else(|| Some(self.surfaces.get(&state.other_color()?.handle)?.desc[9]))
            .or(state.depth.map(|view| view.samples));
        // Direct3D 12 drops the draws that have no pipeline.
        let Some(p) = program else {
            return Ok(());
        };
        if samples.is_some_and(|n| n != p.samples) {
            return Err("D3D12 pipeline and render target sample counts differ".into());
        }
        // What the pipeline declares and nothing binds is left out of the draw.
        let mut bound = first
            .map(|(format, _)| (0, format))
            .into_iter()
            .chain((1..).zip(state.extras.iter().map(|e| e.1)))
            .filter(|&(_, format)| format != 0);
        if let Some((i, format)) = bound.find(|&(i, format)| p.color_format(i) != format) {
            return Err(format!(
                "D3D12 pipeline and render target formats differ: target {i} pipeline {} view {format}",
                p.color_format(i)
            ));
        }
        if let Some(view) = state.depth
            && p.depth_format != view.format
        {
            return Err(format!(
                "D3D12 pipeline and depth view formats differ: pipeline {} view {}",
                p.depth_format, view.format
            ));
        }
        Ok(())
    }
}

impl Pipeline {
    pub(in crate::win::d3d12) fn snapshot(&self) -> (Recording, bool) {
        (
            Recording {
                // Keep range tracking on the original list independent of replay.
                bound: self.bound,
                state: Arc::new((*self.state).clone()),
                ranges: Vec::new(),
            },
            matches!(self.bound.target, Some(Output::Primary(_))),
        )
    }
    pub(in crate::win::d3d12) fn indirect_draw(
        &mut self,
        roots: &mut roots::Roots,
        memory: &mut memory::Memory,
        indexed: bool,
        fields: &[u32],
    ) -> CallResult<Option<Command>> {
        self.draw(
            roots,
            memory,
            Draws::Direct(Args {
                count: fields[0],
                instances: fields[1],
                first: fields[2],
                indexed,
                base: if indexed { fields[3] as i32 } else { 0 },
                instance_start: fields[3 + usize::from(indexed)],
            }),
        )
    }
}

impl Recording {
    pub(in crate::win::d3d12) fn replay(&self) -> Self {
        Self {
            bound: self.bound,
            state: Arc::new((*self.state).clone()),
            ranges: Vec::new(),
        }
    }
}
