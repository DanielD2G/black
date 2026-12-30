//! Tier-two publication and control transfers. Only the dispatcher may mutate
//! code or release registrations, after the entire native chain has returned.
mod abi;
pub(crate) mod check;
pub(crate) use abi::X87;
mod lanes;
mod link;
pub(super) use link::EXECUTED;
pub(crate) use link::distance;
mod mixed;
mod narrow;
mod relay;
#[cfg(test)]
mod tests;

use super::{Emit, ExitKind, compiler, memory};
use crate::hash::{NumberSet, Numbers};
use crate::native::{Cpu, Pages, Publication};
use crate::pe::{Image, Result};
use crate::recorder::brief::{self, Cost};

fn branch(op: u32, from: usize, to: usize) -> Option<u32> {
    let delta = (to as i64 - from as i64) / 4;
    let (width, shift) = match op {
        _ if op << 1 >> 27 == 0b00101 => (26, 0), // B, BL
        _ if op & 0xff000010 == 0x54000000 => (19, 5),
        _ if op & 0x7e000000 == 0x34000000 => (19, 5), // CBZ, CBNZ
        _ if op & 0x7e000000 == 0x36000000 => (14, 5), // TBZ, TBNZ
        _ => return None,
    };
    let span = 1 << (width - 1);
    if !(-span..span).contains(&delta) {
        return None;
    }
    let mask = ((1 << width) - 1) << shift;
    Some((op & !mask) | ((delta as u32) << shift & mask))
}

fn immediate(words: &mut Vec<u32>, reg: u32, value: u64) {
    for half in 0..4 {
        let bits = (value >> (16 * half)) as u32 & 0xffff;
        if half == 0 || bits != 0 {
            let op = if half == 0 { 0xd2800000 } else { 0xf2800000 };
            words.push(op | (half << 21) | (bits << 5) | reg);
        }
    }
}

fn continuation(words: &mut Vec<u32>, body: usize, e: &Emit) {
    if let Some(offset) = e.return_literal {
        let ExitKind::Call { ret, .. } = e.exits.last().unwrap().kind else {
            unreachable!("only terminal calls push a continuation");
        };
        let load = body + offset;
        let delta = words.len() - load;
        assert!(delta < 1 << 18 && words[load] == 0x58000001);
        words[load] |= (delta as u32) << 5;
        words.extend([ret as u32, (ret >> 32) as u32]);
    }
}

// Each publication has a local fault landing pad. The actual spill code is
// shared by all blocks and all paths, including the differential runner.
const LEAVE: [u32; 2] = [0xf94007e1, 0xd61f0020]; // ldr x1,[sp,#8]; br x1

pub(crate) struct Published {
    unbounded: bool,
    _sites: memory::Registration,
    code: Publication,
}

impl Published {
    /// # Safety
    /// The emitter must obey the tier-two ABI and base must cover guest accesses
    /// or be protected by the tier-two fault handler.
    pub(crate) unsafe fn run(&self, cpu: &mut Cpu, base: *mut u8) -> u64 {
        unsafe {
            abi::enter(
                cpu,
                base,
                self.code.address(0),
                std::ptr::null_mut(),
                self.unbounded,
            )
        }
    }
}

/// Publish one region without direct or speculative successors.
pub(crate) fn publish_once(e: &Emit) -> Published {
    let mut words = e.words.clone();
    let leave = words.len();
    words.extend(LEAVE);
    for exit in &e.exits {
        let dest = match exit.kind {
            ExitKind::Direct(ip)
            | ExitKind::Call {
                target: Some(ip), ..
            }
            | ExitKind::Bail(ip) => {
                let start = words.len();
                immediate(&mut words, 0, ip);
                words.push(branch(0x14000000, words.len() * 4, leave * 4).unwrap());
                start
            }
            _ => leave,
        };
        words[exit.word] = branch(words[exit.word], exit.word * 4, dest * 4).unwrap();
    }
    super::physical::remap(&mut words);
    continuation(&mut words, 0, e);
    let code = Pages::new().publish(&words).unwrap();
    let span = code.address(0)..code.address(0) + words.len() * 4;
    let _sites = crate::native::faults::register_region(
        span.start,
        code.address(leave),
        span,
        0,
        &e.sites,
        &e.held,
    );
    Published {
        _sites,
        code,
        unbounded: e.unbounded,
    }
}

// Each thread has a region for each hot block, hundreds of thousands in all.
// With several threads most need no more than their only span, kept here.
enum Source {
    Exact(Box<Exact>),
    Span(u64, u32),
    // Two short runs fit alongside the tag in the same space as one.
    Pair {
        base: u64,
        delta: u32,
        first: u8,
        second: u8,
    },
    Spans(Box<Spans>),
}

struct Exact(Vec<(u64, Vec<u8>)>);
struct Spans(Box<[std::ops::Range<u64>]>);

impl From<Vec<(u64, Vec<u8>)>> for Source {
    fn from(mut spans: Vec<(u64, Vec<u8>)>) -> Self {
        // The compiler grows this list to follow branches.
        spans.shrink_to_fit();
        Self::Exact(Box::new(Exact(spans)))
    }
}

