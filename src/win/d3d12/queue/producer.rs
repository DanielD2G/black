//! BLACK_TIMELINE12=producer:N traces stretches of at least N µs on black-gpu
//! and all stretches with major faults. Numeric modes still go to timeline.rs.
//! The clock is the one used by gpu_batch, including across threads. A record is
//! phase=start_ns,duration_ns,cpu_us,major,voluntary,involuntary[,ready_ns].
//! A recording can append the longest step as name,index,from_ns,to_ns after ready_ns.
//! CPU and fault counts belong to the whole stretch, even if only part of it
//! falls in a GPU gap. A missing counter is -1.
use crate::recorder::delivery::{self, Mark};
use std::cell::Cell;
use std::fmt::Write as _;
use std::io::Write as _;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

fn now() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

fn tid() -> u64 {
    #[cfg(target_vendor = "apple")]
    {
        let mut id = 0;
        unsafe { libc::pthread_threadid_np(0, &mut id) };
        id
    }
    #[cfg(not(target_vendor = "apple"))]
    unsafe {
        libc::gettid() as u64
    }
}

/// Only arm while the queue actually lacks work. All accesses are under the
/// device slot. Keep the first notification, even when several callers get the
/// device before the queue reacquires it.
#[derive(Default)]
pub(super) struct Wake(AtomicU64);

const ARMED: u64 = u64::MAX;

impl Wake {
    pub(super) fn armed(&self) -> bool {
        self.0.load(Relaxed) == ARMED
    }
    pub(super) fn ready(&self) {
        if self.0.load(Relaxed) == ARMED {
            let at = now();
            self.0.store(at, Relaxed);
            delivery::event(Mark::Ready, at, 0, 0);
        }
    }
}

#[derive(Clone, Copy)]
struct Stamp {
    at: u64,
    counts: [i64; 4],
}

impl Stamp {
    fn read() -> Self {
        // libc does not export RUSAGE_THREAD on Android. Linux resource.h
        // defines it as 1. A single call gives both CPU clocks and faults.
        #[cfg(target_os = "android")]
        {
            const RUSAGE_THREAD: libc::c_int = 1;
            let mut usage = std::mem::MaybeUninit::zeroed();
            if unsafe { libc::getrusage(RUSAGE_THREAD, usage.as_mut_ptr()) } == 0 {
                let u = unsafe { usage.assume_init() };
                let us = |v: libc::timeval| v.tv_sec * 1_000_000 + v.tv_usec;
                return Self {
                    at: now(),
                    counts: [
                        us(u.ru_utime) + us(u.ru_stime),
                        u.ru_majflt,
                        u.ru_nvcsw,
                        u.ru_nivcsw,
                    ],
                };
            }
        }
        let cpu = crate::win::load::thread_cpu().map_or(-1, |t| t.as_micros() as i64);
        Self {
            at: now(),
            counts: [cpu, -1, -1, -1],
        }
    }

    fn since(self, before: Self) -> [i64; 4] {
        std::array::from_fn(|i| {
            let (a, b) = (before.counts[i], self.counts[i]);
            if a >= 0 && a <= b { b - a } else { -1 }
        })
    }
}

// Only the queue thread measures commands. Save the longest step inside
// each recording span, without allocating or logging in the command loop.
#[derive(Clone, Copy)]
struct Command {
    name: &'static str,
    index: u64,
    start: u64,
    end: u64,
}

thread_local! {
    // Android's expansion triggers the lint even for these const initializers.
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static CURRENT: Cell<Option<Command>> = const { Cell::new(None) };
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static LONGEST: Cell<Option<Command>> = const { Cell::new(None) };
}

pub(in crate::win::d3d12) fn commands() -> crate::timeline::Steps {
    if ACTIVE.get() {
        crate::timeline::Steps::watch(|name, index| command(name, index, now()))
    } else {
        crate::timeline::Steps::new()
    }
}

fn command(name: &'static str, index: u64, at: u64) {
    let next = (!name.is_empty()).then_some(Command {
        name,
        index,
        start: at,
        end: at,
    });
    if let Some(mut last) = CURRENT.replace(next) {
        last.end = at;
        let duration = at - last.start;
        if duration >= 100_000 && LONGEST.get().is_none_or(|c| duration > c.end - c.start) {
            LONGEST.set(Some(last));
        }
    }
}

struct Span {
    phase: &'static str,
    start: u64,
    duration: u64,
    counts: [i64; 4],
    ready: u64,
    command: Option<Command>,
}

struct Log {
    minimum: u64,
    tid: u64,
    last: Stamp,
    spans: Vec<Span>,
    dropped: usize,
    line: String,
}

const GROUP: usize = 32;
const LIMIT: usize = 512;

