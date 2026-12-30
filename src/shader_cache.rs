//! Immutable pre-link SPIR-V and driver-private pipeline data. A cache miss,
//! corrupt file or unwritable directory must never prevent compilation.
use super::{Binding, Shader, compile_uncached};
use crate::hash::Numbers;
use sha2_aot::{Digest, Sha256};
use std::{
    env,
    fmt::Write as _,
    fs,
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex, OnceLock,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
};

fn default_directory() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    {
        let uid = unsafe { libc::geteuid() };
        if cfg!(feature = "apk") {
            return Some(
                format!(
                    "/data/user/{}/com.danielg.droiddeck.black/cache/shaders",
                    uid / 100000
                )
                .into(),
            );
        }
        if uid == 2000 {
            return Some("/data/local/tmp/black-shaders".into());
        }
        env::var_os("HOME").map(|p| PathBuf::from(p).join(".cache/black-shaders"))
    }
    #[cfg(target_os = "macos")]
    env::var_os("HOME")
        .map(|p| PathBuf::from(p).join("Library/Caches/com.danielg.droiddeck.black/shaders"))
}

pub(super) fn directory() -> Option<&'static Path> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        let path = env::var_os("BLACK_SHADER_CACHE")
            .map(PathBuf::from)
            .or_else(default_directory)?;
        if path.as_os_str().is_empty() {
            return None;
        }
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&path)
            .ok()?;
        let meta = path.symlink_metadata().ok()?;
        (meta.is_dir() && meta.mode() & 0o022 == 0 && meta.uid() == unsafe { libc::geteuid() })
            .then_some(path)
    })
    .as_deref()
}

type Key = sha2_aot::digest::Output<Sha256>;

pub(crate) struct Entry<'a> {
    dir: &'a Path,
    kind: &'static str,
    key: Key,
}

impl Entry<'_> {
    fn path(&self) -> PathBuf {
        let mut name = String::with_capacity(72);
        for byte in self.key {
            let _ = write!(name, "{byte:02x}");
        }
        let _ = write!(name, ".{}", self.kind);
        self.dir.join(name)
    }

    fn open(&self, limit: usize) -> Option<(fs::File, usize)> {
        let file = fs::File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.path())
            .ok()?;
        let meta = file.metadata().ok()?;
        let len = meta.len() as usize;
        if !meta.is_file() || !(33..=limit + 32).contains(&len) {
            return None;
        }
        Some((file, len))
    }

    fn valid(&self, data: &[u8]) -> bool {
        let (payload, checksum) = data.split_at(data.len() - 32);
        let hash = Sha256::new()
            .chain_update(self.key)
            .chain_update(payload)
            .finalize();
        hash[..] == *checksum
    }

    pub(crate) fn read(&self, limit: usize) -> Option<Vec<u8>> {
        let (file, len) = self.open(limit)?;
        let mut data = Vec::new();
        data.try_reserve_exact(len).ok()?;
        file.take(len as u64).read_to_end(&mut data).ok()?;
        if data.len() != len || !self.valid(&data) {
            return None;
        }
        data.truncate(len - 32);
        Some(data)
    }

    // Read directly into the allocation that C will free. A shard can be
    // 128 MiB, and multiple workers can restore different shards at once.
    fn read_driver(&self) -> Option<(*mut u8, usize)> {
        let (mut file, len) = self.open(128 << 20)?;
        let ptr = unsafe { libc::calloc(len, 1).cast::<u8>() };
        if ptr.is_null() {
            return None;
        }
        // SAFETY: calloc initialized all len bytes and we still own them.
        let data = unsafe { std::slice::from_raw_parts_mut(ptr, len) };
        if file.read_exact(data).is_err() || !self.valid(data) {
            unsafe { libc::free(ptr.cast()) };
            return None;
        }
        Some((ptr, len - 32))
    }

    pub(crate) fn write(&self, data: &[u8]) -> std::io::Result<()> {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let path = self.path();
        let tmp = path.with_extension(format!(
            "{}.{}.tmp",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = fs::File::options()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        let hash = Sha256::new()
            .chain_update(self.key)
            .chain_update(data)
            .finalize();
        let result = file
            .write_all(data)
            .and_then(|_| file.write_all(&hash))
            .and_then(|_| fs::rename(&tmp, path));
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}

const MAX_SHADER: usize = 32 << 20;

// The native fixed graphics path can use several independent shader pairs.
// Feed the same content digest used for variant selection on every process.
#[unsafe(no_mangle)]
unsafe extern "C" fn black_cache_seed12(code: *const u8, bytes: usize, key: &mut [u8; 32]) {
    // SAFETY: the caller keeps the SPIR-V module alive during this call.
    let data = unsafe { std::slice::from_raw_parts(code, bytes) };
    *key = Sha256::digest(data).into();
}

// Pre-link words are independent of the device. Include the input interface
// rules in the key. Pipeline state belongs in the driver cache after linkage.
pub(crate) fn dxbc(bytes: &[u8], stage: u8, d3d12: bool) -> Option<Entry<'static>> {
    Some(dxbc_entry(directory()?, bytes, stage, d3d12))
}

pub(crate) fn dxbc_entry<'a>(dir: &'a Path, bytes: &[u8], stage: u8, d3d12: bool) -> Entry<'a> {
    static BUILD: std::sync::LazyLock<Key> =
        std::sync::LazyLock::new(|| Sha256::digest(env!("BLACK_DXBC_BUILD")));
    Entry {
        dir,
        kind: "dxbc",
        key: Sha256::new()
            .chain_update(b"black-dxbc-v1")
            .chain_update(*BUILD)
            .chain_update([stage, d3d12 as u8])
            .chain_update(bytes)
            .finalize(),
    }
}

