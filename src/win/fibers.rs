use super::*;

pub(crate) const FIBER_RETURN: u64 = crate::pe::RETURN + 56;

// Retain the host scheduler's CPU, interrupt word, TEB and execution counters.
// A fiber switch only restores guest registers and the guest stack bounds.
struct Context {
    slots: std::sync::Arc<tls::Fibers>,
    ip: u64,
    gpr: [u64; 16],
    ymm: [[u64; 4]; 16],
    mxcsr: u64,
    x87_control: u64,
    top: u64,
    low: u64,
    exception: u64,
}

struct Fiber {
    stack: u64,
    saved: Option<Context>,
}

#[derive(Default)]
pub(super) struct Fibers {
    active: BTreeMap<u32, u64>,
    handles: BTreeMap<u64, Fiber>,
    callbacks: BTreeMap<u32, u64>,
    cleanup: Vec<(u64, u64)>,
}

impl Fibers {
    fn release(&mut self, values: &tls::Fibers) {
        for (&id, &callback) in &self.callbacks {
            if callback != 0 {
                let value = values.take(id);
                if value != 0 {
                    self.cleanup.push((callback, value));
                }
            }
        }
    }
    pub(super) fn owns_stack(&self, base: u64) -> bool {
        self.handles.values().any(|f| f.stack == base)
    }
}

fn fail(img: &mut Image, error: u32) -> Result<u64> {
    set_error(img, error)?;
    Ok(0)
}

impl System {
    pub(crate) fn take_fls(&mut self, exit: Option<u64>) -> Vec<(u64, u64)> {
        if let Some(values) = exit.and_then(|teb| self.tls.current_fls(teb)) {
            self.fibers.release(values);
        }
        std::mem::take(&mut self.fibers.cleanup)
    }

    pub(super) fn fls(&mut self, op: &str, img: &mut Image, a: u64, b: u64) -> Result<u64> {
        let nt = op.starts_with("Rtl");
        let op = op.strip_prefix("Rtl").unwrap_or(op);
        let fibers = &mut self.fibers;
        let values = self.tls.current_fls(img.teb).ok_or("unknown FLS thread")?;
        if op == "FlsAlloc" {
            let out = if nt {
                let Ok(p) = img.writable(b, 4) else {
                    return Ok(0xc0000005);
                };
                Some(p)
            } else {
                None
            };
            let Some(index) = self.tls.alloc_fls() else {
                if nt {
                    return Ok(0xc0000017);
                }
                set_error(img, 8)?;
                return Ok(u32::MAX as u64);
            };
            fibers.callbacks.insert(index, a);
            if let Some(p) = out {
                img.mem[p..p + 4].copy_from_slice(&index.to_le_bytes());
                return Ok(0);
            }
            return Ok(index.into());
        }
        let id = a as u32;
        let Some(&callback) = fibers.callbacks.get(&id) else {
            return if nt {
                Ok(0xc000000d)
            } else if op == "FlsGetValue2" {
                Ok(0)
            } else {
                fail(img, 87)
            };
        };
        match op {
            "FlsSetValue" => {
                values.set(id, b);
            }
            "FlsGetValue" | "FlsGetValue2" => {
                let data = values.get(id);
                if nt {
                    return Ok(if img.put64(b, data).is_ok() {
                        0
                    } else {
                        0xc0000005
                    });
                }
                if op == "FlsGetValue" {
                    set_error(img, 0)?;
                }
                return Ok(data);
            }
            "FlsFree" => {
                self.tls.free_fls(id);
                fibers.callbacks.remove(&id);
                let suspended = fibers
                    .handles
                    .values()
                    .filter_map(|f| f.saved.as_ref().map(|s| &*s.slots));
                for values in self.tls.all_fls().chain(suspended) {
                    let value = values.take(id);
                    if callback != 0 && value != 0 {
                        fibers.cleanup.push((callback, value));
                    }
                }
            }
            _ => unreachable!(),
        }
        Ok(u64::from(!nt))
    }

