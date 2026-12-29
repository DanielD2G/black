//! Persistent, pre-link tier-two regions. Only the dispatcher can publish:
//! cache mappings are data, and never hold process addresses or patched edges.
//! BLACK_AOT=0 disables persistence. BLACK_AOT_DIR overrides the data directory
//! but never the per-user authentication key.
mod baseline;
pub(crate) use baseline::Baseline;
mod disk;
mod format;
mod precompile;
mod progress;
pub use progress::{AotProgress, set_aot_progress};
pub(crate) use progress::{guest_baseline, guest_region, measure_guest};
#[cfg(test)]
mod tests;

pub(crate) use disk::private_home;

use super::trace::Prediction;
use super::{Emit, Exit, ExitKind, FaultSite, memory, stats};
use crate::pe::Image;
use sha2_aot::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock, mpsc::Receiver},
};

type Source = Vec<(u64, Vec<u8>)>;
// Readers keep a snapshot after dropping the mutex. Do not keep the
// encoder's spare capacity or copy the payload for every guest thread.
type Regions = BTreeMap<u32, Arc<[u8]>>;
type Bounds = (u64, u64);
type Hash = [u8; 32];
const MAX_BYTES: usize = u32::MAX as usize;
const MAX_REGIONS: usize = 4 << 20;
const HOT_BYTES: usize = 32 << 20;
const HOT_REGIONS: usize = 65536;

// ART's current_exe() identifies app_process, shared by unrelated APK builds.
// The APK contains libblack.so and Android verifies it at installation.
#[cfg(all(target_os = "android", feature = "apk"))]
pub(crate) static APK: std::sync::OnceLock<(PathBuf, PathBuf)> = std::sync::OnceLock::new();

fn compiler_file() -> Option<PathBuf> {
    #[cfg(all(target_os = "android", feature = "apk"))]
    if let Some((_, package)) = APK.get() {
        return Some(package.clone());
    }
    std::env::current_exe().ok()
}

fn fingerprint(pe: Hash, stack: Bounds, space: usize) -> Option<Hash> {
    use std::arch::is_aarch64_feature_detected as has;
    // Bump for changes to the wire format or emitter ABI. Include the actual
    // compiler build too, including local builds with the same package version.
    static BUILD: std::sync::LazyLock<Option<Hash>> = std::sync::LazyLock::new(|| {
        let mut hash = Sha256::new();
        let mut exe = std::fs::File::open(compiler_file()?).ok()?;
        use std::io::Read;
        let mut buf = [0; 65536];
        loop {
            let n = exe.read(&mut buf).ok()?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
        }
        Some(hash.finalize().into())
    });
    let mut h = Sha256::new();
    h.update(b"black-n2-v9");
    h.update(env!("CARGO_PKG_VERSION"));
    h.update((*BUILD)?);
    h.update(pe);
    h.update([
        crate::tso::mode(),
        super::order::features(),
        u8::from(super::order::presume()),
        u8::from(super::flags::pruned()),
        u8::from(super::batch::enabled()),
        u8::from(super::coarse()),
        u8::from(crate::pe::arena::flat()),
    ]);
    h.update(space.to_le_bytes());
    h.update(stack.0.to_le_bytes());
    h.update(stack.1.to_le_bytes());
    h.update(crate::win::logical_processors().to_le_bytes());
    h.update(
        [
            cfg!(test),
            stats::enabled(),
            crate::jit2::unbounded(),
            has!("flagm"),
            has!("lse"),
            has!("crc"),
            has!("neon"),
            has!("aes"),
            has!("dotprod"),
            has!("fp16"),
            has!("sha2"),
        ]
        .map(u8::from),
    );
    Some(h.finalize().into())
}

#[derive(Default)]
pub(super) struct Cache {
    store: Option<disk::Store>,
    started: bool,
    modules: [Vec<Module>; 12],
}

struct Module {
    base: u64,
    len: usize,
    stack: Bounds,
    baseline: Option<Baseline>,
    shared: Arc<OnceLock<Shared>>,
}

#[derive(Default)]
struct Pending {
    regions: Regions,
    bytes: usize,
}

// One generation per authenticated compiler/PE/mode, shared by all guest
// dispatchers. Only immutable pre-link bytes cross VM boundaries.
struct Shared {
    file: Arc<OnceLock<disk::FileCache>>,
    hot: disk::FileCache,
    pending: Mutex<Pending>,
    // The region count only grows until this generation drops.
    full: AtomicBool,
    worker: Option<Mutex<Receiver<()>>>,
}

