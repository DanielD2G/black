use super::*;
use crate::win::{d3d12::Guest, load::frame::Stamp};
use std::sync::{Arc, Mutex};

pub(in crate::win::d3d11) type Shared = Arc<Mutex<Option<Owned>>>;

pub(in crate::win::d3d11) struct Owned {
    gpu: Box<Graphics>,
    swap: u64,
    measured: bool,
    frames: Vec<Frame>,
    error: Option<String>,
}

struct Frame {
    count: u64,
    pad: Option<BlackPad>,
    timing: Option<(Stamp, Stamp, Option<present::Sample>)>,
}

// A local immediate context moves as a whole with its native device and
// its pending draws. No backend job, remote client or frame wait can alias it.
unsafe impl Send for Owned {}

#[derive(Default)]
pub(crate) struct Immediate {
    active: Option<Shared>,
}

#[derive(Clone, Copy)]
pub(crate) enum Operation {
    Context(Method),
    Geometry(bool),
    /// Bindings of a stage without shaders, with its number of slots.
    Unused(u32),
    DepthState,
    RasterState,
    BlendState,
    Scissors,
    Map,
    Unmap,
    Clear,
    ClearDepth,
    Present(bool),
    Count,
}

impl Operation {
    /// Work whose cost is charged to the frame. Timing each binding would cost
    /// more than the binding.
    fn metered(self) -> bool {
        use Method::*;
        match self {
            Self::Context(method) => matches!(
                method,
                Draw | DrawIndexed | DrawInstanced | DrawIndexedInstanced | Dispatch
            ),
            Self::Clear | Self::ClearDepth => true,
            _ => false,
        }
    }
}

/// Whether the guest memory that a call names can be read from this thread.
/// Any other call goes to the dispatcher, which also reports the errors.
fn readable(method: Method, cpu: &Cpu) -> bool {
    use Method::*;
    let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
    let span = |ptr, len| len == 0 || cpu.fast.read(ptr, len).is_some();
    let stack = |len| cpu.gpr[4].checked_add(40).is_some_and(|p| span(p, len));
    match method {
        DrawInstanced => stack(8),
        DrawIndexedInstanced => stack(16),
        RSSetViewports => b as u32 <= 1 && span(c, b as u32 as usize * 24),
        OMSetRenderTargets => b as u32 <= 8 && span(c, b as u32 as usize * 8),
        OMSetRenderTargetsAndUnorderedAccessViews => false,
        VSSetShader | PSSetShader | CSSetShader => d as u32 == 0,
        VSSetConstantBuffers
        | PSSetConstantBuffers
        | CSSetConstantBuffers
        | VSSetShaderResources
        | PSSetShaderResources
        | CSSetShaderResources
        | CSSetUnorderedAccessViews
        | VSSetSamplers
        | PSSetSamplers
        | CSSetSamplers => c as u32 <= 128 && span(d, c as u32 as usize * 8),
        Draw | DrawIndexed | Dispatch | IASetInputLayout | IASetPrimitiveTopology => true,
    }
}

impl Immediate {
    pub(crate) fn prepare(&mut self, sys: &mut System, tid: u32) {
        let g = &sys.gpu;
        if g.submitter != Some(tid)
            || g.raw.is_null()
            || !sys.dxgi.devices[0].idle()
            || sys.skipped11.is_some()
        {
            return;
        }
        #[cfg(feature = "lab")]
        if g.draw.remote.is_some() {
            return;
        }
        let owner = Owned {
            gpu: Box::new(std::mem::take(&mut sys.gpu)),
            swap: sys.native_swap_handle(),
            measured: sys.load.is_some(),
            frames: Vec::new(),
            error: None,
        };
        let active = Arc::new(Mutex::new(Some(owner)));
        sys.gpu.active = Some(active.clone());
        self.active = Some(active);
    }

    pub(crate) fn finish(&mut self, sys: &mut System) -> Result<()> {
        if let Some(active) = self.active.take()
            && sys
                .gpu
                .active
                .as_ref()
                .is_some_and(|slot| Arc::ptr_eq(slot, &active))
        {
            sys.reclaim11()?;
        }
        Ok(())
    }

