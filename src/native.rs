pub(crate) mod parallel;
#[cfg(test)]
mod publication_tests;
use crate::pe::Result;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;

#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Selectors([u16; 6]);

impl Default for Selectors {
    fn default() -> Self {
        // Segment register encoding order is ES, CS, SS, DS, FS, GS.
        Self([0x2b, 0x33, 0x2b, 0x2b, 0x53, 0x2b])
    }
}

impl Selectors {
    pub(crate) fn context(self) -> [u16; 6] {
        let [es, cs, ss, ds, fs, gs] = self.0;
        [cs, ds, es, fs, gs, ss]
    }
}

#[repr(C)]
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Cpu {
    pub gpr: [u64; 16],
    pub nzcv: u64,
    pub parity: u64,
    pub gs: u64,
    pub fault: u64,
    pub completed: u64,
    pub trap: u64,
    pub remaining: u64,
    pub steps: u64,
    pub readonly_end: u64,
    pub watch_end: u64,
    pub ymm: [[u64; 4]; 16],
    pub dirty: u64,
    pub(crate) permissions: usize,
    pub mxcsr: u64,
    pub x87_control: u64,
    pub(crate) x87: crate::arm::x87::State,
    pub(crate) user_flags: u64,
    pub(crate) teb: u64,
    pub(crate) fs: u64,
    pub(crate) processor: u64,
    pub(crate) selectors: Selectors,
}

impl Cpu {
    pub(crate) const DF: u64 = 1 << 10;
    pub(crate) const USER_FLAGS: u64 = Self::DF | 1 << 14 | 1 << 21;
    pub(crate) const UNSUPPORTED_FLAGS: u64 = 1 << 8 | 1 << 18;

    pub(crate) fn segment_base(&self, segment: iced_x86::Register) -> u64 {
        match segment {
            iced_x86::Register::FS => self.fs,
            iced_x86::Register::GS => self.gs,
            _ => 0,
        }
    }

    pub(crate) fn flags(&self) -> u64 {
        0x202
            | self.user_flags
            | (self.nzcv >> 24 & 0xc0)
            | (self.nzcv >> 17 & 0x800)
            | (!self.nzcv >> 29 & 1)
            | ((self.parity ^ (self.parity >> 32)) & 0x10)
            | (u64::from((self.parity as u8).count_ones().is_multiple_of(2)) << 2)
    }

    pub(crate) fn set_flags(&mut self, f: u64) {
        self.nzcv = ((f & 0xc0) << 24) | ((!f & 1) << 29) | ((f & 0x800) << 17);
        self.parity = ((f & 0x10) << 32) | u64::from(f & 4 == 0);
        self.user_flags = f & Self::USER_FLAGS;
    }
}

const _: () = assert!(
    std::mem::offset_of!(Cpu, nzcv) == 16 * 8
        && std::mem::offset_of!(Cpu, parity) == 17 * 8
        && std::mem::offset_of!(Cpu, fault) == 19 * 8
        && std::mem::offset_of!(Cpu, completed) == 20 * 8
        && std::mem::offset_of!(Cpu, watch_end) == 25 * 8
        && std::mem::offset_of!(Cpu, ymm) == 13 * 16
        && std::mem::offset_of!(Cpu, dirty) == 90 * 8
        && std::mem::offset_of!(Cpu, permissions) == 91 * 8
        && std::mem::offset_of!(Cpu, mxcsr) == 92 * 8
        && std::mem::offset_of!(Cpu, x87_control) == 93 * 8
        && std::mem::offset_of!(Cpu, x87) == 94 * 8
);

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Link {
    ip: u64,
    ptr: usize,
}

impl Link {
    pub(super) fn target(&self) -> Option<u64> {
        (self.ptr != 0).then_some(self.ip)
    }
}

const CONFLICT_LIMIT: usize = 2048;
const VICTIM_SLOTS: usize = 65536;
const BUCKETS: usize = 2048;
const SPARSE_LINKS: usize = 1024;

#[repr(C, align(16))]
#[derive(Default)]
struct GuardWindow {
    data: [u64; 4],
    next_read: *const GuardWindow,
    next_write: *const GuardWindow,
    hint: [u64; 2], // valid starts for the widest cached read, backing offset
}

fn chunks(w: &crate::pe::Window) -> std::ops::Range<usize> {
    (w.start >> 16) as usize..(w.start + w.size).div_ceil(65536) as usize
}

#[repr(C)]
pub struct Dispatch {
    pub links: [Link; 8192],
    reads: [*const GuardWindow; BUCKETS],
    writes: [*const GuardWindow; BUCKETS],
    repeats: [usize; 5 * 64],
    restricted: [*const GuardWindow; BUCKETS],
    repeat_code: Vec<Native>,
    windows: Vec<GuardWindow>,
    code_views: Vec<crate::pe::Window>,
    guarded_pages: Vec<u8>,
    revisions: Option<[Rc<()>; 2]>,
    backing_len: usize,
    main: (u64, usize),
    touched: [[u16; SPARSE_LINKS]; 2],
    used: [usize; 2],
    victim_count: usize,
    victim_slots: [u16; SPARSE_LINKS],
    displaced: usize,
    conflicts: usize,
    victims: Option<Box<[Link]>>,
}
impl Dispatch {
    pub(super) fn repeat(
        &mut self,
        index: usize,
        build: impl FnOnce() -> Result<Native>,
    ) -> Result<()> {
        if self.repeats[index] == 0 {
            let code = build()?;
            let ptr = code.ptr.as_ptr() as usize;
            self.repeat_code.push(code);
            self.repeats[index] = ptr;
        }
        Ok(())
    }

    pub(super) fn index(ip: u64) -> usize {
        ip as usize & 4095
    }

    fn secondary(ip: u64) -> usize {
        4096 + ((ip ^ (ip >> 12)) as usize & 4095)
    }

