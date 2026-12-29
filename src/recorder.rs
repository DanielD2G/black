//! Process-wide flight recorder. Producers only reserve a sequence number and
//! publish eight words. The single consumer owns the file and history window.
use std::collections::VecDeque;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};
use std::sync::{Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[cfg(any(target_os = "android", black_mac_vulkan, test))]
pub(crate) mod delivery;

pub(crate) mod brief;

type Row = [u64; 8];
const CLOSED: u64 = 1 << 63;
const CAPACITY: usize = 1 << 16;
const HISTORY: usize = 1 << 18;
const BEFORE: u64 = 2_000_000_000;
const AFTER: u64 = 500_000_000;
static QUEUE: OnceLock<Ring> = OnceLock::new();
static ACTIVE: AtomicBool = AtomicBool::new(false);
static WRITER: Mutex<Option<JoinHandle<io::Result<()>>>> = Mutex::new(None);

struct Ring {
    slots: Box<[[AtomicU64; 8]]>,
    head: AtomicU64,
    tail: AtomicU64,
    dropped: AtomicU64,
}

impl Ring {
    fn new(n: usize) -> Self {
        assert!(n.is_power_of_two());
        // Fault in anonymous pages before guest execution. The previous lab
        // recorder could block guest producers on file-backed first writes.
        let slots: Box<[[AtomicU64; 8]]> = (0..n).map(|_| Default::default()).collect();
        for slot in &slots {
            slot[7].store(u64::MAX, Relaxed);
        }
        Self {
            slots,
            head: 0.into(),
            tail: 0.into(),
            dropped: 0.into(),
        }
    }

    fn push(&self, words: [u64; 7]) -> u64 {
        let mut head = self.head.load(Relaxed);
        loop {
            if head & CLOSED != 0 {
                return 0;
            }
            if head >= self.tail.load(Acquire) + self.slots.len() as u64 {
                self.dropped.fetch_add(1, Relaxed);
                return 0;
            }
            match self
                .head
                .compare_exchange_weak(head, head + 1, Relaxed, Relaxed)
            {
                Ok(_) => break,
                Err(next) => head = next,
            }
        }
        // tail is released only after copying the previous lap. The sequence
        // word publishes this lap even if a slower producer reserved first.
        let slot = &self.slots[head as usize & (self.slots.len() - 1)];
        for (dst, v) in slot.iter().zip(words) {
            dst.store(v, Relaxed);
        }
        slot[7].store(head + 1, Release);
        head + 1
    }

    fn pop(&self) -> Option<Row> {
        let tail = self.tail.load(Relaxed);
        let slot = &self.slots[tail as usize & (self.slots.len() - 1)];
        if slot[7].load(Acquire) != tail + 1 {
            return None;
        }
        let row = std::array::from_fn(|i| slot[i].load(Relaxed));
        self.tail.store(tail + 1, Release);
        Some(row)
    }
}

#[inline]
pub(crate) fn enabled() -> bool {
    ACTIVE.load(Relaxed)
}

pub(crate) fn now() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

#[inline]
pub(crate) fn emit(kind: u64, call: u64, item: u64, a: u64, b: u64, c: u64) -> u64 {
    if !enabled() {
        return 0;
    }
    emit_at(now(), kind, [call, item, a, b, c])
}

fn emit_at(stamp: u64, kind: u64, fields: [u64; 5]) -> u64 {
    let [call, item, a, b, c] = fields;
    thread_local! { static TID: u64 = u64::from(crate::perf::thread_id()) << 16; }
    let tag = TID.with(|id| *id | kind);
    QUEUE.get().unwrap().push([stamp, tag, call, item, a, b, c])
}

#[unsafe(no_mangle)]
pub extern "C" fn black_profiler_event(kind: u64, call: u64, item: u64, a: u64, b: u64, c: u64) {
    emit(kind, call, item, a, b, c);
}

// PeekMessage can run repeatedly inside one translation. Reuse the two
// timer reads around WFE and write only the delta on the containing event.
// Sequence 63 used to have zeroes in all three of its label words.
thread_local! {
    static POLLING: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };
}