    pub(crate) fn pads(&self, publish: &mut impl FnMut(Option<BlackPad>)) {
        if let Some(active) = &self.active
            && let Ok(slot) = active.lock()
            && let Some(owner) = slot.as_ref()
        {
            for frame in &owner.frames {
                publish(frame.pad);
            }
        }
    }

    pub(crate) fn call(&self, cpu: &mut Cpu, op: Operation) -> Option<()> {
        let mut slot = self.active.as_ref()?.lock().ok()?;
        let owner = slot.as_mut()?;
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| owner.invoke(cpu, op))) {
            Ok(Ok(true)) => {
                cpu.gpr[0] = 0;
                Some(())
            }
            Ok(Ok(false)) => None,
            Ok(Err(error)) => {
                owner.error = Some(error);
                None
            }
            Err(_) => {
                owner.error = Some("D3D11 device operation panicked".into());
                None
            }
        }
    }
}

impl Owned {
    fn invoke(&mut self, cpu: &Cpu, op: Operation) -> Result<bool> {
        let [this, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let g = &mut *self.gpu;
        if this == 0 {
            return Ok(false);
        }
        let start = if op.metered() {
            g.chain.meter.start_draw()
        } else {
            None
        };
        if !matches!(op, Operation::Present(_) | Operation::Count) {
            if this != g.context {
                return Ok(false);
            }
            g.flush_draws()?;
        }
        match op {
            Operation::Context(method) => {
                if !readable(method, cpu) {
                    return Ok(false);
                }
                g.context_inner11(method, cpu, &cpu.fast, false)?;
            }
            Operation::Geometry(true) => {
                if g.set_indices11(cpu).is_err() {
                    return Ok(false);
                }
            }
            Operation::Geometry(false) => {
                if g.set_vertices11(cpu, &cpu.fast).is_err() {
                    return Ok(false);
                }
            }
            Operation::Unused(slots) => {
                let count = c as u32;
                if (b as u32).checked_add(count).is_none_or(|end| end > slots) {
                    return Ok(false);
                }
                let empty = count == 0
                    || cpu
                        .fast
                        .bytes(d, count as usize * 8)
                        .is_ok_and(|list| list.iter().all(|v| *v == 0));
                if !empty {
                    return Ok(false);
                }
            }
            Operation::DepthState => g.set_depth_state11(b, c as u32)?,
            Operation::RasterState => g.set_raster_state11(b)?,
            Operation::BlendState => {
                if c != 0 && cpu.fast.read(c, 16).is_none() {
                    return Ok(false);
                }
                g.set_blend_state11(b, c, d as u32, &cpu.fast)?;
            }
            Operation::Scissors => {
                if b as u32 > 16
                    || b as u32 != 0 && cpu.fast.read(c, b as u32 as usize * 16).is_none()
                {
                    return Ok(false);
                }
                g.set_scissors11(b as u32, c, &cpu.fast)?;
            }
            Operation::Map => {
                let Some(stack) = cpu.gpr[4].checked_add(40) else {
                    return Ok(false);
                };
                let Ok([flags, _, lo, hi]) = d3d12::words(&cpu.fast, stack) else {
                    return Ok(false);
                };
                let out = u64::from(lo) | u64::from(hi) << 32;
                if c as u32 != 0 || flags != 0 || out == 0 {
                    return Ok(false);
                }
                let Some(out) = cpu.fast.write(out, 16) else {
                    return Ok(false);
                };
                // Most maps are of constants.
                let mapped = g.material.remap11(b, d as u32);
                let remote = g.remote_geometry();
                let mapped = mapped.or_else(|| g.geometry.remap11(b, d as u32, &cpu.fast, remote));
                let Some((address, size)) = mapped else {
                    return Ok(false);
                };
                let pitch = u64::from(size) * 0x1_0000_0001;
                unsafe { out.cast::<[u64; 2]>().write_unaligned([address, pitch]) };
            }
            Operation::Unmap => {
                let geometry = g.geometry.mapped_buffer(b);
                if c as u32 != 0 || !geometry && !g.material.mapped_buffer(b) {
                    return Ok(false);
                }
                if g.submitted {
                    g.resume(false)?;
                }
                if geometry {
                    g.unmap_geometry11(b, &cpu.fast)?;
                } else {
                    g.unmap_material11(b, &cpu.fast)?;
                }
            }
            Operation::Clear if b != 0 => {
                let Ok(rgba) = d3d12::words::<4>(&cpu.fast, c) else {
                    return Ok(false);
                };
                if g.submitted {
                    g.resume(false)?;
                }
                g.clear_view11(b, rgba.map(f32::from_bits))?;
            }
            Operation::ClearDepth => {
                let stack = cpu.gpr[4].checked_add(40);
                let Some(stencil) = stack.and_then(|p| cpu.fast.read(p, 1)) else {
                    return Ok(false);
                };
                let depth = f32::from_bits(cpu.ymm[3][0] as u32);
                if g.submitted {
                    g.resume(false)?;
                }
                g.clear_depth11(b, c as u32, depth, unsafe { *stencil })?;
            }
            Operation::Count if this == self.swap && b != 0 => {
                let Some(dst) = cpu.fast.write(b, 4) else {
                    return Ok(false);
                };
                unsafe {
                    dst.cast::<u32>().write_unaligned(g.chain.count as u32);
                }
            }
            Operation::Present(extended)
                if this == self.swap && g.chain.presenter.is_some() && g.chain.wait.is_none() =>
            {
                if !present::valid(b as u32, c as u32, g.chain_flags())
                    || extended
                        && (d == 0
                            || cpu.fast.bytes(d, 32).is_err()
                            || cpu.fast.read64(d)? as u32 != 0
                            || cpu.fast.read64(d + 16)? != 0
                            || cpu.fast.read64(d + 24)? != 0)
                    || g.material.extra_bound() && !g.material.offscreen_bound()
                {
                    return Ok(false);
                }
                if c as u32 == 1 {
                    return Ok(true);
                }
                g.flush_draws()?;
                let start = self.measured.then(Stamp::now);
                let mut flip = Flip::take(g)?;
                let pad = flip.run(b as u32, c as u32);
                flip.restore(g);
                let pad = pad?;
                g.material.invalidate_target_reads();
                g.draw.render_target = g.material.offscreen_bound();
                g.chain.count += 1;
                let timing = start.map(|s| (s, Stamp::now(), g.chain.meter.sample(s, g.raw)));
                self.frames.push(Frame {
                    count: g.chain.count,
                    pad,
                    timing,
                });
                return Ok(true);
            }
            _ => return Ok(false),
        }
        g.chain.meter.charge_draw(start);
        Ok(true)
    }
}

impl System {
    pub(crate) fn reclaim11(&mut self) -> Result<()> {
        let Some(slot) = self.gpu.active.take() else {
            return Ok(());
        };
        let owner = slot
            .lock()
            .map_err(|_| "poisoned D3D11 device")?
            .take()
            .ok_or("missing D3D11 device")?;
        self.restore11(owner)
    }