    pub(super) fn can_resume(&self, ip: u64, image: &crate::pe::Image) -> bool {
        let offset = ip.wrapping_sub(image.base) as usize;
        // Image::code supplies at most 1024 bytes to the decoder. Keep the whole range on a read-only executable main page.
        offset < image.main_len.saturating_sub(1023)
            && offset & 4095 <= 4096 - 1024
            && image.permissions[offset >> 12] == 0x20
            && self.links[Self::index(ip)].target() == Some(ip)
    }

    pub(super) fn resume(&self, ip: u64, cpu: &mut Cpu, image: &mut crate::pe::Image) -> u64 {
        let link = self.links[Self::index(ip)];
        assert_eq!(link.target(), Some(ip));
        Native::execute(link.ptr, cpu, image, self)
    }

    fn victim(ip: u64) -> usize {
        (ip ^ (ip >> 7) ^ (ip >> 22)) as usize & (VICTIM_SLOTS - 1)
    }

    fn victim_entry(&self, ip: u64) -> Option<usize> {
        let link = self.victims.as_ref()?[Self::victim(ip)];
        (link.target() == Some(ip)).then_some(link.ptr)
    }

    pub(super) fn secondary_hit(&self, ip: u64) -> bool {
        self.links[Self::secondary(ip)].target() == Some(ip) || self.victim_entry(ip).is_some()
    }

    pub(super) fn unlink(&mut self, ip: u64) {
        let primary = Self::index(ip);
        if self.links[primary].target() == Some(ip) {
            self.links[primary] = Link::default();
        }
        let secondary = Self::secondary(ip);
        if self.links[secondary].target() == Some(ip) {
            self.links[secondary] = Link::default();
            self.displaced -= 1;
        }
        let slot = Self::victim(ip);
        if let Some(bank) = &mut self.victims
            && bank[slot].target() == Some(ip)
        {
            bank[slot] = Link::default();
        }
    }

    #[inline(never)]
    fn remember(&mut self, old: Link) {
        let slot = Self::victim(old.ip);
        let bank = self
            .victims
            .get_or_insert_with(|| vec![Link::default(); VICTIM_SLOTS].into_boxed_slice());
        let empty = bank[slot].ptr == 0;
        bank[slot] = old;
        if empty && self.victim_count < SPARSE_LINKS {
            self.victim_slots[self.victim_count] = slot as u16;
            self.victim_count += 1;
        }
    }

    #[inline(always)]
    pub(super) fn publish(&mut self, link: Link) {
        let index = Self::index(link.ip);
        let displaced = self.links[index];
        // The second bank contains displaced links only, so primary collisions cannot evict them.
        if displaced.ptr == 0 {
            self.touch(index);
        } else if displaced.ip != link.ip {
            let secondary = Self::secondary(displaced.ip);
            let old = self.links[secondary];
            if old.ptr == 0 {
                self.touch(secondary);
                self.displaced += 1;
            } else if old.ip != displaced.ip {
                // A small set of repeatedly evicted links can thrash a mostly empty bank.
                if self.displaced >= 2048 || self.conflicts >= CONFLICT_LIMIT {
                    self.remember(old);
                } else {
                    self.conflicts += 1;
                }
            }
            self.links[secondary] = displaced;
        }
        self.links[index] = link;
    }

    fn touch(&mut self, index: usize) {
        let bank = index / 4096;
        let n = &mut self.used[bank];
        if *n < SPARSE_LINKS {
            self.touched[bank][*n] = index as u16;
            *n += 1;
        }
    }

    pub(super) fn clear_links(&mut self) -> bool {
        // A busy primary bank need not clear an almost empty secondary bank.
        let mut full = false;
        for (bank, n) in std::mem::take(&mut self.used).into_iter().enumerate() {
            if n == SPARSE_LINKS {
                self.links[bank * 4096..(bank + 1) * 4096].fill(Link::default());
                full = true;
            } else {
                for &index in &self.touched[bank][..n] {
                    self.links[index as usize] = Link::default();
                }
            }
        }
        self.displaced = 0;
        self.conflicts = 0;
        if self.victim_count != 0 {
            full |= self.victim_count == SPARSE_LINKS;
            self.clear_victims();
        }
        full
    }

    #[inline(never)]
    fn clear_victims(&mut self) {
        let bank = self.victims.as_mut().unwrap();
        if self.victim_count == SPARSE_LINKS {
            bank.fill(Link::default());
        } else {
            for &slot in &self.victim_slots[..self.victim_count] {
                bank[slot as usize] = Link::default();
            }
        }
        self.victim_count = 0;
    }

    pub fn new() -> Box<Self> {
        Box::new(Self {
            links: [Link::default(); 8192],
            reads: [std::ptr::null(); BUCKETS],
            writes: [std::ptr::null(); BUCKETS],
            repeats: [0; 5 * 64],
            restricted: [std::ptr::null(); BUCKETS],
            repeat_code: Vec::new(),
            windows: Vec::new(),
            code_views: Vec::new(),
            guarded_pages: Vec::new(),
            revisions: None,
            backing_len: 0,
            main: (0, 0),
            touched: [[0; SPARSE_LINKS]; 2],
            used: [0; 2],
            victim_count: 0,
            victim_slots: [0; SPARSE_LINKS],
            displaced: 0,
            conflicts: 0,
            victims: None,
        })
    }
    fn sync_code_views(&mut self, image: &crate::pe::Image) {
        let executable = image.windows.iter().filter(|w| {
            w.protection != 1
                && (w.protection & 0x60 != 0
                    || image
                        .exec
                        .iter()
                        .any(|r| r.start < w.start + w.size && w.start < r.end))
        });
        let changed = !self.code_views.iter().eq(executable.clone());
        if self.revisions.as_ref().is_some_and(|[_, code]| {
            changed
                || !Rc::ptr_eq(code, image.exec.revision())
                || self.main != (image.base, image.main_len)
        }) {
            self.clear_links();
        }
        if changed {
            self.code_views.clear();
            self.code_views.extend(executable.copied());
        }

        // A writable main page may share its bytes with a different executable VA.
        // Mark only the JIT's store guards, keeping the guest's permissions intact.
        self.guarded_pages.clear();
        for w in &self.code_views {
            if w.offset >= image.main_len {
                continue;
            }
            if self.guarded_pages.is_empty() {
                self.guarded_pages.extend_from_slice(&image.permissions);
            }
            let end = (w.offset + w.size as usize).min(image.main_len);
            for page in &mut self.guarded_pages[w.offset / 4096..end.div_ceil(4096)] {
                if *page == 4 {
                    *page = 0x40;
                }
            }
        }
    }

