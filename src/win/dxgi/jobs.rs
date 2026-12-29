use super::*;
use crate::recorder::delivery;
use crate::vm::gate::Gate;
use std::sync::{Arc, Mutex, OnceLock};

type Apply = Box<dyn FnOnce(&mut System) -> Result<()> + Send>;
type Work = Box<dyn FnOnce() -> Apply + Send>;
type Reply = Arc<OnceLock<Mutex<Option<Apply>>>>;

// A lane is reserved under the world lock. Only the submitting pthread runs
// the work. It publishes the result before re-entering the VM so a nested
// import or a peer can join it even if the original thread is suspended.
#[derive(Default)]
pub(in crate::win) struct Lane(Option<Reply>);

pub(crate) struct Job {
    work: Option<Work>,
    reply: Reply,
    advance: bool,
}

impl Lane {
    pub(in crate::win) fn idle(&self) -> bool {
        self.0
            .as_ref()
            .is_none_or(|reply| reply.get().is_some_and(|r| r.lock().unwrap().is_none()))
    }

    pub(in crate::win) fn start<F, A>(&mut self, advance: bool, work: F) -> Job
    where
        F: FnOnce() -> A + Send + 'static,
        A: FnOnce(&mut System) -> Result<()> + Send + 'static,
    {
        debug_assert!(self.0.is_none());
        let reply = Reply::default();
        self.0 = Some(reply.clone());
        Job {
            work: Some(Box::new(move || Box::new(work()))),
            reply,
            advance,
        }
    }

    fn busy(&mut self) -> Option<Job> {
        let reply = self.0.as_ref()?;
        if reply.get().is_some_and(|r| r.lock().unwrap().is_none()) {
            self.0 = None;
            return None;
        }
        Some(Job {
            work: None,
            reply: reply.clone(),
            advance: false,
        })
    }
}

impl Job {
    // Wait outside the dispatcher when another pthread is encoding or
    // presenting. Leave ownership in the slot until a dispatcher can take
    // it atomically, then retry the original import without advancing IP.
    pub(in crate::win) fn device_wait<T: Send + 'static>(slot: Arc<Mutex<T>>) -> Self {
        let work: Work = Box::new(move || {
            let result = slot
                .lock()
                .map(|_| ())
                .map_err(|_| "poisoned graphics device".to_string());
            Box::new(move |_| result)
        });
        Self {
            work: Some(work),
            reply: Reply::default(),
            advance: false,
        }
    }

    /// Work that no lane has to order, after which the import runs again.
    pub(in crate::win) fn apart<F, A>(work: F) -> Self
    where
        F: FnOnce() -> A + Send + 'static,
        A: FnOnce(&mut System) -> Result<()> + Send + 'static,
    {
        Self {
            work: Some(Box::new(move || Box::new(work()))),
            reply: Reply::default(),
            advance: false,
        }
    }

    pub(in crate::win) fn advance(mut self, advance: bool) -> Self {
        self.advance = advance;
        self
    }

    /// Whether the import that waits for this is done with it.
    pub(crate) fn advances(&self) -> bool {
        self.advance
    }

    pub(crate) fn run(mut self) -> Self {
        if let Some(work) = self.work.take() {
            let apply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                .unwrap_or_else(|_| Box::new(|_| Err("graphics job panicked".into())));
            let _ = self.reply.set(Mutex::new(Some(apply)));
        } else {
            self.reply.wait();
        }
        self
    }

    pub(crate) fn finish(self, sys: &mut System) -> Result<bool> {
        // All consumers hold the world lock. Only the first applies side
        // effects. Contenders retry their own import with its original IP.
        let apply = self.reply.wait().lock().unwrap().take();
        if let Some(apply) = apply {
            apply(sys)?;
        }
        Ok(self.advance)
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // Launch may fail after detaching the context and before run().
        // Peers and the shutdown drain must never wait on an abandoned job.
        if self.work.is_some() {
            let cancelled: Apply = Box::new(|_| Err("graphics job cancelled".into()));
            let _ = self.reply.set(Mutex::new(Some(cancelled)));
        }
    }
}

// The scoped host threads are joined before the VM releases either Vulkan
// device. Its lane excludes every backend call and resource teardown while
// this token is out. Recording uses only Rust state and copied guest data.
pub(in crate::win) struct Backend(pub(in crate::win) *mut c_void);
unsafe impl Send for Backend {}

impl Backend {
    pub(in crate::win) fn raw(&self) -> *mut c_void {
        self.0
    }
}

impl System {
    pub(in crate::win) fn native_swap_handle(&self) -> u64 {
        // Replay advances input and may stop the guest after each Present.
        if self.load.as_ref().is_some_and(|load| load.replay.is_some()) {
            return 0;
        }
        self.dxgi.swap_handle()
    }

    pub(in crate::win) fn swap_device12(&self, method: &str, cpu: &Cpu) -> bool {
        self.gpu12.presenting12()
            || matches!(method, "CreateSwapChainForHwnd" | "CreateSwapChain")
                && self.gpu12.queue12(cpu.gpr[2])
    }

