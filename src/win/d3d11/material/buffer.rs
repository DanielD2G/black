use super::*;

// Read-only views own their GPU ranges. Writable buffers share one allocation across views.
pub(super) const ID: u32 = u32::MAX - 1;
pub(super) const RAW: u32 = 0x20;
pub(super) const INDIRECT: u32 = 0x10;
pub(super) const STRUCTURED: u32 = 0x40;
const OUT_OF_MEMORY: u64 = 0x8007000e;
const MAX_OBJECTS: u32 = 4096;

fn valid([size, usage, bind, cpu, misc, stride]: [u32; 6]) -> bool {
    if usage == 3 {
        return size != 0
            && bind == 0
            && misc == 0
            && stride == 0
            && matches!(cpu, 0x10000 | 0x20000 | 0x30000);
    }
    size != 0
        && size.is_multiple_of(4)
        && (matches!(
            (usage, bind, cpu),
            (0, 8 | 0x80 | 0x88, 0) | (1, 8, 0) | (2, 8, 0x10000)
        ) || (misc == INDIRECT && matches!((usage, bind, cpu), (0 | 1, 0, 0))))
        && match misc {
            RAW | INDIRECT => stride <= 2048 && stride.is_multiple_of(4),
            STRUCTURED => {
                (4..=2048).contains(&stride)
                    && stride.is_multiple_of(4)
                    && size.is_multiple_of(stride)
            }
            _ => false,
        }
}

struct BufferCopy11 {
    dst: u64,
    source: u64,
    storage: Option<u32>,
    left: u32,
    len: u32,
}

impl Material {
    fn buffer_copy11(
        &self,
        all: bool,
        cpu: &Cpu,
        img: &dyn d3d12::Guest,
    ) -> Result<Option<BufferCopy11>> {
        let [dst, c, d, sp] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9], cpu.gpr[4]];
        let (src, at, region) = if all {
            (c, 0, 0)
        } else {
            let stack = |at| img.read64(sp.checked_add(at).ok_or("D3D11 buffer copy stack")?);
            if c as u32 != 0
                || stack(40)? as u32 != 0
                || stack(48)? as u32 != 0
                || stack(64)? as u32 != 0
            {
                return Err("D3D11 buffer copy subresource or coordinates".into());
            }
            (stack(56)?, d as u32, stack(72)?)
        };
        let Some(&Object {
            kind: ShaderBuffer([source_size, ..]),
            mapping: source,
            version,
            mapped: false,
            ..
        }) = self.objects.get(&src)
        else {
            return Err("D3D11 expected unmapped source buffer".into());
        };
        let Some(&Object {
            kind: ShaderBuffer([size, 3, ..]),
            mapping,
            mapped: false,
            ..
        }) = self.objects.get(&dst)
        else {
            return Err("D3D11 expected unmapped staging buffer".into());
        };
        if src == dst || all && source_size != size {
            return Err("D3D11 incompatible buffer copy".into());
        }
        let (left, right) = if region == 0 {
            (0, source_size)
        } else {
            let [left, top, front, right, bottom, back] = d3d12::words(img, region)?;
            if left >= right || top >= bottom || front >= back {
                return Ok(None);
            }
            if (top, front, bottom, back) != (0, 0, 1, 1) {
                return Err("D3D11 buffer source box".into());
            }
            (left, right)
        };
        let len = right - left;
        if right > source_size || at > size || len > size - at {
            return Err("D3D11 buffer copy range".into());
        }
        let storage = self
            .structured
            .get(&src)
            .and_then(|&(id, uploaded)| (uploaded == version).then_some(id));
        Ok(Some(BufferCopy11 {
            dst: mapping + u64::from(at),
            source,
            storage,
            left,
            len,
        }))
    }
}

impl Graphics {
    // Safety: out is writable for len bytes through the synchronous readback.
    unsafe fn read_storage11(&mut self, id: u32, left: u32, len: u32, out: *mut u8) -> Result<()> {
        #[cfg(feature = "lab")]
        if self.draw.remote.is_some() {
            return Err("D3D11 storage readback on the display lab".into());
        }
        if self.submitted {
            self.resume(false)?;
        }
        check(
            unsafe { black_gpu_read_storage11(self.raw, id, left, len, out) },
            "D3D11 storage readback",
        )
    }

