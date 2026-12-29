//! Native imports whose state is either per-thread or shared atomically with
//! the dispatcher. A failed handler must leave the complete call replayable.
use super::Handler;
use crate::{
    native::Cpu,
    pe::Image,
    win::{
        System, api_set_host,
        glance::Glance,
        sync::{
            atomic::{self, Outcome, Waiters},
            interlocked::{self, Op},
        },
        tls,
        windows::Quiet,
    },
};
use std::sync::{
    Arc,
    atomic::{
        AtomicU8, AtomicU16, AtomicU32, AtomicU64,
        Ordering::{Acquire, Relaxed},
    },
};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(crate) struct State {
    pad: crate::win::xinput::Snapshot,
    cursor: Option<Arc<AtomicU64>>,
    registry: Option<crate::win::registry::View>,
    spins: std::cell::Cell<u32>,
    section: std::cell::Cell<Option<(u64, *mut u64)>>,
    pid: u32,
    tid: u32,
    teb: u64,
    clock: Option<Instant>,
    counter_origin: u64,
    slots: Option<tls::View>,
    waiters: Option<Arc<Waiters>>,
    conditions: Option<crate::win::sync::Index>,
    plans: Option<Arc<crate::win::unwind::Plans>>,
    glance: Option<Arc<Glance>>,
    quiet: Quiet,
}

pub(super) fn prepare(state: &mut State, sys: &mut System, image: &mut Image) {
    if state
        .waiters
        .as_ref()
        .is_none_or(|w| !Arc::ptr_eq(w, &sys.sync.waiters))
    {
        state.waiters = Some(sys.sync.waiters.clone());
        state.conditions = Some(sys.sync.index.clone());
        state.clock = Some(sys.clock_origin());
        state.counter_origin = sys.counter_origin;
        state.pid = sys.process_id();
        state.glance = Some(sys.glance.clone());
        if *super::options::CURSOR {
            state.cursor = Some(sys.windows.cursor.clone());
        }
        if *super::options::REGISTRY {
            state.registry = Some(sys.registry_view());
        }
    }
    state.pad.prepare(sys);
    if *super::options::POLL {
        state.quiet.prepare(&sys.windows, image.tid);
    }
    sys.show_glance();
    state.section.set(None);
    state.tid = sys.visible_thread_id(image.tid);
    state.teb = image.teb;
    sys.prepare_tls(image.teb, &mut state.slots);
    let plans = sys.unwind_plans(image);
    if state.plans.as_ref().is_none_or(|p| !Arc::ptr_eq(p, plans)) {
        state.plans = Some(plans.clone());
    }
}

#[inline]
fn state(cpu: &Cpu) -> Option<&State> {
    // Threads::prepare pins State for the whole native invocation. Its only
    // shared data use Arc-backed atomics or the registry table lock.
    unsafe { (cpu.fast.kernel as *const State).as_ref() }
}

pub(super) fn leaves(cpu: &Cpu, twins: u64) -> Option<super::Leaves> {
    let s = state(cpu)?;
    let [tls_used, fls_used, fls] = s.slots.as_ref()?.first();
    Some(super::Leaves {
        twins,
        tid: s.tid.into(),
        error: cpu.fast.write(s.teb.checked_add(0x68)?, 4)? as usize,
        tls: cpu.fast.read(s.teb.checked_add(tls::SLOTS)?, 512)? as usize,
        tls_used,
        fls,
        fls_used,
        waiters: s.waiters.as_ref()?.count().as_ptr() as usize,
    })
}

/// Rouse the threads that signals of this one left to others.
pub(super) fn help(cpu: &Cpu) {
    if let Some(index) = state(cpu).and_then(|s| s.conditions.as_ref()) {
        index.help();
    }
}

pub(super) fn glance(cpu: &Cpu) -> Option<&Glance> {
    state(cpu)?.glance.as_deref()
}

#[inline]
fn result(cpu: &mut Cpu, value: Option<u64>) -> u32 {
    let Some(value) = value else { return 1 };
    cpu.gpr[0] = value;
    0
}

#[inline]
fn word(cpu: &Cpu, addr: u64, write: bool) -> Option<&AtomicU64> {
    let ptr = if write {
        cpu.fast.write(addr, 8)?
    } else {
        cpu.fast.read(addr, 8)?.cast_mut()
    }
    .cast::<u64>();
    if !ptr.is_aligned() {
        return None;
    }
    // Access is restricted to the validated guest mapping and call lifetime.
    Some(unsafe { AtomicU64::from_ptr(ptr) })
}

