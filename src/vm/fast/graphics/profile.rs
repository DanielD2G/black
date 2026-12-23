// Sample the recording worker only when the diagnostic wrapper was selected
// during import resolution. Execute and Present have their own frame clocks.
use super::Cpu;
use crate::win::load::thread_cpu;
use std::sync::LazyLock;

pub(super) static ENABLED: LazyLock<bool> =
    LazyLock::new(|| std::env::var_os("BLACK_PRESENT_STATS").is_some_and(|v| v == "1"));

#[derive(Clone, Copy, Default)]
struct Counter {
    calls: u64,
    samples: u64,
    elapsed: u64,
    baseline: u64,
}

pub(super) struct Profile {
    rng: u32,
    counters: [Counter; 4],
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            rng: 0xb3241f9d,
            counters: Default::default(),
        }
    }
}

// Present can go through the dispatcher even if the entire command list
// used native handlers. Drain the presenting guest thread at the common
// frame boundary, including partial periods at replay markers.
impl super::super::Threads {
    pub(in crate::vm) fn report_recording(&mut self, tid: u32, count: u64) {
        if !*ENABLED {
            return;
        }
        let Ok(index) = self.0.binary_search_by_key(&tid, |t| t.0) else {
            return;
        };
        let counters = std::mem::take(&mut self.0[index].1.graphics.profile.counters);
        for (kind, c) in ["record", "copies", "device", "list"]
            .into_iter()
            .zip(counters)
        {
            eprintln!(
                "compat latency12 cpu={kind} tid={tid} count={count} calls={} samples={} gross_ns={} clock_ns={}",
                c.calls, c.samples, c.elapsed, c.baseline
            );
        }
    }
}

pub(super) fn measure(cpu: &mut Cpu, group: usize, call: super::super::Handler) -> u32 {
    // The guest worker owns its pinned state until this handler returns.
    // Do not borrow it across the call, which may use the same state.
    let ptr = cpu.fast.graphics as *mut super::State;
    let Some(state) = (unsafe { ptr.as_mut() }) else {
        return call(cpu);
    };
    let p = &mut state.profile;
    p.counters[group].calls += 1;
    p.rng ^= p.rng << 13;
    p.rng ^= p.rng >> 17;
    p.rng ^= p.rng << 5;
    if group != 3 && p.rng & 127 != 0 {
        return call(cpu);
    }
    let before = thread_cpu();
    let start = thread_cpu();
    let result = call(cpu);
    if let (Some(a), Some(b), Some(c)) = (before, start, thread_cpu()) {
        let stat = unsafe { &mut (*ptr).profile.counters[group] };
        stat.samples += 1;
        stat.baseline += b.saturating_sub(a).as_nanos() as u64;
        stat.elapsed += c.saturating_sub(b).as_nanos() as u64;
    }
    result
}
