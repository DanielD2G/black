//! Private writable host pages sharing translated bytes. The guest mapping
//! stays read-only throughout a flight. Only the dispatcher creates a second
//! view, before arming, or releases it, after all flights have stopped.
use crate::pe::Image;
use std::ops::Range;
use std::ptr::NonNull;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU8, Ordering};

// Diagnostic control for measuring the existing side exit and entry guards
// on the same binary. Never consult the environment from the signal handler.
static RESUME: LazyLock<bool> =
    LazyLock::new(|| std::env::var("BLACK_STORE_RESUME").as_deref() != Ok("0"));
const RETRIES: u8 = 16;

unsafe extern "C" {
    fn mach_vm_remap(
        target: libc::mach_port_t,
        address: *mut u64,
        size: u64,
        mask: u64,
        flags: i32,
        source: libc::mach_port_t,
        from: u64,
        copy: i32,
        current: *mut i32,
        maximum: *mut i32,
        inheritance: i32,
    ) -> i32;
}

#[derive(Debug)]
struct View {
    alias: NonNull<u8>,
    // Only whole 4 KiB Windows pages with guest write permission qualify.
    writable: u16,
    code: Box<[u64]>,
    retries: AtomicU8,
}

impl Drop for View {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.alias.as_ptr().cast(), self.code.len() * 64) };
    }
}

impl View {
    #[allow(deprecated)] // Darwin Mach API provided by libSystem.
    fn new(image: &Image, va: u64, size: usize) -> Option<Self> {
        let mut writable = 0;
        for i in 0..size / 4096 {
            let p = va as usize + i * 4096;
            if matches!(image.mem.page_span(p, 4096), [4 | 0x40])
                && image.writable(p as u64, 4096).is_ok()
            {
                writable |= 1 << i;
            }
        }
        if writable == 0 {
            return None;
        }
        let mut address = 0;
        let (mut current, mut maximum) = (0, 0);
        let task = unsafe { libc::mach_task_self() };
        let from = image.jit_base().wrapping_add(va as usize);
        let status = unsafe {
            mach_vm_remap(
                task,
                &mut address,
                size as u64,
                0,
                libc::VM_FLAGS_ANYWHERE,
                task,
                from as u64,
                0,
                &mut current,
                &mut maximum,
                libc::VM_INHERIT_NONE,
            )
        };
        if status != 0 {
            return None;
        }
        if address == 0 || current & libc::PROT_WRITE == 0 {
            unsafe { libc::munmap(address as *mut _, size) };
            return None;
        }
        Some(Self {
            alias: NonNull::new(address as *mut u8)?,
            writable,
            code: vec![0; size / 64].into_boxed_slice(),
            retries: AtomicU8::new(0),
        })
    }

    fn mark(&mut self, bytes: Range<usize>) {
        let first = bytes.start / 64;
        let last = (bytes.end - 1) / 64;
        for word in first..=last {
            let lo = bytes.start.saturating_sub(word * 64);
            let hi = (bytes.end - word * 64).min(64);
            self.code[word] |= (u64::MAX << lo) & (u64::MAX >> (64 - hi));
        }
    }
}

// A two-level direct index keeps the handler bounded without allocating a
// full pointer table for a 64 GiB guest. No concurrent flight gets a pointer.
const FANOUT: usize = 1024;
type Leaf = Box<[Option<View>]>;
#[derive(Debug, Default)]
pub(crate) struct StoreMap {
    shift: u32,
    pub(super) active: usize,
    leaves: Vec<Option<Leaf>>,
}

impl StoreMap {
    pub(super) fn arm(&mut self, image: &Image, va: u64, size: usize) {
        if !*RESUME {
            return;
        }
        let Some(view) = View::new(image, va, size) else {
            return;
        };
        self.shift = size.trailing_zeros();
        let index = va as usize >> self.shift;
        if self.leaves.is_empty() {
            self.leaves
                .resize_with((image.jit_len() >> self.shift).div_ceil(FANOUT), || None);
        }
        let leaf =
            self.leaves[index / FANOUT].get_or_insert_with(|| (0..FANOUT).map(|_| None).collect());
        if leaf[index % FANOUT].replace(view).is_none() {
            self.active += 1;
        }
    }

    pub(super) fn remove(&mut self, va: u64) {
        let index = va as usize >> self.shift;
        if let Some(Some(leaf)) = self.leaves.get_mut(index / FANOUT)
            && leaf[index % FANOUT].take().is_some()
        {
            self.active -= 1;
        }
    }

