mod arrive;
mod asks;
mod batch;
use batch::{CallError, CallResult};
pub(crate) const VERTEX_SLOTS: usize = d3d11::STREAMS;

/// How many of these vertex views to keep, or none for an invalid range. Direct3D 12 has 32 slots and
/// a pipeline here reads the first 16, so a program that sets them all only loses views nobody uses.
pub(crate) fn kept_views(first: usize, count: usize) -> Option<usize> {
    (first <= 32 && count <= 32 - first).then(|| count.min(VERTEX_SLOTS.saturating_sub(first)))
}
mod batch_args;
pub(crate) use batch::{Packet, Writer, slow};
mod recorder;
pub(crate) use batch_args::{Outputs, TextureCopy};
pub(crate) use recorder::Recorder;
mod bundle;
mod commands;
mod convert;
mod defer;
mod device;
pub(crate) mod directory;
mod driver;
mod features;
mod fence;
mod fetch;
mod flight;
pub(super) use flight::Refusal;
pub(crate) use flight::{Flight, Operation as DeviceOp};
pub(crate) use indirect::Call as IndirectCall;
pub(crate) use query::Call as QueryCall;
mod guest;
pub(super) use guest::Guest;
mod held;
mod indirect;
mod jobs;
use jobs::Submit;
pub(crate) mod layout;
mod lost;
mod memory;
mod pipeline;
pub(super) use pipeline::any_format;
#[cfg(feature = "lab")]
pub(super) use pipeline::lab;
mod query;
mod queue;
mod regions;
mod roots;
pub(super) use roots::Drafts;
mod stats;
mod stock;
mod surfaces;
mod swap;
pub(super) mod upscale;
use super::*;
use crate::recorder::delivery::{self, Mark, Work};
use imports::{Returns::*, Row};
use std::ffi::c_void;

unsafe extern "C" {
    fn black_gpu_destroy(gpu: *mut c_void);
    fn black_gpu_release_upload12(gpu: *mut c_void, id: u32);
    #[cfg(feature = "lab")]
    fn black_gpu_buffer_release(gpu: *mut c_void, id: u32);
    fn black_gpu_clear(gpu: *mut c_void, rgba: *const f32) -> i32;
    fn black_gpu_global_uav12(gpu: *mut c_void) -> i32;
    fn black_resident_barrier12(gpu: *mut c_void, writes: i32, reads: i32) -> i32;
    fn black_gpu_submit12(gpu: *mut c_void, target: i32) -> i32;
    fn black_gpu_recording12(gpu: *const c_void, turn: *mut u64) -> i32;
    fn black_gpu_tick_hz11(gpu: *mut c_void) -> u64;
    fn black_gpu_now12(gpu: *mut c_void, ticks: *mut u64) -> i32;
    fn black_gpu_device_status(gpu: *mut c_void) -> i32;
    fn black_gpu_complete(gpu: *mut c_void, wait: i32) -> i32;
}

const PRESENT: u32 = 0;
const RENDER_TARGET: u32 = 4;
const COPY_DEST: u32 = 0x400;
const RESOLVE_DEST: u32 = 0x1000;
const RESOLVE_SOURCE: u32 = 0x2000;
const COPY_SOURCE: u32 = 0x800;
const GENERIC_READ: u32 = 0xac3;
const RGBA16_UNORM: u32 = 11;
const R10G10B10A2_UNORM: u32 = 24;
const R11G11B10_FLOAT: u32 = 26;
const RG16_FLOAT: u32 = 34;
const RG16_UNORM: u32 = 35;
const RGBA32_FLOAT: u32 = 2;
const RGBA32_UINT: u32 = 3;
const RG32_FLOAT: u32 = 16;
const R32_FLOAT: u32 = 41;
const RG8_TYPELESS: u32 = 48;
const RG8_UNORM: u32 = 49;
const R16_TYPELESS: u32 = 53;
const R16_FLOAT: u32 = 54;
const R16_UNORM: u32 = 56;
const R8_UINT: u32 = 62;
const RGBA8: u32 = 28;
const BGRA8: u32 = 87;
const RTV: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
enum Kind {
    Device,
    Queue,
    Allocator,
    List,
    Heap,
    Fence,
    Target,
    MemoryHeap,
    Indirect,
    QueryHeap,
    Resource,
}
use Kind::*;

// D3D12 has no limit of its own. This one only stops a runaway list.
const LIST_LIMIT: usize = 1 << 22;

// Keep the COM table and the decoded recording operations in lockstep.
macro_rules! list_methods {
    ($($returns:ident: $($slot:literal => $method:ident),* $(,)?)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub(crate) enum Method { $($($method = $slot,)*)* }

        impl Method {
            const TABLE: &'static [Row] = &[$($(($slot, stringify!($method), $returns),)*)*];

            pub(crate) fn parse(name: &str) -> Option<Self> {
                match name {
                    $($(stringify!($method) => Some(Self::$method),)*)*
                    _ => None,
                }
            }
        }
    };
}

list_methods! {
    Value:
    8 => ListType,
    Status:
    9 => Close,
    10 => ResetList,
    Nothing:
    11 => ClearState,
    12 => DrawInstanced,
    13 => DrawIndexedInstanced,
    14 => Dispatch,
    15 => CopyBufferRegion,
    16 => CopyTextureRegion,
    17 => CopyResource,
    18 => CopyTiles,
    19 => ResolveSubresource,
    20 => IASetPrimitiveTopology,
    21 => RSSetViewports,
    22 => RSSetScissorRects,
    23 => OMSetBlendFactor,
    24 => OMSetStencilRef,
    25 => SetPipelineState,
    26 => ResourceBarrier,
    27 => ExecuteBundle,
    28 => SetDescriptorHeaps,
    29 => SetComputeRootSignature,
    30 => SetGraphicsRootSignature,
    31 => SetComputeRootDescriptorTable,
    32 => SetGraphicsRootDescriptorTable,
    33 => SetComputeRoot32BitConstant,
    34 => SetGraphicsRoot32BitConstant,
    35 => SetComputeRoot32BitConstants,
    36 => SetGraphicsRoot32BitConstants,
    37 => SetComputeRootConstantBufferView,
    38 => SetGraphicsRootConstantBufferView,
    39 => SetComputeRootShaderResourceView,
    40 => SetGraphicsRootShaderResourceView,
    41 => SetComputeRootUnorderedAccessView,
    42 => SetGraphicsRootUnorderedAccessView,
    43 => IASetIndexBuffer,
    44 => IASetVertexBuffers,
    45 => SOSetTargets,
    46 => OMSetRenderTargets,
    47 => ClearDepthStencilView,
    48 => ClearRenderTargetView,
    49 => ClearUnorderedAccessViewUint,
    50 => ClearUnorderedAccessViewFloat,
    51 => DiscardResource,
    52 => BeginQuery,
    53 => EndQuery,
    54 => ResolveQueryData,
    55 => SetPredication,
    56 => SetMarker,
    57 => BeginEvent,
    58 => EndEvent,
    59 => ExecuteIndirect,
    60 => AtomicCopyBufferUINT,
    61 => AtomicCopyBufferUINT64,
    62 => OMSetDepthBounds,
    63 => SetSamplePositions,
    64 => ResolveSubresourceRegion,
    65 => SetViewInstanceMask,
    66 => WriteBufferImmediate,
    67 => SetProtectedResourceSession,
    68 => BeginRenderPass,
    69 => EndRenderPass,
    70 => InitializeMetaCommand,
    71 => ExecuteMetaCommand,
    72 => BuildRaytracingAccelerationStructure,
    73 => EmitRaytracingAccelerationStructurePostbuildInfo,
    74 => CopyRaytracingAccelerationStructure,
    75 => SetPipelineState1,
    76 => DispatchRays,
    77 => RSSetShadingRate,
    78 => RSSetShadingRateImage,
    79 => DispatchMesh,
    80 => Barrier,
}

impl Kind {
    fn iid(self) -> u128 {
        match self {
            Device => 0xf7859b33211854be4b571db6189819f1,
            Queue => 0xed1676e0aa5bfc8c4c225d7e0ec870a6,
            Allocator => 0x249bf0734db499b94b09af596102dee4,
            List => 0x55a4a542aeb3a88b4185ac1b5b160d0f,
            Heap => 0x51fa63b77b12f7904f49616c8efb471d,
            Fence => 0x765ad9605abef6ad4b91c4d80a753dcf,
            MemoryHeap => 0xf38d5e268498ee9045b36e516b3b2502,
            Indirect => 0xd1825047b2a785894f0aec80c36a797c,
            QueryHeap => 0xb4ca83c50e971da6469eed450d9658ae,
            Target | Resource => 0xad0f04985c5b79bc4059a72e696442be,
        }
    }
    fn interface(self, id: u128) -> bool {
        self.iid() == id
            || (self == List
                && matches!(
                    id,
                    0xa77c0e7d6d9438bb45571fe7553103fb
                        | 0x282ad7f9c64f5091412cff1738c3e585
                        | 0x3d6b0122bdc7c89a4e38b84c6fda83a7
                        | 0x7448dc505b64cf984541d3a98754318e
                        | 0xea44eeea7264f587474c402455050859
                        | 0x800f37a98956cf964cfae548c3827890
                        | 0xc1e2e4cd0c16e39047698b61dd171223
                ))
            || (self == MemoryHeap && id == 0x6dbf7158dfd6939649e32168572f7389)
            || (matches!(self, Resource | Target)
                && matches!(
                    id,
                    0x196eb16bca3eb388416144309d5e227a | 0x95a40464d7e95aa44aebea85be36ec3b
                ))
            || (self == Fence && id == 0x4a0eddf4b4b5dba84ca0e22b433685fe)
            || (self == Device
                && matches!(
                    id,
                    0x3e868633f2c195884e65638e77acce80
                        | 0x2843b6c5f51abba0475cb15b30baa41e
                        | 0x98aac4451310c59343922bad81dadc15
                        | 0xe5a25a31983063a446f9a9eee865df17
                        | 0x5db91a190743588f4b802fea8b4f173b
                        | 0xdca627075a02af894a1740e4c70b221b
                        | 0x8b35b94660ddd18b4b9b68a15c014b53
                        | 0xf301b7c7b2b15ca74f7ef9449218e6bb
                        | 0x3cd8a1cfc2eb9ebc4f60f0324c80e962
                        | 0x3160c089aba72bb049f9aa66517f8718
                ))
    }
    fn supports(self, id: u128) -> bool {
        const UNKNOWN: u128 = 0x46000000000000c00000000000000000;
        const OBJECT: u128 = 0xb8c356cb31f4949f4e957966c4fec28f;
        const CHILD: u128 = 0x57a39eca642bf59d4140a00c905db94b;
        const PAGEABLE: u128 = 0xd6f062ce08f0da864835126863ee58fb;
        const COMMAND_LIST: u128 = 0xe537f46881ecc6b847cee7e47116d91c;
        self.interface(id)
            || matches!(id, UNKNOWN | OBJECT)
            || (id == CHILD && self != Device)
            || (id == PAGEABLE && !matches!(self, Device | List))
            || (id == COMMAND_LIST && self == List)
    }
    fn methods(self) -> &'static [Row] {
        match self {
            Device => &[
                (7, "GetNodeCount", Value),
                (8, "CreateCommandQueue", Status),
                (9, "CreateCommandAllocator", Status),
                (10, "CreateGraphicsPipelineState", Status),
                (11, "CreateComputePipelineState", Status),
                (12, "CreateCommandList", Status),
                (13, "CheckFeatureSupport", Status),
                (14, "CreateDescriptorHeap", Status),
                (15, "GetDescriptorHandleIncrementSize", Value),
                (16, "CreateRootSignature", Status),
                (17, "CreateConstantBufferView", Nothing),
                (18, "CreateShaderResourceView", Nothing),
                (19, "CreateUnorderedAccessView", Nothing),
                (20, "CreateRenderTargetView", Nothing),
                (21, "CreateDepthStencilView", Nothing),
                (22, "CreateSampler", Nothing),
                (23, "CopyDescriptors", Nothing),
                (24, "CopyDescriptorsSimple", Nothing),
                (25, "GetResourceAllocationInfo", Value),
                (26, "GetCustomHeapProperties", Value),
                (27, "CreateCommittedResource", Status),
                (28, "CreateHeap", Status),
                (29, "CreatePlacedResource", Status),
                (30, "CreateReservedResource", Status),
                (31, "CreateSharedHandle", Status),
                (32, "OpenSharedHandle", Status),
                (33, "OpenSharedHandleByName", Status),
                (34, "MakeResident", Status),
                (35, "Evict", Status),
                (36, "CreateFence", Status),
                (37, "GetDeviceRemovedReason", Status),
                (38, "GetCopyableFootprints", Nothing),
                (39, "CreateQueryHeap", Status),
                (40, "SetStablePowerState", Status),
                (41, "CreateCommandSignature", Status),
                (42, "GetResourceTiling", Nothing),
                (43, "GetAdapterLuid", Value),
                (44, "CreatePipelineLibrary", Status),
                (45, "SetEventOnMultipleFenceCompletion", Status),
                (46, "SetResidencyPriority", Status),
                (47, "CreatePipelineState", Status),
                (48, "OpenExistingHeapFromAddress", Status),
                (49, "OpenExistingHeapFromFileMapping", Status),
                (50, "EnqueueMakeResident", Status),
                (51, "CreateCommandList1", Status),
                (52, "CreateProtectedResourceSession", Status),
                (53, "CreateCommittedResource1", Status),
                (54, "CreateHeap1", Status),
                (55, "CreateReservedResource1", Status),
                (56, "GetResourceAllocationInfo1", Value),
                (57, "CreateLifetimeTracker", Status),
                (58, "RemoveDevice", Nothing),
                (59, "EnumerateMetaCommands", Status),
                (60, "EnumerateMetaCommandParameters", Status),
                (61, "CreateMetaCommand", Status),
                (62, "CreateStateObject", Status),
                (
                    63,
                    "GetRaytracingAccelerationStructurePrebuildInfo",
                    Nothing,
                ),
                (64, "CheckDriverMatchingIdentifier", Value),
                (65, "SetBackgroundProcessingMode", Status),
                (66, "AddToStateObject", Status),
                (67, "CreateProtectedResourceSession1", Status),
                (68, "GetResourceAllocationInfo2", Value),
                (69, "CreateCommittedResource2", Status),
                (70, "CreatePlacedResource1", Status),
                (71, "CreateSamplerFeedbackUnorderedAccessView", Nothing),
                (72, "GetCopyableFootprints1", Nothing),
                (73, "CreateShaderCacheSession", Status),
                (74, "ShaderCacheControl", Status),
                (75, "CreateCommandQueue1", Status),
                (76, "CreateCommittedResource3", Status),
                (77, "CreatePlacedResource2", Status),
                (78, "CreateReservedResource2", Status),
            ],
            Queue => &[
                (8, "UpdateTileMappings", Nothing),
                (9, "CopyTileMappings", Nothing),
                (10, "ExecuteCommandLists", Nothing),
                (11, "SetMarker", Nothing),
                (12, "BeginEvent", Nothing),
                (13, "EndEvent", Nothing),
                (14, "QueueSignal", Status),
                (15, "QueueWait", Status),
                (16, "GetTimestampFrequency", Status),
                (17, "GetClockCalibration", Status),
                (18, "QueueDesc", Value),
            ],
            Allocator => &[(8, "ResetAllocator", Status)],
            List => Method::TABLE,
            Heap => &[
                (8, "GetDesc", Value),
                (9, "GetCPUDescriptorHandleForHeapStart", Value),
                (10, "GetGPUDescriptorHandleForHeapStart", Value),
            ],
            Fence => &[
                (8, "GetCompletedValue", Value),
                (9, "SetEventOnCompletion", Status),
                (10, "FenceSignal", Status),
                (11, "GetCreationFlags", Value),
            ],
            MemoryHeap => &[
                (8, "GetDesc", Value),
                (9, "GetProtectedResourceSession", Status),
            ],
            Indirect | QueryHeap => &[],
            Target | Resource => &[
                (8, "Map", Status),
                (9, "Unmap", Nothing),
                (10, "GetDesc", Value),
                (11, "GetGPUVirtualAddress", Value),
                (12, "WriteToSubresource", Status),
                (13, "ReadFromSubresource", Status),
                (14, "GetHeapProperties", Status),
                (15, "GetProtectedResourceSession", Status),
                (16, "GetDesc1", Value),
            ],
        }
    }
}

