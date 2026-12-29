//! Promotion workers own immutable bytes only. Publication, page watches and
//! patching remain serialized with the dispatcher that owns the translation.
use super::{Emit, memory, trace::Prediction};
use crate::pe::Image;
use std::{
    collections::HashMap,
    sync::{
        Arc, LazyLock, Mutex, OnceLock, Weak,
        mpsc::{self, SyncSender},
    },
    time::Duration,
};

mod startup;

type Source = Vec<(u64, Vec<u8>)>;
type Bounds = (u64, u64);

#[derive(Clone)]
pub(super) struct Translation {
    pub source: Source,
    pub emit: Option<Emit>,
}

impl Translation {
    pub fn valid(&self, image: &Image) -> bool {
        !self.source.is_empty()
            && self
                .source
                .iter()
                .all(|(p, bytes)| image.code(*p).is_ok_and(|s| s.starts_with(bytes)))
    }
}

pub(super) fn translate<'a>(
    ip: u64,
    prediction: Prediction,
    fetch: impl Fn(u64) -> Option<&'a [u8]>,
) -> Translation {
    if super::stats::is_startup()
        && let Some(result) = fetch(ip).and_then(|bytes| startup::linear(ip, bytes))
    {
        return result;
    }
    build(ip, prediction, fetch, false)
}

pub(super) fn build<'a>(
    ip: u64,
    prediction: Prediction,
    fetch: impl Fn(u64) -> Option<&'a [u8]>,
    mixed: bool,
) -> Translation {
    super::aot::guest_region();
    let mut source: Source = Vec::new();
    let emit = super::trace::specialize(prediction.hot(), || {
        super::compile_region(
            ip,
            |p| {
                if p >= crate::pe::IMPORTS {
                    return None;
                }
                let s = fetch(p)?;
                if s.is_empty() {
                    return None;
                }
                let bytes = &s[..s.len().min(15)];
                // Keep every input used by the compiler, including lookahead
                // into branch arms which might be folded away by optimization.
                if let Some((start, span)) = source.last_mut()
                    && let Some(offset) = p.checked_sub(*start)
                    && offset <= span.len() as u64
                    && offset + bytes.len() as u64 <= 1024
                {
                    let overlap = span.len() - offset as usize;
                    if overlap < bytes.len() {
                        span.extend_from_slice(&bytes[overlap..]);
                    }
                } else {
                    source.push((p, bytes.to_vec()));
                }
                Some(bytes)
            },
            |p, target| prediction.taken(p, target),
            mixed,
        )
    });
    Translation { source, emit }
}

struct Job {
    tso: u8,
    unbounded: bool,
    mixed: bool,
    ip: u64,
    bounds: Bounds,
    prediction: Prediction,
    windows: Source,
    done: OnceLock<Translation>,
}

impl Job {
    fn compatible(
        &self,
        bounds: Bounds,
        unbounded: bool,
        mixed: bool,
        prediction: Prediction,
    ) -> bool {
        self.unbounded == unbounded
            && self.mixed == mixed
            && self.bounds == bounds
            && self.prediction.hot() == prediction.hot()
            && self.prediction.edge() == prediction.edge()
    }

    fn matches(&self, other: &Self) -> bool {
        self.tso == other.tso
            && self.ip == other.ip
            && self.compatible(other.bounds, other.unbounded, other.mixed, other.prediction)
            && self.windows == other.windows
    }

    fn compile(&self) {
        let result = crate::tso::with_mode(self.tso, || {
            super::with_unbounded(self.unbounded, || {
                memory::with_bounds(self.bounds, || {
                    build(
                        self.ip,
                        self.prediction,
                        |p| {
                            self.windows.iter().find_map(|(base, buf)| {
                                let offset = usize::try_from(p.checked_sub(*base)?).ok()?;
                                (offset < buf.len()).then(|| &buf[offset..])
                            })
                        },
                        self.mixed,
                    )
                })
            })
        });
        let _ = self.done.set(result);
    }
}

// A process-wide bound prevents a game with many guest threads from starting
// a compiler for every thread. The receiver lock is released before decoding.
struct Pool {
    tx: SyncSender<Weak<Job>>,
    // Do not keep code or results alive after the last dispatcher leaves.
    active: Mutex<Vec<Weak<Job>>>,
}

