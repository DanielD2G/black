use super::*;
use std::ops::{Range, RangeInclusive};
mod packed;
pub(super) use packed::Geometry;
pub(crate) use packed::{Run, Writer};

pub(super) type CallResult<T> = std::result::Result<T, CallError>;

#[derive(Debug)]
pub(super) enum CallError {
    Invalid(String, &'static std::panic::Location<'static>),
    Failure(String),
}

// Argument checks return the reason a call is invalid. Recording limits and
// backend errors must remain failures even when Close already succeeded.
impl From<String> for CallError {
    #[track_caller]
    fn from(reason: String) -> Self {
        Self::Invalid(reason, std::panic::Location::caller())
    }
}

impl From<&str> for CallError {
    #[track_caller]
    fn from(reason: &str) -> Self {
        Self::Invalid(reason.into(), std::panic::Location::caller())
    }
}

impl From<CallError> for String {
    fn from(error: CallError) -> Self {
        match error {
            CallError::Invalid(reason, _) | CallError::Failure(reason) => reason,
        }
    }
}

// Only plain values can leave the dispatcher. In particular, a pointer to a
// stack argument may already have been reused by the time this batch runs.
#[derive(Clone)]
pub(crate) enum Packet {
    Outputs(Box<Outputs>),
    Depth(Box<DepthClear>),
    Clear(Box<ColorClear>),
    Heaps([u64; 2], usize),
    Copy(u64, u64, Option<[u64; 3]>),
    Immediate(memory::Word),
    Texture(Box<TextureCopy>),
    WholeResolve((u64, u32), (u64, u32), u32),
    Resolve(Box<batch_args::ResolveCall>),
    ClearUav(Box<batch_args::UavClear>),
    // Whether all of the resource can go.
    Discard(u64, bool),
    Vertex(usize, u64, [u32; 2]),
    // Remaining count, including this packet. One call can span several packets.
    Vertices(u8, u8, [[u32; 4]; 2]),
    Constants(bool, u32, u8, u8, [u32; 8]),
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
    // Nothing stands for ones.
    Blend(Option<[u32; 4]>),
}

#[derive(Clone)]
pub(crate) struct ColorClear {
    view: batch_args::View,
    color: [f32; 4],
    rects: std::sync::Arc<[[u32; 4]]>,
}

#[derive(Clone)]
pub(crate) struct DepthClear {
    view: batch_args::View,
    flags: u32,
    depth: f32,
    stencil: u8,
    rects: Vec<[u32; 4]>,
}

/// Whether a call is to go through the dispatcher all the same, to find out
/// which of them goes wrong, or what it saves.
pub(crate) fn slow(method: &str) -> bool {
    std::env::var("BLACK_SLOW12").is_ok_and(|slow| slow.split(',').any(|m| m == method))
}

/// How often a recording is searched for something that ends. A program can end
/// thousands of objects at once, and to apply it costs as much as 64 searches.
pub(super) const LOOKS: u32 = 16;

/// All that a recording can call a buffer or an image by. Descriptors and the
/// arguments of indirect commands only tell when the list runs.
pub(super) struct Sought {
    pub(super) handle: u64,
    // What views of a single slice name instead, but for the first one.
    pub(super) slices: Range<u64>,
    // Where a buffer lies, with its end. Empty for an image.
    pub(super) addresses: RangeInclusive<u64>,
}

/// Changes nothing. Takes the place of a packet that was applied.
impl Default for Packet {
    fn default() -> Self {
        Self::Barrier(1 << 32, 0, [0; 3])
    }
}

impl Packet {
    #[inline(always)]
    pub(crate) fn vertices(
        first: usize,
        n: usize,
        get: impl Fn(usize) -> [u32; 4],
        mut push: impl FnMut(Self),
    ) {
        if n == 1 {
            let [lo, hi, size, stride] = get(0);
            return push(Self::Vertex(
                first,
                u64::from(lo) | u64::from(hi) << 32,
                [size, stride],
            ));
        }
        for i in (0..n).step_by(2) {
            let second = if i + 1 < n { get(i + 1) } else { [0; 4] };
            push(Self::Vertices(
                (first + i) as u8,
                (n - i) as u8,
                [get(i), second],
            ));
        }
    }

