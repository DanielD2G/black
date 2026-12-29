//! ABI between the ARM64 call sites and leaf implementations of guest APIs.
//! The handler sees a Windows call frame. Zero commits the call, nonzero
//! requests normal dispatch with the original arguments and frame intact.
use crate::{
    native::Cpu,
    pe::Image,
    win::{System, packets},
};
use std::sync::atomic::{AtomicU64, Ordering};

mod ask;
mod crt;
mod files;
mod graphics;
pub(crate) mod jit;
mod kernel;
mod loops;
pub(crate) mod options;
mod rest;
mod wait;

pub(crate) type Handler = extern "C" fn(&mut Cpu) -> u32;

pub(crate) fn resolve(name: &str) -> Option<Handler> {
    wait::resolve(name)
        .or_else(|| tracing(name))
        .or_else(|| files::resolve(name))
        .or_else(|| kernel::resolve(name))
        .or_else(|| ask::resolve(name))
        .or_else(|| crt::resolve(name))
        .or_else(|| graphics::resolve(name))
        .or_else(|| packets::resolve(name))
}

/// No event session ever listens to a guest provider.
fn tracing(name: &str) -> Option<Handler> {
    extern "C" fn disabled(cpu: &mut Cpu) -> u32 {
        cpu.gpr[0] = 0;
        0
    }
    let (dll, op) = name.split_once('!')?;
    (matches!(op, "EventEnabled" | "EventProviderEnabled")
        && matches!(
            dll,
            "advapi32.dll" | "api-ms-win-eventing-provider-l1-1-0.dll"
        ))
    .then_some(disabled as Handler)
}

pub(crate) extern "C" fn counted(cpu: &mut Cpu, ip: u64, handler: Handler) -> u32 {
    let status = handler(cpu);
    if status == 0 {
        graphics::count(cpu, ip);
    }
    status
}

/// Run a handler for code that made the 64-bit call by itself. Says whether it
/// did the call.
#[inline]
pub(crate) fn invoke(cpu: &mut Cpu, ip: u64, handler: Handler) -> bool {
    if wait::suspended(cpu) {
        return false;
    }
    let status = if cpu.jit.counter == 0 {
        handler(cpu)
    } else {
        counted(cpu, ip, handler)
    };
    status == 0
}

impl super::Vm<'_> {
    #[inline]
    pub(super) fn finish_fast(&mut self) -> crate::pe::Result<()> {
        Self::drain_imports(&mut self.cpu, &mut self.sys)?;
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        self.finish_graphics_frame()?;
        Ok(())
    }

    #[inline]
    pub(super) fn drain_imports(cpu: &mut Cpu, sys: &mut System) -> crate::pe::Result<()> {
        let fast = std::mem::take(&mut cpu.fast);
        // All pointers refer to the pinned state of this stopped thread.
        if let Some(load) = sys.load.as_mut() {
            load.world.section_runs += fast.section_runs;
            load.world.section_updates += fast.section_updates;
        }
        if fast.files != 0 {
            files::finish(unsafe { &mut *(fast.files as *mut files::State) }, sys);
        }
        if fast.wait != 0 {
            // A suspended flight may own an interrupted timed wait.
            wait::finish(unsafe { &mut *(fast.wait as *mut wait::State) }, sys);
        }
        let graphics = fast.graphics;
        if graphics != 0 {
            // This thread finished executing. Its queue is now exclusively ours.
            graphics::finish(unsafe { &mut *(graphics as *mut graphics::State) }, sys)?;
        }
        Ok(())
    }

    pub(crate) fn instrumented(&self) -> bool {
        self.sys.load.as_ref().is_some_and(|load| load.detail)
    }
}

// A snapshot in Cpu is borrowed only for one native invocation. Context
// copies (callbacks and saved threads) must be refreshed before re-entry.
#[derive(Default, Debug, PartialEq, Clone)]
pub(crate) struct Context {
    pub(crate) tid: u32,
    pub(super) solo: bool,
    pub(super) service: bool,
    /// Set inside a callback that Black calls. The caller below still holds the
    /// world lock, so only the dispatcher, which gives it up, may block here.
    pub(crate) nested: bool,
    section_runs: u64,
    section_updates: u64,
    pub(crate) base: u64,
    pub(crate) mem: usize,
    pub(crate) len: usize,
    pub(crate) files: usize,
    pub(crate) audio: usize,
    pub(crate) wait: usize,
    pub(crate) kernel: usize,
    pub(crate) crt: usize,
    pub(crate) graphics: usize,
    /// What a 32-bit program calls, see `wow::gates`.
    pub(crate) gates: usize,
    pub(crate) leaves: Leaves,
    pages: usize,
    armed: usize,
    shift: u32,
    main_start: u64,
    main_end: u64,
}

/// Host addresses for the assembly in `jit2::flow::narrow`, checked once for the
/// whole flight. All are zero when it must not be used.
#[repr(C)]
#[derive(Default, Debug, PartialEq, Clone)]
pub(crate) struct Leaves {
    pub(crate) twins: u64,
    pub(crate) tid: u64,
    pub(crate) error: usize,
    pub(crate) tls: usize,
    pub(crate) tls_used: usize,
    pub(crate) fls: usize,
    pub(crate) fls_used: usize,
    pub(crate) waiters: usize,
}

