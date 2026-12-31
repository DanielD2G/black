#[cfg(all(black_mac_vulkan, feature = "lab", feature = "apk"))]
pub use d3d11::lab::mac_lab_receiver;
mod api_set;
pub(crate) use api_set::api_set_host;
mod audio;
pub(crate) use audio::packets;
mod automation;
mod baselib_loader;
#[cfg(all(not(feature = "apk"), any(target_os = "android", black_mac_vulkan)))]
mod capture;
mod char_step;
mod com;
mod compare;
mod console;
mod content;
pub(crate) mod convert;
mod counted;
mod crt_startup;
mod ctype;
pub(crate) use ctype::{byte_classify, byte_import};
mod crypt;
#[cfg(any(target_os = "android", black_mac_vulkan))]
pub(crate) mod d3d11;
#[cfg(any(target_os = "android", black_mac_vulkan))]
pub(crate) mod d3d12;
#[cfg(any(target_os = "android", black_mac_vulkan))]
pub(crate) const DESCRIPTOR_BYTES12: u64 = 64;
mod d3d9;
mod ddraw;
mod descriptor;
mod dinput;
#[cfg(any(black_steam, test))]
mod discovery;
pub(crate) mod dll;
mod dshow;
mod dsound;
#[cfg(any(target_os = "android", black_mac_vulkan))]
mod dxgi;
mod eh4;
mod environment;
mod exception;
#[cfg(test)]
pub(crate) use exception::test_throw;
mod fibers;
pub(crate) mod files;
pub(crate) use fibers::FIBER_RETURN;
mod administration;
mod float;
#[cfg(any(target_os = "android", black_mac_vulkan))]
mod frame12;
pub(crate) mod glance;
mod global;
mod guid;
pub(crate) mod heap;
mod icu;
pub(crate) mod imports;
pub(crate) mod load;
mod locale;
pub(crate) mod math;
mod memory;
mod message_box;
mod mf;
mod names;
mod network;
mod nls;
mod ntdll;
mod optional;
mod paths;
mod pipe;
mod power;
mod powrprof;
mod process;
mod processor;
mod vkguest;
mod waits;
mod wgl;
mod xaudio;
pub(crate) use processor::CACHES;

mod cpu_times;
pub(crate) mod registry;
mod resources;
#[cfg(any(target_os = "android", black_mac_vulkan))]
mod scaler;
pub(crate) mod scan;
#[cfg(any(black_steam, all(test, any(target_os = "android", black_mac_vulkan))))]
mod screenshot;
mod setup;
mod shell;
mod startup;
#[cfg(black_steam)]
mod steam;
mod steam_flat;
#[cfg(any(black_steam, test))]
mod steam_gaps;
#[cfg(any(black_steam, test))]
mod steam_init;
pub(crate) mod steam_layout;
#[cfg(any(black_steam, test))]
mod steam_manual;
#[cfg(any(black_steam, test))]
mod steam_stats;
#[cfg(any(black_steam, test))]
mod steam_window;
pub(crate) mod sync;
mod task_alloc;
mod time;
pub(crate) mod tls;
mod token;
pub(crate) mod unwind;
pub(crate) use unwind::Action as UnwindAction;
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
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub struct System {
    #[cfg(black_steam)]
    discovery: discovery::Discovery,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    gpu: Box<d3d11::Graphics>,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    loan11: d3d11::Lender,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    pub(crate) gpu12: d3d12::Graphics,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    graphics_log: u8,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    interface_log: u8,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    rejected11: u32,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    /// The causes already reported while a survey run skips failed D3D11 calls.
    skipped11: Option<std::collections::HashSet<String>>,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    rejected_buffers: u8,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    oom_reports12: u8,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    dxgi: dxgi::Catalog,
    #[cfg(black_steam)]
    steam: Option<steam::Session>,
    #[cfg(black_steam)]
    steam_window: Option<steam_window::Window>,
    module_base: u64,
    modules: BTreeMap<String, u64>,
    pub functions: BTreeMap<u64, Rc<str>>,
    names: names::Names,
    clock: Instant,
    pub(crate) counter_origin: u64,
    cpu_times: cpu_times::Counters,
    guest_debug: bool,
    catch_reports: u8,
    missing: imports::Missing,
    returns: BTreeMap<String, imports::Returns>,
    pub(crate) load: Option<Box<load::Load>>,
    periods: BTreeMap<u32, u32>,
    timer_request: Option<u32>,
    environment: BTreeMap<String, environment::Value>,
    device_sets: setup::Devices,
    registry: registry::Registry,
    event_sources: BTreeMap<u64, [u8; 16]>,
    last_source: u64,
    random_seeds: BTreeMap<u32, u32>,
    process_tokens: u64,
    administration: administration::State,
    providers: optional::Providers,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    scaler: scaler::Scaler,
    symbols: unwind::dbghelp::Symbols,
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
    reservations: memory::Reservations,
    private: memory::Private,
    pub(crate) termination: Option<u32>,
    pub(crate) tls_atexit: Option<u64>,
    pub(crate) at_exit: Vec<u64>,
    pub(crate) at_quick_exit: Vec<u64>,
    pub(crate) on_exit: BTreeMap<u64, Vec<u64>>,
    locale_data: u64,
    locale_text: u64,
    /// The names that EnumSystemLocales hands out.
    locale_names: u64,
    locales: [locale::Locale; 5],
    unsigned_locale: bool,
    new_mode: u32,
    app_type: u32,
    calendars: icu::Calendars,
    crt_zone: Option<Box<time::Crt>>,
    startup: startup::Startup,
    priority_class: u32,
    thread_names: BTreeMap<u32, String>,
    sections: BTreeMap<u64, u32>,
    com: com::Com,
    automation: automation::Automation,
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
    fibers: fibers::Fibers,
    jobs: process::jobs::Jobs,
    winsock: u32,
    sockets: network::Sockets,
    internet: winhttp::Client,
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
    pub(crate) glance: std::sync::Arc<glance::Glance>,
    maps: files::mapping::Mappings,
    searches: content::search::Searches,
    launch: paths::Launch,
    child: Option<Box<process::Identity>>,
    pub(crate) process_avx: bool,
    pipes: pipe::Pipes,
    input: xinput::Input,
    pub(crate) libraries: dll::Libraries,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    frame12: frame12::Channel,
    resources: BTreeMap<u64, resources::Resource>,
    console: console::Console,
    standard_handles: [u64; 3],
    directories: Arc<BTreeSet<String>>,
    /// The host spelling of imported user files and folders, by path key.
    spelling: BTreeMap<String, String>,
    purecall_handler: u64,
    pub(crate) abort_behavior: u32,
    pub(crate) invalid_handler: u64,
    pub(crate) new_handler: u64,
    pub(crate) math_handler: u64,
    pub(crate) sigabrt: u64,
    sigint: u64,
    sigterm: u64,
    sigbreak: u64,
    nerr_initialized: bool,
    error_list: u64,
    private_heaps: BTreeMap<u64, heap::Heap>,
    fast_heap: heap::native::Native,
    allocations: BTreeMap<u64, usize>,
    aligned: BTreeMap<u64, (u64, usize)>,
}
const MODULE_SPACE: u64 = 256 << 20;
const NO_BLOCK: &str = "guest heap exhausted";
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

