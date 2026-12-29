// The mixer and translator run synchronously on guest workers. Do not pin
// AAudio's own callback or create a separate scheduling class for it.
fn speed_range(cpus: &[(usize, u32)]) -> Option<(u32, u32)> {
    let low = cpus.iter().map(|&(_, f)| f).min()?;
    let high = cpus.iter().map(|&(_, f)| f).max()?;
    if low == 0 || high - low < high / 10 {
        return None;
    }
    Some((low, high))
}

fn performance_cluster(cpus: &[(usize, u32)]) -> Option<Vec<usize>> {
    let (low, high) = speed_range(cpus)?;
    // Include prime and big cores, avoiding a single prime-core bottleneck.
    let cutoff = low + (high - low) / 3;
    let cores: Vec<_> = cpus
        .iter()
        .filter(|(_, f)| *f > cutoff)
        .map(|&(i, _)| i)
        .collect();
    (cores.len() >= 2).then_some(cores)
}

// Require exactly two speed classes. The performance cluster alone can
// also include cores of different speeds on a three-cluster chip.
fn has_six_plus_two(cpus: &[(usize, u32)]) -> bool {
    let Some((low, high)) = speed_range(cpus) else {
        return false;
    };
    let count = |clock| cpus.iter().filter(|&&(_, f)| f == clock).count();
    cpus.len() == 8 && count(low) == 6 && count(high) == 2
}

// Vendor power modes can cap the prime cores far below the other cluster. In
// one game a prime core at 2.44 GHz still did a third more work than the others
// at 3.5 GHz, without heating the GPU. In another, held at 1.5 GHz against 2.5,
// its two busiest threads took 3 percent less of the frame on the others, which
// kernel threads interrupt less. Hysteresis avoids going back and forth.
fn leave_prime(left: bool, prime_cap: u32, rest_cap: u32) -> bool {
    let (prime, rest) = (u64::from(prime_cap), u64::from(rest_cap));
    if prime == 0 || rest == 0 {
        return false;
    }
    if left {
        rest * 10 > prime * 15
    } else {
        rest * 10 > prime * 16
    }
}

// A fixed split can leave work queued on one cluster while a thread on
// the other waits for it. At three quarters of the allowed CPU capacity,
// let Android balance the load around the graphics queue. Return to ranking
// threads below five eighths so one uneven sample doesn't move everyone.
fn crowded(was: bool, cores: usize, used: u64, wall: u64) -> bool {
    if cores < 4 || wall == 0 {
        return false;
    }
    let capacity = u128::from(wall) * cores as u128;
    u128::from(used) * 8 >= capacity * if was { 5 } else { 6 }
}

struct Hot {
    tid: i32,
    /// Percent of the wall time on a core. The main thread counts as 200.
    load: u32,
    fast: bool,
    /// Records graphics commands or submits them to the driver.
    graphics: bool,
    /// Checks since it last reported its load. A sleeping thread reports nothing.
    idle: u8,
}

// One loaded thread per fast core: a third one only makes the others wait. The
// thread that already has the core keeps it unless another is clearly busier.
fn arrange(
    threads: &mut [Hot],
    cores: usize,
    refresh: bool,
    added: Option<i32>,
    mut bind: impl FnMut(&Hot) -> bool,
) -> bool {
    threads.sort_by_key(|t| std::cmp::Reverse(t.load * if t.fast { 5 } else { 4 }));
    let mut bound = true;
    for (i, t) in threads.iter_mut().enumerate() {
        let fast = i < cores;
        if refresh || t.fast != fast || added == Some(t.tid) {
            t.fast = fast;
            bound &= bind(t);
        }
    }
    bound
}

/// Where the loaded threads go.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    /// As many as there are prime cores go there, the others to the rest.
    Prime,
    /// The main thread alone has the prime cores.
    One,
    /// None has a prime core.
    Rest,
    /// The system chooses.
    Any,
    /// Keep the graphics queue on the fast cores. All other threads are free.
    Graphics,
}

