//! What the translator holds, for BLACK_MEMORY_STATS=1.
use super::*;
use crate::hash::{NumberSet, Numbers};
use crate::jit2::flow::Flow;
use crate::native::Pages;
use std::fmt::Write;
use std::time::{Duration, Instant};

const PERIOD: Duration = Duration::from_secs(10);
/// With more regions than this, one address of `SAMPLE` stands for the others.
const EXACT: usize = 1 << 16;
const SAMPLE: u64 = 16;

/// When to tell it again, if ever.
pub(in crate::vm) struct Telling(Option<Instant>);

impl Telling {
    pub(in crate::vm) fn configured() -> Self {
        let on = std::env::var_os("BLACK_MEMORY_STATS").is_some_and(|v| v == "1");
        Self(on.then(Instant::now))
    }
}

struct Tier2 {
    tid: u32,
    regions: usize,
    code: usize,
    counted: usize,
}

struct Held {
    blocks: usize,
    code: usize,
    records: usize,
    retired: usize,
    faults: usize,
    threads: Vec<Tier2>,
    // Guest addresses with a region in some thread.
    distinct: usize,
    mapped: usize,
    free: usize,
    // What of it still takes memory.
    spare: usize,
    forgotten: String,
}

impl Held {
    fn text(&self) -> String {
        let mb = |bytes: usize| bytes as f64 / 1048576.0;
        let mut text = format!(
            "compat translator_memory tier1_blocks={} tier1_code_mb={:.1} tier1_records_mb={:.1} fault_records_mb={:.1} region_mb={:.1} region_used_mb={:.1} region_free_mb={:.1} region_spare_mb={:.1} region_retired_mb={:.1} {}",
            self.blocks,
            mb(self.code),
            mb(self.records),
            mb(self.faults),
            mb(self.mapped),
            mb(self.mapped - self.free),
            mb(self.free),
            mb(self.spare),
            mb(self.retired),
            self.forgotten,
        );
        let sum = |of: fn(&Tier2) -> usize| self.threads.iter().map(of).sum::<usize>();
        write!(
            text,
            "\ncompat translator_tier2 threads={} regions={} distinct={} code_mb={:.1} counted={} by_thread=",
            self.threads.len(),
            sum(|t| t.regions),
            self.distinct,
            mb(sum(|t| t.code)),
            sum(|t| t.counted),
        )
        .unwrap();
        for (i, t) in self.threads.iter().enumerate() {
            let comma = if i == 0 { "" } else { "," };
            write!(
                text,
                "{comma}{}:{}/{:.1}/{}",
                t.tid,
                t.regions,
                mb(t.code),
                t.counted
            )
            .unwrap();
        }
        text
    }
}

impl Vm<'_> {
    fn translator_memory(&self) -> Held {
        let queue = self.scheduler.queue.iter().map(|c| &**c);
        let contexts = queue.chain(self.scheduler.pools.idle());
        let flows: Vec<(u32, &Flow)> = (self.tier2.as_deref().map(|flow| (self.image.tid, flow)))
            .into_iter()
            .chain(contexts.filter_map(|ctx| Some((ctx.tid, ctx.tier2.as_deref()?))))
            .collect();
        let mut threads: Vec<_> = flows
            .iter()
            .map(|&(tid, flow)| {
                let [regions, code, counted] = flow.held();
                Tier2 {
                    tid,
                    regions,
                    code,
                    counted,
                }
            })
            .collect();
        threads.sort_unstable_by_key(|t| std::cmp::Reverse(t.regions));
        let every = if threads.iter().map(|t| t.regions).sum::<usize>() > EXACT {
            SAMPLE
        } else {
            1
        };
        let starts = flows.iter().flat_map(|(_, flow)| flow.starts());
        let distinct: NumberSet<u64> = starts
            .filter(|ip| (ip.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 32).is_multiple_of(every))
            .collect();
        let [mapped, free, spare] = Pages::regions();
        Held {
            blocks: self.cache.len(),
            code: self.pages.active_bytes(),
            records: self.cache.bytes(),
            retired: self.pages.retired_bytes() + self.forgetting.retired_bytes(),
            faults: crate::native::faults::bytes(),
            threads,
            distinct: distinct.len() * every as usize,
            mapped,
            free,
            spare,
            forgotten: self.forgetting.text(),
        }
    }

    /// Called with the world lock held, between two flights of this thread.
    #[inline]
    pub(in crate::vm) fn tell_memory(&mut self, now: bool) {
        if let Some(next) = self.telling.0
            && (now || next <= Instant::now())
        {
            self.telling.0 = Some(Instant::now() + PERIOD);
            eprintln!("{}", self.translator_memory().text());
            // Reading the mappings takes a while, and nobody has to wait for it.
            let base = self.image.jit_base() as usize;
            let guest = base..base.saturating_add(self.image.jit_len());
            let shared = std::thread::spawn(move || {
                if let Ok(file) = std::fs::File::open("/proc/self/smaps")
                    && let Ok(report) =
                        mappings(std::io::BufReader::with_capacity(65536, file), guest)
                {
                    eprintln!("{report}");
                }
            });
            if now {
                _ = shared.join();
            }
        }
    }
}