#[derive(Debug)]
enum SubmitError {
    Busy,
    Disconnected,
}

impl Pool {
    fn submit(&self, job: Job) -> Result<Arc<Job>, SubmitError> {
        // Never wait for a dispatcher in another VM. The baseline will retry.
        let Ok(mut active) = self.active.try_lock() else {
            return Err(SubmitError::Busy);
        };
        active.retain(|j| j.strong_count() != 0);
        if let Some(shared) = active
            .iter()
            .filter_map(Weak::upgrade)
            .find(|j| j.matches(&job))
        {
            return Ok(shared);
        }
        let job = Arc::new(job);
        let weak = Arc::downgrade(&job);
        match self.tx.try_send(weak.clone()) {
            Ok(()) => {
                active.push(weak);
                Ok(job)
            }
            Err(mpsc::TrySendError::Full(_)) => Err(SubmitError::Busy),
            Err(mpsc::TrySendError::Disconnected(_)) => Err(SubmitError::Disconnected),
        }
    }
}

// Capture the creator's original VM mask, before pthread inheritance narrows
// the new thread to the foreground cluster. All OS calls run on the worker.
pub(super) fn background() -> impl Fn() + Copy + Send + 'static {
    #[cfg(target_os = "android")]
    let policy = crate::native::affinity::Policy::current();
    move || {
        #[cfg(target_os = "android")]
        {
            // Worker::new restores the original mask. Never call sample() on
            // compiler threads, which must not migrate to the fast cluster.
            let _ = policy.and_then(crate::native::affinity::Worker::new);
            unsafe {
                let nice = libc::getpriority(libc::PRIO_PROCESS, 0);
                libc::setpriority(libc::PRIO_PROCESS, 0, nice.max(4));
            }
            prefer_efficiency();
        }
    }
}

#[cfg(any(test, target_os = "android"))]
fn efficiency_cluster(cpus: &[(usize, u32)]) -> Option<Vec<usize>> {
    let low = cpus.iter().map(|&(_, capacity)| capacity).min()?;
    let high = cpus.iter().map(|&(_, capacity)| capacity).max()?;
    if low == 0 || high - low < high / 10 {
        return None;
    }
    let limit = low + (high - low) / 3;
    Some(
        cpus.iter()
            .filter_map(|&(cpu, capacity)| (capacity <= limit).then_some(cpu))
            .collect(),
    )
}

#[cfg(target_os = "android")]
fn prefer_efficiency() {
    use libc::cpu_set_t as Mask;
    if std::env::var("BLACK_AFFINITY").is_ok_and(|v| matches!(v.as_str(), "off" | "0")) {
        return;
    }
    let mut allowed: Mask = unsafe { std::mem::zeroed() };
    if unsafe { libc::sched_getaffinity(0, size_of::<Mask>(), &mut allowed) } != 0 {
        return;
    }
    // Never compare different units when sysfs exposes only partial data.
    for attr in ["cpu_capacity", "cpufreq/cpuinfo_max_freq"] {
        let cpus: Option<Vec<_>> = (0..libc::CPU_SETSIZE)
            .filter(|&cpu| unsafe { libc::CPU_ISSET(cpu, &allowed) })
            .map(|cpu| {
                let path = format!("/sys/devices/system/cpu/cpu{cpu}/{attr}");
                let value = std::fs::read_to_string(path).ok()?;
                Some((cpu, value.trim().parse().ok()?))
            })
            .collect();
        if let Some(cores) = cpus.as_deref().and_then(efficiency_cluster) {
            let mut mask: Mask = unsafe { std::mem::zeroed() };
            for cpu in cores {
                unsafe { libc::CPU_SET(cpu, &mut mask) };
            }
            // Best effort: keep the existing affinity on restricted kernels.
            unsafe { libc::sched_setaffinity(0, size_of::<Mask>(), &mask) };
            break;
        }
    }
}