impl Source {
    // Parallel caches live within dispatch_threads. Every byte was tracked
    // before publication and a writer stops all flights before changing it.
    fn watched(spans: Vec<(u64, Vec<u8>)>) -> Self {
        if let [(ip, bytes)] = &spans[..]
            && !bytes.is_empty()
            && let Ok(len) = u32::try_from(bytes.len())
        {
            return Self::Span(*ip, len);
        }
        // Only membership matters after publication. Lookahead can cover
        // bytes already in another arm. Keep gaps between the arms intact.
        let mut ranges: Vec<_> = spans
            .into_iter()
            .filter(|(_, bytes)| !bytes.is_empty())
            .map(|(ip, bytes)| ip..ip + bytes.len() as u64)
            .collect();
        ranges.sort_unstable_by_key(|r| r.start);
        ranges.dedup_by(|next, prev| {
            if next.start > prev.end {
                return false;
            }
            prev.end = prev.end.max(next.end);
            true
        });
        if let [a] = &ranges[..]
            && let Ok(len) = u32::try_from(a.end - a.start)
        {
            return Self::Span(a.start, len);
        }
        if let [a, b] = &ranges[..]
            && let Ok(delta) = u32::try_from(b.start - a.start)
            && let Ok(first) = u8::try_from(a.end - a.start)
            && let Ok(second) = u8::try_from(b.end - b.start)
        {
            return Self::Pair {
                base: a.start,
                delta,
                first,
                second,
            };
        }
        Self::Spans(Box::new(Spans(ranges.into_boxed_slice())))
    }

    fn ranges(&self) -> impl Iterator<Item = std::ops::Range<u64>> + '_ {
        let (exact, one, two, watched): (&[(u64, Vec<u8>)], _, _, &[_]) = match self {
            Self::Exact(v) => (&v.0, None, None, &[]),
            &Self::Span(start, len) => (&[], Some(start..start + u64::from(len)), None, &[]),
            &Self::Pair {
                base,
                delta,
                first,
                second,
            } => {
                let other = base + u64::from(delta);
                (
                    &[],
                    Some(base..base + u64::from(first)),
                    Some(other..other + u64::from(second)),
                    &[],
                )
            }
            Self::Spans(v) => (&[], None, None, &v.0),
        };
        exact
            .iter()
            .map(|(p, b)| *p..*p + b.len() as u64)
            .chain(one)
            .chain(two)
            .chain(watched.iter().cloned())
    }

    fn valid(&self, image: &Image) -> bool {
        // Host edits between Vm::run calls bypass the watch.
        let Self::Exact(exact) = self else {
            return false;
        };
        exact
            .0
            .iter()
            .all(|(p, bytes)| image.code(*p).is_ok_and(|s| s.starts_with(bytes)))
    }
}

struct Region {
    code: link::Block,
    source: Source,
}

impl Region {
    /// Every guest page with source bytes or a watched dependency, once.
    fn for_each_page(&self, mut visit: impl FnMut(u64)) {
        // Jump tables and inlined leaves can share pages with each other
        // and with the source. Neither they nor exact sources are sorted.
        if matches!(self.source, Source::Exact(_)) || self.code.dependencies().next().is_some() {
            let pages: std::collections::BTreeSet<_> = self
                .source
                .ranges()
                .chain(self.code.dependencies())
                .filter(|r| !r.is_empty())
                .flat_map(|r| r.start >> 12..=(r.end - 1) >> 12)
                .collect();
            pages.into_iter().for_each(visit);
            return;
        }
        if let Source::Span(ip, len) = self.source {
            for page in ip >> 12..=(ip + u64::from(len) - 1) >> 12 {
                visit(page);
            }
            return;
        }
        // Watched ranges are nonempty and in address order. Two disjoint
        // ranges can still share a page.
        let mut next = 0;
        for span in self.source.ranges() {
            let end = ((span.end - 1) >> 12) + 1;
            for page in next.max(span.start >> 12)..end {
                visit(page);
            }
            next = end;
        }
    }
}

// Growing a single table of return addresses can move tens of thousands
// of entries while the other guest threads wait. Grow one part at a time.
const CALLER_PARTS: usize = 24;

#[derive(Default)]
struct Callers {
    parts: [Numbers<u64, [u64; 2]>; CALLER_PARTS],
    len: usize,
}

impl Callers {
    fn part(ret: u64) -> usize {
        // Spread even consecutive or aligned return addresses over the parts.
        let key = (ret as u32).wrapping_mul(0x9e37_79b9);
        ((u64::from(key) * CALLER_PARTS as u64) >> 32) as usize
    }

    fn record(&mut self, ret: u64, caller: u64, thunk: Option<u64>) {
        // Both addresses are hints for the same set. Repeat the caller
        // when there is no thunk, leaving every guest address usable.
        let hints = [caller, thunk.unwrap_or(caller)];
        let old = self.parts[Self::part(ret)].insert(ret, hints);
        self.len += usize::from(old.is_none());
    }

    fn get(&self, ret: u64) -> Option<[u64; 2]> {
        self.parts[Self::part(ret)].get(&ret).copied()
    }
}

#[derive(Default)]
struct Cache {
    queue: compiler::Queue,
    mixed: NumberSet<u64>,
    detached: Numbers<u64, mixed::Block>,
    isolated: link::Thread,
    profile: super::trace::Profile,
    bindings: super::import::Bindings,
    startup: Numbers<u64, u64>,
    // Boxed, since growing the map moves every value it holds.
    regions: Numbers<u64, Box<Region>>,
    // Regions that depend on each guest page, including watched tables.
    holders: Numbers<u64, Vec<u64>>,
    incoming: Numbers<u64, u64>,
    threads: Numbers<u32, link::Thread>,
    sites: usize,
    hits: Numbers<u64, u64>,
    crossings: Vec<u64>,
    recursive: NumberSet<u64>,
    callers: Callers,
    imports: NumberSet<u64>,
    settling: relay::Settling,
    placing: relay::Placing,
    checks: Numbers<u64, Box<check::Checked>>,
    checked: NumberSet<u64>,
}

