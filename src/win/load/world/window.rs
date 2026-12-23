// One row per completed dispatcher turn. The first import owns the turn,
// including its prologue. A host completion is a separate acquisition.
use super::*;

#[derive(Default, Clone, Copy)]
struct Total {
    jit: u64,
    count: u64,
    held: Duration,
    waited: Duration,
}

impl Total {
    fn add(&mut self, held: Duration, waited: Duration) {
        self.count += 1;
        self.held += held;
        self.waited += waited;
    }
}

#[derive(Default, Hash, Eq, PartialEq, Clone, Copy)]
struct Site {
    tid: u32,
    origin: &'static str,
    pc: u64,
    import: Option<u64>,
    arg: Option<u32>,
}

#[derive(Default)]
pub(crate) struct Window {
    from: Option<(u64, Instant)>,
    site: Site,
    wait: Duration,
    sites: HashMap<Site, Total>,
    workers: HashMap<u32, Total>,
    detailed: bool,
    presented: bool,
    sequence: u64,
    sampled: bool,
    tier: u8,
    startup: HashMap<(u8, Site), Total>,
    last_dump: Option<Instant>,
}

impl Window {
    pub(super) fn begin(&mut self, tid: u32, origin: &'static str, waited: Duration) {
        self.site = Site {
            tid,
            origin,
            ..Site::default()
        };
        self.wait = waited;
        if !self.presented {
            // Use high bits of a full-period generator so periodic pairs of
            // exits don't always contribute the same half of a loop.
            self.sequence = self
                .sequence
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1);
            self.sampled = self.sequence >> 55 == 0;
            self.tier = 0;
        }
    }

    pub(crate) fn detailed(&self) -> bool {
        self.detailed || self.sampled
    }

    pub(crate) fn counting(&self) -> bool {
        self.from.is_some() || self.sampled
    }

    pub(crate) fn native(&mut self, tier2: bool) {
        self.tier = if tier2 { 2 } else { 1 };
    }

    pub(crate) fn site(&mut self, pc: u64, reason: &'static str) {
        self.site.pc = pc;
        self.site.origin = reason;
    }

    pub(crate) fn caller(&mut self, pc: u64, name: &str, regs: &[u64]) {
        self.site.pc = pc;
        self.site.arg = match name.rsplit('!').next().unwrap_or_default() {
            "SleepConditionVariableCS" | "SleepConditionVariableSRW" => Some(regs[8] as u32),
            "Sleep" | "SleepEx" => Some(regs[1] as u32),
            "WaitForSingleObject" | "WaitForSingleObjectEx" => Some(regs[2] as u32),
            "WaitForMultipleObjects" | "WaitForMultipleObjectsEx" => Some(regs[9] as u32),
            "_aligned_malloc" => Some(
                (regs[1] as u32)
                    .checked_next_power_of_two()
                    .unwrap_or(u32::MAX),
            ),
            _ => None,
        };
    }

    pub(super) fn end(&mut self, owner: Option<u64>, held: Duration) {
        if self.from.is_none() {
            if self.sampled {
                let mut site = self.site;
                site.import = owner;
                self.startup
                    .entry((self.tier, site))
                    .or_default()
                    .add(held, self.wait);
            }
            return;
        }
        let worker = self.workers.entry(self.site.tid).or_default();
        worker.add(held, self.wait);
        if matches!(
            self.site.origin,
            "cold" | "conflict" | "empty" | "linked1" | "linked2"
        ) {
            worker.jit += 1;
        }
        if self.detailed {
            let mut key = self.site;
            key.import = owner;
            if self.sites.len() >= 32768 && !self.sites.contains_key(&key) {
                key = Site {
                    origin: "overflow",
                    ..Site::default()
                };
            }
            self.sites.entry(key).or_default().add(held, self.wait);
        }
    }
}

impl Contention {
    pub(super) fn sample_startup(&mut self, now: Instant) {
        let w = &mut self.window;
        if w.sampled
            && (now.duration_since(*w.last_dump.get_or_insert(now)) >= Duration::from_secs(5)
                || w.startup.len() >= 8192)
        {
            self.dump_startup(now);
        }
    }