    #[inline]
    fn set_permissions(&self, cpu: &mut Cpu, image: &crate::pe::Image) {
        if self.guarded_pages.is_empty() {
            cpu.permissions = image.permissions.as_ptr() as usize;
            cpu.readonly_end = image.readonly_end;
        } else {
            cpu.permissions = self.guarded_pages.as_ptr() as usize;
            cpu.readonly_end = image.base + image.main_len as u64;
        }
    }

    pub fn sync(&mut self, image: &crate::pe::Image) {
        let mappings = image.windows.revision();
        let code = image.exec.revision();
        if let Some([prev, exec]) = &self.revisions
            && Rc::ptr_eq(prev, mappings)
            && Rc::ptr_eq(exec, code)
            && (image.base, image.main_len) == self.main
            && image.mem.len() >= self.backing_len
        {
            return;
        }
        self.reads.fill(std::ptr::null());
        self.writes.fill(std::ptr::null());
        self.restricted.fill(std::ptr::null());
        let count = image
            .windows
            .iter()
            .map(|w| {
                assert!(
                    w.size >= 4096
                        && w.start.checked_add(w.size).is_some()
                        && (w.protection == 1
                            || w.offset <= image.mem.len()
                                && w.size as usize <= image.mem.len() - w.offset)
                );
                chunks(w).len()
            })
            .sum();
        self.sync_code_views(image);
        self.revisions = None;
        let distinct = &image.windows.order().distinct;
        let main_end = image.base.checked_add(image.main_len as u64);
        // Allocate every row before publishing pointers. The next sync clears the heads first.
        self.windows.resize_with(count, GuardWindow::default);
        let mut rows = self.windows.iter_mut();
        // File views may overlap by one page. Keep the same first match as Image::offset.
        for (w, &unique) in image.windows.iter().zip(distinct).rev() {
            let writable = matches!(w.protection, 4 | 0x40);
            let end = w.start + w.size;
            let span =
                if unique && main_end.is_some_and(|limit| end <= image.base || w.start >= limit) {
                    w.size - 15
                } else {
                    0
                };
            // A DLL can share a writable mapping between its code and data sections.
            let watch_end = match w.protection {
                0x40 => end,
                4 if image.can_alias_code() => {
                    let span = image.backing_code_end(w.offset, w.size as usize);
                    if span == 0 { 0 } else { w.start + span as u64 }
                }
                4 => image
                    .exec
                    .iter()
                    .filter(|r| r.start < end && w.start < r.end)
                    .map(|r| r.end.min(end))
                    .max()
                    .unwrap_or(0),
                _ => 0,
            };
            // Within one group the page hash is a permutation. Otherwise a row
            // can also serve a distant address in the same mapping.
            let group = (BUCKETS as u64) << 16;
            let local = w.protection == 4
                && span != 0
                && watch_end > (w.start | 0xffff)
                && w.start / group == (end - 1) / group
                && w.offset >= image.main_len
                && image
                    .exec
                    .iter()
                    .any(|r| r.start > (w.start | 0xffff) && r.start < end)
                && image.windows.iter().all(|other| {
                    std::ptr::eq(w, other)
                        || other.offset >= w.offset + w.size as usize
                        || other.offset.saturating_add(other.size as usize) <= w.offset
                });
            for page in chunks(w) {
                // Include crossing stores and the rest of any 4 KiB page that x28
                // may reuse, even if the view is not page aligned.
                let reach = ((page as u64) << 16).saturating_add(65536 + 4096);
                let watch_end = if local && watch_end > reach {
                    image
                        .exec
                        .iter()
                        .filter(|r| r.start < reach && w.start < r.end)
                        .map(|r| r.end.min(end))
                        .max()
                        .unwrap_or(0)
                } else {
                    watch_end
                };
                let index = (page ^ (page >> 11)) & (BUCKETS - 1);
                let row = rows.next().unwrap();
                row.hint = [span, w.offset as u64];
                row.data = [w.start, w.size, w.offset as u64, watch_end];
                if w.protection != 1 {
                    row.next_read = self.reads[index];
                    self.reads[index] = row;
                }
                // Image::writable rejects overlapping restricted views, including PAGE_NOACCESS.
                let head = if writable {
                    &mut self.writes[index]
                } else {
                    &mut self.restricted[index]
                };
                row.next_write = *head;
                *head = row;
            }
        }
        self.backing_len = image.mem.len();
        self.main = (image.base, image.main_len);
        self.revisions = Some([mappings.clone(), code.clone()]);
    }
}
const _: () = assert!(
    std::mem::offset_of!(Dispatch, reads) == 131072
        && std::mem::offset_of!(Dispatch, writes) == 147456
        && std::mem::offset_of!(Dispatch, repeats) == 40 * 4096
        && std::mem::offset_of!(Dispatch, restricted) == 40 * 4096 + 2560
        && std::mem::offset_of!(GuardWindow, next_read) == 32
        && std::mem::offset_of!(GuardWindow, next_write) == 40
        && std::mem::offset_of!(GuardWindow, hint) == 48
);

pub struct Native {
    ptr: NonNull<c_void>,
    _page: Rc<Page>,
}

