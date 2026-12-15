use super::*;

const UNSUPPORTED: u64 = 0x887a0004;
const OUT_OF_MEMORY: u64 = 0x8007000e;
const MAX_QUERIES: u32 = 1 << 20;

unsafe extern "C" {
    fn black_query_pool12(gpu: *mut c_void, kind: u32, count: u32, out: *mut *mut c_void) -> i32;
    fn black_query_release12(gpu: *mut c_void, pool: *mut c_void);
    fn black_query_end12(gpu: *mut c_void, pool: *mut c_void, index: u32) -> i32;
    fn black_query_resolve12(
        gpu: *mut c_void,
        pool: *mut c_void,
        first: u32,
        count: u32,
        destination: *mut c_void,
        offset: u64,
    ) -> i32;
}

pub(super) struct Operation {
    heap: u64,
    serial: u64,
    first: u32,
    count: u32,
    destination: Option<(memory::Reference, u64)>,
}

struct Pool {
    gpu: *mut c_void,
    raw: *mut c_void,
    serial: u64,
    kind: u32,
    count: u32,
    refs: u32,
}

impl Drop for Pool {
    fn drop(&mut self) {
        unsafe { black_query_release12(self.gpu, self.raw) };
    }
}

#[derive(Default)]
pub(super) struct Queries {
    pools: BTreeMap<u64, Pool>,
    count: u32,
    logged: u8,
}

impl Queries {
    pub(super) fn owns(&self, ptr: u64) -> bool {
        self.pools.contains_key(&ptr)
    }

    pub(super) fn clear(&mut self) {
        self.pools.clear();
        self.count = 0;
    }

    pub(super) fn command(
        &self,
        method: &str,
        img: &Image,
        cpu: &Cpu,
        memory: &memory::Memory,
    ) -> Result<Operation> {
        let handle = cpu.gpr[2];
        let Some(heap) = self.pools.get(&handle) else {
            return Err(format!("D3D12 {method} on unknown or released query heap"));
        };
        let query = cpu.gpr[8] as u32;
        let first = cpu.gpr[9] as u32;
        let resolve = method == "ResolveQueryData";
        let stack = cpu.gpr[4].checked_add(40).ok_or("D3D12 query stack")?;
        let count = if resolve {
            img.offset(stack, 24)?;
            img.read64(stack)? as u32
        } else {
            1
        };
        if heap.kind != 1 || query != 2 || method == "BeginQuery" {
            return Err(format!(
                "unsupported D3D12 {method} heap={} type={query} first={first} count={count} capacity={}",
                heap.kind, heap.count
            ));
        }
        if count == 0 || first >= heap.count || count > heap.count - first {
            return Err(format!("invalid D3D12 {method} timestamp range"));
        }
        let destination = if resolve {
            let buffer = img.read64(stack + 8)?;
            let offset = img.read64(stack + 16)?;
            let dst = memory.query_destination(buffer, offset, u64::from(count) * 8)?;
            Some((dst, offset))
        } else {
            None
        };
        Ok(Operation {
            heap: handle,
            serial: heap.serial,
            first,
            count,
            destination,
        })
    }

    pub(super) fn execute(&self, op: &Operation, memory: &mut memory::Memory) -> Result<()> {
        let q = self
            .pools
            .get(&op.heap)
            .filter(|q| q.serial == op.serial)
            .ok_or("released D3D12 query heap")?;
        let Some((dst, offset)) = op.destination else {
            return vk(
                unsafe { black_query_end12(q.gpu, q.raw, op.first) },
                "EndQuery",
            );
        };
        memory.write_query(dst, offset, u64::from(op.count) * 8, |heap, start| {
            let rc =
                unsafe { black_query_resolve12(q.gpu, q.raw, op.first, op.count, heap, start) };
            if rc == 1 {
                return Err("D3D12 ResolveQueryData before EndQuery".into());
            }
            vk(rc, "ResolveQueryData")
        })
    }
}

impl System {
    pub(super) fn create_query_heap12(
        &mut self,
        img: &mut Image,
        desc: u64,
        iid: u64,
        out: u64,
    ) -> Result<u64> {
        if out != 0 {
            img.put64(out, 0)?;
        }
        let Ok(spec @ [kind, count, node]) = words::<3>(img, desc) else {
            return Ok(dxgi::INVALID_ARG);
        };
        let remote = cfg!(feature = "lab") && std::env::var_os("BLACK_LAB_DIR").is_some();
        let status = self.query_pool12(img, spec, iid, out, remote)?;
        let log = &mut self.gpu12.queries.logged;
        if *log < 16 && (self.guest_debug || status == UNSUPPORTED) {
            *log += 1;
            eprintln!(
                "compat D3D12 CreateQueryHeap type={kind} count={count} node={node:#x} remote={remote} status={status:#x}"
            );
        }
        Ok(status)
    }

