use super::*;

pub(super) struct Window {
    random: u64,
    counts: HashMap<Exit, u64>,
    exact: Vec<[u64; Exit::Linked as usize + 1]>,
    sites: HashMap<(u32, Exit, u64, u8, &'static str), u64>,
    dropped: u64,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            random: 0x13198a2e03707344,
            counts: HashMap::new(),
            exact: Vec::new(),
            sites: HashMap::new(),
            dropped: 0,
        }
    }
}

impl Window {
    fn schedule(&mut self, now: u64) -> u64 {
        now.saturating_add(1 + (pc::Samples::draw(&mut self.random) >> 53))
    }

    fn selected(&mut self, next: &mut u64, now: u64) -> bool {
        // Imports and interpreted instructions consume dispatches too. Skip their draws.
        while *next < now {
            *next = self.schedule(*next);
        }
        if *next != now {
            return false;
        }
        *next = self.schedule(now);
        true
    }

    fn hit(&mut self, tid: u32, why: Exit, pc: u64, tier: u8, target: &'static str) {
        *self.counts.entry(why).or_default() += 1;
        let key = (tid, why, pc, tier, target);
        if self.sites.len() >= FLUSH_LIMIT && !self.sites.contains_key(&key) {
            self.dropped += 1;
            return;
        }
        *self.sites.entry(key).or_default() += 1;
    }

    fn close(&mut self, api: u8, count: u64, resolve: impl Fn(u64) -> Option<String>) {
        const REASONS: [Exit; Exit::Linked as usize + 1] = [
            Exit::Pause,
            Exit::Fault,
            Exit::Store,
            Exit::Budget,
            Exit::Return,
            Exit::Import,
            Exit::Unlinked,
            Exit::Cold,
            Exit::Empty,
            Exit::Conflict,
            Exit::Linked,
        ];
        for (tid, hits) in self.exact.iter_mut().enumerate() {
            let total: u64 = hits.iter().sum();
            if total == 0 {
                continue;
            }
            let mut line = format!("compat native_exit{api} count={count} tid={tid} total={total}");
            for why in REASONS {
                let n = std::mem::take(&mut hits[why as usize]);
                if n != 0 {
                    write!(line, " {why:?}={n}").unwrap();
                }
            }
            eprintln!("{line}");
        }
        let total: u64 = self.counts.values().sum();
        let mut line = format!(
            "compat exits{api} count={count} total={total} dropped={}",
            self.dropped
        );
        let mut counts: Vec<_> = self.counts.drain().collect();
        counts.sort_unstable();
        for (why, hits) in counts {
            write!(line, " {why:?}={hits}").unwrap();
        }
        eprintln!("{line}");
        let mut sites: Vec<_> = self.sites.drain().collect();
        sites.sort_unstable_by_key(|&(key, n)| (std::cmp::Reverse(n), key));
        for ((tid, why, pc, tier, target), n) in sites.into_iter().take(20) {
            let site = resolve(pc).unwrap_or_else(|| "unknown".into());
            eprintln!(
                "compat exitsite{api} count={count} tid={tid} reason={why:?} pc={site} n={n} tier={tier} target={target}"
            );
        }
        self.dropped = 0;
        let [unknown, alone, stopped] = crate::win::sync::wait_reasons();
        let [woken, passed_on, awake, left] = crate::win::sync::woken();
        eprintln!(
            "compat waits{api} count={count} unknown={unknown} alone={alone} stopped={stopped} woken={woken} passed_on={passed_on} awake={awake} left={left}"
        );
    }
}

impl Vm<'_> {
    #[inline(never)]
    pub(in crate::vm) fn sample_exit(&mut self, ip: u64, tier2: bool) {
        let Some(window) = self.samples.exits.as_deref_mut() else {
            return;
        };
        let why = classify(
            ip,
            &self.cpu,
            self.chain && !self.trace,
            &self.table,
            &self.cache,
        );
        // Internal tids are dense monotonic IDs, independent of guest handles.
        let tid = self.image.tid as usize;
        if tid >= window.exact.len() {
            window.exact.resize(tid + 1, Default::default());
        }
        window.exact[tid][why as usize] += 1;
        if self.returns < self.samples.next_exit
            || !window.selected(&mut self.samples.next_exit, self.returns)
        {
            return;
        }
        let pc = if why == Exit::Import {
            self.image.read64(self.cpu.gpr[4]).unwrap_or(0)
        } else {
            ip
        };
        // Empty/Conflict describe the baseline dispatch table only.
        let target = if ip >= crate::pe::IMPORTS {
            "host"
        } else {
            self.tier2
                .as_ref()
                .map_or("off", |flow| flow.destination(ip))
        };
        window.hit(self.image.tid, why, pc, if tier2 { 2 } else { 1 }, target);
    }

    pub(super) fn close_exits(&mut self, api: u8, count: u64) {
        if let Some(window) = self.samples.exits.as_deref_mut() {
            window.close(api, count, |pc| {
                self.sys.module_site(&self.image, pc).map(|s| s.0)
            });
        } else {
            let mut window = Box::<Window>::default();
            self.samples.next_exit = window.schedule(self.returns);
            self.samples.exits = Some(window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gaps_skip_samples_without_changing_the_sequence() {
        let mut all = Window::default();
        let mut sparse = Window::default();
        let mut next = all.schedule(0);
        let mut other = sparse.schedule(0);
        let mut hits = 0;
        for n in 1..=4_000_000 {
            let selected = n == next && all.selected(&mut next, n);
            if n % 7 == 0 {
                assert_eq!(selected, sparse.selected(&mut other, n));
                assert_eq!(next, other);
                hits += u32::from(selected);
            }
        }
        assert!((450..700).contains(&hits));
    }

    #[test]
    fn bounded_sites_do_not_drop_reason_counts() {
        let mut window = Window::default();
        for ip in 0..=FLUSH_LIMIT {
            window.hit(1, Exit::Empty, ip as u64, 1, "cold");
        }
        window.hit(1, Exit::Empty, 0, 1, "cold");
        window.hit(5, Exit::Import, 0, 1, "host");
        assert_eq!(window.dropped, 2);
        assert_eq!(window.counts[&Exit::Empty], FLUSH_LIMIT as u64 + 2);
        assert_eq!(window.counts[&Exit::Import], 1);
        assert_eq!(window.sites[&(1, Exit::Empty, 0, 1, "cold")], 2);
        window.close(12, 99, |_| None);
        assert!(window.sites.is_empty() && window.counts.is_empty());
        assert_eq!(window.dropped, 0);
    }
}
