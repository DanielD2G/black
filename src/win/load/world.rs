mod window;
use crate::hash::Numbers;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct Contention {
    pub(crate) window: window::Window,
    start: Option<Instant>,
    held: Duration,
    waited: Duration,
    acquisitions: u64,
    pub(crate) section_runs: u64,
    pub(crate) section_updates: u64,
    reported: u64,
    imports: Numbers<u64, Entry>,
    active: Option<(u64, Instant)>,
    owner: Option<u64>,
    threads: Numbers<u32, u64>,
    origin: &'static str,
    turns: Numbers<&'static str, Turn>,
    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    frames: Numbers<(u8, u32), (u64, u64)>,
    batches: Numbers<u8, (u64, u64, usize)>,
}

#[derive(Default)]
struct Turn {
    count: u64,
    held: Duration,
    longest: Duration,
}

#[derive(Default)]
struct Entry {
    name: Rc<str>,
    calls: u64,
    acquired: u64,
    held: Duration,
}

/// `BLACK_WORLD_REPORT=SECONDS`: report this often, not only at the end.
static PERIOD: std::sync::LazyLock<Option<Duration>> = std::sync::LazyLock::new(|| {
    let seconds = std::env::var("BLACK_WORLD_REPORT").ok()?.parse().ok()?;
    (seconds != 0).then(|| Duration::from_secs(seconds))
});

impl Contention {
    pub(crate) fn acquire(
        &mut self,
        tid: u32,
        requested: Instant,
        origin: &'static str,
    ) -> Instant {
        let at = Instant::now();
        self.start.get_or_insert(at);
        self.acquisitions += 1;
        self.origin = origin;
        *self.threads.entry(tid).or_default() += 1;
        self.waited += at - requested;
        self.window.begin(tid, origin, at - requested);
        at
    }

    pub(crate) fn release(&mut self, at: Instant) {
        let now = Instant::now();
        self.close(now);
        self.held += now - at;
        self.window.end(self.owner, now - at);
        self.sample_startup(now);
        // Count the first import in this turn exactly once. An import
        // after a callback may already own the lock. A host completion,
        // conversely, has to acquire it again to publish its result.
        let origin = if let Some(ip) = self.owner.take() {
            self.imports.get_mut(&ip).unwrap().acquired += 1;
            "import"
        } else {
            self.origin
        };
        let turn = self.turns.entry(origin).or_default();
        turn.count += 1;
        turn.held += now - at;
        turn.longest = turn.longest.max(now - at);
        if PERIOD.is_some_and(|period| self.start.is_some_and(|start| now - start >= period)) {
            self.report();
        }
    }

    pub(crate) fn import(&mut self, ip: u64, name: &Rc<str>) {
        self.imports
            .entry(ip)
            .or_insert_with(|| Entry {
                name: name.clone(),
                ..Default::default()
            })
            .calls += 1;
        self.enter(ip);
    }

    fn enter(&mut self, ip: u64) {
        let now = Instant::now();
        self.close(now);
        self.owner.get_or_insert(ip);
        self.active = Some((ip, now));
    }

    pub(crate) fn resume(&mut self, ip: u64) {
        if self.imports.contains_key(&ip) {
            self.enter(ip);
        }
    }

    pub(crate) fn end_import(&mut self) {
        if self.active.is_some() {
            self.close(Instant::now());
        }
    }

    fn close(&mut self, now: Instant) {
        if let Some((ip, at)) = self.active.take() {
            self.imports.get_mut(&ip).unwrap().held += now - at;
        }
    }

    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    pub(super) fn frame(&mut self, api: u8, count: u64, tid: u32) {
        let Some(&current) = self.threads.get(&tid) else {
            return;
        };
        if let Some((last, previous)) = self.frames.insert((api, tid), (count, current))
            && count > last
        {
            eprintln!(
                "compat world_frames api={api} tid={tid} frames={} acquisitions={} per_frame={:.3}",
                count - last,
                current - previous,
                (current - previous) as f64 / (count - last) as f64
            );
        }
    }

