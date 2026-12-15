#[cfg(all(black_mac_vulkan, feature = "lab", feature = "apk"))]
pub use d3d11::lab::mac_lab_receiver;
mod api_set;
pub(crate) use api_set::api_set_host;
mod audio;
#[cfg(all(not(feature = "apk"), any(target_os = "android", black_mac_vulkan)))]
mod capture;
mod char_step;
mod compare;
mod console;
mod content;
mod convert;
pub(crate) use convert::digit_outputs;
mod counted;
mod ctype;
pub(crate) use ctype::{byte_classify, byte_import};
mod crypt;
#[cfg(any(target_os = "android", black_mac_vulkan))]
mod d3d11;
#[cfg(any(target_os = "android", black_mac_vulkan))]
mod d3d12;
pub(crate) const DESCRIPTOR_BYTES12: u64 = 64;
mod d3d9;
mod ddraw;
mod descriptor;
mod dinput;
#[cfg(any(target_os = "android", test))]
mod discovery;
pub(crate) mod dll;
mod dshow;
mod dsound;
#[cfg(any(target_os = "android", black_mac_vulkan))]
mod dxgi;
mod eh4;
mod environment;
mod exception;
mod files;
mod float;
mod global;
mod guid;
mod heap;
pub(crate) mod load;
mod locale;
mod math;
mod memory;
mod mf;
mod network;
mod nls;
mod ntdll;
mod paths;
mod pipe;
mod power;
mod process;
mod processor;
mod vkguest;
mod wgl;
mod xaudio;
pub(crate) use processor::CACHES;