    #[inline]
    pub(crate) fn constants(
        method: Method,
        slot: u32,
        start: u32,
        n: usize,
        get: impl Fn(usize) -> u32,
        mut push: impl FnMut(Self),
    ) {
        let compute = method == Method::SetComputeRoot32BitConstants;
        for i in (0..n).step_by(8) {
            let mut values = [0; 8];
            for (j, v) in values.iter_mut().take(n - i).enumerate() {
                *v = get(i + j);
            }
            push(Self::Constants(
                compute,
                slot,
                start as u8 + i as u8,
                (n - i) as u8,
                values,
            ));
        }
    }

    fn rectangles(cpu: &Cpu, count: u32, offset: u64) -> Option<Vec<[u32; 4]>> {
        if count == 0 {
            return Some(Vec::new());
        }
        // Large rectangle arrays retain the dispatcher's allocation checks.
        if count > 64 {
            return None;
        }
        let [lo, hi] = batch_args::read(&cpu.fast, cpu.gpr[4].checked_add(offset)?)?;
        let ptr = (u64::from(hi) << 32) | u64::from(lo);
        (0..count)
            .map(|i| batch_args::read(&cpu.fast, ptr.checked_add(16 * u64::from(i))?))
            .collect()
    }

    pub(crate) fn clear_depth(cpu: &Cpu) -> Option<Self> {
        let view = batch_args::View::capture(&cpu.fast, cpu.gpr[2])?;
        let flags = cpu.gpr[8] as u32;
        let depth = f32::from_bits(cpu.ymm[3][0] as u32);
        let stack = cpu.gpr[4];
        let [stencil, _, count] = batch_args::read(&cpu.fast, stack.checked_add(40)?)?;
        if !(1..=3).contains(&flags) {
            return None;
        }
        let rects = Self::rectangles(cpu, count, 56)?;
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
        let rects = Self::rectangles(cpu, cpu.gpr[9] as u32, 40)?.into();
        Some(Self::Clear(Box::new(ColorClear { view, color, rects })))
    }

    /// None if the format may not be one of the source. The program learns of that
    /// at Close, which only the dispatcher answers then.
    pub(super) fn resolve(cpu: &Cpu, region: bool, known: &directory::Directory) -> Option<Self> {
        let call = batch_args::ResolveCall::load(&cpu.fast, cpu, region).ok()?;
        if !known.resolves(call.src.0, call.format) {
            return None;
        }
        Some(if region {
            Self::Resolve(Box::new(call))
        } else {
            Self::WholeResolve(call.dst, call.src, call.format)
        })
    }

    pub(crate) fn clear_uav(cpu: &Cpu, integer: bool) -> Option<Self> {
        let call = batch_args::UavClear::load(&cpu.fast, cpu, integer).ok()?;
        Some(Self::ClearUav(Box::new(call)))
    }

    /// Whether one of the resources that this names by its handle is the one.
    pub(super) fn names(&self, is: impl Fn(u64) -> bool) -> bool {
        match self {
            Self::Outputs(views) => {
                (views.colors.iter().chain(&views.depth)).any(|view| is(view.resource))
            }
            Self::Clear(clear) => is(clear.view.resource),
            Self::Depth(clear) => is(clear.view.resource),
            Self::Barrier(kind, handle, [layer, before, _]) => {
                // An aliasing barrier names a second resource in the other fields.
                is(*handle) || *kind as u32 == 1 && is(u64::from(*layer) | u64::from(*before) << 32)
            }
            Self::Copy(dst, src, _) => is(*dst) || is(*src),
            Self::Immediate(word) => is(word.handle()),
            Self::Texture(copy) => is(copy.dst.handle) || is(copy.src.handle),
            Self::WholeResolve(dst, src, _) => is(dst.0) || is(src.0),
            Self::Resolve(call) => is(call.dst.0) || is(call.src.0),
            Self::ClearUav(call) => is(call.resource),
            Self::Discard(resource, _) => is(*resource),
            Self::Indirect(call) => is(call.args.0) || is(call.count.0),
            Self::Query(call) => call.destination.is_some_and(|to| is(to.0)),
            // Spelled out, so that a new packet has to say what it names.
            Self::Heaps(..)
            | Self::Vertices(..)
            | Self::Constants(..)
            | Self::Vertex(..)
            | Self::Index(..)
            | Self::Root(..)
            | Self::State(..)
            | Self::Instances(_)
            | Self::Draw(..)
            | Self::Dispatch(_)
            | Self::Scissor(_)
            | Self::Viewport(_)
            | Self::Blend(_) => false,
        }
    }

