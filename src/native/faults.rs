//! Precise side exits from translated guest memory accesses.
#![cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
#[cfg(target_os = "macos")]
pub(crate) use super::watch::StoreMap;
use super::{Cpu, Dispatch};
mod crash;
#[cfg(any(test, all(target_os = "android", feature = "apk")))]
mod probe;
mod thread;
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering::SeqCst};
use std::sync::{Mutex, Once, OnceLock};

#[derive(Clone, Copy, Debug)]
pub(crate) struct FaultSite {
    pub word: usize,
    pub ip: u64,
    pub completed: u64,
}

// A worker can enter a translation published by another host thread.
// Writers serialize removal. Signal readers follow immutable nodes. Retain
// each unlinked node until all readers that could have seen it have left.
struct Bucket {
    head: AtomicPtr<Block>,
    readers: AtomicUsize,
}

fn bucket(pc: usize) -> &'static Bucket {
    static TABLE: [Bucket; 4096] = [const {
        Bucket {
            head: AtomicPtr::new(ptr::null_mut()),
            readers: AtomicUsize::new(0),
        }
    }; 4096];
    &TABLE[(pc >> 14) & 4095]
}

struct Block {
    range: std::ops::Range<usize>,
    block: usize,
    ip: u64,
    publication: usize,
    exit: usize,
    tier2: bool,
    sites: Box<[FaultSite]>,
    next: AtomicPtr<Block>,
}

impl Block {
    fn bucket(&self) -> &'static Bucket {
        bucket(self.range.start)
    }
}

static WRITERS: Mutex<()> = Mutex::new(());
pub(crate) struct Registration(Box<[Block]>);

impl Registration {
    pub(super) fn new(
        publication: usize,
        offset: usize,
        exit: usize,
        ip: u64,
        mut sites: Vec<FaultSite>,
    ) -> Self {
        sites.sort_unstable_by_key(|site| site.word);
        let range = publication + offset * 4..publication + (exit + 1) * 4;
        Self::publish(
            publication,
            publication + exit * 4,
            &sites,
            false,
            range,
            ip,
        )
    }

    fn publish(
        publication: usize,
        exit: usize,
        sites: &[FaultSite],
        tier2: bool,
        range: std::ops::Range<usize>,
        ip: u64,
    ) -> Self {
        // Keep full code ranges for diagnostics, but allow recovery only
        // on an exact site. Packed blocks can cross a 16 KiB hash boundary.
        let nodes: Box<[_]> = ((range.start & !16383)..range.end)
            .step_by(16384)
            .map(|page| {
                let span = range.start.max(page)..range.end.min(page + 16384);
                let before = |pc| sites.partition_point(|s| publication + 4 * s.word < pc);
                Block {
                    publication,
                    exit,
                    tier2,
                    sites: sites[before(span.start)..before(span.end)].into(),
                    next: AtomicPtr::new(ptr::null_mut()),
                    block: range.start,
                    range: span,
                    ip,
                }
            })
            .collect();
        let _guard = WRITERS.lock().unwrap();
        for node in &nodes {
            let head = &node.bucket().head;
            node.next.store(head.load(SeqCst), SeqCst);
            head.store(ptr::from_ref(node).cast_mut(), SeqCst);
        }
        Self(nodes)
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        let _guard = WRITERS.lock().unwrap();
        for node in &self.0 {
            let bucket = node.bucket();
            let mut link = &bucket.head;
            while !ptr::eq(link.load(SeqCst), node) {
                // Only the writer holding WRITERS can unlink or free a node.
                link = unsafe { &(*link.load(SeqCst)).next };
            }
            link.store(node.next.load(SeqCst), SeqCst);
            while bucket.readers.load(SeqCst) != 0 {
                std::hint::spin_loop();
            }
        }
    }
}

struct Location {
    site: Option<FaultSite>,
    #[cfg(target_os = "macos")]
    fallthrough: bool,
    exit: usize,
    tier2: bool,
    ip: u64,
    block: usize,
}

