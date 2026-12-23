use super::*;
mod packed;
pub(super) use packed::Geometry;
pub(crate) use packed::{Run, Writer};

// Only plain values can leave the dispatcher. In particular, a pointer to a
// stack argument may already have been reused by the time this batch runs.
#[derive(Clone)]
pub(crate) enum Packet {
    Outputs(Box<Outputs>),
    Depth(Box<DepthClear>),
    Clear(Box<(batch_args::View, [f32; 4])>),
    Heaps([u64; 2], usize),
    Copy(u64, u64, Option<[u64; 3]>),
    Texture(Box<TextureCopy>),
    Vertex(usize, u64, [u32; 2]),
    Index(u64, [u32; 2]),
    Root(Method, [u64; 3]),
    State(Method, u64),
    Instances(Box<Run>),
    Draw([u32; 3], bool, i32, u32),
    Dispatch([u32; 3]),
    Indirect(Box<indirect::Call>),
    Query(Box<query::Call>),
    Barrier(u64, u64, [u32; 3]),
    Scissor([i32; 4]),
    Viewport([f32; 6]),
}

#[derive(Clone)]
pub(crate) struct DepthClear {
    view: batch_args::View,
    flags: u32,
    depth: f32,
    stencil: u8,
    rects: Vec<[u32; 4]>,
}

/// Changes nothing. Takes the place of a packet that was applied.
impl Default for Packet {
    fn default() -> Self {
        Self::Barrier(1 << 32, 0, [0; 3])
    }
}

impl Packet {
    pub(crate) fn clear_depth(cpu: &Cpu) -> Option<Self> {
        let view = batch_args::View::capture(&cpu.fast, cpu.gpr[2])?;
        let flags = cpu.gpr[8] as u32;
        let depth = f32::from_bits(cpu.ymm[3][0] as u32);
        let stack = cpu.gpr[4];
        let [stencil, _, count] = batch_args::read(&cpu.fast, stack.checked_add(40)?)?;
        // Large rectangle arrays retain the dispatcher's allocation checks.
        if !(1..=3).contains(&flags) || count > 64 {
            return None;
        }
        let mut rects = Vec::with_capacity(count as usize);
        if count != 0 {
            let [lo, hi] = batch_args::read(&cpu.fast, stack.checked_add(56)?)?;
            let ptr = (u64::from(hi) << 32) | u64::from(lo);
            for i in 0..count {
                rects.push(batch_args::read(
                    &cpu.fast,
                    ptr.checked_add(16 * u64::from(i))?,
                )?);
            }
        }
        Some(Self::Depth(Box::new(DepthClear {
            view,
            flags,
            depth,
            stencil: if flags & 2 == 0 { 0 } else { stencil as u8 },
            rects,
        })))
    }

    pub(crate) fn clear(cpu: &Cpu) -> Option<Self> {
        let view = batch_args::View::capture(&cpu.fast, cpu.gpr[2])?;
        let color = batch_args::read(&cpu.fast, cpu.gpr[8])?.map(f32::from_bits);
        Some(Self::Clear(Box::new((view, color))))
    }
}

impl Graphics {
    pub(super) fn close_recording(&mut self, list: u64) -> Result<()> {
        let alloc = self.lists[&list].allocator;
        let pool = self
            .allocators
            .get_mut(&alloc)
            .ok_or("released D3D12 allocator")?;
        if pool.writer != list {
            return Err("stale D3D12 allocator".into());
        }
        pool.writer = 0;
        self.schedule_buffer_copies(list);
        self.apply_discards(list);
        self.recording = false;
        Ok(())
    }

    pub(crate) fn recording_list(&self) -> u64 {
        if self.recording { self.current } else { 0 }
    }

    pub(crate) fn replay(
        &mut self,
        list: u64,
        packets: impl Iterator<Item = Packet>,
    ) -> Result<()> {
        // A different guest thread may have recorded into its own list.
        if list != self.current && self.lists.contains_key(&list) {
            self.select_list(list);
        }
        if list == 0 || list != self.recording_list() {
            return Err("inactive D3D12 command list".into());
        }
        if self.lists[&list].kind == 1 {
            let bundle = &mut self.lists.get_mut(&list).unwrap().bundle;
            bundle.extend(packets);
            if bundle.len() > 65536 {
                return Err("full D3D12 bundle".into());
            }
            return Ok(());
        }
        for packet in packets {
            if let Err(cause) = self.apply(packet) {
                imports::skip("D3D12 command list", cause)?;
            }
        }
        Ok(())
    }

