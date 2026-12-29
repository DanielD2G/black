//! The small blocks of the Rust code, kept by the thread that frees them.
//!
//! Android's allocator shares two caches among all the threads of a process, eight if it is asked to, and takes a
//! lock for every block. Black has about forty threads, and those that record and replay the lists of Direct3D 12
//! ask for blocks all the time. With six threads at once a block costs 1.4 microseconds there on a Snapdragon 8
//! Elite Gen 5, and 100 to 200 nanoseconds with eight caches.
//!
//! Here each thread keeps what it frees in lists by size and serves its next requests from them, without a lock.
//! A full list goes as a whole to a store that all the threads share, and comes back as a whole to a thread that
//! allocates what others free, so those two take a lock once per list. These are the magazines of Bonwick and
//! Adams (2001).
//!
//! Every block belongs to the system's allocator. What is big, what asks for more alignment, what a signal handler
//! wants in the middle of another request and what a thread does while it ends go straight to it.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::ptr::{self, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering, compiler_fence};
use std::sync::{Mutex, PoisonError};

struct Blocks;

#[global_allocator]
static BLOCKS: Blocks = Blocks;

/// Steps of 16 bytes up to 256, then four per doubling up to 16 KiB.
const CLASSES: usize = 40;
const LARGEST: usize = 16 << 10;
/// What the allocators promise without being asked, on every 64-bit system that Black runs on.
const ALIGN: usize = 16;

const SIZE: [usize; CLASSES] = {
    let mut sizes = [0; CLASSES];
    let mut i = 0;
    while i < CLASSES {
        sizes[i] = if i < 16 {
            (i + 1) * 16
        } else {
            (5 + i % 4) << (i / 4 + 2)
        };
        i += 1;
    }
    sizes
};

/// How many blocks a list holds: 8 KiB of them, between 2 and 64.
const ROOM: [u32; CLASSES] = {
    let mut room = [0; CLASSES];
    let mut i = 0;
    while i < CLASSES {
        let n = 8192 / SIZE[i];
        room[i] = if n < 2 {
            2
        } else if n > 64 {
            64
        } else {
            n as u32
        };
        i += 1;
    }
    room
};

/// Bytes of each size that wait in the shared store. What does not fit goes back to the system. One thread makes the
/// states of all the draws of a frame and another one frees them at once: this is room for 1365 of 768 bytes.
const STORED: usize = 1 << 20;

#[inline]
fn class(l: Layout) -> Option<usize> {
    let last = l.size().wrapping_sub(1);
    if last >= LARGEST || l.align() > ALIGN {
        None
    } else if last < 256 {
        Some(last / 16)
    } else {
        let top = last.ilog2() as usize;
        Some(16 + (top - 8) * 4 + (last >> (top - 2)) % 4)
    }
}

/// A free block. The smallest one has room for both pointers.
struct Block {
    next: *mut Block,
    /// Of the first block of a list in the store: the first block of the list under it.
    below: *mut Block,
}

#[derive(Clone, Copy)]
struct List {
    top: *mut Block,
    count: u32,
}

const EMPTY: List = List {
    top: null_mut(),
    count: 0,
};

/// The free blocks of one size in one thread. `whole` is empty or has as many as fit, so a thread that goes back
/// and forth around the end of a list does not visit the store each time.
struct Shelf {
    open: List,
    whole: List,
}

impl Shelf {
    /// Null if the store has nothing either.
    #[inline]
    unsafe fn take(&mut self, class: usize, store: &Store) -> *mut Block {
        if self.open.top.is_null() {
            if self.whole.top.is_null() {
                self.whole = store.take(class);
            }
            std::mem::swap(&mut self.open, &mut self.whole);
        }
        let block = self.open.top;
        if !block.is_null() {
            // SAFETY: a free block holds the next one.
            self.open.top = unsafe { (*block).next };
            self.open.count -= 1;
        }
        block
    }

    /// Returns the list that the store has no room for, or null.
    #[inline]
    unsafe fn give(&mut self, class: usize, block: *mut Block, store: &Store) -> *mut Block {
        let mut extra = null_mut();
        if self.open.count == ROOM[class] {
            if !self.whole.top.is_null() && !store.give(class, self.whole) {
                extra = self.whole.top;
            }
            self.whole = std::mem::replace(&mut self.open, EMPTY);
        }
        // SAFETY: the caller gives up a block of this class.
        unsafe { (*block).next = self.open.top };
        self.open.top = block;
        self.open.count += 1;
        extra
    }
}

