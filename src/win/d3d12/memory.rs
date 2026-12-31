use super::*;
use crate::hash::Numbers;
mod addresses;
mod aliases;
mod arguments;
mod creation;
mod immediate;
mod input;
mod regions;
mod spans;
mod tiles;
mod uav;

static IN_PLACE: std::sync::LazyLock<bool> =
    std::sync::LazyLock::new(|| std::env::var_os("BLACK_HEAP_GEOMETRY12").is_none_or(|v| v != "0"));
pub(super) use addresses::Addresses;
pub(super) use immediate::Word;
pub(super) use input::Span;
pub(super) use tiles::TileCopy;
#[cfg(any(test, feature = "ssbo-dxil"))]
pub(super) use uav::resolve::StorageRange;
#[cfg(any(test, feature = "ssbo-dxil"))]
pub(super) use uav::resolve::{BufferLimits, BufferRequest};

const DEFAULT: u32 = 1;
/// A view can name a resource before the host creates its memory.
pub(super) const UNBACKED: &str = "D3D12 view of a resource without memory";
const UPLOAD: u32 = 2;
const READBACK: u32 = 3;
const CUSTOM: u32 = 4;
const ALIGN: u64 = 65536;
const NOT_ZEROED: u32 = 0x1000;
const ONLY_NON_RT_DS: u32 = 0x44;
const ONLY_RT_DS: u32 = 0x84;
const INVALID: u64 = 0x80070057;
const OUT_OF_MEMORY: u64 = 0x8007000e;
const NO_INTERFACE: u64 = 0x80004002;

unsafe extern "C" {
    fn black_heap_limit12(g: *mut c_void) -> u64;
    fn black_image_place12(
        g: *mut c_void,
        heap: *mut *mut c_void,
        size: u64,
        offset: u64,
        limit: u64,
    ) -> i32;
    fn black_image_heap_release12(g: *mut c_void, heap: *mut c_void);
    pub(super) fn black_heap_create12(
        g: *mut c_void,
        kind: u32,
        size: u64,
        zero: i32,
        out: *mut *mut c_void,
    ) -> i32;
    pub(super) fn black_heap_release12(g: *mut c_void, h: *mut c_void);
    fn black_placed_uploads12(g: *const c_void) -> i32;
    fn black_host_place12(
        g: *mut c_void,
        kind: u32,
        address: *mut c_void,
        size: u64,
        out: *mut *mut c_void,
    ) -> i32;
    pub(super) fn black_upload_park12(g: *mut c_void, h: *mut c_void, guest: u64) -> i32;
    pub(super) fn black_upload_evict12(g: *mut c_void) -> u64;
    fn black_host_reuse12(g: *mut c_void, kind: u32, size: u64, guest: *mut u64) -> *mut c_void;
    fn black_upload_shared12(g: *const c_void, size: u64) -> u64;
    fn black_host_piece12(g: *mut c_void, kind: u32, size: u64, guest: *mut u64) -> *mut c_void;
    pub(super) fn black_upload_direct12(h: *const c_void, offset: u64, skew: i32) -> i32;
    fn black_heap_copy12(
        g: *mut c_void,
        dst: *mut c_void,
        to: u64,
        src: *mut c_void,
        from: u64,
        len: u64,
        upload: *const u8,
    ) -> i32;
    #[cfg(feature = "lab")]
    pub(super) fn black_lab_readback12(h: *mut c_void, offset: u64, len: usize) -> *mut u8;
    fn black_surface_mip12(
        g: *mut c_void,
        surface: *mut c_void,
        h: *mut c_void,
        off: u64,
        pitch: u32,
        upload: *const u8,
        mip: u32,
    ) -> i32;
    pub(super) fn black_surface_texture12(
        g: *mut c_void,
        surface: *mut c_void,
        h: *mut c_void,
        off: u64,
        pitch: u32,
        upload: *const u8,
    ) -> i32;
    fn black_heap_settled12(heap: *const c_void, offset: u64, dst: *mut u8, len: usize) -> i32;
    fn black_heap_read12(g: *mut c_void, h: *mut c_void, off: u64, dst: *mut u8, len: usize)
    -> i32;
    fn black_priority12(g: *mut c_void, heap: *mut c_void, surface: *mut c_void, priority: u32);
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Description {
    size: u64,
    align: u64,
    // The type is never CUSTOM. A page property tells that the program asked for it.
    props: [u32; 5],
    flags: u32,
}

/// The heap type that behaves like the asked properties. Memory that the CPU reads and
/// writes serves readbacks, unless its first state is a read of the GPU.
pub(super) fn heap_type(kind: u32, page: u32, pool: u32) -> Option<u32> {
    match (kind, page, pool) {
        (DEFAULT | UPLOAD | READBACK, 0, 0) => Some(kind),
        (CUSTOM, 1, 1 | 2) => Some(DEFAULT),
        (CUSTOM, 2, 1) => Some(UPLOAD),
        (CUSTOM, 3, 1) => Some(READBACK),
        _ => None,
    }
}

/// The properties as the program gave them, with the only node in place of none.
pub(super) fn asked_heap(mut props: [u32; 5]) -> [u32; 5] {
    if props[1] != 0 {
        props[0] = CUSTOM;
    }
    props[3] = 1;
    props[4] = 1;
    props
}

impl Description {
    fn textures(self) -> bool {
        self.flags & 4 != 0
    }

    fn parse(d: [u32; 12]) -> Option<Self> {
        let [
            lo,
            hi,
            kind,
            page,
            pool,
            creation,
            visible,
            _,
            align,
            high,
            flags,
            _,
        ] = d;
        let size = u64::from(lo) | u64::from(hi) << 32;
        let align = if align == 0 { ALIGN } else { u64::from(align) };
        let kind = heap_type(kind, page, pool)?;
        if size == 0
            || high != 0
            || !matches!(align, ALIGN | 4194304)
            || creation > 1
            || visible > 1
            || (flags & !(0xc0 | NOT_ZEROED) != 0
                && !(kind == DEFAULT
                    && matches!(flags & !NOT_ZEROED, 4 | ONLY_NON_RT_DS | ONLY_RT_DS)))
        {
            return None;
        }
        Some(Self {
            size: size.checked_next_multiple_of(align)?,
            align,
            props: [kind, page, pool, creation, visible],
            flags,
        })
    }
    fn committed(size: u64, props: [u32; 5], flags: u32, state: u32) -> Option<Self> {
        let [kind, page, pool, creation, visible] = props;
        if flags & !NOT_ZEROED != 0 {
            return None;
        }
        let mut heap = Self::parse([
            size as u32,
            (size >> 32) as u32,
            kind,
            page,
            pool,
            creation,
            visible,
            0,
            0,
            0,
            flags,
            0,
        ])?;
        if (kind, heap.props[0]) == (CUSTOM, READBACK) && state != 0 && state & !GENERIC_READ == 0 {
            heap.props[0] = UPLOAD;
        }
        Some(heap)
    }
    /// As D3D12_HEAP_DESC.
    fn words(self) -> [u32; 12] {
        let [kind, page, pool, creation, visible] = asked_heap(self.props);
        let [size, align] = [self.size, self.align];
        [
            size as u32,
            (size >> 32) as u32,
            kind,
            page,
            pool,
            creation,
            visible,
            0,
            align as u32,
            (align >> 32) as u32,
            self.flags,
            0,
        ]
    }

    fn home(self) -> directory::Home {
        directory::Home::Heap(asked_heap(self.props), self.flags)
    }
}

fn put_words(img: &mut Image, out: u64, values: &[u32]) -> Result<()> {
    let len = values.len() * 4;
    let p = img.writable(out, len)?;
    for (dst, value) in img.mem[p..p + len]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(values)
    {
        *dst = value.to_le_bytes();
    }
    Ok(())
}

const STREAM_OUT: u32 = 0x100;
const DENY_SHADER_RESOURCE: u32 = 8;

fn state_ok(kind: u32, flags: u32, state: u32) -> bool {
    // Denying shader views only narrows the use of a buffer. It is valid in every heap.
    let flags = flags & !DENY_SHADER_RESOURCE;
    match kind {
        UPLOAD => flags == 0 && state != 0 && state & !GENERIC_READ == 0,
        READBACK => flags == 0 && state == COPY_DEST,
        DEFAULT => {
            flags & !4 == 0
                && (state & !GENERIC_READ == 0
                    || matches!(state, COPY_DEST | STREAM_OUT)
                    || flags == 4 && state == 8)
        }
        _ => false,
    }
}

fn initial_state(kind: u32, flags: u32, state: u32) -> Option<u32> {
    // Buffers have no layout. COMMON at creation still inherits the heap's fixed access,
    // and an upload heap reads in every way whichever read state the program names.
    let state = match (kind, state) {
        (READBACK, 0) => COPY_DEST,
        (UPLOAD, state) if state & !GENERIC_READ == 0 => GENERIC_READ,
        _ => state,
    };
    state_ok(kind, flags, state).then_some(state)
}

fn buffer_srv(view: &[u32; 10], len: u64) -> Result<(u64, u64)> {
    let [
        format,
        dimension,
        mapping,
        _,
        lo,
        hi,
        count,
        stride,
        flags,
        _,
    ] = *view;
    let first = u64::from(lo) | u64::from(hi) << 32;
    let width = match (format, stride, flags) {
        // RAW FirstElement is in dwords, and the byte offset must be 16-byte aligned.
        (39, 0, 1) if first.is_multiple_of(4) => Some(4),
        // A structure of halves takes any number of them.
        (0, 2..=2048, 0) if stride.is_multiple_of(2) => Some(u64::from(stride)),
        (format, 0, 0) => layout::buffer_element_size(format).map(u64::from),
        _ => None,
    };
    let Some(width) = width.filter(|_| {
        dimension == 1 && mapping >> 12 == 1 && (0..4).all(|i| ((mapping >> (3 * i)) & 7) <= 5)
    }) else {
        return Err(format!(
            "Invalid D3D12 buffer SRV format={format} dimension={dimension} mapping={mapping:#x} stride={stride} flags={flags}"
        ));
    };
    if count == 0
        || first
            .checked_add(u64::from(count))
            .is_none_or(|end| end > len / width)
    {
        return Err(format!(
            "D3D12 buffer SRV out of range format={format} dimension={dimension} first={first} count={count} bytes={len}"
        ));
    }
    Ok((first * width, u64::from(count) * width))
}

#[test]
fn buffer_srv_validates_width_flags_and_range() {
    let raw = [39, 1, 5768, 0, 4, 0, 12, 0, 1, 0];
    assert!(buffer_srv(&raw, 64).is_ok());
    for (index, invalid) in [
        (0, 41),
        (1, 4),
        (2, 0),
        (2, 0x1006),
        (2, 0x3000),
        (4, 1),
        (5, 1),
        (6, 0),
        (6, 13),
        (7, 12),
        (8, 0),
        (8, 2),
    ] {
        let mut bad = raw;
        bad[index] = invalid;
        assert!(buffer_srv(&bad, 64).is_err());
    }
    let mut structured = [0, 1, 5768, 0, 1, 0, 2, 12, 0, 0];
    assert!(buffer_srv(&structured, 36).is_ok());
    assert!(buffer_srv(&structured, 35).is_err());
    for stride in [0, 1, 3, 2050] {
        structured[7] = stride;
        assert!(buffer_srv(&structured, 8192).is_err());
    }
    structured[7] = 6;
    assert_eq!(buffer_srv(&structured, 18), Ok((6, 12)));
    assert!(buffer_srv(&structured, 17).is_err());
    for (format, bytes) in [(2, 16), (6, 12), (10, 8), (41, 4), (57, 2), (61, 1)] {
        let typed = [format, 1, 5768, 0, 1, 0, 2, 0, 0, 0];
        assert!(buffer_srv(&typed, bytes * 3).is_ok());
        assert!(buffer_srv(&typed, bytes * 3 - 1).is_err());
    }
    for format in [0, 27, 39, 40, 71, 98] {
        assert!(buffer_srv(&[format, 1, 5768, 0, 0, 0, 1, 0, 0, 0], 64).is_err());
    }
    assert!(buffer_srv(&[41, 1, 5768, 0, u32::MAX, u32::MAX, 1, 0, 0, 0], 64).is_err());
}

#[test]
fn residency_priority_validates_entire_batch_before_changes_and_expires_on_release() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let id = img.gs + 0x800;
    sys.gpu12.objects[Target as usize] = Object {
        address: id,
        refs: 1,
    };
    let objects = img.stack - 256;
    let values = objects + 16;
    img.put64(objects, id).unwrap();
    img.put64(objects + 8, id).unwrap();
    put_words(&mut img, values, &[0x78000001, 0xa001abcd]).unwrap();
    let g = &mut sys.gpu12;
    assert_eq!(g.residency_priority(&img, 1, objects, values), 0);
    assert_eq!(g.memory.priorities[&id], 0x78000001);
    assert_eq!(g.residency_priority(&img, 2, objects, values), 0);
    assert_eq!(g.memory.priorities[&id], 0xa001abcd);
    img.put64(objects + 8, u64::MAX).unwrap();
    assert_eq!(g.residency_priority(&img, 2, objects, values), INVALID);
    assert_eq!(
        g.residency_priority(&img, 1, objects, u64::MAX - 1),
        INVALID
    );
    assert_eq!(g.residency_priority(&img, 1, u64::MAX - 1, values), INVALID);
    assert_eq!(g.memory.priorities[&id], 0xa001abcd);
    let mut cpu = Cpu::default();
    cpu.gpr[1] = id;
    assert_eq!(sys.d3d12("Release", &cpu, &mut img).unwrap(), 0);
    assert!(sys.gpu12.memory.priorities.is_empty());
    assert_eq!(
        sys.gpu12.residency_priority(&img, 1, objects, values),
        INVALID
    );
}

