mod arguments;
mod creation;
mod layout;
mod library;
mod pages;
mod pipelines;
pub(super) mod stats;
pub(in crate::win) use creation::Drafts;
pub(super) use creation::Kit;
pub(super) use pages::{Copies, Seen};
pub(super) use pipelines::PsoTable;
mod sampling;
mod unpack;
use super::*;
use crate::hash::Numbers;
use layout::{Layout, Parameter};
#[cfg(feature = "ssbo-dxil")]
pub(super) use sampling::buffer_uav::StoragePlan;
#[cfg(all(feature = "lab", feature = "apk"))]
pub(super) use sampling::sampler as validate_sampler;
pub(super) use sampling::spirv::Resource as SpirvResource;
pub(super) use sampling::{ClearView, RawView, Sample, SamplingPlan, Tables};
use std::{
    collections::HashMap,
    hash::{BuildHasherDefault, Hasher},
    sync::{
        Arc, PoisonError, RwLock,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
};

// Every bound descriptor looks its heap up by guest address. The keys come
// from Black's own allocator, so they need no defense against collisions.
#[derive(Default)]
struct AddressHasher(u64);

impl Hasher for AddressHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_u64(byte.into());
        }
    }

    fn write_u64(&mut self, value: u64) {
        // The table reads both ends of the hash. Fold the mixed high half down.
        let mixed = (self.0 ^ value).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        self.0 = mixed ^ mixed >> 32;
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

const ARG: u64 = 0x80070057;
const FAIL: u64 = 0x80004005;
const POINTER: u64 = 0x80004003;
const NO_INTERFACE: u64 = 0x80004002;
const UNKNOWN: u128 = 0x46000000000000c00000000000000000;
const OBJECT: u128 = 0xb8c356cb31f4949f4e957966c4fec28f;
const CHILD: u128 = 0x57a39eca642bf59d4140a00c905db94b;
const PAGEABLE: u128 = 0xd6f062ce08f0da864835126863ee58fb;
const SIGNATURE: u128 = 0x149242a146a9e58b4ee872dfc54a6b66;
const PIPELINE: u128 = 0x45246248e9ac28a84c6ff624765a30f3;
const LIBRARY: u128 = 0x4f41f79ffb53ccb446af9201c64226a8;
const LIBRARY1: u128 = 0xc31d96867fc382bd4e5e256880eabf42;
const BLOB: u128 = 0x02013a9c980d58ac40e251958ba5fb08;
use crate::win::DESCRIPTOR_BYTES12 as STRIDE;
const STORAGE: usize = 256 << 20;
// Give heaps of at least one allocation granule their own reservation.
// The process allocator keeps freed blocks for requests of the same size.
const DEDICATED: usize = 64 << 10;
/// Descriptors in the largest heap of views that shaders could index so far.
pub(super) static LARGEST_HEAP: AtomicU32 = AtomicU32::new(0);
/// The shader component mapping that keeps every component in place.
pub(super) const IDENTITY: u32 = 0x1688;
const GPU: u64 = 1 << 62;

pub(super) fn check_sampler(data: &[u32; 13]) -> Result<()> {
    layout::sampler(data, 11)
}

fn iid(img: &Image, ptr: u64) -> Result<u128> {
    let start = img.offset(ptr, 16)?;
    Ok(u128::from_le_bytes(
        img.mem[start..start + 16].try_into().unwrap(),
    ))
}

#[derive(Clone, Copy)]
struct ShaderHeap {
    serial: u64,
    base: u64,
    kind: u32,
    count: u32,
    visible: bool,
    node: u32,
}

impl ShaderHeap {
    /// As D3D12_DESCRIPTOR_HEAP_DESC.
    fn described(&self) -> [u32; 4] {
        [self.kind, self.count, self.visible.into(), self.node]
    }

    fn range(&self, handle: u64, count: u32) -> bool {
        handle.checked_sub(self.base).is_some_and(|offset| {
            offset.is_multiple_of(STRIDE) && offset / STRIDE + (count as u64) <= self.count as u64
        })
    }
}

enum Contents {
    Blob { base: u64, len: usize },
    Signature(Arc<Layout>),
    Pipeline((pipeline::Pso, library::Key)),
    Library(library::Archive),
    Descriptors(ShaderHeap),
    Unpacked(unpack::Unpacked),
}
use Contents::*;

impl Contents {
    fn is_pipeline(id: u128) -> bool {
        matches!(id, OBJECT | CHILD | PAGEABLE | PIPELINE | UNKNOWN)
    }

    // Objects that do not belong to a device.
    fn lone(&self) -> bool {
        matches!(self, Blob { .. } | Unpacked(_))
    }

    fn supports(&self, id: u128) -> bool {
        if id == UNKNOWN {
            // Windows answers no for a deserializer.
            return !matches!(self, Unpacked(_));
        }
        match self {
            Blob { .. } => id == BLOB,
            Library(_) => matches!(id, OBJECT | CHILD | LIBRARY | LIBRARY1),
            Pipeline(_) => matches!(id, OBJECT | CHILD | PAGEABLE | PIPELINE),
            Signature(_) => matches!(id, OBJECT | CHILD | SIGNATURE),
            Descriptors(_) => matches!(id, OBJECT | CHILD | PAGEABLE) || id == Heap.iid(),
            Unpacked(d) => d.supports(id),
        }
    }
}

struct Item {
    refs: u32,
    contents: Contents,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct HeapKey {
    handle: u64,
    serial: u64,
}

struct Bound {
    samples: sampling::TableCache,
    layout: Arc<Layout>,
    constants: [u32; 64],
    values: [u64; 64],
}

#[derive(Default)]
pub(super) struct Bindings {
    heaps: [HeapKey; 2],
    bound: [Option<Box<Bound>>; 2],
}
/// What threads without the device need of the objects here.
#[derive(Default)]
pub(super) struct Shared {
    heaps: RwLock<Numbers<u64, ShaderHeap>>,
    layouts: RwLock<Numbers<u64, Arc<Layout>>>,
    pipelines: RwLock<Numbers<u64, pipeline::Pso>>,
}

impl Shared {
    fn find<T: Clone>(map: &RwLock<Numbers<u64, T>>, ptr: u64) -> Option<T> {
        let map = map.read().unwrap_or_else(PoisonError::into_inner);
        map.get(&ptr).cloned()
    }

    fn add(&self, ptr: u64, contents: &Contents) {
        fn insert<T>(map: &RwLock<Numbers<u64, T>>, ptr: u64, value: T) {
            let mut map = map.write().unwrap_or_else(PoisonError::into_inner);
            map.insert(ptr, value);
        }
        match contents {
            Descriptors(heap) => insert(&self.heaps, ptr, *heap),
            Signature(layout) => insert(&self.layouts, ptr, Arc::clone(layout)),
            Pipeline((pso, _)) => insert(&self.pipelines, ptr, pso.clone()),
            Blob { .. } | Library(_) | Unpacked(_) => {}
        }
    }

    fn remove(&self, ptr: u64, contents: &Contents) {
        fn remove<T>(map: &RwLock<Numbers<u64, T>>, ptr: u64) {
            let mut map = map.write().unwrap_or_else(PoisonError::into_inner);
            map.remove(&ptr);
        }
        match contents {
            Descriptors(_) => remove(&self.heaps, ptr),
            Signature(_) => remove(&self.layouts, ptr),
            Pipeline(_) => remove(&self.pipelines, ptr),
            Blob { .. } | Library(_) | Unpacked(_) => {}
        }
    }
}

#[derive(Default)]
pub(super) struct Roots {
    // Set where the objects themselves are out of reach.
    pub(super) index: Option<Arc<convert::Converter>>,
    pub(super) pipelines: Arc<PsoTable>,
    serial: u64,
    objects: HashMap<u64, Item, BuildHasherDefault<AddressHasher>>,
    ranges: BTreeMap<u64, ShaderHeap>,
    written: BTreeMap<u64, Arc<pages::Written>>,
    copies: std::sync::OnceLock<Arc<Copies>>,
    vtables: [u64; 7],
    heaps: [HeapKey; 2],
    bound: [Option<Box<Bound>>; 2],
    pub(super) spare: stock::Stock<Tables>,
    pub(super) bytes: usize,
}

#[derive(Clone)]
pub(super) struct InputSignature(Arc<Layout>);

#[cfg(test)]
impl Roots {
    /// With a root signature for draws and a bound heap of views at this address.
    pub(super) fn staged(words: Vec<u32>, base: u64, count: u32) -> Result<(Self, InputSignature)> {
        let layout = Arc::new(Layout::from_words(words)?);
        let heap = ShaderHeap {
            serial: 1,
            base,
            kind: 0,
            count,
            visible: true,
            node: 0,
        };
        let mut roots = Self::default();
        for (key, contents) in [(1, Signature(layout.clone())), (2, Descriptors(heap))] {
            roots.objects.insert(key, Item { refs: 1, contents });
        }
        roots.heaps[0] = HeapKey {
            handle: 2,
            serial: 1,
        };
        roots.set_signature(0, 1)?;
        Ok((roots, InputSignature(layout)))
    }
}

/// The root signature that a pipeline names, if there is such an object.
#[derive(Clone, Default)]
pub(super) struct Named(Option<Arc<Layout>>);

impl Named {
    pub(super) fn graphics(&self, has_layout: bool) -> Result<InputSignature> {
        match &self.0 {
            Some(layout) if layout.words[5] & 0x80 == 0 => {
                if has_layout && layout.words[5] & 1 == 0 {
                    return Err("D3D12 input layout requires IA enabled".into());
                }
                Ok(InputSignature(Arc::clone(layout)))
            }
            _ => Err("D3D12 graphics requires a global root signature".into()),
        }
    }

    pub(super) fn compute(&self) -> Result<InputSignature> {
        match &self.0 {
            Some(layout) if layout.words[5] & 0x80 == 0 => Ok(InputSignature(Arc::clone(layout))),
            _ => Err("D3D12 compute requires a global root signature".into()),
        }
    }
}

#[test]
fn graphics_requires_ia_flag_only_for_nonempty_input_layouts() {
    let mut roots = Roots::default();
    for flags in [0, 1, 0x80] {
        let layout = Layout::from_words(vec![1, 0, 24, 0, 0, flags]).unwrap();
        roots.objects.insert(
            1,
            Item {
                refs: 1,
                contents: Signature(Arc::new(layout)),
            },
        );
        assert_eq!(roots.named(1).graphics(false).is_ok(), flags != 0x80);
        assert_eq!(roots.named(1).graphics(true).is_ok(), flags == 1);
    }
}

impl std::hash::Hash for InputSignature {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.words.hash(state);
    }
}

impl PartialEq for InputSignature {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0.words == other.0.words
    }
}