extern "C" fn open_key(cpu: &mut Cpu) -> u32 {
    let status = state(cpu).and_then(|s| s.registry.as_ref()?.open(cpu));
    result(cpu, status)
}

extern "C" fn backtrace(cpu: &mut Cpu) -> u32 {
    let count = state(cpu).and_then(|s| s.plans.as_ref()?.capture(cpu, s.teb));
    result(cpu, count)
}

extern "C" fn identity<const WHICH: u8>(cpu: &mut Cpu) -> u32 {
    let Some(s) = state(cpu) else { return 1 };
    cpu.gpr[0] = match WHICH {
        0 => s.tid as u64,
        1 => s.pid as u64,
        2 => s.teb,
        3 => u64::MAX - 1,
        _ => u64::MAX,
    };
    0
}

extern "C" fn handle_id<const THREAD: bool, const PROCESS: bool>(cpu: &mut Cpu) -> u32 {
    // Real handles require the dispatcher's rights and lifetime checks.
    if cpu.gpr[1] != u64::MAX - u64::from(THREAD) {
        return 1;
    }
    if PROCESS {
        identity::<1>(cpu)
    } else {
        identity::<0>(cpu)
    }
}

extern "C" fn processor<const EXTENDED: bool>(cpu: &mut Cpu) -> u32 {
    if EXTENDED {
        let Some(p) = cpu.fast.write(cpu.gpr[1], 4) else {
            return 1;
        };
        unsafe {
            p.cast::<u32>()
                .write_unaligned((cpu.processor as u8 as u32) << 16)
        };
        cpu.gpr[0] = 0;
    } else {
        cpu.gpr[0] = cpu.processor;
    }
    0
}

extern "C" fn error<const SET: bool>(cpu: &mut Cpu) -> u32 {
    let Some(addr) = state(cpu).and_then(|s| s.teb.checked_add(0x68)) else {
        return 1;
    };
    cpu.gpr[0] = if SET {
        let Some(p) = cpu.fast.write(addr, 4) else {
            return 1;
        };
        unsafe { p.cast::<u32>().write_unaligned(cpu.gpr[1] as u32) };
        0
    } else {
        let Some(p) = cpu.fast.read(addr, 4) else {
            return 1;
        };
        unsafe { p.cast::<u32>().read_unaligned() as u64 }
    };
    0
}

const CP_ACP: u32 = 0;
const CP_UTF8: u32 = 65001;

/// MultiByteToWideChar of plain ASCII, which these code pages read the same way.
/// The dispatcher takes any other text, and every error.
extern "C" fn widen(cpu: &mut Cpu) -> u32 {
    let done = (|| {
        let (input, count) = (cpu.gpr[8], cpu.gpr[9] as i32);
        let stack = cpu.fast.read(cpu.gpr[4].checked_add(40)?, 12)?;
        let out = unsafe { stack.cast::<u64>().read_unaligned() };
        let room = unsafe { stack.add(8).cast::<i32>().read_unaligned() };
        if !matches!(cpu.gpr[1] as u32, CP_ACP | 1252 | CP_UTF8) || input == 0 || room < 0 {
            return None;
        }
        let (text, len) = match count {
            -1 => super::crt::terminated(cpu, input).map(|(text, len)| (text, len + 1))?,
            1.. => (cpu.fast.read(input, count as usize)?, count as usize),
            _ => return None,
        };
        // The program may write both ranges from another thread, so there is no slice of them.
        let ascii = (0..len).all(|i| unsafe { text.add(i).read() } < 0x80);
        if !ascii || len > 1 << 20 {
            return None;
        }
        if room != 0 {
            let end = out.checked_add(2 * len as u64)?;
            if (room as usize) < len || out == 0 || out < input + len as u64 && input < end {
                return None;
            }
            let wide = cpu.fast.write(out, 2 * len)?.cast::<u16>();
            for i in 0..len {
                unsafe { wide.add(i).write_unaligned(text.add(i).read().into()) };
            }
        }
        Some(len as u64)
    })();
    let Some(len) = done else {
        return 1;
    };
    cpu.gpr[0] = len;
    0
}

