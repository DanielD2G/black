use super::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering::Relaxed},
};

const UNSUPPORTED: u64 = 0x887a0004;
const OUT_OF_MEMORY: u64 = 0x8007000e;
const MAX_QUERIES: u32 = 1 << 20;

unsafe extern "C" {
    fn black_query_pool12(gpu: *mut c_void, kind: u32, count: u32, out: *mut *mut c_void) -> i32;
    fn black_query_release12(gpu: *mut c_void, pool: *mut c_void);
    fn black_query_begin12(gpu: *mut c_void, pool: *mut c_void, index: u32, precise: i32) -> i32;
    fn black_query_end12(gpu: *mut c_void, pool: *mut c_void, index: u32) -> i32;
    fn black_query_resolve12(
        gpu: *mut c_void,
        pool: *mut c_void,
        first: u32,
        count: u32,
        binary: i32,
        destination: *mut c_void,
        offset: u64,
    ) -> i32;
}

// A connected group of logical queries needs one Vulkan slot per interval
// between changes of membership. Only the first Begin owns the final count.
#[derive(Default)]
pub(super) struct Scope {
    // The kind of each, and the handle of its heap.
    active: BTreeMap<(u64, u32), (u32, u64)>,
    intervals: Arc<AtomicU32>,
}

impl Scope {
    pub(super) fn split(&self) {
        self.intervals.fetch_add(1, Relaxed);
    }

    /// What a thread that goes on with the list has to know.
    pub(super) fn open(&self) -> Open {
        let place = |(q, &(kind, heap)): (&(u64, u32), &(u32, u64))| (heap, q.1, kind);
        Open(self.active.iter().map(place).collect())
    }

    fn change(&mut self, serial: u64, call: &Call) -> Result<()> {
        let key = (serial, call.first);
        if call.method == Method::BeginQuery {
            if self.active.contains_key(&key) {
                return Err("duplicate D3D12 BeginQuery on active slot".into());
            }
            self.active.insert(key, (call.kind, call.heap));
        } else if self.active.get(&key).is_some_and(|q| q.0 == call.kind) {
            self.active.remove(&key);
        } else {
            return Err("D3D12 EndQuery without matching BeginQuery".into());
        }
        if !self.active.is_empty() {
            self.split();
        }
        Ok(())
    }
}

/// The occlusion queries that a list began and did not end: their heaps, places
/// and kinds. Nothing can close the list before they end.
#[derive(Default)]
pub(crate) struct Open(Vec<(u64, u32, u32)>);

impl Open {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// None if this call does not go with those before it. The dispatcher has
    /// to say so, and it follows more of them than a program should need.
    pub(crate) fn follow(&mut self, call: &Call) -> Option<()> {
        if call.method == Method::ResolveQueryData || call.kind == TIMESTAMP {
            return Some(());
        }
        let new = (call.heap, call.first, call.kind);
        let place = (self.0.iter()).position(|q| (q.0, q.1) == (new.0, new.1));
        match place {
            None if call.method == Method::BeginQuery && self.0.len() < 64 => self.0.push(new),
            Some(i) if call.method == Method::EndQuery && self.0[i] == new => {
                self.0.swap_remove(i);
            }
            _ => return None,
        }
        Some(())
    }
}

pub(super) struct Operation {
    intervals: Option<Arc<AtomicU32>>,
    begin: bool,
    binary: bool,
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
    ranges: BTreeMap<u32, Interval>,
}

impl Drop for Pool {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { black_query_release12(self.gpu, self.raw) };
        }
    }
}

const TIMESTAMP: u32 = 2;

/// The arguments of a query command.
#[derive(Clone)]
pub(crate) struct Call {
    method: Method,
    heap: u64,
    kind: u32,
    first: u32,
    count: u32,
    // The buffer that takes the results, and where.
    pub(super) destination: Option<(u64, u64)>,
}

impl Call {
    fn new(method: Method, cpu: &Cpu, resolve: Option<[u64; 3]>) -> Self {
        Self {
            method,
            heap: cpu.gpr[2],
            kind: cpu.gpr[8] as u32,
            first: cpu.gpr[9] as u32,
            count: resolve.map_or(1, |[count, ..]| count as u32),
            destination: resolve.map(|[_, buffer, offset]| (buffer, offset)),
        }
    }

