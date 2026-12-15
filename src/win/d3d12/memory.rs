use super::*;
mod immediate;
mod input;
mod uav;
pub(super) use input::Span;
#[cfg(any(test, feature = "ssbo-dxil"))]
pub(super) use uav::resolve::StorageRange;
#[cfg(any(test, feature = "ssbo-dxil"))]
pub(super) use uav::resolve::{BufferLimits, BufferRequest};

const DEFAULT: u32 = 1;
const UPLOAD: u32 = 2;
const READBACK: u32 = 3;
const ALIGN: u64 = 65536;
const NOT_ZEROED: u32 = 0x1000;
const ONLY_NON_RT_DS: u32 = 0x44;
const ONLY_RT_DS: u32 = 0x84;
const INVALID: u64 = 0x80070057;
const OUT_OF_MEMORY: u64 = 0x8007000e;
const NO_INTERFACE: u64 = 0x80004002;

unsafe extern "C" {
    pub(super) fn black_heap_create12(
        g: *mut c_void,
        kind: u32,
        size: u64,
        zero: i32,
        out: *mut *mut c_void,
    ) -> i32;
    pub(super) fn black_heap_release12(g: *mut c_void, h: *mut c_void);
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
    fn black_heap_read12(g: *mut c_void, h: *mut c_void, off: u64, dst: *mut u8, len: usize)
    -> i32;
}

#[derive(Clone, Copy)]
struct Description {
    size: u64,
    align: u64,
    props: [u32; 5],
    flags: u32,
}

