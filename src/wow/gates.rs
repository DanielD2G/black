//! What stands behind the addresses that only the program sees. The dispatcher
//! adds to this table under its lock. Translated code of any thread reads it
//! without one, so nothing here moves or goes away before the program ends.
use super::GATES;
use super::calls::Plan;
use crate::hash::Numbers;
use crate::pe::IMPORTS;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering::*};

pub(super) const STEP: u64 = 16;
/// Imports come first and keep their number.
pub(super) const NUMBERED: u64 = 65536;
/// The end of the gates and the returns from a callback.
pub(super) const TOKENS: u64 = 0xfffe_0000;

const CHUNK: usize = 4096;
const CHUNKS: usize = ((TOKENS - GATES) / STEP) as usize / CHUNK + 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Gate {
    /// Any value that needs more than 32 bits: a symbol, a method, a handle.
    Value(u64),
    /// Code of the program, called with the types of a signature.
    Callback { target: u32, signature: u32 },
}

#[derive(Default)]
struct Slot {
    value: AtomicU64,
    /// Zero while empty, one for a value, two more than the signature of a
    /// callback.
    kind: AtomicU64,
    plan: AtomicPtr<Plan>,
}

#[derive(Default)]
struct Owned {
    count: u64,
    values: Numbers<u64, u32>,
    chunks: Vec<Box<[Slot]>>,
    #[allow(clippy::vec_box)] // The slots point at them.
    plans: Vec<Box<Plan>>,
}

pub(crate) struct Gates {
    chunks: Box<[AtomicPtr<Slot>]>,
    owned: Mutex<Owned>,
    /// Where the 64-bit copies of locks are, see `objects`.
    twins: AtomicU64,
    /// Whether a function with assembly of its own was revoked. The tables of
    /// optimized code may still lead to it.
    stale: AtomicBool,
}

impl Default for Gates {
    fn default() -> Self {
        Self {
            chunks: (0..CHUNKS).map(|_| AtomicPtr::default()).collect(),
            owned: Mutex::default(),
            twins: AtomicU64::new(0),
            stale: AtomicBool::new(false),
        }
    }
}

/// The address of an import as the program stores it.
#[inline]
pub(super) fn import(address: u64) -> Option<u64> {
    let index = address.wrapping_sub(IMPORTS);
    (index < NUMBERED * STEP).then_some(GATES + index)
}

impl Gates {
    #[inline]
    fn slot(&self, address: u64) -> Option<&Slot> {
        let index = (address.checked_sub(GATES)? / STEP) as usize;
        let chunk = self.chunks.get(index / CHUNK)?.load(Acquire);
        // A published chunk stays where it is as long as the table does.
        (!chunk.is_null()).then(|| unsafe { &*chunk.add(index % CHUNK) })
    }

    fn make(&self, owned: &mut Owned, address: u64) -> &Slot {
        let index = ((address - GATES) / STEP) as usize;
        let chunk = &self.chunks[index / CHUNK];
        if chunk.load(Relaxed).is_null() {
            let mut slots: Box<[Slot]> = (0..CHUNK).map(|_| Slot::default()).collect();
            chunk.store(slots.as_mut_ptr(), Release);
            owned.chunks.push(slots);
        }
        self.slot(address).unwrap()
    }

    fn insert(&self, owned: &mut Owned, gate: Gate) -> u32 {
        let address = GATES + (NUMBERED + owned.count) * STEP;
        assert!(address < TOKENS, "too many addresses for a 32-bit program");
        owned.count += 1;
        let (value, kind) = match gate {
            Gate::Value(value) => (value, 1),
            Gate::Callback { target, signature } => (target.into(), u64::from(signature) + 2),
        };
        let slot = self.make(owned, address);
        slot.value.store(value, Relaxed);
        slot.kind.store(kind, Release);
        address as u32
    }

    pub(super) fn add(&self, gate: Gate) -> u32 {
        self.insert(&mut self.owned.lock().unwrap(), gate)
    }

