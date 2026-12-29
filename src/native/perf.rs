//! Host CPU sampler, enabled with `BLACK_PERF=1`.
//!
//! `ITIMER_PROF` counts the CPU time of the whole process and the kernel
//! delivers each expiry to the thread that consumed it, so idle threads are
//! never interrupted. The handler only reads the interrupted registers,
//! resolves a translated PC through the fault registry (lock-free), walks the
//! host frame chain inside known stack bounds and claims one ring slot. A
//! writer thread aggregates samples per window, symbolizes native PCs with
//! dladdr and appends compact text records to `black.perf`. Guest addresses
//! are resolved by the VM thread at frame windows and at exit, where the
//! module tables are available. Nothing changes on any path when disabled.
//!
//! Format (`tools/prof` reads it):
//! `black-perf 1 ...` header, `S id tid gtid kind guest pc lr frames...`
//! interned stacks, `W start end cpu_us samples dropped id:n...` windows,
//! `N pc module+offset symbol` native symbols, `G ip site function` guest
//! symbols, `I id words` the four instructions of a translated stack that end
//! at its pc, `A ts tid ip rcx rdx r8 r9 r10 r11 stack...` the registers and
//! the top of the guest stack of a sample inside `BLACK_PERF_AT`, `T tid name`
//! thread names and `E ...` at a clean end.
//! Addresses and timestamps are hexadecimal, `kind` is 0 native, 1 tier one
//! and 2 tier two.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::io::Write as _;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const DEPTH: usize = 30;
const SLOTS: usize = 8192;
/// Volatile guest registers and words of the guest stack of a watched sample.
const REGISTERS: usize = 6;
const WORDS: usize = 192;
const WINDOW: Duration = Duration::from_secs(1);
const DRAIN: Duration = Duration::from_millis(10);
const ITIMER_PROF: libc::c_int = 2;

static ENABLED: AtomicBool = AtomicBool::new(false);
/// Ticks spent inside the signal handler, to report the profiler's own cost.
static HANDLER: AtomicU64 = AtomicU64::new(0);

pub(crate) fn enabled() -> bool {
    ENABLED.load(Relaxed)
}

#[repr(C)]
struct Sample {
    seq: AtomicU64,
    ts: u64,
    tid: u32,
    gtid: u32,
    kind: u32,
    depth: u32,
    guest: u64,
    pc: u64,
    lr: u64,
    frames: [u64; DEPTH],
    watched: bool,
    registers: [u64; REGISTERS],
    stack: [u64; WORDS],
}

/// `BLACK_PERF_AT=START-END,...`: guest ranges in hexadecimal whose tier two
/// samples also keep who called them and with what.
static WATCHED: OnceLock<Vec<(u64, u64)>> = OnceLock::new();

fn ranges(text: &str) -> Vec<(u64, u64)> {
    let number = |s: &str| u64::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok();
    text.split(',')
        .filter_map(|r| r.split_once('-'))
        .filter_map(|(a, b)| Some((number(a)?, number(b)?)))
        .collect()
}

/// Whether an address lies between the ends of what is watched.
fn code(address: u64) -> bool {
    WATCHED.get().is_some_and(|w| {
        let low = w.iter().map(|r| r.0 >> 32).min();
        let high = w.iter().map(|r| r.1 >> 32).max();
        low.is_some_and(|l| address >> 32 >= l) && high.is_some_and(|h| address >> 32 <= h)
    })
}

/// Copy guest stack without faulting: the address comes from a register that
/// was interrupted anywhere. Returns zeros where it cannot be read.
fn peek(address: u64) -> [u64; WORDS] {
    let mut words = [0; WORDS];
    #[cfg(target_os = "android")]
    unsafe {
        let bytes = size_of_val(&words);
        let to = libc::iovec {
            iov_base: words.as_mut_ptr().cast(),
            iov_len: bytes,
        };
        let from = libc::iovec {
            iov_base: address as *mut libc::c_void,
            iov_len: bytes,
        };
        libc::process_vm_readv(libc::getpid(), &to, 1, &from, 1, 0);
    }
    #[cfg(not(target_os = "android"))]
    let _ = (address, &mut words);
    words
}