/// Waits for work. While there is a lot it only looks from time to time, because
/// waking a thread that waits takes the game's thread longer than all the rest.
fn next(inbox: &Mutex<mpsc::Receiver<Weak<Job>>>) -> Option<Weak<Job>> {
    let inbox = inbox.lock().unwrap();
    for _ in 0..8 {
        match inbox.try_recv() {
            Err(mpsc::TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(1)),
            job => return job.ok(),
        }
    }
    inbox.recv().ok()
}

static POOL: LazyLock<Option<Pool>> = LazyLock::new(|| {
    let (tx, rx) = mpsc::sync_channel::<Weak<Job>>(64);
    let rx = Arc::new(Mutex::new(rx));
    let mut ready = false;
    for n in 0..2 {
        let inbox = rx.clone();
        let configure = background();
        ready |= std::thread::Builder::new()
            .name(format!("black-jit-{n}"))
            .spawn(move || {
                super::stats::worker();
                configure();
                while let Some(job) = next(&inbox) {
                    // Dropping all subscribers cancels work still in the queue.
                    if let Some(job) = job.upgrade() {
                        job.compile();
                    }
                }
            })
            .is_ok();
    }
    ready.then_some(Pool {
        tx,
        active: Mutex::default(),
    })
});

#[derive(Default)]
pub(super) struct Queue {
    pending: HashMap<u64, Arc<Job>>,
}
pub(super) enum Status {
    Ready(Box<Translation>),
    Waiting,
    Unavailable,
}
impl Queue {
    pub fn cancel(&mut self, ip: u64) {
        self.pending.remove(&ip);
    }
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }
    pub fn finished(&self) -> Vec<u64> {
        self.pending
            .iter()
            .filter_map(|(&ip, job)| job.done.get().is_some().then_some(ip))
            .collect()
    }
    pub fn pending(&self, ip: u64) -> bool {
        self.pending.contains_key(&ip)
    }
    pub fn promote(
        &mut self,
        image: &Image,
        ip: u64,
        prediction: Prediction,
        mixed: bool,
    ) -> Status {
        let unbounded = super::unbounded();
        let bounds = memory::bounds(image);
        if let Some(job) = self.pending.get(&ip) {
            let compatible = job.tso == crate::tso::mode()
                && job.compatible(bounds, unbounded, mixed, prediction);
            if compatible && job.done.get().is_none() {
                return Status::Waiting;
            }
            let job = self.pending.remove(&ip).unwrap();
            if compatible && job.done.get().unwrap().valid(image) {
                // Usually the dispatcher is the last owner. Only subscribers
                // to a shared compilation need independent mutable copies.
                let result = match Arc::try_unwrap(job) {
                    Ok(job) => job.done.into_inner().unwrap(),
                    Err(job) => job.done.get().unwrap().clone(),
                };
                return Status::Ready(result.into());
            }
        }
        let Some(pool) = POOL.as_ref() else {
            return Status::Unavailable;
        };
        if self.pending.len() >= 32 {
            // Reclaim only finished one-shot requests. An in-flight hot
            // region must never be evicted and queued for compilation twice.
            let Some(old) = self
                .pending
                .iter()
                .find_map(|(&p, j)| j.done.get().map(|_| p))
            else {
                return Status::Waiting;
            };
            self.pending.remove(&old);
        }
        let Ok(bytes) = image.code(ip) else {
            return Status::Unavailable;
        };
        let mut windows = vec![(ip, bytes.to_vec())];
        // A second window allows direct calls to nearby leaves. Overlap
        // by 15 bytes so instructions crossing the boundary decode in full.
        if bytes.len() == 1024
            && let Ok(tail) = image.code(ip + 1009)
        {
            windows.insert(0, (ip + 1009, tail.to_vec()));
        }
        // Most backedges and nearby leaves fit in the preceding fetch window.
        if let Some(start) = image
            .exec
            .iter()
            .find(|r| r.contains(&ip))
            .map(|r| r.start.max(ip.saturating_sub(1008)))
            && start < ip
            && let Ok(bytes) = image.code(start)
        {
            windows.push((start, bytes.to_vec()));
        }
        let job = Job {
            tso: crate::tso::mode(),
            unbounded,
            mixed,
            ip,
            bounds,
            prediction,
            windows,
            done: OnceLock::new(),
        };
        match pool.submit(job) {
            Ok(job) => {
                self.pending.insert(ip, job);
                Status::Waiting
            }
            Err(SubmitError::Busy) => Status::Waiting,
            Err(SubmitError::Disconnected) => Status::Unavailable,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn complete(queue: &mut Queue, image: &Image, ip: u64) -> Arc<Job> {
        let start = Instant::now();
        loop {
            if let Some(job) = queue.pending.get(&ip) {
                if job.done.get().is_some() {
                    return job.clone();
                }
            } else {
                assert!(matches!(
                    queue.promote(image, ip, Prediction::default(), false),
                    Status::Waiting
                ));
            }
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::yield_now();
        }
    }

    #[test]
    fn worker_owns_code_and_discards_stale_results() {
        let mut v = crate::tests::vm(&[0xb8, 1, 0, 0, 0, 0xc3]);
        let ip = v.image.entry;
        let mut queue = Queue::default();
        let request =
            |q: &mut Queue, image: &Image| q.promote(image, ip, Prediction::default(), false);
        while !queue.pending(ip) {
            assert!(matches!(request(&mut queue, &v.image), Status::Waiting));
        }
        // The worker may already have finished, but publication has not run.
        v.image.mem[4097] = 2;
        let stale = complete(&mut queue, &v.image, ip);
        assert!(!stale.done.get().unwrap().valid(&v.image));
        assert!(matches!(request(&mut queue, &v.image), Status::Waiting));
        let fresh = complete(&mut queue, &v.image, ip);
        assert!(!Arc::ptr_eq(&fresh, &stale));
        let Status::Ready(replacement) = request(&mut queue, &v.image) else {
            panic!()
        };
        assert!(replacement.valid(&v.image));
        let expected = memory::with_image(&v.image, || {
            translate(ip, Prediction::default(), |p| v.image.code(p).ok())
        });
        assert_eq!(replacement.source, expected.source);
        assert_eq!(
            replacement.emit.unwrap().words,
            expected.emit.unwrap().words
        );
    }

    #[test]
    fn compiler_prefers_only_allowed_efficiency_cores() {
        assert_eq!(
            efficiency_cluster(&[(2, 500), (3, 505), (5, 850), (7, 1024)]),
            Some(vec![2, 3])
        );
        assert_eq!(efficiency_cluster(&[(1, 1000), (4, 1024)]), None);
        assert_eq!(efficiency_cluster(&[(0, 0), (4, 850)]), None);
        assert_eq!(efficiency_cluster(&[]), None);
    }

    #[test]
    fn only_identical_jobs_share_a_queue_slot() {
        let (tx, rx) = mpsc::sync_channel(2);
        let pool = Pool {
            tx,
            active: Mutex::default(),
        };
        let job = || Job {
            tso: 0,
            ip: 42,
            bounds: (10, 20),
            mixed: false,
            unbounded: false,
            prediction: Prediction::default(),
            windows: vec![(42, vec![0xc3])],
            done: OnceLock::new(),
        };
        let first = pool.submit(job()).unwrap();
        let second = pool.submit(job()).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        let changed = pool
            .submit(Job {
                mixed: true,
                ..job()
            })
            .unwrap();
        assert!(!Arc::ptr_eq(&first, &changed));
        for other in [
            Job { tso: 1, ..job() },
            Job {
                unbounded: true,
                ..job()
            },
            Job {
                bounds: (0, 0),
                ..job()
            },
            Job {
                windows: vec![(42, vec![0xcc])],
                ..job()
            },
        ] {
            assert!(matches!(pool.submit(other), Err(SubmitError::Busy)));
        }
        drop(first);
        drop(second);
        assert!(rx.try_recv().unwrap().upgrade().is_none());
        assert!(Arc::ptr_eq(
            &rx.try_recv().unwrap().upgrade().unwrap(),
            &changed
        ));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn invalidation_drops_pending_publication() {
        let v = crate::tests::vm(&[0x31, 0xc0, 0xc3]);
        let ip = v.image.entry;
        let mut queue = Queue::default();
        assert!(matches!(
            queue.promote(&v.image, ip, Prediction::default(), false),
            Status::Waiting
        ));
        queue.cancel(ip);
        assert!(!queue.pending(ip));
    }
}
