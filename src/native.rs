#[cfg(any(test, target_os = "android"))]
pub(crate) mod affinity;
pub(crate) mod blocks;
#[cfg(test)]
pub(crate) use blocks::allocations;
mod destinations;
pub(crate) mod faults;
mod mapping;
pub mod perf;
#[cfg(any(target_os = "android", black_mac_vulkan, test))]
mod sampling;
mod watch;
pub(crate) use destinations::{Destinations, shared_blocks};
pub(crate) use faults::FaultSite;
pub(crate) use watch::CodeWatch;
#[cfg(test)]
mod publication_tests;
use crate::pe::Result;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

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

// Keep one worker's interrupt poll off its neighbour's hot register line
// even when the allocator places guest CPU boxes consecutively.
#[repr(C, align(128))]
#[derive(Default, Debug)]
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
    // fault is the start of the operand. A cross-page access can trap later.
    pub(crate) fault_address: u64,
    pub(crate) fault_write: bool,
    pub(crate) avx: bool,
    pub(crate) pause_switch: bool,
    pub ymm: [[u64; 4]; 16],
    pub dirty: u64,
    pub(crate) processor: u64,
    pub mxcsr: u64,
    pub x87_control: u64,
    pub(crate) x87: crate::arm::x87::State,
    pub(crate) user_flags: u64,
    pub(crate) teb: u64,
    pub(crate) fs: u64,
    pub(crate) selectors: Selectors,
    pub(crate) concurrent: u64,
    pub(crate) interrupt: AtomicU32,
    pub(crate) fast: crate::vm::fast::Context,
    pub(crate) jit: crate::vm::fast::jit::Flight,
    pub(crate) sampled: Vec<u64>,
    pub(crate) x87_fast: crate::arm::x87::region::Fast,
}

// A saved context owns its interrupt word. Copy it atomically, never with a
// bytewise read of the entire CPU while a stop request could be in flight.
macro_rules! cpu_snapshot {
    ($($field:ident),+ $(,)?) => {
        impl Clone for Cpu {
            fn clone(&self) -> Self {
                Self {
                    $($field: self.$field.clone(),)+
                    interrupt: AtomicU32::new(self.interrupt.load(Ordering::Relaxed)),
                    // Means nothing outside a region.
                    x87_fast: Default::default(),
                }
            }
        }
        impl PartialEq for Cpu {
            fn eq(&self, other: &Self) -> bool {
                $(self.$field == other.$field &&)+
                self.interrupt.load(Ordering::Relaxed) == other.interrupt.load(Ordering::Relaxed)
            }
        }
    };
}
cpu_snapshot!(
    gpr,
    nzcv,
    parity,
    gs,
    fault,
    completed,
    trap,
    remaining,
    steps,
    fault_address,
    fault_write,
    ymm,
    dirty,
    mxcsr,
    x87_control,
    x87,
    user_flags,
    teb,
    fs,
    processor,
    avx,
    pause_switch,
    selectors,
    concurrent,
    fast,
    jit,
    sampled,
);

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
        && std::mem::offset_of!(Cpu, fault_write) == 25 * 8
        && std::mem::offset_of!(Cpu, ymm) == 13 * 16
        && std::mem::offset_of!(Cpu, dirty) == 90 * 8
        && std::mem::offset_of!(Cpu, processor) == 91 * 8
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
const SPARSE_LINKS: usize = 1024;

pub(crate) type Victims = Box<[Link]>;

#[repr(C)]
pub struct Dispatch {
    pub links: [Link; 8192],
    base: *mut u8,
    pub(crate) generation: u64,
    touched: [[u16; SPARSE_LINKS]; 2],
    used: [usize; 2],
    victim_count: usize,
    victim_slots: [u16; SPARSE_LINKS],
    displaced: usize,
    conflicts: usize,
    victims: Option<Victims>,
    pub(crate) imports: crate::vm::fast::jit::Cache,
    // Eligibility only. The actual entry must still be a live watched link.
    bridge: crate::hash::NumberSet<u64>,
}
impl Dispatch {
    pub(crate) fn allow_bridge(&mut self, ip: u64) {
        debug_assert_eq!(self.links[Self::index(ip)].target(), Some(ip));
        self.bridge.insert(ip);
    }

