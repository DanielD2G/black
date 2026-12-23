mod arrive;
mod batch;
pub(crate) const VERTEX_SLOTS: usize = d3d11::STREAMS;
mod batch_args;
pub(crate) use batch::{Packet, Writer};
mod recorder;
pub(crate) use batch_args::{Outputs, TextureCopy};
pub(crate) use recorder::Recorder;
mod bundle;
mod commands;
mod convert;
mod defer;
mod device;
pub(crate) mod directory;
mod features;
mod fence;
mod flight;
pub(crate) use flight::{Flight, Operation as DeviceOp};
pub(crate) use indirect::Call as IndirectCall;
pub(crate) use query::Call as QueryCall;
mod guest;
pub(super) use guest::Guest;
mod indirect;
mod jobs;
use jobs::Submit;
pub(crate) mod layout;
mod memory;
mod pipeline;
#[cfg(feature = "lab")]
pub(super) use pipeline::lab;
mod query;
mod queue;
mod regions;
mod roots;
pub(super) use roots::Drafts;
mod stats;
mod surfaces;
mod swap;
use super::*;
use std::ffi::c_void;

unsafe extern "C" {
    fn black_gpu_destroy(gpu: *mut c_void);
    fn black_gpu_target(gpu: *mut c_void, width: u32, height: u32) -> i32;
    fn black_gpu_release_upload12(gpu: *mut c_void, id: u32);
    #[cfg(feature = "lab")]
    fn black_gpu_buffer_release(gpu: *mut c_void, id: u32);
    fn black_gpu_clear(gpu: *mut c_void, rgba: *const f32) -> i32;
    fn black_gpu_global_uav12(gpu: *mut c_void) -> i32;
    fn black_resident_barrier12(gpu: *mut c_void, writes: i32, reads: i32) -> i32;
    fn black_gpu_submit12(gpu: *mut c_void, target: i32) -> i32;
    fn black_gpu_tick_hz11(gpu: *mut c_void) -> u64;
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

// Keep the COM table and the decoded recording operations in lockstep.
macro_rules! list_methods {
    ($($slot:literal => $method:ident),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub(crate) enum Method { $($method = $slot),* }

        impl Method {
            const TABLE: &'static [(u64, &'static str)] = &[$(($slot, stringify!($method))),*];

            pub(crate) fn parse(name: &str) -> Option<Self> {
                match name {
                    $(stringify!($method) => Some(Self::$method),)*
                    _ => None,
                }
            }
        }
    };
}