    fn query_pool12(
        &mut self,
        img: &mut Image,
        [kind, count, node]: [u32; 3],
        iid: u64,
        out: u64,
        remote: bool,
    ) -> Result<u64> {
        if count == 0 || node > 1 || !matches!(kind, 0..=5 | 7) {
            return Ok(dxgi::INVALID_ARG);
        }
        let Ok(p) = img.offset(iid, 16) else {
            return Ok(dxgi::INVALID_ARG);
        };
        if !QueryHeap.interface(u128::from_le_bytes(img.mem[p..p + 16].try_into().unwrap())) {
            return Ok(0x80004002);
        }
        if remote || kind > 1 {
            return Ok(UNSUPPORTED);
        }
        let g = &self.gpu12;
        if count > MAX_QUERIES
            || (out != 0
                && (g.queries.pools.len() >= 4096 || count > MAX_QUERIES - g.queries.count))
        {
            return Ok(OUT_OF_MEMORY);
        }
        let mut raw = std::ptr::null_mut();
        let dest = if out == 0 {
            std::ptr::null_mut()
        } else {
            &mut raw
        };
        match unsafe { black_query_pool12(g.raw, kind, count, dest) } {
            0 => {}
            -1 | -2 | -10 => return Ok(OUT_OF_MEMORY),
            -8 => return Ok(UNSUPPORTED),
            -4 => return Ok(0x887a0005),
            code => return Err(format!("D3D12 Vulkan create query pool returned {code}")),
        }
        if out == 0 {
            return Ok(1);
        }
        let pool = Pool {
            gpu: g.raw,
            raw,
            serial: g.serial + 1,
            kind,
            count,
            refs: 1,
        };
        let refs = g.objects[Device as usize]
            .refs
            .checked_add(1)
            .ok_or("D3D12 device reference overflow")?;
        let ptr = self.child12(img, QueryHeap, iid, out)?;
        let g = &mut self.gpu12;
        g.serial = pool.serial;
        g.queries.pools.insert(ptr, pool);
        g.queries.count += count;
        g.objects[Device as usize].refs = refs;
        Ok(0)
    }

    pub(super) fn query_ref12(&mut self, ptr: u64, add: bool) -> Result<u64> {
        let g = &mut self.gpu12;
        let pool = g
            .queries
            .pools
            .get_mut(&ptr)
            .ok_or("unknown D3D12 query heap")?;
        pool.refs = if add {
            pool.refs
                .checked_add(1)
                .ok_or("D3D12 query heap reference overflow")?
        } else {
            pool.refs - 1
        };
        let refs = pool.refs;
        if refs == 0 {
            g.queries.count -= pool.count;
            g.queries.pools.remove(&ptr);
            g.names.remove(&ptr);
            g.memory.priorities.remove(&ptr);
            let device = &mut g.objects[Device as usize];
            device.refs = device
                .refs
                .checked_sub(1)
                .ok_or("D3D12 device reference underflow")?;
            if device.refs == 0 {
                g.names.remove(&device.address);
            }
            self.free(ptr);
        }
        Ok(u64::from(refs))
    }
}

#[test]
fn query_heap_validation_cannot_create_objects_without_a_local_adapter() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let iid = image.stack - 128;
    let out = iid + 16;
    let p = image.writable(iid, 16).unwrap();
    image.mem[p..p + 16].copy_from_slice(&QueryHeap.iid().to_le_bytes());
    for (spec, expected) in [
        ([0, 0, 0], dxgi::INVALID_ARG),
        ([0, 1, 2], dxgi::INVALID_ARG),
        ([6, 1, 0], dxgi::INVALID_ARG),
        ([7, 1, 0], UNSUPPORTED),
        ([0, MAX_QUERIES + 1, 1], OUT_OF_MEMORY),
        ([0, 1, 1], UNSUPPORTED),
        ([1, 2, 0], UNSUPPORTED),
    ] {
        assert_eq!(
            sys.query_pool12(&mut image, spec, iid, out, false).unwrap(),
            expected
        );
    }
    assert_eq!(
        sys.query_pool12(&mut image, [1, 2, 0], iid, 0, true)
            .unwrap(),
        UNSUPPORTED
    );
    image.put64(out, u64::MAX).unwrap();
    assert_eq!(
        sys.create_query_heap12(&mut image, 0, iid, out).unwrap(),
        dxgi::INVALID_ARG
    );
    assert_eq!(image.read64(out).unwrap(), 0);
    assert!(sys.gpu12.queries.pools.is_empty());
    assert_eq!(sys.gpu12.queries.count, 0);
}
