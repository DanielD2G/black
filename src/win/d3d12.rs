mod features;
mod fence;
mod indirect;
mod layout;
mod memory;
mod pipeline;
#[cfg(feature = "lab")]
pub(super) use pipeline::lab;
mod query;
mod roots;
mod surfaces;
mod swap;
use super::*;
use std::ffi::c_void;

unsafe extern "C" {
    fn black_gpu_destroy(gpu: *mut c_void);
    fn black_gpu_target(gpu: *mut c_void, width: u32, height: u32) -> i32;
    fn black_gpu_buffer_release(gpu: *mut c_void, id: u32);
    fn black_gpu_clear(gpu: *mut c_void, rgba: *const f32) -> i32;
    fn black_gpu_global_uav12(gpu: *mut c_void) -> i32;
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
                ))
            || (self == Device
                && matches!(
                    id,
                    0x3e868633f2c195884e65638e77acce80
                        | 0x2843b6c5f51abba0475cb15b30baa41e
                        | 0x98aac4451310c59343922bad81dadc15
                        | 0xe5a25a31983063a446f9a9eee865df17
                        | 0x5db91a190743588f4b802fea8b4f173b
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
                (3, "GetPrivateData"),
                (4, "SetPrivateData"),
                (5, "SetPrivateDataInterface"),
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
            ],
            Queue => &[
                (10, "ExecuteCommandLists"),
                (14, "QueueSignal"),
                (15, "QueueWait"),
                (16, "GetTimestampFrequency"),
                (18, "QueueDesc"),
            ],
            Allocator => &[(8, "ResetAllocator")],
            List => &[
                (8, "ListType"),
                (9, "Close"),
                (10, "ResetList"),
                (12, "DrawInstanced"),
                (13, "DrawIndexedInstanced"),
                (14, "Dispatch"),
                (15, "CopyBufferRegion"),
                (16, "CopyTextureRegion"),
                (17, "CopyResource"),
                (19, "ResolveSubresource"),
                (20, "IASetPrimitiveTopology"),
                (21, "RSSetViewports"),
                (22, "RSSetScissorRects"),
                (24, "OMSetStencilRef"),
                (25, "SetPipelineState"),
                (26, "ResourceBarrier"),
                (28, "SetDescriptorHeaps"),
                (29, "SetComputeRootSignature"),
                (30, "SetGraphicsRootSignature"),
                (31, "SetComputeRootDescriptorTable"),
                (32, "SetGraphicsRootDescriptorTable"),
                (33, "SetComputeRoot32BitConstant"),
                (34, "SetGraphicsRoot32BitConstant"),
                (35, "SetComputeRoot32BitConstants"),
                (36, "SetGraphicsRoot32BitConstants"),
                (37, "SetComputeRootConstantBufferView"),
                (38, "SetGraphicsRootConstantBufferView"),
                (39, "SetComputeRootShaderResourceView"),
                (40, "SetGraphicsRootShaderResourceView"),
                (41, "SetComputeRootUnorderedAccessView"),
                (42, "SetGraphicsRootUnorderedAccessView"),
                (43, "IASetIndexBuffer"),
                (44, "IASetVertexBuffers"),
                (46, "OMSetRenderTargets"),
                (47, "ClearDepthStencilView"),
                (48, "ClearRenderTargetView"),
                (50, "ClearUnorderedAccessViewFloat"),
                (52, "BeginQuery"),
                (53, "EndQuery"),
                (54, "ResolveQueryData"),
                (59, "ExecuteIndirect"),
                (60, "AtomicCopyBufferUINT"),
                (61, "AtomicCopyBufferUINT64"),
                (62, "OMSetDepthBounds"),
                (63, "SetSamplePositions"),
                (64, "ResolveSubresourceRegion"),
                (65, "SetViewInstanceMask"),
                (66, "WriteBufferImmediate"),
                (67, "SetProtectedResourceSession"),
                (68, "BeginRenderPass"),
                (69, "EndRenderPass"),
                (70, "InitializeMetaCommand"),
                (71, "ExecuteMetaCommand"),
                (72, "BuildRaytracingAccelerationStructure"),
                (73, "EmitRaytracingAccelerationStructurePostbuildInfo"),
                (74, "CopyRaytracingAccelerationStructure"),
                (75, "SetPipelineState1"),
                (76, "DispatchRays"),
            ],
            Heap => &[(9, "GetCPUDescriptorHandleForHeapStart")],
            Fence => &[
                (8, "GetCompletedValue"),
                (9, "SetEventOnCompletion"),
                (10, "FenceSignal"),
            ],
            Target => &[
                (7, "GetDevice"),
                (8, "Map"),
                (9, "Unmap"),
                (10, "GetDesc"),
                (11, "GetGPUVirtualAddress"),
            ],
            MemoryHeap => &[(8, "GetDesc")],
            Indirect | QueryHeap => &[],
            Resource => &[
                (8, "Map"),
                (9, "Unmap"),
                (10, "GetDesc"),
                (11, "GetGPUVirtualAddress"),
                (14, "GetHeapProperties"),
            ],
        }
    }
}

