use super::{Cpu, Handler};

pub(super) fn resolve(op: &str) -> Option<Handler> {
    Some(match op {
        "memmove" | "memcpy" => copy::<false>,
        "memset" => copy::<true>,
        "memcmp" => compare::<false, true>,
        "strcmp" => compare::<true, false>,
        "strncmp" => compare::<true, true>,
        "_stricmp" => fold::<false>,
        "_strnicmp" => fold::<true>,
        "memchr" => memchr,
        "strcpy" => join::<false, false>,
        "strcat" => join::<true, false>,
        "strncat" => join::<true, true>,
        "strncpy" => pad::<false>,
        "wcsncpy" => pad::<true>,
        "strcpy_s" => bounded::<false, false, false>,
        "strncpy_s" => bounded::<false, false, true>,
        "strcat_s" => bounded::<false, true, false>,
        "strncat_s" => bounded::<false, true, true>,
        "wcscpy_s" => bounded::<true, false, false>,
        "wcsncpy_s" => bounded::<true, false, true>,
        "wcscat_s" => bounded::<true, true, false>,
        "wcsncat_s" => bounded::<true, true, true>,
        "strlen" => scan::<false, false>,
        "strchr" => scan::<false, true>,
        "strrchr" => last,
        "strpbrk" if *super::parse::FAST => boundary::<0>,
        "strspn" if *super::parse::FAST => boundary::<1>,
        "strcspn" if *super::parse::FAST => boundary::<2>,
        "strstr" if *super::super::options::STRSTR => strstr,
        "wcslen" => scan::<true, false>,
        _ => return None,
    })
}

extern "C" fn copy<const FILL: bool>(cpu: &mut Cpu) -> u32 {
    let (dst, src, n) = (cpu.gpr[1], cpu.gpr[2], cpu.gpr[8] as usize);
    if n != 0 {
        let Some(out) = cpu.fast.write(dst, n) else {
            return 1;
        };
        if FILL {
            // SAFETY: write validated the entire span against the current view.
            unsafe { out.write_bytes(src as u8, n) };
        } else {
            let Some(input) = cpu.fast.read(src, n) else {
                return 1;
            };
            // Overlap is legal for memmove. Never form aliased Rust slices.
            unsafe { std::ptr::copy(input, out, n) };
        }
    }
    cpu.gpr[0] = dst;
    0
}

extern "C" fn memchr(cpu: &mut Cpu) -> u32 {
    let (addr, n) = (cpu.gpr[1], cpu.gpr[8] as usize);
    cpu.gpr[0] = if n == 0 {
        0
    } else {
        let Some(src) = cpu.fast.read(addr, n) else {
            return 1;
        };
        // Only translate the offset back to the guest, never the host pointer.
        let p = unsafe { libc::memchr(src.cast(), cpu.gpr[2] as u8 as i32, n) };
        if p.is_null() {
            0
        } else {
            addr + (p as usize - src as usize) as u64
        }
    };
    0
}

// The longest string that byte_query takes.
const LONGEST: usize = 1 << 20;

// Match byte_query's cap and validate every page up to and including NUL.
// Never give libc an unbounded guest string, even after finding its end.
pub(in crate::vm::fast) fn terminated(cpu: &Cpu, addr: u64) -> Option<(*const u8, usize)> {
    prefix::<false>(cpu, addr, LONGEST).filter(|&(_, n)| n < LONGEST)
}

// The characters before the first zero, or `limit` of them. Nothing behind
// those and the zero has to be accessible: a short string may be followed by
// a page that the program cannot read, however much room it is copied to.
fn prefix<const WIDE: bool>(cpu: &Cpu, addr: u64, limit: usize) -> Option<(*const u8, usize)> {
    let unit = 1 + usize::from(WIDE);
    if !addr.is_multiple_of(unit as u64) {
        // A character could lie on two pages.
        return None;
    }
    let start = cpu.fast.read(addr, unit)?;
    let mut len = 0;
    while len < limit {
        let pos = addr.checked_add((len * unit) as u64)?;
        let n = (4096 - (pos as usize & 4095)).min(cpu.fast.len - (pos - cpu.fast.base) as usize)
            / unit;
        let n = n.min(limit - len);
        if n == 0 {
            return None;
        }
        let p = cpu.fast.read(pos, n * unit)?;
        // SAFETY: read validated the whole piece.
        if let Some(i) = unsafe { end::<WIDE>(p, n) } {
            return Some((start, len + i));
        }
        len += n;
    }
    Some((start, len))
}