impl Roots {
    fn shared(&self) -> Option<&Shared> {
        Some(&self.index.as_ref()?.index.roots)
    }

    /// Whether this is the last reference to something that a recording can name.
    pub(super) fn names(&self, ptr: u64) -> bool {
        self.objects.get(&ptr).is_some_and(|item| {
            item.refs < 2 && !item.contents.lone() && !matches!(item.contents, Library(_))
        })
    }

    pub fn pipeline(&self, ptr: u64) -> Result<pipeline::Pso> {
        match self.objects.get(&ptr).map(|o| &o.contents) {
            Some(Pipeline((pso, _))) => Ok(pso.clone()),
            _ => (self.shared())
                .and_then(|shared| Shared::find(&shared.pipelines, ptr))
                .ok_or_else(|| format!("Unknown D3D12 pipeline {ptr:#x}")),
        }
    }

    fn named(&self, ptr: u64) -> Named {
        match self.objects.get(&ptr).map(|o| &o.contents) {
            Some(Signature(layout)) => Named(Some(Arc::clone(layout))),
            _ => Named(None),
        }
    }

    pub fn compute_signature(&self, ptr: u64) -> Result<InputSignature> {
        self.named(ptr).compute()
    }

    pub fn matches(&self, signature: &InputSignature, compute: bool) -> bool {
        self.bound[usize::from(compute)].as_ref().is_some_and(|b| {
            Arc::ptr_eq(&b.layout, &signature.0) || b.layout.words == signature.0.words
        })
    }

    /// A pipeline reads the arguments by the positions of its own signature,
    /// whatever signature the list has. Returns false when the list has none.
    pub fn adopt(&mut self, signature: &InputSignature, compute: bool) -> bool {
        let bound = &mut self.bound[usize::from(compute)];
        match bound {
            Some(b) if Arc::ptr_eq(&b.layout, &signature.0) => true,
            Some(b) => {
                if b.layout.words != signature.0.words {
                    **b = b.moved(&signature.0);
                }
                true
            }
            None => false,
        }
    }

    pub fn swap_bindings(&mut self, other: &mut Bindings) {
        std::mem::swap(&mut self.heaps, &mut other.heaps);
        std::mem::swap(&mut self.bound, &mut other.bound);
    }
    pub fn reset(&mut self) {
        self.bound = [None, None];
        self.heaps = [HeapKey::default(); 2];
    }
    pub fn owns(&self, ptr: u64) -> bool {
        self.objects.contains_key(&ptr)
    }

    /// How often the program still holds a descriptor heap.
    pub(super) fn heap_references(&self, ptr: u64) -> Option<u32> {
        let item = self.objects.get(&ptr)?;
        matches!(item.contents, Descriptors(_)).then_some(item.refs)
    }

