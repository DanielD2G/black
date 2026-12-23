//! Optional instrumentation. No counters or extra instructions in normal code.
use super::Emit;
use iced_x86::Code;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::Duration,
};

#[derive(Default)]
struct Stats {
    reported: [u64; 3],
    fallback: u64,
    executed: u64,
    cached: u64,
    guest: usize,
    host: usize,
    elapsed: Duration,
    regions: usize,
    bytes: usize,
    time: [Duration; 3],
    cuts: HashMap<Code, u64>,
    counters: usize,
}
// Contributors include guest pthreads, which can stop or resume on a
// different host thread. Only aggregate while outside translated code.
static STATS: LazyLock<Mutex<Stats>> = LazyLock::new(Mutex::default);
static ENABLED: LazyLock<bool> =
    LazyLock::new(|| std::env::var("BLACK_TIER2_STATS").as_deref() == Ok("1"));

pub(super) fn enabled() -> bool {
    *ENABLED
}
pub(crate) fn fallback(n: u64) {
    if enabled() {
        STATS.lock().unwrap().fallback += n;
    }
}
pub(super) fn executed(n: u64, cached: u64) {
    let mut s = STATS.lock().unwrap();
    s.executed += n + cached;
    s.cached += cached;
}
pub(super) fn cut(c: Code) {
    *STATS.lock().unwrap().cuts.entry(c).or_default() += 1;
}
thread_local! {
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static COMPILER: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static STARTUP: std::cell::Cell<bool> = const {std::cell::Cell::new(false)};
}
// A VM can migrate between host threads. Only dedicated pool threads
// inherit a nonzero role, so synchronous builds remain visible by default.
pub(super) fn worker() {
    COMPILER.set(1);
}
pub(super) fn aot_worker() {
    COMPILER.set(2);
}
pub(super) fn startup<T>(f: impl FnOnce() -> T) -> T {
    let prev = STARTUP.replace(true);
    let out = f();
    STARTUP.set(prev);
    out
}
pub(super) fn is_startup() -> bool {
    STARTUP.get()
}

pub(super) const LOAD: u32 = 0xf940_0211 | super::flow::EXECUTED; // ldr x17,[x16,#executed]
pub(super) const STORE: u32 = LOAD & !(1 << 22);

// Redirect only the optional counting sequence to the AOT slot. Its size
// stays fixed so the signal table and all PC-relative branches remain valid.
pub(super) fn from_cache(e: &mut Emit) {
    if !enabled() {
        return;
    }
    for i in 3..e.words.len() {
        if e.words[i - 3] == 0xf94003f0
            && matches!(e.words[i-2..=i], [LOAD,op,STORE] if op & !0x3ffc00 == 0x91000231)
            || e.words[i - 3..=i] == [0xf94003f0, LOAD ^ 17, 0x8b110000, STORE ^ 17]
        {
            e.words[i - 2] += 1 << 10;
            e.words[i] += 1 << 10;
        }
    }
}

pub(super) fn count(e: &mut Emit, n: usize) {
    if !super::memory::in_vm() {
        return;
    }
    // A statically discovered path still belongs to the startup instruction
    // accounting phase. Its hot replacement drops this block-level charge.
    if e.startup && !cfg!(test) {
        let off = (std::mem::offset_of!(crate::native::Cpu, steps) as u32 / 8) << 10;
        e.emit(0xf9400390 | off);
        e.emit(0x91000210 | (n as u32) << 10);
        e.emit(0xf9000390 | off);
    }
    if !enabled() {
        return;
    }
    // The second word beside the bail marker belongs to this guest thread.
    e.emit(0xf94003f0); // ldr x16,[sp]
    e.emit(LOAD);
    e.emit(0x91000231 | (n as u32) << 10);
    e.emit(STORE);
    instrumentation(4);
}
pub(super) fn instrumentation(words: usize) {
    STATS.lock().unwrap().counters += words;
}
pub(super) fn compiled(e: &Emit, t: Duration, bytes: usize) {
    let mut s = STATS.lock().unwrap();
    s.guest += e.count;
    s.host += e.words.len();
    s.elapsed += t;
    s.regions += 1;
    s.bytes += bytes;
    s.time[COMPILER.get()] += t;
}
#[cfg(any(target_os = "android", black_mac_vulkan, test))]
pub(crate) fn replay_snapshot() -> [u64; 3] {
    if !enabled() {
        return [0; 3];
    }
    let s = STATS.lock().unwrap();
    [
        s.reported[0] + s.executed,
        s.reported[1] + s.fallback,
        s.reported[2] + s.cached,
    ]
}

pub(crate) fn report() {
    if !enabled() {
        return;
    }
    let s = {
        let mut stats = STATS.lock().unwrap();
        let s = std::mem::take(&mut *stats);
        stats.reported = [
            s.reported[0] + s.executed,
            s.reported[1] + s.fallback,
            s.reported[2] + s.cached,
        ];
        s
    };
    let n = s.executed;
    if n == 0 && s.fallback == 0 && s.guest == 0 {
        return;
    }
    eprintln!(
        "tier2_compile regions={} bytes={} guest_ns={} worker_ns={} aot_ns={}",
        s.regions,
        s.bytes,
        s.time[0].as_nanos(),
        s.time[1].as_nanos(),
        s.time[2].as_nanos()
    );
    let mut cuts: Vec<_> = s.cuts.into_iter().collect();
    cuts.sort_unstable_by_key(|(c, n)| (std::cmp::Reverse(*n), *c as u32));
    eprintln!(
        "tier2 guest={} arm={} compile_ns={} executed={} fallback={} cached={} cuts={:?}",
        s.guest,
        s.host.saturating_sub(s.counters),
        s.elapsed.as_nanos(),
        n,
        s.fallback,
        s.cached,
        cuts
    );
}

/// BLACK_JIT_MAP names a file for every published region: host address, guest
/// address, prologue words and the ARM64 code. Profilers see anonymous pages.
pub(super) fn map(ip: u64, pc: usize, body: usize, words: &[u32]) {
    use std::io::Write;
    static FILE: LazyLock<Option<Mutex<std::fs::File>>> = LazyLock::new(|| {
        let path = std::env::var_os("BLACK_JIT_MAP")?;
        std::fs::File::create(path).ok().map(Mutex::new)
    });
    let Some(file) = &*FILE else { return };
    let mut line = format!("{pc:x} {ip:x} {body} ");
    for word in words {
        line += &format!("{:08x}", word.swap_bytes());
    }
    line.push('\n');
    let _ = file.lock().unwrap().write_all(line.as_bytes());
}