impl Cache {
    fn incoming(&mut self, target: u64, pc: Option<[usize; 3]>) -> Result<()> {
        if let Some(&head) = self.incoming.get(&target) {
            let mut source = head;
            loop {
                let next = self
                    .regions
                    .get_mut(&source)
                    .unwrap()
                    .code
                    .patch_target(target, pc)?;
                if next == source {
                    break;
                }
                source = next;
            }
        }
        Ok(())
    }

    fn install(&mut self, ip: u64, mut region: Region) -> Result<()> {
        // Resolve outgoing links while the new block is still separate
        // from the map. Incoming links below include any self-edges.
        region.code.link(ip, |target| {
            self.regions.get(&target).map(|r| r.code.entries())
        })?;
        region.code.chain(ip, &mut self.incoming);
        region.for_each_page(|page| self.holders.entry(page).or_default().push(ip));
        let pc = region.code.entries();
        self.regions.insert(ip, Box::new(region));
        self.incoming(ip, Some(pc))
    }

    #[cold]
    fn stale(&self, watch: &crate::native::CodeWatch, prior: u64) -> Vec<u64> {
        let Some(pages) = watch.invalidated_since(prior) else {
            return self.regions.keys().copied().collect();
        };
        // A host page covers one or more whole 4 KiB guest pages. A
        // region can occur in several of them, but must be unlinked once.
        let mut stale = Vec::new();
        for range in pages {
            for page in range.start >> 12..range.end >> 12 {
                if let Some(holders) = self.holders.get(&page) {
                    stale.extend_from_slice(holders);
                }
            }
        }
        stale.sort_unstable();
        stale.dedup();
        stale
    }

    /// Everything these regions leave behind in the tables of a thread has to
    /// be looked for. Past a few of them, starting over costs less.
    fn invalidate_all(&mut self, stale: Vec<u64>) -> Result<()> {
        if stale.len() > 16 {
            self.threads.clear();
        }
        stale.into_iter().try_for_each(|ip| self.invalidate(ip))
    }

    fn invalidate(&mut self, ip: u64) -> Result<()> {
        self.incoming(ip, None)?;
        let old = self.regions.remove(&ip).unwrap();
        for (target, next) in old.code.unchain() {
            // A switch can branch to the same target in several slots.
            let Some(head) = self.incoming.get_mut(&target) else {
                continue;
            };
            if *head == ip {
                if next == ip {
                    self.incoming.remove(&target);
                } else {
                    *head = next;
                }
                continue;
            }
            let mut source = *head;
            loop {
                let link = self.regions.get_mut(&source).unwrap().code.next_mut(target);
                if *link == ip {
                    *link = if next == ip { source } else { next };
                    break;
                }
                if *link == source {
                    break;
                }
                source = *link;
            }
        }
        old.for_each_page(|page| {
            let holders = self.holders.get_mut(&page).unwrap();
            holders.retain(|&start| start != ip);
            if holders.is_empty() {
                self.holders.remove(&page);
            }
        });
        // No thread may keep a way into this region. The rest of its table
        // stays: filling it again takes a visit to every region there is.
        if let Some((&seed, region)) = self.regions.iter().next() {
            let pc = region.code.pc(true);
            for thread in self.threads.values_mut() {
                thread.forget(ip, &old.code, seed, pc);
            }
        } else {
            self.threads.clear();
        }
        drop(old);
        self.queue.cancel(ip);
        self.startup.remove(&ip);
        self.hits.remove(&ip);
        self.checked.remove(&ip);
        Ok(())
    }
}

// Past any of these a thread forgets all its regions, and a game stands still
// while its main thread learns them again. Five minutes of one game left that
// thread with 18 MiB of code, 38,000 cold blocks and 33,000 callers.
const CODE_BYTES: usize = 96 << 20;
const COLD_BLOCKS: usize = 1 << 19;
const CALLERS: usize = 1 << 18;
/// Visits to tier one that show how a block goes on.
const VISITS: u64 = 16;

pub(crate) struct Flow {
    aot: super::aot::Cache,
    threshold: u64,
    // How often a flight has to leave through a block before it is worth it.
    crossings: u64,
    epoch: u64,
    shape: (u64, usize, u64, bool),
    cache: Cache,
    pages: Pages,
    retry: Option<(u32, u64, u64)>,
    prefix: u64,
    tso: u8,
    unbounded: bool,
    active: bool,
    isolated: bool,
    quota: u64,
    jitter: u64,
    wanted: Vec<u64>,
}

fn threshold(value: &str) -> Option<u64> {
    match value {
        "eager" => Some(0),
        _ => value.parse().ok().filter(|&n| n > 0),
    }
}

impl Flow {
    /// The regions, the bytes of their code and the blocks with a count of visits.
    pub(crate) fn held(&self) -> [usize; 3] {
        let cache = &self.cache;
        [
            cache.regions.len(),
            self.pages.active_bytes(),
            cache.hits.len(),
        ]
    }

