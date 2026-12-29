//! A CALL site caches the observed target and an independently validated return
//! block. The generated code uses a constant displacement, never a guest value,
//! to load either host address. Each Dispatch owns its own cache.
use super::{Handler, counted, resolve};
use crate::{native::Cpu, pe::IMPORTS, vm::Vm, win::dll::Redirects};

pub(crate) const SLOTS: usize = 2048;

// The tier-two inline span check uses the same permission and watch tables
// as Context::span. Their storage is pinned for the entire flight.
pub(crate) const PERMISSIONS: usize = std::mem::offset_of!(super::Context, pages);
pub(crate) const ARMED: usize = std::mem::offset_of!(super::Context, armed);

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct Site {
    pub ret: u64,
    pub target: u64,
    pub handler: Option<Handler>,
    pub next: usize,
}

impl Site {
    // Mix in the next eleven bits so calls at the same offset in different
    // pages do not continually displace each other. Mirror in arm::import.
    // Always check the full tag before using the cached handler or code.
    pub(crate) fn index(ret: u64) -> usize {
        let key = if *super::options::SITES {
            ret ^ (ret >> 11)
        } else {
            ret
        };
        key as usize & (SLOTS - 1)
    }
}

#[repr(C)]
#[derive(Clone, Default, Debug, PartialEq)]
pub(crate) struct Flight {
    pub sites: usize,
    pub miss: u64,
    pub calls: u64,
    pub counter: usize,
    pub saved_vectors: u64,
    pub section: u64,
    // Checked TLS slots by the low bits of their index: the index, the value,
    // LastError and the word of the allocation bitmap.
    pub tls: [[usize; 4]; TLS],
    // A successful solo HeapAlloc pins the process pool's two ownership
    // words and validates the entire writable span until jit_leave.
    pub heap: [u64; 6],
    // Guest destination and pinned clock origin, valid only for this flight.
    pub qpc: [usize; 2],
    pub fused: bool,
    present_boundary: bool,
    /// Call sites of optimized code, valid while the flight pins Cache.
    pub lanes: usize,
    /// Last guest blocks where optimized code continued in the baseline.
    pub cold: [u64; 8],
    pub crossings: u64,
    /// The trap came from an ordered access that the guest did not align.
    pub unaligned: bool,
}

// Optimized code resumes through its own return links, so it only needs the
// handler, which every call to one target shares. A target without a handler
// sends later calls straight to the dispatcher.
#[derive(Clone, Copy, Default)]
struct Lane {
    target: u64,
    handler: Option<Handler>,
}

// Two neighbours can hold the same target.
const LANES: usize = 2048;
pub(crate) const TLS: usize = 4;

// A thread which only ever ran optimized code has no table yet. Its calls
// must miss like any other new target, or nothing would ever bind them.
static UNBOUND: [Lane; LANES] = [Lane {
    target: 0,
    handler: None,
}; LANES];

#[repr(C)]
pub(crate) struct Landing {
    stop: u64,
    ip: u64,
}

impl Landing {
    #[inline]
    pub(crate) fn new(stop: bool, ip: u64) -> Self {
        Self {
            stop: stop.into(),
            ip,
        }
    }

    pub(crate) fn split(self) -> (bool, u64) {
        (self.stop != 0, self.ip)
    }
}

/// Run a native import for optimized code. All guest state is in `cpu` and
/// the return address is on the guest stack. Declining has no effects.
pub(crate) extern "C" fn lane_import(cpu: &mut Cpu, target: u64) -> Landing {
    crate::arm::x87::region::settle(cpu);
    let decline = Landing {
        stop: 1,
        ip: target,
    };
    if cpu.jit.lanes == 0 || cpu.remaining == 0 || super::wait::suspended(cpu) {
        return decline;
    }
    let Some(ret) = cpu.fast.read(cpu.gpr[4], 8) else {
        return decline;
    };
    let ret = unsafe { ret.cast::<u64>().read_unaligned() };
    let lanes = (cpu.jit.lanes as *const Lane).wrapping_add(Lane::index(target));
    let mut lane = unsafe { *lanes };
    if lane.target != target {
        lane = unsafe { *lanes.add(1) };
        if lane.target != target {
            cpu.jit.miss = ret;
            return decline;
        }
    }
    let Some(handler) = lane.handler else {
        return decline;
    };
    let status = if cpu.jit.counter == 0 {
        handler(cpu)
    } else {
        counted(cpu, target, handler)
    };
    if status != 0 {
        return decline;
    }
    cpu.gpr[4] = cpu.gpr[4].wrapping_add(8);
    cpu.jit.calls += 1;
    cpu.remaining -= 1;
    Landing {
        stop: u64::from(cpu.dirty != 0),
        ip: ret,
    }
}

