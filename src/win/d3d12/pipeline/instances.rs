use super::*;

mod shader;
const TABLES: usize = 4;
// Vulkan guarantees at least 16 KiB of uniform data. Four byte selectors
// fit per uint and sixteen per std140 row.
pub(in crate::win::d3d12) const BATCH: usize = 16384;
const MIN_RUN: usize = 16;

pub(super) struct Block {
    count: usize,
    indices: Vec<u8>,
    tables: [Arc<roots::Tables>; TABLES],
}

impl Graphics {
    // Validate the IA, pipeline and attachments once and hold the actual
    // table references. Descriptor contents and uploads remain live until
    // submission, as required for volatile root signature ranges.
    pub(in crate::win::d3d12) fn record_instances(&mut self, run: batch::Run) -> CallResult<()> {
        use Method::SetGraphicsRootDescriptorTable as Table;
        let batch::Geometry(args, indexed, base) = run.geometry;
        let bind =
            |gpu: &mut Self, i: usize| gpu.bind_root(None, [run.slot, run.handles[i], 0], Table);
        bind(self, 0)?;
        let start = self.commands.len();
        self.direct_draw(args, indexed, base, 0)?;
        #[cfg(feature = "lab")]
        let local = self.swap.remote.is_none();
        #[cfg(not(feature = "lab"))]
        let local = true;
        if local
            && run.indices.len() >= MIN_RUN
            && let Some(Command::Draw(call)) = self.commands.get(start)
            && let Some(first) = call.tables.as_ref()
            && call.supports_instances()
        {
            let state = Arc::clone(&call.state);
            let program = state.graphics().unwrap();
            let mut tables: [_; TABLES] = std::array::from_fn(|_| Arc::clone(first));
            for (i, slot) in tables.iter_mut().enumerate().take(run.used).skip(1) {
                bind(self, i)?;
                *slot = self
                    .roots
                    .tables(&program.plan)?
                    .ok_or("missing root table")?;
            }
            let count = run.indices.len();
            bind(self, run.indices[count - 1] as usize)?;
            // Normalize by GPU descriptor address. Different first instances
            // can then use the same immutable descriptor set and offsets.
            let mut order = [0, 1, 2, 3];
            order[..run.used].sort_unstable_by_key(|&i| run.handles[i]);
            let mut map = [0u8; 256];
            for (new, &old) in order.iter().enumerate() {
                map[old] = new as u8;
            }
            let tables = std::array::from_fn(|i| Arc::clone(&tables[order[i]]));
            let mut indices = run.indices;
            for index in &mut indices {
                *index = map[*index as usize];
            }
            indices.resize(BATCH, 0);
            let Command::Draw(call) = &mut self.commands[start] else {
                unreachable!()
            };
            call.instances = Some(Box::new(Block {
                count,
                indices,
                tables,
            }));
        } else {
            for &index in &run.indices[1..] {
                bind(self, index as usize)?;
                self.direct_draw(args, indexed, base, 0)?;
            }
        }
        Ok(())
    }
}

impl Call {
    pub(in crate::win::d3d12) fn count(&self) -> usize {
        self.instances.as_ref().map_or(1, |block| block.count)
    }

    fn supports_instances(&self) -> bool {
        let program = self.state.graphics().unwrap();
        matches!(self.state.target, Some(Output::Primary(_)))
            && self.state.depth.is_none()
            && self.state.extras.is_empty()
            && self.state.local_slots == 0
            && self.state.index.id != LOCAL
            && matches!(self.args, Draws::Direct(a) if a.count <= (1 << 26) / BATCH as u32)
            && program.tessellation.is_none()
            && !program.lacks_targets(&self.state)
            && !program.lacks_streams(&self.state)
            && program
                .instances
                .get_or_init(|| shader::expand(&program.shaders, program.native.is_some()))
                .is_some()
    }

