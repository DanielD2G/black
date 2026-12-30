pub(super) mod jobs;
pub(super) mod present;
mod private;
use super::*;
use imports::{Returns::*, Row};
pub(super) use private::Data;
use std::ffi::c_void;

pub(super) const INVALID_ARG: u64 = 0x80070057;
pub(super) const NOT_IMPLEMENTED: u64 = 0x80004001;
pub(super) const OUT_OF_MEMORY: u64 = 0x8007000e;
const NO_INTERFACE: u64 = 0x80004002;
const POINTER: u64 = 0x80004003;
pub(super) const INVALID_CALL: u64 = 0x887a0001;
pub(super) const DEVICE_REMOVED: u64 = 0x887a0005;
const NOT_FOUND: u64 = 0x887a0002;
const MORE_DATA: u64 = 0x887a0003;
pub(super) const UNSUPPORTED: u64 = 0x887a0004;

pub(super) const IUNKNOWN: u128 = 0x46000000000000c00000000000000000;
pub(super) const OBJECT: u128 = 0x2e7aa643eb28e09b463976f3aec22fb8;
const FACTORY: u128 = 0x69e31a32aec91ab244ae21c77b7166ec;
const FACTORY1: u128 = 0x87b3d1833c2529a84dbaf26f770aae78;
const FACTORY2: u128 = 0xd0a636fa3036b0874c48e07250c83a1c;
const FACTORY3: u128 = 0xbd37b895aa47ca864c7dcd4625483823;
const FACTORY4: u128 = 0x8a16e539ca210cbf464fef361bc6ea02;
const FACTORY5: u128 = 0x8d83f875cd84fd874dcaee657632e1f5;
const FACTORY6: u128 = 0x171d0a0a90773cb044a9ff09c1b6694f;
const FACTORY7: u128 = 0xa820fb7a9aeec18444da76dba4966eed;
const ADAPTER: u128 = 0xc04d53e8989714bd4ccf12ac2411e7e1;
const ADAPTER1: u128 = 0x051a01796808fd914626383929038f61;
const ADAPTER2: u128 = 0xb5ace5f85fe044864b84fa0e0aa1ae0a;
const ADAPTER3: u128 = 0xfd933ece538098a743101392645967a4;
const ADAPTER4: u128 = 0x4ed27bbf66af2ca841814fbf3c8d99d1;
const SWAP: u128 = 0x6a88b8239d6a04aa4c0ad2e7310d36a0;
const DXGI_DEVICE: u128 = 0x4cc8445ffd88328c44e6137754ec77fa;
const FIRST_ADAPTER: usize = 3;
const OUTPUT1: u128 = 0xcc66662285a640a34b83939b00cddea8;
const OUTPUT2: u128 = 0x6483e29d96dab19946632724595e39d1;
const OUTPUT3: u128 = 0x189bf9f7325be0a841f47e7e8a6bb301;
const OUTPUT4: u128 = 0x602a03847861539f414d2196dc7dca35;
const OUTPUT5: u128 = 0x982d28fd420c3c8342ebab5280a07424;
const OUTPUT6: u128 = 0xa1773f517f13d7ad4b84aaec068346e8;
const OUTPUT: u128 = 0xaa1302c28d5a528d4690c735ae02eedb;

#[repr(C)]
struct Info {
    name: [u8; 256],
    vendor: u32,
    device: u32,
    dedicated: u64,
    shared: u64,
    driver: u32,
}

#[cfg(target_os = "android")]
pub(super) fn guest_memory(gpu: *mut c_void, image: &Image) {
    unsafe extern "C" {
        fn black_gpu_guest(
            gpu: *mut c_void,
            base: usize,
            len: usize,
            pageout: extern "C" fn(usize, usize, usize, u64) -> usize,
        );
    }
    unsafe {
        black_gpu_guest(
            gpu,
            image.jit_base() as usize,
            image.jit_len(),
            memory::pressure::pageout,
        );
    }
}

unsafe extern "C" {
    fn black_catalog_open(catalog: *mut *mut c_void, count: *mut u32) -> i32;
    fn black_catalog_release(catalog: *mut c_void);
    fn black_catalog_d3d12(catalog: *mut c_void, index: u32) -> u64;
    fn black_catalog_memory(catalog: *mut c_void, index: u32, segment: u32, out: *mut u64);
    fn black_catalog_info(catalog: *mut c_void, index: u32) -> *const Info;
    fn black_gpu_create(
        out: *mut *mut c_void,
        catalog: *mut c_void,
        index: u32,
        capabilities_only: i32,
    ) -> i32;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Factory,
    Adapter,
    Output,
    Swap,
}
use Kind::*;