    pub(super) fn heap_start(&self, address: u64, gpu: bool) -> Result<u64> {
        let h = self.heap(address)?;
        Ok(if !gpu {
            h.base
        } else if h.visible {
            h.base | GPU
        } else {
            0
        })
    }

    fn heap(&self, address: u64) -> Result<ShaderHeap> {
        match self.objects.get(&address).map(|o| &o.contents) {
            Some(Descriptors(heap)) => Ok(*heap),
            _ => (self.shared())
                .and_then(|shared| Shared::find(&shared.heaps, address))
                .ok_or_else(|| "Unknown D3D12 shader descriptor heap".into()),
        }
    }
    pub(super) fn dsv(&self, ptr: u64) -> Result<u64> {
        self.cpu_range(3, ptr, 1)?;
        Ok(ptr)
    }
    pub(super) fn rtv_range(&self, ptr: u64, count: u32) -> Result<impl Iterator<Item = u64>> {
        self.cpu_range(RTV, ptr, count)?;
        Ok((0..u64::from(count)).map(move |i| ptr + i * STRIDE))
    }
    pub(super) fn rtv(&self, ptr: u64) -> Result<u64> {
        self.cpu_range(RTV, ptr, 1)?;
        Ok(ptr)
    }
    fn cpu_range(&self, kind: u32, ptr: u64, count: u32) -> Result<ShaderHeap> {
        self.ranges
            .range(..=ptr)
            .next_back()
            .map(|(_, h)| *h)
            .filter(|h| h.kind == kind && h.range(ptr, count))
            .ok_or_else(|| "D3D12 CPU descriptor handle out of range".into())
    }
    pub(super) fn clear_buffer_view(&self, call: &batch_args::UavClear) -> Result<[u32; 16]> {
        self.cpu_range(0, call.host, 1)?;
        Ok(call.view)
    }
    fn copy_descriptors(&mut self, img: &mut Image, cpu: &Cpu) -> Result<()> {
        let dst_count = cpu.gpr[2] as u32 as usize;
        let sp = cpu.gpr[4];
        let src_count = img.read64(sp + 40)? as u32 as usize;
        let starts = img.read64(sp + 48)?;
        let sizes = img.read64(sp + 56)?;
        let kind = img.read64(sp + 64)? as u32;
        let count = dst_count + src_count;
        if kind > 3 || count > STORAGE / STRIDE as usize {
            return Err("invalid D3D12 descriptor range count or heap type".into());
        }
        let mut inline = [(0usize, 0usize); 16];
        let mut spill;
        let ranges = if count <= inline.len() {
            &mut inline[..count]
        } else {
            spill = vec![(0, 0); count];
            &mut spill[..]
        };
        let (dest, source) = ranges.split_at_mut(dst_count);
        let mut read =
            |runs: &mut [(usize, usize)], starts: u64, sizes: u64, src: bool| -> Result<()> {
                if runs.is_empty() {
                    return Ok(());
                }
                img.offset(starts, 8 * runs.len())?;
                if sizes != 0 {
                    img.offset(sizes, 4 * runs.len())?;
                }
                let mut total = 0;
                for (i, run) in runs.iter_mut().enumerate() {
                    let n = if sizes == 0 {
                        1
                    } else {
                        words::<1>(img, sizes + 4 * i as u64)?[0]
                    };
                    if n == 0 {
                        continue;
                    }
                    let addr = img.read64(starts + 8 * i as u64)?;
                    // Reading a shader-visible heap is slow on Windows, not wrong.
                    if src {
                        self.cpu_range(kind, addr, n)?;
                    } else {
                        self.destination(kind, addr, n)?;
                    }
                    let len = n as usize * STRIDE as usize;
                    total += len;
                    if total > STORAGE {
                        return Err("D3D12 descriptor copy too large".into());
                    }
                    let p = if src {
                        img.offset(addr, len)?
                    } else {
                        img.writable(addr, len)?
                    };
                    *run = (p, len);
                }
                Ok(())
            };
        read(dest, cpu.gpr[8], cpu.gpr[9], false)?;
        read(source, starts, sizes, true)?;
        if *stats::ENABLED {
            let bytes = |runs: &[(usize, usize)]| runs.iter().map(|r| r.1).sum::<usize>();
            stats::copied(
                src_count.max(dst_count),
                bytes(dest).min(bytes(source)) as u64 / STRIDE,
                true,
            );
        }
        let mut source = source.iter().copied().filter(|(_, len)| *len != 0);
        let (mut from, mut left) = (0, 0);
        // The copy ends with whichever side has fewer descriptors.
        for &(mut to, mut bytes) in dest.iter() {
            while bytes != 0 {
                if left == 0 {
                    let Some(next) = source.next() else {
                        return Ok(());
                    };
                    (from, left) = next;
                }
                let n = left.min(bytes);
                img.mem.copy_within(from..from + n, to);
                to += n;
                bytes -= n;
                from += n;
                left -= n;
            }
        }
        Ok(())
    }
    pub(super) fn set_heaps(&mut self, img: &Image, count: u32, ptr: u64) -> Result<()> {
        if count > 2 {
            return Err("Too many D3D12 descriptor heaps".into());
        }
        let mut addresses = [0; 2];
        if count > 0 {
            img.offset(ptr, count as usize * 8)?;
        }
        for i in 0..count {
            addresses[i as usize] = img.read64(ptr + 8 * i as u64)?;
        }
        self.bind_heaps(&addresses[..count as usize])
    }
    pub(super) fn bind_heaps(&mut self, addresses: &[u64]) -> Result<()> {
        let mut heaps = [HeapKey::default(); 2];
        for &address in addresses {
            let h = self.heap(address)?;
            if !h.visible || h.kind > 1 || heaps[h.kind as usize].handle != 0 {
                return Err("D3D12 requires distinct shader-visible heaps".into());
            }
            heaps[h.kind as usize] = HeapKey {
                handle: address,
                serial: h.serial,
            };
        }
        if heaps != self.heaps {
            // Tables keep their place in the heap when another one takes over.
            let live = |keys: [HeapKey; 2]| {
                keys.map(|k| self.heap(k.handle).ok().filter(|h| h.serial == k.serial))
            };
            let moves = live(self.heaps).into_iter().zip(live(heaps));
            let moves: Vec<_> = moves.filter_map(|(old, new)| Some((old?, new?))).collect();
            for state in self.bound.iter_mut().flatten() {
                state.samples = Default::default();
                for (value, p) in state.values.iter_mut().zip(&state.layout.parameters) {
                    if matches!(p, Parameter::Table { .. })
                        && let Some((old, new)) =
                            moves.iter().find(|(old, _)| old.range(*value ^ GPU, 1))
                    {
                        *value = *value - old.base + new.base;
                    }
                }
            }
            self.heaps = heaps;
        }
        Ok(())
    }

