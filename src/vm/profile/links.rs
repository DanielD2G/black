use super::*;

#[derive(Default)]
pub(super) struct Window {
    total: u64,
    full: u64,
    dropped: u64,
    causes: HashMap<&'static str, (u64, u64)>,
    sites: HashMap<(u32, &'static str, u64), (u64, u64)>,
}

impl Window {
    fn record(&mut self, key: (u32, &'static str, u64), full: bool) {
        let cause = self.causes.entry(key.1).or_default();
        cause.0 += 1;
        cause.1 += u64::from(full);
        self.total += 1;
        self.full += u64::from(full);
        if self.sites.len() == FLUSH_LIMIT && !self.sites.contains_key(&key) {
            self.dropped += 1;
            return;
        }
        let hits = self.sites.entry(key).or_default();
        hits.0 += 1;
        hits.1 += u64::from(full);
    }

    fn close(&mut self, api: u8, count: u64, resolve: impl Fn(u64) -> Option<String>) {
        eprintln!(
            "compat links{api} count={count} total={} full={} dropped={}",
            self.total, self.full, self.dropped
        );
        for (reason, (n, full)) in self.causes.drain() {
            eprintln!("compat flush_count{api} count={count} reason={reason} n={n} full={full}");
        }
        let mut sites: Vec<_> = self.sites.drain().collect();
        sites.sort_unstable_by_key(|&(key, (n, all))| (std::cmp::Reverse((all, n)), key));
        for ((tid, reason, pc), (n, all)) in sites.into_iter().take(4) {
            let caller = resolve(pc).unwrap_or_else(|| "unknown".into());
            eprintln!(
                "compat linksite{api} count={count} tid={tid} reason={reason} caller={caller} n={n} full={all}"
            );
        }
        self.total = 0;
        self.full = 0;
        self.dropped = 0;
    }
}

impl Vm<'_> {
    pub(super) fn record_flush(&mut self, full: bool) {
        let Some(window) = self.samples.links.as_deref_mut() else {
            return;
        };
        window.record((self.image.tid, "unload", self.ip), full);
    }

    pub(super) fn close_flushes(&mut self, api: u8, count: u64) {
        if let Some(window) = self.samples.links.as_deref_mut() {
            window.close(api, count, |pc| {
                self.sys.module_site(&self.image, pc).map(|s| s.0)
            });
        } else {
            self.samples.links = Some(Box::default());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sites_keep_incrementing_at_capacity_and_reset_on_presentation() {
        let mut window = Window::default();
        for i in 0..=FLUSH_LIMIT {
            window.record((2, "crt", i as u64), true);
        }
        window.record((2, "crt", 0), false);
        window.record((1, "crt", 0), false);
        assert_eq!(window.sites[&(2, "crt", 0)], (2, 1));
        assert_eq!(
            (window.total, window.full, window.dropped),
            (FLUSH_LIMIT as u64 + 3, FLUSH_LIMIT as u64 + 1, 2)
        );
        window.close(11, 2, |_| None);
        assert!(window.sites.is_empty());
        assert_eq!((window.total, window.full, window.dropped), (0, 0, 0));
    }
}
