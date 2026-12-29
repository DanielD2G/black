use super::*;

/// The operations of the kernel that `sync_job` knows.
pub(super) fn signals(op: &str) -> bool {
    matches!(
        op,
        "SetWaitableTimer"
            | "SetWaitableTimerEx"
            | "CancelWaitableTimer"
            | "SetEvent"
            | "ResetEvent"
            | "ReleaseMutex"
            | "ReleaseSemaphore"
            | "WakeConditionVariable"
            | "WakeAllConditionVariable"
            | "WakeByAddressSingle"
            | "WakeByAddressAll"
    )
}

impl Vm<'_> {
    pub(super) fn sync_job(&mut self, op: &str) -> Result<Option<HostJob>> {
        let handle = self.cpu.gpr[1];
        let (action, value, out) = match op {
            "SetWaitableTimer" | "SetWaitableTimerEx" | "CancelWaitableTimer" => {
                let Some(apply) = self.sys.sync.timer_action(op, &self.cpu, &self.image) else {
                    return Ok(None);
                };
                return Ok(Some(Box::new(move || {
                    let applied = apply();
                    Box::new(move |vm| {
                        if !applied {
                            return Ok(());
                        }
                        vm.finish_signal(handle, 1)
                    })
                })));
            }
            "SetEvent" | "ResetEvent" | "ReleaseMutex" | "ReleaseSemaphore" => {
                let Some(action) = self.sys.sync.object_action(op, &self.cpu, self.image.tid)
                else {
                    return Ok(None);
                };
                let out = if op == "ReleaseSemaphore" {
                    self.cpu.gpr[8]
                } else {
                    0
                };
                if out != 0 {
                    self.image.writable(out, 4)?;
                }
                (action, 1, out)
            }
            "WakeConditionVariable"
            | "WakeAllConditionVariable"
            | "WakeByAddressSingle"
            | "WakeByAddressAll" => {
                let Some(ConditionOp::Wake { all, by_address }) = ConditionOp::parse(op) else {
                    unreachable!()
                };
                let addr = self.cpu.gpr[1];
                self.image.offset(addr, if by_address { 1 } else { 8 })?;
                let Some(action) = self.sys.sync.address_action(addr, by_address, all) else {
                    return Ok(None);
                };
                (action, 0, 0)
            }
            _ => return Ok(None),
        };
        Ok(Some(Box::new(move || {
            let result = action.run();
            Box::new(move |vm| {
                let previous = match result {
                    Ok(previous) => previous,
                    Err(code) => {
                        crate::win::set_error(&mut vm.image, code)?;
                        return vm.finish_host_call(0);
                    }
                };
                if out != 0 {
                    let at = vm.image.writable(out, 4)?;
                    vm.image.mem[at..at + 4].copy_from_slice(&previous.to_le_bytes());
                }
                vm.finish_signal(handle, value)
            })
        })))
    }

    fn finish_signal(&mut self, handle: u64, value: u64) -> Result<()> {
        // Cooperative and thread-pool waits can share the same object.
        if value != 0 && self.scheduler.blocked != 0 && self.sys.sync.needs_scan(handle) {
            self.scheduler.until = self.blocks;
        }
        self.finish_host_call(value)
    }
}