    fn set_signature(&mut self, stage: usize, ptr: u64) -> Result<()> {
        if ptr == 0 {
            self.bound[stage] = None;
            return Ok(());
        }
        let layout = match self.objects.get(&ptr).map(|o| &o.contents) {
            Some(Signature(layout)) => Arc::clone(layout),
            _ => (self.shared())
                .and_then(|shared| Shared::find(&shared.layouts, ptr))
                .ok_or("Unknown D3D12 root signature")?,
        };
        if layout.words[5] & 0x80 != 0 {
            return Err("Local root signature on a direct command list".into());
        }
        match &mut self.bound[stage] {
            Some(old) if Arc::ptr_eq(&layout, &old.layout) => {}
            Some(old) => **old = old.moved(&layout),
            bound => {
                *bound = Some(Box::new(Bound {
                    samples: Default::default(),
                    layout,
                    constants: [0; 64],
                    values: [0; 64],
                }))
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Root {
    Signature,
    DescriptorTable,
    Constant,
    Constants,
    ConstantBufferView,
    ShaderResourceView,
    UnorderedAccessView,
}

impl Method {
    pub(super) fn root(self) -> Option<(usize, Root)> {
        Some(match self {
            Method::SetComputeRootSignature => (1, Root::Signature),
            Method::SetGraphicsRootSignature => (0, Root::Signature),
            Method::SetComputeRootDescriptorTable => (1, Root::DescriptorTable),
            Method::SetGraphicsRootDescriptorTable => (0, Root::DescriptorTable),
            Method::SetComputeRoot32BitConstant => (1, Root::Constant),
            Method::SetGraphicsRoot32BitConstant => (0, Root::Constant),
            Method::SetComputeRoot32BitConstants => (1, Root::Constants),
            Method::SetGraphicsRoot32BitConstants => (0, Root::Constants),
            Method::SetComputeRootConstantBufferView => (1, Root::ConstantBufferView),
            Method::SetGraphicsRootConstantBufferView => (0, Root::ConstantBufferView),
            Method::SetComputeRootShaderResourceView => (1, Root::ShaderResourceView),
            Method::SetGraphicsRootShaderResourceView => (0, Root::ShaderResourceView),
            Method::SetComputeRootUnorderedAccessView => (1, Root::UnorderedAccessView),
            Method::SetGraphicsRootUnorderedAccessView => (0, Root::UnorderedAccessView),
            _ => return None,
        })
    }
}

impl Roots {
    pub(super) fn constants(
        &mut self,
        compute: bool,
        slot: u32,
        start: u8,
        values: &[u32],
    ) -> Result<()> {
        let slot = slot as usize;
        let start = usize::from(start);
        let bound = self.bound[usize::from(compute)]
            .as_mut()
            .ok_or("Missing D3D12 root signature")?;
        let Some(&Parameter::Constants { first, count, .. }) = bound.layout.parameters.get(slot)
        else {
            return Err(format!(
                "D3D12 root parameter {slot} incompatible with constants"
            ));
        };
        if start + values.len() > count as usize {
            return Err("D3D12 root constant range".into());
        }
        let at = first + start;
        let output = &mut bound.constants[at..at + values.len()];
        if output != values {
            output.copy_from_slice(values);
            bound.invalidate(slot);
        }
        Ok(())
    }
}

impl Graphics {
    pub(super) fn gpu_address(&self, addr: u64, len: u64, align: u64) -> bool {
        match &self.roots.index {
            Some(shared) => shared.index.buffers.locate(addr, len, align),
            None => self.memory.locate(addr, len, align),
        }
    }

    pub(super) fn bind_from_image(&mut self, img: &Image, cpu: &Cpu, method: Method) -> Result<()> {
        self.bind_root(
            Some((img, cpu.gpr[4])),
            [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]],
            method,
        )
    }

    pub(super) fn bind_root(
        &mut self,
        img: Option<(&Image, u64)>,
        [b, c, d]: [u64; 3],
        method: Method,
    ) -> Result<()> {
        if !self.recording {
            return Err("D3D12 root binding on closed list".into());
        }
        let (stage, op) = method.root().ok_or("invalid D3D12 root method")?;
        if op == Root::Signature {
            return self.roots.set_signature(stage, b);
        }
        let slot = b as u32 as usize;
        if op == Root::DescriptorTable {
            return self.roots.bind_table(stage, slot, c);
        }
        let param = self.roots.bound[stage]
            .as_ref()
            .and_then(|s| s.layout.parameters.get(slot))
            .ok_or("Missing D3D12 root signature or invalid parameter index")?;
        let value = match (op, param) {
            (Root::Constant | Root::Constants, Parameter::Constants { first, count, .. }) => {
                let single = op == Root::Constant;
                let (offset, length) = if single {
                    (d as u32, 1)
                } else {
                    let (img, sp) = img.ok_or("missing D3D12 constants")?;
                    (img.read64(sp + 40)? as u32, c as u32)
                };
                if offset > *count || length > *count - offset {
                    return Err("D3D12 root constant range".into());
                }
                let pos = first + offset as usize;
                let bound = self.roots.bound[stage].as_mut().unwrap();
                let output = &mut bound.constants[pos..pos + length as usize];
                let mut changed = false;
                if single {
                    changed = output[0] != c as u32;
                    output[0] = c as u32;
                } else if length != 0 {
                    let (img, _) = img.ok_or("missing D3D12 constants")?;
                    let start = img.offset(d, output.len() * 4)?;
                    for (dst, src) in output.iter_mut().zip(
                        img.mem[start..start + length as usize * 4]
                            .as_chunks::<4>()
                            .0,
                    ) {
                        let value = u32::from_le_bytes(*src);
                        changed |= *dst != value;
                        *dst = value;
                    }
                }
                if changed {
                    bound.invalidate(slot);
                }
                return Ok(());
            }
            // A shader may never read a parameter whose address is null or stale, so
            // each draw checks the ones that it uses. The low bits do not count.
            (Root::ConstantBufferView, Parameter::Address(2, _)) => c & !255,
            (Root::ShaderResourceView, Parameter::Address(3, _))
            | (Root::UnorderedAccessView, Parameter::Address(4, _)) => c & !3,
            _ => {
                return Err(format!(
                    "D3D12 root parameter {slot} incompatible with {op:?}"
                ));
            }
        };
        let bound = self.roots.bound[stage].as_mut().unwrap();
        if bound.values[slot] != value {
            bound.values[slot] = value;
            bound.invalidate(slot);
        }
        Ok(())
    }

    fn descriptor_write(&mut self, img: &mut Image, cpu: &Cpu, method: &str) -> Result<()> {
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4];
        if method == "CopyDescriptors" {
            return self.roots.copy_descriptors(img, cpu);
        }
        if method == "CopyDescriptorsSimple" {
            let kind = img.read64(sp + 40)? as u32;
            let n = b as u32;
            if n == 0 {
                return Ok(());
            }
            self.roots.destination(kind, c, n)?;
            self.roots.cpu_range(kind, d, n)?;
            let len = n as usize * STRIDE as usize;
            let src = img.offset(d, len)?;
            let dst = img.writable(c, len)?;
            img.mem.copy_within(src..src + len, dst);
            stats::copied(1, n.into(), true);
            return Ok(());
        }
        let (dst, encoded) = self.encode_descriptor(img, cpu, method)?;
        let start = img.writable(dst, encoded.len())?;
        img.mem[start..start + encoded.len()].copy_from_slice(&encoded);
        Ok(())
    }

    /// Lets every thread repeat this answer while the resource lives.
    fn learn_view(
        &self,
        img: &dyn Guest,
        [handle, counter]: [u64; 2],
        uav: bool,
        desc: u64,
        encoded: [u8; STRIDE as usize],
    ) -> Result<()> {
        let desc = (desc != 0).then(|| words::<10>(img, desc)).transpose()?;
        let target = if uav {
            directory::Use::Write
        } else {
            directory::Use::Read
        };
        let key = directory::Key::new(target, desc).counted(counter);
        self.directory.views.learn(handle, key, encoded);
        Ok(())
    }

    /// The same for a color or depth view, read back from its descriptor.
    pub(super) fn learn_output(
        &self,
        img: &Image,
        handle: u64,
        target: directory::Use,
        desc: u64,
        view: u64,
    ) -> Result<()> {
        let desc = (desc != 0).then(|| words::<6>(img, desc)).transpose()?;
        let key = directory::Key::new(target, desc.map(directory::padded));
        let mut encoded = [0; STRIDE as usize];
        for (out, word) in encoded
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(words::<8>(img, view)?)
        {
            *out = word.to_le_bytes();
        }
        self.directory.views.learn(handle, key, encoded);
        Ok(())
    }

    pub(super) fn encode_descriptor(
        &mut self,
        img: &dyn Guest,
        cpu: &Cpu,
        method: &str,
    ) -> Result<(u64, [u8; STRIDE as usize])> {
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4];
        let mut encoded = [0u8; STRIDE as usize];
        if matches!(
            method,
            "CreateShaderResourceView" | "CreateUnorderedAccessView"
        ) && let Some(surface) = self.surfaces.get(&b)
        {
            let uav = method == "CreateUnorderedAccessView";
            if uav && c != 0 {
                return Err("D3D12 texture UAV cannot have a counter".into());
            }
            let (desc, dst) = if uav {
                (d, img.read64(sp.checked_add(40).ok_or("D3D12 UAV stack")?)?)
            } else {
                (c, d)
            };
            self.roots.destination(0, dst, 1)?;
            surface.shader_descriptor(self.raw, img, desc, uav, &mut encoded)?;
            self.learn_view(img, [b, 0], uav, desc, encoded)?;
            return Ok((dst, encoded));
        }
        let (kind, dst) = match method {
            "CreateConstantBufferView" => {
                let mut view = None;
                if b != 0 {
                    let [lo, hi, len] = words(img, b)?;
                    let va = lo as u64 | (hi as u64) << 32;
                    if (va, len) != (0, 0)
                        && (!(256..=65536).contains(&len)
                            || len % 256 != 0
                            || !va.is_multiple_of(256))
                    {
                        return Err(format!(
                            "Invalid D3D12 constant buffer view size={len} null={} aligned={}",
                            va == 0,
                            va.is_multiple_of(256)
                        ));
                    }
                    // The buffer may end before the view, which reads zeros there.
                    if va != 0
                        && let Some((base, size, handle)) = self
                            .memory
                            .covering(va, len.into())
                            .or_else(|| self.memory.covering(va, 1))
                    {
                        self.directory.views.learn_buffer(base, size, handle);
                    }
                    view = Some((va, len));
                }
                encoded = directory::constants(view);
                (0, c)
            }
            "CreateShaderResourceView" => {
                let target = b != 0 && self.is(Target, b);
                let mut desc = if c != 0 {
                    words::<10>(img, c)?
                } else if target {
                    [RGBA8, 4, 5768, 0, 0, 1, 0, 0, 0, 0]
                } else {
                    return Err(
                        "Missing D3D12 SRV descriptor format=implicit dimension=implicit".into(),
                    );
                };
                let valid = if b == 0 {
                    matches!(desc[1], 1..=10) && desc[0] <= 115 && (desc[0] != 0 || desc[1] == 1)
                } else if target {
                    matches!(desc, [RGBA8, 4, _, _, 0, 1 | u32::MAX, 0, _, _, _])
                } else {
                    let serial = self.memory.srv_serial(b, &desc)?;
                    encoded[56..64].copy_from_slice(&serial.to_le_bytes());
                    true
                };
                if !valid || desc[2] & 0x1000 == 0 || (0..4).any(|i| ((desc[2] >> (3 * i)) & 7) > 5)
                {
                    return Err(format!(
                        "Unsupported D3D12 shader view format={} dimension={} mapping={:#x} null={}",
                        desc[0],
                        desc[1],
                        desc[2],
                        b == 0
                    ));
                }
                if target {
                    // It has a single mip, so the view reads the whole image.
                    desc[5] = u32::MAX;
                }
                encoded[0] = 1;
                encoded[8..16].copy_from_slice(&b.to_le_bytes());
                for (dst, w) in encoded[16..].as_chunks_mut::<4>().0.iter_mut().zip(desc) {
                    dst.copy_from_slice(&w.to_le_bytes())
                }
                if !target {
                    self.learn_view(img, [b, 0], false, c, encoded)?;
                }
                (0, d)
            }
            "CreateUnorderedAccessView" if b != 0 && d != 0 => {
                encoded = self.memory.buffer_uav(b, c, words(img, d)?)?;
                self.learn_view(img, [b, c], true, d, encoded)?;
                (0, img.read64(sp.checked_add(40).ok_or("D3D12 UAV stack")?)?)
            }
            "CreateUnorderedAccessView" => {
                if b != 0 || c != 0 || d == 0 {
                    return Err("unsupported non-null D3D12 UAV".into());
                }
                let desc = words::<10>(img, d)?;
                if !matches!(desc[1], 1..=5 | 8) || desc[0] > 115 || (desc[0] == 0 && desc[1] != 1)
                {
                    return Err(format!(
                        "invalid null D3D12 UAV format={} dimension={}",
                        desc[0], desc[1]
                    ));
                }
                encoded[0] = 2;
                for (dst, w) in encoded[16..].as_chunks_mut::<4>().0.iter_mut().zip(desc) {
                    dst.copy_from_slice(&w.to_le_bytes())
                }
                self.learn_view(img, [0; 2], true, d, encoded)?;
                (0, img.read64(sp.checked_add(40).ok_or("D3D12 UAV stack")?)?)
            }
            "CreateSampler" => {
                let data = words::<13>(img, b)?;
                check_sampler(&data)?;
                encoded = directory::sampler(&data);
                (1, c)
            }
            _ => return Err("Unsupported D3D12 descriptor".into()),
        };
        self.roots.destination(kind, dst, 1)?;
        Ok((dst, encoded))
    }
}

#[test]
fn explicit_null_cbv_replaces_a_descriptor_without_accepting_partial_nulls() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut g = Graphics::default();
    let base = img.gs + 0x800;
    let desc = base + STRIDE;
    g.roots.ranges.insert(
        base,
        ShaderHeap {
            base,
            visible: false,
            serial: 1,
            kind: 0,
            count: 1,
            node: 0,
        },
    );
    let mut cpu = Cpu::default();
    cpu.gpr[8] = base;
    let op = "CreateConstantBufferView";
    let mut expected = [0; 16];
    expected[0] = 3;
    for arg in [0, desc] {
        cpu.gpr[2] = arg;
        let p = img.writable(base, STRIDE as usize)?;
        img.mem[p..p + STRIDE as usize].fill(0xff);
        img.put64(desc, 0)?;
        put32(&mut img, desc + 8, 0)?;
        g.descriptor_write(&mut img, &cpu, op)?;
        assert_eq!(words::<16>(&img, base)?, expected);
    }
    img.put64(base + 8, 0x4000)?;
    for (address, size) in [(256, 0), (0, 1), (0x8080, 256)] {
        img.put64(desc, address)?;
        put32(&mut img, desc + 8, size)?;
        assert!(g.descriptor_write(&mut img, &cpu, op).is_err());
        assert_eq!(img.read64(base + 8)?, 0x4000);
    }
    Ok(())
}

