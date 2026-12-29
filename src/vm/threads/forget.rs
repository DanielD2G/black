//! Gives back the memory of tier one while several threads run. A block has
//! links in the tables of any of them, so none can go alone. Once there are too
//! many, clear every table with all threads out of translated code. Nothing
//! leads to the old blocks then. The code that still runs is translated again,
//! next to each other, and each turn frees some of the rest.
use super::*;
use crate::native::{Pages, Retired, Victims};
use std::collections::hash_map::IntoIter;
use std::time::{Duration, Instant};

/// Every part of the map fits its 4096 buckets.
const BLOCKS: usize = 64 * 3584;
const MOST: usize = 4 * BLOCKS;
/// A block takes half of this. More of it is code that the program rewrote.
const BYTES: usize = 512;
/// What a turn frees at most.
const BLOCKS_A_TURN: usize = 64;
const PAGES_A_TURN: usize = 8;

// A single frame can contain thousands of turns under the world lock.
// Bound the combined time spent dropping old translations and returning
// free mappings. One indivisible piece may finish past the budget.
const PERIOD: Duration = Duration::from_millis(10);
const SHARE: Duration = Duration::from_micros(200);
const RETIRED_LIMIT: usize = 96 << 20;

#[derive(Default)]
struct Cleanup {
    start: Option<Instant>,
    spent: Duration,
    catching_up: bool,
}

impl Cleanup {
    fn available(&mut self, now: Instant) -> bool {
        if self
            .start
            .is_none_or(|start| now.duration_since(start) >= PERIOD)
        {
            self.start = Some(now);
            self.spent = Duration::ZERO;
        }
        self.spent < if self.catching_up { SHARE * 10 } else { SHARE }
    }

    fn retired(&mut self, pending: bool, bytes: usize) {
        self.catching_up = pending || bytes >= RETIRED_LIMIT;
    }
}

pub(in crate::vm) struct Forgetting {
    limit: usize,
    /// Somebody chose the limit, so it stays.
    fixed: bool,
    old: Vec<IntoIter<u64, Block>>,
    victims: Vec<Victims>,
    pages: Vec<Retired>,
    // Which blocks this generation has, and the three before. A program that goes
    // round more of them than one generation holds finds none of them in the last.
    seen: Filter,
    before: [Filter; 3],
    installed: usize,
    repeated: usize,
    generations: u64,
    cleanup: Cleanup,
    longest: Duration,
    #[cfg(test)]
    pub(in crate::vm) chance: Option<u64>,
}

impl Forgetting {
    pub(in crate::vm) fn configured() -> Self {
        let limit = std::env::var("BLACK_BLOCK_BUDGET");
        Self::new(limit.ok().and_then(|n| n.parse().ok()))
    }

    /// Without a limit it is ours, and it may grow. Zero means never.
    pub(in crate::vm) fn new(limit: Option<usize>) -> Self {
        Self {
            limit: match limit {
                Some(0) => usize::MAX,
                Some(n) => n,
                None => BLOCKS,
            },
            fixed: limit.is_some(),
            old: Vec::new(),
            victims: Vec::new(),
            pages: Vec::new(),
            seen: Filter::default(),
            before: Default::default(),
            installed: 0,
            repeated: 0,
            generations: 0,
            cleanup: Cleanup::default(),
            longest: Duration::ZERO,
            #[cfg(test)]
            chance: None,
        }
    }

    pub(in crate::vm) fn installed(&mut self, ip: u64) {
        if !self.fixed {
            self.installed += 1;
            self.repeated += usize::from(self.before.iter().any(|f| f.contains(ip)));
            self.seen.insert(ip);
        }
    }

    #[inline]
    fn due(&mut self, blocks: usize, pages: &Pages) -> bool {
        #[cfg(test)]
        if let Some(seed) = &mut self.chance {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            return seed.is_multiple_of(5) && pages.is_shared();
        }
        pages.is_shared()
            && (blocks >= self.limit
                || pages.active_bytes() >= self.limit.saturating_mul(BYTES).max(1 << 20))
    }

    /// Blocks that no table leads to and that still take memory.
    pub(super) fn left(&self) -> usize {
        self.old.iter().map(IntoIter::len).sum()
    }

