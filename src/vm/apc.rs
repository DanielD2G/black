use super::*;

pub(super) const APC_RETURN: u64 = RETURN + 24;
pub(super) const IOCP_APC_RETURN: u64 = RETURN + 40;

impl Vm<'_> {
    pub(super) fn start_apc(&mut self, removed: Option<u64>) -> Result<()> {
        let Some((callback, data, ticks)) = self.sys.pop_apc(self.image.tid) else {
            if let Some(addr) = removed {
                // The caller observes these outputs only after the last APC, which may yield.
                if self.image.touches_code(addr, 4, self.cpu.watch_end)
                    || self
                        .image
                        .touches_code(self.image.teb + 0x68, 4, self.cpu.watch_end)
                {
                    self.clear_links(profile::Flush::Resume);
                }
                let error = if let Ok(p) = self.image.writable(addr, 4) {
                    self.image.mem[p..p + 4].fill(0);
                    crate::win::sync::WAIT_IO_COMPLETION as u32
                } else {
                    998
                };
                crate::win::set_error(&mut self.image, error)?;
                self.cpu.gpr[0] = 0;
            }
            return Ok(());
        };
        self.image.code(callback)?;
        let sp = self.cpu.gpr[4];
        let frame = (sp.checked_sub(80).ok_or("APC stack underflow")? & !15) + 8;
        self.image.writable(frame, 72)?;
        if self.image.touches_code(frame, 72, self.cpu.watch_end) {
            self.clear_links(profile::Flush::Import);
        }
        // The continuation lives above the Win64 shadow space so callbacks can yield.
        let (resume, value) = match removed {
            Some(addr) => (IOCP_APC_RETURN, addr),
            None => (APC_RETURN, self.cpu.gpr[0]),
        };
        self.image.put64(frame, resume)?;
        self.image.put64(frame + 40, sp)?;
        self.image.put64(frame + 48, self.ip)?;
        self.image.put64(frame + 56, self.cpu.gpr[1])?;
        self.image.put64(frame + 64, value)?;
        self.cpu.gpr[4] = frame;
        self.cpu.gpr[1] = data;
        if let Some(ticks) = ticks {
            self.cpu.gpr[2] = ticks as u32 as u64;
            self.cpu.gpr[8] = ticks >> 32;
        }
        self.ip = callback;
        Ok(())
    }

    pub(super) fn return_apc(&mut self) -> Result<()> {
        self.blocks += 1;
        let saved = self.cpu.gpr[4]
            .checked_add(32)
            .ok_or("APC stack overflow")?;
        self.image.offset(saved, 32)?;
        let completion = self.ip == IOCP_APC_RETURN;
        self.cpu.gpr[4] = self.image.read64(saved)?;
        self.ip = self.image.read64(saved + 8)?;
        self.cpu.gpr[1] = self.image.read64(saved + 16)?;
        let value = self.image.read64(saved + 24)?;
        self.cpu.gpr[0] = if completion { 0 } else { value };
        self.start_apc(completion.then_some(value))
    }
}

#[test]
fn timer_apc_resumes_sleep_ex_with_win64_arguments() {
    use crate::pe::IMPORTS;
    let mut v = crate::tests::vm(&[
        0x48, 0x89, 0x11, // mov [rcx],rdx
        0x4c, 0x89, 0x41, 8, // mov [rcx+8],r8
        0x31, 0xc0, 0xc3,
    ]);
    for (offset, name) in [
        (0, "CreateWaitableTimerW"),
        (8, "SetWaitableTimerEx"),
        (16, "SleepEx"),
    ] {
        v.image
            .imports
            .insert(IMPORTS + offset, format!("kernel32.dll!{name}").into());
    }
    let h = v.invoke(IMPORTS).unwrap();
    let due = v.image.stack - 512;
    let out = due + 8;
    v.image.put64(due, (-20_000i64) as u64).unwrap();
    v.image.put64(v.image.stack + 40, out).unwrap();
    v.cpu.gpr[1] = h;
    v.cpu.gpr[2] = due;
    v.cpu.gpr[8] = 0;
    v.cpu.gpr[9] = v.image.entry;
    let earliest = v.sys.counter() / 100 + 20_000;
    assert_eq!(v.invoke(IMPORTS + 8), Ok(1));
    v.cpu.gpr[1] = u32::MAX.into();
    v.cpu.gpr[2] = 1;
    assert_eq!(
        v.invoke(IMPORTS + 16),
        Ok(crate::win::sync::WAIT_IO_COMPLETION)
    );
    let low = v.image.read64(out).unwrap();
    let high = v.image.read64(out + 8).unwrap();
    assert!(low <= u32::MAX as u64 && high <= u32::MAX as u64);
    let when = (high << 32 | low).wrapping_neg();
    assert!((earliest..=v.sys.counter() / 100).contains(&when));
    assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
}

#[test]
fn alertable_batch_publishes_failure_after_the_last_apc() {
    use crate::pe::IMPORTS;
    let mut v = crate::tests::vm(&[
        0xc7, 0x01, 42, 0, 0, 0, // mov dword ptr [rcx],42
        0xb8, 1, 0, 0, 0, 0xc3,
    ]);
    for (offset, name) in [
        (0, "CreateIoCompletionPort"),
        (8, "QueueUserAPC"),
        (16, "GetQueuedCompletionStatusEx"),
        (24, "GetLastError"),
    ] {
        v.image
            .imports
            .insert(IMPORTS + offset, format!("kernel32.dll!{name}").into());
    }
    v.cpu.gpr[1] = u64::MAX;
    v.cpu.gpr[2] = 0;
    let port = v.invoke(IMPORTS).unwrap();
    assert_ne!(port, 0);
    let out = v.image.stack - 512;
    let n = out + 32;
    let calls = n + 8;
    v.image.put64(out, 0x5555).unwrap();
    v.image.put64(calls, 0).unwrap();
    for addr in [calls, n, v.image.teb + 0x68] {
        v.cpu.gpr[1] = v.image.entry;
        v.cpu.gpr[2] = u64::MAX - 1;
        v.cpu.gpr[8] = addr;
        assert_eq!(v.invoke(IMPORTS + 8), Ok(1));
    }
    for (flag, error, called) in [(1u64 << 32, 258, 0), (1, 0xc0, 42)] {
        v.image.put64(n, u32::MAX as u64).unwrap();
        v.image.put64(v.image.stack + 40, 0).unwrap();
        v.image.put64(v.image.stack + 48, flag).unwrap();
        v.cpu.gpr[1] = port;
        v.cpu.gpr[2] = out;
        v.cpu.gpr[8] = 1;
        v.cpu.gpr[9] = n;
        assert_eq!(v.invoke(IMPORTS + 16), Ok(0));
        assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
        assert_eq!(v.invoke(IMPORTS + 24), Ok(error));
        assert_eq!(v.image.read64(calls), Ok(called));
        assert_eq!(v.image.read64(out), Ok(0x5555));
        assert_eq!(v.image.read64(n), Ok(0));
    }
    assert_eq!(v.sys.pop_apc(v.image.tid), None);
}
