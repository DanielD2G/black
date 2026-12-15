mod layout;
mod sampling;
use super::*;
use layout::{Layout, Parameter};
#[cfg(feature = "ssbo-dxil")]
pub(super) use sampling::buffer_uav::StoragePlan;
#[cfg(all(feature = "lab", feature = "apk"))]
pub(super) use sampling::sampler as validate_sampler;
pub(super) use sampling::{ClearView, RawView, Sample, SamplingPlan, Tables};
use std::{collections::HashMap, rc::Rc};

const ARG: u64 = 0x80070057;
const POINTER: u64 = 0x80004003;
const NO_INTERFACE: u64 = 0x80004002;
const UNKNOWN: u128 = 0x46000000000000c00000000000000000;
const OBJECT: u128 = 0xb8c356cb31f4949f4e957966c4fec28f;
const CHILD: u128 = 0x57a39eca642bf59d4140a00c905db94b;
const PAGEABLE: u128 = 0xd6f062ce08f0da864835126863ee58fb;
const SIGNATURE: u128 = 0x149242a146a9e58b4ee872dfc54a6b66;
const PIPELINE: u128 = 0x45246248e9ac28a84c6ff624765a30f3;
const BLOB: u128 = 0x02013a9c980d58ac40e251958ba5fb08;
use crate::win::DESCRIPTOR_BYTES12 as STRIDE;
const STORAGE: usize = 128 << 20;
const GPU: u64 = 1 << 62;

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
    fn range(&self, handle: u64, count: u32) -> bool {
        handle.checked_sub(self.base).is_some_and(|offset| {
            offset.is_multiple_of(STRIDE) && offset / STRIDE + (count as u64) <= self.count as u64
        })
    }
}

enum Contents {
    Blob { base: u64, len: usize },
    Signature(Rc<Layout>),
    Pipeline(pipeline::Pso),
    Descriptors(ShaderHeap),
}
use Contents::*;

impl Contents {
    fn supports(&self, id: u128) -> bool {
        if id == UNKNOWN {
            return true;
        }
        match self {
            Blob { .. } => id == BLOB,
            Pipeline(_) => matches!(id, OBJECT | CHILD | PAGEABLE | PIPELINE),
            Signature(_) => matches!(id, OBJECT | CHILD | SIGNATURE),
            Descriptors(_) => matches!(id, OBJECT | CHILD | PAGEABLE) || id == Heap.iid(),
        }
    }
}

struct Item {
    refs: u32,
    contents: Contents,
    name: Option<String>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct HeapKey {
    handle: u64,
    serial: u64,
}

struct Bound {
    samples: std::cell::RefCell<Option<Rc<Tables>>>,
    layout: Rc<Layout>,
    constants: [u32; 64],
    values: [u64; 64],
}

#[derive(Default)]
pub(super) struct Bindings {
    heaps: [HeapKey; 2],
    bound: [Option<Box<Bound>>; 2],
}
#[derive(Default)]
pub(super) struct Roots {
    serial: u64,
    objects: HashMap<u64, Item>,
    ranges: BTreeMap<u64, ShaderHeap>,
    vtables: [u64; 4],
    heaps: [HeapKey; 2],
    bound: [Option<Box<Bound>>; 2],
    pub(super) bytes: usize,
}

pub(super) struct InputSignature(Rc<Layout>);

#[test]
fn graphics_requires_ia_flag_only_for_nonempty_input_layouts() {
    let mut roots = Roots::default();
    for flags in [0, 1, 0x80] {
        let layout = Layout::from_words(vec![1, 0, 24, 0, 0, flags]).unwrap();
        roots.objects.insert(
            1,
            Item {
                refs: 1,
                contents: Signature(Rc::new(layout)),
                name: None,
            },
        );
        assert_eq!(roots.input_signature(1, false).is_ok(), flags != 0x80);
        assert_eq!(roots.input_signature(1, true).is_ok(), flags == 1);
    }
}

impl std::hash::Hash for InputSignature {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.words.hash(state);
    }
}

impl PartialEq for InputSignature {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || self.0.words == other.0.words
    }
}

