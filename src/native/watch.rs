use super::{Dispatch, Link, SPARSE_LINKS};
use crate::pe::{Image, arena::page_size};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(target_os = "macos")]
mod stores;
#[cfg(target_os = "macos")]
pub(crate) use stores::StoreMap;

const MIXED_AFTER: u32 = 3;
const HISTORY: usize = 16;

#[derive(Debug, Default)]
struct Page {
    address: *mut u8,
    protection: i32,
    armed: Cell<bool>,
    writes: Cell<u32>,
    retry_in: Cell<Option<u16>>,
    /// The digests of its guest pages, while it is armed.
    digests: RefCell<Vec<(u64, [u8; 32])>>,
}

impl Page {
    fn can_arm(&self) -> bool {
        if self.writes.get() < MIXED_AFTER {
            return true;
        }
        match self.retry_in.get() {
            None => false,
            Some(0) => true,
            Some(n) => {
                self.retry_in.set(Some(n - 1));
                false
            }
        }
    }

    fn restore(&self, size: usize) -> bool {
        self.protection & libc::PROT_WRITE == 0
            || unsafe { libc::mprotect(self.address.cast(), size, self.protection) == 0 }
    }
}

// Belongs to the memory arena. The VM alone updates the page map and
// permissions. A single-threaded flight can borrow the immutable store map.
#[derive(Debug, Default)]
pub(crate) struct CodeWatch {
    pages: RefCell<BTreeMap<u64, Page>>,
    #[cfg(target_os = "macos")]
    stores: Box<RefCell<StoreMap>>,
    // One bit per host page. Rust writes to ordinary data never need
    // the ordered map of translations or the worker stop callback.
    armed: Box<[AtomicU64]>,
    shift: u32,
    size: Cell<usize>,
    last: Cell<Option<u64>>,
    generation: Cell<u64>,
    invalidated: [Cell<u64>; HISTORY],
}

impl CodeWatch {
    pub(crate) fn new(capacity: usize) -> Self {
        let shift = page_size().trailing_zeros();
        Self {
            // Zero is a valid AtomicU64. Let the kernel supply the pages on demand.
            armed: unsafe {
                Box::<[AtomicU64]>::new_zeroed_slice((capacity >> shift).div_ceil(64)).assume_init()
            },
            shift,
            ..Self::default()
        }
    }

    pub(crate) fn import_watch(&self) -> (*const AtomicU64, u32) {
        (self.armed.as_ptr(), self.shift)
    }

    pub(crate) fn counts(&self) -> (u64, u64, usize) {
        let pages = self.pages.borrow();
        let faults = pages.values().map(|p| u64::from(p.writes.get())).sum();
        let mixed = pages
            .values()
            .filter(|p| p.writes.get() >= MIXED_AFTER && !p.armed.get())
            .count();
        (self.generation.get(), faults, mixed)
    }

    #[inline]
    pub(crate) fn overlaps(&self, range: Range<u64>) -> bool {
        if range.is_empty() {
            return false;
        }
        let first = range.start as usize >> self.shift;
        let last = (range.end - 1) as usize >> self.shift;
        let bits = &self.armed;
        (first..=last).any(|i| bits[i >> 6].load(Ordering::Relaxed) & (1 << (i & 63)) != 0)
    }
    pub(crate) fn protected(&self, va: u64) -> bool {
        let i = va as usize >> self.shift;
        self.armed
            .get(i >> 6)
            .is_some_and(|word| word.load(Ordering::Relaxed) & (1 << (i & 63)) != 0)
    }

    // A peer can already have rearmed the page by the time this thread
    // resumes. Only the invalidation history distinguishes that from an
    // unchanged mapping.
    pub(crate) fn changed_since(&self, prior: u64, source: Range<u64>) -> bool {
        self.invalidated_since(prior).is_none_or(|mut pages| {
            pages.any(|page| source.start < page.end && source.end > page.start)
        })
    }

    /// Whole host pages, possibly repeated. None means the writer lapped
    /// this reader and even pages missing from the history can be stale.
    pub(crate) fn invalidated_since(&self, prior: u64) -> Option<impl Iterator<Item = Range<u64>>> {
        let count = self.generation.get().wrapping_sub(prior);
        if count > HISTORY as u64 {
            return None;
        }
        Some((0..count).map(move |i| {
            let page = self.invalidated[prior.wrapping_add(i) as usize % HISTORY].get();
            page..page + self.size.get() as u64
        }))
    }