    // The submitting thread owns the immediate context. Let other guest
    // threads run while this one waits for GPU writes to become visible.
    pub(in crate::win::d3d11) fn copy_buffer_fast11(
        &mut self,
        all: bool,
        cpu: &Cpu,
    ) -> Result<bool> {
        let request = match self.material.buffer_copy11(all, cpu, &cpu.fast) {
            Ok(Some(request)) => request,
            Ok(None) => return Ok(true),
            Err(_) => return Ok(false),
        };
        let Some(out) = cpu.fast.write(request.dst, request.len as usize) else {
            return Ok(false);
        };
        // The flight pins the permission tables and the mappings until this
        // call returns. No pointer to the staging buffer escapes the call.
        if let Some(id) = request.storage {
            unsafe { self.read_storage11(id, request.left, request.len, out)? };
        } else {
            let from = request.source + u64::from(request.left);
            let Some(src) = cpu.fast.read(from, request.len as usize) else {
                return Ok(false);
            };
            unsafe { std::ptr::copy(src, out, request.len as usize) };
        }
        Ok(true)
    }
}

impl System {
    // A staging copy captures the bytes at copy time. In particular, the
    // producer may run again before the guest maps the destination.
    pub(in crate::win::d3d11) fn copy_buffer11(
        &mut self,
        all: bool,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<u64> {
        let Some(request) = self.gpu.material.buffer_copy11(all, cpu, img)? else {
            return Ok(0);
        };
        let len = request.len as usize;
        let to = img.writable(request.dst, len)?;
        if let Some(id) = request.storage {
            let out = img.mem[to..to + len].as_mut_ptr();
            unsafe {
                self.gpu
                    .read_storage11(id, request.left, request.len, out)?
            };
        } else {
            let from = img.offset(request.source + u64::from(request.left), len)?;
            img.mem.copy_within(from..from + len, to);
        }
        Ok(0)
    }

    pub(in crate::win::d3d11) fn create_shader_buffer11(
        &mut self,
        img: &mut Image,
        desc: [u32; 6],
        initial: u64,
        out: u64,
    ) -> Result<u64> {
        if out != 0 {
            img.put64(out, 0)?;
        }
        let [size, usage, ..] = desc;
        if !valid(desc) || (usage == 1 && initial == 0) {
            return Ok(dxgi::INVALID_ARG);
        }
        if size > 64 << 20
            || self.gpu.material.buffer_bytes + size > 256 << 20
            || self.gpu.material.buffer_objects >= MAX_OBJECTS
        {
            return Ok(OUT_OF_MEMORY);
        }
        let src = if initial == 0 {
            None
        } else {
            let p = img.read64(initial)?;
            if p == 0 {
                return Ok(dxgi::INVALID_ARG);
            }
            Some(img.offset(p, size as usize)?)
        };
        if out == 0 {
            return Ok(1);
        }
        let mut obj = Object::new(ShaderBuffer(desc), ID, usage);
        obj.mapping = self.alloc(img, size.into())?;
        if let Some(src) = src {
            let dst = img.writable(obj.mapping, size as usize)?;
            img.mem.copy_within(src..src + size as usize, dst);
        }
        self.add_material11(img, obj, out)?;
        self.gpu.material.buffer_bytes += size;
        self.gpu.material.buffer_objects += 1;
        Ok(0)
    }

    /// A raw view of a vertex or index buffer.
    pub(super) fn geometry_view11(
        &mut self,
        img: &mut Image,
        ptr: u64,
        desc: u64,
        out: u64,
        unordered: bool,
    ) -> Result<u64> {
        if out != 0 {
            img.put64(out, 0)?;
        }
        if desc == 0 {
            return Ok(dxgi::INVALID_ARG);
        }
        let [format, dimension, base, count, flags] = words::<5>(img, desc)?;
        let range = [base, count];
        let g = &mut self.gpu;
        if (format, dimension, flags) != (39, if unordered { 1 } else { 11 }, 1)
            || !g.geometry.view(g.raw, ptr, None, unordered, range)?
        {
            return Ok(dxgi::INVALID_ARG);
        }
        if out == 0 {
            return Ok(1);
        }
        let m = &mut g.material;
        let id = m.free_ids.last().copied().unwrap_or(m.next);
        g.geometry.view(g.raw, ptr, Some(id), unordered, range)?;
        m.commit_id();
        g.geometry.retain(ptr)?;
        let kind = View {
            texture: ptr,
            unordered,
            dimension,
            format,
            base,
            count,
            first_layer: flags,
            layer_count: 1,
        };
        self.add_material11(img, Object::new(kind, id, 0), out)
    }

    pub(super) fn shader_buffer_view11(
        &mut self,
        img: &mut Image,
        ptr: u64,
        desc: u64,
        out: u64,
        unordered: bool,
    ) -> Result<u64> {
        if out != 0 {
            img.put64(out, 0)?;
        }
        let m = &mut self.gpu.material;
        let ShaderBuffer([size, _, bind, _, misc, stride]) = m.objects[&ptr].kind else {
            return Ok(dxgi::INVALID_ARG);
        };
        let elements = size / if misc == STRUCTURED { stride } else { 4 };
        if bind & (if unordered { 0x80 } else { 8 }) == 0 {
            return Ok(dxgi::INVALID_ARG);
        }
        let fields = if desc == 0 {
            if misc != STRUCTURED {
                return Ok(dxgi::INVALID_ARG);
            }
            [0, 1, 0, elements, 0]
        } else if unordered || misc == RAW {
            words::<5>(img, desc)?
        } else {
            let [fmt, dim, first, count] = words(img, desc)?;
            [fmt, dim, first, count, 0]
        };
        let [format, dimension, base, count, flags] = fields;
        if !matches!(
            (misc, unordered, format, dimension, flags),
            (RAW, true, 39, 1, 1)
                | (RAW, false, 39, 11, 1)
                | (STRUCTURED, _, 0, 1, 0)
                | (INDIRECT, _, 42, 1, 0)
                | (INDIRECT, false, 39, 11, 1)
        ) || count == 0
            || base >= elements
            || count > elements - base
        {
            return Ok(dxgi::INVALID_ARG);
        }
        if out == 0 {
            return Ok(1);
        }
        if m.buffer_objects >= MAX_OBJECTS {
            return Ok(OUT_OF_MEMORY);
        }
        // The buffer flags occupy the first-layer word in the D3D11 view union.
        let kind = View {
            texture: ptr,
            unordered,
            dimension,
            format,
            base,
            count,
            first_layer: flags,
            layer_count: 1,
        };
        m.retain(ptr)?;
        self.add_material11(img, Object::new(kind, ID, 0), out)?;
        self.gpu.material.buffer_objects += 1;
        Ok(0)
    }
}

unsafe extern "C" {
    fn black_gpu_read_storage11(
        raw: *mut c_void,
        id: u32,
        offset: u32,
        size: u32,
        out: *mut u8,
    ) -> i32;
    fn black_gpu_arguments11(
        raw: *mut c_void,
        id: u32,
        offset: u32,
        size: u32,
        out: *mut u32,
    ) -> i32;
}

impl Material {
    pub(in crate::win::d3d11) fn is_shader_buffer(&self, ptr: u64) -> bool {
        matches!(
            self.objects.get(&ptr).map(|o| o.kind),
            Some(ShaderBuffer(_))
        )
    }

