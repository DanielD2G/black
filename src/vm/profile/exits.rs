use super::*;

pub(super) struct Window {
    random: u64,
    counts: HashMap<Exit, u64>,
    sites: HashMap<(u32, Exit, u64), u64>,
    dropped: u64,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            random: 0x13198a2e03707344,
            counts: HashMap::new(),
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

    fn hit(&mut self, tid: u32, why: Exit, pc: u64) {
        *self.counts.entry(why).or_default() += 1;
        let key = (tid, why, pc);
        if self.sites.len() >= FLUSH_LIMIT && !self.sites.contains_key(&key) {
            self.dropped += 1;
            return;
        }
        *self.sites.entry(key).or_default() += 1;
    }

    fn close(&mut self, api: u8, count: u64, resolve: impl Fn(u64) -> Option<String>) {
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
        for ((tid, why, pc), n) in sites.into_iter().take(4) {
            let site = resolve(pc).unwrap_or_else(|| "unknown".into());
            eprintln!(
                "compat exitsite{api} count={count} tid={tid} reason={why:?} pc={site} n={n}"
            );
        }
        self.dropped = 0;
    }
}

impl Vm<'_> {
    #[inline(never)]
    pub(in crate::vm) fn sample_exit(&mut self, ip: u64) {
        let Some(window) = self.samples.exits.as_deref_mut() else {
            return;
        };
        if !window.selected(&mut self.samples.next_exit, self.returns) {
            return;
        }
        let why = classify(
            ip,
            &self.cpu,
            self.chain && !self.trace,
            &self.table,
            &self.cache,
        );
        let pc = if why == Exit::Import {
            self.image.read64(self.cpu.gpr[4]).unwrap_or(0)
        } else {
            ip
        };
        window.hit(self.image.tid, why, pc);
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
            window.hit(1, Exit::Empty, ip as u64);
        }
        window.hit(1, Exit::Empty, 0);
        window.hit(5, Exit::Import, 0);
        assert_eq!(window.dropped, 2);
        assert_eq!(window.counts[&Exit::Empty], FLUSH_LIMIT as u64 + 2);
        assert_eq!(window.counts[&Exit::Import], 1);
        assert_eq!(window.sites[&(1, Exit::Empty, 0)], 2);
        window.close(12, 99, |_| None);
        assert!(window.sites.is_empty() && window.counts.is_empty());
        assert_eq!(window.dropped, 0);
    }
}
