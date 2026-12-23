//! Private native-call batch. Never borrow the shared GPU or the VM's
//! hash tables while another guest thread can be in the dispatcher.
#[cfg(any(target_os = "android", black_mac_vulkan))]
use crate::win::d3d11::{Immediate, Method as Method11, Operation};
#[cfg(any(target_os = "android", black_mac_vulkan))]
use crate::win::d3d12::{
    DeviceOp, Flight, IndirectCall, Method, Outputs, Packet, QueryCall, Recorder, TextureCopy,
    VERTEX_SLOTS, directory, layout,
};
use crate::{
    native::Cpu,
    pe::{Image, Result},
    win::System,
};

#[cfg(any(target_os = "android", black_mac_vulkan))]
mod profile;

#[derive(Default)]
pub(crate) struct State {
    tid: u32,
    calls: FlightCounts,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    profile: profile::Profile,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    recorder: Recorder,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    flight: Flight,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    immediate: Immediate,
}

pub(super) fn prepare(state: &mut State, _sys: &mut System, image: &mut Image) {
    state.tid = image.tid;
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    {
        state.immediate.prepare(_sys, image.tid);
        state.flight.prepare(&mut state.recorder, _sys, image);
    }
}

pub(in crate::vm::fast) fn pads(
    cpu: &Cpu,
    publish: impl FnMut(Option<crate::win::xinput::BlackPad>),
) {
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    if let Some(state) = unsafe { (cpu.fast.graphics as *const State).as_ref() } {
        let mut publish = publish;
        state.immediate.pads(&mut publish);
        state.flight.pads(&mut publish);
    }
    #[cfg(not(any(target_os = "android", black_mac_vulkan)))]
    let _ = (cpu, publish);
}

pub(super) fn count(cpu: &mut Cpu, ip: u64) {
    count_many(cpu, ip, 1);
}

pub(super) fn count_many(cpu: &mut Cpu, ip: u64, n: u64) {
    if cpu.fast.graphics == 0 {
        return;
    }
    // The pinned state belongs exclusively to this invocation's thread.
    let state = unsafe { &mut *(cpu.fast.graphics as *mut State) };
    state.calls.add(ip, n);
}

// A draw burst usually repeats one IP. Fold the previous burst on a
// change so dispatcher work is bounded by distinct callees, even when
// a recording cycles through many more than eight different methods.
#[derive(Default)]
struct FlightCounts {
    last: (u64, u64),
    totals: crate::hash::Numbers<u64, u64>,
}

impl FlightCounts {
    #[inline]
    fn add(&mut self, ip: u64, n: u64) {
        if self.last.0 == ip {
            self.last.1 += n;
        } else {
            self.fold();
            self.last = (ip, n);
        }
    }
    fn fold(&mut self) {
        if self.last.1 != 0 {
            let (ip, n) = std::mem::take(&mut self.last);
            *self.totals.entry(ip).or_default() += n;
        }
    }
}

#[test]
fn import_batches_merge_all_repeated_callees() {
    let mut counts = FlightCounts::default();
    for _ in 0..200 {
        for ip in 0..17 {
            counts.add(ip, 1);
        }
        counts.add(16, 127);
    }
    counts.fold();
    assert_eq!(counts.totals.len(), 17);
    assert_eq!(counts.totals[&16], 200 * 128);
    assert_eq!(counts.totals[&0], 200);
    counts.totals.clear();
    counts.fold();
    assert!(counts.totals.is_empty());
}

pub(super) fn finish(state: &mut State, sys: &mut System) -> Result<()> {
    state.calls.fold();
    for (ip, n) in state.calls.totals.drain() {
        if let Some(load) = sys.load.as_mut() {
            load.calls.fast(state.tid, ip, n);
        }
    }
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    state.immediate.finish(sys)?;
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    state.flight.finish(sys)?;
    Ok(())
}

#[cfg(not(any(target_os = "android", black_mac_vulkan)))]
pub(super) fn resolve(_: &str) -> Option<super::Handler> {
    None
}