    pub(crate) fn parallel_graphics(&mut self, gate: &Arc<Gate>) {
        self.dxgi.parallel = true;
        self.dxgi.gate.clone_from(gate);
    }

    /// Whether translated code is about to run with the world lock held.
    pub(crate) fn hold_graphics(&mut self, held: bool) {
        self.dxgi.held = held;
    }

    /// Ends the threads that work for the guest's device.
    pub(crate) fn finish_graphics(&mut self, image: &Image) -> Result<()> {
        let queue = self.finish_queue12(image);
        self.drain_graphics().and(queue)
    }

    pub(crate) fn drain_graphics(&mut self) -> Result<()> {
        self.reclaim11()?;
        self.reclaim12()?;
        let first = self
            .join_graphics(false)
            .and_then(|_| self.gpu.flush_draws());
        let second = self.join_graphics(true);
        self.dxgi.parallel = false;
        first.and(second)
    }

    pub(in crate::win) fn join_graphics(&mut self, twelve: bool) -> Result<()> {
        if let Some(job) = self.dxgi.devices[twelve as usize].busy() {
            job.run().finish(self)?;
        }
        Ok(())
    }

    pub(crate) fn prepare_graphics(
        &mut self,
        name: &str,
        cpu: &Cpu,
        image: &Image,
    ) -> Result<Option<Job>> {
        let _call = delivery::dispatcher(
            name,
            image.tid,
            || image.read64(cpu.gpr[4]).unwrap_or(0),
            &cpu.gpr,
        );
        if (name.strip_prefix("dxgi.dll!"))
            .is_some_and(|method| self.deviceless(method, cpu.gpr[1]))
        {
            return Ok(None);
        }
        if (name.starts_with("d3d11.dll!") || name.starts_with("dxgi.dll!"))
            && let Some(job) = self.try_reclaim11()?
        {
            return Ok(Some(job));
        }
        self.refused12(cpu, image)?;
        // Another thread may have the device meanwhile.
        if let Some(method) = name.strip_prefix("d3d12.dll!")
            && let Some(job) = self.draft_job12(method, cpu, image)
        {
            return Ok(Some(job));
        }
        if name.starts_with("d3d12.dll!")
            || name.starts_with("dxgi.dll!")
            || name.ends_with("!xessD3D12Execute")
            || name.ends_with("!ffxDispatch")
        {
            let away = self.gpu12.away();
            if let Some(job) = self.try_reclaim12(name)? {
                crate::timeline::note("contended", 0, 0);
                crate::timeline::taken(name, cpu.gpr[1]);
                return Ok(Some(job));
            }
            if away {
                crate::timeline::taken(name, cpu.gpr[2]);
            }
        }
        if self.gpu12.removed
            && (name.starts_with("d3d12.dll!")
                || self.gpu12.presenting12() && name.starts_with("dxgi.dll!"))
        {
            return Ok(None);
        }
        let (twelve, method, swap) = if let Some(method) = name.strip_prefix("d3d12.dll!") {
            self.gpu12.drain_closed()?;
            if self.gpu12.list_call(cpu.gpr[1]) {
                return Ok(None);
            }
            (true, method, false)
        } else if let Some(method) = name.strip_prefix("d3d11.dll!") {
            (false, method, false)
        } else if let Some(method) = name.strip_prefix("dxgi.dll!") {
            (self.swap_device12(method, cpu), method, true)
        } else {
            return Ok(None);
        };
        if let Some(job) = self.dxgi.devices[twelve as usize].busy() {
            return Ok(Some(job));
        }
        if twelve && let Some(job) = self.queue_job12(name, cpu, image)? {
            return Ok(Some(job));
        }
        if twelve && let Some(job) = self.continue_group12(method, cpu, image)? {
            return Ok(Some(job));
        }
        if !twelve && self.gpu.flush_before(method, cpu) {
            return Ok(Some(self.gpu.draw_job(&mut self.dxgi.devices[0])));
        }
        if swap {
            if matches!(method, "Present" | "Present1")
                && self.dxgi.lookup(cpu.gpr[1]) == Some(2)
                && cpu.gpr[8] as u32 != 1
                && (twelve
                    || present::valid(cpu.gpr[2] as u32, cpu.gpr[8] as u32, self.gpu.chain_flags()))
            {
                let params = cpu.gpr[9];
                if method == "Present1"
                    && (params == 0
                        || if twelve {
                            image.offset(params, 32).is_err()
                        } else {
                            image.read64(params)? as u32 != 0
                                || image.read64(params + 16)? != 0
                                || image.read64(params + 24)? != 0
                        })
                {
                    return Ok(None);
                }
                return if twelve {
                    self.present_job12(cpu.gpr[2] as u32, cpu.gpr[8] as u32)
                } else {
                    self.present_job11(cpu.gpr[2] as u32, cpu.gpr[8] as u32)
                };
            }
            return Ok(None);
        }
        if twelve {
            self.command_job12(method, cpu, image)
        } else if method == "CreateBuffer" {
            Ok(self.create_geometry_job11(cpu, image))
        } else {
            self.command_job11(method, cpu)
        }
    }
}
