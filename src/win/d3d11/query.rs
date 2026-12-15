use super::*;
use std::collections::HashMap;

const ASYNC: u128 = 0x3bddf633131b989c42581e154b35d0cd;
const QUERY: u128 = 0xfd0a5608d1444db8425e87b7d6c00747;
const EVENT: u32 = 0;
const TIMESTAMP: u32 = 2;
const DISJOINT: u32 = 3;

unsafe extern "C" {
    fn black_gpu_clock11(gpu: *mut c_void, out: *mut *mut c_void) -> i32;
    fn black_gpu_clock_release11(clock: *mut c_void);
    fn black_gpu_mark11(gpu: *mut c_void, clock: *mut c_void, part: u32, batch: *mut u64) -> i32;
    fn black_gpu_poll11(
        gpu: *mut c_void,
        clock: *mut c_void,
        batch: u64,
        flush: i32,
        submitted: *mut i32,
        out: *mut u64,
    ) -> i32;
    fn black_gpu_tick_hz11(gpu: *mut c_void) -> u64;
}

#[derive(Default)]
struct Query {
    kind: u32,
    refs: u32,
    clock: *mut c_void,
    batch: u64,
    active: bool,
    #[cfg(feature = "lab")]
    id: u32,
    #[cfg(feature = "lab")]
    cached: Option<[u64; 2]>,
}

impl Drop for Query {
    fn drop(&mut self) {
        unsafe { black_gpu_clock_release11(self.clock) };
    }
}

impl Query {
    fn valid_marker(&self, begin: bool) -> bool {
        if self.kind == DISJOINT {
            begin != self.active
        } else {
            !begin
        }
    }

    fn mark(&mut self, raw: *mut c_void, begin: bool, submitted: &mut bool) -> Result<()> {
        if *submitted && self.kind != EVENT {
            check(unsafe { black_gpu_resume11(raw, 0) }, "resume query")?;
            *submitted = false;
        }
        let part = u32::from(self.kind == DISJOINT && !begin);
        check(
            unsafe { black_gpu_mark11(raw, self.clock, part, &mut self.batch) },
            "query marker",
        )?;
        self.active = begin;
        Ok(())
    }

    fn poll(&self, raw: *mut c_void, flush: bool, pending: &mut bool) -> (i32, [u64; 2]) {
        let mut ticks = [0u64; 2];
        let mut submitted = 0;
        let status = unsafe {
            black_gpu_poll11(
                raw,
                self.clock,
                self.batch,
                flush.into(),
                &mut submitted,
                ticks.as_mut_ptr(),
            )
        };
        *pending |= submitted != 0;
        (status, ticks)
    }

    fn size(&self) -> u32 {
        match self.kind {
            EVENT => 4,
            TIMESTAMP => 8,
            _ => 16,
        }
    }
}

#[derive(Default)]
pub(super) struct Queries {
    pub table: u64,
    objects: HashMap<u64, Query>,
}

impl Queries {
    #[cfg(feature = "lab")]
    pub(super) fn cache(&mut self, ptr: u64, id: u32, ticks: [u64; 2]) -> Result<()> {
        let q = self
            .objects
            .get_mut(&ptr)
            .ok_or("unknown presented query")?;
        if q.id != id || q.active || q.batch == 0 {
            return Err("invalid presented query".into());
        }
        q.cached = Some(ticks);
        Ok(())
    }

    pub(super) fn live(&self) -> bool {
        !self.objects.is_empty()
    }

    pub(super) fn contains(&self, ptr: u64) -> bool {
        self.objects.contains_key(&ptr)
    }
}