fn shader_entry<'a>(dir: &'a Path, bytes: &[u8], stage: u32, typed: bool) -> Entry<'a> {
    let config = env::var_os("DXIL_SPIRV_CONFIG").unwrap_or_default();
    Entry {
        dir,
        kind: "spv",
        key: Sha256::new()
            .chain_update(b"black-dxil-v1")
            .chain_update(env!("BLACK_DXIL_BUILD"))
            .chain_update(stage.to_le_bytes())
            .chain_update([u8::from(typed)
                | (super::bounds() as u8 & 1) << 1
                | u8::from(super::straight()) << 2
                | u8::from(super::minimum()) << 3
                | (super::half() as u8) << 4
                | u8::from(super::dots()) << 6])
            .chain_update([(super::bounds() >> 1) as u8])
            .chain_update(config.len().to_le_bytes())
            .chain_update(config.as_encoded_bytes())
            .chain_update(bytes)
            .finalize(),
    }
}

fn encode(shader: &Shader) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + 36 * shader.bindings.len() + 4 * shader.words.len());
    out.extend_from_slice(&shader.uav_components.to_le_bytes());
    out.extend_from_slice(&(shader.bindings.len() as u32).to_le_bytes());
    for b in &shader.bindings {
        for value in [
            b.stage,
            b.kind,
            b.space,
            b.reg,
            b.binding,
            b.count,
            b.heap,
            b.descriptor,
            b.stride,
        ] {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }
    for word in &shader.words {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out
}

fn decode(data: &[u8], stage: u32) -> Option<Shader> {
    let (words, tail) = data.as_chunks::<4>();
    let mut words = words.iter().copied().map(u32::from_le_bytes);
    let uav_components = words.next()?;
    let count = words.next()?;
    if !tail.is_empty() || uav_components > 4 || count > 256 {
        return None;
    }
    let mut bindings = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let b = Binding {
            stage: words.next()?,
            kind: words.next()?,
            space: words.next()?,
            reg: words.next()?,
            binding: words.next()?,
            count: words.next()?,
            heap: words.next()?,
            descriptor: words.next()?,
            stride: words.next()?,
        };
        if b.stage != stage || b.count == 0 {
            return None;
        }
        bindings.push(b);
    }
    let words: Vec<_> = words.collect();
    if words.len() < 5 || words[0] != 0x07230203 {
        return None;
    }
    Some(Shader {
        words,
        bindings,
        uav_components,
    })
}

