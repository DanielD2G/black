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
        Ok(())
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
        let (stream, limit, binding) = if va == 0 && size == 0 {
            (Stream::default(), 0, memory::Reference::default())
        } else {
            let invalid =
                || format!("Invalid D3D12 vertex buffer view: address={va:#x} size={size} stride={stride}");
            if size == 0 || !(4..=2048).contains(&stride) || !stride.is_multiple_of(4) {
                return Err(invalid());
            }
            // Only the elements need alignment: a half-float one takes two bytes.
            let (id, offset, binding) = self.input(va, size, 1).ok_or_else(invalid)?;
            (Stream { id, offset, stride }, offset + size, binding)
        };
        let state = Arc::make_mut(&mut self.pipeline.state);
        state.streams[slot] = stream;
        state.limits[slot] = limit;
        state.local[slot] = binding;
        state.local_slots =
            (state.local_slots & !(1 << slot)) | (u32::from(stream.id == LOCAL) << slot);

        Ok(())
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
        let state = Arc::make_mut(&mut self.pipeline.state);
        state.index = index;
        state.index_count = count;
        state.local[STREAMS] = binding;

        Ok(())
    }
    pub(in crate::win::d3d12) fn check_attachments(&mut self) -> Result<()> {
        let state = self.pipeline.effective();
        let (format, samples) = match state.target {
            Some(Output::Primary(resource)) if self.is(Target, resource) => (self.swap.format(), 1),
            Some(Output::Surface(_, format, samples, _)) => (format, samples),
            None => {
                let samples = state
                    .depth
                    .map(|view| view.samples)
                    .or_else(|| {
                        state
                            .graphics()
                            .filter(|p| p.native.is_some() && p.format == 0 && p.depth_format == 0)
                            .map(|p| p.samples)
                    })
                    .ok_or("missing D3D12 attachment")?;
                (0, samples)
            }
            _ => return Err("D3D12 draw requires the active render target view".into()),
        };
        if let Some(p) = state.graphics() {
            if p.samples != samples {
                return Err("D3D12 pipeline and render target sample counts differ".into());
            }
            let mrt = p.raster.mrt;
            if p.format != format
                || state
                    .extras
                    .iter()
                    .map(|&(_, format)| format)
                    .ne(mrt.formats.iter().take(mrt.count as usize).skip(1).copied())
            {
                return Err(format!(
                    "D3D12 pipeline and render target formats differ: pipeline {:?} targets {format} {:?}",
                    &mrt.formats[..mrt.count as usize],
                    state.extras.iter().map(|e| e.1).collect::<Vec<_>>()
                ));
            }
            let depth = state.depth.map_or(0, |view| view.format);
            if p.depth_format != depth {
                return Err(format!(
                    "D3D12 pipeline and depth view formats differ: pipeline {} view {depth}",
                    p.depth_format
                ));
            }
        }

        Ok(())
    }
}

impl Pipeline {
    pub(in crate::win::d3d12) fn snapshot(&self) -> (Recording, bool) {
        (
            Recording {
                // Keep range tracking on the original list independent of replay.
                state: Arc::new((*self.state).clone()),
                ranges: Vec::new(),
            },
            matches!(self.state.target, Some(Output::Primary(_))),
        )
    }
    pub(in crate::win::d3d12) fn indirect_draw(
        &mut self,
        roots: &mut roots::Roots,
        memory: &mut memory::Memory,
        indexed: bool,
        fields: &[u32],
    ) -> Result<Option<Command>> {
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
            state: Arc::new((*self.state).clone()),
            ranges: Vec::new(),
        }
    }
}