    pub(super) fn fiber(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let current = self.fibers.active.get(&img.tid).copied();
        let tib = img.teb + 0x20;
        match op {
            "IsThreadAFiber" => Ok(current.is_some().into()),
            "ConvertThreadToFiber" | "ConvertThreadToFiberEx" => {
                if current.is_some() {
                    return fail(img, 1280);
                }
                if op.ends_with("Ex") && b as u32 & !1 != 0 {
                    return fail(img, 87);
                }
                let handle = self.alloc(img, 16)?;
                img.put64(handle, a)?;
                img.put64(tib, handle)?;
                crate::wow::follow_fiber(img)?;
                self.fibers.handles.insert(
                    handle,
                    Fiber {
                        stack: 0,
                        saved: None,
                    },
                );
                self.fibers.active.insert(img.tid, handle);
                Ok(handle)
            }
            "ConvertFiberToThread" => {
                let Some(handle) = current else {
                    return fail(img, 1281);
                };
                let fiber = &self.fibers.handles[&handle];
                if fiber.stack != 0 {
                    return fail(img, 50);
                }
                self.fibers.active.remove(&img.tid);
                self.fibers.handles.remove(&handle);
                self.free(handle);
                img.put64(tib, 0)?;
                crate::wow::follow_fiber(img)?;
                Ok(1)
            }
            "CreateFiber" | "CreateFiberEx" => {
                let (reserve, flags, start, param) = if op.ends_with("Ex") {
                    (b, c as u32, d, img.read64(cpu.gpr[4] + 40)?)
                } else {
                    (0, 0, b, c)
                };
                if flags & !1 != 0 || img.callable(start).is_err() {
                    return fail(img, 87);
                }
                let reserve = if reserve == 0 {
                    img.stack_reserve
                } else {
                    reserve
                };
                let size = a.max(reserve).max(1 << 20);
                if size > crate::pe::MAX_STACK || self.fibers.handles.len() >= 4096 {
                    return fail(img, 8);
                }
                let size = size.next_multiple_of(4096);
                let stack = self.virtual_alloc(img, 0, size, 0x3000, 4)?;
                if stack == 0 {
                    return Ok(0);
                }
                let handle = self.alloc(img, 16)?;
                img.put64(handle, param)?;
                let mut gpr = [0; 16];
                gpr[1] = param;
                gpr[4] = stack + size - 0x108;
                img.put64(gpr[4], FIBER_RETURN)?;
                let saved = Some(Context {
                    slots: Default::default(),
                    ip: start,
                    gpr,
                    ymm: [[0; 4]; 16],
                    mxcsr: cpu.mxcsr,
                    x87_control: cpu.x87_control,
                    top: stack + size,
                    low: stack,
                    exception: u64::MAX,
                });
                self.fibers.handles.insert(handle, Fiber { stack, saved });
                Ok(handle)
            }
            "DeleteFiber" => {
                if a == 0 {
                    return Ok(0);
                }
                if !self
                    .fibers
                    .handles
                    .get(&a)
                    .is_some_and(|f| f.saved.is_some())
                {
                    return fail(img, 87);
                }
                let fiber = self.fibers.handles.remove(&a).unwrap();
                if let Some(saved) = fiber.saved {
                    self.fibers.release(&saved.slots);
                }
                if fiber.stack != 0 {
                    self.virtual_free(img, fiber.stack, 0, 0x8000)?;
                }
                self.free(a);
                Ok(0)
            }
            _ => unreachable!(),
        }
    }

    pub(crate) fn current_fiber(&self, tid: u32) -> Option<u64> {
        self.fibers.active.get(&tid).copied()
    }

    pub(crate) fn exit_fiber(&mut self, img: &mut Image) -> Result<()> {
        if let Some(handle) = self.fibers.active.remove(&img.tid) {
            let fiber = self.fibers.handles.remove(&handle).unwrap();
            if fiber.stack != 0 {
                self.virtual_free(img, fiber.stack, 0, 0x8000)?;
            }
            self.free(handle);
        }
        Ok(())
    }

    pub(crate) fn switch_fiber(&mut self, cpu: &mut Cpu, img: &mut Image, ret: u64) -> Result<u64> {
        let next = cpu.gpr[1];
        let current = self.fibers.active.get(&img.tid).copied();
        cpu.gpr[4] += 8;
        let Some(old) = current else {
            set_error(img, 1281)?;
            return Ok(ret);
        };
        if old == next {
            return Ok(ret);
        }
        let Some(target) = self
            .fibers
            .handles
            .get_mut(&next)
            .and_then(|f| f.saved.take())
        else {
            set_error(img, 87)?;
            return Ok(ret);
        };
        let teb = img.teb;
        let handlers = crate::wow::handlers(teb);
        self.fibers.handles.get_mut(&old).unwrap().saved = Some(Context {
            slots: self.tls.switch_fls(teb, target.slots)?,
            ip: ret,
            gpr: cpu.gpr,
            ymm: cpu.ymm,
            mxcsr: cpu.mxcsr,
            x87_control: cpu.x87_control,
            top: img.read64(teb + 8)?,
            low: img.read64(teb + 16)?,
            exception: img.read_word(handlers)?,
        });
        self.fibers.active.insert(img.tid, next);
        img.put_word(handlers, target.exception)?;
        img.put64(teb + 8, target.top)?;
        img.put64(teb + 16, target.low)?;
        img.put64(teb + 0x20, next)?;
        crate::wow::follow_fiber(img)?;
        cpu.gpr = target.gpr;
        cpu.ymm = target.ymm;
        cpu.mxcsr = target.mxcsr;
        cpu.x87_control = target.x87_control;
        Ok(target.ip)
    }
}