    pub(in crate::win) fn try_reclaim11(&mut self) -> Result<Option<dxgi::jobs::Job>> {
        let Some(active) = &self.gpu.active else {
            return Ok(None);
        };
        let owner = match active.try_lock() {
            Ok(mut locked) => locked.take().ok_or("missing D3D11 device")?,
            Err(std::sync::TryLockError::WouldBlock) => {
                return Ok(Some(dxgi::jobs::Job::device_wait(active.clone())));
            }
            Err(_) => return Err("poisoned D3D11 device".into()),
        };
        self.restore11(owner)?;
        Ok(None)
    }

    fn restore11(&mut self, owner: Owned) -> Result<()> {
        self.gpu = *owner.gpu;
        self.empty_trash11();
        if let Some(error) = owner.error {
            return Err(error);
        }
        if let Some(load) = &mut self.load {
            load.world.present_batch(11, owner.frames.len());
        }
        for frame in owner.frames {
            self.update_pad(0, frame.pad);
            if let (Some(load), Some((start, end, sample))) = (&mut self.load, frame.timing) {
                if let Some(sample) = sample {
                    sample.report(&mut load.frame11);
                }
                let elapsed = load.frame11.publish_at(start, end);
                load.present11(frame.count, elapsed);
            }
            if self.guest_debug && frame.count.is_power_of_two() {
                eprintln!("compat present d3d11 count={}", frame.count);
            }
        }
        Ok(())
    }
}