    #[inline]
    pub(super) fn at(&self, address: u32) -> Option<Gate> {
        let slot = self.slot(address.into())?;
        let kind = slot.kind.load(Acquire);
        let value = slot.value.load(Relaxed);
        Some(match kind {
            0 => return None,
            1 => Gate::Value(value),
            _ => Gate::Callback {
                target: value as u32,
                signature: (kind - 2) as u32,
            },
        })
    }

    /// A pointer or a handle, as the program passes it.
    #[inline]
    pub(super) fn wide(&self, value: u32) -> u64 {
        if u64::from(value) < GATES {
            return value.into();
        }
        self.wide_gate(value)
    }

    #[cold]
    fn wide_gate(&self, value: u32) -> u64 {
        let offset = u64::from(value) - GATES;
        if value >= 0xffff_0000 {
            value as i32 as i64 as u64
        } else if offset < NUMBERED * STEP {
            IMPORTS + offset
        } else if let Some(Gate::Value(value)) = self.at(value) {
            value
        } else {
            value.into()
        }
    }

    #[inline]
    pub(super) fn narrow(&self, value: u64) -> u32 {
        if value < GATES {
            return value as u32;
        }
        self.narrow_gate(value)
    }

    #[cold]
    fn narrow_gate(&self, value: u64) -> u32 {
        if value >> 32 == 0 {
            return match self.at(value as u32) {
                Some(Gate::Callback { target, .. }) => target,
                _ => value as u32,
            };
        }
        if let Some(gate) = import(value) {
            return gate as u32;
        }
        if value >> 32 == 0xffff_ffff {
            return value as u32;
        }
        let mut owned = self.owned.lock().unwrap();
        if let Some(&known) = owned.values.get(&value) {
            return known;
        }
        let address = self.insert(&mut owned, Gate::Value(value));
        owned.values.insert(value, address);
        address
    }

    #[inline]
    pub(super) fn twins(&self) -> u64 {
        self.twins.load(Relaxed)
    }

    pub(super) fn set_twins(&self, base: u64) {
        self.twins.store(base, Relaxed);
    }

    /// How translated code calls what is behind a gate, if it can.
    #[inline]
    pub(super) fn plan(&self, address: u64) -> Option<&Plan> {
        let plan = self.slot(address)?.plan.load(Acquire);
        unsafe { plan.as_ref() }
    }

    pub(super) fn set_plan(&self, address: u32, plan: Plan) {
        let mut owned = self.owned.lock().unwrap();
        let mut plan = Box::new(plan);
        let slot = self.make(&mut owned, address.into());
        slot.plan.store(&raw mut *plan, Release);
        owned.plans.push(plan);
    }

    /// Another thread may still be running the plan, so it only leaves the
    /// table.
    pub(super) fn revoke(&self, address: u64) {
        if let Some(slot) = self.slot(address) {
            let plan = slot.plan.swap(std::ptr::null_mut(), AcqRel);
            if unsafe { plan.as_ref() }.is_some_and(Plan::short) {
                self.stale.store(true, Relaxed);
            }
        }
    }

    pub(super) fn stale(&self) -> bool {
        self.stale.load(Relaxed)
    }
}

#[test]
fn values_and_callbacks_keep_one_address() {
    let gates = Gates::default();
    let handle = 0x1234_5678_9abc;
    let a = gates.narrow(handle);
    assert!(u64::from(a) >= GATES + NUMBERED * STEP);
    assert_eq!(gates.narrow(handle), a);
    assert_eq!(gates.wide(a), handle);
    let b = gates.add(Gate::Callback {
        target: 0x40_1000,
        signature: 0,
    });
    assert_ne!(a, b);
    assert_eq!(gates.narrow(b.into()), 0x40_1000);
    assert_eq!(gates.wide(b), b.into());
    // Imports keep their number and small negative handles their sign.
    for (wide, narrow) in [
        (IMPORTS + 48, GATES as u32 + 48),
        (u64::MAX, u32::MAX),
        (u64::MAX - 1, u32::MAX - 1),
        (0x7fff_0000, 0x7fff_0000),
        (0, 0),
    ] {
        assert_eq!(gates.narrow(wide), narrow);
        assert_eq!(gates.wide(narrow), wide);
    }
    assert_eq!(gates.at(b + 16), None);
    assert!(gates.plan(b.into()).is_none());
}
