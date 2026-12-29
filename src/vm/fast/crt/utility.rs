use super::{Cpu, Handler, memory::terminated, parse::FAST};
use crate::win::scan;

pub(super) fn resolve(dll: &str, op: &str) -> Option<Handler> {
    if !*FAST {
        return None;
    }
    Some(match (dll, op) {
        ("api-ms-win-crt-stdio-l1-1-0.dll" | "ucrtbase.dll", "__stdio_common_vsscanf") => {
            scan_fields
        }
        ("api-ms-win-crt-utility-l1-1-0.dll" | "msvcrt.dll", "qsort") => sort::<true>,
        ("api-ms-win-crt-utility-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll", "bsearch") => {
            sort::<false>
        }
        _ => return None,
    })
}
fn word(cpu: &Cpu, addr: u64) -> Option<u64> {
    Some(unsafe { cpu.fast.read(addr, 8)?.cast::<u64>().read_unaligned() })
}

extern "C" fn scan_fields(cpu: &mut Cpu) -> u32 {
    let Some(value) = scan_inner(cpu) else {
        return 1;
    };
    cpu.gpr[0] = value;
    0
}

/// A result, which is written once the whole call has been checked.
#[derive(Clone, Copy, Default)]
struct Field {
    addr: u64,
    size: usize,
    number: Option<u32>,
    /// The characters of the source, if it is no number. What is left of the
    /// size is for a zero.
    at: usize,
    n: usize,
}

// Stage every output so an unsupported directive can replay the complete
// call. Aliases of the input or the argument vector need sequential parsing.
fn scan_inner(cpu: &Cpu) -> Option<u64> {
    const FIELDS: usize = 16;
    let [options, src, cap, fmt] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
    if src == 0 || cap == 0 || fmt == 0 {
        return None;
    }
    let args = word(cpu, cpu.gpr[4].checked_add(48)?)?;
    let (p, n) = terminated(cpu, fmt)?;
    if n >= 4096 {
        return None;
    }
    let fmt = unsafe { std::slice::from_raw_parts(p, n) };
    let (q, m) = terminated(cpu, src)?;
    let text = unsafe { std::slice::from_raw_parts(q, m.min(cap as usize)) };
    let mut fields = [Field::default(); FIELDS];
    let mut at = 0;
    let mut count = 0;
    let mut slot = args;
    let mut pos = 0;
    let mut eof = false;
    while at < fmt.len() {
        let c = fmt[at];
        at += 1;
        if c.is_ascii_whitespace() {
            while text.get(pos).is_some_and(u8::is_ascii_whitespace) {
                pos += 1;
            }
            continue;
        }
        if c != b'%' {
            if text.get(pos) != Some(&c) {
                eof = pos == text.len();
                break;
            }
            pos += 1;
            continue;
        }
        let skip = fmt.get(at) == Some(&b'*');
        at += usize::from(skip);
        let mut width = 0usize;
        while let Some(&d @ b'0'..=b'9') = fmt.get(at) {
            width = width.checked_mul(10)?.checked_add((d - b'0') as usize)?;
            at += 1;
        }
        let op = *fmt.get(at)?;
        at += 1;
        if !b"diuoxXsc[".contains(&op) || count == FIELDS {
            return None;
        }
        if !b"c[".contains(&op) {
            while text.get(pos).is_some_and(u8::is_ascii_whitespace) {
                pos += 1;
            }
        }
        if pos == text.len() {
            eof = true;
            break;
        }
        if op == b'c' && width == 0 {
            width = 1;
        }
        let field = &text[pos..if width == 0 {
            text.len()
        } else {
            pos.saturating_add(width).min(text.len())
        }];
        let units = field.as_chunks::<1>().0;
        let (n, number) = match op {
            b'[' => {
                let mut set = fmt[at..].as_chunks::<1>().0.iter().peekable();
                let n = scan::scanset(&mut set, units).ok()?;
                at = fmt.len() - set.len();
                (n, None)
            }
            b's' => {
                let end = field.iter().position(u8::is_ascii_whitespace);
                (end.unwrap_or(field.len()), None)
            }
            b'c' => (field.len(), None),
            _ => scan::integer(units, op).map_or((0, None), |(n, value)| (n, Some(value))),
        };
        if n == 0 {
            break;
        }
        if !skip {
            let addr = word(cpu, slot)?;
            slot = slot.checked_add(8)?;
            let size = match number {
                Some(_) => 4,
                None => n + usize::from(op != b'c'),
            };
            if number.is_none() && options & 1 != 0 {
                // The program says how much room there is.
                if (word(cpu, slot)? as u32 as usize) < size {
                    return None;
                }
                slot = slot.checked_add(8)?;
            }
            fields[count] = Field {
                addr,
                size,
                number: number.map(|x| x as u32),
                at: pos,
                n,
            };
            count += 1;
        }
        pos += n;
    }
    let mut places = [std::ptr::null_mut(); FIELDS];
    for (place, field) in places.iter_mut().zip(&fields[..count]) {
        let end = field.addr.checked_add(field.size as u64)?;
        if field.addr < src + (m + 1) as u64 && end > src || field.addr < slot && end > args {
            return None;
        }
        *place = cpu.fast.write(field.addr, field.size)?;
    }
    for (&out, field) in places.iter().zip(&fields[..count]) {
        // SAFETY: every span was checked, and none of them is in the source.
        unsafe {
            match field.number {
                Some(value) => out.cast::<u32>().write_unaligned(value),
                None => {
                    std::ptr::copy_nonoverlapping(q.add(field.at), out, field.n);
                    out.add(field.n).write_bytes(0, field.size - field.n);
                }
            }
        }
    }
    Some(if eof && count == 0 {
        u32::MAX as u64
    } else {
        count as u64
    })
}