impl Roots {
    pub fn pipeline(&self, ptr: u64) -> Result<pipeline::Pso> {
        match self.objects.get(&ptr).map(|o| &o.contents) {
            Some(Pipeline(pso)) => Ok(pso.clone()),
            _ => Err("Unknown D3D12 pipeline".into()),
        }
    }

    pub fn input_signature(&self, ptr: u64, has_layout: bool) -> Result<InputSignature> {
        match self.objects.get(&ptr).map(|o| &o.contents) {
            Some(Signature(layout)) if layout.words[5] & 0x80 == 0 => {
                if has_layout && layout.words[5] & 1 == 0 {
                    return Err("D3D12 input layout requires IA enabled".into());
                }
                Ok(InputSignature(Rc::clone(layout)))
            }
            _ => Err("D3D12 graphics requires a global root signature".into()),
        }
    }

    pub fn compute_signature(&self, ptr: u64) -> Result<InputSignature> {
        match self.objects.get(&ptr).map(|o| &o.contents) {
            Some(Signature(layout)) if layout.words[5] & 0x80 == 0 => {
                Ok(InputSignature(Rc::clone(layout)))
            }
            _ => Err("D3D12 compute requires a global root signature".into()),
        }
    }

    pub fn matches(&self, signature: &InputSignature, compute: bool) -> bool {
        self.bound[usize::from(compute)].as_ref().is_some_and(|b| {
            Rc::ptr_eq(&b.layout, &signature.0) || b.layout.words == signature.0.words
        })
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

    pub(super) fn descriptor_heap(&self, ptr: u64) -> bool {
        matches!(
            self.objects.get(&ptr).map(|item| &item.contents),
            Some(Descriptors(_))
        )
    }

    fn heap(&self, address: u64) -> Result<ShaderHeap> {
        match self.objects.get(&address).map(|o| &o.contents) {
            Some(Descriptors(heap)) => Ok(*heap),
            _ => Err("Unknown D3D12 shader descriptor heap".into()),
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
    fn copy_descriptors(&self, img: &mut Image, cpu: &Cpu) -> Result<()> {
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
        let read =
            |runs: &mut [(usize, usize)], starts: u64, sizes: u64, src: bool| -> Result<usize> {
                if runs.is_empty() {
                    return Ok(0);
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
                    if self.cpu_range(kind, addr, n)?.visible && src {
                        return Err("Cannot read back shader-visible descriptors".into());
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
                Ok(total)
            };
        if read(dest, cpu.gpr[8], cpu.gpr[9], false)? != read(source, starts, sizes, true)? {
            return Err("D3D12 descriptor copy range size mismatch".into());
        }
        let mut source = source.iter().copied().filter(|(_, len)| *len != 0);
        let (mut from, mut left) = (0, 0);
        for &(mut to, mut bytes) in dest.iter() {
            while bytes != 0 {
                if left == 0 {
                    (from, left) = source.next().ok_or("missing D3D12 descriptor source")?;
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
    fn set_heaps(&mut self, img: &Image, count: u32, ptr: u64) -> Result<()> {
        if count > 2 {
            return Err("Too many D3D12 descriptor heaps".into());
        }
        let mut heaps = [HeapKey::default(); 2];
        if count > 0 {
            img.offset(ptr, count as usize * 8)?;
        }
        for i in 0..count {
            let address = img.read64(ptr + 8 * i as u64)?;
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
            for state in self.bound.iter_mut().flatten() {
                *state.samples.get_mut() = None;
                for (i, p) in state.layout.parameters.iter().enumerate() {
                    if matches!(p, Parameter::Table { .. }) {
                        state.values[i] = 0;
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
        let Some(Signature(layout)) = self.objects.get(&ptr).map(|o| &o.contents) else {
            return Err("Unknown D3D12 root signature".into());
        };
        if layout.words[5] & 0x80 != 0 {
            return Err("Local root signature on a direct command list".into());
        }
        if !self.bound[stage]
            .as_ref()
            .is_some_and(|old| Rc::ptr_eq(layout, &old.layout))
        {
            self.bound[stage] = Some(Box::new(Bound {
                samples: Default::default(),
                layout: Rc::clone(layout),
                constants: [0; 64],
                values: [0; 64],
            }));
        }
        Ok(())
    }
}

impl Graphics {
    pub(super) fn gpu_address(&self, addr: u64, len: u64, align: u64) -> bool {
        self.memory.locate(addr, len, align)
    }

    pub(super) fn bind_root(&mut self, img: &Image, cpu: &Cpu, method: &str) -> Result<()> {
        if !self.recording {
            return Err("D3D12 root binding on closed list".into());
        }
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if method == "SetDescriptorHeaps" {
            return self.roots.set_heaps(img, b as u32, c);
        }
        let (stage, op) = if let Some(name) = method.strip_prefix("SetGraphicsRoot") {
            (0, name)
        } else {
            (
                1,
                method
                    .strip_prefix("SetComputeRoot")
                    .ok_or("Invalid D3D12 root call")?,
            )
        };
        if op == "Signature" {
            return self.roots.set_signature(stage, b);
        }
        let slot = b as u32 as usize;
        let param = self.roots.bound[stage]
            .as_ref()
            .and_then(|s| s.layout.parameters.get(slot))
            .ok_or("Missing D3D12 root signature or invalid parameter index")?;
        let value = match (op, param) {
            ("DescriptorTable", Parameter::Table { heap, span, .. }) => {
                let h = self
                    .roots
                    .live_heap(self.roots.heaps[*heap as usize], *heap)?;
                if c & GPU == 0 || !h.range(c ^ GPU, *span) {
                    return Err("D3D12 GPU descriptor table out of range".into());
                }
                c
            }
            ("32BitConstant" | "32BitConstants", Parameter::Constants { first, count, .. }) => {
                let single = op == "32BitConstant";
                let (offset, length) = if single {
                    (d as u32, 1)
                } else {
                    (img.read64(cpu.gpr[4] + 40)? as u32, c as u32)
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
            ("ConstantBufferView", Parameter::Address(2, _)) if self.gpu_address(c, 1, 256) => c,
            ("ShaderResourceView", Parameter::Address(3, _)) if self.gpu_address(c, 4, 4) => c,
            _ => {
                return Err(format!(
                    "D3D12 root parameter {slot} incompatible with {op} or address"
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

    fn descriptor_write(&self, img: &mut Image, cpu: &Cpu, method: &str) -> Result<()> {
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
            self.roots.cpu_range(kind, c, n)?;
            if self.roots.cpu_range(kind, d, n)?.visible {
                return Err("Cannot read back shader-visible descriptors".into());
            }
            let len = n as usize * STRIDE as usize;
            let src = img.offset(d, len)?;
            let dst = img.writable(c, len)?;
            img.mem.copy_within(src..src + len, dst);
            return Ok(());
        }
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
                (d, img.read64(sp + 40)?)
            } else {
                (c, d)
            };
            self.roots.cpu_range(0, dst, 1)?;
            surface.shader_descriptor(self.raw, img, desc, uav, &mut encoded)?;
            let start = img.writable(dst, encoded.len())?;
            img.mem[start..start + encoded.len()].copy_from_slice(&encoded);
            return Ok(());
        }
        let (kind, dst) = match method {
            "CreateConstantBufferView" => {
                encoded[0] = 3;
                if b != 0 {
                    let [lo, hi, len] = words(img, b)?;
                    let va = lo as u64 | (hi as u64) << 32;
                    if (va, len) != (0, 0)
                        && (!(256..=65536).contains(&len)
                            || len % 256 != 0
                            || !self.gpu_address(va, len as u64, 256))
                    {
                        return Err(format!(
                            "Invalid D3D12 constant buffer view size={len} null={} aligned={}",
                            va == 0,
                            va.is_multiple_of(256)
                        ));
                    }
                    encoded[8..16].copy_from_slice(&va.to_le_bytes());
                    encoded[16..20].copy_from_slice(&len.to_le_bytes());
                }
                (0, c)
            }
            "CreateShaderResourceView" => {
                let target = b != 0 && self.is(Target, b);
                let desc = if c != 0 {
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
                encoded[0] = 1;
                encoded[8..16].copy_from_slice(&b.to_le_bytes());
                for (dst, w) in encoded[16..].as_chunks_mut::<4>().0.iter_mut().zip(desc) {
                    dst.copy_from_slice(&w.to_le_bytes())
                }
                (0, d)
            }
            "CreateUnorderedAccessView" if b != 0 && d != 0 => {
                encoded = self.memory.buffer_uav(b, c, words(img, d)?)?;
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
                (0, img.read64(sp + 40)?)
            }
            "CreateSampler" => {
                let data = words::<13>(img, b)?;
                layout::sampler(&data, 11)?;
                encoded[0] = 4;
                for (dst, w) in encoded[4..].as_chunks_mut::<4>().0.iter_mut().zip(data) {
                    dst.copy_from_slice(&w.to_le_bytes())
                }
                (1, c)
            }
            _ => return Err("Unsupported D3D12 descriptor".into()),
        };
        self.roots.cpu_range(kind, dst, 1)?;
        let start = img.writable(dst, encoded.len())?;
        img.mem[start..start + encoded.len()].copy_from_slice(&encoded);
        Ok(())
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
    for (address, size) in [(0, 256), (256, 0), (0, 1), (0x8000, 256)] {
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
    let rejects = [src + 4 * STRIDE, src + 1, dst + STRIDE];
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
    img.put64(img.stack + 40, 2)?;
    assert!(roots.copy_descriptors(&mut img, &cpu).is_err());
    assert_eq!(img.read64(dst + 2 * STRIDE)?, 0);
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
        let (kind, methods): (usize, &[(u64, &str)]) = match &contents {
            Blob { .. } => (0, &[(3, "GetBufferPointer"), (4, "GetBufferSize")]),
            Pipeline(_) => (3, &[(6, "SetName"), (7, "GetDevice"), (8, "GetCachedBlob")]),
            Signature(_) => (1, &[(6, "SetName"), (7, "GetDevice")]),
            Descriptors(_) => (
                2,
                &[
                    (6, "SetName"),
                    (7, "GetDevice"),
                    (8, "GetDesc"),
                    (9, "GetCPUDescriptorHandleForHeapStart"),
                    (10, "GetGPUDescriptorHandleForHeapStart"),
                ],
            ),
        };
        let mut table = self.gpu12.roots.vtables[kind];
        if table == 0 {
            let n = methods.last().unwrap().0 + 1;
            table = self.alloc(img, n * 8)?;
            let module = self.module("d3d12.dll").ok_or("D3D12 module missing")?;
            let unsupported = self.resolve(img, module, "Unsupported".into())?;
            for i in 0..n {
                img.put64(table + i * 8, unsupported)?;
            }
            for &(i, name) in
                methods
                    .iter()
                    .chain(&[(0, "QueryInterface"), (1, "AddRef"), (2, "Release")])
            {
                let addr = self.resolve(img, module, name.to_owned())?;
                img.put64(table + i * 8, addr)?;
            }
            self.gpu12.roots.vtables[kind] = table;
        }
        let ptr = self.alloc(img, 8)?;
        img.put64(ptr, table)?;
        img.put64(out, ptr)?;
        if kind != 0 {
            let device = &mut self.gpu12.objects[Device as usize];
            device.refs = device
                .refs
                .checked_add(1)
                .ok_or("D3D12 device reference overflow")?;
        }
        self.gpu12.roots.objects.insert(
            ptr,
            Item {
                refs: 1,
                contents,
                name: None,
            },
        );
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
        img.put64(out, 0)?;
        let result = if versioned {
            words::<1>(img, ptr).and_then(|[version]| layout::serialize(img, ptr + 8, version))
        } else if b as u32 == 1 {
            layout::serialize(img, ptr, 1)
        } else {
            Err("D3D12SerializeRootSignature requires version 1.0".into())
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
                    if matches!(obj.contents, Blob { .. }) || !Device.supports(id) {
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
                    obj.refs = obj
                        .refs
                        .checked_add(1)
                        .ok_or("D3D12 object reference overflow")?;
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
                if !matches!(item.contents, Blob { .. }) {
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
                        g.roots.ranges.remove(&h.base);
                        g.roots.bytes -= h.count as usize * STRIDE as usize;
                        if h.visible && g.roots.heaps[h.kind as usize].handle == this {
                            g.roots.heaps[h.kind as usize] = HeapKey::default();
                        }
                        self.free(h.base);
                    }
                    Pipeline(_) => {}
                    Signature(layout) => g.roots.bytes -= layout.words.len() * 4,
                }
                self.free(this);
                Ok(0)
            }
            "SetName" => {
                obj.name = if b != 0 {
                    Some(string(img, b, true)?)
                } else {
                    None
                };
                Ok(0)
            }
            "GetCachedBlob" if matches!(obj.contents, Pipeline(_)) => {
                if b == 0 {
                    return Ok(POINTER);
                }
                img.put64(b, 0)?;
                Ok(0x80004001)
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
                        for (i, v) in [h.kind, h.count, h.visible as u32, h.node]
                            .into_iter()
                            .enumerate()
                        {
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
            "D3D12SerializeVersionedRootSignature" => {
                return self.serialize_signature(img, cpu, true);
            }
            _ if g.roots.owns(this) => return self.root_com(img, cpu, method),
            "CreateGraphicsPipelineState" | "CreateComputePipelineState" if g.is(Device, this) => {
                if d != 0 {
                    img.put64(d, 0)?;
                }
                if b == 0 || c == 0 {
                    return Ok(ARG);
                }
                if !matches!(iid(img, c)?, PIPELINE | OBJECT | PAGEABLE | CHILD | UNKNOWN) {
                    return Ok(NO_INTERFACE);
                }
                let parsed = if method == "CreateComputePipelineState" {
                    pipeline::Kernel::parse(&g.roots, img, b, g.raw).map(|kernel| {
                        if d == 0 {
                            return None;
                        }
                        g.pipeline.cache_kernel(kernel).map(pipeline::Pso::Compute)
                    })
                } else {
                    pipeline::Program::parse(&g.roots, img, b, g.raw, &g.capabilities).map(
                        |program| {
                            if d == 0 {
                                return None;
                            }
                            g.pipeline.cache(program).map(pipeline::Pso::Graphics)
                        },
                    )
                };
                let pso = match parsed {
                    Ok(pso) => pso,
                    Err(reason) => {
                        if std::env::var_os("BLACK_LOG").is_some() {
                            eprintln!("compat {method} rejected: {reason}");
                        }
                        return Ok(ARG);
                    }
                };
                if d == 0 {
                    return Ok(1);
                }
                let Some(pso) = pso else {
                    return Ok(0x8007000e);
                };
                self.root_object(img, Pipeline(pso), d)?;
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
                let Ok(layout) = Layout::parse(&img.mem[start..start + d as usize]) else {
                    return Ok(ARG);
                };
                if out == 0 {
                    return Ok(1);
                }
                let size = layout.words.len() * 4;
                if g.roots.bytes + size > STORAGE {
                    return Ok(0x8007000e);
                }
                g.roots.bytes += size;
                self.root_object(img, Signature(Rc::new(layout)), out)?;
            }
            "CreateDescriptorHeap" if g.is(Device, this) => {
                if d != 0 {
                    img.put64(d, 0)?
                }
                let [kind @ 0..=3, count, flags @ (0 | 1), node @ (0 | 1)] = words(img, b)? else {
                    return Ok(ARG);
                };
                let limit = match (kind, flags) {
                    (RTV | 3, 1) => 0,
                    (1, 1) => 2048,
                    _ => 1_000_000,
                };
                if count == 0 || count > limit {
                    return Ok(ARG);
                }
                if iid(img, c)? != Heap.iid() {
                    return Ok(NO_INTERFACE);
                }
                if d == 0 {
                    return Ok(1);
                }
                let size = count as usize * STRIDE as usize;
                if g.roots.bytes + size > STORAGE {
                    return Ok(0x8007000e);
                }
                let base = self.alloc(img, size as u64)?;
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
                self.gpu12.roots.ranges.insert(base, heap);
            }
            "GetDescriptorHandleIncrementSize" if g.is(Device, this) && b as u32 <= 3 => {
                return Ok(STRIDE);
            }
            "GetGPUVirtualAddress" if g.is(Resource, this) => return Ok(g.memory.address(this)),
            "GetGPUVirtualAddress" if g.is(Target, this) => return Ok(0),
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