    /// What `digest` tells about the guest page at `va`. It is asked once for as long as nobody
    /// can write there. A page that the program may write is always read again.
    pub(crate) fn digest(
        &self,
        va: u64,
        digest: impl FnOnce() -> Option<[u8; 32]>,
    ) -> Option<[u8; 32]> {
        let pages = self.pages.borrow();
        let page = self
            .protected(va)
            .then(|| pages.get(&(va & !(self.size.get() as u64 - 1))))
            .flatten()
            .filter(|page| page.armed.get() && page.protection & libc::PROT_WRITE == 0);
        let Some(page) = page else {
            drop(pages);
            return digest();
        };
        if let Some(known) = page.digests.borrow().iter().find(|known| known.0 == va) {
            return Some(known.1);
        }
        let found = digest()?;
        page.digests.borrow_mut().push((va, found));
        Some(found)
    }

    fn invalidate(&self, va: u64, page: &Page) {
        page.digests.borrow_mut().clear();
        #[cfg(target_os = "macos")]
        self.stores.borrow_mut().remove(va);
        let i = va as usize >> self.shift;
        self.armed[i >> 6].fetch_and(!(1 << (i & 63)), Ordering::Release);
        page.armed.set(false);
        self.last.set(None);
        let seq = self.generation.get();
        self.invalidated[seq as usize % HISTORY].set(va);
        self.generation.set(seq.wrapping_add(1));
    }

    pub(crate) fn invalidate_code(&self, range: Range<u64>) {
        let size = self.size.get();
        if size == 0 || range.is_empty() {
            return;
        }
        let start = range.start & !(size as u64 - 1);
        for (&va, page) in self.pages.borrow().range(start..range.end) {
            if page.armed.get() {
                assert!(page.restore(size), "failed to unprotect guest code");
                self.invalidate(va, page);
            }
        }
    }

    pub(crate) fn note_write_fault(&self, va: u64) -> bool {
        let size = self.size.get();
        if size == 0 {
            return false;
        }
        let va = va & !(size as u64 - 1);
        let pages = self.pages.borrow();
        let Some(page) = pages.get(&va) else {
            return false;
        };
        if page.protection & libc::PROT_WRITE == 0 {
            return false;
        }
        let writes = page.writes.get().saturating_add(1);
        page.writes.set(writes);
        // A burst of writes to neighbouring data or newly generated code
        // should not disable links permanently. Back off from 16 to 4096 track
        // attempts if the data stays hot. Every retry still requires the
        // usual source validation and mprotect before publication.
        if writes >= MIXED_AFTER && page.retry_in.get().is_some() {
            page.retry_in.set(Some(16 << (writes - MIXED_AFTER).min(8)));
        }
        true
    }

    // A detached compiler can follow straight-line code into the adjacent
    // host page. Prepare only immutable mappings: never stop a running
    // worker or change protections speculatively.
    pub(crate) fn watch_next(&self, image: &Image, ip: u64, end: u64) {
        let next = ((ip >> self.shift) + 1) << self.shift;
        if next < end && !self.protected(next) && image.host_protection(next) == libc::PROT_READ {
            self.track(image, next..next + 1);
        }
    }

    fn track(&self, image: &Image, range: Range<u64>) -> bool {
        let size = page_size();
        self.size.set(size);
        if range.is_empty() || range.end > image.jit_len() as u64 {
            return false;
        }
        let start = range.start & !(size as u64 - 1);
        if self.last.get() == Some(start) && range.end <= start + size as u64 {
            #[cfg(target_os = "macos")]
            self.stores.borrow_mut().mark(start, &range);
            return true;
        }
        let mut pages = self.pages.borrow_mut();
        for va in (start..range.end).step_by(size) {
            let page = pages.entry(va).or_default();
            if !page.armed.get() {
                if !page.can_arm()
                    || (va..va + size as u64)
                        .step_by(4096)
                        .any(|p| image.has_shared_alias(p))
                {
                    return false;
                }
                let protection = image.host_protection(va);
                // A native import may be between its permission check and
                // a host store, which has no JIT fault site. Join it first.
                if protection & libc::PROT_WRITE != 0 {
                    image.mem.stop_jit();
                    #[cfg(target_os = "macos")]
                    if image.mem.on_code_write.is_none() {
                        self.stores.borrow_mut().arm(image, va, size);
                    }
                }
                let address = image.jit_base().wrapping_add(va as usize);
                if protection & libc::PROT_READ == 0
                    || (protection & libc::PROT_WRITE != 0
                        && unsafe {
                            libc::mprotect(address.cast(), size, protection & !libc::PROT_WRITE)
                                != 0
                        })
                {
                    #[cfg(target_os = "macos")]
                    self.stores.borrow_mut().remove(va);
                    return false;
                }
                page.address = address;
                page.protection = protection;
                // Generated code often stays RWX after the compiler stops
                // writing it. A retry still arms the page before sharing any
                // translation, and does not cache a digest of writable code.
                let retry = protection & libc::PROT_WRITE != 0
                    && (image.mem.page_span(va as usize, size).contains(&0x40)
                        || size > 4096 && image.separate_code_and_data(va));
                page.retry_in.set(retry.then_some(0));
                let i = va as usize >> self.shift;
                self.armed[i >> 6].fetch_or(1 << (i & 63), Ordering::Release);
                page.armed.set(true);
            }
            #[cfg(target_os = "macos")]
            self.stores.borrow_mut().mark(va, &range);
            self.last.set(Some(va));
        }
        true
    }
}