type Translation = OnceLock<Result<Arc<Shader>, i32>>;

/// The shaders that pipelines asked for of late. A game creates thousands of
/// pipelines in a burst, and most of them share a stage with others.
#[derive(Default)]
struct Recent {
    loading: Numbers<[u8; 32], Arc<Translation>>,
    young: Numbers<[u8; 32], Arc<Shader>>,
    old: Numbers<[u8; 32], Arc<Shader>>,
    /// Of the young ones.
    bytes: usize,
}

static RECENT: LazyLock<Mutex<Recent>> = LazyLock::new(Mutex::default);

impl Recent {
    const YOUNG: usize = 16 << 20;

    fn find(&mut self, key: &[u8; 32]) -> Option<Arc<Shader>> {
        if let Some(shader) = self.young.get(key) {
            return Some(Arc::clone(shader));
        }
        let shader = self.old.remove(key)?;
        self.keep(*key, &shader);
        Some(shader)
    }

    fn keep(&mut self, key: [u8; 32], shader: &Arc<Shader>) {
        if self.bytes >= Self::YOUNG {
            self.turn();
        }
        self.bytes += shader.words.len() * 4 + shader.bindings.len() * size_of::<Binding>();
        self.young.insert(key, Arc::clone(shader));
    }

    /// Drops what nobody asked for since the last time.
    fn turn(&mut self) {
        self.old = std::mem::take(&mut self.young);
        self.bytes = 0;
    }
}

/// Comes with each frame, so that a game that plays does not hold the shaders
/// of its loads.
pub(crate) fn frame() {
    static FRAMES: AtomicU32 = AtomicU32::new(0);
    if FRAMES.fetch_add(1, Ordering::Relaxed) % 512 == 511
        && let Ok(mut recent) = RECENT.lock()
    {
        recent.turn();
    }
}

pub(super) fn translate(dir: &Path, code: &[u8], stage: u32, typed: bool) -> Result<Shader, i32> {
    let entry = shader_entry(dir, code, stage, typed);
    let shader = shared_translation(&RECENT, entry.key.into(), || {
        load_or_compile(&entry, code, stage, typed)
    })?;
    // Linking changes the words, so each pipeline has its own.
    Ok(Shader::clone(&shader))
}

// A burst of PSOs can miss the same stage before the first thread finishes
// translating it. Only wait for that key, never with the whole cache locked.
fn shared_translation(
    cache: &Mutex<Recent>,
    key: [u8; 32],
    load: impl FnOnce() -> Result<Shader, i32>,
) -> Result<Arc<Shader>, i32> {
    let pending = {
        let Ok(mut recent) = cache.lock() else {
            return load().map(Arc::new);
        };
        if let Some(shader) = recent.find(&key) {
            return Ok(shader);
        }
        Arc::clone(recent.loading.entry(key).or_default())
    };
    pending
        .get_or_init(|| {
            let result = load().map(Arc::new);
            if let Ok(mut recent) = cache.lock() {
                recent.loading.remove(&key);
                if let Ok(shader) = &result {
                    recent.keep(key, shader);
                }
            }
            result
        })
        .clone()
}

fn load_or_compile(entry: &Entry, code: &[u8], stage: u32, typed: bool) -> Result<Shader, i32> {
    if let Some(shader) = entry
        .read(MAX_SHADER)
        .and_then(|bytes| decode(&bytes, stage))
    {
        return Ok(shader);
    }
    let shader = compile_uncached(code, stage, typed)?;
    if shader.bindings.len() <= 256
        && 8 + 4 * shader.words.len() + 36 * shader.bindings.len() <= MAX_SHADER
    {
        let _ = entry.write(&encode(&shader));
    }
    Ok(shader)
}

