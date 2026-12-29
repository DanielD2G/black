// The parent module owns the scheduler. Armed timers and registrations use
// the same wait list as TP_WAIT, so no host callback can race guest teardown.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone, Copy)]
enum Kind {
    Timer {
        queue: Option<u64>,
        period: u32,
    },
    Wait {
        object: u64,
        timeout: u32,
        once: bool,
    },
}

#[derive(Default)]
pub(super) struct Instance {
    id: u64,
    long: bool,
    module: u64,
    event: u64,
}

#[derive(Default)]
pub(super) struct Timers {
    queues: BTreeSet<u64>,
    kinds: BTreeMap<u64, Kind>,
    // Deleted registrations may still have callbacks in flight.
    draining: BTreeMap<u64, (Rc<Cell<usize>>, u64)>,
}

fn relative(ms: u32) -> i64 {
    -i64::from(ms) * 10_000
}

impl Pools {
    pub(super) fn begin_instance(&mut self, tid: u32, id: u64, cpu: &mut Cpu) {
        let worker = self.workers.get_mut(&tid).unwrap();
        worker.instance.id = id;
        let job = worker.current.as_ref().unwrap();
        match self.timers.kinds.get(&job.handle) {
            Some(Kind::Timer { queue: Some(_), .. }) | Some(Kind::Wait { .. }) => {
                cpu.gpr[1] = job.data;
                cpu.gpr[2] = u64::from(
                    job.wait_result == Some(258)
                        || matches!(self.timers.kinds[&job.handle], Kind::Timer { .. }),
                );
            }
            _ if job.wait_result == Some(u64::MAX) => cpu.gpr[1] = job.data,
            _ => cpu.gpr[1] = id,
        }
    }
}

