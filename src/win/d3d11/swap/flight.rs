use super::*;
use crate::win::{d3d12::Guest, load::frame::Stamp};
use std::cell::Cell;
use std::sync::{Arc, Mutex, MutexGuard};

type Shared = Arc<Mutex<Loan>>;

/// The device of the immediate context on loan to the thread that submits. Its
/// translated code calls it from here, and the loan outlives the flight: the
/// dispatcher takes the device back only for a call that needs it.
#[derive(Default)]
struct Loan {
    /// The thread that has the device. With 0, no thread, `gpu` is an empty device.
    tid: u32,
    gpu: Box<Graphics>,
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
unsafe impl Send for Loan {}

/// The dispatcher's side of a loan. While the device is away, `System::gpu` is
/// the empty one, so whoever reads it has to call `reclaim11` first.
#[derive(Default)]
pub(crate) struct Lender {
    slot: Shared,
    away: Option<u32>,
}

/// The side of one guest thread, valid for a single flight.
#[derive(Default)]
pub(crate) struct Immediate {
    slot: Option<Shared>,
    /// This thread, or 0 in a flight without the device.
    tid: u32,
    swap: u64,
    measured: bool,
    /// Whether this flight left anything for the dispatcher to look at.
    used: Cell<bool>,
}

#[derive(Clone, Copy, Debug)]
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
    Update,
    /// CopyResource, or CopySubresourceRegion with false.
    Copy(bool),
    Clear,
    ClearDepth,
    Present(bool),
    Count,
}

impl Operation {
    /// Work whose cost is charged to the frame. Timing each binding would cost
    /// more than the binding.
    fn metered(self) -> bool {
        match self {
            Self::Context(method) => method.draw_or_dispatch(),
            Self::Update | Self::Copy(_) | Self::Clear | Self::ClearDepth => true,
            _ => false,
        }
    }
}

impl Operation {
    /// Whether a survey run goes on without this call. It returns nothing that the program could use.
    #[cold]
    fn optional(self, cause: &str) -> bool {
        imports::surveying()
            && cause.starts_with("unsupported ")
            && !matches!(
                self,
                Self::Map | Self::Unmap | Self::Present(_) | Self::Count
            )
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
        // The immediate context validates the buffer handle, offset and
        // complete record. There is no argument pointer on the guest stack.
        DrawIndexedInstancedIndirect | DrawInstancedIndirect | DispatchIndirect => true,
        RSSetViewports => b as u32 <= 1 && span(c, b as u32 as usize * 24),
        OMSetRenderTargets => b as u32 <= 8 && span(c, b as u32 as usize * 8),
        OMSetRenderTargetsAndUnorderedAccessViews => false,
        VSSetShader | PSSetShader | HSSetShader | DSSetShader | CSSetShader => d as u32 == 0,
        VSSetConstantBuffers
        | PSSetConstantBuffers
        | HSSetConstantBuffers
        | DSSetConstantBuffers
        | CSSetConstantBuffers
        | VSSetShaderResources
        | PSSetShaderResources
        | HSSetShaderResources
        | DSSetShaderResources
        | CSSetShaderResources
        | CSSetUnorderedAccessViews
        | VSSetSamplers
        | PSSetSamplers
        | HSSetSamplers
        | DSSetSamplers
        | CSSetSamplers => c as u32 <= 128 && span(d, c as u32 as usize * 8),
        Draw | DrawIndexed | Dispatch | IASetInputLayout | IASetPrimitiveTopology => true,
    }
}

impl Immediate {
    pub(crate) fn prepare(&mut self, sys: &mut System, tid: u32) {
        let lent = match sys.loan11.away {
            Some(owner) => owner == tid,
            None => sys.lend11(tid),
        };
        self.tid = if lent { tid } else { 0 };
        if lent {
            self.swap = sys.native_swap_handle();
            self.measured = sys.load.is_some();
            self.slot.get_or_insert_with(|| sys.loan11.slot.clone());
        }
    }

    pub(crate) fn finish(&mut self, sys: &mut System) -> Result<()> {
        let tid = std::mem::take(&mut self.tid);
        // Another thread may have taken the device meanwhile, with all it had.
        if self.used.take() && sys.loan11.away == Some(tid) {
            sys.settle11(false)?;
        }
        Ok(())
    }