    pub(super) fn emit_block(
        &self,
        raw: *mut c_void,
        memory: &mut memory::Memory,
        surfaces: &surfaces::Surfaces,
        samples: &mut sampling::Execution<'_>,
        block: &Block,
    ) -> Result<()> {
        let program = self.state.graphics().unwrap();
        let variant = program.instances.get().unwrap().as_ref().unwrap();
        let Draws::Direct(args) = &self.args else {
            unreachable!()
        };
        let Block {
            indices,
            tables,
            count: n,
        } = block;
        let nil = std::ptr::null_mut();
        let mut bound = [Bound12 {
            resource: indices.as_ptr().cast(),
            format: indices.len() as u32,
            sampler: [0; 13],
        }; 1 + 8 * TABLES];
        let count = program.shaders.bindings.len();
        samples.end_draw_run();
        for (i, table) in tables.iter().enumerate() {
            let items = match samples.resolve(Some(table), &program.shaders.bindings, surfaces, nil)
            {
                Ok(items) => items,
                Err(_) if program.native.is_some() => {
                    // A volatile view may need the native DXIL path (mip ranges
                    // and device-local CBVs). Nothing has been issued yet.
                    samples.end_draw_run();
                    for &index in &indices[..*n] {
                        self.execute_draw(
                            raw,
                            memory,
                            nil,
                            surfaces,
                            samples,
                            Some(&tables[index as usize]),
                        )?;
                    }
                    return Ok(());
                }
                Err(error) => return Err(error),
            };
            bound[1 + i * count..1 + (i + 1) * count].copy_from_slice(items);
        }
        let mut raster = program.raster;
        raster.program |= 1 << 31;
        let args = Args {
            instances: *n as u32,
            ..*args
        };
        Self::draw(
            raw,
            variant,
            (raster, program.stencil, None),
            &self.state,
            &args,
            (nil, nil, [nil; 7]),
            &bound[..1 + count * TABLES],
        )
    }
}

// Use the same register layout as the fixed material path only when each
// descriptor corresponds to a single pixel register. Unbounded heaps, raw
// buffers and vertex fetches continue through the linked DXIL pipeline.
pub(super) fn fixed_views(
    modules: &[(u32, crate::dxil_spirv::Shader)],
) -> Option<Vec<d3d11::Binding>> {
    let [(1, vs), (0, ps)] = modules else {
        return None;
    };
    if !vs.bindings.is_empty() || ps.bindings.is_empty() || ps.bindings.len() > 8 {
        return None;
    }
    let mut arrays = std::collections::BTreeSet::new();
    let mut constants = BTreeMap::new();
    let mut tail = &ps.words[5..];
    while let Some(&op) = tail.first() {
        let n = (op >> 16) as usize;
        match (op & 65535, tail.get(1..n)?) {
            (25, [_, _, 1, 0, 0, 0, 1, 0]) => (),
            (25, _) => return None,
            (28, [_, _, id]) => {
                arrays.insert(*id);
            }
            (43, [_, id, value]) => {
                constants.insert(*id, *value);
            }
            (54, _) => break,
            _ => (),
        }
        tail = &tail[n..];
    }
    ps.bindings
        .iter()
        .map(|slot| {
            if slot.heap != 0 || slot.space != 0 || slot.count != 1 {
                return None;
            }
            let (layers, vectors) = match (slot.kind, slot.descriptor, slot.binding) {
                (0, 2, 0..128) => (1, 0),
                (3, 0, 128..144) => (0, 0),
                (2, 6, 144..158) if arrays.len() == 1 => {
                    let &rows = constants.get(arrays.first()?)?;
                    if !(1..=256).contains(&rows) {
                        return None;
                    }
                    (0, rows)
                }
                _ => return None,
            };
            Some(d3d11::Binding {
                number: d3d11::STAGE_SLOTS + slot.binding,
                layers,
                vectors,
            })
        })
        .collect()
}
