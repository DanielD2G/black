mod calls;
use std::time::{Duration, Instant};
mod world;

#[cfg(any(target_os = "android", black_mac_vulkan, test))]
mod cpu;
#[cfg(any(target_os = "android", black_mac_vulkan, test))]
pub(crate) mod frame;
#[cfg(any(target_os = "android", black_mac_vulkan, test))]
pub(crate) mod replay;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Switch {
    Slice,
    Pause,
    Yield,
    Wait,
    Exit,
}

#[derive(Default, PartialEq, Eq, Debug)]
struct Schedule {
    causes: [u64; 5],
    short: u64,
    slept: Duration,
    flushes: u64,
    full: u64,
    presents11: u64,
    publish11: Duration,
    presents: u64,
    publish: Duration,
}

const INTERVAL: u64 = 1 << 30;
const FIRST: u64 = INTERVAL / 4;
const SLOTS: usize = 65;

pub(crate) struct Load {
    pub(crate) calls: calls::Calls,
    pub(crate) world: world::Contention,
    pub(crate) started: Instant,
    /// Count every import and sample blocks. Both keep optimized code from
    /// embedding imports and cut its flights short, so frame reports alone
    /// must not turn them on.
    pub(crate) detail: bool,
    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    pub(crate) replay: Option<replay::Replay>,
    wall: Instant,
    cpu: Option<Duration>,
    host: [u64; 2],
    next: u64,
    previous: u64,
    window: u64,
    blocks: [u64; SLOTS],
    reads: u64,
    bytes: u64,
    switches: u64,
    schedule: Schedule,
    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    threads: Option<Box<cpu::Threads>>,
    /// Clock every dispatcher turn. Costs two system calls under the lock.
    pub(crate) turns: bool,
    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    pub(crate) frame12: frame::Frames<12>,
    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    pub(crate) frame11: frame::Frames<11>,
}

pub(crate) fn thread_cpu() -> Option<Duration> {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    (unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) } == 0)
        .then(|| Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32))
}

impl Load {
    pub(crate) fn new() -> Self {
        let started = Instant::now();
        let turns = std::env::var_os("BLACK_LOAD_THREADS").is_none_or(|v| v != "0");
        eprintln!(
            "compat load_processors logical={}",
            crate::win::logical_processors()
        );
        Self {
            calls: Default::default(),
            world: Default::default(),
            started,
            detail: cfg!(test) || std::env::var_os("BLACK_LOAD_DETAIL").is_some_and(|v| v == "1"),
            #[cfg(any(target_os = "android", black_mac_vulkan, test))]
            replay: None,
            wall: started,
            cpu: thread_cpu(),
            host: [0; 2],
            next: FIRST,
            previous: 0,
            window: 0,
            blocks: [0; SLOTS],
            reads: 0,
            bytes: 0,
            switches: 0,
            schedule: Schedule::default(),
            #[cfg(any(target_os = "android", black_mac_vulkan, test))]
            threads: turns.then(|| Box::new(cpu::Threads::new())),
            turns,
            #[cfg(any(target_os = "android", black_mac_vulkan, test))]
            frame12: frame::Frames::default(),
            #[cfg(any(target_os = "android", black_mac_vulkan, test))]
            frame11: frame::Frames::default(),
        }
    }

    pub(super) fn read(&mut self, n: usize) {
        self.reads(1, n);
    }

    pub(crate) fn reads(&mut self, count: usize, bytes: usize) {
        self.reads += count as u64;
        self.bytes += bytes as u64;
    }

    pub(crate) fn slept(&mut self, elapsed: Duration) {
        self.schedule.slept += elapsed;
    }

    pub(crate) fn flush(&mut self, full: bool) {
        self.schedule.flushes += 1;
        self.schedule.full += u64::from(full);
    }

    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    pub(super) fn present11(&mut self, frame: u64, elapsed: Duration) {
        self.schedule.presents11 += 1;
        self.schedule.publish11 += elapsed;
        if frame <= 16 || frame.is_power_of_two() {
            eprintln!(
                "compat frame11 count={frame} elapsed_us={} publish_us={}",
                self.started.elapsed().as_micros(),
                elapsed.as_micros()
            );
        }
    }

    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    pub(super) fn present12(&mut self, elapsed: Duration) {
        self.schedule.presents += 1;
        self.schedule.publish += elapsed;
    }

    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    pub(crate) fn worker_cpu(&mut self, tid: u32) {
        if let Some(threads) = self.threads.as_mut() {
            threads.charge(tid, thread_cpu());
        }
    }

    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    pub(crate) fn close_cpu(&mut self, api: u8, count: u64, tid: u32) {
        self.world.frame(api, count, tid);
        if let Some(threads) = self.threads.as_mut() {
            let time = if api == 11 {
                self.frame11.boundary_cpu()
            } else {
                self.frame12.boundary_cpu()
            };
            threads.close(api, count, tid, time);
        }
    }

