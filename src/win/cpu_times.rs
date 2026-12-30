use super::*;
use std::sync::LazyLock;

type Sample<T> = std::result::Result<T, u32>;
const INVALID_DATA: u32 = 13;
const FAILURE: u32 = 31;
const OVERFLOW: u32 = 534;

#[derive(Default)]
pub(super) struct Counters {
    #[cfg(target_os = "macos")]
    ticks: [u64; 4],
    #[cfg(not(target_os = "macos"))]
    stat: Option<std::fs::File>,
    #[cfg(not(target_os = "macos"))]
    idle: u64,
    #[cfg(target_os = "android")]
    sandbox: Option<Sandbox>,
}

fn file_times([idle, busy, user]: [u64; 3], hz: u64) -> Sample<[u64; 3]> {
    if hz == 0 {
        return Err(FAILURE);
    }
    let scale =
        |n: u64| u64::try_from(u128::from(n) * 10_000_000 / u128::from(hz)).map_err(|_| OVERFLOW);
    // Windows counts idle time in both the idle and kernel fields.
    Ok([
        scale(idle)?,
        scale(idle.checked_add(busy).ok_or(OVERFLOW)?)?,
        scale(user)?,
    ])
}

#[cfg(any(target_os = "macos", test))]
fn extend(previous: &mut [u64; 4], current: [u32; 4]) {
    for (total, low) in previous.iter_mut().zip(current) {
        let delta = low.wrapping_sub(*total as u32);
        if *total == 0 || delta <= i32::MAX as u32 {
            *total += u64::from(delta);
        }
    }
}

#[cfg(target_os = "macos")]
impl Counters {
    fn read(&mut self) -> Sample<[u64; 3]> {
        unsafe extern "C" {
            fn mach_host_self() -> libc::mach_port_t;
        }
        static HOST: LazyLock<libc::mach_port_t> = LazyLock::new(|| unsafe { mach_host_self() });
        let mut raw = [0u32; 4];
        let mut count = libc::HOST_CPU_LOAD_INFO_COUNT;
        let rc = unsafe {
            libc::host_statistics(
                *HOST,
                libc::HOST_CPU_LOAD_INFO,
                raw.as_mut_ptr().cast(),
                &mut count,
            )
        };
        match rc {
            libc::KERN_SUCCESS if count == 4 => {}
            libc::KERN_SUCCESS => return Err(INVALID_DATA),
            libc::KERN_NO_ACCESS | libc::KERN_PROTECTION_FAILURE => return Err(5),
            _ => return Err(FAILURE),
        }
        // Mach exposes a 32-bit tick counter per state, summed over all processors.
        extend(&mut self.ticks, raw);
        let [user, system, idle, nice] = self.ticks;
        Ok([idle, system, user.checked_add(nice).ok_or(OVERFLOW)?])
    }
}

#[cfg(any(not(target_os = "macos"), test))]
fn io_error(error: std::io::Error) -> u32 {
    match error.kind() {
        std::io::ErrorKind::PermissionDenied => 5,
        std::io::ErrorKind::NotFound => 2,
        _ => FAILURE,
    }
}

#[cfg(any(not(target_os = "macos"), test))]
fn aggregate(line: &[u8], previous_idle: &mut u64) -> Sample<[u64; 3]> {
    let mut fields = std::str::from_utf8(line)
        .map_err(|_| INVALID_DATA)?
        .split_ascii_whitespace();
    if fields.next() != Some("cpu") {
        return Err(INVALID_DATA);
    }
    let mut next = || {
        fields
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or(INVALID_DATA)
    };
    let user = next()?.checked_add(next()?).ok_or(OVERFLOW)?;
    let system = next()?;
    let idle = next()?.checked_add(next()?).ok_or(OVERFLOW)?;
    let irq = next()?.checked_add(next()?).ok_or(OVERFLOW)?;
    let busy = system.checked_add(irq).ok_or(OVERFLOW)?;
    // Linux already includes guest ticks in user/nice. Its iowait can occasionally decrease.
    *previous_idle = (*previous_idle).max(idle);
    Ok([*previous_idle, busy, user])
}

#[cfg(any(not(target_os = "macos"), test))]
fn proc_stat(
    idle: &mut u64,
    mut read: impl FnMut(&mut [u8], u64) -> std::io::Result<usize>,
) -> Sample<[u64; 3]> {
    let mut buf = [0; 512];
    let mut used = 0;
    while used < buf.len() {
        let n = match read(&mut buf[used..], used as u64) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(io_error(e)),
        };
        if let Some(end) = buf[used..used + n].iter().position(|&b| b == b'\n') {
            return aggregate(&buf[..used + end], idle);
        }
        used += n;
    }
    Err(INVALID_DATA)
}