    /// Runs before every call of the context, so it stays in line.
    #[inline(always)]
    fn loan(&self) -> Option<MutexGuard<'_, Loan>> {
        if self.tid == 0 {
            return None;
        }
        let loan = self.slot.as_ref()?.lock().ok()?;
        if loan.tid != self.tid {
            return None;
        }
        Some(loan)
    }

    pub(crate) fn pads(&self, publish: &mut impl FnMut(Option<BlackPad>)) {
        if let Some(loan) = self.loan() {
            for frame in &loan.frames {
                publish(frame.pad);
            }
        }
    }

    pub(crate) fn call(&self, cpu: &mut Cpu, op: Operation) -> Option<()> {
        let mut loan = self.loan()?;
        self.used.set(true);
        let work = || loan.invoke(cpu, op, self.swap, self.measured);
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
            Ok(Ok(true)) => {
                cpu.gpr[0] = 0;
                Some(())
            }
            Ok(Ok(false)) => None,
            Ok(Err(cause)) if op.optional(&cause) => {
                imports::note(&format!("survey skipped D3D11 {op:?}: {cause}"));
                cpu.gpr[0] = 0;
                Some(())
            }
            Ok(Err(error)) => {
                loan.error = Some(error);
                None
            }
            Err(_) => {
                loan.error = Some("D3D11 device operation panicked".into());
                None
            }
        }
    }
}