impl System {
    pub(super) fn create_query11(
        &mut self,
        image: &mut Image,
        desc: u64,
        out: u64,
        remote: bool,
    ) -> Result<u64> {
        if out != 0 {
            image.put64(out, 0)?;
        }
        if desc == 0 {
            return Ok(dxgi::INVALID_ARG);
        }
        let [kind, flags] = words(image, desc)?;
        if kind > 15 || flags > 1 || (flags != 0 && kind != 5) {
            return Ok(dxgi::INVALID_ARG);
        }
        if !matches!(kind, EVENT | TIMESTAMP | DISJOINT) {
            return Ok(0x887a0004);
        }
        let mut query = Query {
            kind,
            refs: 1,
            ..Query::default()
        };
        if kind != EVENT {
            let addr = if remote || out == 0 {
                std::ptr::null_mut()
            } else {
                &mut query.clock
            };
            match unsafe { black_gpu_clock11(self.gpu.raw, addr) } {
                0 => (),
                -8 => return Ok(0x887a0004),
                -1 | -2 => return Ok(0x8007000e),
                code => check(code, "timestamp query creation")?,
            }
        }
        if out == 0 {
            return Ok(1);
        }
        if self.gpu.queries.table == 0 {
            let obj = self.interface11(
                image,
                &[
                    (3, "GetDevice"),
                    (4, "GetPrivateData"),
                    (5, "SetPrivateData"),
                    (6, "SetPrivateDataInterface"),
                    (7, "GetDataSize"),
                    (8, "GetDesc"),
                ],
            )?;
            self.gpu.queries.table = image.read64(obj)?;
        }
        let ptr = self.alloc(image, 8)?;
        image.put64(ptr, self.gpu.queries.table)?;
        image.put64(out, ptr)?;
        #[cfg(feature = "lab")]
        if let Some(client) = self.gpu.draw.remote.as_mut() {
            query.id = client.create_query(kind)?;
        }
        self.gpu.queries.objects.insert(ptr, query);
        Ok(0)
    }