impl Description {
    fn textures(self) -> bool {
        matches!(self.flags & !NOT_ZEROED, ONLY_NON_RT_DS | ONLY_RT_DS)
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
        if size == 0
            || high != 0
            || !matches!(align, ALIGN | 4194304)
            || !matches!(kind, DEFAULT | UPLOAD | READBACK)
            || page != 0
            || pool != 0
            || creation > 1
            || visible > 1
            || (flags & !(0xc0 | NOT_ZEROED) != 0
                && !(kind == DEFAULT && matches!(flags & !NOT_ZEROED, ONLY_NON_RT_DS | ONLY_RT_DS)))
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
    fn committed(size: u64, props: [u32; 5], flags: u32) -> Option<Self> {
        let [kind, page, pool, creation, visible] = props;
        if flags & !NOT_ZEROED != 0 {
            return None;
        }
        Self::parse([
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
        ])
    }
    fn write(self, img: &mut Image, out: u64) -> Result<u64> {
        let p = img.writable(out, 48)?;
        img.mem[p..p + 48].fill(0);
        img.put64(out, self.size)?;
        put_words(img, out + 8, &self.props)?;
        img.put64(out + 32, self.align)?;
        put32(img, out + 40, self.flags)?;
        Ok(out)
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

fn state_ok(kind: u32, flags: u32, state: u32) -> bool {
    match kind {
        UPLOAD => flags == 0 && state == GENERIC_READ,
        READBACK => flags == 0 && state == COPY_DEST,
        DEFAULT => {
            flags & !4 == 0
                && (state & !GENERIC_READ == 0 || state == COPY_DEST || flags == 4 && state == 8)
        }
        _ => false,
    }
}

fn initial_state(kind: u32, flags: u32, state: u32) -> Option<u32> {
    // Buffers have no layout. COMMON at creation still inherits the heap's fixed access.
    let state = match (kind, state) {
        (UPLOAD, 0) => GENERIC_READ,
        (READBACK, 0) => COPY_DEST,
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
        (0, 4..=2048, 0) if stride.is_multiple_of(4) => Some(u64::from(stride)),
        (
            2..=4
            | 6..=8
            | 10..=14
            | 16..=18
            | 24..=26
            | 28
            | 30..=32
            | 34..=38
            | 41..=43
            | 49..=52
            | 54
            | 56..=59
            | 61..=64,
            0,
            0,
        ) => layout::transfer_len(format, 1, 1, 16),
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
    for stride in [0, 3, 6, 2052] {
        structured[7] = stride;
        assert!(buffer_srv(&structured, 8192).is_err());
    }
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
            assert!(Description::committed(ALIGN, [DEFAULT, 0, 0, 1, 1], flags).is_none());
        }
    }
    for invalid in [4, 0xc4, ONLY_RT_DS | 1, ONLY_NON_RT_DS | 0x800] {
        assert!(parse(DEFAULT, invalid).is_none());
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
        assert!(!state_ok(kind, 0, 0));
    }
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
}

struct Region {
    block: u64,
    offset: u64,
    len: u64,
    desc: [u32; 13],
    refs: u32,
    maps: u32,
    serial: u64,
    state: u32,
    promoted: bool,
    touched: bool,
    checks: input::Checks,
    dirty: Option<(u64, u64)>,
}

impl Region {
    fn range(&self, off: u64, len: u64) -> bool {
        len != 0 && off <= self.len && len <= self.len - off
    }
    fn mark(&mut self, off: u64, len: u64) {
        let end = off + len;
        self.dirty = Some(
            self.dirty
                .map_or((off, end), |(start, stop)| (start.min(off), stop.max(end))),
        );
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
    pub(super) fn read<'a>(&self, memory: &Memory, image: &'a Image) -> Result<&'a [u8]> {
        let r = memory
            .regions
            .get(&self.reference.handle)
            .filter(|r| r.serial == self.reference.serial)
            .ok_or("stale D3D12 indirect argument buffer")?;
        let address = memory.blocks[&r.block].guest + r.offset + self.offset;
        let p = image.offset(address, self.size as usize)?;
        Ok(&image.mem[p..p + self.size as usize])
    }
}

#[derive(Clone, Copy)]
pub(super) enum Operation {
    Transition(Reference, u32, u32),
    Immediate(immediate::Immediate),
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
    blocks: BTreeMap<u64, Block>,
    texture_ranges: BTreeMap<(u64, u64), u64>,
    // This backend keeps allocations live until release and does not schedule eviction.
    pub(super) priorities: BTreeMap<u64, u32>,
    regions: BTreeMap<u64, Region>,
    addresses: BTreeMap<u64, u64>,
    touched: Vec<u64>,
    pub(super) bytes: u64,
    next: u64,
    serial: u64,
}

impl Memory {
    pub(super) fn texture_flags(&self, heap: u64) -> u32 {
        self.blocks[&heap].desc.flags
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

    pub fn owns(&self, kind: Kind, id: u64) -> bool {
        if kind == Resource {
            self.regions.contains_key(&id)
        } else {
            self.blocks.get(&id).is_some_and(|b| b.refs != 0)
        }
    }
    pub fn address(&self, id: u64) -> u64 {
        let r = &self.regions[&id];
        self.blocks[&r.block].gpu + r.offset
    }
    pub fn locate(&self, addr: u64, len: u64, align: u64) -> bool {
        let Some((&start, id)) = self.addresses.range(..=addr).next_back() else {
            return false;
        };
        let r = &self.regions[id];
        addr.is_multiple_of(align)
            && r.range(addr - start, len)
            && self.blocks[&r.block].desc.props[0] != READBACK
    }
    fn available(&self, base: u64, bytes: u64) -> bool {
        let Some((&addr, id)) = self.addresses.range(..base + bytes).next_back() else {
            return true;
        };
        addr + self.regions[id].len <= base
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
    fn reference(&self, handle: u64) -> Result<Reference> {
        let r = self.regions.get(&handle).ok_or("invalid D3D12 buffer")?;
        Ok(Reference {
            handle,
            serial: r.serial,
        })
    }
    pub fn transition(&self, handle: u64, before: u32, after: u32) -> Result<Operation> {
        let reference = self.reference(handle)?;
        let r = &self.regions[&handle];
        let kind = self.blocks[&r.block].desc.props[0];
        if kind != DEFAULT
            || before == after
            || !state_ok(kind, r.desc[12], before)
            || !state_ok(kind, r.desc[12], after)
        {
            return Err("invalid D3D12 buffer transition".into());
        }
        Ok(Operation::Transition(reference, before, after))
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
            region.mark(offset, len);
        } else {
            region.checks.write(start, len, None);
        }
        Ok(())
    }

    pub fn copy(&self, img: &Image, cpu: &Cpu, whole: bool) -> Result<Operation> {
        let [out, b, c] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let dst = self.reference(out)?;
        let src = self.reference(if whole { b } else { c })?;
        let d = &self.regions[&out];
        let s = &self.regions[&src.handle];
        let (to, from, len) = if whole {
            if s.len != d.len {
                return Err("D3D12 resource size mismatch".into());
            }
            (0, 0, d.len)
        } else {
            let p = cpu.gpr[4].checked_add(40).ok_or("D3D12 copy stack")?;
            (b, img.read64(p)?, img.read64(p + 8)?)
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
        if block.desc.props[0] == DEFAULT {
            let read = !explicit && before != 0 && before & !GENERIC_READ == 0;
            if r.state != 0
                && r.state != before
                && !(read && (r.promoted || r.state & before == before))
            {
                return Err("D3D12 buffer state mismatch".into());
            }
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
        } else if block.desc.props[0] == READBACK && r.maps != 0 {
            return Err("D3D12 readback buffer still mapped".into());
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
        region.mark(offset, len);
        // The buffer is coherent, mapped for the lifetime of its heap, and idle during remote execution.
        Ok(unsafe { std::slice::from_raw_parts_mut(ptr, len as usize) })
    }

    #[cfg(feature = "lab")]
    pub(super) fn texture_data<'a>(
        &self,
        img: &'a Image,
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
        let p = img.offset(block.guest + r.offset + offset, len as usize)?;
        Ok(Some((&img.mem[p..p + len as usize], pitch as usize, mip)))
    }
    pub fn execute(
        &mut self,
        raw: *mut c_void,
        img: &Image,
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
                    let p = img.offset(s.guest + input, len as usize)?;
                    Some(&img.mem[p..p + len as usize])
                } else {
                    None
                };
                let source = s.raw;
                let (d, w) = self.access(dst, COPY_DEST, COPY_DEST, false)?;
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
                    w.mark(to, len);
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
                    img.mem[img.offset(h.guest + start, len as usize)?..].as_ptr()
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
                    r.mark(offset, len);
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
    Ok(u128::from_le_bytes(img.mem[p..p + 16].try_into().unwrap()) == kind.iid())
}

impl Graphics {
    fn owns_residency(&self, handle: u64) -> bool {
        if self.queries.owns(handle) {
            return true;
        }
        if let Some(block) = self.memory.blocks.get(&handle) {
            return block.refs != 0 || self.memory.regions.contains_key(&handle);
        }
        if let Some(surface) = self.surfaces.get(&handle) {
            return surface.committed();
        }
        let target = self.objects[Target as usize];
        (target.refs != 0 && target.address == handle) || self.roots.descriptor_heap(handle)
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
        self.memory.priorities.extend(handles.zip(values));
        0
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

impl System {
    fn allocate_block12(
        &mut self,
        img: &mut Image,
        desc: Description,
        placed: bool,
    ) -> Result<Option<Block>> {
        let mem = &self.gpu12.memory;
        if mem.blocks.len() >= 1024 || desc.size > (2 << 30) - mem.bytes || desc.size > 1 << 30 {
            return Ok(None);
        }
        let mut raw = std::ptr::null_mut();
        let kind = desc.props[0];
        // Texture-only heaps account for virtual ranges. Vulkan images own their storage.
        if !desc.textures() {
            let rc = unsafe {
                black_heap_create12(
                    self.gpu12.raw,
                    kind,
                    desc.size,
                    (desc.flags & NOT_ZEROED == 0) as i32,
                    &mut raw,
                )
            };
            if rc != 0 {
                return Ok(None);
            }
        }
        let guest = if kind == DEFAULT {
            0
        } else {
            match self.virtual_alloc(img, 0, desc.size, 0x3000, 4) {
                Ok(ptr) if ptr != 0 => ptr,
                result => {
                    unsafe { black_heap_release12(self.gpu12.raw, raw) };
                    result?;
                    return Ok(None);
                }
            }
        };
        let mem = &mut self.gpu12.memory;
        let gpu = (mem.next.max(1 << 36)).next_multiple_of(desc.align);
        mem.next = gpu + desc.size;
        mem.bytes += desc.size;
        Ok(Some(Block {
            desc,
            raw,
            gpu,
            guest,
            refs: u32::from(placed),
            children: 0,
        }))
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
        if desc.size > 1 << 30 {
            return Ok(OUT_OF_MEMORY);
        }
        if out == 0 {
            return Ok(1);
        }
        let Some(block) = self.allocate_block12(img, desc, true)? else {
            return Ok(OUT_OF_MEMORY);
        };
        let handle = self.child12(img, MemoryHeap, iid, out)?;
        self.gpu12.memory_child(true)?;
        self.gpu12.memory.blocks.insert(handle, block);
        Ok(0)
    }

    pub(super) fn placed12(&mut self, img: &mut Image, cpu: &Cpu) -> Result<u64> {
        let mut desc = words(img, cpu.gpr[9])?;
        let args = ResourceArgs::read(img, cpu, false)?;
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
        let required = if desc[12] & 3 != 0 {
            ONLY_RT_DS
        } else {
            ONLY_NON_RT_DS
        };
        if heap.flags & !NOT_ZEROED != required {
            return Ok(INVALID);
        }
        let Some((bytes, align)) = layout::allocation(&desc) else {
            return Ok(INVALID);
        };
        if align > heap.align
            || !offset.is_multiple_of(align)
            || offset > heap.size
            || bytes > heap.size - offset
        {
            return Ok(INVALID);
        }
        let end = offset + bytes;
        if mem
            .texture_ranges
            .range((key, 0)..(key, end))
            .next_back()
            .is_some_and(|(_, &last)| last > offset)
        {
            return Ok(0x80004001);
        }
        if mem.texture_ranges.len() >= 16384 {
            return Ok(OUT_OF_MEMORY);
        }
        let placement = (key, offset);
        let status = self.create_surface12(img, args, desc, heap.props, Some(placement))?;
        if status == 0 {
            let mem = &mut self.gpu12.memory;
            mem.texture_ranges.insert(placement, end);
            mem.blocks.get_mut(&key).unwrap().children += 1;
        }
        Ok(status)
    }

    pub(super) fn unplace_texture12(
        &mut self,
        img: &mut Image,
        placement: (u64, u64),
    ) -> Result<()> {
        let mem = &mut self.gpu12.memory;
        mem.texture_ranges.remove(&placement);
        mem.blocks.get_mut(&placement.0).unwrap().children -= 1;
        self.release_block12(img, placement.0)
    }

    pub(super) fn allocate12(
        &mut self,
        img: &mut Image,
        cpu: &Cpu,
        placed: bool,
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
            if !mem.available(h.gpu + c, bytes) {
                return Ok(0x80004001);
            }
            (h.desc, c)
        } else {
            let Some(heap) = words(img, b)
                .ok()
                .and_then(|props| Description::committed(bytes, props, c as u32))
            else {
                return Ok(INVALID);
            };
            (heap, 0)
        };
        let kind = heap.props[0];
        let Some(state) = initial_state(kind, desc[12], state) else {
            return Ok(INVALID);
        };
        if bytes > 1 << 30
            || mem.regions.len() >= 16384
            || kind == UPLOAD && (bytes > 64 << 20 || self.gpu12.uploads.handles.len() >= 512)
        {
            return Ok(OUT_OF_MEMORY);
        }
        if out == 0 {
            return Ok(1);
        }
        let block = if placed {
            None
        } else {
            let Some(block) = self.allocate_block12(img, heap, false)? else {
                return Ok(OUT_OF_MEMORY);
            };
            Some(block)
        };
        let id = self.child12(img, Resource, iid, out)?;
        self.gpu12.memory_child(true)?;
        let key = if placed { b } else { id };
        let g = &mut self.gpu12;
        let m = &mut g.memory;
        if let Some(block) = block {
            m.blocks.insert(key, block);
        }
        let h = m.blocks.get_mut(&key).unwrap();
        h.children += 1;
        let len = desc[4] as u64;
        let gpu = h.gpu + offset;
        desc[1] = 0;
        m.serial += 1;
        m.addresses.insert(gpu, id);
        m.regions.insert(
            id,
            Region {
                block: key,
                offset,
                len,
                desc,
                refs: 1,
                maps: 0,
                serial: m.serial,
                state,
                promoted: false,
                touched: false,
                checks: input::Checks::default(),
                dirty: None,
            },
        );
        if kind == UPLOAD {
            g.uploads.add(
                id,
                Buffer {
                    address: h.guest + offset,
                    size: len as usize,
                    srv_serial: (desc[12] & 8 == 0).then_some(m.serial),
                },
                gpu,
            );
        }
        Ok(0)
    }

    fn release_block12(&mut self, img: &mut Image, key: u64) -> Result<()> {
        let m = &mut self.gpu12.memory;
        let block = &m.blocks[&key];
        if block.refs != 0 || block.children != 0 {
            return Ok(());
        }
        let block = m.blocks.remove(&key).unwrap();
        m.priorities.remove(&key);
        m.bytes -= block.desc.size;
        if !block.raw.is_null() {
            unsafe { black_heap_release12(self.gpu12.raw, block.raw) };
        }
        if block.guest != 0 {
            self.virtual_free(img, block.guest, 0, 0x8000)?;
        }
        self.free(key);
        Ok(())
    }

    pub(super) fn memory_call12(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [id, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let g = &mut self.gpu12;
        if op == "Map" && g.pending && g.memory.regions.get(&id).is_some_and(|r| r.dirty.is_some())
        {
            g.complete(false)?;
        }
        let m = &mut g.memory;
        let Some(r) = m.regions.get_mut(&id) else {
            let h = m.blocks.get_mut(&id).ok_or("D3D12 heap handle")?;
            match op {
                "GetDesc" => return h.desc.write(img, b),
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
                img.writable(b, 56)?;
                put_words(img, b, &r.desc)?;
                put32(img, b + 52, 0)?;
                return Ok(b);
            }
            "GetHeapProperties" => {
                if b != 0 {
                    put_words(img, b, &h.desc.props)?;
                }
                if c != 0 {
                    put32(img, c, h.desc.flags)?;
                }
                return Ok(0);
            }
            "Map" | "Unmap" => {
                let map = op == "Map";
                if map && d != 0 {
                    img.put64(d, 0)?;
                }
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
                    if kind == READBACK
                        && let Some((start, end)) = r.dirty
                    {
                        if g.pending {
                            return Ok(0x887a000a);
                        }
                        let len = (end - start) as usize;
                        let p = img.writable(addr + start, len)?;
                        vk(
                            unsafe {
                                black_heap_read12(
                                    g.raw,
                                    h.raw,
                                    r.offset + start,
                                    img.mem[p..p + len].as_mut_ptr(),
                                    len,
                                )
                            },
                            "readback map",
                        )?;
                        r.dirty = None;
                    }
                    if d != 0 {
                        img.put64(d, addr)?;
                    }
                    r.maps = r.maps.checked_add(1).ok_or("D3D12 map count")?;
                    if kind == UPLOAD {
                        g.uploads.mapped += u32::from(r.maps == 1);
                        g.pipeline.invalidate();
                    }
                } else {
                    if r.maps == 0 {
                        return Err("D3D12 unbalanced Unmap".into());
                    }
                    r.maps -= 1;
                    if kind == UPLOAD {
                        g.uploads.mapped -= u32::from(r.maps == 0);
                    }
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
                let u = &mut g.uploads;
                let slot = u.handles.remove(&id).unwrap();
                u.mapped -= u32::from(r.maps != 0);
                u.addresses.remove(&gpu);
                u.slots[slot as usize - 1] = None;
                u.free.push(slot);
                g.pipeline.invalidate();
                unsafe {
                    black_gpu_buffer_release(g.raw, slot);
                }
            }
            m.addresses.remove(&gpu);
            m.regions.remove(&id);
            m.blocks.get_mut(&key).unwrap().children -= 1;
            g.names.remove(&id);
            g.memory_child(false)?;
            if key != id {
                self.free(id);
            }
            self.release_block12(img, key)?;
        }
        Ok(refs as u64)
    }
}
