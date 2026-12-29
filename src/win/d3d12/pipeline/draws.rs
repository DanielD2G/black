use super::*;

pub(super) enum Draws {
    Direct(Args),
    Device { indexed: bool },
    Indirect(Box<Batch>),
}

pub(super) struct Batch {
    args: memory::UploadSlice,
    count: Option<memory::UploadSlice>,
    stride: usize,
    max: u32,
    indexed: bool,
}

impl Draws {
    pub(super) fn indirect(g: &Graphics, call: &indirect::Call) -> CallResult<Option<Self>> {
        let signature = g
            .signatures
            .get(&call.signature)
            .ok_or("invalid D3D12 command signature")?;
        let indexed = match signature.action {
            indirect::Action::Draw => false,
            indirect::Action::DrawIndexed => true,
            _ => return Err(CallError::Failure(signature.unsupported())),
        };
        let max = call.max;
        if max == 0 {
            return Ok(None);
        }
        let stride = signature.stride;
        let size = u64::from(stride) * u64::from(max - 1) + if indexed { 20 } else { 16 };
        let args = g.memory.upload_slice(call.args.0, call.args.1, size)?;
        let count = if call.count.0 == 0 {
            None
        } else {
            Some(g.memory.upload_slice(call.count.0, call.count.1, 4)?)
        };
        Ok(Some(Self::Indirect(Box::new(Batch {
            args,
            count,
            stride: stride as usize,
            max,
            indexed,
        }))))
    }

    pub(super) fn index_span(&self, state: &State) -> CallResult<Option<memory::Span>> {
        match self {
            Self::Direct(args) => {
                args.validate(state)?;
                Ok(args.indexed.then(|| args.span(state.index)))
            }
            Self::Device { indexed: true } => {
                if state.index_count == 0 {
                    return Err("D3D12 indirect indexed draw requires an index view".into());
                }
                Ok(Some(Self::index_view(state)))
            }
            Self::Indirect(batch) if batch.indexed => {
                if state.index_count == 0 {
                    return Err("D3D12 indirect indexed draw requires an index view".into());
                }
                if state.index.id == LOCAL {
                    return Err(CallError::Failure(
                        "D3D12 indirect indexed draw requires an upload index view".into(),
                    ));
                }
                Ok(Some(Self::index_view(state)))
            }
            _ => Ok(None),
        }
    }

    pub(super) fn index_view(state: &State) -> memory::Span {
        memory::Span {
            start: state.index.offset,
            count: state.index_count,
            width: if state.index.format == 57 { 2 } else { 4 },
        }
    }

    #[inline]
    pub(super) fn visit(
        &self,
        state: &State,
        memory: &memory::Memory,
        img: &dyn Guest,
        mut issue: impl FnMut(&Args) -> Result<()>,
    ) -> Result<()> {
        match self {
            Self::Direct(args) => issue(args),
            // Bind the pipeline and IA once. The device supplies all per-draw fields.
            Self::Device { indexed } => issue(&Args {
                indexed: *indexed,
                count: 0,
                instances: 1,
                first: 0,
                base: 0,
                instance_start: 0,
            }),
            Self::Indirect(batch) => batch.visit(state, memory, img, &mut issue),
        }
    }
}

impl Batch {
    fn visit(
        &self,
        state: &State,
        memory: &memory::Memory,
        img: &dyn Guest,
        issue: &mut impl FnMut(&Args) -> Result<()>,
    ) -> Result<()> {
        // Upload contents can change between Close and ExecuteCommandLists.
        let n = match &self.count {
            Some(view) => self.max.min(u32::from_le_bytes(
                view.read(memory, img)?.try_into().unwrap(),
            )),
            None => self.max,
        };
        let bytes = self.args.read(memory, img)?;
        let mut work = 0u64;
        for row in bytes.chunks(self.stride).take(n as usize) {
            let args = Args::read_indirect(row, self.indexed)?;
            if args.count == 0 || args.instances == 0 {
                continue;
            }
            args.validate(state)?;
            work += u64::from(args.count) * u64::from(args.instances);
            if work > 1 << 26 {
                return Err("D3D12 indirect draw batch exceeds execution limits".into());
            }
            issue(&args)?;
        }
        Ok(())
    }
}