    /// Where the regions of this thread start.
    pub(crate) fn starts(&self) -> impl Iterator<Item = u64> + '_ {
        self.cache.regions.keys().copied()
    }

    #[cfg(test)]
    pub(crate) fn is_eager(&self) -> bool {
        self.threshold == 0
    }
    pub fn configured() -> Option<Box<Self>> {
        let count = match std::env::var("BLACK_TIER2") {
            Ok(value) => threshold(&value)?,
            Err(_) => 64,
        };
        Some(Box::new(Self::new(count)))
    }

    pub(crate) fn new(threshold: u64) -> Self {
        Self {
            aot: Default::default(),
            threshold,
            crossings: lanes::crossings(),
            epoch: 0,
            shape: (0, 0, 0, false),
            cache: Cache::default(),
            pages: Pages::new(),
            retry: None,
            prefix: 0,
            tso: crate::tso::mode(),
            unbounded: false,
            active: false,
            isolated: false,
            quota: *lanes::QUOTA.start(),
            jitter: 0x9e37_79b9_7f4a_7c15,
            wanted: Vec::new(),
        }
    }

    // On the first worker creation retire all old targets, including cached
    // returns and pending compilations. The old disk variant stays reusable.
    pub(crate) fn set_tso(&mut self, multi: bool) {
        let mode = crate::tso::for_threads(multi);
        if self.tso != mode {
            debug_assert!(!self.active);
            self.cache = Cache::default();
            self.tso = mode;
        }
    }

    // A bounded invocation must never enter a chain compiled for free-running
    // execution, including via a cached return or a pending promotion.
    pub(crate) fn set_unbounded(&mut self, enabled: bool) {
        if self.unbounded != enabled {
            debug_assert!(!self.active);
            self.cache = Cache::default();
            self.unbounded = enabled;
        }
    }

    pub(crate) fn baseline(&mut self) -> Option<&mut super::aot::Baseline> {
        self.aot.baseline(self.unbounded, self.tso)
    }

    // Host clients can also edit Image.mem between Vm::run calls, without
    // going through the guest's store barriers. Recheck *all* source spans.
    pub fn validate(&mut self, image: &Image) -> Result<()> {
        crate::tso::with_mode(self.tso, || {
            super::with_unbounded(self.unbounded, || self.aot.start(image))
        });
        self.validate_imports(image);
        let stale: Vec<_> = self
            .cache
            .regions
            .iter()
            .filter_map(|(&ip, r)| {
                (!r.code.table_valid(image) || !r.source.valid(image)).then_some(ip)
            })
            .collect();
        self.cache.invalidate_all(stale)
    }

    // A validated import can use a native handler and a linked continuation
    // in the baseline cache. Preserve that path for the caller, its optional
    // IAT thunk and the return block. These are routing hints only. The
    // baseline revalidates both the guest target and return tag at each call.
    pub fn import_return(&mut self, ret: u64) {
        if self.cache.imports.len() >= 65536 {
            self.cache.imports.clear();
        }
        self.cache.imports.insert(ret);
        if let Some([caller, thunk]) = self.cache.callers.get(ret) {
            self.cache.imports.insert(caller);
            if thunk != caller {
                self.cache.imports.insert(thunk);
            }
        }
    }

    pub fn unpin_return(&mut self, ret: u64) {
        self.cache.imports.remove(&ret);
    }

    pub fn native_successor(&mut self, ip: u64) {
        if ip < crate::pe::IMPORTS && self.cache.imports.len() < 65536 {
            self.cache.imports.insert(ip);
        }
    }

    pub fn validate_imports(&mut self, image: &Image) {
        if !self.cache.bindings.valid(image) {
            self.cache = Cache::default();
        }
    }

    pub fn has_imports(&self) -> bool {
        !self.cache.bindings.is_empty()
    }

    // A shared register thunk can dispatch both imported routines and guest
    // callbacks. Its most recent call says nothing about the next target.
    pub fn route_import(&mut self, ip: u64, image: &Image, cpu: &Cpu) -> bool {
        if !self.native_import(ip) {
            return false;
        }
        if let Ok(bytes) = image.code(ip)
            && matches!(
                bytes,
                [0xff, 0xe0..=0xe7, ..] | [0x40..=0x4f, 0xff, 0xe0..=0xe7, ..]
            )
        {
            let i = crate::wow::Decoder::with_ip(64, bytes, ip, iced_x86::DecoderOptions::NONE)
                .decode();
            let reg = i.op0_register();
            if reg.is_gpr64() && cpu.gpr[reg.number()] < crate::pe::IMPORTS {
                self.cache.imports.remove(&ip);
                return false;
            }
        }
        true
    }

    pub fn native_import(&self, ip: u64) -> bool {
        self.cache.imports.contains(&ip)
    }

    fn promote(
        &mut self,
        image: &Image,
        cpu: &Cpu,
        ip: u64,
        table: &mut crate::native::Dispatch,
    ) -> Result<bool> {
        let prediction = self.cache.profile.snapshot(ip);
        let detached = self.cache.mixed.contains(&ip);
        let hits = self.cache.hits.get(&ip).copied().unwrap_or_default();
        if hits == u64::MAX || self.cache.checks.contains_key(&ip) {
            return Ok(false);
        }
        // If a cold AOT map becomes ready during execution, do not
        // republish an already running baseline block on its next visit.
        // It can still promote normally once it gets hot.
        if hits != 0 && hits < self.threshold {
            return Ok(false);
        }
        let stamp = brief::timer();
        let cached = self
            .aot
            .lookup_variant(
                image,
                ip,
                prediction,
                detached,
                hits < self.threshold.max(1),
            )
            .filter(|(e, _)| {
                !super::order::presume()
                    || !e.sites.iter().any(|s| super::order::is_unaligned(s.ip))
            });
        brief::record(
            stamp,
            if cached.is_some() {
                Cost::Hit
            } else {
                Cost::Miss
            },
        );
        if let Some((mut e, source)) = cached {
            self.cache.queue.cancel(ip);
            super::stats::from_cache(&mut e);
            if detached {
                let block = mixed::Block::publish(&mut self.pages, ip, e, source)?;
                self.cache.detached.insert(ip, block);
                return Ok(true);
            }
            return self.install(image, cpu, ip, table, source, Some(e));
        }
        if hits < self.threshold {
            return Ok(false);
        }
        // Eager has a synchronous contract: even a single visit must use
        // tier two. Hot promotion never waits for a worker or a free slot.
        let compiler::Translation { source, emit } = if self.threshold == 0 {
            memory::with_image(image, || {
                compiler::build(ip, prediction, |p| image.code(p).ok(), detached)
            })
        } else {
            let stamp = brief::timer();
            let status = self.cache.queue.promote(image, ip, prediction, detached);
            brief::record(
                stamp,
                if matches!(&status, compiler::Status::Ready(_)) {
                    Cost::Ready
                } else {
                    Cost::Pending
                },
            );
            match status {
                compiler::Status::Waiting => return Ok(false),
                compiler::Status::Ready(result) => *result,
                compiler::Status::Unavailable => {
                    self.cache.hits.insert(ip, u64::MAX);
                    return Ok(false);
                }
            }
        };
        if let Some(e) = &emit {
            let stamp = brief::timer();
            self.aot
                .record_variant(image, ip, prediction, detached, e, &source);
            brief::record(stamp, Cost::Record);
        }
        if detached && let Some(e) = emit {
            let block = mixed::Block::publish(&mut self.pages, ip, e, source)?;
            self.cache.detached.insert(ip, block);
            return Ok(true);
        }
        self.install(image, cpu, ip, table, source, emit)
    }

    fn refresh(&mut self, image: &Image, table: &mut crate::native::Dispatch) {
        table.retire(image);
        let epoch = table.generation;
        let shape = (
            image.jit_base() as u64,
            image.main_len,
            image.readonly_end,
            image.mem.on_code_write.is_some(),
        );
        if self.shape != shape
            || self.pages.active_bytes() >= CODE_BYTES
            // Bound cold counters independently of installed code, which has
            // none. AOT regions use the executable byte budget, not a second
            // slot limit that flushes linked code when the walk wraps around.
            || self.cache.hits.len() >= COLD_BLOCKS
            || self.cache.callers.len >= CALLERS
            || self.cache.sites >= 65536
        {
            // No surviving region can reach a removed block when discarding
            // the entire cache. Individual removals use Cache::invalidate.
            self.cache = Cache::default();
            self.epoch = epoch;
            self.shape = shape;
        } else if self.epoch != epoch {
            let watch = image.code_watch();
            let prior = std::mem::replace(&mut self.epoch, epoch);
            let stale = self.cache.stale(watch, prior);
            // A failed edge patch must never leave a reachable stale PC.
            if self.cache.invalidate_all(stale).is_err() {
                self.cache = Cache::default();
            }
        }
        self.relay_when_settled(table);
        if self.cache.hits.is_empty() {
            table.clear_bridge();
        }
    }

    // A worker owns its region cache. Snapshot a bounded executable window,
    // terminating the region at any edge outside it. No guest pointers or
    // page registrations are available to the off-lock compiler.
    pub(crate) fn promotion_job(
        &mut self,
        image: &Image,
        ip: u64,
        table: &mut crate::native::Dispatch,
    ) -> Option<crate::vm::HostJob> {
        // Demand promotion is handled by the nonblocking worker pool.
        // In eager mode B's HostJob still compiles the very first visit
        // without holding the VM lock or racing a mutable Image.
        if self.threshold != 0 {
            return None;
        }
        self.refresh(image, table);
        if self.retry.is_some()
            || self.cache.hits.get(&ip) == Some(&u64::MAX)
            || self.cache.regions.contains_key(&ip)
            || self.cache.detached.contains_key(&ip)
        {
            return None;
        }
        let bytes = image.code(ip).ok()?.to_vec();
        let prediction = self.cache.profile.snapshot(ip);
        let tso = self.tso;
        Some(Box::new(move || {
            let result = crate::tso::with_mode(tso, || {
                memory::concurrent(|| {
                    compiler::translate(ip, prediction, |p| {
                        bytes.get(usize::try_from(p.checked_sub(ip)?).ok()?..)
                    })
                })
            });
            Box::new(move |vm| {
                if vm.ip != ip || !result.valid(&vm.image) {
                    return Ok(());
                }
                if let Some(flow) = &mut vm.tier2
                    && flow.tso == tso
                {
                    flow.refresh(&vm.image, &mut vm.table);
                    flow.pages.pack = vm.pages.pack;
                    let mappings = flow.pages.mappings;
                    if crate::tso::with_mode(tso, || {
                        flow.install(
                            &vm.image,
                            &vm.cpu,
                            ip,
                            &mut vm.table,
                            result.source,
                            result.emit,
                        )
                    })? {
                        vm.pages.mappings += flow.pages.mappings - mappings;
                        vm.compiled += 1;
                    }
                }
                Ok(())
            })
        }))
    }

    fn install(
        &mut self,
        image: &Image,
        cpu: &Cpu,
        ip: u64,
        table: &mut crate::native::Dispatch,
        source: Vec<(u64, Vec<u8>)>,
        emit: Option<Emit>,
    ) -> Result<bool> {
        let hits = self.cache.hits.entry(ip).or_default();
        let Some(mut e) = emit else {
            *hits = u64::MAX;
            return Ok(false);
        };
        if !(image.mem.on_code_write.is_some() && super::parallel())
            && super::import::prefer_baseline(image, cpu, &e)
        {
            self.cache.imports.insert(ip);
            return Ok(false);
        }
        if let Some(ExitKind::Call {
            target: Some(callee),
            ret,
        }) = e.exits.last().map(|x| x.kind)
            && callee == ip
        {
            self.cache.recursive.insert(ret);
        }
        e.recursive_return = self.cache.recursive.contains(&ip);
        if check::enabled() && !e.path.is_empty() && !self.cache.checked.contains(&ip) {
            self.cache.checked.insert(ip);
            match check::Checked::new(ip, e, source, image, &mut self.pages, table) {
                Ok(checked) => {
                    self.cache.checks.insert(ip, Box::new(checked));
                    table.unlink(ip);
                    return Ok(false);
                }
                Err(back) => {
                    let (e, source) = *back;
                    return self.install(image, cpu, ip, table, source, Some(e));
                }
            }
        }
        if source
            .iter()
            .any(|(p, bytes)| !table.track(image, *p..*p + bytes.len() as u64))
        {
            // Concurrent and shared mappings can change during an invocation.
            if image.mem.on_code_write.is_none() && !image.has_shared_alias(ip) {
                self.cache.mixed.insert(ip);
                *hits = self.threshold.max(1);
                return self.promote(image, cpu, ip, table);
            }
            *hits = u64::MAX;
            return Ok(false);
        }
        if let Some(ExitKind::Call { target, ret }) = e.exits.last().map(|x| x.kind) {
            self.cache.callers.record(ret, ip, target);
        }
        check::dump(ip, &source, &e.words);
        self.cache.profile.record(ip, &e);
        if e.startup {
            self.cache.startup.insert(ip, 0);
        }
        let stamp = brief::timer();
        let code = super::import::with_call(&mut self.cache.bindings, image, cpu, &e, || {
            link::publish_for(
                &mut self.pages,
                ip,
                &e,
                &mut self.cache.sites,
                image,
                cpu,
                table,
            )
        })?;
        brief::record(stamp, Cost::Publish);
        let stamp = brief::timer();
        let pc = code.pc(true);
        self.cache.install(
            ip,
            Region {
                code,
                source: if image.mem.on_code_write.is_some() {
                    Source::watched(source)
                } else {
                    source.into()
                },
            },
        )?;
        // It counts as hot from now on, see `slice`.
        self.cache.hits.remove(&ip);
        for thread in self.cache.threads.values_mut() {
            if crate::jit2::parallel() && !thread.is_empty() {
                thread.seed(ip, pc);
            }
        }
        // Retire a baseline destination only once its replacement is reachable.
        // During promotion other baseline edges can keep executing it.
        table.unlink(ip);
        brief::record(stamp, Cost::Install);
        Ok(true)
    }

    pub fn baseline_only(&self, ip: u64) -> bool {
        self.cache.hits.get(&ip) == Some(&u64::MAX) && !self.native_import(ip)
    }

    // A private baseline backedge can account for many executions with
    // one dispatch. Avoid cutting the final short slice into two pieces.
    pub fn slice(&self, ip: u64, left: u64) -> u64 {
        let hits = self.cache.hits.get(&ip).copied().unwrap_or(0);
        if hits == u64::MAX {
            return left;
        }
        let until = if hits >= self.threshold
            || self.cache.regions.contains_key(&ip)
            || self.cache.queue.pending(ip)
        {
            4096
        } else {
            (self.threshold - hits).max(16)
        };
        if left <= until.saturating_mul(2) {
            left
        } else {
            until
        }
    }

    pub fn fallback(&mut self, ip: u64, next: u64, cpu: &mut Cpu, steps: u64, runs: u64) {
        if cpu.trap == 1 && self.prefix != 0 {
            cpu.completed += self.prefix;
            // A test running shipped code has no instruction counter.
            // Undo the prefix only if tier two counted it before the retry.
            #[cfg(test)]
            if super::counts_steps() {
                cpu.steps -= self.prefix;
            }
        }
        if cpu.jit.miss != 0 {
            self.cache.callers.record(cpu.jit.miss, ip, None);
        }
        let hits = self.cache.hits.entry(ip).or_default();
        *hits = hits.saturating_add(runs.max(1));
        // A chained flight may end in a different block of the same hot
        // loop. Promote its observed continuation on the next dispatch.
        if cpu.remaining == 0
            && runs >= self.threshold
            && ip != next
            && next < crate::pe::IMPORTS
            && cpu.trap == 0
            && !self.cache.regions.contains_key(&next)
        {
            let next_hits = self.cache.hits.entry(next).or_default();
            *next_hits = (*next_hits).max(self.threshold);
        }
        super::stats::fallback(steps);
    }

    pub fn prepare(
        &mut self,
        image: &mut Image,
        cpu: &mut Cpu,
        ip: u64,
        table: &mut crate::native::Dispatch,
        pages: &mut Pages,
        compiled: &mut u64,
    ) -> Result<Option<Flight>> {
        self.refresh(image, table);
        self.prefix = 0;
        if let Some((thread, next, prefix)) = self.retry.take()
            && (thread, next) == (image.tid, ip)
        {
            self.prefix = prefix;
            return Ok(None);
        }
        let reheat = self.cache.startup.get_mut(&ip).is_some_and(|n| {
            *n += 1;
            *n >= self.threshold.max(2)
        });
        if (self.cache.profile.enter(ip) || reheat) && self.cache.regions.contains_key(&ip) {
            self.cache.invalidate(ip)?;
            // Code from the static walk never ran in tier one, so nobody knows
            // which side of its jumps the program uses.
            let left = if reheat { VISITS } else { 0 };
            let hits = self.threshold.saturating_sub(left).max(1);
            self.cache.hits.insert(ip, hits);
        }
        if self
            .cache
            .detached
            .get(&ip)
            .is_some_and(|b| !b.valid(image))
        {
            self.cache.detached.remove(&ip);
        }
        if !self.cache.regions.contains_key(&ip) && !self.cache.detached.contains_key(&ip) {
            // Keep page ownership and eviction independent, but report both
            // tiers in the VM's cumulative publication counters.
            self.pages.pack = pages.pack;
            let mappings = self.pages.mappings;
            if !crate::tso::with_mode(self.tso, || {
                super::with_unbounded(self.unbounded, || self.promote(image, cpu, ip, table))
            })? {
                return Ok(self.baseline_flight(image, cpu, ip, table));
            }
            pages.mappings += self.pages.mappings - mappings;
            *compiled += 1;
            *compiled += self.place_successors(image, cpu, ip, table)?;
        }
        Ok(self.enter_cached(image, cpu, ip, Some(table)))
    }

    /// Run a region that has to prove itself. Returns where to go on.
    #[cold]
    pub(crate) fn check(
        &mut self,
        image: &mut Image,
        cpu: &mut Cpu,
        ip: u64,
        table: &mut crate::native::Dispatch,
    ) -> Result<Option<u64>> {
        self.refresh(image, table);
        if self.retry.is_some() || self.active {
            return Ok(None);
        }
        if !self.cache.checks.contains_key(&ip) {
            if self.cache.regions.contains_key(&ip) || self.cache.detached.contains_key(&ip) {
                return Ok(None);
            }
            crate::tso::with_mode(self.tso, || {
                super::with_unbounded(self.unbounded, || self.promote(image, cpu, ip, table))
            })?;
        }
        let Some(checked) = self.cache.checks.get_mut(&ip) else {
            return Ok(None);
        };
        if !checked.valid(image) {
            self.cache.checks.remove(&ip);
            self.cache.checked.remove(&ip);
            return Ok(None);
        }
        if checked.passed() {
            // Now that the program is here again, like any other region.
            let checked = self.cache.checks.remove(&ip).unwrap();
            crate::tso::with_mode(self.tso, || {
                super::with_unbounded(self.unbounded, || {
                    self.install(image, cpu, ip, table, checked.source, Some(checked.emit))
                })
            })?;
            return Ok(None);
        }
        image.sync_memory();
        Ok(match checked.run(image, cpu, table) {
            check::Outcome::Next(next) => Some(next),
            check::Outcome::Fault => None,
            check::Outcome::Unaligned(at, next) => {
                super::order::unaligned(at);
                self.cache.checks.remove(&ip);
                self.cache.checked.remove(&ip);
                self.cache.hits.insert(ip, self.threshold.max(1));
                Some(next)
            }
            check::Outcome::Failed(next) => {
                self.cache.checks.remove(&ip);
                self.cache.hits.insert(ip, u64::MAX);
                Some(next)
            }
        })
    }

    #[cfg(any(target_os = "android", black_mac_vulkan))]
    pub(crate) fn isolated_continuation(&self) -> bool {
        self.isolated && self.retry.is_none()
    }

    #[cfg(any(target_os = "android", black_mac_vulkan))]
    pub(crate) fn continuation(
        &mut self,
        image: &mut Image,
        cpu: &mut Cpu,
        ip: u64,
        table: &mut crate::native::Dispatch,
    ) -> Option<Flight> {
        if !self.unbounded || self.retry.is_some() || self.active || self.native_import(ip) {
            return None;
        }
        self.refresh(image, table);
        if self
            .cache
            .detached
            .get(&ip)
            .is_some_and(|b| !b.valid(image))
        {
            return None;
        }
        self.prefix = 0;
        self.enter_cached(image, cpu, ip, None)
    }

    fn baseline_flight(
        &mut self,
        image: &mut Image,
        cpu: &mut Cpu,
        ip: u64,
        table: &crate::native::Dispatch,
    ) -> Option<Flight> {
        if !self.baseline_only(ip) || self.has_imports() || !link::bridge::ready(cpu) {
            return None;
        }
        self.enter_cached(image, cpu, ip, Some(table))
    }

    fn enter_cached(
        &mut self,
        image: &mut Image,
        cpu: &mut Cpu,
        ip: u64,
        table: Option<&crate::native::Dispatch>,
    ) -> Option<Flight> {
        // Never put the address of an unwatched block into a linked cache.
        let (pc, state, baseline) = if let Some(block) = self.cache.detached.get(&ip) {
            self.isolated = true;
            let pc = block.pc();
            (pc, self.cache.isolated.prepare(0, ip, pc), false)
        } else if let Some(region) = self.cache.regions.get(&ip) {
            self.isolated = false;
            let pc = region.code.pc(true);
            let thread = self.cache.threads.entry(image.tid).or_default();
            (pc, thread.prepare(self.cache.sites, ip, pc), false)
        } else {
            let pc = table?.bridge_entry(ip)?;
            let thread = self.cache.threads.get_mut(&image.tid)?;
            self.isolated = false;
            (pc, thread.resume(self.cache.sites)?, true)
        };
        image.sync_memory();
        self.active = true;
        Some(Flight {
            #[cfg(target_os = "macos")]
            stores: image.store_map(),
            tid: image.tid,
            unbounded: self.unbounded && !self.isolated,
            base: image.jit_base(),
            cpu,
            pc,
            state,
            baseline_ip: baseline.then_some(ip),
            table: table
                .filter(|t| !self.isolated && t.has_bridge())
                .map_or(std::ptr::null(), std::ptr::from_ref),
            lanes: false,
            regions: &raw const self.cache.regions,
        })
    }

    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    pub(crate) fn destination(&self, ip: u64) -> &'static str {
        if self.retry.is_some_and(|(_, next, _)| next == ip) {
            "retry"
        } else if self.cache.regions.contains_key(&ip) {
            "compiled"
        } else if self.cache.detached.contains_key(&ip) || self.cache.mixed.contains(&ip) {
            "mixed"
        } else if self.cache.imports.contains(&ip) {
            "native"
        } else if self.cache.queue.pending(ip) {
            "queued"
        } else {
            match self.cache.hits.get(&ip).copied() {
                Some(u64::MAX) => "baseline",
                Some(n) if n >= self.threshold => "ready",
                Some(_) => "warming",
                None => "cold",
            }
        }
    }

    pub fn active(&self) -> bool {
        self.active
    }

    // A baseline exit already carries the exact trap, progress and budget.
    // Let the VM finish it without applying the tier-two retry protocol.
    pub fn complete(&mut self, tid: u32, cpu: &mut Cpu, next: u64) -> bool {
        debug_assert!(self.active);
        self.active = false;
        self.cache.profile.leave(next, cpu.trap == 0);
        let thread = if self.isolated {
            &mut self.cache.isolated
        } else {
            self.cache.threads.get_mut(&tid).unwrap()
        };
        if super::stats::enabled() {
            super::stats::executed(thread.executed(), thread.cached());
        }
        if thread.baseline_exit() {
            return true;
        }
        if cpu.trap == 4 || cpu.trap & 255 == super::service::TAG {
            return false;
        }
        if cpu.trap != 0 {
            if !self.unbounded || self.isolated {
                cpu.remaining += 1;
            }
            self.retry = Some((tid, next, cpu.completed));
            if std::mem::take(&mut cpu.jit.unaligned) {
                self.realign(next);
            }
            cpu.trap = 0;
            cpu.fault = 0;
            cpu.completed = 0;
        } else if let Some(prefix) = thread.bailout() {
            self.retry = Some((tid, next, prefix));
        }
        false
    }
}