pub(super) struct Publication {
    ptr: NonNull<c_void>,
    words: usize,
    page: Rc<Page>,
}
impl Publication {
    pub(super) fn entry(&self, offset: usize) -> Native {
        assert!(offset < self.words);
        Native {
            ptr: unsafe { self.ptr.byte_add(offset * size_of::<u32>()) },
            _page: Rc::clone(&self.page),
        }
    }
}

const PACK_MIN: usize = 16 << 10;
const SPARE_LIMIT: usize = 16;

pub struct Pages {
    current: Option<Rc<Page>>,
    used: usize,
    page_size: usize,
    pub pack: bool,
    pub(super) scratch: Vec<u32>,
    pub mappings: u64,
    active: Rc<Cell<usize>>,
    spares: [SparePages; 2],
}
type SparePages = Rc<RefCell<Vec<Page>>>;
struct Page {
    active: Option<Rc<Cell<usize>>>,
    recycle: Option<SparePages>,
    ptr: NonNull<c_void>,
    len: usize,
}

#[cfg(target_vendor = "apple")]
unsafe extern "C" {
    fn sys_icache_invalidate(p: *mut c_void, len: usize);
}
#[cfg(not(target_vendor = "apple"))]
unsafe extern "C" {
    fn __clear_cache(start: *mut c_void, end: *mut c_void);
}

impl Page {
    fn protect(&self, mode: i32) -> Result<()> {
        if unsafe { libc::mprotect(self.ptr.as_ptr(), self.len, mode) } != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    }
}
impl Pages {
    pub fn new() -> Self {
        let n = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        assert!(n > 0 && (n as usize).is_power_of_two());
        Self {
            current: None,
            used: 0,
            page_size: n as usize,
            pack: true,
            scratch: Vec::new(),
            mappings: 0,
            active: Default::default(),
            spares: Default::default(),
        }
    }
    pub(super) fn active_bytes(&self) -> usize {
        self.active.get()
    }
    fn unit(&self) -> usize {
        if self.pack {
            self.page_size.max(PACK_MIN)
        } else {
            self.page_size
        }
    }
    // Estimate the next block from this batch before giving up the remainder of a page.
    pub(super) fn room_for_next(&self, code: &[u32], count: usize) -> bool {
        let used = std::mem::size_of_val(code);
        let free = self.current.as_ref().map_or(0, |p| p.len - self.used);
        let capacity = if used <= free {
            free
        } else {
            used.next_multiple_of(self.unit())
        };
        used <= (capacity - used) * count
    }
    pub(super) fn publish(&mut self, code: &[u32]) -> Result<Publication> {
        let len = std::mem::size_of_val(code);
        if len == 0 {
            return Err("empty JIT publication".into());
        }
        let rw = libc::PROT_READ | libc::PROT_WRITE;
        let rx = libc::PROT_READ | libc::PROT_EXEC;
        // The VM is single-threaded and only appends while no translated block is executing.
        let page = if let Some(page) = self
            .current
            .as_ref()
            .filter(|page| self.pack && self.used + len <= page.len)
        {
            page.protect(rw)?;
            Rc::clone(page)
        } else {
            let unit = self.unit();
            let capacity = len.next_multiple_of(unit);
            let recycle = if self.pack && capacity <= 32 << 10 {
                self.spares.get(capacity / unit - 1)
            } else {
                None
            };
            let mut page = if let Some(free) = recycle.and_then(|bin| bin.borrow_mut().pop()) {
                debug_assert_eq!(free.len, capacity);
                free.protect(rw)?;
                free
            } else {
                let p = unsafe {
                    libc::mmap(
                        std::ptr::null_mut(),
                        capacity,
                        rw,
                        libc::MAP_PRIVATE | libc::MAP_ANON,
                        -1,
                        0,
                    )
                };
                if p == libc::MAP_FAILED {
                    return Err(std::io::Error::last_os_error().to_string());
                }
                self.mappings += 1;
                Page {
                    ptr: NonNull::new(p).ok_or("null JIT page")?,
                    len: capacity,
                    active: None,
                    recycle: None,
                }
            };
            self.active.set(self.active.get() + capacity);
            page.active = Some(Rc::clone(&self.active));
            page.recycle = recycle.cloned();
            let page = Rc::new(page);
            self.used = 0;
            self.current = Some(Rc::clone(&page));
            page
        };
        let ptr = unsafe { page.ptr.byte_add(self.used) };
        let p = ptr.as_ptr();
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), p.cast(), code.len()) };
        page.protect(rx)?;
        unsafe {
            #[cfg(target_vendor = "apple")]
            sys_icache_invalidate(p, len);
            #[cfg(not(target_vendor = "apple"))]
            __clear_cache(p, p.add(len));
        }
        self.used += len.next_multiple_of(16);
        Ok(Publication {
            ptr,
            words: code.len(),
            page,
        })
    }
}
impl Native {
    pub(super) fn link(&self, ip: u64) -> Link {
        Link {
            ip,
            ptr: self.ptr.as_ptr() as usize,
        }
    }
    pub(super) fn run(&self, cpu: &mut Cpu, image: &mut crate::pe::Image, table: &Dispatch) -> u64 {
        Self::execute(self.ptr.as_ptr() as usize, cpu, image, table)
    }
    #[inline(always)]
    fn execute(entry: usize, cpu: &mut Cpu, image: &mut crate::pe::Image, table: &Dispatch) -> u64 {
        if table.victim_count == 0 {
            return Self::invoke(entry, cpu, image, table);
        }
        Self::retry(entry, cpu, image, table)
    }
    #[inline(never)]
    fn retry(
        mut entry: usize,
        cpu: &mut Cpu,
        image: &mut crate::pe::Image,
        table: &Dispatch,
    ) -> u64 {
        loop {
            let next = Self::invoke(entry, cpu, image, table);
            // Leave scheduler, fault handling and invalidation to the dispatcher.
            if cpu.remaining == 0 || cpu.trap != 0 || cpu.dirty != 0 {
                return next;
            }
            let Some(ptr) = table.victim_entry(next) else {
                return next;
            };
            entry = ptr;
        }
    }
    fn invoke(entry: usize, cpu: &mut Cpu, image: &mut crate::pe::Image, table: &Dispatch) -> u64 {
        assert!((512..=image.mem.len()).contains(&image.main_len));
        table.set_permissions(cpu, image);
        Self::enter(
            entry,
            cpu,
            image.mem.as_mut_ptr(),
            image.main_len,
            image.base,
            table,
        )
    }
    #[inline(always)]
    fn enter(
        entry: usize,
        cpu: &mut Cpu,
        memory: *const u8,
        len: usize,
        base: u64,
        table: *const Dispatch,
    ) -> u64 {
        let control = cpu.mxcsr & 0xe040;
        let mut saved = 0u64;
        if control != 0 {
            let mode = ((control & 0x2000) << 10)
                | ((control & 0x4000) << 8)
                | (u64::from(control & 0x8040 != 0) << 24);
            unsafe {
                std::arch::asm!("mrs {s}, fpcr",s=out(reg)saved,options(nostack));
                let fpcr = (saved & !(7 << 22)) | mode;
                std::arch::asm!("msr fpcr, {v}",v=in(reg)fpcr,options(nostack));
            }
        }
        let next: u64;
        // Every JIT exit, including a fault, publishes both counters before returning to the VM.
        unsafe {
            std::arch::asm!(
                "blr x8",
                inout("x0") std::ptr::from_mut(cpu) => next,
                in("x1") memory,
                in("x2") len,
                in("x3") base,
                in("x4") table,
                in("x8") entry,
                inout("x20") cpu.remaining,
                inout("x21") cpu.steps,
                // Scalar-read (base, valid starts, backing pointer) hints for indexed and non-indexed streams.
                // Mappings are stable across linked blocks only. Reset both limits on each entry.
                out("x22") _,
                inout("x23") 0u64 => _,
                out("x24") _,
                out("x25") _,
                inout("x26") 0u64 => _,
                out("x27") _,
                // No valid backing offset has its high bit set.
                inout("x28") 1u64 << 63 => _,
                clobber_abi("C"),
            );
        }
        if control != 0 {
            unsafe {
                std::arch::asm!("msr fpcr, {v}",v=in(reg)saved,options(nostack));
            }
        }
        cpu.permissions = 0;
        next
    }
}
impl Drop for Page {
    fn drop(&mut self) {
        if let Some(active) = self.active.take() {
            active.set(active.get() - self.len);
        }
        // The last publication and entry have released this page. Idle pages own no bin.
        if let Some(bin) = self.recycle.take() {
            let mut free = bin.borrow_mut();
            if free.len() < SPARE_LIMIT {
                free.push(Page {
                    ptr: self.ptr,
                    len: self.len,
                    active: None,
                    recycle: None,
                });
                return;
            }
        }
        unsafe {
            libc::munmap(self.ptr.as_ptr(), self.len);
        }
    }
}

