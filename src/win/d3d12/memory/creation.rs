// Buffer storage is allocated by the device lane. Only the original caller
// installs COM handles and guest mappings when its import is retried.
use super::*;
use crate::win::dxgi::jobs::{Backend, Job};

impl Description {
    pub(super) fn create(self, gpu: *mut c_void) -> *mut c_void {
        let mut raw = std::ptr::null_mut();
        let status = unsafe {
            black_heap_create12(
                gpu,
                self.props[0],
                self.size,
                (self.flags & NOT_ZEROED == 0) as i32,
                &mut raw,
            )
        };
        if status == 0 {
            raw
        } else {
            std::ptr::null_mut()
        }
    }

    /// Whether the GPU can read the guest range of this heap without a copy.
    pub(super) fn direct(self, gpu: *mut c_void) -> bool {
        self.props[0] == UPLOAD && unsafe { black_placed_uploads12(gpu) } != 0
    }

    fn request(gpu: *mut c_void, cpu: &Cpu, img: &Image, method: &str) -> Option<Self> {
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let (heap, iid, out, kind) = match method {
            "CreateHeap" | "CreateHeap1" => {
                let (iid, out) = if method == "CreateHeap" {
                    (c, d)
                } else if c == 0 {
                    (d, img.read64(cpu.gpr[4].checked_add(40)?).ok()?)
                } else {
                    return None;
                };
                (Self::parse(words(img, b).ok()?)?, iid, out, MemoryHeap)
            }
            "CreateCommittedResource" | "CreateCommittedResource1" | "CreateCommittedResource2" => {
                let extended = method != "CreateCommittedResource";
                let args = ResourceArgs::read(img, cpu, extended).ok()?;
                if args.clear != 0
                    || b == 0
                    || d == 0
                    || extended && img.read64(cpu.gpr[4].checked_add(56)?).ok()? != 0
                {
                    return None;
                }
                let desc = words::<13>(img, d).ok()?;
                if desc[0] != 1 {
                    return None;
                }
                let (bytes, _) = layout::allocation(&desc)?;
                let h = Self::committed(bytes, words(img, b).ok()?, c as u32)?;
                initial_state(h.props[0], desc[12], args.state)?;
                if h.props[0] == UPLOAD && bytes > 64 << 20 {
                    return None;
                }
                (h, args.iid, args.out, Resource)
            }
            _ => return None,
        };
        if heap.textures()
            || kind == MemoryHeap && heap.lazy(gpu)
            || heap.size > 1 << 30
            || out == 0
            || iid == 0
            || !kind.supports(dxgi::guid(img, iid).ok()?)
        {
            return None;
        }
        Some(heap)
    }
}

impl Memory {
    pub(super) fn available(&self, desc: Description) -> bool {
        self.next_range(desc).is_some() && self.bytes.checked_add(desc.size).is_some()
    }

    pub(super) fn prepared_block(&mut self, tid: u32) -> Option<(Description, *mut c_void)> {
        let (desc, raw) = self.prepared.remove(&tid)?;
        self.bytes -= desc.size;
        Some((desc, raw))
    }

    pub(in crate::win::d3d12) fn discard_prepared(&mut self, gpu: *mut c_void, tid: u32) {
        if let Some((_, raw)) = self.prepared_block(tid)
            && !raw.is_null()
        {
            unsafe { black_heap_release12(gpu, raw) };
        }
    }

    pub(in crate::win::d3d12) fn drain_prepared(&mut self, gpu: *mut c_void) {
        while let Some(&tid) = self.prepared.keys().next() {
            self.discard_prepared(gpu, tid);
        }
    }
}

impl System {
    pub(in crate::win::d3d12) fn allocation_job12(
        &mut self,
        method: &str,
        cpu: &Cpu,
        img: &Image,
    ) -> Option<Job> {
        let g = &self.gpu12;
        let tid = img.tid;
        if !g.is(Device, cpu.gpr[1]) || g.memory.prepared.contains_key(&tid) {
            return None;
        }
        let desc = Description::request(g.raw, cpu, img, method)?;
        if desc.direct(g.raw) {
            return None;
        }
        if !g.memory.available(desc) {
            return None;
        }
        let gpu = Backend(g.raw);
        Some(self.dxgi.devices[1].start(false, move || {
            let heap = Backend(desc.create(gpu.raw()));
            move |sys: &mut System| {
                let m = &mut sys.gpu12.memory;
                m.bytes += desc.size;
                m.prepared.insert(tid, (desc, heap.raw()));
                Ok(())
            }
        }))
    }
}

#[cfg(test)]
#[test]
fn failed_heap_reservations_are_charged_until_the_creating_thread_retries() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let desc = Description::committed(ALIGN, [DEFAULT, 0, 0, 1, 1], 0).unwrap();
    let m = &mut sys.gpu12.memory;
    m.bytes = ALIGN;
    m.prepared.insert(img.tid, (desc, std::ptr::null_mut()));
    assert!(m.prepared_block(img.tid + 1).is_none());
    assert_eq!(m.bytes, ALIGN);
    assert!(sys.allocate_block12(&mut img, desc, false)?.is_none());
    assert!(sys.gpu12.memory.prepared.is_empty());
    assert_eq!(sys.gpu12.memory.bytes, 0);
    Ok(())
}