impl Loan {
    fn invoke(&mut self, cpu: &Cpu, op: Operation, swap: u64, measured: bool) -> Result<bool> {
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
            g.flush_draws().or_else(imports::queued)?;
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
                let mapped =
                    mapped.or_else(|| g.geometry.remap11(b, d as u32, &cpu.fast, remote, g.raw));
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
            // These can run again, so the dispatcher reports their errors too.
            Operation::Update => {
                if g.submitted {
                    g.resume(false)?;
                }
                let done = if c as u32 == 0 && g.geometry.contains(b) {
                    g.update_geometry11(cpu, &cpu.fast)
                } else {
                    g.update_material11(cpu, &cpu.fast)
                };
                if done.is_err() {
                    return Ok(false);
                }
            }
            Operation::Copy(all) => {
                if g.material.is_shader_buffer(b) {
                    if !g.copy_buffer_fast11(all, cpu)? {
                        return Ok(false);
                    }
                } else if !matches!(g.copy_gpu11(all, cpu, &cpu.fast), Ok(None)) {
                    return Ok(false);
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
            Operation::Count if this == swap && b != 0 => {
                let Some(dst) = cpu.fast.write(b, 4) else {
                    return Ok(false);
                };
                unsafe {
                    dst.cast::<u32>().write_unaligned(g.chain.count as u32);
                }
            }
            Operation::Present(extended)
                if this == swap && g.chain.presenter.is_some() && g.chain.wait.is_none() =>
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
                let start = measured.then(Stamp::now);
                let mut flip = Flip::take(g)?;
                let pad = flip.run(b as u32, c as u32);
                flip.restore(g);
                let pad = pad?;
                g.presented11();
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
    /// Hands the device over to the thread that submits, if nothing else uses it.
    fn lend11(&mut self, tid: u32) -> bool {
        let g = &self.gpu;
        if g.submitter != Some(tid)
            || g.raw.is_null()
            || !self.dxgi.devices[0].idle()
            || self.skipped11.is_some()
        {
            return false;
        }
        #[cfg(feature = "lab")]
        if g.draw.remote.is_some() {
            return false;
        }
        let Ok(mut loan) = self.loan11.slot.lock() else {
            return false;
        };
        std::mem::swap(&mut self.gpu, &mut loan.gpu);
        loan.tid = tid;
        self.loan11.away = Some(tid);
        true
    }

    /// Takes the device back, wherever it is.
    pub(crate) fn reclaim11(&mut self) -> Result<()> {
        if self.loan11.away.is_none() {
            return Ok(());
        }
        self.settle11(true)
    }

    pub(in crate::win) fn try_reclaim11(&mut self) -> Result<Option<dxgi::jobs::Job>> {
        if self.loan11.away.is_none() {
            return Ok(None);
        }
        let busy = matches!(
            self.loan11.slot.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        );
        if busy {
            return Ok(Some(dxgi::jobs::Job::device_wait(self.loan11.slot.clone())));
        }
        self.settle11(true)?;
        Ok(None)
    }

    /// Accounts for what the thread did with the device, and ends the loan or
    /// lets it go on.
    fn settle11(&mut self, end: bool) -> Result<()> {
        let mut loan = (self.loan11.slot.lock()).map_err(|_| "poisoned D3D11 device")?;
        if end {
            std::mem::swap(&mut self.gpu, &mut loan.gpu);
            loan.tid = 0;
            self.loan11.away = None;
        }
        let device = if end { &mut self.gpu } else { &mut loan.gpu };
        let trash = std::mem::take(&mut device.trash);
        let frames = std::mem::take(&mut loan.frames);
        let error = loan.error.take();
        drop(loan);
        for ptr in trash {
            self.free(ptr);
        }
        if let Some(error) = error {
            imports::queued(error)?;
        }
        if let Some(load) = &mut self.load {
            load.world.present_batch(11, frames.len());
        }
        for frame in frames {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::fast::Context;

    const SUBMITTER: u32 = 1;
    const CONTEXT: u64 = 2;

    /// A device without a GPU, which is enough for bindings of empty slots.
    fn system(image: &Image) -> System {
        let mut sys = System::new(image);
        sys.gpu.raw = std::ptr::dangling_mut();
        sys.gpu.submitter = Some(SUBMITTER);
        sys.gpu.context = CONTEXT;
        sys
    }

    fn close(mut sys: System) {
        assert_eq!(sys.reclaim11(), Ok(()));
        assert!(!sys.gpu.raw.is_null());
        sys.gpu.raw = std::ptr::null_mut();
    }

    /// Unbinds nothing, a call that needs the device but no GPU.
    fn call(side: &Immediate, image: &Image) -> Option<()> {
        let mut cpu = Cpu {
            fast: Context::view(image),
            ..Cpu::default()
        };
        cpu.gpr[1] = CONTEXT;
        side.call(&mut cpu, Operation::Unused(16))
    }

    #[test]
    fn the_device_stays_with_its_thread_until_someone_needs_it() {
        let image = crate::tests::vm(&[0xc3]).image;
        let mut sys = system(&image);
        let mut side = Immediate::default();
        for _ in 0..3 {
            side.prepare(&mut sys, SUBMITTER);
            assert_eq!(call(&side, &image), Some(()));
            assert_eq!(side.finish(&mut sys), Ok(()));
            assert!(sys.gpu.raw.is_null() && sys.loan11.away == Some(SUBMITTER));
            // Between flights the calls go to the dispatcher.
            assert_eq!(call(&side, &image), None);
        }
        assert_eq!(sys.reclaim11(), Ok(()));
        assert!(!sys.gpu.raw.is_null() && sys.loan11.away.is_none());
        assert!(sys.loan11.slot.lock().unwrap().gpu.raw.is_null());
        close(sys);
    }

    #[test]
    fn a_flight_loses_the_device_when_another_thread_takes_it() {
        let image = crate::tests::vm(&[0xc3]).image;
        let mut sys = system(&image);
        let (mut first, mut second) = (Immediate::default(), Immediate::default());
        first.prepare(&mut sys, SUBMITTER);
        second.prepare(&mut sys, SUBMITTER + 1);
        assert_eq!(call(&first, &image), Some(()));
        assert_eq!(call(&second, &image), None);
        // The other thread submits from now on, while the first one still runs.
        assert_eq!(sys.reclaim11(), Ok(()));
        assert_eq!(call(&first, &image), None);
        sys.gpu.submitter = Some(SUBMITTER + 1);
        second.prepare(&mut sys, SUBMITTER + 1);
        assert_eq!(call(&first, &image), None);
        assert_eq!(call(&second, &image), Some(()));
        // What the second one did is not for the first one to settle.
        sys.loan11.slot.lock().unwrap().error = Some("second".into());
        assert_eq!(first.finish(&mut sys), Ok(()));
        assert_eq!(second.finish(&mut sys), Err("second".into()));
        close(sys);
    }

    #[test]
    fn a_device_in_use_makes_the_dispatcher_wait_outside() {
        let image = crate::tests::vm(&[0xc3]).image;
        let mut sys = system(&image);
        assert!(sys.try_reclaim11().unwrap().is_none());
        let mut side = Immediate::default();
        side.prepare(&mut sys, SUBMITTER);
        let slot = sys.loan11.slot.clone();
        let busy = slot.lock().unwrap();
        let wait = sys.try_reclaim11().unwrap().unwrap();
        assert_eq!(sys.loan11.away, Some(SUBMITTER));
        drop(busy);
        assert_eq!(wait.run().finish(&mut sys), Ok(false));
        assert!(sys.try_reclaim11().unwrap().is_none());
        assert_eq!(sys.loan11.away, None);
        close(sys);
    }

    #[test]
    fn indirect_commands_use_the_borrowed_context_and_validate_the_record() -> Result<()> {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = system(&image);
        let p = image.stack - 128;
        // Zero work at a nonzero offset. All three methods must read the
        // buffer, even when there is no guest stack for a direct draw.
        material::objects::describe(&mut image, p, &[17, 0, 1, 2, 3, 4])?;
        image.put64(p + 32, p)?;
        let desc = [24, 1, 0, 0, 0x10, 0];
        assert_eq!(
            sys.create_shader_buffer11(&mut image, desc, p + 32, p + 64)?,
            0
        );
        let mut cpu = Cpu {
            fast: Context::view(&image),
            ..Cpu::default()
        };
        cpu.gpr[1] = CONTEXT;
        cpu.gpr[2] = image.read64(p + 64)?;
        cpu.gpr[4] = u64::MAX;
        cpu.gpr[8] = 4;
        let mut side = Immediate::default();
        side.prepare(&mut sys, SUBMITTER);
        for method in [
            Method::DispatchIndirect,
            Method::DrawInstancedIndirect,
            Method::DrawIndexedInstancedIndirect,
        ] {
            assert_eq!(side.call(&mut cpu, Operation::Context(method)), Some(()));
        }
        side.finish(&mut sys)?;
        assert_eq!(sys.loan11.away, Some(SUBMITTER));
        side.prepare(&mut sys, SUBMITTER);
        cpu.gpr[8] = 8;
        let indexed = Operation::Context(Method::DrawIndexedInstancedIndirect);
        assert_eq!(side.call(&mut cpu, indexed), None);
        assert_eq!(
            side.finish(&mut sys).unwrap_err(),
            "D3D11 indirect argument range"
        );
        close(sys);
        Ok(())
    }

    #[test]
    fn what_the_thread_cannot_update_or_copy_is_left_to_the_dispatcher() {
        let image = crate::tests::vm(&[0xc3]).image;
        let mut sys = system(&image);
        let mut side = Immediate::default();
        side.prepare(&mut sys, SUBMITTER);
        for op in [
            Operation::Update,
            Operation::Copy(true),
            Operation::Copy(false),
        ] {
            // Neither the objects nor the stack exist.
            let mut cpu = Cpu {
                fast: Context::view(&image),
                ..Cpu::default()
            };
            cpu.gpr[1] = CONTEXT;
            cpu.gpr[2] = 64;
            cpu.gpr[4] = u64::MAX - 7;
            assert_eq!(side.call(&mut cpu, op), None);
        }
        assert_eq!(side.finish(&mut sys), Ok(()));
        close(sys);
    }

    #[test]
    fn what_a_flight_left_behind_is_settled_once() {
        let image = crate::tests::vm(&[0xc3]).image;
        let mut sys = system(&image);
        let mut side = Immediate::default();
        side.prepare(&mut sys, SUBMITTER);
        assert_eq!(call(&side, &image), Some(()));
        {
            let mut loan = sys.loan11.slot.lock().unwrap();
            loan.error = Some("lost".into());
            loan.gpu.trash.push(0);
            loan.frames.push(Frame {
                count: 1,
                pad: None,
                timing: None,
            });
        }
        let mut shown = 0;
        side.pads(&mut |_| shown += 1);
        assert_eq!(shown, 1);
        assert_eq!(side.finish(&mut sys), Err("lost".into()));
        assert_eq!(side.finish(&mut sys), Ok(()));
        let loan = sys.loan11.slot.lock().unwrap();
        assert!(loan.error.is_none() && loan.frames.is_empty() && loan.gpu.trash.is_empty());
        drop(loan);
        close(sys);
    }
}