/// Bounded multi-producer queue (Vyukov). Producers are signal handlers, so
/// a full ring drops the sample instead of waiting.
struct Ring {
    head: AtomicUsize,
    tail: AtomicUsize,
    dropped: AtomicU64,
    slots: Box<[Sample]>,
}

static RING: OnceLock<Ring> = OnceLock::new();

/// Sorted host stack ranges `[low, high)` published by the writer. Old tables
/// stay alive because a handler may still be reading them.
#[cfg_attr(target_vendor = "apple", allow(dead_code))]
static STACKS: AtomicPtr<Vec<(u64, u64)>> = AtomicPtr::new(std::ptr::null_mut());

#[inline(always)]
fn ticks() -> u64 {
    let t: u64;
    unsafe { std::arch::asm!("mrs {}, cntvct_el0", out(reg) t, options(nomem, nostack)) };
    t
}

fn frequency() -> u64 {
    let f: u64;
    unsafe { std::arch::asm!("mrs {}, cntfrq_el0", out(reg) f, options(nomem, nostack)) };
    f
}

/// The clock of timeline.rs, to find its moments in the samples.
pub(crate) fn monotonic_us() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    now.tv_sec as u64 * 1_000_000 + now.tv_nsec as u64 / 1000
}

pub(crate) fn thread_id() -> u32 {
    #[cfg(target_vendor = "apple")]
    {
        let mut id = 0u64;
        unsafe { libc::pthread_threadid_np(0 as libc::pthread_t, &mut id) };
        id as u32
    }
    #[cfg(not(target_vendor = "apple"))]
    unsafe {
        libc::gettid() as u32
    }
}

/// Stack range of the interrupted thread, or None outside a known stack.
fn bounds(sp: u64) -> Option<(u64, u64)> {
    #[cfg(target_vendor = "apple")]
    unsafe {
        let me = libc::pthread_self();
        let high = libc::pthread_get_stackaddr_np(me) as u64;
        let low = high.checked_sub(libc::pthread_get_stacksize_np(me) as u64)?;
        (low..high).contains(&sp).then_some((sp, high))
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        let table = unsafe { STACKS.load(Acquire).as_ref()? };
        let i = table
            .partition_point(|&(low, _)| low <= sp)
            .checked_sub(1)?;
        let (_, high) = table[i];
        (sp < high).then_some((sp, high))
    }
}