const OBJECT_METHODS: &[Row] = &[
    (0, "QueryInterface", Status),
    (1, "AddRef", Value),
    (2, "Release", Value),
    (3, "GetPrivateData", Status),
    (4, "SetPrivateData", Status),
    (5, "SetPrivateDataInterface", Status),
    (6, "SetName", Status),
];

fn device_slot(method: &str) -> Option<u64> {
    Device
        .methods()
        .iter()
        .chain(OBJECT_METHODS)
        .find_map(|&(slot, name, _)| (name == method).then_some(slot))
}

#[derive(Default, Clone, Copy)]
struct Object {
    address: u64,
    refs: u32,
}

#[derive(Default, Clone, Copy)]
struct Texture {
    width: u32,
    height: u32,
    render_target: bool,
}

#[derive(Debug, Clone, Copy)]
struct CopyRegion {
    dst: [u32; 3],
    bounds: Option<[u32; 6]>,
}

impl CopyRegion {
    fn full(self, [w, h, d]: [u32; 3]) -> bool {
        self.dst == [0; 3] && self.bounds.is_none_or(|b| b == [0, 0, 0, w, h, d])
    }
}

enum Command {
    Draw(pipeline::Call),
    Dispatch(pipeline::Dispatch),
    GlobalUav,
    Alias(Box<[Option<surfaces::Reference>; 2]>),
    Predicate(Option<(memory::UploadSlice, bool)>),
    Clear([f32; 4]),
    Rects(surfaces::ClearRects),
    Barrier { before: u32, after: u32 },
    Query(query::Operation),
    Region(Box<regions::Region>),
    Tiles(Box<memory::TileCopy>),
    Indirect(Box<indirect::Batch>),
    Memory(memory::Operation),
    Surface(surfaces::Operation),
    Resolve(surfaces::Resolve),
    Upscale(Box<upscale::Upscale>),
}

impl Command {
    fn name(&self) -> &'static str {
        use surfaces::Action;
        match self {
            Command::Draw(_) => "step-draw",
            Command::Dispatch(_) => "step-dispatch",
            Command::GlobalUav => "step-uav",
            Command::Alias(_) => "step-alias",
            Command::Predicate(_) => "step-predicate",
            Command::Clear(_) | Command::Rects(_) => "step-clear",
            Command::Barrier { .. } => "step-barrier",
            Command::Query(_) => "step-query",
            Command::Region(_) => "step-region",
            Command::Tiles(_) => "step-tilecopy",
            Command::Indirect(_) => "step-indirect",
            Command::Memory(_) => "step-memory",
            Command::Resolve(_) => "step-resolve",
            Command::Upscale(_) => "step-upscale",
            Command::Surface(op) => match &op.action {
                Action::Draw(_) => "step-surface-draw",
                Action::Clear(..) | Action::ClearDepth(..) => "step-surface-clear",
                Action::ClearUav(..) => "step-clear-uav",
                Action::Transition(..) => "step-transition",
                Action::CopyImage { .. } => "step-copy-image",
                Action::Transfer(_) => "step-transfer",
                _ => "step-surface",
            },
        }
    }
}

struct Buffer {
    handle: u64,
    address: u64,
    size: usize,
    srv_serial: Option<u64>,
    /// The upload heap that has it and where it starts there, for draws to read
    /// its geometry in place. Without one they read a copy.
    home: Option<(usize, u64)>,
}

struct UploadAddress {
    base: u64,
    id: u32,
    // Furthest end among this upload and all those before it.
    limit: u64,
}

#[derive(Default)]
struct Uploads {
    // The last partition point for addresses in a neighborhood. A hint only:
    // check both neighbors even if no upload has been added or removed.
    nearby: [std::sync::atomic::AtomicUsize; 32],
    slots: Vec<Option<Buffer>>,
    handles: crate::hash::Numbers<u64, u32>,
    // Sorted. Every draw searches it, few calls change it.
    addresses: Vec<UploadAddress>,
    free: Vec<u32>,
    writes: std::sync::Arc<directory::Writes>,
}

impl Uploads {
    fn add(&mut self, handle: u64, buffer: Buffer, gpu: u64) -> u32 {
        let id = self.free.pop().unwrap_or_else(|| {
            self.slots.push(None);
            self.slots.len() as u32
        });
        self.handles.insert(handle, id);
        let at = self
            .addresses
            .partition_point(|a| (a.base, a.id) < (gpu, id));
        self.addresses.insert(
            at,
            UploadAddress {
                base: gpu,
                id,
                limit: 0,
            },
        );
        self.slots[id as usize - 1] = Some(buffer);
        self.update_limits(at);
        id
    }

    fn remove(&mut self, handle: u64, gpu: u64) -> u32 {
        let slot = self.handles.remove(&handle).unwrap();
        let at = self
            .addresses
            .binary_search_by_key(&(gpu, slot), |a| (a.base, a.id))
            .unwrap();
        self.addresses.remove(at);
        self.update_limits(at);
        self.slots[slot as usize - 1] = None;
        self.free.push(slot);
        slot
    }

    // Overlapping placed buffers can hide a longer range behind a short one.
    // Stop as soon as the remaining prefix maxima cannot have changed.
    fn update_limits(&mut self, at: usize) {
        let (before, after) = self.addresses.split_at_mut(at);
        let mut end = before.last().map_or(0, |a| a.limit);
        for a in after {
            let size = self.slots[a.id as usize - 1].as_ref().unwrap().size;
            end = end.max(a.base.saturating_add(size as u64));
            if a.limit == end {
                break;
            }
            a.limit = end;
        }
    }

    fn get(&self, id: u32) -> Result<&Buffer> {
        self.slots
            .get(id.wrapping_sub(1) as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| "released D3D12 upload buffer".into())
    }

    fn upper_bound(&self, addr: u64) -> usize {
        use std::sync::atomic::Ordering::Relaxed;
        let hint = &self.nearby[((addr >> 16) ^ (addr >> 24)) as usize % self.nearby.len()];
        let mut end = hint.load(Relaxed);
        if end > self.addresses.len()
            || end != 0 && self.addresses[end - 1].base > addr
            || self.addresses.get(end).is_some_and(|a| a.base <= addr)
        {
            end = self.addresses.partition_point(|a| a.base <= addr);
            hint.store(end, Relaxed);
        }
        end
    }

    fn locate(&self, addr: u64, len: u64, align: u64) -> Option<(u32, u32)> {
        if !addr.is_multiple_of(align) {
            return None;
        }
        let end = self.upper_bound(addr);
        let required = addr.saturating_add(len);
        for a in self.addresses[..end].iter().rev() {
            if a.limit < required {
                break;
            }
            let off = addr - a.base;
            let size = self.slots[a.id as usize - 1].as_ref().unwrap().size as u64;
            if off <= size && len <= size - off {
                return Some((a.id, off as u32));
            }
        }
        None
    }
}
#[derive(Default)]
pub(crate) struct Graphics {
    active: Option<flight::Shared>,
    active_copies: Option<std::sync::Arc<roots::Copies>>,
    submitter: Option<u32>,
    order: std::sync::Arc<std::sync::atomic::AtomicU64>,
    // The value of `order` before the last look for published lists.
    drained: u64,
    directory: std::sync::Arc<directory::Directory>,
    gate: std::sync::Arc<recorder::Gate>,
    submission: std::sync::Arc<defer::Busy>,
    groups: jobs::Groups,
    // Here while the device is with the program, see `queue`.
    home: Option<flight::Shared>,
    queue: queue::Queue,
    held: held::Orders,
    // What went wrong where nobody could be told.
    failure: Option<String>,
    raw: *mut c_void,
    objects: [Object; Resource as usize + 1],
    names: BTreeMap<u64, String>,
    texture: Texture,
    state: u32,
    pub(in crate::win) removed: bool,
    memory: memory::Memory,
    surfaces: surfaces::Surfaces,
    windows: BTreeMap<u64, Vec<surfaces::Windows>>,
    surface_usage: surfaces::Usage,
    resolved: pipeline::Resolved,
    uploads: Uploads,
    roots: roots::Roots,
    pipeline: pipeline::Pipeline,
    capabilities: features::Caps,
    kit: std::sync::Arc<roots::Kit>,
    feature_queries: std::collections::HashSet<Vec<u32>>,
    swap: swap::Chain,
    current: u64,
    pending_allocator: u64,
    serial: u64,
    queues: BTreeMap<u64, (Object, [u32; 4])>,
    allocators: BTreeMap<u64, Pool>,
    lists: BTreeMap<u64, CommandList>,
    known: std::sync::Arc<recorder::Known>,
    converter: std::sync::Arc<convert::Converter>,
    driver: driver::Driver,
    recorded_target: u64,
    commands: Vec<Command>,
    recording: bool,
    pending: bool,
    // Recorded lists that the device has not received yet.
    open: bool,
    buffer_only: bool,
    fences: BTreeMap<u64, Timeline>,
    // Events that the device sets on its own, and marks for those it will reach.
    expected: usize,
    scan: bool,
    marks: Vec<arrive::Mark>,
    signatures: BTreeMap<u64, indirect::Signature>,
    queries: query::Queries,
    tables: [u64; Resource as usize + 1],
}