    #[inline(always)]
    pub(super) fn apply(&mut self, packet: Packet) -> Result<()> {
        match packet {
            Packet::Depth(clear) => {
                let DepthClear {
                    view,
                    flags,
                    depth,
                    stencil,
                    rects,
                } = *clear;
                self.roots.dsv(view.handle)?;
                let range = self.depth_descriptor(view)?;
                self.record_depth_clear(range, flags, depth, stencil, rects.into())?;
            }
            Packet::Clear(clear) => self.clear_color(clear.0, clear.1, Default::default())?,
            Packet::Outputs(views) => self.bind_outputs(*views)?,
            Packet::Heaps(handles, count) => self.roots.bind_heaps(&handles[..count])?,
            Packet::Copy(dst, src, None) if self.surfaces.contains_key(&dst) => {
                self.copy_resource_images(src, dst)?
            }
            Packet::Copy(_, _, Some([_, _, 0])) => {}
            Packet::Copy(dst, src, region) => {
                let op = self.memory.copy_buffer(dst, src, region)?;
                self.record(Command::Memory(op))?;
            }
            Packet::Texture(copy) => self.copy_texture(*copy)?,
            Packet::Vertex(slot, va, [size, stride]) => self.vertex_view(slot, va, size, stride)?,
            Packet::Index(va, [size, format]) => self.index_view(va, size, format)?,
            Packet::Root(method, args) => self.bind_root(None, args, method)?,
            Packet::State(method, value) => self.set_state(method, value)?,
            Packet::Instances(run) => self.record_instances(*run)?,
            Packet::Draw(args, indexed, base, start) => {
                self.direct_draw(args, indexed, base, start)?;
            }
            Packet::Dispatch(groups) => self.record_dispatch(groups)?,
            Packet::Indirect(call) => self.record_indirect(*call)?,
            Packet::Query(call) => self.record_query(&call)?,
            Packet::Barrier(kind, handle, fields) => self.barrier(kind, handle, fields)?,
            Packet::Scissor(rect) => self.scissor(rect)?,
            Packet::Viewport(vp) => self.viewport(vp)?,
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_thread_can_submit_a_published_list_before_the_owner_returns() {
        let mut gpu = Graphics::default();
        gpu.current = 7;
        gpu.recording = true;
        gpu.lists.insert(
            7,
            CommandList {
                allocator: 9,
                ..Default::default()
            },
        );
        gpu.allocators.insert(
            9,
            Pool {
                writer: 7,
                ..Default::default()
            },
        );
        gpu.announce();
        gpu.show(7);
        let mut recorder = Recorder::default();
        recorder.prepare(&gpu);
        std::thread::scope(|scope| {
            let (go, ready) = std::sync::mpsc::channel();
            let (resume, wait) = std::sync::mpsc::channel();
            scope.spawn(move || {
                recorder.close(7).unwrap();
                go.send(()).unwrap();
                wait.recv().unwrap();
            });
            ready.recv().unwrap();
            gpu.drain_closed().unwrap();
            assert!(!gpu.recording);
            assert_eq!(gpu.allocators[&9].writer, 0);
            gpu.drain_closed().unwrap();
            resume.send(()).unwrap();
        });
    }

    #[test]
    fn decoded_slots_and_batch_keep_list_ownership() {
        for &(slot, name) in Method::TABLE {
            assert_eq!(Method::parse(name).unwrap() as u64, slot);
        }
        assert_eq!(Method::SetGraphicsRootDescriptorTable as u8, 32);
        assert_eq!(Method::DrawIndexedInstanced as u8, 13);
        assert!(Method::parse("DrawIndexedInstancedA").is_none());
        let mut gpu = Graphics::default();
        gpu.current = 1;
        gpu.recording = true;
        gpu.lists.insert(1, CommandList::default());
        gpu.lists.insert(
            2,
            CommandList {
                recording: true,
                ..Default::default()
            },
        );
        let op = || std::iter::once(Packet::State(Method::OMSetStencilRef, 7));
        assert!(gpu.replay(3, op()).is_err());
        assert_eq!(gpu.recording_list(), 1);
        gpu.replay(2, op()).unwrap();
        assert_eq!(gpu.recording_list(), 2);
        assert!(
            gpu.replay(
                1,
                std::iter::once(Packet::Root(Method::SetGraphicsRootDescriptorTable, [0; 3]))
            )
            .is_err()
        );
        assert_eq!(gpu.recording_list(), 1);
    }
}

#[test]
fn depth_packet_owns_stencil_depth_and_rectangles() {
    let mut cpu = Cpu::default();
    let mut words = [0u64; 16];
    cpu.fast.mem = words.as_mut_ptr() as usize;
    cpu.fast.len = std::mem::size_of_val(&words);
    cpu.fast.base = 4096;
    cpu.gpr[4] = 4096;
    cpu.gpr[2] = 4096 + 64;
    cpu.gpr[8] = 3;
    cpu.ymm[3][0] = u64::from(0.25f32.to_bits());
    words[5] = 0x123;
    words[6] = 1;
    words[7] = 4096 + 120;
    assert!(Packet::clear_depth(&cpu).is_none());
    words[7] = 4096 + 96;
    words[8] = 87;
    words[9] = 92;
    words[12] = 1 | (2 << 32);
    words[13] = 3 | (4 << 32);
    let Packet::Depth(packet) = Packet::clear_depth(&cpu).unwrap() else {
        unreachable!()
    };
    words.fill(0);
    assert_eq!((packet.view.resource, packet.view.serial), (87, 92));
    assert_eq!(
        (packet.flags, packet.depth, packet.stencil),
        (3, 0.25, 0x23)
    );
    assert_eq!(packet.rects.as_slice(), &[[1, 2, 3, 4]]);
}