impl Lane {
    // Import addresses are consecutive multiples of 16 in a few ranges.
    fn index(target: u64) -> usize {
        2 * (((target >> 4) ^ (target >> 14) ^ (target >> 24)) as usize % (LANES / 2))
    }

    fn bind(lanes: &mut [Self], target: u64, handler: Option<Handler>) {
        let [first, second] = &mut lanes[Self::index(target)..][..2] else {
            unreachable!()
        };
        if first.target != target {
            *second = *first;
        }
        *first = Self { target, handler };
    }
}

impl Cpu {
    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    pub(crate) fn end_present_flight(&mut self) {
        // The baseline CALL stub checks dirty after committing the return
        // frame. A clean replay boundary needs the exit but preserves code.
        if self.dirty == 0 {
            self.jit.present_boundary = true;
            self.dirty = 1;
        }
    }
}

// QueryPerformanceFrequency advertises nanoseconds. Darwin provides its
// monotonic uptime directly in those units. Elsewhere it is the counter
// behind the system's own clock, without the correction from network time.
// Both the dispatcher and the JIT measure from the same process origin.
#[cfg(target_os = "macos")]
pub(crate) fn uptime_ns() -> u64 {
    unsafe extern "C" {
        fn clock_gettime_nsec_np(id: libc::clockid_t) -> u64;
    }
    unsafe { clock_gettime_nsec_np(libc::CLOCK_UPTIME_RAW) }
}

#[cfg(not(target_os = "macos"))]
#[inline]
pub(crate) fn uptime_ns() -> u64 {
    static COUNTER: std::sync::LazyLock<(u64, bool)> = std::sync::LazyLock::new(|| {
        let frequency: u64;
        unsafe {
            std::arch::asm!("mrs {}, cntfrq_el0", out(reg) frequency, options(nostack, preserves_flags));
        }
        let ecv = unsafe { libc::getauxval(libc::AT_HWCAP2) & libc::HWCAP2_ECV != 0 };
        (frequency, ecv)
    });
    let (frequency, ecv) = *COUNTER;
    let ticks: u64;
    // CNTVCTSS_EL0 orders its own read. Otherwise the barrier keeps the
    // counter from passing a load of another thread's timestamp.
    unsafe {
        if ecv {
            std::arch::asm!("mrs {}, S3_3_C14_C0_6", out(reg) ticks, options(nostack, preserves_flags));
        } else {
            std::arch::asm!("isb", "mrs {}, cntvct_el0", out(reg) ticks, options(nostack, preserves_flags));
        }
    }
    nanoseconds(ticks, frequency)
}

#[cfg(any(test, not(target_os = "macos")))]
#[inline]
fn nanoseconds(ticks: u64, frequency: u64) -> u64 {
    // Reduce the ratio before multiplying. Fall back to whole seconds
    // when even the reduced numerator would overflow.
    match frequency {
        1_000_000_000 => ticks,
        19_200_000 if ticks <= u64::MAX / 625 => ticks * 625 / 12,
        24_000_000 if ticks <= u64::MAX / 125 => ticks * 125 / 3,
        _ => ticks / frequency * 1_000_000_000 + ticks % frequency * 1_000_000_000 / frequency,
    }
}

#[inline]
pub(crate) extern "C" fn elapsed(origin: &u64) -> u64 {
    uptime_ns().saturating_sub(*origin)
}

#[cfg(test)]
#[test]
fn ticks_convert_without_overflow_or_steps_back() {
    for frequency in [19_200_000, 24_000_000, 1_000_000_000] {
        // Thirty years.
        let last = frequency * 946_080_000;
        assert_eq!(nanoseconds(last, frequency), 946_080_000_000_000_000);
        for ticks in [0, frequency - 1, last - 2] {
            let [a, b, c] = [0, 1, 2].map(|n| nanoseconds(ticks + n, frequency));
            assert!(a < b && b < c);
        }
    }
}

#[cfg(test)]
#[test]
fn fractions_of_a_counter_tick_round_down_even_after_long_uptime() {
    for (frequency, multiplier) in [
        (19_200_000, 625),
        (24_000_000, 125),
        (1_000_000_000, 1),
        (27_000_000, 1000),
    ] {
        let last = (u128::from(u64::MAX) * frequency as u128 / 1_000_000_000) as u64;
        for base in [0, frequency, u64::MAX / multiplier, last] {
            for delta in 0..=64 {
                let t = base.saturating_sub(32).saturating_add(delta).min(last);
                let exact = u128::from(t) * 1_000_000_000 / u128::from(frequency);
                assert_eq!(nanoseconds(t, frequency), exact as u64);
            }
        }
    }
}

