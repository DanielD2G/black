//! Atomic guest lock words shared by the dispatcher and native import handlers.
use super::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::*};

mod parking;
mod section;
pub(crate) use parking::interrupt;
pub(crate) use section::{enter_contended, set_spin};

const BUCKETS: usize = 1024;

pub(crate) struct Waiters {
    dispatcher: AtomicUsize,
    buckets: Box<[parking::Bucket]>,
}

impl Default for Waiters {
    fn default() -> Self {
        Self {
            dispatcher: AtomicUsize::new(0),
            buckets: (0..BUCKETS).map(|_| parking::Bucket::default()).collect(),
        }
    }
}

// Bit 0 fences the short native unlock against registration. The other bits
// count dispatcher reservations and parked waits. Collisions only cause a
// slow call. Never sleep holding bit 0 or acquire the dispatcher from it.
impl Waiters {
    fn at(&self, addr: u64) -> &AtomicU32 {
        &self.bucket(addr).state
    }

    fn bucket(&self, addr: u64) -> &parking::Bucket {
        &self.buckets[((addr >> 3 ^ addr >> 13) as usize) % BUCKETS]
    }

    /// Zero while no thread waits in the dispatcher.
    pub(crate) fn count(&self) -> &AtomicUsize {
        &self.dispatcher
    }

    #[inline]
    pub(crate) fn parked(&self, addr: u64) -> bool {
        // Native waiters do not participate. In the common case no
        // dispatcher wait exists and unlock need not touch the bucket.
        self.dispatcher.load(SeqCst) != 0 && self.at(addr).load(SeqCst) >= 2
    }

    pub(crate) fn unlock(&self, addr: u64, directed: bool) -> Option<Unlock<'_>> {
        let slot = self.at(addr);
        let mut state = 0;
        loop {
            match slot.compare_exchange_weak(state, state | 1, Acquire, Relaxed) {
                Ok(_) => return Some(Unlock(slot)),
                Err(n) if n & 1 != 0 => std::hint::spin_loop(),
                Err(n) if directed || n == 0 => state = n,
                Err(_) => return None,
            }
        }
    }

    pub(super) fn add(&self, addr: u64) {
        self.dispatcher.fetch_add(1, SeqCst);
        let slot = self.at(addr);
        if slot.fetch_add(2, SeqCst) & 1 != 0 {
            while slot.load(Acquire) & 1 != 0 {
                std::hint::spin_loop();
            }
        }
    }

    pub(super) fn remove(&self, addr: u64) {
        self.at(addr).fetch_sub(2, Release);
        self.dispatcher.fetch_sub(1, SeqCst);
    }

    // Reserve *before* testing ownership. Otherwise an unlock could complete
    // between a failed try and the dispatcher's decision to park.
    pub(super) fn reserve(self: &Arc<Self>, addr: u64) -> Reservation {
        self.add(addr);
        Reservation(self.clone(), addr)
    }
}

pub(crate) struct Unlock<'a>(&'a AtomicU32);
impl Drop for Unlock<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Release);
    }
}

pub(super) struct Reservation(Arc<Waiters>, u64);
impl Drop for Reservation {
    fn drop(&mut self) {
        self.0.remove(self.1);
    }
}

pub(crate) enum Outcome {
    Busy,
    Held,
    Released,
    Invalid,
}

// Windows x64 RTL_CRITICAL_SECTION: LockCount/RecursionCount at +8,
// OwningThread at +16. Only the owner changes depth. A contender can set
// the high bit of LockCount until the final swap disarms the wait word.
const WAITING: u64 = 1 << 31;
const FREE: u64 = u32::MAX as u64;

// One linearization word for claim, reservation and release. A contender
// must not see an idle count during the owner's publication window.
// Some callers provide an empty owner with uninitialized counts. Only
// an encoding that cannot describe a live recursion may be repaired;
// owner == 0 alone also occurs during publication and final release.
#[inline(always)]
pub(crate) fn claim(counts: &AtomicU64, owner: &AtomicU64, tid: u64) -> bool {
    match counts.compare_exchange(FREE, 1 << 32, Acquire, SeqCst) {
        Ok(_) => (),
        Err(old) => {
            let depth = old >> 32;
            if depth != 0 && (old & (WAITING - 1)) == ((depth - 1) & (WAITING - 1))
                || owner.load(Relaxed) != 0
                || counts
                    .compare_exchange(old, 1 << 32, Acquire, SeqCst)
                    .is_err()
            {
                return false;
            }
        }
    }
    owner.store(tid, Relaxed);
    true
}

#[inline]
pub(crate) fn section(counts: &AtomicU64, owner: &AtomicU64, tid: u64, release: bool) -> Outcome {
    if !release {
        if claim(counts, owner, tid) {
            return Outcome::Held;
        }
        if owner.load(Relaxed) != tid {
            return Outcome::Busy;
        }
    } else if owner.load(Relaxed) != tid {
        return Outcome::Invalid;
    }
    let depth = counts.load(Relaxed) >> 32;
    if release && depth == 1 {
        release_once(counts, owner);
        return Outcome::Released;
    }
    if depth == 0 || !release && depth == u32::MAX as u64 {
        return Outcome::Invalid;
    }
    // Recompute LockCount to avoid carry into the wait marker.
    let next = if release { depth - 1 } else { depth + 1 };
    let value = (next << 32) | ((next - 1) & (WAITING - 1));
    let _ = counts.try_update(Relaxed, Relaxed, |old| Some(value | (old & WAITING)));
    Outcome::Held
}