// A static walk can produce several million records for a large PE. Its
// authenticated index stays resident even when only a few paths execute.
fn walk_limit(setting: Option<&str>, android: bool) -> u64 {
    match setting {
        Some("hot") => 0,
        Some("1") => u64::MAX,
        _ if android => 32 << 20,
        _ => u64::MAX,
    }
}

impl Shared {
    fn hot_only(store: &disk::Store, id: Hash) -> Self {
        Self {
            file: Arc::default(),
            hot: store.hot(id),
            worker: None,
            pending: Mutex::default(),
            full: AtomicBool::new(false),
        }
    }

    fn open(
        image: &Image,
        base: u64,
        len: usize,
        stack: Bounds,
        store: &disk::Store,
        id: Hash,
    ) -> Self {
        let setting = std::env::var("BLACK_AOT").ok();
        let limit = walk_limit(setting.as_deref(), cfg!(target_os = "android"));
        let code: u64 = image
            .exec
            .iter()
            .filter(|r| r.start >= base && r.end <= base + len as u64)
            .map(|r| r.end - r.start)
            .sum();
        if code > limit {
            return Self::hot_only(store, id);
        }
        let file = store.module(id);
        let hot = store.hot(id);
        let mapped = Arc::new(OnceLock::new());
        let worker = if file.mapped() {
            progress::report(AotProgress::Ready {
                module: base,
                regions: file.len(),
                cached: true,
            });
            let _ = mapped.set(file);
            None
        } else if image.mem.on_code_write.is_some() {
            // Never snapshot the whole module while another guest can write.
            None
        } else {
            let worker = precompile::spawn(image, base, len, stack, store, id, mapped.clone());
            if worker.is_none() {
                progress::report(AotProgress::Failed { module: base });
            }
            worker.map(Mutex::new)
        };
        Self {
            file: mapped,
            hot,
            worker,
            pending: Mutex::default(),
            full: AtomicBool::new(false),
        }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        if let Some(done) = &mut self.worker {
            let _ = done.get_mut().unwrap().recv();
        }
        let pending = self.pending.get_mut().unwrap();
        if !pending.regions.is_empty() {
            let _ = self.hot.save_hot(std::mem::take(&mut pending.regions));
        }
    }
}

impl Module {
    fn shared(&self) -> &Shared {
        self.shared.get().unwrap()
    }
}

fn mode(image: &Image) -> usize {
    4 * crate::tso::mode() as usize
        + crate::jit2::unbounded() as usize
        + 2 * (image.mem.on_code_write.is_some() as usize)
}

// PE images are capped at 384 MiB. Reserve the high bits of the overlay
// index for distinct code shapes. A profiled edge is also checked in full.
fn variant(rva: u32, prediction: Prediction, mixed: bool) -> Option<u32> {
    (rva < 1 << 29).then_some(
        rva | (mixed as u32) << 31
            | (prediction.hot() as u32) << 30
            | (prediction.edge().is_some() as u32) << 29,
    )
}

impl Cache {
    pub(super) fn start(&mut self, image: &Image) {
        if !self.started {
            self.started = true;
            // Unit tests rely on deterministic promotion thresholds. Explicit
            // cache tests supply an isolated store instead.
            if !cfg!(test) && std::env::var("BLACK_AOT").as_deref() != Ok("0") {
                self.store = disk::Store::open();
            }
        }
        let Some(store) = &self.store else { return };
        let stack = memory::bounds(image);
        let modules = &mut self.modules[mode(image)];
        for &(base, len, pe) in image.pe_hashes.iter().skip(modules.len()) {
            let Some(id) = fingerprint(pe, stack, image.jit_len()) else {
                return;
            };
            let shared = store.shared(id);
            let generation =
                shared.get_or_init(|| Shared::open(image, base, len, stack, store, id));
            modules.push(Module {
                base,
                len,
                stack,
                baseline: (base == image.base && image.mem.on_code_write.is_none()).then(|| {
                    Baseline::new(
                        store,
                        id,
                        generation.file.get().is_some() || generation.hot.mapped(),
                    )
                }),
                shared,
            });
        }
    }

    pub(super) fn baseline(&mut self, unbounded: bool, tso: u8) -> Option<&mut Baseline> {
        self.modules[4 * tso as usize + unbounded as usize]
            .first_mut()?
            .baseline
            .as_mut()
    }

