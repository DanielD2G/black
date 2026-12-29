//! Waitable handles shared with the dispatcher during a native flight.
use super::Handler;
pub(super) use crate::win::sync::NativeWait as State;
use crate::win::sync::{NO_YIELD_PERFORMED, SYNC_ALL};

use crate::{
    native::Cpu,
    pe::Image,
    win::{System, api_set_host},
};

#[inline]
pub(super) fn suspended(cpu: &Cpu) -> bool {
    unsafe { (cpu.fast.wait as *const State).as_ref() }.is_some_and(State::suspended)
}

pub(super) fn prepare(state: &mut State, sys: &mut System, image: &mut Image) {
    state.prepare(sys, image.tid);
}

pub(super) fn finish(state: &mut State, sys: &mut System) {
    state.finish(sys);
}

pub(super) fn close(cpu: &Cpu) -> Option<u64> {
    if cpu.concurrent == 0 {
        return None;
    }
    unsafe { (cpu.fast.wait as *mut State).as_mut()? }.close(cpu.gpr[1])
}

#[derive(Clone, Copy)]
enum Op {
    Single(bool),
    Multiple(bool),
    Sleep(bool),
    Switch,
    Yield,
    Event(bool),
    Semaphore,
    Mutex,
    Timer(bool),
    Cancel,
    ThreadExitCode,
    CreateEvent(bool),
    CreateSemaphore(bool),
}

fn waits() -> bool {
    *super::options::WAITS && crate::trial::on(crate::trial::WAITS)
}

impl Op {
    fn apply(self, cpu: &Cpu) -> Option<u64> {
        if cpu.concurrent == 0 {
            return None;
        }
        // This flight exclusively owns the pinned thread state. No VM
        // references or guest pointers are retained across a stop.
        let state = unsafe { (cpu.fast.wait as *mut State).as_mut()? };
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let read = |addr| Some(unsafe { cpu.fast.read(addr, 8)?.cast::<u64>().read_unaligned() });
        if cpu.fast.nested
            && matches!(
                self,
                Self::Single(_) | Self::Multiple(_) | Self::Sleep(_) | Self::Switch | Self::Yield
            )
        {
            return None;
        }
        match self {
            Self::Single(ex) if (!cpu.fast.service || waits()) && (!ex || c as u32 == 0) => {
                state.single(cpu, cpu.fast.service)
            }
            Self::Sleep(ex)
                if (!cpu.fast.service || *super::options::CV) && (!ex || b as u32 == 0) =>
            {
                state.sleep(cpu, cpu.fast.service)
            }
            Self::Switch if !cpu.fast.service || *super::options::CV => {
                state.switch(cpu, cpu.fast.service).map(u64::from)
            }
            Self::Yield if !cpu.fast.service || *super::options::CV => {
                let taken = state.switch(cpu, cpu.fast.service)?;
                Some(if taken { 0 } else { NO_YIELD_PERFORMED })
            }
            Self::Multiple(ex) if !cpu.fast.service || waits() => {
                let n = a as u32 as usize;
                if !(1..=64).contains(&n) || ex && read(cpu.gpr[4].checked_add(40)?)? as u32 != 0 {
                    return None;
                }
                let p = cpu.fast.read(b, n * 8)?.cast::<u64>();
                let handles = (0..n).map(|i| unsafe { p.add(i).read_unaligned() });
                state.multiple(cpu, handles, cpu.fast.service)
            }
            Self::Event(set) => state.signal(a, set),
            Self::Semaphore => {
                let out = if c == 0 {
                    None
                } else {
                    Some(cpu.fast.write(c, 4)?)
                };
                let previous = state.release(a, Some(b as i32))?;
                if let Some(out) = out {
                    unsafe { out.cast::<u32>().write_unaligned(previous) };
                }
                Some(1)
            }
            Self::Mutex => state.release(a, None).map(|_| 1),
            Self::Timer(ex) if b != 0 && c as i32 >= 0 && d == 0 => {
                if !ex && read(cpu.gpr[4].checked_add(48)?)? as u32 != 0 {
                    return None;
                }
                state.timer(a, Some((read(b)? as i64, c as u32)))
            }
            Self::Cancel => state.timer(a, None),
            Self::ThreadExitCode => {
                let code = state.thread_exit_code(a)?;
                let out = cpu.fast.write(b, 4)?;
                unsafe { out.cast::<u32>().write_unaligned(code) };
                Some(1)
            }
            // Names and attributes belong to the dispatcher.
            Self::CreateEvent(false) if a == 0 && d == 0 => {
                state.create_event(b as u32 != 0, c as u32 != 0, SYNC_ALL)
            }
            Self::CreateEvent(true) if a == 0 && b == 0 && c as u32 & !3 == 0 => {
                state.create_event(c & 1 != 0, c & 2 != 0, d as u32)
            }
            Self::CreateSemaphore(ex) if a == 0 && d == 0 => {
                let mut access = SYNC_ALL;
                if ex {
                    if read(cpu.gpr[4].checked_add(40)?)? as u32 != 0 {
                        return None;
                    }
                    access = read(cpu.gpr[4].checked_add(48)?)? as u32;
                }
                state.create_semaphore(b as i32, c as i32, access)
            }
            // Alertable waits and APC timers use the VM callback queues.
            _ => None,
        }
    }
}