/// Fill in `Leaves` for a flight that is otherwise ready. `twins` is where the
/// critical sections are, or zero.
pub(crate) fn leaves(cpu: &mut Cpu, twins: u64) {
    cpu.fast.leaves = if cpu.jit.counter == 0
        && (cpu.fast.solo || cpu.concurrent != 0)
        && cpu.fast.base == 0
        && cpu.fast.len >= 1 << 32
        && cpu.fast.pages != 0
    {
        kernel::leaves(cpu, twins).unwrap_or_default()
    } else {
        Leaves::default()
    };
}

/// What a thread does before it gives up its turn, see `win::sync::chain`.
pub(crate) fn help(cpu: &Cpu) {
    kernel::help(cpu);
}

/// The rest of a release that left the section free but saw a waiter.
pub(crate) fn released(cpu: &Cpu, section: u64) {
    kernel::notify_section(cpu, section);
}

impl Context {
    /// What any thread may read while the memory map stays as it is.
    pub(crate) fn view(image: &Image) -> Self {
        let mut view = Self::default();
        view.attach(image);
        view
    }

    pub(crate) fn attach(&mut self, image: &Image) {
        let (watch, shift) = image.code_watch().import_watch();
        self.base = 0;
        self.mem = image.jit_base() as usize;
        self.len = image.jit_len();
        self.pages = image.mem.import_permissions() as usize;
        self.armed = watch as usize;
        self.shift = shift;
        self.main_start = image.base;
        self.main_end = image.base + image.main_len as u64;
    }

    #[inline(always)]
    pub(crate) fn read(&self, addr: u64, bytes: usize) -> Option<*const u8> {
        self.span::<false>(addr, bytes).map(|p| p.cast_const())
    }

    #[inline(always)]
    pub(crate) fn write(&self, addr: u64, bytes: usize) -> Option<*mut u8> {
        self.span::<true>(addr, bytes)
    }

    #[inline(always)]
    fn span<const WRITE: bool>(&self, addr: u64, bytes: usize) -> Option<*mut u8> {
        let start = addr.wrapping_sub(self.base) as usize;
        if start > self.len || bytes > self.len - start || self.len == 0 {
            return None;
        }
        // The test-only flat spans have no permission or watch tables.
        if bytes != 0 && self.pages != 0 {
            let end = start + bytes - 1;
            // Arena pins both tables for the flight. map, unmap, protect
            // and arming a writable page join other flights before changes.
            let pages = self.pages as *const u8;
            for i in start >> 12..=end >> 12 {
                let prot = unsafe { *pages.add(i) };
                if if WRITE { prot != 4 } else { prot <= 1 } {
                    return None;
                }
            }
            if WRITE {
                let armed = self.armed as *const AtomicU64;
                for i in start >> self.shift..=end >> self.shift {
                    let bits = unsafe { (*armed.add(i >> 6)).load(Ordering::Acquire) };
                    if bits & (1 << (i & 63)) != 0 {
                        return None;
                    }
                }
            }
        }
        Some((self.mem + start) as *mut u8)
    }
}

#[derive(Default)]
struct Thread {
    audio: packets::Ports,
    files: files::State,
    wait: wait::State,
    kernel: kernel::State,
    crt: crt::State,
    graphics: graphics::State,
}

#[derive(Default)]
pub(crate) struct Threads(Vec<(u32, Box<Thread>)>);

impl Threads {
    #[inline]
    fn state(&mut self, tid: u32) -> &mut Thread {
        let i = self
            .0
            .binary_search_by_key(&tid, |t| t.0)
            .unwrap_or_else(|i| {
                self.0.insert(i, (tid, Box::default()));
                i
            });
        &mut self.0[i].1
    }

    // Attach before the first imported allocation, while this worker still
    // has no trained call sites. Its first small run belongs to it alone.
    pub(super) fn attach_heap(&mut self, sys: &mut System, image: &mut Image) {
        crt::prepare(&mut self.state(image.tid).crt, sys, image);
    }

    #[inline]
    pub(crate) fn prepare(&mut self, cpu: &mut Cpu, sys: &mut System, image: &mut Image) {
        let tid = image.tid;
        let state = self.state(tid);
        sys.prepare_render(&mut state.audio);
        cpu.fast.audio = std::ptr::from_ref(&state.audio) as usize;
        files::prepare(&mut state.files, sys, image);
        wait::prepare(&mut state.wait, sys, image);
        kernel::prepare(&mut state.kernel, sys, image);
        crt::prepare(&mut state.crt, sys, image);
        graphics::prepare(&mut state.graphics, sys, image);
        cpu.fast.attach(image);
        cpu.fast.tid = sys.visible_thread_id(tid);
        cpu.fast.files = std::ptr::from_mut(&mut state.files) as usize;
        cpu.fast.wait = std::ptr::from_mut(&mut state.wait) as usize;
        cpu.fast.kernel = std::ptr::from_mut(&mut state.kernel) as usize;
        cpu.fast.crt = std::ptr::from_mut(&mut state.crt) as usize;
        cpu.fast.graphics = std::ptr::from_mut(&mut state.graphics) as usize;
    }
}
