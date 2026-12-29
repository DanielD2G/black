use super::*;
use std::sync::atomic::{AtomicU8, AtomicU16, AtomicU32, AtomicU64, Ordering::SeqCst};

#[derive(Clone, Copy)]
pub(crate) enum Op {
    Increment,
    Decrement,
    Exchange,
    CompareExchange,
    ExchangeAdd,
    Add,
    And,
    Or,
    Xor,
}

pub(crate) fn parse(name: &str) -> Option<(Op, usize)> {
    let suffix = name.strip_prefix("Interlocked")?;
    let (op, size) = if matches!(suffix, "ExchangePointer" | "CompareExchangePointer") {
        (suffix.strip_suffix("Pointer")?, 8)
    } else if let Some(op) = suffix.strip_suffix("64") {
        (op, 8)
    } else if let Some(op) = suffix.strip_suffix("16") {
        (op, 2)
    } else if let Some(op) = suffix.strip_suffix('8') {
        (op, 1)
    } else {
        (suffix, 4)
    };
    Some((
        match op {
            "Increment" => Op::Increment,
            "Decrement" => Op::Decrement,
            "Exchange" => Op::Exchange,
            "CompareExchange" => Op::CompareExchange,
            "ExchangeAdd" => Op::ExchangeAdd,
            "Add" => Op::Add,
            "And" => Op::And,
            "Or" => Op::Or,
            "Xor" => Op::Xor,
            _ => return None,
        },
        size,
    ))
}

/// The names that `parse` knows.
pub(crate) fn names() -> impl Iterator<Item = String> {
    const OPS: [&str; 9] = [
        "Increment",
        "Decrement",
        "Exchange",
        "CompareExchange",
        "ExchangeAdd",
        "Add",
        "And",
        "Or",
        "Xor",
    ];
    let sizes = ["", "8", "16", "64", "Pointer"];
    OPS.iter()
        .flat_map(move |op| sizes.map(|size| format!("Interlocked{op}{size}")))
        .filter(|name| parse(name).is_some())
}

/// The caller validates a writable, naturally aligned region of `size` bytes.
#[inline]
pub(crate) unsafe fn apply(op: Op, size: usize, ptr: *mut u8, arg: u64, cmp: u64) -> u64 {
    macro_rules! operate {
        ($atomic:ty, $int:ty) => {{
            let word = unsafe { <$atomic>::from_ptr(ptr.cast()) };
            let x = arg as $int;
            match op {
                Op::Increment => word.fetch_add(1, SeqCst).wrapping_add(1),
                Op::Decrement => word.fetch_sub(1, SeqCst).wrapping_sub(1),
                Op::Exchange => word.swap(x, SeqCst),
                Op::CompareExchange => word
                    .compare_exchange(cmp as $int, x, SeqCst, SeqCst)
                    .unwrap_or_else(|v| v),
                Op::ExchangeAdd => word.fetch_add(x, SeqCst),
                Op::Add => word.fetch_add(x, SeqCst).wrapping_add(x),
                Op::And => word.fetch_and(x, SeqCst),
                Op::Or => word.fetch_or(x, SeqCst),
                Op::Xor => word.fetch_xor(x, SeqCst),
            }
        }};
    }
    match size {
        1 => operate!(AtomicU8, u8) as u64,
        2 => operate!(AtomicU16, u16) as u64,
        4 => operate!(AtomicU32, u32) as u64,
        8 => operate!(AtomicU64, u64),
        _ => unreachable!(),
    }
}

pub(in crate::win) fn call(name: &str, image: &mut Image, cpu: &Cpu) -> Result<u64> {
    if let Some(pair) = Pair::parse(name) {
        let value = unsafe {
            pair.apply(cpu, |addr, bytes, write| {
                let at = if write {
                    image.writable(addr, bytes)
                } else {
                    image.offset(addr, bytes)
                }
                .ok()?;
                image.mem.atomic_ptr(at, bytes, write).ok()
            })
        };
        return value.ok_or_else(|| format!("invalid {name} operand"));
    }
    let (op, size) = parse(name).ok_or_else(|| format!("unsupported import {name}"))?;
    let at = image.writable(cpu.gpr[1], size)?;
    if !at.is_multiple_of(size) {
        return Err("unaligned Interlocked destination".into());
    }
    let ptr = image.mem.atomic_ptr(at, size, true)?;
    Ok(unsafe { apply(op, size, ptr, cpu.gpr[2], cpu.gpr[8]) })
}