impl Kind {
    fn supports(self, iid: u128) -> bool {
        matches!(iid, IUNKNOWN | OBJECT)
            || matches!(
                (self, iid),
                (
                    Factory,
                    FACTORY
                        | FACTORY1
                        | FACTORY2
                        | FACTORY3
                        | FACTORY4
                        | FACTORY5
                        | FACTORY6
                        | FACTORY7
                ) | (Adapter, ADAPTER | ADAPTER1 | ADAPTER2 | ADAPTER3 | ADAPTER4)
                    | (
                        Output,
                        OUTPUT | OUTPUT1 | OUTPUT2 | OUTPUT3 | OUTPUT4 | OUTPUT5 | OUTPUT6
                    )
                    | (Swap, SWAP)
            )
    }
    fn methods(self) -> (u64, &'static [Row]) {
        match self {
            Factory => (
                32,
                &[
                    (7, "EnumAdapters", Status),
                    (8, "MakeWindowAssociation", Status),
                    (9, "GetWindowAssociation", Status),
                    (10, "CreateSwapChain", Status),
                    (11, "CreateSoftwareAdapter", Status),
                    (12, "EnumAdapters1", Status),
                    (13, "IsCurrent", Value),
                    (14, "IsWindowedStereoEnabled", Value),
                    (15, "CreateSwapChainForHwnd", Status),
                    (16, "CreateSwapChainForCoreWindow", Status),
                    (17, "GetSharedResourceAdapterLuid", Status),
                    (18, "RegisterStereoStatusWindow", Status),
                    (19, "RegisterStereoStatusEvent", Status),
                    (20, "UnregisterStereoStatus", Nothing),
                    (21, "RegisterOcclusionStatusWindow", Status),
                    (22, "RegisterOcclusionStatusEvent", Status),
                    (23, "UnregisterOcclusionStatus", Nothing),
                    (24, "CreateSwapChainForComposition", Status),
                    (25, "GetCreationFlags", Value),
                    (26, "EnumAdapterByLuid", Status),
                    (27, "EnumWarpAdapter", Status),
                    (28, "CheckFeatureSupport", Status),
                    (29, "EnumAdapterByGpuPreference", Status),
                    (30, "RegisterAdaptersChangedEvent", Status),
                    (31, "UnregisterAdaptersChangedEvent", Status),
                ],
            ),
            Adapter => (
                19,
                &[
                    (7, "EnumOutputs", Status),
                    (8, "GetDesc", Status),
                    (9, "CheckInterfaceSupport", Status),
                    (10, "GetDesc1", Status),
                    (11, "GetDesc2", Status),
                    (
                        12,
                        "RegisterHardwareContentProtectionTeardownStatusEvent",
                        Status,
                    ),
                    (
                        13,
                        "UnregisterHardwareContentProtectionTeardownStatus",
                        Nothing,
                    ),
                    (14, "QueryVideoMemoryInfo", Status),
                    (15, "SetVideoMemoryReservation", Status),
                    (
                        16,
                        "RegisterVideoMemoryBudgetChangeNotificationEvent",
                        Status,
                    ),
                    (17, "UnregisterVideoMemoryBudgetChangeNotification", Nothing),
                    (18, "GetDesc3", Status),
                ],
            ),
            Swap => (
                41,
                &[
                    (7, "GetDevice", Status),
                    (8, "Present", Status),
                    (9, "GetBuffer", Status),
                    (10, "SetFullscreenState", Status),
                    (11, "GetFullscreenState", Status),
                    (12, "GetDesc", Status),
                    (13, "ResizeBuffers", Status),
                    (14, "ResizeTarget", Status),
                    (15, "GetContainingOutput", Status),
                    (16, "GetFrameStatistics", Status),
                    (17, "GetLastPresentCount", Status),
                    (18, "GetDesc1", Status),
                    (19, "GetFullscreenDesc", Status),
                    (20, "GetHwnd", Status),
                    (21, "GetCoreWindow", Status),
                    (22, "Present1", Status),
                    (23, "IsTemporaryMonoSupported", Value),
                    (24, "GetRestrictToOutput", Status),
                    (25, "SetBackgroundColor", Status),
                    (26, "GetBackgroundColor", Status),
                    (27, "SetRotation", Status),
                    (28, "GetRotation", Status),
                    (29, "SetSourceSize", Status),
                    (30, "GetSourceSize", Status),
                    (31, "SetMaximumFrameLatency", Status),
                    (32, "GetMaximumFrameLatency", Status),
                    (33, "GetFrameLatencyWaitableObject", Value),
                    (34, "SetMatrixTransform", Status),
                    (35, "GetMatrixTransform", Status),
                    (36, "GetCurrentBackBufferIndex", Value),
                    (37, "CheckColorSpaceSupport", Status),
                    (38, "SetColorSpace1", Status),
                    (39, "ResizeBuffers1", Status),
                    (40, "SetHDRMetaData", Status),
                ],
            ),
            Output => (
                29,
                &[
                    (7, "GetDesc", Status),
                    (8, "GetDisplayModeList", Status),
                    (9, "FindClosestMatchingMode", Status),
                    (10, "WaitForVBlank", Status),
                    (11, "TakeOwnership", Status),
                    (12, "ReleaseOwnership", Nothing),
                    (13, "GetGammaControlCapabilities", Status),
                    (14, "SetGammaControl", Status),
                    (15, "GetGammaControl", Status),
                    (16, "SetDisplaySurface", Status),
                    (17, "GetDisplaySurfaceData", Status),
                    (18, "GetFrameStatistics", Status),
                    (19, "GetDisplayModeList1", Status),
                    (20, "FindClosestMatchingMode1", Status),
                    (21, "GetDisplaySurfaceData1", Status),
                    (22, "DuplicateOutput", Status),
                    (23, "SupportsOverlays", Value),
                    (24, "CheckOverlaySupport", Status),
                    (25, "CheckOverlayColorSpaceSupport", Status),
                    (26, "DuplicateOutput1", Status),
                    (27, "GetDesc1", Status),
                    (28, "CheckHardwareCompositionSupport", Status),
                ],
            ),
        }
    }
}

#[derive(Default, Clone)]
struct Object {
    address: u64,
    refs: u32,
}

#[derive(Default)]
pub(super) struct Catalog {
    pub(super) parallel: bool,
    // The running thread keeps the world lock, so it must not wait for others.
    pub(super) held: bool,
    pub(super) gate: std::sync::Arc<crate::vm::gate::Gate>,
    pub(super) devices: [jobs::Lane; 2],
    pub(super) drafts: d3d12::Drafts,
    // What the device failed for a thread that is on its way to the dispatcher.
    pub(super) refused: BTreeMap<u32, d3d12::Refusal>,
    raw: *mut c_void,
    count: u32,
    shared_limit: u64,
    fixed_limit: bool,
    tables: [u64; 4],
    association: u64,
    feature_queries: std::collections::BTreeSet<(u32, u32)>,
    next_cookie: u32,
    subscriptions: BTreeMap<u32, (usize, &'static str)>,
    reservations: BTreeMap<(usize, u32), u64>,
    pub(super) private: std::sync::Arc<Data>,
    // Slot 0 holds the factory, 1 the virtual output, 2 the swap chain, then one object per adapter.
    objects: Vec<Object>,
}

impl Drop for Catalog {
    fn drop(&mut self) {
        unsafe { black_catalog_release(self.raw) }
    }
}

/// The share of system memory that an integrated adapter offers. Half of the
/// physical memory, as on Windows, unless other programs already hold it.
/// Graphics pages stay resident, so the program needs part of the rest.
fn shared_memory((total, available): (u64, u64)) -> u64 {
    let half = total / 2;
    if available == 0 {
        half
    } else {
        half.min(available / 8 * 5)
    }
}

/// The budget stops growing when the system runs short of memory, which tells
/// the program to keep to what it has. It never falls below the usage: here
/// every allocation stays resident, so what a program evicts frees nothing.
/// One that manages its residency would wait for the GPU in each submission.
fn live_budget((total, available): (u64, u64), usage: u64) -> u64 {
    static FALLS: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        std::env::var_os("BLACK_LIVE_BUDGET").is_some_and(|v| v == "0")
    });
    let headroom = total / 16;
    if available >= headroom {
        return usage
            .saturating_add(available - headroom)
            .max(usage / 8 * 9);
    }
    if *FALLS {
        usage.saturating_sub(headroom - available)
    } else {
        usage / 8 * 9
    }
}