/// `busy` comes first: CLOSED stands for a whole cache and has nothing else.
#[repr(C)]
struct Cache {
    /// The thread is changing its lists. A signal handler that finds it so uses the system's allocator.
    busy: AtomicBool,
    shelves: UnsafeCell<[Shelf; CLASSES]>,
}

#[repr(align(128))]
struct Store(Mutex<List>);
// SAFETY: the blocks of a list in the store belong to nobody else.
unsafe impl Sync for Store {}

/// Here `count` is the number of lists, all of them whole.
static STORE: [Store; CLASSES] = [const { Store(Mutex::new(EMPTY)) }; CLASSES];

impl Store {
    fn take(&self, class: usize) -> List {
        let mut stock = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let top = stock.top;
        if top.is_null() {
            return EMPTY;
        }
        // SAFETY: the first block of a list in the store is free and holds the next list.
        stock.top = unsafe { (*top).below };
        stock.count -= 1;
        List {
            top,
            count: ROOM[class],
        }
    }

    /// Keeps a whole list, or says that there is no room for it.
    fn give(&self, class: usize, list: List) -> bool {
        let mut stock = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if stock.count as usize * ROOM[class] as usize * SIZE[class] >= STORED {
            return false;
        }
        // SAFETY: the blocks of a list are free.
        unsafe { (*list.top).below = stock.top };
        stock.top = list.top;
        stock.count += 1;
        true
    }
}

/// Of a thread that is ending or has no lists: always busy.
static CLOSED: AtomicBool = AtomicBool::new(true);

/// In tests and debug builds a mark follows every block of a class. Asking the system for the size of a block would
/// not do: macOS rounds what C asks for up to the same sizes, and Android does not.
const MARKED: bool = cfg!(any(test, debug_assertions));
const MARK: usize = 0x424c_4f43_4b5f_0000;

/// The key of each thread's cache plus one, or 0 before the first request.
static KEY: AtomicU32 = AtomicU32::new(0);
const OFF: u32 = u32::MAX;

/// Lets `f` change the lists of one size of the calling thread, or returns None if the system has to serve this
/// request.
#[inline]
fn with<R>(class: usize, f: impl FnOnce(&mut Shelf) -> R) -> Option<R> {
    let key = KEY.load(Ordering::Acquire);
    // SAFETY: the value of the key is null, CLOSED or a cache of this thread alone, and only who marks it as busy
    // touches its lists.
    unsafe {
        let mut cache = null_mut();
        if key != 0 && key != OFF {
            cache = libc::pthread_getspecific((key - 1) as libc::pthread_key_t).cast::<Cache>();
        }
        if cache.is_null() {
            cache = open(key);
        }
        let busy = &*cache.cast::<AtomicBool>();
        if busy.load(Ordering::Relaxed) {
            return None;
        }
        // A signal handler runs in this thread, so it is enough that the compiler keeps the order.
        busy.store(true, Ordering::Relaxed);
        compiler_fence(Ordering::SeqCst);
        let done = f(&mut (*(*cache).shelves.get())[class]);
        compiler_fence(Ordering::SeqCst);
        busy.store(false, Ordering::Relaxed);
        Some(done)
    }
}

/// The first request of a thread, or of the program: its new cache, or CLOSED if it goes without.
#[cold]
fn open(mut key: u32) -> *mut Cache {
    let closed = (&raw const CLOSED).cast_mut().cast::<Cache>();
    // SAFETY: plain calls of the C library. Nothing here asks Rust for memory.
    unsafe {
        if key == 0 {
            #[cfg(target_os = "android")]
            share_more();
            let off = libc::getenv(c"BLACK_KEEP_BLOCKS".as_ptr());
            let off = !off.is_null() && *off == b'0' as libc::c_char;
            let mut new: libc::pthread_key_t = 0;
            let mine = if off || libc::pthread_key_create(&mut new, Some(close)) != 0 {
                OFF
            } else {
                new as u32 + 1
            };
            match KEY.compare_exchange(0, mine, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => key = mine,
                Err(first) => {
                    if mine != OFF {
                        libc::pthread_key_delete(new);
                    }
                    key = first;
                }
            }
        }
        if key == OFF {
            return closed;
        }
        // Zeros are empty lists.
        let cache = System.alloc_zeroed(Layout::new::<Cache>()).cast::<Cache>();
        if cache.is_null() {
            return closed;
        }
        if libc::pthread_setspecific((key - 1) as libc::pthread_key_t, cache.cast()) != 0 {
            System.dealloc(cache.cast(), Layout::new::<Cache>());
            return closed;
        }
        cache
    }
}

