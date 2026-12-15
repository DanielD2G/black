use super::*;

#[derive(Default)]
pub(super) struct Window {
    total: u64,
    full: u64,
    dropped: u64,
    sites: HashMap<(u32, &'static str, u64), (u64, u64)>,
}

impl Window {
    fn record(&mut self, key: (u32, &'static str, u64), full: bool) {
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
    pub(super) fn record_flush(&mut self, why: Flush, full: bool) {
        let Some(window) = self.samples.links.as_deref_mut() else {
            return;
        };
        let mut pc = 0;
        let reason = match why {
            Flush::Import => {
                pc = self.image.read64(self.cpu.gpr[4]).unwrap_or(0);
                self.image
                    .imports
                    .get(&self.ip)
                    .or_else(|| self.sys.functions.get(&self.ip))
                    .map_or("other", |name| category(name))
            }
            Flush::Stdio => "stdio",
            Flush::Pad => "input",
            Flush::Sort => "sort",
            Flush::String => "string",
            Flush::Store => "store",
            Flush::Unload => "unload",
            Flush::Resume => "resume",
            Flush::Heap => "heap_write",
        };
        window.record((self.image.tid, reason, pc), full);
    }

    pub(super) fn close_flushes(&mut self, api: u8, count: u64) {
        if let Some(window) = self.samples.links.as_deref_mut() {
            window.close(api, count, |pc| {
                self.sys.module_site(&self.image, pc).map(|s| s.0)
            });
        } else if self.samples.next == u64::MAX
            && std::env::var_os("BLACK_LOAD_THREADS").is_some_and(|v| v == "1")
        {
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