#[test]
fn texture_heaps_only_allow_exclusive_default_classes() {
    let parse = |kind, flags| Description::parse([65536, 0, kind, 0, 0, 1, 1, 0, 0, 0, flags, 0]);
    for class in [ONLY_NON_RT_DS, ONLY_RT_DS] {
        for flags in [class, class | NOT_ZEROED] {
            assert!(parse(DEFAULT, flags).unwrap().textures());
            assert!(parse(UPLOAD, flags).is_none());
            assert!(parse(READBACK, flags).is_none());
            assert!(Description::committed(ALIGN, [DEFAULT, 0, 0, 1, 1], flags, 0).is_none());
        }
    }
    assert!(parse(DEFAULT, 4).unwrap().textures());
    for invalid in [0xc4, ONLY_RT_DS | 1, ONLY_NON_RT_DS | 0x800] {
        assert!(parse(DEFAULT, invalid).is_none());
    }
}

#[test]
fn custom_heaps_behave_like_the_type_with_their_properties() {
    let heap = |props, state| Description::committed(ALIGN, props, 0, state).map(|d| d.props);
    for (page, pool, state, kind) in [
        (1, 1, 0, DEFAULT),
        (1, 2, 0, DEFAULT),
        (2, 1, 0, UPLOAD),
        (3, 1, 0, READBACK),
        (3, 1, COPY_DEST, READBACK),
        (3, 1, GENERIC_READ, UPLOAD),
    ] {
        let props = heap([CUSTOM, page, pool, 1, 1], state).unwrap();
        assert_eq!(props, [kind, page, pool, 1, 1]);
        assert_eq!(asked_heap(props), [CUSTOM, page, pool, 1, 1]);
    }
    assert_eq!(asked_heap([READBACK, 0, 0, 1, 1])[0], READBACK);
    for (kind, page, pool) in [
        (CUSTOM, 0, 1),
        (CUSTOM, 1, 0),
        (CUSTOM, 3, 2),
        (DEFAULT, 1, 1),
        (5, 0, 0),
    ] {
        assert_eq!(heap([kind, page, pool, 1, 1], 0), None);
    }
}

#[test]
fn common_buffer_creation_keeps_fixed_heap_access() {
    for (kind, fixed, wrong) in [
        (UPLOAD, GENERIC_READ, COPY_DEST),
        (READBACK, COPY_DEST, GENERIC_READ),
    ] {
        assert_eq!(initial_state(kind, 0, 0), Some(fixed));
        assert_eq!(initial_state(kind, 0, fixed), Some(fixed));
        assert_eq!(initial_state(kind, 0, wrong), None);
        assert_eq!(initial_state(kind, 4, 0), None);
        assert_eq!(
            initial_state(kind, DENY_SHADER_RESOURCE, fixed),
            Some(fixed)
        );
        assert!(!state_ok(kind, 0, 0));
    }
    assert_eq!(initial_state(UPLOAD, 0, COPY_SOURCE), Some(GENERIC_READ));
    assert_eq!(initial_state(READBACK, 0, COPY_SOURCE), None);
    assert_eq!(initial_state(DEFAULT, DENY_SHADER_RESOURCE, 0), Some(0));
    assert_eq!(initial_state(DEFAULT, 0, STREAM_OUT), Some(STREAM_OUT));
    assert_eq!(initial_state(DEFAULT, 0, 0), Some(0));
    assert_eq!(initial_state(DEFAULT, 4, 8), Some(8));
    assert_eq!(initial_state(DEFAULT, 0, 8), None);
    assert_eq!(initial_state(0, 0, 0), None);
}

struct Block {
    desc: Description,
    raw: *mut c_void,
    gpu: u64,
    guest: u64,
    refs: u32,
    children: u32,
    // Readback aliases share both the guest mapping and the GPU write history.
    dirty: std::cell::Cell<Option<(u64, u64)>>,
}

struct Region {
    block: u64,
    offset: u64,
    len: u64,
    desc: [u32; 13],
    refs: u32,
    maps: std::sync::Arc<directory::Maps>,
    serial: u64,
    state: u32,
    promoted: bool,
    touched: bool,
    checks: input::Checks,
}