#[cfg(any(target_os = "android", black_mac_vulkan))]
pub(super) fn resolve(name: &str) -> Option<super::Handler> {
    macro_rules! immediate {
        ($($name:literal => $op:expr),* $(,)?) => {
            match name {
                $($name => {
                    extern "C" fn call(cpu:&mut Cpu) -> u32 {
                        let Some(state) = (unsafe { (cpu.fast.graphics as *mut State).as_ref() }) else { return 1; };
                        u32::from(state.immediate.call(cpu,$op).is_none())
                    }
                    return Some(call);
                },)*
                _ => {}
            }
        }
    }
    immediate!(
        "d3d11.dll!Draw" => Operation::Context(Method11::Draw),
        "d3d11.dll!DrawInstanced" => Operation::Context(Method11::DrawInstanced),
        "d3d11.dll!DrawIndexed" => Operation::Context(Method11::DrawIndexed),
        "d3d11.dll!DrawIndexedInstanced" => Operation::Context(Method11::DrawIndexedInstanced),
        "d3d11.dll!Dispatch" => Operation::Context(Method11::Dispatch),
        "d3d11.dll!RSSetViewports" => Operation::Context(Method11::RSSetViewports),
        "d3d11.dll!OMSetRenderTargets" => Operation::Context(Method11::OMSetRenderTargets),
        "d3d11.dll!IASetInputLayout" => Operation::Context(Method11::IASetInputLayout),
        "d3d11.dll!IASetPrimitiveTopology" => Operation::Context(Method11::IASetPrimitiveTopology),
        "d3d11.dll!VSSetShader" => Operation::Context(Method11::VSSetShader),
        "d3d11.dll!PSSetShader" => Operation::Context(Method11::PSSetShader),
        "d3d11.dll!CSSetShader" => Operation::Context(Method11::CSSetShader),
        "d3d11.dll!VSSetConstantBuffers" => Operation::Context(Method11::VSSetConstantBuffers),
        "d3d11.dll!PSSetConstantBuffers" => Operation::Context(Method11::PSSetConstantBuffers),
        "d3d11.dll!CSSetConstantBuffers" => Operation::Context(Method11::CSSetConstantBuffers),
        "d3d11.dll!VSSetShaderResources" => Operation::Context(Method11::VSSetShaderResources),
        "d3d11.dll!PSSetShaderResources" => Operation::Context(Method11::PSSetShaderResources),
        "d3d11.dll!CSSetShaderResources" => Operation::Context(Method11::CSSetShaderResources),
        "d3d11.dll!VSSetSamplers" => Operation::Context(Method11::VSSetSamplers),
        "d3d11.dll!PSSetSamplers" => Operation::Context(Method11::PSSetSamplers),
        "d3d11.dll!CSSetSamplers" => Operation::Context(Method11::CSSetSamplers),
        "d3d11.dll!CSSetUnorderedAccessViews" => Operation::Context(Method11::CSSetUnorderedAccessViews),
        "d3d11.dll!GSSetShaderResources" => Operation::Unused(128),
        "d3d11.dll!GSSetConstantBuffers" => Operation::Unused(14),
        "d3d11.dll!GSSetSamplers" => Operation::Unused(16),
        "d3d11.dll!HSSetShaderResources" => Operation::Unused(128),
        "d3d11.dll!HSSetConstantBuffers" => Operation::Unused(14),
        "d3d11.dll!HSSetSamplers" => Operation::Unused(16),
        "d3d11.dll!DSSetShaderResources" => Operation::Unused(128),
        "d3d11.dll!DSSetConstantBuffers" => Operation::Unused(14),
        "d3d11.dll!DSSetSamplers" => Operation::Unused(16),
        "d3d11.dll!IASetVertexBuffers" => Operation::Geometry(false),
        "d3d11.dll!IASetIndexBuffer" => Operation::Geometry(true),
        "d3d11.dll!OMSetDepthStencilState" => Operation::DepthState,
        "d3d11.dll!RSSetState" => Operation::RasterState,
        "d3d11.dll!OMSetBlendState" => Operation::BlendState,
        "d3d11.dll!RSSetScissorRects" => Operation::Scissors,
        "d3d11.dll!Map" => Operation::Map,
        "d3d11.dll!Unmap" => Operation::Unmap,
        "d3d11.dll!ClearRenderTargetView" => Operation::Clear,
        "d3d11.dll!ClearDepthStencilView" => Operation::ClearDepth,
    );
    macro_rules! profiled {
        ($call:ident, $group:expr) => {{
            extern "C" fn measured(cpu: &mut Cpu) -> u32 {
                profile::measure(cpu, $group, $call)
            }
            let handler: super::Handler = if *profile::ENABLED && $group != 4 {
                measured
            } else {
                $call
            };
            Some(handler)
        }};
    }
    macro_rules! device {
        ($($name:literal => $op:ident $(($arg:literal))?),*) => {
            match name {
                $($name => {
                    extern "C" fn call(cpu:&mut Cpu) -> u32 {
                        let Some(state) = (unsafe { (cpu.fast.graphics as *mut State).as_ref() }) else { return 1; };
                        if state.flight.call(cpu,DeviceOp::$op $(($arg))?,&state.recorder).is_some() { return 0; }
                        let op = match DeviceOp::$op $(($arg))? {
                            DeviceOp::Present => Operation::Present(false),
                            DeviceOp::Present1 => Operation::Present(true),
                            DeviceOp::Count => Operation::Count,
                            _ => return 1,
                        };
                        u32::from(state.immediate.call(cpu,op).is_none())
                    }
                    return profiled!(call, match DeviceOp::$op $(($arg))? {
                        DeviceOp::Present | DeviceOp::Present1 | DeviceOp::Execute => 4,
                        _ => 2,
                    });
                },)*
                _ => {}
            }
        }
    }
    // These answer without the device, so they never wait for the dispatcher.
    macro_rules! answered {
        ($($name:literal => |$directory:ident, $cpu:ident| $answer:expr),* $(,)?) => {
            match name {
                $($name => {
                    extern "C" fn call($cpu: &mut Cpu) -> u32 {
                        let Some(state) = (unsafe { ($cpu.fast.graphics as *const State).as_ref() }) else { return 1; };
                        let $directory = state.recorder.directory();
                        u32::from($answer.is_none())
                    }
                    return Some(call);
                },)*
                _ => {}
            }
        }
    }
    answered!(
        "d3d12.dll!GetDesc" => |directory, cpu| directory.desc(cpu),
        "d3d12.dll!AddRef" => |directory, cpu| directory.refer::<true>(cpu),
        "d3d12.dll!Release" => |directory, cpu| directory.refer::<false>(cpu),
        "d3d12.dll!GetCopyableFootprints" => |directory, cpu| directory.device_call(cpu, layout::copyable),
        "d3d12.dll!GetResourceAllocationInfo" => |directory, cpu| directory.device_call(cpu, layout::allocated),
        "d3d12.dll!GetDescriptorHandleIncrementSize" => |directory, cpu| directory.device_call(cpu, directory::increment),
    );
    if name == "d3d12.dll!GetCompletedValue" {
        extern "C" fn call(cpu: &mut Cpu) -> u32 {
            let Some(state) = (unsafe { (cpu.fast.graphics as *const State).as_ref() }) else {
                return 1;
            };
            if state.recorder.directory().completed(cpu).is_some() {
                return 0;
            }
            u32::from(
                state
                    .flight
                    .call(cpu, DeviceOp::Completed, &state.recorder)
                    .is_none(),
            )
        }
        return Some(call);
    }
    if name == "d3d12.dll!QueueWait" && !Flight::direct_present_enabled() {
        return None;
    }
    device!(
        "d3d12.dll!QueueWait" => QueueWait,
        "d3d12.dll!GetGPUVirtualAddress" => Address,
        "d3d12.dll!GetCPUDescriptorHandleForHeapStart" => Heap(false),
        "d3d12.dll!GetGPUDescriptorHandleForHeapStart" => Heap(true),
        "d3d12.dll!CreateConstantBufferView" => Descriptor("CreateConstantBufferView"),
        "d3d12.dll!CreateShaderResourceView" => Descriptor("CreateShaderResourceView"),
        "d3d12.dll!CreateUnorderedAccessView" => Descriptor("CreateUnorderedAccessView"),
        "d3d12.dll!CreateSampler" => Descriptor("CreateSampler"),
        "d3d12.dll!CreateRenderTargetView" => RenderTarget,
        "d3d12.dll!CreateDepthStencilView" => DepthTarget,
        "d3d12.dll!ExecuteCommandLists" => Execute,
        "dxgi.dll!Present" => Present,
        "dxgi.dll!Present1" => Present1,
        "dxgi.dll!GetCurrentBackBufferIndex" => Index,
        "d3d12.dll!QueueSignal" => Signal,
        "dxgi.dll!GetLastPresentCount" => Count,
        "d3d12.dll!SetEventOnCompletion" => Wait
    );
    if name == "d3d12.dll!CopyDescriptorsSimple" && Flight::copies_enabled() {
        extern "C" fn copy(cpu: &mut Cpu) -> u32 {
            let Some(state) = (unsafe { (cpu.fast.graphics as *const State).as_ref() }) else {
                return 1;
            };
            if state.flight.copy_descriptors(cpu).is_none() {
                return 1;
            }
            cpu.gpr[0] = 0;
            0
        }
        return profiled!(copy, 1);
    }
    if name == "d3d12.dll!CopyDescriptors" && Flight::copies_enabled() {
        extern "C" fn copy(cpu: &mut Cpu) -> u32 {
            let Some(state) = (unsafe { (cpu.fast.graphics as *const State).as_ref() }) else {
                return 1;
            };
            if state.flight.copy_ranges(cpu).is_none() {
                return 1;
            }
            cpu.gpr[0] = 0;
            0
        }
        return profiled!(copy, 1);
    }
    if name == "d3d12.dll!ResetAllocator" {
        extern "C" fn reset(cpu: &mut Cpu) -> u32 {
            let Some(state) = (unsafe { (cpu.fast.graphics as *mut State).as_mut() }) else {
                return 1;
            };
            if state.recorder.reset_allocator(cpu.gpr[1]).is_none() {
                if state
                    .flight
                    .call(cpu, DeviceOp::PollAllocator, &state.recorder)
                    .is_none()
                {
                    return 1;
                }
                if cpu.gpr[0] != 0 {
                    return 0;
                }
                if state.recorder.reset_allocator(cpu.gpr[1]).is_none() {
                    return 1;
                }
            }
            cpu.gpr[0] = 0;
            0
        }
        return profiled!(reset, 3);
    }
    macro_rules! handlers {
        ($($method:ident),*) => {
            match Method::parse(name.strip_prefix("d3d12.dll!")?)? {
                $(Method::$method => {
                    extern "C" fn handle(cpu:&mut Cpu) -> u32 {
                        u32::from(enqueue(cpu,Method::$method).is_none())
                    }
                    profiled!(handle, match Method::$method {
                        Method::Close | Method::ResetList => 3,
                        _ => 0,
                    })
                },)*
                _ => None,
            }
        };
    }
    if name == "d3d12.dll!ClearDepthStencilView"
        && std::env::var_os("BLACK_FAST_CLEAR_DEPTH").is_some_and(|v| v == "0")
    {
        return None;
    }
    handlers!(
        Close,
        ClearDepthStencilView,
        ResetList,
        OMSetRenderTargets,
        ClearRenderTargetView,
        IASetVertexBuffers,
        IASetIndexBuffer,
        SetDescriptorHeaps,
        CopyResource,
        CopyBufferRegion,
        CopyTextureRegion,
        SetComputeRootUnorderedAccessView,
        SetGraphicsRootUnorderedAccessView,
        SetGraphicsRoot32BitConstants,
        SetComputeRoot32BitConstants,
        SetGraphicsRootDescriptorTable,
        SetComputeRootDescriptorTable,
        SetGraphicsRoot32BitConstant,
        SetComputeRoot32BitConstant,
        SetGraphicsRootConstantBufferView,
        SetComputeRootConstantBufferView,
        SetGraphicsRootShaderResourceView,
        SetComputeRootShaderResourceView,
        SetGraphicsRootSignature,
        SetComputeRootSignature,
        DrawIndexedInstanced,
        DrawInstanced,
        Dispatch,
        ExecuteIndirect,
        EndQuery,
        ResolveQueryData,
        OMSetStencilRef,
        IASetPrimitiveTopology,
        SetPipelineState,
        ResourceBarrier,
        RSSetScissorRects,
        RSSetViewports
    )
}