impl Place {
    fn automatic(left: bool, crowded: bool, graphics: bool) -> Self {
        if left {
            Self::Rest
        } else if !crowded {
            Self::Prime
        } else if graphics {
            Self::Graphics
        } else {
            Self::Any
        }
    }

    fn prime_only(self, thread: &Hot) -> bool {
        match self {
            Self::Prime | Self::One => thread.fast,
            Self::Graphics => thread.graphics,
            Self::Rest | Self::Any => false,
        }
    }
}

impl Hot {
    // The main thread never reports, so it never expires.
    fn expired(&mut self) -> bool {
        self.idle += u8::from(self.load <= 100);
        self.idle > 2
    }
}

fn hot(was_hot: bool, cpu_ns: u64, wall_ns: u64) -> bool {
    // Hysteresis avoids moving bursty audio / compilation work every sample.
    cpu_ns >= wall_ns / if was_hot { 6 } else { 3 }
}

#[cfg(target_os = "android")]
pub(crate) use android::*;

#[cfg(target_os = "android")]
mod android {
    use super::*;
    use libc::cpu_set_t as Mask;
    use std::cell::Cell;
    use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError, mpsc};
    use std::time::{Duration, Instant};

    #[derive(Clone, Copy)]
    pub(crate) struct Policy {
        allowed: Mask,
        prime: Mask,
        cores: usize,
        total: usize,
        rest: Option<Mask>,
        // The rest when they are the most.
        others: Option<Mask>,
        // One core of each cluster, all of them share a frequency policy.
        first: (usize, usize),
    }

    // The loaded threads, whether the prime cores are now the slow ones, and
    // where that sent the threads.
    struct Fast {
        threads: Vec<Hot>,
        left: bool,
        place: Place,
        crowded: bool,
    }

    static FAST: Mutex<Fast> = Mutex::new(Fast {
        threads: Vec::new(),
        left: false,
        place: Place::Prime,
        crowded: false,
    });

    impl Fast {
        fn chosen(&self) -> Place {
            use crate::trial::{ALONE, BIND, GRAPHICS, PRESSURE, PRIME, on};
            static ASKED: LazyLock<Option<Place>> =
                LazyLock::new(|| match std::env::var("BLACK_AFFINITY").ok()?.as_str() {
                    "prime" => Some(Place::Prime),
                    "one" => Some(Place::One),
                    "rest" => Some(Place::Rest),
                    "any" => Some(Place::Any),
                    _ => None,
                });
            match (on(PRIME), on(BIND), on(ALONE)) {
                (false, ..) => Place::Rest,
                (_, false, _) => Place::Any,
                (.., false) => Place::One,
                _ => ASKED.unwrap_or_else(|| {
                    Place::automatic(self.left, self.crowded && on(PRESSURE), on(GRAPHICS))
                }),
            }
        }
    }

    fn fast() -> MutexGuard<'static, Fast> {
        FAST.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn frequency(cpu: usize, attr: &str) -> Option<u32> {
        let path = format!("/sys/devices/system/cpu/cpu{cpu}/cpufreq/{attr}");
        std::fs::read_to_string(path).ok()?.trim().parse().ok()
    }

    type Frequencies = Vec<(usize, u32)>;

    fn allowed_cores() -> Option<(Mask, Frequencies)> {
        let mut allowed = unsafe { std::mem::zeroed() };
        if unsafe { libc::sched_getaffinity(0, size_of::<Mask>(), &mut allowed) } != 0 {
            return None;
        }
        let mut freqs = Vec::new();
        for cpu in 0..libc::CPU_SETSIZE {
            if unsafe { libc::CPU_ISSET(cpu, &allowed) } {
                freqs.push((cpu, frequency(cpu, "cpuinfo_max_freq")?));
            }
        }
        Some((allowed, freqs))
    }

    pub(crate) fn six_plus_two() -> bool {
        allowed_cores().is_some_and(|(_, freqs)| has_six_plus_two(&freqs))
    }

    fn bind(tid: libc::pid_t, mask: &Mask) -> bool {
        unsafe { libc::sched_setaffinity(tid, size_of::<Mask>(), mask) == 0 }
    }

    thread_local! {
        // Android's emulated TLS expands the const initializer into a lazy shim.
        #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
        static CURRENT: Cell<Option<Policy>> = const { Cell::new(None) };
    }

    impl Policy {
        pub(crate) fn current() -> Option<Self> {
            CURRENT.get()
        }

        fn detect() -> Option<Self> {
            if std::env::var("BLACK_AFFINITY").is_ok_and(|s| matches!(s.as_str(), "off" | "0")) {
                return None;
            }
            let (allowed, freqs) = allowed_cores()?;
            let cores = performance_cluster(&freqs)?;
            let others: Vec<_> = freqs
                .iter()
                .map(|&(cpu, _)| cpu)
                .filter(|cpu| !cores.contains(cpu))
                .collect();
            let mask = |cores: &[usize]| {
                let mut mask = unsafe { std::mem::zeroed() };
                for &cpu in cores {
                    unsafe { libc::CPU_SET(cpu, &mut mask) };
                }
                mask
            };
            Some(Self {
                allowed,
                prime: mask(&cores),
                cores: cores.len(),
                total: freqs.len(),
                rest: (others.len() >= 2).then(|| mask(&others)),
                others: (others.len() > cores.len()).then(|| mask(&others)),
                first: (cores[0], others.first().copied().unwrap_or(cores[0])),
            })
        }

        // Binds every loaded thread whose place changed.
        fn place(&self, all: &mut Fast, added: Option<i32>) -> bool {
            let chosen = all.chosen();
            // A worker may notice the change before the policy thread. Even
            // an unranked worker can need a new mask when the policy changes.
            let refresh = all.place != chosen;
            all.place = chosen;
            let (cores, rest) = match all.place {
                Place::Prime => (self.cores, self.rest.as_ref()),
                Place::One => (1, self.rest.as_ref()),
                Place::Rest => (0, self.rest.as_ref()),
                Place::Any | Place::Graphics => (0, None),
            };
            let rest = rest.unwrap_or(&self.allowed);
            arrange(&mut all.threads, cores, refresh, added, |t| {
                let mask = if chosen.prime_only(t) {
                    &self.prime
                } else {
                    rest
                };
                bind(t.tid, mask)
            })
        }

        // A loaded worker reports its share of a core and whether it feeds the
        // graphics queue. None removes it and restores its original CPU mask.
        fn apply(&self, load: Option<(u32, bool)>) -> bool {
            let tid = unsafe { libc::gettid() };
            let mut all = fast();
            let old = all.threads.iter().position(|t| t.tid == tid);
            let Some((load, graphics)) = load else {
                if let Some(old) = old {
                    all.threads.remove(old);
                }
                return bind(tid, &self.allowed) && self.place(&mut all, None);
            };
            if let Some(old) = old {
                all.threads[old].load = load;
                all.threads[old].idle = 0;
            } else {
                all.threads.push(Hot {
                    tid,
                    load,
                    fast: false,
                    graphics,
                    idle: 0,
                });
            }
            self.place(&mut all, old.is_none().then_some(tid))
        }

        // Binds all of them again where they go now, if that is another place.
        fn replace(&self, busy: bool) {
            let mut all = fast();
            all.crowded = busy;
            if all.place != all.chosen() {
                self.place(&mut all, None);
            }
        }

        // Follow the caps the system sets now, moving the threads already placed.
        fn follow(&self, busy: bool) {
            let cap = |cpu| frequency(cpu, "scaling_max_freq").unwrap_or(0);
            let (prime, rest) = (cap(self.first.0), cap(self.first.1));
            let mut all = fast();
            let left = self.rest.is_some() && leave_prime(all.left, prime, rest);
            let known = all.threads.len();
            all.threads.retain_mut(|t| {
                let keep = !t.expired();
                if !keep {
                    bind(t.tid, &self.allowed);
                }
                keep
            });
            let changed = left != all.left;
            all.left = left;
            all.crowded = busy;
            if changed || known != all.threads.len() || all.place != all.chosen() {
                self.place(&mut all, None);
            }
            drop(all);
            if changed && std::env::var_os("BLACK_LOAD_STATS").is_some() {
                eprintln!(
                    "compat cores prime={} prime_khz={prime} rest_khz={rest}",
                    !left
                );
            }
        }
    }

    pub(crate) struct Main(Option<(Policy, mpsc::Sender<()>)>);

    pub(crate) fn main_thread() -> Main {
        if CURRENT.get().is_some() {
            return Main(None);
        }
        let Some(policy) = Policy::detect() else {
            return Main(None);
        };
        policy.follow(false);
        if !policy.apply(Some((200, false))) {
            return Main(None);
        }
        CURRENT.set(Some(policy));
        *SHARED.lock().unwrap_or_else(PoisonError::into_inner) = Some(policy);
        let (stop, stopped) = mpsc::channel();
        // Best effort: without it the placement chosen above simply stays.
        let _ = std::thread::Builder::new()
            .name("black-cores".into())
            .spawn(move || {
                bind(0, &policy.allowed);
                let mut turn = 0u32;
                let mut start = Instant::now();
                let mut cpu = clock_ns(libc::CLOCK_PROCESS_CPUTIME_ID);
                let mut busy = false;
                while stopped.recv_timeout(Duration::from_millis(100))
                    == Err(mpsc::RecvTimeoutError::Timeout)
                {
                    let now = Instant::now();
                    let current = clock_ns(libc::CLOCK_PROCESS_CPUTIME_ID);
                    let elapsed = now.duration_since(start).as_nanos() as u64;
                    busy = cpu != 0
                        && crowded(busy, policy.total, current.saturating_sub(cpu), elapsed);
                    start = now;
                    cpu = current;
                    turn = turn.wrapping_add(1);
                    if turn.is_multiple_of(5) {
                        policy.follow(busy);
                    } else {
                        policy.replace(busy);
                    }
                }
            });
        Main(Some((policy, stop)))
    }

    impl Drop for Main {
        fn drop(&mut self) {
            if let Some((policy, _)) = &self.0 {
                CURRENT.set(None);
                policy.apply(None);
            }
        }
    }

    /// For the threads that start where no guest thread's policy is at hand.
    static SHARED: Mutex<Option<Policy>> = Mutex::new(None);

    /// Places a thread of Black's own among the loaded ones.
    pub(crate) struct Helper(Option<Worker>);

    impl Helper {
        pub(crate) fn new() -> Self {
            let policy = *SHARED.lock().unwrap_or_else(PoisonError::into_inner);
            Self(policy.and_then(Worker::new))
        }

        pub(crate) fn graphics() -> Self {
            let mut helper = Self::new();
            if let Some(worker) = &mut helper.0 {
                worker.graphics = true;
            }
            helper
        }

        pub(crate) fn sample(&mut self) {
            if let Some(worker) = &mut self.0 {
                worker.sample(true);
            }
        }
    }

    /// Keeps the current thread, whose work can wait, off the cores that the game's
    /// busiest threads have. There have to be enough others.
    pub(crate) fn aside() {
        let policy = *SHARED.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(policy) = policy {
            bind(0, policy.others.as_ref().unwrap_or(&policy.allowed));
        }
    }

    fn clock_ns(clock: libc::clockid_t) -> u64 {
        let mut t = unsafe { std::mem::zeroed() };
        unsafe { libc::clock_gettime(clock, &mut t) };
        t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
    }

    pub(crate) struct Worker {
        policy: Policy,
        high: bool,
        graphics: bool,
        count: u8,
        start: Instant,
        cpu: u64,
        nice: i32,
    }

    impl Drop for Worker {
        fn drop(&mut self) {
            // The kernel can reuse this thread id.
            if self.high {
                self.policy.apply(None);
            }
        }
    }

    impl Worker {
        pub(crate) fn new(policy: Policy) -> Option<Self> {
            // A pthread inherits the creator's *current* affinity. Start with
            // all cores originally available to the VM, even for grandchildren.
            policy.apply(None).then(|| Self {
                policy,
                high: false,
                graphics: false,
                count: 0,
                start: Instant::now(),
                cpu: clock_ns(libc::CLOCK_THREAD_CPUTIME_ID),
                nice: unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) },
            })
        }

        pub(crate) fn sample(&mut self, woke: bool) {
            self.count = self.count.wrapping_add(1);
            if !woke && self.count != 0 {
                return;
            }
            let elapsed = self.start.elapsed();
            if elapsed.as_millis() < 100 {
                return;
            }
            let cpu = clock_ns(libc::CLOCK_THREAD_CPUTIME_ID);
            let (used, wall) = (cpu.saturating_sub(self.cpu), elapsed.as_nanos() as u64);
            let high = hot(self.high, used, wall);
            let load = high.then(|| ((used * 100 / wall).min(100) as u32, self.graphics));
            self.cpu = cpu;
            self.start = Instant::now();
            if (high || self.high) && self.policy.apply(load) && high != self.high {
                self.high = high;
                // Never demote a worker from normal priority irreversibly.
                // Best effort only for workers inheriting a background nice.
                if self.nice > 0 {
                    unsafe {
                        libc::setpriority(libc::PRIO_PROCESS, 0, if high { 0 } else { self.nice })
                    };
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn respects_allowed_cores_and_heterogeneous_topologies() {
        assert_eq!(
            performance_cluster(&[(0, 1800), (2, 1800), (4, 2900), (5, 2900), (7, 3400)]),
            Some(vec![4, 5, 7])
        );
        assert_eq!(
            performance_cluster(&[(2, 3500), (5, 3500), (6, 4300), (7, 4300)]),
            Some(vec![6, 7])
        );
        for freqs in [
            &[(0, 2000), (1, 2000)],
            &[(0, 0), (2, 2000)],
            &[(2, 1800), (7, 3500)],
        ] {
            assert_eq!(performance_cluster(freqs), None);
        }
        assert!(hot(false, 60, 120));
        assert!(hot(true, 30, 120));
        assert!(!hot(false, 30, 120));
        assert!(!hot(true, 10, 120));
    }

    #[test]
    fn identifies_six_plus_two_by_hardware_clocks() {
        let low = 3_628_800;
        let high = 4_608_000;
        let mut cpus: [_; 8] = std::array::from_fn(|i| (i, if i < 6 { low } else { high }));
        assert!(has_six_plus_two(&cpus));
        cpus.swap(0, 7);
        assert!(has_six_plus_two(&cpus));
        assert!(!has_six_plus_two(&cpus[1..]));
        for f in [0, 4_500_000, low] {
            cpus[0].1 = f;
            assert!(!has_six_plus_two(&cpus));
        }
        cpus[6].1 = low;
        assert!(!has_six_plus_two(&cpus));
    }

    #[test]
    fn lets_the_system_balance_sustained_load_on_the_allowed_cores() {
        // Six busy cores out of eight enter, five hold, fewer leave.
        assert!(!crowded(false, 8, 599, 100));
        assert!(crowded(false, 8, 600, 100));
        assert!(crowded(true, 8, 500, 100));
        assert!(!crowded(true, 8, 499, 100));
        assert!(!crowded(false, 8, 500, 100));
        assert!(crowded(false, 4, 300, 100));
        assert!(!crowded(false, 4, 299, 100));
        assert!(!crowded(true, 8, 100, 0));
        assert!(!crowded(true, 8, 0, 100));
        assert!(!crowded(true, 3, 300, 100));
        assert!(!crowded(false, 8, u64::MAX, u64::MAX));
    }

    #[test]
    fn leaves_the_prime_cores_only_for_a_deep_cap() {
        assert!(!leave_prime(false, 4608, 3628));
        assert!(!leave_prime(false, 2438, 3628));
        assert!(!leave_prime(false, 0, 3628));
        assert!(leave_prime(false, 1632, 3628));
        assert!(leave_prime(false, 1497, 2496));
        assert!(!leave_prime(false, 1747, 2496));
        assert!(leave_prime(true, 1632, 2496));
        assert!(!leave_prime(true, 1747, 2496));
    }

    #[test]
    fn graphics_affinity_is_limited_to_busy_queues_under_pressure() {
        let mut worker = Hot {
            tid: 2,
            load: 70,
            fast: false,
            graphics: true,
            idle: 0,
        };
        assert_eq!(Place::automatic(false, true, true), Place::Graphics);
        assert_eq!(Place::automatic(false, true, false), Place::Any);
        assert_eq!(Place::automatic(false, false, true), Place::Prime);
        assert_eq!(Place::automatic(true, true, true), Place::Rest);
        assert!(Place::Graphics.prime_only(&worker));
        for place in [Place::Prime, Place::One, Place::Rest, Place::Any] {
            assert!(!place.prime_only(&worker));
        }
        worker.graphics = false;
        worker.fast = true;
        assert!(!Place::Graphics.prime_only(&worker));
        assert!(Place::Prime.prime_only(&worker));
        assert!(Place::One.prime_only(&worker));
        assert!(!Place::Any.prime_only(&worker));
        assert!(!Place::Rest.prime_only(&worker));
    }

    #[test]
    fn updates_unchanged_workers_when_their_allowed_cores_change() {
        let mut threads = [1, 2, 3].map(|tid| Hot {
            tid,
            load: 80,
            fast: false,
            graphics: false,
            idle: 0,
        });
        let mut mask_changes = Vec::new();
        let mut apply = |cores, refresh, added| {
            let ok = arrange(&mut threads, cores, refresh, added, |t| {
                mask_changes.push((t.tid, t.fast));
                true
            });
            assert!(ok);
            std::mem::take(&mut mask_changes)
        };
        assert_eq!(apply(1, false, Some(3)), [(1, true), (3, false)]);
        assert!(apply(1, false, None).is_empty());
        assert_eq!(apply(0, true, None), [(1, false), (2, false), (3, false)]);
        assert_eq!(apply(1, true, None), [(1, true), (2, false), (3, false)]);
        assert_eq!(apply(0, false, None), [(1, false)]);
    }

    #[test]
    fn gives_each_fast_core_to_one_of_the_busiest_threads() {
        let hot = |tid, load| Hot {
            tid,
            load,
            fast: false,
            graphics: false,
            idle: 0,
        };
        let fast = |threads: &[Hot]| {
            let mut tids: Vec<_> = threads.iter().filter(|t| t.fast).map(|t| t.tid).collect();
            tids.sort_unstable();
            tids
        };
        let mut threads = vec![hot(3, 40), hot(1, 200), hot(2, 80)];
        let rank = |threads: &mut [Hot], cores| arrange(threads, cores, false, None, |_| true);
        rank(&mut threads, 2);
        assert_eq!(fast(&threads), [1, 2]);
        // A small lead does not move anyone, a clear one does.
        let set = |threads: &mut Vec<Hot>, tid, load| {
            threads.iter_mut().find(|t| t.tid == tid).unwrap().load = load;
        };
        set(&mut threads, 3, 90);
        rank(&mut threads, 2);
        assert_eq!(fast(&threads), [1, 2]);
        set(&mut threads, 2, 60);
        rank(&mut threads, 2);
        assert_eq!(fast(&threads), [1, 3]);
        rank(&mut threads, 0);
        assert!(fast(&threads).is_empty());
        // Threads that stop reporting give their core back, except the main one.
        for _ in 0..3 {
            threads.retain_mut(|t| !t.expired());
        }
        assert_eq!(threads.iter().map(|t| t.tid).collect::<Vec<_>>(), [1]);
    }
}
