//! Who takes the device from its queue, for `BLACK_ASKS12`.
use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Frames between two reports. Each begins again at zero.
const FRAMES: u32 = 1000;
/// How many calls a report names, from the one that cost the most.
const NAMED: usize = 16;

static ENABLED: LazyLock<bool> =
    LazyLock::new(|| std::env::var("BLACK_ASKS12").is_ok_and(|v| v == "1"));
static TABLE: Mutex<Table> = Mutex::new(Table::new());

#[derive(Default)]
struct Ask {
    times: u32,
    waited: Duration,
    longest: Duration,
    held: Duration,
    /// Those that needed the queue to get to its end or to a value.
    drains: u32,
    drained: Duration,
}

struct Table {
    frames: u32,
    calls: BTreeMap<String, Ask>,
    // Who has the device at the dispatcher, and since when.
    holder: Option<(String, Instant)>,
    // The turns of others in the middle of the queue's work.
    turns: u32,
    stood: Duration,
}

impl Table {
    const fn new() -> Self {
        Self {
            frames: 0,
            calls: BTreeMap::new(),
            holder: None,
            turns: 0,
            stood: Duration::ZERO,
        }
    }

    fn ask(&mut self, name: &str) -> &mut Ask {
        if !self.calls.contains_key(name) {
            self.calls.insert(name.to_owned(), Ask::default());
        }
        self.calls.get_mut(name).unwrap()
    }

    fn took(&mut self, name: &str, waited: Duration) {
        let ask = self.ask(name);
        ask.times += 1;
        ask.waited += waited;
        ask.longest = ask.longest.max(waited);
    }

    fn gave(&mut self, now: Instant) {
        if let Some((name, since)) = self.holder.take() {
            self.ask(&name).held += now.saturating_duration_since(since);
        }
    }

    fn report(&mut self) -> String {
        let mut calls: Vec<_> = std::mem::take(&mut self.calls).into_iter().collect();
        calls.sort_by_key(|(_, ask)| std::cmp::Reverse(ask.waited + ask.held + ask.drained));
        let mut text = format!(
            "D3D12 asks frames={} turns={} stood_us={}",
            std::mem::take(&mut self.frames),
            std::mem::take(&mut self.turns),
            std::mem::take(&mut self.stood).as_micros()
        );
        for (name, ask) in calls.iter().take(NAMED) {
            text += &format!(
                "\nD3D12 asks {name} times={} waited_us={} longest_us={} held_us={} drains={} drained_us={}",
                ask.times,
                ask.waited.as_micros(),
                ask.longest.as_micros(),
                ask.held.as_micros(),
                ask.drains,
                ask.drained.as_micros()
            );
        }
        text
    }
}

fn table() -> MutexGuard<'static, Table> {
    TABLE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A call that is about to ask for the device.
pub(in crate::win) struct Caller(Option<(String, Instant)>);

impl Caller {
    pub(in crate::win) fn new(name: &str) -> Self {
        Self(ENABLED.then(|| (name.to_owned(), Instant::now())))
    }

    /// The dispatcher has the device now, until it lends it again.
    pub(super) fn took(self) {
        if let Some((name, since)) = self.0 {
            let now = Instant::now();
            let mut table = table();
            table.took(&name, now - since);
            table.holder = Some((name, now));
        }
    }

    /// The device is here for this call alone, until the answer is dropped.
    pub(super) fn uses(self) -> Using {
        Using(self.0.map(|(name, since)| {
            let now = Instant::now();
            table().took(&name, now - since);
            (name, now)
        }))
    }

    pub(super) fn drained(self) {
        if let Some((name, since)) = self.0 {
            let mut table = table();
            let ask = table.ask(&name);
            ask.drains += 1;
            ask.drained += since.elapsed();
        }
    }
}

pub(super) struct Using(Option<(String, Instant)>);

impl Drop for Using {
    fn drop(&mut self) {
        if let Some((name, since)) = self.0.take() {
            table().ask(&name).held += since.elapsed();
        }
    }
}

pub(super) fn gave() {
    if *ENABLED {
        table().gave(Instant::now());
    }
}

/// Where the queue stopped for others with work left, to tell `stood`.
pub(super) fn stops() -> Option<Instant> {
    ENABLED.then(Instant::now)
}

pub(super) fn stood(since: Option<Instant>) {
    if let Some(since) = since {
        let mut table = table();
        table.turns += 1;
        table.stood += since.elapsed();
    }
}

pub(super) fn frame() {
    if *ENABLED {
        let mut table = table();
        table.frames += 1;
        let text = (table.frames == FRAMES).then(|| table.report());
        drop(table);
        if let Some(text) = text {
            eprintln!("{text}");
        }
    }
}

/// What remains to tell at the end of the program.
pub(super) fn finish() {
    if *ENABLED {
        let text = table().report();
        eprintln!("{text}");
    }
}

#[test]
fn a_report_names_the_calls_that_cost_most_and_begins_again() {
    let us = Duration::from_micros;
    let mut table = Table::new();
    table.took("d3d12.dll!Map", us(3));
    for waited in [40, 60] {
        table.took("dxgi.dll!Release", us(waited));
    }
    let now = Instant::now();
    table.holder = Some(("dxgi.dll!Release".into(), now));
    table.gave(now + us(5));
    // Nobody has it any more.
    table.gave(now + us(500));
    table.ask("d3d12.dll!Map").drains += 1;
    (table.frames, table.turns, table.stood) = (3, 2, us(70));
    let text = table.report();
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines[0], "D3D12 asks frames=3 turns=2 stood_us=70");
    assert_eq!(
        lines[1..],
        [
            "D3D12 asks dxgi.dll!Release times=2 waited_us=100 longest_us=60 held_us=5 drains=0 drained_us=0",
            "D3D12 asks d3d12.dll!Map times=1 waited_us=3 longest_us=3 held_us=0 drains=1 drained_us=0",
        ]
    );
    assert_eq!(table.report(), "D3D12 asks frames=0 turns=0 stood_us=0");
}
