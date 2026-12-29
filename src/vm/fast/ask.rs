//! Questions that programs ask in every frame and that need nothing from the
//! dispatcher: conversions, what the windows look like, and answers that hold
//! for a while. Whatever is unusual goes there as before.
use super::{Handler, kernel::glance};
use crate::{
    native::Cpu,
    trial,
    win::glance::{self, Ask},
};
use std::time::{SystemTime, UNIX_EPOCH};

type Date = [u8; 16];

fn answer(cpu: &mut Cpu, value: Option<u64>) -> u32 {
    let Some(value) = value else { return 1 };
    cpu.gpr[0] = value;
    0
}

fn read<const N: usize>(cpu: &Cpu, addr: u64) -> Option<[u8; N]> {
    let p = cpu.fast.read(addr, N)?;
    // The span was checked against the pinned guest mapping.
    Some(unsafe { p.cast::<[u8; N]>().read_unaligned() })
}

fn write<const N: usize>(cpu: &Cpu, addr: u64, data: [u8; N]) -> Option<()> {
    let p = cpu.fast.write(addr, N)?;
    // As above, and writable.
    unsafe { p.cast::<[u8; N]>().write_unaligned(data) };
    Some(())
}

fn bytes(date: [u16; 8]) -> Date {
    let mut out = [0; 16];
    for (to, from) in out.as_chunks_mut::<2>().0.iter_mut().zip(date) {
        *to = from.to_le_bytes();
    }
    out
}

fn pack([x, y]: [i32; 2]) -> u64 {
    u64::from(x as u32) | u64::from(y as u32) << 32
}

fn since_epoch() -> Option<std::time::Duration> {
    SystemTime::now().duration_since(UNIX_EPOCH).ok()
}

fn to_ticks(cpu: &mut Cpu) -> Option<u64> {
    let ticks = glance::ticks(&read(cpu, cpu.gpr[1])?)?;
    write(cpu, cpu.gpr[2], ticks.to_le_bytes())?;
    Some(1)
}

fn to_date(cpu: &mut Cpu) -> Option<u64> {
    let date = glance::date(u64::from_le_bytes(read(cpu, cpu.gpr[1])?))?;
    write(cpu, cpu.gpr[2], bytes(date))?;
    Some(1)
}

fn to_local(cpu: &mut Cpu) -> Option<u64> {
    if cpu.gpr[1] != 0 {
        return None;
    }
    let date = glance::local(&read(cpu, cpu.gpr[2])?)?;
    write(cpu, cpu.gpr[8], bytes(date))?;
    Some(1)
}

fn seconds(cpu: &mut Cpu) -> Option<u64> {
    let now = since_epoch()?.as_secs();
    if cpu.gpr[1] != 0 {
        write(cpu, cpu.gpr[1], now.to_le_bytes())?;
    }
    Some(now)
}

fn metric(cpu: &mut Cpu) -> Option<u64> {
    Some(glance::metric(cpu.gpr[1] as u32))
}

fn pointer(cpu: &mut Cpu) -> Option<u64> {
    let point = glance(cpu)?.point()?;
    write(cpu, cpu.gpr[1], pack(point).to_le_bytes())?;
    Some(1)
}

/// A point moves by the corner of the window, SIGN times.
fn moved<const SIGN: i32>(cpu: &mut Cpu) -> Option<u64> {
    let rect = glance(cpu)?.window(cpu.gpr[1])?.outline;
    let data: [u8; 8] = read(cpu, cpu.gpr[2])?;
    let at = |i: usize| {
        let v = i32::from_le_bytes(data[4 * i..4 * i + 4].try_into().unwrap());
        v.wrapping_add(rect[i].wrapping_mul(SIGN))
    };
    write(cpu, cpu.gpr[2], pack([at(0), at(1)]).to_le_bytes())?;
    Some(1)
}

