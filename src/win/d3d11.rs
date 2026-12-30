mod blend;
mod compute;
mod draw;
mod dxbc;
mod geometry;
#[cfg(feature = "lab")]
pub(super) mod lab;
mod material;
mod patch;
mod query;
mod retire;
mod state;
mod swap;
pub(crate) use swap::flight::{Immediate, Lender, Operation};
mod target;
use super::*;
pub(super) use compute::validate_dispatch;
pub(super) use draw::{Attribute, Program, Registers12};
pub(super) use dxbc::HeapBinding;
pub(super) use dxbc::{BUFFER_BASE, Binding, ComputeShader, SAMPLER_BASE, STAGE_SLOTS};

pub(super) fn compile_compute12(
    bytes: &[u8],
    registers: &mut Registers12,
) -> Result<ComputeShader> {
    dxbc::compile_compute12(bytes, &mut registers.slots, &mut registers.heaps)
}
#[cfg(feature = "ssbo-dxil")]
pub(super) fn compile_storage12(
    bytes: &[u8],
    slots: &mut Vec<(u32, u32)>,
) -> Result<ComputeShader> {
    dxbc::compile_storage12_slots(bytes, slots)
}

#[cfg(all(feature = "ssbo-dxil", feature = "wave-dxil"))]
pub(crate) use dxbc::compile_maximal12;

pub(super) use geometry::{Index, STREAMS, Stream};
use std::ffi::c_void;
pub(super) use target::target_interface;

macro_rules! context_methods {
    ($($slot:literal => $method:ident),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub(crate) enum Method { $($method = $slot),* }

        impl Method {
            pub(crate) fn parse(name: &str) -> Option<Self> {
                match name {
                    $(stringify!($method) => Some(Self::$method),)*
                    _ => None,
                }
            }
        }
    };
}
context_methods! {
    7 => VSSetConstantBuffers,
    8 => PSSetShaderResources,
    9 => PSSetShader,
    10 => PSSetSamplers,
    11 => VSSetShader,
    12 => DrawIndexed,
    13 => Draw,
    16 => PSSetConstantBuffers,
    17 => IASetInputLayout,
    20 => DrawIndexedInstanced,
    21 => DrawInstanced,
    24 => IASetPrimitiveTopology,
    25 => VSSetShaderResources,
    26 => VSSetSamplers,
    33 => OMSetRenderTargets,
    34 => OMSetRenderTargetsAndUnorderedAccessViews,
    39 => DrawIndexedInstancedIndirect,
    40 => DrawInstancedIndirect,
    41 => Dispatch,
    42 => DispatchIndirect,
    44 => RSSetViewports,
    59 => HSSetShaderResources,
    60 => HSSetShader,
    61 => HSSetSamplers,
    62 => HSSetConstantBuffers,
    63 => DSSetShaderResources,
    64 => DSSetShader,
    65 => DSSetSamplers,
    66 => DSSetConstantBuffers,
    67 => CSSetShaderResources,
    68 => CSSetUnorderedAccessViews,
    69 => CSSetShader,
    70 => CSSetSamplers,
    71 => CSSetConstantBuffers,
}

impl Method {
    fn indirect(self) -> bool {
        matches!(
            self,
            Self::DrawIndexedInstancedIndirect
                | Self::DrawInstancedIndirect
                | Self::DispatchIndirect
        )
    }

    fn draw_or_dispatch(self) -> bool {
        self.indirect()
            || matches!(
                self,
                Self::Draw
                    | Self::DrawIndexed
                    | Self::DrawInstanced
                    | Self::DrawIndexedInstanced
                    | Self::Dispatch
            )
    }
}

const DEVICE: u128 = 0x40f1bbf99d8153824e88ac77db6f6ddb;
const DEVICE1: u128 = 0x86e6cbbdbda99ca443d608efa04bfb29;
const CONTEXT1: u128 = 0xe190fa8c8b386b8e4082b5fbbb2c6faa;
const CONTEXT: u128 = 0xda906179f826af8e44fbe089c0bfa96c;
const DEVICE_CHILD: u128 = 0xaeded5b0cf44c8bc489b16b01841e5c8;
const DXGI_DEVICE: u128 = 0x4cc8445ffd88328c44e6137754ec77fa;

unsafe extern "C" {
    fn black_gpu_vertex_supported11(gpu: *mut c_void, format: u32) -> u32;
    fn black_gpu_depth_samples11(gpu: *mut c_void, format: u32, samples: u32) -> u32;
    fn black_gpu_depth_supported11(gpu: *mut c_void, format: u32) -> u32;
    fn black_gpu_sampled_depth_supported11(gpu: *mut c_void, format: u32, w: u32, h: u32) -> u32;
    fn black_gpu_color_supported11(gpu: *mut c_void, format: u32) -> u32;
    fn black_gpu_mips_supported11(gpu: *mut c_void, format: u32) -> u32;
    fn black_gpu_destroy(gpu: *mut c_void);
    fn black_gpu_destroy_ranges11(gpu: *mut c_void, ranges: *mut u64, capacity: usize) -> usize;
    fn black_gpu_flush11(gpu: *mut c_void, pending: *mut i32) -> i32;
    fn black_gpu_resume11(gpu: *mut c_void, present: i32) -> i32;
    fn black_gpu_target11(gpu: *mut c_void, width: u32, height: u32, format: u32) -> i32;
    fn black_gpu_clear(gpu: *mut c_void, rgba: *const f32) -> i32;
}

#[derive(Default)]
pub(super) struct Graphics {
    /// Guest allocations of released objects. Only the dispatcher frees them.
    trash: Vec<u64>,
    submitter: Option<u32>,
    child_table: u64,
    metadata: BTreeMap<(u64, u128), Vec<u8>>,
    raw: *mut c_void,
    draw: draw::Drawing,
    geometry: geometry::Geometry,
    material: material::Material,
    queries: query::Queries,
    blend: blend::Blend,
    state: state::States,
    chain: swap::Chain,
    device: u64,
    context: u64,
    refs: [u32; 2],
    adapter: u32,
    dxgi_device: u64,
    used: bool,
    submitted: bool,
    flags: u32,
    pub(super) removed: bool,
    target: u64,
    target_refs: target::TargetRefs,
    view: u64,
    width: u32,
    height: u32,
    format: u32,
}