// The caller owns this section at depth one, with no guest code that
// could have changed ownership or recursion between enter and leave.
#[inline(always)]
pub(crate) fn release_once(counts: &AtomicU64, owner: &AtomicU64) {
    owner.store(0, Relaxed);
    // Pair with the dispatcher's reserve-before-try. In the SC order,
    // either its failed acquisition precedes this release (so we see
    // the reservation), or it observes the release or a newer owner.
    let old = counts.swap(FREE, SeqCst);
    if old & WAITING != 0 {
        section::wake(counts);
    }
}

// SRWLOCK is pointer-sized. Bit 0 is Locked, shared owners count from
// bit 4. The wait queue lives in Sync, so no host pointers enter the guest.
#[inline]
pub(crate) fn srw(word: &AtomicU64, shared: bool, release: bool) -> Outcome {
    const READER: u64 = 16;
    if !shared {
        return if release {
            match word.compare_exchange(1, 0, Release, Relaxed) {
                Ok(_) => Outcome::Released,
                Err(_) => Outcome::Invalid,
            }
        } else {
            match word.compare_exchange(0, 1, Acquire, Relaxed) {
                Ok(_) => Outcome::Held,
                Err(_) => Outcome::Busy,
            }
        };
    }
    let mut old = word.load(Relaxed);
    loop {
        let new = if old == 0 && !release {
            1 + READER
        } else if old <= 1 || old & 15 != 1 {
            return if release {
                Outcome::Invalid
            } else {
                Outcome::Busy
            };
        } else if release {
            if old == 1 + READER { 0 } else { old - READER }
        } else if let Some(n) = old.checked_add(READER) {
            n
        } else {
            return Outcome::Invalid;
        };
        match word.compare_exchange_weak(old, new, AcqRel, Relaxed) {
            Ok(_) if new == 0 => return Outcome::Released,
            Ok(_) => return Outcome::Held,
            Err(observed) => old = observed,
        }
    }
}

/// Whether somebody has the lock in this mode, so that it can be released.
pub(crate) fn srw_held(word: &AtomicU64, shared: bool) -> bool {
    let value = word.load(Relaxed);
    if shared {
        value > 1 && value & 15 == 1
    } else {
        value == 1
    }
}

// The producer may exchange this value from generated code without
// acquiring the VM lock. Never use a borrowed guest slice for that load.
pub(super) fn address_value(image: &Image, addr: u64, size: usize) -> Result<u64> {
    use std::sync::atomic::{AtomicU8, AtomicU16};
    let offset = image.offset(addr, size)?;
    let p = image.mem.atomic_ptr(offset, size, false)?;
    // The mapping stays live for this read. Unaligned x64 addresses cannot
    // be used with an ARM atomic of the same width.
    Ok(unsafe {
        match size {
            8 if p.cast::<u64>().is_aligned() => AtomicU64::from_ptr(p.cast()).load(Acquire),
            4 if p.cast::<u32>().is_aligned() => {
                u64::from(AtomicU32::from_ptr(p.cast()).load(Acquire))
            }
            2 if p.cast::<u16>().is_aligned() => {
                u64::from(AtomicU16::from_ptr(p.cast()).load(Acquire))
            }
            _ => (0..size).fold(0, |value, i| {
                value | (u64::from(AtomicU8::from_ptr(p.add(i)).load(Acquire)) << (8 * i))
            }),
        }
    })
}

pub(in crate::win) fn word(image: &mut Image, addr: u64) -> Result<&AtomicU64> {
    let at = image.writable(addr, 8)?;
    let ptr = image.mem.atomic_ptr(at, 8, true)?.cast::<u64>();
    if !ptr.is_aligned() {
        return Err("unaligned guest lock".into());
    }
    // The checked mapping stays live for the duration of this call.
    Ok(unsafe { AtomicU64::from_ptr(ptr) })
}

pub(super) fn section_words(image: &mut Image, addr: u64) -> Result<(&AtomicU64, &AtomicU64)> {
    // The two fields can lie in distinct writable guest mappings. Validate
    // both before publishing ownership, including the host alignment.
    let a = image.writable(addr.checked_add(8).ok_or("invalid section")?, 8)?;
    let b = image.writable(addr.checked_add(16).ok_or("invalid section")?, 8)?;
    if !(a | b).is_multiple_of(8) || a == b {
        return Err("invalid guest lock fields".into());
    }
    let counts = image.mem.atomic_ptr(a, 8, true)?;
    let owner = image.mem.atomic_ptr(b, 8, true)?;
    Ok(unsafe {
        (
            AtomicU64::from_ptr(counts.cast()),
            AtomicU64::from_ptr(owner.cast()),
        )
    })
}

pub(in crate::win) fn load_once(image: &mut Image, addr: u64) -> Result<u64> {
    let at = image.offset(addr, 8)?;
    let ptr = image.mem.atomic_ptr(at, 8, false)?.cast::<u64>();
    if !ptr.is_aligned() {
        return image.read64(addr);
    }
    Ok(unsafe { AtomicU64::from_ptr(ptr) }.load(Acquire))
}

pub(super) fn store_once(image: &mut Image, addr: u64, value: u64) -> Result<()> {
    let at = image.writable(addr, 8)?;
    if !at.is_multiple_of(8) {
        return image.put64(addr, value);
    }
    word(image, addr)?.store(value, Release);
    Ok(())
}