unsafe extern "C" fn on_sample(_: libc::c_int, _: *mut libc::siginfo_t, raw: *mut libc::c_void) {
    let Some(ring) = RING.get() else { return };
    if raw.is_null() {
        return;
    }
    let errno = std::io::Error::last_os_error().raw_os_error();
    unsafe {
        let ctx = &*raw.cast::<libc::ucontext_t>();
        #[cfg(target_vendor = "apple")]
        let (pc, sp, fp, lr) = {
            let s = &(*ctx.uc_mcontext).__ss;
            (s.__pc, s.__sp, s.__fp, s.__lr)
        };
        #[cfg(not(target_vendor = "apple"))]
        let (pc, sp, fp, lr) = {
            let m = &ctx.uc_mcontext;
            (m.pc, m.sp, m.regs[29], m.regs[30])
        };
        let entry = ticks();
        let Some(pos) = ring.reserve(ring.head.load(Relaxed)) else {
            ring.dropped.fetch_add(1, Relaxed);
            HANDLER.fetch_add(ticks() - entry, Relaxed);
            restore(errno);
            return;
        };
        let slot = &ring.slots[pos % SLOTS];
        let s = std::ptr::from_ref(slot).cast_mut();
        (*s).ts = ticks();
        (*s).tid = thread_id();
        (*s).gtid = super::faults::guest_thread();
        (*s).pc = pc;
        (*s).lr = lr;
        (*s).depth = 0;
        (*s).watched = false;
        if let Some((ip, tier2)) = super::faults::translated(pc as usize) {
            // Translated code uses x29 and x30 as guest registers.
            (*s).kind = 1 + tier2 as u32;
            (*s).guest = ip;
            (*s).lr = 0;
            // The interrupted instruction and the three before it. The rest
            // of this page is mapped, because the thread is running from it.
            let words = if pc & 0xfff >= 12 {
                ((pc - 12) as *const [u64; 2]).read_unaligned()
            } else {
                [0; 2]
            };
            (*s).frames[0] = words[0];
            (*s).frames[1] = words[1];
            if tier2
                && WATCHED
                    .get()
                    .is_some_and(|w| w.iter().any(|&(a, b)| (a..b).contains(&ip)))
            {
                // docs/jit2.md: RCX to R11 live in x9 to x14, RSP in x20 and
                // the base of guest memory in x27.
                #[cfg(target_vendor = "apple")]
                let x = |n: usize| (*ctx.uc_mcontext).__ss.__x[n];
                #[cfg(not(target_vendor = "apple"))]
                let x = |n: usize| ctx.uc_mcontext.regs[n];
                (*s).watched = true;
                (*s).registers = std::array::from_fn(|i| x(9 + i));
                (*s).stack = peek(x(20).wrapping_add(x(27)));
            }
        } else {
            (*s).kind = 0;
            (*s).guest = 0;
            if let Some((low, high)) = bounds(sp) {
                let mut frame = fp;
                let mut depth = 0;
                while depth < DEPTH
                    && frame >= low
                    && frame.is_multiple_of(16)
                    && frame.checked_add(16).is_some_and(|end| end <= high)
                {
                    let next = (frame as *const u64).read();
                    let ret = (frame as *const u64).add(1).read();
                    if ret < 4096 {
                        break;
                    }
                    (*s).frames[depth] = ret & 0x0000_ffff_ffff_ffff;
                    depth += 1;
                    if next <= frame {
                        break;
                    }
                    frame = next;
                }
                (*s).depth = depth as u32;
            }
        }
        slot.seq.store(pos as u64 + 1, Release);
        HANDLER.fetch_add(ticks() - entry, Relaxed);
    }
    restore(errno);
}

fn restore(errno: Option<i32>) {
    if let Some(e) = errno {
        #[cfg(target_vendor = "apple")]
        unsafe {
            *libc::__error() = e
        };
        #[cfg(target_os = "android")]
        unsafe {
            *libc::__errno() = e
        };
        #[cfg(all(not(target_vendor = "apple"), not(target_os = "android")))]
        unsafe {
            *libc::__errno_location() = e
        };
    }
}

impl Ring {
    fn new() -> Self {
        let slots = (0..SLOTS)
            .map(|i| Sample {
                seq: AtomicU64::new(i as u64),
                ts: 0,
                tid: 0,
                gtid: 0,
                kind: 0,
                depth: 0,
                guest: 0,
                pc: 0,
                lr: 0,
                frames: [0; DEPTH],
                watched: false,
                registers: [0; REGISTERS],
                stack: [0; WORDS],
            })
            .collect();
        Self {
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
            dropped: AtomicU64::new(0),
            slots,
        }
    }

    /// A profiling tick can interrupt several cores at once. A lost race
    /// for the same position does not mean the queue is full. Retry at the
    /// new head, but never wait for the consumer inside a signal handler.
    #[inline]
    fn reserve(&self, mut pos: usize) -> Option<usize> {
        for _ in 0..8 {
            if self.slots[pos % SLOTS].seq.load(Acquire) != pos as u64 {
                let next = self.head.load(Relaxed);
                if next == pos {
                    return None;
                }
                pos = next;
                continue;
            }
            match self.head.compare_exchange(pos, pos + 1, AcqRel, Relaxed) {
                Ok(_) => return Some(pos),
                Err(next) => pos = next,
            }
        }
        None
    }

    /// Single consumer: the writer thread.
    fn pop(&self, mut f: impl FnMut(&Sample)) {
        loop {
            let pos = self.tail.load(Relaxed);
            let slot = &self.slots[pos % SLOTS];
            if slot.seq.load(Acquire) != pos as u64 + 1 {
                return;
            }
            f(slot);
            slot.seq.store((pos + SLOTS) as u64, Release);
            self.tail.store(pos + 1, Relaxed);
        }
    }
}