impl Flow {
    // Rebuild every region holding an access that turned out unaligned. The
    // compiler consults the same set, so the next version keeps a barrier.
    #[cold]
    fn realign(&mut self, ip: u64) {
        super::order::unaligned(ip);
        let stale: Vec<_> = self
            .cache
            .holders
            .get(&(ip >> 12))
            .into_iter()
            .flatten()
            .copied()
            .filter(|start| {
                self.cache.regions[start]
                    .source
                    .ranges()
                    .any(|r| r.contains(&ip))
            })
            .collect();
        for start in stale {
            if self.cache.invalidate(start).is_err() {
                self.cache = Cache::default();
                return;
            }
            self.cache.hits.insert(start, self.threshold.max(1));
        }
    }
}

// Prepared under the world lock. The owning Context pins CPU and Flow
// until its Host publishes the return. No Rc or VM borrow leaves the lock.
pub(crate) struct Flight {
    #[cfg(target_os = "macos")]
    stores: *const crate::native::faults::StoreMap,
    tid: u32,
    unbounded: bool,
    base: *mut u8,
    cpu: *mut Cpu,
    pc: usize,
    state: *mut (),
    baseline_ip: Option<u64>,
    table: *const crate::native::Dispatch,
    // Cross between tiers with native imports enabled on both sides.
    lanes: bool,
    // Every installed region. Only `alternate` reads it, while Flow is pinned.
    regions: *const Numbers<u64, Box<Region>>,
}
impl Flight {
    pub(crate) fn interrupt(&self) -> *mut std::sync::atomic::AtomicU32 {
        unsafe { &raw mut (*self.cpu).interrupt }
    }