#[cfg(test)]
#[test]
#[ignore = "ARM64 conversion latency, run alone in release mode"]
fn counter_conversion_latency() {
    use std::{hint::black_box, time::Instant};
    let divide = |t: u64, hz: u64| t / hz * 1_000_000_000 + t % hz * 1_000_000_000 / hz;
    let sample = |convert: fn(u64, u64) -> u64, hz| {
        let start = Instant::now();
        let mut t = 0;
        for i in 0..1_000_000 {
            t = convert(6_880_000_000_000 + i + (t & 15), black_box(hz));
        }
        (start.elapsed().as_nanos(), t)
    };
    for hz in [19_200_000, 24_000_000, 1_000_000_000] {
        let mut times = [[0; 2]; 9];
        for (i, pair) in times.iter_mut().enumerate() {
            let mut answers = [0; 2];
            for j in [i % 2, 1 - i % 2] {
                (pair[j], answers[j]) = sample(if j == 0 { divide } else { nanoseconds }, hz);
            }
            assert_eq!(answers[0], answers[1]);
        }
        let [old, new] = [0, 1].map(|j| {
            let mut ns = times.map(|pair| pair[j]);
            ns.sort_unstable();
            ns[4]
        });
        eprintln!("hz={hz} divide_ns={old} convert_ns={new}");
        assert!(new * 10 < old * 9);
    }
}

#[derive(Default)]
pub(crate) struct Cache {
    sites: Box<[Site]>,
    pub(super) loops: super::loops::Loops,
    redirects: Redirects,
    pending: Option<(u64, u64)>,
    touched: Box<[u64]>,
    lanes: Box<[Lane]>,
}

impl Cache {
    pub(crate) fn invalidate(&mut self) {
        // Only the owning dispatcher, or a stopped worker under the
        // world lock, can invalidate sites. Clear populated slots here so
        // native calls only need to compare the two guest addresses.
        if self.sites.is_empty() {
            return;
        }
        for (bank, dirty) in self.touched.iter_mut().enumerate() {
            let mut bits = std::mem::take(dirty);
            while bits != 0 {
                self.sites[bank * 64 + bits.trailing_zeros() as usize] = Site::default();
                bits &= bits - 1;
            }
        }
    }

    pub(crate) fn retire(&mut self, range: std::ops::Range<u64>) {
        // A loop can include up to 192 bytes before the return address.
        for (bank, dirty) in self.touched.iter_mut().enumerate() {
            let mut bits = *dirty;
            while bits != 0 {
                let i = bits.trailing_zeros();
                let site = &mut self.sites[bank * 64 + i as usize];
                if site.ret.saturating_sub(192) < range.end
                    && site.ret.saturating_add(1024) > range.start
                {
                    *site = Site::default();
                    *dirty &= !(1 << i);
                }
                bits &= bits - 1;
            }
        }
    }

    pub(crate) fn unlink(&mut self, ip: u64) {
        // Only an eviction of this particular successor can leave its cached
        // entry dangling. Translating an unrelated IP keeps hot sites warm.
        let index = Site::index(ip);
        for bank in self.sites.as_chunks_mut::<SLOTS>().0 {
            if bank[index].ret == ip {
                bank[index] = Site::default();
            }
        }
    }

    fn redirects(&mut self, redirects: &Redirects) {
        if self.redirects.follow(redirects) {
            self.lanes.fill(Lane::default());
            self.invalidate();
        }
    }

    pub(crate) fn enter_lanes(&self, cpu: &mut Cpu, stats: bool) {
        let lanes = if self.lanes.is_empty() {
            UNBOUND.as_ptr()
        } else {
            self.lanes.as_ptr()
        };
        cpu.jit.lanes = lanes as usize;
        if stats {
            cpu.jit.counter = counted as *const () as usize;
        }
    }

    pub(crate) fn enter(&self, cpu: &mut Cpu, enabled: bool, stats: bool) {
        if !enabled || self.sites.is_empty() {
            return;
        }
        cpu.jit.sites = self.sites.as_ptr() as usize;
        if stats {
            cpu.jit.counter = counted as *const () as usize;
        }
    }
}