    pub(super) fn load(method: Method, img: &Image, cpu: &Cpu) -> Result<Self> {
        let resolve = if method == Method::ResolveQueryData {
            let stack = cpu.gpr[4].checked_add(40).ok_or("D3D12 query stack")?;
            img.offset(stack, 24)?;
            let word = |i: u64| img.read64(stack + 8 * i);
            Some([word(0)?, word(1)?, word(2)?])
        } else {
            None
        };
        Ok(Self::new(method, cpu, resolve))
    }

    /// Takes the arguments of a call, unless its kind cannot be right.
    pub(crate) fn capture(method: Method, cpu: &Cpu) -> Option<Self> {
        let resolve = if method == Method::ResolveQueryData {
            let words: [u32; 6] = batch_args::read(&cpu.fast, cpu.gpr[4].checked_add(40)?)?;
            Some([0, 2, 4].map(|i| u64::from(words[i]) | u64::from(words[i + 1]) << 32))
        } else if matches!(
            (method, cpu.gpr[8] as u32),
            (_, 0 | 1) | (Method::EndQuery, TIMESTAMP)
        ) {
            None
        } else {
            return None;
        };
        Some(Self::new(method, cpu, resolve))
    }
}

#[derive(Default)]
pub(super) struct Queries {
    pools: BTreeMap<u64, Pool>,
    count: u32,
    logged: u8,
    run: Option<Run>,
}

impl Queries {
    pub(super) fn owns(&self, ptr: u64) -> bool {
        self.pools.contains_key(&ptr)
    }

    /// A heap that only lists know, as it has nothing on the GPU.
    #[cfg(test)]
    pub(super) fn test_heap(&mut self, handle: u64) {
        let pool = Pool {
            gpu: std::ptr::null_mut(),
            raw: std::ptr::null_mut(),
            serial: handle + 100,
            kind: 0,
            count: 8,
            refs: 1,
            ranges: BTreeMap::new(),
        };
        self.pools.insert(handle, pool);
    }

    pub(super) fn clear(&mut self) {
        self.run = None;
        self.pools.clear();
        self.count = 0;
    }

    /// The command that a list keeps for this call.
    pub(super) fn command(
        &self,
        call: &Call,
        memory: &memory::Memory,
        list: &mut CommandList,
    ) -> CallResult<Operation> {
        let &Call {
            method,
            heap: handle,
            kind: query,
            first,
            count,
            destination,
        } = call;
        let Some(heap) = self.pools.get(&handle) else {
            return Err(format!("D3D12 {method:?} on unknown or released query heap").into());
        };
        let resolve = method == Method::ResolveQueryData;
        let begin = method == Method::BeginQuery;
        if !matches!(
            (heap.kind, query, list.kind),
            (0, 0 | 1, 0) | (1, 2, 0 | 2) | (5, 2, 3)
        ) || (begin && query == 2)
        {
            return Err(CallError::from(format!(
                "invalid D3D12 {method:?} heap={} type={query} first={first} count={count} capacity={}",
                heap.kind, heap.count
            )));
        }
        if count == 0 || first >= heap.count || count > heap.count - first {
            let name = if query == 2 { "timestamp" } else { "occlusion" };
            return Err(format!("invalid D3D12 {method:?} {name} range").into());
        }
        let destination = match destination {
            Some((buffer, offset)) => {
                let dst = memory.query_destination(buffer, offset, u64::from(count) * 8)?;
                Some((dst, offset))
            }
            None => None,
        };
        let mut intervals = None;
        if query != 2 && !resolve {
            if begin && list.occlusion.is_none() {
                let scope = Scope::default();
                intervals = Some(scope.intervals.clone());
                list.occlusion = Some(scope);
            }
            let scope = list
                .occlusion
                .as_mut()
                .ok_or("D3D12 EndQuery without matching BeginQuery")?;
            scope.change(heap.serial, call)?;
            if scope.active.is_empty() {
                list.occlusion = None;
            }
        } else if resolve && let Some(scope) = &list.occlusion {
            if scope
                .active
                .range((heap.serial, first)..(heap.serial, first + count))
                .next()
                .is_some()
            {
                return Err("D3D12 ResolveQueryData before EndQuery".into());
            }
            scope.split();
        }
        Ok(Operation {
            intervals,
            begin,
            binary: query == 1,
            heap: handle,
            serial: heap.serial,
            first,
            count,
            destination,
        })
    }