#[test]
fn recycled_jit_pages_keep_live_entries_and_publish_fresh_code() {
    let mut pages = Pages::new();
    let mut code = vec![0xd65f03c0; pages.unit() / 4];
    code[0] = 0xd2800020; // mov x0, #1
    let first = pages.publish(&code).unwrap();
    let ptr = first.ptr;
    let entry = first.entry(0);
    let mut vm = crate::tests::vm(&[0xc3]);
    let table = Dispatch::new();
    assert_eq!(entry.run(&mut vm.cpu, &mut vm.image, &table), 1);
    code[0] = 0xd2800040; // mov x0, #2
    let second = pages.publish(&code).unwrap();
    drop(first);
    let third = pages.publish(&code).unwrap();
    assert_eq!(pages.mappings, 3);
    assert_eq!(entry.run(&mut vm.cpu, &mut vm.image, &table), 1);
    assert_eq!(pages.active_bytes(), 3 * pages.unit());
    drop(entry);
    assert_eq!(pages.active_bytes(), 2 * pages.unit());
    let replacement = pages.publish(&code).unwrap();
    assert_eq!(pages.mappings, 3);
    assert_eq!(pages.active_bytes(), 3 * pages.unit());
    assert_eq!(replacement.ptr, ptr);
    assert_ne!(replacement.ptr, second.ptr);
    assert_ne!(replacement.ptr, third.ptr);
    assert_eq!(
        replacement.entry(0).run(&mut vm.cpu, &mut vm.image, &table),
        2
    );
}

#[test]
fn spare_pages_are_bounded_and_released_with_the_vm() {
    let mut pages = Pages::new();
    let code = vec![0xd65f03c0; pages.unit() / 4];
    let live: Vec<_> = (0..SPARE_LIMIT + 3)
        .map(|_| pages.publish(&code).unwrap())
        .collect();
    let weak = Rc::downgrade(&pages.spares[0]);
    drop(live);
    assert_eq!(pages.spares[0].borrow().len(), SPARE_LIMIT);
    drop(pages);
    assert!(weak.upgrade().is_none());
}

#[test]
fn dispatch_tracks_replaced_and_reordered_regions_across_images() {
    let mut table = Dispatch::new();
    let start = 0x6f50_0000_0000;
    let make_image = |offset, protection| {
        let mut image = crate::tests::vm(&[0xc3]).image;
        image.windows.push(crate::pe::Window {
            start,
            size: 4096,
            offset,
            protection,
        });
        image
    };
    let mut first = make_image(0, 4);
    let second = make_image(4096, 2);
    first.exec.push(start..start + 32);
    for _ in 0..2 {
        table.sync(&first);
        assert_eq!(table.windows[0].data, [start, 4096, 0, start + 32]);
        assert!(table.writes.iter().any(|p| !p.is_null()));
        table.sync(&second);
        assert_eq!(table.windows[0].data, [start, 4096, 4096, 0]);
        assert!(table.writes.iter().all(|p| p.is_null()));
    }
    table.sync(&first);
    let published = first.windows.revision().clone();
    assert_eq!(first.windows[0].offset, 0);
    table.sync(&first);
    assert!(Rc::ptr_eq(first.windows.revision(), &published));
    first.windows = vec![second.windows[0]].into();
    table.sync(&first);
    assert_eq!(table.windows[0].data, [start, 4096, 4096, 0]);
    let alias = crate::pe::Window {
        offset: 0,
        ..first.windows[0]
    };
    first.windows.push(alias);
    table.sync(&first);
    assert_eq!(table.windows[0].data[2], 0);
    first.windows.reverse();
    table.sync(&first);
    assert_eq!(table.windows[0].data[2], 4096);
    first.windows.swap_remove(0);
    table.sync(&first);
    assert_eq!(table.windows.len(), 1);
    assert_eq!(table.windows[0].data[2], 4096);
}