#[derive(Default)]
struct Pool {
    kind: u32,
    refs: u32,
    generation: u64,
    // The list that records into it as far as the device knows. Threads that
    // record have the program's view in `bin`.
    writer: u64,
    bin: std::sync::Arc<recorder::Bin>,
}
#[derive(Default)]
struct CommandList {
    slot: std::sync::Arc<recorder::Slot>,
    creation: u64,
    // Keep the same Close across repeated submissions until the next Reset.
    close_event: u64,
    discards: Vec<(usize, u64)>,
    bundle: Vec<Packet>,
    invalid: bool,
    // The program has already had S_OK from Close.
    late: bool,
    occlusion: Option<query::Scope>,
    kind: u32,
    refs: u32,
    allocator: u64,
    generation: u64,
    // A closed list that is not submitted and has no commands yet.
    draft: Option<std::sync::Arc<convert::Draft>>,
    // Set while the closed list's commands belong to its submissions.
    submitted: Option<queue::Shared>,
    pipeline: pipeline::Recording,
    roots: roots::Bindings,
    commands: Vec<Command>,
    recorded_target: u64,
    #[cfg(feature = "lab")]
    storage: bool,
    recording: bool,
}

/// How far a command list has run on the device.
#[derive(Default)]
struct Place {
    next: usize,
    submitted: bool,
    // A predicate suppresses the commands that follow.
    skip: bool,
    ahead: Option<pipeline::PassAhead>,
}

#[derive(Clone, Copy)]
struct ResourceArgs {
    state: u32,
    clear: u64,
    iid: u64,
    out: u64,
}
impl ResourceArgs {
    fn read(img: &Image, cpu: &Cpu, session: bool) -> Result<Self> {
        let sp = cpu.gpr[4].checked_add(40).ok_or("D3D12 resource stack")?;
        let count = if session { 5 } else { 4 };
        let p = img.offset(sp, count * 8)?;
        let words = img.mem[p..p + count * 8].as_chunks::<8>().0;
        Ok(Self {
            state: u64::from_le_bytes(words[0]) as u32,
            clear: u64::from_le_bytes(words[1]),
            iid: u64::from_le_bytes(words[count - 2]),
            out: u64::from_le_bytes(words[count - 1]),
        })
    }
}
struct Timeline {
    flags: u32,
    refs: u32,
    queued: Option<u64>,
    progress: std::sync::Arc<directory::Progress>,
    events: Vec<fence::Notification>,
}

impl Drop for Graphics {
    fn drop(&mut self) {
        self.memory.drain_prepared(self.raw);
        self.queries.clear();
        if !self.raw.is_null() {
            self.gate.close();
            self.converter.close();
            self.dismiss_driver();
            unsafe { black_gpu_destroy(self.raw) }
        }
    }
}

fn vk(code: i32, op: &str) -> Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(format!("D3D12 Vulkan {op} returned {code}"))
    }
}

pub(super) fn words<const N: usize>(image: &dyn Guest, addr: u64) -> Result<[u32; N]> {
    let data = image.bytes(addr, N * 4)?;
    Ok(std::array::from_fn(|i| {
        u32::from_le_bytes(data[i * 4..i * 4 + 4].try_into().unwrap())
    }))
}

fn put32(image: &mut Image, addr: u64, value: u32) -> Result<()> {
    let p = image.writable(addr, 4)?;
    image.mem[p..p + 4].copy_from_slice(&value.to_le_bytes());
    Ok(())
}

impl CommandList {
    fn accepted_close(&mut self, handle: u64, close: u64) {
        self.close_event = close;
        if close != 0 {
            delivery::event(Mark::Recording, handle, self.creation, close);
        }
    }
}

impl Graphics {
    /// Snapshot the actual recording on entry. This is overlap only. Neither
    /// an empty list nor a turn that yields necessarily added GPU commands.
    #[inline]
    fn delivery_turn(&self, item: u64, phase: Mark) -> Option<delivery::Scope> {
        let scope = delivery::active(item, phase)?;
        let mut turn = [0; 3];
        // Only the consumer with exclusive device access enters these scopes.
        if unsafe { black_gpu_recording12(self.raw, turn.as_mut_ptr()) } != 0 {
            let [batch, frame, begin] = turn;
            delivery::event(Mark::Turn, batch, frame, begin);
        }
        Some(scope)
    }

    // Direct execution has no queue item. Give each use of a recording its
    // own ID as well, but avoid a second list lookup when tracing is off.
    fn direct_span(&self, handle: u64) -> Option<delivery::Scope> {
        if !delivery::enabled() {
            return None;
        }
        let item = delivery::item(Work::Direct, handle, 0);
        let close = self.lists.get(&handle).map_or(0, |list| list.close_event);
        delivery::event(Mark::Execute, handle, close, item);
        self.delivery_turn(item, Mark::Start)
    }

    pub(super) fn report_oom(&self, method: &str) {
        let [graphics, compute, spirv, source] = self.pipeline.usage();
        eprintln!(
            "compat D3D12 out_of_memory method={method} graphics={graphics} compute={compute} spirv_bytes={spirv} source_bytes={source} root_bytes={} heap_bytes={} surfaces={} fences={}",
            self.roots.bytes,
            self.memory.bytes,
            self.surfaces.len(),
            self.fences.len()
        );
    }

    fn swap_list(&mut self, ptr: u64) {
        if ptr == 0 {
            return;
        }
        let entry = self.lists.get_mut(&ptr).unwrap();
        self.pipeline.swap_state(&mut entry.pipeline);
        self.roots.swap_bindings(&mut entry.roots);
        std::mem::swap(&mut self.commands, &mut entry.commands);
        std::mem::swap(&mut self.recorded_target, &mut entry.recorded_target);
        std::mem::swap(&mut self.recording, &mut entry.recording);
    }

    // A list owns its recorded batch and bindings until Close. Swapping
    // selects the caller's list without waiting on the submission device.
    pub(in crate::win) fn list_call(&self, ptr: u64) -> bool {
        ptr != 0 && (ptr == self.current || self.lists.contains_key(&ptr))
    }

    fn record_dispatch(&mut self, groups: [u32; 3]) -> CallResult<()> {
        if self.lists[&self.current].kind == 3 {
            return Err("D3D12 dispatch on copy list".into());
        }
        if let Some(dispatch) = self.pipeline.dispatch(&mut self.roots, groups)? {
            self.keep_dispatch(dispatch)?;
        }
        Ok(())
    }

    fn keep_dispatch(&mut self, dispatch: pipeline::Dispatch) -> CallResult<()> {
        #[cfg(feature = "lab")]
        if dispatch.storage() {
            self.lists.get_mut(&self.current).unwrap().storage = true;
        }
        self.record(Command::Dispatch(dispatch))
    }

    fn record_query(&mut self, call: &query::Call) -> CallResult<()> {
        let list = self.lists.get_mut(&self.current).unwrap();
        let op = self.queries.command(call, &self.memory, list)?;
        self.record(Command::Query(op))
    }

    pub(crate) fn record_command(
        &mut self,
        method: Method,
        cpu: &Cpu,
        image: &Image,
    ) -> Result<bool> {
        if self.active.is_some() {
            return Ok(false);
        }
        self.adopt(cpu.gpr[1])?;
        let start = self.swap.meter.start();
        let result = self.record_inner(method, cpu, image).or_else(|cause| {
            imports::skip(&format!("D3D12 {method:?}"), cause)?;
            Ok(true)
        });
        self.swap.meter.charge(start);
        self.show(cpu.gpr[1]);
        result
    }