    pub(super) fn execute(&mut self, op: &Operation, memory: &mut memory::Memory) -> Result<bool> {
        let q = self
            .pools
            .get_mut(&op.heap)
            .filter(|q| q.serial == op.serial)
            .ok_or("released D3D12 query heap")?;
        if let Some((dst, offset)) = op.destination {
            if let Some(run) = &mut self.run {
                run.pause()?;
            }
            memory.write_query(dst, offset, u64::from(op.count) * 8, |heap, start| {
                q.resolve(op, heap, start)
            })?;
            return Ok(true);
        }
        if op.begin {
            q.ranges.remove(&op.first);
        }
        if q.kind == 0 {
            if let Some(run) = &mut self.run {
                run.pause()?;
                let key = (q.serial, op.first);
                if op.begin {
                    run.active.insert(key, run.next);
                    run.precise += u32::from(!op.binary);
                } else {
                    let start = run
                        .active
                        .remove(&key)
                        .ok_or("unmatched D3D12 query interval")?;
                    q.ranges.insert(
                        op.first,
                        Interval {
                            series: run.series.clone(),
                            start,
                            end: run.next,
                        },
                    );
                    run.precise -= u32::from(!op.binary);
                    if run.active.is_empty() {
                        self.run = None;
                    }
                }
                return Ok(false);
            }
            if let Some(count) = &op.intervals
                && count.load(Relaxed) > 1
            {
                self.run = Some(Run::new(q.gpu, count.load(Relaxed), op)?);
                return Ok(false);
            }
        }
        if op.begin {
            vk(
                unsafe { black_query_begin12(q.gpu, q.raw, op.first, i32::from(!op.binary)) },
                "BeginQuery",
            )
        } else {
            vk(
                unsafe { black_query_end12(q.gpu, q.raw, op.first) },
                "EndQuery",
            )
        }?;
        Ok(true)
    }

    pub(super) fn running(&self) -> bool {
        self.run.is_some()
    }

    pub(super) fn pause(&mut self) -> Result<()> {
        if let Some(run) = &mut self.run {
            run.pause()?;
        }
        Ok(())
    }

    // MoltenVK can associate an empty query outside a render pass with a
    // neighboring draw. Empty intervals have no physical slot and sum to zero.
    pub(super) fn before_draw(&mut self, cmd: &Command) -> Result<()> {
        if let Some(run) = &mut self.run
            && !run.open
        {
            match cmd {
                Command::Draw(_)
                | Command::Surface(surfaces::Operation {
                    action: surfaces::Action::Draw(_),
                    ..
                }) => {}
                Command::Indirect(batch) if batch.device_draw() => {}
                _ => return Ok(()),
            }
            let s = &run.series;
            vk(
                unsafe { black_query_begin12(s.gpu, s.raw, run.next, i32::from(run.precise != 0)) },
                "BeginQuery interval",
            )?;
            run.next += 1;
            run.open = true;
        }
        Ok(())
    }
}

mod intervals;
use intervals::{Interval, Run};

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
        if !QueryHeap.supports(u128::from_le_bytes(img.mem[p..p + 16].try_into().unwrap())) {
            return Ok(0x80004002);
        }
        if remote || !matches!(kind, 0 | 1 | 5) {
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
        match unsafe { black_query_pool12(g.raw, kind.min(1), count, dest) } {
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
            ranges: BTreeMap::new(),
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

#[cfg(test)]
pub(super) fn test_call(method: Method, heap: u64, first: u32, kind: u32) -> Call {
    Call {
        method,
        heap,
        kind,
        first,
        count: 1,
        destination: None,
    }
}

#[test]
fn crossing_occlusion_queries_match_by_heap_slot_and_kind() -> Result<()> {
    let mut scope = Scope::default();
    let mut open = Open::default();
    // A thread without the device follows them like the device does.
    let mut change = |heap, index, kind, begin| {
        let method = [Method::EndQuery, Method::BeginQuery][usize::from(begin)];
        let call = test_call(method, heap, index, kind);
        let result = scope.change(heap + 100, &call);
        assert_eq!(open.follow(&call).is_some(), result.is_ok());
        let mut known = scope.open().0;
        known.sort_unstable();
        open.0.sort_unstable();
        assert_eq!(open.0, known);
        result
    };
    change(7, 0, 0, true)?;
    assert!(change(7, 0, 1, true).is_err());
    change(8, 0, 1, true)?;
    change(7, 1, 0, true)?;
    assert!(change(7, 0, 1, false).is_err());
    change(7, 0, 0, false)?;
    change(8, 0, 1, false)?;
    change(7, 1, 0, false)?;
    assert!(change(7, 0, 0, false).is_err());
    scope.split();
    assert_eq!(scope.intervals.load(Relaxed), 6);
    assert!(scope.active.is_empty() && open.is_empty());
    Ok(())
}