    // A device is checked out for at most one native invocation. Consecutive
    // Presents in its receipt therefore have no dispatcher turn between them.
    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    pub(crate) fn present_batch(&mut self, api: u8, n: usize) {
        if n != 0 {
            let (batches, frames, longest) = self.batches.entry(api).or_default();
            *batches += 1;
            *frames += n as u64;
            *longest = (*longest).max(n);
        }
    }

    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    pub(crate) fn replay_acquisitions(&self) -> u64 {
        self.reported + self.acquisitions
    }

    pub(crate) fn report(&mut self) {
        let Some(start) = self.start else { return };
        let wall = start.elapsed();
        let pct = self.held.as_secs_f64() * 100.0 / wall.as_secs_f64().max(1e-9);
        let attributed = self.imports.values().map(|e| e.acquired).sum::<u64>();
        eprintln!(
            "compat world wall_us={} held_us={} held_pct={pct:.3} acquisitions={} wait_us={} non_import={}",
            wall.as_micros(),
            self.held.as_micros(),
            self.acquisitions,
            self.waited.as_micros(),
            self.acquisitions - attributed
        );
        for (api, (batches, frames, longest)) in &self.batches {
            eprintln!(
                "compat world_present api={api} batches={batches} frames={frames} longest={longest}"
            );
        }
        if self.section_runs != 0 {
            eprintln!(
                "compat world_sections runs={} updates={}",
                self.section_runs, self.section_updates
            );
        }
        for (origin, turn) in &self.turns {
            eprintln!(
                "compat world_turn origin={origin} acquisitions={} held_us={} longest_us={}",
                turn.count,
                turn.held.as_micros(),
                turn.longest.as_micros()
            );
        }
        let mut totals = HashMap::<Rc<str>, (u64, Duration, u64)>::new();
        for (_, entry) in self.imports.drain() {
            let row = totals.entry(entry.name).or_default();
            row.0 += entry.calls;
            row.1 += entry.held;
            row.2 += entry.acquired;
        }
        let mut rows = totals.into_iter().collect::<Vec<_>>();
        rows.sort_unstable_by(|a, b| b.1.1.cmp(&a.1.1).then(a.0.cmp(&b.0)));
        for (name, (calls, held, acquired)) in rows {
            eprintln!(
                "compat world_import calls={calls} held_us={} acquisitions={acquired} name={name}",
                held.as_micros()
            );
        }
        *self = Self {
            reported: self.reported + self.acquisitions,
            ..Self::default()
        };
    }
}

#[test]
fn time_outside_the_lock_is_never_charged_to_an_import() {
    let mut stats = Contention::default();
    let name = Rc::from("kernel32.dll!ReadFile");
    let at = stats.acquire(2, Instant::now(), "jit");
    stats.import(1, &name);
    stats.release(at);
    assert!(stats.active.is_none());
    let first = stats.held;
    let at = stats.acquire(2, Instant::now(), "host");
    stats.resume(1);
    stats.end_import();
    stats.import(2, &Rc::from("kernel32.dll!CloseHandle"));
    stats.release(at);
    assert_eq!(stats.acquisitions, 2);
    assert_eq!(stats.turns["import"].count, 2);
    assert_eq!(stats.turns["import"].held, stats.held);
    assert_eq!(stats.imports[&1].calls, 1);
    assert_eq!(stats.imports[&1].acquired, 2);
    assert_eq!(stats.imports[&2].acquired, 0);
    assert!(stats.held >= first && stats.imports[&1].held <= stats.held);
    stats.report();
    assert_eq!(stats.replay_acquisitions(), 2);
    let at = stats.acquire(2, Instant::now(), "host");
    stats.release(at);
    assert_eq!(stats.replay_acquisitions(), 3);
}

#[test]
fn presents_in_one_invocation_do_not_hide_other_dispatcher_turns() {
    let mut stats = Contention::default();
    let at = stats.acquire(4, Instant::now(), "jit");
    stats.present_batch(11, 7);
    stats.present_batch(12, 0);
    stats.release(at);
    let at = stats.acquire(4, Instant::now(), "jit");
    stats.present_batch(11, 23);
    stats.release(at);
    assert_eq!(stats.batches[&11], (2, 30, 23));
    assert_eq!(stats.batches.len(), 1);
    assert_eq!(stats.acquisitions, 2);
}