    pub(super) fn retired_bytes(&self) -> usize {
        self.pages.iter().map(Retired::bytes).sum()
    }

    pub(super) fn text(&self) -> String {
        format!(
            "generations={} budget={} repeated={} old_blocks={} longest_us={}",
            self.generations,
            self.limit,
            self.repeated,
            self.left(),
            self.longest.as_micros()
        )
    }

    /// A block may hold the last use of its page, and that page keeps its
    /// memory until a later turn. So neither can make this one long.
    fn free_some(&mut self) {
        if let Some(part) = self.old.last_mut() {
            if part.by_ref().take(BLOCKS_A_TURN).count() < BLOCKS_A_TURN {
                self.old.pop();
            }
            return;
        }
        if self.victims.pop().is_some() {
            return;
        }
        if let Some(pages) = self.pages.last()
            && !pages.free_some(PAGES_A_TURN)
        {
            self.pages.pop();
        }
    }

    #[cold]
    fn clean(&mut self) {
        let start = Instant::now();
        if !self.cleanup.available(start) {
            return;
        }
        if self.busy() {
            self.free_some();
        } else {
            Pages::return_some();
        }
        self.cleanup.spent += start.elapsed();
        if !self.busy() && !Pages::pending_returns() {
            self.cleanup.catching_up = false;
        }
    }

    fn busy(&self) -> bool {
        !(self.old.is_empty() && self.victims.is_empty() && self.pages.is_empty())
    }
}

/// Tells most addresses it never saw from those it did.
#[derive(Default)]
struct Filter(Box<[u64]>);

impl Filter {
    const WORDS: usize = 1 << 17;

    fn place(ip: u64) -> (usize, u64) {
        let hash = ip.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 41;
        (hash as usize / 64, 1 << (hash % 64))
    }

    fn insert(&mut self, ip: u64) {
        if self.0.is_empty() {
            self.0 = vec![0; Self::WORDS].into();
        }
        let (word, bit) = Self::place(ip);
        self.0[word] |= bit;
    }

    fn contains(&self, ip: u64) -> bool {
        let (word, bit) = Self::place(ip);
        self.0.get(word).is_some_and(|w| w & bit != 0)
    }
}

impl Vm<'_> {
    /// Called with the world lock held, before the thread takes its place.
    #[inline]
    pub(super) fn forget(&mut self) {
        if self.forgetting.due(self.cache.len(), &self.pages) {
            self.forget_blocks();
        } else if self.forgetting.busy() || Pages::pending_returns() {
            self.forgetting.clean();
        }
    }

    #[cold]
    fn forget_blocks(&mut self) {
        let started = Instant::now();
        // Every flight ends here. The callbacks that wait in the middle of a
        // native call have no translated code below them.
        self.stop_jit();
        let old = &mut self.forgetting;
        let pending = old.busy() || Pages::pending_returns();
        // If even the larger share cannot keep up, do not queue a third
        // generation. Make the old mappings reusable before retiring more.
        // This also makes progress if every single turn hits the limit.
        if old.pages.len() >= 2 {
            while old.busy() {
                old.free_some();
            }
        }
        if Pages::pending_returns() {
            Pages::return_some();
        }
        let queue = self.scheduler.queue.iter_mut();
        let contexts = queue.chain(self.scheduler.pools.idle_mut());
        let tables = contexts.filter_map(|ctx| ctx.table.as_mut());
        for table in tables.chain([&mut self.table]) {
            old.victims.extend(table.forget_links());
        }
        old.old.extend(self.cache.take());
        old.pages.push(self.pages.renew());
        old.cleanup.retired(pending, old.retired_bytes());
        self.cache_slots = 0;
        if !old.fixed {
            // Most of these had just been thrown away. The program needs more.
            if old.repeated > old.installed / 2 {
                // Beyond the most they stay, as translating them again would never end.
                old.limit = if old.limit < MOST {
                    2 * old.limit
                } else {
                    usize::MAX
                };
            }
            old.before.rotate_right(1);
            old.before[0] = std::mem::take(&mut old.seen);
            old.installed = 0;
            old.repeated = 0;
        }
        old.generations += 1;
        old.longest = old.longest.max(started.elapsed());
    }
}

#[cfg(test)]
mod tests;