impl Args {
    fn read_indirect(row: &[u8], indexed: bool) -> Result<Self> {
        let words = row.as_chunks::<4>().0;
        if words.len() < 4 + usize::from(indexed) {
            return Err("truncated D3D12 indirect draw".into());
        }
        let field = |i: usize| u32::from_le_bytes(words[i]);
        Ok(Self {
            count: field(0),
            instances: field(1),
            first: field(2),
            indexed,
            base: if indexed { field(3) as i32 } else { 0 },
            instance_start: field(3 + usize::from(indexed)),
        })
    }

    pub(super) fn validate(&self, state: &State) -> CallResult<()> {
        if u64::from(self.count) * u64::from(self.instances) > 1 << 26 {
            return Err(CallError::Failure(
                "D3D12 draw exceeds execution limits".into(),
            ));
        }
        if self
            .instance_start
            .checked_add(self.instances - 1)
            .is_none()
        {
            return Err("D3D12 draw exceeds execution limits".into());
        }
        if self.indexed
            && (self.first > state.index_count || self.count > state.index_count - self.first)
        {
            return Err("D3D12 index buffer view out of range".into());
        }
        Ok(())
    }
}

#[test]
fn indirect_records_distinguish_signed_base_from_instance_start() {
    let row = [6u32, 2, 1, (-3i32) as u32, 7, 99].map(u32::to_le_bytes);
    let data = row.as_flattened();
    let indexed = Args::read_indirect(data, true).unwrap();
    assert_eq!((indexed.base, indexed.instance_start), (-3, 7));
    let direct = Args::read_indirect(data, false).unwrap();
    assert_eq!((direct.base, direct.instance_start), (0, (-3i32) as u32));
    assert!(Args::read_indirect(&data[..16], true).is_err());
    assert!(Args::read_indirect(&data[..15], false).is_err());
}

unsafe extern "C" {
    fn black_indirect_layout12(
        raw: *mut c_void,
        attributes: *const Attribute,
        count: u32,
        instance_id: i32,
    ) -> u32;
}

impl Pipeline {
    pub(in crate::win::d3d12) fn gpu_indirect_plan(
        &mut self,
        raw: *mut c_void,
        roots: &mut roots::Roots,
        memory: &mut memory::Memory,
        action: indirect::Action,
    ) -> CallResult<Option<indirect::GpuBatch>> {
        use indirect::{Action, GpuBatch};
        if action == Action::Dispatch {
            let Some(Pso::Compute(kernel)) = &self.state.program else {
                return Err("missing D3D12 compute pipeline".into());
            };
            let shader = &kernel.shader;
            // Software kernels whose bounds depend on group counts still
            // require the full D3D12 expansion and validation path.
            if shader.partition
                || shader.window.is_some()
                || shader.sum_pitch.is_some()
                || shader.linear.is_some()
                || shader.scatter.is_some()
            {
                return Ok(None);
            }
            // Dispatch creates the descriptor snapshot. The indirect pass
            // checks actual dimensions against the same invocation budget.
            let Some(dispatch) = self.dispatch(roots, [1; 3])? else {
                return Ok(None);
            };
            let bound = (1 << 26) / shader.threads.iter().product::<u32>();
            return Ok(Some(GpuBatch {
                command: Command::Dispatch(dispatch),
                layout: 1,
                bound,
                primary: false,
            }));
        }
        let program = self
            .state
            .graphics()
            .ok_or("missing D3D12 graphics pipeline")?;
        let vs = &program.shaders;
        if vs.vertex_id_streams.is_some() {
            return Ok(None);
        }
        // A shader reading the instance ID must not see the firstInstance
        // offset used to fetch instance data.
        let layout = unsafe {
            black_indirect_layout12(
                raw,
                vs.attributes.as_ptr(),
                vs.attributes.len() as u32,
                i32::from(vs.instance_id),
            )
        };
        if layout == 0 {
            return Ok(None);
        }
        let indexed = action == Action::DrawIndexed;
        let bound = if indexed {
            self.state.index_count
        } else {
            u32::MAX
        };
        let primary = matches!(self.state.target, Some(Output::Primary(_)));
        Ok(self
            .draw(roots, memory, Draws::Device { indexed })?
            .map(|command| GpuBatch {
                command,
                layout,
                bound,
                primary,
            }))
    }
}