/// InitializeCriticalSection and the variants that name a number of spins.
extern "C" fn begin_section<const SPINS: bool>(cpu: &mut Cpu) -> u32 {
    let Some(section) = cpu.fast.write(cpu.gpr[1], 40) else {
        return 1;
    };
    let spins = if SPINS { cpu.gpr[2] as u32 } else { 0 };
    let words = [0, 0, u32::MAX, 0, 0, 0, 0, 0, spins, 0];
    unsafe { section.cast::<[u32; 10]>().write_unaligned(words) };
    cpu.gpr[0] = 1;
    0
}

extern "C" fn end_section(cpu: &mut Cpu) -> u32 {
    cpu.gpr[0] = 0;
    0
}

extern "C" fn slot<const FLS: bool, const SET: bool, const CLEAR: bool>(cpu: &mut Cpu) -> u32 {
    let value = (|| {
        let s = state(cpu)?;
        let slots = s.slots.as_ref()?;
        let id = cpu.gpr[1] as u32;
        let slot = if FLS {
            slots.fiber(id)?
        } else {
            word(cpu, slots.slot(id)?, SET)?
        };
        if SET {
            slot.store(cpu.gpr[2], Relaxed);
            return Some(1);
        }
        if CLEAR {
            let p = cpu.fast.write(s.teb.checked_add(0x68)?, 4)?;
            unsafe { p.cast::<u32>().write_unaligned(0) };
            // Mapping changes end the flight. Another thread may release the
            // index without that, so optimized code tests the bitmap again.
            // Cache addresses only, since a translated store can change TLS.
            if !FLS {
                let word = slots.allocation(id).as_ptr() as usize;
                let checked = [id as usize, slot.as_ptr() as usize, p as usize, word];
                let value = slot.load(Relaxed);
                cpu.jit.tls[id as usize % super::jit::TLS] = checked;
                return Some(value);
            }
        }
        Some(slot.load(Relaxed))
    })();
    result(cpu, value)
}

#[cold]
pub(super) fn wait_section(cpu: &Cpu, addr: u64, lock: &AtomicU64, owner: &AtomicU64) -> bool {
    if cpu.fast.nested {
        return false;
    }
    let Some(s) = state(cpu) else { return false };
    let Some(limit) = addr.checked_add(32).and_then(|p| word(cpu, p, false)) else {
        return false;
    };
    if let Some(index) = &s.conditions {
        index.help();
    }
    matches!(
        atomic::enter_contended(
            lock,
            owner,
            s.tid.into(),
            &cpu.interrupt,
            &s.spins,
            limit.load(Relaxed) as u32,
        ),
        Some(atomic::Outcome::Held)
    )
}

#[inline]
pub(super) fn notify_section(cpu: &Cpu, addr: u64) {
    if let Some(s) = state(cpu)
        && s.waiters.as_ref().is_some_and(|w| w.parked(addr))
        && let Some(index) = &s.conditions
    {
        index.notify_lock(addr, false);
    }
}

/// The rest of taking a lock that somebody else has. None if this thread has to
/// stop first.
fn wait_srw(
    cpu: &Cpu,
    s: &State,
    waiters: &Waiters,
    addr: u64,
    lock: &AtomicU64,
    shared: bool,
) -> Option<Outcome> {
    let attempt = || atomic::srw(lock, shared, false);
    // A parallel owner may finish a short section before a round trip
    // to the scheduler. Never spin in serial mode and honor the stop word before retrying.
    let spins = s.spins.get().max(8);
    for _ in 0..spins {
        std::hint::spin_loop();
        if cpu.interrupt.load(Relaxed) != 0 {
            break;
        }
        let outcome = attempt();
        if !matches!(outcome, Outcome::Busy) {
            s.spins.set((spins + 8).min(96));
            return Some(outcome);
        }
    }
    if cpu.fast.nested {
        return None;
    }
    s.spins.set(spins / 2);
    if let Some(index) = &s.conditions {
        index.help();
    }
    waiters.park_lock(addr, shared, &cpu.interrupt, attempt)
}

/// For a caller that has just released the lock. It holds the `Unlock` of an SRW lock.
#[inline]
fn notify_released(s: &State, waiters: &Waiters, addr: u64, srw: bool) {
    if srw {
        waiters.notify_guarded(addr);
    }
    if waiters.parked(addr)
        && let Some(index) = &s.conditions
    {
        index.notify_lock(addr, srw);
    }
}