    pub(crate) fn has_bridge(&self) -> bool {
        !self.bridge.is_empty()
    }

    pub(crate) fn clear_bridge(&mut self) {
        self.bridge.clear();
    }

    pub(crate) fn bridge_entry(&self, ip: u64) -> Option<usize> {
        if !self.bridge.contains(&ip) {
            return None;
        }
        self.watched_entry(ip)
    }

    pub(crate) fn watched_entry(&self, ip: u64) -> Option<usize> {
        for slot in [Self::index(ip), Self::secondary(ip)] {
            let link = self.links[slot];
            if link.target() == Some(ip) {
                return Some(link.ptr);
            }
        }
        self.victim_entry(ip)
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
        self.current(image)
            && offset < image.main_len.saturating_sub(1023)
            && offset & 4095 <= 4096 - 1024
            && image.permissions[offset >> 12] == 0x20
            && self.links[Self::index(ip)].target() == Some(ip)
    }

    #[cfg(test)]
    pub(super) fn resume(&self, ip: u64, cpu: &mut Cpu, image: &mut crate::pe::Image) -> u64 {
        unsafe { self.prepare(ip, cpu, image).run() }
    }

    #[inline(always)]
    pub(crate) fn prepare(
        &self,
        ip: u64,
        cpu: &mut Cpu,
        image: &mut crate::pe::Image,
    ) -> Invocation {
        let link = self.links[Self::index(ip)];
        assert_eq!(link.target(), Some(ip));
        Invocation::new(link.ptr, cpu, image, self)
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

    /// Reach what a 32-bit program calls without leaving its code.
    pub(crate) fn publish_gate(&mut self, gate: u64) {
        if self.watched_entry(gate).is_none() {
            self.publish(Link {
                ip: gate,
                ptr: crate::arm::gate::enter as *const () as usize,
            });
        }
    }

    pub(super) fn unlink(&mut self, ip: u64) {
        self.bridge.remove(&ip);
        self.imports.unlink(ip);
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
        // A page retirement may have cleared the link in place. A new
        // publication at the same guest IP needs its own promotion decision.
        self.bridge.remove(&link.ip);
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
        self.clear_bridge();
        self.imports.invalidate();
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

    /// Like `clear_links`, but leaves the largest bank to the caller.
    pub(crate) fn forget_links(&mut self) -> Option<Victims> {
        self.victim_count = 0;
        self.clear_links();
        self.victims.take()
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
            base: std::ptr::null_mut(),
            generation: 0,
            touched: [[0; SPARSE_LINKS]; 2],
            used: [0; 2],
            victim_count: 0,
            victim_slots: [0; SPARSE_LINKS],
            displaced: 0,
            conflicts: 0,
            victims: None,
            imports: Default::default(),
            bridge: Default::default(),
        })
    }

    pub fn sync(&mut self, image: &crate::pe::Image) {
        image.sync_memory();
        self.retire(image);
    }
}
const _: () = assert!(std::mem::offset_of!(Dispatch, links) == 0 && size_of::<Link>() == 16);

pub struct Native {
    ptr: NonNull<c_void>,
    faults: Option<faults::Registration>,
    _page: Rc<Page>,
}

pub(super) struct Publication {
    // Tier two keeps one for each region.
    words: u32,
    offset: u32,
    // Words from this one on lie that many bytes further.
    split: u32,
    gap: u32,
    page: Rc<Page>,
}
impl Publication {
    fn new(page: Rc<Page>, offset: usize, words: usize, split: usize, gap: usize) -> Self {
        let small = |n: usize| n.try_into().expect("JIT publication over 4 GB");
        Self {
            words: small(words),
            offset: small(offset),
            split: small(split),
            gap: small(gap),
            page,
        }
    }

    fn start(&self) -> NonNull<c_void> {
        let mapping = self.page.mapping.as_ref().unwrap();
        mapping.entry(self.offset as usize)
    }

    pub(crate) fn address(&self, word: usize) -> usize {
        assert!(word < self.words as usize);
        self.start().as_ptr() as usize + self.distance(word)
    }

    fn distance(&self, word: usize) -> usize {
        let gap = if word < self.split as usize {
            0
        } else {
            self.gap
        };
        word * 4 + gap as usize
    }