    pub(crate) fn sample(&mut self, tid: u32, blocks: u64, cause: Option<Switch>, host: [u64; 2]) {
        #[cfg(any(target_os = "android", black_mac_vulkan, test))]
        self.worker_cpu(tid);
        // Slot zero aggregates guest threads beyond the fixed reporting range.
        let slot = if tid < SLOTS as u32 { tid as usize } else { 0 };
        let span = blocks.saturating_sub(self.previous);
        self.blocks[slot] += span;
        self.previous = blocks;
        if let Some(reason) = cause {
            self.switches += 1;
            self.schedule.causes[reason as usize] += 1;
            self.schedule.short += u64::from(span < 64);
        }
        if (cause.is_none() || blocks >= self.next) && blocks > self.window {
            self.report(blocks, host);
        }
    }

    #[cold]
    fn report(&mut self, blocks: u64, host: [u64; 2]) {
        let wall = Instant::now();
        let cpu = thread_cpu();
        let cpu_us = cpu
            .zip(self.cpu)
            .and_then(|(end, start)| end.checked_sub(start))
            .map_or(-1, |d| d.as_micros() as i128);
        let [returns, calls] = std::mem::replace(&mut self.host, host);
        let elapsed = wall - self.wall;
        self.wall = wall;
        self.cpu = cpu;
        let mut active: Vec<_> = self
            .blocks
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, n)| *n != 0)
            .collect();
        active.sort_unstable_by_key(|&(tid, n)| (std::cmp::Reverse(n), tid));
        let busy = active
            .iter()
            .take(4)
            .map(|(tid, n)| format!("{tid}={n}"))
            .collect::<Vec<_>>()
            .join(",");
        eprintln!(
            "compat load ms={} blocks={blocks} interval={} active={} top={busy} switches={} reads={} bytes={}",
            (wall - self.started).as_millis(),
            blocks - self.window,
            active.len(),
            self.switches,
            self.reads,
            self.bytes,
        );
        let schedule = std::mem::take(&mut self.schedule);
        eprintln!(
            "compat load_runtime blocks={blocks} wall_us={} cpu_us={cpu_us} sleep_us={} host={} imports={} flushes={} full={}",
            elapsed.as_micros(),
            schedule.slept.as_micros(),
            host[0] - returns,
            host[1] - calls,
            schedule.flushes,
            schedule.full,
        );
        let [slice, pause, yielding, wait, exit] = schedule.causes;
        eprintln!(
            "compat load_schedule blocks={blocks} dispatch={slice} pause={pause} yield={yielding} wait={wait} exit={exit} lt64={} present12={} publish_us={}",
            schedule.short,
            schedule.presents,
            schedule.publish.as_micros(),
        );
        if schedule.presents11 != 0 {
            eprintln!(
                "compat load_present11 blocks={blocks} present11={} publish11_us={}",
                schedule.presents11,
                schedule.publish11.as_micros()
            );
        }
        self.blocks.fill(0);
        self.window = blocks;
        self.next = (blocks / INTERVAL + 1).saturating_mul(INTERVAL);
        self.switches = 0;
        self.reads = 0;
        self.bytes = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_counters_follow_the_outgoing_thread_and_reset_only_at_reports() {
        let mut load = Load::new();
        load.sample(1, 70, Some(Switch::Slice), [5, 1]);
        load.read(1300);
        load.sample(2, 100, Some(Switch::Pause), [8, 2]);
        load.sample(66, 120, Some(Switch::Yield), [9, 3]);
        load.sample(1, 125, Some(Switch::Wait), [11, 5]);
        load.slept(Duration::from_millis(3));
        load.flush(true);
        load.flush(false);
        assert_eq!(load.schedule.slept, Duration::from_millis(3));
        assert_eq!((load.schedule.flushes, load.schedule.full), (2, 1));
        assert_eq!(load.host, [0; 2]);
        load.present11(1, Duration::from_micros(800));
        load.present11(2, Duration::from_micros(700));
        assert_eq!(load.schedule.presents11, 2);
        assert_eq!(load.schedule.publish11, Duration::from_micros(1500));
        load.present12(Duration::from_micros(400));
        load.present12(Duration::from_micros(600));
        assert_eq!(load.schedule.causes, [1, 1, 1, 1, 0]);
        assert_eq!(load.schedule.short, 3);
        assert_eq!(load.schedule.presents, 2);
        assert_eq!(load.schedule.publish, Duration::from_millis(1));
        assert_eq!(load.blocks[..3], [20, 75, 30]);
        assert_eq!((load.reads, load.bytes, load.switches), (1, 1300, 4));
        load.sample(2, FIRST, Some(Switch::Exit), [20, 6]);
        assert_eq!(load.host, [20, 6]);
        assert_eq!(load.blocks, [0; SLOTS]);
        assert_eq!((load.reads, load.bytes, load.switches), (0, 0, 0));
        assert_eq!(load.next, INTERVAL);
        assert_eq!(load.schedule, Schedule::default());
        load.sample(64, FIRST + 12, Some(Switch::Wait), [21, 6]);
        assert_eq!(load.blocks[64], 12);
        load.sample(2, FIRST + 35, None, [24, 7]);
        assert_eq!(load.host, [24, 7]);
        assert_eq!(load.window, FIRST + 35);
        assert_eq!(load.switches, 0);
    }
}