fn lookup(pc: usize) -> Option<Location> {
    let bucket = bucket(pc);
    bucket.readers.fetch_add(1, SeqCst);
    let mut link = bucket.head.load(SeqCst);
    let mut found = None;
    while let Some(block) = unsafe { link.as_ref() } {
        if block.range.contains(&pc) && pc.is_multiple_of(4) {
            let site = block
                .sites
                .binary_search_by_key(&pc, |s| block.publication + 4 * s.word)
                .ok()
                .map(|i| block.sites[i]);
            found = Some(Location {
                site,
                #[cfg(target_os = "macos")]
                fallthrough: block.range.end - pc > 4,
                exit: block.exit,
                tier2: block.tier2,
                ip: block.ip,
                block: block.block,
            });
            break;
        }
        link = block.next.load(SeqCst);
    }
    bucket.readers.fetch_sub(1, SeqCst);
    found
}

/// Signal-safe: the guest block and tier of a translated host PC.
pub(crate) fn translated(pc: usize) -> Option<(u64, bool)> {
    lookup(pc & !3).map(|loc| (loc.ip, loc.tier2))
}

/// Signal-safe: the guest thread running on this pthread, or 0.
pub(crate) fn guest_thread() -> u32 {
    thread::interrupted().map_or(0, |slot| {
        slot.tid.load(std::sync::atomic::Ordering::Relaxed)
    })
}

pub(crate) fn install() {
    thread::current();
}