impl Vm<'_> {
    #[inline]
    pub(in crate::vm) fn prepare_imports(&mut self) -> bool {
        let enabled = self.jit_enabled();
        let pending = self.table.imports.pending.take();
        if enabled {
            self.table.imports.redirects(&self.sys.libraries.redirects);
            if let Some((ret, target)) = pending {
                self.bind_call(ret, target);
            }
        }
        if enabled && self.table.imports.sites.is_empty() {
            self.cpu.fast.attach(&self.image);
        }
        enabled && !self.table.imports.sites.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn test_tier2_imports(&mut self) {
        self.fast
            .prepare(&mut self.cpu, &mut self.sys, &mut self.image);
        self.cpu.fast.solo = true;
    }

    // Tier two embeds a resolved image import, so a DLL redirection or
    // instrumentation must route through the ordinary dispatcher.
    pub(in crate::vm) fn tier2_imports_enabled(&self) -> bool {
        self.jit_enabled()
            && !self.instrumented()
            && self.sys.libraries.redirects.iter().all(|&p| p == 0)
    }

    pub(in crate::vm) fn jit_enabled(&self) -> bool {
        self.chain
            && !cfg!(black_inventory)
            && !self.trace
            && !self.api_trace
            && self.profile.is_none()
            && self.recent.is_none()
            && self.benchmark.is_none()
            && !self.sys.sync.wake
            && !self.sys.sync.yielding
            && !self.sys.sync.deliver_apcs
            && !self.sys.sync.once_callback
            && self.sys.sync.pending.is_none()
            && self.sys.windows.pending.is_none()
            && self.sys.libraries.pending.is_none()
    }

    #[inline]
    pub(in crate::vm) fn jit_leave(&mut self, ip: u64) {
        let flight = std::mem::take(&mut self.cpu.jit);
        self.calls += flight.calls;
        if flight.calls != 0 && self.cpu.dirty != 0 && !flight.present_boundary {
            self.table.imports.unlink(ip);
        }
        // The ordinary handler may invalidate all code links. Wait until it
        // has finished before validating and installing the continuation.
        if flight.miss != 0
            && self.cpu.dirty == 0
            && self.cpu.trap == 0
            && (ip >= IMPORTS || !self.sys.libraries.redirects.is_empty())
            && self.jit_enabled()
        {
            self.table.imports.pending = Some((flight.miss, ip));
        }
    }

    fn handler(&self, ip: u64) -> Option<Handler> {
        let redirects = &self.sys.libraries.redirects;
        if ip < IMPORTS {
            // A loader may have replaced the IAT entry with the DLL address.
            let index = redirects.iter().position(|&p| p != 0 && p == ip)?;
            return super::crt::redirected(self.image.imports.get(&(IMPORTS + index as u64 * 16))?);
        }
        let name = self
            .image
            .imports
            .get(&ip)
            .or_else(|| self.sys.functions.get(&ip))?;
        if ip.is_multiple_of(16)
            && redirects
                .get(((ip - IMPORTS) >> 4) as usize)
                .is_some_and(|&p| p != 0)
        {
            // A register may still contain the old import token.
            return super::crt::redirected(name);
        }
        resolve(name)
    }

    #[cold]
    fn bind_call(&mut self, ret: u64, target: u64) {
        let handler = self.handler(target);
        if self.scheduler.concurrent && crate::jit2::parallel() {
            let lanes = &mut self.table.imports.lanes;
            if lanes.is_empty() {
                *lanes = vec![Lane::default(); LANES].into_boxed_slice();
            }
            Lane::bind(lanes, target, handler);
        }
        let Some(handler) = handler else {
            return;
        };
        let Some(block) = self.cache.get(&ret) else {
            return;
        };
        // A packed, speculative successor has not necessarily been executed yet.
        // Validate it exactly as for dispatch, even when the call itself is hot.
        if !self
            .image
            .code(ret)
            .is_ok_and(|bytes| bytes.starts_with(&block.bytes))
        {
            return;
        }
        // The continuation can enter this block without a dispatch,
        // including after a remap at the same guest address.
        if !self
            .table
            .track(&self.image, ret..ret + block.bytes.len() as u64)
        {
            return;
        }
        let instrumented = self.instrumented();
        let cache = &mut self.table.imports;
        let mut index = Site::index(ret);
        if cache.sites.is_empty() {
            let size = if *super::options::SITE_PAIRS {
                2 * SLOTS
            } else {
                SLOTS
            };
            cache.sites = vec![Site::default(); size].into_boxed_slice();
            cache.touched = vec![0; size / 64].into_boxed_slice();
        }
        // Keep an installed continuation at its original index. Moving it
        // could redirect a loop stub whose plan belongs to that index.
        let first = &cache.sites[index];
        if cache.sites.len() > SLOTS
            && first.handler.is_some()
            && (first.ret != ret || first.target != target)
        {
            index += SLOTS;
        }
        let mut next = block.code.address();
        let concurrent_section = self.scheduler.concurrent
            && super::kernel::resolve("kernel32.dll!LeaveCriticalSection")
                .is_some_and(|h| std::ptr::fn_addr_eq(h, handler));
        if !self.split_stores
            && (self.scheduler.created == 0 || concurrent_section)
            && (!instrumented || concurrent_section)
            && !crate::arm::diagnostic_fences()
        {
            next = cache.loops.continuation(
                index,
                &self.image,
                &mut self.pages,
                ret,
                target,
                handler,
                next,
                &cache.sites,
            );
        }
        cache.touched[index / 64] |= 1 << (index % 64);
        cache.sites[index] = Site {
            ret,
            target,
            handler: Some(handler),
            next,
        };
    }
}

#[cfg(test)]
mod tests;