/// The driver and the C code ask Android for their blocks: let its threads share eight caches instead of two.
#[cfg(target_os = "android")]
unsafe fn share_more() {
    unsafe extern "C" {
        fn mallopt(param: i32, value: i32) -> i32;
        fn atoi(text: *const libc::c_char) -> i32;
    }
    /// `M_TSDS_COUNT_MAX` of `malloc.h`. The number can only grow, up to eight.
    const TSDS_COUNT_MAX: i32 = -202;
    unsafe {
        let wanted = libc::getenv(c"BLACK_MALLOC_CACHES".as_ptr());
        let wanted = if wanted.is_null() { 8 } else { atoi(wanted) };
        if wanted > 0 {
            mallopt(TSDS_COUNT_MAX, wanted);
        }
    }
}

/// The thread ends: the store gets its whole lists, and the system the rest and what the thread still frees.
unsafe extern "C" fn close(cache: *mut c_void) {
    let closed = (&raw const CLOSED).cast_mut().cast::<c_void>();
    let key = (KEY.load(Ordering::Relaxed) - 1) as libc::pthread_key_t;
    // SAFETY: the value of the key of this thread, which nobody uses any more, or CLOSED from an earlier round.
    unsafe {
        libc::pthread_setspecific(key, closed);
        if cache == closed {
            return;
        }
        let cache = cache.cast::<Cache>();
        for (class, shelf) in (*(*cache).shelves.get()).iter().enumerate() {
            release(shelf.open.top);
            if !shelf.whole.top.is_null() && !STORE[class].give(class, shelf.whole) {
                release(shelf.whole.top);
            }
        }
        System.dealloc(cache.cast(), Layout::new::<Cache>());
    }
}

/// Returns the blocks of a list to the system.
unsafe fn release(mut block: *mut Block) {
    while !block.is_null() {
        // SAFETY: a free block that came from the system holds the next one.
        unsafe {
            let next = (*block).next;
            System.dealloc(block.cast(), Layout::from_size_align_unchecked(16, ALIGN));
            block = next;
        }
    }
}

/// A block of a class from the system. It always has the size of the class, since any of its sizes may use it next.
#[cold]
unsafe fn fresh(class: usize) -> *mut u8 {
    let size = SIZE[class] + if MARKED { ALIGN } else { 0 };
    // SAFETY: the size is not zero and the alignment is a power of two.
    unsafe {
        let p = System.alloc(Layout::from_size_align_unchecked(size, ALIGN));
        if MARKED && !p.is_null() {
            *p.add(SIZE[class]).cast() = MARK + class;
        }
        p
    }
}

struct Untracked;

// SAFETY: blocks come from the system's allocator with at least the size and the alignment asked for, and a block is
// in one list, or in use, at a time.
unsafe impl GlobalAlloc for Untracked {
    #[inline]
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        #[cfg(test)]
        REQUESTS.with(|count| count.set(count.get().wrapping_add(1)));
        unsafe {
            let Some(class) = class(l) else {
                return System.alloc(l);
            };
            match with(class, |shelf| shelf.take(class, &STORE[class])) {
                Some(block) if !block.is_null() => block.cast(),
                _ => fresh(class),
            }
        }
    }

    #[inline]
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe {
            let Some(class) = class(l) else {
                return System.dealloc(p, l);
            };
            // Its next user may ask for all the bytes of the class. A block that C allocated may not have them.
            if MARKED {
                let seen = *p.add(SIZE[class]).cast::<usize>();
                assert_eq!(seen, MARK + class, "{p:p} is not a block of {l:?}");
            }
            match with(class, |shelf| shelf.give(class, p.cast(), &STORE[class])) {
                Some(extra) => release(extra),
                None => System.dealloc(p, l),
            }
        }
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        unsafe {
            if class(l).is_none() {
                return System.alloc_zeroed(l);
            }
            let p = self.alloc(l);
            if !p.is_null() {
                ptr::write_bytes(p, 0, l.size());
            }
            p
        }
    }

    #[inline]
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        unsafe {
            let new = Layout::from_size_align_unchecked(size, l.align());
            match (class(l), class(new)) {
                (None, None) => System.realloc(p, l, size),
                (Some(a), Some(b)) if a == b => p,
                _ => {
                    let q = self.alloc(new);
                    if !q.is_null() {
                        ptr::copy_nonoverlapping(p, q, l.size().min(size));
                        self.dealloc(p, l);
                    }
                    q
                }
            }
        }
    }
}