pub(crate) fn byte_boundary(bytes: &[u8], set: &[u8], invert: bool) -> Option<usize> {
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
    let bytes = &image.mem[p..image.mem.end(p).min(p.saturating_add(cap))];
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
    let limit = n.min(image.mem.end(p) - p).min(image.mem.end(q) - q);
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

/// Brings to memory what the game of the environment read the last time it
/// started, and does not run it.
pub(crate) fn read_ahead() -> Result<()> {
    content::Mount::read_ahead()
}

impl System {
    fn apartment_kind(&self) -> Option<u32> {
        self.apartment
            .map(|(kind, _)| kind)
            .or_else(|| (!self.mta_cookies.is_empty()).then_some(0))
    }
    pub(crate) fn loader_lock(&mut self, image: &mut Image, enter: bool) -> Result<()> {
        let lock = image.gs + 0x3000;
        if !self.section(image, lock, image.tid, !enter)? {
            return Err("contended loader lock".into());
        }
        Ok(())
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
    pub(crate) fn clock_origin(&self) -> Instant {
        self.clock
    }
    pub(crate) fn counter(&self) -> u64 {
        crate::vm::fast::jit::elapsed(&self.counter_origin)
    }
    fn module_names<'a>(imports: impl Iterator<Item = &'a str>) -> impl Iterator<Item = &'a str> {
        [
            "ntdll.dll",
            "msvcrt.dll",
            "icu.dll",
            "mscoree.dll",
            "ucrtbase.dll",
            "kernel32.dll",
            "kernelbase.dll",
            "advapi32.dll",
            "user32.dll",
            "shell32.dll",
            "ole32.dll",
            "oleaut32.dll",
            "shcore.dll",
            "uxtheme.dll",
            "comctl32.dll",
            "comctl32_v6.dll",
            "combase.dll",
            "psapi.dll",
            "version.dll",
            "d3d11.dll",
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
        .chain(imports)
        .chain(xinput::DLLS)
        .chain([
            "hid.dll",
            "cfgmgr32.dll",
            "avrt.dll",
            "mmdevapi.dll",
            "msacm32.dll",
            "wmvcore.dll",
            "gameinput.dll",
            "windows.gaming.input.dll",
            "xaudio2_9redist.dll",
        ])
        .chain(["winhttp.dll", "winmm.dll"])
        .chain(["eossdk-win64-shipping.dll"])
        .chain([
            "dbghelp.dll",
            "powrprof.dll",
            "wintrust.dll",
            "faultrep.dll",
            "imagehlp.dll",
        ])
        .chain([
            "wininet.dll",
            "ws2_32.dll",
            "iphlpapi.dll",
            "normaliz.dll",
            "secur32.dll",
            "wldap32.dll",
            "icmp.dll",
            "security.dll",
        ])
        .chain([
            "bcrypt.dll",
            "bcryptprimitives.dll",
            "ncrypt.dll",
            "crypt32.dll",
        ])
        .chain(["cryptbase.dll", "cryptnet.dll", "msasn1.dll"])
        .chain(api_set::CRT)
        .chain(["quartz.dll"])
        .chain(["d3d9.dll"])
        .chain(["opengl32.dll"])
        .chain(["xaudio2_7.dll", "xaudio2_8.dll", "xaudio2_9.dll"])
        .chain(["vulkan-1.dll"])
        .chain(["ddraw.dll"])
        .chain(["dsound.dll"])
        .chain(["mfplat.dll", "mf.dll", "mfreadwrite.dll"])
    }

    pub fn new(image: &Image) -> Self {
        // Synthetic module handles can also be used as bases for projected DLLs.
        let module_base = if crate::wow::enabled() {
            crate::wow::LIMIT - MODULE_SPACE / 4
        } else {
            image.jit_len() as u64 - MODULE_SPACE
        };
        let mut modules = BTreeMap::new();
        let imports = image
            .imports
            .values()
            .filter_map(|s| s.split_once('!').map(|i| i.0));
        for m in Self::module_names(imports) {
            let handle = module_base + modules.len() as u64 * dll::builtin::SPACING;
            modules.entry(m.to_owned()).or_insert(handle);
        }
        let guest_debug = std::env::var_os("BLACK_GUEST_DEBUG").is_some();
        Self {
            guest_debug,
            catch_reports: if guest_debug { 6 } else { 0 },
            missing: imports::Missing::from_environment(),
            returns: BTreeMap::new(),
            load: (std::env::var_os("BLACK_LOAD_STATS").is_some_and(|s| s == "1"))
                .then(|| Box::new(load::Load::new())),
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            gpu: Default::default(),
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            loan11: Default::default(),
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            interface_log: if guest_debug { 64 } else { 0 },
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            rejected_buffers: if guest_debug { 8 } else { 0 },
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            rejected11: if guest_debug { 32 } else { 0 },
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            skipped11: std::env::var_os("BLACK_SHADER_BATCH")
                .is_some_and(|v| v == "1")
                .then(Default::default),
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
            #[cfg(black_steam)]
            steam: None,
            #[cfg(black_steam)]
            steam_window: None,
            #[cfg(black_steam)]
            discovery: Default::default(),
            reservations: Default::default(),
            private: memory::Private::from_environment(),
            app_type: 0,
            calendars: Default::default(),
            crt_zone: None,
            startup: Default::default(),
            priority_class: 0x20,
            thread_names: Default::default(),
            new_mode: 0,
            locale_data: 0,
            locale_text: 0,
            locale_names: 0,
            locales: Default::default(),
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
            com: Default::default(),
            automation: Default::default(),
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
            fibers: Default::default(),
            jobs: Default::default(),
            winsock: 0,
            sockets: Default::default(),
            internet: Default::default(),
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
            glance: Default::default(),
            maps: Default::default(),
            searches: Default::default(),
            launch: Default::default(),
            child: None,
            process_avx: false,
            pipes: Default::default(),
            input: Default::default(),
            libraries: Default::default(),
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            frame12: Default::default(),
            resources: BTreeMap::new(),
            console: console::Console::default(),
            standard_handles: [0; 3],
            spelling: BTreeMap::new(),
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
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into(),
            purecall_handler: 0,
            abort_behavior: 2,
            invalid_handler: 0,
            new_handler: 0,
            math_handler: 0,
            sigabrt: 0,
            sigint: 0,
            sigterm: 0,
            sigbreak: 0,
            nerr_initialized: false,
            error_list: 0,
            heap: image.process_heap() + 16,
            heap_end: image.stack_limit(),
            recycled: Default::default(),
            private_heaps: BTreeMap::new(),
            fast_heap: Default::default(),
            allocations: BTreeMap::new(),
            aligned: BTreeMap::new(),
            module_base,
            modules,
            functions: BTreeMap::new(),
            names: names::Names::default(),
            clock: Instant::now(),
            counter_origin: crate::vm::fast::jit::uptime_ns(),
            cpu_times: cpu_times::Counters::default(),
            periods: Default::default(),
            timer_request: None,
            environment: environment::initial(),
            device_sets: Default::default(),
            registry: Default::default(),
            event_sources: BTreeMap::new(),
            last_source: 0,
            random_seeds: BTreeMap::new(),
            process_tokens: 0,
            administration: Default::default(),
            providers: Default::default(),
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            scaler: Default::default(),
            symbols: Default::default(),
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
    /// Where the image of the client of Steam goes, behind the libraries that Black imitates.
    fn client_base(&self) -> u64 {
        let space = if crate::wow::enabled() {
            24 << 20
        } else {
            MODULE_SPACE / 4
        };
        self.module_base + space
    }
    /// For what Black cannot go on without.
    fn alloc(&mut self, image: &mut Image, size: u64) -> Result<u64> {
        match self.try_alloc(image, size)? {
            0 => Err(NO_BLOCK.into()),
            p => Ok(p),
        }
    }

    /// A block of zeros, or 0 with the error of Windows if there is no memory for it.
    fn try_alloc(&mut self, image: &mut Image, size: u64) -> Result<u64> {
        if size > memory::commit_limit() {
            self.refused("heap", 0, size, 0, 0, 8);
            set_error(image, 8)?;
            return Ok(0);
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
                    set_error(image, 8)?;
                    return Ok(0);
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
            set_error(image, 8)?;
            return Ok(0);
        }
        self.allocations.insert(p, size as usize);
        Ok(p)
    }

    fn reallocate(&mut self, image: &mut Image, addr: u64, size: u64, flags: u32) -> Result<u64> {
        let Some(&old) = self.allocations.get(&addr) else {
            return Ok(0);
        };
        if size > memory::commit_limit() {
            return Ok(0);
        }
        let capacity = heap_size(old as u64);
        let next = heap_size(size);
        // One that is small enough for the ordinary heap moves there.
        if next >= 1 << 20 && self.shrink_dedicated(image, addr, old, size)? {
            return Ok(addr);
        }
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
        let new_addr = self.try_alloc(image, size)?;
        if new_addr == 0 {
            let shrunk = self.shrink_dedicated(image, addr, old, size)?;
            return Ok(if shrunk { addr } else { 0 });
        }
        let copy = old.min(size as usize);
        let source = image.offset(addr, copy)?;
        let dest = image.writable(new_addr, copy)?;
        image.mem.copy_within(source..source + copy, dest);
        self.give_back(image, addr)?;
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
            .max(1)
            .checked_add(alignment - 16)
            .ok_or("aligned allocation overflow")?;
        let base = self.alloc(image, bytes)?;
        let addr = base.next_multiple_of(alignment);
        self.aligned.insert(addr, (base, size as usize));
        Ok(addr)
    }
    #[cfg(test)]
    pub(crate) fn aligned_backing(&self, addr: u64) -> Option<(u64, u64)> {
        if let Some(b) = self.native_block(addr) {
            return Some((b.base, b.bytes));
        }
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
        // One module stands for the client of either width.
        let key = if crate::wow::enabled() && key == "steamclient.dll" {
            "steamclient64.dll"
        } else {
            key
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
        if imports::withheld(name, &symbol) {
            return Ok(0);
        }
        // A local Vulkan loader can own the IAT while the caller holds a SYSTEM32 handle.
        let imports = (name != "vulkan-1.dll").then_some(&image.imports);
        let name = format!("{name}!{symbol}");
        if let Some(addr) = imports.and_then(|i| self.names.imported(i, &name)) {
            return Ok(addr);
        }
        if let Some(&addr) = self.names.dynamic.get(name.as_str()) {
            return Ok(addr);
        }
        if self.functions.len() >= 4096 {
            return Err("too many dynamic symbols".into());
        }
        let addr = SYMBOLS + self.functions.len() as u64 * 16;
        let name = Rc::<str>::from(name);
        self.names.dynamic.insert(name.clone(), addr);
        self.functions.insert(addr, name);
        Ok(addr)
    }
    pub(crate) fn import_name(&self, image: &Image, address: u64) -> Option<Rc<str>> {
        image
            .imports
            .get(&address)
            .or_else(|| self.functions.get(&address))
            .cloned()
    }
    pub(crate) fn symbol(&mut self, image: &mut Image, library: &str, name: &str) -> Result<u64> {
        let module = self.module(library).ok_or("missing system library")?;
        self.resolve(image, module, name.to_owned())
    }
    pub(crate) fn guest_alloc(&mut self, image: &mut Image, size: u64) -> Result<u64> {
        self.alloc(image, size)
    }
    pub(crate) fn vectored_handlers(&self) -> Vec<u64> {
        self.vectored.iter().map(|h| h.1).collect()
    }
    pub(crate) fn exception_filter(&self) -> u64 {
        self.exception_filter
    }
    pub(crate) fn is_own_process(&self, handle: u64) -> bool {
        self.startup.process_handle(handle) == u64::MAX
    }
    #[cfg(black_steam)]
    pub fn attach_steam(&mut self) -> Result<()> {
        if std::env::var_os("BLACK_STEAM_ROOT").is_some() {
            let id = std::env::var("SteamAppId")
                .ok()
                .and_then(|s| s.parse().ok())
                .filter(|&id| id != 0)
                .ok_or("not launched by Steam")?;
            let pid = waits::steam();
            self.steam = steam::Session::connect(id)?;
            if self.steam.is_none() {
                return Ok(());
            }
            // The game runs without it, only slower.
            if !std::env::var_os("BLACK_STEAM_WINDOW").is_some_and(|v| v == "0") {
                self.steam_window = steam_window::Window::open(id)
                    .inspect_err(|e| eprintln!("no Steam session window: {e}"))
                    .ok();
            }
            self.discovery.attach(pid);
            self.modules
                .insert("steamclient64.dll".to_owned(), self.client_base());
        }
        Ok(())
    }
    #[cfg(black_steam)]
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
        let _trace = crate::recorder::span(67, image.tid.into(), function);
        let [a, b] = [cpu.gpr[1], cpu.gpr[2]];
        let ret = image.read64(cpu.gpr[4])?;
        if trace {
            eprintln!(
                "call {name} from {ret:#x} {a:#x} {b:#x} {:x} {:x}",
                cpu.gpr[8], cpu.gpr[9]
            )
        }
        let dll = api_set_host(dll);
        #[cfg(black_steam)]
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
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        if dll == "d3d12.dll"
            && matches!(function, "#101" | "D3D12CreateDevice")
            && self.wrap_device12(image, ret, trace)?
        {
            return Ok(());
        }
        let wide = function.ends_with('W');
        let result = match (dll, function) {
            (
                "icu.dll",
                "ucal_open"
                | "ucal_close"
                | "ucal_get"
                | "ucal_getCanonicalTimeZoneID"
                | "ucal_getDefaultTimeZone"
                | "ucal_getTZDataVersion"
                | "ucal_getTimeZoneDisplayName"
                | "ucal_getTimeZoneTransitionDate"
                | "ucal_openTimeZoneIDEnumeration"
                | "ucal_setMillis"
                | "uenum_close"
                | "uenum_count"
                | "uenum_unext",
            ) => self.calendar(function, cpu, image)?,
            ("mscoree.dll", "CorExitProcess") => {
                self.termination = Some(a as u32);
                return Err("guest process terminated".into());
            }
            ("ntdll.dll", "RtlNtStatusToDosError" | "RtlNtStatusToDosErrorNoTeb") => {
                startup::dos_error(a as u32) as u64
            }
            ("ntdll.dll", "NtQueryDirectoryFile") => self.query_directory(cpu, image, source)?,
            (
                "ntdll.dll",
                "NtCreateFile"
                | "NtDeviceIoControlFile"
                | "NtQueryInformationFile"
                | "NtSetInformationFile"
                | "NtQueryVolumeInformationFile"
                | "NtQuerySystemInformation",
            ) => {
                // Programs look these up when they start and stop without them.
                self.missing.unavailable(name, 0xc00000bb)
            }
            (
                "ntdll.dll",
                "atan" | "atan2" | "ceil" | "cos" | "fabs" | "floor" | "log" | "pow" | "sin"
                | "sqrt" | "tan",
            ) => {
                math::scalar(cpu, function);
                cpu.gpr[0]
            }
            ("ntdll.dll", "abs") => (a as i32).unsigned_abs() as u64,
            (
                "api-ms-win-crt-string-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "wcsnlen" | "__strncnt" | "__wcsncnt",
            ) => crt_startup::bounded_length(image, a, b, function != "__strncnt")?,
            ("api-ms-win-crt-convert-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll", "_itow_s") => {
                crt_startup::itow(image, a as i32, b, cpu.gpr[8], cpu.gpr[9] as u32)?
            }
            (
                "api-ms-win-crt-environment-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "_wgetcwd",
            ) => self.crt_cwd(image, a, b as i32)?,
            ("api-ms-win-crt-filesystem-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll", "_wchdir") => {
                if a == 0 || self.path_api("SetCurrentDirectoryW", cpu, image)? == 0 {
                    convert::errno(image, if a == 0 { 22 } else { 2 })?;
                    u32::MAX as u64
                } else {
                    0
                }
            }
            (
                "api-ms-win-crt-filesystem-l1-1-0.dll"
                | "api-ms-win-crt-stdio-l1-1-0.dll"
                | "ucrtbase.dll"
                | "msvcrt.dll",
                "_lock_file" | "_unlock_file" | "fgetwc" | "fputwc" | "ungetwc" | "setvbuf",
            ) => self.stdio(function, cpu, image, trace, source)?,
            (
                "api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "_seh_filter_exe" | "_seh_filter_dll",
            ) => 0, // EXCEPTION_CONTINUE_SEARCH
            (
                "api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "_invoke_watson" | "_wassert",
            ) => {
                self.termination = Some(if function == "_wassert" {
                    3
                } else {
                    0xc0000417
                });
                return Err("guest process terminated".into());
            }
            (
                "api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "_dsign" | "_fdsign",
            ) => (cpu.ymm[0][0] >> if function == "_dsign" { 48 } else { 16 }) & 0x8000,
            (
                "api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "_timespec32_get" | "_timespec64_get",
            ) => crt_startup::timespec(image, a, b as u32, function == "_timespec64_get")?,
            (
                "api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "_Getdays" | "_Getmonths" | "_Gettnames" | "_W_Getdays" | "_W_Getmonths"
                | "_W_Gettnames",
            ) => crt_startup::names(self, image, function)?,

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
                "iswalnum" | "iswalpha" | "iswascii" | "iswblank" | "iswcntrl" | "iswctype"
                | "iswdigit" | "iswgraph" | "iswlower" | "iswprint" | "iswpunct" | "iswspace"
                | "iswupper" | "iswxdigit",
            ) => ctype::wide_classify(function, a as u16, b),
            ("api-ms-win-crt-convert-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll", "btowc") => {
                self.byte_to_wide(a as u32)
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
            ("api-ms-win-crt-convert-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll", "wcrtomb") => {
                self.wide_to_multibyte(image, a, b as u16, cpu.gpr[8])?
            }
            ("api-ms-win-crt-convert-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll", "mbrtowc") => {
                crt_character(image, a, b, cpu.gpr[8])?
            }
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
                | "rewind"
                | "tmpfile"
                | "tmpfile_s",
            ) => self.stdio(function, cpu, image, trace, source)?,

            ("d3d11.dll", "D3DKMTCloseAdapter") => self.window(function, cpu, image)?,
            ("d3d11.dll", "D3D11On12CreateDevice") => self.missing.unavailable(name, 0x80004001),
            ("d3d12.dll", "D3D12GetDebugInterface" | "#102") => {
                optional::unavailable(image, b, 0x887a002d, 0x80070057)
            }
            ("d3d12.dll", "D3D12EnableExperimentalFeatures") => 0x80004002,
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            ("kernel32.dll", "BlackFrame12") => self.frame_call12(cpu, image)?,
            #[cfg(not(any(target_os = "android", black_mac_vulkan)))]
            (
                "d3d12.dll",
                "D3D12CreateVersionedRootSignatureDeserializer"
                | "D3D12CreateRootSignatureDeserializer",
            ) => self.missing.unavailable(
                name,
                optional::unavailable(image, cpu.gpr[9], 0x80004001, 0x80070057),
            ),
            ("d3d9.dll", "Direct3DCreate9Ex") => {
                optional::unavailable(image, b, 0x8876086a, 0x8876086c)
            }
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
            ("xaudio2_9redist.dll", "XAudio2Create" | "XAudio2CreateWithVersionInfo") => {
                self.xaudio_call("xaudio2_9.dll", function, cpu, image)
            }
            ("xaudio2_7.dll", op) if op.starts_with("XA::") => {
                self.xaudio_call(dll, op, cpu, image)
            }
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
            #[cfg(black_steam)]
            ("steam_api64.dll", "SteamAPI_RestartAppIfNecessary")
                if std::env::var_os("BLACK_STEAM_ROOT").is_some() =>
            {
                let id = a as u32;
                let launched = std::env::var("SteamAppId").ok();
                if launched.and_then(|app| app.parse().ok()) != Some(id) {
                    return Err(format!("Steam restart required for {id}"));
                }
                0
            }
            #[cfg(black_steam)]
            ("steam_api64.dll", "SteamInternal_SteamAPI_Init") => {
                let status = steam_init::init(self.steam.as_mut(), image, a, b)?;
                if self.guest_debug {
                    eprintln!("compat SteamInternal_SteamAPI_Init status={status}");
                }
                status
            }
            #[cfg(black_steam)]
            ("steam_api64.dll", "SteamAPI_Init") if self.steam.is_some() => {
                self.steam.as_mut().unwrap().init()?;
                1
            }
            #[cfg(black_steam)]
            ("steam_api64.dll", "SteamAPI_GetHSteamUser") if self.steam_ready() => {
                self.steam.as_ref().unwrap().user as u32 as u64
            }
            #[cfg(black_steam)]
            ("steam_api64.dll", "SteamAPI_GetHSteamPipe") if self.steam_ready() => {
                self.steam.as_ref().unwrap().pipe as u32 as u64
            }
            #[cfg(black_steam)]
            ("steam_api64.dll", "SteamAPI_ManualDispatch_Init") if self.steam_ready() => {
                self.steam.as_mut().unwrap().init_manual();
                0
            }
            #[cfg(black_steam)]
            ("steam_api64.dll", op)
                if op.starts_with("SteamAPI_ManualDispatch_") && self.steam_ready() =>
            {
                self.steam_manual_call(image, cpu, op)?
            }
            #[cfg(black_steam)]
            ("steam_api64.dll", "SteamInternal_FindOrCreateUserInterface")
                if self.steam_ready() =>
            {
                let requested = string(image, b, false)?;
                self.steam_interface(image, a as i32, &requested)?
            }
            // Programs with an older SDK start and reach the client in other ways.
            #[cfg(black_steam)]
            ("steam_api64.dll", "SteamAPI_InitSafe")
                if crate::wow::enabled() && self.steam.is_some() =>
            {
                self.steam.as_mut().unwrap().init()?;
                1
            }
            #[cfg(black_steam)]
            ("steam_api64.dll", "SteamInternal_CreateInterface") if self.steam_ready() => {
                let requested = string(image, a, false)?;
                let user = self.steam.as_ref().unwrap().user;
                self.steam_interface(image, user, &requested)?
            }
            #[cfg(black_steam)]
            ("steam_api64.dll", op)
                if (crate::wow::enabled() || steam_flat::client_getter(op))
                    && self.steam_ready()
                    && let Some(function) = steam_flat::narrow(op) =>
            {
                match function {
                    steam_flat::Narrow::Interface(name) => {
                        let user = self.steam.as_ref().unwrap().user;
                        self.steam_interface(image, user, name)?
                    }
                    steam_flat::Narrow::Method(names) => self.steam_flat_call(image, cpu, names)?,
                }
            }
            #[cfg(black_steam)]
            ("steam_api64.dll", op)
                if crate::wow::enabled()
                    && self.steam_ready()
                    && let Some(version) = self.steam_version(op) =>
            {
                let user = self.steam.as_ref().unwrap().user;
                self.steam_interface(image, user, version)?
            }
            #[cfg(black_steam)]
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
                    Apps(method) => {
                        let result = self.apps_call(image, a, cpu, method, true);
                        self.allow_gap(image, 0, result)?
                    }
                    User(method) => self.user_call(image, a, b, method, true)?,
                    Utils(method) => self.utils_call(image, a, cpu, method)?,
                    Stats(method) => self.stats_call(image, cpu, method)?,
                    Friends(method) => self.friends_call(image, a, b, method)?,
                }
            }
            #[cfg(black_steam)]
            ("steam_api64.dll" | "steamclient64.dll", f)
                if f.starts_with("ISteamApps008.") && self.steam_ready() =>
            {
                let result = self.apps_call(image, a, cpu, f, false);
                self.allow_gap(image, b, result)?
            }
            #[cfg(black_steam)]
            ("steam_api64.dll" | "steamclient64.dll", f)
                if f.starts_with("ISteamUser023.") && self.steam_ready() =>
            {
                let result = self.user_call(image, a, b, f, false);
                self.allow_gap(image, b, result)?
            }
            #[cfg(black_steam)]
            ("steam_api64.dll" | "steamclient64.dll", f)
                if f.starts_with("ISteamUtils010.") && self.steam_ready() =>
            {
                let result = self.utils_call(image, a, cpu, f);
                self.allow_gap(image, b, result)?
            }
            #[cfg(black_steam)]
            ("steam_api64.dll" | "steamclient64.dll", f)
                if f.starts_with("ISteamFriends017.") && self.steam_ready() =>
            {
                let result = self.friends_call(image, a, b, f);
                self.allow_gap(image, b, result)?
            }
            #[cfg(black_steam)]
            ("steam_api64.dll" | "steamclient64.dll", f)
                if f.starts_with("Valve.") && self.steam.is_some() =>
            {
                let result = self.extra_steam_call(image, cpu, f);
                self.allow_gap(image, b, result)?
            }
            #[cfg(black_steam)]
            ("steamclient64.dll", f) if self.steam.is_some() => {
                let result = self.valve_client_call(image, cpu, f);
                self.allow_gap(image, b, result)?
            }
            #[cfg(black_steam)]
            ("steam_api64.dll", "SteamAPI_IsSteamRunning") if self.steam.is_some() => {
                u64::from(!self.discovery.closed())
            }
            #[cfg(black_steam)]
            ("steam_api64.dll", "SteamAPI_Shutdown") if self.steam.is_some() => {
                self.steam_shutdown();
                0
            }
            #[cfg(not(black_steam))]
            ("steam_api64.dll", "SteamInternal_SteamAPI_Init") => {
                let message = "No connected Steam client";
                if b != 0 {
                    paths::write(image, b, message, false, message.len())?;
                }
                2
            }
            (
                "steam_api64.dll",
                "SteamAPI_GetHSteamUser"
                | "SteamAPI_GetHSteamPipe"
                | "SteamAPI_Init"
                | "SteamAPI_IsSteamRunning"
                | "SteamAPI_RestartAppIfNecessary"
                | "SteamAPI_Shutdown"
                | "SteamInternal_CreateInterface"
                | "SteamInternal_FindOrCreateUserInterface",
            ) => 0,
            ("steam_api64.dll", "SteamInternal_ContextInit") => {
                // The SDK dereferences the interface slot even when it is empty.
                if crate::wow::enabled() {
                    image.put32(a + 8, 0)?;
                    a + 8
                } else if image.writable(a, 24).is_ok() {
                    image.put64(a + 16, 0)?;
                    a + 16
                } else {
                    0
                }
            }
            // Without a session the interfaces are null and the calls fail.
            #[cfg(black_steam)]
            ("steam_api64.dll", op) if !self.steam_ready() && dll::steam_export(op) => 0,
            (
                "api-ms-win-crt-environment-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "_dupenv_s" | "_wdupenv_s" | "getenv_s" | "_wgetenv_s" | "_putenv_s" | "_wputenv_s",
            ) => self.secure_environment(image, cpu, function)?,
            (
                "api-ms-win-crt-environment-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "_putenv" | "_wputenv",
            ) => self.put_environment(image, a, function == "_wputenv")?,
            (
                "api-ms-win-crt-environment-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "getenv" | "_wgetenv",
            ) => self.crt_variable(image, a, function == "_wgetenv")?,
            (
                "kernel32.dll" | "kernelbase.dll" | "ntdll.dll",
                "RtlAddFunctionTable"
                | "RtlInstallFunctionTableCallback"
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
                } else if let Some(base) = self.library_at(image, a)? {
                    base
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
            ("ole32.dll" | "combase.dll", "CoInitialize" | "CoInitializeEx")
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
                        // A new thread may reuse the TEB of a thread that exited without CoUninitialize.
                        self.leave_sta(image.teb);
                        self.apartment = Some((kind, 1));
                        0
                    }
                }
            }
            ("ole32.dll" | "combase.dll", "CoUninitialize")
            | ("kernelbase.dll" | "combase.dll", "RoUninitialize") => {
                self.uninitialize_apartment(image.teb);
                0
            }
            ("kernel32.dll" | "kernelbase.dll" | "combase.dll", f)
                if f.starts_with("Windows")
                    || matches!(
                        f,
                        "RoSetErrorReportingFlags"
                            | "RoGetErrorReportingFlags"
                            | "GetRestrictedErrorInfo"
                            | "SetRestrictedErrorInfo"
                            | "RoOriginateError"
                            | "RoOriginateErrorW"
                            | "RoTransformError"
                            | "RoOriginateLanguageException"
                            | "RoRegisterForApartmentShutdown"
                            | "RoUnregisterForApartmentShutdown"
                            | "RoRegisterActivationFactories"
                            | "RoRevokeActivationFactories"
                            | "RoActivateInstance"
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
            ("psapi.dll", "GetProcessMemoryInfo") => {
                self.process_memory_info(image, a, b, cpu.gpr[8] as u32)?
            }
            (
                "powrprof.dll",
                "CallNtPowerInformation" | "GetPwrCapabilities" | "PowerGetActiveScheme",
            ) => powrprof::call(image, cpu, function)?,
            ("faultrep.dll", "ReportFault") => 0,
            (
                "dbghelp.dll",
                "SymInitialize"
                | "SymInitializeW"
                | "SymCleanup"
                | "SymSetOptions"
                | "SymGetOptions"
                | "SymGetSearchPath"
                | "SymLoadModule64"
                | "SymGetModuleBase64"
                | "SymGetModuleInfo64"
                | "SymFunctionTableAccess64"
                | "SymFromAddr"
                | "SymGetSymFromAddr64"
                | "StackWalk64"
                | "SymGetLineFromAddr64"
                | "UnDecorateSymbolName"
                | "MiniDumpWriteDump",
            ) => self.dbghelp(image, cpu, function)?,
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
                "RegEnumKeyExA" | "RegEnumKeyExW" | "RegQueryInfoKeyA" | "RegQueryInfoKeyW"
                | "RegEnumValueW" | "RegEnumValueA",
            )
            | (
                "kernelbase.dll",
                "RegOpenKeyExW" | "RegOpenKeyExA" | "RegQueryValueExA" | "RegQueryValueExW"
                | "RegCloseKey",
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
            ("ntdll.dll", "NtCurrentTeb") => image.teb,
            ("ntdll.dll", "RtlGetLastWin32Error") => image.read64(image.teb + 0x68)? as u32 as u64,
            ("ntdll.dll", "RtlSetLastWin32Error") => {
                set_error(image, a as u32)?;
                0
            }
            (
                "advapi32.dll" | "kernel32.dll" | "kernelbase.dll",
                "EnumDynamicTimeZoneInformation" | "GetDynamicTimeZoneInformationEffectiveYears",
            ) => time::zone::call(image, cpu, function)?,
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
                | "ReadConsoleInputA"
                | "ReadConsoleInputW"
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
                    } else if let Some(base) = self.library_at(image, b)? {
                        Some(base)
                    } else {
                        let symbol = self.functions.get(&b).or_else(|| image.imports.get(&b));
                        match symbol.cloned().as_deref().and_then(|s| s.split_once('!')) {
                            Some((dll, _)) => self.present_module(image, dll, trace)?,
                            None => None,
                        }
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
                        let name = string(image, b, wide)?;
                        self.present_module(image, &name, trace)?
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
                "Loader::ImportA" if crate::wow::enabled() => {
                    let name = string(image, a, false)?;
                    self.load_module(image, &name, 0, trace, false)?
                }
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
                    } else if let Some(handle) = self.present_module(image, &m, trace)? {
                        handle
                    } else {
                        set_error(image, 126)?;
                        0
                    }
                }
                "FreeLibrary" => self.free_library(image, a)?,
                "DisableThreadLibraryCalls" => self.libraries.disable_threads(image, a)?,
                "GetProcAddress" => {
                    let sym = if b <= 65535 {
                        format!("#{b}")
                    } else {
                        string(image, b, false)?
                    };
                    if trace {
                        eprintln!("lookup {sym:?} module={a:#x}")
                    }
                    let addr = if a == 0 || a == image.base {
                        let export = image.export_target(&sym)?;
                        self.pe_proc_address(image, image.base, export, trace)?
                    } else if let Some(library) = self.libraries.by_base(a) {
                        let runtime = library.is_own();
                        let export = library.module.export(image, &sym)?;
                        match self.modules.get(&library.name) {
                            // Black has the rest of it.
                            Some(&own) if runtime && export.is_none() => {
                                self.public_proc(image, own, sym.clone())?
                            }
                            #[cfg(any(target_os = "android", black_mac_vulkan))]
                            _ if export.is_some() && scaler::watches(&library.name, &sym) => {
                                let dll = library.name.clone();
                                self.scaler_gate(image, &dll, &sym)?
                            }
                            _ => self.pe_proc_address(image, a, export, trace)?,
                        }
                    } else {
                        match self.public_proc(image, a, sym.clone())? {
                            0 => self.static_proc(image, a, &sym, trace)?,
                            address => address,
                        }
                    };
                    if addr == 0 {
                        self.missing_proc(image, a, &sym, ret)?;
                    }
                    addr
                }
                "VirtualQuery" => self.query(image, a, b, cpu.gpr[8])?,
                "VirtualQueryEx" if a == u64::MAX => {
                    self.query(image, b, cpu.gpr[8], cpu.gpr[9])?
                }
                "IsBadReadPtr" => {
                    self.reveal(image, a)?;
                    u64::from(
                        b != 0 && image.offset(a, b as usize).is_err() && !self.maps.contains(a, b),
                    )
                }
                "VirtualFree" | "VirtualFreeEx" | "VirtualProtect" | "VirtualProtectEx" => {
                    self.change_memory(image, cpu, f)?
                }
                "GetWriteWatch" | "ResetWriteWatch" => 1,
                "GetLargePageMinimum" => 0,
                "AllocateUserPhysicalPages"
                | "AllocateUserPhysicalPagesNuma"
                | "FreeUserPhysicalPages"
                | "MapUserPhysicalPages"
                | "MapUserPhysicalPagesScatter" => {
                    set_error(image, 1314)?;
                    0
                }
                "VirtualAlloc2"
                | "VirtualAlloc2FromApp"
                | "VirtualAllocEx"
                | "VirtualAllocExNuma" => self.alloc_extended(image, cpu, f)?,
                "PrefetchVirtualMemory" => self.prefetch(image, cpu)?,
                "VirtualAlloc" => {
                    self.virtual_alloc(image, a, b, cpu.gpr[8] as u32, cpu.gpr[9] as u32)?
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
                "QueryDepthSList" => sync::atomic::load_once(image, a)? & 0xffff,
                op if op.starts_with("Interlocked") => sync::interlocked::call(op, image, cpu)?,
                "InitializeSListHead" => {
                    let p = image.writable(a, 16)?;
                    image.mem[p..p + 16].fill(0);
                    0
                }
                "SetCriticalSectionSpinCount" => sync::atomic::set_spin(image, a, b as u32)?,
                "InitializeCriticalSectionEx"
                | "InitializeCriticalSectionAndSpinCount"
                | "InitializeCriticalSection" => {
                    let p = image.writable(a, 40)?;
                    image.mem[p..p + 40].fill(0);
                    image.mem[p + 8..p + 12].fill(0xff);
                    if function != "InitializeCriticalSection" {
                        image.mem[p + 32..p + 36].copy_from_slice(&(b as u32).to_le_bytes())
                    }
                    1
                }
                "DeleteCriticalSection" => 0,
                "TlsAlloc" | "TlsSetValue" | "TlsGetValue" | "TlsGetValue2" | "TlsFree" => {
                    self.tls_call(f, image, a as u32, b)?
                }
                "FlsAlloc" | "FlsSetValue" | "FlsGetValue" | "FlsGetValue2" | "FlsFree" => {
                    self.fls(f, image, a, b)?
                }
                "ConvertThreadToFiber"
                | "ConvertThreadToFiberEx"
                | "ConvertFiberToThread"
                | "IsThreadAFiber"
                | "CreateFiber"
                | "CreateFiberEx"
                | "DeleteFiber" => self.fiber(f, cpu, image)?,
                "EncodePointer" => {
                    (a ^ self.pointer_key).rotate_right((self.pointer_key & 63) as u32)
                }
                "DecodePointer" => a.rotate_left((self.pointer_key & 63) as u32) ^ self.pointer_key,
                "GetProcessHeap" => image.process_heap(),
                "HeapSetInformation" | "HeapQueryInformation" => {
                    self.heap_information(function, cpu, image)?
                }
                "HeapCreate" | "HeapDestroy" | "HeapAlloc" | "HeapReAlloc" | "HeapSize"
                | "HeapFree" | "HeapValidate" | "HeapWalk" => {
                    self.private_heap(function, cpu, image)?
                }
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
                "GlobalMemoryStatus" => self.old_memory_status(image, a)?,
                "GetPhysicallyInstalledSystemMemory" => memory::counters::installed(image, a)?,
                "GetProcessId" | "GetExitCodeProcess" | "GetProcessIdOfThread" => {
                    self.process_query(image, function, self.startup.process_handle(a), b)?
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
                "SetThreadIdealProcessor" => self.sync.ideal_processor(image, a, b as u32)?,
                "GetSystemCpuSetInformation"
                | "GetThreadSelectedCpuSets"
                | "SetThreadSelectedCpuSets"
                | "GetProcessDefaultCpuSets"
                | "SetProcessDefaultCpuSets" => self.cpu_sets(cpu, image, function)?,
                "GetThreadInformation" => self.thread_information(cpu, image, false)?,
                "SetThreadInformation" => self.thread_information(cpu, image, true)?,
                "GetThreadGroupAffinity" | "SetThreadGroupAffinity" => {
                    self.sync
                        .group_affinity(cpu, image, f == "SetThreadGroupAffinity")?
                }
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
                "GetSystemTimeAdjustment"
                | "SetProcessAffinityMask"
                | "SetProcessWorkingSetSize"
                | "ReadProcessMemory" => self.process_startup(image, function, cpu)?,
                "CreateToolhelp32Snapshot"
                | "Module32First"
                | "Module32FirstW"
                | "Module32Next"
                | "Module32NextW"
                | "Thread32First"
                | "Thread32Next" => self.snapshot_threads(image, function, a, b)?,
                "CloseHandle"
                    if (0xf20000..0xf20400).contains(&a) && self.startup.close_snapshot(a) =>
                {
                    1
                }
                "GetLogicalDrives" => 1 << 2,
                "FlushProcessWriteBuffers" => {
                    std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
                    0
                }
                "CreateHardLinkW"
                | "CreateSymbolicLinkW"
                | "DeleteVolumeMountPointW"
                | "DebugBreak"
                | "EnumResourceNamesA"
                | "EnumResourceNamesW" => {
                    set_error(
                        image,
                        if function.starts_with("Enum") {
                            1813
                        } else {
                            50
                        },
                    )?;
                    0
                }
                "AddDllDirectory" | "RemoveDllDirectory" => {
                    self.files
                        .directory_cookie(image, a, function == "AddDllDirectory")?
                }
                "OpenProcess" => self.open_guest_process(image, cpu)?,
                "CloseHandle" if self.startup.process_handles.remove(&a).is_some() => 1,
                "GetFileMUIPath" => {
                    set_error(image, 15100)?;
                    0
                }
                "LoadModule" => 2,
                "CreateUmsCompletionList"
                | "CreateUmsThreadContext"
                | "DeleteUmsCompletionList"
                | "DeleteUmsThreadContext"
                | "DequeueUmsCompletionListItems"
                | "EnterUmsSchedulingMode"
                | "ExecuteUmsThread"
                | "GetCurrentUmsThread"
                | "GetNextUmsListItem"
                | "GetUmsCompletionListEvent"
                | "QueryUmsThreadInformation"
                | "SetUmsThreadInformation"
                | "UmsThreadYield" => {
                    set_error(image, 50)?;
                    0
                }
                "GetProcessAffinityMask" => {
                    if !matches!(self.startup.process_handle(a), u64::MAX | 0xffff_ffff) {
                        set_error(image, 6)?;
                        0
                    } else if b == 0 || cpu.gpr[8] == 0 {
                        set_error(image, 87)?;
                        0
                    } else {
                        image.put64(b, self.startup.affinity.unwrap_or_else(processor::mask))?;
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
                            image.put_word(out, buffer)?;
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
                    // A 32-bit program only learns about the other mode if it asks.
                    let narrow = crate::wow::enabled();
                    let (architecture, model) = if narrow && function == "GetSystemInfo" {
                        (0, 586)
                    } else {
                        (9, 8664u64)
                    };
                    let end = if narrow {
                        crate::wow::LIMIT
                    } else {
                        self.memory_end()
                    };
                    image.put64(a, architecture | (4096 << 32))?;
                    image.put64(a + 8, 65536)?;
                    image.put64(a + 16, end - 1)?;
                    image.put64(a + 24, processor::mask())?;
                    image.put64(a + 32, logical_processors() as u64 | (model << 32))?;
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
                "GetStringTypeW" | "GetStringTypeA" | "GetStringTypeExW" | "GetStringTypeExA" => {
                    startup::classify(image, function, cpu)?
                }
                "LCMapStringA" => startup::map_ansi(image, cpu)?,
                "lstrlenA" | "lstrlenW" => {
                    // A bad pointer has the length zero.
                    let wide = function == "lstrlenW";
                    crt_startup::bounded_length(image, a, i32::MAX as u64, wide).unwrap_or(0)
                }
                "lstrcpyA" | "lstrcpyW" | "lstrcatA" | "lstrcatW" => {
                    let wide = function.ends_with('W');
                    let mut out = a;
                    if function.starts_with("lstrcat") {
                        let used = crt_startup::bounded_length(image, a, i32::MAX as u64, wide)?;
                        out += used << u32::from(wide);
                    }
                    let n = crt_startup::bounded_length(image, b, i32::MAX as u64, wide)? as usize;
                    let bytes = (n + 1) << u32::from(wide);
                    let from = image.offset(b, bytes)?;
                    let to = image.writable(out, bytes)?;
                    image.mem.copy_within(from..from + bytes, to);
                    a
                }
                "lstrcmpA" | "lstrcmpiA" => byte_compare(
                    image,
                    if function == "lstrcmpA" {
                        "strcmp"
                    } else {
                        "_stricmp"
                    },
                    a,
                    b,
                    0,
                )?,
                "GetUserPreferredUILanguages"
                | "GetSystemPreferredUILanguages"
                | "GetThreadPreferredUILanguages"
                | "SetThreadPreferredUILanguages" => {
                    self.startup.languages(image, function, cpu)?
                }
                "MultiByteToWideChar" | "WideCharToMultiByte" => {
                    convert(image, cpu, function == "MultiByteToWideChar")?
                }
                "IsValidCodePage" => u64::from(matches!(a as u32, 437 | 1252 | 65001)),
                "GetCPInfo" if matches!(a as u32, 0 | 1 | 437 | 1252 | 65001) => {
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
                "CreateDirectoryW" | "CreateDirectoryA" => {
                    // A SECURITY_ATTRIBUTES with no descriptor requests the default
                    // permissions. Directory creation returns no handle to inherit.
                    if b != 0 && (image.offset(b, 24).is_err() || image.read64(b + 8)? != 0) {
                        set_error(image, 87)?;
                        0
                    } else {
                        self.disk(function, cpu, image, trace, source)?
                    }
                }
                "WaitNamedPipeW"
                | "WaitNamedPipeA"
                | "SetNamedPipeHandleState"
                | "TransactNamedPipe"
                | "CreatePipe"
                | "PeekNamedPipe" => self.pipes.call(function, cpu, image)?,
                "SetHandleInformation" | "GetHandleInformation"
                    if (0x1000..0x1400).contains(&a) =>
                {
                    self.disk(function, cpu, image, trace, source)?
                }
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
                "ReadFileEx" | "WriteFileEx" => {
                    self.transfer_ex(f == "WriteFileEx", cpu, image, trace, source, None)?
                }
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
                | "GetFinalPathNameByHandleA"
                | "GetFinalPathNameByHandleW"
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
                "CopyFile2"
                | "CopyFileExW"
                | "CopyFileExA"
                | "CreateFile2"
                | "SetFileInformationByHandle" => {
                    self.extended_file(function, cpu, image, trace, source)?
                }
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
                | "OpenFileMappingW" | "MapViewOfFile" | "MapViewOfFileEx" | "MapViewOfFile3"
                | "UnmapViewOfFile" | "UnmapViewOfFileEx" | "FlushViewOfFile" => {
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
                "CreateJobObjectA"
                | "CreateJobObjectW"
                | "OpenJobObjectA"
                | "OpenJobObjectW"
                | "AssignProcessToJobObject"
                | "IsProcessInJob"
                | "TerminateJobObject"
                | "SetInformationJobObject"
                | "QueryInformationJobObject" => self.job_api(f, cpu, image)?,
                "CloseHandle" if self.jobs.owns(a) => self.job_api(f, cpu, image)?,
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
                "SignalObjectAndWait" => self.signal_and_wait(cpu, image)?,
                "QueueUserAPC2" if cpu.gpr[9] as u32 != 0 => {
                    set_error(image, 50)?;
                    0
                }
                "QueueUserAPC" | "QueueUserAPC2" => self.sync.queue_apc(cpu, image)?,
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
                "GetUserGeoID"
                | "GetUserDefaultGeoName"
                | "GetGeoInfoA"
                | "GetGeoInfoW"
                | "GetGeoInfoEx" => nls::geo::info(image, cpu, f)?,
                "GetUserDefaultLCID"
                | "GetSystemDefaultLCID"
                | "GetThreadLocale"
                | "GetSystemDefaultLangID"
                | "GetUserDefaultLangID"
                | "GetUserDefaultUILanguage"
                | "GetThreadUILanguage"
                | "GetSystemDefaultUILanguage" => nls::languages::user().id.into(),
                "IsValidLocale" => nls::valid_id(a as u32) as u64,
                "IsValidLocaleName" => nls::valid_name(image, a) as u64,
                "EnumSystemLocalesA" | "EnumSystemLocalesW" | "EnumSystemLocalesEx" => {
                    self.enumerate_locales(image, cpu, function)?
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
                    let name = nls::languages::user().name;
                    if b as i32 <= name.len() as i32 {
                        set_error(image, 122)?;
                        0
                    } else {
                        paths::write(image, a, name, true, name.len())?;
                        name.len() as u64 + 1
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
                "GetComputerNameExA" | "GetComputerNameExW" => {
                    let format = a as u32;
                    let count = cpu.gpr[8];
                    if format > 7 || count == 0 || (b == 0 && image.read32(count)? != 0) {
                        set_error(image, 87)?;
                        0
                    } else {
                        // The standalone guest has no DNS suffix or cluster alias.
                        let name = if matches!(format, 2 | 6) { "" } else { "BLACK" };
                        let success = guest_name(image, b, count, name, wide, false)?;
                        if success == 0 {
                            set_error(image, 234)?;
                        }
                        success
                    }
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
                // The dispatcher takes the ones that do not name a thread.
                "RaiseException" => {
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
                "NtCurrentTeb" => image.teb,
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
                "QueryUnbiasedInterruptTime" if a == 0 => 0,
                "QueryInterruptTime"
                | "QueryInterruptTimePrecise"
                | "QueryUnbiasedInterruptTime"
                | "QueryUnbiasedInterruptTimePrecise" => {
                    image.put64(a, self.counter() / 100)?;
                    1
                }
                "MulDiv" => mul_div(a as i32, b as i32, cpu.gpr[8] as i32) as u32 as u64,
                "GetTickCount64" => self.clock.elapsed().as_millis() as u64,
                "GetTickCount" => self.clock.elapsed().as_millis() as u32 as u64,
                "GetTimeZoneInformationForYear"
                | "GetTimeZoneInformation"
                | "GetDynamicTimeZoneInformation"
                | "SystemTimeToTzSpecificLocalTime"
                | "SystemTimeToTzSpecificLocalTimeEx"
                | "TzSpecificLocalTimeToSystemTime"
                | "TzSpecificLocalTimeToSystemTimeEx" => time::zone::call(image, cpu, f)?,
                "FileTimeToSystemTime" => {
                    time::store(image, b, time::system_time(image.read64(a)?))?
                }
                "FileTimeToLocalFileTime" => time::zone::shift(image, a, b, true)?,
                "LocalFileTimeToFileTime" => time::zone::shift(image, a, b, false)?,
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
                _ => return self.unbound(name, cpu, image, trace),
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
                "api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll",
                "__stdio_common_vsnprintf_s"
                | "__stdio_common_vfwprintf"
                | "__stdio_common_vsprintf"
                | "__stdio_common_vsprintf_s"
                | "__stdio_common_vswprintf_s"
                | "__stdio_common_vswprintf_p"
                | "__stdio_common_vsprintf_p"
                | "__stdio_common_vswprintf"
                | "__stdio_common_vfprintf"
                | "__stdio_common_vfprintf_s",
            )
            | ("msvcrt.dll", "vsprintf") => {
                use std::io::Write;
                let unicode = function.contains("vswprintf") || function.contains("vfwprintf");
                let stream = function.contains("vfprintf") || function.contains("vfwprintf");
                let limited = function == "__stdio_common_vsnprintf_s";
                // MSVCRT vsprintf(buffer, format, va_list) has no explicit
                // capacity. The final write must still fit guest memory.
                let legacy = function == "vsprintf";
                let format_ptr = if legacy {
                    b
                } else if limited {
                    image.read64(cpu.gpr[4] + 40)?
                } else {
                    cpu.gpr[if stream { 8 } else { 9 }]
                };
                let wide_fmt;
                let fmt = if unicode {
                    wide_fmt = string(image, format_ptr, true)?;
                    wide_fmt.as_bytes()
                } else {
                    byte_string(image, format_ptr, 4096, None)?
                };
                let mut args = if legacy {
                    cpu.gpr[8]
                } else {
                    let offset = if stream {
                        40
                    } else if limited {
                        56
                    } else {
                        48
                    };
                    image.read64(cpu.gpr[4] + offset)?
                };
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
                    let mut bits = 64;
                    if matches!(spec, b'l' | b'h' | b'w' | b'L') {
                        wide_arg = spec != b'h';
                        let modifier = spec;
                        spec = it.next().ok_or("missing format")?;
                        if modifier == b'h' {
                            bits = 16;
                        }
                        if spec == modifier && matches!(modifier, b'l' | b'h') {
                            long = modifier == b'l';
                            bits = if long { 64 } else { 8 };
                            spec = it.next().ok_or("missing format")?;
                        }
                    } else if matches!(spec, b'I' | b'z' | b't' | b'j') {
                        long = true;
                        if spec == b'I' && it.clone().take(2).eq(*b"64") {
                            it.next();
                            it.next();
                        } else if spec == b'I' && it.clone().take(2).eq(*b"32") {
                            it.next();
                            it.next();
                            long = false;
                        }
                        spec = it.next().ok_or("missing format")?;
                    }
                    let mut arg = image.read64(args)?;
                    // A short number, cut to its size before it is shown.
                    if bits < 64 && matches!(spec, b'd' | b'i') {
                        arg = ((arg << (64 - bits)) as i64 >> (64 - bits)) as u64;
                    } else if bits < 64 && matches!(spec, b'u' | b'x' | b'X' | b'o') {
                        arg &= (1 << bits) - 1;
                    }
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
                        b'c' | b'C' if unicode => {
                            let unit = if wide_arg ^ (spec == b'C') {
                                arg as u16
                            } else {
                                arg as u8 as u16
                            };
                            let ch = char::from_u32(unit.into()).unwrap_or('\u{fffd}');
                            result.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
                        }
                        b'c' | b'C' => result.push(arg as u8),
                        b'p' if crate::wow::enabled() => {
                            write!(result, "{:08X}", arg as u32).unwrap()
                        }
                        b'p' => write!(result, "{arg:016X}").unwrap(),
                        b'o' => {
                            let arg = if long { arg } else { arg as u32 as u64 };
                            let n = precision.unwrap_or(1).max(width);
                            write!(result, "{}{arg:0n$o}", if alternate { "0" } else { "" })
                                .unwrap()
                        }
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
                let (b, cap) = if legacy {
                    if a == 0 {
                        return Err("invalid format buffer".into());
                    }
                    (a, result.len() + 1)
                } else {
                    (b, cpu.gpr[8] as usize)
                };
                if limited {
                    let count = cpu.gpr[9] as usize;
                    if b == 0 || cap == 0 {
                        convert::errno(image, 22)?;
                        u32::MAX as u64
                    } else {
                        let mut n = result.len().min(count).min(cap - 1);
                        if result.len() >= cap && count >= cap && count != usize::MAX {
                            n = 0;
                            convert::errno(image, 34)?;
                        }
                        let p = image.writable(b, n + 1)?;
                        image.mem[p..p + n].copy_from_slice(&result[..n]);
                        image.mem[p + n] = 0;
                        if n < result.len() {
                            u32::MAX as u64
                        } else {
                            n as u64
                        }
                    }
                } else if stream && unicode {
                    self.files.wide_write(image, b, &result, trace)?
                } else if stream {
                    self.files.formatted_write(image, b, &result, trace)?
                } else if unicode {
                    let s = std::str::from_utf8(&result).map_err(|_| "bad wide format")?;
                    let len = s.encode_utf16().count();
                    if b == 0 && cap == 0 && !function.ends_with("_s") {
                        len as u64
                    } else {
                        if b == 0 || len >= cap && function.ends_with("_s") {
                            return Err("invalid wide format buffer".into());
                        }
                        let (kept, zero, count) = truncated(a, len, cap);
                        let p = image.writable(b, (kept + zero) * 2)?;
                        for (out, c) in image.mem[p..p + (kept + zero) * 2]
                            .as_chunks_mut::<2>()
                            .0
                            .iter_mut()
                            .zip(s.encode_utf16().take(kept).chain([0]))
                        {
                            *out = c.to_le_bytes();
                        }
                        count
                    }
                } else {
                    if function.ends_with("_s") && (b == 0 || result.len() >= cap) {
                        return Err("invalid secure format buffer".into());
                    }
                    if b != 0 && cap > 0 && !legacy {
                        let (kept, zero, count) = truncated(a, result.len(), cap);
                        let pos = image.writable(b, kept + zero)?;
                        image.mem[pos..pos + kept].copy_from_slice(&result[..kept]);
                        image.mem[pos + kept..pos + kept + zero].fill(0);
                        count
                    } else {
                        if b != 0 && cap > 0 {
                            let pos = image.writable(b, result.len() + 1)?;
                            image.mem[pos..pos + result.len()].copy_from_slice(&result);
                            image.mem[pos + result.len()] = 0;
                        }
                        result.len() as u64
                    }
                }
            }
            (
                "api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "__p__fmode" | "_get_fmode" | "_set_fmode" | "__p__commode",
            ) => self.stdio(function, cpu, image, trace, source)?,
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
                    image.callable(a)?;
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
            ("shell32.dll" | "shcore.dll", "CommandLineToArgvW")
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
            (
                "api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll",
                "__sys_nerr" | "__sys_errlist",
            ) => self.error_table(image, function)?,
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
            ("api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll", "signal") => {
                self.register_signal(image, a as u32, b)?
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
            ) => math::class(cpu.ymm[0][0], function == "_fdclass"),
            (
                "api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll",
                "_dtest" | "_fdtest" | "_ldtest",
            ) => {
                let single = function == "_fdtest";
                let n = if single { 4 } else { 8 };
                let p = image.offset(a, n)?;
                let mut bits = [0; 8];
                bits[..n].copy_from_slice(&image.mem[p..p + n]);
                let bits = u64::from_le_bytes(bits);
                math::class(bits, single)
            }
            (
                "api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll",
                "_initialize_narrow_environment"
                | "_initialize_wide_environment"
                | "_get_initial_narrow_environment"
                | "_get_initial_wide_environment",
            )
            | (
                "api-ms-win-crt-environment-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "__p__environ" | "__p__wenviron",
            ) => self.crt_environment(image, function)?,
            (
                "api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "lround" | "lroundf" | "lroundl" | "llround" | "llroundf" | "llroundl",
            ) => math::round_integer(cpu, image, function)?,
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
                "api-ms-win-crt-math-l1-1-0.dll"
                | "ucrtbase.dll"
                | "msvcrt.dll"
                | "vcruntime140.dll",
                "sin" | "cos" | "tan" | "atan2" | "atan" | "acos" | "asin" | "pow" | "exp" | "log"
                | "sqrt" | "fmod" | "ceil" | "floor" | "round" | "trunc" | "log2" | "log10"
                | "exp2" | "fabs" | "fmin" | "fmax" | "sinf" | "cosf" | "tanf" | "atan2f" | "atanf"
                | "acosf" | "asinf" | "powf" | "expf" | "logf" | "sqrtf" | "fmodf" | "ceilf"
                | "floorf" | "roundf" | "truncf" | "log2f" | "log10f" | "exp2f" | "fabsf" | "fminf"
                | "fmaxf" | "sinh" | "sinhf" | "cosh" | "coshf" | "tanh" | "tanhf" | "asinh"
                | "asinhf" | "erf" | "erff" | "nextafter" | "nextafterf" | "expm1" | "expm1l"
                | "expm1f" | "log1p" | "log1pl" | "log1pf" | "lgamma" | "lgammal" | "lgammaf"
                | "hypot" | "hypotf" | "_hypot" | "copysign" | "copysignf" | "copysignl"
                | "_copysign" | "_copysignf",
            ) => {
                math::scalar(cpu, function);
                cpu.gpr[0]
            }
            (
                "api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "strftime" | "wcsftime" | "_Strftime" | "_Wcsftime",
            ) => {
                if self.crt_zone.is_none() && self.environment.contains_key("TZ") {
                    self.crt_zone(image, false)?;
                }
                time::format_crt(
                    image,
                    cpu,
                    matches!(function, "wcsftime" | "_Wcsftime"),
                    self.crt_zone.as_deref(),
                )?
            }
            (
                "api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "__tzname" | "__wtzname" | "__timezone" | "__daylight" | "__dstbias" | "_tzset"
                | "_get_tzname" | "_get_wtzname" | "_get_timezone" | "_get_daylight"
                | "_get_dstbias",
            ) => self.zone_call(image, cpu, function)?,
            (
                "api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "_gmtime64" | "_localtime64" | "_gmtime64_s" | "_localtime64_s" | "_mkgmtime64"
                | "_mktime64" | "_time64",
            ) => {
                let tz = if matches!(function, "_localtime64" | "_localtime64_s" | "_mktime64")
                    && (self.crt_zone.is_some() || self.environment.contains_key("TZ"))
                {
                    self.crt_zone(image, false)?.tz.as_ref()
                } else {
                    None
                };
                time::calendar(image, function, a, b, tz)?
            }
            ("api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll", "clock") => {
                self.clock.elapsed().as_millis() as u32 as u64
            }
            (
                "api-ms-win-crt-time-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "_difftime32" | "_difftime64",
            ) => {
                let [end, start] = if function == "_difftime32" {
                    [a as i32 as i64, b as i32 as i64]
                } else {
                    [a as i64, b as i64]
                };
                let seconds = if end < 0 || start < 0 {
                    convert::errno(image, 22)?;
                    0.
                } else {
                    (end - start) as f64
                };
                cpu.ymm[0][0] = seconds.to_bits();
                cpu.gpr[0]
            }
            ("api-ms-win-crt-heap-l1-1-0.dll", "_set_new_mode") => {
                std::mem::replace(&mut self.new_mode, a as u32) as u64
            }
            (
                "api-ms-win-crt-locale-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "setlocale" | "_wsetlocale",
            ) => self.set_locale(image, a as u32, b, function == "_wsetlocale")?,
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
            (
                "msvcrt.dll"
                | "ucrtbase.dll"
                | "vcruntime140.dll"
                | "api-ms-win-crt-heap-l1-1-0.dll",
                op,
            ) if let Some(op) = heap::Op::parse(op) => self.crt_heap(op, cpu, image)?,
            (
                "msvcrt.dll"
                | "ucrtbase.dll"
                | "vcruntime140.dll"
                | "api-ms-win-crt-string-l1-1-0.dll"
                | "api-ms-win-crt-private-l1-1-0.dll",
                "memchr",
            )
            | ("ntdll.dll", "RtlCompareMemory" | "RtlCompareMemoryUlong" | "memchr") => {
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
                    } else {
                        let src = image.offset(b, n)?;
                        image.mem.copy_within(src..src + n, dest)
                    }
                }
                a
            }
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
                "_wcsicmp" | "_wcsnicmp" | "wcscmp" | "wcsncmp",
            ) => wide::compare(image, function, a, b, cpu.gpr[8] as usize)?,
            ("api-ms-win-crt-string-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll", "_strupr") => {
                if a == 0 {
                    convert::errno(image, 22)?;
                } else {
                    let n = byte_string(image, a, usize::MAX, None)?.len();
                    let p = image.writable(a, n + 1)?;
                    image.mem[p..p + n].make_ascii_uppercase();
                }
                a
            }
            ("api-ms-win-crt-string-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll", "_wcsupr") => {
                wide::upper(image, a)?
            }
            (
                "api-ms-win-crt-string-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "wcscpy" | "wcscat",
            ) => wide::copy_string(image, a, b, function == "wcscat")?,
            ("api-ms-win-crt-string-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll", "wcsncpy") => {
                wide::copy(image, a, b, cpu.gpr[8] as usize)?
            }
            ("api-ms-win-crt-string-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll", "strncpy") => {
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
                "vcruntime140.dll"
                | "msvcrt.dll"
                | "ucrtbase.dll"
                | "api-ms-win-crt-string-l1-1-0.dll",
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
                let size = 8 + 8 * crate::wow::word() as usize;
                let p = image.writable(a, size)?;
                image.mem[p..p + size].fill(0);
                0
            }
            ("msvcp140.dll", "_Cnd_signal" | "_Cnd_broadcast" | "_Cnd_destroy_in_situ") => {
                image.offset(a, 8 + 8 * crate::wow::word() as usize)?;
                0
            }
            ("msvcp140.dll", "_Mtx_destroy_in_situ") => {
                image.offset(a, 16 + 8 * crate::wow::word() as usize)?;
                if self.sections.get(&a).is_some_and(|n| *n != 0) {
                    return Err("destroying a locked C++ mutex".into());
                }
                self.sections.remove(&a);
                0
            }
            ("msvcp140.dll", "_Mtx_init_in_situ") => {
                // Its owner and its depth are the last ones.
                let last = 8 + 8 * crate::wow::word() as usize;
                let p = image.writable(a, last + 8)?;
                image.mem[p..p + last + 8].fill(0);
                image.mem[p..p + 4].copy_from_slice(&(b as u32).to_le_bytes());
                image.mem[p + last..p + last + 4].fill(255);
                self.sections.insert(a, 0);
                0
            }
            ("msvcp140.dll", "_Query_perf_frequency") => 1_000_000_000,
            ("msvcp140.dll", "_Query_perf_counter") => self.counter(),
            ("msvcp140.dll", "_Mtx_lock" | "_Mtx_unlock") => {
                let owner = a + 8 + 8 * u64::from(crate::wow::word());
                let depth = self.sections.get_mut(&a).ok_or("unknown mutex")?;
                if *depth > 0 && image.read64(owner)? as u32 != image.tid {
                    return Err("contended guest mutex".into());
                }
                if function == "_Mtx_unlock" {
                    *depth = depth.checked_sub(1).ok_or("mutex not locked")?
                } else {
                    *depth += 1
                }
                image.put64(
                    owner,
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
                "PathSkipRootA"
                | "PathSkipRootW"
                | "PathCombineA"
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
                let name = string(image, b, function != "SHCreateDirectoryExA")?;
                let path = self.files.path(&name)?;
                self.files.note(&name);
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
                        if self.directories.len() >= 1024 + self.files.imported_folders {
                            return Err("directory count limit".into());
                        }
                        if !self.has_directory(&path[..end]) {
                            self.files.keep_folder(&path[..end], true);
                            Arc::make_mut(&mut self.directories).insert(path[..end].to_owned());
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
                if image.put64(out, 0).is_err() || image.offset(a, 16).is_err() {
                    cpu.gpr[0] = 0x80070057;
                    cpu.gpr[4] += 8;
                    return Ok(());
                }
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
                    Arc::make_mut(&mut self.directories).insert(path.to_ascii_lowercase());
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
            (
                "shell32.dll",
                "SHGetFolderPathW"
                | "SHGetFolderPathA"
                | "SHGetSpecialFolderPathW"
                | "SHGetSpecialFolderPathA"
                | "SHFileOperationW"
                | "SHOpenFolderAndSelectItems"
                | "ILCreateFromPathA"
                | "ILCreateFromPathW"
                | "#155"
                | "#189"
                | "ILFree"
                | "DragFinish"
                | "DragQueryFileW",
            )
            | ("shell32.dll" | "shlwapi.dll", "DllGetVersion") => {
                self.shell_call(function, cpu, image, source)?
            }
            ("shlwapi.dll" | "shcore.dll", "SHDeleteKeyW" | "SHDeleteKeyA") => {
                self.registry.call(image, cpu, function)?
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
            ("advapi32.dll", "RegisterTraceGuidsW" | "RegisterTraceGuidsA") => {
                self.register_trace(image, cpu)?
            }
            ("advapi32.dll", "GetTraceEnableFlags") => 0,
            ("advapi32.dll", "GetTraceEnableLevel") => 5,
            ("advapi32.dll", "GetTraceLoggerHandle") => u64::MAX,
            ("advapi32.dll", "TraceEvent") => self.missing.unavailable(name, 120),
            ("advapi32.dll", "EventUnregister" | "UnregisterTraceGuids") => {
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
                | "CryptImportKey"
                | "CryptDestroyKey"
                | "CryptEncrypt"
                | "CryptDecrypt"
                | "CryptCreateHash"
                | "CryptHashData"
                | "CryptGetHashParam"
                | "CryptDestroyHash"
                | "CryptGenRandom"
                | "CryptReleaseContext"
                | "CryptContextAddRef",
            ) => self.provider(function, cpu, image)?,
            ("msasn1.dll", "ASN1_CreateModule") => self.asn1_module(cpu, image)?,
            ("msasn1.dll", "ASN1_CloseModule") => {
                self.free(a);
                0
            }
            ("cryptnet.dll", "CryptRetrieveObjectByUrlA" | "CryptRetrieveObjectByUrlW") => {
                crypt::retrieve_offline(cpu, image)?
            }
            ("cryptbase.dll", "SystemFunction036")
            | ("advapi32.dll", "SystemFunction036" | "RtlGenRandom") => {
                self.random_bytes(image, a, b as u32)?;
                1
            }
            ("bcryptprimitives.dll", "BCryptGenRandom" | "ProcessPrng")
            | (
                "bcrypt.dll" | "ncrypt.dll",
                "BCryptOpenAlgorithmProvider"
                | "BCryptCloseAlgorithmProvider"
                | "BCryptGetProperty"
                | "BCryptGenRandom"
                | "BCryptCreateHash"
                | "BCryptHashData"
                | "BCryptFinishHash"
                | "BCryptDestroyHash"
                | "BCryptHash",
            )
            | (
                "ncrypt.dll",
                "NCryptOpenStorageProvider"
                | "NCryptFreeObject"
                | "NCryptImportKey"
                | "NCryptDeleteKey"
                | "NCryptDecrypt",
            ) => self.cng(function, cpu, image)?,
            ("ole32.dll" | "combase.dll", "CoCreateGuid") | ("rpcrt4.dll", "UuidCreate") => {
                self.random_bytes(image, a, 16)?;
                let p = image.writable(a, 16)?;
                image.mem[p + 7] = (image.mem[p + 7] & 15) | 0x40;
                image.mem[p + 8] = (image.mem[p + 8] & 63) | 0x80;
                0
            }
            ("oleaut32.dll" | "shell32.dll", "DllCanUnloadNow") => 1,
            // No file has an icon: its window has no place to show it.
            ("shell32.dll", "ExtractIconA" | "ExtractIconW") => 0,
            ("combase.dll" | "shcore.dll", "DllGetActivationFactory") => {
                if image.put64(b, 0).is_ok() {
                    0x80040111
                } else {
                    0x80004003
                }
            }
            (
                "ole32.dll" | "combase.dll",
                "CoInitializeSecurity"
                | "CoAddRefServerProcess"
                | "CoReleaseServerProcess"
                | "CoGetContextToken"
                | "CoGetObjectContext"
                | "CoCreateFreeThreadedMarshaler"
                | "CoMarshalInterThreadInterfaceInStream"
                | "CoGetInterfaceAndReleaseStream"
                | "CoSetProxyBlanket",
            )
            | ("combase.dll", "RoGetBufferMarshaler") => self.com_call(function, cpu, image)?,
            (
                "ole32.dll",
                "OleInitialize" | "OleUninitialize" | "RegisterDragDrop" | "RevokeDragDrop"
                | "ReleaseStgMedium",
            ) => self.ole(image, cpu, function)?,
            ("ole32.dll", f) if f.starts_with("Com::") => self.com_call(f, cpu, image)?,
            ("ole32.dll" | "combase.dll", "PropVariantClear" | "PropVariantCopy")
            | (
                "oleaut32.dll",
                "#2"
                | "#4"
                | "#6"
                | "#7"
                | "#8"
                | "#9"
                | "#12"
                | "#15"
                | "#16"
                | "#17"
                | "#19"
                | "#20"
                | "#23"
                | "#24"
                | "#77"
                | "SysAllocString"
                | "SysAllocStringLen"
                | "SysFreeString"
                | "SysStringLen"
                | "SafeArrayCreate"
                | "SafeArrayDestroy"
                | "SafeArrayAccessData"
                | "SafeArrayUnaccessData"
                | "SafeArrayGetDim"
                | "SafeArrayGetVartype"
                | "SafeArrayGetLBound"
                | "SafeArrayGetUBound"
                | "VariantInit"
                | "VariantClear"
                | "VariantChangeType",
            ) => self.automation_call(function, cpu, image)?,
            ("ole32.dll" | "combase.dll", "CoCreateInstance") if b != 0 => {
                let out = image.read64(cpu.gpr[4] + 40)?;
                if image.put64(out, 0).is_err() {
                    0x80004003
                } else {
                    0x80040110
                }
            }
            ("ole32.dll", op) if op.starts_with("Audio::") => self.audio_call(op, cpu, image)?,
            ("ole32.dll" | "combase.dll", "CoCreateInstance") if dinput::class(image, a) => {
                self.dinput_instance(cpu, image)
            }
            ("ole32.dll" | "combase.dll", "CoCreateInstance") if b == 0 => {
                let class = image.offset(a, 16)?;
                image.offset(cpu.gpr[9], 16)?;
                let audio = image.mem[class..class + 16] == audio::CLASS;
                let legacy_audio = image.mem[class..class + 16] == xaudio::CLASS;
                let direct_sound = dsound::class(&image.mem[class..class + 16]);
                let direct_show = dshow::class(&image.mem[class..class + 16]);
                if trace && !audio && !legacy_audio && !direct_sound && !direct_show {
                    eprintln!("unregistered class {:02x?}", &image.mem[class..class + 16])
                }
                let out = image.read64(cpu.gpr[4] + 40)?;
                image.put64(out, 0)?;
                if self.apartment_kind().is_none() {
                    0x800401f0
                } else if audio {
                    self.audio_enumerator(image, cpu.gpr[8] as u32, cpu.gpr[9], out)?
                } else if legacy_audio {
                    self.xaudio_legacy_instance(image, cpu.gpr[8] as u32, cpu.gpr[9], out)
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
                self.open_token(image, a, b as u32, cpu.gpr[8])?
            }
            ("advapi32.dll", "AdjustTokenPrivileges") => self.adjust_token(image, cpu)?,
            (
                "advapi32.dll",
                "LookupPrivilegeValueA"
                | "LookupPrivilegeValueW"
                | "OpenSCManagerA"
                | "OpenSCManagerW"
                | "CloseServiceHandle"
                | "OpenServiceA"
                | "OpenServiceW"
                | "QueryServiceConfigA"
                | "QueryServiceConfigW"
                | "QueryServiceStatus",
            ) => self
                .administration
                .call(image, function, a, b, cpu.gpr[8])?,
            ("advapi32.dll", "GetTokenInformation") if self.token_query_denied(a) => {
                set_error(image, 5)?;
                0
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
            ("ntdll.dll", "RtlFlsAlloc" | "RtlFlsFree" | "RtlFlsGetValue" | "RtlFlsSetValue") => {
                self.fls(function, image, a, b)?
            }
            ("ntdll.dll", "NtYieldExecution") => {
                self.sync.yielding = true;
                sync::NO_YIELD_PERFORMED
            }
            ("ntdll.dll", "NtQueueApcThread" | "NtTestAlert") => {
                self.nt_apc(cpu, image, function)?
            }
            ("ntdll.dll", "NtDelayExecution") => self.nt_delay(cpu, image)?,
            ("ntdll.dll", "NtQueryTimerResolution" | "NtSetTimerResolution") => {
                self.timer_resolution(cpu, image, function == "NtSetTimerResolution")?
            }
            ("ntdll.dll", "NtClose") => return self.nt_close(cpu, image, trace, source),
            ("ntdll.dll", "NtAllocateVirtualMemoryEx") => {
                self.alloc_extended(image, cpu, function)?
            }
            ("ntdll.dll", "NtSetInformationThread") => 0xc0000002,
            (
                "wininet.dll",
                "InternetOpenA"
                | "InternetOpenW"
                | "InternetConnectA"
                | "InternetConnectW"
                | "InternetOpenUrlA"
                | "InternetOpenUrlW"
                | "HttpOpenRequestA"
                | "HttpOpenRequestW"
                | "HttpSendRequestA"
                | "HttpSendRequestW"
                | "HttpQueryInfoA"
                | "HttpQueryInfoW"
                | "HttpAddRequestHeadersA"
                | "HttpAddRequestHeadersW"
                | "InternetCloseHandle"
                | "InternetReadFile"
                | "InternetQueryDataAvailable"
                | "InternetGetConnectedState"
                | "InternetSetOptionA"
                | "InternetSetOptionW"
                | "InternetQueryOptionA"
                | "InternetQueryOptionW",
            ) => self.internet.internet(function, cpu, image)?,
            ("winhttp.dll", _) => self.http.call(function, cpu, image)?,
            (
                "iphlpapi.dll" | "ws2_32.dll" | "secur32.dll" | "security.dll" | "normaliz.dll"
                | "wldap32.dll" | "icmp.dll",
                _,
            ) => self.network(dll, function, cpu, image)?,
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
            ("gdi32.dll", "CreateDIBSection") => self.dib_section(cpu, image)?,
            ("gdi32.dll", "DeleteObject") => self.delete_gdi(image, cpu)?,
            ("comctl32.dll" | "comctl32_v6.dll", "TaskDialogIndirect") => {
                windows::task_dialog(image, cpu)?
            }
            ("user32.dll", "LoadStringW") => resources::load_string(image, cpu)?,
            (
                "shcore.dll",
                "GetDpiForMonitor" | "SetProcessDpiAwareness" | "GetProcessDpiAwareness",
            )
            | ("uxtheme.dll", "EnableThemeDialogTexture" | "IsThemeDialogTextureEnabled")
            | ("shell32.dll", "DragAcceptFiles") => {
                self.windows.desktop_api(function, cpu, image)?
            }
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
                message_box::show(image, function, [b, cpu.gpr[8], cpu.gpr[9]])?
            }
            (
                "gdi32.dll",
                "D3DKMTEnumAdapters2"
                | "D3DKMTOpenAdapterFromDeviceName"
                | "D3DKMTCloseAdapter"
                | "D3DKMTQueryAdapterInfo"
                | "GetDeviceGammaRamp"
                | "SetDeviceGammaRamp"
                | "GetICMProfileW"
                | "GetTextMetricsW"
                | "GetTextExtentPoint32A"
                | "SelectPalette"
                | "RealizePalette"
                | "CreateDCW"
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
                | "waveOutSetVolume"
                | "waveOutGetVolume"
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
            ("imm32.dll", "ImmLockIMC" | "ImmLockIMCC" | "ImmUnlockIMC" | "ImmUnlockIMCC") => {
                self.lock_ime(function, a, image)?
            }
            ("imm32.dll", "ImmDisableIME") => {
                u64::from(matches!(a as u32, 0 | u32::MAX) || a as u32 == image.tid)
            }
            ("imm32.dll", _) => self
                .windows
                .imm(function, cpu, image)?
                .ok_or_else(|| format!("import {name} from {ret:#x}"))?,
            ("crypt32.dll", "CryptQueryObject") => self.query_crypt(cpu, image, source)?,
            (
                "crypt32.dll",
                "CryptVerifyMessageSignature"
                | "CertGetNameStringA"
                | "CertGetNameStringW"
                | "CertGetEnhancedKeyUsage"
                | "CertVerifyTimeValidity"
                | "CertFreeCertificateContext"
                | "CertOpenStore"
                | "CertOpenSystemStoreA"
                | "CertOpenSystemStoreW"
                | "CertEnumCertificatesInStore"
                | "CertAddStoreToCollection"
                | "CertCloseStore"
                | "CertAddEncodedCertificateToStore"
                | "CertGetCertificateChain"
                | "CertFreeCertificateChain"
                | "CertVerifyCertificateChainPolicy"
                | "CertFindCertificateInStore"
                | "CertGetIssuerCertificateFromStore"
                | "CryptMsgOpenToDecode"
                | "CryptMsgUpdate"
                | "CryptMsgClose"
                | "CryptMsgGetParam"
                | "CryptDecodeObjectEx"
                | "CryptBinaryToStringA"
                | "CryptBinaryToStringW"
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
            (
                "msacm32.dll",
                "acmFormatSuggest"
                | "acmStreamOpen"
                | "acmStreamClose"
                | "acmStreamReset"
                | "acmStreamSize"
                | "acmStreamPrepareHeader"
                | "acmStreamConvert"
                | "acmStreamUnprepareHeader",
            ) => self.acm_call(image, cpu, function),
            ("wmvcore.dll", "WMCreateSyncReader") => self.mf_call(dll, function, cpu, image),
            (
                "avrt.dll",
                "AvSetMmThreadCharacteristicsA"
                | "AvSetMmThreadCharacteristicsW"
                | "AvSetMmThreadPriority"
                | "AvRevertMmThreadCharacteristics",
            ) => self.avrt(function, cpu, image)?,
            ("mmdevapi.dll" | "xaudio2_7.dll", "DllGetClassObject" | "DllCanUnloadNow") => {
                self.audio_server(dll, function, cpu, image)?
            }
            ("windows.gaming.input.dll", "DllGetActivationFactory" | "DllCanUnloadNow") => {
                self.gaming_call(image, function, cpu)
            }
            ("windows.gaming.input.dll", op) if op.starts_with("Gaming::") => {
                self.gaming_call(image, op, cpu)
            }
            ("gameinput.dll", "GameInputCreate") => {
                if image.put64(a, 0).is_err() {
                    0x80004003
                } else {
                    self.missing.unavailable(name, 0x80004001)
                }
            }
            (
                "setupapi.dll" | "cfgmgr32.dll",
                "CM_Locate_DevNodeA"
                | "CM_Locate_DevNodeW"
                | "CM_Get_Parent"
                | "CM_Get_Device_IDA"
                | "CM_Get_Device_IDW"
                | "CM_Get_Device_ID_Size"
                | "CM_Get_Device_ID_ListA"
                | "CM_Get_Device_ID_ListW"
                | "CM_Get_Device_ID_List_SizeA"
                | "CM_Get_Device_ID_List_SizeW"
                | "CM_Get_DevNode_PropertyW",
            )
            | (
                "cfgmgr32.dll",
                "CM_MapCrToWin32Err" | "CM_Register_Notification" | "CM_Unregister_Notification",
            ) => self.config_api(function, cpu, image)?,
            ("hid.dll", "HidD_GetHidGuid") => {
                let p = image.writable(a, 16)?;
                image.mem[p..p + 16].copy_from_slice(&xinput::hid::GUID);
                0
            }
            (
                "setupapi.dll",
                "SetupDiGetClassDevsA"
                | "SetupDiGetClassDevsW"
                | "SetupDiOpenDeviceInterfaceA"
                | "SetupDiOpenDeviceInterfaceW"
                | "SetupDiGetDeviceInterfacePropertyW"
                | "SetupDiGetDevicePropertyW"
                | "SetupGetInfDriverStoreLocationW"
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
            (
                "amd_ags_x64.dll"
                | "amd_fidelityfx_dx12.dll"
                | "amd_fidelityfx_loader_dx12.dll"
                | "libxess.dll"
                | "sl.interposer.dll"
                | "gfsdk_aftermath_lib.x64.dll"
                | "gfsdk_ssao_d3d12.win64.dll"
                | "dxcompiler.dll"
                | "d3dcompiler_47.dll"
                | "granny2_x64.dll"
                | "crs-client.dll"
                | "eossdk-win64-shipping.dll",
                _,
            ) => 'sdk: {
                #[cfg(any(target_os = "android", black_mac_vulkan))]
                if let Some(code) = self.scaler(dll, function, cpu, image)? {
                    break 'sdk code;
                }
                if self.sdk_guest(image, dll, function, trace)? {
                    return Ok(());
                }
                let Some(code) = self.optional_sdk(dll, function, cpu, image)? else {
                    return self.unbound(name, cpu, image, trace);
                };
                self.missing.unavailable(name, code)
            }
            ("baselib.dll", op) => {
                if !self.sync.native_baselib && self.guest_import(image, dll, op, trace)? {
                    return Ok(());
                }
                self.sync.native_baselib = true;
                if let Some(action) = baselib_loader::operation(op) {
                    self.baselib_loader(image, action, cpu, trace)?
                } else {
                    self.sync.baselib(op, a, b as u32, image.tid)?
                }
            }
            _ => return self.unbound(name, cpu, image, trace),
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

impl DesktopMode {
    // Scale the mode once, before games choose their back buffers. Explicit
    // resource sizes and viewports must stay in the same guest coordinates.
    fn scaled(self, value: &str) -> Option<Self> {
        if !value.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
            return None;
        }
        let factor = value.parse::<f64>().ok()?;
        let width = (self.width as f64 * factor).round() as u32;
        let height = (self.height as f64 * factor).round() as u32;
        ((320..=4096).contains(&width) && (200..=4096).contains(&height)).then_some(Self {
            width,
            height,
            hz: self.hz,
        })
    }

    /// The common modes that fit in this one, which is the last as on a display.
    fn list(self) -> Vec<Self> {
        const SIZES: [(u32, u32); 14] = [
            (640, 480),
            (800, 600),
            (1024, 768),
            (1280, 720),
            (1280, 800),
            (1366, 768),
            (1440, 900),
            (1600, 900),
            (1680, 1050),
            (1920, 1080),
            (1920, 1200),
            (2560, 1440),
            (2560, 1600),
            (3840, 2160),
        ];
        let fit = |&(w, h): &(u32, u32)| {
            w <= self.width && h <= self.height && (w, h) != (self.width, self.height)
        };
        let sizes = SIZES.into_iter().filter(fit);
        sizes
            .map(|(width, height)| Self {
                width,
                height,
                ..self
            })
            .chain([self])
            .collect()
    }

    /// The nearest of some modes to a size, where zero is any.
    fn closest(modes: &[Self], width: u32, height: u32) -> Option<Self> {
        if width == 0 {
            return modes.last().copied();
        }
        let far = |m: &&Self| m.width.abs_diff(width) as u64 + m.height.abs_diff(height) as u64;
        modes.iter().rev().min_by_key(far).copied()
    }
}

// A game that kept a size of an earlier run looks for it here. While the list has
// one mode it takes the one that was chosen for it, so the rest are on request.
static DISPLAY_MODES: std::sync::LazyLock<Vec<DesktopMode>> = std::sync::LazyLock::new(|| {
    if std::env::var("BLACK_MODE_LIST").as_deref() == Ok("1") {
        DESKTOP_MODE.list()
    } else {
        vec![*DESKTOP_MODE]
    }
});

static DESKTOP_MODE: std::sync::LazyLock<DesktopMode> = std::sync::LazyLock::new(|| {
    let mode = std::env::var("BLACK_DISPLAY_MODE")
        .ok()
        .and_then(|s| desktop_mode(&s))
        .unwrap_or(DesktopMode {
            width: 1920,
            height: 1080,
            hz: 60,
        });
    std::env::var("BLACK_RENDER_SCALE")
        .ok()
        .and_then(|s| mode.scaled(&s))
        .unwrap_or(mode)
});

#[test]
fn desktop_scale_changes_both_axes_once_and_preserves_refresh() {
    let panel = desktop_mode("3040x1904@165").unwrap();
    assert_eq!(panel.scaled("1"), Some(panel));
    assert_eq!(panel.scaled("0.5"), desktop_mode("1520x952@165"));
    assert_eq!(panel.scaled(".75"), desktop_mode("2280x1428@165"));
    let hd = desktop_mode("1920x1080@120").unwrap();
    assert_eq!(hd.scaled("2"), desktop_mode("3840x2160@120"));
    assert_eq!(hd.scaled("0.666667"), desktop_mode("1280x720@120"));
    assert_eq!(
        desktop_mode("641x401@60").unwrap().scaled(".5"),
        desktop_mode("321x201@60")
    );
    for bad in [
        "", ".", "1.2.3", "NaN", "inf", "-1", "+1", "1e0", "1 ", "0", ".10", "2",
    ] {
        assert_eq!(panel.scaled(bad), None, "{bad}");
    }
}

#[test]
fn the_list_of_modes_ends_in_the_current_one() {
    let panel = desktop_mode("3040x1904@165").unwrap();
    let modes = panel.list();
    assert_eq!(modes.len(), 14);
    assert_eq!(modes[0], desktop_mode("640x480@165").unwrap());
    assert_eq!(modes.last(), Some(&panel));
    assert!(modes.iter().all(|m| m.width <= 3040 && m.height <= 1904));
    let hd = desktop_mode("1920x1080@60").unwrap();
    assert_eq!(hd.list().iter().filter(|m| **m == hd).count(), 1);
    assert_eq!(hd.list().last(), Some(&hd));
    let small = desktop_mode("320x200@60").unwrap();
    assert_eq!(small.list(), [small]);

    let near = |w, h| DesktopMode::closest(&modes, w, h).map(|m| (m.width, m.height));
    assert_eq!(near(0, 0), Some((3040, 1904)));
    assert_eq!(near(1920, 1080), Some((1920, 1080)));
    assert_eq!(near(1900, 1100), Some((1920, 1080)));
    assert_eq!(near(4096, 4096), Some((3040, 1904)));
    assert_eq!(
        DesktopMode::closest(&[panel], 1920, 1080),
        Some(panel),
        "one mode is always the answer"
    );
}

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
        let end = (src + max * step).min(image.mem.end(src));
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

/// What a formatted text leaves in a buffer of `cap` units: how many of its
/// units, how many zeros and the result, by the options of the UCRT.
fn truncated(options: u64, len: usize, cap: usize) -> (usize, usize, u64) {
    if len < cap {
        return (len, 1, len as u64);
    }
    // Legacy vsnprintf: a full buffer has no zero. Its length can still match.
    if options & 1 != 0 {
        let count = if len == cap {
            len as u64
        } else {
            u32::MAX.into()
        };
        return (cap, 0, count);
    }
    let count = if options & 2 != 0 {
        len as u64
    } else {
        u32::MAX.into()
    };
    (cap.saturating_sub(1), cap.min(1), count)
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

// The locale is always "C", where each byte is a character, so no conversion
// state goes from one call to the next.
fn crt_character(img: &mut Image, dst: u64, src: u64, len: u64) -> Result<u64> {
    if src == 0 {
        return Ok(0);
    }
    if len == 0 {
        return Ok(-2i64 as u64);
    }
    let c = img.mem[img.offset(src, 1)?];
    if dst != 0 {
        let p = img.writable(dst, 2)?;
        img.mem[p..p + 2].copy_from_slice(&[c, 0]);
    }
    Ok(u64::from(c != 0))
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
    if !matches!(cp, 0 | 1 | 437 | 1252 | 65001) {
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
    let oem = matches!(cp, 1 | 437);
    let mut defaulted = false;
    let data: Vec<u8> = if to_wide {
        let chars: Vec<u16> = if cp == 65001 {
            String::from_utf8_lossy(bytes).encode_utf16().collect()
        } else {
            let decode = if oem {
                global::clipboard::cp437_decode
            } else {
                cp1252_decode
            };
            bytes.iter().map(|&c| decode(c)).collect()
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
            let encode = if oem {
                global::clipboard::cp437_encode
            } else {
                cp1252_encode
            };
            chars
                .map(|c| {
                    encode(c).unwrap_or_else(|| {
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

#[cfg(not(black_steam))]
impl System {
    pub fn next_event(&mut self) -> Result<Option<(i32, Vec<u8>)>> {
        Ok(None)
    }
    pub fn steam_result(&self, _: u64, _: i32, _: u32) -> Result<(Vec<u8>, bool)> {
        Err("Steam session requires Android".into())
    }
    pub(crate) fn steam_version(&mut self, _: &str) -> Option<&'static str> {
        None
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