extern "C" fn lock<const CS: bool, const SHARED: bool, const RELEASE: bool, const TRY: bool>(
    cpu: &mut Cpu,
) -> u32 {
    let value = (|| {
        let s = state(cpu)?;
        let addr = cpu.gpr[1];
        let waiters = s.waiters.as_ref()?;
        let (lock, owner) = if CS {
            // Permissions, watch bits and backing cannot change during a
            // flight. Reuse the checked view, never the owner or lock state.
            let p = match s.section.get() {
                Some((key, ptr)) if key == addr => ptr,
                _ => {
                    let ptr = cpu.fast.write(addr, 24)?.cast::<u64>();
                    if !ptr.is_aligned() {
                        return None;
                    }
                    s.section.set(Some((addr, ptr)));
                    ptr
                }
            };
            // LockCount/RecursionCount and OwningThread both fit the view.
            unsafe { (AtomicU64::from_ptr(p.add(1)), AtomicU64::from_ptr(p.add(2))) }
        } else {
            let srw = word(cpu, addr, true)?;
            (srw, srw)
        };
        // Recursion doesn't transfer ownership. Only the final release
        // must serialize with a dispatcher registering its first waiter.
        let _unlock = if cpu.fast.solo || CS && cpu.concurrent != 0 {
            None
        } else if RELEASE {
            if CS && owner.load(Relaxed) == s.tid as u64 && lock.load(Relaxed) >> 32 > 1 {
                None
            } else {
                Some(waiters.unlock(addr, cpu.concurrent != 0 && s.conditions.is_some())?)
            }
        } else {
            if !TRY
                && cpu.concurrent == 0
                && waiters.parked(addr)
                && (!CS || owner.load(Relaxed) != s.tid as u64)
            {
                return None;
            }
            None
        };
        let attempt = || {
            if CS {
                atomic::section(lock, owner, s.tid as u64, RELEASE)
            } else {
                atomic::srw(lock, SHARED, RELEASE)
            }
        };
        let mut outcome = attempt();
        if !TRY && !RELEASE && matches!(outcome, Outcome::Busy) && cpu.concurrent != 0 {
            if CS {
                return wait_section(cpu, addr, lock, owner).then_some(1);
            }
            outcome = wait_srw(cpu, s, waiters, addr, lock, SHARED)?;
        }
        if RELEASE && matches!(outcome, Outcome::Released) && !cpu.fast.solo {
            notify_released(s, waiters, addr, !CS);
        }
        match outcome {
            Outcome::Held | Outcome::Released => Some(1),
            Outcome::Busy if TRY => Some(0),
            Outcome::Busy | Outcome::Invalid => None,
        }
    })();
    // The handler validated all 24 bytes and alignment. Only solo flights
    // may skip the waiter's protocol. jit_leave clears the address.
    if CS && !TRY && value == Some(1) && cpu.fast.solo && cpu.jit.sites == 0 {
        cpu.jit.section = cpu.gpr[1];
    }
    result(cpu, value)
}