unsafe extern "C" {
    static black_sampling: u8;
    fn black_sample(ptr: *mut u8, size: usize, rust: i32);
    fn black_forget(ptr: *mut u8);
    fn black_detach(ptr: *mut u8) -> *mut c_void;
    fn black_resized(old: *mut c_void, ptr: *mut u8, size: usize, rust: i32);
    fn black_malloc_report(force: i32);
}

pub(crate) fn report() {
    unsafe { black_malloc_report(1) }
}

// SAFETY: sampling observes addresses only while the allocator owns them.
// The flag is set by a constructor before main and never changes afterwards.
unsafe impl GlobalAlloc for Blocks {
    #[inline]
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        unsafe {
            let p = Untracked.alloc(l);
            if black_sampling != 0 {
                black_sample(p, l.size(), 1);
            }
            p
        }
    }

    #[inline]
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        unsafe {
            let p = Untracked.alloc_zeroed(l);
            if black_sampling != 0 {
                black_sample(p, l.size(), 1);
            }
            p
        }
    }

    #[inline]
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe {
            if black_sampling != 0 {
                black_forget(p);
            }
            Untracked.dealloc(p, l);
        }
    }

    #[inline]
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        unsafe {
            if black_sampling == 0 {
                return Untracked.realloc(p, l, size);
            }
            let old = black_detach(p);
            let q = Untracked.realloc(p, l, size);
            black_resized(old, q, size, 1);
            q
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::mpsc::sync_channel;

    const SHELF: Shelf = Shelf {
        open: EMPTY,
        whole: EMPTY,
    };

    fn layout(size: usize) -> Layout {
        Layout::from_size_align(size, 8).unwrap()
    }

    #[test]
    fn live_samples_follow_reallocation_and_free() {
        let Some(_) = std::env::var_os("TEST_LIVE_SAMPLES") else {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "native::blocks::tests::live_samples_follow_reallocation_and_free",
                    "--nocapture",
                ])
                .envs([("TEST_LIVE_SAMPLES", "1"), ("BLACK_MEMORY_STATS", "1")])
                .output()
                .unwrap();
            let log = String::from_utf8_lossy(&output.stderr);
            let reports: Vec<_> = log
                .lines()
                .filter(|l| l.contains("compat malloc_live "))
                .collect();
            assert!(output.status.success() && reports.len() == 3, "{log}");
            let bytes = |i: usize| {
                reports[i]
                    .split("rust=")
                    .nth(1)
                    .unwrap()
                    .split_whitespace()
                    .next()
                    .unwrap()
                    .parse::<usize>()
                    .unwrap()
            };
            assert_eq!(bytes(1), bytes(0) + (3 << 20));
            assert_eq!(bytes(2), bytes(0) - (2 << 20));
            assert!(log.contains("compat malloc_stack rust "), "{log}");
            return;
        };
        unsafe {
            let p = BLOCKS.alloc_zeroed(layout(2 << 20));
            report();
            let p = BLOCKS.realloc(p, layout(2 << 20), 5 << 20);
            report();
            BLOCKS.dealloc(p, layout(5 << 20));
            report();
        }
    }

    #[test]
    fn every_size_goes_to_the_smallest_list_that_holds_it() {
        assert_eq!((SIZE[0], SIZE[CLASSES - 1]), (16, LARGEST));
        assert!(SIZE.windows(2).all(|w| w[0] < w[1]));
        for size in 1..=LARGEST {
            let c = class(layout(size)).unwrap();
            assert!(SIZE[c] >= size && (c == 0 || SIZE[c - 1] < size), "{size}");
            assert_eq!(SIZE[c] % ALIGN, 0);
        }
        assert_eq!(class(layout(LARGEST + 1)), None);
        assert_eq!(class(Layout::from_size_align(64, 32).unwrap()), None);
    }

    /// Threads that allocate, grow and shrink blocks, pass them to others and end, and every block keeps its
    /// contents to itself.
    #[test]
    fn blocks_keep_their_contents_between_threads() {
        struct Piece(*mut u8, Layout, u8);
        unsafe impl Send for Piece {}
        impl Piece {
            fn new(size: usize, align: usize, mark: u8, zeroed: bool) -> Self {
                let l = Layout::from_size_align(size, align).unwrap();
                unsafe {
                    let p = if zeroed {
                        BLOCKS.alloc_zeroed(l)
                    } else {
                        BLOCKS.alloc(l)
                    };
                    assert!(!p.is_null() && p.addr().is_multiple_of(align));
                    if zeroed {
                        assert!(std::slice::from_raw_parts(p, size).iter().all(|&b| b == 0));
                    }
                    ptr::write_bytes(p, mark, size);
                    Piece(p, l, mark)
                }
            }
            fn check(&self, size: usize) {
                let seen = unsafe { std::slice::from_raw_parts(self.0, size) };
                assert!(seen.iter().all(|&b| b == self.2), "{:?}", self.1);
            }
            fn resize(&mut self, size: usize) {
                unsafe {
                    self.0 = BLOCKS.realloc(self.0, self.1, size);
                    let kept = self.1.size().min(size);
                    self.1 = Layout::from_size_align(size, self.1.align()).unwrap();
                    self.check(kept);
                    ptr::write_bytes(self.0, self.2, size);
                }
            }
        }
        impl Drop for Piece {
            fn drop(&mut self) {
                self.check(self.1.size());
                unsafe { BLOCKS.dealloc(self.0, self.1) }
            }
        }
        for round in 0..3 {
            std::thread::scope(|s| {
                for t in 0..3u32 {
                    let (to, from) = sync_channel::<Piece>(300);
                    s.spawn(move || {
                        let mut seed = 77 * t + round + 1;
                        let mut kept = Vec::new();
                        for i in 0..6000u32 {
                            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                            let r = (seed >> 8) as usize;
                            let size = match r % 16 {
                                0 => 1 + r / 16 % 40_000,
                                1..4 => 1 + r / 16 % 3000,
                                _ => 1 + r / 16 % 200,
                            };
                            let align = 1 << (r / 7 % 7);
                            let mut p =
                                Piece::new(size, align, (i ^ (t * 83)) as u8, r.is_multiple_of(5));
                            if r.is_multiple_of(3) {
                                p.resize(1 + r / 32 % 5000);
                            }
                            if r.is_multiple_of(2) {
                                to.send(p).unwrap();
                            } else {
                                kept.push(p);
                                if kept.len() > 200 {
                                    drop(kept.swap_remove(r / 8 % kept.len()));
                                }
                            }
                        }
                    });
                    s.spawn(move || {
                        let mut held = Vec::new();
                        for p in from {
                            held.push(p);
                            if held.len() == 90 {
                                held.clear();
                            }
                        }
                    });
                }
            });
        }
    }

    #[test]
    fn a_thread_serves_itself_and_a_handler_goes_to_the_system() {
        std::thread::spawn(|| unsafe {
            let l = layout(200);
            let p = BLOCKS.alloc(l);
            BLOCKS.dealloc(p, l);
            assert_eq!(
                BLOCKS.alloc(layout(195)),
                p,
                "the block that it has just freed"
            );
            // What a signal handler finds when it interrupts a request.
            with(class(l).unwrap(), |shelf| {
                let kept = shelf.open.count;
                let q = BLOCKS.alloc(l);
                assert!(!q.is_null() && q != p);
                BLOCKS.dealloc(q, l);
                BLOCKS.dealloc(p, l);
                assert_eq!(shelf.open.count, kept);
            })
            .unwrap();
            // A thread that ends keeps nothing, and the requests of its other destructors still work.
            close(libc::pthread_getspecific(
                (KEY.load(Ordering::Relaxed) - 1) as _,
            ));
            assert!(with(0, |_| ()).is_none());
            let p = BLOCKS.alloc(l);
            ptr::write_bytes(p, 1, 200);
            BLOCKS.dealloc(p, l);
        })
        .join()
        .unwrap();
    }

    /// What the store has no room for and what a thread has when it ends go back to the system. With the lists off and
    /// on, each in a process where nobody else allocates.
    #[cfg(target_os = "macos")]
    #[test]
    fn threads_leave_nothing_behind() {
        const CHILD: &str = "BLACK_TEST_KEPT_BLOCKS";
        let Some(keep) = std::env::var_os(CHILD) else {
            for keep in ["0", "1"] {
                let output = std::process::Command::new(std::env::current_exe().unwrap())
                    .arg("--exact")
                    .arg("native::blocks::tests::threads_leave_nothing_behind")
                    .envs([(CHILD, keep), ("BLACK_KEEP_BLOCKS", keep)])
                    .output()
                    .unwrap();
                let said = String::from_utf8_lossy(&output.stdout);
                assert!(said.contains("1 passed"), "{output:?}");
            }
            return;
        };
        assert_eq!(with(0, |_| ()).is_some(), keep == "1");
        let in_use_after = |threads| {
            for _ in 0..threads {
                std::thread::spawn(|| {
                    let mut all: Vec<_> =
                        (0..400).map(|_| Vec::<u8>::with_capacity(4000)).collect();
                    all[0].reserve_exact(9000);
                })
                .join()
                .unwrap();
            }
            unsafe {
                let mut seen: libc::malloc_statistics_t = std::mem::zeroed();
                libc::malloc_zone_statistics(null_mut(), &mut seen);
                seen.size_in_use
            }
        };
        let (few, many) = (in_use_after(20), in_use_after(200));
        assert!(many < few + (128 << 10), "{few} -> {many}");
    }

    #[test]
    #[should_panic(expected = "is not a block of")]
    fn a_block_that_c_allocated_is_noticed() {
        unsafe { BLOCKS.dealloc(libc::calloc(1, 640).cast(), layout(300)) }
    }

    /// One thread frees and another one asks: what the first does not keep goes through the store as whole lists, up
    /// to its limit, and each block comes out once.
    #[test]
    fn whole_lists_go_through_the_store_up_to_its_limit() {
        for class in [0, 9, 22, CLASSES - 1] {
            let list = ROOM[class] as usize;
            let stored = STORED.div_ceil(list * SIZE[class]);
            let store = Store(Mutex::new(EMPTY));
            let (mut frees, mut asks) = (SHELF, SHELF);
            for _ in 0..2 {
                let mut blocks = HashSet::new();
                let mut free = || unsafe {
                    let block = fresh(class).cast();
                    blocks.insert(block);
                    frees.give(class, block, &store)
                };
                for _ in 0..(stored + 2) * list {
                    assert!(free().is_null());
                }
                let refused = free();
                assert!(!refused.is_null());
                asks.open = List {
                    top: refused,
                    count: ROOM[class],
                };
                for (shelf, count) in [(&mut asks, (stored + 1) * list), (&mut frees, list + 1)] {
                    for _ in 0..count {
                        let block = unsafe { shelf.take(class, &store) };
                        assert!(blocks.remove(&block));
                        unsafe { System.dealloc(block.cast(), layout(SIZE[class])) };
                    }
                    assert!(unsafe { shelf.take(class, &store) }.is_null());
                }
                assert!(blocks.is_empty());
            }
        }
    }

    /// The states of the draws of a frame.
    #[test]
    fn what_one_thread_frees_at_once_serves_the_next_frame() {
        let class = class(layout(768)).unwrap();
        let store = Store(Mutex::new(EMPTY));
        let (mut makes, mut frees) = (SHELF, SHELF);
        let mut new = 0;
        for _ in 0..3 {
            let mut frame = [null_mut(); 1300];
            unsafe {
                for block in &mut frame {
                    *block = makes.take(class, &store);
                    if block.is_null() {
                        *block = fresh(class).cast();
                        new += 1;
                    }
                }
                for block in frame {
                    release(frees.give(class, block, &store));
                }
            }
        }
        // Two lists stay with the thread that frees.
        assert!(new <= 1300 + 2 * ROOM[class], "{new}");
    }
}

#[cfg(test)]
thread_local! {
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static REQUESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn allocations() -> usize {
    REQUESTS.with(std::cell::Cell::get)
}