fn outline<const CLIENT: bool>(cpu: &mut Cpu) -> Option<u64> {
    let pane = glance(cpu)?.window(cpu.gpr[1])?;
    let rect = if CLIENT {
        let [w, h] = pane.size?;
        [0, 0, w, h]
    } else {
        pane.outline
    };
    let mut data = [0; 16];
    for (to, from) in data.as_chunks_mut::<4>().0.iter_mut().zip(rect) {
        *to = from.to_le_bytes();
    }
    write(cpu, cpu.gpr[2], data)?;
    Some(1)
}

/// A word of a window: the style, or what the program left there. HALF is the
/// form for 32-bit words.
fn word<const HALF: bool>(cpu: &mut Cpu) -> Option<u64> {
    let pane = glance(cpu)?.window(cpu.gpr[1])?;
    let word = pane.word(cpu.gpr[2] as i32)?;
    Some(if HALF { (word as u32).into() } else { word })
}

/// Finds the interfaces of the Steam library once they are there.
fn context(cpu: &mut Cpu) -> Option<u64> {
    if !glance(cpu)?.steam() {
        return None;
    }
    let slot = cpu.gpr[1].checked_add(16)?;
    let ready = u64::from_le_bytes(read(cpu, slot - 8)?) == 1;
    (ready && read(cpu, slot)? != [0; 8]).then_some(slot)
}