    /// Index of the first word in the cold part.
    pub(crate) fn cold_start(&self) -> usize {
        self.split as usize
    }

    /// Convert the displacement of a branch into the index of a cold word.
    /// A branch from the hot part also spans the gap between both parts.
    pub(crate) fn cold_target(&self, from: usize, displacement: i64) -> usize {
        let gap = if from < self.split as usize {
            self.gap / 4
        } else {
            0
        };
        let word = (from as i64 + displacement - i64::from(gap)) as usize;
        debug_assert!((self.split as usize..self.words as usize).contains(&word));
        word
    }

    /// The addresses of both parts. The second may be empty.
    pub(crate) fn spans(&self) -> [std::ops::Range<usize>; 2] {
        let [words, split, gap] = [self.words, self.split, self.gap].map(|n| n as usize);
        let start = self.start().as_ptr() as usize;
        let middle = start + split * 4;
        [start..middle, middle + gap..start + words * 4 + gap]
    }

    // Like publish(), only while the VM owns the pages exclusively between runs.
    pub(crate) fn patch(&mut self, word: usize, instruction: u32) -> Result<()> {
        self.patch_words(word, &[instruction])
    }

    pub(crate) fn patch_words(&mut self, word: usize, instructions: &[u32]) -> Result<()> {
        let mapping = self.page.mapping.as_ref().unwrap();
        let end = if word < self.split as usize {
            self.split
        } else {
            self.words
        } as usize;
        assert!(word <= end && instructions.len() <= end - word);
        let off = self.offset as usize + self.distance(word);
        mapping.publish(off, instructions);
        Ok(())
    }

    pub(super) fn entry(&self, offset: usize) -> Native {
        assert!(offset < self.words as usize);
        Native {
            ptr: unsafe { self.start().byte_add(offset * size_of::<u32>()) },
            faults: None,
            _page: Rc::clone(&self.page),
        }
    }

    #[cfg(test)]
    pub(super) fn entry_with_faults(
        &self,
        offset: usize,
        sites: Vec<FaultSite>,
        exit: usize,
    ) -> Native {
        self.entry_with_ip(0, offset, sites, exit)
    }

    pub(super) fn entry_with_ip(
        &self,
        ip: u64,
        offset: usize,
        sites: Vec<FaultSite>,
        exit: usize,
    ) -> Native {
        let mut entry = self.entry(offset);
        if cfg!(any(test, target_os = "android")) || !sites.is_empty() || perf::enabled() {
            assert!(
                exit < self.words as usize
                    && (sites.iter()).all(|s| (offset..self.words as usize).contains(&s.word))
            );
            entry.faults = Some(faults::Registration::new(
                self.start().as_ptr() as usize,
                offset,
                exit,
                ip,
                sites,
            ));
        }
        entry
    }
}

const PACK_MIN: usize = 16 << 10;
const SPARE_LIMIT: usize = 16;

pub struct Pages {
    current: Option<Rc<Page>>,
    // The page is free between both.
    used: usize,
    top: usize,
    page_size: usize,
    pub pack: bool,
    pub(super) scratch: Vec<u32>,
    pub mappings: u64,
    active: Rc<LivePages>,
    spares: [SparePages; 2],
}
type SparePages = Rc<RefCell<Vec<mapping::Mapping>>>;

#[derive(Default)]
struct LivePages {
    bytes: Cell<usize>,
    shared: Cell<bool>,
    retired: RefCell<Vec<mapping::Mapping>>,
}

/// The pages of code that is not used any more.
pub(crate) struct Retired(Rc<LivePages>);

impl Retired {
    pub(crate) fn bytes(&self) -> usize {
        self.0.bytes.get()
    }

    /// Returns whether to call it again.
    pub(crate) fn free_some(&self, pages: usize) -> bool {
        let mut retired = self.0.retired.borrow_mut();
        let left = retired.len().saturating_sub(pages);
        for mapping in retired.drain(left..) {
            self.0.bytes.set(self.0.bytes.get() - mapping.len());
        }
        // What a thread still keeps for a loop returns by itself.
        self.0.shared.set(left != 0);
        left != 0
    }
}