/// The range of a readback heap that one submission wrote.
struct Written {
    block: u64,
    raw: *mut c_void,
    start: u64,
    end: u64,
}

impl Region {
    fn described(&self) -> [u32; 14] {
        layout::answered(self.desc)
    }

    fn range(&self, off: u64, len: u64) -> bool {
        len != 0 && off <= self.len && len <= self.len - off
    }
}

impl Block {
    fn publish(&self, raw: *mut c_void, img: &mut Image, start: u64, end: u64) -> Result<()> {
        let len = (end - start) as usize;
        let p = img.writable(self.guest + start, len)?;
        self.read_into(raw, start, img.mem[p..p + len].as_mut_ptr(), len)
    }

    fn read_into(&self, raw: *mut c_void, start: u64, dst: *mut u8, len: usize) -> Result<()> {
        vk(
            unsafe { black_heap_read12(raw, self.raw, start, dst, len) },
            "readback map",
        )?;
        self.dirty.set(None);
        Ok(())
    }

    fn mark(&self, off: u64, len: u64) {
        let end = off + len;
        let range = self
            .dirty
            .get()
            .map_or((off, end), |(start, stop)| (start.min(off), stop.max(end)));
        self.dirty.set(Some(range));
    }
}

#[derive(Default, Clone, Copy)]
pub(super) struct Reference {
    handle: u64,
    serial: u64,
}

pub(super) struct UploadSlice {
    reference: Reference,
    offset: u64,
    size: u64,
}

impl UploadSlice {
    pub(super) fn read<'a>(&self, memory: &Memory, image: &'a dyn Guest) -> Result<&'a [u8]> {
        let r = memory
            .regions
            .get(&self.reference.handle)
            .filter(|r| r.serial == self.reference.serial)
            .ok_or("stale D3D12 indirect argument buffer")?;
        let address = memory.blocks[&r.block].guest + r.offset + self.offset;
        image.bytes(address, self.size as usize)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Operation {
    Transition(Reference, u32, u32),
    Immediate(immediate::Immediate),
    Fill(uav::Fill),
    Copy {
        dst: Reference,
        to: u64,
        src: Reference,
        from: u64,
        len: u64,
    },
    Texture {
        buffer: Reference,
        offset: u64,
        pitch: u32,
        mip: u32,
        len: u64,
        upload: bool,
    },
}

impl Operation {
    pub fn texture(&self) -> bool {
        matches!(self, Self::Texture { .. })
    }
}

#[derive(Default)]
pub(super) struct Memory {
    // Each command looks up several blocks and regions.
    blocks: Numbers<u64, Block>,
    // The heap of each chunk of storage. All of them are here, in address order.
    parents: BTreeMap<u64, u64>,
    virtual_buffers: std::collections::BTreeSet<u64>,
    prepared: BTreeMap<u32, (Description, *mut c_void)>,
    reserved: BTreeMap<u64, tiles::Reserved>,
    pub(super) textures: std::collections::BTreeSet<(u64, u64, u64)>,
    // The memory of heaps that hold textures only, shared by their images.
    image_heaps: BTreeMap<u64, *mut c_void>,
    // This backend keeps allocations live until release and does not schedule eviction.
    pub(super) priorities: BTreeMap<u64, u32>,
    regions: Numbers<u64, Region>,
    addresses: std::collections::BTreeSet<(u64, u64)>,
    pub(super) inputs: addresses::Inputs,
    touched: Vec<u64>,
    readback_writes: Vec<u64>,
    /// Ranges that the older batch of a rotation writes, and those that a
    /// finished one wrote but the program has not received yet.
    // One part for each batch in flight, oldest first.
    held_reads: std::collections::VecDeque<Vec<Written>>,
    settled_reads: Vec<Written>,
    pub(super) bytes: u64,
    peak: u64,
    upload_fallback: Option<u64>,
    created: u64,
    released: u64,
    next: u64,
    serial: u64,
}

impl Memory {
    // Includes virtual texture heap ranges. Never use the sum of D3D12
    // address ranges as a hard limit on the physical Vulkan allocations.
    fn account(&mut self, desc: Description, event: &str) {
        let prior = self.peak;
        if event == "release" {
            self.bytes -= desc.size;
            self.released += 1;
        } else {
            self.bytes += desc.size;
            self.peak = self.peak.max(self.bytes);
            self.created += 1;
        }
        if self.peak >> 28 != prior >> 28
            || self.bytes == 0 && self.peak >= 1 << 28
            || std::env::var_os("BLACK_HEAP_TRACE").is_some()
        {
            eprintln!(
                "compat heap12 {event} kind={} size={} flags={:#x} live={} peak={} created={} released={} buffers={} textures={}",
                desc.props[0],
                desc.size,
                desc.flags,
                self.bytes,
                self.peak,
                self.created,
                self.released,
                self.regions.len(),
                self.textures.len()
            );
        }
    }

    // Publish at completion even for a late Map: another submission may
    // already be writing the next slot of a shared readback buffer by then.
    fn completed_readbacks(&mut self) -> impl Iterator<Item = &Block> {
        let blocks = &self.blocks;
        self.readback_writes
            .drain(..)
            .filter_map(move |id| blocks.get(&id))
    }

    /// The submission that wrote these ranges becomes the older one.
    pub(super) fn hold_readbacks(&mut self) {
        let mut held = vec![];
        for id in self.readback_writes.drain(..) {
            if let Some(b) = self.blocks.get(&id)
                && let Some((start, end)) = b.dirty.take()
            {
                held.push(Written {
                    block: id,
                    raw: b.raw,
                    start,
                    end,
                });
            }
        }
        self.held_reads.push_back(held);
    }

    /// The oldest batch is over.
    pub(super) fn settle_readbacks(&mut self) {
        self.settled_reads
            .extend(self.held_reads.pop_front().into_iter().flatten());
    }

    pub(super) fn settle_all_readbacks(&mut self) {
        self.settled_reads
            .extend(self.held_reads.drain(..).flatten());
    }

    fn deliver(&mut self, mut target: impl FnMut(u64, usize) -> Result<*mut u8>) -> Result<()> {
        for w in self.settled_reads.drain(..) {
            // The program may have released the heap or reused its address.
            let Some(b) = self.blocks.get(&w.block).filter(|b| b.raw == w.raw) else {
                continue;
            };
            let len = (w.end - w.start) as usize;
            let dst = target(b.guest + w.start, len)?;
            vk(
                unsafe { black_heap_settled12(b.raw, w.start, dst, len) },
                "readback map",
            )?;
        }
        Ok(())
    }

    pub(super) fn publish_readbacks(
        &mut self,
        raw: *mut c_void,
        img: &mut Image,
        idle: bool,
    ) -> Result<()> {
        self.deliver(|at, len| {
            let p = img.writable(at, len)?;
            Ok(img.mem[p..p + len].as_mut_ptr())
        })?;
        if !idle {
            return Ok(());
        }
        for block in self.completed_readbacks() {
            if let Some((start, end)) = block.dirty.get() {
                block.publish(raw, img, start, end)?;
            }
        }
        Ok(())
    }

    pub(super) fn publish_native(
        &mut self,
        raw: *mut c_void,
        ctx: &crate::vm::fast::Context,
        idle: bool,
    ) -> Result<()> {
        self.deliver(|at, len| {
            ctx.write(at, len)
                .ok_or_else(|| "unwritable D3D12 readback".into())
        })?;
        if !idle {
            return Ok(());
        }
        for block in self.completed_readbacks() {
            if let Some((start, end)) = block.dirty.get() {
                let len = (end - start) as usize;
                let dst = ctx
                    .write(block.guest + start, len)
                    .ok_or("unwritable D3D12 readback")?;
                block.read_into(raw, start, dst, len)?;
            }
        }
        Ok(())
    }

    pub(super) fn dxil_buffer(
        &mut self,
        handle: u64,
        serial: u64,
        offset: u64,
        bytes: u64,
        writable: bool,
    ) -> Result<(*const c_void, u64, u32)> {
        let root = handle == 0;
        let (id, offset) = if root {
            let (base, id) = self
                .address_range(offset, bytes.max(1))
                .ok_or("unknown D3D12 GPU address")?;
            (id, offset - base)
        } else {
            (handle, offset)
        };
        let stale = if writable {
            "stale D3D12 buffer UAV or incompatible state"
        } else {
            "stale D3D12 buffer SRV or incompatible heap or state"
        };
        let r = self
            .regions
            .get(&id)
            .filter(|r| root || r.serial == serial)
            .ok_or(stale)?;
        let bytes = if bytes == 0 {
            r.len.saturating_sub(offset)
        } else {
            bytes
        };
        if self.blocks[&r.block].desc.props[0] != DEFAULT
            || !r.range(offset, bytes)
            || !writable && !root && r.desc[12] & 8 != 0
        {
            return Err("invalid D3D12 DXIL buffer access".into());
        }
        let size = u32::try_from(bytes).map_err(|_| "D3D12 DXIL buffer too large")?;
        let state = if writable {
            8
        } else if r.state & 0xc0 != 0 {
            r.state & 0xc0
        } else if root && r.state & 1 != 0 {
            1
        } else {
            0x40
        };
        let reference = Reference {
            handle: id,
            serial: r.serial,
        };
        let (block, region) = self
            .access(reference, state, state, false)
            .map_err(|_| stale)?;
        let start = region.offset + offset;
        if writable {
            region.checks.write(start, bytes, None);
        }
        Ok((block.raw, start, size))
    }