#[cfg(target_os = "macos")]
impl Image {
    pub(crate) fn store_map(&self) -> *const StoreMap {
        if self.mem.on_code_write.is_some() || self.code_watch().stores.borrow().active == 0 {
            return std::ptr::null();
        }
        self.code_watch().stores.as_ptr()
    }
}

impl Dispatch {
    pub(crate) fn track(&mut self, image: &Image, range: Range<u64>) -> bool {
        image.sync_memory();
        self.retire(image);
        image.code_watch().track(image, range)
    }

    pub(super) fn current(&self, image: &Image) -> bool {
        self.generation == image.code_watch().generation.get()
            && (self.base.is_null() || self.base == image.jit_base())
    }

    pub(crate) fn retire(&mut self, image: &Image) -> bool {
        let watch = image.code_watch();
        let now = watch.generation.get();
        let prior = std::mem::replace(&mut self.generation, now);
        let base = std::mem::replace(&mut self.base, image.jit_base());
        if (!base.is_null() && base != self.base) || now.wrapping_sub(prior) > HISTORY as u64 {
            return self.clear_links();
        }
        if prior != now {
            self.retire_pages(watch, prior, now);
            return self.used.contains(&SPARSE_LINKS) || self.victim_count == SPARSE_LINKS;
        }
        false
    }