extern "C" fn sleep_condition<const SRW: bool>(cpu: &mut Cpu) -> u32 {
    let value = (|| {
        if cpu.concurrent == 0 || cpu.fast.nested || cpu.interrupt.load(Acquire) != 0 {
            return None;
        }
        let s = state(cpu)?;
        let index = s.conditions.as_ref()?;
        // The wait and kernel snapshots are distinct fields pinned for this
        // flight. Validate every possible output before committing the unlock.
        let wait = unsafe { (cpu.fast.wait as *mut super::wait::State).as_mut()? };
        cpu.fast.write(cpu.gpr[1], 8)?;
        let addr = cpu.gpr[2];
        let error = if cpu.gpr[8] as u32 == u32::MAX {
            None
        } else {
            Some(cpu.fast.write(s.teb.checked_add(0x68)?, 4)?)
        };
        let site = (index, s.teb, cpu.fast.service);
        let success = if SRW {
            let shared = match cpu.gpr[9] as u32 {
                0 => false,
                1 => true,
                _ => return None,
            };
            let waiters = s.waiters.as_ref()?;
            let lock = word(cpu, addr, true)?;
            if !atomic::srw_held(lock, shared) {
                return None;
            }
            wait.condition(
                cpu,
                site,
                Some(shared),
                || {
                    let _unlock = waiters.unlock(addr, true);
                    if matches!(atomic::srw(lock, shared, true), Outcome::Released) {
                        notify_released(s, waiters, addr, true);
                    }
                },
                || {
                    matches!(atomic::srw(lock, shared, false), Outcome::Held)
                        || matches!(
                            wait_srw(cpu, s, waiters, addr, lock, shared),
                            Some(Outcome::Held)
                        )
                },
            )?
        } else {
            let counts = word(cpu, addr.checked_add(8)?, true)?;
            let owner = word(cpu, addr.checked_add(16)?, true)?;
            let tid = u64::from(s.tid);
            if owner.load(Relaxed) != tid || counts.load(Relaxed) >> 32 != 1 {
                return None;
            }
            wait.condition(
                cpu,
                site,
                None,
                || {
                    atomic::release_once(counts, owner);
                    notify_section(cpu, addr);
                },
                || atomic::claim(counts, owner, tid) || wait_section(cpu, addr, counts, owner),
            )?
        };
        if !success && let Some(out) = error {
            unsafe { out.cast::<u32>().write_unaligned(1460) };
        }
        Some(u64::from(success))
    })();
    result(cpu, value)
}

extern "C" fn wait_address(cpu: &mut Cpu) -> u32 {
    let value = (|| {
        if cpu.concurrent == 0 || cpu.fast.nested || cpu.interrupt.load(Acquire) != 0 {
            return None;
        }
        let s = state(cpu)?;
        let index = s.conditions.as_ref()?;
        let size = cpu.gpr[8] as usize;
        let [watched, compare] = [cpu.gpr[1], cpu.gpr[2]].map(|addr| {
            let valid = matches!(size, 1 | 2 | 4 | 8) && addr.is_multiple_of(size as u64);
            valid.then(|| cpu.fast.read(addr, size)).flatten()
        });
        let (watched, compare) = (watched?, compare?);
        // Both spans were validated and stay mapped until this call returns.
        let load = |p: *const u8| unsafe {
            match size {
                1 => u64::from(AtomicU8::from_ptr(p.cast_mut()).load(Acquire)),
                2 => u64::from(AtomicU16::from_ptr(p.cast_mut().cast()).load(Acquire)),
                4 => u64::from(AtomicU32::from_ptr(p.cast_mut().cast()).load(Acquire)),
                _ => AtomicU64::from_ptr(p.cast_mut().cast()).load(Acquire),
            }
        };
        let expected = load(compare);
        if load(watched) != expected {
            return Some(1);
        }
        let error = match cpu.gpr[9] as u32 {
            // An immediate timeout is not worth an enrolment.
            0 => return None,
            u32::MAX => None,
            _ => Some(cpu.fast.write(s.teb.checked_add(0x68)?, 4)?),
        };
        let wait = unsafe { (cpu.fast.wait as *mut super::wait::State).as_mut()? };
        let success = wait.address(
            cpu,
            (index, s.teb, cpu.fast.service),
            (size, expected),
            || load(watched),
        )?;
        if !success && let Some(out) = error {
            unsafe { out.cast::<u32>().write_unaligned(1460) };
        }
        Some(u64::from(success))
    })();
    result(cpu, value)
}

extern "C" fn wake_address<const ALL: bool>(cpu: &mut Cpu) -> u32 {
    if cpu.concurrent == 0 || cpu.fast.read(cpu.gpr[1], 1).is_none() {
        return 1;
    }
    let Some(index) = state(cpu).and_then(|s| s.conditions.as_ref()) else {
        return 1;
    };
    index.wake_address(cpu.gpr[1], ALL);
    cpu.gpr[0] = 0;
    0
}

extern "C" fn wake<const ALL: bool>(cpu: &mut Cpu) -> u32 {
    let addr = cpu.gpr[1];
    let Some(state) = state(cpu) else { return 1 };
    if cpu.fast.read(addr, 8).is_none() {
        return 1;
    }
    if !state
        .conditions
        .as_ref()
        .is_some_and(|index| index.wake_condition(addr, ALL, cpu.concurrent != 0))
    {
        return 1;
    }
    cpu.gpr[0] = 0;
    0
}

