//! Keep parallel guest threads on optimized code. A free-running baseline
//! flight never returns to count visits, so bound it and use its exact stop
//! as a profile sample. The bound grows while samples find nothing to compile.
use super::{Cpu, Flight, Flow, Image, Result};
use crate::native::Dispatch;

pub(super) const QUOTA: std::ops::RangeInclusive<u64> = 4096..=1 << 18;

/// The most that the tag of a block leaves room to count.
const COUNTED: u64 = 16;

/// BLACK_N2_CROSSINGS. Fewer make more regions, sooner, for each thread.
pub(super) fn crossings() -> u64 {
    static CROSSINGS: std::sync::LazyLock<u64> = std::sync::LazyLock::new(|| {
        let value = std::env::var("BLACK_N2_CROSSINGS");
        let value = value.ok().and_then(|n| n.parse().ok());
        value.unwrap_or(4).clamp(1, COUNTED)
    });
    *CROSSINGS
}

impl Flow {
    pub(crate) fn lane_quota(&mut self, left: u64) -> u64 {
        // A fixed bound beats against the length of a loop and stops in the
        // same few blocks forever. Spread it over half its size.
        self.jitter ^= self.jitter << 13;
        self.jitter ^= self.jitter >> 7;
        self.jitter ^= self.jitter << 17;
        let quota = if self.cache.queue.is_empty() {
            self.quota
        } else {
            *QUOTA.start()
        };
        left.min(quota + self.jitter % (quota / 2))
    }

    pub(crate) fn lane_imports(&mut self, stats: bool, redirects: &crate::win::dll::Redirects) {
        if self.cache.bindings.configure(stats, redirects) {
            self.cache = Default::default();
            self.cache.bindings.configure(stats, redirects);
        }
    }

    /// Learn from a stopped flight. `next` is set when it used its whole
    /// budget. `cold` has the last blocks where optimized code had to leave,
    /// out of `crossings`. A loop which keeps crossing is worth compiling now
    /// and a short budget finds the rest of it soon.
    pub(crate) fn lane_stop(&mut self, next: Option<u64>, cold: &[u64], crossings: u64) {
        let mut found = next.is_some_and(|ip| self.lane_sample(ip));
        for &ip in &cold[..cold.len().min(crossings as usize)] {
            // A full ring says nothing about how often each destination
            // ran. Count the actual observations, including repeated entries
            // from a tight loop within this flight.
            // Keep cold evidence out of the permanent hit table. Four bits
            // of the index double as a visit count in the stored tag. A
            // collision can only delay a promotion, never invent a visit.
            const SLOTS: usize = 1 << 14;
            if self.cache.crossings.is_empty() {
                self.cache.crossings.resize(SLOTS, 0);
            }
            let key = ip ^ (ip >> 14);
            let slot = &mut self.cache.crossings[key as usize & (SLOTS - 1)];
            let tag = key & !(COUNTED - 1);
            let seen = *slot & (COUNTED - 1);
            let count = if *slot - seen == tag { seen } else { 0 };
            if count + 1 >= self.threshold.clamp(1, self.crossings) {
                *slot = 0;
                found |= self.lane_sample(ip);
            } else {
                *slot = tag | (count + 1);
            }
        }
        if found && crossings > cold.len() as u64 {
            self.quota = *QUOTA.start();
        } else if found {
            self.quota = (self.quota / 2).max(*QUOTA.start());
        } else if next.is_some() {
            self.quota = (self.quota * 2).min(*QUOTA.end());
        }
    }

    fn lane_sample(&mut self, next: u64) -> bool {
        let known = next == 0
            || next >= crate::pe::IMPORTS
            || self.threshold == 0
            || self.native_import(next)
            || self.cache.regions.contains_key(&next)
            || self.cache.queue.pending(next)
            || self.cache.hits.get(&next) == Some(&u64::MAX);
        if !known {
            self.cache.hits.insert(next, self.threshold);
            // A flight seldom starts at the block it was stopped in, so the
            // next dispatch would not ask for it. Queue the request instead.
            if self.wanted.len() < 64 && !self.wanted.contains(&next) {
                self.wanted.push(next);
            }
        }
        !known
    }

    /// Install finished compilations wherever this thread stopped.
    pub(crate) fn lane_install(
        &mut self,
        image: &Image,
        cpu: &Cpu,
        table: &mut Dispatch,
        compiled: &mut u64,
    ) -> Result<()> {
        if self.active
            || self.retry.is_some()
            || self.cache.queue.is_empty() && self.wanted.is_empty()
        {
            return Ok(());
        }
        self.refresh(image, table);
        let mut ready = self.cache.queue.finished();
        for ip in std::mem::take(&mut self.wanted) {
            if image.code(ip).is_ok()
                && self.cache.hits.get(&ip) != Some(&u64::MAX)
                && !ready.contains(&ip)
                && !self.cache.queue.pending(ip)
            {
                ready.push(ip);
            }
        }
        for ip in ready {
            if self.native_import(ip) || self.cache.regions.contains_key(&ip) {
                self.cache.queue.cancel(ip);
                continue;
            }
            if crate::tso::with_mode(self.tso, || {
                crate::jit2::with_unbounded(self.unbounded, || self.promote(image, cpu, ip, table))
            })? {
                *compiled += 1;
            } else if self.cache.hits.get(&ip) != Some(&u64::MAX) && !self.cache.queue.pending(ip) {
                // Every compiler is busy.
                self.wanted.push(ip);
            }
        }
        Ok(())
    }

    /// Start in the baseline with every optimized region one lookup away.
    pub(crate) fn lane(
        &mut self,
        image: &mut Image,
        cpu: &mut Cpu,
        tid: u32,
        ip: u64,
        table: &Dispatch,
    ) -> Option<Flight> {
        if self.active || self.retry.is_some() || self.threshold == 0 {
            return None;
        }
        let pc = table.watched_entry(ip)?;
        let (&seed, region) = self.cache.regions.iter().next()?;
        let polled = region.code.pc(true);
        let state = self.lane_state(tid, seed, polled);
        image.sync_memory();
        self.active = true;
        self.isolated = false;
        Some(Flight {
            #[cfg(target_os = "macos")]
            stores: image.store_map(),
            tid,
            unbounded: false,
            base: image.jit_base(),
            cpu,
            pc,
            state,
            baseline_ip: Some(ip),
            table,
            lanes: true,
            regions: &raw const self.cache.regions,
        })
    }

    fn lane_state(&mut self, tid: u32, ip: u64, pc: usize) -> *mut () {
        let thread = self.cache.threads.entry(tid).or_default();
        let fresh = thread.is_empty();
        let state = thread.prepare(self.cache.sites, ip, pc);
        if fresh {
            for (&ip, region) in &self.cache.regions {
                thread.seed(ip, region.code.pc(true));
            }
        }
        state
    }

    /// Let an optimized flight continue in the baseline and come back.
    pub(crate) fn lanes(&mut self, flight: &mut Flight, table: &Dispatch) {
        if !self.isolated && !self.unbounded && self.threshold != 0 {
            flight.table = table;
            flight.lanes = true;
        }
    }
}