impl Graphics {
    fn resume(&mut self, present: bool) -> Result<()> {
        check(
            unsafe { black_gpu_resume11(self.raw, i32::from(present)) },
            "resume",
        )?;
        self.submitted = false;
        Ok(())
    }

    fn clear_view11(&mut self, view: u64, rgba: [f32; 4]) -> Result<()> {
        if view != self.view || self.material.extra_bound() {
            return self.clear_attachment11(view, rgba);
        }
        self.material.invalidate_target_reads();
        #[cfg(feature = "lab")]
        if let Some(remote) = self.draw.remote.as_mut() {
            return remote.clear(rgba);
        }
        check(unsafe { black_gpu_clear(self.raw, rgba.as_ptr()) }, "clear")
    }

    fn has_children(&self) -> bool {
        self.target != 0
            || self.view != 0
            || self.draw.live()
            || self.geometry.live()
            || self.material.live()
            || self.queries.live()
            || self.blend.live()
            || self.state.live()
    }

    fn add_ref(&mut self, context: bool) -> Result<u64> {
        let refs = &mut self.refs[usize::from(context)];
        *refs = refs.checked_add(1).ok_or("D3D11 reference overflow")?;
        Ok(u64::from(*refs))
    }
}

impl Drop for Graphics {
    fn drop(&mut self) {
        unsafe { black_gpu_destroy(self.raw) }
    }
}

fn check(status: i32, operation: &str) -> Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(format!("Vulkan {operation} returned {status}"))
    }
}

fn words<const N: usize>(image: &Image, addr: u64) -> Result<[u32; N]> {
    let p = image.offset(addr, N * 4)?;
    Ok(std::array::from_fn(|i| {
        u32::from_le_bytes(image.mem[p + i * 4..p + i * 4 + 4].try_into().unwrap())
    }))
}

/// What a format can do as a depth texture, or as a view of one.
fn depth_support(format: u32, raw: *mut c_void) -> u32 {
    let Some(depth) = material::DepthFormat::any(format) else {
        return 0;
    };
    if unsafe { black_gpu_depth_supported11(raw, depth.base) } == 0 {
        return 0;
    }
    if format != depth.sampled {
        return 0x20 | if format == depth.view { 0x10000 } else { 0 };
    }
    if unsafe { black_gpu_sampled_depth_supported11(raw, depth.base, 1, 1) } == 0 {
        return 0;
    }
    let msaa = [2, 4, 8]
        .into_iter()
        .any(|n| depth_samples(depth.base, raw, n));
    0x20 | 0x100 | 0x200 | 0x400 | if msaa { 0x400000 } else { 0 }
}

/// Whether depth textures of this format can have this many samples. R32 and
/// R16 are also color formats, which cannot.
fn depth_samples(format: u32, raw: *mut c_void, samples: u32) -> bool {
    !matches!(format, 41 | 56)
        && material::DepthFormat::any(format)
            .is_some_and(|d| unsafe { black_gpu_depth_samples11(raw, d.base, samples) } != 0)
}

fn format_support(format: u32, raw: *mut c_void) -> u32 {
    let vertex = 0x1 | 0x2;
    let index = 0x1 | 0x4;
    let sample = 0x20 | 0x80 | 0x200 | 0x1000 | 0x20000;
    if raw.is_null() {
        return match format {
            2 => vertex,
            28 => 0x20 | 0x4000 | 0x80000,
            _ => 0,
        };
    }
    let vertex = if unsafe { black_gpu_vertex_supported11(raw, format) } != 0 {
        vertex
    } else {
        0
    };
    let color = unsafe { black_gpu_color_supported11(raw, format) };
    let mips = if unsafe { black_gpu_mips_supported11(raw, format) } != 0 {
        0x2000
    } else {
        0
    };
    let target =
        mips | if color & 1 != 0 { 0x4000 } else { 0 } | if color & 2 != 0 { 0x8000 } else { 0 };
    let depth = depth_support(format, raw);
    let storage = material::storage::support(raw, format);
    storage
        | match format {
            6 => vertex,
            42 => {
                index
                    | vertex
                    | (target & 0x4000)
                    | if color != 0 {
                        0x20 | 0x100 | 0x1000 | 0x20000
                    } else {
                        0
                    }
            }
            57 => index,
            1 | 9 | 15 | 23 | 27 | 33 | 39 | 48 | 53 | 60 | 90 if color != 0 => 0x20 | depth,
            28 => vertex | sample | target | 0x4000 | 0x80000 | 0x40,
            87 => sample | target | 0x4000,
            _ => {
                let mut flags = vertex | depth;
                if unsafe { material::black_gpu_sample_layout(raw, format) }.bytes != 0 {
                    flags |= sample | target;
                    if matches!(format, 10 | 29) {
                        flags |= 0x40;
                    }
                }
                flags
            }
        }
}
impl System {
    fn object(&mut self, image: &mut Image) -> Result<u64> {
        self.gpu.used = true;
        if self.gpu.child_table == 0 {
            let obj = self.interface11(
                image,
                &[
                    (3, "GetDevice"),
                    (4, "GetPrivateData"),
                    (5, "SetPrivateData"),
                    (6, "SetPrivateDataInterface"),
                    (7, "Unsupported"),
                    (8, "Unsupported"),
                    (9, "Unsupported"),
                    (10, "Unsupported"),
                    (11, "Unsupported"),
                ],
            )?;
            self.gpu.child_table = image.read64(obj)?;
        }
        let ptr = self.alloc(image, 8)?;
        image.put64(ptr, self.gpu.child_table)?;
        Ok(ptr)
    }