    /// # Safety
    /// CPU, mapping and this thread's translation cache must remain pinned
    /// until return. Only the interrupt word may be accessed concurrently.
    pub(crate) unsafe fn run(self) -> u64 {
        if self.lanes {
            return unsafe { self.alternate() };
        }
        if !self.table.is_null() {
            return unsafe { self.cross() };
        }
        unsafe { self.optimized() }
    }

    unsafe fn optimized(&self) -> u64 {
        let next = unsafe { self.translated() };
        // A load may rely on the next one to order what follows. That one
        // never completed if it faulted.
        if unsafe { (*self.cpu).trap } != 0 {
            std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
        }
        next
    }

    unsafe fn translated(&self) -> u64 {
        let enter = move || unsafe {
            abi::enter(
                &mut *self.cpu,
                self.base,
                self.pc,
                self.state,
                self.unbounded,
            )
        };
        #[cfg(target_os = "macos")]
        if !self.stores.is_null() {
            return crate::native::faults::run(
                self.cpu,
                std::ptr::null(),
                self.base,
                self.stores,
                self.tid,
                enter,
            );
        }
        crate::native::faults::set_guest_tid(self.tid);
        enter()
    }
}

impl Drop for Flow {
    fn drop(&mut self) {
        self.aot.finish();
        super::stats::report();
    }
}