extern "C" fn once<const EXECUTE: bool>(cpu: &mut Cpu) -> u32 {
    let value = (|| {
        let flags = cpu.gpr[2] as u32;
        if cpu.gpr[1] == 0 || !EXECUTE && (flags > 2 || cpu.gpr[8] == 0) {
            return None;
        }
        let value = word(cpu, cpu.gpr[1], false)?.load(Acquire);
        if value & 3 != 2 {
            return None;
        }
        let pending = if EXECUTE {
            None
        } else {
            Some(cpu.fast.write(cpu.gpr[8], 4)?)
        };
        if cpu.gpr[9] != 0 {
            let out = cpu.fast.write(cpu.gpr[9], 8)?;
            unsafe { out.cast::<u64>().write_unaligned(value & !3) };
        }
        if let Some(p) = pending {
            unsafe { p.cast::<u32>().write_unaligned(0) };
        }
        Some(1)
    })();
    result(cpu, value)
}

extern "C" fn tick<const WIDE: bool>(cpu: &mut Cpu) -> u32 {
    let Some(clock) = state(cpu).and_then(|s| s.clock) else {
        return 1;
    };
    let ms = clock.elapsed().as_millis();
    cpu.gpr[0] = if WIDE { ms as u64 } else { ms as u32 as u64 };
    0
}

extern "C" fn clock<const FREQUENCY: bool, const FILETIME: bool, const DIRECT: bool>(
    cpu: &mut Cpu,
) -> u32 {
    let value = (|| {
        let mut origin = 0;
        let n = if FREQUENCY {
            1_000_000_000
        } else if FILETIME {
            (SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_nanos()
                / 100) as u64
                + 116444736000000000
        } else {
            let clock = &state(cpu)?.counter_origin;
            origin = std::ptr::from_ref(clock) as usize;
            super::jit::elapsed(clock)
        };
        if DIRECT {
            return Some(n);
        }
        let p = cpu.fast.write(cpu.gpr[1], 8)?;
        unsafe { p.cast::<u64>().write_unaligned(n) };
        if !FILETIME && !FREQUENCY && cpu.fast.solo && cpu.jit.sites == 0 {
            // The successful query proved both the origin and output valid.
            // The per-thread state is pinned until this invocation ends.
            cpu.jit.qpc = [cpu.gpr[1] as usize, origin];
        }
        Some(u64::from(!FILETIME))
    })();
    result(cpu, value)
}

extern "C" fn pair<const KIND: u8>(cpu: &mut Cpu) -> u32 {
    use interlocked::Pair;
    let op = match KIND {
        0 => Pair::Push,
        1 => Pair::Pop,
        2 => Pair::Flush,
        _ => Pair::Compare,
    };
    let value = unsafe {
        op.apply(cpu, |addr, bytes, write| {
            if write {
                cpu.fast.write(addr, bytes)
            } else {
                cpu.fast.read(addr, bytes).map(|p| p.cast_mut())
            }
        })
    };
    result(cpu, value)
}

extern "C" fn depth(cpu: &mut Cpu) -> u32 {
    let value = word(cpu, cpu.gpr[1], false).map(|w| w.load(Acquire) & 0xffff);
    result(cpu, value)
}

#[inline]
fn interlock<const SIZE: usize>(cpu: &mut Cpu, op: Op) -> u32 {
    let Some(ptr) = cpu.fast.write(cpu.gpr[1], SIZE) else {
        return 1;
    };
    if !(ptr as usize).is_multiple_of(SIZE) {
        return 1;
    }
    cpu.gpr[0] = unsafe { interlocked::apply(op, SIZE, ptr, cpu.gpr[2], cpu.gpr[8]) };
    0
}

fn interlocked_handler<const SIZE: usize>(op: Op) -> Handler {
    macro_rules! bind {
        ($($kind:ident),+) => {
            match op {
                $(Op::$kind => {
                    extern "C" fn call<const N: usize>(cpu: &mut Cpu) -> u32 {
                        interlock::<N>(cpu, Op::$kind)
                    }
                    call::<SIZE>
                })+
            }
        };
    }
    bind!(
        Increment,
        Decrement,
        Exchange,
        CompareExchange,
        ExchangeAdd,
        Add,
        And,
        Or,
        Xor
    )
}

