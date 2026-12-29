use super::*;

pub(super) fn exports(symbol: &str) -> bool {
    matches!(
        symbol,
        "ApiSetQueryApiSetPresenceEx"
            | "NtCurrentTeb"
            | "RtlGetLastWin32Error"
            | "RtlSetLastWin32Error"
            | "RtlNtStatusToDosError"
            | "RtlNtStatusToDosErrorNoTeb"
            | "NtCreateFile"
            | "NtQueryDirectoryFile"
            | "NtDeviceIoControlFile"
            | "NtQueryInformationFile"
            | "NtSetInformationFile"
            | "NtQueryVolumeInformationFile"
            | "NtQuerySystemInformation"
            | "abs"
            | "atan"
            | "atan2"
            | "ceil"
            | "cos"
            | "fabs"
            | "floor"
            | "log"
            | "pow"
            | "sin"
            | "sqrt"
            | "tan"
            | "RtlFlsAlloc"
            | "RtlFlsFree"
            | "RtlFlsGetValue"
            | "RtlFlsSetValue"
            | "NtQueueApcThread"
            | "NtTestAlert"
            | "NtDelayExecution"
            | "NtQueryTimerResolution"
            | "NtSetTimerResolution"
            | "NtClose"
            | "NtYieldExecution"
            | "NtAllocateVirtualMemoryEx"
            | "NtSetInformationThread"
            | "RtlInstallFunctionTableCallback"
            | "RtlAddFunctionTable"
            | "RtlDeleteFunctionTable"
            | "RtlAddGrowableFunctionTable"
            | "RtlGrowFunctionTable"
            | "RtlDeleteGrowableFunctionTable"
            | "RtlLookupFunctionEntry"
            | "RtlCaptureContext"
            | "RtlVirtualUnwind"
            | "RtlCaptureStackBackTrace"
            | "RtlPcToFileHeader"
            | "RtlInitAnsiString"
            | "RtlInitString"
            | "RtlInitUnicodeString"
            | "RtlAnsiStringToUnicodeString"
            | "RtlUnicodeStringToAnsiString"
            | "RtlFreeUnicodeString"
            | "RtlFreeAnsiString"
            | "RtlGetVersion"
            | "RtlVerifyVersionInfo"
            | "RtlCompareMemory"
            | "RtlCompareMemoryUlong"
            | "RtlCopyMemory"
            | "RtlCopyMemoryNonTemporal"
            | "RtlMoveMemory"
            | "RtlZeroMemory"
            | "RtlFillMemory"
            | "RtlFillMemoryUlong"
            | "memcmp"
            | "memmove"
            | "memcpy"
            | "memset"
            | "memchr"
    )
}

fn bytes(image: &Image, p: u64, len: usize) -> Result<&[u8]> {
    let offset = image.offset(p, len)?;
    Ok(&image.mem[offset..offset + len])
}

fn prefix(a: &[u8], b: &[u8]) -> usize {
    if a == b {
        return a.len();
    }
    let (left, l) = a.as_chunks::<8>();
    let (right, r) = b.as_chunks::<8>();
    for (i, (x, y)) in left.iter().zip(right).enumerate() {
        let diff = u64::from_le_bytes(*x) ^ u64::from_le_bytes(*y);
        if diff != 0 {
            return 8 * i + diff.trailing_zeros() as usize / 8;
        }
    }
    left.len() * 8 + l.iter().zip(r).take_while(|(x, y)| x == y).count()
}

pub(super) fn compare(image: &Image, op: &str, a: u64, b: u64, c: u64) -> Result<u64> {
    let words = op == "RtlCompareMemoryUlong";
    let mut rest = if words { b & !3 } else { c };
    let mut done = 0;
    while rest > 0 {
        let p = a.checked_add(done).ok_or("ntdll memory overflow")?;
        let mut n = rest.min(4096 - (p & 4095));
        if words {
            n = (n & !3).max(4);
        } else if op != "memchr" {
            n = n.min(4096 - (b.wrapping_add(done) & 4095));
        }
        let src = bytes(image, p, n as usize)?;
        if words {
            let pattern = (c as u32).to_le_bytes();
            if let Some(i) = src.as_chunks::<4>().0.iter().position(|w| *w != pattern) {
                return Ok(done + 4 * i as u64);
            }
        } else if op == "memchr" {
            if let Some(i) = src.iter().position(|v| *v == b as u8) {
                return Ok(p + i as u64);
            }
        } else {
            let q = b.checked_add(done).ok_or("ntdll memory overflow")?;
            let common = prefix(src, bytes(image, q, src.len())?);
            if common != src.len() {
                return Ok(done + common as u64);
            }
        }
        rest -= n;
        done += n;
    }
    Ok(if op == "memchr" { 0 } else { done })
}

pub(super) fn fill(image: &mut Image, op: &str, dst: u64, len: u64, value: u64) -> Result<u64> {
    let words = op == "RtlFillMemoryUlong";
    let n = if words {
        (len as u32 & !3) as usize
    } else {
        len as usize
    };
    if n != 0 {
        let p = image.writable(dst, n)?;
        let area = &mut image.mem[p..p + n];
        if words {
            area.as_chunks_mut::<4>()
                .0
                .fill((value as u32).to_le_bytes());
        } else {
            area.fill(if op == "RtlZeroMemory" {
                0
            } else {
                value as u8
            });
        }
    }
    Ok(0)
}

impl System {
    /// `CloseHandle` knows whose each handle is. Here the answer is a status and the last error stays.
    pub(super) fn nt_close(
        &mut self,
        cpu: &mut Cpu,
        image: &mut Image,
        trace: bool,
        source: &[u8],
    ) -> Result<()> {
        let error = image.read32(image.teb + 0x68)?;
        self.call("kernel32.dll!CloseHandle", cpu, image, trace, source)?;
        cpu.gpr[0] = match (cpu.gpr[0] as u32, image.read32(image.teb + 0x68)?) {
            (0, 5) => 0xc0000235,
            (0, _) => 0xc0000008,
            _ => 0,
        };
        set_error(image, error)
    }

    /// The time between two ticks of the clock, in units of 100 ns. The waits of Black are always as exact as
    /// after asking for a millisecond, so asking only changes what the program is told.
    pub(super) fn timer_resolution(
        &mut self,
        cpu: &Cpu,
        image: &mut Image,
        set: bool,
    ) -> Result<u64> {
        const SLOWEST: u32 = 156250;
        const USUAL: u32 = 10000;
        const FASTEST: u32 = 5000;
        let [a, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let outputs = if set { [c, c, c] } else { [a, b, c] };
        if outputs.iter().any(|&p| image.writable(p, 4).is_err()) {
            return Ok(0xc0000005);
        }
        let mut status = 0;
        if !set {
            image.put32(a, SLOWEST)?;
            image.put32(b, FASTEST)?;
        } else if b as u8 != 0 {
            self.timer_request = Some((a as u32).clamp(FASTEST, USUAL));
        } else if self.timer_request.take().is_none() {
            status = 0xc0000245;
        }
        image.put32(c, self.timer_request.unwrap_or(USUAL))?;
        Ok(status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_prefix_preserves_first_difference_at_each_alignment() {
        let mut data = [0x54; 48];
        for size in 0..=48 {
            let other = [0x54; 48];
            assert_eq!(prefix(&data[..size], &other[..size]), size);
            for offset in 0..size {
                data[offset] ^= 0x80;
                assert_eq!(prefix(&data[..size], &other[..size]), offset);
                data[offset] ^= 0x80;
            }
        }
    }
}
