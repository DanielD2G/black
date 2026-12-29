use super::Handler;
use crate::{native::Cpu, pe::Image, win::System};

use crate::win::heap::native::{Cache, Pool, Private};
use std::sync::Arc;

mod ctype;
mod heap;
mod math;
mod memory;
mod parse;
mod utility;
pub(super) use memory::terminated;

#[derive(Default)]
pub(crate) struct State {
    pool: Option<Arc<Pool>>,
    cache: Arc<Cache>,
    private: Private,
    initialized: bool,
    recent: std::cell::Cell<Option<heap::Recent>>,
    /// The program's own handler for math errors, and whether it does anything.
    errors: (u64, bool),
}

pub(super) fn prepare(state: &mut State, sys: &mut System, image: &mut Image) {
    state.recent.set(None);
    if state.errors.0 != sys.math_handler || !state.initialized {
        state.errors = (sys.math_handler, idle(image, sys.math_handler));
    }
    if !state.initialized {
        if enabled() {
            state.pool = Some(sys.attach_heap(image, &state.cache));
        }
        state.initialized = true;
    }
    if state.pool.is_some() {
        sys.prepare_private(&mut state.private, image.tid);
    }
}

/// The handler that programs are born with: xor eax, eax and ret.
fn idle(image: &Image, handler: u64) -> bool {
    handler == 0
        || (image.offset(handler, 3)).is_ok_and(|p| {
            matches!(image.mem[p..p + 3], [0x31 | 0x33, 0xc0, 0xc3])
        })
}

/// Whether a result that became zero concerns nobody. A library of the
/// program's own would still note the error.
fn vanishes(cpu: &Cpu) -> bool {
    // Threads::prepare pins the state for the whole native invocation.
    unsafe { (cpu.fast.crt as *const State).as_ref() }.is_some_and(|s| s.errors.1)
}

fn enabled() -> bool {
    std::env::var_os("BLACK_NATIVE_CRT").is_none_or(|v| v != "0")
}

const CRT: &str = "msvcrt.dll";
const UCRT: &str = "ucrtbase.dll";
const VC: &str = "vcruntime140.dll";

pub(super) fn redirected(name: &str) -> Option<Handler> {
    let (dll, op) = name.split_once('!')?;
    if !matches!(dll, CRT | UCRT | VC) || !enabled() {
        return None;
    }
    // A redirected allocator belongs to the DLL. Never mix its blocks with
    // process heap blocks if a subsequent realloc or free needs to fall back.
    memory::resolve(op).or_else(|| math::resolve::<false>(op))
}

// Only the import token uses the VM jump layout. A redirected DLL may
// implement a different contract, and longjmp still needs full dispatch.
extern "C" fn setjmp(cpu: &mut Cpu) -> u32 {
    let Some(frame) = cpu.fast.read(cpu.gpr[4], 8) else {
        return 1;
    };
    let Some(out) = cpu.fast.write(cpu.gpr[1], 256) else {
        return 1;
    };
    // Read RIP before writing a potentially overlapping guest buffer. The
    // ARM import stub pops the frame only after the handler commits.
    let ret = unsafe { frame.cast::<u64>().read_unaligned() };
    let data = cpu.saved_jump(ret);
    unsafe { out.cast::<[[u8; 8]; 32]>().write(data) };
    cpu.gpr[0] = 0;
    0
}

pub(super) fn resolve(name: &str) -> Option<Handler> {
    let (dll, op) = name.split_once('!')?;
    if let Some(h) = utility::resolve(dll, op) {
        return enabled().then_some(h);
    }
    let result = match dll {
        CRT | UCRT | VC if op == "__intrinsic_setjmp" && *super::options::SETJMP => {
            Some(setjmp as Handler)
        }
        CRT | UCRT | VC => memory::resolve(op)
            .or_else(|| parse::resolve(op))
            .or_else(|| math::resolve::<true>(op))
            .or_else(|| heap::resolve(op, false))
            .or_else(|| ctype::resolve(name)),
        "api-ms-win-crt-heap-l1-1-0.dll" => heap::resolve(op, false),
        _ if matches!(
            crate::win::api_set_host(dll),
            "kernel32.dll" | "kernelbase.dll"
        ) =>
        {
            heap::resolve(op, true)
        }
        "api-ms-win-crt-string-l1-1-0.dll" | "api-ms-win-crt-private-l1-1-0.dll" => {
            memory::resolve(op).or_else(|| ctype::resolve(name))
        }
        "api-ms-win-crt-convert-l1-1-0.dll" => ctype::resolve(name).or_else(|| parse::resolve(op)),
        "api-ms-win-crt-math-l1-1-0.dll" => math::resolve::<true>(op),
        _ => None,
    };
    result.filter(|_| enabled())
}

#[cfg(test)]
mod tests;