extern "C" fn cursor<const SET: bool>(cpu: &mut Cpu) -> u32 {
    use std::sync::atomic::Ordering::SeqCst;
    let Some(slot) = state(cpu).and_then(|s| s.cursor.as_ref()) else {
        return 1;
    };
    cpu.gpr[0] = if SET {
        slot.swap(cpu.gpr[1], SeqCst)
    } else {
        slot.load(SeqCst)
    };
    0
}

extern "C" fn pad<const EXTENDED: bool>(cpu: &mut Cpu) -> u32 {
    let Some(s) = state(cpu) else { return 1 };
    let packet = s.pad.read(cpu.gpr[1] as u32, EXTENDED, |sample| {
        super::graphics::pads(cpu, sample)
    });
    if cpu.gpr[2] == 0 {
        return 1;
    }
    match packet {
        None => return 1,
        Some(None) => cpu.gpr[0] = 1167,
        Some(Some(bytes)) => {
            let Some(out) = cpu.fast.write(cpu.gpr[2], bytes.len()) else {
                return 1;
            };
            unsafe { out.cast::<[u8; 16]>().write(bytes) };
            cpu.gpr[0] = 0;
        }
    }
    0
}

/// XInputGetBatteryInformation. A controller that reports its battery does
/// not come through the snapshot.
extern "C" fn battery(cpu: &mut Cpu) -> u32 {
    if cpu.gpr[8] == 0 || cpu.gpr[2] as u8 > 1 {
        return 1;
    }
    let sample = state(cpu)
        .and_then(|s| (s.pad).read(cpu.gpr[1] as u32, true, |f| super::graphics::pads(cpu, f)));
    result(cpu, sample.map(|s| if s.is_some() { 50 } else { 1167 }))
}

/// PeekMessage while there is nothing to find, whatever the program looks for.
extern "C" fn peek(cpu: &mut Cpu) -> u32 {
    let window = cpu.gpr[2];
    // Look at the windows first: one that goes also ends the quiet.
    let known =
        matches!(window, 0 | u64::MAX) || glance(cpu).is_some_and(|g| g.window(window).is_some());
    let options = (cpu.gpr[4].checked_add(40)).and_then(|p| cpu.fast.read(p, 8));
    let Some(options) = options else {
        return 1;
    };
    // The span was checked against the pinned guest mapping.
    let options = unsafe { options.cast::<u32>().read_unaligned() };
    // A thread that waits for its workers may ask only to serve what others
    // sent, thousands of times a frame, with messages of its own pending.
    let waits = crate::win::windows::only_sent(options);
    if !known
        || cpu.fast.write(cpu.gpr[1], 48).is_none()
        || !waits && !state(cpu).is_some_and(|s| s.quiet.holds())
    {
        return 1;
    }
    if waits {
        super::rest::rest();
    }
    cpu.gpr[0] = 0;
    0
}