    pub(in crate::win::d3d11) fn arguments<const N: usize>(
        &self,
        raw: *mut c_void,
        img: &dyn d3d12::Guest,
        ptr: u64,
        offset: u32,
    ) -> Result<[u32; N]> {
        let Some(Object {
            kind: ShaderBuffer([size, _, _, _, INDIRECT, _]),
            version,
            mapping,
            mapped: false,
            ..
        }) = self.objects.get(&ptr).copied()
        else {
            return Err("expected a D3D11 indirect argument buffer".into());
        };
        let len = (N * 4) as u32;
        if !matches!(N, 3..=5) || offset % 4 != 0 || offset > size || len > size - offset {
            return Err("D3D11 indirect argument range".into());
        }
        if let Some(&(id, uploaded)) = self.structured.get(&ptr)
            && uploaded == version
        {
            let mut words = [0; N];
            check(
                unsafe { black_gpu_arguments11(raw, id, offset, len, words.as_mut_ptr()) },
                "D3D11 indirect arguments",
            )?;
            Ok(words)
        } else {
            d3d12::words(img, mapping + u64::from(offset))
        }
    }

    pub(super) fn structured_id(&self, ptr: u64) -> Option<&(u32, u64)> {
        let View { texture, .. } = self.objects.get(&ptr)?.kind else {
            return None;
        };
        self.structured
            .get(&texture)
            .or_else(|| self.structured.get(&ptr))
    }