    fn module(&mut self, image: &Image, ip: u64) -> Option<(&mut Module, u32)> {
        let mode = mode(image);
        if !self.started
            || (self.store.is_some() && image.pe_hashes.len() != self.modules[mode].len())
        {
            self.start(image);
        }
        let m = self.modules[mode]
            .iter_mut()
            .rev()
            .find(|m| ip.wrapping_sub(m.base) < m.len as u64)?;
        let rva = (ip - m.base) as u32;
        (m.stack == memory::bounds(image)).then_some((m, rva))
    }

    #[cfg(test)]
    pub(super) fn lookup(&mut self, image: &Image, ip: u64) -> Option<(Emit, Source)> {
        self.lookup_variant(image, ip, Prediction::default(), false, true)
    }

    pub(super) fn lookup_variant(
        &mut self,
        image: &Image,
        ip: u64,
        prediction: Prediction,
        mixed: bool,
        startup: bool,
    ) -> Option<(Emit, Source)> {
        let (m, rva) = self.module(image, ip)?;
        let key = variant(rva, prediction, mixed)?;
        let decode = |bytes: &[u8]| {
            let data = if let Some((branch, target)) = prediction.edge() {
                bytes
                    .strip_prefix(&branch.to_le_bytes())?
                    .strip_prefix(&target.to_le_bytes())?
            } else {
                bytes
            };
            format::decode_variant(data, image, m.base, ip, mixed)
        };
        let shared = m.shared();
        // Never hold the shared lock during page validation.
        let pending = shared.pending.lock().unwrap().regions.get(&key).cloned();
        if let Some(bytes) = pending
            && let Some(hit) = decode(&bytes)
        {
            return Some(hit);
        }
        if let Some(bytes) = shared.hot.read(key)
            && let Some(hit) = decode(&bytes)
        {
            return Some(hit);
        }
        if !startup || prediction.hot() || mixed {
            return None;
        }
        format::decode(&shared.file.get()?.read(rva)?, image, m.base, ip)
    }

    #[cfg(test)]
    pub(super) fn record(&mut self, image: &Image, ip: u64, e: &Emit, source: &[(u64, Vec<u8>)]) {
        self.record_variant(image, ip, Prediction::default(), false, e, source)
    }

    pub(super) fn record_variant(
        &mut self,
        image: &Image,
        ip: u64,
        prediction: Prediction,
        mixed: bool,
        e: &Emit,
        source: &[(u64, Vec<u8>)],
    ) {
        let Some((m, rva)) = self.module(image, ip) else {
            return;
        };
        let Some(key) = variant(rva, prediction, mixed) else {
            return;
        };
        let shared = m.shared();
        // This hint can only save work. Recheck both limits under the lock.
        if shared.full.load(Ordering::Relaxed) {
            return;
        }
        if let Some(mut bytes) = format::encode(image, m.base, m.len, e, source) {
            if let Some((branch, target)) = prediction.edge() {
                bytes.splice(
                    ..0,
                    branch.to_le_bytes().into_iter().chain(target.to_le_bytes()),
                );
            }
            let bytes: Arc<[u8]> = bytes.into();
            let mut pending = shared.pending.lock().unwrap();
            if pending.bytes + bytes.len() > HOT_BYTES || pending.regions.len() >= HOT_REGIONS {
                return;
            }
            pending.bytes += bytes.len();
            if let Some(prev) = pending.regions.insert(key, bytes) {
                pending.bytes -= prev.len();
            } else if pending.regions.len() == HOT_REGIONS {
                shared.full.store(true, Ordering::Relaxed);
            }
        }
    }

    pub(super) fn finish(&mut self) {
        for modules in &mut self.modules {
            modules.clear();
        }
    }
}

impl Drop for Cache {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Exercise the same byte validation and relocation path as a mapped record
/// for every generated region. Disk authentication is tested separately.
#[cfg(test)]
pub(super) fn round_trip(image: &mut Image, code: &[u8], e: &Emit) -> Emit {
    let ip = image.entry;
    let offset = image.offset(ip, code.len()).unwrap();
    image.mem[offset..offset + code.len()].copy_from_slice(code);
    let source = [(ip, code.to_vec())];
    let wire = format::encode(image, image.base, image.main_len, e, &source).unwrap();
    let (decoded, spans) = format::decode(&wire, image, image.base, ip).unwrap();
    assert_eq!(spans, source);
    assert_eq!(decoded.words, e.words);
    assert_eq!(
        format::encode(image, image.base, image.main_len, &decoded, &spans).unwrap(),
        wire
    );
    decoded
}