const OBJECT_METHODS: &[(u64, &str)] = &[
    (0, "QueryInterface"),
    (1, "AddRef"),
    (2, "Release"),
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
    Clear([f32; 4]),
    Barrier { before: u32, after: u32 },
    Query(query::Operation),
    Memory(memory::Operation),
    Surface(surfaces::Operation),
    Resolve(surfaces::Resolve),
}

struct Buffer {
    address: u64,
    size: usize,
    srv_serial: Option<u64>,
}

#[derive(Default)]
struct Uploads {
    slots: Vec<Option<Buffer>>,
    handles: BTreeMap<u64, u32>,
    addresses: BTreeMap<u64, u32>,
    free: Vec<u32>,
    mapped: u32,
}

impl Uploads {
    fn add(&mut self, handle: u64, buffer: Buffer, gpu: u64) {
        let id = self.free.pop().unwrap_or_else(|| {
            self.slots.push(None);
            self.slots.len() as u32
        });
        self.handles.insert(handle, id);
        self.addresses.insert(gpu, id);
        self.slots[id as usize - 1] = Some(buffer);
    }
    fn get(&self, id: u32) -> Result<&Buffer> {
        self.slots
            .get(id.wrapping_sub(1) as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| "released D3D12 upload buffer".into())
    }
    fn locate(&self, addr: u64, len: u64, align: u64) -> Option<(u32, u32)> {
        let (&base, &id) = self.addresses.range(..=addr).next_back()?;
        let off = addr - base;
        let size = self.get(id).ok()?.size as u64;
        (addr.is_multiple_of(align) && off <= size && len <= size - off).then_some((id, off as u32))
    }
}
#[derive(Default)]
pub(crate) struct Graphics {
    raw: *mut c_void,
    objects: [Object; Resource as usize + 1],
    names: BTreeMap<u64, String>,
    texture: Texture,
    state: u32,
    memory: memory::Memory,
    surfaces: BTreeMap<u64, surfaces::Surface>,
    surface_usage: surfaces::Usage,
    uploads: Uploads,
    roots: roots::Roots,
    pipeline: pipeline::Pipeline,
    capabilities: features::Caps,
    sample_queries: Vec<([u32; 4], u32)>,
    swap: swap::Chain,
    current: u64,
    pending_allocator: u64,
    serial: u64,
    queues: BTreeMap<u64, (Object, [u32; 4])>,
    allocators: BTreeMap<u64, Pool>,
    lists: BTreeMap<u64, CommandList>,
    recorded_target: u64,
    commands: Vec<Command>,
    recording: bool,
    pending: bool,
    buffer_only: bool,
    fences: BTreeMap<u64, Timeline>,
    signatures: BTreeMap<u64, indirect::Signature>,
    queries: query::Queries,
    tables: [u64; Resource as usize + 1],
}

struct Pool {
    kind: u32,
    refs: u32,
    generation: u64,
    writer: u64,
}
#[derive(Default)]
struct CommandList {
    kind: u32,
    refs: u32,
    allocator: u64,
    generation: u64,
    pipeline: pipeline::Recording,
    roots: roots::Bindings,
    commands: Vec<Command>,
    recorded_target: u64,
    #[cfg(feature = "lab")]
    storage: bool,
    recording: bool,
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
    refs: u32,
    completed: u64,
    queued: Option<u64>,
    events: Vec<fence::Notification>,
}