    /// Whether this can mean what is sought. A root constant can look like it.
    pub(super) fn mentions(&self, sought: &Sought) -> bool {
        match self {
            Self::Vertices(_, n, views) => views.iter().take(*n as usize).any(|&[lo, hi, ..]| {
                sought
                    .addresses
                    .contains(&(u64::from(lo) | u64::from(hi) << 32))
            }),
            Self::Vertex(_, va, _) | Self::Index(va, _) | Self::Root(_, [_, va, _]) => {
                sought.addresses.contains(va)
            }
            _ => self.names(|id| id == sought.handle || sought.slices.contains(&id)),
        }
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
        if self.commands.capacity() == 0 {
            self.commands = self.converter.sheets();
        }
        let mut packets = packets;
        while let Some(packet) = packets.next() {
            let result = match packet {
                Packet::Vertices(first, n @ 3.., pair) => {
                    let mut views = [[0; 4]; VERTEX_SLOTS];
                    views[..2].copy_from_slice(&pair);
                    for part in views[2..n as usize].chunks_mut(2) {
                        let Some(Packet::Vertices(_, _, more)) = packets.next() else {
                            return Err("incomplete D3D12 vertex array".into());
                        };
                        part.copy_from_slice(&more[..part.len()]);
                    }
                    self.vertex_views(first as usize, &views[..n as usize])
                        .map_err(Into::into)
                }
                Packet::Constants(compute, slot, start, n @ 9.., values) => {
                    let mut words = [0; 64];
                    words[..8].copy_from_slice(&values);
                    for part in words[8..n as usize].chunks_mut(8) {
                        let Some(Packet::Constants(_, _, _, _, more)) = packets.next() else {
                            return Err("incomplete D3D12 constant array".into());
                        };
                        part.copy_from_slice(&more[..part.len()]);
                    }
                    self.roots
                        .constants(compute, slot, start, &words[..n as usize])
                        .map_err(Into::into)
                }
                other => self.apply(other),
            };
            if let Err(cause) = result {
                self.packet_error(cause)?;
            }
        }
        Ok(())
    }

    // Only errors of individual calls come here. A bad allocator, an inactive
    // list or a failure of the device still ends the submission.
    #[cold]
    pub(super) fn packet_error(&mut self, cause: CallError) -> Result<()> {
        match cause {
            CallError::Invalid(reason, place) if self.lists[&self.current].late => {
                imports::note_at(place, &format!("D3D12 skipped after Close: {reason}"));
                Ok(())
            }
            other => imports::skip("D3D12 command list", other.into()),
        }
    }