#[derive(Hash, PartialEq, Eq)]
struct Key {
    tid: u32,
    gtid: u32,
    kind: u32,
    guest: u64,
    pc: u64,
    lr: u64,
    frames: Vec<u64>,
}

struct Writer {
    out: std::io::BufWriter<std::fs::File>,
    stacks: HashMap<Key, u32>,
    counts: HashMap<u32, u32>,
    native: HashSet<u64>,
    guest: HashSet<u64>,
    threads: HashSet<u32>,
    start: u64,
    cpu: (u64, u64),
    samples: u64,
    dropped: u64,
}

/// Guest addresses waiting for the VM thread, and its resolved lines.
static PENDING: Mutex<Vec<u64>> = Mutex::new(Vec::new());
static RESOLVED: Mutex<Vec<String>> = Mutex::new(Vec::new());
static STOP: AtomicBool = AtomicBool::new(false);
static WRITER: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);

/// CPU time of the calling thread in microseconds.
fn thread_cpu_us() -> u64 {
    let mut t: libc::timespec = unsafe { std::mem::zeroed() };
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    t.tv_sec as u64 * 1_000_000 + t.tv_nsec as u64 / 1000
}

/// Process user and system CPU time in microseconds.
fn cpu_us() -> (u64, u64) {
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
    let us = |t: libc::timeval| t.tv_sec as u64 * 1_000_000 + t.tv_usec as u64;
    (us(u.ru_utime), us(u.ru_stime))
}

impl Writer {
    fn take(&mut self, s: &Sample) {
        if s.watched {
            let mut line = format!("A {:x} {} {:x}", s.ts, s.tid, s.guest);
            for word in &s.registers {
                write!(line, " {word:x}").unwrap();
            }
            // Only what can be a return address: the rest is data of the game.
            for word in s.stack.iter().filter(|&&w| code(w)) {
                write!(line, " {word:x}").unwrap();
            }
            let _ = writeln!(self.out, "{line}");
        }
        let depth = (s.depth as usize).min(DEPTH);
        let key = Key {
            tid: s.tid,
            gtid: s.gtid,
            kind: s.kind,
            guest: s.guest,
            pc: s.pc & 0x0000_ffff_ffff_ffff,
            lr: s.lr & 0x0000_ffff_ffff_ffff,
            frames: s.frames[..depth].to_vec(),
        };
        let next = self.stacks.len() as u32;
        let id = match self.stacks.get(&key) {
            Some(&id) => id,
            None => {
                let mut line = format!(
                    "S {next} {} {} {} {:x} {:x} {:x}",
                    key.tid, key.gtid, key.kind, key.guest, key.pc, key.lr
                );
                for f in &key.frames {
                    write!(line, " {f:x}").unwrap();
                }
                let _ = writeln!(self.out, "{line}");
                if key.kind == 0 {
                    for pc in [key.pc, key.lr]
                        .into_iter()
                        .chain(key.frames.iter().copied())
                    {
                        self.symbol(pc);
                    }
                } else {
                    let [a, b] = [s.frames[0], s.frames[1]];
                    let _ = writeln!(self.out, "I {next} {a:x} {b:x}");
                    if self.guest.insert(key.guest) {
                        PENDING.lock().unwrap().push(key.guest);
                    }
                }
                if self.threads.insert(key.tid) {
                    self.thread(key.tid);
                }
                self.stacks.insert(key, next);
                next
            }
        };
        // Keep the actual sample tick, not the time the writer drained it.
        crate::recorder::emit(70, id as u64, s.tid.into(), s.ts, s.gtid.into(), s.guest);
        *self.counts.entry(id).or_default() += 1;
        self.samples += 1;
    }

    fn symbol(&mut self, pc: u64) {
        if pc == 0 || !self.native.insert(pc) {
            return;
        }
        let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
        // The return address may be one past a tail call; look up pc - 1.
        if unsafe { libc::dladdr((pc.saturating_sub(1)) as *const libc::c_void, &mut info) } == 0
            || info.dli_fname.is_null()
        {
            let _ = writeln!(self.out, "N {pc:x} ? ?");
            return;
        }
        let file = unsafe { std::ffi::CStr::from_ptr(info.dli_fname) }.to_string_lossy();
        let module = file.rsplit('/').next().unwrap_or(&file).replace(' ', "_");
        let offset = pc.wrapping_sub(info.dli_fbase as u64);
        let symbol = if info.dli_sname.is_null() {
            "?".to_string()
        } else {
            let name = unsafe { std::ffi::CStr::from_ptr(info.dli_sname) }.to_string_lossy();
            format!("{name}+{:#x}", pc.wrapping_sub(info.dli_saddr as u64))
        };
        let _ = writeln!(self.out, "N {pc:x} {module}+{offset:#x} {symbol}");
    }