// The automatic limit is an estimate taken when the adapter was opened.
// Shared pages already in use can outgrow that estimate. Keep the same
// margin as live_budget, subject to the driver and any explicit user limit.
fn shared_budget(driver: u64, limit: u64, usage: u64, host: (u64, u64), adaptive: bool) -> u64 {
    if host.1 == 0 {
        return driver.min(limit);
    }
    let limit = if adaptive {
        limit.max(usage.saturating_add(usage / 8))
    } else {
        limit
    };
    driver.min(limit).min(live_budget(host, usage))
}

/// What the program is told of one of its two kinds of memory, with
/// `BLACK_MEMORY_STATS=1`, each time it moves.
fn tell_budget(
    segment: usize,
    budget: u64,
    usage: u64,
    (total, available): (u64, u64),
    limit: u64,
) {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static ON: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        std::env::var_os("BLACK_MEMORY_STATS").is_some_and(|value| value == "1")
    });
    static TOLD: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
    let told = &TOLD[segment & 1];
    if *ON && budget.abs_diff(told.load(Relaxed)) >= 64 << 20 {
        told.store(budget, Relaxed);
        eprintln!(
            "compat budget segment={segment} budget_mb={} usage_mb={} available_mb={} limit_mb={} total_mb={}",
            budget >> 20,
            usage >> 20,
            available >> 20,
            limit >> 20,
            total >> 20,
        );
    }
}

// MoltenVK initializes its extension table lazily. Simultaneous first
// instances from DXGI and guest Vulkan can see a partial table and reject
// properties2. Ask for the count once before either API creates an instance.
#[cfg(black_mac_vulkan)]
pub(super) fn init_moltenvk() {
    unsafe extern "C" {
        fn vkEnumerateInstanceExtensionProperties(
            layer: *const std::ffi::c_char,
            count: *mut u32,
            properties: *mut c_void,
        ) -> i32;
    }
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        let mut count = 0;
        // Request no array. Actual instance creation still reports errors.
        unsafe {
            vkEnumerateInstanceExtensionProperties(
                std::ptr::null(),
                &mut count,
                std::ptr::null_mut(),
            );
        }
    });
}

