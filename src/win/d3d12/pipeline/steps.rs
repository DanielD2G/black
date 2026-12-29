//! A closed list on its way to the device. Threads without it do what depends
//! only on the list, see `convert`. The rest takes a small part of the time.
use super::*;

/// What is left to do of a list, in order.
pub(in crate::win::d3d12) struct Steps(Vec<Step>);

enum Step {
    /// The following draws use this state, with the targets that are bound then.
    State(Arc<State>),
    Draw(Option<Arc<roots::Tables>>, Args),
    Dispatch(Dispatch),
    /// The packet at this place, which uses these bindings and the state.
    Bound(Box<roots::Bindings>, usize),
    /// The packet at this place needs the device.
    Packet(usize),
}

/// The steps so far, and the last state among them.
struct Progress {
    list: Vec<Step>,
    state: *const State,
}

impl Progress {
    fn select(&mut self, state: &Arc<State>) {
        if self.state != Arc::as_ptr(state) {
            // The steps keep it, so nothing else can take its address.
            self.state = Arc::as_ptr(state);
            self.list.push(Step::State(Arc::clone(state)));
        }
    }
}

impl Graphics {
    /// Turns a recording into steps. An error means that the device has to go
    /// through all packets and report it.
    pub(in crate::win::d3d12) fn convert(
        &mut self,
        source: &convert::Source,
    ) -> Result<(Steps, Vec<Range<u64>>)> {
        self.lists.get_mut(&self.current).unwrap().kind = source.kind;
        self.pipeline.reset(&self.roots, source.pso)?;
        self.roots.reset();
        self.recording = true;
        let mut steps = Progress {
            list: Vec::with_capacity(source.packets.len() / 4),
            state: std::ptr::null(),
        };
        let result = (source.packets.iter().enumerate())
            .try_for_each(|(at, packet)| self.convert_packet(at, packet, &mut steps));
        // The steps alone keep the states now, so the targets can go in there.
        self.pipeline.state = Arc::default();
        self.pipeline.bound = BoundOutputs::default();
        let ranges = self.pipeline.take_ranges();
        result.map(|()| (Steps(steps.list), ranges))
    }

    fn convert_packet(&mut self, at: usize, packet: &Packet, steps: &mut Progress) -> Result<()> {
        use Method::SetGraphicsRootDescriptorTable as Table;
        match packet {
            Packet::Heaps(handles, count) => self.roots.bind_heaps(&handles[..*count])?,
            &Packet::Vertex(slot, va, [size, stride]) => {
                self.vertex_view(slot, va, size, stride)?;
            }
            // Conversion is speculative. If a later part fails, replay validates
            // the entire call before changing any bindings on the device.
            Packet::Vertices(first, n, views) => {
                self.vertex_views(*first as usize, &views[..(*n as usize).min(2)])?
            }
            Packet::Constants(compute, slot, start, n, values) => {
                self.roots
                    .constants(*compute, *slot, *start, &values[..(*n as usize).min(8)])?
            }
            &Packet::Index(va, [size, format]) => self.index_view(va, size, format)?,
            &Packet::Root(method, args) => self.bind_root(None, args, method)?,
            &Packet::State(method, value) => self.set_state(method, value)?,
            &Packet::Scissor(rect) => self.scissor(rect)?,
            &Packet::Viewport(viewport) => self.viewport(viewport)?,
            &Packet::Blend(factor) => self.set_blend(factor),
            &Packet::Draw([count, instances, first], indexed, base, instance_start) => {
                let args = Args {
                    count,
                    instances,
                    first,
                    indexed,
                    base,
                    instance_start,
                };
                self.convert_draw(args, steps)?;
            }
            Packet::Instances(run) => {
                let batch::Geometry([count, instances, first], indexed, base) = run.geometry;
                let args = Args {
                    count,
                    instances,
                    first,
                    indexed,
                    base,
                    instance_start: 0,
                };
                for &index in &run.indices {
                    let handle = run.handles[usize::from(index)];
                    self.bind_root(None, [run.slot, handle, 0], Table)?;
                    self.convert_draw(args, steps)?;
                }
            }
            &Packet::Dispatch(groups) => {
                if self.lists[&self.current].kind == 3 {
                    return Err("D3D12 dispatch on copy list".into());
                }
                if let Some(dispatch) = self.pipeline.dispatch(&mut self.roots, groups)? {
                    steps.list.push(Step::Dispatch(dispatch));
                }
            }
            Packet::Indirect(call) if call.max == 0 => {}
            Packet::Indirect(call) => {
                let index = &self.roots.index;
                let signature = (index.as_ref())
                    .and_then(|shared| shared.index.signature(call.signature))
                    .ok_or("invalid D3D12 command signature")?;
                steps.select(&self.pipeline.state);
                let bindings = Box::new(self.roots.snapshot());
                steps.list.push(Step::Bound(bindings, at));
                self.after_indirect(&signature)?;
            }
            Packet::Copy(_, _, Some([_, _, 0])) => {}
            Packet::Outputs(_)
            | Packet::Depth(_)
            | Packet::Clear(_)
            | Packet::ClearUav(_)
            | Packet::Copy(..)
            | Packet::Immediate(_)
            | Packet::Texture(_)
            | Packet::WholeResolve(..)
            | Packet::Resolve(_)
            | Packet::Discard(..)
            | Packet::Query(_)
            | Packet::Barrier(..) => steps.list.push(Step::Packet(at)),
        }
        Ok(())
    }