    pub(super) fn srv_serial(&self, handle: u64, view: &[u32; 10]) -> Result<u64> {
        Ok(self.srv_region(handle, view)?.0.serial)
    }

    fn srv_region(&self, handle: u64, view: &[u32; 10]) -> Result<(&Region, u64, u64)> {
        let Some(region) = self.regions.get(&handle) else {
            return Err(format!(
                "Unknown D3D12 SRV resource format={} dimension={}",
                view[0], view[1]
            ));
        };
        if self.blocks[&region.block].desc.props[0] == READBACK || region.desc[12] & 8 != 0 {
            return Err("D3D12 buffer does not allow shader resource views".into());
        }
        let (offset, bytes) = buffer_srv(view, region.len)?;
        Ok((region, offset, bytes))
    }

    /// How often the program still holds a buffer or a heap.
    pub(super) fn references(&self, id: u64) -> Option<u32> {
        let region = self.regions.get(&id).map(|r| r.refs);
        region.or_else(|| self.blocks.get(&id).map(|b| b.refs))
    }

    pub fn owns(&self, kind: Kind, id: u64) -> bool {
        if kind == Resource {
            self.regions.contains_key(&id)
        } else {
            self.blocks.get(&id).is_some_and(|b| b.refs != 0)
        }
    }
    /// Where a buffer lies, with its end. An empty view can begin there.
    pub(super) fn addresses_of(&self, id: u64) -> Option<std::ops::RangeInclusive<u64>> {
        let len = self.regions.get(&id)?.len;
        let start = self.address(id);
        Some(start..=start + len)
    }
    pub fn address(&self, id: u64) -> u64 {
        let r = &self.regions[&id];
        self.blocks[&r.block].gpu + r.offset
    }
    fn address_range(&self, addr: u64, len: u64) -> Option<(u64, u64)> {
        // A shorter alias may start inside a longer placement. Stop at the heap boundary.
        for &(base, id) in self.addresses.range(..=(addr, u64::MAX)).rev() {
            let r = &self.regions[&id];
            let heap = &self.blocks[&r.block];
            if addr >= heap.gpu + heap.desc.size {
                break;
            }
            if r.range(addr - base, len) {
                return Some((base, id));
            }
        }
        None
    }
    /// The address, length and handle of a buffer that holds this range.
    pub(super) fn covering(&self, addr: u64, len: u64) -> Option<(u64, u64, u64)> {
        let (base, id) = self.address_range(addr, len)?;
        Some((base, self.regions[&id].len, id))
    }
    /// How many bytes the buffer at this address has from there on.
    pub(super) fn held(&self, addr: u64) -> Option<u64> {
        let (base, id) = self.address_range(addr, 1)?;
        Some(self.regions[&id].len - (addr - base))
    }
    pub fn locate(&self, addr: u64, len: u64, align: u64) -> bool {
        addr.is_multiple_of(align)
            && self.address_range(addr, len).is_some_and(|(_, id)| {
                self.blocks[&self.regions[&id].block].desc.props[0] != READBACK
            })
    }
    pub(super) fn upload_slice(&self, handle: u64, offset: u64, size: u64) -> Result<UploadSlice> {
        let reference = self.reference(handle)?;
        let region = &self.regions[&handle];
        if self.blocks[&region.block].desc.props[0] != UPLOAD {
            return Err("D3D12 indirect arguments require an upload buffer".into());
        }
        if !offset.is_multiple_of(4) || !region.range(offset, size) {
            return Err("D3D12 indirect argument range".into());
        }
        Ok(UploadSlice {
            reference,
            offset,
            size,
        })
    }
    /// Changes whenever the guest creates a buffer.
    pub(super) fn buffers_made(&self) -> u64 {
        self.serial
    }
    fn reference(&self, handle: u64) -> Result<Reference> {
        let r = self.regions.get(&handle).ok_or("invalid D3D12 buffer")?;
        Ok(Reference {
            handle,
            serial: r.serial,
        })
    }
    pub fn transition(&self, handle: u64, before: u32, after: u32) -> Result<Option<Operation>> {
        let reference = self.reference(handle)?;
        let r = &self.regions[&handle];
        let kind = self.blocks[&r.block].desc.props[0];
        // The access of an upload or readback heap never changes, so a move between states
        // that it already allows has no effect.
        let fixed = |state: u32| match kind {
            UPLOAD => state & !GENERIC_READ == 0,
            READBACK => state == 0 || state == COPY_DEST,
            _ => false,
        };
        if fixed(before) && fixed(after) {
            return Ok(None);
        }
        // Windows does not compare the states with the uses that the buffer allows, and
        // without a layout they only order accesses. Any use is checked by itself.
        let known =
            |state: u32| state & !GENERIC_READ == 0 || matches!(state, 8 | COPY_DEST | STREAM_OUT);
        if kind != DEFAULT || before == after || !known(before) || !known(after) {
            return Err(format!(
                "invalid D3D12 buffer transition heap={kind} flags={:#x} before={before:#x} after={after:#x}",
                r.desc[12]
            ));
        }
        Ok(Some(Operation::Transition(reference, before, after)))
    }
    pub fn texture_copy(
        &self,
        handle: u64,
        offset: u64,
        pitch: u32,
        len: u64,
        mip: u32,
        upload: bool,
    ) -> Result<Operation> {
        let buffer = self.reference(handle)?;
        let r = &self.regions[&handle];
        let kind = self.blocks[&r.block].desc.props[0];
        if !r.range(offset, len) || kind != if upload { UPLOAD } else { READBACK } {
            return Err("invalid D3D12 texture buffer".into());
        }
        Ok(Operation::Texture {
            mip,
            buffer,
            offset,
            pitch,
            len,
            upload,
        })
    }
    pub(super) fn query_destination(
        &self,
        handle: u64,
        offset: u64,
        len: u64,
    ) -> Result<Reference> {
        let dst = self.reference(handle)?;
        let r = &self.regions[&handle];
        if !offset.is_multiple_of(8)
            || !r.range(offset, len)
            || self.blocks[&r.block].desc.props[0] == UPLOAD
        {
            return Err("invalid D3D12 ResolveQueryData destination".into());
        }
        Ok(dst)
    }

    pub(super) fn write_query(
        &mut self,
        dst: Reference,
        offset: u64,
        len: u64,
        resolve: impl FnOnce(*mut c_void, u64) -> Result<()>,
    ) -> Result<()> {
        let (heap, region) = self.access(dst, COPY_DEST, COPY_DEST, false)?;
        let start = region.offset + offset;
        resolve(heap.raw, start)?;
        if heap.desc.props[0] == READBACK {
            heap.mark(region.offset + offset, len);
        } else {
            region.checks.write(start, len, None);
        }
        Ok(())
    }

    pub fn copy(&self, img: &Image, cpu: &Cpu, whole: bool) -> Result<Operation> {
        let [out, b, c] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if whole {
            return self.copy_buffer(out, b, None);
        }
        let p = cpu.gpr[4].checked_add(40).ok_or("D3D12 copy stack")?;
        self.copy_buffer(out, c, Some([b, img.read64(p)?, img.read64(p + 8)?]))
    }

    pub(super) fn copy_buffer(
        &self,
        out: u64,
        source: u64,
        region: Option<[u64; 3]>,
    ) -> Result<Operation> {
        let dst = self.reference(out)?;
        let src = self.reference(source)?;
        let d = &self.regions[&out];
        let s = &self.regions[&src.handle];
        let (to, from, len) = if let Some([to, from, len]) = region {
            (to, from, len)
        } else {
            if s.len != d.len {
                return Err("D3D12 resource size mismatch".into());
            }
            (0, 0, d.len)
        };
        if dst.handle == src.handle
            || self.blocks[&d.block].desc.props[0] == UPLOAD
            || self.blocks[&s.block].desc.props[0] == READBACK
            || !s.range(from, len)
            || !d.range(to, len)
        {
            return Err("D3D12 buffer copy out of range or invalid access".into());
        }
        Ok(Operation::Copy {
            dst,
            to,
            src,
            from,
            len,
        })
    }