struct Page {
    active: Rc<LivePages>,
    recycle: Option<SparePages>,
    mapping: Option<mapping::Mapping>,
    len: usize,
}

impl Pages {
    pub fn new() -> Self {
        Self {
            current: None,
            used: 0,
            top: 0,
            page_size: crate::pe::arena::page_size(),
            pack: true,
            scratch: Vec::new(),
            mappings: 0,
            active: Default::default(),
            spares: Default::default(),
        }
    }
    pub(super) fn active_bytes(&self) -> usize {
        self.active.bytes.get()
    }
    /// Of those bytes, what no block uses any more.
    pub(crate) fn retired_bytes(&self) -> usize {
        let retired = self.active.retired.borrow();
        retired.iter().map(mapping::Mapping::len).sum()
    }
    /// The bytes of the regions of code, how many of them are free, and how
    /// many of the free ones still take memory.
    pub(crate) fn regions() -> [usize; 3] {
        mapping::regions()
    }
    /// Whether it is worth scheduling a call to return_some.
    pub(crate) fn pending_returns() -> bool {
        mapping::pending_returns()
    }
    /// Gives some memory of free code back to the system.
    pub(crate) fn return_some() {
        mapping::return_some();
    }
    /// Go on with fresh pages. No thread may still reach the old ones, which
    /// return once their code is gone and somebody calls `free_some`.
    pub(crate) fn renew(&mut self) -> Retired {
        let active = Rc::new(LivePages::default());
        active.shared.set(self.is_shared());
        self.current = None;
        self.used = 0;
        self.top = 0;
        Retired(std::mem::replace(&mut self.active, active))
    }
    /// Leave the current page and the spare ones behind. What comes next
    /// starts on fresh memory instead of the holes of older code.
    pub(crate) fn restart(&mut self) {
        self.current = None;
        self.used = 0;
        self.top = 0;
        for bin in &self.spares {
            bin.borrow_mut().clear();
        }
    }
    pub(crate) fn share(&mut self) {
        self.active.shared.set(true);
    }
    pub(crate) fn is_shared(&self) -> bool {
        self.active.shared.get()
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
        let free = self.current.as_ref().map_or(0, |_| self.top - self.used);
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
        let page = self.page(len, usize::MAX)?;
        let offset = self.used;
        page.mapping.as_ref().unwrap().publish(offset, code);
        self.used = (offset + len).next_multiple_of(16);
        Ok(Publication::new(page, offset, code.len(), code.len(), 0))
    }

    /// Publish `split` words with the others and `cold` more at the far end
    /// of the page, less than `reach` bytes away. `link` gets the distance
    /// between both in words. Return its words to the linker for patching
    /// edges and collecting statistics without cloning the whole block.
    pub(crate) fn publish_split(
        &mut self,
        split: usize,
        cold: usize,
        reach: usize,
        link: impl FnOnce(usize) -> Vec<u32>,
    ) -> Result<(Publication, Vec<u32>)> {
        let (near, far) = ((split * 4).next_multiple_of(16), cold * 4);
        let far = far.next_multiple_of(16);
        let page = self.page(near + far, reach)?;
        let offset = self.used;
        let base = if page.len <= reach {
            self.top - far
        } else {
            offset + near // Too large a page for its ends to reach each other.
        };
        let gap = base - (offset + split * 4);
        let code = link(gap / 4);
        assert!(split != 0 && code.len() == split + cold);
        let mapping = page.mapping.as_ref().unwrap();
        mapping.publish(base, &code[split..]);
        mapping.publish(offset, &code[..split]);
        if page.len <= reach {
            self.used += near;
            self.top = base;
        } else {
            self.used = base + far;
        }
        Ok((Publication::new(page, offset, code.len(), split, gap), code))
    }