    #[cold]
    fn retire_pages(&mut self, watch: &CodeWatch, prior: u64, now: u64) {
        let size = watch.size.get() as u64;
        for i in 0..now.wrapping_sub(prior) {
            let page = watch.invalidated[prior.wrapping_add(i) as usize % HISTORY].get();
            self.imports.retire(page..page + size);
        }
        // Image::code limits a translation to 1024 bytes. Also retire blocks
        // beginning just before a page, including split instruction fetches.
        let remove = |link: &mut Link| {
            if link.ptr != 0 && watch.changed_since(prior, link.ip..link.ip.saturating_add(1024)) {
                *link = Link::default();
                return true;
            }
            false
        };
        for (bank, &count) in self.used.iter().enumerate() {
            let mut retire = |link: &mut Link| {
                if remove(link) && bank == 1 {
                    self.displaced -= 1;
                }
            };
            if count == SPARSE_LINKS {
                self.links[bank * 4096..(bank + 1) * 4096]
                    .iter_mut()
                    .for_each(retire);
            } else {
                for &slot in &self.touched[bank][..count] {
                    retire(&mut self.links[slot as usize]);
                }
            }
        }
        if let Some(bank) = &mut self.victims {
            if self.victim_count == SPARSE_LINKS {
                for link in bank {
                    remove(link);
                }
            } else {
                for &slot in &self.victim_slots[..self.victim_count] {
                    remove(&mut bank[slot as usize]);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{Cpu, FaultSite, Pages};

    #[cfg(target_os = "macos")]
    #[test]
    fn an_unused_watch_leaves_its_pages_unresident() {
        // A busy test process recycles whole resident tables. Measure startup.
        let name = "native::watch::tests::an_unused_watch_leaves_its_pages_unresident";
        if !std::env::args().any(|arg| arg == name) {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", name])
                .output()
                .unwrap();
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
                "{output:?}"
            );
            return;
        }
        let watch = CodeWatch::new(1 << 38);
        let page = page_size();
        let start = watch.armed.as_ptr().addr().next_multiple_of(page);
        let end = watch.armed.as_ptr_range().end.addr();
        let mut pages = vec![0; (end - start) / page];
        let addr = std::ptr::without_provenance_mut(start);
        assert_eq!(
            unsafe { libc::mincore(addr, pages.len() * page, pages.as_mut_ptr()) },
            0
        );
        let used = pages.iter().filter(|&&p| p & 1 != 0).count();
        assert!(
            used < pages.len() / 4,
            "{used} resident out of {}",
            pages.len()
        );
        assert!(!watch.protected((1 << 38) - 1));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn scalar_data_stores_resume_but_any_translated_byte_stops_them() {
        let mut vm = crate::tests::vm(&[0xc3]);
        let ip = vm.image.entry;
        assert!(vm.table.track(&vm.image, ip..ip + 1));
        // Both ends of a new source straddling a bitmap word must count,
        // even when the fast last-page check hits.
        assert!(vm.table.track(&vm.image, ip + 63..ip + 65));
        for size in 0..=3 {
            let code = Pages::new()
                .publish(&[
                    0xf940000c,
                    0xf9400405,                // ldr x12,[x0]; ldr x5,[x0,#8]
                    0x382c6b65 | (size << 30), // str [x27,x12]
                    0xd2800540,
                    0xd65f03c0, // mov x0,#42; ret
                ])
                .unwrap()
                .entry_with_faults(
                    0,
                    vec![FaultSite {
                        word: 2,
                        ip,
                        completed: 3,
                        stack: 0,
                    }],
                    4,
                );
            let mut cpu = Cpu::default();
            cpu.gpr[0] = ip + 80;
            cpu.gpr[1] = 0x123456789abcdef0;
            assert_eq!(code.run(&mut cpu, &mut vm.image, &vm.table), 42);
            assert_eq!(cpu.trap, 0);
            assert_eq!(
                vm.image.read64(ip + 80).unwrap(),
                cpu.gpr[1] & (u64::MAX >> (64 - (8 << size)))
            );
            for addr in [ip, ip + 64 - (1 << size), ip + 64] {
                let before = vm.image.read64(addr).unwrap();
                cpu.gpr[0] = addr;
                assert_eq!(code.run(&mut cpu, &mut vm.image, &vm.table), ip);
                assert_eq!((cpu.trap, cpu.fault_address, cpu.completed), (1, addr, 3));
                assert_eq!(vm.image.read64(addr).unwrap(), before);
                cpu.trap = 0;
            }
        }
        assert!(vm.image.code_watch().protected(ip));
        assert!(vm.table.current(&vm.image));
    }

    #[test]
    fn mixed_page_redecodes_a_rewritten_immediate_on_every_iteration() {
        for chain in [false, true] {
            for split in [false, true] {
                let mut vm = crate::tests::vm(&[
                    0xb9, 9, 0, 0, 0, // mov ecx, 9
                    0xb8, 1, 0, 0, 0, // loop: mov eax, 1
                    0xfe, 0x05, 0xf6, 0xff, 0xff, 0xff, // inc byte [rip - 10]
                    0xff, 0xc9, 0x75, 0xf1, // dec ecx; jnz loop
                    0xc3,
                ]);
                vm.chain = chain;
                vm.split_stores = split;
                assert_eq!(vm.run(), Ok(9), "chain={chain} split={split}");
                assert_eq!(vm.image.mem[vm.image.mem.offset(vm.image.entry + 6)], 10);
                assert!(!vm.image.code_watch().protected(vm.image.entry));
            }
        }
    }

    #[test]
    fn generated_code_relinks_after_patching_stops_and_tracks_the_next_change() {
        let mut vm = crate::tests::vm(&[
            0xb9, 9, 0, 0, 0, // mov ecx, 9
            0xb8, 1, 0, 0, 0, // patch: mov eax, 1
            0xfe, 0x05, 0xf6, 0xff, 0xff, 0xff, // inc byte [rip - 10]
            0xff, 0xc9, 0x75, 0xf1, // dec ecx; jnz patch
            0xb9, 0, 0x08, 0, 0, // mov ecx, 2048
            0xff, 0xc9, 0x75, 0xfc, // dec ecx; jnz
            0xc3,
        ]);
        vm.tier2 = None;
        vm.image.mem.on_code_write = Some(std::rc::Rc::new(|| {}));
        let ip = vm.image.entry;
        assert_eq!(vm.run(), Ok(9));
        assert!(vm.image.code_watch().protected(ip));
        assert!(vm.returns < 256, "{} host returns", vm.returns);
        let changed = (vm.image.read64(ip + 6).unwrap() & !0xff) | 42;
        vm.image.put64(ip + 6, changed).unwrap();
        assert!(!vm.image.code_watch().protected(ip));
        assert_eq!(vm.run(), Ok(50));
    }

    #[test]
    fn watched_store_retries_then_stops_publishing_a_mixed_page() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let ip = image.entry;
        let mut table = Dispatch::new();
        let store = Pages::new()
            .publish(&[
                0xf940000c, // ldr x12, [x0]
                0xf9400405, // ldr x5, [x0, #8]
                0xf82c6b65, // str x5, [x27, x12]
                0xd2800540, // mov x0, #42
                0xd65f03c0,
            ])
            .unwrap()
            .entry_with_faults(
                0,
                vec![FaultSite {
                    word: 2,
                    ip,
                    completed: 0,
                    stack: 0,
                }],
                4,
            );
        for i in 0..MIXED_AFTER + 2 {
            let expected = i < MIXED_AFTER;
            assert_eq!(table.track(&image, ip..ip + 1), expected);
            assert_eq!(image.code_watch().protected(ip), expected);
            let mut cpu = Cpu::default();
            cpu.gpr[0] = ip;
            cpu.gpr[1] = 0x1234 + u64::from(i);
            if expected {
                assert_eq!(store.run(&mut cpu, &mut image, &table), ip);
                assert_eq!(
                    (cpu.trap, cpu.fault_address, cpu.fault_write),
                    (1, ip, true)
                );
                assert!(image.code_watch().protected(ip));
                assert!(image.code_watch().note_write_fault(ip));
                image.code_watch().invalidate_code(ip..ip + 1);
                cpu.trap = 0;
            }
            assert_eq!(store.run(&mut cpu, &mut image, &table), 42);
            assert_eq!((cpu.trap, cpu.dirty), (0, 0));
            assert!(!image.code_watch().protected(ip));
            assert_eq!(image.read64(ip), Ok(cpu.gpr[1]));
        }
    }

    #[test]
    fn a_digest_lasts_for_as_long_as_nobody_can_write_the_page() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let page = image.entry & !(page_size() as u64 - 1);
        let mut table = Dispatch::new();
        let asked = Cell::new(0);
        let ask = |image: &Image| {
            let digest = || {
                asked.set(asked.get() + 1);
                Some([asked.get(); 32])
            };
            image.code_watch().digest(page, digest).unwrap()[0]
        };
        // Nobody watches it, and then the program may write it.
        assert_eq!((ask(&image), ask(&image)), (1, 2));
        assert!(table.track(&image, page..page + 1));
        assert_eq!((ask(&image), ask(&image)), (3, 4));
        image.protect_pages(page, page + page_size() as u64, 0x20);
        assert_eq!((ask(&image), ask(&image)), (5, 6));
        assert!(table.track(&image, page..page + 1));
        assert_eq!((ask(&image), ask(&image)), (7, 7));
        // Black writes it, as when the program asks for that.
        let offset = image.mem.offset(page);
        image.mem[offset] = 0x90;
        assert!(table.track(&image, page..page + 1));
        assert_eq!((ask(&image), ask(&image)), (8, 8));
        // The program changes its protection and back.
        image.protect_pages(page, page + page_size() as u64, 0x40);
        image.protect_pages(page, page + page_size() as u64, 0x20);
        assert!(table.track(&image, page..page + 1));
        assert_eq!((ask(&image), ask(&image)), (9, 9));
    }

    #[test]
    fn host_write_retires_crossing_primary_secondary_and_victim_only() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut table = Dispatch::new();
        let page = image.base + 2 * page_size() as u64;
        assert!(table.track(&image, page - 1..page + 1));
        let crossing = Link {
            ip: page - 1,
            ptr: 1,
        };
        let stale = Link {
            ip: page + 3,
            ptr: 2,
        };
        let survivor = Link {
            ip: stale.ip + 0x20000,
            ptr: 3,
        };
        table.publish(crossing);
        table.publish(stale);
        table.publish(survivor);
        table.remember(stale);
        assert_eq!(table.victim_entry(stale.ip), Some(2));
        assert!(table.secondary_hit(stale.ip));
        let offset = image.mem.offset(page);
        image.mem[offset] = 0x90;
        assert!(!table.current(&image));
        table.sync(&image);
        assert!(image.code_watch().protected(page - 1));
        assert!(!image.code_watch().protected(page));
        assert!(table.current(&image));
        assert_eq!(table.links[Dispatch::index(crossing.ip)].target(), None);
        assert!(!table.secondary_hit(stale.ip));
        assert_eq!(
            table.links[Dispatch::index(survivor.ip)].target(),
            Some(survivor.ip)
        );
        assert_eq!(table.displaced, 0);
    }
}