#[derive(Default)]
struct Mapping {
    bytes: usize,
    count: usize,
    pss: usize,
    swap_pss: usize,
}

// Read smaps just once, off the game and driver threads. Reuse a line buffer
// since the mappings themselves can take many megabytes of text.
fn mappings(
    mut file: impl std::io::BufRead,
    guest: std::ops::Range<usize>,
) -> std::io::Result<String> {
    let mut rows = std::collections::HashMap::<String, Mapping>::new();
    let mut row = None;
    // Two views of the same shared file (e.g. writable and executable JIT
    // pages) can report the same swapped pages, absent from SwapPss.
    let mut parts = Numbers::<(u64, u64), (String, usize, usize)>::default();
    let mut part = None;
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        if file.read_until(b'\n', &mut bytes)? == 0 {
            break;
        }
        let line = String::from_utf8_lossy(&bytes);
        let mut fields = line.split_ascii_whitespace();
        let first = fields.next().unwrap_or_default();
        if !first.ends_with(':') {
            row = None;
            part = None;
            let Some((start, end)) = first.split_once('-') else {
                continue;
            };
            let (Ok(start), Ok(end)) = (
                usize::from_str_radix(start, 16),
                usize::from_str_radix(end, 16),
            ) else {
                continue;
            };
            let size = end.saturating_sub(start);
            let shared = fields.next().is_some_and(|p| p.ends_with('s'));
            let offset = fields.next().and_then(|s| u64::from_str_radix(s, 16).ok());
            let Some(inode) = fields.nth(1).and_then(|s| s.parse::<u64>().ok()) else {
                continue;
            };
            let path = fields.next().map_or("", |first| {
                let at = first.as_ptr() as usize - line.as_ptr() as usize;
                line[at..].trim_end()
            });
            let name = path.rsplit('/').next().unwrap_or(path);
            let name = match name {
                "" if guest.contains(&start) && end <= guest.end => "guest",
                "" => "unnamed",
                n if n.contains("scudo:secondary") && size >= 1 << 20 => {
                    &format!("malloc_of_{}_mb", size >> 20)
                }
                n => n,
            };
            let r = rows.entry(name.to_owned()).or_default();
            r.bytes += size;
            r.count += 1;
            row = Some(r);
            if shared
                && inode != 0
                && let Some(offset) = offset
            {
                part = Some(parts.entry((inode, offset)).or_insert_with(|| {
                    (
                        name.split_ascii_whitespace()
                            .next()
                            .unwrap_or(name)
                            .to_owned(),
                        0,
                        0,
                    )
                }));
            }
            continue;
        }
        let Some(r) = row.as_mut() else { continue };
        let mut kb = || {
            fields
                .next()
                .and_then(|n| n.parse::<usize>().ok())
                .unwrap_or(0)
        };
        match first {
            "Pss:" => r.pss += kb(),
            "SwapPss:" => r.swap_pss += kb(),
            "Rss:" => {
                if let Some(p) = part.as_mut() {
                    p.1 = p.1.max(kb())
                }
            }
            "Swap:" => {
                if let Some(p) = part.as_mut() {
                    p.2 = p.2.max(kb())
                }
            }
            _ => {}
        }
    }
    let mut rows: Vec<_> = rows.into_iter().collect();
    rows.sort_unstable_by(|(a, x), (b, y)| {
        (y.pss + y.swap_pss)
            .cmp(&(x.pss + x.swap_pss))
            .then(a.cmp(b))
    });
    let mut held = String::from("compat process_memory");
    let mut pages = format!(
        "compat process_pages pss_mb={} swap_pss_mb={}",
        rows.iter().map(|(_, r)| r.pss).sum::<usize>() >> 10,
        rows.iter().map(|(_, r)| r.swap_pss).sum::<usize>() >> 10
    );
    for (name, r) in rows.iter().take(24) {
        write!(
            held,
            " \"{name:.48}\"={}/{}_mb/{}",
            (r.pss + r.swap_pss) >> 10,
            r.bytes >> 20,
            r.count
        )
        .unwrap();
        write!(
            pages,
            " \"{name:.48}\"={}/{}",
            r.pss >> 10,
            r.swap_pss >> 10
        )
        .unwrap();
    }
    let mut names = Numbers::<String, [usize; 2]>::default();
    for (name, resident, swap) in parts.into_values() {
        let sum = names.entry(name).or_default();
        sum[0] += resident;
        sum[1] += swap;
    }
    let mut names: Vec<_> = names
        .into_iter()
        .filter(|(_, n)| n[0] + n[1] != 0)
        .collect();
    names.sort_unstable_by(|(a, x), (b, y)| (y[0] + y[1]).cmp(&(x[0] + x[1])).then(a.cmp(b)));
    let sum = |i: usize| names.iter().map(|(_, n)| n[i]).sum::<usize>() >> 10;
    let mut text = format!(
        "compat shared_memory resident_mb={} swap_mb={}",
        sum(0),
        sum(1)
    );
    for (name, [resident, swap]) in names.iter().take(12) {
        write!(text, " \"{name}\"={}/{}", resident >> 10, swap >> 10).unwrap();
    }
    Ok(format!("{held}\n{pages}\n{text}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_pages_split_resident_from_proportional_swap() {
        let maps = b"100000-300000 rw-p 00000000 00:00 0
Pss: 1024 kB
Swap: 1024 kB
SwapPss: 512 kB
300000-500000 rw-p 00000000 00:00 0
SwapPss: 512 kB
600000-700000 rw-p 00000000 00:00 0
Pss: 1024 kB
700000-900000 rw-p 00000000 00:00 0 [anon:scudo:secondary]
Pss: 2048 kB
";
        let report = mappings(&maps[..], 0x100000..0x500000).unwrap();
        assert!(report.contains(r#""guest"=2/4_mb/2"#));
        assert!(report.contains(
            r#"process_pages pss_mb=4 swap_pss_mb=1 "guest"=1/1 "malloc_of_2_mb"=2/0 "unnamed"=1/0"#
        ));
    }

    #[test]
    fn pages_of_a_shared_file_count_once_and_with_their_swap() {
        let maps = "\
7000000000-7008000000 r-xs 00000000 00:01 77 /dev/ashmem/black-jit (deleted)
Size:             131072 kB
Rss:               40960 kB
Pss:               20480 kB
Swap:              30720 kB
SwapPss:               0 kB
7010000000-7018000000 rw-s 00000000 00:01 77 /dev/ashmem/black-jit (deleted)
Rss:                2048 kB
Swap:              30720 kB
7020000000-7020100000 rw-s 00100000 00:01 77 /dev/ashmem/black-jit (deleted)
Rss:                1024 kB
Swap:               1024 kB
7030000000-7030100000 rw-p 00000000 00:00 0 [anon:scudo:primary]
Rss:                1024 kB
Swap:              99999 kB
7040000000-7040100000 rw-s 00000000 00:05 12 anon_inode:kgsl
Rss:                2048 kB
Swap:                  0 kB
";
        let report = mappings(maps.as_bytes(), 0..0).unwrap();
        assert!(
            report.contains(r#"process_pages pss_mb=20 swap_pss_mb=0 "black-jit (deleted)"=20/0"#)
        );
        assert_eq!(
            report.lines().last().unwrap(),
            "compat shared_memory resident_mb=43 swap_mb=31 \"black-jit\"=41/31 \"anon_inode:kgsl\"=2/0"
        );
    }

    #[test]
    fn the_report_counts_the_blocks_and_regions_of_every_thread() {
        // Both threads count down in the same function, one of them until the end. The
        // other has done it often enough to have a region of its own by then.
        let mut vm = crate::tests::vm(&[
            0xba, 0, 0, 4, 0, // mov edx,0x40000
            0xff, 0xca, 0x75, 0xfc, 0xc3, // dec edx; jnz; ret
            0xe8, 0xf1, 0xff, 0xff, 0xff, // call
            0x83, 0x39, 16, 0x72, 0xfb, // cmp dword [rcx],16; jb
            0x31, 0xc0, 0xc3, // xor eax,eax; ret
            0xe8, 0xe4, 0xff, 0xff, 0xff, // call
            0xff, 0x01, 0xeb, 0xf7, // inc dword [rcx]; jmp to the call
        ]);
        vm.limit = 1 << 40;
        let before = vm.translator_memory();
        assert_eq!((before.blocks, before.code, before.distinct), (0, 0, 0));
        let ip = vm.image.entry;
        let flag = vm.image.stack - 256;
        vm.image.put64(flag, 0).unwrap();
        let child = vm.new_context(ip + 23, flag, 0, 0, false).unwrap();
        vm.scheduler.queue.push_back(child);
        vm.scheduler.until = 0; // Give every guest thread its own host thread now.
        vm.cpu.gpr[1] = flag;
        assert_eq!(vm.invoke(ip + 10), Ok(0));
        let held = vm.translator_memory();
        assert_eq!(held.blocks, vm.cache.len());
        assert!(held.blocks >= 2 && held.code >= 16 << 10 && held.faults != 0);
        assert!(held.records > held.blocks * size_of::<Block>());
        assert_eq!(held.threads.len(), 2);
        let regions: Vec<_> = held.threads.iter().map(|t| t.regions).collect();
        assert!(regions.iter().all(|&n| n != 0), "{regions:?}");
        let sum: usize = regions.iter().sum();
        assert!(held.distinct < sum, "{} of {sum}", held.distinct);
        let used = held.mapped - held.free;
        let code = held.code + held.threads.iter().map(|t| t.code).sum::<usize>();
        assert!(used >= code, "{used} of {code}");
        let text = held.text();
        assert!(text.contains(&format!("tier1_blocks={} ", held.blocks)));
        assert!(text.contains(&format!("distinct={} ", held.distinct)));
    }
}
