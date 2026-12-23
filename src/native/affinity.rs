// The mixer and translator run synchronously on guest workers. Do not pin
// AAudio's own callback or create a separate scheduling class for it.
fn performance_cluster(cpus: &[(usize, u32)]) -> Option<Vec<usize>> {
    let low = cpus.iter().map(|&(_, f)| f).min()?;
    let high = cpus.iter().map(|&(_, f)| f).max()?;
    if low == 0 || high - low < high / 10 {
        return None;
    }
    // Include prime and big cores, avoiding a single prime-core bottleneck.
    let cutoff = low + (high - low) / 3;
    let cores: Vec<_> = cpus
        .iter()
        .filter(|(_, f)| *f > cutoff)
        .map(|&(i, _)| i)
        .collect();
    (cores.len() >= 2).then_some(cores)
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

struct Hot {
    tid: i32,
    /// Percent of the wall time on a core. The main thread counts as 200.
    load: u32,
    fast: bool,
    /// Checks since it last reported its load. A sleeping thread reports nothing.
    idle: u8,
}

// One loaded thread per fast core: a third one only makes the others wait. The
// thread that already has the core keeps it unless another is clearly busier.
fn arrange(threads: &mut [Hot], cores: usize) {
    threads.sort_by_key(|t| std::cmp::Reverse(t.load * if t.fast { 5 } else { 4 }));
    for (i, t) in threads.iter_mut().enumerate() {
        t.fast = i < cores;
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
        rest: Option<Mask>,
        // One core of each cluster, all of them share a frequency policy.
        first: (usize, usize),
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
    }

    // The loaded threads, whether the prime cores are now the slow ones, and
    // where that sent the threads.
    struct Fast {
        threads: Vec<Hot>,
        left: bool,
        place: Place,
    }

    static FAST: Mutex<Fast> = Mutex::new(Fast {
        threads: Vec::new(),
        left: false,
        place: Place::Prime,
    });

    impl Fast {
        fn chosen(&self) -> Place {
            use crate::trial::{ALONE, BIND, PRIME, on};
            static ASKED: LazyLock<Option<Place>> = LazyLock::new(|| {
                match std::env::var("BLACK_AFFINITY").ok()?.as_str() {
                    "prime" => Some(Place::Prime),
                    "one" => Some(Place::One),
                    "rest" => Some(Place::Rest),
                    "any" => Some(Place::Any),
                    _ => None,
                }
            });
            match (on(PRIME), on(BIND), on(ALONE)) {
                (false, ..) => Place::Rest,
                (_, false, _) => Place::Any,
                (.., false) => Place::One,
                _ => ASKED.unwrap_or(if self.left { Place::Rest } else { Place::Prime }),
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
                rest: (others.len() >= 2).then(|| mask(&others)),
                first: (cores[0], others.first().copied().unwrap_or(cores[0])),
            })
        }

        // Binds every loaded thread whose place changed.
        fn place(&self, all: &mut Fast, moved: impl Fn(&Hot) -> bool) -> bool {
            let before: Vec<_> = all.threads.iter().map(|t| (t.tid, t.fast)).collect();
            all.place = all.chosen();
            let (cores, rest) = match all.place {
                Place::Prime => (self.cores, self.rest.as_ref()),
                Place::One => (1, self.rest.as_ref()),
                Place::Rest => (0, self.rest.as_ref()),
                Place::Any => (0, None),
            };
            arrange(&mut all.threads, cores);
            let rest = rest.unwrap_or(&self.allowed);
            let mut bound = true;
            for t in &all.threads {
                if moved(t) || !before.contains(&(t.tid, t.fast)) {
                    bound &= bind(t.tid, if t.fast { &self.prime } else { rest });
                }
            }
            bound
        }

        // Percent of the time that this thread needs a core, or None when it is
        // not one of the loaded ones.
        fn apply(&self, load: Option<u32>) -> bool {
            let tid = unsafe { libc::gettid() };
            let mut all = fast();
            let old = all.threads.iter().position(|t| t.tid == tid);
            let Some(load) = load else {
                if let Some(old) = old {
                    all.threads.remove(old);
                }
                return bind(tid, &self.allowed) && self.place(&mut all, |_| false);
            };
            if let Some(old) = old {
                all.threads[old].load = load;
                all.threads[old].idle = 0;
            } else {
                all.threads.push(Hot {
                    tid,
                    load,
                    fast: false,
                    idle: 0,
                });
            }
            self.place(&mut all, |t| old.is_none() && t.tid == tid)
        }

        // Binds all of them again where they go now, if that is another place.
        fn replace(&self) {
            let mut all = fast();
            if all.place != all.chosen() {
                self.place(&mut all, |_| true);
            }
        }

        // Follow the caps the system sets now, moving the threads already placed.
        fn follow(&self) {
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
            if changed || known != all.threads.len() {
                self.place(&mut all, |_| false);
            }
            drop(all);
            self.replace();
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
        policy.follow();
        if !policy.apply(Some(200)) {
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
                while stopped.recv_timeout(Duration::from_millis(100))
                    == Err(mpsc::RecvTimeoutError::Timeout)
                {
                    turn += 1;
                    if turn.is_multiple_of(5) {
                        policy.follow();
                    } else {
                        policy.replace();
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

        pub(crate) fn sample(&mut self) {
            if let Some(worker) = &mut self.0 {
                worker.sample(true);
            }
        }
    }

    fn cpu_ns() -> u64 {
        let mut t = unsafe { std::mem::zeroed() };
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
        t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
    }

    pub(crate) struct Worker {
        policy: Policy,
        high: bool,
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
                count: 0,
                start: Instant::now(),
                cpu: cpu_ns(),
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
            let cpu = cpu_ns();
            let (used, wall) = (cpu.saturating_sub(self.cpu), elapsed.as_nanos() as u64);
            let high = hot(self.high, used, wall);
            let load = high.then(|| (used * 100 / wall).min(100) as u32);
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
    fn gives_each_fast_core_to_one_of_the_busiest_threads() {
        let hot = |tid, load| Hot {
            tid,
            load,
            fast: false,
            idle: 0,
        };
        let fast = |threads: &[Hot]| {
            let mut tids: Vec<_> = threads.iter().filter(|t| t.fast).map(|t| t.tid).collect();
            tids.sort_unstable();
            tids
        };
        let mut threads = vec![hot(3, 40), hot(1, 200), hot(2, 80)];
        arrange(&mut threads, 2);
        assert_eq!(fast(&threads), [1, 2]);
        // A small lead does not move anyone, a clear one does.
        let set = |threads: &mut Vec<Hot>, tid, load| {
            threads.iter_mut().find(|t| t.tid == tid).unwrap().load = load;
        };
        set(&mut threads, 3, 90);
        arrange(&mut threads, 2);
        assert_eq!(fast(&threads), [1, 2]);
        set(&mut threads, 2, 60);
        arrange(&mut threads, 2);
        assert_eq!(fast(&threads), [1, 3]);
        arrange(&mut threads, 0);
        assert!(fast(&threads).is_empty());
        // Threads that stop reporting give their core back, except the main one.
        for _ in 0..3 {
            threads.retain_mut(|t| !t.expired());
        }
        assert_eq!(threads.iter().map(|t| t.tid).collect::<Vec<_>>(), [1]);
    }
}