#[test]
fn scalar_spans_exclude_nested_views_and_follow_main_changes() {
    use crate::pe::Window;
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut table = Dispatch::new();
    let start = image.base + image.main_len as u64;
    let window = |delta, size| Window {
        start: start + delta,
        size,
        offset: 0,
        protection: 4,
    };
    image.windows.extend([
        window(8192, 4096),
        window(0, 65536),
        window(4096, 4096),
        window(65536, 131072),
    ]);
    table.sync(&image);
    for row in &table.windows {
        let span = if row.data[0] == start + 65536 {
            131072 - 15
        } else {
            0
        };
        assert_eq!(row.hint, [span, 0]);
    }
    image.base += 65537;
    table.sync(&image);
    assert!(table.windows.iter().all(|row| row.hint[0] == 0));
}

#[test]
fn dispatch_rebuilds_code_bounds_when_protections_change() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut table = Dispatch::new();
    let start = 0x6f40_0000_0000;
    let offset = image.mem.len();
    image.mem.resize(offset + 4096, 0);
    image.windows.push(crate::pe::Window {
        start,
        size: 4096,
        offset,
        protection: 4,
    });
    table.sync(&image);
    assert_eq!(table.windows[0].data, [start, 4096, offset as u64, 0]);
    image.exec.push(start + 512..start + 768);
    table.sync(&image);
    assert_eq!(table.windows[0].data[3], start + 768);
    image.windows[0].protection = 0x40;
    table.sync(&image);
    assert_eq!(table.windows[0].data[3], start + 4096);
    image.windows[0].protection = 0x20;
    table.sync(&image);
    assert!(table.writes.iter().all(|p| p.is_null()));
    image.windows[0].protection = 4;
    image.exec.pop();
    table.sync(&image);
    assert_eq!(table.windows[0].data, [start, 4096, offset as u64, 0]);
    image.windows.clear();
    table.sync(&image);
    assert!(table.windows.is_empty());
}

#[cfg(test)]
mod link_tests {
    use super::*;

    #[test]
    fn writable_views_watch_executable_intervals_reachable_from_each_chunk() {
        use crate::pe::Window;
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut table = Dispatch::new();
        let offset = image.mem.len();
        image.mem.resize(offset + 0x50000, 0);
        let base = 0x6600_0000_0000;
        let window = Window {
            start: base + 31,
            size: 0x40000,
            offset,
            protection: 4,
        };
        image.windows.push(window);
        image.exec.push(base + 0x1000..base + 0x2100);
        image.exec.push(base + 0x31000..base + 0x31a00);
        table.sync(&image);
        let watch = |t: &Dispatch, i: usize| t.windows[i].data[3];
        assert_eq!(watch(&table, 0), base + 0x2100);
        assert_eq!(watch(&table, 2), base + 0x2100);
        assert_eq!(watch(&table, 3), base + 0x31a00);
        // x28 can reuse the view-relative page beyond the 64 KiB boundary.
        image.exec.push(base + 0x30010..base + 0x30020);
        table.sync(&image);
        assert_eq!(watch(&table, 2), base + 0x30020);
        image.exec.pop();
        image.windows[0].protection = 0x40;
        table.sync(&image);
        assert_eq!(watch(&table, 2), window.start + window.size);
        image.windows[0] = window;
        for (start, backing) in [
            (base + 0x70000, offset + 0x21000),
            (base + 0x21000, offset + 0x42000),
        ] {
            image.windows.push(Window {
                start,
                size: 4096,
                offset: backing,
                protection: 2,
            });
            table.sync(&image);
            let row = table
                .windows
                .iter()
                .filter(|r| r.data[0] == window.start)
                .nth(2)
                .unwrap();
            assert_eq!(row.data[3], base + 0x31a00);
            image.windows.pop();
        }

        // Keep the window-wide limit if the hash can wrap inside one view.
        let edge = base + ((BUCKETS as u64) << 16);
        image.windows[0].start = edge - 0x20000;
        image.exec.push(edge + 0x11000..edge + 0x12000);
        table.sync(&image);
        assert_eq!(watch(&table, 0), edge + 0x12000);
    }

    #[test]
    fn crossing_store_replaces_an_already_linked_instruction() {
        for delta in [0, 1, 2, 17, 4095, 4096] {
            for chain in [false, true] {
                let mut v = crate::tests::vm(&[
                    0xff, 0xd6, // call rsi
                    0xc7, 0x07, 0, 0, 0xb8, 2, // mov dword [rdi],0x02b80000
                    0xff, 0xd6, // call rsi
                    0xc3,
                ]);
                let base = 0x6700_0000_0000;
                let target = base + 0x20000 + delta;
                let offset = v.image.mem.len();
                v.image.mem.resize(offset + 0x40000, 0);
                v.image.windows.push(crate::pe::Window {
                    start: base,
                    size: 0x40000,
                    offset,
                    protection: 4,
                });
                v.image.exec.push(target..target + 6);
                v.image.exec.push(base + 0x32000..base + 0x32100);
                let pos = offset + (target - base) as usize;
                v.image.mem[pos..pos + 6].copy_from_slice(&[0xb8, 1, 0, 0, 0, 0xc3]);
                v.cpu.gpr[6] = target;
                v.cpu.gpr[7] = target - 2;
                v.chain = chain;
                assert_eq!(v.run(), Ok(2), "{chain} {delta}");
                assert_eq!(v.image.mem[pos + 1], 2);
            }
        }
    }