    /// The current page if it has room for this and is not larger than `limit`.
    fn page(&mut self, len: usize, limit: usize) -> Result<Rc<Page>> {
        if let Some(page) = self.current.as_ref().filter(|page| {
            self.pack && self.used + len <= self.top && (page.len <= limit || len > limit)
        }) {
            return Ok(Rc::clone(page));
        }
        let unit = self.unit();
        let capacity = len.next_multiple_of(unit);
        let recycle = if self.pack && capacity <= 32 << 10 {
            self.spares.get(capacity / unit - 1)
        } else {
            None
        };
        let mapping = if let Some(free) = recycle.and_then(|bin| bin.borrow_mut().pop()) {
            free
        } else {
            let mapping = mapping::Mapping::new(capacity)?;
            self.mappings += 1;
            mapping
        };
        self.active.bytes.set(self.active.bytes.get() + capacity);
        let page = Rc::new(Page {
            active: Rc::clone(&self.active),
            mapping: Some(mapping),
            len: capacity,
            recycle: recycle.cloned(),
        });
        self.used = 0;
        self.top = capacity;
        self.current = Some(Rc::clone(&page));
        Ok(page)
    }
}
impl Native {
    pub(crate) fn address(&self) -> usize {
        self.ptr.as_ptr() as usize
    }
    pub(super) fn link(&self, ip: u64) -> Link {
        Link {
            ip,
            ptr: self.ptr.as_ptr() as usize,
        }
    }
    #[cfg(test)]
    pub(super) fn run(&self, cpu: &mut Cpu, image: &mut crate::pe::Image, table: &Dispatch) -> u64 {
        unsafe { self.prepare(cpu, image, table).run() }
    }

    pub(crate) fn prepare(
        &self,
        cpu: &mut Cpu,
        image: &mut crate::pe::Image,
        table: &Dispatch,
    ) -> Invocation {
        Invocation::new(self.ptr.as_ptr() as usize, cpu, image, table)
    }

    #[cfg(test)]
    fn enter(entry: usize, cpu: &mut Cpu, memory: *mut u8, table: *const Dispatch) -> u64 {
        unsafe {
            Invocation {
                entry,
                cpu,
                memory,
                table,
                victims: std::ptr::null(),
                #[cfg(target_os = "macos")]
                stores: std::ptr::null(),
                tid: 0,
                target: 0,
            }
            .run()
        }
    }
}

pub(crate) struct Invocation {
    #[cfg(target_os = "macos")]
    stores: *const faults::StoreMap,
    entry: usize,
    cpu: *mut Cpu,
    memory: *mut u8,
    table: *const Dispatch,
    victims: *const Link,
    tid: u32,
    /// The guest address of a gate, which has one entry for all of them.
    target: u64,
}

impl Invocation {
    pub(crate) fn interrupt(&self) -> *mut AtomicU32 {
        unsafe { &raw mut (*self.cpu).interrupt }
    }

    #[inline(always)]
    fn new(entry: usize, cpu: &mut Cpu, image: &mut crate::pe::Image, table: &Dispatch) -> Self {
        image.sync_memory();
        Self::pinned(
            entry,
            cpu,
            image.jit_base(),
            table,
            #[cfg(target_os = "macos")]
            image.store_map(),
            image.tid,
        )
    }

    // A cross-tier flight has already synchronized and pinned the mapping.
    pub(crate) fn pinned(
        entry: usize,
        cpu: *mut Cpu,
        memory: *mut u8,
        table: &Dispatch,
        #[cfg(target_os = "macos")] stores: *const faults::StoreMap,
        tid: u32,
    ) -> Self {
        Self {
            #[cfg(target_os = "macos")]
            stores,
            entry,
            cpu,
            memory,
            tid,
            target: 0,
            table,
            victims: if table.victim_count == 0 {
                std::ptr::null()
            } else {
                table.victims.as_ref().unwrap().as_ptr()
            },
        }
    }