#[allow(dead_code)]
pub(crate) fn set_guest_tid(tid: u32) {
    let slot = thread::current();
    // An in-flight pthread may already have swapped its image for the placeholder.
    if tid != 0 {
        slot.tid.store(tid, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Register a tier-two publication until its owner is retired. Both addresses
/// are absolute. Word indices are relative to entry. The local exit stub
/// spills the intact tier-two register file and retries x0 in tier one.
#[allow(dead_code)]
pub(crate) fn register(entry: usize, exit: usize, sites: &[FaultSite]) -> Registration {
    install();
    assert!(sites.windows(2).all(|s| s[0].word < s[1].word));
    let end = sites.last().map_or(entry, |s| entry + (s.word + 1) * 4);
    Registration::publish(
        entry,
        exit,
        sites,
        true,
        entry..end,
        sites.first().map_or(0, |s| s.ip),
    )
}

/// The exit stub may lie in another part of the publication.
/// Both publish the entire executable range for crash attribution.
#[allow(dead_code)]
pub(crate) fn register_region(
    entry: usize,
    exit: usize,
    span: std::ops::Range<usize>,
    ip: u64,
    sites: &[FaultSite],
) -> Registration {
    install();
    assert!(span.contains(&entry));
    assert!(sites.windows(2).all(|s| s[0].word < s[1].word));
    Registration::publish(entry, exit, sites, true, span, ip)
}

/// An acquire or release access which leaves its 16-byte granule.
fn crosses(word: u32, addr: usize) -> bool {
    let size = 1 << (word >> 30);
    let ordered = matches!(word & 0x3fff_fc00, 0x38bf_c000 | 0x08df_fc00 | 0x089f_fc00)
        || word & 0x3f20_0c00 == 0x1900_0000;
    ordered && (addr & 15) + size > 16
}

struct Frame {
    cpu: *mut Cpu,
    dispatch: *const Dispatch,
    memory: *mut u8,
    #[cfg(target_os = "macos")]
    stores: *const StoreMap,
}

impl Frame {
    // A registered scalar STR [x27, Xm] has no writeback, flags, or other
    // effects. Only advance to its registered fallthrough after reproducing
    // the complete store through the alias. All other faults take the normal
    // side exit, including unaligned, exclusive and speculative operations.
    #[cfg(target_os = "macos")]
    unsafe fn retry_store(&self, pc: u64, x: &[u64], addr: usize, tier2: bool) -> bool {
        if x[27] != self.memory as u64
            || tier2 != self.dispatch.is_null()
            || x[if tier2 { 28 } else { 0 }] != self.cpu as u64
            || (!tier2 && x[4] != self.dispatch as u64)
        {
            return false;
        }
        let Some(map) = (unsafe { self.stores.as_ref() }) else {
            return false;
        };
        let word = unsafe { (pc as *const u32).read() };
        if word & 0x3fe0_ffe0 != 0x3820_6b60 {
            return false;
        }
        let Some(&va) = x.get(((word >> 16) & 31) as usize) else {
            return false;
        };
        if addr.checked_sub(self.memory as usize) != Some(va as usize) {
            return false;
        }
        let value = match word & 31 {
            31 => 0,
            reg => match x.get(reg as usize) {
                Some(&v) => v,
                None => return false,
            },
        };
        map.store(va as usize, 1 << (word >> 30), value)
    }

    // Called exclusively by the interrupted thread while the assembly owns
    // Cpu. No VM borrows, allocation or locks here.
    unsafe fn handle(
        &self,
        pc: &mut u64,
        x: &mut [u64],
        addr: usize,
        site: FaultSite,
        exit: usize,
    ) -> bool {
        if x[0] != self.cpu as u64 || x[4] != self.dispatch as u64 || x[27] != self.memory as u64 {
            return false;
        }
        // A speculative probe branches to its scalar path with all state intact.
        if site.completed == u64::MAX {
            *pc = pc.wrapping_add(site.ip.wrapping_mul(4));
            return true;
        }
        // The generated load/store, pair, SIMD and exclusive opcodes
        // distinguish loads by bit 22, except signed integer loads to X.
        let opcode = unsafe { (*pc as *const u32).read() };
        // LSE updates and CAS/CASP may set bit 22 even though they write.
        let write = opcode & 0x3f20_0c00 == 0x3820_0000
            || opcode & 0x3f20_7c00 == 0x0820_7c00
            || opcode & (1 << 22) == 0 && opcode & 0x3e80_0000 != 0x3880_0000;
        let va = addr.wrapping_sub(self.memory as usize);
        unsafe {
            (*self.cpu).fault = x[12];
            (*self.cpu).fault_address = va as u64;
            (*self.cpu).fault_write = write;
            (*self.cpu).completed = site.completed;
            (*self.cpu).trap = 1;
        }
        x[0] = site.ip;
        *pc = exit as u64;
        true
    }
}

pub(crate) fn run<T>(
    cpu: *mut Cpu,
    dispatch: *const Dispatch,
    memory: *mut u8,
    #[cfg(target_os = "macos")] stores: *const StoreMap,
    tid: u32,
    invoke: impl FnOnce() -> T,
) -> T {
    let slot = thread::current();
    let frame = Frame {
        cpu,
        dispatch,
        memory,
        #[cfg(target_os = "macos")]
        stores,
    };
    use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};
    struct Reset(&'static thread::Slot, *mut Frame, u32);
    impl Drop for Reset {
        fn drop(&mut self) {
            self.0.active.store(self.1, Release);
            self.0.tid.store(self.2, Relaxed);
        }
    }
    let _reset = Reset(slot, slot.active.load(Acquire), slot.tid.load(Relaxed));
    // The parallel dispatcher swaps image.tid for an empty slot before
    // preparing the invocation. Retain the registered pthread id in that case.
    if tid != 0 {
        slot.tid.store(tid, Relaxed);
    }
    slot.active.store(ptr::from_ref(&frame).cast_mut(), Release);
    invoke()
}

struct Stack {
    bytes: Box<[u8]>,
    prior: libc::stack_t,
}

const SIGNALS: [i32; 7] = [
    libc::SIGSEGV,
    libc::SIGBUS,
    libc::SIGILL,
    libc::SIGFPE,
    libc::SIGTRAP,
    libc::SIGABRT,
    libc::SIGSYS,
];
static PREVIOUS: OnceLock<[libc::sigaction; SIGNALS.len()]> = OnceLock::new();

impl Stack {
    fn install() -> Option<Self> {
        static INSTALL: Once = Once::new();
        unsafe {
            let mut prior = std::mem::zeroed::<libc::stack_t>();
            assert_eq!(libc::sigaltstack(ptr::null(), &mut prior), 0);
            let stack = if prior.ss_flags & libc::SS_DISABLE != 0 || prior.ss_size < libc::SIGSTKSZ
            {
                let mut bytes = vec![0; libc::SIGSTKSZ.max(64 * 1024)].into_boxed_slice();
                let alt = libc::stack_t {
                    ss_sp: bytes.as_mut_ptr().cast(),
                    ss_size: bytes.len(),
                    ss_flags: 0,
                };
                assert_eq!(libc::sigaltstack(&alt, ptr::null_mut()), 0);
                Some(Self { bytes, prior })
            } else {
                None
            };
            INSTALL.call_once(|| {
                crash::prepare();
                // Use the public sigaction interposed by ART's sigchain.
                // Never replace the kernel handler behind its back.
                let prior = PREVIOUS.get_or_init(|| {
                    SIGNALS.map(|sig| {
                        let mut old = std::mem::zeroed();
                        assert_eq!(libc::sigaction(sig, ptr::null(), &mut old), 0);
                        old
                    })
                });
                for (sig, old) in SIGNALS.into_iter().zip(prior) {
                    let mut action: libc::sigaction = std::mem::zeroed();
                    action.sa_mask = old.sa_mask;
                    action.sa_flags = libc::SA_SIGINFO
                        | libc::SA_ONSTACK
                        | (old.sa_flags & (libc::SA_RESTART | libc::SA_NODEFER));
                    action.sa_sigaction = handler as *const () as usize;
                    assert_eq!(libc::sigaction(sig, &action, ptr::null_mut()), 0);
                }
            });
            stack
        }
    }
}

impl Drop for Stack {
    fn drop(&mut self) {
        unsafe {
            let mut current: libc::stack_t = std::mem::zeroed();
            if libc::sigaltstack(ptr::null(), &mut current) != 0
                || (current.ss_sp == self.bytes.as_mut_ptr().cast()
                    && libc::sigaltstack(&self.prior, ptr::null_mut()) != 0)
            {
                // Never leave a kernel-registered stack pointing at freed storage.
                Box::leak(std::mem::take(&mut self.bytes));
            }
        }
    }
}

unsafe extern "C" fn handler(sig: i32, info: *mut libc::siginfo_t, raw: *mut c_void) {
    unsafe {
        if !raw.is_null() && !info.is_null() {
            let ctx = &mut *raw.cast::<libc::ucontext_t>();
            #[cfg(target_vendor = "apple")]
            let (pc, x) = {
                let state = &mut (*ctx.uc_mcontext).__ss;
                (&mut state.__pc, &mut state.__x)
            };
            #[cfg(not(target_vendor = "apple"))]
            let (pc, x) = (&mut ctx.uc_mcontext.pc, &mut ctx.uc_mcontext.regs);
            if let Some(loc) = lookup(*pc as usize)
                && let Some(slot) = thread::interrupted()
            {
                #[cfg(any(test, all(target_os = "android", feature = "apk")))]
                slot.observed.store(ptr::addr_of!(sig).addr(), SeqCst);
                let code = (*info).si_code;
                // Exclude async deliveries, MTE, and other kernel diagnostics.
                if ((sig == libc::SIGSEGV && matches!(code, 1 | 2))
                    || (sig == libc::SIGBUS && matches!(code, 1..=3)))
                    && let Some(site) = loc.site
                {
                    #[cfg(target_os = "macos")]
                    if loc.fallthrough
                        && site.completed != u64::MAX
                        && let Some(frame) = slot
                            .active
                            .load(std::sync::atomic::Ordering::Acquire)
                            .as_ref()
                        && frame.retry_store(*pc, x, (*info).si_addr() as usize, loc.tier2)
                    {
                        *pc += 4;
                        return;
                    }
                    if loc.tier2 {
                        let cpu = x[28] as *mut Cpu;
                        // Darwin reports protection faults with this code too.
                        (*cpu).jit.unaligned = sig == libc::SIGBUS
                            && code == libc::BUS_ADRALN
                            && crosses(*(*pc as *const u32), (*info).si_addr() as usize);
                        (*cpu).completed = site.completed;
                        (*cpu).fault = ((*info).si_addr() as u64).wrapping_sub(x[27]);
                        (*cpu).trap = 1;
                        x[0] = site.ip;
                        *pc = loc.exit as u64;
                        return;
                    }
                    if let Some(frame) = slot
                        .active
                        .load(std::sync::atomic::Ordering::Acquire)
                        .as_ref()
                        && frame.handle(pc, x, (*info).si_addr() as usize, site, loc.exit)
                    {
                        return;
                    }
                }
                crash::report(
                    sig,
                    slot.tid.load(std::sync::atomic::Ordering::Relaxed),
                    *pc,
                    &loc,
                );
            }
        }
        crate::win::files::saves::settle();
        let Some(old) = PREVIOUS.get().and_then(|prior| {
            SIGNALS
                .iter()
                .position(|s| *s == sig)
                .map(|index| &prior[index])
        }) else {
            libc::signal(sig, libc::SIG_DFL);
            libc::raise(sig);
            return;
        };
        if old.sa_flags & libc::SA_RESETHAND != 0 {
            libc::signal(sig, libc::SIG_DFL);
        }
        match old.sa_sigaction {
            libc::SIG_DFL => {
                if libc::sigaction(sig, old, ptr::null_mut()) != 0 {
                    libc::_exit(128 + sig);
                }
                libc::raise(sig);
            }
            libc::SIG_IGN => {}
            callback if old.sa_flags & libc::SA_SIGINFO != 0 => {
                let f: unsafe extern "C" fn(i32, *mut libc::siginfo_t, *mut c_void) =
                    std::mem::transmute(callback);
                f(sig, info, raw);
            }
            callback => {
                let f: unsafe extern "C" fn(i32) = std::mem::transmute(callback);
                f(sig);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::Pages;

    #[cfg(target_os = "macos")]
    #[test]
    fn chains_prior_handlers_outside_translated_code() {
        use std::sync::atomic::{AtomicI32, Ordering};

        // Process-wide signal disposition changes must not race other tests.
        const CHILD: &str = "BLACK_TEST_PRIOR_HANDLERS";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("--exact")
                .arg("native::faults::tests::chains_prior_handlers_outside_translated_code")
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            return;
        }
        static SEEN: AtomicI32 = AtomicI32::new(0);
        extern "C" fn prior(sig: i32) {
            SEEN.store(sig, Ordering::Relaxed);
        }
        unsafe extern "C" fn prior_info(sig: i32, info: *mut libc::siginfo_t, ctx: *mut c_void) {
            let mut mask = unsafe { std::mem::zeroed() };
            if !ctx.is_null()
                && !info.is_null()
                && unsafe { (*info).si_signo == sig }
                && unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, ptr::null(), &mut mask) } == 0
                && unsafe { libc::sigismember(&mask, libc::SIGUSR1) } == 1
            {
                SEEN.store(-sig, Ordering::Relaxed);
            }
        }
        unsafe {
            for sig in SIGNALS {
                assert_ne!(
                    libc::signal(sig, prior as *const () as usize),
                    libc::SIG_ERR
                );
            }
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
            action.sa_sigaction = prior_info as *const () as usize;
            libc::sigaddset(&mut action.sa_mask, libc::SIGUSR1);
            assert_eq!(libc::sigaction(libc::SIGSEGV, &action, ptr::null_mut()), 0);
            let mut backing = vec![0u8; libc::SIGSTKSZ];
            let alt = libc::stack_t {
                ss_sp: backing.as_mut_ptr().cast(),
                ss_size: backing.len(),
                ss_flags: 0,
            };
            let mut before = std::mem::zeroed();
            assert_eq!(libc::sigaltstack(&alt, &mut before), 0);
            install();
            let mut after: libc::stack_t = std::mem::zeroed();
            assert_eq!(libc::sigaltstack(ptr::null(), &mut after), 0);
            assert_eq!(after.ss_sp, alt.ss_sp);
            for sig in SIGNALS {
                assert_eq!(libc::raise(sig), 0);
                let expected = if sig == libc::SIGSEGV { -sig } else { sig };
                assert_eq!(SEEN.swap(0, Ordering::Relaxed), expected);
            }
            assert_eq!(libc::sigaltstack(&before, ptr::null_mut()), 0);
        }
    }

    #[test]
    fn packed_ranges_cross_buckets_but_only_exact_sites_can_resume() {
        let start = 0x20_0000 - 8;
        let site = FaultSite {
            word: 2,
            ip: 0x1234,
            completed: 0,
        };
        let registration = Registration::new(start, 1, 3, 0x1200, vec![site]);
        assert!(lookup(start).is_none());
        let first = lookup(start + 4).unwrap();
        assert_eq!((first.block, first.ip), (start + 4, 0x1200));
        assert!(first.site.is_none());
        assert_eq!(lookup(start + 8).unwrap().site.unwrap().ip, site.ip);
        assert!(lookup(start + 9).is_none());
        assert!(lookup(start + 12).unwrap().site.is_none());
        assert!(lookup(start + 16).is_none());
        drop(registration);
        assert!(lookup(start + 4).is_none() && lookup(start + 8).is_none());
    }

    #[test]
    fn tier_two_fault_spills_through_registered_exit_on_another_thread() {
        let code = Pages::new()
            .publish(&[
                0xf9400765, // ldr x5, [x27, #8]
                0xd4200000, // unreachable
                0xd65f03c0, // local exit
            ])
            .unwrap();
        let entry = code.ptr.as_ptr() as usize;
        let sites = [FaultSite {
            word: 0,
            ip: 0x12345678,
            completed: 6,
        }];
        let registration = register(entry, entry + 8, &sites);
        std::thread::scope(|scope| {
            scope.spawn(move || {
                install();
                let mut cpu = Cpu::default();
                let next: u64;
                unsafe {
                    std::arch::asm!("blr x8",in("x8") entry,in("x27") 0usize,
                        in("x28") &mut cpu, lateout("x0") next,clobber_abi("C"));
                }
                assert_eq!(
                    (next, cpu.completed, cpu.trap, cpu.fault),
                    (0x12345678, 6, 1, 8)
                );
            });
        });
        drop(registration);
        assert!(lookup(entry).is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn tier_two_store_only_resumes_at_the_next_instruction_on_private_data() {
        let mut vm = crate::tests::vm(&[0xc3]);
        let ip = vm.image.entry;
        assert!(vm.table.track(&vm.image, ip..ip + 1));
        let code = Pages::new()
            .publish(&[
                0xf82c6b65, // str x5,[x27,x12]
                0xd2800540, // mov x0,#42
                0xd65f03c0, // ret
            ])
            .unwrap();
        let entry = code.address(0);
        let _sites = register_region(
            entry,
            entry + 8,
            entry..entry + 12,
            ip,
            &[FaultSite {
                word: 0,
                ip,
                completed: 2,
            }],
        );
        let base = vm.image.jit_base();
        let value = 0xabcdef0123456789u64;
        for (va, resume) in [(ip + 16, true), (ip + 17, false), (ip, false)] {
            let mut cpu = Cpu::default();
            let before = vm.image.read64(va).unwrap();
            let next = run(&mut cpu, ptr::null(), base, vm.image.store_map(), 1, || {
                let next: u64;
                unsafe {
                    std::arch::asm!("blr x8", in("x8") entry, in("x27") base, in("x28") &mut cpu,
                        in("x5") value, in("x12") va, lateout("x0") next, clobber_abi("C"));
                }
                next
            });
            if resume {
                assert_eq!((next, cpu.trap, vm.image.read64(va)), (42, 0, Ok(value)));
            } else {
                assert_eq!((next, cpu.trap, cpu.completed), (ip, 1, 2));
                assert_eq!(vm.image.read64(va), Ok(before));
            }
        }
        vm.image.mem.on_code_write = Some(std::rc::Rc::new(|| {}));
        assert!(vm.image.store_map().is_null());
    }

    #[test]
    fn packed_load_store_and_speculative_side_exits_preserve_counters() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let table = Dispatch::new();
        let mut pages = Pages::new();
        let publication = pages
            .publish(&[
                0xd503201f, 0xf940000c, // ldr x12, [x0]
                0xf86c6b65, // ldr x5, [x27, x12]
                0xd65f03c0, 0xf940000c, 0xf82c6b65, // str x5, [x27, x12]
                0xd65f03c0, 0xf940000c, 0xf86c6b65, 0xd65f03c0, 0xd2800540, // mov x0, #42
                0xd65f03c0,
            ])
            .unwrap();
        let load = publication.entry_with_faults(
            1,
            vec![FaultSite {
                word: 2,
                ip: 0x1234,
                completed: 3,
            }],
            3,
        );
        let store = publication.entry_with_faults(
            4,
            vec![FaultSite {
                word: 5,
                ip: 0x5678,
                completed: 7,
            }],
            6,
        );
        let probe = publication.entry_with_faults(
            7,
            vec![FaultSite {
                word: 8,
                ip: 2,
                completed: u64::MAX,
            }],
            9,
        );
        let boundary = 0x4000_0000;
        image.protect_pages(boundary - 65536, boundary, 4);
        let mut cpu = Cpu {
            remaining: 123,
            steps: 456,
            ..Default::default()
        };
        cpu.gpr[0] = boundary - 3;
        for (code, ip, done, write) in [(&load, 0x1234, 3, false), (&store, 0x5678, 7, true)] {
            assert_eq!(code.run(&mut cpu, &mut image, &table), ip);
            assert_eq!(
                (cpu.trap, cpu.fault, cpu.completed),
                (1, boundary - 3, done)
            );
            assert_eq!((cpu.fault_address, cpu.fault_write), (boundary, write));
            assert_eq!((cpu.remaining, cpu.steps), (123, 456));
        }
        let prior = cpu.clone();
        assert_eq!(probe.run(&mut cpu, &mut image, &table), 42);
        assert_eq!(cpu, prior);
    }
}