#[inline]
pub(crate) fn poll_wait(ns: u64) {
    if enabled() {
        add_poll_wait(ns);
    }
}

fn add_poll_wait(ns: u64) {
    let (elapsed, count) = POLLING.get();
    POLLING.set((elapsed.wrapping_add(ns), count.wrapping_add(1)));
}

pub(crate) struct Translation {
    start: u64,
    guest: u64,
    polls: (u64, u64),
}

#[inline]
pub(crate) fn translation(guest: u64) -> Option<Translation> {
    enabled().then(|| Translation {
        start: now(),
        guest,
        polls: POLLING.get(),
    })
}

impl Translation {
    fn fields(&self) -> [u64; 5] {
        let (elapsed, count) = POLLING.get();
        [
            elapsed.wrapping_sub(self.polls.0),
            count.wrapping_sub(self.polls.1),
            self.start,
            self.guest,
            1, // distinguish a measured zero from a capture without counters
        ]
    }
}

impl Drop for Translation {
    fn drop(&mut self) {
        let end = now();
        if brief::enabled() {
            brief::account(
                self.start,
                end,
                63,
                self.guest,
                POLLING.get().0.wrapping_sub(self.polls.0),
            );
        }
        if end.saturating_sub(self.start) >= MIN_SPAN {
            emit_at(end, 63, self.fields());
        }
    }
}

const MIN_SPAN: u64 = 50_000;

pub(crate) struct Span<'a> {
    outer: bool,
    start: u64,
    kind: u64,
    guest: u64,
    name: &'a str,
}

// Name packing and queue traffic only for appreciable spans. No string
// allocation, arguments, memory contents or paths on the guest threads.
#[inline]
pub(crate) fn span(kind: u64, guest: u64, name: &str) -> Option<Span<'_>> {
    enabled().then(|| Span {
        outer: false,
        start: now(),
        kind,
        guest,
        name,
    })
}

#[inline]
pub(crate) fn outer(kind: u64, guest: u64, name: &str) -> Option<Span<'_>> {
    let mut s = span(kind, guest, name)?;
    s.outer = brief::enabled();
    if s.outer && kind == 62 {
        brief::begin();
    }
    Some(s)
}

impl Drop for Span<'_> {
    fn drop(&mut self) {
        let end = now();
        if self.outer {
            brief::account(self.start, end, self.kind, self.guest, 0);
        }
        if end.saturating_sub(self.start) < MIN_SPAN {
            return;
        }
        let mut label = [0u8; 24];
        let n = self.name.len().min(label.len());
        label[..n].copy_from_slice(&self.name.as_bytes()[..n]);
        let word = |i| u64::from_le_bytes(label[i..i + 8].try_into().unwrap());
        emit_at(
            end,
            self.kind,
            [word(0), word(8), self.start, self.guest, word(16)],
        );
    }
}

fn write_row(w: &mut impl Write, row: Row) -> io::Result<()> {
    w.write_all(row.map(u64::to_le_bytes).as_flattened())
}

struct Capture<W> {
    out: W,
    history: VecDeque<Row>,
    flight: bool,
    limit: u64,
    last: [u64; 2],
    watermark: u64,
    until: u64,
    windows: u64,
    saved: u64,
    clipped: u64,
}

impl<W: Write> Capture<W> {
    fn new(mut out: W, flight: bool, limit: u64) -> io::Result<Self> {
        write_row(
            &mut out,
            [
                u64::from_le_bytes(*b"BLKTRC2\0"),
                2,
                CAPACITY as u64,
                limit,
                now(),
                flight as u64,
                BEFORE,
                AFTER,
            ],
        )?;
        out.flush()?;
        let mut history = VecDeque::new();
        if flight {
            history.resize(HISTORY, [0; 8]);
            std::hint::black_box(&history);
            history.clear();
        }
        Ok(Self {
            out,
            flight,
            limit,
            history,
            last: [0; 2],
            watermark: 0,
            until: 0,
            windows: 0,
            saved: 0,
            clipped: 0,
        })
    }

