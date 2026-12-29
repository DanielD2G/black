use super::*;

impl Wait {
    pub(crate) fn timer(ticks: i64) -> Self {
        Self {
            subscription: Default::default(),
            alertable: false,
            target: Target::Sleep,
            until: timer_deadline(ticks).map(|v| v.0),
        }
    }

    pub(crate) fn unregister(count: Rc<Cell<usize>>) -> Self {
        Self {
            subscription: Default::default(),
            target: Target::Callbacks(count, 1),
            alertable: false,
            until: None,
        }
    }
}

impl Sync {
    pub(in crate::win) fn group_affinity(
        &mut self,
        cpu: &mut Cpu,
        image: &mut Image,
        set: bool,
    ) -> Result<u64> {
        let [handle, ptr, previous] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let out = if set { previous } else { ptr };
        if (!set || out != 0) && image.writable(out, 16).is_err() {
            return failure(image, 998, 0);
        }
        let mask = if set {
            if image.offset(ptr, 16).is_err() {
                return failure(image, 998, 0);
            }
            if image.read64(ptr + 8)? != 0 {
                return failure(image, 87, 0);
            }
            let old = self.set_thread_affinity(image, handle, image.read64(ptr)?)?;
            if old == 0 {
                return Ok(0);
            }
            cpu.processor = self.current_processor(image.tid).into();
            old
        } else {
            let tid = match self.thread_state(image.tid, handle, QUERY_INFO) {
                Ok((tid, None)) => tid,
                Ok(_) => return failure(image, 5, 0),
                Err(code) => return failure(image, code, 0),
            };
            self.affinity
                .get(&tid)
                .copied()
                .unwrap_or_else(processor::mask)
        };
        if out != 0 {
            image.put64(out, mask)?;
            image.put64(out + 8, 0)?;
        }
        Ok(1)
    }
}

impl System {
    // Both operations execute under the scheduler's existing import lock.
    pub(in crate::win) fn signal_and_wait(&mut self, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let [signal, wait, timeout, alert] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let Some(target) = self.sync.objects.get(&wait) else {
            return failure(image, 6, WAIT_FAILED);
        };
        if !self.sync.can_wait(wait, target) {
            return failure(image, 5, WAIT_FAILED);
        }
        let op = match self.sync.objects.get(&signal).map(|o| o.state.get()) {
            Some(State::Event { .. }) => "SetEvent",
            Some(State::Mutex { .. }) => "ReleaseMutex",
            Some(State::Semaphore { .. }) => "ReleaseSemaphore",
            _ => return failure(image, 6, WAIT_FAILED),
        };
        let mut args = Cpu::default();
        args.gpr[1] = signal;
        args.gpr[2] = 1;
        if self.synchronize(op, &args, image)? == 0 {
            return Ok(WAIT_FAILED);
        }
        args.gpr[1] = wait;
        args.gpr[2] = timeout;
        args.gpr[8] = alert;
        self.wait_ex("WaitForSingleObjectEx", &args, image)
    }
}

pub(crate) struct ThreadStart {
    pub(crate) stack: u64,
    pub(crate) flags: u32,
    pub(crate) tid: u64,
    pub(crate) start: u64,
    pub(crate) argument: u64,
}