// Parallel PSO creation makes the first shader nondeterministic. Use the
// launcher's executable for the whole workload on Android. Vulkan still keys
// each pipeline by code and state, and the disk key includes the driver UUID.
fn preload_enabled(setting: Option<&str>, android: bool, named_game: bool) -> bool {
    setting.map_or(android && named_game, |value| value == "1")
}

pub(crate) fn preload_seed() -> Option<[u8; 32]> {
    let game = env::var_os("BLACK_GAME_EXE").filter(|path| !path.is_empty());
    if !preload_enabled(
        env::var("BLACK_PIPELINE_PRELOAD").ok().as_deref(),
        cfg!(target_os = "android"),
        game.is_some(),
    ) || env::var("BLACK_PIPELINE_THREADS").as_deref() == Ok("0")
        || env::var_os("BLACK_SHADER_CACHE").is_some_and(|p| p.is_empty())
    {
        return None;
    }
    let exe = game.or_else(|| env::args_os().nth(1))?;
    Some(
        Sha256::new()
            .chain_update(b"black-workload-v1")
            .chain_update(exe.as_encoded_bytes())
            .finalize()
            .into(),
    )
}

fn driver_entry<'a>(dir: &'a Path, key: &[u8; 64]) -> Entry<'a> {
    Entry {
        dir,
        kind: "vkc",
        key: Sha256::new()
            .chain_update(b"black-vk-v1")
            .chain_update(key)
            .finalize(),
    }
}

// The key is CacheKey12. The C caller owns the returned allocation and frees
// it as soon as vkCreatePipelineCache has consumed the initial bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn black_cache_read12(key: &[u8; 64], bytes: &mut usize) -> *mut u8 {
    *bytes = 0;
    let Some((ptr, len)) = directory().and_then(|dir| driver_entry(dir, key).read_driver()) else {
        return std::ptr::null_mut();
    };
    *bytes = len;
    ptr
}