    fn interface11(&mut self, image: &mut Image, methods: &[(u64, &str)]) -> Result<u64> {
        let end = methods.iter().map(|m| m.0).max().unwrap_or(2).max(2);
        let obj = self.alloc(image, (end + 2) * 8)?;
        image.put64(obj, obj + 8)?;
        let module = self.module("d3d11.dll").ok_or("D3D11 module missing")?;
        if end >= 42 {
            let fallback = self.resolve(image, module, "Unsupported".to_owned())?;
            let interface = if end <= 49 { "Device" } else { "Context" };
            for i in 3..=end {
                let missing = if self.guest_debug {
                    if methods.iter().any(|&(slot, _)| slot == i) {
                        continue;
                    }
                    self.resolve(image, module, format!("Unsupported{interface}Slot{i}"))?
                } else {
                    fallback
                };
                image.put64(obj + 8 + i * 8, missing)?;
            }
        }
        for &(slot, name) in
            methods
                .iter()
                .chain(&[(0, "QueryInterface"), (1, "AddRef"), (2, "Release")])
        {
            let addr = self.resolve(image, module, name.to_string())?;
            image.put64(obj + 8 + slot * 8, addr)?;
        }
        Ok(obj)
    }

    fn dxgi_interface11(&mut self, image: &mut Image) -> Result<u64> {
        if self.gpu.dxgi_device == 0 {
            self.gpu.dxgi_device = self.interface11(
                image,
                &[
                    (3, "Unsupported"),
                    (4, "Unsupported"),
                    (5, "Unsupported"),
                    (6, "GetParent"),
                    (7, "GetAdapter"),
                    (8, "Unsupported"),
                    (9, "Unsupported"),
                    (10, "Unsupported"),
                    (11, "Unsupported"),
                ],
            )?;
        }
        Ok(self.gpu.dxgi_device)
    }

    /// The device, and then a swap chain from the factory of its adapter.
    fn create_with_chain11(&mut self, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let sp = cpu.gpr[4];
        let argument = |image: &Image, n: u64| image.read64(sp + 8 + 8 * n);
        let [desc, chain, device, context] = [
            argument(image, 7)?,
            argument(image, 8)?,
            argument(image, 9)?,
            argument(image, 11)?,
        ];
        for out in [chain, device, context] {
            if out != 0 {
                image.put64(out, 0)?;
            }
        }
        if desc == 0 && chain != 0 {
            return Ok(dxgi::INVALID_ARG);
        }
        // The program may leave out any result, and these are needed here.
        let below = (sp - 256) & !15;
        let [made, factory, id] = [below + 192, below + 200, below + 208];
        image.put64(made, 0)?;
        let mut call = Cpu {
            gpr: cpu.gpr,
            ..Cpu::default()
        };
        call.gpr[4] = below;
        for (n, value) in [
            (4, argument(image, 4)?),
            (5, argument(image, 5)?),
            (6, argument(image, 6)?),
            (
                7,
                if device == 0 && chain != 0 {
                    made
                } else {
                    device
                },
            ),
            (8, argument(image, 10)?),
            (9, context),
        ] {
            image.put64(below + 8 + 8 * n, value)?;
        }
        let result = self.d3d11("D3D11CreateDevice", &call, image)?;
        if chain == 0 || result as u32 >> 31 != 0 {
            return Ok(result);
        }
        let own = if device == 0 { made } else { device };
        let owner = image.read64(own)?;
        image.put64(id, dxgi::IUNKNOWN as u64)?;
        image.put64(id + 8, (dxgi::IUNKNOWN >> 64) as u64)?;
        [call.gpr[1], call.gpr[2]] = [id, factory];
        let mut result = self.dxgi_call("CreateDXGIFactory", &call, image)?;
        if result == 0 {
            let factory = image.read64(factory)?;
            [call.gpr[1], call.gpr[2], call.gpr[8], call.gpr[9]] = [factory, owner, desc, chain];
            result = self.dxgi_call("CreateSwapChain", &call, image)?;
            call.gpr[1] = factory;
            self.dxgi_call("Release", &call, image)?;
        }
        if result != 0 {
            let first = if context == 0 {
                0
            } else {
                image.read64(context)?
            };
            for object in [first, owner].into_iter().filter(|o| *o != 0) {
                call.gpr[1] = object;
                self.d3d11("Release", &call, image)?;
            }
            for out in [device, context] {
                if out != 0 {
                    image.put64(out, 0)?;
                }
            }
        } else if device == 0 {
            call.gpr[1] = owner;
            self.d3d11("Release", &call, image)?;
        }
        Ok(result)
    }

    pub(super) fn d3d11(&mut self, method: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        if method == "D3D11CreateDeviceAndSwapChain" {
            return self.create_with_chain11(cpu, image);
        }
        // The 11.1 runtime also works with feature level 11.0. Keep the
        // optional driver features off in D3D11_FEATURE_D3D11_OPTIONS.
        let method = match method {
            "CopySubresourceRegion1" => "CopySubresourceRegion",
            "UpdateSubresource1" => "UpdateSubresource",
            "VSSetConstantBuffers1"
            | "PSSetConstantBuffers1"
            | "CSSetConstantBuffers1"
            | "HSSetConstantBuffers1"
            | "DSSetConstantBuffers1"
            | "GSSetConstantBuffers1"
                if image.read64(cpu.gpr[4] + 40)? == 0 && image.read64(cpu.gpr[4] + 48)? == 0 =>
            {
                &method[..method.len() - 1]
            }
            _ => method,
        };
        self.reclaim11()?;
        let start = self.gpu.chain.meter.start();
        let mut result = Ok(0);
        if self.skipped11.is_some() {
            // Queued draws fail on their own, not through the call that flushes them.
            result = self.join_graphics(false).map(|_| 0);
            if result.is_ok() {
                result = self.gpu.flush_draws().map(|_| 0);
            }
            result = self.survey11("queued draw", result);
        }
        if result.is_ok() {
            result = self.dispatch11(method, cpu, image);
            let refused = match &result {
                Err(cause) if self.skipped11.is_some() => {
                    let name = format!("d3d11.dll!{method}");
                    imports::refuse(&name, cause, cpu, image, cpu.gpr[4])
                }
                _ => None,
            };
            result = self
                .survey11(method, result)
                .map(|value| refused.unwrap_or(value));
        }
        if self.guest_debug && self.rejected11 != 0 && method.starts_with("Create") {
            // A refused object is legal, but the program may go on without it.
            if let Ok(code @ 0x8000_0000..=0xffff_ffff) = result {
                self.rejected11 -= 1;
                let view = method.ends_with("View");
                let at = cpu.gpr[if view { 8 } else { 2 }];
                let desc = words::<11>(image, at).unwrap_or_default();
                let of = if view {
                    self.gpu.material.about(cpu.gpr[2])
                } else {
                    String::new()
                };
                eprintln!("compat D3D11 rejected {method} code={code:#x} desc={desc:x?} {of}");
            }
        }
        if method == "CreateBuffer" {
            self.discard_geometry11(image.tid);
        }
        self.gpu.chain.meter.charge(start);
        self.empty_trash11();
        result
    }