impl Log {
    #[cold]
    fn close(&mut self, phase: &'static str, end: Stamp, ready: u64) {
        let start = std::mem::replace(&mut self.last, end);
        let command = LONGEST.take();
        let duration = end.at.saturating_sub(start.at);
        let counts = end.since(start);
        if duration < self.minimum && counts[1] <= 0 {
            return;
        }
        if self.spans.len() == LIMIT {
            self.dropped += 1;
            return;
        }
        self.spans.push(Span {
            phase,
            start: start.at,
            duration,
            counts,
            ready,
            command,
        });
    }

    fn write(&mut self) {
        for chunk in self.spans.chunks(GROUP) {
            self.line.clear();
            let lost = std::mem::take(&mut self.dropped);
            let _ = write!(self.line, "compat producer12 tid={} lost={lost}", self.tid);
            for s in chunk {
                let [cpu, major, voluntary, involuntary] = s.counts;
                let _ = write!(
                    self.line,
                    " {}={},{},{cpu},{major},{voluntary},{involuntary}",
                    s.phase, s.start, s.duration
                );
                if s.ready != 0 || s.command.is_some() {
                    let _ = write!(self.line, ",{}", s.ready);
                }
                if let Some(cmd) = s.command {
                    let _ = write!(
                        self.line,
                        ",{},{},{},{}",
                        cmd.name, cmd.index, cmd.start, cmd.end
                    );
                }
            }
            self.line.push('\n');
            let _ = std::io::stderr().write_all(self.line.as_bytes());
        }
        self.spans.clear();
    }
}

/// Local to the queue thread. No clock reads, buffers or formatting by default.
#[derive(Default)]
pub(super) struct Trace {
    log: Option<Box<Log>>,
    waiting: Option<&'static str>,
}

impl Trace {
    pub(super) fn new() -> Self {
        Self::with_mode(&std::env::var("BLACK_TIMELINE12").unwrap_or_default())
    }

    fn with_mode(mode: &str) -> Self {
        let us = mode
            .strip_prefix("producer:")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        Self {
            log: (us != 0).then(|| {
                ACTIVE.set(true);
                let tid = tid();
                Box::new(Log {
                    minimum: us.saturating_mul(1000),
                    tid,
                    spans: Vec::with_capacity(LIMIT),
                    line: String::with_capacity(4096),
                    dropped: 0,
                    last: Stamp::read(),
                })
            }),
            waiting: None,
        }
    }

    #[inline]
    pub(super) fn end(&mut self, phase: &'static str) {
        if let Some(log) = &mut self.log {
            log.close(phase, Stamp::read(), 0);
        }
    }

    /// Called by the condition variable predicate on each sleep. The device
    /// may have left again by the time the queue wakes up.
    pub(super) fn park(&mut self, wake: &Wake, owner: Option<&super::Owned>) {
        if self.log.is_none() && !delivery::enabled() {
            return;
        }
        self.woke(wake);
        self.waiting = Some(match owner {
            None => "away",
            Some(o) if o.gpu.open => "open",
            Some(_) => "empty",
        });
        wake.0.store(ARMED, Relaxed);
    }

    pub(super) fn woke(&mut self, wake: &Wake) {
        let Some(phase) = self.waiting.take() else {
            return;
        };
        let ready = wake.0.swap(0, Relaxed);
        let end = self.log.as_ref().map(|_| Stamp::read());
        if ready != ARMED && ready != 0 && delivery::enabled() {
            let state = match phase {
                "empty" => 1,
                "open" => 2,
                "away" => 3,
                _ => 0,
            };
            delivery::event(Mark::Wake, ready, end.map_or_else(now, |s| s.at), state);
        }
        if let (Some(log), Some(end)) = (&mut self.log, end) {
            log.close(phase, end, if ready == ARMED { 0 } else { ready });
        }
    }

    /// Only between turns, outside both the gate and the device mutex.
    pub(super) fn flush(&mut self) {
        if let Some(log) = &mut self.log
            && log.spans.len() >= GROUP
        {
            log.write();
            log.close("log", Stamp::read(), 0);
        }
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        if let Some(log) = &mut self.log {
            ACTIVE.set(false);
            log.write();
        }
    }
}

struct Owner {
    tid: u64,
    name: String,
    start: Stamp,
    busy: bool,
}

#[derive(Default)]
pub(super) struct Holder(std::sync::Mutex<Option<Owner>>);

pub(in crate::win::d3d12) fn owners() -> bool {
    static ACTIVE: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var("BLACK_ASKS12").as_deref() == Ok("owner"));
    *ACTIVE
}