#[cfg(not(target_os = "macos"))]
impl Counters {
    fn read(&mut self) -> Sample<[u64; 3]> {
        use std::os::unix::fs::FileExt;
        let file = match &self.stat {
            Some(f) => f,
            None => self
                .stat
                .insert(std::fs::File::open("/proc/stat").map_err(io_error)?),
        };
        proc_stat(&mut self.idle, |buf, at| file.read_at(buf, at))
    }
}

// Android normally denies /proc/stat to applications. In that case account
// for the guest machine: Black's measured CPU time is busy, and the unused
// capacity of its reported processors is idle. Never mix the two time bases.
#[cfg(any(target_os = "android", test))]
#[derive(Default)]
struct Sandbox {
    idle_us: u64,
}

#[cfg(any(target_os = "android", test))]
impl Sandbox {
    fn times(&mut self, capacity: u64, kernel: u64, user: u64) -> Sample<[u64; 3]> {
        // Host workers can briefly outnumber the guest processors. In that
        // interval the guest is fully busy and idle must not go backwards.
        let idle = capacity.saturating_sub(kernel).saturating_sub(user);
        self.idle_us = self.idle_us.max(idle);
        file_times([self.idle_us, kernel, user], 1_000_000)
    }

    fn read(&mut self) -> Sample<[u64; 3]> {
        let mut usage = std::mem::MaybeUninit::uninit();
        if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
            return Err(io_error(std::io::Error::last_os_error()));
        }
        let usage = unsafe { usage.assume_init() };
        let micros = |t: libc::timeval| {
            u64::try_from(i128::from(t.tv_sec) * 1_000_000 + i128::from(t.tv_usec))
                .map_err(|_| OVERFLOW)
        };
        let uptime = crate::vm::fast::jit::uptime_ns() / 1_000;
        let capacity = uptime
            .checked_mul(u64::from(processor::count()))
            .ok_or(OVERFLOW)?;
        self.times(capacity, micros(usage.ru_stime)?, micros(usage.ru_utime)?)
    }
}

impl Counters {
    fn sample(&mut self, hz: u64) -> Sample<[u64; 3]> {
        #[cfg(target_os = "android")]
        if let Some(sandbox) = &mut self.sandbox {
            return sandbox.read();
        }
        let result = self.read();
        #[cfg(target_os = "android")]
        if matches!(result, Err(2 | 5)) && self.stat.is_none() {
            return self.sandbox.insert(Sandbox::default()).read();
        }
        file_times(result?, hz)
    }
}