impl Vm<'_> {
    fn arm_registration(&mut self, id: u64, wait: Option<Wait>) -> bool {
        let s = &mut self.scheduler;
        let old = s.pools.armed.remove(&id).is_some();
        s.blocked -= usize::from(old);
        if let Some(wait) = wait {
            s.pools.armed.insert(id, wait);
            s.blocked += 1;
            s.until = self.blocks;
        }
        old
    }

    pub(super) fn end_instance(&mut self, tid: u32) -> Result<()> {
        let pools = &mut self.scheduler.pools;
        let worker = pools.workers.get_mut(&tid).unwrap();
        let Some(job) = worker.current.as_ref() else {
            return Ok(());
        };
        let instance = std::mem::take(&mut worker.instance);
        let id = job.handle;
        if let Some((count, event)) = pools.timers.draining.remove(&id) {
            count.set(count.get() - 1);
            if count.get() == 0 {
                if event != 0 {
                    self.sys.sync.signal(event, true);
                }
                self.scheduler.until = self.blocks;
            } else if pools
                .workers
                .values()
                .filter(|w| w.current.as_ref().is_some_and(|j| j.handle == id))
                .count()
                > 1
            {
                pools.timers.draining.insert(id, (count, event));
            }
        }
        if let Some(&kind) = pools.timers.kinds.get(&id) {
            match kind {
                Kind::Wait {
                    object,
                    timeout,
                    once: false,
                } => {
                    let due = (timeout != u32::MAX).then(|| relative(timeout));
                    if let Ok(wait) = self.sys.sync.pool_wait(object, due) {
                        self.arm_registration(id, Some(wait));
                    }
                }
                Kind::Timer { period, .. } if period != 0 && !pools.armed.contains_key(&id) => {
                    self.arm_registration(id, Some(Wait::timer(relative(period))));
                }
                _ => {}
            }
        }
        if instance.event != 0 {
            self.sys.sync.signal(instance.event, true);
        }
        if instance.module != 0 {
            self.sys.free_library(&mut self.image, instance.module)?;
            if let Some(request) = self.sys.libraries.pending.take() {
                self.finish_library(request)?;
                self.table.sync(&self.image);
            }
        }
        Ok(())
    }

    fn pool_error(&mut self, error: u32) -> Result<Option<Wait>> {
        crate::win::set_error(&mut self.image, error)?;
        self.cpu.gpr[0] = 0;
        Ok(None)
    }

    fn delete_registrations(&mut self, ids: &[u64], event: u64) -> Result<Option<Wait>> {
        if event != 0 && event != u64::MAX && !self.sys.sync.is_event(event) {
            return self.pool_error(6);
        }
        let remaining = Rc::new(Cell::new(0));
        for &id in ids {
            self.arm_registration(id, None);
            let pools = &mut self.scheduler.pools;
            pools.wait(id, true)?;
            let work = pools.work.remove(&id).unwrap();
            pools.timers.kinds.remove(&id);
            let active = work.outstanding.unwrap().get();
            if active != 0 {
                remaining.set(remaining.get() + active);
                pools.timers.draining.insert(
                    id,
                    (remaining.clone(), if event == u64::MAX { 0 } else { event }),
                );
            }
        }
        self.cpu.gpr[0] = 1;
        if remaining.get() == 0 {
            if event != 0 && event != u64::MAX {
                self.sys.sync.signal(event, true);
            }
            return Ok(None);
        }
        if event == u64::MAX {
            return Ok(Some(Wait::unregister(remaining)));
        }
        self.pool_error(997)
    }

    pub(super) fn extended_pool(&mut self, op: &str) -> Result<Option<Wait>> {
        let [a, b, c, d] = [
            self.cpu.gpr[1],
            self.cpu.gpr[2],
            self.cpu.gpr[8],
            self.cpu.gpr[9],
        ];
        let sp = self.cpu.gpr[4] - 8;
        let pools = &mut self.scheduler.pools;
        self.cpu.gpr[0] = match op {
            "CreateTimerQueue" => {
                let id = pools.id();
                pools.timers.queues.insert(id);
                id
            }
            "DeleteTimerQueue" | "DeleteTimerQueueEx" => {
                let event = if op.ends_with("Ex") { b } else { 0 };
                if !pools.timers.queues.contains(&a) {
                    return self.pool_error(6);
                }
                if event != 0 && event != u64::MAX && !self.sys.sync.is_event(event) {
                    return self.pool_error(6);
                }
                pools.timers.queues.remove(&a);
                let ids: Vec<_> = pools
                    .timers
                    .kinds
                    .iter()
                    .filter_map(|(&id, &k)| {
                        matches!(k,Kind::Timer{queue:Some(q),..} if q==a).then_some(id)
                    })
                    .collect();
                return self.delete_registrations(&ids, event);
            }
            "CreateThreadpoolTimer"
            | "RegisterWaitForSingleObject"
            | "CreateTimerQueueTimer"
            | "QueueUserWorkItem" => {
                let modern = op == "CreateThreadpoolTimer";
                let simple = op == "QueueUserWorkItem";
                let (start, data) = if modern || simple { (a, b) } else { (c, d) };
                if self.image.callable(start).is_err() {
                    return self.pool_error(87);
                }
                let (pool, priority) = if modern {
                    let Ok(env) = environment(&self.image, c) else {
                        return self.pool_error(87);
                    };
                    env
                } else {
                    (0, 1)
                };
                if pools.open(pool).is_err() {
                    return self.pool_error(6);
                }
                let handle = if simple { 0 } else { pools.id() };
                let job = Work {
                    pool,
                    priority,
                    handle,
                    start,
                    data,
                    outstanding: (!simple).then(Default::default),
                    wait_result: None,
                };
                if simple {
                    // Legacy work takes its context in RCX, without a callback instance.
                    self.submit(Work {
                        wait_result: Some(u64::MAX),
                        ..job
                    })?;
                    1
                } else {
                    let (kind, wait) = if modern {
                        (
                            Kind::Timer {
                                queue: None,
                                period: 0,
                            },
                            None,
                        )
                    } else {
                        if self.image.writable(a, 8).is_err() {
                            return self.pool_error(998);
                        }
                        let delay = self.image.read64(sp + 40)? as u32;
                        let extra = self.image.read64(sp + 48)? as u32;
                        if op == "RegisterWaitForSingleObject" {
                            let due = (delay != u32::MAX).then(|| relative(delay));
                            let Ok(wait) = self.sys.sync.pool_wait(b, due) else {
                                return self.pool_error(6);
                            };
                            (
                                Kind::Wait {
                                    object: b,
                                    timeout: delay,
                                    once: extra & 8 != 0,
                                },
                                Some(wait),
                            )
                        } else {
                            if b != 0 && !pools.timers.queues.contains(&b) {
                                return self.pool_error(6);
                            }
                            let flags = self.image.read64(sp + 56)? as u32;
                            (
                                Kind::Timer {
                                    queue: Some(b),
                                    period: if flags & 8 != 0 { 0 } else { extra },
                                },
                                Some(Wait::timer(relative(delay))),
                            )
                        }
                    };
                    pools.timers.kinds.insert(handle, kind);
                    pools.work.insert(handle, job);
                    self.arm_registration(handle, wait);
                    if modern {
                        handle
                    } else {
                        self.image.put64(a, handle)?;
                        1
                    }
                }
            }
            "ChangeTimerQueueTimer" | "DeleteTimerQueueTimer" => {
                let Some(Kind::Timer {
                    queue: Some(q),
                    period,
                }) = pools.timers.kinds.get_mut(&b)
                else {
                    return self.pool_error(6);
                };
                if a != *q {
                    return self.pool_error(6);
                }
                if op == "DeleteTimerQueueTimer" {
                    return self.delete_registrations(&[b], c);
                }
                *period = d as u32;
                self.arm_registration(b, Some(Wait::timer(relative(c as u32))));
                1
            }
            "UnregisterWait" | "UnregisterWaitEx" => {
                if !matches!(pools.timers.kinds.get(&a), Some(Kind::Wait { .. })) {
                    return self.pool_error(6);
                }
                return self.delete_registrations(&[a], if op.ends_with("Ex") { b } else { 0 });
            }
            "SetThreadpoolTimer"
            | "SetThreadpoolTimerEx"
            | "IsThreadpoolTimerSet"
            | "WaitForThreadpoolTimerCallbacks"
            | "CloseThreadpoolTimer" => {
                let Some(Kind::Timer {
                    queue: None,
                    period,
                }) = pools.timers.kinds.get_mut(&a)
                else {
                    return self.pool_error(6);
                };
                match op {
                    "IsThreadpoolTimerSet" => {
                        u64::from(pools.armed.contains_key(&a) || *period != 0)
                    }
                    "WaitForThreadpoolTimerCallbacks" => {
                        self.cpu.gpr[0] = 0;
                        return pools.wait(a, b as u32 != 0);
                    }
                    "CloseThreadpoolTimer" => {
                        pools.timers.kinds.remove(&a);
                        pools.work.remove(&a);
                        self.arm_registration(a, None);
                        0
                    }
                    _ => {
                        let wait = if b == 0 {
                            None
                        } else {
                            let Ok(time) = self.image.read64(b) else {
                                return self.pool_error(998);
                            };
                            Some(Wait::timer(time as i64))
                        };
                        *period = if b == 0 { 0 } else { c as u32 };
                        self.arm_registration(a, wait).into()
                    }
                }
            }
            "CallbackMayRunLong"
            | "FreeLibraryWhenCallbackReturns"
            | "SetEventWhenCallbackReturns" => {
                let Some(instance) = pools
                    .workers
                    .get_mut(&self.image.tid)
                    .map(|w| &mut w.instance)
                    .filter(|i| i.id == a && a != 0)
                else {
                    return self.pool_error(87);
                };
                match op {
                    "CallbackMayRunLong" if !instance.long => {
                        instance.long = true;
                        1
                    }
                    "FreeLibraryWhenCallbackReturns" if instance.module == 0 && b != 0 => {
                        instance.module = b;
                        0
                    }
                    "SetEventWhenCallbackReturns"
                        if instance.event == 0 && self.sys.sync.is_event(b) =>
                    {
                        instance.event = b;
                        0
                    }
                    _ => return self.pool_error(87),
                }
            }
            _ => unreachable!(),
        };
        Ok(None)
    }
}