// Inline only a complete, immutable leaf comparator. Calls with observable
// effects, other layouts or a writable callback still use guest dispatch.
extern "C" fn sort<const SORT: bool>(cpu: &mut Cpu) -> u32 {
    let Some(result) = compare_words::<SORT>(cpu) else {
        return 1;
    };
    cpu.gpr[0] = result;
    0
}
fn compare_words<const SORT: bool>(cpu: &Cpu) -> Option<u64> {
    let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
    let (base, n, size, cmp) = if SORT {
        (a, b, c, d)
    } else {
        (b, c, d, word(cpu, cpu.gpr[4].checked_add(40)?)?)
    };
    if size != 4 || n == 0 || n > 65536 || cpu.fast.pages == 0 || cmp & 4095 > 4091 {
        return None;
    }
    let code = cpu.fast.read(cmp, 5)?;
    let prot =
        unsafe { *(cpu.fast.pages as *const u8).add(((cmp - cpu.fast.base) >> 12) as usize) };
    // mov eax,[rcx] / sub eax,[rdx] / ret
    if prot != 0x20 || unsafe { code.cast::<[u8; 5]>().read() } != [0x8b, 1, 0x2b, 2, 0xc3] {
        return None;
    }
    let n = n as usize;
    let p = cpu.fast.read(base, n * 4)?.cast::<i32>();
    let read = |i: usize| unsafe { p.add(i).read_unaligned() };
    if SORT {
        let out = cpu.fast.write(base, n * 4)?;
        let mut data: Vec<i32> = (0..n).map(read).collect();
        // Signed subtraction must preserve ordering for every pair.
        data.iter().max()?.checked_sub(*data.iter().min()?)?;
        data.sort_unstable();
        unsafe {
            std::ptr::copy_nonoverlapping(data.as_ptr().cast::<u8>(), out, n * 4);
        }
        Some(0)
    } else {
        let key = unsafe { cpu.fast.read(a, 4)?.cast::<i32>().read_unaligned() };
        let (mut lo, mut hi) = (0, n);
        while lo < hi {
            let i = (lo + hi) / 2;
            match key.wrapping_sub(read(i)).cmp(&0) {
                std::cmp::Ordering::Less => hi = i,
                std::cmp::Ordering::Greater => lo = i + 1,
                std::cmp::Ordering::Equal => return Some(base + i as u64 * 4),
            }
        }
        Some(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scan_falls_back_before_any_output_on_partial_or_aliased_arguments() {
        let mut cpu = Cpu::default();
        let mut data = [0u8; 512];
        cpu.fast.mem = data.as_mut_ptr() as usize;
        cpu.fast.len = data.len();
        let base = 0x10000u64;
        cpu.fast.base = base;
        cpu.gpr[4] = base;
        cpu.gpr[2] = base + 64;
        cpu.gpr[8] = u64::MAX;
        cpu.gpr[9] = base + 80;
        data[48..56].copy_from_slice(&(base + 96).to_le_bytes());
        data[64..69].copy_from_slice(b"12 34");
        data[96..104].copy_from_slice(&(base + 240).to_le_bytes());
        for (fmt, offset) in [
            (b"%u%f", 244),
            (b"%u%u", 510),
            (b"%u%u", 64),
            (b"%u%u", 104),
        ] {
            data[80..84].copy_from_slice(fmt);
            data[104..112].copy_from_slice(&(base + offset).to_le_bytes());
            let saved = data;
            assert_eq!(scan_inner(&cpu), None);
            assert_eq!(saved, data);
        }
        data[104..112].copy_from_slice(&(base + 244).to_le_bytes());
        assert_eq!(scan_inner(&cpu), Some(2));
        assert_eq!(&data[240..248], &[12, 0, 0, 0, 34, 0, 0, 0]);
    }
}