    /// The range behind a descriptor of a bound heap. Its state only matters
    /// when a shader selects it, and the recorded barriers cover that.
    pub(super) fn resident_buffer(
        &self,
        handle: u64,
        serial: u64,
        offset: u64,
        bytes: u64,
    ) -> Result<(*const c_void, u64, u32)> {
        let (id, offset) = if handle == 0 {
            let (base, id) = self
                .address_range(offset, bytes.max(1))
                .ok_or("unknown D3D12 GPU address")?;
            (id, offset - base)
        } else {
            (handle, offset)
        };
        let r = self
            .regions
            .get(&id)
            .filter(|r| handle == 0 || r.serial == serial)
            .ok_or("expired D3D12 buffer view")?;
        let bytes = if bytes == 0 {
            r.len.saturating_sub(offset)
        } else {
            bytes
        };
        let block = &self.blocks[&r.block];
        if block.raw.is_null() {
            return Err(UNBACKED.into());
        }
        if block.desc.props[0] != DEFAULT || !r.range(offset, bytes) {
            return Err("invalid D3D12 buffer view".into());
        }
        let size = u32::try_from(bytes).map_err(|_| "D3D12 DXIL buffer too large")?;
        Ok((block.raw, r.offset + offset, size))
    }

    /// The heap behind an upload buffer that the GPU reads in place. A view with
    /// `skew` can start at any element.
    pub(super) fn direct_upload(
        &self,
        id: u64,
        offset: u64,
        skew: bool,
    ) -> Option<(*const c_void, u64)> {
        let r = self.regions.get(&id)?;
        let raw = self.blocks[&r.block].raw;
        let at = r.offset + offset;
        (unsafe { black_upload_direct12(raw, at, skew.into()) } != 0)
            .then_some((raw.cast_const(), at))
    }

    fn access(
        &mut self,
        reference: Reference,
        before: u32,
        after: u32,
        explicit: bool,
    ) -> Result<(&Block, &mut Region)> {
        let r = self
            .regions
            .get_mut(&reference.handle)
            .filter(|r| r.serial == reference.serial)
            .ok_or(if !explicit && matches!(before, 1 | 2) {
                "released D3D12 input buffer"
            } else {
                "released D3D12 copy buffer"
            })?;
        let block = &self.blocks[&r.block];
        if !explicit
            && block.raw.is_null()
            && self.reserved.contains_key(&reference.handle)
            && !matches!(before, COPY_SOURCE | COPY_DEST)
        {
            return Err("paged D3D12 buffer requires a resident GPU range".into());
        }
        if block.desc.props[0] == DEFAULT {
            let read = !explicit && before != 0 && before & !GENERIC_READ == 0;
            // Windows compares neither StateBefore nor a use with the tracked state.
            // Vulkan dependencies follow the recorded accesses.
            if !r.touched {
                r.touched = true;
                self.touched.push(reference.handle);
            }
            if explicit || r.state == 0 {
                r.state = after;
                r.promoted = read;
            } else if r.promoted {
                r.state |= after;
            }
        } else if block.desc.props[0] == READBACK && !explicit && block.dirty.get().is_none() {
            self.readback_writes.push(r.block);
        }
        Ok((block, r))
    }

    pub fn decay(&mut self) {
        for id in self.touched.drain(..) {
            let r = self.regions.get_mut(&id).unwrap();
            r.promoted = false;
            r.touched = false;
            r.state = 0;
        }
    }

    #[cfg(feature = "lab")]
    pub(super) fn readback(&mut self, op: &Operation) -> Result<&mut [u8]> {
        let Operation::Texture {
            buffer,
            offset,
            len,
            upload: false,
            ..
        } = *op
        else {
            return Err("invalid D3D12 readback destination".into());
        };
        let (heap, region) = self.access(buffer, 0, 0, false)?;
        if heap.desc.props[0] != READBACK || !region.range(offset, len) {
            return Err("invalid D3D12 readback range".into());
        }
        let ptr = unsafe { black_lab_readback12(heap.raw, region.offset + offset, len as usize) };
        if ptr.is_null() {
            return Err("unmapped D3D12 readback".into());
        }
        heap.mark(region.offset + offset, len);
        // The buffer is coherent, mapped for the lifetime of its heap, and idle during remote execution.
        Ok(unsafe { std::slice::from_raw_parts_mut(ptr, len as usize) })
    }

    #[cfg(feature = "lab")]
    pub(super) fn texture_data<'a>(
        &self,
        img: &'a dyn Guest,
        op: &Operation,
    ) -> Result<Option<(&'a [u8], usize, u32)>> {
        let Operation::Texture {
            buffer,
            offset,
            pitch,
            len,
            upload: true,
            mip,
        } = *op
        else {
            return Ok(None);
        };
        let r = self
            .regions
            .get(&buffer.handle)
            .filter(|r| r.serial == buffer.serial)
            .ok_or("expired D3D12 texture upload")?;
        let block = &self.blocks[&r.block];
        let data = img.bytes(block.guest + r.offset + offset, len as usize)?;
        Ok(Some((data, pitch as usize, mip)))
    }
    pub fn execute(
        &mut self,
        raw: *mut c_void,
        img: &dyn Guest,
        op: &Operation,
        texture_state: u32,
        surface: *mut c_void,
    ) -> Result<bool> {
        match *op {
            Operation::Transition(id, before, after) => {
                self.access(id, before, after, true)?;
                return Ok(false);
            }
            Operation::Immediate(write) => write.execute(raw, self)?,
            Operation::Fill(fill) => fill.execute(raw, self)?,
            Operation::Copy {
                dst,
                to,
                src,
                from,
                len,
            } => {
                let (s, r) = self.access(src, COPY_SOURCE, COPY_SOURCE, false)?;
                let input = r.offset + from;
                let upload = if s.desc.props[0] == UPLOAD {
                    Some(img.bytes(s.guest + input, len as usize)?)
                } else {
                    None
                };
                let source = s.raw;
                let (d, w) = self.access(dst, COPY_DEST, COPY_DEST, false)?;
                if source.is_null() || d.raw.is_null() {
                    let output = w.offset + to;
                    if d.desc.props[0] == READBACK {
                        d.mark(output, len);
                    } else {
                        w.checks.write(output, len, None);
                    }
                    self.page_copy(raw, (dst.handle, output), (src.handle, input), len, upload)?;
                    return Ok(true);
                }
                vk(
                    unsafe {
                        black_heap_copy12(
                            raw,
                            d.raw,
                            w.offset + to,
                            source,
                            input,
                            len,
                            upload.map_or(std::ptr::null(), <[u8]>::as_ptr),
                        )
                    },
                    "buffer copy",
                )?;
                if d.desc.props[0] == READBACK {
                    d.mark(w.offset + to, len);
                } else {
                    w.checks.write(w.offset + to, len, upload);
                }
            }
            Operation::Texture {
                mip,
                buffer,
                offset,
                pitch,
                len,
                upload,
            } => {
                if !texture_copy_state(texture_state, upload) {
                    return Err(format!(
                        "D3D12 texture copy state effective={texture_state:#x} upload={upload} mip={mip}"
                    ));
                }
                let (h, r) = self.access(buffer, 0, 0, false)?;
                let start = r.offset + offset;
                let data = if upload {
                    img.bytes(h.guest + start, len as usize)?.as_ptr()
                } else {
                    std::ptr::null()
                };
                vk(
                    unsafe {
                        if mip == 0 {
                            black_surface_texture12(raw, surface, h.raw, start, pitch, data)
                        } else {
                            black_surface_mip12(raw, surface, h.raw, start, pitch, data, mip)
                        }
                    },
                    "texture transfer",
                )?;
                if !upload {
                    h.mark(start, len);
                }
            }
        }
        Ok(true)
    }
}

fn texture_copy_state(state: u32, upload: bool) -> bool {
    if upload {
        state == COPY_DEST
    } else {
        state & COPY_SOURCE != 0 && state & !GENERIC_READ == 0
    }
}

#[test]
fn texture_copy_accepts_combined_reads_but_requires_exclusive_writes() {
    for state in [COPY_SOURCE, COPY_SOURCE | 0x80, GENERIC_READ] {
        assert!(texture_copy_state(state, false));
        assert!(!texture_copy_state(state, true));
    }
    for state in [
        0,
        0x80,
        COPY_DEST | COPY_SOURCE,
        RENDER_TARGET | COPY_SOURCE,
    ] {
        assert!(!texture_copy_state(state, false));
        assert!(!texture_copy_state(state, true));
    }
    assert!(texture_copy_state(COPY_DEST, true));
    assert!(!texture_copy_state(COPY_DEST, false));
}

fn check_iid(img: &mut Image, iid: u64, out: u64, kind: Kind) -> Result<bool> {
    if out != 0 {
        img.put64(out, 0)?;
    }
    if iid == 0 {
        return Ok(false);
    }
    let p = img.offset(iid, 16)?;
    Ok(kind.supports(u128::from_le_bytes(img.mem[p..p + 16].try_into().unwrap())))
}

impl Graphics {
    pub(super) fn owns_residency(&self, handle: u64) -> bool {
        if self.queries.owns(handle) {
            return true;
        }
        if self.memory.reserved.contains_key(&handle) {
            return false;
        }
        if let Some(block) = self.memory.blocks.get(&handle) {
            return block.refs != 0 || self.memory.regions.contains_key(&handle);
        }
        if let Some(surface) = self.surfaces.get(&handle) {
            return surface.committed();
        }
        let target = self.objects[Target as usize];
        (target.refs != 0 && target.address == handle)
            || self.roots.heap_references(handle).is_some()
    }

