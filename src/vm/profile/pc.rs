use super::*;

const MAX: usize = 32768;

pub(in crate::vm) struct Samples {
    pub(in crate::vm) next: u64,
    pub(in crate::vm) next_exit: u64,
    pub(super) exits: Option<Box<exits::Window>>,
    random: u64,
    selection: u64,
    sites: Vec<(u32, u64)>,
    dropped: usize,
    pub(super) links: Option<Box<links::Window>>,
}

impl Default for Samples {
    fn default() -> Self {
        Self {
            next: u64::MAX,
            next_exit: u64::MAX,
            exits: None,
            random: 0x452821e638d01377,
            selection: 0x243f6a8885a308d3,
            sites: Vec::new(),
            dropped: 0,
            links: None,
        }
    }
}

impl Samples {
    pub(super) fn draw(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    pub(in crate::vm) fn seed(&mut self) -> u64 {
        Self::draw(&mut self.random)
    }

    pub(in crate::vm) fn interval(random: &mut u64) -> u64 {
        1 + (Self::draw(random) >> 49)
    }

    fn schedule(&mut self, now: u64) {
        // Vary the block budget independently of loop lengths and scheduler quanta.
        self.next = now.saturating_add(Self::interval(&mut self.random));
    }

    pub(in crate::vm) fn hit(&mut self, now: u64, tid: u32, pc: u64) {
        // An outer dispatch can resume with a deadline already sampled by a nested callback.
        if now >= self.next {
            self.record(tid, pc);
            self.schedule(now);
        }
    }

    pub(in crate::vm) fn collect(&mut self, now: u64, tid: u32, sites: &mut Vec<u64>) {
        if !sites.is_empty() {
            for pc in sites.drain(..) {
                self.record(tid, pc);
            }
            if now >= self.next {
                self.schedule(now);
            }
        }
    }

    fn record(&mut self, tid: u32, pc: u64) {
        if self.sites.len() < MAX {
            self.sites.push((tid, pc));
        } else {
            // Reservoir sampling keeps the end of long frames visible without moving deadlines.
            self.dropped += 1;
            let seen = (MAX + self.dropped) as u128;
            let slot = ((Self::draw(&mut self.selection) as u128 * seen) >> 64) as usize;
            if slot < MAX {
                self.sites[slot] = (tid, pc);
            }
        }
    }
}

#[derive(Default)]
struct Hot {
    function: Option<u64>,
    hits: usize,
    peak: usize,
    pc: u64,
}

fn routines(sites: &[(u32, u64)], mut resolve: impl FnMut(u64) -> Option<u64>) -> Vec<Hot> {
    let mut totals = HashMap::<u64, Hot>::new();
    for block in sites.chunk_by(|a, b| a.1 == b.1) {
        let pc = block[0].1;
        if pc >= crate::pe::IMPORTS {
            continue;
        }
        let function = resolve(pc);
        let entry = totals.entry(function.unwrap_or(pc)).or_default();
        entry.function = function;
        entry.hits += block.len();
        if entry.peak < block.len() {
            entry.peak = block.len();
            entry.pc = pc;
        }
    }
    let mut top: Vec<_> = totals.into_values().collect();
    top.sort_unstable_by_key(|h| (std::cmp::Reverse(h.hits), h.pc));
    top.truncate(3);
    top
}

impl Vm<'_> {
    pub(in crate::vm) fn sample_window(&mut self, api: u8, count: u64) {
        self.perf_symbols();
        self.close_calls(api, count);
        self.close_flushes(api, count);
        self.close_exits(api, count);
        if !self.instrumented() {
            return;
        }
        if self.samples.next == u64::MAX {
            self.samples.schedule(self.blocks);
            return;
        }
        self.samples.sites.sort_unstable();
        let mut threads: Vec<_> = self.samples.sites.chunk_by(|a, b| a.0 == b.0).collect();
        threads.sort_unstable_by_key(|s| (std::cmp::Reverse(s.len()), s[0].0));
        let mut resolve = self.sys.sampled_functions(&self.image);
        for thread in threads.into_iter().take(4) {
            let mut line = format!(
                "compat pc{api} count={count} total={} dropped={} tid={} n={}",
                self.samples.sites.len(),
                self.samples.dropped,
                thread[0].0,
                thread.len()
            );
            for h in routines(thread, &mut resolve) {
                let Some((site, _)) = self.sys.module_site(&self.image, h.pc) else {
                    continue;
                };
                let Ok(code) = self.image.code(h.pc) else {
                    continue;
                };
                let op = Decoder::with_ip(64, code, h.pc, DecoderOptions::NONE)
                    .decode()
                    .code();
                let function = h
                    .function
                    .and_then(|ip| self.sys.module_site(&self.image, ip))
                    .map(|(site, _)| site)
                    .unwrap_or_else(|| "leaf".into());
                write!(
                    line,
                    " fn={function} hits={} pc={site} peak={} op={op:?}",
                    h.hits, h.peak
                )
                .unwrap();
            }
            eprintln!("{line}");
        }
        self.samples.sites.clear();
        self.samples.dropped = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_budget_is_bounded_and_does_not_double_count_nested_exits() {
        let mut samples = Samples::default();
        samples.schedule(0);
        let mut phases = 0u32;
        for _ in 0..MAX + 1 {
            let now = samples.next;
            phases |= 1 << (now & 31);
            samples.hit(now, 3, 17);
            assert!((1..=32768).contains(&(samples.next - now)));
            samples.hit(now, 4, 92);
        }
        assert_eq!(phases, u32::MAX);
        assert_eq!(samples.sites, vec![(3, 17); MAX]);
        assert_eq!(samples.dropped, 1);
    }

    #[test]
    fn full_windows_sample_late_blocks_without_changing_dispatch_deadlines() {
        let mut samples = Samples::default();
        let mut control = Samples::default();
        samples.schedule(0);
        control.schedule(0);
        for n in 0..MAX * 4 {
            let now = control.next;
            samples.hit(now, (n / MAX) as u32, n as u64);
            control.schedule(now);
            assert_eq!(samples.next, control.next);
        }
        assert_eq!(samples.sites.len(), MAX);
        assert_eq!(samples.dropped, MAX * 3);
        let mut counts = [0; 4];
        for (tid, _) in samples.sites {
            counts[tid as usize] += 1;
        }
        assert!(counts.iter().all(|n| (7600..8800).contains(n)));
    }

    #[test]
    fn groups_by_unwind_entry_and_keeps_distinct_leaf_blocks() {
        let sites = [
            (1, 7),
            (1, 8),
            (1, 8),
            (1, 18),
            (1, 19),
            (1, crate::pe::IMPORTS),
        ];
        let top = routines(&sites, |pc| (pc < 10).then_some(6));
        assert_eq!(top.len(), 3);
        assert_eq!(
            (top[0].function, top[0].hits, top[0].pc, top[0].peak),
            (Some(6), 3, 8, 2)
        );
        assert_eq!(top[1].pc, 18);
        assert_eq!(top[2].pc, 19);
    }

    #[test]
    fn profiling_preserves_dispatch_limit_and_guest_state() {
        let mut v = crate::tests::vm(&[0x48, 0xff, 0xc0, 0xeb, 0xfb]);
        v.limit = 123456;
        v.sys.load = Some(Box::new(crate::win::load::Load::new()));
        v.sample_window(11, 1);
        assert_eq!(v.run().unwrap_err(), "dispatch limit");
        assert_eq!(v.blocks, v.limit);
        assert_eq!(v.cpu.gpr[0], v.limit);
        assert!(!v.samples.sites.is_empty());
        assert!(v.samples.sites.iter().all(|&s| s == (1, v.image.entry)));
        v.sample_window(11, 512);
        assert!(v.samples.sites.is_empty());
    }
}