mod cpu_times;
mod registry;
mod resources;
mod scan;
mod setup;
#[cfg(target_os = "android")]
mod steam;
mod steam_flat;
#[cfg(any(target_os = "android", test))]
mod steam_init;
#[cfg(any(target_os = "android", test))]
mod steam_manual;
pub(crate) mod sync;
mod task_alloc;
mod time;
mod tls;
mod token;
mod unwind;
pub(crate) use unwind::{Action as UnwindAction, unwind_preserves_code};
pub(crate) mod wide;
pub(crate) mod windows;
mod winhttp;
mod winrt;
mod wsprintf;
pub(crate) mod xinput;
use crate::native::Cpu;
use crate::pe::{Image, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub struct System {
    #[cfg(target_os = "android")]
    discovery: discovery::Discovery,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    gpu: d3d11::Graphics,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    pub(crate) gpu12: d3d12::Graphics,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    graphics_log: u8,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    interface_log: u8,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    rejected_buffers: u8,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    oom_reports12: u8,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    dxgi: dxgi::Catalog,
    #[cfg(target_os = "android")]
    steam: Option<steam::Session>,
    modules: BTreeMap<String, u64>,
    pub functions: BTreeMap<u64, Rc<str>>,
    clock: Instant,
    cpu_times: cpu_times::Counters,
    guest_debug: bool,
    catch_reports: u8,
    missing_steam: u8,
    pub(crate) load: Option<Box<load::Load>>,
    periods: BTreeMap<u32, u32>,
    environment: BTreeMap<String, environment::Value>,
    device_sets: setup::Devices,
    registry: registry::Registry,
    event_sources: BTreeMap<u64, [u8; 16]>,
    last_source: u64,
    random_seeds: BTreeMap<u32, u32>,
    process_tokens: u64,
    ro_flags: u32,
    winrt: winrt::Strings,
    pointer_key: u64,
    random: Option<std::fs::File>,
    created: u64,
    mta_cookies: BTreeSet<u64>,
    next_mta_cookie: u64,
    pub apartment: Option<(u32, u32)>,
    heap: u64,
    heap_end: u64,
    recycled: BTreeMap<u64, Vec<u64>>,
    reservations: BTreeMap<u64, u64>,
    private: memory::Private,
    pub(crate) termination: Option<u32>,
    pub(crate) tls_atexit: Option<u64>,
    pub(crate) at_exit: Vec<u64>,
    pub(crate) at_quick_exit: Vec<u64>,
    pub(crate) on_exit: BTreeMap<u64, Vec<u64>>,
    locale_data: u64,
    unsigned_locale: bool,
    new_mode: u32,
    app_type: u32,
    priority_class: u32,
    thread_names: BTreeMap<u32, String>,
    sections: BTreeMap<u64, u32>,
    task_alloc: task_alloc::Allocator,
    audio: audio::Devices,
    dshow: dshow::State,
    d3d9: d3d9::State,
    wgl: wgl::State,
    xaudio: xaudio::State,
    vkguest: vkguest::State,
    ddraw: ddraw::State,
    dsound: dsound::State,
    mf: mf::State,
    global: global::Movable,
    tls: tls::Slots,
    fibers: BTreeMap<u32, BTreeMap<u32, u64>>,
    winsock: u32,
    http: winhttp::Client,
    security_interface: u64,
    error_mode: u32,
    unwind: unwind::Tables,
    pub(crate) exception_filter: u64,
    pub(crate) vectored: Vec<(u64, u64)>,
    handler_sequence: u64,
    pub(crate) sync: sync::Sync,
    files: files::Files,
    certificates: crypt::Contexts,
    pub(crate) windows: windows::Windows,
    maps: files::mapping::Mappings,
    searches: content::search::Searches,
    launch: paths::Launch,
    child: Option<Box<process::Identity>>,
    pub(crate) process_avx: bool,
    pipes: pipe::Pipes,
    input: xinput::Input,
    pub(crate) libraries: dll::Libraries,
    resources: BTreeMap<u64, resources::Resource>,
    console: console::Console,
    standard_handles: [u64; 3],
    directories: BTreeSet<String>,
    fmode: u32,
    purecall_handler: u64,
    pub(crate) abort_behavior: u32,
    pub(crate) invalid_handler: u64,
    pub(crate) new_handler: u64,
    pub(crate) math_handler: u64,
    pub(crate) sigabrt: u64,
    nerr_initialized: bool,
    private_heaps: BTreeMap<u64, heap::Heap>,
    allocations: BTreeMap<u64, usize>,
    aligned: BTreeMap<u64, (u64, usize)>,
}
const MODULES: u64 = 0x7000_0000_0000;
const SYMBOLS: u64 = 0xffff_1000_0000_0000;

fn heap_size(n: u64) -> u64 {
    n.max(1)
        .next_multiple_of(if n >= 1 << 20 { 4096 } else { 16 })
}
fn mul_div(a: i32, b: i32, c: i32) -> i32 {
    if c == 0 {
        return -1;
    }
    let product = i64::from(a) * i64::from(b);
    let half = i64::from(c).abs() / 2;
    let rounded = if product < 0 {
        product - half
    } else {
        product + half
    };
    i32::try_from(rounded / i64::from(c)).unwrap_or(-1)
}

#[test]
fn mul_div_rounds_nearest_and_checks_output() {
    for (a, b, c, expected) in [
        (5, 1, 2, 3),
        (5, 1, -2, -3),
        (-5, 1, -2, 3),
        (-7, 1, 3, -2),
        (1, 2, 0, -1),
        (i32::MAX, 3, 3, i32::MAX),
        (i32::MIN, i32::MIN, 1, -1),
        (i32::MIN, 1, -1, -1),
    ] {
        assert_eq!(mul_div(a, b, c), expected);
    }
}

fn byte_boundary(bytes: &[u8], set: &[u8], invert: bool) -> Option<usize> {
    match set {
        [] => (invert && !bytes.is_empty()).then_some(0),
        [a] => bytes.iter().position(|x| (x == a) != invert),
        [a, b] => bytes.iter().position(|x| (x == a || x == b) != invert),
        _ => {
            let mut bits = [0u64; 4];
            for &byte in set {
                bits[(byte >> 6) as usize] |= 1u64 << (byte & 63);
            }
            bytes
                .iter()
                .position(|&byte| ((bits[(byte >> 6) as usize] >> (byte & 63)) & 1 != 0) != invert)
        }
    }
}

#[inline]
pub(crate) fn byte_string(
    image: &Image,
    ptr: u64,
    limit: usize,
    precision: Option<usize>,
) -> Result<&[u8]> {
    if precision == Some(0) {
        return Ok(&[]);
    }
    let p = image.offset(ptr, 1)?;
    let cap = precision.unwrap_or(limit).min(limit);
    let bytes = &image.mem[p..image.mem.len().min(p + cap)];
    let (data, size) = match std::ffi::CStr::from_bytes_until_nul(bytes) {
        Ok(s) => (s.to_bytes(), s.to_bytes_with_nul().len()),
        Err(_) if precision == Some(bytes.len()) => (bytes, bytes.len()),
        Err(_) => return Err("unterminated string".into()),
    };
    image.offset(ptr, size)?;
    Ok(data)
}

pub(crate) fn byte_compare(
    image: &Image,
    function: &str,
    a: u64,
    b: u64,
    count: usize,
) -> Result<u64> {
    // Black exposes only the C locale, in which strcoll follows unsigned byte order.
    let bounded = !matches!(function, "strcmp" | "strcoll" | "_stricmp");
    if bounded && count == 0 {
        return Ok(0);
    }
    let n = if bounded { count } else { 1 << 20 };
    let p = image.offset(a, 1)?;
    let q = image.offset(b, 1)?;
    let limit = n.min(image.mem.len() - p.max(q));
    let left = &image.mem[p..p + limit];
    let right = &image.mem[q..q + limit];
    let binary = function == "memcmp";
    let insensitive = function.starts_with('_');
    let fold = |x: u8| {
        if insensitive {
            x.to_ascii_lowercase()
        } else {
            x
        }
    };
    let mut i = 0;
    for (x, y) in left.as_chunks::<8>().0.iter().zip(right.as_chunks::<8>().0) {
        let word = u64::from_le_bytes(*x);
        let zeros = word.wrapping_sub(0x0101010101010101) & !word & 0x8080808080808080;
        if x != y || (!binary && zeros != 0) {
            break;
        }
        i += 8;
    }
    while i < limit {
        let (x, y) = (fold(left[i]), fold(right[i]));
        i += 1;
        if x != y || !binary && x == 0 {
            image.offset(a, i)?;
            image.offset(b, i)?;
            return Ok((x as i32 - y as i32) as u32 as u64);
        }
    }
    if bounded && limit == n {
        image.offset(a, n)?;
        image.offset(b, n)?;
        return Ok(0);
    }
    Err("comparison outside guest memory".into())
}

pub(crate) fn byte_query(image: &Image, function: &str, a: u64, b: u64) -> Result<u64> {
    let cstr = |ptr| byte_string(image, ptr, 1 << 20, None);
    let data = cstr(a)?;
    let found = match function {
        "strpbrk" | "strcspn" | "strspn" => byte_boundary(data, cstr(b)?, function == "strspn"),
        "strlen" => None,
        "strstr" => {
            let needle = cstr(b)?;
            if needle.is_empty() {
                Some(0)
            } else {
                if let (Ok(text), Ok(pattern)) =
                    (std::str::from_utf8(data), std::str::from_utf8(needle))
                {
                    text.find(pattern)
                } else {
                    data.windows(needle.len()).position(|x| x == needle)
                }
            }
        }
        _ if b as u8 == 0 => Some(data.len()),
        "strrchr" => data.iter().rposition(|&x| x == b as u8),
        _ => data.iter().position(|&x| x == b as u8),
    };
    Ok(if matches!(function, "strcspn" | "strspn" | "strlen") {
        found.unwrap_or(data.len()) as u64
    } else {
        found.map_or(0, |off| a + off as u64)
    })
}

fn string(image: &Image, ptr: u64, wide: bool) -> Result<String> {
    let p = image.offset(ptr, 1)?;
    let step = if wide { 2 } else { 1 };
    let mut data = Vec::new();
    for bytes in image.mem[p..].chunks_exact(step).take(4096) {
        let c = if wide {
            u16::from_le_bytes([bytes[0], bytes[1]])
        } else {
            bytes[0] as u16
        };
        if c == 0 {
            return String::from_utf16(&data).map_err(|_| "invalid UTF-16".into());
        }
        data.push(c)
    }
    Err("missing string terminator".into())
}

impl System {
    fn apartment_kind(&self) -> Option<u32> {
        self.apartment
            .map(|(kind, _)| kind)
            .or_else(|| (!self.mta_cookies.is_empty()).then_some(0))
    }
    pub(crate) fn loader_lock(&mut self, image: &mut Image, enter: bool) -> Result<()> {
        let lock = image.gs + 0x3000;
        let n = self.sections.get_mut(&lock).ok_or("missing loader lock")?;
        if *n != 0 && image.read64(lock + 16)? != image.tid as u64 {
            return Err("contended loader lock".into());
        }
        *n = if enter {
            n.checked_add(1)
        } else {
            n.checked_sub(1)
        }
        .ok_or("loader lock depth")?;
        image.put64(lock + 8, ((*n as u64) << 32) | n.wrapping_sub(1) as u64)?;
        image.put64(lock + 16, if *n == 0 { 0 } else { image.tid as u64 })
    }
    fn random_bytes(&mut self, image: &mut Image, addr: u64, n: u32) -> Result<()> {
        if n == 0 {
            return Ok(());
        }
        let p = image.writable(addr, n as usize)?;
        self.fill_random(&mut image.mem[p..p + n as usize])
            .map_err(|e| e.to_string())
    }
    pub(crate) fn fill_random(&mut self, data: &mut [u8]) -> std::io::Result<()> {
        use std::io::Read;
        if self.random.is_none() {
            self.random = Some(std::fs::File::open("/dev/urandom")?);
        }
        self.random.as_mut().unwrap().read_exact(data)
    }
    pub(crate) fn counter(&self) -> u64 {
        self.clock.elapsed().as_nanos() as u64
    }
    pub fn new(image: &Image) -> Self {
        let mut modules = BTreeMap::new();
        for m in [
            "ntdll.dll",
            "msvcrt.dll",
            "kernel32.dll",
            "kernelbase.dll",
            "advapi32.dll",
            "user32.dll",
            "shell32.dll",
            "ole32.dll",
            "combase.dll",
            "psapi.dll",
            "version.dll",
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            "d3d11.dll",
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            "d3d12.dll",
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            "dxgi.dll",
            "dinput8.dll",
            "dwmapi.dll",
            "gdi32.dll",
            "imm32.dll",
            "shlwapi.dll",
            "setupapi.dll",
        ]
        .into_iter()
        .chain(
            image
                .imports
                .values()
                .filter_map(|s| s.split_once('!').map(|i| i.0)),
        )
        .chain(xinput::DLLS)
        .chain(["winhttp.dll", "winmm.dll"])
        .chain(api_set::CRT)
        .chain(["quartz.dll"])
        .chain(["d3d9.dll"])
        .chain(["opengl32.dll"])
        .chain(["xaudio2_8.dll", "xaudio2_9.dll"])
        .chain(["vulkan-1.dll"])
        .chain(["ddraw.dll"])
        .chain(["dsound.dll"])
        .chain(["mfplat.dll", "mf.dll", "mfreadwrite.dll"])
        {
            let handle = MODULES + modules.len() as u64 * 0x10000;
            modules.entry(m.to_owned()).or_insert(handle);
        }
        let guest_debug = std::env::var_os("BLACK_GUEST_DEBUG").is_some();
        Self {
            guest_debug,
            catch_reports: if guest_debug { 6 } else { 0 },
            missing_steam: if guest_debug { 12 } else { 0 },
            load: (std::env::var_os("BLACK_LOAD_STATS").is_some_and(|s| s == "1"))
                .then(|| Box::new(load::Load::new())),
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            gpu: Default::default(),
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            interface_log: if guest_debug { 64 } else { 0 },
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            rejected_buffers: if guest_debug { 8 } else { 0 },
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            oom_reports12: if guest_debug { 4 } else { 0 },
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            graphics_log: if std::env::var_os("BLACK_LOG").is_some() {
                48
            } else {
                0
            },
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            gpu12: Default::default(),
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            dxgi: Default::default(),
            #[cfg(target_os = "android")]
            steam: None,
            #[cfg(target_os = "android")]
            discovery: Default::default(),
            reservations: BTreeMap::new(),
            private: Default::default(),
            app_type: 0,
            priority_class: 0x20,
            thread_names: Default::default(),
            new_mode: 0,
            locale_data: 0,
            unsigned_locale: false,
            termination: None,
            tls_atexit: None,
            at_exit: vec![],
            at_quick_exit: vec![],
            on_exit: Default::default(),
            sections: BTreeMap::from([
                (image.gs + 0x3000, 0),
                (image.gs + 0x3040, 0),
                (image.peb_lock(), 0),
            ]),
            task_alloc: Default::default(),
            audio: Default::default(),
            dshow: Default::default(),
            d3d9: Default::default(),
            wgl: Default::default(),
            xaudio: Default::default(),
            vkguest: Default::default(),
            ddraw: Default::default(),
            dsound: Default::default(),
            mf: Default::default(),
            global: Default::default(),
            tls: tls::Slots::new(image.teb),
            fibers: BTreeMap::new(),
            winsock: 0,
            http: Default::default(),
            security_interface: 0,
            error_mode: 0,
            unwind: Default::default(),
            exception_filter: 0,
            vectored: vec![],
            handler_sequence: 0,
            sync: sync::Sync::with_main_thread(image.tid),
            files: Default::default(),
            certificates: Default::default(),
            windows: Default::default(),
            maps: Default::default(),
            searches: Default::default(),
            launch: Default::default(),
            child: None,
            process_avx: false,
            pipes: Default::default(),
            input: Default::default(),
            libraries: Default::default(),
            resources: BTreeMap::new(),
            console: console::Console::default(),
            standard_handles: [0; 3],
            directories: [
                r"C:",
                r"C:\Users",
                r"C:\Users\Player",
                r"C:\Users\Player\Documents",
                r"C:\Users\Player\AppData",
                r"C:\Users\Player\AppData\Local",
                r"C:\Users\Player\AppData\Local\Temp",
                r"C:\Windows",
                r"C:\Windows\System32",
                r"C:\Users\Player\AppData\Roaming",
            ]
            .map(|p| p.to_ascii_lowercase())
            .into(),
            fmode: 0,
            purecall_handler: 0,
            abort_behavior: 2,
            invalid_handler: 0,
            new_handler: 0,
            math_handler: 0,
            sigabrt: 0,
            nerr_initialized: false,
            heap: image.process_heap() + 16,
            heap_end: image.stack + 0x108 - (4 << 20),
            recycled: Default::default(),
            private_heaps: BTreeMap::new(),
            allocations: BTreeMap::new(),
            aligned: BTreeMap::new(),
            modules,
            functions: BTreeMap::new(),
            clock: Instant::now(),
            cpu_times: cpu_times::Counters::default(),
            periods: Default::default(),
            environment: environment::initial(),
            device_sets: Default::default(),
            registry: Default::default(),
            event_sources: BTreeMap::new(),
            last_source: 0,
            random_seeds: BTreeMap::new(),
            process_tokens: 0,
            ro_flags: 0,
            winrt: Default::default(),
            created: 116444736000000000
                + (SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
                    / 100) as u64,
            random: None,
            pointer_key: {
                use std::hash::BuildHasher;
                static KEY: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
                *KEY.get_or_init(|| {
                    std::collections::hash_map::RandomState::new().hash_one(image.base) | 1
                })
            },
            mta_cookies: BTreeSet::new(),
            next_mta_cookie: 0x740000000000,
            apartment: None,
        }
    }
    fn protect(&mut self, img: &mut Image, ptr: u64, len: u64, prot: u64, old: u64) -> Result<u64> {
        if self.libraries.projected(ptr, len) || self.maps.overlaps(ptr, len) {
            set_error(img, 5)?;
            return Ok(0);
        }
        if len == 0
            || !matches!(prot, 2 | 4 | 0x20 | 0x40)
                && !(prot == 1 && ptr.wrapping_sub(img.base) >= img.main_len as u64)
        {
            return Err(format!("unsupported VirtualProtect {prot:#x}"));
        }
        let start = ptr & !4095;
        let end = ptr
            .checked_add(len)
            .and_then(|n| n.checked_add(4095))
            .ok_or("protection overflow")?
            & !4095;
        if start >= img.base && end <= img.base + img.main_len as u64 {
            let p = img.writable(old, 4)?;
            let first = ((start - img.base) >> 12) as usize;
            let last = ((end - img.base) >> 12) as usize;
            let prev = img.permissions[first] as u32;
            img.mem[p..p + 4].copy_from_slice(&prev.to_le_bytes());
            img.permissions[first..last].fill(prot as u8);
            if matches!(prot, 2 | 0x20) {
                img.readonly_end = img.readonly_end.max(end);
            }
            let mut ranges = Vec::with_capacity(img.exec.len() + 2);
            for r in img.exec.drain(..) {
                if r.end <= start || r.start >= end {
                    ranges.push(r);
                    continue;
                }
                if r.start < start {
                    ranges.push(r.start..start)
                }
                if r.end > end {
                    ranges.push(end..r.end)
                }
            }
            if prot & 0x60 != 0 {
                ranges.push(start..end)
            }
            ranges.sort_unstable_by_key(|r| r.start);
            ranges.dedup_by(|r, prev| {
                if prev.end == r.start {
                    prev.end = r.end;
                    true
                } else {
                    false
                }
            });
            img.exec = ranges.into();
            return Ok(1);
        }
        if let Some(status) = self.protect_private(img, start, end, prot, old)? {
            return Ok(status);
        }
        if self.libraries.at(start).is_none() {
            set_error(img, 487)?;
            return Ok(0);
        }
        let n = img
            .windows
            .iter()
            .position(|w| start >= w.start && end <= w.start + w.size)
            .ok_or_else(|| {
                format!(
                    "VirtualProtect range {ptr:#x}+{len:#x} -> {prot:#x} outside committed window"
                )
            })?;
        let w = img.windows[n];
        let p = img.writable(old, 4)?;
        if img.windows.len() + usize::from(start > w.start) + usize::from(end < w.start + w.size)
            > crate::pe::MAX_WINDOWS
        {
            return Err("protection window limit".into());
        }
        img.mem[p..p + 4].copy_from_slice(&(w.protection as u32).to_le_bytes());
        img.windows.remove(n);
        for (lo, hi, protection) in [
            (w.start, start, w.protection),
            (start, end, prot),
            (end, w.start + w.size, w.protection),
        ] {
            if lo < hi {
                img.windows.push(crate::pe::Window {
                    start: lo,
                    size: hi - lo,
                    offset: w.offset + (lo - w.start) as usize,
                    protection,
                })
            }
        }
        Ok(1)
    }
    fn alloc(&mut self, image: &mut Image, size: u64) -> Result<u64> {
        if size > 256 << 20 {
            return Err("heap allocation limit".into());
        }
        let capacity = heap_size(size);
        let p = if let Some(addr) = self.recycled.get_mut(&capacity).and_then(Vec::pop) {
            let i = image.writable(addr, size as usize)?;
            image.mem[i..i + size as usize].fill(0);
            addr
        } else if capacity >= 1 << 20 {
            self.virtual_alloc(image, 0, capacity, 0x3000, 4)?
        } else {
            if self.heap_end - self.heap < capacity {
                let base = self.virtual_alloc(image, 0, 4 << 20, 0x3000, 4)?;
                if base == 0 {
                    return Err("heap extension failed".into());
                }
                self.heap = base;
                self.heap_end = base + (4 << 20);
            }
            let addr = self.heap;
            self.heap += capacity;
            let i = image.writable(addr, size as usize)?;
            image.mem[i..i + size as usize].fill(0);
            addr
        };
        if p == 0 {
            return Err("guest heap exhausted".into());
        }
        self.allocations.insert(p, size as usize);
        Ok(p)
    }

    fn reallocate(&mut self, image: &mut Image, addr: u64, size: u64, flags: u32) -> Result<u64> {
        let Some(&old) = self.allocations.get(&addr) else {
            return Ok(0);
        };
        if size > 256 << 20 {
            return Ok(0);
        }
        let capacity = heap_size(old as u64);
        let next = heap_size(size);
        if capacity == next
            || (addr + capacity == self.heap && addr + next <= self.heap_end && next < 1 << 20)
        {
            if capacity != next {
                self.heap = addr + next;
            }
            if flags & 8 != 0 && (old as u64) < size {
                let p = image.writable(addr, size as usize)?;
                image.mem[p + old..p + size as usize].fill(0);
            }
            self.allocations.insert(addr, size as usize);
            return Ok(addr);
        }
        if flags & 16 != 0 {
            return Ok(0);
        }
        let new_addr = self.alloc(image, size)?;
        let copy = old.min(size as usize);
        let source = image.offset(addr, copy)?;
        let dest = image.writable(new_addr, copy)?;
        image.mem.copy_within(source..source + copy, dest);
        self.free(addr);
        Ok(new_addr)
    }
    fn aligned_alloc(&mut self, image: &mut Image, size: u64, alignment: u64) -> Result<u64> {
        if !alignment.is_power_of_two() || alignment > 1 << 30 {
            return Ok(0);
        }
        if alignment <= 16 {
            return self.alloc(image, size);
        }
        let bytes = size
            .checked_add(alignment - 16)
            .ok_or("aligned allocation overflow")?;
        let base = self.alloc(image, bytes)?;
        let addr = base.next_multiple_of(alignment);
        self.aligned.insert(addr, (base, size as usize));
        Ok(addr)
    }
    pub(crate) fn aligned_backing(&self, addr: u64) -> Option<(u64, u64)> {
        let &(base, _) = self.aligned.get(&addr)?;
        Some((base, *self.allocations.get(&base)? as u64))
    }
    fn aligned_free(&mut self, addr: u64) -> Result<()> {
        if addr != 0 {
            let base = self.aligned.remove(&addr).map_or(addr, |x| x.0);
            self.free(base).ok_or("invalid aligned free")?;
        }
        Ok(())
    }
    fn free(&mut self, addr: u64) -> Option<usize> {
        let size = self.allocations.remove(&addr)?;
        self.task_alloc.forget(addr);
        self.recycled
            .entry(heap_size(size as u64))
            .or_default()
            .push(addr);
        Some(size)
    }
    fn module(&self, name: &str) -> Option<u64> {
        let mut key = name.rsplit(['\\', '/']).next()?.to_ascii_lowercase();
        if !key.contains('.') {
            key.push_str(".dll")
        }
        let key = if api_set::is_contract(&key) {
            api_set::target(&key)?
        } else {
            &key
        };
        self.libraries
            .named(key)
            .or_else(|| self.modules.get(key).copied())
    }
    fn resolve(&mut self, image: &Image, module: u64, symbol: String) -> Result<u64> {
        let name = self
            .modules
            .iter()
            .find(|(_, h)| **h == module)
            .ok_or_else(|| format!("unknown module {module:#x}"))?
            .0;
        if xinput::is_dll(name) && xinput::Operation::lookup(name, &symbol).is_none()
            || name == "ntdll.dll" && !ntdll::exports(&symbol)
            || matches!(name.as_str(), "quartz.dll") && !dshow::exports(&symbol)
            || matches!(name.as_str(), "d3d9.dll") && !d3d9::exports(&symbol)
            || matches!(name.as_str(), "opengl32.dll") && !wgl::exports(&symbol)
            || matches!(name.as_str(), "xaudio2_8.dll" | "xaudio2_9.dll")
                && !xaudio::exports(name, &symbol)
            || matches!(name.as_str(), "vulkan-1.dll") && !vkguest::exports(&symbol)
            || matches!(name.as_str(), "ddraw.dll") && !ddraw::exports(&symbol)
            || matches!(name.as_str(), "dsound.dll") && !dsound::exports(&symbol)
            || matches!(name.as_str(), "mfplat.dll" | "mf.dll" | "mfreadwrite.dll")
                && !mf::exports(name, &symbol)
            || name == "winhttp.dll" && !winhttp::exports(&symbol)
            || name == "dwmapi.dll"
                && !matches!(
                    symbol.as_str(),
                    "DwmGetWindowAttribute" | "DwmSetWindowAttribute"
                )
            || matches!(name.as_str(), "bcrypt.dll" | "bcryptprimitives.dll")
                && symbol != "BCryptGenRandom"
        {
            return Ok(0);
        }
        // A local Vulkan loader can own the IAT while the caller holds a SYSTEM32 handle.
        let imports = (name != "vulkan-1.dll").then_some(&image.imports);
        let name = format!("{name}!{symbol}");
        if let Some((&addr, _)) = imports
            .into_iter()
            .flatten()
            .chain(&self.functions)
            .find(|(_, s)| s.as_ref() == name)
        {
            return Ok(addr);
        }
        if self.functions.len() >= 4096 {
            return Err("too many dynamic symbols".into());
        }
        let addr = SYMBOLS + self.functions.len() as u64 * 16;
        self.functions.insert(addr, name.into());
        Ok(addr)
    }
    #[cfg(target_os = "android")]
    pub fn attach_steam(&mut self) -> Result<()> {
        if std::env::var_os("BLACK_STEAM_ROOT").is_some() {
            let id = std::env::var("SteamAppId")
                .ok()
                .and_then(|s| s.parse().ok())
                .filter(|&id| id != 0)
                .ok_or("not launched by Steam")?;
            self.steam = Some(steam::Session::connect(id)?);
            self.discovery.attach();
            self.modules
                .insert("steamclient64.dll".to_owned(), 0x6fff_0000_0000);
        }
        Ok(())
    }
    #[cfg(target_os = "android")]
    pub fn steam_ready(&self) -> bool {
        self.steam.as_ref().is_some_and(|s| s.initialized)
    }
    pub fn call(
        &mut self,
        name: &str,
        cpu: &mut Cpu,
        image: &mut Image,
        trace: bool,
        source: &[u8],
    ) -> Result<()> {
        let (dll, function) = byte_import(name).ok_or("malformed import")?;
        let [a, b] = [cpu.gpr[1], cpu.gpr[2]];
        let ret = image.read64(cpu.gpr[4])?;
        if trace {
            eprintln!(
                "call {name} from {ret:#x} {a:#x} {b:#x} {:x} {:x}",
                cpu.gpr[8], cpu.gpr[9]
            )
        }
        let dll = api_set_host(dll);
        #[cfg(target_os = "android")]
        if self.steam.is_some()
            && let Some(status) = self.discovery.call(dll, function, cpu, image, trace)?
        {
            cpu.gpr[0] = status;
            cpu.gpr[4] += 8;
            return Ok(());
        }
        if let Some(value) = byte_classify(dll, function, a, b) {
            cpu.gpr[0] = value;
            cpu.gpr[4] += 8;
            return Ok(());
        }
        let wide = function.ends_with('W');
        let result = match (dll, function) {
            (
                "api-ms-win-crt-string-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "towlower" | "towupper",
            ) => {
                let unit = a as u16;
                if let Some(ch) = char::from_u32(unit as u32) {
                    let candidate = if function == "towlower" {
                        ch.to_lowercase().next()
                    } else {
                        ch.to_uppercase().next()
                    };
                    candidate.filter(|v| v.len_utf16() == 1).unwrap_or(ch) as u64
                } else {
                    unit as u64
                }
            }
            (
                "api-ms-win-crt-string-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "toupper" | "tolower",
            ) => return Err("invalid ctype argument".into()),
            (
                "api-ms-win-crt-filesystem-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "_splitpath" | "_wsplitpath",
            ) => paths::split_legacy(image, cpu, function == "_wsplitpath")?,
            (
                "api-ms-win-crt-filesystem-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "_mkdir" | "_wmkdir" | "_rmdir" | "_wrmdir" | "_unlink" | "_wunlink" | "remove"
                | "_wremove" | "rename" | "_wrename",
            ) => self.crt_file(function, cpu, image, trace, source)?,
            (
                "api-ms-win-crt-filesystem-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "_splitpath_s" | "_wsplitpath_s",
            ) => paths::split_secure(image, cpu, function == "_wsplitpath_s")?,
            (
                "api-ms-win-crt-filesystem-l1-1-0.dll"
                | "api-ms-win-crt-stdio-l1-1-0.dll"
                | "msvcrt.dll"
                | "ucrtbase.dll",
                "_stat64" | "_wstat64" | "_fstat64" | "_stat64i32" | "_wstat64i32" | "_fstat64i32"
                | "_stat32" | "_wstat32" | "_fstat32" | "_stat32i64" | "_wstat32i64"
                | "_fstat32i64" | "_access" | "_waccess" | "_access_s" | "_waccess_s",
            ) => self.stat(function, cpu, image, source)?,
            (
                "api-ms-win-crt-convert-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "mbstowcs_s" | "wcstombs_s",
            ) => secure_convert(image, cpu, function == "mbstowcs_s")?,
            (
                "api-ms-win-crt-convert-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "mbstowcs" | "wcstombs",
            ) => crt_convert(image, a, b, cpu.gpr[8] as usize, function == "mbstowcs")?,
            (
                "api-ms-win-crt-runtime-l1-1-0.dll"
                | "api-ms-win-crt-string-l1-1-0.dll"
                | "msvcrt.dll"
                | "ucrtbase.dll",
                "strerror" | "_wcserror" | "strerror_s" | "_wcserror_s",
            ) => self.stdio(function, cpu, image, trace, source)?,
            ("api-ms-win-crt-runtime-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll", "_errno") => {
                image.teb + 0x6050
            }
            ("api-ms-win-crt-runtime-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll", "_get_errno") => {
                if a == 0 {
                    convert::errno(image, 22)?;
                    22
                } else {
                    let src = image.offset(image.teb + 0x6050, 4)?;
                    let dst = image.writable(a, 4)?;
                    image.mem.copy_within(src..src + 4, dst);
                    0
                }
            }
            ("api-ms-win-crt-runtime-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll", "_set_errno") => {
                convert::errno(image, a as u32)?;
                0
            }
            ("api-ms-win-crt-runtime-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll", "_getpid") => {
                self.process_id() as u64
            }
            (
                "api-ms-win-crt-stdio-l1-1-0.dll"
                | "api-ms-win-crt-filesystem-l1-1-0.dll"
                | "msvcrt.dll"
                | "ucrtbase.dll",
                "fopen_s"
                | "_wfopen_s"
                | "feof"
                | "ferror"
                | "clearerr"
                | "clearerr_s"
                | "ungetc"
                | "fgetpos"
                | "fsetpos"
                | "_tell"
                | "_telli64"
                | "_filelength"
                | "_filelengthi64"
                | "_eof"
                | "_setmode"
                | "_commit"
                | "_chsize"
                | "_chsize_s"
                | "_fclose_nolock"
                | "_fflush_nolock"
                | "_fgetc_nolock"
                | "_getc_nolock"
                | "_fputc_nolock"
                | "_putc_nolock"
                | "_fread_nolock"
                | "_fread_nolock_s"
                | "_fseek_nolock"
                | "_fseeki64_nolock"
                | "_ftell_nolock"
                | "_ftelli64_nolock"
                | "_fwrite_nolock"
                | "_ungetc_nolock"
                | "fread_s"
                | "_read"
                | "_dup"
                | "_open_osfhandle"
                | "_get_osfhandle"
                | "_fdopen"
                | "_wfdopen"
                | "freopen"
                | "_wfreopen"
                | "freopen_s"
                | "_wfreopen_s"
                | "_sopen"
                | "_wsopen"
                | "_sopen_s"
                | "_wsopen_s"
                | "_sopen_dispatch"
                | "_wsopen_dispatch"
                | "_dup2"
                | "_get_stream_buffer_pointers"
                | "__acrt_iob_func"
                | "_write"
                | "_fileno"
                | "_wfopen"
                | "fopen"
                | "fclose"
                | "fflush"
                | "fputs"
                | "fread"
                | "fwrite"
                | "ftell"
                | "_ftelli64"
                | "fseek"
                | "_fseeki64"
                | "_wfsopen"
                | "_fsopen"
                | "_open"
                | "_wopen"
                | "_close"
                | "_lseeki64"
                | "_lseek"
                | "_isatty"
                | "fputc"
                | "putc"
                | "fgets"
                | "getc"
                | "fgetc"
                | "rewind",
            ) => self.stdio(function, cpu, image, trace, source)?,

            #[cfg(any(target_os = "android", black_mac_vulkan))]
            ("d3d11.dll", _) => self.d3d11(function, cpu, image)?,
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            ("d3d12.dll", _) => {
                let code = self.d3d12(function, cpu, image)?;
                if code == 0x8007000e && self.oom_reports12 != 0 {
                    self.oom_reports12 -= 1;
                    self.gpu12.report_oom(function);
                }
                if self.interface_log != 0
                    && matches!(function, "QueryInterface" | "GetDevice")
                    && let Ok(p) = image.offset(cpu.gpr[2], 16)
                {
                    let iid = u128::from_le_bytes(image.mem[p..p + 16].try_into().unwrap());
                    self.interface_log -= 1;
                    eprintln!("compat D3D12 {function} iid_le={iid:032x} status={code:#x}");
                }
                if self.graphics_log != 0
                    && (code as i32) < 0
                    && (function.starts_with("Create") || function == "Map")
                {
                    self.graphics_log -= 1;
                    eprintln!("compat D3D12 {function} status={code:#x}");
                }
                if matches!(function, "#101" | "D3D12CreateDevice")
                    && std::env::var_os("BLACK_LOG").is_some()
                {
                    eprintln!(
                        "compat D3D12CreateDevice level={:#x} status={code:#x}",
                        b as u32
                    );
                }
                if self.graphics_log != 0
                    && (function == "QueryInterface"
                        || (function == "CheckFeatureSupport" && !matches!(b as u32, 3..=5)))
                {
                    self.graphics_log -= 1;
                    if function == "QueryInterface" && b != 0 {
                        let p = image.offset(b, 16)?;
                        let id = u128::from_le_bytes(image.mem[p..p + 16].try_into().unwrap());
                        eprintln!("compat D3D12 {function} iid={id:032x} status={code:#x}");
                    } else {
                        eprintln!(
                            "compat D3D12 {function} feature={} size={} status={code:#x}",
                            b as u32, cpu.gpr[9] as u32
                        );
                    }
                }
                code
            }
            ("dinput8.dll", _) => self.dinput_call(function, cpu, image),
            ("quartz.dll", _) => self.dshow_call(function, cpu, image),
            ("d3d9.dll", _) => self.d3d9_call(function, cpu, image),
            ("opengl32.dll", _) => self.wgl_call(function, cpu, image),
            (
                "gdi32.dll",
                "ChoosePixelFormat"
                | "SetPixelFormat"
                | "GetPixelFormat"
                | "DescribePixelFormat"
                | "SwapBuffers",
            ) => self.wgl_call(function, cpu, image),
            ("xaudio2_8.dll" | "xaudio2_9.dll", _) => self.xaudio_call(dll, function, cpu, image),
            ("vulkan-1.dll", _) => self.vkguest_call(function, cpu, image),
            ("ddraw.dll", _) => self.ddraw_call(function, cpu, image),
            ("dsound.dll", _) => self.dsound_call(function, cpu, image),
            ("mfplat.dll" | "mf.dll" | "mfreadwrite.dll", _) => {
                self.mf_call(dll, function, cpu, image)
            }
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            ("dxgi.dll", _) => {
                let status = self.dxgi_call(function, cpu, image)?;
                if self.graphics_log != 0 && !matches!(function, "AddRef" | "Release") {
                    self.graphics_log -= 1;
                    eprintln!("compat DXGI {function} status={status:#x}");
                }
                status
            }
            #[cfg(target_os = "android")]
            ("steam_api64.dll", "SteamAPI_RestartAppIfNecessary")
                if std::env::var_os("BLACK_STEAM_ROOT").is_some() =>
            {
                let id = a as u32;
                if self.steam.as_ref().is_none_or(|session| session.app != id) {
                    return Err(format!("Steam restart required for {id}"));
                }
                0
            }
            #[cfg(target_os = "android")]
            ("steam_api64.dll", "SteamInternal_SteamAPI_Init") => {
                let status = steam_init::init(self.steam.as_mut(), image, a, b)?;
                if self.guest_debug {
                    eprintln!("compat SteamInternal_SteamAPI_Init status={status}");
                }
                status
            }
            #[cfg(target_os = "android")]
            ("steam_api64.dll", "SteamAPI_Init") if self.steam.is_some() => {
                self.steam.as_mut().unwrap().init()?;
                1
            }
            #[cfg(target_os = "android")]
            ("steam_api64.dll", "SteamAPI_GetHSteamUser") if self.steam_ready() => {
                self.steam.as_ref().unwrap().user as u32 as u64
            }
            #[cfg(target_os = "android")]
            ("steam_api64.dll", "SteamAPI_GetHSteamPipe") if self.steam_ready() => {
                self.steam.as_ref().unwrap().pipe as u32 as u64
            }
            #[cfg(target_os = "android")]
            ("steam_api64.dll", "SteamAPI_ManualDispatch_Init") if self.steam_ready() => {
                self.steam.as_mut().unwrap().init_manual();
                0
            }
            #[cfg(target_os = "android")]
            ("steam_api64.dll", op)
                if op.starts_with("SteamAPI_ManualDispatch_") && self.steam_ready() =>
            {
                self.steam_manual_call(image, cpu, op)?
            }
            #[cfg(target_os = "android")]
            ("steam_api64.dll", "SteamInternal_FindOrCreateUserInterface")
                if self.steam_ready() =>
            {
                let requested = string(image, b, false)?;
                self.steam_interface(image, a as i32, &requested)?
            }
            #[cfg(target_os = "android")]
            ("steam_api64.dll", op)
                if self.steam_ready()
                    && let Some(export) = steam_flat::lookup(op) =>
            {
                use steam_flat::Export::*;
                match export {
                    Interface(name) => {
                        let user = self.steam.as_ref().unwrap().user;
                        self.steam_interface(image, user, name)?
                    }
                    Apps(method) => self.apps_call(image, a, cpu, method, true)?,
                    User(method) => self.user_call(image, a, b, method, true)?,
                    Utils(method) => self.utils_call(a, method)?,
                    Friends(method) => self.friends_call(image, a, method)?,
                }
            }
            #[cfg(target_os = "android")]
            ("steam_api64.dll" | "steamclient64.dll", f)
                if f.starts_with("ISteamApps008.") && self.steam_ready() =>
            {
                self.apps_call(image, a, cpu, f, false)?
            }
            #[cfg(target_os = "android")]
            ("steam_api64.dll" | "steamclient64.dll", f)
                if f.starts_with("ISteamUser023.") && self.steam_ready() =>
            {
                self.user_call(image, a, b, f, false)?
            }
            #[cfg(target_os = "android")]
            ("steam_api64.dll" | "steamclient64.dll", f)
                if f.starts_with("ISteamUtils010.") && self.steam_ready() =>
            {
                self.utils_call(a, f)?
            }
            #[cfg(target_os = "android")]
            ("steam_api64.dll" | "steamclient64.dll", f)
                if f.starts_with("ISteamFriends017.") && self.steam_ready() =>
            {
                self.friends_call(image, a, f)?
            }
            #[cfg(target_os = "android")]
            ("steam_api64.dll" | "steamclient64.dll", f)
                if f.starts_with("Valve.") && self.steam.is_some() =>
            {
                self.extra_steam_call(image, cpu, f)?
            }
            #[cfg(target_os = "android")]
            ("steamclient64.dll", f) if self.steam.is_some() => {
                self.valve_client_call(image, cpu, f)?
            }
            #[cfg(target_os = "android")]
            ("steam_api64.dll", "SteamAPI_IsSteamRunning") if self.steam.is_some() => 1,
            #[cfg(target_os = "android")]
            ("steam_api64.dll", "SteamAPI_Shutdown") if self.steam.is_some() => {
                self.steam_shutdown();
                0
            }
            (
                "api-ms-win-crt-environment-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "getenv" | "_wgetenv",
            ) => self.crt_variable(image, a, function == "_wgetenv")?,
            (
                "kernel32.dll" | "kernelbase.dll" | "ntdll.dll",
                "RtlAddFunctionTable"
                | "RtlDeleteFunctionTable"
                | "RtlAddGrowableFunctionTable"
                | "RtlGrowFunctionTable"
                | "RtlDeleteGrowableFunctionTable"
                | "RtlLookupFunctionEntry",
            ) => self.function_table(function, cpu, image)?,
            ("kernel32.dll" | "kernelbase.dll" | "ntdll.dll", "RtlCaptureContext") => {
                self.capture_context(cpu, image, ret)?
            }
            ("kernel32.dll" | "kernelbase.dll" | "ntdll.dll", "RtlVirtualUnwind") => {
                self.virtual_unwind(cpu, image)?
            }
            ("kernel32.dll" | "kernelbase.dll" | "ntdll.dll", "RtlCaptureStackBackTrace") => {
                self.capture_stack(cpu, image, ret)
            }
            ("kernel32.dll" | "kernelbase.dll" | "ntdll.dll", "RtlPcToFileHeader") => {
                let base = if a.wrapping_sub(image.base) < image.gs - image.base {
                    image.base
                } else if let Some(lib) = self.libraries.at(a) {
                    lib.module.base
                } else {
                    self.functions
                        .get(&a)
                        .or_else(|| image.imports.get(&a))
                        .and_then(|entry| entry.split_once('!'))
                        .and_then(|(dll, _)| self.module(dll))
                        .unwrap_or(0)
                };
                image.put64(b, base)?;
                base
            }
            ("ole32.dll" | "combase.dll", "CoIncrementMTAUsage") => {
                if a == 0 {
                    0x80070057
                } else if self.mta_cookies.len() >= 65536 {
                    0x8007000e
                } else {
                    let cookie = self.next_mta_cookie;
                    image.put64(a, cookie)?;
                    self.next_mta_cookie += 8;
                    self.mta_cookies.insert(cookie);
                    0
                }
            }
            ("ole32.dll" | "combase.dll", "CoDecrementMTAUsage") => {
                if self.mta_cookies.remove(&a) {
                    0
                } else {
                    0x80070057
                }
            }
            ("ole32.dll" | "combase.dll", "CoGetApartmentType") => {
                if a == 0 || b == 0 {
                    0x80070057
                } else if let Some(kind) = self.apartment_kind() {
                    let apt: u32 = if kind == 0 {
                        1
                    } else if image.tid == 1 {
                        3
                    } else {
                        0
                    };
                    let p = image.writable(a, 4)?;
                    let q = image.writable(b, 4)?;
                    image.mem[p..p + 4].copy_from_slice(&apt.to_le_bytes());
                    image.mem[q..q + 4]
                        .copy_from_slice(&u32::from(self.apartment.is_none()).to_le_bytes());
                    0
                } else {
                    0x800401f0
                }
            }
            ("ole32.dll", "CoInitialize" | "CoInitializeEx")
            | ("kernelbase.dll" | "combase.dll", "RoInitialize") => {
                let kind = if function == "RoInitialize" {
                    match a as u32 {
                        0 => 2,
                        1 => 0,
                        _ => return Err("invalid RO_INIT_TYPE".into()),
                    }
                } else if function == "CoInitialize" {
                    2
                } else {
                    b as u32 & 2
                };
                match &mut self.apartment {
                    Some((active, _)) if *active != kind => 0x80010106,
                    Some((_, count)) => {
                        *count += 1;
                        1
                    }
                    None => {
                        self.apartment = Some((kind, 1));
                        0
                    }
                }
            }
            ("ole32.dll", "CoUninitialize")
            | ("kernelbase.dll" | "combase.dll", "RoUninitialize") => {
                self.apartment = match self.apartment {
                    Some((mode, n)) if n > 1 => Some((mode, n - 1)),
                    _ => None,
                };
                0
            }
            ("kernel32.dll" | "kernelbase.dll" | "combase.dll", f)
                if f.starts_with("Windows")
                    || matches!(
                        f,
                        "RoActivateInstance"
                            | "RoGetActivationFactory"
                            | "RoGetAgileReference"
                            | "RoGetApartmentIdentifier"
                    ) =>
            {
                self.winrt_call(image, f, [a, b, cpu.gpr[8], cpu.gpr[9]], trace)?
            }
            ("kernel32.dll" | "kernelbase.dll", f) if f.starts_with("AppPolicyGet") => {
                self.app_policy(image, f, a, b)?
            }
            (
                "kernel32.dll" | "kernelbase.dll",
                "GetCurrentPackageId" | "GetCurrentPackageFamilyName" | "GetCurrentPackageFullName",
            ) => 15700,
            ("psapi.dll" | "kernelbase.dll", "GetMappedFileNameA" | "GetMappedFileNameW")
            | (
                "kernel32.dll" | "kernelbase.dll",
                "K32GetMappedFileNameA" | "K32GetMappedFileNameW",
            ) => self.mapped_file_name(image, cpu, wide)?,
            (
                "kernel32.dll" | "kernelbase.dll",
                "K32EnumProcessModules"
                | "K32EnumProcessModulesEx"
                | "K32GetModuleInformation"
                | "K32GetModuleBaseNameA"
                | "K32GetModuleBaseNameW"
                | "K32GetModuleFileNameExA"
                | "K32GetModuleFileNameExW",
            )
            | (
                "psapi.dll",
                "EnumProcessModules"
                | "EnumProcessModulesEx"
                | "GetModuleInformation"
                | "GetModuleBaseNameA"
                | "GetModuleBaseNameW"
                | "GetModuleFileNameExA"
                | "GetModuleFileNameExW",
            ) => {
                self.process_modules(function.strip_prefix("K32").unwrap_or(function), cpu, image)?
            }
            ("ntdll.dll" | "kernelbase.dll", "ApiSetQueryApiSetPresenceEx") => {
                self.api_set_presence(image, a, b, cpu.gpr[8])?
            }
            (
                "advapi32.dll" | "kernelbase.dll",
                "RegEnumKeyExA" | "RegEnumKeyExW" | "RegQueryInfoKeyA" | "RegQueryInfoKeyW",
            )
            | ("advapi32.dll", "RegEnumKeyA" | "RegEnumKeyW") => {
                self.registry.call(image, cpu, function)?
            }
            (
                "user32.dll" | "kernelbase.dll",
                "CharNextA" | "CharNextExA" | "CharNextW" | "CharPrevA" | "CharPrevExA"
                | "CharPrevW",
            )
            | ("shlwapi.dll", "CharNextWrapW" | "CharPrevWrapW") => {
                char_step::step(image, cpu, function)?
            }
            ("kernel32.dll" | "kernelbase.dll", f) => match f {
                "AllocConsole"
                | "FreeConsole"
                | "AttachConsole"
                | "GetConsoleTitleA"
                | "GetConsoleTitleW"
                | "SetConsoleTitleA"
                | "SetConsoleTitleW"
                | "GetConsoleOriginalTitleA"
                | "GetConsoleOriginalTitleW"
                | "GetConsoleScreenBufferInfo"
                | "SetConsoleScreenBufferSize"
                | "SetConsoleCursorPosition"
                | "GetConsoleMode"
                | "SetConsoleMode"
                | "SetConsoleTextAttribute"
                | "WriteConsoleA"
                | "WriteConsoleW"
                | "ReadConsoleOutputAttribute"
                | "ReadConsoleOutputCharacterW"
                | "ReadConsoleOutputCharacterA"
                | "ReadConsoleW"
                | "ReadConsoleA"
                | "GetConsoleOutputCP"
                | "GetConsoleCP"
                | "GetNumberOfConsoleInputEvents"
                | "GetConsoleWindow"
                | "SetConsoleCtrlHandler" => self.console_api(function, cpu, image)?,
                "CloseHandle" | "GetFileType" | "ReadFile" | "WriteFile"
                    if self.console.owns(a) =>
                {
                    self.console_api(function, cpu, image)?
                }
                // Win32 retains the DOS handle-count API without enforcing a per-process limit.
                "SetHandleCount" => u64::from(a as u32),
                "SetStdHandle" | "GetStdHandle" if (-12..=-10).contains(&(a as i32)) => {
                    let index = (-10 - a as i32) as usize;
                    let slot = &mut self.standard_handles[index];
                    if function == "SetStdHandle" {
                        image.put64(image.process_params() + 0x20 + index as u64 * 8, b)?;
                        *slot = b;
                        1
                    } else {
                        *slot
                    }
                }
                "GetStdHandle" | "SetStdHandle" => {
                    set_error(image, 6)?;
                    u64::from(function == "GetStdHandle").wrapping_neg()
                }
                "GetModuleHandleExA" | "GetModuleHandleExW" if a & 4 != 0 => {
                    let addr = if b.wrapping_sub(image.base) < image.gs - image.base {
                        Some(image.base)
                    } else if let Some(library) = self.libraries.at(b) {
                        Some(library.module.base)
                    } else {
                        self.functions
                            .get(&b)
                            .or_else(|| image.imports.get(&b))
                            .and_then(|sym| sym.split_once('!'))
                            .and_then(|(dll, _)| self.module(dll))
                    };
                    if let Some(handle) = addr {
                        self.libraries.retain(handle, a as u32);
                        image.put64(cpu.gpr[8], handle)?;
                        1
                    } else {
                        set_error(image, 126)?;
                        0
                    }
                }
                "GetModuleHandleExA" | "GetModuleHandleExW" => {
                    let handle = if b == 0 {
                        Some(image.base)
                    } else {
                        self.module_by_name(image, &string(image, b, wide)?)
                    };
                    if let Some(h) = handle {
                        self.libraries.retain(h, a as u32);
                        image.put64(cpu.gpr[8], h)?;
                        1
                    } else {
                        set_error(image, 126)?;
                        0
                    }
                }
                "FindResourceA" | "FindResourceW" | "FindResourceExA" | "FindResourceExW"
                | "LoadResource" | "SizeofResource" => self.resource_call(image, cpu, f)?,
                "LockResource" => a,
                "FreeResource" => 0,
                "GetModuleHandleW" | "GetModuleHandleA" if a == 0 => image.base,
                "GetModuleHandleW" | "GetModuleHandleA" | "LoadLibraryW" | "LoadLibraryA"
                | "LoadLibraryExW" | "LoadLibraryExA" => {
                    let m = string(image, a, wide)?;
                    if trace {
                        eprintln!(
                            "module {m:?} handle={:#x}",
                            self.module_by_name(image, &m).unwrap_or(0)
                        )
                    }
                    if f.starts_with("LoadLibrary") {
                        let flags = if f.starts_with("LoadLibraryEx") {
                            cpu.gpr[8] as u32
                        } else {
                            0
                        };
                        let module = self.load_library(image, &m, flags, trace)?;
                        if module == 0
                            && (self.guest_debug || std::env::var_os("BLACK_PROFILE").is_some())
                        {
                            let leaf = m.rsplit(['\\', '/']).next().unwrap_or("");
                            if leaf.len() <= 96
                                && leaf
                                    .bytes()
                                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                            {
                                eprintln!("compat missing DLL {leaf} flags={flags:#x}");
                            }
                        }
                        module
                    } else if let Some(handle) = self.module_by_name(image, &m) {
                        handle
                    } else {
                        set_error(image, 126)?;
                        0
                    }
                }
                "FreeLibrary" => self.free_library(image, a)?,
                "DisableThreadLibraryCalls" => self.libraries.disable_threads(image, a)?,
                "VirtualFree"
                    if self.libraries.at(a).is_some()
                        || self.libraries.projected(a, b)
                        || self.maps.overlaps(a, b) =>
                {
                    set_error(image, 487)?;
                    0
                }
                "GetProcAddress" => {
                    let sym = if b <= 65535 {
                        format!("#{b}")
                    } else {
                        string(image, b, false)?
                    };
                    if trace {
                        eprintln!("lookup {sym:?} module={a:#x}")
                    }
                    if a == 0 || a == image.base {
                        let export = image.export_target(&sym)?;
                        self.pe_proc_address(image, image.base, export, trace)?
                    } else {
                        if let Some(library) = self.libraries.by_base(a) {
                            let export = library.module.export(image, &sym)?;
                            self.pe_proc_address(image, a, export, trace)?
                        } else if self.modules.get("steam_api64.dll") == Some(&a)
                            && !dll::steam_export(&sym)
                        {
                            if self.missing_steam > 0
                                && sym.len() <= 112
                                && sym.starts_with("Steam")
                                && sym.bytes().all(|v| v.is_ascii_alphanumeric() || v == b'_')
                            {
                                self.missing_steam -= 1;
                                eprintln!("compat missing Steam export {sym}");
                            }
                            set_error(image, 127)?;
                            0
                        } else {
                            let addr = self.resolve(image, a, sym)?;
                            if addr == 0 {
                                set_error(image, 127)?;
                            }
                            addr
                        }
                    }
                }
                "VirtualQuery" => self.query(image, a, b, cpu.gpr[8])?,
                "VirtualQueryEx" if a == u64::MAX => {
                    self.query(image, b, cpu.gpr[8], cpu.gpr[9])?
                }
                "IsBadReadPtr" => u64::from(
                    b != 0 && image.offset(a, b as usize).is_err() && !self.maps.contains(a, b),
                ),
                "VirtualFree" => self.virtual_free(image, a, b, cpu.gpr[8] as u32)?,
                "VirtualProtect" => {
                    let result = self.protect(image, a, b, cpu.gpr[8] & 0xffff_ffff, cpu.gpr[9])?;
                    if result != 0
                        && (a.wrapping_sub(image.base) < image.main_len as u64
                            || image.can_alias_code())
                    {
                        cpu.watch_end = image.main_code_end();
                    }
                    result
                }
                "VirtualAlloc" => {
                    let kind = cpu.gpr[8] as u32;
                    let protect = cpu.gpr[9] as u32;
                    let ptr = self.virtual_alloc(image, a, b, kind, protect)?;
                    #[cfg(any(target_os = "android", black_mac_vulkan))]
                    if ptr == 0 && self.graphics_log != 0 {
                        self.graphics_log -= 1;
                        eprintln!(
                            "compat VirtualAlloc failed hint={a:#x} size={b:#x} kind={kind:#x} protect={protect:#x}"
                        );
                    }
                    ptr
                }
                "IsDebuggerPresent" => image.mem[image.offset(image.gs + 0x2002, 1)?] as u64,
                "WakeByAddressSingle" | "WakeByAddressAll" => {
                    image.offset(a, 1)?;
                    0
                }
                "WakeConditionVariable" | "WakeAllConditionVariable" => {
                    image.offset(a, 8)?;
                    0
                }
                "QueryDepthSList" => image.read64(a)? & 0xffff,
                "InterlockedFlushSList"
                | "InterlockedPopEntrySList"
                | "InterlockedPushEntrySList" => {
                    image.writable(a, 16)?;
                    if a & 15 != 0 {
                        return Err("unaligned SList header".into());
                    }
                    let header = image.read64(a)?;
                    let depth = header as u16;
                    let tail = image.read64(a + 8)?;
                    let head = tail & !15;
                    if f == "InterlockedPushEntrySList" || head != 0 {
                        let (next, n) = match f {
                            "InterlockedPushEntrySList" => {
                                if b & 15 != 0 {
                                    return Err("unaligned SList entry".into());
                                }
                                image.put64(b, head)?;
                                (b, depth.wrapping_add(1))
                            }
                            "InterlockedPopEntrySList" => {
                                (image.read64(head)?, depth.wrapping_sub(1))
                            }
                            _ => (0, 0),
                        };
                        image.put64(a, (header & !65535).wrapping_add(65536) | n as u64)?;
                        image.put64(a + 8, next | (tail & 15))?;
                    }
                    head
                }
                "InitializeSListHead" => {
                    let p = image.writable(a, 16)?;
                    image.mem[p..p + 16].fill(0);
                    0
                }
                "InitializeCriticalSectionEx"
                | "InitializeCriticalSectionAndSpinCount"
                | "InitializeCriticalSection" => {
                    let p = image.writable(a, 40)?;
                    image.mem[p..p + 40].fill(0);
                    image.mem[p + 8..p + 12].fill(0xff);
                    if function != "InitializeCriticalSection" {
                        image.mem[p + 32..p + 36].copy_from_slice(&(b as u32).to_le_bytes())
                    }
                    self.sections.insert(a, 0);
                    1
                }
                "DeleteCriticalSection" => {
                    self.sections.remove(&a).ok_or("unknown critical section")?;
                    0
                }
                "TlsAlloc" | "TlsSetValue" | "TlsGetValue" | "TlsGetValue2" | "TlsFree" => {
                    self.tls_call(f, image, a as u32, b)?
                }
                "FlsAlloc" => {
                    let id = (1..1088)
                        .find(|key| !self.fibers.contains_key(key))
                        .ok_or("out of thread slots")?;
                    self.fibers.insert(id, BTreeMap::new());
                    id as u64
                }
                "FlsSetValue" => {
                    self.fibers
                        .get_mut(&(a as u32))
                        .ok_or("unknown thread slot")?
                        .insert(image.tid, b);
                    1
                }
                "FlsGetValue" | "FlsGetValue2" => {
                    if function != "FlsGetValue2" {
                        set_error(image, 0)?
                    }
                    self.fibers
                        .get(&(a as u32))
                        .ok_or("unknown thread slot")?
                        .get(&image.tid)
                        .copied()
                        .unwrap_or(0)
                }
                "FlsFree" => u64::from(self.fibers.remove(&(a as u32)).is_some()),
                "EncodePointer" => {
                    (a ^ self.pointer_key).rotate_right((self.pointer_key & 63) as u32)
                }
                "DecodePointer" => a.rotate_left((self.pointer_key & 63) as u32) ^ self.pointer_key,
                "GetProcessHeap" => image.process_heap(),
                "HeapSetInformation" | "HeapQueryInformation" => {
                    self.heap_information(function, cpu, image)?
                }
                "HeapCreate" | "HeapDestroy" | "HeapAlloc" | "HeapReAlloc" | "HeapSize"
                | "HeapFree" | "HeapValidate" => self.private_heap(function, cpu, image)?,
                "GetStartupInfoW" | "GetStartupInfoA" => {
                    let p = image.writable(a, 104)?;
                    image.mem[p..p + 104].fill(0);
                    image.mem[p] = 104;
                    0
                }
                "GetCommandLineA" | "GetCommandLineW" => self.command_api(function, cpu, image)?,
                "ExpandEnvironmentStringsA" | "ExpandEnvironmentStringsW" => {
                    self.expand_variables(image, a, b, cpu.gpr[8] as u32 as usize, wide)?
                }
                "GetEnvironmentVariableA" | "GetEnvironmentVariableW" => {
                    self.get_variable(image, a, b, cpu.gpr[8] as usize & 0xffffffff, wide)?
                }
                "SetEnvironmentVariableA" | "SetEnvironmentVariableW" => {
                    self.set_variable(image, a, b, wide)?
                }
                "GetEnvironmentStringsW" | "GetEnvironmentStrings" | "GetEnvironmentStringsA" => {
                    self.environment_block(image, wide)?
                }
                "FreeEnvironmentStringsW" | "FreeEnvironmentStringsA" => {
                    u64::from(self.free(a).is_some())
                }
                "AreFileApisANSI" => 1,
                "GlobalMemoryStatusEx" => self.memory_status(image, a)?,
                "GetPhysicallyInstalledSystemMemory" => memory::counters::installed(image, a)?,
                "GetProcessId" | "GetExitCodeProcess" | "GetProcessIdOfThread" => {
                    self.process_query(image, function, a, b)?
                }
                "K32GetProcessMemoryInfo" => {
                    self.process_memory_info(image, a, b, cpu.gpr[8] as u32)?
                }
                "SetThreadExecutionState" => self.thread_execution_state(image, a as u32)?,
                "GetSystemPowerStatus" => power::status(image, a)?,
                "GetNumaHighestNodeNumber" => processor::highest_node(image, a)?,
                "GetNumaNodeProcessorMask" | "GetNumaNodeProcessorMaskEx" => {
                    processor::node_mask(image, a, b, function.ends_with("Ex"))?
                }
                "GetNumaProcessorNode" | "GetNumaProcessorNodeEx" => {
                    processor::processor_node(image, a, b, function.ends_with("Ex"))?
                }
                "GetLogicalProcessorInformationEx" => {
                    processor::query(image, a as u32, b, cpu.gpr[8], true)?
                }
                "GetLogicalProcessorInformation" => processor::query(image, 0xffff, a, b, false)?,
                "IsProcessorFeaturePresent" => match a as u32 {
                    6 | 10 | 14 => 1,
                    17 | 39 => u64::from(
                        std::env::var_os("BLACK_EXPERIMENTAL_AVX").is_some_and(|v| v == "1"),
                    ),
                    _ => 0,
                },
                "SetThreadAffinityMask" => {
                    let mask = self.sync.set_thread_affinity(image, a, b)?;
                    cpu.processor = u64::from(self.sync.current_processor(image.tid));
                    mask
                }
                "GetCurrentProcessorNumber" => self.sync.current_processor(image.tid) as u64,
                "GetCurrentProcessorNumberEx" => {
                    let p = image.writable(a, 4)?;
                    let number = self.sync.current_processor(image.tid) as u8;
                    image.mem[p..p + 4].copy_from_slice(&[0, 0, number, 0]);
                    0
                }
                "GetActiveProcessorCount" | "GetMaximumProcessorCount"
                    if matches!(a as u16, 0 | 65535) =>
                {
                    logical_processors() as u64
                }
                "GetActiveProcessorCount" | "GetMaximumProcessorCount" => {
                    set_error(image, 87)?;
                    0
                }
                "GetProcessAffinityMask" => {
                    if !matches!(a, u64::MAX | 0xffff_ffff) {
                        set_error(image, 6)?;
                        0
                    } else if b == 0 || cpu.gpr[8] == 0 {
                        set_error(image, 87)?;
                        0
                    } else {
                        image.put64(b, processor::mask())?;
                        image.put64(cpu.gpr[8], processor::mask())?;
                        1
                    }
                }
                "GetActiveProcessorGroupCount" | "GetMaximumProcessorGroupCount" => 1,
                "GetVersionExW" | "GetVersionExA" => {
                    if version_info(image, a, wide)? {
                        1
                    } else {
                        set_error(image, 87)?;
                        0
                    }
                }
                "GlobalAlloc" | "GlobalReAlloc" | "GlobalFree" | "GlobalLock" | "GlobalUnlock"
                | "GlobalFlags" | "GlobalHandle" | "GlobalSize" | "LocalAlloc" | "LocalReAlloc"
                | "LocalFree" | "LocalLock" | "LocalUnlock" | "LocalFlags" | "LocalHandle"
                | "LocalSize" => self.global_memory(function, cpu, image)?,
                "FormatMessageA" | "FormatMessageW" if a & 0x1000 != 0 && a & 0x400 == 0 => {
                    let code = cpu.gpr[8] as u32;
                    let msg = match code {
                        0 => "The operation completed successfully.\r\n",
                        2 => "The system cannot find the file specified.\r\n",
                        3 => "The system cannot find the path specified.\r\n",
                        5 => "Access is denied.\r\n",
                        6 => "The handle is invalid.\r\n",
                        8 => {
                            "Not enough memory resources are available to process this command.\r\n"
                        }
                        50 => "The request is not supported.\r\n",
                        87 => "The parameter is incorrect.\r\n",
                        122 => "The data area passed to a system call is too small.\r\n",
                        123 => {
                            "The filename, directory name, or volume label syntax is incorrect.\r\n"
                        }
                        126 => "The specified module could not be found.\r\n",
                        127 => "The specified procedure could not be found.\r\n",
                        183 => "Cannot create a file when that file already exists.\r\n",
                        203 => {
                            "The system could not find the environment option that was entered.\r\n"
                        }
                        258 => "The wait operation timed out.\r\n",
                        487 => "Attempt to access invalid address.\r\n",
                        _ => "",
                    };
                    let msg = if a & 255 == 255 { msg.trim_end() } else { msg };
                    let out = image.read64(cpu.gpr[4] + 40)?;
                    let cap = image.read64(cpu.gpr[4] + 48)? as u32 as usize;
                    let allocate = a & 0x100 != 0;
                    if msg.is_empty() {
                        set_error(image, 317)?;
                        0
                    } else if out == 0 || (allocate && cap > 65535) {
                        set_error(image, 87)?;
                        0
                    } else if !allocate && cap <= msg.len() {
                        set_error(image, 122)?;
                        0
                    } else {
                        let width = if wide { 2 } else { 1 };
                        let dst = if allocate {
                            let buffer =
                                self.alloc(image, (cap.max(msg.len() + 1) * width) as u64)?;
                            image.put64(out, buffer)?;
                            buffer
                        } else {
                            out
                        };
                        let bytes = (msg.len() + 1) * width;
                        let p = image.writable(dst, bytes)?;
                        let target = &mut image.mem[p..p + bytes];
                        if wide {
                            for (word, ch) in target
                                .as_chunks_mut::<2>()
                                .0
                                .iter_mut()
                                .zip(msg.bytes().chain([0]))
                            {
                                *word = [ch, 0];
                            }
                        } else {
                            target[..msg.len()].copy_from_slice(msg.as_bytes());
                            target[msg.len()] = 0;
                        }
                        msg.len() as u64
                    }
                }
                "GetProductInfo" => {
                    let out = image.read64(cpu.gpr[4] + 40)?;
                    if out == 0 || (a as u32) < 6 {
                        set_error(image, 87)?;
                        0
                    } else {
                        let p = image.writable(out, 4)?;
                        image.mem[p..p + 4].copy_from_slice(&0x30u32.to_le_bytes());
                        1
                    }
                }
                "VerSetConditionMask" => {
                    let bit = (b as u32 & 255).trailing_zeros();
                    if bit > 7 {
                        a
                    } else {
                        a | ((cpu.gpr[8] & 7) << (bit * 3))
                    }
                }
                "VerifyVersionInfoW" | "VerifyVersionInfoA" => {
                    match verify_version(image, a, b as u32, cpu.gpr[8], wide)? {
                        0 => 1,
                        status => {
                            set_error(image, if status == 0xc0000059 { 1150 } else { 87 })?;
                            0
                        }
                    }
                }
                "GetVersion" => 10 | (19045 << 16),
                "GetSystemFirmwareTable" => {
                    set_error(image, 50)?;
                    0
                }
                "GetSystemInfo" | "GetNativeSystemInfo" => {
                    let p = image.writable(a, 48)?;
                    image.mem[p..p + 48].fill(0);
                    image.put64(a, 9 | (4096 << 32))?;
                    image.put64(a + 8, 65536)?;
                    image.put64(a + 16, 0x7ffffffeffff)?;
                    image.put64(a + 24, processor::mask())?;
                    image.put64(a + 32, logical_processors() as u64 | (8664u64 << 32))?;
                    image.put64(a + 40, 65536 | (6u64 << 32))?;
                    0
                }
                "CompareStringA"
                | "CompareStringEx"
                | "CompareStringOrdinal"
                | "CompareStringW" => compare::call(function, cpu, image)?,
                "LCMapStringEx" | "LCMapStringW"
                    if matches!(b as u32 & !0x01000000, 0x100 | 0x200) =>
                {
                    let n = if (cpu.gpr[9] as i32) < 0 {
                        string(image, cpu.gpr[8], true)?.encode_utf16().count() + 1
                    } else {
                        cpu.gpr[9] as u32 as usize
                    };
                    if n > 65536 {
                        return Err("case mapping length".into());
                    }
                    let src = image.offset(cpu.gpr[8], 2 * n)?;
                    let dst = image.read64(cpu.gpr[4] + 40)?;
                    let cap = image.read64(cpu.gpr[4] + 48)? as u32 as usize;
                    if cap > 0 {
                        if n > cap {
                            return Err("case mapping buffer".into());
                        }
                        let dst = image.writable(dst, 2 * n)?;
                        for j in (0..2 * n).step_by(2) {
                            let value =
                                u16::from_le_bytes([image.mem[src + j], image.mem[src + j + 1]]);
                            let ch =
                                char::from_u32(value as u32).ok_or("case mapping surrogate")?;
                            let result = if b & 0x100 != 0 {
                                ch.to_lowercase().next()
                            } else {
                                ch.to_uppercase().next()
                            }
                            .unwrap_or(ch);
                            image.mem[dst + j..dst + j + 2]
                                .copy_from_slice(&(result as u16).to_le_bytes())
                        }
                    }
                    n as u64
                }
                "GetStringTypeW" if a == 1 => {
                    let n = if cpu.gpr[8] as i32 == -1 {
                        string(image, b, true)?.encode_utf16().count() + 1
                    } else {
                        cpu.gpr[8] as u32 as usize
                    };
                    if n > 65536 {
                        return Err("character classification budget".into());
                    }
                    let src = image.offset(b, 2 * n)?;
                    let dst = image.writable(cpu.gpr[9], 2 * n)?;
                    for j in (0..2 * n).step_by(2) {
                        let value =
                            u16::from_le_bytes([image.mem[src + j], image.mem[src + j + 1]]);
                        let ch =
                            char::from_u32(value as u32).unwrap_or(char::REPLACEMENT_CHARACTER);
                        let mut flags = 0x200u16;
                        for (bit, present) in [
                            (1, ch.is_uppercase()),
                            (2, ch.is_lowercase()),
                            (4, ch.is_ascii_digit()),
                            (8, ch.is_whitespace()),
                            (16, ch.is_ascii_punctuation()),
                            (32, ch.is_control()),
                            (64, matches!(ch, ' ' | '\t')),
                            (128, ch.is_ascii_hexdigit()),
                            (256, ch.is_alphabetic()),
                        ] {
                            if present {
                                flags |= bit
                            }
                        }
                        image.mem[dst + j..dst + j + 2].copy_from_slice(&flags.to_le_bytes());
                    }
                    1
                }
                "MultiByteToWideChar" | "WideCharToMultiByte" => {
                    convert(image, cpu, function == "MultiByteToWideChar")?
                }
                "IsValidCodePage" => u64::from(matches!(a as u32, 437 | 1252 | 65001)),
                "GetCPInfo" if matches!(a as u32, 0 | 437 | 1252 | 65001) => {
                    let p = image.writable(b, 20)?;
                    image.mem[p..p + 20].fill(0);
                    image.mem[p] = if a as u32 == 65001 { 4 } else { 1 };
                    image.mem[p + 4] = b'?';
                    1
                }
                "IsDBCSLeadByte" => u64::from(char_step::lead(1252, a as u8)),
                "IsDBCSLeadByteEx" => u64::from(char_step::lead(a as u32, b as u8)),
                "GetACP" => 1252,
                "GetOEMCP" => 437,
                "SetThreadErrorMode" => self.thread_error_mode(image, Some(a as u32), b)?,
                "GetThreadErrorMode" => self.thread_error_mode(image, None, 0)?,
                "SetErrorMode" => std::mem::replace(&mut self.error_mode, a as u32) as u64,
                "GetErrorMode" => self.error_mode as u64,
                "AddVectoredExceptionHandler" => {
                    if b == 0 || self.vectored.len() >= 1024 {
                        0
                    } else {
                        self.handler_sequence += 1;
                        let handle = 0x5f000000 + self.handler_sequence;
                        if a as u32 != 0 {
                            self.vectored.insert(0, (handle, b));
                        } else {
                            self.vectored.push((handle, b));
                        }
                        handle
                    }
                }
                "RemoveVectoredExceptionHandler" => {
                    if let Some(pos) = self.vectored.iter().position(|item| item.0 == a) {
                        self.vectored.remove(pos);
                        1
                    } else {
                        0
                    }
                }
                "SetUnhandledExceptionFilter" => std::mem::replace(&mut self.exception_filter, a),
                "CreateDirectoryW" | "CreateDirectoryA" if b == 0 => {
                    self.disk(function, cpu, image, trace, source)?
                }
                "CreatePipe" | "PeekNamedPipe" => self.pipes.call(function, cpu, image)?,
                "SetHandleInformation"
                | "GetHandleInformation"
                | "ReadFile"
                | "WriteFile"
                | "GetFileType"
                | "CloseHandle"
                    if pipe::owns(a) =>
                {
                    self.pipes.call(function, cpu, image)?
                }
                "InitializeProcThreadAttributeList" => {
                    let count = b as u32;
                    let size = 32 + count as u64 * 24;
                    let ptr = cpu.gpr[9];
                    if count > 64 || cpu.gpr[8] as u32 != 0 {
                        set_error(image, 87)?;
                        0
                    } else if a == 0 || image.read64(ptr)? < size {
                        image.put64(ptr, size)?;
                        set_error(image, 122)?;
                        0
                    } else {
                        let p = image.writable(a, size as usize)?;
                        image.mem[p..p + size as usize].fill(0);
                        image.put64(a, count as u64)?;
                        1
                    }
                }
                "UpdateProcThreadAttribute" => {
                    let max = image.read64(a)?;
                    let n = image.read64(a + 8)?;
                    if n >= max || max > 64 || b as u32 != 0 {
                        set_error(image, 87)?;
                        0
                    } else {
                        let size = image.read64(cpu.gpr[4] + 40)?;
                        let item = a + 32 + n * 24;
                        image.put64(item, cpu.gpr[8])?;
                        image.put64(item + 8, cpu.gpr[9])?;
                        image.put64(item + 16, size)?;
                        image.put64(a + 8, n + 1)?;
                        1
                    }
                }
                "DeleteProcThreadAttributeList" => {
                    image.put64(a, 0)?;
                    0
                }
                "CreateNamedPipeA" | "CreateNamedPipeW" => self.pipes.call(function, cpu, image)?,
                "ReadFile"
                | "GetOverlappedResult"
                | "GetOverlappedResultEx"
                | "CancelIo"
                | "CloseHandle"
                    if xinput::hid::is_file(a) =>
                {
                    self.hid_file(function, cpu, image)?
                }
                "CreateFileW" | "CreateFileA"
                    if !self.pipes.is_empty()
                        && string(image, a, wide)?
                            .get(..9)
                            .is_some_and(|s| s.eq_ignore_ascii_case(r"\\.\pipe\")) =>
                {
                    self.pipes.call(function, cpu, image)?
                }
                "CreateProcessA" | "CreateProcessW" => self.create_process(image, cpu, wide)?,
                "CreateIoCompletionPort"
                | "PostQueuedCompletionStatus"
                | "GetQueuedCompletionStatus"
                | "GetQueuedCompletionStatusEx"
                | "SetFileCompletionNotificationModes" => {
                    self.completion_port(function, cpu, image)?
                }
                "GetFileAttributesW"
                | "GetFileAttributesA"
                | "SetFileAttributesW"
                | "SetFileAttributesA"
                | "GetFileAttributesExA"
                | "GetFileAttributesExW"
                | "CreateFileA"
                | "CreateFileW"
                | "DeviceIoControl"
                | "ReadFile"
                | "WriteFile"
                | "FlushFileBuffers"
                | "LockFile"
                | "UnlockFile"
                | "LockFileEx"
                | "UnlockFileEx"
                | "SetEndOfFile"
                | "GetFileSize"
                | "GetFileSizeEx"
                | "GetFileInformationByHandle"
                | "GetFileInformationByHandleEx"
                | "SetFilePointer"
                | "SetFilePointerEx"
                | "GetFileTime"
                | "SetFileTime"
                | "GetTempFileNameA"
                | "GetTempFileNameW"
                | "GetDiskFreeSpaceExA"
                | "GetDiskFreeSpaceExW"
                | "RemoveDirectoryA"
                | "RemoveDirectoryW"
                | "ReplaceFileA"
                | "ReplaceFileW"
                | "GetFileType"
                | "GetOverlappedResult"
                | "GetOverlappedResultEx"
                | "CancelIo"
                | "CancelIoEx" => self.disk(function, cpu, image, trace, source)?,
                "CopyFileA" | "CopyFileW" | "MoveFileA" | "MoveFileW" | "MoveFileExA"
                | "MoveFileExW" | "DeleteFileA" | "DeleteFileW" => {
                    self.disk(function, cpu, image, trace, source)?
                }
                "FindFirstFileA" | "FindFirstFileW" | "FindFirstFileExA" | "FindFirstFileExW"
                | "FindNextFileA" | "FindNextFileW" | "FindClose" => {
                    self.search(function, cpu, image, source)?
                }
                "PathCchAppend"
                | "PathCchRemoveFileSpec"
                | "PathCchCombine"
                | "PathCchAddBackslash"
                | "PathCchRemoveBackslash"
                | "PathCchSkipRoot" => paths::cch::call(image, cpu, f)?,
                "GetDriveTypeA"
                | "GetDriveTypeW"
                | "GetVolumePathNameA"
                | "GetVolumePathNameW"
                | "GetVolumeNameForVolumeMountPointA"
                | "GetVolumeNameForVolumeMountPointW"
                | "GetVolumeInformationA"
                | "GetVolumeInformationW"
                | "GetTempPathA"
                | "GetTempPathW"
                | "GetTempPath2W"
                | "GetTempPath2A"
                | "GetSystemDirectoryA"
                | "GetSystemDirectoryW"
                | "GetWindowsDirectoryA"
                | "GetWindowsDirectoryW"
                | "GetSystemWindowsDirectoryA"
                | "GetSystemWindowsDirectoryW"
                | "GetModuleFileNameA"
                | "GetModuleFileNameW"
                | "GetFullPathNameA"
                | "GetFullPathNameW"
                | "GetLongPathNameA"
                | "GetLongPathNameW"
                | "GetDllDirectoryA"
                | "GetDllDirectoryW"
                | "SetDllDirectoryA"
                | "SetDllDirectoryW"
                | "GetCurrentDirectoryA"
                | "GetCurrentDirectoryW"
                | "SetCurrentDirectoryA"
                | "SetCurrentDirectoryW" => self.path_api(function, cpu, image)?,
                "OutputDebugStringA" | "OutputDebugStringW" => {
                    if (trace || self.guest_debug)
                        && a != 0
                        && let Ok(message) = string(image, a, wide)
                    {
                        eprintln!("guest debug {message:?}")
                    }
                    0
                }
                "CreateFileMappingA" | "CreateFileMappingW" | "OpenFileMappingA"
                | "OpenFileMappingW" | "MapViewOfFile" | "MapViewOfFileEx" | "UnmapViewOfFile"
                | "UnmapViewOfFileEx" | "FlushViewOfFile" => {
                    self.mapping(function, cpu, image, source)?
                }
                "CloseHandle" if a.wrapping_sub(0xfe0000) < 64 => {
                    let mask = 1 << (a - 0xfe0000);
                    if self.process_tokens & mask == 0 {
                        set_error(image, 6)?;
                        0
                    } else {
                        self.process_tokens &= !mask;
                        1
                    }
                }
                "CloseHandle" if self.maps.owns(a) => self.mapping(function, cpu, image, source)?,
                "CreateWaitableTimerA"
                | "CreateWaitableTimerW"
                | "CreateWaitableTimerExA"
                | "CreateWaitableTimerExW"
                | "OpenWaitableTimerA"
                | "OpenWaitableTimerW"
                | "SetWaitableTimer"
                | "SetWaitableTimerEx"
                | "CancelWaitableTimer"
                | "CreateEventW"
                | "CreateEventA"
                | "OpenEventA"
                | "OpenEventW"
                | "CreateEventExW"
                | "CreateEventExA"
                | "CreateSemaphoreA"
                | "CreateSemaphoreW"
                | "CreateSemaphoreExA"
                | "CreateSemaphoreExW"
                | "OpenSemaphoreA"
                | "OpenSemaphoreW"
                | "ReleaseSemaphore"
                | "CreateMutexA"
                | "CreateMutexW"
                | "CreateMutexExA"
                | "CreateMutexExW"
                | "OpenMutexA"
                | "OpenMutexW"
                | "ReleaseMutex"
                | "WaitOnAddress"
                | "EnterCriticalSection"
                | "TryEnterCriticalSection"
                | "LeaveCriticalSection"
                | "AcquireSRWLockShared"
                | "ReleaseSRWLockShared"
                | "AcquireSRWLockExclusive"
                | "ReleaseSRWLockExclusive"
                | "TryAcquireSRWLockShared"
                | "TryAcquireSRWLockExclusive"
                | "SetEvent"
                | "ResetEvent"
                | "WaitForSingleObject"
                | "WaitForMultipleObjects"
                | "Sleep"
                | "SleepConditionVariableCS"
                | "SleepConditionVariableSRW"
                | "SwitchToThread" => self.synchronize(function, cpu, image)?,
                "WaitForSingleObjectEx" | "WaitForMultipleObjectsEx" | "SleepEx" => {
                    self.wait_ex(function, cpu, image)?
                }
                "QueueUserAPC" => self.sync.queue_apc(cpu, image)?,
                "OpenThread"
                | "DuplicateHandle"
                | "GetHandleInformation"
                | "SetHandleInformation" => self.synchronize(function, cpu, image)?,
                "CloseHandle" if self.sync.owns(a) => self.synchronize(function, cpu, image)?,
                "CloseHandle" => self.disk(function, cpu, image, trace, source)?,
                "InitializeConditionVariable" | "InitializeSRWLock" => {
                    image.put64(a, 0)?;
                    0
                }
                "GetGeoInfoA" if a == 244 && b == 4 => match cpu.gpr[9] as u32 {
                    0 => 3,
                    1 | 2 => {
                        set_error(image, 122)?;
                        0
                    }
                    _ => {
                        let p = image.writable(cpu.gpr[8], 3)?;
                        image.mem[p..p + 3].copy_from_slice(b"US\0");
                        3
                    }
                },
                "GetUserDefaultLCID"
                | "GetSystemDefaultLCID"
                | "GetThreadLocale"
                | "GetSystemDefaultLangID"
                | "GetUserDefaultLangID"
                | "GetUserDefaultUILanguage"
                | "GetSystemDefaultUILanguage" => 0x409,
                "IsValidLocale" => nls::valid_id(a as u32) as u64,
                "IsValidLocaleName" => nls::valid_name(image, a) as u64,
                "EnumSystemLocalesA" | "EnumSystemLocalesW" | "EnumSystemLocalesEx" => {
                    nls::enumerate(&mut self.windows, image, cpu, function)?
                }
                "GetNumberFormatA"
                | "GetNumberFormatW"
                | "GetNumberFormatEx"
                | "GetCurrencyFormatA"
                | "GetCurrencyFormatW"
                | "GetCurrencyFormatEx" => nls::number(image, cpu, function)?,
                "GetDateFormatA" | "GetDateFormatW" | "GetDateFormatEx" | "GetTimeFormatA"
                | "GetTimeFormatW" | "GetTimeFormatEx" => time::format(image, cpu, function)?,
                "GetUserDefaultLocaleName" | "GetSystemDefaultLocaleName" => {
                    if (b as i32) < 6 {
                        set_error(image, 122)?;
                        0
                    } else {
                        paths::write(image, a, "en-US", true, 5)?;
                        6
                    }
                }
                "LCIDToLocaleName" | "LocaleNameToLCID" => {
                    nls::convert(image, cpu, function == "LCIDToLocaleName")?
                }
                "GetLocaleInfoA" | "GetLocaleInfoEx" | "GetLocaleInfoW" => {
                    convert::locale(image, cpu, function)?
                }
                "GetComputerNameA" | "GetComputerNameW" => {
                    guest_name(image, a, b, "BLACK", wide, false)?
                }
                "InitOnceInitialize"
                | "InitOnceBeginInitialize"
                | "InitOnceExecuteOnce"
                | "InitOnceComplete" => self.synchronize(function, cpu, image)?,
                "GetPriorityClass" if a == u64::MAX => self.priority_class as u64,
                "SetPriorityClass" if a == u64::MAX => {
                    if matches!(b as u32, 0x20 | 0x40 | 0x80 | 0x100 | 0x4000 | 0x8000) {
                        self.priority_class = b as u32;
                        1
                    } else {
                        set_error(image, 87)?;
                        0
                    }
                }
                "SetThreadStackGuarantee" => {
                    let p = image.writable(a, 4)?;
                    let slot = image.writable(image.teb + 0x6054, 4)?;
                    let old = u32::from_le_bytes(image.mem[slot..slot + 4].try_into().unwrap());
                    let n = u32::from_le_bytes(image.mem[p..p + 4].try_into().unwrap());
                    let rounded = (n as u64).next_multiple_of(4096);
                    let limit = image.read64(image.teb + 16)?;
                    if rounded != 0 && rounded + 4096 >= cpu.gpr[4].saturating_sub(limit) {
                        set_error(image, 87)?;
                        0
                    } else {
                        if n > old {
                            image.mem[slot..slot + 4]
                                .copy_from_slice(&(rounded.max(8192) as u32).to_le_bytes());
                        }
                        image.mem[p..p + 4].copy_from_slice(&old.to_le_bytes());
                        1
                    }
                }
                "GetCurrentThreadStackLimits" => {
                    let lo = image.read64(image.teb + 16)?;
                    let hi = image.read64(image.teb + 8)?;
                    image.put64(a, lo)?;
                    image.put64(b, hi)?;
                    0
                }
                "RaiseException"
                    if a as u32 == 0x406d1388
                        && b as u32 == 0
                        && matches!(cpu.gpr[8] as u32, 3 | 4) =>
                {
                    let info = cpu.gpr[9];
                    image.offset(info, 24)?;
                    let target = image.read64(info + 16)?;
                    if image.read64(info)? as u32 != 0x1000 || target >> 32 != 0 {
                        return Err("invalid THREADNAME_INFO".into());
                    }
                    let tid = if target as u32 == u32::MAX {
                        image.tid
                    } else {
                        target as u32
                    };
                    self.thread_names
                        .insert(tid, string(image, image.read64(info + 8)?, false)?);
                    0
                }
                "RaiseException" => {
                    if a as u32 == 0xe06d7363
                        && cpu.gpr[8] as u32 == 4
                        && self.guest_debug
                        && let Some(name) = self.exception_type(image, cpu.gpr[9])
                    {
                        eprintln!("compat C++ exception type={name}");
                        self.report_exception(image, cpu, ret);
                    }
                    return Err(format!("guest exception {:#010x} at {ret:#x}", a as u32));
                }
                "GetExitCodeThread" => self.sync.thread_exit_code(image, a, b)?,
                "SetThreadDescription" | "GetThreadDescription" | "GetThreadId" => {
                    let rights = if function == "SetThreadDescription" {
                        sync::SET_INFO
                    } else {
                        sync::QUERY_INFO
                    };
                    match self.sync.thread_id(image.tid, a, rights) {
                        Ok(tid) => {
                            if function == "GetThreadId" {
                                self.visible_thread_id(tid) as u64
                            } else {
                                if function == "SetThreadDescription" {
                                    self.thread_names.insert(tid, string(image, b, true)?);
                                } else {
                                    let text =
                                        self.thread_names.get(&tid).cloned().unwrap_or_default();
                                    let len = (1 + text.encode_utf16().count()) * 2;
                                    let addr = self.alloc(image, len as u64)?;
                                    let p = image.writable(addr, len)?;
                                    for (word, n) in image.mem[p..p + len]
                                        .as_chunks_mut::<2>()
                                        .0
                                        .iter_mut()
                                        .zip(text.encode_utf16().chain([0]))
                                    {
                                        *word = n.to_le_bytes();
                                    }
                                    image.put64(b, addr)?;
                                }
                                0
                            }
                        }
                        Err(error) if function == "GetThreadId" => {
                            set_error(image, error)?;
                            0
                        }
                        Err(error) => 0x80070000 | u64::from(error),
                    }
                }
                "GetCurrentProcessId" => u64::from(self.process_id()),
                "GetCurrentThreadId" => u64::from(self.visible_thread_id(image.tid)),
                "RoSetErrorReportingFlags" => {
                    self.ro_flags = a as u32;
                    0
                }
                "RoGetErrorReportingFlags" => {
                    let p = image.writable(a, 4)?;
                    image.mem[p..p + 4].copy_from_slice(&self.ro_flags.to_le_bytes());
                    0
                }
                "GetCurrentProcess" => u64::MAX,
                // The VM drops links before this call and validates guest bytes on re-entry.
                "FlushInstructionCache" if a == u64::MAX => 1,
                "GetCurrentThread" => u64::MAX - 1,
                "GetSystemTimes" => self.system_times(image, [a, b, cpu.gpr[8]])?,
                "GetThreadTimes" | "GetProcessTimes" => {
                    let thread = f == "GetThreadTimes";
                    let error = if thread {
                        match self.sync.thread_id(image.tid, a, sync::QUERY_INFO) {
                            Ok(tid) if tid == image.tid => None,
                            Ok(_) => Some(50),
                            Err(error) => Some(error),
                        }
                    } else {
                        (a != u64::MAX).then_some(6)
                    };
                    if let Some(error) = error {
                        set_error(image, error)?;
                        0
                    } else {
                        let out = image.read64(cpu.gpr[4] + 40)?;
                        let id = if thread {
                            libc::CLOCK_THREAD_CPUTIME_ID
                        } else {
                            libc::CLOCK_PROCESS_CPUTIME_ID
                        };
                        let mut ts = libc::timespec {
                            tv_sec: 0,
                            tv_nsec: 0,
                        };
                        if unsafe { libc::clock_gettime(id, &mut ts) } != 0 {
                            return Err("CPU time unavailable".into());
                        }
                        let ticks = ts.tv_sec as u64 * 10_000_000 + ts.tv_nsec as u64 / 100;
                        image.put64(b, self.created)?;
                        image.put64(cpu.gpr[8], 0)?;
                        image.put64(cpu.gpr[9], 0)?;
                        image.put64(out, ticks)?;
                        1
                    }
                }
                "GetLastError" => image.read64(image.teb + 0x68)? & 0xffff_ffff,
                "SetLastError" => {
                    set_error(image, a as u32)?;
                    0
                }
                "QueryPerformanceFrequency" => {
                    image.put64(a, 1_000_000_000)?;
                    1
                }
                "QueryPerformanceCounter" => {
                    image.put64(a, self.counter())?;
                    1
                }
                "MulDiv" => mul_div(a as i32, b as i32, cpu.gpr[8] as i32) as u32 as u64,
                "GetTickCount64" => self.clock.elapsed().as_millis() as u64,
                "GetTickCount" => self.clock.elapsed().as_millis() as u32 as u64,
                "GetTimeZoneInformation" | "GetDynamicTimeZoneInformation" => {
                    time::zone(image, a, f == "GetDynamicTimeZoneInformation")?
                }
                "FileTimeToSystemTime" => {
                    time::store(image, b, time::system_time(image.read64(a)?))?
                }
                "SystemTimeToTzSpecificLocalTime" | "SystemTimeToTzSpecificLocalTimeEx"
                    if a == 0 =>
                {
                    let p = image.offset(b, 16)?;
                    let parts =
                        file_time(image.mem[p..p + 16].try_into().unwrap()).and_then(|ticks| {
                            time::local(
                                (ticks / 10000000) as i64 - 11644473600,
                                (ticks / 10000 % 1000) as u16,
                            )
                        });
                    time::store(image, cpu.gpr[8], parts)?
                }
                "SystemTimeToFileTime" => {
                    let p = image.offset(a, 16)?;
                    let data: &[u8; 16] = image.mem[p..p + 16].try_into().unwrap();
                    match file_time(data) {
                        Some(ticks) => {
                            image.put64(b, ticks)?;
                            1
                        }
                        None => {
                            set_error(image, 87)?;
                            0
                        }
                    }
                }
                "GetSystemTime" | "GetLocalTime" => {
                    let now = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_err(|e| e.to_string())?;
                    let parts = if function == "GetSystemTime" {
                        time::system_time((now.as_nanos() / 100) as u64 + 116444736000000000)
                    } else {
                        time::local(now.as_secs() as i64, now.subsec_millis() as u16)
                    };
                    time::store(image, a, parts)?;
                    0
                }
                "GetSystemTimeAsFileTime" | "GetSystemTimePreciseAsFileTime" => {
                    let ticks = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map_err(|e| e.to_string())?
                        .as_nanos()
                        / 100
                        + 116444736000000000;
                    image.put64(a, ticks as u64)?;
                    0
                }
                "TerminateProcess" => {
                    if a == u64::MAX {
                        self.termination = Some(b as u32);
                        return Err("guest process terminated".into());
                    }
                    self.process_query(image, function, a, b)?
                }
                "ExitProcess" => {
                    self.termination = Some(a as u32);
                    return Err(format!("ExitProcess({})", a as u32));
                }
                _ => return Err(format!("import {name} from {ret:#x}")),
            },
            (
                "api-ms-win-crt-convert-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "_wtol" | "_wtoi" | "_wtoi64" | "atoi" | "atol" | "atoll" | "_atoi64" | "strtol"
                | "strtoll" | "strtoul" | "strtoull" | "_strtoi64" | "_strtoui64" | "wcstol"
                | "wcstoll" | "wcstoul" | "wcstoull" | "_wcstoi64" | "_wcstoui64",
            ) => convert::integer(image, cpu, function)?,
            (
                "api-ms-win-crt-convert-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "strtod" | "strtof" | "atof" | "wcstod" | "wcstof" | "_wtof",
            ) => convert::floating(image, cpu, function)?,
            (
                "api-ms-win-crt-convert-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "_ecvt" | "_fcvt" | "_ecvt_s" | "_fcvt_s",
            ) => convert::digits(image, cpu, function)?,
            ("api-ms-win-crt-runtime-l1-1-0.dll", "_set_app_type") => {
                self.app_type = a as u32;
                0
            }
            ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "__stdio_common_vsscanf") => {
                scan::scan::<1>(image, cpu)?
            }
            ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "__stdio_common_vswscanf") => {
                scan::scan::<2>(image, cpu)?
            }
            (
                "api-ms-win-crt-stdio-l1-1-0.dll",
                "__stdio_common_vsprintf"
                | "__stdio_common_vsprintf_s"
                | "__stdio_common_vswprintf_s"
                | "__stdio_common_vswprintf_p"
                | "__stdio_common_vsprintf_p"
                | "__stdio_common_vswprintf"
                | "__stdio_common_vfprintf"
                | "__stdio_common_vfprintf_s",
            ) => {
                use std::io::Write;
                let unicode = function.contains("vswprintf");
                let stream = function.contains("vfprintf");
                let format_ptr = cpu.gpr[if stream { 8 } else { 9 }];
                let wide_fmt;
                let fmt = if unicode {
                    wide_fmt = string(image, format_ptr, true)?;
                    wide_fmt.as_bytes()
                } else {
                    byte_string(image, format_ptr, 4096, None)?
                };
                let mut args = image.read64(cpu.gpr[4] + if stream { 40 } else { 48 })?;
                let mut result = Vec::with_capacity(fmt.len());
                let mut it = fmt.iter().copied();
                while let Some(c) = it.next() {
                    if result.len() > 65536 {
                        return Err("format length".into());
                    }
                    if c != b'%' {
                        result.push(c);
                        continue;
                    }
                    let mut spec = it.next().ok_or("missing format")?;
                    let (mut left, mut zero) = (false, false);
                    let mut alternate = false;
                    let mut sign = 0;
                    while matches!(spec, b'-' | b'0' | b'#' | b'+' | b' ') {
                        if spec == b'+' || (spec == b' ' && sign == 0) {
                            sign = spec;
                        }
                        alternate |= spec == b'#';
                        left |= spec == b'-';
                        zero |= spec == b'0';
                        spec = it.next().ok_or("missing format")?;
                    }
                    let mut number = |token: &mut u8,
                                      it: &mut std::iter::Copied<std::slice::Iter<'_, u8>>|
                     -> Result<i32> {
                        let n = if *token == b'*' {
                            let n = image.read64(args)? as i32;
                            args = args.checked_add(8).ok_or("argument list overflow")?;
                            *token = it.next().ok_or("missing format")?;
                            n
                        } else {
                            let mut n = 0;
                            while token.is_ascii_digit() {
                                n = n * 10 + (*token - b'0') as i32;
                                if n > 4096 {
                                    return Err("format width".into());
                                }
                                *token = it.next().ok_or("missing format")?;
                            }
                            n
                        };
                        if n.unsigned_abs() > 4096 {
                            return Err("format width".into());
                        }
                        Ok(n)
                    };
                    let extent = number(&mut spec, &mut it)?;
                    left |= extent < 0;
                    let field = extent.unsigned_abs() as usize;
                    let precision = if spec == b'.' {
                        spec = it.next().ok_or("missing format")?;
                        usize::try_from(number(&mut spec, &mut it)?).ok()
                    } else {
                        None
                    };
                    let width = if zero && !left && precision.is_none() {
                        field
                    } else {
                        0
                    };
                    let begin = result.len();
                    // The standard UCRT table treats other punctuation as literal text.
                    if spec == b'%'
                        || (spec.is_ascii_punctuation()
                            && !function.ends_with("_s")
                            && !function.ends_with("_p"))
                    {
                        result.push(spec);
                        continue;
                    }
                    let mut wide_arg = unicode;
                    let mut long = false;
                    if matches!(spec, b'l' | b'h' | b'w' | b'L') {
                        wide_arg = spec != b'h';
                        let modifier = spec;
                        spec = it.next().ok_or("missing format")?;
                        if spec == modifier && modifier == b'l' {
                            long = true;
                            spec = it.next().ok_or("missing format")?;
                        }
                    } else if matches!(spec, b'I' | b'z' | b't' | b'j') {
                        long = true;
                        if spec == b'I' && it.clone().take(2).eq(*b"64") {
                            it.next();
                            it.next();
                        }
                        spec = it.next().ok_or("missing format")?;
                    }
                    let arg = image.read64(args)?;
                    args = args.checked_add(8).ok_or("argument list overflow")?;
                    match spec {
                        b's' | b'S' if !unicode && wide_arg == (spec == b'S') && arg != 0 => {
                            result.extend_from_slice(byte_string(image, arg, 4096, precision)?)
                        }
                        b's' | b'S' => {
                            let value = if arg == 0 {
                                "(null)".into()
                            } else {
                                string(image, arg, wide_arg ^ (spec == b'S'))?
                            };
                            if unicode {
                                if let Some(n) = precision {
                                    let mut used = 0;
                                    for ch in value.chars() {
                                        used += ch.len_utf16();
                                        if used > n {
                                            break;
                                        }
                                        result.extend(ch.encode_utf8(&mut [0; 4]).bytes());
                                    }
                                } else {
                                    result.extend(value.bytes())
                                }
                            } else {
                                result.extend(
                                    value
                                        .chars()
                                        .take(precision.unwrap_or(usize::MAX))
                                        .map(|c| c as u8),
                                );
                            }
                        }
                        b'p' => write!(result, "{arg:016X}").unwrap(),
                        b'd' | b'i' => {
                            let v = if long { arg as i64 } else { arg as i32 as i64 };
                            let width = if sign != 0 && v >= 0 {
                                result.push(sign);
                                width.saturating_sub(1)
                            } else {
                                width
                            };
                            write!(result, "{v:0width$}").unwrap()
                        }
                        b'u' if long => write!(result, "{arg:0width$}").unwrap(),
                        b'u' => write!(result, "{:0width$}", arg as u32).unwrap(),
                        b'g' | b'G' | b'e' | b'E' | b'f' | b'F' => float::write(
                            &mut result,
                            arg,
                            spec,
                            precision,
                            a,
                            float::Flags {
                                alternate,
                                sign,
                                zeros: if zero && !left { field } else { 0 },
                            },
                        ),
                        b'x' | b'X' => {
                            let arg = if long { arg } else { arg as u32 as u64 };
                            let prefix = alternate && arg != 0;
                            if prefix {
                                result.extend_from_slice(if spec == b'x' { b"0x" } else { b"0X" });
                            }
                            let n = precision.unwrap_or(1).max(width.saturating_sub(if prefix {
                                2
                            } else {
                                0
                            }));
                            if arg != 0 || n != 0 {
                                if spec == b'x' {
                                    write!(result, "{arg:0n$x}").unwrap()
                                } else {
                                    write!(result, "{arg:0n$X}").unwrap()
                                }
                            }
                        }
                        _ => return Err(format!("format specifier %{}", spec as char)),
                    }
                    if field != 0 {
                        let n = if unicode {
                            std::str::from_utf8(&result[begin..])
                                .map_err(|_| "bad wide field")?
                                .encode_utf16()
                                .count()
                        } else {
                            result.len() - begin
                        };
                        let pad = field.saturating_sub(n);
                        if pad != 0 {
                            let end = result.len();
                            result.resize(end + pad, b' ');
                            if !left {
                                result.copy_within(begin..end, begin + pad);
                                result[begin..begin + pad].fill(b' ');
                            }
                        }
                    }
                }
                let cap = cpu.gpr[8] as usize;
                if stream {
                    self.files.formatted_write(image, b, &result, trace)?
                } else if unicode {
                    let s = std::str::from_utf8(&result).map_err(|_| "bad wide format")?;
                    let len = s.encode_utf16().count();
                    if b == 0 && cap == 0 && !function.ends_with("_s") {
                        len as u64
                    } else {
                        if b == 0 || len >= cap {
                            return Err("invalid wide format buffer".into());
                        }
                        let p = image.writable(b, (len + 1) * 2)?;
                        for (out, c) in image.mem[p..]
                            .as_chunks_mut::<2>()
                            .0
                            .iter_mut()
                            .zip(s.encode_utf16().chain([0]))
                        {
                            *out = c.to_le_bytes();
                        }
                        len as u64
                    }
                } else {
                    if function.ends_with("_s") && (b == 0 || result.len() >= cap) {
                        return Err("invalid secure format buffer".into());
                    }
                    if b != 0 && cap > 0 {
                        let n = (cap - 1).min(result.len());
                        let pos = image.writable(b, n + 1)?;
                        image.mem[pos..pos + n].copy_from_slice(&result[..n]);
                        image.mem[pos + n] = 0;
                    }
                    result.len() as u64
                }
            }
            ("api-ms-win-crt-stdio-l1-1-0.dll", "_set_fmode") => {
                self.fmode = a as u32;
                0
            }
            ("api-ms-win-crt-stdio-l1-1-0.dll", "__p__commode") => image.gs + 0x6000,
            ("vcruntime140.dll" | "msvcrt.dll" | "ucrtbase.dll", "_set_purecall_handler") => {
                std::mem::replace(&mut self.purecall_handler, a)
            }
            ("vcruntime140.dll" | "msvcrt.dll" | "ucrtbase.dll", "_get_purecall_handler") => {
                self.purecall_handler
            }
            (
                "api-ms-win-crt-runtime-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "_set_abort_behavior",
            ) => {
                let old = self.abort_behavior;
                self.abort_behavior = (old & !(b as u32)) | ((a & b) as u32);
                old as u64
            }
            (
                "api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll",
                "_register_thread_local_exe_atexit_callback",
            ) => {
                if a != 0 {
                    image.code(a)?;
                }
                self.tls_atexit = (a != 0).then_some(a);
                0
            }
            ("api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll", "_initialize_onexit_table") => {
                let p = image.writable(a, 24)?;
                if self.on_exit.len() >= 1024 && !self.on_exit.contains_key(&a) {
                    return Err("too many CRT exit tables".into());
                }
                self.on_exit.entry(a).or_insert_with(|| {
                    image.mem[p..p + 24].fill(0);
                    Vec::new()
                });
                0
            }
            ("api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll", "_register_onexit_function") => {
                if let Some(table) = self.on_exit.get_mut(&a)
                    && table.len() < 16384
                {
                    if b != 0 {
                        table.push(b)
                    }
                    0
                } else {
                    u32::MAX as u64
                }
            }
            (
                "api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "_crt_atexit" | "atexit" | "_onexit" | "_crt_at_quick_exit" | "at_quick_exit",
            ) => {
                let handlers = if matches!(function, "_crt_at_quick_exit" | "at_quick_exit") {
                    &mut self.at_quick_exit
                } else {
                    &mut self.at_exit
                };
                if handlers.len() >= 16384 {
                    if function == "_onexit" {
                        0
                    } else {
                        u32::MAX as u64
                    }
                } else {
                    if a != 0 {
                        handlers.push(a);
                    }
                    if function == "_onexit" { a } else { 0 }
                }
            }
            ("shell32.dll", "CommandLineToArgvW")
            | (
                "api-ms-win-crt-runtime-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "_configure_narrow_argv"
                | "_configure_wide_argv"
                | "__p___argv"
                | "__p___wargv"
                | "__p___argc"
                | "__p__acmdln"
                | "__p__wcmdln"
                | "__p__pgmptr"
                | "__p__wpgmptr"
                | "_get_narrow_winmain_command_line"
                | "_get_wide_winmain_command_line",
            ) => self.command_api(function, cpu, image)?,
            ("api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll", "__sys_nerr") => {
                let slot = image.gs + 0x6008;
                if !self.nerr_initialized {
                    let p = image.writable(slot, 4)?;
                    image.mem[p..p + 4].copy_from_slice(&43u32.to_le_bytes());
                    self.nerr_initialized = true;
                }
                slot
            }
            (
                "api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll",
                "_set_invalid_parameter_handler",
            ) => std::mem::replace(&mut self.invalid_handler, a),
            (
                "api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll",
                "_get_invalid_parameter_handler",
            ) => self.invalid_handler,
            (
                "api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll",
                "set_terminate"
                | "_get_terminate"
                | "_set_thread_local_invalid_parameter_handler"
                | "_get_thread_local_invalid_parameter_handler",
            ) => {
                let local = self.crt_handlers(image.teb)?;
                let slot = if function.ends_with("terminate") {
                    &mut local.terminate
                } else {
                    &mut local.invalid
                };
                if function.starts_with("_get") {
                    *slot
                } else {
                    std::mem::replace(slot, a)
                }
            }
            ("api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll", "signal") if a as u32 == 22 => {
                if b == u64::MAX {
                    b
                } else {
                    std::mem::replace(&mut self.sigabrt, b)
                }
            }
            ("api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll", "_set_new_handler") => {
                std::mem::replace(&mut self.new_handler, a)
            }
            ("api-ms-win-crt-heap-l1-1-0.dll" | "ucrtbase.dll", "_query_new_handler") => {
                self.new_handler
            }
            ("api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll", "__setusermatherr") => {
                self.math_handler = a;
                0
            }
            (
                "api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll",
                "_dclass" | "_fdclass" | "_ldclass",
            ) => {
                use std::num::FpCategory::*;
                let x = cpu.ymm[0][0];
                let class = if function == "_fdclass" {
                    f32::from_bits(x as u32).classify()
                } else {
                    f64::from_bits(x).classify()
                };
                let code: i16 = match class {
                    Infinite => 1,
                    Nan => 2,
                    Zero => 0,
                    Normal => -1,
                    Subnormal => -2,
                };
                code as u16 as u64
            }
            ("api-ms-win-crt-runtime-l1-1-0.dll", f) => match f {
                "_initialize_narrow_environment" | "_initialize_wide_environment" => {
                    image.put64(image.gs + 0x6030, 0)?;
                    0
                }
                "_get_initial_narrow_environment" | "_get_initial_wide_environment" => {
                    image.gs + 0x6030
                }
                _ => return Err(format!("import {name} from {ret:#x}")),
            },
            ("api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll", "_finite") => {
                u64::from(f64::from_bits(cpu.ymm[0][0]).is_finite())
            }
            (
                "api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "frexp" | "frexpf" | "modf" | "modff",
            ) => {
                math::split(cpu, image, function)?;
                cpu.gpr[0]
            }
            (
                "api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "ldexp" | "ldexpf" | "scalbn" | "scalbnf" | "_scalb",
            ) => {
                math::scale_binary(cpu, image, function.ends_with('f'))?;
                cpu.gpr[0]
            }
            (
                "api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "sin" | "cos" | "tan" | "atan2" | "atan" | "acos" | "asin" | "pow" | "exp" | "log"
                | "sqrt" | "fmod" | "ceil" | "floor" | "round" | "trunc" | "log2" | "log10"
                | "exp2" | "fabs" | "fmin" | "fmax" | "sinf" | "cosf" | "tanf" | "atan2f" | "atanf"
                | "acosf" | "asinf" | "powf" | "expf" | "logf" | "sqrtf" | "fmodf" | "ceilf"
                | "floorf" | "roundf" | "truncf" | "log2f" | "log10f" | "exp2f" | "fabsf" | "fminf"
                | "fmaxf" | "sinh" | "sinhf" | "cosh" | "coshf" | "tanh" | "tanhf" | "asinh"
                | "asinhf" | "erf" | "erff" | "nextafter" | "nextafterf",
            ) => {
                math::scalar(cpu, function);
                cpu.gpr[0]
            }
            (
                "api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "strftime" | "wcsftime",
            ) => time::strftime(image, cpu, function == "wcsftime")?,
            (
                "api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "_gmtime64" | "_localtime64" | "_gmtime64_s" | "_localtime64_s" | "_mkgmtime64"
                | "_mktime64" | "_time64",
            ) => time::call(image, function, a, b)?,
            ("api-ms-win-crt-heap-l1-1-0.dll", "_set_new_mode") => {
                std::mem::replace(&mut self.new_mode, a as u32) as u64
            }
            ("api-ms-win-crt-heap-l1-1-0.dll", "malloc") => self.alloc(image, a)?,
            (
                "api-ms-win-crt-locale-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "setlocale" | "_wsetlocale",
            ) => {
                let wide = function == "_wsetlocale";
                if a as u32 > 5
                    || b != 0 && !matches!(string(image, b, wide)?.as_str(), "" | "C" | "POSIX")
                {
                    0
                } else {
                    let ptr = image.gs + if wide { 0x605c } else { 0x6058 };
                    paths::write(image, ptr, "C", wide, 1)?;
                    ptr
                }
            }
            (
                "api-ms-win-crt-locale-l1-1-0.dll" | "ucrtbase.dll",
                "_lock_locales" | "_unlock_locales",
            ) => self.locale_lock(image, function == "_unlock_locales")?,
            (
                "api-ms-win-crt-locale-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "___lc_codepage_func"
                | "___lc_collate_cp_func"
                | "___mb_cur_max_func"
                | "___lc_locale_name_func"
                | "__pctype_func"
                | "localeconv",
            ) => self.locale_field(image, function)?,
            ("api-ms-win-crt-locale-l1-1-0.dll", "_configthreadlocale") if a == 0 => 2,
            ("api-ms-win-crt-locale-l1-1-0.dll", "__initialize_lconv_for_unsigned_char") => {
                self.unsigned_locale = true;
                0
            }
            ("msvcrt.dll" | "api-ms-win-crt-heap-l1-1-0.dll", "calloc") => {
                self.alloc(image, a.checked_mul(b).ok_or("calloc overflow")?)?
            }
            ("msvcrt.dll" | "api-ms-win-crt-heap-l1-1-0.dll", "_aligned_malloc") => {
                self.aligned_alloc(image, a, b)?
            }
            ("msvcrt.dll" | "api-ms-win-crt-heap-l1-1-0.dll", "_aligned_free") => {
                self.aligned_free(a)?;
                0
            }
            ("msvcrt.dll" | "api-ms-win-crt-heap-l1-1-0.dll", "_aligned_msize") => {
                self.aligned
                    .get(&a)
                    .map(|x| x.1)
                    .or_else(|| self.allocations.get(&a).copied())
                    .unwrap_or(usize::MAX) as u64
            }
            ("msvcrt.dll" | "api-ms-win-crt-heap-l1-1-0.dll", "_aligned_realloc") => {
                if a == 0 {
                    self.aligned_alloc(image, b, cpu.gpr[8])?
                } else if b == 0 {
                    self.aligned_free(a)?;
                    0
                } else {
                    let len = self
                        .aligned
                        .get(&a)
                        .map(|x| x.1)
                        .or_else(|| self.allocations.get(&a).copied())
                        .ok_or("invalid aligned realloc")?
                        .min(b as usize);
                    let new = self.aligned_alloc(image, b, cpu.gpr[8])?;
                    if new != 0 {
                        let p = image.offset(a, len)?;
                        let q = image.writable(new, len)?;
                        image.mem.copy_within(p..p + len, q);
                        self.aligned_free(a)?;
                    }
                    new
                }
            }
            ("msvcrt.dll", "malloc") => self.alloc(image, a)?,
            ("msvcrt.dll" | "api-ms-win-crt-heap-l1-1-0.dll", "realloc") => {
                if a == 0 {
                    self.alloc(image, b)?
                } else if b == 0 {
                    self.free(a);
                    0
                } else {
                    self.reallocate(image, a, b, 0)?
                }
            }
            ("msvcrt.dll" | "api-ms-win-crt-heap-l1-1-0.dll", "free") => {
                if a != 0 {
                    self.free(a).ok_or("invalid free")?;
                }
                0
            }
            ("ntdll.dll", "RtlCompareMemory" | "RtlCompareMemoryUlong" | "memchr") => {
                ntdll::compare(image, function, a, b, cpu.gpr[8])?
            }
            ("ntdll.dll", "RtlZeroMemory" | "RtlFillMemory" | "RtlFillMemoryUlong") => {
                ntdll::fill(image, function, a, b, cpu.gpr[8])?
            }
            ("ntdll.dll", "RtlMoveMemory" | "RtlCopyMemory" | "RtlCopyMemoryNonTemporal")
            | (
                "msvcrt.dll"
                | "ntdll.dll"
                | "vcruntime140.dll"
                | "ucrtbase.dll"
                | "api-ms-win-crt-private-l1-1-0.dll"
                | "api-ms-win-crt-string-l1-1-0.dll",
                "memmove" | "memcpy" | "memset",
            ) => {
                let n = cpu.gpr[8] as usize;
                if n != 0 {
                    let dest = image.writable(a, n)?;
                    if function == "memset" {
                        image.mem[dest..dest + n].fill(b as u8)
                    } else if let Ok(src) = image.offset(b, n) {
                        image.mem.copy_within(src..src + n, dest)
                    } else {
                        self.copy_mapped(image, b, dest, n, source)?
                    }
                }
                a
            }
            (
                "api-ms-win-crt-string-l1-1-0.dll"
                | "api-ms-win-crt-private-l1-1-0.dll"
                | "msvcrt.dll"
                | "vcruntime140.dll"
                | "ucrtbase.dll"
                | "ntdll.dll",
                "memcmp",
            ) if self.maps.comparing(a, b) => self.maps.compare(image, a, b, cpu.gpr[8], source)?,
            ("ntdll.dll", "memcmp") => byte_compare(image, function, a, b, cpu.gpr[8] as usize)?,
            (
                "api-ms-win-crt-string-l1-1-0.dll"
                | "api-ms-win-crt-private-l1-1-0.dll"
                | "msvcrt.dll"
                | "vcruntime140.dll"
                | "ucrtbase.dll",
                "strcoll" | "strncmp" | "strcmp" | "memcmp" | "_stricmp" | "_strnicmp",
            ) => {
                if function == "strcoll" && (a == 0 || b == 0) {
                    let p = image.writable(image.teb + 0x6050, 4)?;
                    image.mem[p..p + 4].copy_from_slice(&22u32.to_le_bytes());
                    i32::MAX as u64
                } else {
                    byte_compare(image, function, a, b, cpu.gpr[8] as usize)?
                }
            }
            (
                "api-ms-win-crt-string-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "strncat" | "strcat" | "strcpy" | "strnlen",
            ) => {
                let len = |ptr: u64, cap: u64| -> Result<usize> {
                    if cap == 0 {
                        return Ok(0);
                    }
                    let src = image.offset(ptr, 1)?;
                    let limit = cap.min(1 << 26) as usize;
                    let n = image.mem[src..]
                        .iter()
                        .take(limit)
                        .position(|&b| b == 0)
                        .unwrap_or(limit);
                    if n >= limit && cap > limit as u64 {
                        return Err("guest string too long".into());
                    }
                    image.offset(ptr, n + usize::from(n < limit))?;
                    Ok(n)
                };
                if function == "strnlen" {
                    len(a, b)? as u64
                } else {
                    let offset = if function == "strcpy" {
                        0
                    } else {
                        len(a, u64::MAX)?
                    };
                    let count = len(
                        b,
                        if function == "strncat" {
                            cpu.gpr[8]
                        } else {
                            u64::MAX
                        },
                    )?;
                    let p = image.writable(a, offset + count + 1)? + offset;
                    if count > 0 {
                        let src = image.offset(b, count)?;
                        image.mem.copy_within(src..src + count, p);
                    }
                    image.mem[p + count] = 0;
                    a
                }
            }
            (
                "api-ms-win-crt-string-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "_strdup" | "_wcsdup" | "strdup",
            ) => {
                if a == 0 {
                    0
                } else {
                    let unit = if function == "_wcsdup" { 2 } else { 1 };
                    let p = image.offset(a, unit)?;
                    let n = image.mem[p..]
                        .chunks_exact(unit)
                        .take(1 << 24)
                        .position(|ch| ch.iter().all(|x| *x == 0))
                        .ok_or("unterminated duplicate")?;
                    let bytes = (n + 1) * unit;
                    image.offset(a, bytes)?;
                    let ptr = self.alloc(image, bytes as u64)?;
                    let target = image.writable(ptr, bytes)?;
                    image.mem.copy_within(p..p + bytes, target);
                    ptr
                }
            }
            (
                "api-ms-win-crt-string-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "_wcsicmp" | "_wcsnicmp" | "wcsncmp",
            ) => wide::compare(image, function, a, b, cpu.gpr[8] as usize)?,
            ("api-ms-win-crt-string-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll", "_wcsupr") => {
                wide::upper(image, a)?
            }
            ("api-ms-win-crt-string-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll", "wcsncpy") => {
                wide::copy(image, a, b, cpu.gpr[8] as usize)?
            }
            ("api-ms-win-crt-string-l1-1-0.dll" | "msvcrt.dll", "strncpy") => {
                let n = cpu.gpr[8] as usize;
                let p = image.writable(a, n)?;
                if n != 0 {
                    let source = image.offset(b, 1)?;
                    let k = image.mem[source..]
                        .iter()
                        .take(n)
                        .position(|&c| c == 0)
                        .unwrap_or(n);
                    image.offset(b, k)?;
                    image.mem.copy_within(source..source + k, p);
                    image.mem[p + k..p + n].fill(0)
                }
                a
            }
            (
                "api-ms-win-crt-string-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "strcat_s" | "strcpy_s" | "wcscat_s" | "wcscpy_s" | "strncat_s" | "wcsncat_s"
                | "strncpy_s" | "wcsncpy_s",
            ) => bounded_string(image, cpu, function)?,
            (
                "api-ms-win-crt-string-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "wcstok" | "wcstok_s" | "strtok" | "strtok_s",
            ) => {
                let wide = function.starts_with('w');
                let secure = function.ends_with("_s");
                let context = if secure || (wide && dll != "msvcrt.dll") {
                    cpu.gpr[8]
                } else {
                    0
                };
                if b == 0 || (secure && context == 0) {
                    convert::errno(image, 22)?;
                    0
                } else if wide {
                    self.tokenize::<2>(image, a, b, context)?
                } else {
                    self.tokenize::<1>(image, a, b, context)?
                }
            }
            (
                "vcruntime140.dll" | "msvcrt.dll" | "api-ms-win-crt-string-l1-1-0.dll",
                "wcslen" | "wcschr" | "wcsrchr" | "wcsstr",
            ) => {
                let units = |ptr| {
                    let p = image.offset(ptr, 2)?;
                    let n = image.mem[p..]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .copied()
                        .take(1 << 20)
                        .position(|x| x == [0, 0])
                        .ok_or("unterminated wide string")?;
                    image.offset(ptr, 2 * n + 2)?;
                    Ok::<_, String>(&image.mem[p..p + n * 2])
                };
                let data = units(a)?;
                let needle = (b as u16).to_le_bytes();
                match function {
                    "wcslen" => data.len() as u64 / 2,
                    "wcsstr" => {
                        let pattern = units(b)?;
                        if pattern.is_empty() {
                            a
                        } else {
                            data.windows(pattern.len())
                                .step_by(2)
                                .position(|x| x == pattern)
                                .map_or(0, |n| a + n as u64 * 2)
                        }
                    }
                    _ if b as u16 == 0 => a + data.len() as u64,
                    "wcschr" => data
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .copied()
                        .position(|x| x == needle)
                        .map_or(0, |n| a + n as u64 * 2),
                    _ => data
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .copied()
                        .rposition(|x| x == needle)
                        .map_or(0, |n| a + n as u64 * 2),
                }
            }
            (
                "vcruntime140.dll"
                | "msvcrt.dll"
                | "ucrtbase.dll"
                | "api-ms-win-crt-string-l1-1-0.dll",
                "strstr" | "strchr" | "strrchr" | "strpbrk" | "strcspn" | "strspn" | "strlen",
            ) => byte_query(image, function, a, b)?,
            ("msvcp140.dll", "_Cnd_init_in_situ") => {
                let p = image.writable(a, 72)?;
                image.mem[p..p + 72].fill(0);
                0
            }
            ("msvcp140.dll", "_Cnd_signal" | "_Cnd_broadcast" | "_Cnd_destroy_in_situ") => {
                image.offset(a, 72)?;
                0
            }
            ("msvcp140.dll", "_Mtx_destroy_in_situ") => {
                image.offset(a, 80)?;
                if self.sections.get(&a).is_some_and(|n| *n != 0) {
                    return Err("destroying a locked C++ mutex".into());
                }
                self.sections.remove(&a);
                0
            }
            ("msvcp140.dll", "_Mtx_init_in_situ") => {
                let p = image.writable(a, 80)?;
                image.mem[p..p + 80].fill(0);
                image.mem[p..p + 4].copy_from_slice(&(b as u32).to_le_bytes());
                image.mem[p + 72..p + 76].fill(255);
                self.sections.insert(a, 0);
                0
            }
            ("msvcp140.dll", "_Query_perf_frequency") => 1_000_000_000,
            ("msvcp140.dll", "_Query_perf_counter") => self.clock.elapsed().as_nanos() as u64,
            ("msvcp140.dll", "_Mtx_lock" | "_Mtx_unlock") => {
                let depth = self.sections.get_mut(&a).ok_or("unknown mutex")?;
                if *depth > 0 && image.read64(a + 72)? as u32 != image.tid {
                    return Err("contended guest mutex".into());
                }
                if function == "_Mtx_unlock" {
                    *depth = depth.checked_sub(1).ok_or("mutex not locked")?
                } else {
                    *depth += 1
                }
                image.put64(
                    a + 72,
                    if *depth == 0 {
                        0xffffffff
                    } else {
                        ((*depth as u64) << 32) | image.tid as u64
                    },
                )?;
                0
            }
            (
                "advapi32.dll",
                "RegOpenKeyExW" | "RegOpenKeyExA" | "RegOpenKeyW" | "RegOpenKeyA" | "RegGetValueA"
                | "RegGetValueW" | "RegCreateKeyW" | "RegCreateKeyA" | "RegCreateKeyExA"
                | "RegCreateKeyExW" | "RegSetValueExA" | "RegSetValueExW" | "RegQueryValueExA"
                | "RegQueryValueExW" | "RegDeleteValueA" | "RegDeleteValueW" | "RegCloseKey",
            ) => self.registry.call(image, cpu, function)?,
            ("comdlg32.dll", "GetFileTitleA" | "GetFileTitleW") => {
                self.path_api(function, cpu, image)?
            }
            ("shlwapi.dll", "PathFileExistsA" | "PathFileExistsW") => {
                self.disk(function, cpu, image, trace, source)?
            }
            (
                "shlwapi.dll",
                "PathCombineA"
                | "PathCombineW"
                | "PathAppendA"
                | "PathAppendW"
                | "PathCanonicalizeA"
                | "PathCanonicalizeW"
                | "PathRenameExtensionA"
                | "PathRenameExtensionW"
                | "PathRemoveFileSpecA"
                | "PathRemoveFileSpecW",
            ) => self.path_api(function, cpu, image)?,
            (
                "shell32.dll",
                "SHCreateDirectoryExW" | "SHCreateDirectoryExA" | "SHCreateDirectory" | "#165",
            ) if matches!(function, "#165" | "SHCreateDirectory") || cpu.gpr[8] == 0 => {
                let path =
                    self.files
                        .path(&string(image, b, function != "SHCreateDirectoryExA")?)?;
                if trace {
                    eprintln!("guest mkdir -p {path:?}")
                }
                if self.has_directory(&path) {
                    183
                } else if self.has_path(&path)
                    || path
                        .match_indices('\\')
                        .any(|(n, _)| self.files.is_exe(&path[..n]))
                {
                    267
                } else {
                    for end in path.match_indices('\\').map(|(n, _)| n).chain([path.len()]) {
                        if self.directories.len() >= 1024 {
                            return Err("directory count limit".into());
                        }
                        if !self.has_directory(&path[..end]) {
                            self.directories.insert(path[..end].to_owned());
                        }
                    }
                    0
                }
            }
            (
                "ole32.dll" | "combase.dll",
                "CLSIDFromString" | "IIDFromString" | "StringFromGUID2" | "StringFromCLSID"
                | "StringFromIID",
            )
            | ("ole32.dll", "IsEqualGUID") => self.guid_call(function, cpu, image)?,
            (
                "ole32.dll" | "combase.dll",
                "CoGetMalloc" | "CoTaskMemAlloc" | "CoTaskMemRealloc" | "CoTaskMemFree",
            ) => self.task_allocator(function, cpu, image)?,
            ("ole32.dll", f) if f.starts_with("IMalloc::") => self.task_allocator(f, cpu, image)?,
            ("shell32.dll", "SHGetKnownFolderPath") => {
                let out = cpu.gpr[9];
                image.put64(out, 0)?;
                let id = image.offset(a, 16)?;
                let id = u128::from_le_bytes(image.mem[id..id + 16].try_into().unwrap());
                let path = match id {
                    0xc7690348856cb4ad46af238ffdd39ad0 => r"C:\Users\Player\Documents",
                    0xa4aa4ee5722db4b543b0bb9d4c5c32ff => r"C:\Users\Player\Saved Games",
                    0x9170157f8e7b559d4fcf6fbaf1b32785 => r"C:\Users\Player\AppData\Local",
                    0x16afc543731618bd4ff61780a520a1a4 => r"C:\Users\Player\AppData\LocalLow",
                    0x3d9f7265efe33aa04cf665f93eb685db => r"C:\Users\Player\AppData\Roaming",
                    0x7371b61733eafe9a47600e225e6c858f => r"C:\Users\Player",
                    0x41c6879ae97f29b0424cdb2cb4bfcc3a => r"C:\Users\Player\Desktop",
                    0x7b465e92c43964914565123f374de290 => r"C:\Users\Player\Downloads",
                    0x430e0820224297be48d36d194bd8d571 => r"C:\Users\Player\Music",
                    0xbbc33b5c39985a8346764e1e33e28130 => r"C:\Users\Player\Pictures",
                    0xfcdde4747cab1c84455b99b518989b1d => r"C:\Users\Player\Videos",
                    0x975d491d0d07dda94dc3fdc162ab5d82 => r"C:\ProgramData",
                    _ => "",
                };
                if path.is_empty() || cpu.gpr[8] != 0 {
                    0x80070057
                } else {
                    self.directories.insert(path.to_ascii_lowercase());
                    let n = (path.len() + 1) * 2;
                    let ptr = self.task_alloc_bytes(image, n as u64)?;
                    let p = image.writable(ptr, n)?;
                    for (dst, x) in image.mem[p..p + n]
                        .as_chunks_mut::<2>()
                        .0
                        .iter_mut()
                        .zip(path.encode_utf16().chain([0]))
                    {
                        *dst = x.to_le_bytes();
                    }
                    image.put64(out, ptr)?;
                    0
                }
            }
            ("shell32.dll", "SHGetFolderPathW") if cpu.gpr[8] == 0 && cpu.gpr[9] <= 1 => {
                let path = match b as u32 & !0x8000 {
                    5 => r"C:\Users\Player\Documents",
                    0x1a => r"C:\Users\Player\AppData\Roaming",
                    0x1c => r"C:\Users\Player\AppData\Local",
                    0x28 => r"C:\Users\Player",
                    id => return Err(format!("unknown folder {id:#x}")),
                };
                let out = image.read64(cpu.gpr[4] + 40)?;
                let p = image.writable(out, (path.len() + 1) * 2)?;
                for (dst, ch) in image.mem[p..]
                    .as_chunks_mut::<2>()
                    .0
                    .iter_mut()
                    .zip(path.encode_utf16().chain([0]))
                {
                    dst.copy_from_slice(&ch.to_le_bytes());
                }
                0
            }
            (
                "shell32.dll",
                "ShellExecuteA" | "ShellExecuteW" | "ShellExecuteExA" | "ShellExecuteExW",
            ) => self.shell_execute(image, cpu, function)?,
            (
                "version.dll",
                "GetFileVersionInfoSizeW"
                | "GetFileVersionInfoSizeA"
                | "GetFileVersionInfoW"
                | "GetFileVersionInfoA",
            ) => self.file_version(function, cpu, image)?,
            ("version.dll", "VerQueryValueW" | "VerQueryValueA") => {
                let path = string(image, b, wide)?;
                let header = image.offset(a, 2)?;
                let size =
                    u16::from_le_bytes(image.mem[header..header + 2].try_into().unwrap()) as usize;
                let p = image.offset(a, size)?;
                let q = crate::pe::version_value(&image.mem[p..p + size], &path)?;
                let n = image.writable(cpu.gpr[9], 4)?;
                if let Some((offset, len, text)) = q {
                    let offset = if text && !wide {
                        image.offset(a, size + size / 2)?;
                        size + offset / 2
                    } else {
                        offset
                    };
                    image.put64(cpu.gpr[8], a + offset as u64)?;
                    image.mem[n..n + 4].copy_from_slice(&len.to_le_bytes());
                    1
                } else {
                    image.mem[n..n + 4].fill(0);
                    0
                }
            }
            ("api-ms-win-crt-utility-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll", "rand_s") => {
                if a == 0 {
                    convert::errno(image, 22)?;
                    22
                } else {
                    self.random_bytes(image, a, 4)?;
                    0
                }
            }
            (
                "api-ms-win-crt-utility-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "rand" | "srand",
            ) => {
                let seed = self.random_seeds.entry(image.tid).or_insert(1);
                if function == "srand" {
                    *seed = a as u32;
                    0
                } else {
                    *seed = seed.wrapping_mul(214013).wrapping_add(2531011);
                    u64::from((*seed >> 16) & 32767)
                }
            }
            ("advapi32.dll", "EventRegister") => {
                let out = cpu.gpr[9];
                if a == 0 || out == 0 {
                    87
                } else if self.event_sources.len() >= 1024 {
                    8
                } else {
                    let p = image.offset(a, 16)?;
                    let provider = image.mem[p..p + 16].try_into().unwrap();
                    self.last_source += 1;
                    let id = 0xed00_0000 + self.last_source;
                    image.put64(out, id)?;
                    self.event_sources.insert(id, provider);
                    0
                }
            }
            ("advapi32.dll", "EventUnregister") => {
                if self.event_sources.remove(&a).is_some() {
                    0
                } else {
                    6
                }
            }
            ("advapi32.dll", "EventSetInformation" | "EventWrite" | "EventWriteTransfer") => {
                // No trace consumer is attached to the guest session.
                if !self.event_sources.contains_key(&a) {
                    6
                } else if function == "EventSetInformation" {
                    let n = cpu.gpr[9] as u32 as usize;
                    if n != 0 {
                        image.offset(cpu.gpr[8], n)?;
                    }
                    0
                } else if b == 0 {
                    87
                } else {
                    image.offset(b, 16)?;
                    0
                }
            }
            ("advapi32.dll", "EventEnabled" | "EventProviderEnabled") => 0,
            (
                "advapi32.dll",
                "CryptAcquireContextA"
                | "CryptAcquireContextW"
                | "CryptCreateHash"
                | "CryptHashData"
                | "CryptGetHashParam"
                | "CryptDestroyHash"
                | "CryptGenRandom"
                | "CryptReleaseContext"
                | "CryptContextAddRef",
            ) => self.provider(function, cpu, image)?,
            ("advapi32.dll", "SystemFunction036" | "RtlGenRandom") => {
                self.random_bytes(image, a, b as u32)?;
                1
            }
            ("bcrypt.dll" | "bcryptprimitives.dll", "BCryptGenRandom")
                if a == 0 && cpu.gpr[9] as u32 == 2 =>
            {
                self.random_bytes(image, b, cpu.gpr[8] as u32)?;
                0
            }
            ("ole32.dll", "CoCreateGuid") | ("rpcrt4.dll", "UuidCreate") => {
                self.random_bytes(image, a, 16)?;
                let p = image.writable(a, 16)?;
                image.mem[p + 7] = (image.mem[p + 7] & 15) | 0x40;
                image.mem[p + 8] = (image.mem[p + 8] & 63) | 0x80;
                0
            }
            ("ole32.dll", "PropVariantClear") => self.clear_variant(image, a)?,
            ("ole32.dll", op) if op.starts_with("Audio::") => self.audio_call(op, cpu, image)?,
            ("ole32.dll", "CoCreateInstance") if dinput::class(image, a) => {
                self.dinput_instance(cpu, image)
            }
            ("ole32.dll", "CoCreateInstance") if b == 0 => {
                let class = image.offset(a, 16)?;
                image.offset(cpu.gpr[9], 16)?;
                let audio = image.mem[class..class + 16] == audio::CLASS;
                let direct_sound = dsound::class(&image.mem[class..class + 16]);
                let direct_show = dshow::class(&image.mem[class..class + 16]);
                if trace && !audio && !direct_sound && !direct_show {
                    eprintln!("unregistered class {:02x?}", &image.mem[class..class + 16])
                }
                let out = image.read64(cpu.gpr[4] + 40)?;
                image.put64(out, 0)?;
                if self.apartment_kind().is_none() {
                    0x800401f0
                } else if audio {
                    self.audio_enumerator(image, cpu.gpr[8] as u32, cpu.gpr[9], out)?
                } else if direct_sound {
                    self.dsound_instance(image, a, cpu.gpr[8] as u32, cpu.gpr[9], out)
                } else if direct_show {
                    self.dshow_instance(image, a, cpu.gpr[8] as u32, cpu.gpr[9], out)
                } else {
                    0x80040154
                }
            }
            (
                "advapi32.dll",
                "ConvertStringSecurityDescriptorToSecurityDescriptorW"
                | "ConvertStringSecurityDescriptorToSecurityDescriptorA",
            ) => self.convert_descriptor(image, cpu, wide)?,
            ("advapi32.dll", "BuildExplicitAccessWithNameW" | "BuildExplicitAccessWithNameA") => {
                let inherit = image.read64(cpu.gpr[4] + 40)? as u32;
                let p = image.writable(a, 48)?;
                image.mem[p..p + 48].fill(0);
                for (off, value) in [
                    (0, cpu.gpr[8] as u32),
                    (4, cpu.gpr[9] as u32),
                    (8, inherit),
                    (28, 1),
                ] {
                    image.mem[p + off..p + off + 4].copy_from_slice(&value.to_le_bytes());
                }
                image.put64(a + 40, b)?;
                0
            }
            ("advapi32.dll", "BuildSecurityDescriptorW" | "BuildSecurityDescriptorA") => {
                self.build_descriptor(image, cpu, wide)?
            }
            ("secur32.dll" | "sspicli.dll", "GetUserNameExA" | "GetUserNameExW") => {
                if a as u32 == 2 {
                    let success = guest_name(image, b, cpu.gpr[8], r"BLACK\Player", wide, false)?;
                    if success == 0 {
                        set_error(image, 234)?;
                    }
                    success
                } else {
                    set_error(image, 1332)?;
                    0
                }
            }
            ("advapi32.dll", "OpenProcessToken") => {
                if a != u64::MAX || b as u32 != 8 {
                    set_error(image, 5)?;
                    0
                } else if self.process_tokens == u64::MAX {
                    set_error(image, 8)?;
                    0
                } else {
                    let index = self.process_tokens.trailing_ones();
                    image.put64(cpu.gpr[8], 0xfe0000 + index as u64)?;
                    self.process_tokens |= 1 << index;
                    1
                }
            }
            ("advapi32.dll", "GetTokenInformation") => self.token_information(image, cpu)?,
            ("advapi32.dll", "GetSidSubAuthority") => {
                let p = image.offset(a, 8)?;
                if b as u32 >= image.mem[p + 1] as u32 {
                    0
                } else {
                    let offset = 8 + (b as u32 as u64) * 4;
                    image.offset(a, offset as usize + 4)?;
                    a + offset
                }
            }
            ("advapi32.dll", "GetUserNameA" | "GetUserNameW") => {
                guest_name(image, a, b, "Player", wide, true)?
            }
            (
                "ntdll.dll",
                "RtlInitAnsiString"
                | "RtlInitString"
                | "RtlInitUnicodeString"
                | "RtlAnsiStringToUnicodeString"
                | "RtlUnicodeStringToAnsiString"
                | "RtlFreeUnicodeString"
                | "RtlFreeAnsiString",
            ) => self.counted_string(function, image, cpu)?,
            ("ntdll.dll", "RtlVerifyVersionInfo") => {
                verify_version(image, a, b as u32, cpu.gpr[8], true)?
            }
            ("ntdll.dll", "RtlGetVersion") => {
                if version_info(image, a, true)? {
                    0
                } else {
                    0xc000000d
                }
            }
            ("ntdll.dll", "NtSetInformationThread") => 0xc0000002,
            ("winhttp.dll", _) => self.http.call(function, cpu, image)?,
            ("iphlpapi.dll" | "ws2_32.dll" | "secur32.dll" | "security.dll", _) => {
                self.network(dll, function, cpu, image)?
            }
            ("dwmapi.dll", "DwmSetWindowAttribute") => self.windows.set_dwm_attribute(cpu, image),
            ("dwmapi.dll", "DwmGetWindowAttribute") => self.windows.dwm_attribute(cpu, image),
            (
                "user32.dll",
                "OpenClipboard"
                | "CloseClipboard"
                | "EmptyClipboard"
                | "SetClipboardData"
                | "GetClipboardData"
                | "IsClipboardFormatAvailable"
                | "GetClipboardSequenceNumber"
                | "GetClipboardOwner"
                | "GetOpenClipboardWindow"
                | "CountClipboardFormats"
                | "EnumClipboardFormats"
                | "GetPriorityClipboardFormat"
                | "RegisterClipboardFormatW"
                | "RegisterClipboardFormatA"
                | "GetClipboardFormatNameA"
                | "GetClipboardFormatNameW",
            ) => self.clipboard_call(function, cpu, image)?,
            ("user32.dll", "GetDesktopWindow") => DESKTOP_HWND,
            ("user32.dll", "GetDpiForSystem") => 96,
            ("user32.dll", "wsprintfA" | "wsprintfW" | "wvsprintfA" | "wvsprintfW") => {
                wsprintf::format(
                    image,
                    cpu,
                    function.ends_with('W'),
                    function.starts_with("wv"),
                )?
            }
            ("user32.dll", "MessageBoxW" | "MessageBoxA") => {
                return Err(format!("{name}: {:?}", string(image, b, wide)?));
            }
            (
                "gdi32.dll",
                "CreateDCW"
                | "CreateDCA"
                | "DeleteDC"
                | "GetDeviceCaps"
                | "GetStockObject"
                | "GetObjectType"
                | "GetCurrentObject"
                | "CreateFontIndirectW"
                | "GetTextExtentPointW"
                | "GetTextExtentPoint32W"
                | "GetBkMode"
                | "GetBkColor"
                | "SetBkColor"
                | "GetTextColor"
                | "SetPixel"
                | "SetPixelV"
                | "GetPixel"
                | "PatBlt"
                | "CreateFontW"
                | "GetObjectA"
                | "GetObjectW"
                | "CreateBitmap"
                | "CreateBitmapIndirect"
                | "SetDCBrushColor"
                | "GetDCBrushColor"
                | "GetDIBits"
                | "CreateSolidBrush"
                | "CreateRectRgn"
                | "CreateRectRgnIndirect"
                | "SetRectRgn"
                | "OffsetRgn"
                | "CombineRgn"
                | "GetRgnBox"
                | "PtInRegion"
                | "RectInRegion"
                | "EqualRgn"
                | "GetRegionData"
                | "ExtCreateRegion"
                | "FillRgn"
                | "PaintRgn"
                | "InvertRgn"
                | "DeleteObject"
                | "CreateCompatibleDC"
                | "CreateCompatibleBitmap"
                | "SelectObject"
                | "SetTextColor"
                | "SetBkMode"
                | "BitBlt"
                | "StretchBlt"
                | "GetStretchBltMode"
                | "SetStretchBltMode"
                | "GetBrushOrgEx"
                | "SetBrushOrgEx"
                | "AddFontMemResourceEx"
                | "RemoveFontMemResourceEx",
            ) => self.window(function, cpu, image)?,
            (
                "winmm.dll",
                "waveInGetNumDevs"
                | "waveInGetDevCapsA"
                | "waveInGetDevCapsW"
                | "waveInGetErrorTextA"
                | "waveInGetErrorTextW"
                | "waveOutGetErrorTextA"
                | "waveOutGetErrorTextW"
                | "waveInOpen"
                | "waveInClose"
                | "waveInPrepareHeader"
                | "waveInUnprepareHeader"
                | "waveInAddBuffer"
                | "waveInStart"
                | "waveInStop"
                | "waveInReset"
                | "waveInGetID"
                | "waveInGetPosition",
            ) => audio::winmm::wave_query(function, cpu, image)?,
            (
                "winmm.dll",
                "waveOutOpen"
                | "waveOutGetNumDevs"
                | "waveOutGetDevCapsA"
                | "waveOutGetDevCapsW"
                | "waveOutClose"
                | "waveOutPrepareHeader"
                | "waveOutUnprepareHeader"
                | "waveOutWrite"
                | "waveOutReset"
                | "waveOutPause"
                | "waveOutRestart"
                | "waveOutGetID"
                | "waveOutGetPosition",
            ) => self.wave_out(function, cpu, image)?,
            ("winmm.dll", "timeGetTime") => self.clock.elapsed().as_millis() as u32 as u64,
            ("winmm.dll", "timeGetDevCaps") => {
                if a == 0 || (b as u32) < 8 {
                    97
                } else {
                    image.put64(a, 1 | (1000 << 32))?;
                    0
                }
            }
            ("winmm.dll", "timeBeginPeriod" | "timeEndPeriod") => {
                let period = a as u32;
                if !(1..=1000).contains(&period) {
                    97
                } else if function == "timeBeginPeriod" {
                    let n = self.periods.entry(period).or_default();
                    *n = n.saturating_add(1);
                    0
                } else if let Some(n) = self.periods.get_mut(&period)
                    && *n > 0
                {
                    *n -= 1;
                    0
                } else {
                    97
                }
            }
            ("imm32.dll", "ImmDisableIME") => {
                u64::from(matches!(a as u32, 0 | u32::MAX) || a as u32 == image.tid)
            }
            ("imm32.dll", _) => self
                .windows
                .imm(function, cpu, image)?
                .ok_or_else(|| format!("import {name} from {ret:#x}"))?,
            (
                "crypt32.dll",
                "CryptVerifyMessageSignature"
                | "CertGetNameStringA"
                | "CertGetNameStringW"
                | "CertGetEnhancedKeyUsage"
                | "CertVerifyTimeValidity"
                | "CertFreeCertificateContext"
                | "CertOpenStore"
                | "CertAddStoreToCollection"
                | "CertCloseStore"
                | "CryptDecodeObject"
                | "CryptMemAlloc"
                | "CryptMemFree",
            ) => self.crypt(function, cpu, image)?,
            (
                "imagehlp.dll",
                "ImageEnumerateCertificates"
                | "ImageGetCertificateHeader"
                | "ImageGetCertificateData",
            ) => self.certificate(function, cpu, image, source)?,
            ("wintrust.dll", "WinVerifyTrust" | "WinVerifyTrustEx") => {
                self.win_verify_trust(image, a, b, cpu.gpr[8], source)?
            }
            (
                "wintrust.dll",
                "WTHelperProvDataFromStateData"
                | "WTHelperGetProvSignerFromChain"
                | "WTHelperGetProvCertFromChain",
            ) => self.trust_helper(function, cpu),
            ("hid.dll", "HidD_GetHidGuid") => {
                let p = image.writable(a, 16)?;
                image.mem[p..p + 16].copy_from_slice(&xinput::hid::GUID);
                0
            }
            (
                "setupapi.dll",
                "SetupDiGetClassDevsA"
                | "SetupDiGetClassDevsW"
                | "SetupDiEnumDeviceInfo"
                | "SetupDiEnumDeviceInterfaces"
                | "SetupDiGetDeviceInterfaceDetailA"
                | "SetupDiGetDeviceInterfaceDetailW"
                | "SetupDiGetDeviceRegistryPropertyW"
                | "SetupDiGetDeviceRegistryPropertyA"
                | "SetupDiGetDeviceInstanceIdW"
                | "SetupDiGetDeviceInstanceIdA"
                | "SetupDiDestroyDeviceInfoList",
            ) => self.setup_api(function, cpu, image)?,
            (
                "user32.dll",
                "GetRawInputDeviceList" | "GetRawInputDeviceInfoA" | "GetRawInputDeviceInfoW",
            ) => self.raw_controllers(function, cpu, image)?,
            ("hid.dll", op) => self.hid_api(op, cpu, image)?,
            ("user32.dll", op) => self.window(op, cpu, image)?,
            ("baselib.dll", op) => {
                if !self.sync.native_baselib && self.guest_import(image, dll, op, trace)? {
                    return Ok(());
                }
                self.sync.native_baselib = true;
                self.sync.baselib(op, a, b as u32, image.tid)?
            }
            _ if self.guest_import(image, dll, function, trace)? => return Ok(()),
            _ => return Err(format!("import {name} from {ret:#x}")),
        };
        if trace
            && matches!(
                function,
                "CreateNamedPipeW"
                    | "CreateNamedPipeA"
                    | "CreateProcessW"
                    | "CreateProcessA"
                    | "BuildSecurityDescriptorW"
                    | "BuildSecurityDescriptorA"
                    | "ConvertStringSecurityDescriptorToSecurityDescriptorW"
            )
        {
            eprintln!("compat {function} status={result:#x}");
        }
        cpu.gpr[0] = result;
        cpu.gpr[4] += 8;
        Ok(())
    }
}
const DESKTOP_HWND: u64 = 0x00bb_0001;
pub(crate) const DISPLAY_MONITOR: u64 = 0x00bb_0002;
#[derive(Clone, Copy, Debug, PartialEq)]
struct DesktopMode {
    width: u32,
    height: u32,
    hz: u32,
}

fn desktop_mode(value: &str) -> Option<DesktopMode> {
    let (extent, hz) = value.split_once('@')?;
    let (w, h) = extent.split_once('x')?;
    fn number(text: &str, min: u32, max: u32) -> Option<u32> {
        if !text.as_bytes().iter().all(u8::is_ascii_digit) || text.starts_with('0') {
            return None;
        }
        text.parse().ok().filter(|v| (min..=max).contains(v))
    }
    Some(DesktopMode {
        width: number(w, 320, 4096)?,
        height: number(h, 200, 4096)?,
        hz: number(hz, 24, 360)?,
    })
}

static DESKTOP_MODE: std::sync::LazyLock<DesktopMode> = std::sync::LazyLock::new(|| {
    std::env::var("BLACK_DISPLAY_MODE")
        .ok()
        .and_then(|s| desktop_mode(&s))
        .unwrap_or(DesktopMode {
            width: 1920,
            height: 1080,
            hz: 60,
        })
});

#[test]
fn desktop_modes_bound_guest_extents_and_signal_rate() {
    assert_eq!(
        desktop_mode("3040x1904@165"),
        Some(DesktopMode {
            width: 3040,
            height: 1904,
            hz: 165
        })
    );
    for bad in [
        "",
        "4097x1080@120",
        "3040x4097@165",
        "800x600",
        "1024x768@361",
        "640x480@0",
        "0x600@60",
        "1024x0800@60",
        "320x200@+24",
        "640x480@60 ",
    ] {
        assert!(desktop_mode(bad).is_none(), "{bad}");
    }
}

fn bounded_string(image: &mut Image, cpu: &Cpu, op: &str) -> Result<u64> {
    let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
    let step = if op.starts_with("wcs") { 2 } else { 1 };
    let count = if op.as_bytes()[3] == b'n' {
        d as usize
    } else {
        usize::MAX - 1
    };
    let fail = |img: &mut Image, code: u32| -> Result<u64> {
        let p = img.writable(img.teb + 0x6050, 4)?;
        img.mem[p..p + 4].copy_from_slice(&code.to_le_bytes());
        Ok(code as u64)
    };
    if count == 0 && a == 0 && b == 0 {
        return Ok(0);
    }
    if a == 0 || b == 0 || b > 1 << 24 {
        return fail(image, 22);
    }
    let cap = b as usize;
    let dst = image.writable(a, cap * step)?;
    let length = |bytes: &[u8]| {
        bytes
            .chunks_exact(step)
            .position(|x| x.iter().all(|&c| c == 0))
    };
    let offset = if op.ends_with("cat_s") {
        length(&image.mem[dst..dst + cap * step]).unwrap_or(cap)
    } else {
        0
    };
    if offset == cap || c == 0 && count != 0 {
        image.mem[dst..dst + step].fill(0);
        return fail(image, 22);
    }
    let room = cap - offset;
    let mut status = 0;
    let mut n = 0;
    let start = dst + offset * step;
    if count != 0 {
        let src = image.offset(c, step)?;
        let max = count.min(room);
        let end = (src + max * step).min(image.mem.len());
        let term = length(&image.mem[src..end]);
        n = term.unwrap_or(max);
        image.offset(c, (n + usize::from(term.is_some())) * step)?;
        if n == room {
            if count != usize::MAX {
                image.mem[dst..dst + step].fill(0);
                return fail(image, 34);
            }
            status = 80;
            n -= 1;
        }
        image.mem.copy_within(src..src + n * step, start);
    }
    image.mem[start + n * step..start + (n + 1) * step].fill(0);
    Ok(status)
}

fn secure_convert(img: &mut Image, cpu: &Cpu, wide: bool) -> Result<u64> {
    let [out, dst, cap, src] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
    let count = img.read64(cpu.gpr[4] + 40)?;
    let step = if wide { 2 } else { 1 };
    if out != 0 {
        img.put64(out, 0)?;
    }
    if (dst == 0) != (cap == 0) || src == 0 || cap > i32::MAX as u64 {
        let p = img.writable(img.teb + 0x6050, 4)?;
        img.mem[p..p + 4].copy_from_slice(&22u32.to_le_bytes());
        return Ok(22);
    }
    let n = crt_convert(img, dst, src, count.min(cap) as usize, wide)?;
    let mut stored = n;
    let mut status = 0;
    if dst != 0 {
        if n == u64::MAX || n >= cap && count != u64::MAX {
            let q = img.writable(dst, step)?;
            img.mem[q..q + step].fill(0);
            if n == u64::MAX {
                return Ok(42);
            }
            let p = img.writable(img.teb + 0x6050, 4)?;
            img.mem[p..p + 4].copy_from_slice(&34u32.to_le_bytes());
            return Ok(34);
        }
        if n == cap {
            stored -= 1;
            status = 80;
        }
        let q = img.writable(dst, (stored as usize + 1) * step)? + stored as usize * step;
        img.mem[q..q + step].fill(0);
    } else if n == u64::MAX {
        return Ok(42);
    }
    if out != 0 {
        img.put64(out, stored + 1)?;
    }
    Ok(status)
}

fn crt_convert(img: &mut Image, dst: u64, src: u64, cap: usize, wide: bool) -> Result<u64> {
    let limit = if dst == 0 { usize::MAX } else { cap };
    if limit == 0 {
        return Ok(0);
    }
    let (step, width) = if wide { (1, 2) } else { (2, 1) };
    let p = img.offset(src, step)?;
    let data = &img.mem[p..];
    let mut n = 0;
    for unit in data.chunks_exact(step).take(limit.min(1 << 24)) {
        if !wide && unit[1] != 0 {
            let errno = img.writable(img.teb + 0x6050, 4)?;
            img.mem[errno..errno + 4].copy_from_slice(&42u32.to_le_bytes());
            return Ok(u64::MAX);
        }
        if unit[0] == 0 {
            break;
        }
        n += 1;
    }
    let count = n + usize::from(n < limit);
    if n == 1 << 24 && n < limit {
        return Err("CRT conversion length".into());
    }
    img.offset(src, count * step)?;
    if dst != 0 {
        let q = img.writable(dst, count * width)?;
        for i in 0..count {
            img.mem[q + i * width] = img.mem[p + i * step];
            if wide {
                img.mem[q + i * 2 + 1] = 0;
            }
        }
    }
    Ok(n as u64)
}
const CP1252: [u16; 32] = [
    0x20ac, 0x81, 0x201a, 0x192, 0x201e, 0x2026, 0x2020, 0x2021, 0x2c6, 0x2030, 0x160, 0x2039,
    0x152, 0x8d, 0x17d, 0x8f, 0x90, 0x2018, 0x2019, 0x201c, 0x201d, 0x2022, 0x2013, 0x2014, 0x2dc,
    0x2122, 0x161, 0x203a, 0x153, 0x9d, 0x17e, 0x178,
];
fn cp1252_decode(c: u8) -> u16 {
    if (128..160).contains(&c) {
        CP1252[c as usize - 128]
    } else {
        c as u16
    }
}
fn cp1252_encode(c: u16) -> Option<u8> {
    if c < 128 || (160..256).contains(&c) {
        Some(c as u8)
    } else {
        CP1252.iter().position(|&v| v == c).map(|i| 128 + i as u8)
    }
}
fn convert(img: &mut Image, cpu: &Cpu, to_wide: bool) -> Result<u64> {
    let cp = cpu.gpr[1] as u32;
    if !matches!(cp, 0 | 1252 | 65001) {
        set_error(img, 87)?;
        return Ok(0);
    }
    let input = cpu.gpr[8];
    let count = cpu.gpr[9] as i32;
    let stack = cpu.gpr[4];
    let out = img.read64(stack + 40)?;
    let cap = img.read64(stack + 48)? as u32 as usize;
    if input == 0
        || count == 0
        || !(-1..=1 << 20).contains(&count)
        || cap > i32::MAX as usize
        || cap != 0 && (out == 0 || out == input)
    {
        set_error(img, 87)?;
        return Ok(0);
    }
    let n = if count == -1 {
        string(img, input, !to_wide)?.encode_utf16().count() + 1
    } else {
        count as usize
    };
    let size = if to_wide { n } else { 2 * n };
    let Ok(p) = img.offset(input, size) else {
        set_error(img, 998)?;
        return Ok(0);
    };
    let bytes = &img.mem[p..p + size];
    let mut defaulted = false;
    let data: Vec<u8> = if to_wide {
        let chars: Vec<u16> = if cp == 65001 {
            String::from_utf8_lossy(bytes).encode_utf16().collect()
        } else {
            bytes.iter().map(|&c| cp1252_decode(c)).collect()
        };
        chars.into_iter().flat_map(u16::to_le_bytes).collect()
    } else {
        let chars = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes([b[0], b[1]]));
        if cp == 65001 {
            String::from_utf16_lossy(&chars.collect::<Vec<_>>()).into_bytes()
        } else {
            chars
                .map(|c| {
                    cp1252_encode(c).unwrap_or_else(|| {
                        defaulted = true;
                        b'?'
                    })
                })
                .collect()
        }
    };
    let units = if to_wide { data.len() / 2 } else { data.len() };
    if cap > 0 {
        if cap < units {
            set_error(img, 122)?;
            return Ok(0);
        }
        let p = img.writable(out, data.len())?;
        img.mem[p..p + data.len()].copy_from_slice(&data);
    }
    if !to_wide {
        let used = img.read64(stack + 64)?;
        if used != 0 {
            let p = img.writable(used, 4)?;
            img.mem[p..p + 4].copy_from_slice(&(defaulted as u32).to_le_bytes())
        }
    }
    Ok(units as u64)
}
fn guest_name(
    img: &mut Image,
    ptr: u64,
    count: u64,
    text: &str,
    wide: bool,
    include_null: bool,
) -> Result<u64> {
    let size = img.writable(count, 4)?;
    let cap = u32::from_le_bytes(img.mem[size..size + 4].try_into().unwrap());
    let len = text.len() as u32;
    let needed = if cap <= len || include_null {
        len + 1
    } else {
        len
    };
    img.mem[size..size + 4].copy_from_slice(&needed.to_le_bytes());
    if cap <= len {
        set_error(img, if include_null { 122 } else { 111 })?;
        return Ok(0);
    }
    let step = if wide { 2 } else { 1 };
    let p = img.writable(ptr, (text.len() + 1) * step)?;
    for (i, byte) in text.bytes().chain([0]).enumerate() {
        let start = p + i * step;
        img.mem[start] = byte;
        if wide {
            img.mem[start + 1] = 0
        }
    }
    Ok(1)
}
pub(crate) fn set_error(img: &mut Image, code: u32) -> Result<()> {
    let ptr = img.writable(img.teb + 0x68, 4)?;
    img.mem[ptr..ptr + 4].copy_from_slice(&code.to_le_bytes());
    Ok(())
}