    pub(in crate::win::d3d11) fn prepare_buffers(
        &mut self,
        raw: *mut c_void,
        img: &dyn d3d12::Guest,
        bindings: &[Binding],
        #[cfg(feature = "lab")] mut remote: Option<&mut lab::Client>,
    ) -> Result<()> {
        if self.buffer_objects == 0 {
            return Ok(());
        }
        for b in bindings.iter().filter(|b| b.layers == Binding::RAW) {
            let slot = b.number as usize;
            let output = !graphics_slot(slot);
            let ptr = if (PIXEL_UAV + 1..PIXEL_UAV + 8).contains(&slot) {
                self.bound[OM_OFFSET + slot - PIXEL_UAV]
            } else if !output && b.number % STAGE_SLOTS < SAMPLER_BASE {
                self.bound[slot]
            } else {
                return Err("invalid D3D11 structured slot".into());
            };
            // An empty slot gets the null buffer when the descriptors are written.
            if ptr == 0 && !output {
                continue;
            }
            self.prepare_buffer(
                raw,
                img,
                b.vectors,
                ptr,
                output,
                #[cfg(feature = "lab")]
                remote.as_deref_mut(),
            )?;
        }
        Ok(())
    }

    /// Uploads the current contents behind the view `ptr` and returns its native ID.
    /// `vectors` is the element size in words that the shader declares, zero when raw.
    pub(super) fn prepare_buffer(
        &mut self,
        raw: *mut c_void,
        img: &dyn d3d12::Guest,
        vectors: u32,
        ptr: u64,
        output: bool,
        #[cfg(feature = "lab")] mut remote: Option<&mut lab::Client>,
    ) -> Result<u32> {
        {
            let Some(Object {
                kind:
                    View {
                        texture,
                        dimension: 1 | 11,
                        format: format @ (0 | 39 | 42),
                        unordered,
                        base,
                        count,
                        ..
                    },
                id: ID,
                ..
            }) = self.objects.get(&ptr).copied()
            else {
                return Err("expected D3D11 structured view".into());
            };
            let Object {
                kind: ShaderBuffer([total, _, bind, _, misc, stride]),
                mapping,
                mapped: false,
                version,
                ..
            } = self.objects[&texture]
            else {
                return Err("invalid or mapped D3D11 structured buffer".into());
            };
            // R32_UINT argument views expose exactly one unsigned word per
            // element. Byte-address operations index the same words by byte
            // offset. Keep the original descriptor for API queries.
            let (stride, words, storage) = match (misc, format) {
                (RAW, 39) => (4, 0, RAW),
                (INDIRECT, 39) => (4, 0, INDIRECT),
                (INDIRECT, 42) if vectors <= 1 => (4, vectors, INDIRECT),
                (STRUCTURED, 0) => (stride, stride / 4, STRUCTURED),
                _ => return Err("invalid D3D11 buffer view format".into()),
            };
            if unordered != output
                || bind & (if output { 0x80 } else { 8 }) == 0
                || vectors != words
                || base >= total / stride
                || count == 0
                || count > total / stride - base
            {
                return Err(format!(
                    "D3D11 structured view stride or range: format={format} misc={misc:#x} stride={stride} shader_words={vectors} base={base} count={count} bytes={total}"
                ));
            }
            let size = count * stride;
            let shared = output || self.structured.contains_key(&texture);
            if shared && size != total {
                return Err("partial view of GPU-written structured buffer".into());
            }
            // After the first UAV bind the GPU owns the current contents across all aliases.
            let ptr = if shared { texture } else { ptr };
            if let Some(&(id, prior)) = self.structured.get(&ptr)
                && prior == version
            {
                return Ok(id);
            }
            let bytes = img.bytes(mapping + u64::from(base * stride), size as usize)?;
            let id = match self.structured.get(&ptr) {
                Some(&(id, _)) => id,
                None => {
                    let id = self.free_ids.last().copied().unwrap_or(self.next);
                    let physical = if storage == INDIRECT { 4 } else { words * 4 };
                    let kind = if shared {
                        ShaderBuffer([size, 0, bind, 0, storage, physical])
                    } else {
                        ShaderBuffer([size, 1, 8, 0, storage, physical])
                    };
                    check(
                        kind.create(
                            raw,
                            id,
                            0,
                            #[cfg(feature = "lab")]
                            remote.as_deref_mut(),
                        )?,
                        "D3D11 structured view",
                    )?;
                    self.commit_id();
                    self.dirty = true;
                    id
                }
            };
            #[cfg(feature = "lab")]
            if let Some(client) = remote {
                client.record(display::CONSTANTS, &[id], bytes)?;
                self.structured.insert(ptr, (id, version));
                return Ok(id);
            }
            check(
                unsafe { black_gpu_constants(raw, id, bytes.as_ptr(), bytes.len()) },
                "D3D11 structured upload",
            )?;
            self.structured.insert(ptr, (id, version));
            Ok(id)
        }
    }
}

pub(super) fn map(obj: &mut Object, method: &str, img: &mut Image, cpu: &Cpu) -> Result<u64> {
    let ShaderBuffer([size, usage @ (2 | 3), _, access, ..]) = obj.kind else {
        return Ok(dxgi::INVALID_ARG);
    };
    if cpu.gpr[8] as u32 != 0 {
        return Ok(dxgi::INVALID_ARG);
    }
    if method == "Unmap" {
        if !obj.mapped {
            return Err("D3D11 shader buffer not mapped".into());
        }
        obj.mapped = false;
        obj.version += 1;
        return Ok(0);
    }
    let out = img.read64(cpu.gpr[4] + 48)?;
    let flags = img.read64(cpu.gpr[4] + 40)? as u32;
    let mode = cpu.gpr[9] as u32;
    let allowed = match (usage, mode) {
        (2, 2 | 4) => flags == 0,
        (3, 1..=3) => {
            let need = [0, 0x20000, 0x10000, 0x30000][mode as usize];
            access & need == need && flags & !0x100000 == 0
        }
        _ => false,
    };
    if obj.mapped || !allowed || out == 0 {
        return Ok(dxgi::INVALID_ARG);
    }
    img.writable(out, 16)?;
    img.put64(out, obj.mapping)?;
    img.put64(out + 8, size as u64 * 0x100000001)?;
    obj.mapped = true;
    Ok(0)
}

pub(super) fn update(
    img: &mut Image,
    dst: u64,
    size: u32,
    level: u32,
    region: u64,
    data: u64,
) -> Result<u64> {
    let [left, 0, 0, right, 1, 1] = (if region == 0 {
        [0, 0, 0, size, 1, 1]
    } else {
        words(img, region)?
    }) else {
        return Err("invalid D3D11 shader buffer update box".into());
    };
    if level != 0 || data == 0 || left >= right || right > size {
        return Err("invalid D3D11 shader buffer update range".into());
    }
    let len = (right - left) as usize;
    let src = img.offset(data, len)?;
    let off = img.writable(dst + left as u64, len)?;
    img.mem.copy_within(src..src + len, off);
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staging_copy_checks_access_lifetime_and_byte_ranges() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let p = img.stack - 256;
        let read = [24, 3, 0, 0x20000, 0, 0];
        assert!(valid(read));
        assert!(!valid([24, 3, 8, 0x20000, 0, 0]));
        assert!(!valid([24, 3, 0, 0, 0, 0]));
        objects::describe(&mut img, p + 128, &[1, 2, 3, 4, 5, 6])?;
        img.put64(p + 112, p + 128)?;
        sys.create_shader_buffer11(&mut img, [24, 0, 8, 0, RAW, 0], p + 112, p)?;
        sys.create_shader_buffer11(&mut img, read, 0, p + 8)?;
        let (src, dst) = (img.read64(p)?, img.read64(p + 8)?);
        assert!(!sys.gpu.material.staging(dst));
        let mut cpu = Cpu::default();
        cpu.gpr[4] = p;
        cpu.gpr[2] = dst;
        cpu.gpr[8] = src;
        sys.copy_buffer11(true, &cpu, &mut img)?;
        cpu.gpr[8] = 0;
        cpu.gpr[9] = 16;
        for (i, arg) in [0, 0, src, 0, p + 96].into_iter().enumerate() {
            img.put64(p + 40 + i as u64 * 8, arg)?;
        }
        objects::describe(&mut img, p + 96, &[4, 0, 0, 16, 1, 1])?;
        assert!(sys.copy_buffer11(false, &cpu, &mut img).is_err());
        cpu.gpr[9] = 12;
        sys.copy_buffer11(false, &cpu, &mut img)?;
        img.put64(p + 40, 0x100000)?;
        img.put64(p + 48, p + 160)?;
        let obj = sys.gpu.material.objects.get_mut(&dst).unwrap();
        cpu.gpr[9] = 2;
        assert_eq!(map(obj, "Map", &mut img, &cpu)?, dxgi::INVALID_ARG);
        cpu.gpr[9] = 1;
        assert_eq!(map(obj, "Map", &mut img, &cpu)?, 0);
        let data = img.read64(p + 160)?;
        assert_eq!(words::<6>(&img, data)?, [1, 2, 3, 2, 3, 4]);
        cpu.gpr[8] = src;
        assert!(sys.copy_buffer11(true, &cpu, &mut img).is_err());
        cpu.gpr[8] = 0;
        let obj = sys.gpu.material.objects.get_mut(&dst).unwrap();
        map(obj, "Unmap", &mut img, &cpu)?;
        assert!(map(obj, "Unmap", &mut img, &cpu).is_err());
        Ok(())
    }