    fn save(&mut self, row: Row) -> io::Result<()> {
        write_row(&mut self.out, row)?;
        self.saved += 1;
        Ok(())
    }

    fn drain(&mut self) -> io::Result<()> {
        while let Some(row) = self.history.pop_front() {
            self.save(row)?;
        }
        Ok(())
    }

    fn record(&mut self, row: Row) -> io::Result<()> {
        // The clock is sampled before reserving an ID. A preempted producer
        // may publish an older timestamp after we already buffered a newer
        // one. Only advance the retention clock, never rewrite the evidence.
        self.watermark = self.watermark.max(row[0]);
        let t = self.watermark;
        let kind = row[1] & 0xffff;
        // A list can be reused for minutes. Keep its immutable creation ID
        // (29) across windows, along with the two presentation boundaries.
        // Every recording still has to identify its own accepted close.
        while let Some(old) = self.history.front() {
            let expired = old[0].saturating_add(BEFORE) < t;
            if !expired && self.history.len() < HISTORY {
                break;
            }
            let old = self.history.pop_front().unwrap();
            if matches!(old[1] & 0xffff, 29 | 50 | 53) {
                self.save(old)?;
            } else if !expired {
                self.clipped += 1;
            }
        }
        if matches!(kind, 50 | 53) {
            // Host and compositor are independent clocks of progress. A
            // delayed or missing Android fence must not hide a host stall.
            let (index, stamp) = if kind == 50 { (0, row[4]) } else { (1, row[3]) };
            let last = std::mem::replace(&mut self.last[index], stamp);
            if last != 0 && stamp.saturating_sub(last) > self.limit {
                if t > self.until.saturating_add(BEFORE) || self.windows == 0 {
                    self.windows += 1;
                }
                self.until = self.until.max(t.saturating_add(AFTER));
                self.drain()?;
            }
        }
        if self.flight && t > self.until {
            self.history.push_back(row);
            Ok(())
        } else {
            self.save(row)
        }
    }

    fn finish(mut self, total: u64, lost: u64) -> io::Result<()> {
        self.drain()?;
        write_row(
            &mut self.out,
            [
                now(),
                65535,
                total,
                self.saved,
                lost,
                self.windows,
                self.clipped,
                0,
            ],
        )?;
        self.out.flush()
    }

    fn run(mut self, ring: &Ring) -> io::Result<()> {
        let mut flush = std::time::Instant::now();
        loop {
            for _ in 0..8192 {
                let Some(row) = ring.pop() else { break };
                self.record(row)?;
            }
            if flush.elapsed() >= Duration::from_millis(100) {
                self.out.flush()?;
                flush = std::time::Instant::now();
            }
            let tail = ring.tail.load(Relaxed);
            if ring.head.load(Acquire) == CLOSED | tail {
                return self.finish(tail, ring.dropped.load(Relaxed));
            }
            if ring.head.load(Relaxed) & !CLOSED == tail {
                thread::sleep(Duration::from_millis(3));
            } else {
                thread::yield_now();
            }
        }
    }
}

// On Android the lab collector runs under a different uid. Give it read
// access only on the app-scoped exchange volume used by tools/steam-test.
// Desktop traces and Android app-internal files remain owner-only.
fn trace_mode(path: &Path, android: bool) -> u32 {
    if android
        && let Ok(relative) = path.strip_prefix("/sdcard/Android/data")
        && let Some(s) = relative.to_str()
        && let [package, "files", "black-lab", session, "out", "black.trace"] =
            s.split('/').collect::<Vec<_>>().as_slice()
        && !matches!(*package, "" | "." | "..")
        && !matches!(*session, "" | "." | "..")
    {
        return 0o644;
    }
    0o600
}