impl System {
    pub(crate) fn thread_start(
        &self,
        op: &str,
        cpu: &Cpu,
        image: &mut Image,
    ) -> Result<Option<ThreadStart>> {
        let sp = cpu.gpr[4];
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let mut start = match op {
            "_beginthread" => ThreadStart {
                stack: b as u32 as u64,
                flags: 0,
                tid: 0,
                start: a,
                argument: c,
            },
            "CreateRemoteThread" | "CreateRemoteThreadEx" => {
                // A current-process pseudo-handle never grants access to host threads.
                if self.startup.process_handle(a) != u64::MAX {
                    set_error(image, 6)?;
                    return Ok(None);
                }
                if self
                    .startup
                    .process_handles
                    .get(&a)
                    .is_some_and(|rights| rights & 2 == 0)
                {
                    set_error(image, 5)?;
                    return Ok(None);
                }
                let ex = op.ends_with("Ex");
                if ex && image.read64(sp + 56)? != 0 {
                    set_error(image, 50)?;
                    return Ok(None);
                }
                ThreadStart {
                    stack: c,
                    flags: image.read64(sp + 48)? as u32,
                    tid: image.read64(sp + if ex { 64 } else { 56 })?,
                    start: d,
                    argument: image.read64(sp + 40)?,
                }
            }
            _ => ThreadStart {
                stack: if op == "_beginthreadex" {
                    b as u32 as u64
                } else {
                    b
                },
                flags: image.read64(sp + 40)? as u32,
                tid: image.read64(sp + 48)?,
                start: c,
                argument: d,
            },
        };
        // Without STACK_SIZE_PARAM_IS_A_RESERVATION it is what to commit at once.
        if start.flags & 0x10000 == 0 {
            start.stack = start.stack.max(image.stack_reserve);
        }
        let error = if start.flags & !(4 | 0x10000) != 0 {
            87
        } else if start.stack > crate::pe::MAX_STACK {
            8
        } else if image.callable(start.start).is_err()
            || start.tid != 0 && image.writable(start.tid, 4).is_err()
        {
            998
        } else {
            return Ok(Some(start));
        };
        set_error(image, error)?;
        Ok(None)
    }

    pub(in crate::win) fn nt_apc(&mut self, cpu: &Cpu, image: &mut Image, op: &str) -> Result<u64> {
        if op == "NtTestAlert" {
            self.sync.deliver_apcs = self.sync.has_apc(image.tid, &mut None, None);
            return Ok(0);
        }
        let tid = match self.sync.thread_state(image.tid, cpu.gpr[1], SET_CONTEXT) {
            Ok((tid, None)) if self.sync.has_live_thread(tid) => tid,
            Ok(_) => return Ok(0xc000004b),
            Err(5) => return Ok(0xc0000022),
            Err(_) => return Ok(0xc0000008),
        };
        if image.callable(cpu.gpr[2]).is_err() {
            return Ok(0xc000000d);
        }
        if !self.sync.can_queue(tid) {
            return Ok(0xc0000017);
        }
        let args = [cpu.gpr[9], image.read64(cpu.gpr[4] + 40)?];
        self.sync
            .enqueue_callback(tid, cpu.gpr[2], cpu.gpr[8], Some(args), image)?;
        Ok(0)
    }

    /// `SleepEx` in units of 100 ns when the number is negative, and until a date when it is not.
    pub(in crate::win) fn nt_delay(&mut self, cpu: &Cpu, image: &Image) -> Result<u64> {
        let Ok(ticks) = image.read64(cpu.gpr[2]) else {
            return Ok(0xc0000005);
        };
        let mut wait = Wait::timer(ticks as i64);
        wait.alertable = cpu.gpr[1] as u8 != 0;
        if wait.alertable && self.sync.has_apc(image.tid, &mut None, wait.until) {
            self.sync.deliver_apcs = true;
            return Ok(WAIT_IO_COMPLETION);
        }
        if wait.until.is_some_and(|end| end <= Instant::now()) {
            self.sync.yielding = true;
        } else {
            self.sync.pending = Some(wait);
        }
        Ok(0)
    }
}

impl Sync {
    pub(in crate::win) fn ideal_processor(
        &mut self,
        img: &mut Image,
        handle: u64,
        number: u32,
    ) -> Result<u64> {
        let tid = match self.thread_state(img.tid, handle, SET_INFO) {
            Ok((tid, None)) => tid,
            Ok(_) => return failure(img, 5, WAIT_FAILED),
            Err(code) => return failure(img, code, WAIT_FAILED),
        };
        let old = if number == 64 {
            self.ideal.remove(&tid)
        } else if number >= processor::count() {
            return failure(img, 87, WAIT_FAILED);
        } else {
            self.ideal.insert(tid, number)
        };
        Ok(old.unwrap_or(64).into())
    }
}