    pub(super) fn residency_priority(
        &mut self,
        img: &Image,
        count: u32,
        objects: u64,
        priorities: u64,
    ) -> u64 {
        let n = count as usize;
        if n == 0 {
            return 0;
        }
        if objects == 0 || priorities == 0 {
            return INVALID;
        }
        let (Ok(h), Ok(p)) = (img.offset(objects, n * 8), img.offset(priorities, n * 4)) else {
            return INVALID;
        };
        let handles = img.mem[h..h + n * 8]
            .as_chunks::<8>()
            .0
            .iter()
            .copied()
            .map(u64::from_le_bytes);
        if !handles.clone().all(|id| id != 0 && self.owns_residency(id)) {
            return INVALID;
        }
        let values = img.mem[p..p + n * 4]
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(u32::from_le_bytes);
        for (id, value) in handles.zip(values) {
            if self.memory.priorities.insert(id, value) == Some(value) {
                continue;
            }
            if let Some(block) = self.memory.blocks.get(&id) {
                let apply = |raw| unsafe {
                    black_priority12(self.raw, raw, std::ptr::null_mut(), value);
                };
                if !block.raw.is_null() {
                    apply(block.raw);
                } else {
                    for span in self.memory.storage_keys(block) {
                        apply(self.memory.blocks[&span].raw);
                    }
                }
                let images = (id, 0, 0)..=(id, u64::MAX, u64::MAX);
                for &(_, _, image) in self.memory.textures.range(images) {
                    self.prioritize_surface(image, value);
                }
            } else if self.surfaces.contains_key(&id) {
                self.prioritize_surface(id, value);
            }
        }
        0
    }

    fn prioritize_surface(&self, id: u64, priority: u32) {
        let surface = &self.surfaces[&id];
        for i in 0..surface.layers {
            let raw = self.surfaces[&surface.layer_handle(i).unwrap()].raw;
            unsafe { black_priority12(self.raw, std::ptr::null_mut(), raw, priority) };
        }
    }

    fn memory_child(&mut self, add: bool) -> Result<()> {
        let refs = &mut self.objects[Device as usize].refs;
        *refs = if add {
            refs.checked_add(1)
        } else {
            refs.checked_sub(1)
        }
        .ok_or("D3D12 memory device reference count")?;
        Ok(())
    }
}

const MAP_FAILED: i32 = -5;

impl Memory {
    fn upload_storage(
        &mut self,
        status: i32,
        size: u64,
        raw: *mut c_void,
        separate: impl FnOnce() -> *mut c_void,
    ) -> *mut c_void {
        if matches!(status, 0 | MAP_FAILED) {
            return raw;
        }
        let storage = separate();
        if !storage.is_null() && self.upload_fallback.is_none() {
            self.upload_fallback = Some(size);
            eprintln!(
                "compat D3D12 host-visible heap uses separate storage size={size} status={status}"
            );
        }
        storage
    }
}

#[test]
fn a_separate_upload_reports_only_the_first_successful_fallback() {
    let mut mem = Memory::default();
    let none = std::ptr::null_mut();
    let block = std::ptr::dangling_mut();
    assert_eq!(
        mem.upload_storage(0, 65536, block, || unreachable!()),
        block
    );
    assert_eq!(
        mem.upload_storage(MAP_FAILED, 65536, none, || unreachable!()),
        none
    );
    assert_eq!(mem.upload_storage(-8, 65536, none, || none), none);
    assert_eq!(mem.upload_fallback, None);
    assert_eq!(mem.upload_storage(-8, 131072, none, || block), block);
    assert_eq!(mem.upload_storage(-8, 262144, none, || block), block);
    assert_eq!(mem.upload_fallback, Some(131072));
}

impl System {
    fn allocate_block12(
        &mut self,
        img: &mut Image,
        desc: Description,
        committed_len: Option<u64>,
    ) -> Result<Option<Block>> {
        let placed = committed_len.is_none();
        let mem = &mut self.gpu12.memory;
        let prepared = mem.prepared_block(img.tid);
        let kind = desc.props[0];
        let Some((gpu, next)) = mem.next_range(desc) else {
            if let Some((_, raw)) = prepared
                && !raw.is_null()
            {
                unsafe { black_heap_release12(self.gpu12.raw, raw) };
            }
            return Ok(None);
        };
        let lazy = placed && desc.lazy(self.gpu12.raw);
        let virtual_only = desc.size > 1 << 30 && !placed && kind == DEFAULT;
        let direct = !lazy && desc.direct(self.gpu12.raw);
        let raw = if let Some((expected, raw)) = prepared {
            if expected != desc {
                if !raw.is_null() {
                    unsafe { black_heap_release12(self.gpu12.raw, raw) };
                }
                return Err("D3D12 heap description changed during creation".into());
            }
            raw
        } else if virtual_only {
            unsafe { tiles::black_reserved_buffer12(self.gpu12.raw, desc.size) }
        } else {
            if !mem.available(desc) {
                return Ok(None);
            }
            // Texture-only heaps account for virtual ranges. Images own their storage.
            if desc.textures() || lazy || direct {
                std::ptr::null_mut()
            } else {
                desc.create(self.gpu12.raw)
            }
        };
        if !virtual_only && !lazy && !direct && !desc.textures() && raw.is_null() {
            return Ok(None);
        }
        let (guest, raw) = if kind == DEFAULT || lazy {
            (0, raw)
        } else if let Some(storage) =
            self.guest_storage12(img, desc, raw, committed_len.unwrap_or(desc.size))?
        {
            storage
        } else {
            return Ok(None);
        };
        let mem = &mut self.gpu12.memory;
        mem.next = next;
        if !virtual_only {
            mem.account(desc, if placed { "heap" } else { "committed" });
        }
        Ok(Some(Block {
            desc,
            raw,
            gpu,
            guest,
            refs: u32::from(placed),
            children: 0,
            dirty: Default::default(),
        }))
    }

    // A direct host-visible heap has no separate storage yet. Try mapping only once we
    // have a real guest range, whether for a whole heap or a placed span.
    fn guest_storage12(
        &mut self,
        img: &mut Image,
        desc: Description,
        mut raw: *mut c_void,
        bytes: u64,
    ) -> Result<Option<(u64, *mut c_void)>> {
        if raw.is_null() {
            let mut guest = 0;
            self.trim_uploads12(img)?;
            // Only a committed resource owns its padding exclusively. Keep
            // the full GPU address range and heap accounting, but map just
            // the buffer for shared mappings. Explicit heaps can have aliases.
            raw =
                self.host_piece12(img, desc.props[0], bytes.next_multiple_of(4096), &mut guest)?;
            if raw.is_null() {
                raw = unsafe {
                    black_host_reuse12(self.gpu12.raw, desc.props[0], desc.size, &mut guest)
                };
            }
            if guest != 0 {
                return Ok(Some((guest, raw)));
            }
        }
        let guest = match self.virtual_alloc(img, 0, desc.size, 0x3000, 4) {
            Ok(ptr) if ptr != 0 => ptr,
            result => {
                if !raw.is_null() {
                    unsafe { black_heap_release12(self.gpu12.raw, raw) };
                }
                result?;
                return Ok(None);
            }
        };
        if raw.is_null() {
            // Without room for a mapping the block keeps separate storage.
            let status = self.map_host12(img, desc.props[0], guest, desc.size, &mut raw);
            if status == MAP_FAILED {
                // A failed placed map leaves the address range undefined.
                // Only retry with independent storage and a fresh reservation.
                if self.virtual_free(img, guest, 0, 0x8000)? != 1 {
                    return Ok(None);
                }
                let separate = desc.create(self.gpu12.raw);
                if separate.is_null() {
                    return Ok(None);
                }
                return self.guest_storage12(img, desc, separate, bytes);
            }
            raw = self
                .gpu12
                .memory
                .upload_storage(status, desc.size, raw, || desc.create(self.gpu12.raw));
            if raw.is_null() {
                self.virtual_free(img, guest, 0, 0x8000)?;
                return Ok(None);
            }
        }
        Ok(Some((guest, raw)))
    }

    fn map_host12(
        &self,
        img: &mut Image,
        kind: u32,
        guest: u64,
        size: u64,
        raw: &mut *mut c_void,
    ) -> i32 {
        let at = img.mem.offset(guest);
        let host = img.mem[at..at + size as usize].as_mut_ptr();
        unsafe { black_host_place12(self.gpu12.raw, kind, host.cast(), size, raw) }
    }

