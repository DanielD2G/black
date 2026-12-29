//! Read only owned executable snapshots off-thread. The exception directory
//! (normally .pdata) supplies function starts; exported leaf functions and the
//! entry point also cover modules that carry no unwind records.
use super::{
    AotProgress, Bounds, Digest, Hash, Image, MAX_REGIONS, Sha256, Source,
    disk::{FileCache, Store},
    format::{self, PAGE},
    memory,
    progress::report,
    stats,
};
use crate::jit2::{self, Emit, ExitKind};
use crate::wow::Decoder;
use iced_x86::{DecoderOptions, FlowControl, Mnemonic};
use std::{
    collections::{HashMap, HashSet},
    io,
    sync::{
        Arc, LazyLock, OnceLock,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};

// Copy whole guest pages for hashing off-thread but keep decoding bounded
// by the executable section. The first and last pages may include padding.
struct Section {
    start: u64,
    end: u64,
    pages: Vec<u8>,
}

impl Section {
    fn base(&self) -> u64 {
        self.start & !(PAGE as u64 - 1)
    }
}

struct Snapshot {
    base: u64,
    len: usize,
    sections: Vec<Section>,
    roots: Vec<u64>,
}

fn dword(bytes: &[u8], pos: usize) -> Option<usize> {
    Some(u32::from_le_bytes(bytes.get(pos..pos + 4)?.try_into().ok()?) as usize)
}

impl Snapshot {
    fn copy(image: &Image, base: u64, len: usize) -> Option<Self> {
        let offset = image.offset(base, 1).ok()?;
        let module = |rva: usize, size: usize| {
            if rva + size > len {
                return None;
            }
            image.mem.get(offset + rva..offset + rva + size)
        };
        let opt = dword(module(0, 64)?, 60)? + 24;
        let header = module(opt, 112)?;
        let dirs = dword(header, 108)?;
        let mut roots = vec![base + dword(header, 16)? as u64];
        let dir = |i: usize| {
            if i >= dirs {
                return None;
            }
            let d = module(opt + 112 + i * 8, 8)?;
            let (rva, size) = (dword(d, 0)?, dword(d, 4)?);
            (rva != 0).then_some(())?;
            module(rva, size)
        };
        // TLS callback tables hold relocated VAs, including in guest DLLs.
        if let Some(tls) = dir(9)
            && let Some(ptr) = tls.get(24..32)
            && let Some(rva) = u64::from_le_bytes(ptr.try_into().ok()?).checked_sub(base)
            && rva < len as u64
        {
            for i in 0..128 {
                let Some(bytes) = module(rva as usize + i * 8, 8) else {
                    break;
                };
                let va = u64::from_le_bytes(bytes.try_into().ok()?);
                if va == 0 {
                    break;
                }
                roots.push(va);
            }
        }
        if let Some(pdata) = dir(3) {
            if pdata.len() / 12 > MAX_REGIONS {
                return None;
            }
            for item in pdata.as_chunks::<12>().0 {
                let (begin, end) = (dword(item, 0)?, dword(item, 4)?);
                if begin < end && end <= len {
                    roots.push(base + begin as u64);
                }
            }
        }
        if let Some(exports) = dir(0)
            && let (Some(n), Some(rva)) = (dword(exports, 20), dword(exports, 28))
            && let Some(table) = module(rva, n * 4)
        {
            if n > MAX_REGIONS {
                return None;
            }
            for item in table.as_chunks::<4>().0 {
                roots.push(base + dword(item, 0)? as u64);
            }
        }
        let mut sections = Vec::new();
        for range in image
            .exec
            .iter()
            .filter(|r| r.start >= base && r.end <= base + len as u64)
        {
            let start = (range.start - base) as usize / PAGE * PAGE;
            let end = ((range.end - base) as usize).next_multiple_of(PAGE);
            if let Some(bytes) = module(start, end - start) {
                sections.push(Section {
                    start: range.start,
                    end: range.end,
                    pages: bytes.to_vec(),
                });
            }
        }
        sections.sort_unstable_by_key(|x| x.start);
        (!sections.is_empty()).then_some(Self {
            base,
            len,
            sections,
            roots,
        })
    }

    fn code(&self, ip: u64) -> Option<&[u8]> {
        let i = self
            .sections
            .partition_point(|s| s.start <= ip)
            .checked_sub(1)?;
        let s = &self.sections[i];
        (ip < s.end).then(|| &s.pages[(ip - s.base()) as usize..(s.end - s.base()) as usize])
    }

    // Enumerate each statically reachable basic block once, independently
    // of tier-two instruction support. Include both sides of a branch: an
    // indirect transfer can also enter the middle of a compiled trace.
    fn starts(&self) -> io::Result<Vec<u64>> {
        let mut jobs = Vec::new();
        let mut seen = HashSet::new();
        let mut queue = self.roots.clone();
        while let Some(start) = queue.pop() {
            let Some(bytes) = self.code(start) else {
                continue;
            };
            if !seen.insert(start) {
                continue;
            }
            jobs.push(start);
            if jobs.len() > MAX_REGIONS {
                return Err(io::Error::other("too many AOT roots"));
            }
            let mut decoder = Decoder::with_ip(64, bytes, start, DecoderOptions::NONE);
            for n in 1..=128 {
                let i = decoder.decode();
                if i.is_invalid() {
                    break;
                }
                let next = i.next_ip();
                match i.flow_control() {
                    FlowControl::Next
                        if n < 128
                            && i.mnemonic() != Mnemonic::Pause
                            && !jit2::service::terminal(&i) =>
                    {
                        continue;
                    }
                    FlowControl::Next | FlowControl::IndirectCall => queue.push(next),
                    FlowControl::Call | FlowControl::ConditionalBranch => {
                        queue.extend([i.near_branch_target(), next]);
                    }
                    FlowControl::UnconditionalBranch if i.is_jmp_short_or_near() => {
                        queue.push(i.near_branch_target());
                    }
                    _ => (),
                }
                break;
            }
        }
        Ok(jobs)
    }

    fn compile(&self, ip: u64) -> Option<(Emit, Source)> {
        let result = jit2::compiler::translate(ip, Default::default(), |p| self.code(p));
        Some((result.emit?, result.source))
    }

    fn run(&self, stack: Bounds, unbounded: bool, file: &FileCache) -> io::Result<usize> {
        let hashes: HashMap<u64, Hash> = self
            .sections
            .iter()
            .flat_map(|s| {
                s.pages
                    .as_chunks::<PAGE>()
                    .0
                    .iter()
                    .enumerate()
                    .map(move |(i, page)| {
                        (s.base() + (i * PAGE) as u64, Sha256::digest(page).into())
                    })
            })
            .collect();
        let tso = crate::tso::mode();
        let mut jobs = self.starts()?;
        let mut seen: HashSet<_> = jobs.iter().copied().collect();
        let mut output = file.writer()?;
        let mut done = 0;
        // Bound live machine code independently of module size. Only the
        // coordinator writes to disk. Each worker owns its temporary results.
        while done < jobs.len() {
            let end = (done + 4096).min(jobs.len());
            let chunk = &jobs[done..end];
            let cursor = AtomicUsize::new(0);
            let work = || {
                stats::aot_worker();
                jit2::with_unbounded(unbounded, || {
                    memory::with_bounds(stack, || {
                        stats::startup(|| {
                            let mut batch = Vec::new();
                            let mut extra = Vec::new();
                            while let Some(&ip) = chunk.get(cursor.fetch_add(1, Ordering::Relaxed))
                            {
                                let mut resume = ip;
                                if let Some((e, src)) = self.compile(ip) {
                                    let data = format::encode_with(
                                        self.base,
                                        self.len,
                                        &e,
                                        &src,
                                        |page| hashes.get(&page).copied(),
                                    )
                                    .ok_or_else(|| io::Error::other("invalid AOT source"))?;
                                    batch.push(((ip - self.base) as u32, data));
                                    for exit in &e.exits {
                                        if let ExitKind::Direct(target) = exit.kind {
                                            extra.push(target);
                                        }
                                    }
                                    if let Some(ExitKind::Bail(target)) =
                                        e.exits.last().map(|x| x.kind)
                                    {
                                        resume = target;
                                    } else {
                                        continue;
                                    }
                                }
                                if let Some(bytes) = self.code(resume) {
                                    let i =
                                        Decoder::with_ip(64, bytes, resume, DecoderOptions::NONE)
                                            .decode();
                                    if !i.is_invalid() && i.flow_control() == FlowControl::Next {
                                        extra.push(i.next_ip());
                                    }
                                }
                            }
                            Ok::<_, io::Error>((batch, extra))
                        })
                    })
                })
            };
            let mut more = Vec::new();
            thread::scope(|scope| {
                let mut threads = Vec::new();
                let count = thread::available_parallelism()
                    .map_or(1, usize::from)
                    .min(4)
                    .min(chunk.len().div_ceil(64));
                let configure = jit2::compiler::background();
                for _ in 1..count {
                    if let Ok(t) = thread::Builder::new()
                        .name("black-aot".into())
                        .spawn_scoped(scope, move || {
                            configure();
                            crate::tso::with_mode(tso, work)
                        })
                    {
                        threads.push(t);
                    }
                }
                for result in std::iter::once(work()).chain(threads.into_iter().map(|t| {
                    t.join()
                        .unwrap_or_else(|_| Err(io::Error::other("AOT worker failed")))
                })) {
                    let (batch, extra) = result?;
                    for (rva, data) in batch {
                        output.append(rva, &data)?;
                    }
                    more.extend(extra);
                }
                Ok::<_, io::Error>(())
            })?;
            jobs.extend(
                more.into_iter()
                    .filter(|&ip| self.code(ip).is_some() && seen.insert(ip)),
            );
            if jobs.len() > MAX_REGIONS {
                return Err(io::Error::other("too many AOT regions"));
            }
            done = end;
            report(AotProgress::Compiling {
                module: self.base,
                processed: done,
                total: jobs.len(),
                emitted: output.len(),
            });
        }
        let regions = output.len();
        output.finish(file)?;
        Ok(regions)
    }
}

struct Job {
    tso: u8,
    snapshot: Snapshot,
    stack: Bounds,
    unbounded: bool,
    store: Store,
    id: Hash,
    mapped: Arc<OnceLock<FileCache>>,
    done: mpsc::Sender<()>,
}

// A single coordinator controls the scoped workers for all DLLs. Flush the
// result as soon as each module finishes, rather than retaining the native
// code for every cold module until process exit.
static QUEUE: LazyLock<Option<mpsc::Sender<Job>>> = LazyLock::new(|| {
    let (tx, rx) = mpsc::channel::<Job>();
    let configure = jit2::compiler::background();
    thread::Builder::new()
        .name("black-aot".into())
        .spawn(move || {
            configure();
            stats::aot_worker();
            for job in rx {
                let module = job.snapshot.base;
                let file = job.store.module(job.id);
                let event = if file.mapped() {
                    AotProgress::Ready {
                        module,
                        regions: file.len(),
                        cached: true,
                    }
                } else {
                    report(AotProgress::Started { module });
                    match crate::tso::with_mode(job.tso, || {
                        job.snapshot.run(job.stack, job.unbounded, &file)
                    }) {
                        Ok(regions) => AotProgress::Ready {
                            module,
                            regions,
                            cached: false,
                        },
                        Err(_) => AotProgress::Failed { module },
                    }
                };
                // A cold guest still running can consume the new mmap as
                // soon as publication completes, without waiting on the queue.
                if matches!(event, AotProgress::Ready { .. }) {
                    let ready = if file.mapped() {
                        file
                    } else {
                        job.store.module(job.id)
                    };
                    if ready.mapped() {
                        let _ = job.mapped.set(ready);
                    }
                }
                report(event);
                let _ = job.done.send(());
            }
        })
        .ok()?;
    Some(tx)
});

pub(super) fn spawn(
    image: &Image,
    base: u64,
    len: usize,
    stack: Bounds,
    store: &Store,
    id: Hash,
    mapped: Arc<OnceLock<FileCache>>,
) -> Option<mpsc::Receiver<()>> {
    let snapshot = Snapshot::copy(image, base, len)?;
    let (done, rx) = mpsc::channel();
    QUEUE
        .as_ref()?
        .send(Job {
            snapshot,
            tso: crate::tso::mode(),
            stack,
            unbounded: jit2::unbounded(),
            store: store.clone(),
            id,
            mapped,
            done,
        })
        .ok()?;
    Some(rx)
}

#[test]
#[ignore = "private x64 corpus, writes one temporary cache at a time"]
fn persist_reachable_regions() {
    use std::{
        fs,
        time::{Duration, Instant},
    };
    let mut total = Duration::ZERO;
    let mut regions = 0;
    let mut bytes = 0;
    let mut modules = 0;
    jit2::real::corpus(|m| {
        let scratch = std::path::PathBuf::from(format!(
            ".local/cycles/e34/cache-{}-{}",
            std::process::id(),
            modules
        ));
        let store = Store::isolated(scratch.clone());
        let id = [0; 32];
        let mut sections = m
            .exec
            .iter()
            .map(|r| Section {
                start: m.base + r.start as u64,
                end: m.base + r.end as u64,
                pages: m.bytes[r.start / PAGE * PAGE..r.end.next_multiple_of(PAGE)].to_vec(),
            })
            .collect::<Vec<_>>();
        sections.sort_unstable_by_key(|s| s.start);
        let snapshot = Snapshot {
            base: m.base,
            len: m.bytes.len(),
            sections,
            roots: m.roots.clone(),
        };
        let start = Instant::now();
        let n = snapshot.run((0, 0), true, &store.module(id)).unwrap();
        let elapsed = start.elapsed();
        let cached = store.module(id);
        assert!(cached.mapped());
        assert_eq!(cached.len(), n);
        let size = fs::metadata(scratch.join(format!("{}.n2", "00".repeat(32))))
            .unwrap()
            .len();
        drop(cached);
        fs::remove_dir_all(scratch).unwrap();
        eprintln!("persisted={n} bytes={size} t={elapsed:?}");
        total += elapsed;
        bytes += size;
        regions += n;
        modules += 1;
    });
    eprintln!("modules={modules} regions={regions} disk_bytes={bytes} elapsed={total:?}");
}