/// Where the first zero of `n` characters is.
unsafe fn end<const WIDE: bool>(p: *const u8, n: usize) -> Option<usize> {
    unsafe {
        if !WIDE {
            let found = libc::memchr(p.cast(), 0, n);
            return (!found.is_null()).then(|| found as usize - p as usize);
        }
        let p = p.cast::<u16>();
        let mut i = 0;
        while i + 4 <= n && !zero::<true>(p.add(i).cast::<u64>().read_unaligned()) {
            i += 4;
        }
        (i..n).find(|&i| p.add(i).read_unaligned() == 0)
    }
}

// All that write a string check every page first, so that the dispatcher
// finds nothing changed when it has to do the call. It copies as if through
// another buffer when the strings overlap, and then ends the result.

extern "C" fn join<const APPEND: bool, const COUNT: bool>(cpu: &mut Cpu) -> u32 {
    let (dst, src) = (cpu.gpr[1], cpu.gpr[2]);
    let limit = if COUNT {
        (cpu.gpr[8] as usize).min(LONGEST)
    } else {
        LONGEST
    };
    let start = if APPEND {
        let Some((_, n)) = terminated(cpu, dst) else {
            return 1;
        };
        n
    } else {
        0
    };
    let Some((input, n)) = prefix::<false>(cpu, src, limit).filter(|&(_, n)| n < LONGEST) else {
        return 1;
    };
    let Some(out) = cpu.fast.write(dst, start + n + 1) else {
        return 1;
    };
    unsafe {
        std::ptr::copy(input, out.add(start), n);
        out.add(start + n).write(0);
    }
    cpu.gpr[0] = dst;
    0
}

extern "C" fn pad<const WIDE: bool>(cpu: &mut Cpu) -> u32 {
    let (dst, src, count) = (cpu.gpr[1], cpu.gpr[2], cpu.gpr[8] as usize);
    let unit = 1 + usize::from(WIDE);
    let Some(out) = (count.checked_mul(unit)).and_then(|size| cpu.fast.write(dst, size)) else {
        return 1;
    };
    if count != 0 {
        let Some((input, n)) = prefix::<WIDE>(cpu, src, count) else {
            return 1;
        };
        unsafe {
            std::ptr::copy(input, out, n * unit);
            out.add(n * unit).write_bytes(0, (count - n) * unit);
        }
    }
    cpu.gpr[0] = dst;
    0
}

/// Only for what fits. The dispatcher has the errors, the cut and what they
/// leave behind.
extern "C" fn bounded<const WIDE: bool, const APPEND: bool, const COUNT: bool>(
    cpu: &mut Cpu,
) -> u32 {
    let (dst, room, src) = (cpu.gpr[1], cpu.gpr[2] as usize, cpu.gpr[8]);
    let count = if COUNT {
        cpu.gpr[9] as usize
    } else {
        usize::MAX
    };
    let unit = 1 + usize::from(WIDE);
    if dst == 0 || src == 0 || count == 0 || room == 0 || room > 1 << 24 {
        return 1;
    }
    let Some(out) = cpu.fast.write(dst, room * unit) else {
        return 1;
    };
    let start = if APPEND {
        match prefix::<WIDE>(cpu, dst, room) {
            Some((_, n)) if n < room => n,
            _ => return 1,
        }
    } else {
        0
    };
    let room = room - start;
    let (input, n) = match prefix::<WIDE>(cpu, src, count.min(room)) {
        Some((input, n)) if n < room => (input, n),
        _ => return 1,
    };
    unsafe {
        let out = out.add(start * unit);
        std::ptr::copy(input, out, n * unit);
        out.add(n * unit).write_bytes(0, unit);
    }
    cpu.gpr[0] = 0;
    0
}

/// strrchr. The zero at the end is a character like any other.
extern "C" fn last(cpu: &mut Cpu) -> u32 {
    let Some((text, n)) = terminated(cpu, cpu.gpr[1]) else {
        return 1;
    };
    let text = unsafe { std::slice::from_raw_parts(text, n + 1) };
    let found = text.iter().rposition(|&x| x == cpu.gpr[2] as u8);
    cpu.gpr[0] = found.map_or(0, |i| cpu.gpr[1] + i as u64);
    0
}

pub(super) extern "C" fn strstr(cpu: &mut Cpu) -> u32 {
    let Some((text, n)) = terminated(cpu, cpu.gpr[1]) else {
        return 1;
    };
    let Some((pattern, m)) = terminated(cpu, cpu.gpr[2]) else {
        return 1;
    };
    cpu.gpr[0] = if m == 0 {
        cpu.gpr[1]
    } else {
        let found = unsafe { libc::memmem(text.cast(), n, pattern.cast(), m) };
        if found.is_null() {
            0
        } else {
            cpu.gpr[1] + (found as usize - text as usize) as u64
        }
    };
    0
}

