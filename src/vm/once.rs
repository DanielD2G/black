use super::*;

pub(super) const ONCE_RETURN: u64 = RETURN + 8;

impl Vm<'_> {
    pub(super) fn call_once(&mut self) -> Result<()> {
        // Keep the continuation above the x64 shadow space so the callback can yield.
        let sp = self.cpu.gpr[4] - 8;
        let frame = (sp.checked_sub(72).ok_or("InitOnce stack underflow")? & !15) + 8;
        let [addr, callback, parameter, context] = [
            self.cpu.gpr[1],
            self.cpu.gpr[2],
            self.cpu.gpr[8],
            self.cpu.gpr[9],
        ];
        if self.image.touches_code(frame, 64, self.cpu.watch_end) {
            self.clear_links(profile::Flush::Import);
        }
        self.image.put64(frame, ONCE_RETURN)?;
        self.image.put64(frame + 40, addr)?;
        self.image.put64(frame + 48, context)?;
        self.image.put64(frame + 56, sp)?;
        self.cpu.gpr[4] = frame;
        self.cpu.gpr[2] = parameter;
        self.cpu.gpr[8] = context;
        self.ip = callback;
        Ok(())
    }

    pub(super) fn return_once(&mut self) -> Result<()> {
        self.blocks += 1;
        let saved = self.cpu.gpr[4]
            .checked_add(32)
            .ok_or("InitOnce stack overflow")?;
        self.image.offset(saved, 24)?;
        let addr = self.image.read64(saved)?;
        let out = self.image.read64(saved + 8)?;
        let sp = self.image.read64(saved + 16)?;
        let ret = self.image.read64(sp)?;
        let success = self.cpu.gpr[0] as u32 != 0;
        let context = if success && out != 0 {
            self.image.read64(out)?
        } else {
            0
        };
        if self.image.touches_code(addr, 8, self.cpu.watch_end)
            || self
                .image
                .touches_code(self.image.teb + 0x68, 4, self.cpu.watch_end)
        {
            self.clear_links(profile::Flush::Import);
        }
        let flags = if success { 0 } else { 4 };
        let complete = self
            .sys
            .sync
            .complete_once(&mut self.image, addr, flags, context)?;
        if context & 3 != 0 {
            self.sys.sync.complete_once(&mut self.image, addr, 4, 0)?;
        }
        if std::mem::take(&mut self.sys.sync.wake) && self.scheduler.blocked > 0 {
            self.scheduler.until = self.blocks;
        }
        self.cpu.gpr[0] = u64::from(success) & complete;
        self.cpu.gpr[4] = sp + 8;
        self.ip = ret;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pe::IMPORTS;

    const SAVE: &[u8] = &[
        0x48, 0xff, 0x42, 0x08, // inc qword [rdx+8]
        0x48, 0x89, 0x4a, 0x10, // mov [rdx+16],rcx
        0x49, 0x89, 0x10, // mov [r8],rdx
        0xb8, 1, 0, 0, 0, 0xc3,
    ];

    fn vm(code: &[u8]) -> Vm<'static> {
        let mut v = crate::tests::vm(code);
        v.image
            .imports
            .insert(IMPORTS, "kernel32.dll!InitOnceExecuteOnce".into());
        v
    }

    fn execute(v: &mut Vm<'_>, callback: u64, parameter: u64, out: u64) -> Result<u64> {
        v.cpu.gpr[1] = v.image.stack - 1024;
        v.cpu.gpr[2] = callback;
        v.cpu.gpr[8] = parameter;
        v.cpu.gpr[9] = out;
        let result = v.invoke(IMPORTS)?;
        assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
        Ok(result)
    }

    #[test]
    fn once_calls_x64_and_reuses_context() {
        let mut v = vm(SAVE);
        let once = v.image.stack - 1024;
        let data = once + 64;
        let init = v.image.entry;
        assert_eq!(execute(&mut v, init, data, once + 8), Ok(1));
        assert_eq!(v.image.read64(once + 8), Ok(data));
        assert_eq!(v.image.read64(data + 16), Ok(once));
        assert_eq!(execute(&mut v, init, data, once + 16), Ok(1));
        assert_eq!(v.image.read64(once + 16), Ok(data));
        assert_eq!(execute(&mut v, init, data, 0), Ok(1));
        assert_eq!(v.image.read64(data + 8), Ok(1));
    }

    #[test]
    fn invalid_context_bits_do_not_leave_initialization_pending() {
        let mut v = vm(SAVE);
        let once = v.image.stack - 1024;
        let init = v.image.entry;
        assert_eq!(execute(&mut v, init, once + 65, once + 8), Ok(0));
        assert_eq!(v.image.read64(v.image.teb + 0x68).unwrap() as u32, 87);
        assert_eq!(v.image.read64(once), Ok(0));
        assert_eq!(execute(&mut v, init, once + 96, once + 8), Ok(1));
        assert_eq!(v.image.read64(once + 8), Ok(once + 96));
    }

    #[test]
    fn once_preserves_failure_error_and_permits_retry_without_context() {
        let mut code = vec![0x48, 0x83, 0xec, 40, 0xb9, 55, 0, 0, 0, 0x48, 0xb8];
        code.extend_from_slice(&(IMPORTS + 16).to_le_bytes());
        code.extend_from_slice(&[0xff, 0xd0, 0x48, 0x83, 0xc4, 40, 0x31, 0xc0, 0xc3]);
        let success = code.len() as u64;
        code.extend_from_slice(&[0xb8, 1, 0, 0, 0, 0xc3]);
        let mut v = vm(&code);
        v.image
            .imports
            .insert(IMPORTS + 16, "kernelbase.dll!SetLastError".into());
        let once = v.image.stack - 1024;
        let init = v.image.entry;
        assert_eq!(execute(&mut v, init, 0, 0), Ok(0));
        assert_eq!(v.image.read64(v.image.teb + 0x68).unwrap() as u32, 55);
        assert_eq!(v.image.read64(once), Ok(0));
        assert_eq!(execute(&mut v, init + success, 0, 0), Ok(1));
        v.image.put64(once + 8, 123).unwrap();
        assert_eq!(execute(&mut v, init, 0, once + 8), Ok(1));
        assert_eq!(v.image.read64(once + 8), Ok(0));
    }

    #[test]
    fn once_waiter_retries_only_after_failed_guest_callback() {
        for first_ok in [false, true] {
            let mut code = vec![
                0x48, 0x89, 0xcb, // mov rbx,rcx
                0x48, 0x8b, 0x53, 8, // mov rdx,[rbx+8]
                0x4c, 0x8b, 0x43, 16, // mov r8,[rbx+16]
                0x4c, 0x8d, 0x4b, 24, // lea r9,[rbx+24]
                0x48, 0x83, 0xec, 40, 0xff, 0x53, 32, // call [rbx+32]
                0x48, 0x89, 0x43, 40, // mov [rbx+40],rax
                0x48, 0x83, 0xc4, 40, 0xc3,
            ];
            let yield_once = code.len() as u64;
            code.extend_from_slice(&[0x49, 0x89, 0x10, 0x48, 0x83, 0xec, 40, 0x48, 0xb8]);
            code.extend_from_slice(&(IMPORTS + 16).to_le_bytes());
            code.extend_from_slice(&[
                0xff,
                0xd0,
                0x48,
                0x83,
                0xc4,
                40,
                0xb8,
                first_ok as u8,
                0,
                0,
                0,
                0xc3,
            ]);
            let retry = code.len() as u64;
            code.extend_from_slice(SAVE);
            let mut v = vm(&code);
            v.image
                .imports
                .insert(IMPORTS + 16, "kernel32.dll!SwitchToThread".into());
            v.image
                .imports
                .insert(IMPORTS + 32, "kernel32.dll!WaitForSingleObject".into());
            let once = v.image.stack - 1024;
            let init = v.image.entry;
            let data = once + 64;
            v.image.put64(once + 8, init + yield_once).unwrap();
            v.image.put64(once + 16, data + 32).unwrap();
            v.image.put64(once + 32, IMPORTS).unwrap();
            v.image.put64(once + 40, u64::MAX).unwrap();
            let module = if first_ok {
                "kernel32.dll"
            } else {
                "api-ms-win-core-processthreads-l1-1-0.dll"
            };
            v.image
                .imports
                .insert(IMPORTS + 48, format!("{module}!CreateThread").into());
            v.cpu.gpr[8] = init;
            v.cpu.gpr[9] = once;
            v.recent = Some(Box::default());
            let worker = v.invoke(IMPORTS + 48).unwrap();
            assert_eq!(execute(&mut v, init + retry, data, once + 48), Ok(1));
            v.cpu.gpr[1] = worker;
            v.cpu.gpr[2] = u32::MAX as u64;
            assert_eq!(v.invoke(IMPORTS + 32), Ok(0));
            assert_eq!(v.image.read64(once + 40), Ok(u64::from(first_ok)));
            assert_eq!(
                v.image.read64(once + 48),
                Ok(if first_ok { data + 32 } else { data })
            );
            assert_eq!(v.image.read64(data + 8), Ok(u64::from(!first_ok)));
            assert_eq!(v.scheduler.blocked, 0);
            let history = v.recent.unwrap();
            assert!(history.calls.contains(&(IMPORTS + 48, 1)));
            assert!(history.calls.contains(&(IMPORTS, 2)));
        }
    }
}