    fn dump_startup(&mut self, now: Instant) {
        let w = &mut self.window;
        let mut rows: Vec<_> = w.startup.drain().collect();
        w.last_dump = Some(now);
        rows.sort_unstable_by_key(|(_, t)| std::cmp::Reverse(t.count));
        let n: u64 = rows.iter().map(|(_, t)| t.count).sum();
        for ((tier, site), t) in rows.into_iter().take(20) {
            let name = site
                .import
                .and_then(|ip| self.imports.get(&ip))
                .map_or("-", |r| &*r.name);
            eprintln!(
                "compat world_startup tid={} tier={tier} origin={} pc={:#x} hits={} samples={n} sample_held_us={} sample_wait_us={} name={name}",
                site.tid,
                site.origin,
                site.pc,
                t.count,
                t.held.as_micros(),
                t.waited.as_micros()
            );
        }
    }

    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    pub(crate) fn boundary(&mut self, api: u8, count: u64, cut: bool) {
        if !self.window.presented {
            self.window.presented = true;
            self.window.sampled = false;
            self.dump_startup(Instant::now());
        }
        let window = &mut self.window;
        static FRAMES: std::sync::LazyLock<bool> =
            std::sync::LazyLock::new(|| std::env::var("BLACK_WORLD_FRAMES").as_deref() == Ok("1"));
        if !cut && !*FRAMES {
            return;
        }
        let now = Instant::now();
        let prior = window.from.replace((count, now));
        window.detailed = cut;
        let Some((first, start)) = prior else {
            return;
        };
        let ns = (now - start).as_nanos();
        for &tid in self.threads.keys() {
            let value = window.workers.remove(&tid).unwrap_or_default();
            eprintln!(
                "compat world_thread api={api} frame={count} tid={tid} acquisitions={} wait_ns={} wall_ns={ns} held_ns={} from={first} world_jit_locks={}",
                value.count,
                value.waited.as_nanos(),
                value.held.as_nanos(),
                value.jit
            );
        }
        if !cut {
            return;
        }
        let mut origins = HashMap::<_, Total>::new();
        let mut sites: Vec<_> = window.sites.drain().collect();
        for (site, total) in &sites {
            let row = origins.entry((site.origin, site.import)).or_default();
            row.count += total.count;
            row.held += total.held;
            row.waited += total.waited;
        }
        let name = |ip: Option<u64>| {
            ip.and_then(|x| self.imports.get(&x))
                .map_or("-", |row| &*row.name)
        };
        for ((origin, import), total) in origins {
            eprintln!(
                "compat world_path from={first} count={count} origin={origin} acquisitions={} held_us={} wait_us={} name={}",
                total.count,
                total.held.as_micros(),
                total.waited.as_micros(),
                name(import)
            );
        }
        sites.sort_unstable_by_key(|(_, t)| std::cmp::Reverse(t.held));
        for (site, total) in sites.into_iter().take(80) {
            eprintln!(
                "compat world_site from={first} count={count} tid={} origin={} pc={:#x} acquisitions={} held_us={} wait_us={} arg={} name={}",
                site.tid,
                site.origin,
                site.pc,
                total.count,
                total.held.as_micros(),
                total.waited.as_micros(),
                site.arg.map_or_else(|| "-".into(), |v| v.to_string()),
                name(site.import)
            );
        }
    }
}

#[test]
fn two_turns_for_host_io_keep_distinct_origins_and_one_import() {
    let mut w = Contention::default();
    w.boundary(12, 5, true);
    for origin in ["jit", "host"] {
        let at = w.acquire(3, Instant::now(), origin);
        if origin == "jit" {
            w.import(42, &Rc::from("kernel32.dll!ReadFile"));
        } else {
            w.resume(42);
        }
        w.release(at);
    }
    assert_eq!(w.window.sites.len(), 2);
    assert!(w.window.sites.keys().all(|s| s.import == Some(42)));
    assert_eq!(w.window.workers[&3].count, 2);
    w.boundary(12, 6, true);
    assert!(w.window.sites.is_empty() && w.window.workers.is_empty());
}

#[test]
fn boot_samples_both_halves_of_a_loop_and_stops_at_first_present() {
    let mut w = Contention::default();
    for i in 0..16384 {
        let at = w.acquire(4, Instant::now(), "jit");
        w.window.native(i % 2 == 0);
        w.window.site(i % 2, "linked");
        w.release(at);
    }
    assert_eq!(w.window.startup.len(), 2);
    assert!(w.window.workers.is_empty());
    w.boundary(12, 1, false);
    assert!(w.window.startup.is_empty());
    let at = w.acquire(4, Instant::now(), "jit");
    assert!(!w.window.sampled);
    w.release(at);
}