    pub(super) fn query_object11(
        &mut self,
        method: &str,
        cpu: &Cpu,
        image: &mut Image,
    ) -> Result<u64> {
        let [this, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let objects = &mut self.gpu.queries.objects;
        let q = objects.get_mut(&this).ok_or("unknown D3D11 query")?;
        match method {
            "GetDataSize" => Ok(u64::from(q.size())),
            "GetDesc" => {
                image.put64(b, u64::from(q.kind))?;
                Ok(0)
            }
            "Release" => {
                q.refs -= 1;
                if q.refs != 0 {
                    return Ok(u64::from(q.refs));
                }
                #[cfg(feature = "lab")]
                if let Some(client) = self.gpu.draw.remote.as_mut() {
                    client.forget_query(q.id);
                    client.record(lab::DROP_QUERY, &[q.id], &[])?;
                }
                objects.remove(&this);
                self.gpu.metadata.retain(|&(ptr, _), _| ptr != this);
                self.free(this);
                Ok(0)
            }
            "QueryInterface" | "AddRef" => {
                if method == "QueryInterface" {
                    if b == 0 || c == 0 {
                        return Ok(0x80004003);
                    }
                    let p = image.offset(b, 16)?;
                    let iid = u128::from_le_bytes(image.mem[p..p + 16].try_into().unwrap());
                    if !matches!(iid, dxgi::IUNKNOWN | DEVICE_CHILD | ASYNC | QUERY) {
                        image.put64(c, 0)?;
                        return Ok(0x80004002);
                    }
                    image.put64(c, this)?;
                }
                q.refs = q
                    .refs
                    .checked_add(1)
                    .ok_or("D3D11 query reference overflow")?;
                Ok(if method == "AddRef" {
                    u64::from(q.refs)
                } else {
                    0
                })
            }
            _ => unreachable!(),
        }
    }

    pub(super) fn query11(&mut self, method: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let [ptr, out, size] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let Some(q) = self.gpu.queries.objects.get_mut(&ptr) else {
            return Ok(dxgi::INVALID_ARG);
        };
        if method != "GetData" {
            let begin = method == "Begin";
            if !q.valid_marker(begin) {
                return Ok(0);
            }
            #[cfg(feature = "lab")]
            if let Some(client) = self.gpu.draw.remote.as_mut() {
                client.mark_query(ptr, q.id, begin)?;
                q.active = begin;
                q.batch = 1;
                q.cached = None;
                self.gpu.used = true;
                return Ok(0);
            }
            q.mark(self.gpu.raw, begin, &mut self.gpu.submitted)?;
            self.gpu.used = true;
            return Ok(0);
        }
        let size = size as u32;
        let flags = image.read64(cpu.gpr[4] + 40)? as u32;
        if flags > 1 || (size != 0 && (out == 0 || size != q.size())) {
            return Ok(dxgi::INVALID_ARG);
        }
        if q.batch == 0 || q.active {
            return Ok(1);
        }
        let (status, ticks) = {
            #[cfg(feature = "lab")]
            if let Some(client) = self.gpu.draw.remote.as_mut() {
                if let Some(ticks) = q.cached {
                    (0, ticks)
                } else {
                    let result = client.poll(q.id, flags)?;
                    if result.0 == 0 {
                        q.cached = Some(result.1);
                    }
                    result
                }
            } else {
                q.poll(self.gpu.raw, flags == 0, &mut self.gpu.submitted)
            }
            #[cfg(not(feature = "lab"))]
            q.poll(self.gpu.raw, flags == 0, &mut self.gpu.submitted)
        };
        match status {
            1 => return Ok(1),
            -4 => return Ok(0x887a0005),
            code => check(code, "query poll")?,
        }
        if size != 0 {
            let p = image.writable(out, size as usize)?;
            let bytes = &mut image.mem[p..p + size as usize];
            if q.kind == DISJOINT {
                let hz = unsafe { black_gpu_tick_hz11(self.gpu.raw) };
                bytes[..8].copy_from_slice(&hz.to_le_bytes());
                bytes[8..].copy_from_slice(&u64::from(ticks[1] < ticks[0]).to_le_bytes());
            } else {
                bytes.copy_from_slice(&ticks[0].to_le_bytes()[..size as usize]);
            }
        }
        Ok(0)
    }
}

#[cfg(all(feature = "lab", feature = "apk"))]
impl Queries {
    pub(super) fn create(&mut self, raw: *mut c_void, id: u32, kind: u32) -> Result<()> {
        let key = u64::from(id);
        if key == 0
            || self.objects.len() >= 16384
            || self.objects.contains_key(&key)
            || !matches!(kind, EVENT | TIMESTAMP | DISJOINT)
        {
            return Err("invalid display query".into());
        }
        let mut q = Query {
            kind,
            ..Query::default()
        };
        if kind != EVENT {
            check(
                unsafe { black_gpu_clock11(raw, &mut q.clock) },
                "display timestamp creation",
            )?;
        }
        self.objects.insert(key, q);
        Ok(())
    }

    pub(super) fn release(&mut self, id: u32) -> Result<()> {
        self.objects
            .remove(&u64::from(id))
            .ok_or("unknown display query")?;
        Ok(())
    }

    pub(super) fn mark(
        &mut self,
        raw: *mut c_void,
        id: u32,
        begin: u32,
        submitted: &mut bool,
    ) -> Result<()> {
        let q = self
            .objects
            .get_mut(&u64::from(id))
            .ok_or("unknown display query")?;
        if begin > 1 || !q.valid_marker(begin != 0) {
            return Err("invalid display query marker".into());
        }
        q.mark(raw, begin != 0, submitted)
    }

    pub(super) fn poll(
        &self,
        raw: *mut c_void,
        id: u32,
        flags: u32,
        submitted: &mut bool,
    ) -> Result<(i32, [u64; 2])> {
        let q = self
            .objects
            .get(&u64::from(id))
            .ok_or("unknown display query")?;
        if flags > 1 || q.active || q.batch == 0 {
            return Err("invalid display query poll".into());
        }
        let result = q.poll(raw, flags == 0, submitted);
        if !matches!(result.0, 0 | 1 | -4) {
            check(result.0, "display query poll")?;
        }
        Ok(result)
    }
}