#[cfg(any(target_os = "android", black_mac_vulkan))]
#[inline(always)]
fn read<const N: usize>(cpu: &Cpu, addr: u64) -> Option<[u32; N]> {
    let p = cpu.fast.read(addr, N * 4)?;
    // Context validated the entire range. Guest buffers need not be aligned.
    Some(unsafe { p.cast::<[u32; N]>().read_unaligned() })
}

#[cfg(any(target_os = "android", black_mac_vulkan))]
#[inline(always)]
fn enqueue(cpu: &mut Cpu, method: Method) -> Option<()> {
    // This pointer is installed by Threads::prepare and withdrawn by finish_fast.
    let state = unsafe { (cpu.fast.graphics as *mut State).as_mut() }?;
    let handle = cpu.gpr[1];
    match method {
        Method::ResetList => state.recorder.reset(handle, cpu.gpr[2], cpu.gpr[8])?,
        Method::Close => state.recorder.close(handle)?,
        _ => (state.recorder).record(handle, |packets| append(cpu, method, packets))?,
    }
    if method == Method::SetPipelineState {
        state.recorder.expect(cpu.gpr[2]);
    }
    cpu.gpr[0] = 0;
    Some(())
}

#[cfg(any(target_os = "android", black_mac_vulkan))]
#[inline(always)]
fn append(cpu: &Cpu, method: Method, packets: &mut crate::win::d3d12::Writer) -> Option<()> {
    let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
    let pair = |a: u32, b: u32| u64::from(a) | u64::from(b) << 32;
    let packet = match method {
        Method::ClearDepthStencilView => Packet::clear_depth(cpu)?,
        Method::ClearRenderTargetView if d as u32 == 0 => Packet::clear(cpu)?,
        Method::ClearRenderTargetView => return None,
        Method::OMSetRenderTargets => Packet::Outputs(Box::new(Outputs::capture(cpu)?)),
        Method::IASetVertexBuffers => {
            let first = b as u32 as usize;
            let n = c as u32 as usize;
            if first + n > VERTEX_SLOTS {
                return None;
            }
            if n > 0 {
                let p = cpu.fast.read(d, n * 16)?.cast::<[u32; 4]>();
                for i in 0..n {
                    // The whole array was checked before the first append.
                    let [lo, hi, size, stride] = unsafe { p.add(i).read_unaligned() };
                    packets.push(Packet::Vertex(first + i, pair(lo, hi), [size, stride]));
                }
            }
            return Some(());
        }
        Method::IASetIndexBuffer => {
            let [lo, hi, size, format] = if b == 0 { [0; 4] } else { read(cpu, b)? };
            Packet::Index(pair(lo, hi), [size, format])
        }
        Method::SetDescriptorHeaps => {
            let n = b as u32 as usize;
            let handles = match n {
                0 => [0; 2],
                1 => {
                    let [a, b] = read(cpu, c)?;
                    [pair(a, b), 0]
                }
                2 => {
                    let [a, b, c, d] = read(cpu, c)?;
                    [pair(a, b), pair(c, d)]
                }
                _ => return None,
            };
            Packet::Heaps(handles, n)
        }
        Method::CopyResource => Packet::Copy(b, c, None),
        Method::CopyTextureRegion => Packet::Texture(Box::new(TextureCopy::capture(cpu)?)),
        Method::CopyBufferRegion => {
            let [a, e, f, g] = read(cpu, cpu.gpr[4].checked_add(40)?)?;
            Packet::Copy(b, d, Some([c, pair(a, e), pair(f, g)]))
        }
        Method::SetGraphicsRoot32BitConstants | Method::SetComputeRoot32BitConstants => {
            let single = if method == Method::SetGraphicsRoot32BitConstants {
                Method::SetGraphicsRoot32BitConstant
            } else {
                Method::SetComputeRoot32BitConstant
            };
            let [start, _] = read(cpu, cpu.gpr[4].checked_add(40)?)?;
            let n = c as u32;
            if n == 0 || n > 64 || start > 64 - n {
                return None;
            }
            let p = cpu.fast.read(d, n as usize * 4)?.cast::<u32>();
            for i in 0..n {
                let value = unsafe { p.add(i as usize).read_unaligned() };
                packets.push(Packet::Root(single, [b, value.into(), (start + i).into()]));
            }
            return Some(());
        }
        Method::DrawIndexedInstanced | Method::DrawInstanced => {
            let indexed = method == Method::DrawIndexedInstanced;
            let stack = cpu.gpr[4].checked_add(40)?;
            let (base, start) = if indexed {
                let [base, _, start, _] = read(cpu, stack)?;
                (base as i32, start)
            } else {
                let [start, _] = read(cpu, stack)?;
                (0, start)
            };
            Packet::Draw([b as u32, c as u32, d as u32], indexed, base, start)
        }
        Method::Dispatch => Packet::Dispatch([b as u32, c as u32, d as u32]),
        Method::ExecuteIndirect => Packet::Indirect(Box::new(IndirectCall::capture(cpu)?)),
        // A bundle takes no queries, and the dispatcher says so.
        Method::EndQuery | Method::ResolveQueryData if packets.bundles() => return None,
        Method::EndQuery | Method::ResolveQueryData => {
            Packet::Query(Box::new(QueryCall::capture(method, cpu)?))
        }
        Method::ResourceBarrier => {
            let n = b as u32 as usize;
            if n > 1024 {
                return None;
            }
            let p = cpu.fast.read(c, n * 32)?.cast::<[u32; 8]>();
            for i in 0..n {
                let [kind, flags, lo, hi, layer, before, after, _] =
                    unsafe { p.add(i).read_unaligned() };
                packets.push(Packet::Barrier(
                    pair(kind, flags),
                    pair(lo, hi),
                    [layer, before, after],
                ));
            }
            return Some(());
        }
        Method::RSSetScissorRects if b as u32 == 0 => Packet::Scissor([0; 4]),
        Method::RSSetViewports if b as u32 == 0 => Packet::Viewport([0.; 6]),
        Method::RSSetScissorRects if b as u32 == 1 => {
            Packet::Scissor(read(cpu, c)?.map(|v| v as i32))
        }
        Method::RSSetViewports if b as u32 == 1 => {
            Packet::Viewport(read(cpu, c)?.map(f32::from_bits))
        }
        Method::RSSetScissorRects | Method::RSSetViewports => return None,
        Method::OMSetStencilRef | Method::IASetPrimitiveTopology | Method::SetPipelineState => {
            Packet::State(method, b)
        }
        _ => Packet::Root(method, [b, c, d]),
    };
    packets.push(packet);
    Some(())
}

