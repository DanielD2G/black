//! Shared register-precise signal recovery for direct guest addresses.
#[cfg(test)]
use super::Cpu;
use super::Emit;
pub(crate) use crate::native::faults::Registration;
#[cfg(test)]
pub(crate) use crate::native::faults::register;
use crate::pe::Image;
use std::cell::Cell;
thread_local! {
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static STACK: Cell<Option<(u64,u64)>>=const{Cell::new(None)};
}
pub(super) fn in_vm() -> bool {
    STACK.get().is_some()
}
pub(super) fn stable_mapping() -> bool {
    STACK.get().is_some_and(|(start, end)| end > start)
}
pub(super) fn prove_stack(e: &mut Emit, nodes: &mut [super::ir::Node]) -> u128 {
    STACK
        .get()
        .map_or(0, |(start, end)| super::stack::prove(e, nodes, start, end))
}
pub(crate) fn with_image<T>(image: &Image, f: impl FnOnce() -> T) -> T {
    with_bounds(bounds(image), f)
}
pub(super) fn bounds(image: &Image) -> (u64, u64) {
    // Other pthreads can arm new code watches while this thread runs.
    if image.mem.on_code_write.is_some() {
        (0, 0)
    } else {
        (image.readonly_end, image.base + image.main_len as u64)
    }
}

pub(super) fn concurrent<T>(f: impl FnOnce() -> T) -> T {
    with_bounds((0, 0), f)
}

pub(super) fn with_bounds<T>(bounds: (u64, u64), f: impl FnOnce() -> T) -> T {
    let old = STACK.replace(Some(bounds));
    let result = f();
    STACK.set(old);
    result
}
#[cfg(test)]
pub(super) fn enter(
    base: *mut u8,
    cpu: &mut Cpu,
    invoke: impl FnOnce(*mut u8, &mut Cpu) -> u64,
) -> u64 {
    crate::native::faults::install();
    invoke(base, cpu)
}
#[cfg(test)]
pub(crate) fn run(
    image: &mut Image,
    cpu: &mut Cpu,
    invoke: impl FnOnce(*mut u8, &mut Cpu) -> u64,
) -> Option<u64> {
    image.sync_memory();
    Some(enter(image.jit_base(), cpu, invoke))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::jit2::{compile, flow};
    #[test]
    fn host_fault_spills_the_last_completed_guest_state() {
        let bytes = b"\x48\xff\xc0\x0f\x57\xc9\x48\x8b\x11";
        let e = compile(
            0x1000,
            |ip| Some(bytes.get((ip - 0x1000) as usize..)?.to_vec()),
            |_, _| false,
        )
        .unwrap();
        let code = flow::publish_once(&e);
        let mut cpu = Cpu::default();
        cpu.gpr[0] = u64::MAX;
        cpu.ymm[1] = [1, 2, 3, 4];
        let page = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                16384,
                libc::PROT_NONE,
                libc::MAP_PRIVATE | libc::MAP_ANON,
                -1,
                0,
            )
        };
        assert_ne!(page, libc::MAP_FAILED);
        let ip = enter(page.cast(), &mut cpu, |base, cpu| unsafe {
            code.run(cpu, base)
        });
        unsafe {
            libc::munmap(page, 16384);
        }
        assert_eq!((ip, cpu.trap, cpu.completed), (0x1006, 1, 2));
        assert_eq!((cpu.gpr[0], cpu.gpr[2]), (0, 0));
        assert_ne!(cpu.flags() & 64, 0);
        assert_eq!(cpu.ymm[1], [0, 0, 3, 4]);
    }
}