    fn thread(&mut self, tid: u32) {
        #[cfg(not(target_vendor = "apple"))]
        if let Ok(name) = std::fs::read_to_string(format!("/proc/self/task/{tid}/comm")) {
            let name = name.trim().replace(' ', "_");
            let _ = writeln!(self.out, "T {tid} {name}");
        }
        #[cfg(target_vendor = "apple")]
        unsafe {
            // PROC_PIDTHREADID64INFO takes the 64-bit thread id; samples keep
            // its low 32 bits, which are unique within one run.
            let mut info: libc::proc_threadinfo = std::mem::zeroed();
            let size = size_of::<libc::proc_threadinfo>() as libc::c_int;
            if libc::proc_pidinfo(
                libc::getpid(),
                15,
                u64::from(tid),
                (&raw mut info).cast(),
                size,
            ) == size
            {
                let name = std::ffi::CStr::from_ptr(info.pth_name.as_ptr()).to_string_lossy();
                if !name.is_empty() {
                    let _ = writeln!(self.out, "T {tid} {}", name.replace(' ', "_"));
                }
            }
        }
    }

    fn window(&mut self, now: u64) {
        let dropped = RING.get().map_or(0, |r| r.dropped.swap(0, Relaxed));
        self.dropped += dropped;
        let cpu = cpu_us();
        let mut counts: Vec<_> = self.counts.drain().collect();
        counts.sort_unstable();
        let total: u32 = counts.iter().map(|c| c.1).sum();
        let mut line = format!(
            "W {:x} {now:x} {} {} {total} {dropped}",
            self.start,
            cpu.0 - self.cpu.0,
            cpu.1 - self.cpu.1
        );
        // The profiler's own cost so far: handler ticks and writer CPU.
        let cost = format!(
            "C {now:x} handler_ticks={} writer_us={}",
            HANDLER.load(Relaxed),
            thread_cpu_us()
        );
        for (id, n) in counts {
            write!(line, " {id}:{n}").unwrap();
        }
        let _ = writeln!(self.out, "{line}");
        let _ = writeln!(self.out, "{cost}");
        for resolved in std::mem::take(&mut *RESOLVED.lock().unwrap()) {
            let _ = writeln!(self.out, "{resolved}");
        }
        let _ = self.out.flush();
        self.start = now;
        self.cpu = cpu;
    }
}

#[cfg(not(target_vendor = "apple"))]
fn refresh_stacks(last: &mut Vec<(u64, u64)>) {
    let Ok(maps) = std::fs::read_to_string("/proc/self/maps") else {
        return;
    };
    let mut table: Vec<(u64, u64)> = maps
        .lines()
        .filter(|l| {
            l.ends_with("[stack]") || l.contains("stack_and_tls:") || l.contains("[anon:stack")
        })
        .filter_map(|l| {
            let (range, _) = l.split_once(' ')?;
            let (a, b) = range.split_once('-')?;
            Some((
                u64::from_str_radix(a, 16).ok()?,
                u64::from_str_radix(b, 16).ok()?,
            ))
        })
        .collect();
    table.sort_unstable();
    if table != *last {
        *last = table.clone();
        // Leak the previous table: a handler may still hold it.
        STACKS.store(Box::into_raw(Box::new(table)), Release);
    }
}

