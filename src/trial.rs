//! Compares variants within one run, with BLACK_TRIAL12=MS:MASK,MASK...
//! Each mask names the features that are off, for that many milliseconds and in
//! turns. The same scene and the same heat then serve all of them. With @FILE
//! that text is the first line of a file, read again whenever it changes, and a
//! second line replaces BLACK_SKIP12.
use std::{
    ffi::{CString, c_char},
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

/// The queue writes descriptors while it is idle.
pub(crate) const AHEAD: u32 = 1;
/// Graphics stop to wait once a compute queue got what it usually gets.
pub(crate) const ROUND: u32 = 2;
/// A long list goes to the device in parts.
pub(crate) const CUT: u32 = 4;
/// Graphics wait for a compute queue at all.
pub(crate) const PACE: u32 = 8;
/// The last release of a resource does not empty the queue.
pub(crate) const KEEP: u32 = 16;
/// The queue sleeps while the device has enough, instead of looking around.
pub(crate) const SLEEP: u32 = 8192;
/// Waits for objects stay in the flight while the dispatcher serves files.
pub(crate) const WAITS: u32 = 16384;
/// Threads run on beside pool waits whose end somebody announces.
pub(crate) const POOLS: u32 = 32768;
/// An idle queue writes descriptors until it has all that the program wrote.
pub(crate) const CHASE: u32 = 65536;
/// A long pass goes to the device in parts too. The native side has the same bit.
pub(crate) const PARTS: u32 = 131072;
/// A list that selects a pipeline has it built ahead of its draws. 262144 has
/// draws with aligned views use pipelines of their own, see native/pipeline12.h.
pub(crate) const WARM: u32 = 524288;
/// Threads of their own turn closed lists into commands.
pub(crate) const CONVERT: u32 = 1048576;
/// Commands of a list share what the descriptors of their tables resolved to.
pub(crate) const KNOWN: u32 = 16777216;
/// Events wait for the batch that brings their value.
pub(crate) const PROMPT: u32 = 33554432;
/// The busiest threads have the prime cores. Without it none of them has one.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) const PRIME: u32 = 67108864;
/// Busy threads stay on the cores chosen for them.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) const BIND: u32 = 134217728;
/// Another thread than the main one has a prime core too.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) const ALONE: u32 = 268435456;
/// Threads answer by themselves what programs ask in every frame.
pub(crate) const QUICK: u32 = 536870912;
// 2097152 gives every heap index a descriptor of its own, see native/resident12.h.
// 4194304 looks at every image of a heap when one has changed its layout, and
// 8388608 binds the descriptor sets of each command.

// 32 leaves the way of each pass to the driver and 64 draws all of them directly,
// see native/untiled12.h. 256 to 3840 choose a shader, see native/pipeline12.h.

unsafe extern "C" {
    fn black_trial12(mask: u32);
    fn black_skip12(text: *const c_char);
}

fn choose(mask: u32) {
    OFF.store(mask, Relaxed);
    unsafe { black_trial12(mask) };
}

// What follows a change belongs to neither variant.
const SETTLE: Duration = Duration::from_millis(300);

struct Turn {
    at: usize,
    since: Instant,
    counted: Option<Instant>,
    frames: u32,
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
    masks: Vec<u32>,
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

static OFF: AtomicU32 = AtomicU32::new(0);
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

fn parse(text: &str) -> Option<(Duration, Vec<u32>)> {
    let (ms, masks) = text.split_once(':')?;
    let masks: Option<Vec<u32>> = masks.split(',').map(|m| m.parse().ok()).collect();
    Some((
        Duration::from_millis(ms.parse().ok()?),
        masks.filter(|m| !m.is_empty())?,
    ))
}

/// Whether a feature takes part now.
#[inline]
pub(crate) fn on(feature: u32) -> bool {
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
        None if now - turn.since >= SETTLE => turn.counted = Some(now),
        None => {}
        Some(start) => {
            turn.frames += 1;
            if now - turn.since >= trial.period {
                eprintln!(
                    "compat trial12 off={} frames={} wall_us={}",
                    trial.masks[turn.at],
                    turn.frames,
                    (now - start).as_micros()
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