/// Call once per process, before starting guest workers.
pub fn start_profiler(path: &Path, flight: bool, threshold_ms: u64) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    if !(1..=60_000).contains(&threshold_ms) {
        return Err(io::Error::other("BLACK_PROFILER_MS must be 1..60000"));
    }
    let out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(trace_mode(path, cfg!(target_os = "android")))
        .open(path)?;
    let capture = Capture::new(
        BufWriter::with_capacity(256 * 1024, out),
        flight,
        threshold_ms * 1_000_000,
    )?;
    let queue = QUEUE.get_or_init(|| Ring::new(CAPACITY));
    let mut writer = WRITER.lock().unwrap();
    if writer.is_some() || queue.head.load(Relaxed) != 0 {
        return Err(io::Error::other("profiler already started"));
    }
    *writer = Some(
        thread::Builder::new()
            .name("black-trace".into())
            .spawn(move || {
                let result = capture.run(queue);
                brief::configure(false);
                ACTIVE.store(false, Release);
                result
            })?,
    );
    brief::configure(std::env::var_os("BLACK_PROFILER_BRIEF").is_some_and(|v| v == "1"));
    ACTIVE.store(true, Release);
    Ok(())
}

pub fn finish_profiler() -> io::Result<()> {
    brief::configure(false);
    ACTIVE.store(false, Release);
    if let Some(writer) = WRITER.lock().unwrap().take() {
        QUEUE.get().unwrap().head.fetch_or(CLOSED, AcqRel);
        writer
            .join()
            .map_err(|_| io::Error::other("profiler worker failed"))??;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translation_only_counts_polling_on_its_thread_and_in_its_interval() {
        add_poll_wait(800);
        let interval = std::mem::ManuallyDrop::new(Translation {
            start: 111,
            guest: 7,
            polls: POLLING.get(),
        });
        assert_eq!(interval.fields(), [0, 0, 111, 7, 1]);
        add_poll_wait(34);
        thread::spawn(|| add_poll_wait(500)).join().unwrap();
        add_poll_wait(12);
        assert_eq!(interval.fields(), [46, 2, 111, 7, 1]);
    }

    #[test]
    fn only_the_android_exchange_directory_exports_a_trace() {
        let lab = Path::new("/sdcard/Android/data/app/files/black-lab/run/out/black.trace");
        assert_eq!(trace_mode(lab, true), 0o644);
        assert_eq!(trace_mode(lab, false), 0o600);
        for path in [
            "/data/user/0/app/files/black-lab/run/out/black.trace",
            "/sdcard/Android/data/app/files/black-lab/../out/black.trace",
            "/sdcard/Android/data/app/files/black.trace",
            ".local/prof/run/black.trace",
        ] {
            assert_eq!(trace_mode(Path::new(path), true), 0o600);
        }
    }

    #[test]
    fn recorder_full_does_not_overwrite_unread_rows() {
        let ring = Ring::new(2);
        assert_eq!(ring.push([1; 7]), 1);
        assert_eq!(ring.push([2; 7]), 2);
        assert_eq!(ring.push([3; 7]), 0);
        assert_eq!(ring.dropped.load(Relaxed), 1);
        assert_eq!(ring.pop().unwrap(), [1; 8]);
        assert_eq!(ring.push([4; 7]), 3);
        assert_eq!(ring.pop().unwrap(), [2; 8]);
        assert_eq!(ring.pop().unwrap(), [4, 4, 4, 4, 4, 4, 4, 3]);
        assert!(ring.pop().is_none());
        ring.head.fetch_or(CLOSED, AcqRel);
        assert_eq!(ring.push([5; 7]), 0);
    }

    #[test]
    fn recorder_multiple_producers_never_mix_generations() {
        let ring = Ring::new(64);
        thread::scope(|scope| {
            let workers: Vec<_> = (1..=4)
                .map(|tid| {
                    let ring = &ring;
                    scope.spawn(move || {
                        let mut sent = Vec::new();
                        for i in 1..=5000 {
                            let mark = (tid << 32) + i;
                            let id = ring.push([mark; 7]);
                            if id != 0 {
                                sent.push((id, mark));
                            }
                        }
                        sent
                    })
                })
                .collect();
            let mut got = Vec::new();
            loop {
                if let Some(row) = ring.pop() {
                    assert_eq!(&row[..7], &[row[0]; 7]);
                    got.push((row[7], row[0]));
                } else if workers.iter().all(|h| h.is_finished())
                    && ring.head.load(Acquire) == ring.tail.load(Relaxed)
                {
                    break;
                } else {
                    thread::yield_now();
                }
            }
            let mut sent: Vec<_> = workers
                .into_iter()
                .flat_map(|h| h.join().unwrap())
                .collect();
            sent.sort_unstable();
            assert_eq!(sent, got);
            assert_eq!(sent.len() as u64 + ring.dropped.load(Relaxed), 20000);
        });
    }

    #[test]
    fn recorder_delayed_producer_cannot_reorder_a_window_boundary() {
        let mut file = vec![];
        let mut out = Capture::new(&mut file, true, 45_000_000).unwrap();
        for (seq, t) in [(1, 10), (2, 100), (3, 601), (4, 599)] {
            out.record([
                t * 1_000_000,
                if seq <= 2 { 53 } else { 60 },
                seq,
                t * 1_000_000,
                0,
                0,
                0,
                seq,
            ])
            .unwrap();
        }
        out.finish(4, 0).unwrap();
        for (i, row) in file.chunks_exact(64).skip(1).take(4).enumerate() {
            assert_eq!(
                u64::from_le_bytes(row[56..].try_into().unwrap()),
                i as u64 + 1
            );
        }
    }

    fn capture(flight: bool) -> (Vec<u64>, Row) {
        let mut result = Vec::new();
        let mut out = Capture::new(&mut result, flight, 45_000_000).unwrap();
        for (i, (ms, kind, present)) in [
            (1, 60, 0),
            (2, 53, 2),
            (100, 62, 0),
            (1950, 60, 0),
            (2000, 50, 2000),
            (2100, 50, 2100),
            (2400, 60, 0),
            (2450, 50, 2450),
            (2800, 60, 0),
            (3100, 61, 0),
            (5400, 62, 0),
        ]
        .into_iter()
        .enumerate()
        {
            let time = present * 1_000_000;
            out.record([ms * 1_000_000, kind, 0, time, time, 0, 0, i as u64 + 1])
                .unwrap();
        }
        out.finish(11, 0).unwrap();
        let mut rows: Vec<Row> = result
            .chunks_exact(64)
            .skip(1)
            .map(|r| {
                std::array::from_fn(|i| u64::from_le_bytes(r[i * 8..i * 8 + 8].try_into().unwrap()))
            })
            .collect();
        let footer = rows.pop().unwrap();
        (rows.into_iter().map(|r| r[7]).collect(), footer)
    }

    #[test]
    fn recorder_keeps_creation_but_not_an_old_close_between_windows() {
        let mut file = Vec::new();
        let mut out = Capture::new(&mut file, true, 45_000_000).unwrap();
        out.record([1, 29 | (17 << 16), 0, 0, 0xca, 0, 0, 1])
            .unwrap();
        out.record([2, 30, 0, 0, 0xca, 0, 0, 2]).unwrap();
        out.record([BEFORE + 3, 53, 0, 0, 0, 0, 0, 3]).unwrap();
        out.finish(3, 0).unwrap();
        let ids: Vec<_> = file
            .as_chunks::<64>()
            .0
            .iter()
            .skip(1)
            .map(|row| u64::from_le_bytes(row[56..].try_into().unwrap()))
            .collect();
        assert_eq!(ids, [1, 3, 0]);
    }

    #[test]
    fn recorder_windows_are_merged_and_boundaries_survive() {
        let (ids, footer) = capture(true);
        assert_eq!(ids, [2, 3, 4, 5, 6, 7, 8, 9, 11]);
        assert_eq!(&footer[1..], &[65535, 11, 9, 0, 1, 0, 0]);
        assert_eq!(capture(false).0, (1..=11).collect::<Vec<_>>());
    }
}