    fn convert_draw(&mut self, args: Args, steps: &mut Progress) -> Result<()> {
        let state = Arc::clone(&self.pipeline.state);
        let fresh = steps.state != Arc::as_ptr(&state);
        let draws = Draws::Direct(args);
        let tables = (self.pipeline).check_draw(&mut self.roots, None, &state, fresh, &draws)?;
        if let Some(tables) = tables {
            steps.select(&state);
            steps.list.push(Step::Draw(tables, args));
        }
        Ok(())
    }

    /// Records the commands of a list that went through `convert`.
    pub(in crate::win::d3d12) fn follow(
        &mut self,
        Steps(steps): Steps,
        packets: &mut [Packet],
    ) -> Result<()> {
        // The last state whose targets fit its pipeline. Its commands keep it.
        let mut checked = std::ptr::null();
        for step in steps {
            let result = match step {
                Step::State(state) => {
                    self.continue_with(state);
                    Ok(())
                }
                Step::Draw(tables, args) => self.follow_draw(tables, args, &mut checked),
                Step::Dispatch(dispatch) => self.keep_dispatch(dispatch),
                Step::Bound(mut bindings, at) => {
                    self.roots.swap_bindings(&mut bindings);
                    if let Err(cause) = self.apply(std::mem::take(&mut packets[at])) {
                        self.packet_error(cause)?;
                        // Later steps assume the signature cleared its bindings.
                        // A refused call leaves them in place.
                        return self.replay(
                            self.current,
                            packets[at + 1..].iter_mut().map(std::mem::take),
                        );
                    }
                    Ok(())
                }
                Step::Packet(at) => self.apply(std::mem::take(&mut packets[at])),
            };
            if let Err(cause) = result {
                self.packet_error(cause)?;
            }
        }
        Ok(())
    }

    fn continue_with(&mut self, mut state: Arc<State>) {
        let bound = &self.pipeline.state;
        let next = Arc::make_mut(&mut state);
        if matches!((&bound.program, &next.program),
            (Some(Pso::Graphics(a)), Some(Pso::Graphics(b))) if Arc::ptr_eq(a,b))
        {
            next.target = bound.target;
            next.extras.copy(&bound.extras);
            next.depth = bound.depth;
        } else {
            next.project(&self.pipeline.bound);
        }
        self.pipeline.state = state;
    }

    fn follow_draw(
        &mut self,
        tables: Option<Arc<roots::Tables>>,
        args: Args,
        checked: &mut *const State,
    ) -> CallResult<()> {
        let state = Arc::clone(&self.pipeline.state);
        if *checked != Arc::as_ptr(&state) {
            self.check_attachments()?;
        }
        self.record(state.draw(tables, Draws::Direct(args)))?;
        *checked = Arc::as_ptr(&state);
        Ok(())
    }
}