    pub(super) fn mark(&mut self, va: u64, source: &Range<u64>) {
        let index = va as usize >> self.shift;
        if let Some(Some(leaf)) = self.leaves.get_mut(index / FANOUT)
            && let Some(view) = &mut leaf[index % FANOUT]
        {
            let start = source.start.saturating_sub(va) as usize;
            let end = ((source.end - va) as usize).min(1 << self.shift);
            view.mark(start..end);
        }
    }

    // The signal handler has matched the fault address to the STR.
    pub(in crate::native) fn store(&self, va: usize, width: usize, value: u64) -> bool {
        self.write(va, width, value, true)
    }

    // A naturally aligned scalar never crosses a bitmap word, a guest page
    // or a host page.
    fn write(&self, va: usize, width: usize, value: u64, fault: bool) -> bool {
        let index = va >> self.shift;
        let Some(Some(leaf)) = self.leaves.get(index / FANOUT) else {
            return false;
        };
        let Some(view) = &leaf[index % FANOUT] else {
            return false;
        };
        let offset = va & ((1 << self.shift) - 1);
        if !matches!(width, 1 | 2 | 4 | 8)
            || !va.is_multiple_of(width)
            || view.writable & (1 << (offset >> 12)) == 0
            || view.code[offset / 64] & (((1u64 << width) - 1) << (offset & 63)) != 0
        {
            return false;
        }
        // Allow a burst of initializers, but do not turn a hot data loop
        // into an unbounded stream of signals. After this, side exits feed
        // the existing mixed-page threshold and switch to entry checks.
        let retries = view.retries.load(Ordering::Relaxed);
        if fault {
            if retries >= RETRIES {
                return false;
            }
            view.retries.store(retries + 1, Ordering::Relaxed);
        } else if retries != 0 {
            // Guest stores are faulting here too. Let the host write
            // disarm the page instead of prolonging the run of faults.
            return false;
        }
        let dst = view.alias.as_ptr().wrapping_add(offset);
        unsafe {
            match width {
                1 => dst.write_volatile(value as u8),
                2 => dst.cast::<u16>().write_volatile(value as u16),
                4 => dst.cast::<u32>().write_volatile(value as u32),
                8 => dst.cast::<u64>().write_volatile(value),
                _ => return false,
            }
        }
        true
    }
}

impl super::CodeWatch {
    pub(crate) fn store_data(&self, va: usize, width: usize, value: u64) -> bool {
        self.stores.borrow().write(va, width, value, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pe::arena::page_size;

    #[test]
    fn host_data_stores_leave_the_code_and_fault_budget_intact() {
        if page_size() < 16384 || !*RESUME {
            return;
        }
        let mut v = crate::tests::vm(&[0xc3]);
        let ip = v.image.entry;
        let data = ip + 4096;
        assert!(v.table.track(&v.image, ip..ip + 1));
        assert!(v.image.code_watch().protected(data));
        for n in 0..64u32 {
            v.image.put32(data, n).unwrap();
            v.image.put64(data + 8, !u64::from(n)).unwrap();
            assert_eq!(v.image.read32(data), Ok(n));
            assert_eq!(v.image.read64(data + 8), Ok(!u64::from(n)));
            assert!(v.table.current(&v.image));
        }
        let watch = v.image.code_watch();
        for _ in 0..RETRIES {
            assert!(watch.stores.borrow().store(data as usize, 4, 1));
        }
        assert!(!watch.stores.borrow().store(data as usize, 4, 2));
        v.image.put32(data, 3).unwrap();
        assert!(!v.table.current(&v.image));
        assert_eq!(v.image.read32(data), Ok(3));

        // A later translation can mark a byte in the middle of a word.
        assert!(v.table.track(&v.image, ip..ip + 1));
        assert!(v.table.track(&v.image, data + 6..data + 7));
        v.image.put64(data, 4).unwrap();
        assert!(!v.table.current(&v.image));
        assert_eq!(v.image.read64(data), Ok(4));
        assert!(v.table.track(&v.image, ip..ip + 1));
        v.image.put32(data + 1, 5).unwrap();
        assert!(!v.table.current(&v.image));
        assert!(v.table.track(&v.image, ip..ip + 1));
        v.image.mem.on_code_write = Some(std::rc::Rc::new(|| {}));
        v.image.put64(data, 6).unwrap();
        assert!(!v.table.current(&v.image));
        assert_eq!(v.image.read64(data), Ok(6));
    }
}
