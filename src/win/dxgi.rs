pub(super) mod jobs;
pub(super) mod present;
mod private;
use super::*;
use std::ffi::c_void;

pub(super) const INVALID_ARG: u64 = 0x80070057;
const NO_INTERFACE: u64 = 0x80004002;
const POINTER: u64 = 0x80004003;
pub(super) const INVALID_CALL: u64 = 0x887a0001;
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
    fn methods(self) -> (u64, &'static [(u64, &'static str)]) {
        match self {
            Factory => (
                32,
                &[
                    (7, "EnumAdapters"),
                    (8, "MakeWindowAssociation"),
                    (9, "GetWindowAssociation"),
                    (10, "CreateSwapChain"),
                    (11, "CreateSoftwareAdapter"),
                    (12, "EnumAdapters1"),
                    (13, "IsCurrent"),
                    (14, "IsWindowedStereoEnabled"),
                    (15, "CreateSwapChainForHwnd"),
                    (16, "CreateSwapChainForCoreWindow"),
                    (17, "GetSharedResourceAdapterLuid"),
                    (18, "RegisterStereoStatusWindow"),
                    (19, "RegisterStereoStatusEvent"),
                    (20, "UnregisterStereoStatus"),
                    (21, "RegisterOcclusionStatusWindow"),
                    (22, "RegisterOcclusionStatusEvent"),
                    (23, "UnregisterOcclusionStatus"),
                    (24, "CreateSwapChainForComposition"),
                    (25, "GetCreationFlags"),
                    (26, "EnumAdapterByLuid"),
                    (27, "EnumWarpAdapter"),
                    (28, "CheckFeatureSupport"),
                    (29, "EnumAdapterByGpuPreference"),
                    (30, "RegisterAdaptersChangedEvent"),
                    (31, "UnregisterAdaptersChangedEvent"),
                ],
            ),
            Adapter => (
                19,
                &[
                    (7, "EnumOutputs"),
                    (8, "GetDesc"),
                    (9, "CheckInterfaceSupport"),
                    (10, "GetDesc1"),
                    (11, "GetDesc2"),
                    (12, "RegisterHardwareContentProtectionTeardownStatusEvent"),
                    (13, "UnregisterHardwareContentProtectionTeardownStatus"),
                    (14, "QueryVideoMemoryInfo"),
                    (15, "SetVideoMemoryReservation"),
                    (16, "RegisterVideoMemoryBudgetChangeNotificationEvent"),
                    (17, "UnregisterVideoMemoryBudgetChangeNotification"),
                    (18, "GetDesc3"),
                ],
            ),
            Swap => (
                41,
                &[
                    (7, "GetDevice"),
                    (8, "Present"),
                    (9, "GetBuffer"),
                    (10, "SetFullscreenState"),
                    (11, "GetFullscreenState"),
                    (12, "GetDesc"),
                    (13, "ResizeBuffers"),
                    (14, "ResizeTarget"),
                    (15, "GetContainingOutput"),
                    (16, "GetFrameStatistics"),
                    (17, "GetLastPresentCount"),
                    (18, "GetDesc1"),
                    (19, "GetFullscreenDesc"),
                    (20, "GetHwnd"),
                    (21, "GetCoreWindow"),
                    (22, "Present1"),
                    (23, "IsTemporaryMonoSupported"),
                    (24, "GetRestrictToOutput"),
                    (25, "SetBackgroundColor"),
                    (26, "GetBackgroundColor"),
                    (27, "SetRotation"),
                    (28, "GetRotation"),
                    (29, "SetSourceSize"),
                    (30, "GetSourceSize"),
                    (31, "SetMaximumFrameLatency"),
                    (32, "GetMaximumFrameLatency"),
                    (33, "GetFrameLatencyWaitableObject"),
                    (34, "SetMatrixTransform"),
                    (35, "GetMatrixTransform"),
                    (36, "GetCurrentBackBufferIndex"),
                    (37, "CheckColorSpaceSupport"),
                    (38, "SetColorSpace1"),
                    (39, "ResizeBuffers1"),
                    (40, "SetHDRMetaData"),
                ],
            ),
            Output => (
                29,
                &[
                    (7, "GetDesc"),
                    (8, "GetDisplayModeList"),
                    (9, "FindClosestMatchingMode"),
                    (10, "WaitForVBlank"),
                    (11, "TakeOwnership"),
                    (12, "ReleaseOwnership"),
                    (13, "GetGammaControlCapabilities"),
                    (14, "SetGammaControl"),
                    (15, "GetGammaControl"),
                    (16, "SetDisplaySurface"),
                    (17, "GetDisplaySurfaceData"),
                    (18, "GetFrameStatistics"),
                    (19, "GetDisplayModeList1"),
                    (20, "FindClosestMatchingMode1"),
                    (21, "GetDisplaySurfaceData1"),
                    (22, "DuplicateOutput"),
                    (23, "SupportsOverlays"),
                    (24, "CheckOverlaySupport"),
                    (25, "CheckOverlayColorSpaceSupport"),
                    (26, "DuplicateOutput1"),
                    (27, "GetDesc1"),
                    (28, "CheckHardwareCompositionSupport"),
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

/// Calls on factories and adapters that no device takes part in. Programs make
/// them every frame, and they should not wait for one.
fn deviceless(method: &str) -> bool {
    matches!(
        method,
        "IsCurrent" | "QueryVideoMemoryInfo" | "SetVideoMemoryReservation"
    )
}

#[derive(Default)]
pub(super) struct Catalog {
    pub(super) parallel: bool,
    // The running thread keeps the world lock, so it must not wait for others.
    pub(super) held: bool,
    pub(super) gate: std::sync::Arc<crate::vm::gate::Gate>,
    pub(super) devices: [jobs::Lane; 2],
    pub(super) drafts: d3d12::Drafts,
    raw: *mut c_void,
    count: u32,
    shared_limit: u64,
    tables: [u64; 4],
    association: u64,
    next_cookie: u32,
    subscriptions: BTreeMap<u32, (usize, &'static str)>,
    reservations: BTreeMap<(usize, u32), u64>,
    private: BTreeMap<u64, BTreeMap<u128, private::Value>>,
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

/// The budget falls below the usage when the system runs short of memory,
/// which tells the program to release some.
fn live_budget((total, available): (u64, u64), usage: u64) -> u64 {
    let headroom = total / 16;
    if available < headroom {
        usage.saturating_sub(headroom - available)
    } else {
        usage.saturating_add(available - headroom)
    }
}

impl Catalog {
    fn load(&mut self) -> Result<()> {
        if self.raw.is_null() {
            let rc = unsafe { black_catalog_open(&mut self.raw, &mut self.count) };
            if rc != 0 {
                return Err(format!("Vulkan adapter enumeration returned {rc}"));
            }
            // Vulkan can expose several heaps backed by the same physical RAM.
            self.shared_limit = shared_memory(super::memory::host_memory());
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
            budget = budget.min(self.shared_limit);
            // Shared allocations compete for system RAM. Available memory
            // excludes pages we already own, but DXGI budgets include them.
            let host = super::memory::host_memory();
            if host.1 != 0 {
                budget = budget.min(live_budget(host, usage));
            }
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
    put(&mut image.mem[p..p + 4], 0, u32::from(supported));
    if out == 0 || !supported {
        return Ok(0);
    }
    if capacity == 0 {
        return Ok(MORE_DATA);
    }
    write_mode(image, out, format, extended)
}

fn write_mode(image: &mut Image, out: u64, format: u32, extended: bool) -> Result<u64> {
    let bytes = descriptor(image, out, if extended { 32 } else { 28 })?;
    put(bytes, 0, DESKTOP_MODE.width);
    put(bytes, 4, DESKTOP_MODE.height);
    put(bytes, 8, DESKTOP_MODE.hz);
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

    fn dxgi_object(&mut self, image: &mut Image, slot: usize, out: u64) -> Result<u64> {
        let kind = Catalog::kind(slot);
        let mut table = self.dxgi.tables[kind as usize];
        if table == 0 {
            let common = [
                (0, "QueryInterface"),
                (1, "AddRef"),
                (2, "Release"),
                (3, "SetPrivateData"),
                (4, "SetPrivateDataInterface"),
                (5, "GetPrivateData"),
                (6, "GetParent"),
            ];
            let (slots, methods) = kind.methods();
            table = self.alloc(image, slots * 8)?;
            let module = self.module("dxgi.dll").ok_or("DXGI module missing")?;
            for &(index, method) in common.iter().chain(methods) {
                let address = self.resolve(image, module, method.to_owned())?;
                image.put64(table + index * 8, address)?;
            }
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

    pub(super) fn dxgi_call(&mut self, method: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        if !deviceless(method) {
            self.reclaim11()?;
            self.reclaim12()?;
            let twelve = self.swap_device12(method, cpu);
            self.join_graphics(twelve)?;
            if twelve && self.gpu12.stops(method, cpu) {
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
                self.dxgi_object(image, 1, b)
            }
            (Swap, "GetFrameStatistics") | (Output, "GetFrameStatistics") => {
                if b == 0 {
                    return Ok(INVALID_CALL);
                }
                Ok(0x887a000b) // DXGI_ERROR_FRAME_STATISTICS_DISJOINT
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
                if b as u32 != 0 || d as u32 != 4 || c == 0 {
                    return Ok(INVALID_ARG);
                }
                let p = image.writable(c, 4)?;
                image.mem[p..p + 4].copy_from_slice(&u32::from(present::local()).to_le_bytes());
                Ok(0)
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
                write_mode(image, c, format, extended)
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
            (Adapter, "CheckInterfaceSupport") | (Swap, _) | (_, "Unsupported") => Ok(UNSUPPORTED),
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
    assert_eq!(live_budget((16 * G, G / 2), 2 * G), 2 * G - G / 2);
    assert_eq!(live_budget((16 * G, 0), G / 2), 0);
}