#[test]
fn descriptor_ranges_validate_before_writing_and_preserve_srv_identity() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut roots = Roots::default();
    let src = img.gs + 0x800;
    let dst = src + 4 * STRIDE;
    for (base, visible) in [(src, false), (dst, true)] {
        roots.ranges.insert(
            base,
            ShaderHeap {
                base,
                visible,
                serial: 1,
                kind: 0,
                count: 4,
                node: 0,
            },
        );
    }
    let args = dst + 4 * STRIDE;
    let mut cpu = Cpu::default();
    cpu.gpr[2] = 2;
    cpu.gpr[4] = img.stack;
    cpu.gpr[8] = args;
    cpu.gpr[9] = args + 16;
    img.put64(args, dst + 2 * STRIDE)?;
    img.put64(args + 8, dst)?;
    put32(&mut img, args + 16, 2)?;
    put32(&mut img, args + 20, 1)?;
    img.put64(img.stack + 40, 3)?;
    img.put64(img.stack + 48, args + 24)?;
    img.put64(img.stack + 56, 0)?;
    img.put64(img.stack + 64, 0)?;
    // The second heap starts where the first one ends, so a valid address follows it.
    let rejects = [dst + 4 * STRIDE, src + 1];
    for i in 0..3 {
        let base = src + i * STRIDE;
        img.put64(base, 1)?;
        img.put64(base + 8, 100 + i)?;
        img.put64(base + 16, 39 | (1 << 32))?;
        img.put64(base + 56, 10 + i)?;
        img.put64(args + 24 + i * 8, base)?;
    }
    for invalid in rejects {
        img.put64(args + 40, invalid)?;
        assert!(roots.copy_descriptors(&mut img, &cpu).is_err());
        assert_eq!(img.read64(dst + 2 * STRIDE)?, 0);
    }
    img.put64(args + 40, src + 2 * STRIDE)?;
    // Two sources for three destinations fill the first two.
    img.put64(img.stack + 40, 2)?;
    roots.copy_descriptors(&mut img, &cpu)?;
    assert_eq!(img.read64(dst + 3 * STRIDE + 56)?, 11);
    assert_eq!(img.read64(dst)?, 0);
    img.put64(img.stack + 40, 3)?;
    roots.copy_descriptors(&mut img, &cpu)?;
    for (from, to) in [(0, 2), (1, 3), (2, 0)] {
        assert_eq!(
            words::<16>(&img, src + from * STRIDE)?,
            words::<16>(&img, dst + to * STRIDE)?
        );
    }
    assert_eq!(img.read64(dst + STRIDE)?, 0);
    Ok(())
}