    pub(super) fn empty_trash11(&mut self) {
        for ptr in std::mem::take(&mut self.gpu.trash) {
            self.free(ptr);
        }
    }

    /// In a survey run, reports each cause of failure once and lets the program
    /// go on without the call. The picture is then incomplete.
    #[cold]
    fn survey11(&mut self, method: &str, result: Result<u64>) -> Result<u64> {
        let (Some(seen), Err(cause)) = (&mut self.skipped11, &result) else {
            return result;
        };
        // Object ids differ between draws that fail alike.
        let kind = cause.split(": [").next().unwrap_or_default();
        if seen.len() < 64 && seen.insert(format!("{method} {kind}")) {
            eprintln!("compat D3D11 skipped {method}: {cause}");
        }
        Ok(if method.starts_with("Create") {
            dxgi::INVALID_ARG
        } else {
            0
        })
    }

    fn dispatch11(&mut self, method: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        self.join_graphics(false).or_else(imports::queued)?;
        if self.gpu.flush_before(method, cpu) {
            self.gpu.flush_draws().or_else(imports::queued)?;
        }
        let [this, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4];
        let raw = self.gpu.raw;
        #[cfg(feature = "lab")]
        let remote = self.gpu.draw.remote.is_some();
        #[cfg(not(feature = "lab"))]
        let remote = false;
        if method != "D3D11CreateDevice" && (raw.is_null() || this == 0) {
            return Err("missing D3D11 object".into());
        }
        if let Some(op) = Method::parse(method) {
            if op.indirect() && remote {
                return Err("D3D11 indirect commands on the display lab".into());
            }
            self.gpu.submitter = Some(image.tid);
            let parallel = self.dxgi.parallel;
            return self.gpu.context_inner11(op, cpu, image, parallel);
        }
        if this == self.gpu.device
            && match method {
                "CreateTexture2D" => words::<11>(image, b)?[7] == 3,
                "CreateTexture3D" => words::<9>(image, b)?[5] == 3,
                _ => false,
            }
        {
            return self.create_stage11(image, b, c, d, method == "CreateTexture3D");
        }
        if this == self.gpu.context
            && matches!(method, "Map" | "Unmap")
            && self.gpu.material.staging(b)
        {
            return self.map_stage11(method, cpu, image);
        }
        if this == self.gpu.context && matches!(method, "CopySubresourceRegion" | "CopyResource") {
            if self.gpu.material.is_shader_buffer(b) {
                return self.copy_buffer11(method == "CopyResource", cpu, image);
            }
            return self.copy_texture11(method, cpu, image);
        }
        if self.gpu.submitted
            && matches!(
                method,
                "Map"
                    | "Unmap"
                    | "UpdateSubresource"
                    | "GenerateMips"
                    | "ClearRenderTargetView"
                    | "ClearDepthStencilView"
                    | "CreateBuffer"
                    | "CreateTexture2D"
                    | "CreateTexture3D"
                    | "CreateSamplerState"
            )
        {
            self.gpu.resume(false)?;
        }
        match method {
            "GSSetConstantBuffers" | "GSSetShader" | "GSSetShaderResources" | "GSSetSamplers"
                if this == self.gpu.context =>
            {
                let limit = match &method[2..] {
                    "SetShaderResources" => 128,
                    "SetConstantBuffers" => 14,
                    "SetSamplers" => 16,
                    _ => 0,
                };
                let count = c as u32;
                if limit == 0 {
                    if b != 0 || d as u32 != 0 {
                        return Err(format!("unsupported D3D11 binding {method}"));
                    }
                } else {
                    if (b as u32).checked_add(count).is_none_or(|end| end > limit) {
                        return Err(format!("D3D11 binding range {method}"));
                    }
                    if count > 0 {
                        let len = count as usize * 8;
                        let p = image.offset(d, len)?;
                        if image.mem[p..p + len].iter().any(|&v| v != 0) {
                            return Err(format!("unsupported D3D11 binding {method}"));
                        }
                    }
                }
            }
            "ClearState" if this == self.gpu.context => {
                self.gpu.clear_geometry()?;
                self.gpu.clear_draw11()?;
                self.gpu.clear_blend11()?;
                self.gpu.clear_states11()?;
                self.gpu.clear_material11()?;
            }
            "Flush" if this == self.gpu.context => {
                #[cfg(feature = "lab")]
                if let Some(client) = self.gpu.draw.remote.as_mut() {
                    client.flush()?;
                    return Ok(0);
                }
                let mut pending = 0;
                check(unsafe { black_gpu_flush11(raw, &mut pending) }, "flush")?;
                self.gpu.submitted = pending != 0;
            }
            "GetType" | "GetContextFlags" if this == self.gpu.context => return Ok(0),
            "SetPrivateDataInterface" => return Ok(0x80004001),
            "SetPrivateData" | "GetPrivateData" => {
                if b == 0 {
                    return Ok(dxgi::INVALID_ARG);
                }
                let p = image.offset(b, 16)?;
                let key = (
                    this,
                    u128::from_le_bytes(image.mem[p..p + 16].try_into().unwrap()),
                );
                let map = &mut self.gpu.metadata;
                if method == "SetPrivateData" {
                    let n = c as u32 as usize;
                    if n == 0 {
                        return Ok(u64::from(map.remove(&key).is_none()));
                    }
                    if d == 0 {
                        return Ok(dxgi::INVALID_ARG);
                    }
                    if n > 65536 || (map.len() >= 4096 && !map.contains_key(&key)) {
                        return Ok(0x8007000e);
                    }
                    let p = image.offset(d, n)?;
                    map.insert(key, image.mem[p..p + n].to_vec());
                } else {
                    if c == 0 {
                        return Ok(dxgi::INVALID_ARG);
                    }
                    let [capacity] = words(image, c)?;
                    let p = image.writable(c, 4)?;
                    let Some(value) = map.get(&key) else {
                        image.mem[p..p + 4].fill(0);
                        return Ok(0x887a0002);
                    };
                    let n = value.len();
                    image.mem[p..p + 4].copy_from_slice(&(n as u32).to_le_bytes());
                    if d != 0 {
                        if (capacity as usize) < n {
                            return Ok(0x887a0003);
                        }
                        let p = image.writable(d, n)?;
                        image.mem[p..p + n].copy_from_slice(value);
                    }
                }
            }
            "GetDevice" => {
                image.put64(b, self.gpu.device)?;
                self.gpu.add_ref(false)?;
            }
            "GetAdapter" if this == self.gpu.dxgi_device => {
                return self.dxgi_device_adapter(image, self.gpu.adapter, None, b);
            }
            "GetParent" if this == self.gpu.dxgi_device => {
                return self.dxgi_device_adapter(image, self.gpu.adapter, Some(b), c);
            }
            "Unsupported" if this == self.gpu.dxgi_device => return Ok(0x887a0004),
            "QueryInterface" | "AddRef" | "Release"
                if this == self.gpu.device
                    || this == self.gpu.context
                    || this == self.gpu.dxgi_device =>
            {
                let device = this != self.gpu.context;
                let refs = &mut self.gpu.refs[usize::from(!device)];
                if method == "Release" {
                    *refs = refs.checked_sub(1).ok_or("D3D11 reference underflow")?;
                    let count = *refs;
                    if self.gpu.refs == [0; 2] {
                        self.gpu.clear_draw11()?;
                        self.gpu.clear_blend11()?;
                        self.gpu.clear_states11()?;
                        self.gpu.clear_material11()?;
                    }
                    return Ok(count as u64);
                }
                if method == "QueryInterface" {
                    if b == 0 || c == 0 {
                        return Ok(0x80004003);
                    }
                    let p = image.offset(b, 16)?;
                    let iid = u128::from_le_bytes(image.mem[p..p + 16].try_into().unwrap());
                    let ptr = match (device, iid) {
                        (true, DEVICE | DEVICE1 | dxgi::IUNKNOWN) => self.gpu.device,
                        (false, CONTEXT | CONTEXT1 | DEVICE_CHILD | dxgi::IUNKNOWN) => {
                            self.gpu.context
                        }
                        (true, DXGI_DEVICE | dxgi::OBJECT) => self.dxgi_interface11(image)?,
                        _ => {
                            image.put64(c, 0)?;
                            if self.graphics_log != 0 {
                                self.graphics_log -= 1;
                                eprintln!("compat D3D11 missing device={device} iid={iid:032x}");
                            }
                            return Ok(0x80004002);
                        }
                    };
                    image.put64(c, ptr)?;
                }
                let count = self.gpu.add_ref(!device)?;
                return Ok(if method == "AddRef" { count } else { 0 });
            }
            "CreateBlendState" | "OMSetBlendState" | "OMGetBlendState" => {
                return self.blend_call(method, cpu, image);
            }
            "CreateDepthStencilState"
            | "CreateRasterizerState"
            | "OMSetDepthStencilState"
            | "OMGetDepthStencilState"
            | "RSSetState"
            | "RSGetState"
            | "RSSetScissorRects"
            | "RSGetScissorRects" => return self.state_call11(method, cpu, image),
            "GetDesc" | "QueryInterface" | "AddRef" | "Release"
                if self.gpu.state.contains(this) =>
            {
                return self.state_call11(method, cpu, image);
            }
            "GetDesc" | "QueryInterface" | "AddRef" | "Release"
                if self.gpu.blend.contains(this) =>
            {
                return self.blend_call(method, cpu, image);
            }
            "CreateQuery" if this == self.gpu.device => {
                return self.create_query11(image, b, c, remote);
            }
            "Begin" | "End" | "GetData" if this == self.gpu.context => {
                return self.query11(method, cpu, image);
            }
            "GetDataSize" | "GetDesc" | "QueryInterface" | "AddRef" | "Release"
                if self.gpu.queries.contains(this) =>
            {
                return self.query_object11(method, cpu, image);
            }
            "CheckFormatSupport" | "CheckMultisampleQualityLevels" if this == self.gpu.device => {
                let fmt = b as u32;
                let multi = method == "CheckMultisampleQualityLevels";
                let dest = if multi { d } else { c };
                if dest == 0 || fmt > 115 || (multi && !(1..=32).contains(&(c as u32))) {
                    return Ok(dxgi::INVALID_ARG);
                }
                let flags = format_support(fmt, raw);
                let val = if multi {
                    u32::from(
                        c as u32 == 1 && flags & 0x20 != 0 || depth_samples(fmt, raw, c as u32),
                    )
                } else {
                    flags
                };
                let p = image.writable(dest, 4)?;
                image.mem[p..p + 4].copy_from_slice(&val.to_le_bytes());
            }
            "CheckFeatureSupport" if this == self.gpu.device => {
                if c == 0 {
                    return Ok(dxgi::INVALID_ARG);
                }
                match (b as u32, d as u32) {
                    (2 | 3, 8) => {
                        let [fmt] = words(image, c)?;
                        if fmt > 115 {
                            return Ok(dxgi::INVALID_ARG);
                        }
                        let v = if b as u32 == 2 {
                            format_support(fmt, raw)
                        } else if !raw.is_null()
                            && material::storage::support(raw, fmt) & 0x2000000 != 0
                        {
                            0x80
                        } else {
                            0
                        };
                        let p = image.writable(c + 4, 4)?;
                        image.mem[p..p + 4].copy_from_slice(&v.to_le_bytes());
                    }
                    (0, 8) | (1, 4) | (4, 4) | (5, 56) | (7, 4) | (8, 8) => {
                        let n = d as u32 as usize;
                        let p = image.writable(c, n)?;
                        image.mem[p..p + n].fill(0);
                    }
                    _ => return Ok(dxgi::INVALID_ARG),
                }
            }
            "GetFeatureLevel" if this == self.gpu.device => return Ok(0xb000),
            "GetDeviceRemovedReason" if this == self.gpu.device => {
                return Ok([0, dxgi::DEVICE_REMOVED][usize::from(self.gpu.removed)]);
            }
            "GetCreationFlags" if this == self.gpu.device => return Ok(self.gpu.flags as u64),
            // Discards are optional hints. Existing data can stay allocated.
            "DiscardResource" | "DiscardView" | "DiscardView1" if this == self.gpu.context => {}
            "CreateDeferredContext1"
            | "CreateBlendState1"
            | "CreateRasterizerState1"
            | "CreateDeviceContextState"
            | "OpenSharedResource1"
            | "OpenSharedResourceByName"
                if this == self.gpu.device =>
            {
                let out = match method {
                    "CreateDeviceContextState" => image.read64(sp + 64)?,
                    "OpenSharedResourceByName" => image.read64(sp + 40)?,
                    "OpenSharedResource1" => d,
                    _ => c,
                };
                if out != 0 {
                    image.put64(out, 0)?;
                }
                return Ok(0x887a0004);
            }
            "GetImmediateContext" | "GetImmediateContext1" if this == self.gpu.device => {
                image.put64(b, self.gpu.context)?;
                self.gpu.add_ref(true)?;
            }
            "D3D11CreateDevice" => {
                let levels = image.read64(sp + 40)?;
                let count = image.read64(sp + 48)? as u32;
                let sdk = image.read64(sp + 56)? as u32;
                let device = image.read64(sp + 64)?;
                let feature = image.read64(sp + 72)?;
                let context = image.read64(sp + 80)?;
                if self.graphics_log != 0 {
                    self.graphics_log -= 1;
                    eprintln!(
                        "compat D3D11CreateDevice driver={} flags={:#x} levels={} sdk={} device={} context={} active={}",
                        b as u32,
                        d as u32,
                        count,
                        sdk,
                        device != 0,
                        context != 0,
                        !raw.is_null()
                    );
                }
                for out in [device, context] {
                    if out != 0 {
                        image.put64(out, 0)?;
                    }
                }
                if feature != 0 {
                    let p = image.writable(feature, 4)?;
                    image.mem[p..p + 4].fill(0);
                }
                if b as u32 != u32::from(this == 0) {
                    return Ok(dxgi::INVALID_ARG);
                }
                if c != 0 || sdk != 7 || count > 32 || (levels == 0) != (count == 0) {
                    return Ok(dxgi::INVALID_ARG);
                }
                if count != 0 {
                    let p = image.offset(levels, count as usize * 4)?;
                    if !image.mem[p..p + count as usize * 4]
                        .as_chunks::<4>()
                        .0
                        .contains(&0xb000u32.to_le_bytes())
                    {
                        return Ok(0x887a0004);
                    }
                }
                if d as u32 & 0x42 != 0 {
                    return Ok(0x887a002d);
                }
                // Single-threaded, no internal threading, BGRA and no registry overrides.
                if d as u32 & !0xa9 != 0 {
                    return Ok(dxgi::INVALID_ARG);
                }
                let active = !raw.is_null() || remote;
                let chained = self.gpu.chain.buffers != 0 && self.dxgi.swap_handle() != 0;
                if active && (self.gpu.refs != [0; 2] || chained || self.gpu.has_children()) {
                    return Ok(0x887a0004);
                }
                let adapter = if this == 0 {
                    0
                } else if let Some(index) = self.dxgi.adapter_index(this)? {
                    index
                } else {
                    return Ok(dxgi::INVALID_ARG);
                };
                let used = self.gpu.used || self.gpu.chain.buffers != 0;
                if active && (self.gpu.adapter != adapter || used) {
                    if remote && self.gpu.adapter != adapter {
                        return Ok(0x887a0004);
                    }
                    self.gpu.clear_geometry()?;
                    #[cfg(feature = "lab")]
                    let mut client = self.gpu.draw.remote.take();
                    #[cfg(feature = "lab")]
                    if let Some(client) = &mut client {
                        client.reset()?;
                    }
                    if self.gpu.child_table != 0 {
                        self.free(self.gpu.child_table - 8);
                    }
                    if self.gpu.dxgi_device != 0 {
                        self.free(self.gpu.dxgi_device);
                    }
                    if self.gpu.blend.table != 0 {
                        self.free(self.gpu.blend.table - 8);
                    }
                    if self.gpu.state.table != 0 {
                        self.free(self.gpu.state.table - 8);
                    }
                    if self.gpu.queries.table != 0 {
                        self.free(self.gpu.queries.table - 8);
                    }
                    for table in self.gpu.material.tables {
                        if table != 0 {
                            self.free(table - 8);
                        }
                    }
                    self.free(self.gpu.device);
                    self.free(self.gpu.context);
                    self.empty_trash11();
                    let mut ranges = vec![0; self.gpu.geometry.reservations];
                    let raw = std::mem::replace(&mut self.gpu.raw, std::ptr::null_mut());
                    let n = unsafe {
                        black_gpu_destroy_ranges11(raw, ranges.as_mut_ptr(), ranges.len())
                    };
                    *self.gpu = Graphics::default();
                    for &address in &ranges[..n] {
                        self.virtual_free(image, address, 0, 0x8000)?;
                    }
                    #[cfg(feature = "lab")]
                    {
                        self.gpu.draw.remote = client;
                    }
                }
                #[cfg(feature = "lab")]
                if !remote && let Some(dir) = std::env::var_os("BLACK_LAB_DIR") {
                    if this != 0 && !self.dxgi.first_adapter(this) {
                        return Ok(dxgi::INVALID_ARG);
                    }
                    let (client, pad) = lab::Client::open(dir)?;
                    self.update_pad(0, pad);
                    self.gpu.draw.remote = Some(client);
                }
                if self.gpu.device == 0 {
                    #[cfg(feature = "lab")]
                    let remote = self.gpu.draw.remote.is_some();
                    if !self.dxgi.open_adapter(this, &mut self.gpu.raw, remote)? {
                        return Ok(dxgi::INVALID_ARG);
                    }
                    #[cfg(target_os = "android")]
                    if !remote {
                        dxgi::guest_memory(self.gpu.raw, image);
                    }
                    self.gpu.device = self.interface11(
                        image,
                        &[
                            (3, "CreateBuffer"),
                            (5, "CreateTexture2D"),
                            (6, "CreateTexture3D"),
                            (7, "CreateShaderResourceView"),
                            (8, "CreateUnorderedAccessView"),
                            (9, "CreateRenderTargetView"),
                            (10, "CreateDepthStencilView"),
                            (11, "CreateInputLayout"),
                            (12, "CreateVertexShader"),
                            (15, "CreatePixelShader"),
                            (16, "CreateHullShader"),
                            (17, "CreateDomainShader"),
                            (18, "CreateComputeShader"),
                            (20, "CreateBlendState"),
                            (21, "CreateDepthStencilState"),
                            (22, "CreateRasterizerState"),
                            (23, "CreateSamplerState"),
                            (24, "CreateQuery"),
                            // Known only by name, so that a program gets their error code.
                            (4, "CreateTexture1D"),
                            (13, "CreateGeometryShader"),
                            (14, "CreateGeometryShaderWithStreamOutput"),
                            (19, "CreateClassLinkage"),
                            (25, "CreatePredicate"),
                            (26, "CreateCounter"),
                            (27, "CreateDeferredContext"),
                            (28, "OpenSharedResource"),
                            (29, "CheckFormatSupport"),
                            (34, "GetPrivateData"),
                            (35, "SetPrivateData"),
                            (36, "SetPrivateDataInterface"),
                            (30, "CheckMultisampleQualityLevels"),
                            (33, "CheckFeatureSupport"),
                            (37, "GetFeatureLevel"),
                            (38, "GetCreationFlags"),
                            (39, "GetDeviceRemovedReason"),
                            (40, "GetImmediateContext"),
                            (42, "GetExceptionMode"),
                            (43, "GetImmediateContext1"),
                            (44, "CreateDeferredContext1"),
                            (45, "CreateBlendState1"),
                            (46, "CreateRasterizerState1"),
                            (47, "CreateDeviceContextState"),
                            (48, "OpenSharedResource1"),
                            (49, "OpenSharedResourceByName"),
                        ],
                    )?;
                    self.gpu.context = self.interface11(
                        image,
                        &[
                            (3, "GetDevice"),
                            (4, "GetPrivateData"),
                            (5, "SetPrivateData"),
                            (6, "SetPrivateDataInterface"),
                            (7, "VSSetConstantBuffers"),
                            (8, "PSSetShaderResources"),
                            (9, "PSSetShader"),
                            (10, "PSSetSamplers"),
                            (11, "VSSetShader"),
                            (12, "DrawIndexed"),
                            (13, "Draw"),
                            (14, "Map"),
                            (15, "Unmap"),
                            (16, "PSSetConstantBuffers"),
                            (17, "IASetInputLayout"),
                            (18, "IASetVertexBuffers"),
                            (19, "IASetIndexBuffer"),
                            (20, "DrawIndexedInstanced"),
                            (21, "DrawInstanced"),
                            (24, "IASetPrimitiveTopology"),
                            (22, "GSSetConstantBuffers"),
                            (23, "GSSetShader"),
                            (31, "GSSetShaderResources"),
                            (32, "GSSetSamplers"),
                            (59, "HSSetShaderResources"),
                            (60, "HSSetShader"),
                            (61, "HSSetSamplers"),
                            (62, "HSSetConstantBuffers"),
                            (63, "DSSetShaderResources"),
                            (64, "DSSetShader"),
                            (65, "DSSetSamplers"),
                            (66, "DSSetConstantBuffers"),
                            (67, "CSSetShaderResources"),
                            (68, "CSSetUnorderedAccessViews"),
                            (69, "CSSetShader"),
                            (70, "CSSetSamplers"),
                            (71, "CSSetConstantBuffers"),
                            (25, "VSSetShaderResources"),
                            (26, "VSSetSamplers"),
                            (27, "Begin"),
                            (28, "End"),
                            (29, "GetData"),
                            (33, "OMSetRenderTargets"),
                            (34, "OMSetRenderTargetsAndUnorderedAccessViews"),
                            (35, "OMSetBlendState"),
                            (36, "OMSetDepthStencilState"),
                            (39, "DrawIndexedInstancedIndirect"),
                            (40, "DrawInstancedIndirect"),
                            (41, "Dispatch"),
                            (42, "DispatchIndirect"),
                            (43, "RSSetState"),
                            (44, "RSSetViewports"),
                            (45, "RSSetScissorRects"),
                            (46, "CopySubresourceRegion"),
                            (47, "CopyResource"),
                            (48, "UpdateSubresource"),
                            (50, "ClearRenderTargetView"),
                            (53, "ClearDepthStencilView"),
                            (54, "GenerateMips"),
                            (83, "IAGetPrimitiveTopology"),
                            (89, "OMGetRenderTargets"),
                            (91, "OMGetBlendState"),
                            (92, "OMGetDepthStencilState"),
                            (94, "RSGetState"),
                            (95, "RSGetViewports"),
                            (96, "RSGetScissorRects"),
                            (110, "ClearState"),
                            (111, "Flush"),
                            (112, "GetType"),
                            (113, "GetContextFlags"),
                            (114, "FinishCommandList"),
                            (115, "CopySubresourceRegion1"),
                            (116, "UpdateSubresource1"),
                            (117, "DiscardResource"),
                            (118, "DiscardView"),
                            (119, "VSSetConstantBuffers1"),
                            (120, "HSSetConstantBuffers1"),
                            (121, "DSSetConstantBuffers1"),
                            (122, "GSSetConstantBuffers1"),
                            (123, "PSSetConstantBuffers1"),
                            (124, "CSSetConstantBuffers1"),
                            (125, "VSGetConstantBuffers1"),
                            (126, "HSGetConstantBuffers1"),
                            (127, "DSGetConstantBuffers1"),
                            (128, "GSGetConstantBuffers1"),
                            (129, "PSGetConstantBuffers1"),
                            (130, "CSGetConstantBuffers1"),
                            (131, "SwapDeviceContextState"),
                            (132, "ClearView"),
                            (133, "DiscardView1"),
                        ],
                    )?;
                    self.gpu.adapter = adapter;
                } else {
                    self.gpu.clear_draw11()?;
                    self.gpu.clear_blend11()?;
                    self.gpu.clear_states11()?;
                    self.gpu.clear_material11()?;
                }
                self.gpu.refs = [u32::from(device != 0), u32::from(context != 0)];
                self.gpu.flags = d as u32;
                if device != 0 {
                    image.put64(device, self.gpu.device)?;
                }
                if context != 0 {
                    image.put64(context, self.gpu.context)?;
                }
                if feature != 0 {
                    let p = image.writable(feature, 4)?;
                    image.mem[p..p + 4].copy_from_slice(&0xb000u32.to_le_bytes());
                }
            }
            "CreateBuffer" if this == self.gpu.device => {
                let desc = words::<6>(image, b)?;
                if desc[1] == 3 || desc[4] & 0x70 != 0 && desc[2] & 3 == 0 {
                    return self.create_shader_buffer11(image, desc, c, d);
                }
                if desc[2] == 4 {
                    return self.material_call(method, cpu, image);
                }
                return self.geometry_call(method, cpu, image);
            }
            "IASetVertexBuffers" | "IASetIndexBuffer" => {
                return self.geometry_call(method, cpu, image);
            }
            "Map" | "Unmap" | "UpdateSubresource" if self.gpu.geometry.contains(b) => {
                return self.geometry_call(method, cpu, image);
            }
            "AddRef" | "Release" if self.gpu.geometry.contains(this) => {
                return self.geometry_call(method, cpu, image);
            }
            "Map" | "Unmap" => {
                return self.material_call(method, cpu, image);
            }
            "CreateShaderResourceView"
            | "CreateUnorderedAccessView"
            | "CreateTexture3D"
            | "CreateSamplerState"
            | "GenerateMips"
            | "UpdateSubresource" => return self.material_call(method, cpu, image),
            "CreateTexture2D" if this == self.gpu.device => {
                let [
                    w,
                    h,
                    mips,
                    layers,
                    format,
                    samples,
                    quality,
                    usage,
                    bind,
                    cpu_access,
                    misc,
                ] = words(image, b)?;
                if matches!(bind, 0x28 | 0x40 | 0x48) {
                    return self.create_attachment11(
                        image,
                        [
                            w, h, mips, layers, format, samples, quality, usage, bind, cpu_access,
                            misc,
                        ],
                        c,
                        d,
                    );
                }
                if matches!(bind, 8 | 0x80 | 0x88 | 0xa8) {
                    return self.material_call(method, cpu, image);
                }
                if c != 0
                    || [mips, layers, samples, quality, misc] != [1, 1, 1, 0, 0]
                    || !matches!(format, 28 | 87)
                    || w == 0
                    || h == 0
                    || w > 4096
                    || h > 4096
                {
                    return Err(format!(
                        "unsupported D3D11 texture description {:x?} initial={}",
                        words::<11>(image, b)?,
                        c != 0
                    ));
                }
                match (usage, bind, cpu_access) {
                    (0, 0x20, 0) if self.gpu.target == 0 => {
                        #[cfg(feature = "lab")]
                        if let Some(client) = self.gpu.draw.remote.as_mut() {
                            client.offscreen(w, h, format)?;
                        }
                        if !remote {
                            check(
                                unsafe { black_gpu_target11(raw, w, h, format) },
                                "render target",
                            )?;
                        }
                        self.gpu.format = format;
                        self.gpu.width = w;
                        self.gpu.height = h;
                        self.init_target11(image)?;
                        image.put64(d, self.gpu.target)?;
                    }
                    _ => {
                        return Err(format!(
                            "unsupported D3D11 texture usage or count {:x?} target={}",
                            words::<11>(image, b)?,
                            self.gpu.target != 0
                        ));
                    }
                }
            }
            "CreateDepthStencilView" if this == self.gpu.device => {
                return self.attachment_dsv11(image, b, c, d);
            }
            "ClearDepthStencilView" if this == self.gpu.context => {
                let depth = f32::from_bits(cpu.ymm[3][0] as u32);
                let stencil = image.read64(sp + 40)? as u8;
                self.gpu.clear_depth11(b, c as u32, depth, stencil)?;
            }
            "CreateRenderTargetView" if this == self.gpu.device => {
                if b == 0 {
                    if d != 0 {
                        image.put64(d, 0)?;
                    }
                    return Ok(dxgi::INVALID_ARG);
                }
                return self.attachment_rtv11(image, b, c, d);
            }
            "ClearRenderTargetView" if this == self.gpu.context && b != 0 => {
                let rgba = words::<4>(image, c)?.map(f32::from_bits);
                self.gpu.clear_view11(b, rgba)?;
            }
            "QueryInterface"
            | "AddRef"
            | "Release"
            | "GetResource"
            | "GetType"
            | "GetDesc"
            | "SetEvictionPriority"
            | "GetEvictionPriority"
                if self.gpu.material.contains(this) =>
            {
                return self.material_object11(method, cpu, image);
            }
            "QueryInterface"
            | "AddRef"
            | "Release"
            | "GetResource"
            | "GetType"
            | "GetDesc"
            | "SetEvictionPriority"
            | "GetEvictionPriority"
                if this == self.gpu.target || this == self.gpu.view =>
            {
                return self.target_object11(method, cpu, image);
            }
            "QueryInterface" | "AddRef" | "Release" | "GetResource" | "GetDesc"
                if self.gpu.material.extra_view(this) =>
            {
                return self.attachment_object11(method, cpu, image);
            }
            _ => return self.draw_call(method, cpu, image),
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_tables_identify_missing_slots_without_changing_known_methods() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        for debug in [false, true] {
            sys.guest_debug = debug;
            for (end, interface) in [(49, "Device"), (133, "Context")] {
                let obj = sys.interface11(&mut img, &[(5, "CreateTexture2D"), (end, "Last")])?;
                let table = img.read64(obj)?;
                let name = |slot: u64| -> Result<&str> {
                    Ok(&sys.functions[&img.read64(table + slot * 8)?])
                };
                assert_eq!(name(5)?, "d3d11.dll!CreateTexture2D");
                assert_eq!(name(end)?, "d3d11.dll!Last");
                if debug {
                    assert_eq!(name(4)?, format!("d3d11.dll!Unsupported{interface}Slot4"));
                } else {
                    assert_eq!(name(4)?, "d3d11.dll!Unsupported");
                }
            }
        }
        Ok(())
    }
}