#[inline]
fn zero<const WIDE: bool>(word: u64) -> bool {
    let one = if WIDE {
        0x0001_0001_0001_0001
    } else {
        0x0101_0101_0101_0101
    };
    word.wrapping_sub(one) & !word & (one << if WIDE { 15 } else { 7 }) != 0
}

// A string may end on the last accessible byte. Validate one word at a
// time, then finish bytewise if the next word would straddle a mapping.
extern "C" fn scan<const WIDE: bool, const FIND: bool>(cpu: &mut Cpu) -> u32 {
    let (start, needle) = (cpu.gpr[1], cpu.gpr[2] as u8);
    let mask = u64::from_ne_bytes([needle; 8]);
    let unit = if WIDE { 2 } else { 1 };
    let mut pos = start;
    loop {
        if let Some(p) = cpu.fast.read(pos, 8) {
            let word = unsafe { p.cast::<u64>().read_unaligned() };
            if !zero::<WIDE>(word) && (!FIND || !zero::<false>(word ^ mask)) {
                pos += 8;
                continue;
            }
        }
        let Some(p) = cpu.fast.read(pos, unit) else {
            return 1;
        };
        let value = unsafe {
            if WIDE {
                p.cast::<u16>().read_unaligned()
            } else {
                *p as u16
            }
        };
        if FIND && value == needle as u16 {
            cpu.gpr[0] = pos;
            return 0;
        }
        if value == 0 {
            cpu.gpr[0] = if FIND { 0 } else { (pos - start) / unit as u64 };
            return 0;
        }
        pos += unit as u64;
    }
}

extern "C" fn compare<const STRING: bool, const BOUNDED: bool>(cpu: &mut Cpu) -> u32 {
    let (mut a, mut b) = (cpu.gpr[1], cpu.gpr[2]);
    let mut left = if BOUNDED { cpu.gpr[8] } else { u64::MAX };
    while left > 0 {
        if left >= 8
            && let Some(x) = cpu.fast.read(a, 8)
            && let Some(y) = cpu.fast.read(b, 8)
        {
            let x = unsafe { x.cast::<u64>().read_unaligned() };
            let y = unsafe { y.cast::<u64>().read_unaligned() };
            if x == y && (!STRING || !zero::<false>(x)) {
                a += 8;
                b += 8;
                left -= 8;
                continue;
            }
        }
        let (Some(x), Some(y)) = (cpu.fast.read(a, 1), cpu.fast.read(b, 1)) else {
            return 1;
        };
        let (x, y) = unsafe { (*x, *y) };
        if x != y || STRING && x == 0 {
            cpu.gpr[0] = (x as i32 - y as i32) as u32 as u64;
            return 0;
        }
        a += 1;
        b += 1;
        left -= 1;
    }
    cpu.gpr[0] = 0;
    0
}

// The dispatcher folds only ASCII, as the C locale does.
extern "C" fn fold<const BOUNDED: bool>(cpu: &mut Cpu) -> u32 {
    let (a, b) = (cpu.gpr[1], cpu.gpr[2]);
    let count = if BOUNDED { cpu.gpr[8] } else { 1 << 20 };
    for i in 0..count {
        let (Some(x), Some(y)) = (
            cpu.fast.read(a.wrapping_add(i), 1),
            cpu.fast.read(b.wrapping_add(i), 1),
        ) else {
            return 1;
        };
        let (x, y) = unsafe { ((*x).to_ascii_lowercase(), (*y).to_ascii_lowercase()) };
        if x != y || x == 0 {
            cpu.gpr[0] = (x as i32 - y as i32) as u32 as u64;
            return 0;
        }
    }
    if !BOUNDED {
        return 1;
    }
    cpu.gpr[0] = 0;
    0
}

extern "C" fn boundary<const KIND: u8>(cpu: &mut Cpu) -> u32 {
    let Some((src, n)) = terminated(cpu, cpu.gpr[1]) else {
        return 1;
    };
    let Some((set, m)) = terminated(cpu, cpu.gpr[2]) else {
        return 1;
    };
    // Both strings are checked through their terminators and remain pinned.
    let found = unsafe {
        crate::win::byte_boundary(
            std::slice::from_raw_parts(src, n),
            std::slice::from_raw_parts(set, m),
            KIND == 1,
        )
    };
    cpu.gpr[0] = if KIND == 0 {
        found.map_or(0, |i| cpu.gpr[1] + i as u64)
    } else {
        found.unwrap_or(n) as u64
    };
    0
}