impl System {
    fn root_object(&mut self, img: &mut Image, contents: Contents, out: u64) -> Result<()> {
        let (kind, methods): (usize, &[Row]) = match &contents {
            Blob { .. } => (
                0,
                &[(3, "GetBufferPointer", Value), (4, "GetBufferSize", Value)],
            ),
            Library(_) => (
                4,
                &[
                    (7, "GetDevice", Status),
                    (8, "StorePipeline", Status),
                    (9, "LoadGraphicsPipeline", Status),
                    (10, "LoadComputePipeline", Status),
                    (11, "GetSerializedSize", Value),
                    (12, "Serialize", Status),
                    (13, "LoadPipeline", Status),
                ],
            ),
            Pipeline(_) => (3, &[(7, "GetDevice", Status), (8, "GetCachedBlob", Status)]),
            Signature(_) => (1, &[(7, "GetDevice", Status)]),
            Unpacked(d) if d.versioned => (
                6,
                &[
                    (3, "GetRootSignatureDescAtVersion", Status),
                    (4, "GetUnconvertedRootSignatureDesc", Value),
                ],
            ),
            Unpacked(_) => (5, &[(3, "GetRootSignatureDesc", Value)]),
            Descriptors(_) => (
                2,
                &[
                    (7, "GetDevice", Status),
                    (8, "GetDesc", Value),
                    (9, "GetCPUDescriptorHandleForHeapStart", Value),
                    (10, "GetGPUDescriptorHandleForHeapStart", Value),
                ],
            ),
        };
        let mut table = self.gpu12.roots.vtables[kind];
        if table == 0 {
            let n = methods.last().unwrap().0 + 1;
            table = self.alloc(img, n * 8)?;
            let common = if contents.lone() {
                &OBJECT_METHODS[..3]
            } else {
                OBJECT_METHODS
            };
            self.fill_methods(img, "d3d12.dll", table, methods.iter().chain(common))?;
            self.gpu12.roots.vtables[kind] = table;
        }
        let ptr = self.alloc(img, 8)?;
        self.gpu12.directory.forget(ptr);
        self.gpu12.publish_references(ptr, 1);
        img.put64(ptr, table)?;
        img.put64(out, ptr)?;
        if !contents.lone() {
            let device = &mut self.gpu12.objects[Device as usize];
            device.refs = device
                .refs
                .checked_add(1)
                .ok_or("D3D12 device reference overflow")?;
        }
        if let Descriptors(h) = &contents {
            let (home, bytes) = Default::default();
            (self.gpu12.directory).describe(ptr, &h.described(), home, bytes);
        }
        self.gpu12.converter.index.roots.add(ptr, &contents);
        match &contents {
            Pipeline((pso, _)) => {
                Arc::make_mut(&mut self.gpu12.roots.pipelines).insert(ptr, pso.clone());
            }
            Signature(layout) => self.gpu12.kit_mut().learn(ptr, layout),
            _ => {}
        }
        self.gpu12
            .roots
            .objects
            .insert(ptr, Item { refs: 1, contents });
        Ok(())
    }
    fn blob(&mut self, img: &mut Image, data: &[u8], out: u64) -> Result<()> {
        let len = data.len();
        if self.gpu12.roots.bytes + len > STORAGE {
            return Err("D3D12 blob storage limit".into());
        }
        let base = self.alloc(img, len as u64)?;
        let p = img.writable(base, len)?;
        img.mem[p..p + len].copy_from_slice(data);
        self.gpu12.roots.bytes += len;
        self.root_object(img, Blob { base, len }, out)
    }