fn run(mut w: Writer, ring: &'static Ring) {
    #[cfg(not(target_vendor = "apple"))]
    let mut stacks = Vec::new();
    #[cfg(not(target_vendor = "apple"))]
    refresh_stacks(&mut stacks);
    let freq = frequency();
    // Short windows tell what ran during one slow frame.
    let window = std::env::var("BLACK_PERF_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .map_or(WINDOW, Duration::from_millis);
    let window = window.as_secs_f64() * freq as f64;
    #[cfg(not(target_vendor = "apple"))]
    let mut looked = ticks();
    loop {
        let stop = STOP.load(Acquire);
        ring.pop(|s| w.take(s));
        let now = ticks();
        if stop || (now - w.start) as f64 >= window {
            w.window(now);
            #[cfg(not(target_vendor = "apple"))]
            if now - looked >= freq {
                looked = now;
                refresh_stacks(&mut stacks);
            }
        }
        if stop {
            let _ = writeln!(
                w.out,
                "E {now:x} samples={} dropped={} stacks={}",
                w.samples,
                w.dropped,
                w.stacks.len()
            );
            let _ = w.out.flush();
            return;
        }
        std::thread::sleep(DRAIN);
    }
}

/// Start sampling when `BLACK_PERF` is set. Call once, early in `main`.
pub fn init() {
    let Some(mode) = std::env::var_os("BLACK_PERF") else {
        return;
    };
    if mode == "0" || ENABLED.load(Relaxed) {
        return;
    }
    // Frame windows (FPS, frame time, record/execute/publish) come from the
    // load statistics. Set before any other thread exists.
    if std::env::var_os("BLACK_LOAD_STATS").is_none() {
        unsafe { std::env::set_var("BLACK_LOAD_STATS", "1") };
    }
    let hz: u64 = std::env::var("BLACK_PERF_HZ")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&v| (1..=10_000).contains(&v))
        .unwrap_or(997);
    if let Ok(text) = std::env::var("BLACK_PERF_AT") {
        let _ = WATCHED.set(ranges(&text));
    }
    let dir =
        std::env::var_os("BLACK_PERF_DIR").map_or_else(|| ".".into(), std::path::PathBuf::from);
    start(&dir.join("black.perf"), hz);
}

fn start(path: &std::path::Path, hz: u64) {
    let file = match std::fs::File::create(path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("black-perf: cannot create {}: {e}", path.display());
            return;
        }
    };
    let ring = RING.get_or_init(Ring::new);
    let mut out = std::io::BufWriter::with_capacity(1 << 16, file);
    // On Android /proc/self/exe is the linker; ask the loader instead.
    let (base, exe) = {
        let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
        unsafe { libc::dladdr(start as *const libc::c_void, &mut info) };
        let exe = if info.dli_fname.is_null() {
            String::new()
        } else {
            unsafe { std::ffi::CStr::from_ptr(info.dli_fname) }
                .to_string_lossy()
                .into_owned()
        };
        (info.dli_fbase as u64, exe)
    };
    let size = std::fs::metadata(&exe).map_or(0, |m| m.len());
    let _ = writeln!(
        out,
        "black-perf 1 hz={hz} pid={} freq={} start={:x} mono_us={} base={base:x} os={} exe_size={size} exe={}",
        std::process::id(),
        frequency(),
        ticks(),
        monotonic_us(),
        std::env::consts::OS,
        exe.replace(' ', "%20")
    );
    let writer = Writer {
        out,
        stacks: HashMap::new(),
        counts: HashMap::new(),
        native: HashSet::new(),
        guest: HashSet::new(),
        threads: HashSet::new(),
        start: ticks(),
        cpu: cpu_us(),
        samples: 0,
        dropped: 0,
    };
    ENABLED.store(true, Release);
    let handle = std::thread::Builder::new()
        .name("black-perf".into())
        .spawn(move || run(writer, ring))
        .expect("black-perf writer");
    *WRITER.lock().unwrap() = Some(handle);
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_sample as *const () as usize;
        action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART | libc::SA_ONSTACK;
        libc::sigemptyset(&mut action.sa_mask);
        if libc::sigaction(libc::SIGPROF, &action, std::ptr::null_mut()) != 0 {
            eprintln!("black-perf: sigaction failed");
            return;
        }
        let usec = (1_000_000 / hz).max(1) as libc::suseconds_t;
        let interval = libc::timeval {
            tv_sec: 0,
            tv_usec: usec,
        };
        let timer = libc::itimerval {
            it_interval: interval,
            it_value: interval,
        };
        if libc::setitimer(ITIMER_PROF, &timer, std::ptr::null_mut()) != 0 {
            eprintln!("black-perf: setitimer failed");
            return;
        }
    }
    eprintln!("black-perf hz={hz} file={}", path.display());
}