    fn record_inner(&mut self, method: Method, cpu: &Cpu, image: &Image) -> Result<bool> {
        if cpu.gpr[1] != self.current {
            if !self.lists.contains_key(&cpu.gpr[1]) {
                return Ok(false);
            }
            self.select_list(cpu.gpr[1]);
        } else if self.current == 0 {
            return Ok(false);
        }
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if self.recording
            && self.lists.get(&self.current).is_some_and(|l| l.kind == 1)
            && self.bundle_command(method, cpu, image)?
        {
            return Ok(true);
        }
        match method {
            // The corresponding creation calls and feature tiers reject these
            // objects. List methods return void, so report invalid use at Close.
            Method::InitializeMetaCommand
            | Method::ExecuteMetaCommand
            | Method::BuildRaytracingAccelerationStructure
            | Method::EmitRaytracingAccelerationStructurePostbuildInfo
            | Method::CopyRaytracingAccelerationStructure
            | Method::SetPipelineState1
            | Method::DispatchRays
                if self.recording =>
            {
                self.lists.get_mut(&self.current).unwrap().invalid = true;
            }
            Method::SetPredication if self.recording => self.predicate(b, c, d as u32)?,
            Method::DiscardResource if self.recording => return Ok(self.discard(b, c == 0)),
            // These optional operations are stubs in vkd3d-proton's command.c.
            Method::AtomicCopyBufferUINT
            | Method::AtomicCopyBufferUINT64
            | Method::SetSamplePositions
                if self.recording => {}
            // No advertised PSO enables depth bounds, VRS, mesh or stream output.
            Method::OMSetDepthBounds if self.recording => {}
            Method::ExecuteBundle if self.recording => self.execute_bundle(b)?,
            Method::BeginQuery | Method::EndQuery | Method::ResolveQueryData => {
                if !self.recording || self.current != cpu.gpr[1] {
                    return Err("invalid D3D12 query recording state".into());
                }
                self.record_query(&query::Call::load(method, image, cpu)?)?;
            }
            Method::SetMarker | Method::BeginEvent | Method::EndEvent if self.recording => {}
            Method::ClearState if self.recording && !self.in_pass() => {
                self.pipeline.clear_state(&self.roots, b)?;
                self.roots.reset();
            }
            Method::RSSetShadingRate
                if self.recording
                    && b as u32 == 0
                    && (c == 0 || words::<2>(image, c)? == [0; 2]) => {}
            Method::RSSetShadingRateImage if self.recording && b == 0 => {}
            Method::DispatchMesh if self.recording && [b, c, d].iter().any(|&n| n as u32 == 0) => {}
            Method::Barrier if self.recording && b as u32 == 0 => {}
            Method::SOSetTargets if self.recording && c as u32 == 0 => {}
            Method::SetProtectedResourceSession if self.recording && b == 0 => {}
            Method::SetViewInstanceMask if self.recording && b as u32 == 1 => {}
            Method::WriteBufferImmediate if self.recording => self.write_immediate(image, cpu)?,
            Method::BeginRenderPass if self.recording => self.begin_render_pass(image, cpu)?,
            Method::EndRenderPass if self.recording => self.end_render_pass()?,
            Method::SetPipelineState
            | Method::IASetPrimitiveTopology
            | Method::IASetIndexBuffer
            | Method::IASetVertexBuffers
            | Method::RSSetViewports
            | Method::RSSetScissorRects
            | Method::OMSetRenderTargets
            | Method::OMSetStencilRef
            | Method::OMSetBlendFactor
            | Method::DrawInstanced
            | Method::DrawIndexedInstanced
                if self.recording =>
            {
                self.graphics_command(image, cpu, method)?;
            }
            Method::ExecuteIndirect if self.recording => {
                self.record_indirect(indirect::Call::load(image, cpu)?)?
            }
            Method::Dispatch if self.recording => {
                self.record_dispatch([b as u32, c as u32, d as u32])?
            }
            Method::ClearUnorderedAccessViewFloat | Method::ClearUnorderedAccessViewUint
                if self.recording =>
            {
                let integer = method == Method::ClearUnorderedAccessViewUint;
                self.clear_uav(&batch_args::UavClear::load(image, cpu, integer)?)?
            }
            Method::ClearDepthStencilView if self.recording => {
                let rects = surfaces::ClearRects::read(
                    image,
                    image.read64(cpu.gpr[4] + 48)? as u32,
                    cpu.gpr[4] + 56,
                )?;
                let depth = f32::from_bits(cpu.ymm[3][0] as u32);
                let view = self.depth_range(image, b)?;
                let stencil = if c & 2 == 0 {
                    0
                } else {
                    image.read64(cpu.gpr[4] + 40)? as u8
                };
                self.record_depth_clear(view, c as u32, depth, stencil, rects)?;
            }
            Method::ClearRenderTargetView if self.recording => {
                let rects = surfaces::ClearRects::read(image, d as u32, cpu.gpr[4] + 40)?;
                let view = batch_args::View::load(image, b)?;
                self.clear_color(view, words::<4>(image, c)?.map(f32::from_bits), rects)?;
            }
            Method::ResourceBarrier => self.transition(image, b as u32, c)?,
            Method::CopyTiles if self.recording => self.copy_tiles(image, cpu)?,
            Method::CopyTextureRegion => self.copy(image, cpu)?,
            Method::ResolveSubresource | Method::ResolveSubresourceRegion if self.recording => {
                let region = method == Method::ResolveSubresourceRegion;
                let call = batch_args::ResolveCall::load(image, cpu, region)?;
                self.resolve_subresource(&call)?
            }
            Method::CopyBufferRegion if image.read64(cpu.gpr[4] + 48)? == 0 && self.recording => {}
            Method::CopyResource if self.surfaces.contains_key(&b) => {
                self.copy_resource_images(c, b)?
            }
            Method::CopyBufferRegion | Method::CopyResource => {
                let op = self
                    .memory
                    .copy(image, cpu, method == Method::CopyResource)?;
                self.record(Command::Memory(op))?;
            }
            Method::SetDescriptorHeaps => {
                if !self.recording {
                    return Err("D3D12 root binding on closed list".into());
                }
                self.roots.set_heaps(image, b as u32, c)?;
            }
            _ if method.root().is_some() => self.bind_from_image(image, cpu, method)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Notes that the contents of a resource can go. False if there is none.
    fn discard(&mut self, handle: u64, whole: bool) -> bool {
        let buffer = self.is(Resource, handle);
        if !buffer && !self.surfaces.contains_key(&handle) && !self.is(Target, handle) {
            return false;
        }
        // A region can leave other tiles live. Only optimize whole attachments.
        if whole && !buffer && !self.in_pass() {
            let hints = &mut self.lists.get_mut(&self.current).unwrap().discards;
            if hints.len() < 65536 {
                hints.push((self.commands.len(), handle));
            }
        }
        true
    }

    fn select_list(&mut self, ptr: u64) {
        if self.current != ptr {
            self.swap_list(self.current);
            self.swap_list(ptr);
            self.current = ptr;
        }
    }

    fn reset_list(&mut self, allocator: u64, pso: u64) -> Result<()> {
        let pool = self
            .allocators
            .get_mut(&allocator)
            .ok_or("missing D3D12 command allocator")?;
        if pool.writer != 0 || self.recording {
            return Err("D3D12 allocator is recording".into());
        }
        self.pipeline.reset(&self.roots, pso)?;
        self.recorded_target = 0;
        let list = self.lists.get_mut(&self.current).unwrap();
        list.draft = None;
        if let Some(spare) = list.submitted.take().and_then(queue::reuse) {
            self.commands = spare;
        }
        // First, so that the tables have no owner but the commands.
        self.roots.reset();
        self.converter.clear(&mut self.commands);
        self.recording = true;
        pool.writer = self.current;
        let list = self.lists.get_mut(&self.current).unwrap();
        #[cfg(feature = "lab")]
        {
            list.storage = false;
        }
        list.discards.clear();
        list.invalid = false;
        list.late = false;
        list.close_event = 0;
        list.bundle.clear();
        if list.kind == 1 && pso != 0 {
            list.bundle
                .push(Packet::State(Method::SetPipelineState, pso));
        }
        list.occlusion = None;
        list.allocator = allocator;
        list.generation = pool.generation;
        Ok(())
    }

    fn is(&self, kind: Kind, ptr: u64) -> bool {
        if kind == Queue {
            return self.queues.get(&ptr).is_some_and(|(o, _)| o.refs > 0);
        }
        if kind == Resource || kind == MemoryHeap {
            return self.memory.owns(kind, ptr);
        }
        if kind == Fence {
            return self.fences.contains_key(&ptr);
        }
        if kind == Indirect {
            return self.signatures.contains_key(&ptr);
        }
        if kind == QueryHeap {
            return self.queries.owns(ptr);
        }
        if matches!(kind, List) {
            return ptr != 0 && self.current == ptr;
        }
        if matches!(kind, Allocator) {
            return self.allocators.contains_key(&ptr);
        }
        let obj = if kind == Target {
            self.target()
        } else {
            self.objects[kind as usize]
        };
        obj.refs > 0 && obj.address == ptr
    }
    fn record(&mut self, op: Command) -> CallResult<()> {
        if !self.recording || self.commands.len() >= LIST_LIMIT {
            return Err(CallError::Failure(
                "closed or full D3D12 command list".into(),
            ));
        }
        if matches!(
            &op,
            Command::Surface(_)
                | Command::Dispatch(_)
                | Command::GlobalUav
                | Command::Alias(_)
                | Command::Query(_)
                | Command::Tiles(_)
                | Command::Predicate(_)
                | Command::Upscale(_)
        ) || matches!(&op, Command::Rects(r) if r.target.is_some())
            || matches!(&op, Command::Indirect(batch) if !batch.primary)
            || matches!(&op, Command::Region(region) if !region.primary())
            || matches!(&op, Command::Draw(call) if call.attachmentless())
            || matches!(&op, Command::Memory(m) if !m.texture())
            || matches!(&op, Command::Resolve(r) if r.dst.is_some())
        {
            self.commands.push(op);
            return Ok(());
        }
        let address = self.target().address;
        if self.recorded_target != 0 && self.recorded_target != address {
            return Err("D3D12 back buffer changed during recording".into());
        }
        self.recorded_target = address;
        self.commands.push(op);
        Ok(())
    }
    fn transition(&mut self, image: &Image, count: u32, ptr: u64) -> Result<()> {
        if count > 1024 {
            return Err("too many D3D12 resource barriers".into());
        }
        let start = image.offset(ptr, count as usize * 32)?;
        for data in image.mem[start..start + count as usize * 32]
            .as_chunks::<32>()
            .0
        {
            let kind = u64::from_le_bytes(data[..8].try_into().unwrap());
            let handle = u64::from_le_bytes(data[8..16].try_into().unwrap());
            let layer = u32::from_le_bytes(data[16..20].try_into().unwrap());
            let before = u32::from_le_bytes(data[20..24].try_into().unwrap());
            let after = u32::from_le_bytes(data[24..28].try_into().unwrap());
            self.barrier(kind, handle, [layer, before, after])?;
        }
        Ok(())
    }

    fn barrier(
        &mut self,
        kind: u64,
        handle: u64,
        [layer, before, after]: [u32; 3],
    ) -> CallResult<()> {
        if kind == 1 {
            let next = u64::from(layer) | (u64::from(before) << 32);
            for id in [handle, next] {
                if id != 0 && !self.surfaces.contains_key(&id) && !self.memory.owns(Resource, id) {
                    return Err("unknown D3D12 aliasing resource".into());
                }
            }
            return self.alias_barrier(handle, next);
        }
        // The type fills the low word and the flags the high one. A split barrier
        // takes effect at its end.
        const BEGIN_ONLY: u64 = 1 << 32;
        const END_ONLY: u64 = 2 << 32;
        if kind == BEGIN_ONLY {
            return Ok(());
        }
        let kind = kind & !END_ONLY;
        if kind == 2 && handle == 0 && self.lists[&self.current].kind != 3 {
            self.record(Command::GlobalUav)?;
            return Ok(());
        }
        if let Some(surface) = self.surfaces.get(&handle) {
            if kind == 2 && surface.layers > 1 {
                if surface.desc[12] & 4 == 0 || self.lists[&self.current].kind == 3 {
                    return Err("invalid D3D12 array UAV barrier".into());
                }
                self.record(Command::GlobalUav)?;
            } else if surface.layers == 1 {
                self.record(surface.barrier(kind, layer, before, after)?)?;
            } else {
                let range = if layer == u32::MAX {
                    0..surface.layers
                } else {
                    layer..layer + 1
                };
                for index in range {
                    let (id, plane) = self.surfaces[&handle].slice(index)?;
                    let slice = &self.surfaces[&id];
                    let whole = layer == u32::MAX || slice.planes() == 1;
                    let plane = if whole { u32::MAX } else { plane };
                    self.record(slice.barrier(kind, plane, before, after)?)?;
                }
            }
            return Ok(());
        }
        if kind == 2 && self.is(Resource, handle) && self.memory.owns(Resource, handle) {
            return self.record(Command::GlobalUav);
        }
        if kind == 0 && matches!(layer, 0 | u32::MAX) && self.is(Resource, handle) {
            if let Some(op) = self.memory.transition(handle, before, after)? {
                self.record(Command::Memory(op))?;
            }
            return Ok(());
        }
        if kind != 0
            || !self.is(Target, handle)
            || !matches!(layer, 0 | u32::MAX)
            || !self.allowed_state(before)
            || !self.allowed_state(after)
            || (!self.texture.render_target && (before == RENDER_TARGET || after == RENDER_TARGET))
            || before == after
        {
            self.check_back_buffer(handle)?;
            return Err(format!(
                "unsupported D3D12 resource barrier kind={kind:#x} subresource={layer} {before:#x} to {after:#x} buffer={}",
                self.is(Resource, handle)
            ).into());
        }
        self.record(Command::Barrier { before, after })
    }
    fn copy(&mut self, image: &Image, cpu: &Cpu) -> Result<()> {
        let dst = cpu.gpr[2];
        let sp = cpu.gpr[4].checked_add(40).ok_or("D3D12 copy stack")?;
        let [z, _, lo, hi, a, b] = words(image, sp)?;
        let src = u64::from(lo) | (u64::from(hi) << 32);
        let region = CopyRegion {
            dst: [cpu.gpr[8] as u32, cpu.gpr[9] as u32, z],
            bounds: match u64::from(a) | (u64::from(b) << 32) {
                0 => None,
                ptr => Some(words(image, ptr).map_err(|_| "invalid D3D12 source box")?),
            },
        };
        Ok(self.copy_texture(TextureCopy {
            src: batch_args::Location::load(image, src)?,
            dst: batch_args::Location::load(image, dst)?,
            region,
        })?)
    }

    fn copy_texture(&mut self, TextureCopy { src, dst, region }: TextureCopy) -> CallResult<()> {
        let (source, sk, from) = (src.handle, src.kind, src.data[0]);
        let (dest, dk, to) = (dst.handle, dst.kind, dst.data[0]);
        if source >> 63 != 0 || dest >> 63 != 0 {
            return Err("invalid D3D12 copy resource".into());
        }
        if region.empty() {
            return Ok(());
        }
        let surface = |handle, index| -> Result<_> {
            let Some(s) = self.surfaces.get(&handle) else {
                return Ok((None, index));
            };
            let (id, sub) = s.slice(index)?;
            Ok((self.surfaces.get(&id), sub))
        };
        let (placed, buffer, target, mip, upload) = match (sk, dk) {
            (0, 0) => {
                let (a, from) = surface(source, from)?;
                let (b, to) = surface(dest, to)?;
                let (Some(a), Some(b)) = (a, b) else {
                    self.check_back_buffer(source)?;
                    self.check_back_buffer(dest)?;
                    return Err(CallError::Failure(format!(
                        "unsupported D3D12 image copy src={} dst={} src_sub={from} dst_sub={to}",
                        a.is_some(),
                        b.is_some()
                    )));
                };
                return self.record(Self::image_region(a, from, b, to, region)?);
            }
            (1, 1) => return self.copy_footprints((source, src.data), (dest, dst.data), region),
            (1, 0) => (src, source, dest, to, true),
            (0, 1) => (dst, dest, source, from, false),
            _ => {
                return Err(format!(
                    "unsupported D3D12 copy locations src_type={sk} dst_type={dk}"
                )
                .into());
            }
        };
        let (surface, mip) = surface(target, mip)?;
        if surface.is_none() && !self.is(Target, target) || !self.is(Resource, buffer) {
            self.check_back_buffer(target)?;
            return Err(format!("invalid D3D12 copy resources upload={upload} sub={mip}").into());
        }
        let [lo, hi, format, width, height, depth, pitch] = placed.data;
        let offset = u64::from(lo) | (u64::from(hi) << 32);
        // Render-only BGRA swap chains use logical color channels on the RGBA Android surface.
        let compatible = if let Some(s) = surface {
            s.copy_extent(mip).is_some_and(|extent| extent[2] == depth)
                && s.transfer(format, width, height, mip)
        } else {
            mip == 0
                && depth == 1
                && self.swap.format() == RGBA8
                && format == RGBA8
                && width == self.texture.width
                && height == self.texture.height
        };
        let extent = surface.and_then(|s| s.copy_extent(mip)).unwrap_or([
            self.texture.width,
            self.texture.height,
            1,
        ]);
        if !compatible
            || surface.is_some_and(|s| s.raw.is_null() && self.memory.paged_image(s.key.handle))
            || self.memory.default_buffer(buffer)
            || !(region.full(extent) || upload && region.full([width, height, depth]))
        {
            let footprint = regions::Footprint::parse(placed.data)?;
            let op = self.buffer_region(surface, mip, buffer, footprint, region, upload)?;
            return self.record(op);
        }
        if !pitch.is_multiple_of(256) || !offset.is_multiple_of(512) {
            return Err(format!(
                "invalid D3D12 placed footprint format={format} size={width}x{height}x{depth} pitch={pitch} aligned={} sub={mip} upload={upload}",
                offset.is_multiple_of(512)
            ).into());
        }
        let op = self.memory.texture_copy(
            buffer,
            offset,
            pitch,
            layout::transfer_len_3d(format, width, height, depth, pitch)
                .ok_or("short D3D12 footprint row")?,
            mip,
            upload,
        )?;
        if let Some(s) = surface {
            self.record(s.operation(surfaces::Action::Transfer(op)))
        } else {
            self.record(Command::Memory(op))
        }
    }
    /// List methods return nothing, so the program learns of this at Close.
    #[track_caller]
    fn misuse(&mut self, what: &str) {
        let list = self.lists.get_mut(&self.current).unwrap();
        if list.late {
            imports::note_at(
                std::panic::Location::caller(),
                &format!("D3D12 skipped after Close: {what}"),
            );
        } else {
            imports::note(what);
            list.invalid = true;
        }
    }

    fn record_depth_clear(
        &mut self,
        view: surfaces::DepthView,
        flags: u32,
        depth: f32,
        stencil: u8,
        rects: std::sync::Arc<[[u32; 4]]>,
    ) -> CallResult<()> {
        if self.in_pass() {
            self.misuse("D3D12 clear inside a render pass");
            return Ok(());
        }
        for index in 0..view.layers {
            let key = view.key.relative(index);
            let target = self
                .surfaces
                .get(&key.handle)
                .filter(|s| s.key == key)
                .ok_or("expired D3D12 depth slice")?;
            let op = match view.clear(flags, depth, stencil)? {
                // Rectangles without planes would clear a color.
                surfaces::Action::ClearDepth(0, ..) if !rects.is_empty() => continue,
                surfaces::Action::ClearDepth(flags, depth, stencil) if !rects.is_empty() => {
                    Command::Rects(surfaces::ClearRects {
                        target: Some(target.key),
                        format: view.format,
                        flags,
                        value: [depth, f32::from(stencil), 0., 0.],
                        rects: rects.clone(),
                    })
                }
                action => target.operation(action),
            };
            self.record(op)?;
        }
        Ok(())
    }

    fn clear_color(
        &mut self,
        view: batch_args::View,
        color: [f32; 4],
        rects: std::sync::Arc<[[u32; 4]]>,
    ) -> CallResult<()> {
        if self.in_pass() {
            self.misuse("D3D12 clear inside a render pass");
            return Ok(());
        }
        self.roots.rtv(view.handle)?;
        let resource = view.resource;
        if self.surfaces.contains_key(&resource) {
            let (first, format, count) = self.color_attachment(view)?;
            let color = surfaces::view_color(format, color);
            for layer in 0..count {
                let target = self.surfaces.get(&first.relative(layer).handle);
                let s = target.ok_or("missing D3D12 color target")?;
                self.record(if rects.is_empty() {
                    s.operation(surfaces::Action::Clear(format, color))
                } else {
                    Command::Rects(surfaces::ClearRects {
                        target: Some(s.key),
                        format,
                        flags: 0,
                        value: color,
                        rects: rects.clone(),
                    })
                })?;
            }
        } else if self.is(Target, resource) {
            self.record(if rects.is_empty() {
                Command::Clear(color)
            } else {
                Command::Rects(surfaces::ClearRects {
                    target: None,
                    format: self.swap.format(),
                    flags: 0,
                    value: color,
                    rects,
                })
            })?;
        } else {
            self.check_back_buffer(resource)?;
            return Err("inactive D3D12 clear target".into());
        }
        Ok(())
    }
    fn execute(&mut self, image: &dyn Guest) -> Result<Submit> {
        self.recall_commands()?;
        let list = &self.lists[&self.current];
        let allocator = list.allocator;
        let pool = self.allocators.get(&allocator).map(|p| p.generation);
        if self.recording || list.invalid || pool != Some(list.generation) {
            return Err(format!(
                "stale or open D3D12 command list open={} invalid={} generation={} allocator={pool:?}",
                self.recording, list.invalid, list.generation
            ));
        }
        if self.commands.is_empty() {
            return Ok(Submit::Empty);
        }
        let target = self.target();
        #[cfg(feature = "lab")]
        let storage = list.storage;
        let rendering = self.recorded_target != 0;
        if rendering {
            let refused = self.swap.queued() && !self.local_lists();
            if target.refs == 0 || refused || self.recorded_target != target.address {
                self.check_back_buffer(self.recorded_target)?;
                return Err("invalid D3D12 execution state".into());
            }
        }
        let mut timings = stats::Timings::start();
        if rendering {
            self.draw_back_buffer()?;
        }
        self.prepare_frame()?;
        if let Some(t) = &mut timings {
            t.completed();
        }
        #[cfg(not(feature = "apk"))]
        self.swap.record_capture(&self.commands);
        #[cfg(feature = "lab")]
        if let Some(remote) = self.swap.remote.as_mut()
            && remote.requires_display(&self.commands, rendering, storage)?
        {
            self.pending = remote.execute(
                &mut self.pipeline,
                lab::Resources {
                    image: image.image()?,
                    display: [self.texture.width, self.texture.height],
                    memory: &mut self.memory,
                    uploads: &self.uploads,
                    roots: &self.roots,
                    surfaces: &mut self.surfaces,
                },
                &self.commands,
                self.state,
                rendering,
            )?;
            self.state = PRESENT;
            if self.pending {
                self.pending_allocator = allocator;
                self.submission.add(allocator);
            }
            return Ok(if self.pending {
                Submit::Remote
            } else {
                Submit::Empty
            });
        }
        let mut commands = std::mem::take(&mut self.commands);
        let moves = pipeline::gather(&mut commands, &self.surfaces, &self.roots, image);
        let result = self.execute_timed(image, &commands, timings.as_mut());
        moves.undo(&mut commands);
        self.commands = commands;
        let submitted = result?;
        if let Some(t) = timings {
            t.report(self);
        }
        Ok(self.executed(allocator, rendering, submitted))
    }

    /// What a list that just ran needs to reach the device.
    fn executed(&mut self, allocator: u64, rendering: bool, submitted: bool) -> Submit {
        let op = if self.hands_over(rendering) {
            Submit::Swap
        } else if submitted {
            self.buffer_only = !rendering && (self.buffer_only || !self.open);
            Submit::Queue(rendering)
        } else {
            return Submit::Empty;
        };
        // A local group becomes pending once all its lists have been recorded.
        self.pending_allocator = allocator;
        self.submission.add(allocator);
        op
    }
    fn execute_batch(&mut self, image: &dyn Guest, commands: &[Command]) -> Result<bool> {
        self.execute_timed(image, commands, None)
    }
    fn execute_timed(
        &mut self,
        image: &dyn Guest,
        commands: &[Command],
        timings: Option<&mut stats::Timings>,
    ) -> Result<bool> {
        let mut place = Place::default();
        self.execute_until(image, commands, &mut place, timings, &|| false)?;
        Ok(place.submitted)
    }
    /// Runs commands from `place` on, until the end or until `stop` asks for the
    /// device between two of them. Returns whether it reached the end.
    fn execute_until(
        &mut self,
        image: &dyn Guest,
        commands: &[Command],
        place: &mut Place,
        mut timings: Option<&mut stats::Timings>,
        stop: &dyn Fn() -> bool,
    ) -> Result<bool> {
        loop {
            match self.execute_from(image, commands, place, timings.take(), stop) {
                // A survey names the failed command and goes on with the next one.
                Err(cause) if place.next != 0 && !imports::ends_device(&cause) => {
                    imports::skip("D3D12 execution", cause)?;
                    self.leave_back_buffer(&commands[place.next - 1..place.next]);
                }
                result => return result,
            }
        }
    }
    /// The back buffer goes to the state in which skipped commands would leave it, or no later list could use it.
    fn leave_back_buffer(&mut self, skipped: &[Command]) {
        for command in skipped {
            if let Command::Barrier { after, .. } = *command {
                self.state = after;
            }
        }
    }
    fn execute_from(
        &mut self,
        image: &dyn Guest,
        commands: &[Command],
        place: &mut Place,
        timings: Option<&mut stats::Timings>,
        stop: &dyn Fn() -> bool,
    ) -> Result<bool> {
        let Place {
            next,
            submitted,
            skip,
            ahead,
        } = place;
        let mut steps = queue::producer::commands();
        if ahead.is_none() {
            steps.next("step-upload", 0);
            if !self.pipeline.empty() {
                self.pipeline
                    .upload(self.raw, image, &self.uploads, commands)?;
            }
            if let Some(t) = timings {
                t.uploaded();
            }
            steps.next("step-tiles", 0);
            *submitted = self.sync_tiles12(false)?;
            steps.next("step-begin", 0);
            // Buffers decay between lists, which also makes earlier heap writes visible.
            self.pipeline.begin();
            vk(
                unsafe { black_resident_barrier12(self.raw, 1, 1) },
                "heap write barrier",
            )?;
            *submitted |= self.resolved.settle(self.raw, commands, &self.surfaces)?;
        }
        let ahead = ahead.get_or_insert_with(|| pipeline::PassAhead::new(self.raw, commands));
        let mut samples = self.pipeline.prepare(&self.roots, image, &self.uploads);
        for (at, cmd) in commands.iter().enumerate().skip(*next) {
            if stop() {
                return Ok(false);
            }
            *next = at + 1;
            steps.next(cmd.name(), at as u64);
            ahead.before(commands, at, &self.surfaces);
            fetch::ahead(commands, at, image);
            samples.counting = self.queries.running();
            if samples.counting && !*skip {
                self.queries.before_draw(cmd)?;
            }
            let draws = matches!(
                cmd,
                Command::Draw(_)
                    | Command::Surface(surfaces::Operation {
                        action: surfaces::Action::Draw(_),
                        ..
                    })
            );
            if !draws {
                samples.end_draw_run();
            }
            if cmd.suppressed(*skip) {
                continue;
            }
            if cmd.orders() {
                vk(
                    unsafe {
                        black_resident_barrier12(
                            self.raw,
                            i32::from(cmd.ends_writes()),
                            i32::from(cmd.ends_reads()),
                        )
                    },
                    "heap write barrier",
                )?;
            }
            let prepared;
            let cmd = if let Command::Indirect(batch) = cmd {
                prepared = batch.prepare(self.raw, &mut self.memory, image)?;
                prepared.as_ref().map_or(cmd, |gpu| gpu.command)
            } else {
                cmd
            };
            match *cmd {
                Command::Predicate(ref predicate) => {
                    // EQUAL_ZERO suppresses the command when all 64 bits are zero.
                    // Snapshot at SetPredication, including earlier GPU writes.
                    *skip = if let Some((slice, invert)) = predicate {
                        let split = self.queries.running() && slice.local(&self.memory);
                        if split {
                            self.queries.pause()?;
                        }
                        let data = slice.arguments(self.raw, &mut self.memory, image)?;
                        *submitted |= matches!(data, std::borrow::Cow::Owned(_));
                        samples.transition();
                        data.iter().all(|&v| v == 0) ^ *invert
                    } else {
                        false
                    };
                }
                Command::Barrier { before, after } if self.state == before => self.state = after,
                Command::Alias(ref keys) => {
                    self.switch_alias(keys)?;
                    samples = self.pipeline.prepare(&self.roots, image, &self.uploads);
                    *submitted = true;
                }
                Command::GlobalUav => {
                    vk(
                        unsafe { black_gpu_global_uav12(self.raw) },
                        "global UAV barrier",
                    )?;
                    *submitted = true;
                }
                Command::Dispatch(ref dispatch) => {
                    dispatch.execute(
                        self.raw,
                        &mut self.surfaces,
                        #[cfg(feature = "lab")]
                        self.swap.remote.as_deref_mut(),
                        &mut samples,
                        &mut self.memory,
                    )?;
                    *submitted = true;
                }
                Command::Draw(ref call) if call.attachmentless() || self.state == RENDER_TARGET => {
                    call.execute(
                        self.raw,
                        &mut self.memory,
                        std::ptr::null_mut(),
                        &self.surfaces,
                        &mut samples,
                    )?;
                    *submitted = true;
                }
                Command::Rects(ref r) => {
                    r.execute(self.raw, &self.surfaces, self.state, commands.get(at + 1))?;
                    *submitted = true;
                }
                Command::Clear(ref color) if self.state == RENDER_TARGET => {
                    vk(
                        unsafe { black_gpu_clear(self.raw, color.as_ptr()) },
                        "clear",
                    )?;
                    *submitted = true;
                }
                Command::Tiles(ref tiles) => {
                    self.execute_tiles(tiles, image)?;
                    samples = self.pipeline.prepare(&self.roots, image, &self.uploads);
                    *submitted = true;
                }
                Command::Region(ref region) => {
                    region.execute(self, image)?;
                    samples = self.pipeline.prepare(&self.roots, image, &self.uploads);
                    *submitted = true;
                }
                Command::Indirect(ref batch) => {
                    *submitted |= self.execute_indirect(batch, image)?;
                    samples = self.pipeline.prepare(&self.roots, image, &self.uploads);
                }
                Command::Query(ref op) => {
                    *submitted |= self.queries.execute(op, &mut self.memory)?;
                    samples.transition();
                }
                Command::Memory(ref op) => {
                    *submitted |= self.memory.execute(
                        self.raw,
                        image,
                        op,
                        self.state,
                        std::ptr::null_mut(),
                    )?;
                }
                Command::Resolve(ref op) => {
                    let hints = self.resolved.hints(commands, at, &self.surfaces);
                    let dropped = op.execute(self.raw, &self.surfaces, self.state, &hints)?;
                    self.resolved
                        .ran(self.raw, op, &hints, dropped, &self.surfaces);
                    samples.transition();
                    *submitted = true;
                }
                Command::Upscale(ref op) => {
                    op.execute(self.raw, &self.surfaces)?;
                    samples.transition();
                    *submitted = true;
                }
                Command::Surface(ref op) => {
                    *submitted |= op.execute(
                        self.raw,
                        image,
                        &mut self.surfaces,
                        &mut self.memory,
                        &mut samples,
                    )?;
                }
                _ => return Err("D3D12 resource state mismatch".into()),
            }
            // The device may need what is recorded before this list ends.
            let left = commands.len() - *next;
            if *submitted
                && (!draws || crate::trial::on(crate::trial::PARTS))
                && left != 0
                && !self.queries.running()
                && self.queue.cuts(self.raw, left)
            {
                self.cut_list(left)?;
                self.pipeline.begin();
                samples = self.pipeline.prepare(&self.roots, image, &self.uploads);
            }
        }
        if *submitted {
            self.sync_tiles12(true)?;
        }
        Ok(true)
    }
    fn complete(&mut self, wait: bool) -> Result<()> {
        if self.queue.interrupted() {
            // This batch still gets the rest of a list.
            self.queue.wants_flush();
            return if wait {
                Err("D3D12 wait inside a submission".into())
            } else {
                Ok(())
            };
        }
        if self.pending {
            self.flush_open()?;
            self.retire_prior(wait)?;
            if !wait && self.groups.prior.active() {
                return Ok(());
            }
            let code = if self.buffer_only {
                unsafe { black_gpu_complete(self.raw, i32::from(wait)) }
            } else {
                self.swap.complete(self.raw, wait, &mut self.memory)?
            };
            if !wait && code == 1 {
                return Ok(());
            }
            vk(code, "fence")?;
            self.retire_submission();
            return Ok(());
        }
        self.retire_prior(wait)
    }
}

impl System {
    #[cfg(all(target_os = "android", feature = "apk"))]
    pub(crate) fn d3d12_target(&self) -> *mut c_void {
        self.gpu12.raw
    }

    fn child12(&mut self, image: &mut Image, kind: Kind, iid: u64, out: u64) -> Result<u64> {
        let p = image.offset(iid, 16)?;
        if !kind.supports(u128::from_le_bytes(
            image.mem[p..p + 16].try_into().unwrap(),
        )) {
            return Err(format!("unsupported D3D12 {kind:?} IID"));
        }
        if self.gpu12.tables[kind as usize] == 0 {
            self.create12(image, kind, iid, out)?;
            let template = image.read64(out)?;
            self.gpu12.tables[kind as usize] = image.read64(template)?;
            self.gpu12.objects[kind as usize] = Object::default();
        }
        let addr = self.alloc(image, 8)?;
        self.gpu12.directory.admit(addr, kind);
        image.put64(addr, self.gpu12.tables[kind as usize])?;
        image.put64(out, addr)?;
        Ok(addr)
    }
    fn create12(&mut self, image: &mut Image, kind: Kind, iid: u64, out: u64) -> Result<()> {
        let p = image.offset(iid, 16)?;
        let requested = u128::from_le_bytes(image.mem[p..p + 16].try_into().unwrap());
        if !kind.supports(requested) || self.gpu12.objects[kind as usize].address != 0 {
            return Err(format!(
                "unsupported D3D12 {kind:?} interface or count ({requested:032x})"
            ));
        }
        let obj = self.object12(image, kind)?;
        image.put64(out, obj.address)?;
        self.gpu12.objects[kind as usize] = obj;
        Ok(())
    }
    fn object12(&mut self, image: &mut Image, kind: Kind) -> Result<Object> {
        let methods = kind.methods();
        let count = match kind {
            Device => 79,
            Queue => 19,
            Allocator => 9,
            List => 81,
            Heap => 11,
            Fence => 12,
            MemoryHeap => 10,
            Indirect | QueryHeap => 8,
            Target | Resource => 17,
        };
        let ptr = self.alloc(image, (count + 1) * 8)?;
        image.put64(ptr, ptr + 8)?;
        let module = self.module("d3d12.dll").ok_or("D3D12 module missing")?;
        let fallback = self.resolve(image, module, "Unsupported".to_string())?;
        for slot in 0..count {
            image.put64(ptr + 8 + slot * 8, fallback)?;
        }
        let parent = (kind != Device).then_some((7, "GetDevice", Status));
        let methods = methods.iter().chain(OBJECT_METHODS).chain(&parent);
        self.fill_methods(image, "d3d12.dll", ptr + 8, methods)?;
        Ok(Object {
            address: ptr,
            refs: 1,
        })
    }
    fn resource12(&mut self, image: &mut Image, cpu: &Cpu, extended: bool) -> Result<u64> {
        let args = ResourceArgs::read(image, cpu, extended)?;
        if extended && image.read64(cpu.gpr[4] + 56)? != 0 {
            return device::reject(image, args.out, 0x887a0004);
        }
        self.committed12(image, cpu, args)
    }
    fn committed12(&mut self, image: &mut Image, cpu: &Cpu, args: ResourceArgs) -> Result<u64> {
        let ResourceArgs {
            state, clear, out, ..
        } = args;
        if cpu.gpr[2] == 0 || cpu.gpr[9] == 0 {
            return device::reject(image, out, dxgi::INVALID_ARG);
        }
        let desc = words::<13>(image, cpu.gpr[9])?;
        if self.graphics_log != 0 {
            self.graphics_log -= 1;
            eprintln!(
                "compat D3D12 committed state={state:x} clear={} desc={desc:x?}",
                clear != 0
            );
        }
        if desc[0] == 1 {
            let result = self.allocate12(image, cpu, false, desc, args)?;
            if (result as i32) < 0 && self.rejected_buffers != 0 {
                self.rejected_buffers -= 1;
                let props = words::<5>(image, cpu.gpr[2]).ok();
                let flags = cpu.gpr[8] as u32;
                eprintln!(
                    "compat D3D12 buffer rejected status={result:#x} props={props:x?} flags={flags:#x} state={state:#x} desc={desc:x?}"
                );
            }
            return Ok(result);
        }
        let [heap, page, pool, creation, visible] = words(image, cpu.gpr[2])?;
        let heap_flags = cpu.gpr[8] as u32;
        if memory::heap_type(heap, page, pool) != Some(1)
            || heap_flags & !0x1000 != 0
            || creation > 1
            || visible > 1
        {
            if out != 0 {
                image.put64(out, 0)?;
            }
            return Ok(0x80070057);
        }
        self.create_surface12(
            image,
            args,
            desc,
            [1, page, pool, creation, visible],
            heap_flags,
            None,
        )
    }
    pub(super) fn d3d12(&mut self, method: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let _call = delivery::dispatcher(
            method,
            image.tid,
            || image.read64(cpu.gpr[4]).unwrap_or(0),
            &cpu.gpr,
        );
        self.reclaim12()?;
        self.refused12(cpu, image)?;
        if let Some(answer) = self.gpu12.refuses(method, cpu.gpr[1]) {
            return Ok(answer);
        }
        let start = self.gpu12.swap.meter.start();
        let creation = stats::creation(method);
        let result = self.call12(method, cpu, image);
        if let Some(at) = creation {
            stats::created(&self.gpu12, at, method, &result);
        }
        self.gpu12
            .memory
            .discard_prepared(self.gpu12.raw, image.tid);
        self.gpu12.swap.meter.charge(start);
        result
    }

    fn call12(&mut self, method: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        // A swap chain that ended took its reference without this.
        if self.gpu12.objects[Device as usize].refs == 0 {
            self.gpu12.publish_device();
        }
        if matches!(method, "AddRef" | "Release") {
            for _ in 0..self.gpu12.directory.referred(cpu.gpr[1]) {
                self.dispatch12("AddRef", cpu, image)?;
            }
        }
        if !self.gpu12.list_call(cpu.gpr[1]) && self.gpu12.stops(method, cpu, image) {
            self.join_graphics(true)?;
            self.run_queue12(image)?;
        }
        if !self.gpu12.list_call(cpu.gpr[1])
            || !matches!(method, "Close" | "ResetList" | "ListType")
        {
            self.join_graphics(true)?;
            while self.gpu12.held.is_empty()
                && let Some(id) = self.gpu12.queue.spent()
            {
                let mut end = Cpu::default();
                end.gpr[1] = id;
                self.answer12("Release", &end, image)?;
            }
            while let Some(id) = self.gpu12.parted() {
                let mut end = Cpu::default();
                end.gpr[1] = id;
                if !self.gpu12.puts_off("Release", id) {
                    self.answer12("Release", &end, image)?;
                }
            }
        }
        if self.gpu12.puts_off(method, cpu.gpr[1]) {
            self.gpu12.directory.disown(cpu.gpr[1]);
            self.gpu12.publish_device();
            return Ok(0);
        }
        self.answer12(method, cpu, image)
    }

    fn answer12(&mut self, method: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let this = cpu.gpr[1];
        let records = Method::parse(method).is_some();
        // The program may have closed lists that nobody has taken yet.
        self.gpu12.drain_closed()?;
        if records {
            self.gpu12.adopt(this)?;
        } else if method == "Release" && self.gpu12.ends(this) {
            self.gpu12.adopt_all(this)?;
        }
        if !self.gpu12.held.is_empty()
            && let Some(result) = self.hold12(method, cpu, image)?
        {
            return Ok(result);
        }
        let result = self.dispatch12(method, cpu, image).inspect_err(|_| {
            if self.guest_debug
                && self.gpu12.is(Device, cpu.gpr[1])
                && let Some(slot) = device_slot(method)
            {
                eprintln!("compat D3D12 Device slot={slot} method={method}");
            }
        })?;
        if !self.gpu12.held.is_empty() {
            self.release12(image)?;
        }
        let g = &mut self.gpu12;
        if records {
            g.show(this);
        }
        let settled = g.settled();
        g.memory.publish_readbacks(g.raw, image, settled)?;
        self.attend12(image)?;
        self.gpu12.publish_answer(method, cpu.gpr[1]);
        if matches!(method, "AddRef" | "Release") {
            self.gpu12.publish_references(cpu.gpr[1], result);
        }
        self.gpu12.publish_device();
        if method == "Release" && result == 0 {
            self.gpu12.directory.forget(cpu.gpr[1]);
            self.clear_graphics_data(image, cpu.gpr[1])?;
            let device = self.gpu12.objects[Device as usize];
            if device.refs == 0 && device.address != 0 && device.address != cpu.gpr[1] {
                self.clear_graphics_data(image, device.address)?;
            }
        }
        Ok(result)
    }

    /// Signals a fence after all that the device has.
    fn signal12(&mut self, fence: u64, value: u64, image: &mut Image) -> Result<()> {
        delivery::event(Mark::Signal, image.tid.into(), fence, value);
        let g = &mut self.gpu12;
        if !g.direct_signal(fence, value)? {
            g.complete(true)?;
            let settled = g.settled();
            g.memory.publish_readbacks(g.raw, image, settled)?;
            if let Some(fence) = g.fences.get_mut(&fence) {
                fence.publish(value, &mut self.sync);
            }
        }
        self.gpu12.meet_waits();
        Ok(())
    }

    fn dispatch12(&mut self, method: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let object = cpu.gpr[1];
        if object != self.gpu12.current && self.gpu12.lists.contains_key(&object) {
            self.gpu12.select_list(object);
        }
        if let Some(op) = Method::parse(method)
            && self.gpu12.record_inner(op, cpu, image)?
        {
            return Ok(0);
        }
        match method {
            "SetName" | "GetPrivateData" | "SetPrivateData" | "SetPrivateDataInterface" => {
                if method == "SetPrivateDataInterface" {
                    self.gpu12.directory.tie(object);
                }
                return self.graphics_data(method, cpu, image);
            }
            "GetProtectedResourceSession" => return device::reject(image, cpu.gpr[8], 0x80004001),
            // Only default-heap textures and buffers exist. Neither permits CPU texture transfers.
            "WriteToSubresource" | "ReadFromSubresource" => return Ok(dxgi::INVALID_ARG),
            "GetDesc1" => {
                let dst = cpu.gpr[2];
                image.writable(dst, 64)?;
                self.dispatch12("GetDesc", cpu, image)?;
                swap::write(image, dst + 52, &[0; 3])?;
                return Ok(dst);
            }
            _ => {}
        }
        if object >> 63 == 0
            && object != self.gpu12.current
            && self.gpu12.surfaces.contains_key(&object)
        {
            return self.surface_call12(method, cpu, image);
        }
        if let Some(index) = self.gpu12.swap.index(object) {
            let result = self.gpu12.buffer_call12(index, method, cpu, image)?;
            if method == "QueryInterface" {
                let refs = self.gpu12.swap.references(index);
                self.gpu12.publish_references(object, refs);
            }
            return Ok(result);
        }
        if matches!(
            method,
            "D3D12SerializeRootSignature"
                | "D3D12SerializeVersionedRootSignature"
                | "D3D12CreateRootSignatureDeserializer"
                | "D3D12CreateVersionedRootSignatureDeserializer"
                | "CreatePipelineLibrary"
                | "CreatePipelineState"
                | "CreateGraphicsPipelineState"
                | "CreateComputePipelineState"
                | "CreateRootSignature"
                | "GetGPUVirtualAddress"
                | "CreateDescriptorHeap"
                | "GetDescriptorHandleIncrementSize"
                | "CreateConstantBufferView"
                | "CreateShaderResourceView"
                | "CreateUnorderedAccessView"
                | "CreateSampler"
                | "CopyDescriptors"
                | "CopyDescriptorsSimple"
        ) || (matches!(
            method,
            "QueryInterface"
                | "AddRef"
                | "Release"
                | "GetBufferPointer"
                | "GetBufferSize"
                | "GetRootSignatureDesc"
                | "GetRootSignatureDescAtVersion"
                | "GetUnconvertedRootSignatureDesc"
                | "StorePipeline"
                | "LoadGraphicsPipeline"
                | "LoadComputePipeline"
                | "GetSerializedSize"
                | "Serialize"
                | "LoadPipeline"
                | "GetCachedBlob"
                | "GetDevice"
                | "GetDesc"
                | "GetCPUDescriptorHandleForHeapStart"
                | "GetGPUDescriptorHandleForHeapStart"
        ) && self.gpu12.roots.owns(object))
        {
            return self.root_call(method, cpu, image);
        }
        let [this, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4];
        let g = &mut self.gpu12;
        match method {
            "D3D12CreateDevice" | "#101" => return self.device12(image, this, b as u32, c, d),
            "QueryInterface" | "GetDevice" => {
                if b == 0 || c == 0 {
                    return Ok(0x80004003);
                }
                let p = image.offset(b, 16)?;
                let id = u128::from_le_bytes(image.mem[p..p + 16].try_into().unwrap());
                image.put64(c, 0)?;
                let kind = [
                    Device, Queue, Allocator, List, Heap, Fence, Target, MemoryHeap, Resource,
                    Indirect, QueryHeap,
                ]
                .into_iter()
                .find(|&k| g.is(k, this))
                .ok_or("unknown D3D12 interface")?;
                let requested = if method == "GetDevice" { Device } else { kind };
                if !requested.supports(id) {
                    return Ok(0x80004002);
                }
                if requested == Device {
                    let obj = &mut g.objects[Device as usize];
                    image.put64(c, obj.address)?;
                    obj.refs = obj.refs.checked_add(1).ok_or("D3D12 reference overflow")?;
                } else {
                    image.put64(c, this)?;
                    self.call12("AddRef", cpu, image)?;
                }
            }
            "CheckFeatureSupport" if g.is(Device, this) => {
                return Ok(g.check_feature(image, b as u32, c, d as u32));
            }
            "GetDeviceRemovedReason" if g.is(Device, this) => {
                if g.removed {
                    return Ok(0x887a0005);
                }
                return Ok(match unsafe { black_gpu_device_status(g.raw) } {
                    0 | 1 => 0,
                    -4 => 0x887a0005,
                    _ => 0x887a0020,
                });
            }
            "GetAdapterLuid" if g.is(Device, this) => {
                image.put64(b, u64::from(g.capabilities.index) + 1)?;
                return Ok(b);
            }
            "GetNodeCount" if g.is(Device, this) => return Ok(1),
            "CreateCommandSignature" if g.is(Device, this) => {
                return self.create_signature12(image, cpu);
            }
            "CreateCommandQueue" if g.is(Device, this) => {
                let mut desc = if b == 0 {
                    [u32::MAX; 4]
                } else {
                    words::<4>(image, b)?
                };
                let valid = matches!(desc, [0 | 2 | 3, 0 | 100, 0 | 1, 0 | 1]);
                // GetDesc names the only node even if the program did not.
                desc[3] = 1;
                if let Some(hr) = Queue.validate_child(image, c, d, valid)? {
                    return Ok(hr);
                }
                if self.graphics_log != 0 {
                    self.graphics_log -= 1;
                    eprintln!(
                        "compat D3D12 command queue type={} priority={} flags={}",
                        desc[0], desc[1], desc[2]
                    );
                }
                let address = self.command_child(image, Queue, c, d)?;
                let (home, bytes) = Default::default();
                (self.gpu12.directory).describe(address, &desc, home, bytes);
                self.gpu12.submitter.get_or_insert(image.tid);
                self.gpu12
                    .queues
                    .insert(address, (Object { address, refs: 1 }, desc));
            }
            "SetMarker" | "BeginEvent" | "EndEvent" if g.is(Queue, this) => {}
            "GetClockCalibration" if g.is(Queue, this) => {
                if b == 0 || c == 0 {
                    return Ok(dxgi::INVALID_ARG);
                }
                // The host clock is the one of QueryPerformanceCounter.
                let raw = g.raw;
                let before = self.counter();
                let mut ticks = 0u64;
                if unsafe { black_gpu_now12(raw, &mut ticks) } != 0 {
                    return Ok(0x887a0004);
                }
                let after = self.counter();
                image.put64(b, ticks)?;
                image.put64(c, before + (after - before) / 2)?;
            }
            "GetTimestampFrequency" if g.is(Queue, this) => {
                if b == 0 {
                    return Ok(dxgi::INVALID_ARG);
                }
                let hz = unsafe { black_gpu_tick_hz11(g.raw) };
                if hz == 0 {
                    return Ok(0x887a0004);
                }
                image.put64(b, hz)?;
            }
            "QueueDesc" if g.is(Queue, this) => {
                for (i, v) in g.queues[&this].1.into_iter().enumerate() {
                    put32(image, b + i as u64 * 4, v)?;
                }
                return Ok(b);
            }
            "QueueWait" if g.is(Queue, this) && g.fences.contains_key(&b) => {
                if g.fences[&b].progress.completed() < c {
                    if g.fences[&b].queued.is_some_and(|v| v >= c) {
                        // All logical queues submit to the same ordered VkQueue.
                        if g.local_lists() {
                            return Ok(0);
                        }
                        g.complete(true)?;
                    }
                    if g.fences[&b].progress.completed() < c && !g.hold(this, b, c) {
                        return Err("D3D12 queue waits on a future signal".into());
                    }
                }
            }
            "AddRef" | "Release" if g.is(Queue, this) => {
                let obj = &mut g.queues.get_mut(&this).unwrap().0;
                obj.refs = if method == "AddRef" {
                    obj.refs
                        .checked_add(1)
                        .ok_or("D3D12 queue refcount overflow")?
                } else {
                    obj.refs - 1
                };
                let refs = obj.refs;
                if refs == 0 {
                    g.queues.remove(&this);
                    g.forget_queue(this);
                    self.release_command_child(this)?;
                }
                return Ok(refs.into());
            }
            "CreateCommandAllocator" if g.is(Device, this) => {
                let valid = b as u32 <= 3;
                if let Some(hr) = Allocator.validate_child(image, c, d, valid)? {
                    return Ok(hr);
                }
                let a = self.command_child(image, Allocator, c, d)?;
                let g = &mut self.gpu12;
                g.serial += 1;
                g.allocators.insert(
                    a,
                    Pool {
                        kind: b as u32,
                        refs: 1,
                        generation: g.serial,
                        ..Default::default()
                    },
                );
                g.announce_pool(a);
            }
            "EnumerateMetaCommands" if g.is(Device, this) => {
                if b == 0 {
                    return Ok(dxgi::INVALID_ARG);
                }
                put32(image, b, 0)?;
            }
            "CreateCommandList1" if g.is(Device, this) => {
                let iid = image.read64(sp + 40)?;
                let out = image.read64(sp + 48)?;
                let valid = b as u32 <= 1 && c as u32 <= 3 && d as u32 == 0;
                if let Some(hr) = List.validate_child(image, iid, out, valid)? {
                    return Ok(hr);
                }
                let addr = self.command_child(image, List, iid, out)?;
                self.gpu12.lists.insert(
                    addr,
                    CommandList {
                        creation: delivery::event(
                            Mark::Create,
                            addr,
                            image.tid.into(),
                            u64::from(c as u32),
                        ),
                        kind: c as u32,
                        refs: 1,
                        ..Default::default()
                    },
                );
                self.gpu12.announce_list(addr);
            }
            "CreateCommandList" if g.is(Device, this) => {
                let pso = image.read64(sp + 40)?;
                let iid = image.read64(sp + 48)?;
                let out = image.read64(sp + 56)?;
                let valid = b as u32 <= 1
                    && g.allocators
                        .get(&d)
                        .is_some_and(|a| a.free() && a.kind == c as u32)
                    && (pso == 0 || g.roots.pipeline(pso).is_ok());
                if let Some(hr) = List.validate_child(image, iid, out, valid)? {
                    return Ok(hr);
                }
                let addr = self.command_child(image, List, iid, out)?;
                let g = &mut self.gpu12;
                g.lists.insert(
                    addr,
                    CommandList {
                        creation: delivery::event(
                            Mark::Create,
                            addr,
                            image.tid.into(),
                            u64::from(c as u32),
                        ),
                        kind: c as u32,
                        refs: 1,
                        ..Default::default()
                    },
                );
                g.announce_list(addr);
                g.settle_pool(d)?;
                g.select_list(addr);
                g.reset_list(d, pso)?;
                g.show(addr);
            }
            "CreateDepthStencilView" if g.is(Device, this) && (b != 0 || c == 0) => {
                let handle = g.roots.dsv(d)?;
                g.surfaces
                    .get(&b)
                    .ok_or("missing D3D12 depth texture")?
                    .dsv(g.raw, image, c, handle)?;
                g.open_windows(batch_args::View::load(image, handle)?)?;
                g.learn_output(image, b, directory::Use::Depth, c, handle)?;
            }
            // A view of no resource. Draws and clears leave it alone.
            "CreateRenderTargetView" if g.is(Device, this) && b == 0 && c != 0 => {
                let handle = g.roots.rtv(d)?;
                swap::write(image, handle, &[0; 16])?;
            }
            "CreateDepthStencilView" if g.is(Device, this) && b == 0 && c != 0 => {
                let handle = g.roots.dsv(d)?;
                swap::write(image, handle, &[0; 16])?;
            }
            "CreateRenderTargetView" if g.is(Device, this) && g.surfaces.contains_key(&b) => {
                let handle = g.roots.rtv(d)?;
                let resource = &g.surfaces[&b];
                if resource.layers > 1 {
                    let (fmt, layer, count) = if c == 0 {
                        (0, 0, resource.layers)
                    } else {
                        match words::<6>(image, c)? {
                            [fmt, 4, 0, 0, ..] if resource.desc[9] == 1 => (fmt, 0, 1),
                            [fmt, 5, 0, layer, count, 0] if resource.desc[9] == 1 => {
                                (fmt, layer, count)
                            }
                            [fmt, 6, ..] if resource.desc[9] > 1 => (fmt, 0, 1),
                            [fmt, 7, layer, count, ..] if resource.desc[9] > 1 => {
                                (fmt, layer, count)
                            }
                            view => {
                                return Err(format!(
                                    "invalid D3D12 array RTV {view:x?} desc={:?} layers={}",
                                    resource.desc, resource.layers
                                ));
                            }
                        }
                    };
                    let id = resource.layer_handle(layer)?;
                    let count = if count == u32::MAX {
                        resource.layers - layer
                    } else {
                        count
                    };
                    if count == 0 || count > resource.layers - layer {
                        return Err(format!(
                            "unsupported layered D3D12 RTV first={layer} count={count}"
                        ));
                    }
                    if count == 1 {
                        g.surfaces[&id].write_rtv(g.raw, image, fmt, handle)?;
                    } else {
                        resource.write_rtv(g.raw, image, fmt, handle)?;
                        put32(image, handle + 20, layer)?;
                        put32(image, handle + 24, count)?;
                    }
                } else {
                    resource.rtv(g.raw, image, c, handle)?;
                    g.open_windows(batch_args::View::load(image, handle)?)?;
                }
                g.learn_output(image, b, directory::Use::Color, c, handle)?;
            }
            "CreateRenderTargetView"
                if g.is(Device, this)
                    && (g.is(Target, b) || g.swap.index(b).is_some())
                    && g.texture.render_target =>
            {
                if c != 0 {
                    let desc = words::<6>(image, c)?;
                    if (desc[0] != 0 && desc[0] != g.swap.format())
                        || !matches!(desc, [_, 4, 0, 0, ..] | [_, 5, 0, 0, 1 | u32::MAX, 0])
                    {
                        return Err(format!("Unsupported D3D12 render target view {desc:x?}"));
                    }
                }
                g.roots.rtv(d)?;
                image.put64(d, b)?;
            }
            "GetResourceAllocationInfo"
            | "GetResourceAllocationInfo1"
            | "GetResourceAllocationInfo2"
                if g.is(Device, this) =>
            {
                return layout::allocation_info(image, cpu, method, g.raw);
            }
            "CreateReservedResource" | "CreateReservedResource1" if g.is(Device, this) => {
                let extra = if method.ends_with('1') { 8 } else { 0 };
                let args = ResourceArgs {
                    state: c as u32,
                    clear: d,
                    iid: image.read64(sp + 40 + extra)?,
                    out: image.read64(sp + 48 + extra)?,
                };
                if extra != 0 && image.read64(sp + 40)? != 0 {
                    return device::reject(image, args.out, 0x887a0004);
                }
                return self.reserved12(image, cpu, words(image, b)?, args);
            }
            "GetResourceTiling" if g.is(Device, this) => return g.tiling12(image, cpu),
            "UpdateTileMappings" | "CopyTileMappings" if g.is(Queue, this) => {
                return self.tile_mappings12(image, cpu, method == "CopyTileMappings");
            }
            "CreateHeap1" if g.is(Device, this) && c == 0 => {
                return self.heap12(image, b, d, image.read64(sp + 40)?);
            }
            "CreateHeap" if g.is(Device, this) => return self.heap12(image, b, c, d),
            "CreateQueryHeap" if g.is(Device, this) => {
                return self.create_query_heap12(image, b, c, d);
            }
            "CreatePlacedResource" | "CreatePlacedResource1" if g.is(Device, this) => {
                return self.placed12(image, cpu, ResourceArgs::read(image, cpu, false)?);
            }
            "CreateCommittedResource" | "CreateCommittedResource1" | "CreateCommittedResource2"
                if g.is(Device, this) =>
            {
                return self.resource12(image, cpu, method != "CreateCommittedResource");
            }
            "GetCopyableFootprints" | "GetCopyableFootprints1" if g.is(Device, this) => {
                layout::footprints(image, cpu)?
            }
            "CreateFence" if g.is(Device, this) => {
                let out = image.read64(sp + 40)?;
                let flags = c as u32;
                if let Some(hr) = Fence.validate_child(image, d, out, flags & !7 == 0)? {
                    return Ok(hr);
                }
                if flags & 3 != 0 {
                    return Ok(0x887a0004);
                }
                if g.fences.len() >= 4096 {
                    return Ok(0x8007000e);
                }
                let addr = self.command_child(image, Fence, d, out)?;
                let value = if self.gpu12.removed { u64::MAX } else { b };
                self.gpu12.fences.insert(
                    addr,
                    Timeline {
                        flags,
                        refs: 1,
                        queued: None,
                        progress: directory::Progress::at(value),
                        events: Vec::new(),
                    },
                );
                self.gpu12.enroll_fence(addr);
            }
            "ListType" if g.is(List, this) => return Ok(g.lists[&this].kind.into()),
            "Close" if g.is(List, this) && (g.in_pass() || g.lists[&this].occlusion.is_some()) => {
                return Ok(dxgi::INVALID_ARG);
            }
            "Close" if g.is(List, this) && !g.recording => return Ok(0x80004005),
            "Close" if g.is(List, this) && g.recording => {
                g.close_recording(this)?;
                let list = g.lists.get_mut(&this).unwrap();
                if list.invalid {
                    return Ok(dxgi::INVALID_ARG);
                }
                let close = delivery::event(Mark::Close, this, image.tid.into(), list.allocator);
                list.accepted_close(this, close);
            }
            "ExecuteCommandLists" if g.is(Queue, this) && b as u32 == 0 => {}
            "ExecuteCommandLists" if g.is(Queue, this) && (1..=4096).contains(&(b as u32)) => {
                self.execute_lists12(image, this, b as u32, c, false)?;
            }
            "QueueSignal" if g.is(Queue, this) && g.fences.contains_key(&b) => {
                self.signal12(b, c, image)?;
            }
            "FenceSignal" if g.fences.contains_key(&this) => {
                g.fences.get_mut(&this).unwrap().publish(b, &mut self.sync);
                delivery::event(Mark::CpuSignal, 3, this, b);
                g.meet_waits();
            }
            "SetResidencyPriority" if g.is(Device, this) => {
                return Ok(g.residency_priority(image, b as u32, c, d));
            }
            "SetEventOnMultipleFenceCompletion" if g.is(Device, this) => {
                return self.fence_group(cpu, image);
            }
            "SetEventOnCompletion" if g.fences.contains_key(&this) => {
                if c != 0 && !self.sync.is_event(c) {
                    return Ok(dxgi::INVALID_ARG);
                }
                // The event wakes a thread that may read them at once.
                let settled = g.settled();
                g.memory.publish_readbacks(g.raw, image, settled)?;
                if c != 0 && self.arrives12() {
                    return self.expect12(this, b, c);
                }
                let g = &mut self.gpu12;
                if g.fences[&this].progress.completed() < b
                    && g.fences[&this].queued.is_some_and(|v| v >= b)
                {
                    g.wait_value(this, b)?;
                    let settled = g.settled();
                    g.memory.publish_readbacks(g.raw, image, settled)?;
                }
                let f = g.fences.get_mut(&this).unwrap();
                if f.progress.completed() >= b {
                    if c != 0 {
                        self.sync.signal(c, true);
                    }
                } else if !f.notify(b, c, &mut self.sync) {
                    return Ok(0x8007000e);
                }
            }
            "GetCreationFlags" if g.is(Fence, this) => return Ok(g.fences[&this].flags.into()),
            "GetCompletedValue" if g.fences.contains_key(&this) => {
                if g.fences[&this].queued.is_some() {
                    g.poll_fence(this)?;
                }
                return Ok(g.fences[&this].progress.current());
            }
            "AddRef" | "Release" if g.is(Indirect, this) => {
                return self.signature_ref12(this, method == "AddRef");
            }
            "AddRef" | "Release" if g.is(QueryHeap, this) => {
                return self.query_ref12(this, method == "AddRef");
            }
            "AddRef" | "Release" if g.fences.contains_key(&this) => {
                let f = g.fences.get_mut(&this).unwrap();
                let refs = if method == "AddRef" {
                    f.refs.checked_add(1).ok_or("fence reference overflow")?
                } else {
                    f.refs - 1
                };
                f.refs = refs;
                if refs == 0 {
                    if let Some(mut fence) = g.fences.remove(&this) {
                        g.forget_events(&fence);
                        // Whoever still waits for the fence goes on without it.
                        fence.publish(u64::MAX, &mut self.sync);
                        fence.arrive(true, &mut |event| self.sync.wake |= event.raise());
                    }
                    // Another fence can take the address.
                    g.groups.prior.forget(this);
                    g.meet_waits();
                    self.release_command_child(this)?;
                }
                return Ok(refs as u64);
            }
            "Map" | "Unmap" | "AddRef" | "Release" | "GetDesc" | "GetHeapProperties"
                if g.is(Resource, this) || g.is(MemoryHeap, this) =>
            {
                return self.memory_call12(method, cpu, image);
            }
            "ResetAllocator" if g.is(Allocator, this) => {
                if g.groups.prior.holds(this) {
                    g.retire_prior(false)?;
                    if g.groups.prior.holds(this) {
                        return Ok(0x80004005);
                    }
                }
                if g.pending_allocator == this || g.groups.uses_allocator(this) {
                    g.complete(false)?;
                    if g.pending {
                        return Ok(0x80004005);
                    }
                }
                // A queue that waits still has to run its lists.
                let held = !g.held.is_empty() && g.submission.contains(this);
                if held || !g.allocators[&this].free() {
                    return Ok(0x80004005);
                }
                g.settle_pool(this)?;
                g.serial += 1;
                g.allocators.get_mut(&this).unwrap().generation = g.serial;
            }
            "ResetList" if g.is(List, this) => {
                if g.recording {
                    return Ok(0x80004005);
                }
                if g.lists[&this].invalid || !g.is(Allocator, b) {
                    return Ok(dxgi::INVALID_ARG);
                }
                if !g.allocators[&b].free() || g.allocators[&b].kind != g.lists[&this].kind {
                    return Ok(dxgi::INVALID_ARG);
                }
                g.settle_pool(b)?;
                g.reset_list(b, c)?;
            }
            "AddRef" | "Release" if g.is(List, this) || g.is(Allocator, this) => {
                let is_list = g.is(List, this);
                if method == "Release" && is_list && g.lists[&this].refs == 1 {
                    g.adopt(this)?;
                } else if method == "Release" && !is_list && g.allocators[&this].refs == 1 {
                    g.adopt_pool(this)?;
                }
                let r = if is_list {
                    &mut g.lists.get_mut(&this).unwrap().refs
                } else {
                    &mut g.allocators.get_mut(&this).unwrap().refs
                };
                *r = if method == "AddRef" {
                    r.checked_add(1).ok_or("D3D12 reference overflow")?
                } else {
                    *r - 1
                };
                let refs = *r;
                if refs == 0 {
                    if is_list {
                        g.select_list(0);
                        let old = g.lists.remove(&this).unwrap();
                        old.slot.retire(this);
                        if let Some(pool) = g.allocators.get_mut(&old.allocator)
                            && pool.writer == this
                        {
                            pool.writer = 0
                        }
                        g.announce_list(this);
                    } else {
                        g.allocators.remove(&this).unwrap().bin.retire();
                        g.announce_pool(this);
                    }
                    self.release_command_child(this)?;
                }
                return Ok(u64::from(refs));
            }
            "AddRef" | "Release" => {
                let obj = g
                    .objects
                    .iter_mut()
                    .find(|o| o.address == this && o.refs > 0)
                    .ok_or("invalid D3D12 object")?;
                obj.refs = if method == "AddRef" {
                    obj.refs.checked_add(1).ok_or("D3D12 refcount overflow")?
                } else {
                    obj.refs - 1
                };
                let refs = obj.refs;
                if refs == 0 {
                    g.names.remove(&this);
                    g.memory.priorities.remove(&this);
                }
                // The program does not count the children that it has released.
                let late = if g.is(Device, this) { g.late() } else { 0 };
                return Ok(refs
                    .checked_sub(late)
                    .filter(|&n| n != 0)
                    .unwrap_or(refs)
                    .into());
            }
            _ => {
                if g.is(Device, this) {
                    return self.device_method12(method, cpu, image);
                }
                if let Some(err) = g.command_error(this, method) {
                    return Err(err);
                }
                return Err(format!(
                    "unsupported D3D12 call {method} or invalid arguments on {:?}",
                    [
                        Device, Queue, Allocator, List, Heap, Fence, Target, MemoryHeap, Resource,
                        Indirect, QueryHeap
                    ]
                    .into_iter()
                    .find(|&k| g.is(k, this))
                ));
            }
        }
        Ok(0)
    }
}

#[test]
fn upload_search_preserves_overlapping_ranges_after_slot_reuse() {
    let mut uploads = Uploads::default();
    let buffer = |handle, size| Buffer {
        handle,
        address: 0,
        size,
        srv_serial: None,
        home: None,
    };
    let first = uploads.add(1, buffer(1, 4096), 256);
    let short = uploads.add(2, buffer(2, 128), 512);
    assert_eq!(uploads.locate(512, 1, 256), Some((short, 0)));
    // The old hint at this address must not hide a later alias.
    let alias = uploads.add(3, buffer(3, 64), 512);
    assert_eq!(uploads.locate(512, 64, 256), Some((alias, 0)));
    assert_eq!(uploads.locate(512, 65, 256), Some((short, 0)));
    assert_eq!(uploads.locate(512, 129, 256), Some((first, 256)));
    assert_eq!(uploads.remove(3, 512), alias);
    assert_eq!(uploads.locate(512, 64, 256), Some((short, 0)));
    assert_eq!(uploads.add(4, buffer(4, 32), 128), alias);
    assert_eq!(uploads.locate(160, 0, 1), Some((alias, 32)));
    assert_eq!(uploads.locate(160, 1, 1), None);
    assert_eq!(uploads.locate(513, 1, 4), None);
    assert_eq!(uploads.locate(4096, 256, 4), Some((first, 3840)));
    assert_eq!(uploads.remove(1, 256), first);
    assert_eq!(uploads.addresses.last().unwrap().limit, 640);
    assert_eq!(uploads.locate(4096, 256, 4), None);
    assert_eq!(uploads.locate(512, 129, 256), None);
    assert_eq!(uploads.locate(512, 128, 256), Some((short, 0)));
}