pub(super) fn resolve(name: &str) -> Option<Handler> {
    let (dll, op) = name.split_once('!')?;
    match (api_set_host(dll), op) {
        ("kernel32.dll" | "kernelbase.dll", "NtYieldExecution") => return None,
        ("kernel32.dll" | "kernelbase.dll", _) | ("ntdll.dll", "NtYieldExecution") => (),
        _ => return None,
    }
    if !*super::options::OBJECTS
        && (op.starts_with("CreateEvent") || op.starts_with("CreateSemaphore"))
    {
        return None;
    }
    macro_rules! bind {
        ($($name:literal => $operation:expr),* $(,)?) => {
            match op {
                $($name => {
                    extern "C" fn call(cpu: &mut Cpu) -> u32 {
                        let Some(value) = $operation.apply(cpu) else { return 1 };
                        cpu.gpr[0] = value;
                        0
                    }
                    Some(call)
                },)*
                _ => None,
            }
        }
    }
    bind!(
        "WaitForSingleObject" => Op::Single(false),
        "WaitForSingleObjectEx" => Op::Single(true),
        "WaitForMultipleObjects" => Op::Multiple(false),
        "WaitForMultipleObjectsEx" => Op::Multiple(true),
        "Sleep" => Op::Sleep(false),
        "SleepEx" => Op::Sleep(true),
        "SwitchToThread" => Op::Switch,
        "NtYieldExecution" => Op::Yield,
        "SetEvent" => Op::Event(true),
        "ResetEvent" => Op::Event(false),
        "ReleaseMutex" => Op::Mutex,
        "ReleaseSemaphore" => Op::Semaphore,
        "SetWaitableTimer" => Op::Timer(false),
        "SetWaitableTimerEx" => Op::Timer(true),
        "CancelWaitableTimer" => Op::Cancel,
        "GetExitCodeThread" => Op::ThreadExitCode,
        "CreateEventA" => Op::CreateEvent(false),
        "CreateEventW" => Op::CreateEvent(false),
        "CreateEventExA" => Op::CreateEvent(true),
        "CreateEventExW" => Op::CreateEvent(true),
        "CreateSemaphoreA" => Op::CreateSemaphore(false),
        "CreateSemaphoreW" => Op::CreateSemaphore(false),
        "CreateSemaphoreExA" => Op::CreateSemaphore(true),
        "CreateSemaphoreExW" => Op::CreateSemaphore(true),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::fast::Threads;

    fn invoke(cpu: &mut Cpu, op: &str, args: &[u64]) -> Option<u64> {
        for (reg, &value) in [1, 2, 8, 9].into_iter().zip(args) {
            cpu.gpr[reg] = value;
        }
        let handler = resolve(&format!("kernelbase.dll!{op}")).unwrap();
        let before = cpu.clone();
        if handler(cpu) == 0 {
            Some(cpu.gpr[0])
        } else {
            assert_eq!(*cpu, before);
            None
        }
    }

    #[test]
    fn aliases_share_state_but_not_rights_and_wait_all_rejects_duplicates() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let mut threads = Threads::default();
        let mut cpu = Cpu {
            concurrent: 1,
            ..Default::default()
        };
        threads.prepare(&mut cpu, &mut sys, &mut img);
        let list = img.stack - 128;
        let h = sys.synchronize("CreateEventW", &cpu, &mut img).unwrap();
        cpu.gpr[1] = u64::MAX;
        cpu.gpr[2] = h;
        cpu.gpr[8] = u64::MAX;
        cpu.gpr[9] = list + 8;
        cpu.gpr[4] = img.stack;
        img.put64(list, h).unwrap();
        img.put64(img.stack + 40, 0x100000).unwrap();
        img.put64(img.stack + 48, 0).unwrap();
        img.put64(img.stack + 56, 0).unwrap();
        assert_eq!(sys.synchronize("DuplicateHandle", &cpu, &mut img), Ok(1));
        let alias = img.read64(list + 8).unwrap();
        assert_eq!(invoke(&mut cpu, "SetEvent", &[alias]), None);
        assert_eq!(invoke(&mut cpu, "SetEvent", &[h]), Some(1));
        assert_eq!(
            invoke(&mut cpu, "WaitForMultipleObjects", &[2, list, 1, 0]),
            None
        );
        assert_eq!(
            invoke(&mut cpu, "WaitForSingleObjectEx", &[alias, 0, 1]),
            None
        );
        assert_eq!(
            invoke(&mut cpu, "WaitForSingleObjectEx", &[alias, 0, 0]),
            Some(0)
        );
        assert_eq!(
            invoke(&mut cpu, "WaitForSingleObject", &[h, 0]),
            Some(0x102)
        );
        sys.sync.close(h);
        assert_eq!(invoke(&mut cpu, "WaitForSingleObject", &[h, 0]), None);
        assert_eq!(
            invoke(&mut cpu, "WaitForSingleObject", &[alias, 0]),
            Some(0x102)
        );
    }

    #[test]
    fn plain_objects_are_created_and_closed_without_the_dispatcher() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let mut threads = Threads::default();
        let mut cpu = Cpu {
            concurrent: 1,
            ..Default::default()
        };
        threads.prepare(&mut cpu, &mut sys, &mut img);
        cpu.gpr[4] = img.stack;
        let mut call = |op: &str, args: &[u64], extra: [u64; 2]| {
            img.put64(img.stack + 40, extra[0]).unwrap();
            img.put64(img.stack + 48, extra[1]).unwrap();
            let name = format!("kernel32.dll!{op}");
            let handler = crate::vm::fast::resolve(&name).unwrap();
            for (reg, &value) in [1, 2, 8, 9].into_iter().zip(args) {
                cpu.gpr[reg] = value;
            }
            let before = cpu.clone();
            let done = handler(&mut cpu) == 0;
            assert!(done || cpu == before);
            done.then_some(cpu.gpr[0])
        };
        let all = u64::from(SYNC_ALL);
        // The upper halves of 32-bit arguments are garbage.
        let high = 0xabcd_0000_0000;
        let h = call(
            "CreateSemaphoreExW",
            &[0, high, high | 4, 0],
            [high, high | all],
        );
        let h = h.unwrap();
        assert_eq!(call("ReleaseSemaphore", &[h, 4, 0], [0; 2]), Some(1));
        assert_eq!(call("CloseHandle", &[h], [0; 2]), Some(1));
        assert_eq!(call("CloseHandle", &[h], [0; 2]), None);
        // GENERIC_ALL and MAXIMUM_ALLOWED grant the same rights.
        for access in [0x10000000, 0x2000000] {
            let h = call("CreateEventExA", &[0, 0, 3, access], [0; 2]).unwrap();
            assert_eq!(call("WaitForSingleObject", &[h, 0], [0; 2]), Some(0));
            assert_eq!(call("WaitForSingleObject", &[h, 0], [0; 2]), Some(0));
            assert_eq!(call("CloseHandle", &[h], [0; 2]), Some(1));
        }
        let h = call("CreateEventW", &[0, high, high | 1, 0], [0; 2]).unwrap();
        assert_eq!(call("WaitForSingleObject", &[h, 0], [0; 2]), Some(0));
        assert_eq!(call("WaitForSingleObject", &[h, 0], [0; 2]), Some(0x102));
        // Attributes, names, flags and errors.
        for (op, args, extra) in [
            ("CreateSemaphoreW", [8, 0, 1, 0], [0; 2]),
            ("CreateSemaphoreW", [0, 0, 1, 8], [0; 2]),
            ("CreateSemaphoreW", [0, 2, 1, 0], [0; 2]),
            ("CreateSemaphoreExW", [0, 0, 1, 0], [1, all]),
            ("CreateSemaphoreExW", [0, 0, 1, 0], [0, 4]),
            ("CreateEventA", [8, 0, 0, 0], [0; 2]),
            ("CreateEventA", [0, 0, 0, 8], [0; 2]),
            ("CreateEventExW", [8, 0, 0, all], [0; 2]),
            ("CreateEventExW", [0, 8, 0, all], [0; 2]),
            ("CreateEventExW", [0, 0, 4, all], [0; 2]),
        ] {
            assert_eq!(call(op, &args, extra), None, "{op} {args:x?}");
        }
    }

    #[test]
    fn output_validation_precedes_release_and_alertable_calls_remain_replayable() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let mut threads = Threads::default();
        let mut cpu = Cpu {
            concurrent: 1,
            ..Default::default()
        };
        threads.prepare(&mut cpu, &mut sys, &mut img);
        cpu.gpr[8] = 1;
        let sem = sys.synchronize("CreateSemaphoreW", &cpu, &mut img).unwrap();
        let out = img.stack - 128;
        img.put64(out, u64::MAX).unwrap();
        assert_eq!(
            invoke(&mut cpu, "ReleaseSemaphore", &[sem, 1, u64::MAX]),
            None
        );
        assert_eq!(
            invoke(&mut cpu, "ReleaseSemaphore", &[sem, 1, out]),
            Some(1)
        );
        assert_eq!(img.read64(out).unwrap(), 0xffff_ffff_0000_0000);
        assert_eq!(invoke(&mut cpu, "ReleaseSemaphore", &[sem, 1, out]), None);
        assert_eq!(invoke(&mut cpu, "SleepEx", &[0, 1]), None);
        assert_eq!(invoke(&mut cpu, "Sleep", &[0]), Some(0));
        cpu.fast.service = true;
        assert_eq!(invoke(&mut cpu, "Sleep", &[1]), None);
        use std::sync::atomic::Ordering::{Acquire, Release};
        sys.sync.active.store(2, Release);
        assert_eq!(invoke(&mut cpu, "Sleep", &[1]), Some(0));
        assert_eq!(sys.sync.active.load(Acquire), 2);
        cpu.fast.service = false;
        assert_eq!(invoke(&mut cpu, "WaitForSingleObject", &[sem, 1]), Some(0));
        let start = std::time::Instant::now();
        assert_eq!(invoke(&mut cpu, "Sleep", &[1]), Some(0));
        assert!(start.elapsed() >= std::time::Duration::from_millis(1));
    }

    #[test]
    fn a_thread_gives_up_its_turn_without_the_dispatcher() {
        use std::sync::atomic::Ordering::Release;
        const NTDLL: &str = "ntdll.dll!NtYieldExecution";
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let mut threads = Threads::default();
        let mut cpu = Cpu {
            concurrent: 1,
            ..Default::default()
        };
        threads.prepare(&mut cpu, &mut sys, &mut img);
        assert!(resolve("kernel32.dll!NtYieldExecution").is_none());
        assert!(resolve("ntdll.dll!SwitchToThread").is_none());
        for _ in 0..10 {
            assert!(matches!(
                invoke(&mut cpu, "SwitchToThread", &[]),
                Some(0 | 1)
            ));
            assert_eq!(resolve(NTDLL).unwrap()(&mut cpu), 0);
            assert!(matches!(cpu.gpr[0], 0 | NO_YIELD_PERFORMED));
        }
        // Who has to stop, or may not wait here, does not stay for a turn more.
        for op in ["SwitchToThread", "Sleep"] {
            cpu.interrupt.store(1, Release);
            assert_eq!(invoke(&mut cpu, op, &[0]), None);
            cpu.interrupt.store(0, Release);
            cpu.fast.nested = true;
            assert_eq!(invoke(&mut cpu, op, &[0]), None);
            cpu.fast.nested = false;
            cpu.concurrent = 0;
            assert_eq!(invoke(&mut cpu, op, &[0]), None);
            cpu.concurrent = 1;
            assert!(invoke(&mut cpu, op, &[0]).is_some());
        }
        // While something has to be served, the last thread always goes back,
        // and one of several does so every millisecond.
        cpu.fast.service = true;
        sys.sync.active.store(1, Release);
        for op in ["SwitchToThread", "Sleep"] {
            for _ in 0..10 {
                assert_eq!(invoke(&mut cpu, op, &[0]), None);
            }
        }
        sys.sync.active.store(2, Release);
        for op in ["SwitchToThread", "Sleep"] {
            let start = std::time::Instant::now();
            let (mut turns, mut back) = (0, 0);
            while back < 5 {
                match invoke(&mut cpu, op, &[0]) {
                    Some(_) => turns += 1,
                    None => back += 1,
                }
            }
            assert!(turns > 0);
            assert!(start.elapsed() >= std::time::Duration::from_millis(3));
        }
    }

    #[test]
    fn waits_stay_native_beside_services_unless_nobody_else_runs() {
        use std::sync::atomic::Ordering::{Acquire, Release};
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let mut threads = Threads::default();
        let mut cpu = Cpu {
            concurrent: 1,
            ..Default::default()
        };
        threads.prepare(&mut cpu, &mut sys, &mut img);
        let h = sys.synchronize("CreateEventW", &cpu, &mut img).unwrap();
        let list = img.stack - 128;
        img.put64(list, h).unwrap();
        cpu.fast.service = true;
        // What needs no sleep keeps nobody from the services.
        assert_eq!(
            invoke(&mut cpu, "WaitForSingleObject", &[h, 0]),
            Some(0x102)
        );
        assert_eq!(invoke(&mut cpu, "SetEvent", &[h]), Some(1));
        assert_eq!(invoke(&mut cpu, "WaitForSingleObject", &[h, 5]), Some(0));
        // The last running thread has to go back and look after them.
        sys.sync.active.store(1, Release);
        assert_eq!(invoke(&mut cpu, "WaitForSingleObject", &[h, 5]), None);
        let group = [1, list, 1, 5];
        assert_eq!(invoke(&mut cpu, "WaitForMultipleObjects", &group), None);
        sys.sync.active.store(2, Release);
        assert_eq!(
            invoke(&mut cpu, "WaitForSingleObject", &[h, 5]),
            Some(0x102)
        );
        assert_eq!(
            invoke(&mut cpu, "WaitForMultipleObjects", &group),
            Some(0x102)
        );
        assert_eq!(sys.sync.active.load(Acquire), 2);
    }
}