pub(crate) fn logical_processors() -> u32 {
    processor::count()
}

fn file_time(data: &[u8; 16]) -> Option<u64> {
    let [year, month, _, day, hour, min, sec, ms] =
        std::array::from_fn(|i| u16::from_le_bytes([data[i * 2], data[i * 2 + 1]]) as u64);
    if !(1601..=30827).contains(&year)
        || !(1..=12).contains(&month)
        || day == 0
        || hour >= 24
        || min >= 60
        || sec >= 60
        || ms >= 1000
    {
        return None;
    }
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let months = [
        31,
        28 + u64::from(leap),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let m = month as usize - 1;
    if day > months[m] {
        return None;
    }
    let y = year - 1601;
    let days = 365 * y + y / 4 - y / 100 + y / 400 + months[..m].iter().sum::<u64>() + day - 1;
    Some(((((days * 24 + hour) * 60 + min) * 60 + sec) * 1000 + ms) * 10000)
}

#[test]
fn windows_clock_epochs_and_leap_days() {
    let date = |year: u16, month: u8, day: u8| {
        let mut bytes = [0u8; 16];
        bytes[..2].copy_from_slice(&year.to_le_bytes());
        bytes[2] = month;
        bytes[6] = day;
        file_time(&bytes)
    };
    assert_eq!(date(1601, 1, 1), Some(0));
    assert_eq!(date(1970, 1, 1), Some(116444736000000000));
    assert_eq!(date(1900, 2, 29), None);
    for (year, month, day, weekday) in [
        (1601, 1, 1, 1),
        (1900, 3, 1, 4),
        (1970, 1, 1, 4),
        (2000, 2, 29, 2),
        (2100, 3, 1, 1),
        (2400, 12, 31, 0),
    ] {
        let ticks = date(year, month, day).unwrap();
        assert_eq!(
            time::system_time(ticks + 863_999_999_999),
            Some([year, month as u16, weekday, day as u16, 23, 59, 59, 999])
        );
    }
    assert_eq!(time::system_time(1 << 63), None);
    assert_eq!(
        date(2000, 3, 1).unwrap() - date(2000, 2, 29).unwrap(),
        864000000000
    );
}

fn guest_path(path: &str) -> Result<String> {
    paths::full(r"C:\", path).map(paths::key)
}

#[test]
fn paths_stay_in_virtual_drive() {
    assert_eq!(
        guest_path(r"C:\Users\..\Documents\."),
        Ok(r"c:\documents".into())
    );
    assert_eq!(guest_path("..//Game.exe"), Ok(r"c:\game.exe".into()));
    assert!(guest_path(r"\\server\share").is_err());
    assert!(guest_path(r"D:\Other").is_err());
}

#[cfg(not(target_os = "android"))]
impl System {
    pub fn next_event(&self) -> Result<Option<(i32, Vec<u8>)>> {
        Err("Steam session requires Android".into())
    }
    pub fn steam_result(&self, _: u64, _: i32, _: u32) -> Result<(Vec<u8>, bool)> {
        Err("Steam session requires Android".into())
    }
}

#[test]
fn heap_reuses_size_classes_without_aliasing_live_buffers() {
    let mut guest = crate::tests::vm(&[0xc3]);
    let img = &mut guest.image;
    let mut sys = System::new(img);
    let p = sys.alloc(img, 0).unwrap();
    let q = sys.alloc(img, 12).unwrap();
    assert_ne!(p, q);
    img.put64(q, 42).unwrap();
    assert_eq!(sys.free(q), Some(12));
    assert_eq!(sys.free(q), None);
    assert_eq!(sys.alloc(img, 9).unwrap(), q);
    assert_eq!(img.read64(q), Ok(0));
    let large = sys.alloc(img, (2 << 20) + 1).unwrap();
    assert_eq!(img.windows.len(), 1);
    img.put64(large, 42).unwrap();
    assert!(sys.free(large).is_some());
    assert_eq!(sys.alloc(img, (2 << 20) + 25).unwrap(), large);
    assert_eq!(img.read64(large), Ok(0));
    assert_eq!(img.windows.len(), 1);
    assert!(sys.alloc(img, u64::MAX).is_err());
}

fn verify_version(image: &Image, addr: u64, mask: u32, conditions: u64, wide: bool) -> Result<u64> {
    let base = if wide { 276 } else { 148 };
    let p = image.offset(addr, base + 8)?;
    let data = &image.mem[p..p + base + 8];
    let u32at = |n: usize| u32::from_le_bytes(data[n..n + 4].try_into().unwrap());
    let u16at = |n: usize| u16::from_le_bytes(data[n..n + 2].try_into().unwrap()) as u32;
    if mask == 0 || mask > 255 || u32at(0) != base as u32 + 8 {
        return Ok(0xc000000d);
    }
    let mut settled = false;
    let requested = [
        u32at(8),
        u32at(4),
        u32at(12),
        u32at(16),
        u16at(base + 2),
        u16at(base),
        u16at(base + 4),
        data[base + 6] as u32,
    ];
    let actual = [0, 10, 19045, 2, 0, 0, 0, 1];
    let order = [1, 0, 5, 4, 2, 3, 6, 7];
    for (i, &bit) in order.iter().enumerate() {
        if mask & (1 << bit) == 0 || i < 4 && settled {
            continue;
        }
        let op = (conditions >> (bit * 3)) & 7;
        let (x, y) = (actual[bit], requested[bit]);
        if i < 4 && x == y && order[i + 1..4].iter().any(|j| mask & (1 << j) != 0) {
            continue;
        }
        if i < 4 && x != y {
            settled = true
        }
        let pass = match op {
            1 => x == y,
            2 => x > y,
            3 => x >= y,
            4 => x < y,
            5 => x <= y,
            6 if bit == 6 => x & y == y,
            7 if bit == 6 => y == 0 || x & y != 0,
            _ => {
                return Ok(0xc000000d);
            }
        };
        if !pass {
            return Ok(0xc0000059);
        }
    }
    Ok(0)
}
fn version_info(image: &mut Image, addr: u64, wide: bool) -> Result<bool> {
    let offset = image.offset(addr, 4)?;
    let size = u32::from_le_bytes(image.mem[offset..offset + 4].try_into().unwrap()) as usize;
    let base = if wide { 276 } else { 148 };
    if size != base && size != base + 8 {
        return Ok(false);
    }
    let p = image.writable(addr, size)?;
    image.mem[p + 4..p + size].fill(0);
    image.put64(addr + 4, 10)?;
    image.put64(addr + 12, 19045 | (2u64 << 32))?;
    if size > base {
        image.mem[p + base + 6] = 1;
    }
    Ok(true)
}

#[test]
fn c_collation_preserves_unsigned_bytes_and_validates_the_guest_span() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let end = img.base + img.main_len as u64;
    let p = end - 8;
    let q = img.stack - 512;
    img.put64(p, 0x00ff_7f65_6400_8041).unwrap();
    img.put64(q, 0xff00_ffff_ff00_8041).unwrap();
    for module in [
        "msvcrt.dll",
        "ucrtbase.dll",
        "api-ms-win-crt-string-l1-1-0.dll",
    ] {
        let name = format!("{module}!strcoll");
        for (a, b, expected) in [
            (p, q, 0),
            (p + 1, p, 63),
            (p, p + 1, -63),
            (0, q, i32::MAX),
            (p, 0, i32::MAX),
        ] {
            let mut cpu = Cpu::default();
            cpu.gpr[4] = img.stack - 128;
            cpu.gpr[1] = a;
            cpu.gpr[2] = b;
            img.put64(img.teb + 0x6050, 7).unwrap();
            sys.call(&name, &mut cpu, &mut img, false, b"").unwrap();
            assert_eq!(cpu.gpr[0] as i32, expected);
            assert_eq!(
                img.read64(img.teb + 0x6050),
                Ok(if a == 0 || b == 0 { 22 } else { 7 })
            );
        }
    }
    img.put64(p, 0x4847464544434241).unwrap();
    img.put64(q, 0x6867666564636261).unwrap();
    assert_eq!(byte_compare(&img, "_strnicmp", p, q, 8), Ok(0));
    assert_eq!(byte_compare(&img, "strncmp", p, p, 8), Ok(0));
    assert_eq!(byte_compare(&img, "memcmp", p, q, 8).unwrap() as i32, -32);
    assert!(byte_compare(&img, "strcoll", p, p, 0).is_err());
    assert!(byte_compare(&img, "memcmp", p, p, 9).is_err());
}

#[test]
fn registry_api_sets_share_the_win32_dispatcher() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let mut cpu = Cpu::default();
    cpu.gpr[4] = img.stack - 128;
    cpu.gpr[1] = 0x80000002;
    cpu.gpr[2] = img.stack - 512;
    img.put64(cpu.gpr[2], 0x420041).unwrap();
    img.put64(cpu.gpr[4] + 40, img.stack - 32).unwrap();
    for (contract, host) in [
        ("api-ms-win-core-registry-l1-1-0.dll", "advapi32.dll"),
        ("api-ms-win-eventing-provider-l1-1-0.dll", "advapi32.dll"),
        ("api-ms-win-core-com-l1-1-0.dll", "ole32.dll"),
        ("api-ms-win-core-version-l1-1-1.dll", "version.dll"),
        ("api-ms-win-core-synch-l1-1-0.dll", "kernelbase.dll"),
    ] {
        assert_eq!(sys.module(contract), sys.module(host));
    }
    for module in ["api-ms-win-core-registry-l1-1-0.dll", "advapi32.dll"] {
        sys.call(
            &format!("{module}!RegOpenKeyExW"),
            &mut cpu,
            &mut img,
            false,
            b"",
        )
        .unwrap();
        assert_eq!(cpu.gpr[0], 2);
        cpu.gpr[4] -= 8;
    }
}

