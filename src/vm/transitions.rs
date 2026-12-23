//! Dispatch diagnostics for serial guest execution. A flight can cross many
//! linked blocks. Only a boundary with the dispatcher reloads the register bank.
use std::{cell::RefCell, collections::BTreeMap, sync::LazyLock};

static ENABLED: LazyLock<bool> =
    LazyLock::new(|| std::env::var("BLACK_TIER2_TRANSITIONS").as_deref() == Ok("1"));

#[derive(Default)]
struct Frame {
    number: u64,
    tier: usize,
    vectors: u64,
    resumes: u64,
    runs: [u64; 3],
    switches: [u64; 3],
    native: [u64; 3],
    host: [u64; 3],
    // Guest entry and actual next PC, including dynamic COM tokens.
    edges: BTreeMap<(usize, u64, u64), u64>,
    imports: BTreeMap<String, u64>,
}

thread_local! {
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static FRAME: RefCell<Frame> = RefCell::new(Frame::default());
}

#[cfg(any(target_os = "android", black_mac_vulkan))]
pub(super) fn resume() {
    if *ENABLED {
        FRAME.with_borrow_mut(|s| s.resumes += 1);
    }
}

pub(crate) fn vectors() {
    if *ENABLED {
        FRAME.with_borrow_mut(|s| s.vectors += 1);
    }
}

pub(super) fn flight(tier: usize, entry: u64, next: u64, calls: u64) {
    if !*ENABLED {
        return;
    }
    FRAME.with_borrow_mut(|s| {
        if s.tier != 0 && s.tier != tier {
            s.switches[tier] += 1;
        }
        s.tier = tier;
        s.runs[tier] += 1;
        s.native[tier] += calls;
        *s.edges.entry((tier, entry, next)).or_default() += 1;
    });
}

pub(super) fn import(name: &str) {
    if !*ENABLED {
        return;
    }
    FRAME.with_borrow_mut(|s| {
        s.host[s.tier] += 1;
        *s.imports.entry(name.to_owned()).or_default() += 1;
        if !name.ends_with("!Present") && !name.ends_with("!Present1") { return; }
        let mut edges = s.edges.iter().collect::<Vec<_>>();
        edges.sort_unstable_by_key(|(_,n)| std::cmp::Reverse(**n));
        edges.truncate(10);
        eprintln!("tier-frame frame={} n1={} n2={} to1={} to2={} loads={} spills={} native1={} native2={} host1={} host2={} resumes={} edges={edges:x?} imports={:?}",
            s.number, s.runs[1], s.runs[2], s.switches[1], s.switches[2], s.vectors, s.vectors,
            s.native[1], s.native[2], s.host[1], s.host[2], s.resumes, s.imports);
        s.number += 1;
        s.vectors=0;
        s.resumes=0;
        s.runs = [0;3];
        s.switches = [0;3];
        s.native = [0;3];
        s.host = [0;3];
        s.edges.clear();
        s.imports.clear();
    });
}

/// Where parallel flights end, reported when the thread retires.
pub(super) fn stop(entry: u64, next: u64, cpu: &crate::native::Cpu) {
    type Stops = (u64, BTreeMap<(u64, u64, &'static str), u64>);
    thread_local! {
        #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
        static STOPS: RefCell<Stops> = const { RefCell::new((0, BTreeMap::new())) };
    }
    if !*ENABLED {
        return;
    }
    let cause = if cpu.trap != 0 {
        "trap"
    } else if cpu.remaining <= 1 {
        "quota"
    } else if cpu.interrupt.load(std::sync::atomic::Ordering::Relaxed) != 0 {
        "stop"
    } else if cpu.dirty != 0 {
        "dirty"
    } else if next >= crate::pe::IMPORTS {
        "import"
    } else {
        "miss"
    };
    STOPS.with_borrow_mut(|(n, stops)| {
        *n += 1;
        *stops.entry((entry, next, cause)).or_default() += 1;
        if *n % 200_000 == 0 {
            let mut top: Vec<_> = stops.iter().collect();
            top.sort_unstable_by_key(|(_, n)| std::cmp::Reverse(**n));
            top.truncate(12);
            eprintln!("parallel-stops {n} {top:x?}");
            stops.clear();
        }
    });
}