    #[test]
    fn fast_buffer_copy_takes_a_snapshot_and_declines_invalid_spans() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let p = img.stack - 256;
        objects::describe(&mut img, p + 128, &[1, 2, 3, 4, 5, 6])?;
        img.put64(p + 112, p + 128)?;
        sys.create_shader_buffer11(&mut img, [24, 0, 8, 0, RAW, 0], p + 112, p)?;
        sys.create_shader_buffer11(&mut img, [24, 3, 0, 0x20000, 0, 0], 0, p + 8)?;
        let (src, dst) = (img.read64(p)?, img.read64(p + 8)?);
        let g = &mut sys.gpu;
        let from = g.material.objects[&src].mapping;
        let to = g.material.objects[&dst].mapping;
        let mut cpu = Cpu::default();
        cpu.gpr[2] = dst;
        cpu.gpr[8] = src;
        assert!(!g.copy_buffer_fast11(true, &cpu)?);
        cpu.fast = crate::vm::fast::Context::view(&img);
        assert!(g.copy_buffer_fast11(true, &cpu)?);
        img.put64(from, 0)?;
        assert_eq!(words::<6>(&img, to)?, [1, 2, 3, 4, 5, 6]);
        cpu.gpr[8] = 0;
        cpu.gpr[9] = 4;
        cpu.gpr[4] = u64::MAX - 7;
        assert!(!g.copy_buffer_fast11(false, &cpu)?);
        cpu.gpr[4] = p;
        for (i, arg) in [0, 0, src, 0, p + 96].into_iter().enumerate() {
            img.put64(p + 40 + i as u64 * 8, arg)?;
        }
        objects::describe(&mut img, p + 96, &[8, 0, 0, 20, 1, 1])?;
        assert!(g.copy_buffer_fast11(false, &cpu)?);
        cpu.gpr[9] = 16;
        assert!(!g.copy_buffer_fast11(false, &cpu)?);
        cpu.gpr[9] = 0;
        g.material.objects.get_mut(&dst).unwrap().mapped = true;
        assert!(!g.copy_buffer_fast11(false, &cpu)?);
        assert_eq!(words::<6>(&img, to)?, [1, 3, 4, 5, 5, 6]);
        Ok(())
    }

    #[test]
    fn indirect_records_must_fit_and_be_aligned() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let p = img.stack - 128;
        objects::describe(&mut img, p, &[9, 1, 2, 3, 4, 5])?;
        img.put64(p + 32, p)?;
        assert_eq!(
            sys.create_shader_buffer11(&mut img, [24, 1, 0, 0, INDIRECT, 0], p + 32, p + 64)?,
            0
        );
        let buffer = img.read64(p + 64)?;
        let m = &sys.gpu.material;
        let raw = std::ptr::null_mut();
        assert_eq!(m.arguments(raw, &img, buffer, 4)?, [1, 2, 3, 4, 5]);
        assert_eq!(m.arguments(raw, &img, buffer, 12)?, [3, 4, 5]);
        for offset in [1, 8, u32::MAX - 3] {
            assert!(m.arguments::<5>(raw, &img, buffer, offset).is_err());
        }
        assert!(m.arguments::<3>(raw, &img, 0, 0).is_err());
        assert_eq!(sys.gpu.release_material11(buffer)?, 0);
        Ok(())
    }

    #[test]
    fn indirect_views_reject_wide_elements_and_out_of_bounds_ranges() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let p = img.stack - 128;
        sys.create_shader_buffer11(&mut img, [40, 0, 0x88, 0, INDIRECT, 20], 0, p)?;
        let source = img.read64(p)?;
        for desc in [[42, 1, 1, 10, 0], [41, 1, 0, 10, 0], [42, 1, 0, 10, 1]] {
            objects::describe(&mut img, p + 32, &desc)?;
            assert_eq!(
                sys.shader_buffer_view11(&mut img, source, p + 32, p + 8, true)?,
                dxgi::INVALID_ARG
            );
        }
        objects::describe(&mut img, p + 32, &[42, 1, 0, 10, 0])?;
        assert_eq!(
            sys.shader_buffer_view11(&mut img, source, p + 32, p + 8, true)?,
            0
        );
        let view = img.read64(p + 8)?;
        let m = &mut sys.gpu.material;
        for vectors in [2, 5, 512] {
            assert!(
                m.prepare_buffer(
                    std::ptr::null_mut(),
                    &img,
                    vectors,
                    view,
                    true,
                    #[cfg(feature = "lab")]
                    None
                )
                .is_err()
            );
        }
        assert!(m.structured.is_empty());
        assert_eq!(sys.gpu.release_material11(view)?, 0);
        assert_eq!(sys.gpu.release_material11(source)?, 0);
        Ok(())
    }

    #[test]
    fn shader_buffer_limits_and_byte_updates() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let p = img.stack - 128;
        for desc in [
            [0, 0, 8, 0, RAW, 4],
            [6, 0, 8, 0, RAW, 4],
            [16, 0, 8, 0, RAW | STRUCTURED, 4],
            [16, 0, 8, 0, STRUCTURED, 12],
            [16, 0, 8, 0, STRUCTURED, 0],
            [16, 1, 8, 0, RAW, 0],
            [16, 2, 0x88, 0x10000, STRUCTURED, 8],
        ] {
            assert_eq!(
                sys.create_shader_buffer11(&mut img, desc, 0, p)?,
                dxgi::INVALID_ARG
            );
            assert_eq!(img.read64(p)?, 0);
        }
        assert_eq!(
            sys.create_shader_buffer11(&mut img, [(64 << 20) + 4, 0, 8, 0, RAW, 0], 0, p)?,
            OUT_OF_MEMORY
        );
        img.put64(p, p + 16)?;
        objects::describe(&mut img, p + 16, &[1, 2, 3, 4])?;
        assert_eq!(
            sys.create_shader_buffer11(&mut img, [16, 0, 0x88, 0, RAW, 4], p, p + 8)?,
            0
        );
        let ptr = img.read64(p + 8)?;
        let address = sys.gpu.material.objects[&ptr].mapping;
        assert_eq!(words::<4>(&img, address)?, [1, 2, 3, 4]);
        objects::describe(&mut img, p + 32, &[4, 0, 0, 12, 1, 1])?;
        update(&mut img, address, 16, 0, p + 32, p + 24)?;
        assert_eq!(words::<4>(&img, address)?, [1, 3, 4, 4]);
        objects::describe(&mut img, p + 32, &[4, 0, 0, 17, 1, 1])?;
        assert!(update(&mut img, address, 16, 0, p + 32, p + 24).is_err());
        assert_eq!(words::<4>(&img, address)?, [1, 3, 4, 4]);
        assert_eq!(sys.gpu.release_material11(ptr)?, 0);
        assert_eq!(sys.gpu.material.buffer_bytes, 0);
        assert_eq!(sys.gpu.material.buffer_objects, 0);
        Ok(())
    }

    #[test]
    fn structured_outputs_share_the_buffer_and_refuse_partial_views() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let p = img.stack - 128;
        sys.create_shader_buffer11(&mut img, [64, 0, 0x88, 0, STRUCTURED, 16], 0, p)?;
        let source = img.read64(p)?;
        objects::describe(&mut img, p + 32, &[0, 1, 1, 3, 0])?;
        sys.shader_buffer_view11(&mut img, source, p + 32, p + 8, true)?;
        sys.gpu.set_pixel_uavs11(&img, 1, 1, 1, p + 8)?;
        let b = Binding {
            number: 2 * STAGE_SLOTS + 1,
            vectors: 4,
            layers: Binding::RAW,
        };
        assert!(
            sys.gpu
                .material
                .prepare_buffers(
                    std::ptr::null_mut(),
                    &img,
                    &[b],
                    #[cfg(feature = "lab")]
                    None
                )
                .is_err()
        );
        sys.shader_buffer_view11(&mut img, source, 0, p + 8, true)?;
        sys.gpu.set_pixel_uavs11(&img, 1, 1, 1, p + 8)?;
        sys.shader_buffer_view11(&mut img, source, 0, p + 16, false)?;
        let srv = img.read64(p + 16)?;
        sys.gpu.material.structured.insert(srv, (10, 0));
        sys.gpu.material.structured.insert(source, (11, 0));
        let mut ids = [0; 64];
        sys.gpu.material.display_bindings(&[b], &mut ids)?;
        assert_eq!(ids[0], 11);
        sys.gpu.set_pixel_uavs11(&img, 1, 1, 0, 0)?;
        sys.gpu
            .set_material11(&img, Method::PSSetShaderResources, 0, 1, p + 16)?;
        let read = Binding {
            number: STAGE_SLOTS,
            ..b
        };
        sys.gpu.material.display_bindings(&[read], &mut ids)?;
        assert_eq!(ids[0], 11);
        sys.shader_buffer_view11(&mut img, source, p + 32, p + 16, false)?;
        sys.gpu
            .set_material11(&img, Method::PSSetShaderResources, 0, 1, p + 16)?;
        assert!(
            sys.gpu
                .material
                .prepare_buffers(
                    std::ptr::null_mut(),
                    &img,
                    &[read],
                    #[cfg(feature = "lab")]
                    None
                )
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn structured_ranges_reject_mapped_and_wrong_stride_before_allocation() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let p = img.stack - 128;
        sys.create_shader_buffer11(&mut img, [80, 0, 8, 0, STRUCTURED, 20], 0, p)?;
        let source = img.read64(p)?;
        sys.shader_buffer_view11(&mut img, source, 0, p + 8, false)?;
        sys.gpu
            .set_material11(&img, Method::VSSetShaderResources, 0, 1, p + 8)?;
        let m = &mut sys.gpu.material;
        let bad = Binding {
            number: 0,
            vectors: 4,
            layers: Binding::RAW,
        };
        assert!(
            m.prepare_buffers(
                std::ptr::null_mut(),
                &img,
                &[bad],
                #[cfg(feature = "lab")]
                None
            )
            .is_err()
        );
        m.objects.get_mut(&source).unwrap().mapped = true;
        let good = Binding { vectors: 5, ..bad };
        assert!(
            m.prepare_buffers(
                std::ptr::null_mut(),
                &img,
                &[good],
                #[cfg(feature = "lab")]
                None
            )
            .is_err()
        );
        assert!(m.structured.is_empty());
        Ok(())
    }

    #[test]
    fn shader_buffer_ranges_and_unsupported_gpu_use() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let p = img.stack - 128;
        assert_eq!(
            sys.create_shader_buffer11(&mut img, [32, 0, 0x88, 0, RAW, 4], 0, p)?,
            0
        );
        let buf = img.read64(p)?;
        for (i, base) in [0, 2, 4].into_iter().enumerate() {
            objects::describe(&mut img, p + 32, &[39, 1, base, 4, 1])?;
            assert_eq!(
                sys.shader_buffer_view11(&mut img, buf, p + 32, p + i as u64 * 8, true)?,
                0
            );
        }
        assert!(
            sys.gpu
                .set_material11(&img, Method::CSSetUnorderedAccessViews, 0, 2, p)
                .is_err()
        );
        let first = img.read64(p)?;
        assert_eq!(sys.gpu.release_material11(img.read64(p + 8)?)?, 0);
        img.put64(p + 8, first)?;
        sys.gpu
            .set_material11(&img, Method::CSSetUnorderedAccessViews, 0, 2, p + 8)?;
        let mut ids = [0; 64];
        let mut binding = Binding {
            number: STAGE_SLOTS,
            vectors: 0,
            layers: 1,
        };
        assert!(
            sys.gpu
                .material
                .compute_ids(
                    std::ptr::null_mut(),
                    &img,
                    &[binding],
                    &mut ids,
                    #[cfg(feature = "lab")]
                    None,
                )
                .unwrap_err()
                .contains("as an image")
        );
        sys.gpu.clear_material11()?;
        objects::describe(&mut img, p + 32, &[39, 11, 0, 8, 1])?;
        assert_eq!(
            sys.shader_buffer_view11(&mut img, buf, p + 32, p + 24, false)?,
            0
        );
        sys.gpu
            .set_material11(&img, Method::VSSetShaderResources, 0, 1, p + 24)?;
        binding.number = 0;
        assert!(
            sys.gpu
                .material
                .display_bindings(&[binding], &mut ids)
                .unwrap_err()
                .contains("buffer shader access")
        );
        sys.gpu.clear_material11()?;
        assert_eq!(sys.gpu.release_material11(buf)?, 3);
        for i in 1..=3 {
            assert_eq!(sys.gpu.release_material11(img.read64(p + i * 8)?)?, 0);
        }
        assert_eq!(sys.gpu.material.buffer_bytes, 0);
        assert_eq!(sys.gpu.material.buffer_objects, 0);
        assert!(!sys.gpu.material.live());
        Ok(())
    }
}
