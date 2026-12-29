//! Who submits, signals, sleeps, wakes and presents, with BLACK_TIMELINE12=1.
//! It keeps a few frames now and then and prints them, so it costs little in
//! between. A larger number keeps every frame, and prints the ones that took
//! that many milliseconds with the one before.
use std::{
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    time::Instant,
};

const FRAMES: u64 = 4;
const EVERY: u64 = 240;

struct Entry {
    at: u64,
    thread: String,
    what: &'static str,
    id: u64,
    value: u64,
}

struct Line {
    start: Instant,
    /// Prints the frames that took this many microseconds.
    long: Option<u64>,
    /// When the last two frames were shown.
    last: Mutex<[u64; 2]>,
    entries: Mutex<Vec<Entry>>,
}

static LINE: LazyLock<Option<Line>> = LazyLock::new(|| {
    let value: u64 = std::env::var("BLACK_TIMELINE12").ok()?.parse().ok()?;
    if value != 0 {
        // The device's own times count from the same point, see BLACK_GPU_SPANS.
        let mut now = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
        eprintln!(
            "compat tl12 start_us={}",
            now.tv_sec as u64 * 1_000_000 + now.tv_nsec as u64 / 1000
        );
    }
    (value != 0).then(|| Line {
        start: Instant::now(),
        long: (value > 1).then_some(value * 1000),
        last: Mutex::default(),
        entries: Mutex::default(),
    })
});
static KEEPING: AtomicBool = AtomicBool::new(false);
static SHOWN: AtomicU64 = AtomicU64::new(0);

/// Whether notes are kept now, for those that cost something to make.
pub(crate) fn on() -> bool {
    KEEPING.load(Relaxed)
}

/// Names the steps of some work that took long.
pub(crate) struct Steps(Option<Step>);

enum Step {
    Timed(Instant, &'static str, u64),
    Watch(fn(&'static str, u64)),
}

impl Steps {
    pub(crate) fn new() -> Self {
        Self(None)
    }

    /// An alternate consumer for the same command boundaries. The disabled
    /// path still only checks the optional state and the frame switch.
    pub(crate) fn watch(f: fn(&'static str, u64)) -> Self {
        Self(Some(Step::Watch(f)))
    }

    /// Ends the last step and starts another one.
    #[inline]
    pub(crate) fn next(&mut self, what: &'static str, id: u64) {
        if self.0.is_some() || KEEPING.load(Relaxed) {
            self.turn(what, id);
        }
    }

    #[cold]
    fn turn(&mut self, what: &'static str, id: u64) {
        if let Some(Step::Watch(f)) = self.0 {
            f(what, id);
            return;
        }
        if let Some(Step::Timed(start, last, id)) = self.0.take() {
            let us = start.elapsed().as_micros() as u64;
            if us >= 150 && !last.is_empty() {
                note(last, id, us);
            }
        }
        if KEEPING.load(Relaxed) && !what.is_empty() {
            self.0 = Some(Step::Timed(Instant::now(), what, id));
        }
    }
}

impl Drop for Steps {
    fn drop(&mut self) {
        if let Some(Step::Watch(f)) = self.0 {
            f("", 0);
        }
    }
}

/// Notes that a call of this name took the device away from the queue.
#[inline]
pub(crate) fn taken(name: &str, object: u64) {
    if KEEPING.load(Relaxed) {
        static NAMES: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
        let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
        let at = names.iter().position(|n| *n == name).unwrap_or_else(|| {
            names.push(Box::leak(name.into()));
            names.len() - 1
        });
        keep(names[at], object, 0);
    }
}

/// Notes a call of the dispatcher that took long.
pub(crate) struct Call<'a>(Option<(Instant, &'a str)>);

impl<'a> Call<'a> {
    pub(crate) fn new(name: &'a str) -> Self {
        Self(KEEPING.load(Relaxed).then(|| (Instant::now(), name)))
    }
}

impl Drop for Call<'_> {
    fn drop(&mut self) {
        if let Some((start, name)) = self.0 {
            let us = start.elapsed().as_micros() as u64;
            if us >= 500 {
                taken(name, us);
            }
        }
    }
}

/// Notes an event of the calling thread.
#[inline]
pub(crate) fn note(what: &'static str, id: u64, value: u64) {
    if KEEPING.load(Relaxed) {
        keep(what, id, value);
    }
}

#[cold]
fn keep(what: &'static str, id: u64, value: u64) {
    let Some(line) = &*LINE else { return };
    let thread = std::thread::current().name().unwrap_or("main").to_owned();
    let mut entries = line.entries.lock().unwrap_or_else(PoisonError::into_inner);
    let at = line.start.elapsed().as_micros() as u64;
    entries.push(Entry {
        at,
        thread,
        what,
        id,
        value,
    });
}

/// A frame reached the screen.
pub(crate) fn shown() {
    let Some(line) = &*LINE else { return };
    note("shown", 0, 0);
    let frame = SHOWN.fetch_add(1, Relaxed) + 1;
    if let Some(long) = line.long {
        KEEPING.store(true, Relaxed);
        let now = line.start.elapsed().as_micros() as u64;
        let mut last = line.last.lock().unwrap_or_else(PoisonError::into_inner);
        let [before, previous] = *last;
        *last = [previous, now];
        drop(last);
        let mut entries = line.entries.lock().unwrap_or_else(PoisonError::into_inner);
        if now - previous < long || previous == 0 {
            entries.retain(|e| e.at >= previous);
            return;
        }
        let mut kept = std::mem::take(&mut *entries);
        drop(entries);
        kept.retain(|e| e.at >= before);
        print(frame, kept);
        return;
    }
    KEEPING.store(frame % EVERY < FRAMES, Relaxed);
    if frame % EVERY == FRAMES {
        let mut entries = line.entries.lock().unwrap_or_else(PoisonError::into_inner);
        let kept = std::mem::take(&mut *entries);
        drop(entries);
        print(frame, kept);
    }
}

fn print(frame: u64, kept: Vec<Entry>) {
    std::thread::spawn(move || {
        let mut out = String::new();
        for e in kept {
            use std::fmt::Write;
            let _ = writeln!(
                out,
                "compat tl12 frame={frame} us={} {} {} {:x} {}",
                e.at, e.thread, e.what, e.id, e.value
            );
        }
        eprint!("{out}");
    });
}