    #[test]
    fn resume_requires_an_unambiguous_read_only_primary_target() {
        let mut vm = crate::tests::vm(&[0xf3, 0x90]);
        let ip = vm.image.entry;
        let image = &mut vm.image;
        let mut pages = Pages::new();
        let mut table = Dispatch::new();
        let body = crate::arm::translate(
            ip,
            &[0xf3, 0x90],
            false,
            &mut pages,
            &mut table,
            &Default::default(),
        )
        .unwrap()
        .next()
        .unwrap()
        .1
        .code;
        table.publish(body.link(ip));
        assert!(!table.can_resume(ip, image));
        image.permissions[1] = 0x20;
        assert!(table.can_resume(ip, image));
        let mut cpu = Cpu {
            remaining: 2,
            ..Default::default()
        };
        let mut expected = Cpu {
            remaining: 2,
            ..Default::default()
        };
        assert_eq!(
            table.resume(ip, &mut cpu, image),
            body.run(&mut expected, image, &table)
        );
        assert_eq!(cpu, expected);
        assert_eq!((cpu.trap, cpu.steps, cpu.remaining), (4, 1, 1));
        table.publish(body.link(ip + (1 << 32)));
        assert!(table.secondary_hit(ip));
        assert!(!table.can_resume(ip, image));
        assert!(!table.can_resume(ip + (1 << 32), image));
        table.publish(body.link(ip));
        table.unlink(ip);
        assert!(!table.can_resume(ip, image));
        for address in [ip + 3073, ip + 4095, image.base.wrapping_sub(1)] {
            table.publish(body.link(address));
            assert!(!table.can_resume(address, image));
        }
        table.publish(body.link(ip));
        table.clear_links();
        assert!(!table.can_resume(ip, image));
    }

    #[test]
    fn linked_counters_publish_on_budget_pause_fault_and_store_exits() {
        let run = |tail: &[u8], write_code: bool| {
            let mut vm = crate::tests::vm(&[&[0xeb, 0][..], tail].concat());
            let ip = vm.image.entry;
            let mut pages = Pages::new();
            let mut table = Dispatch::new();
            let mut translate = |addr, bytes: &[u8]| {
                crate::arm::translate(
                    addr,
                    bytes,
                    false,
                    &mut pages,
                    &mut table,
                    &Default::default(),
                )
                .unwrap()
                .next()
                .unwrap()
                .1
                .code
            };
            let jump = translate(ip, &[0xeb, 0]);
            let body = translate(ip + 2, tail);
            table.publish(body.link(ip + 2));
            let cpu = &mut vm.cpu;
            cpu.gpr[7] = if write_code { ip } else { vm.image.gs + 1024 };
            cpu.remaining = 1;
            cpu.steps = u32::MAX.into();
            assert_eq!(jump.run(cpu, &mut vm.image, &table), ip + 2);
            assert_eq!((cpu.remaining, cpu.steps), (0, 1 << 32));
            let budget = (1 << 32) + 1;
            cpu.remaining = budget;
            let next = jump.run(cpu, &mut vm.image, &table);
            (
                next - (ip + 2),
                budget - cpu.remaining,
                cpu.steps - (1 << 32),
                cpu.trap,
                cpu.completed,
                cpu.dirty,
            )
        };
        // Offsets are relative to the second block. Faults report partial progress separately.
        assert_eq!(run(&[0x90, 0xf3, 0x90], false), (3, 2, 3, 4, 0, 0));
        assert_eq!(run(&[0x90, 0x48, 0x8b, 0], false), (1, 1, 1, 1, 1, 0));
        assert_eq!(run(&[0xc6, 7, 0x90, 0xf3, 0x90], true), (3, 2, 2, 0, 0, 1));
        let rep = [0xb9, 1, 0, 0, 0, 0xf3, 0xaa, 0xf3, 0x90];
        assert_eq!(run(&rep, false), (9, 2, 3, 4, 0, 0));
        assert_eq!(run(&rep, true), (5, 2, 2, 0, 0, 0));
    }

    #[test]
    fn unlink_removes_only_the_evicted_ip_from_both_slots() {
        let mut table = Dispatch::new();
        let a = Link {
            ip: 0x1234000,
            ptr: 1,
        };
        let b = Link {
            ip: a.ip + 4096,
            ptr: 2,
        };
        let index = Dispatch::index(a.ip);
        assert_eq!(index, Dispatch::index(b.ip));
        table.publish(a);
        table.publish(b);
        assert!(table.secondary_hit(a.ip));
        assert_eq!(table.links[index].target(), Some(b.ip));
        table.unlink(a.ip);
        assert!(!table.secondary_hit(a.ip));
        assert_eq!(table.links[index].target(), Some(b.ip));
        table.publish(a);
        table.unlink(a.ip);
        assert!(table.links[index].target().is_none());
        assert!(table.secondary_hit(b.ip));
        assert!(!table.clear_links());
        assert!(!table.secondary_hit(b.ip));
    }

    #[test]
    fn clearing_sparse_then_full_then_sparse_removes_all_published_links() {
        let mut table = Dispatch::new();
        for count in [0, 1, SPARSE_LINKS - 1, SPARSE_LINKS, 4096, 2] {
            for index in 0..count {
                let ip = 0x1234000 + index as u64;
                let link = Link { ip, ptr: index + 1 };
                table.publish(link);
                table.publish(link);
            }
            assert_eq!(table.clear_links(), count >= SPARSE_LINKS);
            assert!(table.links.iter().all(|link| link.target().is_none()));
        }
    }