pub(super) struct Held(Owner, Stamp, u64, bool);
impl Held {
    pub(super) fn emit(self) {
        let Held(o, end, tid, ready) = self;
        let [cpu, major, vol, inv] = if o.tid == tid {
            end.since(o.start)
        } else {
            [-1; 4]
        };
        let s = format!(
            "compat owner12 tid={} end_tid={} from_ns={} to_ns={} cpu_us={} major={} vol={} inv={} busy={} ready={} op={}\n",
            o.tid, tid, o.start.at, end.at, cpu, major, vol, inv, o.busy as u8, ready as u8, o.name
        );
        let _ = std::io::stderr().write_all(s.as_bytes());
    }
}

// The dispatcher can keep a device between calls, even across workers. Never
// subtract CPU counters from two different threads. Hand back before logging.
impl Holder {
    pub(super) fn change(&self, next: Option<&str>, gpu: &super::Graphics) -> Option<Held> {
        if !owners() {
            return None;
        }
        let mut holder = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if next == Some("retained") && holder.as_ref().is_none_or(|o| o.name == "retained") {
            return None;
        }
        let now = Stamp::read();
        let tid = tid();
        let prev = holder.take();
        *holder = next.map(|name| Owner {
            tid,
            name: name.to_owned(),
            start: now,
            busy: gpu.queue.busy(),
        });
        prev.filter(|o| now.at.saturating_sub(o.start.at) >= 100_000)
            .map(|o| Held(o, now, tid, gpu.queue.ready(gpu.open)))
    }
}

impl super::Device {
    pub(in crate::win::d3d12) fn operation(&self, name: &str, gpu: &super::Graphics) {
        if self.queued()
            && let Some(span) = self.holder.change(Some(name), gpu)
        {
            span.emit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_producer_mode_arms_the_trace() {
        for mode in ["", "0", "1", "20", "producer", "producer:0", "producer:-1"] {
            assert!(Trace::with_mode(mode).log.is_none());
        }
        let trace = Trace::with_mode("producer:50");
        assert_eq!(trace.log.as_ref().unwrap().minimum, 50_000);
    }

    #[test]
    fn a_short_fault_is_kept_without_charging_the_preceding_work() {
        let mut trace = Trace::with_mode("producer:50");
        let log = trace.log.as_mut().unwrap();
        let stamp = |at, counts| Stamp { at, counts };
        log.last = stamp(10_000, [2, 0, 1, 6]);
        log.close("lock", stamp(28_000, [9, 0, 3, 7]), 0);
        log.close("draft", stamp(40_000, [11, 2, 4, 7]), 0);
        log.close("gate", stamp(90_000, [12, -1, -1, -1]), 0);
        assert_eq!(log.spans.len(), 2);
        let span = &log.spans[0];
        assert_eq!(
            (span.phase, span.start, span.duration),
            ("draft", 28_000, 12_000)
        );
        assert_eq!(span.counts, [2, 2, 1, 0]);
        assert_eq!(log.spans[1].counts, [1, -1, -1, -1]);
        log.spans.clear();
    }

    #[test]
    fn longest_command_is_local_to_its_recording_and_the_last_one_counts() {
        let mut trace = Trace::with_mode("producer:1");
        let log = trace.log.as_mut().unwrap();
        let t = log.last.at;
        command("step-draw", 4, t);
        command("step-barrier", 5, t + 110_000);
        command("step-clear", 6, t + 310_000);
        command("", 0, t + 330_000);
        log.close(
            "record",
            Stamp {
                at: t + 340_000,
                ..log.last
            },
            0,
        );
        let c = log.spans[0].command.unwrap();
        assert_eq!(
            (c.name, c.index, c.end - c.start),
            ("step-barrier", 5, 200_000)
        );
        {
            let _steps = commands();
            command("step-upload", 0, now().saturating_sub(1_000_000));
        }
        assert_eq!(LONGEST.take().unwrap().name, "step-upload");
        log.spans.clear();
        drop(trace);
        assert!(!ACTIVE.get());
    }

    #[test]
    fn first_notice_is_kept_only_for_its_own_wait() {
        let wake = Wake::default();
        let mut trace = Trace::with_mode("producer:1");
        trace.log.as_mut().unwrap().minimum = 0;
        wake.ready();
        assert_eq!(wake.0.load(Relaxed), 0);
        trace.park(&wake, None);
        wake.ready();
        let first = wake.0.load(Relaxed);
        assert!(first > 0 && first < ARMED);
        wake.ready();
        // The predicate sends the queue back to sleep without work.
        trace.park(&wake, None);
        trace.woke(&wake);
        trace.woke(&wake);
        let log = trace.log.as_mut().unwrap();
        assert_eq!(log.spans.len(), 2);
        assert_eq!(log.spans[0].ready, first);
        assert_eq!(log.spans[1].ready, 0);
        assert_eq!(wake.0.load(Relaxed), 0);
        log.spans.clear();
    }
}
