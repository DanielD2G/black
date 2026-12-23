use super::*;

impl Sync {
    pub(in crate::win) fn baselib(
        &mut self,
        symbol: &str,
        handle: u64,
        value: u32,
        tid: u32,
    ) -> Result<u64> {
        let op = symbol
            .strip_prefix('?')
            .and_then(|s| s.split_once("@il2cpp_baselib@@"))
            .map_or(symbol, |(name, _)| name);
        match op {
            "Baselib_Thread_GetCurrentThreadId" => return Ok(tid as u64),
            "Baselib_Thread_YieldExecution" => {
                self.yielding = true;
                return Ok(0);
            }
            "Baselib_SystemSemaphore_Create" | "Baselib_SystemSemaphore_CreateInplace" => {
                let h = self.next_handle().ok_or("Baselib semaphore limit")?;
                let state = State::Semaphore {
                    count: 0,
                    limit: i32::MAX as u32,
                };
                self.objects.insert(h, Object::new(state, None));
                return Ok(h);
            }
            _ => {}
        }
        let op = op
            .strip_prefix("Baselib_SystemSemaphore_")
            .ok_or_else(|| format!("unsupported Baselib import {symbol}"))?;
        let obj = self
            .objects
            .get(&handle)
            .ok_or("invalid Baselib semaphore")?;
        let mut guard = obj.state.lock();
        let State::Semaphore { count, limit } = guard.state else {
            return Err("invalid Baselib semaphore type".into());
        };
        match op {
            "Free" | "FreeInplace" => {
                if Object::waiting(obj) {
                    return Err("freeing a Baselib semaphore with pending waits".into());
                }
                drop(guard);
                self.close(handle);
            }
            "Release" => {
                guard.state = State::Semaphore {
                    count: count.saturating_add(value).min(limit),
                    limit,
                };
                if value != 0 {
                    guard.notify();
                }
                self.wake |= value != 0 && Object::waiting(obj);
            }
            "Acquire" | "TryAcquire" | "TryTimedAcquire" => {
                if count > 0 {
                    guard.acquire(tid);
                    return Ok(1);
                }
                if op == "Acquire" || op == "TryTimedAcquire" && value != 0 {
                    self.pending = Some(Wait {
                        subscription: Default::default(),
                        alertable: false,
                        target: Target::Token(obj.clone()),
                        until: (op != "Acquire")
                            .then(|| Instant::now() + Duration::from_millis(value as u64)),
                    });
                }
            }
            _ => return Err(format!("unsupported Baselib import {symbol}")),
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_waits_report_boolean_results_and_reject_premature_destruction() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let h = sys.sync.baselib("?Baselib_SystemSemaphore_CreateInplace@il2cpp_baselib@@YA?AUBaselib_SystemSemaphore_Handle@1@PEAX@Z", img.stack, 0, 1).unwrap();
        let op = |sys: &mut System, method, value| sys.sync.baselib(method, h, value, 1);
        op(&mut sys, "Baselib_SystemSemaphore_Acquire", 0).unwrap();
        let wait = sys.sync.pending.take().unwrap();
        assert_eq!(wait.deadline(), None);
        assert!(op(&mut sys, "Baselib_SystemSemaphore_FreeInplace", 0).is_err());
        assert_eq!(sys.poll_wait(&mut img, 1, &wait).unwrap(), None);
        op(&mut sys, "Baselib_SystemSemaphore_Release", 0).unwrap();
        assert!(!sys.sync.wake);
        op(&mut sys, "Baselib_SystemSemaphore_Release", 1).unwrap();
        assert!(sys.sync.wake);
        assert_eq!(sys.poll_wait(&mut img, 1, &wait).unwrap(), Some(1));
        drop(wait);
        assert_eq!(op(&mut sys, "Baselib_SystemSemaphore_TryAcquire", 0), Ok(0));
        op(
            &mut sys,
            "Baselib_SystemSemaphore_TryTimedAcquire",
            u32::MAX,
        )
        .unwrap();
        let mut wait = sys.sync.pending.take().unwrap();
        assert!(wait.deadline().is_some());
        wait.until = Some(Instant::now());
        assert_eq!(sys.poll_wait(&mut img, 1, &wait).unwrap(), Some(0));
        drop(wait);
        op(&mut sys, "Baselib_SystemSemaphore_Release", 1).unwrap();
        op(&mut sys, "Baselib_SystemSemaphore_Release", u32::MAX).unwrap();
        assert!(
            matches!(sys.sync.objects.get(&h).unwrap().state.get(),State::Semaphore{count,limit} if count==i32::MAX as u32 && count==limit)
        );
        op(&mut sys, "Baselib_SystemSemaphore_FreeInplace", 0).unwrap();
        assert!(op(&mut sys, "Baselib_SystemSemaphore_TryAcquire", 0).is_err());
    }
}