    #[inline(always)]
    pub(super) fn apply(&mut self, packet: Packet) -> CallResult<()> {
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
            Packet::Clear(clear) => self.clear_color(clear.view, clear.color, clear.rects)?,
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
            Packet::Immediate(word) => self.record(Command::Memory(word.operation()))?,
            Packet::WholeResolve(dst, src, format) => {
                self.resolve_subresource(&batch_args::ResolveCall {
                    dst,
                    src,
                    format,
                    part: None,
                })?
            }
            Packet::Resolve(call) => self.resolve_subresource(&call)?,
            Packet::ClearUav(call) => self.clear_uav(&call)?,
            Packet::Discard(resource, whole) => {
                if !self.discard(resource, whole) {
                    return Err("D3D12 discard of an unknown resource".into());
                }
            }
            Packet::Vertex(slot, va, [size, stride]) => self.vertex_view(slot, va, size, stride)?,
            Packet::Vertices(first, n, views) => {
                self.vertex_views(first as usize, &views[..n as usize])?
            }
            Packet::Constants(compute, slot, start, n, values) => {
                self.roots
                    .constants(compute, slot, start, &values[..n as usize])?
            }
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
            Packet::Blend(factor) => self.set_blend(factor),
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
    fn a_recording_limit_is_not_a_bad_call_after_close() {
        let mut gpu = Graphics::default();
        gpu.current = 1;
        gpu.lists.insert(
            1,
            CommandList {
                late: true,
                ..Default::default()
            },
        );
        let reason = "same diagnostic".to_owned();
        assert!(gpu.packet_error(reason.clone().into()).is_ok());
        assert_eq!(
            gpu.packet_error(CallError::Failure(reason.clone())),
            Err(reason)
        );
    }

    #[test]
    fn decoded_slots_and_batch_keep_list_ownership() {
        for &(slot, name, _) in Method::TABLE {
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

/// A caller that sees only this memory, at 4096. Its stack begins there.
#[cfg(test)]
fn caller(words: &mut [u64]) -> Cpu {
    let mut cpu = Cpu::default();
    cpu.fast.mem = words.as_mut_ptr() as usize;
    cpu.fast.len = std::mem::size_of_val(words);
    cpu.fast.base = 4096;
    cpu.gpr[4] = 4096;
    cpu
}

#[test]
fn depth_packet_owns_stencil_depth_and_rectangles() {
    let mut words = [0u64; 16];
    let mut cpu = caller(&mut words);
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

#[test]
fn resolve_packet_owns_its_part() {
    let mut words = [0u64; 20];
    let mut cpu = caller(&mut words);
    (cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]) = (21, 7 << 32 | 2, 31);
    (words[5], words[6]) = (9 << 32 | 5, 9 << 32 | 28);
    let known = directory::Directory::default();
    known.learn_samples(31, 27);
    known.learn_samples(33 | 1 << 40, 28);
    let resolve = |cpu: &Cpu, region| Packet::resolve(cpu, region, &known);
    let taken = |packet: Option<Packet>| {
        let Some(Packet::Resolve(call)) = packet else {
            return None;
        };
        let part = call.part.map(|p| (p.at, p.rect, p.mode));
        Some((call.dst, call.src, call.format, part))
    };
    assert!(matches!(
        resolve(&cpu, false),
        Some(Packet::WholeResolve((21, 2), (31, 5), 28))
    ));
    // The dispatcher takes what only Close can refuse, and images that nobody knows.
    for (source, format) in [(31, 27), (31, 41), (31, 0), (32, 28)] {
        (cpu.gpr[9], words[6]) = (source, 9 << 32 | format);
        assert!(resolve(&cpu, false).is_none());
    }
    known.forget(31);
    (cpu.gpr[9], words[6]) = (31, 9 << 32 | 28);
    assert!(resolve(&cpu, false).is_none());
    // The column comes in a register and the row on the stack. The rectangle is optional.
    (words[5], words[6], words[7]) = (4, 33 | 1 << 40, 5);
    (words[9], words[10]) = (28, 3);
    let source = 33 | 1 << 40;
    let part = |rect| Some(((21, 2), (source, 5), 28, Some(([31, 4], rect, 3))));
    assert_eq!(taken(resolve(&cpu, true)), part(None));
    words[8] = 4096 + 8 * 20;
    assert!(resolve(&cpu, true).is_none());
    words[8] = 4096 + 8 * 12;
    (words[12], words[13]) = (1 | 2 << 32, 3 | 4 << 32);
    let packet = resolve(&cpu, true);
    words.fill(0);
    assert_eq!(taken(packet), part(Some([1, 2, 3, 4])));
}

#[test]
fn clear_packet_owns_its_view_values_and_rectangles() {
    let mut words = [0u64; 40];
    let mut cpu = caller(&mut words);
    let at = |word: u64| 4096 + 8 * word;
    let host = at(16);
    (cpu.gpr[8], cpu.gpr[9]) = (host, 33);
    // The color, how many rectangles there are and where.
    (words[5], words[6], words[7]) = (at(8), 7 << 32 | 2, at(10));
    (words[8], words[9]) = (1 | 2 << 32, 3 | 4 << 32);
    words[10..14].copy_from_slice(&[5 | 6 << 32, 7 | 8 << 32, 9, 10 << 32]);
    words[16..24].fill(5);
    let packet = Packet::clear_uav(&cpu, true);
    words.fill(0);
    let Some(Packet::ClearUav(call)) = packet else {
        panic!()
    };
    assert_eq!([call.host, call.resource], [host, 33]);
    assert_eq!((call.view[0], call.view[15]), (5, 0));
    assert_eq!((call.values, call.integer), ([1, 2, 3, 4], true));
    assert_eq!(call.rects, [[5, 6, 7, 8], [9, 0, 0, 10]]);
    // More rectangles than the device takes, and a stack that ends too soon.
    for (stack, count, fits) in [(0, 4097, false), (0, 0, true), (33, 0, false)] {
        cpu.gpr[4] = at(stack);
        words[5..7].copy_from_slice(&[at(8), count]);
        assert_eq!(Packet::clear_uav(&cpu, true).is_some(), fits);
    }
}

#[test]
fn packets_mention_a_resource_by_handle_and_a_buffer_by_address() {
    let sought = |slices, addresses| Sought {
        handle: 7,
        slices,
        addresses,
    };
    let buffer = sought(0..0, 4096..=8192);
    let image = sought(20..22, RangeInclusive::new(1, 0));
    let told = |packet: &Packet| [&buffer, &image].map(|sought| packet.mentions(sought));
    let view = |resource| batch_args::View {
        handle: 1,
        resource,
        serial: 2,
        fields: [0; 4],
    };
    let outputs = |color, depth| {
        Packet::Outputs(Box::new(Outputs {
            colors: vec![view(9), view(color)],
            depth: Some(view(depth)),
            contiguous: false,
        }))
    };
    let depth = |resource| {
        Packet::Depth(Box::new(DepthClear {
            view: view(resource),
            flags: 1,
            depth: 0.,
            stencil: 0,
            rects: Vec::new(),
        }))
    };
    let texture = |dst, src| {
        let at = |handle| batch_args::Location {
            handle,
            kind: 0,
            data: [0; 7],
        };
        Packet::Texture(Box::new(TextureCopy {
            dst: at(dst),
            src: at(src),
            region: CopyRegion {
                dst: [0; 3],
                bounds: None,
            },
        }))
    };
    let resolve = |dst, src| {
        Packet::Resolve(Box::new(batch_args::ResolveCall {
            dst: (dst, 0),
            src: (src, 0),
            format: 28,
            part: None,
        }))
    };
    let clear = |resource| {
        Packet::ClearUav(Box::new(batch_args::UavClear {
            host: 0,
            resource,
            view: [0; 16],
            values: [0; 4],
            integer: true,
            rects: Vec::new(),
        }))
    };
    let indirect = |args, count| {
        Packet::Indirect(Box::new(indirect::Call {
            signature: 50,
            max: 1,
            args: (args, 0),
            count: (count, 0),
        }))
    };
    let results = |to| {
        let mut call = query::test_call(Method::ResolveQueryData, 9, 0, 0);
        call.destination = Some((to, 0));
        Packet::Query(Box::new(call))
    };
    let alias =
        |before, after: u64| Packet::Barrier(1, before, [after as u32, (after >> 32) as u32, 0]);
    let naming = |id| {
        [
            outputs(id, 9),
            outputs(9, id),
            depth(id),
            Packet::Clear(Box::new(ColorClear {
                view: view(id),
                color: [0.; 4],
                rects: Default::default(),
            })),
            Packet::Copy(id, 9, None),
            Packet::Copy(9, id, Some([0, 0, 4])),
            texture(id, 9),
            texture(9, id),
            Packet::WholeResolve((id, 0), (9, 0), 28),
            Packet::WholeResolve((9, 0), (id, 0), 28),
            resolve(id, 9),
            resolve(9, id),
            clear(id),
            Packet::Discard(id, true),
            Packet::Barrier(0, id, [0; 3]),
            alias(id, 9),
            alias(9, id),
            indirect(id, 9),
            indirect(9, id),
            results(id),
        ]
    };
    assert!(naming(7).iter().all(|packet| told(packet) == [true; 2]));
    assert!(naming(8).iter().all(|packet| told(packet) == [false; 2]));
    // Views of one slice name that.
    for (slice, inside) in [(19, false), (20, true), (21, true), (22, false)] {
        assert!((naming(slice).iter()).all(|packet| told(packet) == [false, inside]));
    }
    for (va, inside) in [(4095, false), (4096, true), (8192, true), (8193, false)] {
        for packet in [
            Packet::Vertex(0, va, [4, 4]),
            Packet::Index(va, [4, 42]),
            Packet::Root(Method::SetGraphicsRootConstantBufferView, [0, va, 0]),
        ] {
            assert_eq!(told(&packet), [inside, false]);
        }
    }
}