impl Catalog {
    fn load(&mut self) -> Result<()> {
        if self.raw.is_null() {
            #[cfg(black_mac_vulkan)]
            init_moltenvk();
            let rc = unsafe { black_catalog_open(&mut self.raw, &mut self.count) };
            if rc != 0 {
                return Err(format!("Vulkan adapter enumeration returned {rc}"));
            }
            // Vulkan can expose several heaps backed by the same physical RAM.
            let configured = std::env::var("BLACK_VIDEO_MEMORY")
                .ok()
                .and_then(|mb| mb.parse::<u64>().ok())
                .filter(|mb| (1..1 << 20).contains(mb));
            self.fixed_limit = configured.is_some();
            self.shared_limit = configured.map_or_else(
                || shared_memory(super::memory::host_memory()),
                |mb| mb << 20,
            );
            self.objects
                .resize(self.count as usize + FIRST_ADAPTER, Object::default());
        }
        Ok(())
    }
    pub(super) fn populate_devices(
        &mut self,
        sets: &mut setup::Devices,
        registry: &mut registry::Registry,
    ) -> Result<()> {
        self.load()?;
        for index in 0..self.count {
            let info = unsafe { black_catalog_info(self.raw, index).as_ref() }
                .ok_or("invalid Vulkan adapter index")?;
            let name = info.name.split(|&c| c == 0).next().unwrap_or_default();
            sets.add(
                registry,
                String::from_utf8_lossy(name).into_owned(),
                info.vendor,
                info.device,
                info.driver,
            );
        }
        Ok(())
    }
    pub(super) fn swap_handle(&self) -> u64 {
        self.objects
            .get(2)
            .filter(|o| o.refs > 0)
            .map_or(0, |o| o.address)
    }
    fn lookup(&self, ptr: u64) -> Option<usize> {
        self.objects
            .iter()
            .position(|obj| obj.refs != 0 && obj.address == ptr)
    }
    #[cfg(feature = "lab")]
    pub(super) fn first_adapter(&self, ptr: u64) -> bool {
        self.lookup(ptr) == Some(FIRST_ADAPTER)
    }
    pub(super) fn adapter_index(&mut self, ptr: u64) -> Result<Option<u32>> {
        self.load()?;
        if ptr == 0 {
            return Ok((self.count != 0).then_some(0));
        }
        Ok(self
            .lookup(ptr)
            .and_then(|slot| slot.checked_sub(FIRST_ADAPTER))
            .map(|i| i as u32))
    }
    pub(super) fn capabilities12(&mut self, ptr: u64) -> Result<Option<(u32, u64)>> {
        Ok(self
            .adapter_index(ptr)?
            .map(|i| (i, unsafe { black_catalog_d3d12(self.raw, i) })))
    }
    pub(super) fn device(&mut self, ptr: u64, out: &mut *mut c_void) -> Result<bool> {
        self.open_adapter(ptr, out, false)
    }
    pub(super) fn open_adapter(
        &mut self,
        ptr: u64,
        out: &mut *mut c_void,
        capabilities_only: bool,
    ) -> Result<bool> {
        let Some(index) = self.adapter_index(ptr)? else {
            return Ok(false);
        };
        let rc = unsafe { black_gpu_create(out, self.raw, index, i32::from(capabilities_only)) };
        if rc != 0 {
            return Err(format!("Vulkan device {index} returned {rc}"));
        }
        Ok(true)
    }
    fn kind(slot: usize) -> Kind {
        match slot {
            0 => Factory,
            1 => Output,
            2 => Swap,
            _ => Adapter,
        }
    }
    fn parent(slot: usize) -> Option<usize> {
        match slot {
            0 => None,
            1 => Some(FIRST_ADAPTER),
            _ => Some(0),
        }
    }
    fn reference(&mut self, slot: usize, acquire: bool) -> Result<u64> {
        let old = self.objects[slot].refs;
        let next = if acquire {
            old.checked_add(1).ok_or("DXGI reference overflow")?
        } else {
            old.checked_sub(1).ok_or("DXGI reference underflow")?
        };
        if (old == 0 || next == 0)
            && let Some(parent) = Self::parent(slot)
        {
            self.reference(parent, acquire)?;
        }
        self.objects[slot].refs = next;
        Ok(next as u64)
    }
    fn budget(&self, slot: usize, segment: u32) -> Result<(u64, u64)> {
        let index = (slot - FIRST_ADAPTER) as u32;
        let info =
            unsafe { black_catalog_info(self.raw, index).as_ref() }.ok_or("invalid adapter")?;
        let mut bytes = [0; 2];
        unsafe { black_catalog_memory(self.raw, index, segment, bytes.as_mut_ptr()) };
        let [mut budget, usage] = bytes;
        if info.dedicated == 0 || segment != 0 {
            // Shared allocations compete for system RAM. Available memory
            // excludes pages we already own, but DXGI budgets include them.
            let host = super::memory::host_memory();
            let adaptive = info.dedicated == 0
                && !self.fixed_limit
                && crate::trial::on(crate::trial::RESIDENT);
            budget = shared_budget(budget, self.shared_limit, usage, host, adaptive);
            tell_budget(segment as usize, budget, usage, host, self.shared_limit);
        }
        Ok((budget, usage))
    }
    fn describe(&self, image: &mut Image, slot: usize, out: u64, length: usize) -> Result<u64> {
        if out == 0 {
            return Ok(INVALID_CALL);
        }
        if slot == 1 {
            let extended = length == 152;
            let bytes = descriptor(image, out, if extended { 152 } else { 96 })?;
            if extended {
                put(bytes, 96, 8);
                // SDR virtual display, Rec.709 primaries and D65 white point.
                for (i, f) in [
                    0.64_f32, 0.33, 0.30, 0.60, 0.15, 0.06, 0.3127, 0.329, 0.0, 80.0, 80.0,
                ]
                .into_iter()
                .enumerate()
                {
                    put(bytes, 104 + 4 * i, f.to_bits());
                }
            }
            utf16(&mut bytes[..64], r"\\.\DISPLAY1");
            put(bytes, 72, DESKTOP_MODE.width);
            put(bytes, 76, DESKTOP_MODE.height);
            put(bytes, 80, 1);
            put(bytes, 84, 1);
            bytes[88..96].copy_from_slice(&DISPLAY_MONITOR.to_le_bytes());
        } else {
            let index = (slot - FIRST_ADAPTER) as u32;
            let info = unsafe { black_catalog_info(self.raw, index).as_ref() }
                .ok_or("invalid Vulkan adapter index")?;
            let bytes = descriptor(image, out, length)?;
            let name = info.name.split(|&x| x == 0).next().unwrap_or_default();
            utf16(&mut bytes[..256], &String::from_utf8_lossy(name));
            put(bytes, 256, info.vendor);
            put(bytes, 260, info.device);
            bytes[272..280].copy_from_slice(&info.dedicated.to_le_bytes());
            bytes[288..296].copy_from_slice(&info.shared.min(self.shared_limit).to_le_bytes());
            // DXGI LUIDs identify an adapter locally. Vulkan device IDs need not be unique.
            bytes[296..304].copy_from_slice(&(u64::from(index) + 1).to_le_bytes());
        }
        Ok(0)
    }
}

fn descriptor(image: &mut Image, out: u64, len: usize) -> Result<&mut [u8]> {
    let p = image.writable(out, len)?;
    let bytes = &mut image.mem[p..p + len];
    bytes.fill(0);
    Ok(bytes)
}