#[test]
fn per_thread_crt_random_and_disabled_etw_sessions() {
    let mut vm = crate::tests::vm(&[0xc3]);
    let img = &mut vm.image;
    let mut sys = System::new(img);
    let base = img.stack - 1024;
    let call = |sys: &mut System, img: &mut Image, name: &str, a: u64, b: u64, d: u64| {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = base;
        cpu.gpr[1] = a;
        cpu.gpr[2] = b;
        cpu.gpr[9] = d;
        sys.call(name, &mut cpu, img, false, b"").unwrap();
        cpu.gpr[0]
    };
    let rand = "ucrtbase.dll!rand";
    let first = img.tid;
    assert_eq!(call(&mut sys, img, rand, 0, 0, 0), 41);
    img.tid = first + 1;
    assert_eq!(call(&mut sys, img, rand, 0, 0, 0), 41);
    img.tid = first;
    let secure = "api-ms-win-crt-utility-l1-1-0.dll!rand_s";
    assert_eq!(call(&mut sys, img, secure, 0, 0, 0), 22);
    assert_eq!(img.read64(img.teb + 0x6050).unwrap() as u32, 22);
    img.put64(base + 80, u64::MAX).unwrap();
    assert_eq!(call(&mut sys, img, secure, base + 82, 0, 0), 0);
    assert_eq!(
        img.read64(base + 80).unwrap() & 0xffff00000000ffff,
        0xffff00000000ffff
    );
    assert!(sys.random.is_some());
    assert_eq!(call(&mut sys, img, rand, 0, 0, 0), 18467);
    call(&mut sys, img, "msvcrt.dll!srand", 1, 0, 0);
    assert_eq!(call(&mut sys, img, rand, 0, 0, 0), 41);
    let register = "api-ms-win-eventing-provider-l1-1-0.dll!EventRegister";
    assert_eq!(call(&mut sys, img, register, 0, 0, base + 256), 87);
    assert_eq!(call(&mut sys, img, register, base + 128, 0, base + 256), 0);
    let handle = img.read64(base + 256).unwrap();
    assert_ne!(handle, 0);
    assert_eq!(
        call(
            &mut sys,
            img,
            "advapi32.dll!EventEnabled",
            handle,
            base + 128,
            0
        ),
        0
    );
    assert_eq!(
        call(
            &mut sys,
            img,
            "advapi32.dll!EventWrite",
            handle,
            base + 128,
            0
        ),
        0
    );
    assert_eq!(
        call(&mut sys, img, "advapi32.dll!EventUnregister", handle, 0, 0),
        0
    );
    assert_eq!(
        call(
            &mut sys,
            img,
            "advapi32.dll!EventWrite",
            handle,
            base + 128,
            0
        ),
        6
    );
}