impl Drop for Graphics {
    fn drop(&mut self) {
        self.queries.clear();
        if !self.raw.is_null() {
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

pub(super) fn words<const N: usize>(image: &Image, addr: u64) -> Result<[u32; N]> {
    let p = image.offset(addr, N * 4)?;
    Ok(std::array::from_fn(|i| {
        u32::from_le_bytes(image.mem[p + i * 4..p + i * 4 + 4].try_into().unwrap())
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

    pub(crate) fn record_command(
        &mut self,
        method: &str,
        cpu: &Cpu,
        image: &Image,
    ) -> Result<bool> {
        if !self.is(List, cpu.gpr[1]) {
            return Ok(false);
        }
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        match method {
            "BeginQuery" | "EndQuery" | "ResolveQueryData" => {
                if !self.recording || self.current != cpu.gpr[1] {
                    return Err("invalid D3D12 query recording state".into());
                }
                let op = self.queries.command(method, image, cpu, &self.memory)?;
                if self.lists.get(&self.current).is_none_or(|l| l.kind == 3) {
                    return Err("unsupported D3D12 timestamp on copy list".into());
                }
                self.record(Command::Query(op))?;
            }
            "SetSamplePositions" if self.recording && b as u32 == 0 && c as u32 == 0 => {}
            "SetProtectedResourceSession" if self.recording && b == 0 => {}
            "SetViewInstanceMask" if self.recording && b as u32 == 1 => {}
            "WriteBufferImmediate" if self.recording => self.write_immediate(image, cpu)?,
            "BeginRenderPass" if self.recording => self.begin_render_pass(image, cpu)?,
            "EndRenderPass" if self.recording => self.end_render_pass()?,
            "SetPipelineState"
            | "IASetPrimitiveTopology"
            | "IASetIndexBuffer"
            | "IASetVertexBuffers"
            | "RSSetViewports"
            | "RSSetScissorRects"
            | "OMSetRenderTargets"
            | "OMSetStencilRef"
            | "DrawInstanced"
            | "DrawIndexedInstanced"
            | "ExecuteIndirect"
                if self.recording =>
            {
                self.graphics_command(image, cpu, method)?;
            }
            "Dispatch" if self.recording => {
                if self.lists[&self.current].kind == 3 {
                    return Err("D3D12 dispatch on copy list".into());
                }
                if let Some(dispatch) = self
                    .pipeline
                    .dispatch(&self.roots, [b as u32, c as u32, d as u32])?
                {
                    #[cfg(feature = "lab")]
                    if dispatch.storage() {
                        self.lists.get_mut(&self.current).unwrap().storage = true;
                    }
                    self.record(Command::Dispatch(dispatch))?;
                }
            }
            "ClearUnorderedAccessViewFloat" if self.recording => self.clear_uav(image, cpu)?,
            "ClearDepthStencilView" if self.recording => {
                if !(1..=3).contains(&(c as u32)) || image.read64(cpu.gpr[4] + 48)? as u32 != 0 {
                    return Err("unsupported D3D12 depth clear flags or rectangles".into());
                }
                let depth = f32::from_bits(cpu.ymm[3][0] as u32);
                let (view, layers) = self.depth_range(image, b)?;
                let stencil = if c & 2 == 0 {
                    0
                } else {
                    image.read64(cpu.gpr[4] + 40)? as u8
                };
                for index in layers {
                    let id = self.surfaces[&view.key.handle].layer_handle(index)?;
                    let action = view.clear(c as u32, depth, stencil)?;
                    self.record(self.surfaces[&id].operation(action))?;
                }
            }
            "ClearRenderTargetView" if d as u32 == 0 => {
                let ptr = self.roots.rtv(b)?;
                let resource = image.read64(ptr)?;
                let color = words::<4>(image, c)?.map(f32::from_bits);
                if let Some(surface) = self.surfaces.get(&resource) {
                    let (format, layers) = surface.rtv_layers(image, ptr)?;
                    for layer in layers {
                        let id = self.surfaces[&resource].layer_handle(layer)?;
                        self.record(
                            self.surfaces[&id].operation(surfaces::Action::Clear(format, color)),
                        )?;
                    }
                } else if self.is(Target, resource) {
                    self.record(Command::Clear(color))?;
                } else {
                    return Err("inactive D3D12 clear target".into());
                }
            }
            "ResourceBarrier" => self.transition(image, b as u32, c)?,
            "CopyTextureRegion" => self.copy(image, cpu)?,
            "ResolveSubresource" if self.recording => self.resolve_subresource(image, cpu)?,
            "CopyBufferRegion" | "CopyResource" => {
                let op = self.memory.copy(image, cpu, method == "CopyResource")?;
                self.record(Command::Memory(op))?;
            }
            "SetDescriptorHeaps" => self.bind_root(image, cpu, method)?,
            _ if method.starts_with("SetGraphicsRoot") || method.starts_with("SetComputeRoot") => {
                self.bind_root(image, cpu, method)?;
            }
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
        self.commands.clear();
        self.roots.reset();
        self.recording = true;
        pool.writer = self.current;
        let list = self.lists.get_mut(&self.current).unwrap();
        #[cfg(feature = "lab")]
        {
            list.storage = false;
        }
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
            Command::Surface(_) | Command::Dispatch(_) | Command::GlobalUav | Command::Query(_)
        ) || matches!(&op, Command::Memory(m) if !m.texture())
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
        image.offset(ptr, count as usize * 32)?;
        for i in 0..count {
            let addr = ptr + u64::from(i) * 32;
            let [layer, before, after] = words(image, addr + 16)?;
            let handle = image.read64(addr + 8)?;
            let kind = image.read64(addr)?;
            if kind == 2 && handle == 0 && self.lists[&self.current].kind != 3 {
                self.record(Command::GlobalUav)?;
                continue;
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
                continue;
            }
            if kind == 0 && matches!(layer, 0 | u32::MAX) && self.is(Resource, handle) {
                let op = self.memory.transition(handle, before, after)?;
                self.record(Command::Memory(op))?;
                continue;
            }
            if kind != 0
                || !self.is(Target, handle)
                || !matches!(layer, 0 | u32::MAX)
                || !self.allowed_state(before)
                || !self.allowed_state(after)
                || (!self.texture.render_target
                    && (before == RENDER_TARGET || after == RENDER_TARGET))
                || before == after
            {
                return Err("unsupported D3D12 resource barrier".into());
            }
            self.record(Command::Barrier { before, after })?;
        }
        Ok(())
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
        let location = |addr| -> Result<_> {
            let [lo, hi, kind, _, index] =
                words(image, addr).map_err(|_| "invalid D3D12 copy location")?;
            if hi >> 31 != 0 {
                return Err("invalid D3D12 copy resource".into());
            }
            Ok((u64::from(lo) | (u64::from(hi) << 32), kind, index))
        };
        let (source, sk, from) = location(src)?;
        let (dest, dk, to) = location(dst)?;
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
                return self.record(a.copy_into(from, b, to, region)?);
            }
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
        let [lo, hi, format, width, height, depth, pitch] = words(image, placed + 16)?;
        let offset = u64::from(lo) | (u64::from(hi) << 32);
        // Render-only BGRA swap chains use logical color channels on the RGBA Android surface.
        let compatible = if let Some(s) = surface {
            (if s.desc[0] == 4 { s.desc[7] & 65535 } else { 1 }) == depth
                && s.transfer(format, width, height, mip)
        } else {
            mip == 0
                && depth == 1
                && self.swap.format() == RGBA8
                && format == RGBA8
                && width == self.texture.width
                && height == self.texture.height
        };
        if !compatible || !pitch.is_multiple_of(256) || !offset.is_multiple_of(512) {
            return Err(format!(
                "invalid D3D12 placed footprint format={format} size={width}x{height}x{depth} pitch={pitch} aligned={} sub={mip} upload={upload}",
                offset.is_multiple_of(512)
            ));
        }
        if region.bounds.is_some() || region.dst != [0; 3] {
            if surface.is_some_and(|s| s.desc[8] == 40) {
                return Err("D3D12 depth copies require a whole subresource".into());
            }
            let extent = surface
                .and_then(|s| s.copy_extent(mip))
                .unwrap_or([width, height, depth]);
            if !region.full(extent) && !(upload && region.full([width, height, depth])) {
                return Err(format!(
                    "unsupported D3D12 buffer-image region format={format} size={extent:?} sub={mip} upload={upload} {region:?}"
                ));
            }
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
    fn execute(&mut self, image: &Image) -> Result<()> {
        let list = &self.lists[&self.current];
        let allocator = list.allocator;
        if self.recording
            || self
                .allocators
                .get(&allocator)
                .is_none_or(|pool| pool.generation != list.generation)
        {
            return Err("stale or open D3D12 command list".into());
        }
        if self.commands.is_empty() {
            return Ok(());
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
        self.complete(true)?;
        #[cfg(not(feature = "apk"))]
        self.swap.record_capture(&self.commands);
        #[cfg(feature = "lab")]
        if let Some(remote) = self.swap.remote.as_mut()
            && remote.requires_display(&self.commands, rendering, storage)?
        {
            self.pending = remote.execute(
                &mut self.pipeline,
                lab::Resources {
                    image,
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
            }
            return Ok(());
        }
        if !self.pipeline.empty() {
            self.pipeline.upload(self.raw, image, &self.uploads)?;
        }
        let mut submitted = false;
        let mut samples = self.pipeline.prepare(&self.roots, image, &self.uploads);
        for cmd in &self.commands {
            match *cmd {
                Command::Barrier { before, after } if self.state == before => self.state = after,
                Command::GlobalUav => {
                    vk(
                        unsafe { black_gpu_global_uav12(self.raw) },
                        "global UAV barrier",
                    )?;
                    submitted = true;
                }
                Command::Dispatch(ref dispatch) => {
                    dispatch.execute(
                        self.raw,
                        &mut self.surfaces,
                        #[cfg(feature = "lab")]
                        self.swap.remote.as_deref_mut(),
                        &mut samples,
                        #[cfg(feature = "ssbo-dxil")]
                        &mut self.memory,
                    )?;
                    submitted = true;
                }
                Command::Draw(ref call) if self.state == RENDER_TARGET => {
                    call.execute(
                        self.raw,
                        &mut self.memory,
                        std::ptr::null_mut(),
                        &self.surfaces,
                        &mut samples,
                    )?;
                    submitted = true;
                }
                Command::Clear(ref color) if self.state == RENDER_TARGET => {
                    vk(
                        unsafe { black_gpu_clear(self.raw, color.as_ptr()) },
                        "clear",
                    )?;
                    submitted = true;
                }
                Command::Query(ref op) => {
                    self.queries.execute(op, &mut self.memory)?;
                    submitted = true;
                }
                Command::Memory(ref op) => {
                    submitted |= self.memory.execute(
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
                    submitted = true;
                }
                Command::Surface(ref op) => {
                    submitted |= op.execute(
                        self.raw,
                        image,
                        &mut self.surfaces,
                        &mut self.memory,
                        &mut samples,
                    )?;
                }
                _ => return Err("D3D12 resource state mismatch".into()),
            }
        }
        if rendering && self.presenting12() && self.state == PRESENT {
            self.swap.submit(self.raw)?;
            self.pending = true;
        } else if submitted {
            vk(
                unsafe { black_gpu_submit12(self.raw, i32::from(rendering)) },
                "submit",
            )?;
            self.buffer_only = !rendering;
            self.pending = true;
        }
        if self.pending {
            self.pending_allocator = allocator;
        }
        Ok(())
    }
    fn complete(&mut self, wait: bool) -> Result<()> {
        if self.pending {
            let code = if self.buffer_only {
                unsafe { black_gpu_complete(self.raw, i32::from(wait)) }
            } else {
                self.swap.complete(self.raw, wait, &mut self.memory)?
            };
            if !wait && code == 1 {
                return Ok(());
            }
            vk(code, "fence")?;
            self.pending = false;
            self.buffer_only = false;
            self.pending_allocator = 0;
            for f in self.fences.values_mut() {
                if let Some(value) = f.queued.take() {
                    f.completed = value
                }
            }
        }
        Ok(())
    }
}

impl System {
    #[cfg(all(target_os = "android", feature = "apk"))]
    pub(crate) fn d3d12_target(&self) -> *mut c_void {
        self.gpu12.raw
    }

    fn child12(&mut self, image: &mut Image, kind: Kind, iid: u64, out: u64) -> Result<u64> {
        let p = image.offset(iid, 16)?;
        if !kind.interface(u128::from_le_bytes(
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
        image.put64(addr, self.gpu12.tables[kind as usize])?;
        image.put64(out, addr)?;
        Ok(addr)
    }
    fn create12(&mut self, image: &mut Image, kind: Kind, iid: u64, out: u64) -> Result<()> {
        let p = image.offset(iid, 16)?;
        let requested = u128::from_le_bytes(image.mem[p..p + 16].try_into().unwrap());
        if !kind.interface(requested) || self.gpu12.objects[kind as usize].address != 0 {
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
            Device => 65,
            Queue => 19,
            Allocator => 9,
            List => 77,
            Heap => 11,
            Fence => 11,
            MemoryHeap => 9,
            Indirect | QueryHeap => 8,
            Target | Resource => 15,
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
        let args @ ResourceArgs {
            state,
            clear,
            iid,
            out,
        } = ResourceArgs::read(image, cpu, extended)?;
        if extended && image.read64(cpu.gpr[4] + 56)? != 0 {
            if out != 0 {
                image.put64(out, 0)?;
            }
            return Ok(0x887a0004);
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
        if cpu.gpr[8] as u32 != 0 || page != 0 || pool != 0 || creation > 1 || visible > 1 {
            return Err("unsupported D3D12 heap properties".into());
        }
        if heap == 1
            && (self.gpu12.presenting12()
                || self.gpu12.objects[Target as usize].address != 0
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
                None,
            );
        }
        match (heap, state) {
            (1, RENDER_TARGET | COPY_SOURCE | COPY_DEST) => {
                let size = Texture::parse(&desc)?;
                if !size.render_target && (clear != 0 || state == RENDER_TARGET) {
                    return Err("D3D12 texture lacks render target flag".into());
                }
                if clear != 0 && words::<1>(image, clear)? != [RGBA8] {
                    return Err("D3D12 clear format mismatch".into());
                }
                self.create12(image, Target, iid, out)?;
                vk(
                    unsafe { black_gpu_target(self.gpu12.raw, size.width, size.height) },
                    "render target",
                )?;
                self.gpu12.texture = size;
                self.gpu12.state = state;
            }
            _ => {
                return Err(format!(
                    "unsupported D3D12 committed resource heap={heap} state={state:x} {desc:x?}"
                ));
            }
        }
        Ok(0)
    }
    pub(super) fn d3d12(&mut self, method: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        self.dispatch12(method, cpu, image).inspect_err(|_| {
            if self.guest_debug
                && self.gpu12.is(Device, cpu.gpr[1])
                && let Some(slot) = device_slot(method)
            {
                eprintln!("compat D3D12 Device slot={slot} method={method}");
            }
        })
    }

    fn dispatch12(&mut self, method: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let object = cpu.gpr[1];
        if object != self.gpu12.current && self.gpu12.lists.contains_key(&object) {
            self.gpu12.select_list(object);
        }
        if self.gpu12.record_command(method, cpu, image)? {
            return Ok(0);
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
                | "GetCachedBlob"
                | "SetName"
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
                    self.d3d12("AddRef", cpu, image)?;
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
                let desc = words::<4>(image, b)?;
                if !matches!(desc, [0 | 2 | 3, 0 | 100, 0 | 1, 0 | 1]) {
                    return Err(format!("unsupported D3D12 queue {desc:x?}"));
                }
                if self.graphics_log != 0 {
                    self.graphics_log -= 1;
                    eprintln!(
                        "compat D3D12 command queue type={} priority={} flags={}",
                        desc[0], desc[1], desc[2]
                    );
                }
                let address = self.child12(image, Queue, c, d)?;
                self.gpu12
                    .queues
                    .insert(address, (Object { address, refs: 1 }, desc));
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
                    g.names.remove(&this);
                    self.free(this);
                }
                return Ok(refs.into());
            }
            "CreateCommandAllocator" if g.is(Device, this) && matches!(b as u32, 0 | 2 | 3) => {
                let a = self.child12(image, Allocator, c, d)?;
                let g = &mut self.gpu12;
                g.serial += 1;
                g.allocators.insert(
                    a,
                    Pool {
                        kind: b as u32,
                        refs: 1,
                        generation: g.serial,
                        writer: 0,
                    },
                );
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
                if out != 0 {
                    image.put64(out, 0)?;
                }
                if b as u32 > 1 || !matches!(c as u32, 0 | 2 | 3) || d as u32 != 0 || iid == 0 {
                    return Ok(dxgi::INVALID_ARG);
                }
                let p = image.offset(iid, 16)?;
                if !List.interface(u128::from_le_bytes(
                    image.mem[p..p + 16].try_into().unwrap(),
                )) {
                    return Ok(0x80004002);
                }
                if out == 0 {
                    return Ok(1);
                }
                let addr = self.child12(image, List, iid, out)?;
                self.gpu12.lists.insert(
                    addr,
                    CommandList {
                        kind: c as u32,
                        refs: 1,
                        ..Default::default()
                    },
                );
            }
            "CreateCommandList" if g.is(Device, this) && b as u32 <= 1 && g.is(Allocator, d) => {
                if g.allocators[&d].writer != 0 || g.allocators[&d].kind != c as u32 {
                    return Ok(dxgi::INVALID_ARG);
                }
                let pso = image.read64(sp + 40)?;
                let addr =
                    self.child12(image, List, image.read64(sp + 48)?, image.read64(sp + 56)?)?;
                let g = &mut self.gpu12;
                g.lists.insert(
                    addr,
                    CommandList {
                        kind: c as u32,
                        refs: 1,
                        ..Default::default()
                    },
                );
                g.select_list(addr);
                g.reset_list(d, pso)?;
            }
            "CreateDepthStencilView" if g.is(Device, this) => {
                let handle = g.roots.dsv(d)?;
                g.surfaces
                    .get(&b)
                    .ok_or("missing D3D12 depth texture")?
                    .dsv(image, c, handle)?;
            }
            "CreateRenderTargetView" if g.is(Device, this) && g.surfaces.contains_key(&b) => {
                let handle = g.roots.rtv(d)?;
                let resource = &g.surfaces[&b];
                if resource.layers > 1 {
                    let view = if c == 0 {
                        [0, 5, 0, 0, resource.layers, 0]
                    } else {
                        words(image, c)?
                    };
                    let [fmt, 5, 0, layer, count, 0] = view else {
                        return Err("invalid D3D12 array RTV".into());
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
            "GetResourceAllocationInfo" | "GetResourceAllocationInfo1" if g.is(Device, this) => {
                return layout::allocation_info(image, cpu, method.ends_with('1'));
            }
            "CreateHeap1" if g.is(Device, this) && c == 0 => {
                return self.heap12(image, b, d, image.read64(sp + 40)?);
            }
            "CreateHeap" if g.is(Device, this) => return self.heap12(image, b, c, d),
            "CreateQueryHeap" if g.is(Device, this) => {
                return self.create_query_heap12(image, b, c, d);
            }
            "CreatePlacedResource" if g.is(Device, this) => {
                return self.placed12(image, cpu);
            }
            "CreateCommittedResource" | "CreateCommittedResource1" if g.is(Device, this) => {
                return self.resource12(image, cpu, method.ends_with('1'));
            }
            "GetCopyableFootprints" if g.is(Device, this) => layout::footprints(image, cpu)?,
            "CreateFence" if g.is(Device, this) && c as u32 == 0 => {
                let out = image.read64(sp + 40)?;
                let p = image.offset(d, 16)?;
                if out != 0 {
                    image.put64(out, 0)?
                }
                if u128::from_le_bytes(image.mem[p..p + 16].try_into().unwrap()) != Fence.iid() {
                    return Ok(0x80004002);
                }
                if out == 0 {
                    return Ok(1);
                }
                if g.fences.len() >= 4096 {
                    return Ok(0x8007000e);
                }
                let addr = self.child12(image, Fence, d, out)?;
                self.gpu12.fences.insert(
                    addr,
                    Timeline {
                        refs: 1,
                        completed: b,
                        queued: None,
                        events: Vec::new(),
                    },
                );
            }
            "ListType" if g.is(List, this) => return Ok(g.lists[&this].kind.into()),
            "Close" if g.is(List, this) && g.in_pass() => return Ok(dxgi::INVALID_ARG),
            "Close" if g.is(List, this) && !g.recording => return Ok(0x80004005),
            "Close" if g.is(List, this) && g.recording => {
                let alloc = g.lists[&this].allocator;
                let pool = g
                    .allocators
                    .get_mut(&alloc)
                    .ok_or("released D3D12 allocator")?;
                if pool.writer != this {
                    return Err("stale D3D12 allocator".into());
                }
                pool.writer = 0;
                g.recording = false;
            }
            "ExecuteCommandLists" if g.is(Queue, this) && (1..=4096).contains(&(b as u32)) => {
                image.offset(c, b as u32 as usize * 8)?;
                for i in 0..b as u32 {
                    let l = image.read64(c + u64::from(i) * 8)?;
                    if g.lists
                        .get(&l)
                        .is_none_or(|entry| entry.kind != g.queues[&this].1[0])
                    {
                        return Err("unknown D3D12 command list".into());
                    }
                    g.select_list(l);
                    if let Some(load) = &mut self.load {
                        let draws = g
                            .commands
                            .iter()
                            .filter(|cmd| match cmd {
                                Command::Draw(_) => true,
                                Command::Surface(op) => {
                                    matches!(op.action, surfaces::Action::Draw(_))
                                }
                                _ => false,
                            })
                            .count();
                        let start = load::frame::Stamp::now();
                        g.execute(image)?;
                        load.frame12.execute(start, g.commands.len(), draws);
                    } else {
                        g.execute(image)?;
                    }
                }
                g.memory.decay();
                g.surface_usage
                    .finish(&mut g.surfaces, g.queues[&this].1[0] == 3);
            }
            "QueueSignal" if g.is(Queue, this) && g.fences.contains_key(&b) => {
                if !g.pending || !g.fences.get_mut(&b).unwrap().defer(c) {
                    g.complete(true)?;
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
                if g.fences[&this].completed < b && g.fences[&this].queued.is_some() {
                    g.complete(true)?;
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
            "GetCompletedValue" if g.fences.contains_key(&this) => {
                if g.fences[&this].queued.is_some() {
                    g.complete(false)?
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
                    g.fences.remove(&this);
                    g.names.remove(&this);
                    self.free(this);
                }
                return Ok(refs as u64);
            }
            "Map" | "Unmap" | "AddRef" | "Release" | "GetDesc" | "GetHeapProperties"
                if g.is(Resource, this) || g.is(MemoryHeap, this) =>
            {
                return self.memory_call12(method, cpu, image);
            }
            "ResetAllocator" if g.is(Allocator, this) => {
                if g.pending_allocator == this {
                    g.complete(false)?;
                    if g.pending {
                        return Err("D3D12 allocator is in use".into());
                    }
                }
                let pool = g.allocators.get_mut(&this).unwrap();
                if pool.writer != 0 {
                    return Ok(0x80004005);
                }
                g.serial += 1;
                pool.generation = g.serial;
            }
            "ResetList" if g.is(List, this) && g.is(Allocator, b) && !g.recording => {
                if g.allocators[&b].writer != 0 || g.allocators[&b].kind != g.lists[&this].kind {
                    return Ok(dxgi::INVALID_ARG);
                }
                g.reset_list(b, c)?;
            }
            "AddRef" | "Release" if g.is(List, this) || g.is(Allocator, this) => {
                let is_list = g.is(List, this);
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
                        if let Some(pool) = g.allocators.get_mut(&old.allocator)
                            && pool.writer == this
                        {
                            pool.writer = 0
                        }
                    } else {
                        g.allocators.remove(&this);
                    }
                    g.names.remove(&this);
                    self.free(this);
                }
                return Ok(u64::from(refs));
            }
            "SetName"
                if g.fences.contains_key(&this)
                    || g.is(Indirect, this)
                    || g.is(QueryHeap, this)
                    || g.is(Queue, this)
                    || g.is(Resource, this)
                    || g.is(MemoryHeap, this)
                    || g.is(Allocator, this)
                    || g.is(List, this)
                    || g.objects.iter().any(|o| o.address == this && o.refs > 0) =>
            {
                if b == 0 {
                    g.names.remove(&this);
                } else {
                    g.names.insert(this, string(image, b, true)?);
                }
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
                if obj.refs == 0 {
                    g.names.remove(&this);
                    g.memory.priorities.remove(&this);
                }
                return Ok(obj.refs as u64);
            }
            _ => {
                if g.is(Device, this)
                    && let Some(slot) = device_slot(method)
                {
                    return Err(format!(
                        "unsupported D3D12 Device slot={slot} method={method} or invalid arguments"
                    ));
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
