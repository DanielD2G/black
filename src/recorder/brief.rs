//! Sub-threshold phases of the outer worker loop. Nested waits and API calls
//! belong to their enclosing phase. Report wall time separately per worker.
use super::{MIN_SPAN, emit_at, now};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

const QUANTUM: u64 = 950_000;
static ACTIVE: AtomicBool = AtomicBool::new(false);

pub(super) fn configure(on: bool) {
    ACTIVE.store(on, Relaxed);
}

#[inline]
pub(super) fn enabled() -> bool {
    ACTIVE.load(Relaxed)
}

// Order is part of the trace format. The eighth bucket is everything else
// inside a VM step. Do not add these costs to the step again.
pub(crate) enum Cost {
    Miss,
    Hit,
    Pending,
    Ready,
    Record,
    Publish,
    Install,
}

#[derive(Default)]
struct Step {
    costs: [u64; 7],
    calls: [u16; 7],
}

#[derive(Default)]
struct Counter {
    start: u64,
    ns: [u32; 6],
    count: [u16; 6],
    wait: u32,
    parts: [u32; 8],
    calls: [u16; 7],
}

thread_local! {
    static LOCAL: RefCell<Counter> = RefCell::default();
    static STEP: RefCell<Step> = RefCell::default();
}

pub(super) fn begin() {
    STEP.set(Step::default());
}

#[inline]
pub(crate) fn timer() -> Option<u64> {
    enabled().then(now)
}

#[inline]
pub(crate) fn record(start: Option<u64>, cost: Cost) {
    if let Some(start) = start {
        let elapsed = now().saturating_sub(start);
        STEP.with_borrow_mut(|step| {
            let i = cost as usize;
            step.costs[i] += elapsed;
            step.calls[i] = step.calls[i].saturating_add(1);
        });
    }
}

impl Counter {
    fn add(&mut self, start: u64, end: u64, kind: u64, poll: u64) {
        let ns = end.saturating_sub(start);
        if ns >= MIN_SPAN {
            return;
        }
        if self.start == 0 {
            self.start = start;
        }
        let i = match kind {
            61..=65 => (kind - 61) as usize,
            68 => 5,
            _ => unreachable!(),
        };
        self.ns[i] += ns as u32;
        self.count[i] = self.count[i].saturating_add(1);
        self.wait += poll.min(ns) as u32;
        if kind == 62 {
            STEP.with_borrow(|step| self.add_step(ns, step));
        }
    }

    fn add_step(&mut self, ns: u64, step: &Step) {
        let used: u64 = step.costs.iter().sum();
        if used > ns {
            // Inconsistent timing must never increase the measured duration.
            self.parts[7] += ns as u32;
            return;
        }
        for i in 0..7 {
            self.parts[i] += step.costs[i] as u32;
            self.calls[i] = self.calls[i].saturating_add(step.calls[i]);
        }
        self.parts[7] += (ns - used) as u32;
    }

    fn words(&self, guest: u64) -> [[u64; 5]; 3] {
        let pair = |v: &[u32], i: usize| u64::from(v[i]) | (u64::from(v[i + 1]) << 32);
        let pack = |s: &[u16]| {
            s.iter()
                .enumerate()
                .fold(0, |v, (i, &x)| v | (u64::from(x) << (16 * i)))
        };
        [
            [
                self.start,
                guest,
                pair(&self.ns, 0),
                pair(&self.ns, 2),
                pair(&self.ns, 4),
            ],
            [
                self.start,
                pack(&self.count[..4]),
                pack(&self.count[4..]) | (u64::from(self.wait) << 32),
                pack(&self.calls[..4]),
                pack(&self.calls[4..]),
            ],
            [
                self.start,
                pair(&self.parts, 0),
                pair(&self.parts, 2),
                pair(&self.parts, 4),
                pair(&self.parts, 6),
            ],
        ]
    }

    fn flush(&mut self, end: u64, guest: u64) {
        if self.start == 0 {
            return;
        }
        let [times, counts, parts] = self.words(guest);
        emit_at(end, 301, times);
        emit_at(end, 302, counts);
        if self.ns[1] != 0 {
            emit_at(end, 304, parts);
        }
        *self = Self::default();
    }
}

pub(super) fn account(start: u64, end: u64, kind: u64, guest: u64, poll: u64) {
    LOCAL.with_borrow_mut(|counter| {
        // Flush before a long phase so a sleep cannot stretch the bucket.
        if end.saturating_sub(start) >= MIN_SPAN {
            counter.flush(start, guest);
            return;
        }
        counter.add(start, end, kind, poll);
        if end.saturating_sub(counter.start) >= QUANTUM {
            counter.flush(end, guest);
        }
    });
}

pub(crate) fn finish(guest: u64) {
    if enabled() {
        LOCAL.with_borrow_mut(|counter| counter.flush(now(), guest));
    }
}

#[test]
fn only_completed_short_phases_count() {
    let mut s = Counter::default();
    s.add(5, 50_004, 61, 0);
    s.add(50_004, 100_004, 62, 0);
    s.add(100_005, 118_005, 63, 123);
    assert_eq!(
        s.words(1),
        [
            [5, 1, 49999, 18000, 0],
            [5, 1 + (1 << 32), 123 << 32, 0, 0],
            [5, 0, 0, 0, 0]
        ]
    );
}

#[test]
fn mutually_exclusive_parts() {
    let mut c = Counter::default();
    STEP.set(Step {
        costs: [11, 17, 0, 0, 20, 0, 1],
        calls: [2, 1, 0, 0, 1, 0, 1],
    });
    c.add(100, 223, 62, 0);
    assert_eq!(c.parts, [11, 17, 0, 0, 20, 0, 1, 74]);
    c.add(500, 150_000, 62, 0);
    assert_eq!(c.calls, [2, 1, 0, 0, 1, 0, 1]);
    c.add(150_000, 150_002, 62, 0);
    assert_eq!(c.parts[7], 76);
    begin();
    c.add(150_002, 150_054, 62, 0);
    assert_eq!(c.parts[7], 128);
    assert_eq!(c.ns[1], c.parts.iter().sum::<u32>());
}