pub(super) fn resolve(name: &str) -> Option<Handler> {
    use crate::win::xinput::Operation;
    match Operation::parse(name) {
        Some(Operation::Battery) if *super::options::POLL => return Some(battery),
        Some(Operation::State) => return Some(pad::<false>),
        Some(Operation::StateEx) => return Some(pad::<true>),
        _ => {}
    }
    let (dll, op) = name.split_once('!')?;
    if !*super::options::CV
        && matches!(
            op,
            "SleepConditionVariableCS"
                | "SleepConditionVariableSRW"
                | "WakeConditionVariable"
                | "WakeAllConditionVariable"
        )
    {
        return None;
    }
    if op == "RegOpenKeyExA"
        && *super::options::REGISTRY
        && (dll == "kernel32.dll" || matches!(api_set_host(dll), "advapi32.dll" | "kernelbase.dll"))
    {
        return Some(open_key);
    }
    match (api_set_host(dll), op) {
        ("kernel32.dll" | "kernelbase.dll" | "ntdll.dll", "RtlCaptureStackBackTrace") => {
            return (*super::options::BACKTRACE).then_some(backtrace);
        }
        ("user32.dll", "PeekMessageA" | "PeekMessageW") if *super::options::POLL => {
            return Some(peek);
        }
        ("user32.dll", "SetCursor") if *super::options::CURSOR => return Some(cursor::<true>),
        ("user32.dll", "GetCursor") if *super::options::CURSOR => return Some(cursor::<false>),
        ("winmm.dll", "timeGetTime") => return Some(tick::<false>),
        ("msvcp140.dll", "_Query_perf_frequency") => return Some(clock::<true, false, true>),
        ("msvcp140.dll", "_Query_perf_counter") => return Some(clock::<false, false, true>),
        ("ntdll.dll", "NtCurrentTeb") => return Some(identity::<2>),
        ("ntdll.dll", "RtlGetLastWin32Error") => return Some(error::<false>),
        ("ntdll.dll", "RtlSetLastWin32Error") => return Some(error::<true>),
        ("kernel32.dll" | "kernelbase.dll", _) => (),
        _ => return None,
    }
    let wide = !crate::wow::enabled();
    Some(match op {
        "InterlockedPushEntrySList" => pair::<0>,
        "InterlockedPopEntrySList" => pair::<1>,
        "InterlockedFlushSList" => pair::<2>,
        "InterlockedCompareExchange128" => pair::<3>,
        "QueryDepthSList" => depth,
        "GetThreadId" => handle_id::<true, false>,
        "GetProcessId" => handle_id::<false, true>,
        "GetProcessIdOfThread" => handle_id::<true, true>,
        "GetCurrentProcessorNumber" => processor::<false>,
        "GetCurrentProcessorNumberEx" => processor::<true>,
        "GetCurrentThreadId" => identity::<0>,
        "GetCurrentProcessId" => identity::<1>,
        "NtCurrentTeb" => identity::<2>,
        "GetCurrentThread" => identity::<3>,
        "GetCurrentProcess" => identity::<4>,
        "GetLastError" => error::<false>,
        "SetLastError" => error::<true>,
        "TlsGetValue" => slot::<false, false, true>,
        "TlsGetValue2" => slot::<false, false, false>,
        "TlsSetValue" => slot::<false, true, false>,
        "FlsGetValue" => slot::<true, false, true>,
        "FlsGetValue2" => slot::<true, false, false>,
        "FlsSetValue" => slot::<true, true, false>,
        "MultiByteToWideChar" if wide => widen,
        "InitializeCriticalSection" if wide => begin_section::<false>,
        "InitializeCriticalSectionAndSpinCount" | "InitializeCriticalSectionEx" if wide => {
            begin_section::<true>
        }
        "DeleteCriticalSection" if wide => end_section,
        "EnterCriticalSection" => lock::<true, false, false, false>,
        "TryEnterCriticalSection" => lock::<true, false, false, true>,
        "LeaveCriticalSection" => lock::<true, false, true, false>,
        "AcquireSRWLockExclusive" => lock::<false, false, false, false>,
        "AcquireSRWLockShared" => lock::<false, true, false, false>,
        "TryAcquireSRWLockExclusive" => lock::<false, false, false, true>,
        "TryAcquireSRWLockShared" => lock::<false, true, false, true>,
        "ReleaseSRWLockExclusive" => lock::<false, false, true, false>,
        "ReleaseSRWLockShared" => lock::<false, true, true, false>,
        "WaitOnAddress" if *super::options::ADDRESS => wait_address,
        "WakeByAddressSingle" => wake_address::<false>,
        "WakeByAddressAll" => wake_address::<true>,
        "SleepConditionVariableCS" => sleep_condition::<false>,
        "SleepConditionVariableSRW" => sleep_condition::<true>,
        "WakeConditionVariable" => wake::<false>,
        "WakeAllConditionVariable" => wake::<true>,
        "InitOnceBeginInitialize" => once::<false>,
        "InitOnceExecuteOnce" => once::<true>,
        "QueryPerformanceCounter" => clock::<false, false, false>,
        "QueryPerformanceFrequency" => clock::<true, false, false>,
        "GetSystemTimeAsFileTime" | "GetSystemTimePreciseAsFileTime" => clock::<false, true, false>,
        "GetTickCount64" => tick::<true>,
        "GetTickCount" => tick::<false>,
        _ => {
            let (op, size) = interlocked::parse(op)?;
            match size {
                1 => interlocked_handler::<1>(op),
                2 => interlocked_handler::<2>(op),
                4 => interlocked_handler::<4>(op),
                8 => interlocked_handler::<8>(op),
                _ => return None,
            }
        }
    })
}