// AArch64 baseline has exclusive pairs, including on machines without LSE.
// Validate even a mismatching read with ST(L)XP: LDAXP alone can tear.
#[inline]
unsafe fn compare_pair(ptr: *mut u8, expected: [u64; 2], new: [u64; 2]) -> [u64; 2] {
    let (lo, hi): (u64, u64);
    unsafe {
        std::arch::asm!(
            "2: ldaxp {lo}, {hi}, [{ptr}]",
            "cmp {lo}, {elo}",
            "ccmp {hi}, {ehi}, #0, eq",
            "b.ne 3f",
            "stlxp {status:w}, {nlo}, {nhi}, [{ptr}]",
            "cbnz {status:w}, 2b",
            "b 4f",
            "3: stlxp {status:w}, {lo}, {hi}, [{ptr}]",
            "cbnz {status:w}, 2b",
            "4:",
            ptr = in(reg) ptr,
            elo = in(reg) expected[0], ehi = in(reg) expected[1],
            nlo = in(reg) new[0], nhi = in(reg) new[1],
            lo = out(reg) lo, hi = out(reg) hi, status = out(reg) _,
            options(nostack),
        );
    }
    [lo, hi]
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Pair {
    Push,
    Pop,
    Flush,
    Compare,
}

impl Pair {
    pub(crate) fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "InterlockedPushEntrySList" => Self::Push,
            "InterlockedPopEntrySList" => Self::Pop,
            "InterlockedFlushSList" => Self::Flush,
            "InterlockedCompareExchange128" => Self::Compare,
            _ => return None,
        })
    }

    /// Access must return stable mapped guest memory for the whole call.
    #[inline]
    pub(crate) unsafe fn apply(
        self,
        cpu: &Cpu,
        mut access: impl FnMut(u64, usize, bool) -> Option<*mut u8>,
    ) -> Option<u64> {
        let [a, b] = [cpu.gpr[1], cpu.gpr[2]];
        let ptr = access(a, 16, true)?;
        if (a | ptr as u64) & 15 != 0 {
            return None;
        }
        if self == Self::Compare {
            let out = access(cpu.gpr[9], 16, true)?.cast::<[u64; 2]>();
            let expected = unsafe { out.read_unaligned() };
            let old = unsafe { compare_pair(ptr, expected, [cpu.gpr[8], b]) };
            if old != expected {
                unsafe { out.write_unaligned(old) };
            }
            return Some(u64::from(old == expected));
        }
        let entry = if self == Self::Push {
            if b & 15 != 0 || b == a {
                return None;
            }
            let link = access(b, 8, true)?.cast::<u64>();
            if !link.is_aligned() {
                return None;
            }
            Some(unsafe { AtomicU64::from_ptr(link) })
        } else {
            None
        };
        // Depth is the low 16 bits, the sequence number protects the head
        // against ABA when entries are immediately reused.
        let mut old = unsafe { compare_pair(ptr, [0; 2], [0; 2]) };
        loop {
            let [header, tail] = old;
            let head = tail & !15;
            let depth = header as u16;
            let (next, n) = if let Some(link) = entry {
                link.store(head, std::sync::atomic::Ordering::Relaxed);
                (b, depth.wrapping_add(1))
            } else if head == 0 {
                return Some(0);
            } else if self == Self::Pop {
                let link = access(head, 8, false)?.cast::<u64>();
                if !link.is_aligned() {
                    return None;
                }
                let next =
                    unsafe { AtomicU64::from_ptr(link) }.load(std::sync::atomic::Ordering::Relaxed);
                (next, depth.wrapping_sub(1))
            } else {
                (0, 0)
            };
            let new = [
                (header & !65535).wrapping_add(65536) | n as u64,
                next | (tail & 15),
            ];
            let observed = unsafe { compare_pair(ptr, old, new) };
            if observed == old {
                return Some(head);
            }
            old = observed;
        }
    }
}