list_methods! {
    8 => ListType,
    9 => Close,
    10 => ResetList,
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
    fn methods(self) -> &'static [(u64, &'static str)] {
        match self {
            Device => &[
                (7, "GetNodeCount"),
                (8, "CreateCommandQueue"),
                (9, "CreateCommandAllocator"),
                (10, "CreateGraphicsPipelineState"),
                (11, "CreateComputePipelineState"),
                (12, "CreateCommandList"),
                (13, "CheckFeatureSupport"),
                (14, "CreateDescriptorHeap"),
                (15, "GetDescriptorHandleIncrementSize"),
                (16, "CreateRootSignature"),
                (17, "CreateConstantBufferView"),
                (18, "CreateShaderResourceView"),
                (19, "CreateUnorderedAccessView"),
                (20, "CreateRenderTargetView"),
                (21, "CreateDepthStencilView"),
                (22, "CreateSampler"),
                (23, "CopyDescriptors"),
                (24, "CopyDescriptorsSimple"),
                (25, "GetResourceAllocationInfo"),
                (26, "GetCustomHeapProperties"),
                (27, "CreateCommittedResource"),
                (28, "CreateHeap"),
                (29, "CreatePlacedResource"),
                (30, "CreateReservedResource"),
                (31, "CreateSharedHandle"),
                (32, "OpenSharedHandle"),
                (33, "OpenSharedHandleByName"),
                (34, "MakeResident"),
                (35, "Evict"),
                (36, "CreateFence"),
                (37, "GetDeviceRemovedReason"),
                (38, "GetCopyableFootprints"),
                (39, "CreateQueryHeap"),
                (40, "SetStablePowerState"),
                (41, "CreateCommandSignature"),
                (42, "GetResourceTiling"),
                (43, "GetAdapterLuid"),
                (44, "CreatePipelineLibrary"),
                (45, "SetEventOnMultipleFenceCompletion"),
                (46, "SetResidencyPriority"),
                (47, "CreatePipelineState"),
                (48, "OpenExistingHeapFromAddress"),
                (49, "OpenExistingHeapFromFileMapping"),
                (50, "EnqueueMakeResident"),
                (51, "CreateCommandList1"),
                (52, "CreateProtectedResourceSession"),
                (53, "CreateCommittedResource1"),
                (54, "CreateHeap1"),
                (55, "CreateReservedResource1"),
                (56, "GetResourceAllocationInfo1"),
                (57, "CreateLifetimeTracker"),
                (58, "RemoveDevice"),
                (59, "EnumerateMetaCommands"),
                (60, "EnumerateMetaCommandParameters"),
                (61, "CreateMetaCommand"),
                (62, "CreateStateObject"),
                (63, "GetRaytracingAccelerationStructurePrebuildInfo"),
                (64, "CheckDriverMatchingIdentifier"),
                (65, "SetBackgroundProcessingMode"),
                (66, "AddToStateObject"),
                (67, "CreateProtectedResourceSession1"),
                (68, "GetResourceAllocationInfo2"),
                (69, "CreateCommittedResource2"),
                (70, "CreatePlacedResource1"),
                (71, "CreateSamplerFeedbackUnorderedAccessView"),
                (72, "GetCopyableFootprints1"),
                (73, "CreateShaderCacheSession"),
                (74, "ShaderCacheControl"),
                (75, "CreateCommandQueue1"),
                (76, "CreateCommittedResource3"),
                (77, "CreatePlacedResource2"),
                (78, "CreateReservedResource2"),
            ],
            Queue => &[
                (8, "UpdateTileMappings"),
                (9, "CopyTileMappings"),
                (10, "ExecuteCommandLists"),
                (11, "SetMarker"),
                (12, "BeginEvent"),
                (13, "EndEvent"),
                (14, "QueueSignal"),
                (15, "QueueWait"),
                (16, "GetTimestampFrequency"),
                (17, "GetClockCalibration"),
                (18, "QueueDesc"),
            ],
            Allocator => &[(8, "ResetAllocator")],
            List => Method::TABLE,
            Heap => &[
                (8, "GetDesc"),
                (9, "GetCPUDescriptorHandleForHeapStart"),
                (10, "GetGPUDescriptorHandleForHeapStart"),
            ],
            Fence => &[
                (8, "GetCompletedValue"),
                (9, "SetEventOnCompletion"),
                (10, "FenceSignal"),
                (11, "GetCreationFlags"),
            ],
            MemoryHeap => &[(8, "GetDesc"), (9, "GetProtectedResourceSession")],
            Indirect | QueryHeap => &[],
            Target | Resource => &[
                (8, "Map"),
                (9, "Unmap"),
                (10, "GetDesc"),
                (11, "GetGPUVirtualAddress"),
                (12, "WriteToSubresource"),
                (13, "ReadFromSubresource"),
                (14, "GetHeapProperties"),
                (15, "GetProtectedResourceSession"),
                (16, "GetDesc1"),
            ],
        }
    }
}

const OBJECT_METHODS: &[(u64, &str)] = &[
    (0, "QueryInterface"),
    (1, "AddRef"),
    (2, "Release"),
    (3, "GetPrivateData"),
    (4, "SetPrivateData"),
    (5, "SetPrivateDataInterface"),
    (6, "SetName"),
];