    fn serialize_signature(&mut self, img: &mut Image, cpu: &Cpu, versioned: bool) -> Result<u64> {
        let [ptr, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let (out, error) = if versioned { (b, c) } else { (c, d) };
        if error != 0 {
            img.put64(error, 0)?
        }
        if out == 0 || out == error {
            return Ok(ARG);
        }
        // This function only knows version 1.0, and leaves the output alone.
        if !versioned && b as u32 != 1 {
            return Ok(ARG);
        }
        img.put64(out, 0)?;
        let result = if versioned {
            words::<1>(img, ptr).and_then(|[version]| layout::serialize(img, ptr + 8, version))
        } else {
            layout::serialize(img, ptr, 1)
        };
        match result {
            Ok(data) => {
                self.blob(img, &data, out)?;
                Ok(0)
            }
            Err(mut message) => {
                if error != 0 {
                    message.push('\0');
                    self.blob(img, message.as_bytes(), error)?;
                }
                Ok(ARG)
            }
        }
    }

    fn root_com(&mut self, img: &mut Image, cpu: &Cpu, method: &str) -> Result<u64> {
        let [this, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let g = &mut self.gpu12;
        let obj = g
            .roots
            .objects
            .get_mut(&this)
            .ok_or("Unknown D3D12 signature object")?;
        match method {
            "QueryInterface" | "GetDevice" => {
                if b == 0 || c == 0 {
                    return Ok(POINTER);
                }
                let id = iid(img, b)?;
                img.put64(c, 0)?;
                if method == "GetDevice" {
                    if obj.contents.lone() || !Device.supports(id) {
                        return Ok(NO_INTERFACE);
                    }
                    let device = &mut g.objects[Device as usize];
                    device.refs = device
                        .refs
                        .checked_add(1)
                        .ok_or("D3D12 device reference overflow")?;
                    img.put64(c, device.address)?;
                } else {
                    if !obj.contents.supports(id) {
                        return Ok(NO_INTERFACE);
                    }
                    self.call12("AddRef", cpu, img)?;
                    img.put64(c, this)?;
                }
                Ok(0)
            }
            "AddRef" => {
                obj.refs = obj
                    .refs
                    .checked_add(1)
                    .ok_or("D3D12 object reference overflow")?;
                Ok(obj.refs as u64)
            }
            "Release" => {
                obj.refs -= 1;
                if obj.refs != 0 {
                    return Ok(obj.refs as u64);
                }
                let item = g.roots.objects.remove(&this).unwrap();
                g.converter.index.roots.remove(this, &item.contents);
                match &item.contents {
                    Pipeline(_) => Arc::make_mut(&mut g.roots.pipelines).remove(&this),
                    Signature(_) => g.kit_mut().forget(this),
                    _ => {}
                }
                if !item.contents.lone() {
                    let device = &mut g.objects[Device as usize];
                    device.refs = device
                        .refs
                        .checked_sub(1)
                        .ok_or("D3D12 device reference underflow")?;
                }
                match item.contents {
                    Blob { base, len } => {
                        g.roots.bytes -= len;
                        self.free(base);
                    }
                    Descriptors(h) => {
                        g.memory.priorities.remove(&this);
                        g.roots.invalidate_copies();
                        g.roots.ranges.remove(&h.base);
                        g.roots.written.remove(&h.base);
                        let size = h.count as usize * STRIDE as usize;
                        g.roots.bytes -= size;
                        if h.visible && g.roots.heaps[h.kind as usize].handle == this {
                            g.roots.heaps[h.kind as usize] = HeapKey::default();
                        }
                        if size >= DEDICATED {
                            self.virtual_free(img, h.base, 0, 0x8000)?;
                        } else {
                            self.free(h.base);
                        }
                    }
                    Pipeline(_) | Library(_) => {}
                    Unpacked(d) => {
                        self.free(d.base);
                    }
                    Signature(layout) => g.roots.bytes -= layout.words.len() * 4,
                }
                self.free(this);
                Ok(0)
            }
            "GetCachedBlob" if matches!(obj.contents, Pipeline(_)) => {
                if b == 0 {
                    return Ok(POINTER);
                }
                let Pipeline((_, key)) = obj.contents else {
                    unreachable!()
                };
                self.blob(img, &key, b)?;
                Ok(0)
            }
            "GetRootSignatureDesc"
            | "GetRootSignatureDescAtVersion"
            | "GetUnconvertedRootSignatureDesc" => {
                let Unpacked(d) = &obj.contents else {
                    return Err("Invalid root signature deserializer".into());
                };
                d.call(img, method, b as u32, c)
            }
            "GetBufferPointer" | "GetBufferSize" => {
                let Blob { base, len } = obj.contents else {
                    return Err("Invalid ID3DBlob".into());
                };
                Ok(if method == "GetBufferPointer" {
                    base
                } else {
                    len as u64
                })
            }
            "GetCPUDescriptorHandleForHeapStart"
            | "GetGPUDescriptorHandleForHeapStart"
            | "GetDesc" => {
                let Descriptors(h) = obj.contents else {
                    return Err("Invalid descriptor heap".into());
                };
                match method {
                    "GetDesc" => {
                        for (i, v) in h.described().into_iter().enumerate() {
                            put32(img, b + i as u64 * 4, v)?
                        }
                    }
                    "GetCPUDescriptorHandleForHeapStart" => img.put64(b, h.base)?,
                    _ => img.put64(b, if h.visible { h.base | GPU } else { 0 })?,
                }
                Ok(b)
            }
            _ => Err(format!("Unsupported D3D12 root object method {method}")),
        }
    }

    pub(super) fn root_call(&mut self, method: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [this, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4];
        let g = &mut self.gpu12;
        match method {
            "D3D12SerializeRootSignature" => return self.serialize_signature(img, cpu, false),
            "D3D12CreateRootSignatureDeserializer" => {
                return self.create_unpacked(img, cpu, false);
            }
            "D3D12CreateVersionedRootSignatureDeserializer" => {
                return self.create_unpacked(img, cpu, true);
            }
            "D3D12SerializeVersionedRootSignature" => {
                return self.serialize_signature(img, cpu, true);
            }
            "CreatePipelineLibrary"
            | "StorePipeline"
            | "LoadGraphicsPipeline"
            | "LoadComputePipeline"
            | "GetSerializedSize"
            | "Serialize"
            | "LoadPipeline" => {
                let result = self.library_call12(method, cpu, img);
                // A failed lookup can return before consuming the prepared answer.
                self.dxgi.drafts.discard(img.tid);
                return result;
            }
            _ if g.roots.owns(this) => return self.root_com(img, cpu, method),
            "CreateGraphicsPipelineState"
            | "CreateComputePipelineState"
            | "CreatePipelineState"
                if g.is(Device, this) =>
            {
                return self.create_pso12(img, method, b, c, d, None);
            }
            "CreateRootSignature" if g.is(Device, this) => {
                let out = img.read64(sp + 48)?;
                if out != 0 {
                    img.put64(out, 0)?;
                }
                if b as u32 > 1 || c == 0 || !(44..=16 << 20).contains(&d) {
                    return Ok(ARG);
                }
                let id = iid(img, img.read64(sp + 40)?)?;
                if !matches!(id, SIGNATURE | OBJECT | CHILD | UNKNOWN) {
                    return Ok(NO_INTERFACE);
                }
                let start = img.offset(c, d as usize)?;
                let layout = match Layout::parse(&img.mem[start..start + d as usize]) {
                    Ok(layout) => layout,
                    // A shader without its own signature is a valid container.
                    Err(error) if error == layout::NO_SIGNATURE => return Ok(FAIL),
                    Err(_) => return Ok(ARG),
                };
                if out == 0 {
                    return Ok(1);
                }
                let size = layout.words.len() * 4;
                if g.roots.bytes + size > STORAGE {
                    return Ok(0x8007000e);
                }
                g.roots.bytes += size;
                self.root_object(img, Signature(Arc::new(layout)), out)?;
            }
            "CreateDescriptorHeap" if g.is(Device, this) => {
                if d != 0 {
                    img.put64(d, 0)?
                }
                if b == 0 || c == 0 {
                    return Ok(ARG);
                }
                let [kind @ 0..=3, count, flags @ (0 | 1), node @ (0 | 1)] = words(img, b)? else {
                    return Ok(ARG);
                };
                let limit = match (kind, flags) {
                    (RTV | 3, 1) => 0,
                    (1, 1) => 2048,
                    (0, 1) => 1_000_000,
                    _ => (STORAGE as u64 / STRIDE) as u32,
                };
                if count == 0 || count > limit {
                    return Ok(ARG);
                }
                if !Heap.supports(iid(img, c)?) {
                    return Ok(NO_INTERFACE);
                }
                if d == 0 {
                    return Ok(1);
                }
                let size = count as usize * STRIDE as usize;
                if g.roots.bytes + size > STORAGE {
                    return Ok(0x8007000e);
                }
                let base = if size >= DEDICATED {
                    let base = self.virtual_alloc(img, 0, size as u64, 0x3000, 4)?;
                    if base == 0 {
                        return Ok(0x8007000e);
                    }
                    base
                } else {
                    self.alloc(img, size as u64)?
                };
                self.gpu12.roots.serial += 1;
                let heap = ShaderHeap {
                    serial: self.gpu12.roots.serial,
                    base,
                    kind,
                    count,
                    visible: flags == 1,
                    node,
                };
                self.root_object(img, Descriptors(heap), d)?;
                self.gpu12.roots.bytes += size;
                self.gpu12.roots.invalidate_copies();
                self.gpu12.roots.ranges.insert(base, heap);
                if heap.visible {
                    if kind == 0 {
                        LARGEST_HEAP.fetch_max(count, Relaxed);
                    }
                    self.gpu12
                        .roots
                        .written
                        .insert(base, Arc::new(pages::Written::new(count)));
                }
            }
            "GetDescriptorHandleIncrementSize" if g.is(Device, this) => {
                return Ok(if b as u32 <= 3 { STRIDE } else { 0 });
            }
            "GetGPUVirtualAddress" if g.is(Resource, this) => return Ok(g.memory.address(this)),
            "CreateConstantBufferView"
            | "CreateShaderResourceView"
            | "CreateUnorderedAccessView"
            | "CreateSampler"
            | "CopyDescriptors"
            | "CopyDescriptorsSimple"
                if g.is(Device, this) =>
            {
                g.descriptor_write(img, cpu, method)?
            }
            _ => return Err(format!("Unsupported D3D12 root call {method}")),
        }
        Ok(0)
    }
}

#[test]
fn cpu_descriptor_heaps_return_dedicated_reservations() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let mut cpu = Cpu::default();
    let device = img.gs + 0x800;
    sys.gpu12.objects[Device as usize] = Object {
        address: device,
        refs: 1,
    };
    let desc = img.stack - 256;
    let iid = desc + 64;
    let out = desc + 96;
    img.put64(iid, Heap.iid() as u64)?;
    img.put64(iid + 8, (Heap.iid() >> 64) as u64)?;
    for count in [65536, 64512, 63488] {
        img.put64(desc, count << 32)?;
        img.put64(desc + 8, 0)?;
        cpu.gpr[1] = device;
        cpu.gpr[2] = desc;
        cpu.gpr[8] = iid;
        cpu.gpr[9] = out;
        assert_eq!(sys.root_call("CreateDescriptorHeap", &cpu, &mut img)?, 0);
        cpu.gpr[1] = img.read64(out)?;
        let base = sys.gpu12.roots.heap_start(cpu.gpr[1], false)?;
        assert_eq!(sys.reservations.get(&base), Some(&(count * STRIDE)));
        assert_eq!(sys.root_call("Release", &cpu, &mut img)?, 0);
        assert!(!sys.reservations.contains_key(&base));
    }
    Ok(())
}