#[cfg(all(test, any(target_os = "android", black_mac_vulkan)))]
mod tests {
    use super::*;

    #[test]
    fn native_packets_own_arguments_and_fallback_is_clean() {
        let mut cpu = Cpu::default();
        let mut state = State::default();
        state.recorder.test_list(13);
        let mut stack = [0u64; 7];
        stack[5] = u64::MAX;
        stack[6] = 7;
        cpu.fast.graphics = std::ptr::from_mut(&mut state) as usize;
        cpu.fast.base = 4096;
        cpu.fast.mem = stack.as_mut_ptr() as usize;
        cpu.fast.len = std::mem::size_of_val(&stack);
        cpu.gpr[4] = 4096;
        cpu.gpr[0] = 99;
        cpu.gpr[1] = 12;
        let draw = resolve("d3d12.dll!DrawIndexedInstanced").unwrap();
        assert_eq!(
            resolve("d3d11.dll!DrawIndexedInstanced").unwrap()(&mut cpu),
            1
        );
        assert_eq!(draw(&mut cpu), 1);
        cpu.gpr[1] = 13;
        cpu.gpr[4] += 1;
        let before = cpu.gpr;
        assert_eq!(draw(&mut cpu), 1);
        assert_eq!(cpu.gpr, before);
        let empty = |packets: &mut crate::win::d3d12::Writer| Some(packets.is_empty());
        assert_eq!(state.recorder.record(13, empty), Some(true));
        cpu.gpr[4] -= 1;
        cpu.gpr[2] = 3;
        cpu.gpr[8] = 5;
        cpu.gpr[9] = 11;
        let root = resolve("d3d12.dll!SetGraphicsRootDescriptorTable").unwrap();
        assert_eq!(root(&mut cpu), 0);
        assert_eq!(draw(&mut cpu), 0);
        stack.fill(0);
        assert_eq!((cpu.gpr[0], cpu.gpr[4]), (0, 4096));
        let recorded = state.recorder.record(13, |packets| {
            Some(matches!(
                packets.as_slice(),
                [
                    Packet::Root(Method::SetGraphicsRootDescriptorTable, [3, 5, 11]),
                    Packet::Draw([3, 5, 11], true, -1, 7)
                ]
            ))
        });
        assert_eq!(recorded, Some(true));
    }
}