pub(super) fn resolve(name: &str) -> Option<Handler> {
    if !*super::options::GLANCES {
        return None;
    }
    macro_rules! held {
        ($ask:expr; $($kind:ident),+) => {
            match $ask {
                $(Ask::$kind => {
                    extern "C" fn call(cpu: &mut Cpu) -> u32 {
                        let Some(known) = glance(cpu).filter(|_| trial::on(trial::QUICK)) else {
                            return 1;
                        };
                        // Its owner outlives this call, which only fills in `cpu`.
                        let known = std::ptr::from_ref(known);
                        u32::from(unsafe { &*known }.recall(Ask::$kind, cpu).is_none())
                    }
                    return Some(call);
                })+
            }
        };
    }
    if let Some(ask) = Ask::parse(name) {
        held!(ask; Current, Budget, Controllers, Relay, Identity, Messages, Awake);
    }
    macro_rules! direct {
        ($call:expr) => {{
            extern "C" fn call(cpu: &mut Cpu) -> u32 {
                if !trial::on(trial::QUICK) {
                    return 1;
                }
                let value = $call(cpu);
                answer(cpu, value)
            }
            call as Handler
        }};
    }
    let (dll, op) = name.split_once('!')?;
    Some(match (crate::win::api_set_host(dll), op) {
        ("kernel32.dll" | "kernelbase.dll", "SystemTimeToFileTime") => direct!(to_ticks),
        ("kernel32.dll" | "kernelbase.dll", "FileTimeToSystemTime") => direct!(to_date),
        (
            "kernel32.dll" | "kernelbase.dll",
            "SystemTimeToTzSpecificLocalTime" | "SystemTimeToTzSpecificLocalTimeEx",
        ) => direct!(to_local),
        ("api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll", "_time64") => {
            direct!(seconds)
        }
        ("user32.dll", "GetSystemMetrics") => direct!(metric),
        ("user32.dll", "GetCursorPos" | "GetPhysicalCursorPos") => direct!(pointer),
        ("user32.dll", "ScreenToClient") => direct!(moved::<-1>),
        ("user32.dll", "ClientToScreen") => direct!(moved::<1>),
        ("user32.dll", "LogicalToPhysicalPoint" | "PhysicalToLogicalPoint") => {
            direct!(moved::<0>)
        }
        ("user32.dll", "GetClientRect") => direct!(outline::<true>),
        ("user32.dll", "GetWindowRect") => direct!(outline::<false>),
        ("user32.dll", "GetWindowLongA" | "GetWindowLongW") => direct!(word::<true>),
        ("user32.dll", "GetWindowLongPtrA" | "GetWindowLongPtrW") => direct!(word::<false>),
        ("steam_api64.dll", "SteamInternal_ContextInit") => direct!(context),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use crate::win::System;

    /// Asks both ways and expects the same result, registers and memory.
    fn alike(name: &str, args: [u64; 3], data: &[(u64, &[u8])]) {
        let mut v = crate::tests::vm(&[0xc3]);
        let base = v.image.stack - 4096;
        let place = |v: u64| if v & 1 << 63 != 0 { base + (v & 0xfff) } else { v };
        for (at, bytes) in data {
            let p = v.image.writable(base + at, bytes.len()).unwrap();
            v.image.mem[p..p + bytes.len()].copy_from_slice(bytes);
        }
        for (i, arg) in [1, 2, 8].into_iter().zip(args) {
            v.cpu.gpr[i] = place(arg);
        }
        v.cpu.gpr[4] = v.image.stack - 64;
        let start = v.image.writable(base, 4096).unwrap();
        let before = v.image.mem[start..start + 4096].to_vec();
        let mut slow = v.cpu.clone();
        let mut sys = System::new(&v.image);
        sys.call(name, &mut slow, &mut v.image, false, b"").unwrap();
        let after = v.image.mem[start..start + 4096].to_vec();
        v.image.mem[start..start + 4096].copy_from_slice(&before);
        let mut threads = crate::vm::fast::Threads::default();
        threads.prepare(&mut v.cpu, &mut sys, &mut v.image);
        assert_eq!(super::super::resolve(name).unwrap()(&mut v.cpu), 0, "{name}");
        assert_eq!(v.cpu.gpr[0], slow.gpr[0], "{name}");
        assert!(v.image.mem[start..start + 4096] == after, "{name}");
    }

    const AT: u64 = 1 << 63;

    #[test]
    fn conversions_answer_like_the_dispatcher() {
        let date: Vec<u8> = [2026u16, 12, 3, 23, 7, 45, 9, 512]
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect();
        let ticks = 134_109_123_456_789_012u64.to_le_bytes();
        alike("kernel32.dll!SystemTimeToFileTime", [AT, AT + 32, 0], &[(0, &date)]);
        alike("kernel32.dll!FileTimeToSystemTime", [AT, AT + 32, 0], &[(0, &ticks)]);
        alike(
            "kernel32.dll!SystemTimeToTzSpecificLocalTime",
            [0, AT, AT + 32],
            &[(0, &date)],
        );
        for index in [0, 1, 19, 43, 80, 1 << 20] {
            alike("user32.dll!GetSystemMetrics", [index, 0, 0], &[]);
        }
        alike("user32.dll!GetPhysicalCursorPos", [AT, 0, 0], &[]);
    }

    #[test]
    fn a_power_that_vanishes_only_concerns_a_handler_that_looks_at_it() {
        let name = "api-ms-win-crt-math-l1-1-0.dll!expf";
        let ask = |handler: &[u8]| {
            let mut v = crate::tests::vm(handler);
            let mut sys = System::new(&v.image);
            sys.math_handler = v.image.entry;
            let mut threads = crate::vm::fast::Threads::default();
            threads.prepare(&mut v.cpu, &mut sys, &mut v.image);
            v.cpu.ymm[0][0] = u64::from((-200f32).to_bits());
            let status = super::super::resolve(name).unwrap()(&mut v.cpu);
            (status, v.cpu.ymm[0][0] == 0)
        };
        assert_eq!(ask(&[0x33, 0xc0, 0xc3]), (0, true));
        assert_eq!(ask(&[0xb0, 0x01, 0xc3]), (1, false));
    }

    #[test]
    fn what_fails_goes_to_the_dispatcher() {
        let mut v = crate::tests::vm(&[0xc3]);
        let mut sys = System::new(&v.image);
        let mut threads = crate::vm::fast::Threads::default();
        threads.prepare(&mut v.cpu, &mut sys, &mut v.image);
        let base = v.image.stack - 256;
        (v.cpu.gpr[1], v.cpu.gpr[2]) = (base, base + 64);
        for name in [
            "kernel32.dll!SystemTimeToFileTime",
            "user32.dll!ScreenToClient",
            "user32.dll!GetClientRect",
            "steam_api64.dll!SteamInternal_ContextInit",
            "dxgi.dll!IsCurrent",
        ] {
            assert_eq!(super::super::resolve(name).unwrap()(&mut v.cpu), 1, "{name}");
        }
    }
}