fn put(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn utf16(bytes: &mut [u8], name: &str) {
    let mut pairs = bytes.as_chunks_mut::<2>().0.iter_mut();
    for ch in name.chars() {
        if pairs.len() <= ch.len_utf16() {
            break;
        }
        for unit in ch.encode_utf16(&mut [0; 2]) {
            pairs.next().unwrap().copy_from_slice(&unit.to_le_bytes());
        }
    }
}

pub(super) fn guid(image: &Image, ptr: u64) -> Result<u128> {
    let p = image.offset(ptr, 16)?;
    Ok(u128::from_le_bytes(
        image.mem[p..p + 16].try_into().unwrap(),
    ))
}

fn modes(
    image: &mut Image,
    format: u32,
    flags: u32,
    n: u64,
    out: u64,
    extended: bool,
) -> Result<u64> {
    if n == 0 || flags & !(if extended { 15 } else { 3 }) != 0 {
        return Ok(INVALID_CALL);
    }
    let p = image.writable(n, 4)?;
    let capacity = u32::from_le_bytes(image.mem[p..p + 4].try_into().unwrap());
    let supported = matches!(format, 28 | 29 | 87 | 91);
    let count = if supported { DISPLAY_MODES.len() } else { 0 };
    put(&mut image.mem[p..p + 4], 0, count as u32);
    if out == 0 || !supported {
        return Ok(0);
    }
    if (capacity as usize) < count {
        return Ok(MORE_DATA);
    }
    let size = if extended { 32 } else { 28 };
    for (i, &mode) in DISPLAY_MODES.iter().enumerate() {
        write_mode(image, out + i as u64 * size, mode, format, extended)?;
    }
    Ok(0)
}

fn write_mode(
    image: &mut Image,
    out: u64,
    mode: DesktopMode,
    format: u32,
    extended: bool,
) -> Result<u64> {
    let bytes = descriptor(image, out, if extended { 32 } else { 28 })?;
    put(bytes, 0, mode.width);
    put(bytes, 4, mode.height);
    put(bytes, 8, mode.hz);
    put(bytes, 12, 1);
    put(bytes, 16, format);
    put(bytes, 20, 1);
    Ok(0)
}

impl System {
    pub(super) fn dxgi_device_adapter(
        &mut self,
        image: &mut Image,
        index: u32,
        iid: Option<u64>,
        out: u64,
    ) -> Result<u64> {
        if out == 0 || iid == Some(0) {
            return Ok(INVALID_ARG);
        }
        if let Some(ptr) = iid
            && !Adapter.supports(guid(image, ptr)?)
        {
            image.put64(out, 0)?;
            return Ok(NO_INTERFACE);
        }
        if index >= self.dxgi.count {
            image.put64(out, 0)?;
            return Ok(NOT_FOUND);
        }
        self.dxgi_object(image, FIRST_ADAPTER + index as usize, out)
    }

    pub(super) fn dxgi_output(&mut self, image: &mut Image, out: u64) -> Result<u64> {
        self.dxgi_object(image, 1, out)
    }

    fn dxgi_object(&mut self, image: &mut Image, slot: usize, out: u64) -> Result<u64> {
        let kind = Catalog::kind(slot);
        let mut table = self.dxgi.tables[kind as usize];
        if table == 0 {
            let common = [
                (0, "QueryInterface", Status),
                (1, "AddRef", Value),
                (2, "Release", Value),
                (3, "SetPrivateData", Status),
                (4, "SetPrivateDataInterface", Status),
                (5, "GetPrivateData", Status),
                (6, "GetParent", Status),
            ];
            let (slots, methods) = kind.methods();
            table = self.alloc(image, slots * 8)?;
            self.fill_methods(image, "dxgi.dll", table, common.iter().chain(methods))?;
            self.dxgi.tables[kind as usize] = table;
        }
        if self.dxgi.objects[slot].address == 0 {
            let ptr = self.alloc(image, 8)?;
            image.put64(ptr, table)?;
            self.dxgi.objects[slot].address = ptr;
        }
        image.put64(out, self.dxgi.objects[slot].address)?;
        self.dxgi.reference(slot, true)?;
        Ok(0)
    }

    /// Whether no device takes part in this call. Programs ask factories, adapters and
    /// outputs in every frame, from several threads, and must not wait for one or stop
    /// it. Private data can hold an object of the device.
    fn deviceless(&self, method: &str, this: u64) -> bool {
        let Some(slot) = self.dxgi.lookup(this) else {
            return method.starts_with("CreateDXGIFactory");
        };
        match (Catalog::kind(slot), method) {
            (_, "GetPrivateData" | "SetPrivateData" | "SetPrivateDataInterface")
            | (Factory, "CreateSwapChain" | "CreateSwapChainForHwnd") => false,
            (Swap, "AddRef" | "GetParent" | "GetContainingOutput" | "GetFrameStatistics") => true,
            // The last one ends the chain.
            (Swap, "Release") => self.dxgi.objects[slot].refs > 1,
            (Swap, "GetFullscreenState") => self.gpu12.covers12().is_some(),
            (Swap, _) => false,
            // The last one can take its parents with it, and what they all hold.
            (_, "Release") => {
                let mut known = self.dxgi.objects.iter().map(|o| o.address);
                self.dxgi.objects[slot].refs > 1 || !self.dxgi.private.hold_others(&mut known)
            }
            _ => true,
        }
    }

    /// The factory, the output, a swap chain and an adapter with one reference each,
    /// besides those that they have of each other.
    #[cfg(test)]
    pub(super) fn dxgi_objects(&mut self, image: &mut Image) -> Result<[u64; 4]> {
        self.dxgi.objects.resize_with(4, Object::default);
        let out = image.stack - 64;
        let mut all = [0; 4];
        for (slot, object) in all.iter_mut().enumerate() {
            self.dxgi_object(image, slot, out)?;
            *object = image.read64(out)?;
        }
        Ok(all)
    }

    pub(super) fn dxgi_call(&mut self, method: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        if !self.deviceless(method, cpu.gpr[1]) {
            self.reclaim11()?;
            self.reclaim12()?;
            self.refused12(cpu, image)?;
            let twelve = self.swap_device12(method, cpu);
            self.join_graphics(twelve)?;
            if twelve && self.gpu12.stops(method, cpu, image) {
                self.run_queue12(image)?;
            }
            if !twelve {
                self.gpu.flush_draws()?;
            }
        }
        let [this, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if matches!(method, "DXGIGetDebugInterface" | "DXGIGetDebugInterface1") {
            let (iid, out) = if method == "DXGIGetDebugInterface1" {
                if this as u32 != 0 {
                    return Ok(INVALID_ARG);
                }
                (b, c)
            } else {
                (this, b)
            };
            if iid == 0 || out == 0 {
                return Ok(INVALID_ARG);
            }
            image.put64(out, 0)?;
            return Ok(0x887a002d);
        }
        if matches!(
            method,
            "CreateDXGIFactory" | "CreateDXGIFactory1" | "CreateDXGIFactory2"
        ) {
            let (flags, iid, out) = if method == "CreateDXGIFactory2" {
                (this as u32, b, c)
            } else {
                (0, this, b)
            };
            if out == 0 || iid == 0 {
                return Ok(INVALID_ARG);
            }
            image.put64(out, 0)?;
            if flags != 0 {
                return Ok(UNSUPPORTED);
            }
            if !Factory.supports(guid(image, iid)?) {
                return Ok(NO_INTERFACE);
            }
            self.dxgi.load()?;
            return self.dxgi_object(image, 0, out);
        }
        let slot = self.dxgi.lookup(this).ok_or("unknown DXGI object")?;
        let kind = Catalog::kind(slot);
        match (kind, method) {
            (_, "GetPrivateData" | "SetPrivateData" | "SetPrivateDataInterface") => {
                self.graphics_data(method, cpu, image)
            }
            (_, "QueryInterface" | "GetParent") => {
                if b == 0 || c == 0 {
                    return Ok(POINTER);
                }
                image.put64(c, 0)?;
                let Some(target) = (if method == "GetParent" {
                    Catalog::parent(slot)
                } else {
                    Some(slot)
                }) else {
                    return Ok(NO_INTERFACE);
                };
                let requested = guid(image, b)?;
                if !(Catalog::kind(target).supports(requested)
                    || target == 2
                        && (self.gpu12.swap_supports12(requested)
                            || self.swap_supports11(requested)))
                {
                    if self.graphics_log != 0 {
                        eprintln!(
                            "compat DXGI missing object={target} iid={:032x}",
                            guid(image, b)?
                        );
                    }
                    return Ok(NO_INTERFACE);
                }
                self.dxgi_object(image, target, c)
            }
            (_, "AddRef" | "Release") => {
                let refs = self.dxgi.reference(slot, method == "AddRef")?;
                let mut next = Some(slot);
                while let Some(index) = next {
                    if self.dxgi.objects[index].refs != 0 {
                        break;
                    }
                    self.clear_graphics_data(image, self.dxgi.objects[index].address)?;
                    self.dxgi
                        .subscriptions
                        .retain(|_, (slot, _)| *slot != index);
                    self.dxgi.reservations.retain(|(slot, _), _| *slot != index);
                    if index == 0 {
                        self.dxgi.association = 0;
                    }
                    next = Catalog::parent(index);
                }
                if refs == 0 && kind == Swap && self.gpu12.presenting12() {
                    self.release_swap12(image)?;
                }
                Ok(refs)
            }
            (Factory, "EnumAdapters" | "EnumAdapters1") | (Adapter, "EnumOutputs") => {
                if c == 0 {
                    return Ok(INVALID_CALL);
                }
                let index = b as u32;
                let target = if kind == Factory && index < self.dxgi.count {
                    index as usize + FIRST_ADAPTER
                } else if kind == Adapter && slot == FIRST_ADAPTER && index == 0 {
                    1
                } else {
                    image.put64(c, 0)?;
                    return Ok(NOT_FOUND);
                };
                self.dxgi_object(image, target, c)
            }
            (Factory, "CreateSwapChainForHwnd" | "CreateSwapChain") if self.gpu12.queue12(b) => {
                let modern = method == "CreateSwapChainForHwnd";
                if std::env::var_os("BLACK_LOG").is_some() {
                    if modern && d != 0 {
                        eprintln!(
                            "compat DXGI {method} {:x?}",
                            super::d3d12::words::<12>(image, d)?
                        )
                    } else if !modern && c != 0 {
                        eprintln!(
                            "compat DXGI {method} {:x?}",
                            super::d3d12::words::<11>(image, c)?
                        )
                    }
                }
                let out = if modern {
                    image.read64(cpu.gpr[4] + 56)?
                } else {
                    d
                };
                if out == 0 {
                    return Ok(INVALID_CALL);
                }
                image.put64(out, 0)?;
                if self.dxgi.objects[2].refs != 0 || !self.swap_create12(image, cpu, modern)? {
                    return Ok(UNSUPPORTED);
                }
                self.dxgi_object(image, 2, out)
            }
            (Swap, "GetContainingOutput") => {
                if b == 0 {
                    return Ok(INVALID_CALL);
                }
                self.dxgi_output(image, b)
            }
            (Swap, "GetFrameStatistics") | (Output, "GetFrameStatistics") => {
                if b == 0 {
                    return Ok(INVALID_CALL);
                }
                Ok(0x887a000b) // DXGI_ERROR_FRAME_STATISTICS_DISJOINT
            }
            (Swap, "GetFullscreenState") if self.gpu12.covers12().is_some() => {
                let full = self.gpu12.covers12() == Some(true);
                if b != 0 {
                    put(descriptor(image, b, 4)?, 0, u32::from(full));
                }
                if c != 0 {
                    if full {
                        return self.dxgi_output(image, c);
                    }
                    image.put64(c, 0)?;
                }
                Ok(0)
            }
            (Swap, _) if self.gpu12.presenting12() => self.swap_call12(method, cpu, image),
            (Factory, "CreateSwapChainForHwnd" | "CreateSwapChain") => {
                let modern = method == "CreateSwapChainForHwnd";
                let out = if modern {
                    image.read64(cpu.gpr[4] + 56)?
                } else {
                    d
                };
                if c == 0 || out == 0 || (modern && d == 0) {
                    return Ok(INVALID_CALL);
                }
                image.put64(out, 0)?;
                if self.gpu12.presenting12()
                    || self.dxgi.objects[2].refs != 0
                    || !self.swap_create(image, cpu, modern)?
                {
                    return Ok(UNSUPPORTED);
                }
                self.dxgi_object(image, 2, out)
            }
            (Swap, "GetDevice") if b != 0 && c != 0 => self.swap_owner11(image, guid(image, b)?, c),
            (Swap, "GetBuffer") => {
                if b as u32 != 0 || c == 0 || d == 0 {
                    return Ok(INVALID_CALL);
                }
                image.put64(d, 0)?;
                let iid = guid(image, c)?;
                if !d3d11::target_interface(iid) {
                    if std::env::var_os("BLACK_LOG").is_some() {
                        eprintln!("compat DXGI GetBuffer unsupported iid={iid:032x}");
                    }
                    return Ok(NO_INTERFACE);
                }
                self.swap_buffer(image, d)
            }
            (Swap, "Present" | "Present1") => {
                if !present::valid(b as u32, c as u32, self.gpu.chain_flags()) {
                    return Ok(INVALID_CALL);
                }
                if method == "Present1"
                    && (d == 0
                        || image.read64(d)? as u32 != 0
                        || image.read64(d + 16)? != 0
                        || image.read64(d + 24)? != 0)
                {
                    return Ok(INVALID_CALL);
                }
                if c as u32 == 1 {
                    Ok(0)
                } else {
                    self.swap_present(b as u32, c as u32)
                }
            }
            (Swap, "ResizeBuffers" | "ResizeBuffers1") => self.swap_resize11(cpu, image),
            (
                Swap,
                "GetDesc"
                | "GetDesc1"
                | "GetFullscreenDesc"
                | "SetMaximumFrameLatency"
                | "GetMaximumFrameLatency"
                | "GetFrameLatencyWaitableObject"
                | "GetHwnd"
                | "GetFullscreenState"
                | "GetLastPresentCount"
                | "GetSourceSize",
            ) => self.swap_info11(image, method, b, c),
            (
                Factory,
                "CreateSoftwareAdapter"
                | "CreateSwapChainForCoreWindow"
                | "CreateSwapChainForComposition"
                | "GetSharedResourceAdapterLuid",
            )
            | (Output, "DuplicateOutput" | "DuplicateOutput1") => {
                let out = match method {
                    "CreateSwapChainForCoreWindow" | "DuplicateOutput1" => {
                        image.read64(cpu.gpr[4] + 48)?
                    }
                    "CreateSwapChainForComposition" => image.read64(cpu.gpr[4] + 40)?,
                    _ => c,
                };
                if out == 0 {
                    return Ok(INVALID_CALL);
                }
                image.put64(out, 0)?;
                Ok(UNSUPPORTED)
            }
            (
                Factory,
                "RegisterAdaptersChangedEvent"
                | "RegisterStereoStatusWindow"
                | "RegisterStereoStatusEvent"
                | "RegisterOcclusionStatusWindow"
                | "RegisterOcclusionStatusEvent",
            )
            | (
                Adapter,
                "RegisterVideoMemoryBudgetChangeNotificationEvent"
                | "RegisterHardwareContentProtectionTeardownStatusEvent",
            ) => {
                let window = method.ends_with("Window");
                let out = if window { d } else { c };
                if out == 0
                    || (window && !self.windows.is_window(b))
                    || (!window && !self.sync.is_event(b))
                {
                    return Ok(INVALID_ARG);
                }
                let group = match method {
                    "RegisterAdaptersChangedEvent" => "UnregisterAdaptersChangedEvent",
                    "RegisterStereoStatusWindow" | "RegisterStereoStatusEvent" => {
                        "UnregisterStereoStatus"
                    }
                    "RegisterOcclusionStatusWindow" | "RegisterOcclusionStatusEvent" => {
                        "UnregisterOcclusionStatus"
                    }
                    "RegisterVideoMemoryBudgetChangeNotificationEvent" => {
                        "UnregisterVideoMemoryBudgetChangeNotification"
                    }
                    _ => "UnregisterHardwareContentProtectionTeardownStatus",
                };
                let Some(cookie) = self.dxgi.next_cookie.checked_add(1) else {
                    return Ok(0x8007000e);
                };
                put(descriptor(image, out, 4)?, 0, cookie);
                self.dxgi.next_cookie = cookie;
                self.dxgi.subscriptions.insert(cookie, (slot, group));
                Ok(0)
            }
            (
                Factory,
                "UnregisterAdaptersChangedEvent"
                | "UnregisterStereoStatus"
                | "UnregisterOcclusionStatus",
            )
            | (
                Adapter,
                "UnregisterVideoMemoryBudgetChangeNotification"
                | "UnregisterHardwareContentProtectionTeardownStatus",
            ) => {
                let cookie = b as u32;
                if self.dxgi.subscriptions.get(&cookie) != Some(&(slot, method)) {
                    return Ok(INVALID_ARG);
                }
                self.dxgi.subscriptions.remove(&cookie);
                Ok(0)
            }
            (Factory, "MakeWindowAssociation") => {
                if c as u32 & !7 != 0 || (b != 0 && !self.windows.is_window(b)) {
                    return Ok(INVALID_CALL);
                }
                self.dxgi.association = b;
                Ok(0)
            }
            (Factory, "GetWindowAssociation") => {
                if b == 0 {
                    return Ok(INVALID_ARG);
                }
                image.put64(b, self.dxgi.association)?;
                Ok(0)
            }
            (Factory, "IsCurrent") => Ok(1),
            (Factory, "GetCreationFlags" | "IsWindowedStereoEnabled") => Ok(0),
            (Factory, "CheckFeatureSupport") => {
                let (feature, size) = (b as u32, d as u32);
                let answer = u32::from(present::local());
                let hr = if feature == 0 && size == 4 && c != 0 {
                    let p = image.writable(c, 4)?;
                    image.mem[p..p + 4].copy_from_slice(&answer.to_le_bytes());
                    0
                } else {
                    INVALID_ARG
                };
                let queries = &mut self.dxgi.feature_queries;
                if queries.len() < 256 && queries.insert((feature, size)) {
                    let values = if hr == 0 { &[answer][..] } else { &[] };
                    eprintln!(
                        "compat DXGI feature={feature} size={size} hr={hr:#x} answer={values:x?}"
                    );
                }
                Ok(hr)
            }
            (Factory, "EnumWarpAdapter") => {
                if c != 0 {
                    image.put64(c, 0)?;
                }
                Ok(NOT_FOUND)
            }
            (Factory, "EnumAdapterByGpuPreference" | "EnumAdapterByLuid") => {
                let (idx, iid, out) = if method == "EnumAdapterByLuid" {
                    (b.wrapping_sub(1), c, d)
                } else {
                    if c as u32 > 2 {
                        return Ok(INVALID_ARG);
                    }
                    (b as u32 as u64, d, image.read64(cpu.gpr[4] + 40)?)
                };
                if out == 0 || iid == 0 {
                    return Ok(INVALID_ARG);
                }
                image.put64(out, 0)?;
                if idx >= self.dxgi.count as u64 {
                    return Ok(NOT_FOUND);
                }
                if !Adapter.supports(guid(image, iid)?) {
                    return Ok(NO_INTERFACE);
                }
                self.dxgi_object(image, FIRST_ADAPTER + idx as usize, out)
            }
            (Adapter | Output, "GetDesc") | (Adapter, "GetDesc1" | "GetDesc2" | "GetDesc3") => {
                self.dxgi.describe(
                    image,
                    slot,
                    b,
                    match method {
                        "GetDesc" => 304,
                        "GetDesc1" => 312,
                        _ => 320,
                    },
                )
            }
            (Adapter, "QueryVideoMemoryInfo" | "SetVideoMemoryReservation") => {
                if b as u32 != 0 || c as u32 > 1 {
                    return Ok(INVALID_ARG);
                }
                let group = c as u32;
                let (budget, usage) = self.dxgi.budget(slot, group)?;
                if method == "SetVideoMemoryReservation" {
                    if d > budget {
                        return Ok(INVALID_ARG);
                    }
                    self.dxgi.reservations.insert((slot, group), d);
                    self.glance.forget(glance::Ask::Budget);
                    return Ok(0);
                }
                if d == 0 {
                    return Ok(INVALID_ARG);
                }
                let current = self
                    .dxgi
                    .reservations
                    .get(&(slot, group))
                    .copied()
                    .unwrap_or_default();
                let data = descriptor(image, d, 32)?;
                data[..8].copy_from_slice(&budget.to_le_bytes());
                data[8..16].copy_from_slice(&usage.to_le_bytes());
                data[16..24].copy_from_slice(&budget.to_le_bytes());
                data[24..32].copy_from_slice(&current.to_le_bytes());
                Ok(0)
            }
            (Output, "FindClosestMatchingMode" | "FindClosestMatchingMode1") => {
                let extended = method.ends_with('1');
                if b == 0 || c == 0 {
                    return Ok(INVALID_CALL);
                }
                let [w, h, _, _, fmt, _, _] = d3d12::words::<7>(image, b)?;
                if (w == 0) != (h == 0) || (fmt == 0 && d == 0) {
                    return Ok(INVALID_CALL);
                }
                if extended && d3d12::words::<1>(image, b + 28)?[0] != 0 {
                    return Ok(NOT_FOUND);
                }
                let format = match fmt {
                    0 => 28,
                    28 | 29 | 87 | 91 => fmt,
                    _ => return Ok(NOT_FOUND),
                };
                let mode = DesktopMode::closest(&DISPLAY_MODES, w, h).unwrap_or(*DESKTOP_MODE);
                write_mode(image, c, mode, format, extended)
            }
            (Output, "ReleaseOwnership") => Ok(0),
            (
                Output,
                "WaitForVBlank"
                | "TakeOwnership"
                | "GetGammaControlCapabilities"
                | "SetGammaControl"
                | "GetGammaControl"
                | "SetDisplaySurface"
                | "GetDisplaySurfaceData"
                | "GetDisplaySurfaceData1",
            ) => Ok(UNSUPPORTED),
            (Output, "GetDesc1") => self.dxgi.describe(image, slot, b, 152),
            (Output, "SupportsOverlays") => Ok(0),
            (
                Output,
                "CheckOverlaySupport"
                | "CheckOverlayColorSpaceSupport"
                | "CheckHardwareCompositionSupport",
            ) => {
                let ptr = match method {
                    "CheckOverlaySupport" => d,
                    "CheckOverlayColorSpaceSupport" => image.read64(cpu.gpr[4] + 40)?,
                    _ => b,
                };
                if ptr == 0 {
                    return Ok(INVALID_ARG);
                }
                descriptor(image, ptr, 4)?;
                Ok(0)
            }
            (Output, "GetDisplayModeList" | "GetDisplayModeList1") => {
                if self.graphics_log != 0 {
                    eprintln!("compat DXGI modes format={} flags={}", b as u32, c as u32);
                }
                modes(
                    image,
                    b as u32,
                    c as u32,
                    d,
                    image.read64(cpu.gpr[4] + 40)?,
                    method == "GetDisplayModeList1",
                )
            }
            (Adapter, "CheckInterfaceSupport") => {
                if b == 0 || guid(image, b)? != DXGI_DEVICE {
                    return Ok(UNSUPPORTED);
                }
                if c != 0 {
                    let index = (slot - FIRST_ADAPTER) as u32;
                    let info = unsafe { black_catalog_info(self.dxgi.raw, index).as_ref() }
                        .ok_or("invalid Vulkan adapter index")?;
                    // Same two low words as the registry's DriverVersion.
                    image.put64(c, u64::from(info.driver))?;
                }
                Ok(0)
            }
            (Swap, _) | (_, "Unsupported") => Ok(UNSUPPORTED),
            _ => Err(format!("unsupported DXGI call {method}")),
        }
    }
}

#[test]
fn shared_budget_leaves_room_for_the_system() {
    const G: u64 = 1 << 30;
    assert_eq!(shared_memory((16 * G, 0)), 8 * G);
    assert_eq!(shared_memory((16 * G, 15 * G)), 8 * G);
    assert_eq!(shared_memory((16 * G, 8 * G)), 5 * G);
    assert_eq!(live_budget((16 * G, 3 * G), 2 * G), 4 * G);
    // Short of memory: no more than an eighth over what it already uses, and
    // never less, or it would wait for the GPU in each submission.
    assert_eq!(live_budget((16 * G, G / 2), 2 * G), 2 * G + G / 4);
    assert_eq!(live_budget((16 * G, G), 2 * G), 2 * G + G / 4);
    assert_eq!(live_budget((16 * G, 0), 0), 0);
}

#[test]
fn an_integrated_adapter_can_outgrow_its_initial_estimate() {
    const G: u64 = 1 << 30;
    let low = (12 * G, G / 4);
    assert_eq!(
        shared_budget(12 * G, 3 * G, 4 * G, low, true),
        4 * G + G / 2
    );
    assert_eq!(shared_budget(12 * G, 3 * G, 4 * G, low, false), 3 * G);
    assert_eq!(shared_budget(2 * G, 3 * G, 4 * G, low, true), 2 * G);
    assert_eq!(
        shared_budget(12 * G, 3 * G, G, (12 * G, 8 * G), true),
        3 * G
    );
    assert_eq!(shared_budget(12 * G, 3 * G, 4 * G, (0, 0), true), 3 * G);
}

#[test]
fn a_failed_method_answers_what_its_signature_can_tell() -> Result<()> {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    sys.dxgi_objects(&mut image)?;
    let (cpu, stack) = (Cpu::default(), image.stack - 2048);
    let mut answer = |method: &str| {
        let name = format!("dxgi.dll!{method}");
        sys.excuse(
            &name,
            "Vulkan present returned -4".into(),
            &cpu,
            &mut image,
            stack,
        )
    };
    for method in [
        "Present",
        "GetBuffer",
        "ResizeBuffers",
        "GetDesc",
        "GetParent",
    ] {
        assert_eq!(answer(method), Ok(DEVICE_REMOVED), "{method}");
    }
    for method in [
        "Release",
        "IsCurrent",
        "GetCurrentBackBufferIndex",
        "ReleaseOwnership",
    ] {
        assert_eq!(answer(method), Ok(0), "{method}");
    }
    Ok(())
}