/// Guest addresses seen by the writer that still need a name. Never blocks.
pub(crate) fn take_pending() -> Vec<u64> {
    if !enabled() {
        return Vec::new();
    }
    PENDING
        .try_lock()
        .map(|mut p| std::mem::take(&mut *p))
        .unwrap_or_default()
}

/// Lines `G ip site function` produced by the VM thread.
pub(crate) fn resolved(mut lines: Vec<String>) {
    if !lines.is_empty() {
        RESOLVED.lock().unwrap().append(&mut lines);
    }
}

/// Stop the timer and flush everything. Safe to call more than once.
pub fn finish() {
    if !ENABLED.swap(false, AcqRel) {
        return;
    }
    unsafe {
        let zero = libc::itimerval {
            it_interval: libc::timeval {
                tv_sec: 0,
                tv_usec: 0,
            },
            it_value: libc::timeval {
                tv_sec: 0,
                tv_usec: 0,
            },
        };
        libc::setitimer(ITIMER_PROF, &zero, std::ptr::null_mut());
    }
    STOP.store(true, Release);
    if let Some(handle) = WRITER.lock().unwrap().take() {
        let _ = handle.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_ticks_retry_but_a_full_queue_does_not_advance() {
        let ring = Ring::new();
        assert_eq!(ring.reserve(0), Some(0));
        // A second handler saw the same head before the first published.
        assert_eq!(ring.reserve(0), Some(1));
        ring.slots[0].seq.store(1, Release);
        // A third handler sees the first sample already published.
        assert_eq!(ring.reserve(0), Some(2));
        for i in 3..SLOTS {
            assert_eq!(ring.reserve(i), Some(i));
        }
        assert_eq!(ring.reserve(SLOTS), None);
        let mut count = 0;
        ring.pop(|_| count += 1);
        assert_eq!(count, 1);
        assert_eq!(ring.reserve(SLOTS), Some(SLOTS));
        assert_eq!(ring.reserve(SLOTS + 1), None);
    }

    #[inline(never)]
    fn spin(until: std::time::Instant) -> u64 {
        let mut x = 1u64;
        while std::time::Instant::now() < until {
            for _ in 0..1000 {
                x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(1));
            }
        }
        x
    }

    #[test]
    fn watched_ranges_are_hexadecimal_pairs() {
        assert_eq!(
            ranges("143ac8e70-143ac8f80, 0x10-0x20,bad,1-"),
            [(0x143ac8e70, 0x143ac8f80), (0x10, 0x20)]
        );
        assert!(ranges("").is_empty());
    }

    // Process-wide SIGPROF: run alone with `cargo test perf -- --ignored`.
    #[test]
    #[ignore]
    fn samples_attribute_cpu_to_the_spinning_function() {
        let dir = std::env::temp_dir().join(format!("black-perf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("black.perf");
        start(&path, 997);
        assert!(enabled());
        std::hint::black_box(spin(
            std::time::Instant::now() + Duration::from_millis(1500),
        ));
        finish();
        let text = std::fs::read_to_string(&path).unwrap();
        let end = text
            .lines()
            .find(|l| l.starts_with("E "))
            .expect("end record");
        let samples: u64 = end.split_whitespace().nth(2).unwrap()[8..].parse().unwrap();
        assert!(samples >= 100, "{end}");
        let spin = spin as fn(std::time::Instant) -> u64 as usize as u64;
        let hits = text
            .lines()
            .filter(|l| l.starts_with("S "))
            .filter(|l| {
                let pc = u64::from_str_radix(l.split_whitespace().nth(6).unwrap(), 16).unwrap();
                (spin..spin + 4096).contains(&pc)
            })
            .count();
        assert!(hits > 0, "no sample inside spin()");
        assert!(text.lines().any(|l| l.starts_with("W ")));
        assert!(text.lines().any(|l| l.starts_with("C ")));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