fn device_slot(method: &str) -> Option<u64> {
    Device
        .methods()
        .iter()
        .chain(OBJECT_METHODS)
        .find_map(|&(slot, name)| (name == method).then_some(slot))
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

impl Texture {
    fn parse(desc: &[u32; 13]) -> Result<Self> {
        let [
            dim,
            _,
            align,
            high_align,
            width,
            high_width,
            height,
            layers,
            format,
            samples,
            quality,
            layout,
            flags,
        ] = *desc;
        if dim != 3
            || align != 0
            || high_align != 0
            || high_width != 0
            || !(1..=4096).contains(&width)
            || !(1..=4096).contains(&height)
            || layers != 0x10001
            || format != RGBA8
            || samples != 1
            || quality != 0
            || layout != 0
            || flags > 1
        {
            return Err(format!("unsupported D3D12 texture description {desc:x?}"));
        }
        Ok(Self {
            width,
            height,
            render_target: flags == 1,
        })
    }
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
}

#[derive(Default)]
struct Uploads {
    slots: Vec<Option<Buffer>>,
    handles: crate::hash::Numbers<u64, u32>,
    // Sorted. Every draw searches it, few calls change it.
    addresses: Vec<(u64, u32)>,
    free: Vec<u32>,
    mapped: u32,
}

impl Uploads {
    fn add(&mut self, handle: u64, buffer: Buffer, gpu: u64) -> u32 {
        let id = self.free.pop().unwrap_or_else(|| {
            self.slots.push(None);
            self.slots.len() as u32
        });
        self.handles.insert(handle, id);
        let at = self.addresses.partition_point(|&a| a < (gpu, id));
        self.addresses.insert(at, (gpu, id));
        self.slots[id as usize - 1] = Some(buffer);
        id
    }
    fn get(&self, id: u32) -> Result<&Buffer> {
        self.slots
            .get(id.wrapping_sub(1) as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| "released D3D12 upload buffer".into())
    }
    fn locate(&self, addr: u64, len: u64, align: u64) -> Option<(u32, u32)> {
        if !addr.is_multiple_of(align) {
            return None;
        }
        let start = addr.saturating_sub(64 << 20);
        let end = self.addresses.partition_point(|&(base, _)| base <= addr);
        self.addresses[..end]
            .iter()
            .rev()
            .take_while(|a| a.0 >= start)
            .find_map(|&(base, id)| {
                let off = addr - base;
                let size = self.get(id).ok()?.size as u64;
                (off <= size && len <= size - off).then_some((id, off as u32))
            })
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
    // What went wrong where nobody could be told.
    failure: Option<String>,
    raw: *mut c_void,
    objects: [Object; Resource as usize + 1],
    names: BTreeMap<u64, String>,
    texture: Texture,
    state: u32,
    removed: bool,
    memory: memory::Memory,
    surfaces: surfaces::Surfaces,
    surface_usage: surfaces::Usage,
    uploads: Uploads,
    roots: roots::Roots,
    pipeline: pipeline::Pipeline,
    capabilities: features::Caps,
    kit: std::sync::Arc<roots::Kit>,
    sample_queries: Vec<([u32; 4], u32)>,
    swap: swap::Chain,
    current: u64,
    pending_allocator: u64,
    serial: u64,
    queues: BTreeMap<u64, (Object, [u32; 4])>,
    allocators: BTreeMap<u64, Pool>,
    lists: BTreeMap<u64, CommandList>,
    known: std::sync::Arc<recorder::Known>,
    converter: std::sync::Arc<convert::Converter>,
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
    discards: Vec<(usize, u64)>,
    bundle: Vec<Packet>,
    invalid: bool,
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
    completed: u64,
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

impl Graphics {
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

    fn record_dispatch(&mut self, groups: [u32; 3]) -> Result<()> {
        if self.lists[&self.current].kind == 3 {
            return Err("D3D12 dispatch on copy list".into());
        }
        if let Some(dispatch) = self.pipeline.dispatch(&mut self.roots, groups)? {
            self.keep_dispatch(dispatch)?;
        }
        Ok(())
    }

    fn keep_dispatch(&mut self, dispatch: pipeline::Dispatch) -> Result<()> {
        #[cfg(feature = "lab")]
        if dispatch.storage() {
            self.lists.get_mut(&self.current).unwrap().storage = true;
        }
        self.record(Command::Dispatch(dispatch))
    }

    fn record_query(&mut self, call: &query::Call) -> Result<()> {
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
            // A region can leave other tiles live. Only optimize whole attachments.
            Method::DiscardResource
                if self.recording
                    && (self.surfaces.contains_key(&b)
                        || self.is(Resource, b)
                        || self.is(Target, b)) =>
            {
                if c == 0 && !self.in_pass() && !self.is(Resource, b) {
                    let hints = &mut self.lists.get_mut(&self.current).unwrap().discards;
                    if hints.len() < 65536 {
                        hints.push((self.commands.len(), b));
                    }
                }
            }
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
                self.clear_uav(image, cpu, integer)?
            }
            Method::ClearDepthStencilView if self.recording => {
                let rects = surfaces::ClearRects::read(
                    image,
                    image.read64(cpu.gpr[4] + 48)? as u32,
                    cpu.gpr[4] + 56,
                )?;
                let depth = f32::from_bits(cpu.ymm[3][0] as u32);
                let (view, layers) = self.depth_range(image, b)?;
                let stencil = if c & 2 == 0 {
                    0
                } else {
                    image.read64(cpu.gpr[4] + 40)? as u8
                };
                self.record_depth_clear((view, layers), c as u32, depth, stencil, rects)?;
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
                self.resolve_subresource(image, cpu, method == Method::ResolveSubresourceRegion)?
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
        self.converter.clear(&mut self.commands);
        self.roots.reset();
        self.recording = true;
        pool.writer = self.current;
        let list = self.lists.get_mut(&self.current).unwrap();
        #[cfg(feature = "lab")]
        {
            list.storage = false;
        }
        list.discards.clear();
        list.invalid = false;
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
    fn record(&mut self, op: Command) -> Result<()> {
        if !self.recording || self.commands.len() >= 65536 {
            return Err("closed or full D3D12 command list".into());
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

    fn barrier(&mut self, kind: u64, handle: u64, [layer, before, after]: [u32; 3]) -> Result<()> {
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
                    let id = self.surfaces[&handle].layer_handle(index)?;
                    self.record(self.surfaces[&id].barrier(kind, 0, before, after)?)?;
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
            return Err(format!(
                "unsupported D3D12 resource barrier kind={kind:#x} subresource={layer} {before:#x} to {after:#x} buffer={}",
                self.is(Resource, handle)
            ));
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
        self.copy_texture(TextureCopy {
            src: batch_args::Location::load(image, src)?,
            dst: batch_args::Location::load(image, dst)?,
            region,
        })
    }

    fn copy_texture(&mut self, TextureCopy { src, dst, region }: TextureCopy) -> Result<()> {
        let (source, sk, from) = (src.handle, src.kind, src.data[0]);
        let (dest, dk, to) = (dst.handle, dst.kind, dst.data[0]);
        if source >> 63 != 0 || dest >> 63 != 0 {
            return Err("invalid D3D12 copy resource".into());
        }
        let surface = |handle, index| -> Result<_> {
            match self.surfaces.get(&handle) {
                Some(s) if s.layers > 1 => Ok((self.surfaces.get(&s.layer_handle(index)?), 0)),
                s => Ok((s, index)),
            }
        };
        let (placed, buffer, target, mip, upload) = match (sk, dk) {
            (0, 0) => {
                let (a, from) = surface(source, from)?;
                let (b, to) = surface(dest, to)?;
                let (Some(a), Some(b)) = (a, b) else {
                    return Err(format!(
                        "unsupported D3D12 image copy src={} dst={} src_sub={from} dst_sub={to}",
                        a.is_some(),
                        b.is_some()
                    ));
                };
                return self.record(Self::image_region(a, from, b, to, region)?);
            }
            (1, 1) => return self.copy_footprints((source, src.data), (dest, dst.data), region),
            (1, 0) => (src, source, dest, to, true),
            (0, 1) => (dst, dest, source, from, false),
            _ => {
                return Err(format!(
                    "unsupported D3D12 copy locations src_type={sk} dst_type={dk}"
                ));
            }
        };
        let (surface, mip) = surface(target, mip)?;
        if surface.is_none() && !self.is(Target, target) || !self.is(Resource, buffer) {
            return Err(format!(
                "invalid D3D12 copy resources upload={upload} sub={mip}"
            ));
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
            ));
        }
        if (region.bounds.is_some() || region.dst != [0; 3])
            && surface.is_some_and(|s| s.desc[8] == 40)
        {
            return Err("D3D12 depth copies require a whole subresource".into());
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
    fn record_depth_clear(
        &mut self,
        (view, layers): (surfaces::DepthView, std::ops::Range<u32>),
        flags: u32,
        depth: f32,
        stencil: u8,
        rects: std::sync::Arc<[[u32; 4]]>,
    ) -> Result<()> {
        for index in layers {
            let id = self.surfaces[&view.key.handle].layer_handle(index)?;
            let action = view.clear(flags, depth, stencil)?;
            if rects.is_empty() {
                self.record(self.surfaces[&id].operation(action))?;
            } else {
                self.record(Command::Rects(surfaces::ClearRects {
                    target: Some(self.surfaces[&id].key),
                    format: view.format,
                    flags,
                    value: [depth, f32::from(stencil), 0., 0.],
                    rects: rects.clone(),
                }))?;
            }
        }
        Ok(())
    }

    fn clear_color(
        &mut self,
        view: batch_args::View,
        color: [f32; 4],
        rects: std::sync::Arc<[[u32; 4]]>,
    ) -> Result<()> {
        self.roots.rtv(view.handle)?;
        let resource = view.resource;
        if let Some(surface) = self.surfaces.get(&resource) {
            let (format, layers) = surface.color_descriptor(view)?;
            for layer in layers {
                let id = self.surfaces[&resource].layer_handle(layer)?;
                let s = &self.surfaces[&id];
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
        if rendering
            && (target.refs == 0 || self.swap.queued() || self.recorded_target != target.address)
        {
            return Err("invalid D3D12 execution state".into());
        }
        let mut timings = stats::Timings::start();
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
        let op = if rendering && self.presenting12() && self.state == PRESENT {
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
                Err(cause) if place.next != 0 => imports::skip("D3D12 execution", cause)?,
                result => return result,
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
        let mut steps = crate::timeline::Steps::new();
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
                    r.execute(self.raw, &self.surfaces, self.state)?;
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
                    op.execute(self.raw, &self.surfaces, self.state)?;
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
        self.gpu12.directory.forget(addr);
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
        if kind == Target {
            self.gpu12.announce();
        }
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
        if kind != Device {
            let get = self.resolve(image, module, "GetDevice".to_string())?;
            image.put64(ptr + 64, get)?;
        }
        for &(slot, method) in methods.iter().chain(OBJECT_METHODS) {
            let addr = self.resolve(image, module, method.to_owned())?;
            image.put64(ptr + 8 + slot * 8, addr)?;
        }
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
            state,
            clear,
            iid,
            out,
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
        if heap != 1
            || heap_flags & !0x1000 != 0
            || page != 0
            || pool != 0
            || creation > 1
            || visible > 1
        {
            if out != 0 {
                image.put64(out, 0)?;
            }
            return Ok(0x80070057);
        }
        if heap == 1
            && (self.gpu12.presenting12()
                || self.gpu12.objects[Target as usize].address != 0
                || heap_flags != 0
                || out == 0
                || Texture::parse(&desc).is_err()
                || desc[0] != 3
                || desc[7] != 0x10001
                || desc[8] != RGBA8
                || desc[9] != 1
                || desc[12] != 1
                || !matches!(state, RENDER_TARGET | COPY_SOURCE | COPY_DEST))
        {
            return self.create_surface12(
                image,
                args,
                desc,
                [heap, page, pool, creation, visible],
                heap_flags,
                None,
            );
        }
        if iid == 0 || !Target.supports(dxgi::guid(image, iid)?) {
            return device::reject(image, out, 0x80004002);
        }
        if clear != 0 && words::<1>(image, clear)? != [RGBA8] {
            return device::reject(image, out, dxgi::INVALID_ARG);
        }
        let size = Texture::parse(&desc)?;
        let refs = self.gpu12.objects[Device as usize]
            .refs
            .checked_add(1)
            .ok_or("D3D12 target device reference overflow")?;
        self.create12(image, Target, iid, out)?;
        vk(
            unsafe { black_gpu_target(self.gpu12.raw, size.width, size.height) },
            "render target",
        )?;
        self.gpu12.objects[Device as usize].refs = refs;
        self.gpu12.texture = size;
        self.gpu12.state = state;
        Ok(0)
    }
    pub(super) fn d3d12(&mut self, method: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        self.reclaim12()?;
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
        if matches!(method, "AddRef" | "Release") {
            for _ in 0..self.gpu12.directory.referred(cpu.gpr[1]) {
                self.dispatch12("AddRef", cpu, image)?;
            }
        }
        if !self.gpu12.list_call(cpu.gpr[1]) && self.gpu12.stops(method, cpu) {
            self.join_graphics(true)?;
            self.run_queue12(image)?;
        }
        if !self.gpu12.list_call(cpu.gpr[1])
            || !matches!(method, "Close" | "ResetList" | "ListType")
        {
            self.join_graphics(true)?;
            while let Some(id) = self.gpu12.queue.spent() {
                let mut end = Cpu::default();
                end.gpr[1] = id;
                self.answer12("Release", &end, image)?;
            }
        }
        if self.gpu12.puts_off(method, cpu.gpr[1]) {
            self.gpu12.directory.disown(cpu.gpr[1]);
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
        let result = self.dispatch12(method, cpu, image).inspect_err(|_| {
            if self.guest_debug
                && self.gpu12.is(Device, cpu.gpr[1])
                && let Some(slot) = device_slot(method)
            {
                eprintln!("compat D3D12 Device slot={slot} method={method}");
            }
        })?;
        let g = &mut self.gpu12;
        if records {
            g.show(this);
        }
        let settled = g.settled();
        g.memory.publish_readbacks(g.raw, image, settled)?;
        self.attend12(image)?;
        self.gpu12
            .publish_answer(method, cpu.gpr[1], cpu.gpr[2], image);
        if matches!(method, "AddRef" | "Release") {
            self.gpu12.publish_references(cpu.gpr[1], result);
        }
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
            return self.gpu12.buffer_call12(index, method, cpu, image);
        }
        if matches!(
            method,
            "D3D12SerializeRootSignature"
                | "D3D12SerializeVersionedRootSignature"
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
                let result = g.capabilities.check(image, b as u32, c, d as u32);
                if b as u32 == 4 && d as u32 == 16 && self.guest_debug && result == 0 {
                    let query = words::<4>(image, c)?;
                    let [format, samples, flags, levels] = query;
                    if let Some((_, count)) =
                        g.sample_queries.iter_mut().find(|(key, _)| *key == query)
                    {
                        *count = count.saturating_add(1);
                        if *count >= 1024 && count.is_power_of_two() {
                            eprintln!(
                                "compat D3D12 multisample format={format} samples={samples} flags={flags} levels={levels} count={count}"
                            );
                        }
                    } else if g.sample_queries.len() < 64 {
                        g.sample_queries.push((query, 1));
                        eprintln!(
                            "compat D3D12 multisample format={format} samples={samples} flags={flags} levels={levels} count=1"
                        );
                    }
                }
                return Ok(result);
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
                let desc = if b == 0 {
                    [u32::MAX; 4]
                } else {
                    words::<4>(image, b)?
                };
                let valid = matches!(desc, [0 | 2 | 3, 0 | 100, 0 | 1, 0 | 1]);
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
                self.gpu12.submitter.get_or_insert(image.tid);
                self.gpu12
                    .queues
                    .insert(address, (Object { address, refs: 1 }, desc));
            }
            "SetMarker" | "BeginEvent" | "EndEvent" if g.is(Queue, this) => {}
            "GetClockCalibration" if g.is(Queue, this) => {
                return Ok(if b == 0 || c == 0 {
                    dxgi::INVALID_ARG
                } else {
                    0x887a0004
                });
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
                if g.fences[&b].completed < c {
                    if g.fences[&b].queued.is_some_and(|v| v >= c) {
                        // All logical queues submit to the same ordered VkQueue.
                        if g.local_lists() {
                            return Ok(0);
                        }
                        g.complete(true)?;
                    }
                    if g.fences[&b].completed < c {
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
                g.announce();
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
                        kind: c as u32,
                        refs: 1,
                        ..Default::default()
                    },
                );
                self.gpu12.announce();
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
                        kind: c as u32,
                        refs: 1,
                        ..Default::default()
                    },
                );
                g.announce();
                g.settle_pool(d)?;
                g.select_list(addr);
                g.reset_list(d, pso)?;
                g.show(addr);
            }
            "CreateDepthStencilView" if g.is(Device, this) => {
                let handle = g.roots.dsv(d)?;
                g.surfaces
                    .get(&b)
                    .ok_or("missing D3D12 depth texture")?
                    .dsv(g.raw, image, c, handle)?;
                g.learn_output(image, b, directory::Use::Depth, c, handle)?;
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
                self.gpu12.fences.insert(
                    addr,
                    Timeline {
                        flags,
                        refs: 1,
                        completed: b,
                        queued: None,
                        progress: Default::default(),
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
                if g.lists[&this].invalid {
                    return Ok(dxgi::INVALID_ARG);
                }
            }
            "ExecuteCommandLists" if g.is(Queue, this) && b as u32 == 0 => {}
            "ExecuteCommandLists" if g.is(Queue, this) && (1..=4096).contains(&(b as u32)) => {
                self.execute_lists12(image, this, b as u32, c, false)?;
            }
            "QueueSignal" if g.is(Queue, this) && g.fences.contains_key(&b) => {
                if !g.queue_signal(b, c) {
                    g.complete(true)?;
                    let settled = g.settled();
                    g.memory.publish_readbacks(g.raw, image, settled)?;
                    g.fences.get_mut(&b).unwrap().publish(c, &mut self.sync);
                }
            }
            "FenceSignal" if g.fences.contains_key(&this) => {
                g.fences.get_mut(&this).unwrap().publish(b, &mut self.sync);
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
                if g.fences[&this].completed < b && g.fences[&this].queued.is_some_and(|v| v >= b) {
                    g.wait_value(this, b)?;
                    let settled = g.settled();
                    g.memory.publish_readbacks(g.raw, image, settled)?;
                }
                let f = g.fences.get_mut(&this).unwrap();
                if f.completed >= b {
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
                return Ok(g.fences[&this].completed);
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
                    if let Some(fence) = g.fences.remove(&this) {
                        g.forget_events(&fence);
                    }
                    // Another fence can take the address.
                    g.groups.prior.forget(this);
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
                if !g.allocators[&this].free() {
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
                if !g.is(Allocator, b) {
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
                    } else {
                        g.allocators.remove(&this).unwrap().bin.retire();
                    }
                    g.announce();
                    self.release_command_child(this)?;
                }
                return Ok(u64::from(refs));
            }
            "GetDesc" | "GetHeapProperties" | "Map" | "Unmap" if g.is(Target, this) => {
                return g.target_info12(method, cpu, image);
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
                    if this == g.objects[Target as usize].address
                        && g.objects[Device as usize].address != 0
                    {
                        let device = &mut g.objects[Device as usize];
                        device.refs = device
                            .refs
                            .checked_sub(1)
                            .ok_or("D3D12 target device reference underflow")?;
                    }
                }
                return Ok(refs as u64);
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
