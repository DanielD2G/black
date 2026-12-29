//! Compares variants within one run, with BLACK_TRIAL12=MS:MASK,MASK...
//! Each mask names the features that are off, for that many milliseconds and in
//! turns. The same scene and the same heat then serve all of them. With @FILE
//! that text is the first line of a file, read again whenever it changes, and a
//! second line replaces BLACK_SKIP12.
use std::{
    ffi::{CString, c_char},
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

/// The queue writes descriptors while it is idle.
pub(crate) const AHEAD: u64 = 1;
/// Graphics stop to wait once a compute queue got what it usually gets.
pub(crate) const ROUND: u64 = 2;
/// A long list goes to the device in parts.
pub(crate) const CUT: u64 = 4;
/// Graphics wait for a compute queue at all.
pub(crate) const PACE: u64 = 8;
/// The last release of a resource does not empty the queue.
pub(crate) const KEEP: u64 = 16;
/// The queue sleeps while the device has enough, instead of looking around.
pub(crate) const SLEEP: u64 = 8192;
/// Waits for objects stay in the flight while the dispatcher serves files.
pub(crate) const WAITS: u64 = 16384;
/// Threads run on beside pool waits whose end somebody announces.
pub(crate) const POOLS: u64 = 32768;
/// An idle queue writes descriptors until it has all that the program wrote.
pub(crate) const CHASE: u64 = 65536;
/// A long pass goes to the device in parts too. The native side has the same bit.
pub(crate) const PARTS: u64 = 131072;
/// A list that selects a pipeline has it built ahead of its draws. 262144 has
/// draws with aligned views use pipelines of their own, see native/pipeline12.h.
pub(crate) const WARM: u64 = 524288;
/// Threads of their own turn closed lists into commands.
pub(crate) const CONVERT: u64 = 1048576;
/// Commands of a list share what the descriptors of their tables resolved to.
pub(crate) const KNOWN: u64 = 16777216;
/// Events wait for the batch that brings their value.
pub(crate) const PROMPT: u64 = 33554432;
/// The busiest threads have the prime cores. Without it none of them has one.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) const PRIME: u64 = 67108864;
/// Busy threads stay on the cores chosen for them.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) const BIND: u64 = 134217728;
/// Another thread than the main one has a prime core too.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) const ALONE: u64 = 268435456;
/// Threads answer by themselves what programs ask in every frame.
pub(crate) const QUICK: u64 = 536870912;
/// Threads share the work of waking others, see win/sync/chain.rs.
pub(crate) const CHAIN: u64 = 1 << 31;
/// The queue asks the memory for the descriptors of the next commands.
pub(crate) const FETCH: u64 = 1 << 35;
/// A few commands go to the device together with the list that follows at once.
pub(crate) const GROUP: u64 = 1 << 36;
/// A thread that only waits for others lets its core rest.
pub(crate) const REST: u64 = 1 << 37;
/// The automatic shared memory estimate accounts for already resident pages.
pub(crate) const RESIDENT: u64 = 1 << 41;
/// Capture descriptor tables from the compact plan and compare pairs of words.
pub(crate) const TABLES: u64 = 1 << 43;
/// Feed a large recording while two batches are still in flight.
pub(crate) const EARLIER: u64 = 1 << 44;
/// Send a completed offscreen batch when the queue slept and the GPU caught up.
pub(crate) const IDLE_FEED: u64 = 1 << 47;
/// Prepare archived pipelines outside the dispatcher and the device.
pub(crate) const LIBRARY_JOBS: u64 = 1 << 48;
/// Prefer the fast cluster for the graphics queue under high CPU load.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) const GRAPHICS: u64 = 1 << 50;
/// Prepare the preceding color for sampling before a rectangle opens the next pass.
pub(crate) const BEFORE_RECTS: u64 = 1 << 54;
/// Let a waiting caller take the device as soon as the queue yields.
pub(crate) const WAKE_CALLER: u64 = 1 << 56;
/// An already satisfied queue wait leaves an independent CPU fence open.
pub(crate) const CPU_WAIT: u64 = 1 << 60;
/// Relax the fixed split when both clusters are busy.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) const PRESSURE: u64 = 1 << 62;
// 35184372088832 keeps semaphore export and presentation on the recording
// thread, see android/forward12.h. 70368744177664 also forwards the next
// frame while its predecessor is still running on the GPU.
// 2097152 gives every heap index a descriptor of its own, see native/resident12.h.
// 4194304 looks at every image of a heap when one has changed its layout, and
// 8388608 binds the descriptor sets of each command.

// 32 leaves the tiles of each pass to the driver and 64 draws all of them without
// tiles, in Direct3D 11 too. Neither measures any pass meanwhile. 4096 leaves only
// those without color to the driver, see native/untiled12.h. 128 stores the samples
// of every resolved image, see native/surfaces12.h. 256 to 3840 choose a shader, see
// native/pipeline12.h. In Direct3D 11, 256 keeps the depth test of the program after
// its depth is known, see native/prime11.h. The three bits from 4294967296 on choose
// how Vulkan gets the memory of commands, see native/pools12.h: 4294967296 is
// `transient`, 8589934592 `pool`, 12884901888 `buffer`, 17179869184 `gather` and
// 21474836480 `apart`. 274877906944 has the thread that records call the driver
// itself, see native/driver12.h. 549755813888 is reserved in native/trial12.h.
// 1099511627776 defers the layout change of an earlier batch's color target
// until a shader binds it. 4398046511104 binds changed vertex streams one at a time.
// 562949953421312 records immediate buffer writes inline instead of staging them.
// Bit 57 repeats identical short push constants on the same command buffer.
// Bit 58 materializes color clears before the end of each batch.
// Bit 59 orders even disjoint page uploads to the same heap.
// Bit 61 binds the original offset of each index view on direct draws.

unsafe extern "C" {
    fn black_trial12(mask: u64);
    fn black_skip12(text: *const c_char);
}

fn choose(mask: u64) {
    OFF.store(mask, Relaxed);
    unsafe { black_trial12(mask) };
}

// What follows a change belongs to neither variant.
const SETTLE: Duration = Duration::from_millis(300);

struct Turn {
    at: usize,
    since: Instant,
    counted: Option<(Instant, Duration)>,
    frames: u32,
}

/// The process CPU clock measures work. The monotonic clock aligns a turn with the display.
fn time(clock: libc::clockid_t) -> Duration {
    let mut t = std::mem::MaybeUninit::<libc::timespec>::zeroed();
    unsafe {
        libc::clock_gettime(clock, t.as_mut_ptr());
        let t = t.assume_init();
        Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
    }
}

impl Turn {
    fn new(at: usize, since: Instant) -> Self {
        Self {
            at,
            since,
            counted: None,
            frames: 0,
        }
    }
}

struct Trial {
    period: Duration,
    masks: Vec<u64>,
    turn: Turn,
}

impl Trial {
    fn new(text: &str) -> Option<Self> {
        let (period, masks) = parse(text)?;
        choose(masks[0]);
        let turn = Turn::new(0, Instant::now());
        Some(Self {
            period,
            masks,
            turn,
        })
    }
}

/// A file with the trial, what it had and the frames until the next look.
struct Source {
    path: String,
    text: String,
    wait: u32,
}

impl Source {
    fn changed(&mut self) -> Option<&str> {
        self.wait = self.wait.checked_sub(1).unwrap_or(30);
        if self.wait != 30 {
            return None;
        }
        let text = std::fs::read_to_string(&self.path).unwrap_or_default();
        if text == self.text {
            return None;
        }
        self.text = text;
        Some(&self.text)
    }
}

static OFF: AtomicU64 = AtomicU64::new(0);
type State = (Option<Trial>, Option<Source>);
static TRIAL: LazyLock<Option<Mutex<State>>> = LazyLock::new(|| {
    let text = std::env::var("BLACK_TRIAL12").ok()?;
    let state = match text.strip_prefix('@') {
        Some(path) => {
            let source = Source {
                path: path.into(),
                text: String::new(),
                wait: 0,
            };
            (None, Some(source))
        }
        None => (Some(Trial::new(&text)?), None),
    };
    Some(Mutex::new(state))
});

fn parse(text: &str) -> Option<(Duration, Vec<u64>)> {
    let (ms, masks) = text.split_once(':')?;
    let masks: Option<Vec<u64>> = masks.split(',').map(|m| m.parse().ok()).collect();
    Some((
        Duration::from_millis(ms.parse().ok()?),
        masks.filter(|m| !m.is_empty())?,
    ))
}

/// Whether a feature takes part now.
#[inline]
pub(crate) fn on(feature: u64) -> bool {
    OFF.load(Relaxed) & feature == 0
}

/// A frame ended.
pub(crate) fn frame() {
    let Some(state) = &*TRIAL else { return };
    let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
    let (trial, source) = &mut *state;
    if let Some(text) = source.as_mut().and_then(Source::changed) {
        let mut lines = text.lines();
        let first = lines.next().unwrap_or_default();
        if let Ok(skip) = CString::new(lines.next().unwrap_or_default()) {
            unsafe { black_skip12(skip.as_ptr()) };
        }
        *trial = Trial::new(first);
        if trial.is_none() {
            choose(0);
        }
        eprintln!("compat trial12 file={}", text.trim().replace('\n', " "));
    }
    let Some(trial) = trial else { return };
    let turn = &mut trial.turn;
    let now = Instant::now();
    match turn.counted {
        None if now - turn.since >= SETTLE => {
            turn.counted = Some((now, time(libc::CLOCK_PROCESS_CPUTIME_ID)))
        }
        None => {}
        Some((start, before)) => {
            turn.frames += 1;
            if now - turn.since >= trial.period {
                eprintln!(
                    "compat trial12 off={} frames={} wall_us={} cpu_us={} end_ns={}",
                    trial.masks[turn.at],
                    turn.frames,
                    (now - start).as_micros(),
                    (time(libc::CLOCK_PROCESS_CPUTIME_ID) - before).as_micros(),
                    time(libc::CLOCK_MONOTONIC).as_nanos()
                );
                let at = (turn.at + 1) % trial.masks.len();
                choose(trial.masks[at]);
                *turn = Turn::new(at, now);
            }
        }
    }
}

#[test]
fn a_trial_needs_a_period_and_masks() {
    assert_eq!(
        parse("3000:0,5"),
        Some((Duration::from_secs(3), vec![0, 5]))
    );
    assert_eq!(
        parse("9:8589934593"),
        Some((Duration::from_millis(9), vec![(2 << 32) + 1]))
    );
    assert_eq!(parse("3000"), None);
    assert_eq!(parse("3000:"), None);
    assert_eq!(parse("x:1"), None);
}

#[test]
fn a_file_is_read_again_only_when_it_changes() {
    let path = std::env::temp_dir().join(format!("black-trial-{}", std::process::id()));
    let mut source = Source {
        path: path.to_string_lossy().into(),
        text: String::new(),
        wait: 0,
    };
    let look = |source: &mut Source| {
        (0..31)
            .find_map(|_| source.changed().map(str::to_owned))
            .unwrap_or_default()
    };
    assert_eq!(look(&mut source), "");
    std::fs::write(&path, "9:0,1").unwrap();
    assert_eq!(look(&mut source), "9:0,1");
    assert_eq!(look(&mut source), "");
    std::fs::remove_file(&path).unwrap();
    assert!((0..31).any(|_| source.changed() == Some("")));
}
