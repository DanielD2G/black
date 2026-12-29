// Cumulative across recording threads and queues, like the resident set counts.
use crate::dxil_spirv::Binding;
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex};

pub(in crate::win::d3d12) static ENABLED: LazyLock<bool> =
    LazyLock::new(|| std::env::var("BLACK_GPU_STATS").is_ok_and(|v| v == "1"));

static COPIES: AtomicU64 = AtomicU64::new(0);
static DESCRIPTORS: AtomicU64 = AtomicU64::new(0);
static MAX_RANGES: AtomicU64 = AtomicU64::new(0);
static LONG: AtomicU64 = AtomicU64::new(0);
static SLOW: AtomicU64 = AtomicU64::new(0);
static ARRAYS: AtomicU64 = AtomicU64::new(0);
static CONSTANTS: AtomicU64 = AtomicU64::new(0);
static NULLS: AtomicU64 = AtomicU64::new(0);
static DRAWS: AtomicU64 = AtomicU64::new(0);
static DISPATCHES: AtomicU64 = AtomicU64::new(0);
static SLOTS: AtomicU64 = AtomicU64::new(0);
static STARTS: Mutex<BTreeMap<u32, HashSet<u64>>> = Mutex::new(BTreeMap::new());

pub(super) fn copied(ranges: usize, descriptors: u64, slow: bool) {
    if *ENABLED {
        COPIES.fetch_add(1, Relaxed);
        DESCRIPTORS.fetch_add(descriptors, Relaxed);
        MAX_RANGES.fetch_max(ranges as u64, Relaxed);
        if ranges > 16 {
            LONG.fetch_add(1, Relaxed);
        }
        if slow {
            SLOW.fetch_add(1, Relaxed);
        }
    }
}

pub(super) enum Miss {
    Directory,
    Limit,
    Visible,
    Totals,
    Span,
}
static MISSES: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

#[cold]
pub(super) fn miss<T>(reason: Miss) -> Option<T> {
    if *ENABLED {
        MISSES[reason as usize].fetch_add(1, Relaxed);
    }
    None
}

pub(in crate::win::d3d12) fn pipeline(slots: &[Binding]) {
    if *ENABLED {
        let n: u64 = slots
            .iter()
            .filter(|s| s.kind == 2 && s.count != u32::MAX)
            .map(|s| u64::from(s.count))
            .sum();
        CONSTANTS.fetch_max(n, Relaxed);
        if slots.iter().any(|s| s.count > 1) {
            ARRAYS.fetch_add(1, Relaxed);
        }
    }
}

pub(in crate::win::d3d12) fn null() {
    if *ENABLED {
        NULLS.fetch_add(1, Relaxed);
    }
}

pub(super) fn array(compute: bool) {
    if compute { &DISPATCHES } else { &DRAWS }.fetch_add(1, Relaxed);
}

pub(super) fn read(space: u32, start: u64, n: u64) {
    SLOTS.fetch_add(n, Relaxed);
    STARTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(space)
        .or_default()
        .insert(start);
}

pub(in crate::win::d3d12) fn report() -> String {
    let starts = STARTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|(space, set)| format!("{space}:{}", set.len()))
        .collect::<Vec<_>>()
        .join(",");
    let [directory, limit, visible, totals, span] = MISSES.each_ref().map(|n| n.load(Relaxed));
    format!(
        "copies={} descriptors={} max_ranges={} over16={} slow_copies={} copy_miss_directory={directory} copy_miss_limit={limit} copy_miss_visible={visible} copy_miss_totals={totals} copy_miss_span={span} array_pipelines={} max_cbv={} null_registers={} array_draws={} array_dispatches={} array_slots={} starts=[{starts}]",
        COPIES.load(Relaxed),
        DESCRIPTORS.load(Relaxed),
        MAX_RANGES.load(Relaxed),
        LONG.load(Relaxed),
        SLOW.load(Relaxed),
        ARRAYS.load(Relaxed),
        CONSTANTS.load(Relaxed),
        NULLS.load(Relaxed),
        DRAWS.load(Relaxed),
        DISPATCHES.load(Relaxed),
        SLOTS.load(Relaxed)
    )
}