    #[test]
    fn displaced_links_clear_independently_after_saturation_and_unlink() {
        let mut table = Dispatch::new();
        for count in [2, SPARSE_LINKS + 1, 2, 4096] {
            for page in 0..count {
                table.publish(Link {
                    ip: 0x2000000 + (page as u64 * 4096),
                    ptr: page + 1,
                });
            }
            assert!(table.secondary_hit(0x2000000));
            table.unlink(0x2000000);
            assert!(!table.secondary_hit(0x2000000));
            assert_eq!(table.clear_links(), count > SPARSE_LINKS);
            assert!(table.links.iter().all(|link| link.target().is_none()));
        }
    }

    #[test]
    fn repeated_two_bank_collisions_reach_reserve_until_clear() {
        let mut table = Dispatch::new();
        let link = |i: usize| Link {
            ip: 0x10_0080 + (((i % 3) as u64) << 24),
            ptr: i % 3 + 1,
        };
        for _ in 0..2 {
            for i in 0..CONFLICT_LIMIT + 2 {
                table.publish(link(i));
            }
            assert_eq!(table.displaced, 1);
            assert_eq!(table.victim_count, 0);
            table.publish(link(CONFLICT_LIMIT + 2));
            let evicted = link(CONFLICT_LIMIT);
            assert_eq!(table.victim_entry(evicted.ip), Some(evicted.ptr));
            assert_eq!(table.victim_entry(evicted.ip ^ (1 << 48)), None);
            table.unlink(evicted.ip);
            assert!(!table.secondary_hit(evicted.ip));
            table.publish(link(CONFLICT_LIMIT + 3));
            assert!(table.victim_entry(link(CONFLICT_LIMIT + 1).ip).is_some());
            assert!(!table.clear_links());
            assert_eq!(table.victim_count, 0);
            for i in 0..3 {
                assert!(!table.secondary_hit(link(i).ip));
            }
        }
    }

    #[test]
    fn saturated_reserve_alone_is_a_full_clear() {
        let mut table = Dispatch::new();
        for i in 0..CONFLICT_LIMIT + 2 + SPARSE_LINKS {
            table.publish(Link {
                ip: 0x10_0080 + ((i as u64) << 24),
                ptr: i + 1,
            });
        }
        assert_eq!(table.used, [1, 1]);
        assert_eq!(table.victim_count, SPARSE_LINKS);
        assert!(table.clear_links());
        assert!(!table.clear_links());
        assert!(
            table
                .victims
                .as_ref()
                .unwrap()
                .iter()
                .all(|link| link.target().is_none())
        );
    }

    #[test]
    fn victim_links_respect_budget_traps_aliases_and_code_invalidation() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut table = Dispatch::new();
        let mut pages = Pages::new();
        let ip = 0x1234_0000_2fa0;
        let mut translate = |address, bytes: &[u8]| {
            crate::arm::translate(
                address,
                bytes,
                false,
                &mut pages,
                &mut table,
                &Default::default(),
            )
            .unwrap()
            .next()
            .unwrap()
            .1
            .code
        };
        let branch = translate(ip - 2, &[0xff, 0xe0]);
        let pause = translate(ip - 2, &[0xf3, 0x90]);
        let body = translate(ip, &[0x90, 0xf3, 0x90]);
        let mut run = |table: &Dispatch, code: &Native, address, budget, dirty| {
            let mut cpu = Cpu {
                remaining: budget,
                dirty,
                ..Default::default()
            };
            cpu.gpr[0] = address;
            let next = code.run(&mut cpu, &mut image, table);
            (next, cpu.remaining, cpu.steps, cpu.trap)
        };
        assert_eq!(Dispatch::victim(ip), 65535);
        for count in [1, SPARSE_LINKS + 1] {
            for i in 0..=2048 {
                table.publish(body.link(ip + (i << 12)));
            }
            assert_eq!(table.victim_count, 0);
            for i in 0..=count {
                table.publish(body.link(ip + (1 << 24) + ((i as u64) << 12)));
            }
            assert_eq!(table.victim_count, count.min(SPARSE_LINKS));
            assert_eq!(run(&table, &branch, ip, 2, 0), (ip + 3, 0, 3, 4));
            assert_eq!(run(&table, &branch, ip, 1, 0), (ip, 0, 1, 0));
            assert_eq!(run(&table, &branch, ip, 2, 1), (ip, 1, 1, 0));
            assert_eq!(run(&table, &pause, ip, 2, 0), (ip, 1, 1, 4));
            let alias = ip ^ (1 << 48);
            assert_eq!(Dispatch::victim(alias), Dispatch::victim(ip));
            assert_eq!(run(&table, &branch, alias, 2, 0), (alias, 1, 1, 0));
            if count > 1 {
                table.unlink(ip);
                assert_eq!(run(&table, &branch, ip, 2, 0), (ip, 1, 1, 0));
            }
            assert!(table.clear_links());
            assert_eq!(run(&table, &branch, ip, 2, 0), (ip, 1, 1, 0));
            assert!(
                table
                    .victims
                    .as_ref()
                    .unwrap()
                    .iter()
                    .all(|link| link.target().is_none())
            );
        }
    }

    #[test]
    fn collisions_do_not_displace_an_unrelated_primary() {
        let mut table = Dispatch::new();
        let a = Link {
            ip: 0x1234000,
            ptr: 1,
        };
        let b = Link {
            ip: a.ip + 4096,
            ptr: 2,
        };
        let slot = Dispatch::secondary(a.ip) - 4096;
        let other = Link {
            ip: 0xa0000000 + slot as u64,
            ptr: 3,
        };
        assert_ne!(Dispatch::index(a.ip), slot);
        table.publish(other);
        table.publish(a);
        table.publish(b);
        assert_eq!(table.links[slot].target(), Some(other.ip));
        assert!(table.secondary_hit(a.ip));
        table.unlink(a.ip);
        assert_eq!(table.links[slot].target(), Some(other.ip));
    }
}
