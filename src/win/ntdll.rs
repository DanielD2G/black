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
            | "NtAllocateVirtualMemoryEx"
            | "NtSetInformationThread"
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
