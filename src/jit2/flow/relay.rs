//! Put the code that runs back together. Regions are installed as they get
//! warm, so those of one frame end up among loading screens and menus, and
//! most jumps land on a line the instruction cache does not have. Once a
//! thread stops meeting new code, drop every region. The live ones return
//! from the memory cache as they run, next to each other and in that order.
use super::{Cache, Cpu, Emit, ExitKind, Flow, Image, Result};
use std::time::{Duration, Instant};

const QUIET: Duration = Duration::from_secs(2);
const LEAST: usize = 4096;

/// What follows a region when nothing special happens, unless its end can
/// only be linked with the registers of the moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum End {
    To(u64),
    Leaves,
    Dynamic,
}

impl End {
    pub(super) fn of(e: &Emit) -> Self {
        match e.exits.last().map(|x| x.kind) {
            Some(ExitKind::Direct(ip)) => Self::To(ip),
            Some(ExitKind::Call {
                target: Some(_),
                ret,
            }) => Self::To(ret),
            Some(ExitKind::Call { .. } | ExitKind::Indirect) => Self::Dynamic,
            _ => Self::Leaves,
        }
    }
}

/// The dropped regions which did not come back yet.
pub(super) type Placing = crate::hash::Numbers<u64, End>;

/// Decides when a cache has stopped growing and holds mostly idle regions.
pub(super) struct Settling {
    calls: u32,
    mark: Option<(Instant, usize)>,
    // Regions that came back the last time, once they have.
    live: Option<usize>,
}

impl Default for Settling {
    fn default() -> Self {
        Self {
            calls: 0,
            mark: None,
            live: Some(0),
        }
    }
}

impl Settling {
    fn due(&mut self, regions: usize, now: impl FnOnce() -> Instant) -> bool {
        // Dispatches are frequent. Only look at the clock now and then.
        self.calls = self.calls.wrapping_add(1);
        if !self.calls.is_multiple_of(256) {
            return false;
        }
        let now = now();
        let Some((since, before)) = self.mark else {
            self.mark = Some((now, regions));
            return false;
        };
        if now.duration_since(since) < QUIET {
            return false;
        }
        self.mark = Some((now, regions));
        if regions.saturating_sub(before) > 64 + regions / 64 {
            return false;
        }
        let live = *self.live.get_or_insert(regions);
        regions >= LEAST + 2 * live
    }
}

impl Flow {
    /// BLACK_RELAY=1 turns this on. BLACK_RELAY=always does not wait for
    /// anything, to look for mistakes.
    pub(super) fn relay_when_settled(&mut self, table: &mut crate::native::Dispatch) {
        static MODE: std::sync::LazyLock<(bool, bool)> = std::sync::LazyLock::new(|| {
            let value = std::env::var("BLACK_RELAY").unwrap_or_default();
            (value == "1", value == "always")
        });
        let (on, always) = *MODE;
        // A deterministic schedule counts dispatches, and this adds some.
        if !(on || always) || !self.unbounded && self.tso == 0 {
            return;
        }
        let regions = self.cache.regions.len();
        let settling = &mut self.cache.settling;
        if settling.due(regions, Instant::now) || always && settling.calls.is_multiple_of(8) {
            if on {
                eprintln!("relay regions={regions}");
            }
            self.relay();
            table.clear_bridge();
        }
    }

    /// Like a full flush, but keep what was learned about the code, so that
    /// each region returns on its first visit.
    pub(super) fn relay(&mut self) {
        debug_assert!(!self.active);
        let old = std::mem::take(&mut self.cache);
        let mut hits = old.hits;
        for &ip in old.regions.keys() {
            hits.insert(ip, self.threshold.max(1));
        }
        let placing = old
            .regions
            .iter()
            .map(|(&ip, r)| (ip, r.code.end()))
            .collect();
        self.cache = Cache {
            queue: old.queue,
            mixed: old.mixed,
            detached: old.detached,
            isolated: old.isolated,
            profile: old.profile,
            recursive: old.recursive,
            callers: old.callers,
            imports: old.imports,
            settling: Settling {
                live: None,
                ..Default::default()
            },
            hits,
            placing,
            ..Default::default()
        };
        // A page is only filled in order while it is the current one.
        self.pages.restart();
    }

    /// After a region came back, put what it falls into right behind it: the
    /// next block, or where its call returns. Returns how many.
    pub(super) fn place_successors(
        &mut self,
        image: &Image,
        cpu: &Cpu,
        ip: u64,
        table: &mut crate::native::Dispatch,
    ) -> Result<u64> {
        let mut placed = 0;
        let mut end = self.cache.placing.remove(&ip);
        while let Some(End::To(next)) = end {
            end = self.cache.placing.get(&next).copied();
            if !matches!(end, Some(End::To(_) | End::Leaves))
                || self.cache.regions.contains_key(&next)
                || self.cache.mixed.contains(&next)
                || self.native_import(next)
                || !crate::tso::with_mode(self.tso, || {
                    crate::jit2::with_unbounded(self.unbounded, || {
                        self.promote(image, cpu, next, table)
                    })
                })?
            {
                break;
            }
            self.cache.placing.remove(&next);
            placed += 1;
        }
        Ok(placed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settles_after_growth_stops_and_again_when_the_code_doubles() {
        let start = Instant::now();
        let mut s = Settling::default();
        let at = |s: &mut Settling, seconds: u64, regions: usize| {
            (0..256)
                .map(|_| s.due(regions, || start + Duration::from_secs(seconds)))
                .fold(false, |a, b| a | b)
        };
        assert!(!at(&mut s, 0, 100));
        assert!(!at(&mut s, 3, 9000)); // Growing.
        assert!(!at(&mut s, 4, 9000)); // Not for long enough.
        assert!(at(&mut s, 6, 9010));
        s = Settling {
            live: None,
            ..Default::default()
        };
        assert!(!at(&mut s, 7, 10));
        assert!(!at(&mut s, 10, 3000)); // Coming back.
        assert!(!at(&mut s, 13, 3010)); // These are the live ones.
        assert!(!at(&mut s, 16, 9000));
        assert!(!at(&mut s, 19, 9010)); // Not twice as many yet.
        assert!(!at(&mut s, 22, 10200));
        assert!(at(&mut s, 25, 10210));
    }
}