    /// # Safety
    /// Keep CPU, dispatch, permissions, memory and linked code pinned until
    /// return. Only this thread may change the CPU (except interrupt) or use
    /// the dispatch table. No mapping or permission changes may race the JIT.
    #[inline(always)]
    pub(crate) unsafe fn run(self) -> u64 {
        let Self {
            #[cfg(target_os = "macos")]
            stores,
            mut entry,
            cpu,
            memory,
            table,
            victims,
            tid,
            mut target,
        } = self;
        let control = unsafe { (*cpu).mxcsr } & 0xe040;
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
        let invoke = move || {
            let mut budget = 0;
            loop {
                let next: u64;
                // Every JIT exit, including a fault, publishes both counters before returning to the VM.
                unsafe {
                    std::arch::asm!(
                        // Spill only the invariant CPU and table pointers
                        // and the return PC. x27 is preserved by the C ABI.
                        "stp x0, x4, [sp, #-48]!",
                        "adr x9, 2f",
                        "str x9, [sp, #16]",
                        "blr x8",
                        "2: add sp, sp, #48",
                        inout("x0") cpu => next,
                        in("x27") memory,
                        in("x4") table,
                        in("x8") entry,
                        in("x7") target,
                        inout("x20") (*cpu).remaining,
                        inout("x21") (*cpu).steps,
                        clobber_abi("C"),
                    );
                    if victims.is_null()
                        || (*cpu).remaining == 0
                        || (*cpu).trap != 0
                        || (*cpu).dirty != 0
                        || (*cpu).interrupt.load(Ordering::Relaxed) != 0
                    {
                        break next;
                    }
                    let link = *victims.add(Dispatch::victim(next));
                    if link.target() != Some(next) {
                        break next;
                    }
                    // A gate that declines gives its own address back.
                    if next == target && (*cpu).remaining == budget {
                        break next;
                    }
                    budget = (*cpu).remaining;
                    entry = link.ptr;
                    target = next;
                }
            }
        };
        let result = faults::run(
            cpu,
            table,
            memory,
            #[cfg(target_os = "macos")]
            stores,
            tid,
            invoke,
        );
        if control != 0 {
            unsafe {
                std::arch::asm!("msr fpcr, {v}",v=in(reg)saved,options(nostack));
            }
        }
        result
    }
}
impl Drop for Page {
    fn drop(&mut self) {
        let mapping = self.mapping.take().unwrap();
        if self.active.shared.get() {
            // Another lane may still be executing a raw link, even if the
            // publication predates share() or the cache entry was invalidated.
            self.active.retired.borrow_mut().push(mapping);
            return;
        }
        self.active.bytes.set(self.active.bytes.get() - self.len);
        if let Some(bin) = &self.recycle {
            let mut free = bin.borrow_mut();
            if free.len() < SPARE_LIMIT {
                free.push(mapping);
            }
        }
    }
}

#[test]
fn recycled_jit_pages_keep_live_entries_and_publish_fresh_code() {
    let mut pages = Pages::new();
    let mut code = vec![0xd65f03c0; pages.unit() / 4];
    code[0] = 0xd2800020; // mov x0, #1
    let first = pages.publish(&code).unwrap();
    let ptr = first.start();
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
    assert_eq!(replacement.start(), ptr);
    assert_ne!(replacement.start(), second.start());
    assert_ne!(replacement.start(), third.start());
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

#[cfg(test)]
mod link_tests {
    use super::*;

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
                let base = 0x2_0000_0000;
                let target = base + 0x10000 + delta;
                v.image.protect_pages(base, base + 0x20000, 0x40);
                v.image.windows.push(crate::pe::Window {
                    start: base,
                    size: 0x20000,
                    offset: v.image.mem.offset(base),
                    protection: 0x40,
                });
                v.image.exec.push(target..target + 6);
                let pos = v.image.mem.offset(target);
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
            if write_code {
                assert!(table.track(&vm.image, ip..ip + 2));
            }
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
        assert_eq!(run(&[0xc6, 7, 0x90, 0xf3, 0x90], true), (0, 1, 1, 1, 0, 0));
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
    fn a_gate_among_the_victims_declines_once() {
        let mut vm = crate::tests::vm(&[0xc3]);
        let mut table = Dispatch::new();
        let gate = crate::wow::GATES + 0x140;
        table.remember(Link {
            ip: gate,
            ptr: crate::arm::gate::enter as *const () as usize,
        });
        let mut pages = Pages::new();
        let jump = crate::arm::translate(
            0x40_1000,
            &[0xff, 0xe0],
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
        let mut cpu = Cpu {
            remaining: 10,
            ..Default::default()
        };
        cpu.gpr[0] = gate;
        // Nothing stands behind this gate, so the dispatcher has to look.
        assert_eq!(jump.run(&mut cpu, &mut vm.image, &table), gate);
        assert_eq!((cpu.remaining, cpu.steps), (9, 1));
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
