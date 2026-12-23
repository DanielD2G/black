//! Immutable pre-link SPIR-V and driver-private pipeline data. A cache miss,
//! corrupt file or unwritable directory must never prevent compilation.
use super::{Binding, Shader, compile_uncached};
use sha2_aot::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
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
        let name: String = self.key.iter().map(|b| format!("{b:02x}")).collect();
        self.dir.join(format!("{name}.{}", self.kind))
    }

    pub(crate) fn read(&self, limit: usize) -> Option<Vec<u8>> {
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
        let mut data = Vec::new();
        data.try_reserve_exact(len).ok()?;
        file.take(len as u64).read_to_end(&mut data).ok()?;
        if data.len() != len {
            return None;
        }
        let (payload, checksum) = data.split_at(len - 32);
        let hash = Sha256::new()
            .chain_update(self.key)
            .chain_update(payload)
            .finalize();
        if hash[..] != *checksum {
            return None;
        }
        data.truncate(len - 32);
        Some(data)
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
                | u8::from(super::bounded()) << 1
                | u8::from(super::straight()) << 2
                | u8::from(super::minimum()) << 3])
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

pub(super) fn translate(dir: &Path, code: &[u8], stage: u32, typed: bool) -> Result<Shader, i32> {
    // PSOs often reuse one stage with many different partners. Keep at most
    // 4 MiB of pre-link data, and always return a private copy for linking.
    type Slot = Mutex<Option<(Key, Shader)>>;
    static RECENT: [Slot; 128] = [const { Mutex::new(None) }; 128];
    let entry = shader_entry(dir, code, stage, typed);
    let slot = &RECENT[entry.key[0] as usize % RECENT.len()];
    if let Ok(hit) = slot.lock()
        && let Some((key, shader)) = &*hit
        && *key == entry.key
    {
        return Ok(shader.clone());
    }
    let shader = load_or_compile(&entry, code, stage, typed)?;
    if shader.words.len() * 4 + shader.bindings.len() * size_of::<Binding>() <= 32 << 10
        && let Ok(mut hit) = slot.lock()
    {
        *hit = Some((entry.key, shader.clone()));
    }
    Ok(shader)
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

// Pick the driver cache shard before the first PSO. This selects a
// workload only. Vulkan still keys individual pipelines by code and state,
// and the driver UUID and version remain part of every disk cache key.
pub(crate) fn preload_seed() -> Option<[u8; 32]> {
    if env::var("BLACK_PIPELINE_PRELOAD").as_deref() != Ok("1")
        || env::var("BLACK_PIPELINE_THREADS").as_deref() == Ok("0")
        || env::var_os("BLACK_SHADER_CACHE").is_some_and(|p| p.is_empty())
    {
        return None;
    }
    let exe = env::var_os("BLACK_GAME_EXE")
        .filter(|path| !path.is_empty())
        .or_else(|| env::args_os().nth(1))?;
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
    let Some(data) = directory().and_then(|dir| driver_entry(dir, key).read(128 << 20)) else {
        return std::ptr::null_mut();
    };
    let ptr = unsafe { libc::malloc(data.len()).cast::<u8>() };
    if !ptr.is_null() {
        unsafe { ptr.copy_from_nonoverlapping(data.as_ptr(), data.len()) };
        *bytes = data.len();
    }
    ptr
}

#[unsafe(no_mangle)]
unsafe extern "C" fn black_cache_write12(key: &[u8; 64], data: *const u8, bytes: usize) {
    if let Some(dir) = directory() {
        let _ = driver_entry(dir, key).write(unsafe { std::slice::from_raw_parts(data, bytes) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let driver = driver_entry(&dir, &[0; 64]);
        driver.write(&data).unwrap();
        for index in [0, 4, 8, 12, 16, 31, 32, 63] {
            let mut key = [0; 64];
            key[index] = 1;
            let other = driver_entry(&dir, &key);
            assert_ne!(driver.key, other.key);
            fs::copy(driver.path(), other.path()).unwrap();
            assert!(other.read(MAX_SHADER).is_none());
        }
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
}