#[unsafe(no_mangle)]
unsafe extern "C" fn black_cache_write12(key: &[u8; 64], data: *const u8, bytes: usize) -> i32 {
    i32::from(directory().is_some_and(|dir| {
        driver_entry(dir, key)
            .write(unsafe { std::slice::from_raw_parts(data, bytes) })
            .is_ok()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preload_defaults_to_named_android_games_and_respects_overrides() {
        assert!(preload_enabled(None, true, true));
        assert!(!preload_enabled(None, true, false));
        assert!(!preload_enabled(None, false, true));
        assert!(!preload_enabled(Some("0"), true, true));
        assert!(preload_enabled(Some("1"), false, false));
    }

    #[test]
    fn shader_cache_round_trip_and_invalidation() {
        let dir = env::temp_dir().join(format!("black-spv-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let entry = shader_entry(&dir, b"code", 5, false);
        let shader = Shader {
            words: vec![0x07230203, 0x10300, 0, 1, 0],
            bindings: vec![Binding {
                stage: 5,
                kind: 1,
                space: 2,
                reg: 3,
                binding: 4,
                count: u32::MAX,
                heap: 1,
                descriptor: 7,
                stride: 16,
            }],
            uav_components: 4,
        };
        let data = encode(&shader);
        entry.write(&data).unwrap();
        let saved = entry.read(MAX_SHADER).unwrap();
        assert_eq!(decode(&saved, 5), Some(shader));
        assert!(decode(&saved, 1).is_none());
        assert!(decode(&saved[..saved.len() - 1], 5).is_none());
        assert!(entry.read(data.len() - 1).is_none());
        for other in [
            shader_entry(&dir, b"code", 1, false),
            shader_entry(&dir, b"code", 5, true),
            shader_entry(&dir, b"cOde", 5, false),
        ] {
            assert_ne!(other.key, entry.key);
            fs::copy(entry.path(), other.path()).unwrap();
            assert!(other.read(MAX_SHADER).is_none());
        }
        // A device that runs 16-bit shaders gets other modules.
        #[cfg(black_tessellation)]
        {
            use super::super::{half, set_half};
            let before = half();
            set_half(before ^ 3);
            assert_ne!(shader_entry(&dir, b"code", 5, false).key, entry.key);
            set_half(before);
        }
        let driver = driver_entry(&dir, &[0; 64]);
        driver.write(&data).unwrap();
        let (ptr, len) = driver.read_driver().unwrap();
        assert_eq!(unsafe { std::slice::from_raw_parts(ptr, len) }, data);
        unsafe { libc::free(ptr.cast()) };
        for index in [0, 4, 8, 12, 16, 31, 32, 63] {
            let mut key = [0; 64];
            key[index] = 1;
            let other = driver_entry(&dir, &key);
            assert_ne!(driver.key, other.key);
            fs::copy(driver.path(), other.path()).unwrap();
            assert!(other.read_driver().is_none());
        }
        fs::write(driver.path(), &data[..10]).unwrap();
        assert!(driver.read_driver().is_none());
        let mut damaged = fs::read(entry.path()).unwrap();
        damaged[12] ^= 1;
        fs::write(entry.path(), &damaged).unwrap();
        assert!(entry.read(MAX_SHADER).is_none());
        fs::write(entry.path(), &damaged[..10]).unwrap();
        assert!(entry.read(MAX_SHADER).is_none());
        assert!(translate(&dir, b"bad", 0, false).is_err());
        assert!(!shader_entry(&dir, b"bad", 0, false).path().exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn parallel_pipelines_share_one_translation_and_retry_errors() {
        let cache = Mutex::<Recent>::default();
        let start = std::sync::Barrier::new(8);
        let calls = AtomicU32::new(0);
        let key = [42; 32];
        assert_eq!(shared_translation(&cache, key, || Err(-1)), Err(-1));
        std::thread::scope(|scope| {
            let threads: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        start.wait();
                        shared_translation(&cache, key, || {
                            calls.fetch_add(1, Ordering::Relaxed);
                            // Even an unrelated miss can finish while we compile.
                            assert_eq!(shared_translation(&cache, [7; 32], || Err(-2)), Err(-2));
                            Ok(Shader {
                                words: vec![0; 32],
                                bindings: Vec::new(),
                                uav_components: 0,
                            })
                        })
                        .unwrap()
                    })
                })
                .collect();
            let shaders: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
            assert!(shaders.iter().all(|s| Arc::ptr_eq(s, &shaders[0])));
        });
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        let recent = cache.lock().unwrap();
        assert!(recent.loading.is_empty());
        assert_eq!(recent.bytes, 128);
    }

    #[test]
    fn recent_shaders_stay_while_somebody_asks_for_them() {
        let shader = |words: usize| {
            Arc::new(Shader {
                words: vec![0; words],
                bindings: Vec::new(),
                uav_components: 0,
            })
        };
        let mut recent = Recent::default();
        recent.keep([1; 32], &shader(8));
        recent.keep([2; 32], &shader(8));
        assert!(recent.find(&[3; 32]).is_none());
        recent.turn();
        assert_eq!(recent.find(&[1; 32]).unwrap().words.len(), 8);
        recent.turn();
        assert!(recent.find(&[2; 32]).is_none());
        assert!(recent.find(&[1; 32]).is_some());
        recent.turn();
        recent.turn();
        assert!(recent.find(&[1; 32]).is_none());
        // A burst never holds more than two halves and one shader each.
        for i in 0..40 {
            recent.keep([i; 32], &shader(1 << 18));
        }
        let held = recent.young.len() + recent.old.len();
        assert!((17..=33).contains(&held), "{held} MiB");
        assert!(recent.find(&[39; 32]).is_some() && recent.find(&[0; 32]).is_none());
    }
}