fn query(img: &mut Image, out: [u64; 3], sample: impl FnOnce() -> Sample<[u64; 3]>) -> Result<u64> {
    let mut offsets = [None; 3];
    for (slot, address) in offsets.iter_mut().zip(out) {
        if address != 0 {
            let Ok(p) = img.writable(address, 8) else {
                set_error(img, 998)?;
                return Ok(0);
            };
            *slot = Some(p);
        }
    }
    let times = match sample() {
        Ok(values) => values,
        Err(error) => {
            set_error(img, error)?;
            return Ok(0);
        }
    };
    for (offset, value) in offsets.into_iter().zip(times) {
        if let Some(p) = offset {
            img.mem[p..p + 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    Ok(1)
}

impl System {
    pub(super) fn system_times(&mut self, image: &mut Image, out: [u64; 3]) -> Result<u64> {
        static HZ: LazyLock<u64> = LazyLock::new(|| {
            unsafe { libc::sysconf(libc::_SC_CLK_TCK) }
                .try_into()
                .unwrap_or(0)
        });
        query(image, out, || {
            let result = self.cpu_times.sample(*HZ);
            if self.guest_debug
                && let Err(error) = result
            {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| eprintln!("compat GetSystemTimes failed error={error}"));
            }
            result
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::vm;

    #[test]
    fn windows_units_include_idle_once_and_never_overflow() {
        assert_eq!(
            file_times([30, 7, 11], 100),
            Ok([3_000_000, 3_700_000, 1_100_000])
        );
        assert_eq!(
            file_times([1, 2, 4], 3),
            Ok([3_333_333, 10_000_000, 13_333_333])
        );
        assert_eq!(file_times([0; 3], 0), Err(FAILURE));
        assert_eq!(file_times([u64::MAX, 0, 0], 1), Err(OVERFLOW));
        assert_eq!(file_times([u64::MAX, 1, 1], 10_000_000), Err(OVERFLOW));
    }

    #[test]
    fn mach_ticks_extend_wrap_and_ignore_stale_reads() {
        let mut totals = [0; 4];
        extend(&mut totals, [u32::MAX - 1, 100, 2, 0]);
        extend(&mut totals, [3, 101, 1, 0]);
        assert_eq!(totals, [(1 << 32) + 3, 101, 2, 0]);
    }

    #[test]
    fn linux_aggregate_handles_short_reads_and_avoids_counting_guest_twice() {
        let line = b"cpu   10 2 3 40 5 6 7 8 9 1\ncpu0 9 8 7 6 5 4 3 2 1 0\n";
        let mut idle = 0;
        let mut interrupted = true;
        let sample = proc_stat(&mut idle, |buf, off| {
            if std::mem::take(&mut interrupted) {
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            let rest = &line[off as usize..];
            let n = 3.min(rest.len());
            buf[..n].copy_from_slice(&rest[..n]);
            Ok(n)
        });
        assert_eq!(sample, Ok([45, 16, 12]));
        assert_eq!(
            aggregate(b"cpu 11 2 5 41 1 7 8", &mut idle),
            Ok([45, 20, 13])
        );
        for bad in [
            "cpu0 1 2 3 4 5 6 7",
            "cpu 1 2 3 4 5 6",
            "cpu 1 2 3 4 5 -1 7",
        ] {
            assert_eq!(aggregate(bad.as_bytes(), &mut idle), Err(INVALID_DATA));
        }
        assert_eq!(proc_stat(&mut idle, |_, _| Ok(0)), Err(INVALID_DATA));
        assert_eq!(
            aggregate(b"cpu 18446744073709551615 1 2 3 4 5 6", &mut idle),
            Err(OVERFLOW)
        );
    }

    #[test]
    fn query_preflights_all_outputs_and_propagates_access_denied() {
        let mut img = vm(&[0xc3]).image;
        let p = img.stack - 127;
        img.put64(p, 77).unwrap();
        let bad = img.base;
        let last = img.teb + 0x68;
        assert_eq!(query(&mut img, [p, 0, bad], || panic!()), Ok(0));
        assert_eq!(img.read64(last).unwrap() as u32, 998);
        assert_eq!(img.read64(p), Ok(77));
        let denied = || {
            proc_stat(&mut 0, |_, _| {
                Err(std::io::Error::from_raw_os_error(libc::EACCES))
            })
        };
        assert_eq!(query(&mut img, [p, 0, 0], denied), Ok(0));
        assert_eq!(img.read64(last).unwrap() as u32, 5);
        assert_eq!(img.read64(p), Ok(77));
        assert_eq!(query(&mut img, [0, p, 0], || Ok([1, 2, 3])), Ok(1));
        assert_eq!(img.read64(p), Ok(2));
        assert_eq!(img.read64(last).unwrap() as u32, 5);
        assert_eq!(query(&mut img, [0; 3], || Ok([1, 2, 3])), Ok(1));
    }

    #[test]
    fn sandbox_counts_busy_time_and_never_subtracts_idle() {
        let mut sandbox = Sandbox::default();
        assert_eq!(sandbox.times(100, 10, 30), Ok([600, 700, 300]));
        assert_eq!(sandbox.times(120, 20, 50), Ok([600, 800, 500]));
        assert_eq!(sandbox.times(160, 20, 60), Ok([800, 1000, 600]));
        let mut live = Sandbox::default();
        let first = live.read().unwrap();
        let next = live.read().unwrap();
        assert!(next[1] >= next[0] && next[1] + next[2] > 0);
        assert!(next.iter().zip(first).all(|(&n, previous)| n >= previous));
    }

    #[test]
    fn kernel_imports_return_monotonic_cpu_counters() {
        let mut v = vm(&[0xc3]);
        let mut sys = System::new(&v.image);
        let p = v.image.stack - 128;
        let mut last = [0; 3];
        for name in [
            "kernel32.dll!GetSystemTimes",
            "kernelbase.dll!GetSystemTimes",
        ] {
            v.cpu.gpr[4] = v.image.stack;
            v.cpu.gpr[1] = p;
            v.cpu.gpr[2] = p + 8;
            v.cpu.gpr[8] = p + 16;
            sys.call(name, &mut v.cpu, &mut v.image, false, &[])
                .unwrap();
            assert_eq!(v.cpu.gpr[0], 1);
            let now = [p, p + 8, p + 16].map(|addr| v.image.read64(addr).unwrap());
            assert!(now[1] >= now[0] && now[1] + now[2] > 0);
            assert!(now.iter().zip(last).all(|(&n, previous)| n >= previous));
            last = now;
        }
    }
}