    /// Takes a small host-visible buffer from a block that several share, null without one.
    fn host_piece12(
        &mut self,
        img: &mut Image,
        kind: u32,
        size: u64,
        guest: &mut u64,
    ) -> Result<*mut c_void> {
        let gpu = self.gpu12.raw;
        let shared = unsafe { black_upload_shared12(gpu, size) };
        if shared == 0 {
            return Ok(std::ptr::null_mut());
        }
        let raw = unsafe { black_host_piece12(gpu, kind, size, guest) };
        if !raw.is_null() {
            return Ok(raw);
        }
        let range = self.virtual_alloc(img, 0, shared, 0x3000, 4)?;
        if range == 0 {
            return Ok(raw);
        }
        let mut block = std::ptr::null_mut();
        if self.map_host12(img, kind, range, shared, &mut block) != 0
            || unsafe { black_upload_park12(gpu, block, range) } == 0
        {
            if !block.is_null() {
                unsafe { black_heap_release12(gpu, block) };
            }
            self.virtual_free(img, range, 0, 0x8000)?;
            return Ok(std::ptr::null_mut());
        }
        unsafe {
            black_heap_release12(gpu, block);
            Ok(black_host_piece12(gpu, kind, size, guest))
        }
    }

    pub(super) fn heap12(&mut self, img: &mut Image, ptr: u64, iid: u64, out: u64) -> Result<u64> {
        let status = self.create_heap12(img, ptr, iid, out)?;
        if (status as i32) < 0 && self.rejected_buffers != 0 {
            self.rejected_buffers -= 1;
            let desc = words::<12>(img, ptr).ok().map(|mut d| {
                d[7] = 0;
                d[11] = 0;
                d
            });
            eprintln!("compat D3D12 heap rejected status={status:#x} desc={desc:x?}");
        }
        Ok(status)
    }

    fn create_heap12(&mut self, img: &mut Image, ptr: u64, iid: u64, out: u64) -> Result<u64> {
        if !check_iid(img, iid, out, MemoryHeap)? {
            return Ok(NO_INTERFACE);
        }
        let Some(desc) = words(img, ptr).ok().and_then(Description::parse) else {
            return Ok(INVALID);
        };

        if out == 0 {
            return Ok(1);
        }
        let Some(block) = self.allocate_block12(img, desc, None)? else {
            return Ok(OUT_OF_MEMORY);
        };
        let handle = self.child12(img, MemoryHeap, iid, out)?;
        self.gpu12.memory_child(true)?;
        let (home, bytes) = Default::default();
        (self.gpu12.directory).describe(handle, &block.desc.words(), home, bytes);
        (self.gpu12.directory).loosen(handle, block.desc.size);
        self.gpu12.memory.blocks.insert(handle, block);
        Ok(0)
    }

    pub(super) fn placed12(
        &mut self,
        img: &mut Image,
        cpu: &Cpu,
        args: ResourceArgs,
    ) -> Result<u64> {
        let mut desc = words(img, cpu.gpr[9])?;
        let status = if matches!(desc[0], 2..=4) {
            self.place_texture12(img, cpu.gpr[2], cpu.gpr[8], desc, args)?
        } else {
            self.allocate12(img, cpu, true, desc, args)?
        };
        if (status as i32) < 0 && self.rejected_buffers != 0 {
            self.rejected_buffers -= 1;
            let offset = cpu.gpr[8];
            let heap = self
                .gpu12
                .memory
                .blocks
                .get(&cpu.gpr[2])
                .filter(|h| h.refs != 0)
                .map(|h| (h.desc.props[0], h.desc.size, h.desc.flags));
            desc[1] = 0;
            eprintln!(
                "compat D3D12 placed rejected status={status:#x} heap={heap:x?} offset={offset:#x} state={:#x} clear={} desc={desc:x?}",
                args.state,
                args.clear != 0
            );
        }
        Ok(status)
    }

    fn place_texture12(
        &mut self,
        img: &mut Image,
        key: u64,
        offset: u64,
        desc: [u32; 13],
        args: ResourceArgs,
    ) -> Result<u64> {
        if args.out != 0 {
            img.put64(args.out, 0)?;
        }
        let mem = &self.gpu12.memory;
        let Some(block) = mem.blocks.get(&key).filter(|b| b.refs != 0) else {
            return Ok(INVALID);
        };
        let heap = block.desc;
        let deny = if desc[12] & 3 != 0 { 0x40 } else { 0x80 };
        if heap.props[0] != DEFAULT || heap.flags & deny != 0 {
            return Ok(INVALID);
        }
        let asked = layout::placed(desc, heap.align);
        let Some((bytes, align)) = layout::allocation(&asked) else {
            return Ok(INVALID);
        };
        if align > heap.align
            || !offset.is_multiple_of(align)
            || offset > heap.size
            || bytes > heap.size - offset
        {
            return Ok(INVALID);
        }
        if mem.textures.len() >= 1 << 20 {
            return Ok(OUT_OF_MEMORY);
        }
        let placement = (key, offset);
        let gpu = self.gpu12.raw;
        // A program that ignores the reported size keeps private memory.
        let reserved = layout::reservation(&asked, Some(gpu))
            .map(|r| r.0)
            .filter(|n| *n <= heap.size - offset)
            .unwrap_or(bytes);
        if heap.textures() {
            let shared = self
                .gpu12
                .memory
                .image_heaps
                .entry(key)
                .or_insert(std::ptr::null_mut());
            vk(
                unsafe { black_image_place12(gpu, shared, heap.size, offset, reserved) },
                "place texture",
            )?;
        }
        let status =
            self.create_surface12(img, args, desc, heap.props, heap.flags, Some(placement));
        unsafe { black_image_place12(gpu, std::ptr::null_mut(), 0, 0, 0) };
        let status = status?;
        if status == 0 {
            let image = img.read64(args.out)?;
            if let Some(&priority) = self.gpu12.memory.priorities.get(&key) {
                self.gpu12.prioritize_surface(image, priority);
            }
            let mem = &mut self.gpu12.memory;
            mem.textures.insert((key, offset, image));
            mem.blocks.get_mut(&key).unwrap().children += 1;
        }
        Ok(status)
    }

    pub(super) fn unplace_texture12(
        &mut self,
        img: &mut Image,
        placement: (u64, u64),
        handle: u64,
    ) -> Result<()> {
        let mem = &mut self.gpu12.memory;
        mem.textures.remove(&(placement.0, placement.1, handle));
        mem.blocks.get_mut(&placement.0).unwrap().children -= 1;
        self.release_block12(img, placement.0)
    }

    pub(super) fn allocate12(
        &mut self,
        img: &mut Image,
        cpu: &Cpu,
        placed: bool,
        desc: [u32; 13],
        args: ResourceArgs,
    ) -> Result<u64> {
        self.allocate_buffer12(img, cpu, placed, false, desc, args)
    }

    fn allocate_buffer12(
        &mut self,
        img: &mut Image,
        cpu: &Cpu,
        placed: bool,
        reserved: bool,
        mut desc: [u32; 13],
        ResourceArgs {
            state,
            clear,
            iid,
            out,
        }: ResourceArgs,
    ) -> Result<u64> {
        let [b, c] = [cpu.gpr[2], cpu.gpr[8]];
        if !check_iid(img, iid, out, Resource)? {
            return Ok(NO_INTERFACE);
        }
        if desc[0] != 1 || clear != 0 {
            return Ok(INVALID);
        }
        let Some((bytes, align)) = layout::allocation(&desc) else {
            return Ok(INVALID);
        };
        let mem = &self.gpu12.memory;
        let (heap, offset) = if placed {
            let Some(h) = mem.blocks.get(&b).filter(|h| h.refs > 0) else {
                return Ok(INVALID);
            };
            if h.desc.textures()
                || !c.is_multiple_of(align)
                || c > h.desc.size
                || bytes > h.desc.size - c
            {
                return Ok(INVALID);
            }
            (h.desc, c)
        } else if reserved {
            (
                Description::committed(bytes, [DEFAULT, 0, 0, 1, 1], 0, 0).unwrap(),
                0,
            )
        } else {
            let Some(heap) = words(img, b)
                .ok()
                .and_then(|props| Description::committed(bytes, props, c as u32, state))
            else {
                return Ok(INVALID);
            };
            (heap, 0)
        };
        let kind = heap.props[0];
        let Some(state) = initial_state(kind, desc[12], state) else {
            return Ok(INVALID);
        };
        if !reserved && bytes > 1 << 30 || mem.regions.len() >= 1 << 20 {
            return Ok(OUT_OF_MEMORY);
        }
        if out == 0 {
            return Ok(1);
        }
        let (key, offset) = if placed {
            let Some(span) = self.placed_backing12(img, b, offset, bytes)? else {
                return Ok(OUT_OF_MEMORY);
            };
            span
        } else {
            (0, offset)
        };
        let len = u64::from(desc[4]) | (u64::from(desc[5]) << 32);
        let block = if placed {
            None
        } else {
            let Some(block) = self.allocate_block12(img, heap, Some(len))? else {
                return Ok(OUT_OF_MEMORY);
            };
            Some(block)
        };
        let id = self.child12(img, Resource, iid, out)?;
        self.gpu12.memory_child(true)?;
        let key = if placed { key } else { id };
        let g = &mut self.gpu12;
        let m = &mut g.memory;
        if reserved && bytes > 1 << 30 {
            m.virtual_buffers.insert(key);
        }
        if let Some(block) = block {
            m.blocks.insert(key, block);
        }
        let owner = if placed { b } else { key };
        m.blocks.get_mut(&owner).unwrap().children += 1;
        let h = &m.blocks[&key];
        let writes = (kind == UPLOAD).then(|| g.uploads.writes.clone());
        let maps = std::sync::Arc::new(directory::Maps::new(writes));
        let gpu = h.gpu + offset;
        desc[1] = 0;
        m.serial += 1;
        m.addresses.insert((gpu, id));
        m.regions.insert(
            id,
            Region {
                block: key,
                offset,
                len,
                desc,
                refs: 1,
                maps: maps.clone(),
                serial: m.serial,
                state,
                promoted: false,
                touched: false,
                checks: input::Checks::default(),
            },
        );
        if placed && std::env::var_os("BLACK_HEAP_TRACE").is_some() {
            eprintln!(
                "compat heap12 placed kind={kind} size={len} offset={c} live={} peak={}",
                m.bytes, m.peak
            );
        }
        let mut upload = 0;
        if kind == UPLOAD {
            upload = g.uploads.add(
                id,
                Buffer {
                    handle: id,
                    address: h.guest + offset,
                    size: len as usize,
                    srv_serial: (desc[12] & 8 == 0).then_some(m.serial),
                    home: (*IN_PLACE && !h.raw.is_null() && offset + len <= u32::MAX.into())
                        .then_some((h.raw as usize, offset)),
                },
                gpu,
            );
        }
        let home = if reserved {
            directory::Home::Nowhere
        } else {
            h.desc.home()
        };
        let bytes = match kind {
            DEFAULT => directory::Bytes::Hidden,
            UPLOAD => directory::Bytes::Written(h.guest + offset, len, maps),
            READBACK => directory::Bytes::Read(h.guest + offset, len, maps),
            _ => directory::Bytes::Unknown,
        };
        let described = m.regions[&id].described();
        g.directory.describe(id, &described, home, bytes);
        if !reserved {
            let own = if placed { 0 } else { h.desc.size };
            g.directory.loosen(id, own);
        }
        let buffers = &g.converter.index.buffers;
        buffers.add(gpu, id, &m.blocks[&key], &m.regions[&id], upload);
        Ok(0)
    }

    fn release_block12(&mut self, img: &mut Image, key: u64) -> Result<()> {
        let m = &mut self.gpu12.memory;
        let key = m.parents.get(&key).copied().unwrap_or(key);
        let block = &m.blocks[&key];
        if block.refs != 0 || block.children != 0 {
            return Ok(());
        }
        let spans = m.storage_keys(block);
        let block = m.blocks.remove(&key).unwrap();
        m.priorities.remove(&key);
        if let Some(shared) = m.image_heaps.remove(&key) {
            unsafe { black_image_heap_release12(self.gpu12.raw, shared) };
        }
        let m = &mut self.gpu12.memory;
        if !m.virtual_buffers.remove(&key) {
            m.account(block.desc, "release");
        }
        for span in spans {
            let m = &mut self.gpu12.memory;
            m.parents.remove(&span);
            let mut storage = m.blocks.remove(&span).unwrap();
            if block.guest != 0 {
                // This mapping belongs to the parent reservation.
                storage.guest = 0;
            }
            self.free_storage12(img, storage)?;
        }
        self.free_storage12(img, block)?;
        self.free(key);
        Ok(())
    }

    pub(super) fn memory_call12(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [id, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let g = &mut self.gpu12;
        // An open batch has not reached the device, so its copies cannot be ready.
        if op == "Map"
            && g.pending
            && !g.open
            && !g.queue.busy()
            && g.memory
                .regions
                .get(&id)
                .is_some_and(|r| g.memory.blocks[&r.block].dirty.get().is_some())
        {
            g.complete(false)?;
        }
        // A list that stopped halfway has written part of its results.
        let settled = g.settled();
        let m = &mut g.memory;
        let Some(r) = m.regions.get_mut(&id) else {
            let h = m.blocks.get_mut(&id).ok_or("D3D12 heap handle")?;
            match op {
                "GetDesc" => {
                    put_words(img, b, &h.desc.words())?;
                    return Ok(b);
                }
                "AddRef" => {
                    h.refs = h
                        .refs
                        .checked_add(1)
                        .ok_or("D3D12 heap reference overflow")?
                }
                "Release" => h.refs -= 1,
                _ => return Ok(INVALID),
            }
            let refs = h.refs;
            if refs == 0 {
                g.names.remove(&id);
                g.memory_child(false)?;
                self.release_block12(img, id)?;
            }
            return Ok(refs as u64);
        };
        let h = &m.blocks[&r.block];
        let gpu = h.gpu + r.offset;
        let kind = h.desc.props[0];
        match op {
            "GetDesc" => {
                put_words(img, b, &r.described())?;
                return Ok(b);
            }
            "GetHeapProperties" if m.reserved.contains_key(&id) => return Ok(INVALID),
            "GetHeapProperties" => {
                if b != 0 {
                    put_words(img, b, &asked_heap(h.desc.props))?;
                }
                if c != 0 {
                    put32(img, c, h.desc.flags)?;
                }
                return Ok(0);
            }
            "Map" | "Unmap" => {
                let map = op == "Map";
                if kind == DEFAULT || b as u32 != 0 {
                    return Ok(INVALID);
                }
                if c != 0 {
                    let start = img.read64(c)?;
                    let end = img.read64(c + 8)?;
                    if start > end || end > r.len || (!map && kind == READBACK && start != end) {
                        return Ok(INVALID);
                    }
                }
                if map {
                    let addr = h.guest + r.offset;
                    // Map only establishes the CPU address. A pending copy is
                    // published through readback_writes at fence completion.
                    if kind == READBACK
                        && settled
                        && let Some((start, end)) = h.dirty.get()
                    {
                        h.publish(g.raw, img, start, end)?;
                    }
                    if d != 0 {
                        img.put64(d, addr)?;
                    }
                    r.maps.begin().ok_or("D3D12 map count")?;
                } else {
                    r.maps.end().ok_or("D3D12 unbalanced Unmap")?;
                }
                return Ok(0);
            }
            "AddRef" => {
                r.refs = r
                    .refs
                    .checked_add(1)
                    .ok_or("D3D12 buffer reference overflow")?
            }
            "Release" => r.refs -= 1,
            _ => return Ok(INVALID),
        }
        let refs = r.refs;
        if refs == 0 {
            let key = r.block;
            if kind == UPLOAD {
                while r.maps.end().is_some() {}
                let slot = g.uploads.remove(id, gpu);
                g.pipeline.invalidate();
                unsafe {
                    black_gpu_release_upload12(g.raw, slot);
                }
            }
            m.addresses.remove(&(gpu, id));
            g.converter.index.buffers.remove(gpu, id);
            m.regions.remove(&id);
            g.pipeline.forget();
            let owner = m.parents.get(&key).unwrap_or(&key);
            m.blocks.get_mut(owner).unwrap().children -= 1;
            g.names.remove(&id);
            g.memory_child(false)?;
            if key != id {
                self.free(id);
            }
            self.release_tiles12(img, id)?;
            self.release_block12(img, key)?;
        }
        Ok(refs as u64)
    }
}

#[test]
fn releasing_a_shorter_alias_restores_the_full_gpu_address_range() {
    let mut memory = Memory::uav_fixture();
    memory.regions.get_mut(&2).unwrap().block = 1;
    memory.addresses.extend([(ALIGN, 1), (ALIGN, 2)]);
    assert_eq!(memory.address_range(ALIGN, 4), Some((ALIGN, 2)));
    assert_eq!(memory.address_range(ALIGN + 4096, 8), Some((ALIGN, 1)));
    memory.addresses.remove(&(ALIGN, 2));
    assert_eq!(memory.address_range(ALIGN, 4), Some((ALIGN, 1)));
    assert_eq!(memory.address_range(ALIGN + 8192, 1), None);
}

#[test]
fn dxil_buffers_check_generation_and_resolve_root_addresses() -> Result<()> {
    let mut m = Memory::uav_fixture();
    m.addresses.insert((ALIGN, 1));
    let serial = m.regions[&1].serial;
    assert!(m.dxil_buffer(1, serial - 1, 0, 4, true).is_err());
    assert!(m.dxil_buffer(0, 0, ALIGN + 8192, 0, true).is_err());
    assert!(m.dxil_buffer(1, serial, 8191, 2, true).is_err());
    assert!(m.dxil_buffer(4, m.regions[&4].serial, 0, 4, false).is_err());
    assert!(m.touched.is_empty());
    let (_, start, len) = m.dxil_buffer(0, 0, ALIGN + 128, 0, true)?;
    assert_eq!((start, len), (128, 8192 - 128));
    assert!(m.dxil_buffer(1, serial, 0, 4, false).is_ok());
    // Windows writes a buffer that did not ask for it.
    assert!(m.dxil_buffer(3, m.regions[&3].serial, 0, 4, true).is_ok());
    Ok(())
}
