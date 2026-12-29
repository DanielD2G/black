pub(super) use super::super::options::PARSE as FAST;
use super::{Cpu, Handler};
use crate::win::convert;

const STRTOD: u8 = 0;
const STRTOF: u8 = 1;
const ATOF: u8 = 2;
const STRTOL: u8 = 3;
const STRTOUL: u8 = 4;
const STRTOLL: u8 = 5;
const STRTOULL: u8 = 6;
const ATOI: u8 = 7;
const ATOLL: u8 = 8;

pub(super) fn resolve(op: &str) -> Option<Handler> {
    if !*FAST {
        return None;
    }
    Some(match op {
        "strtod" => number::<STRTOD>,
        "strtof" => number::<STRTOF>,
        "atof" => number::<ATOF>,
        "strtol" => number::<STRTOL>,
        "strtoul" => number::<STRTOUL>,
        "strtoll" | "_strtoi64" => number::<STRTOLL>,
        "strtoull" | "_strtoui64" => number::<STRTOULL>,
        "atoi" | "atol" => number::<ATOI>,
        "atoll" | "_atoi64" => number::<ATOLL>,
        _ => return None,
    })
}
extern "C" fn number<const OP: u8>(cpu: &mut Cpu) -> u32 {
    let src = cpu.gpr[1];
    let simple = matches!(OP, ATOF | ATOI | ATOLL);
    let floating = matches!(OP, STRTOD | STRTOF | ATOF);
    let end = if simple { 0 } else { cpu.gpr[2] };
    if src == 0 {
        return 1;
    }
    // Most calls consume only a short prefix of a much longer buffer.
    // A token crossing the page boundary can use the dispatcher's full view.
    let len = 4096 - (src as usize & 4095);
    let Some(ptr) = cpu.fast.read(src, len) else {
        return 1;
    };
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
    let (value, used, range) = if floating {
        let Ok(v) = convert::parse_float::<1>(bytes, OP == STRTOF) else {
            return 1;
        };
        v
    } else {
        let radix = if simple { 10 } else { cpu.gpr[8] as u32 };
        if radix == 1 || radix > 36 {
            return 1;
        }
        let truncated = std::cell::Cell::new(false);
        let (n, i, range, consumed) = convert::parse_integer(
            |i| {
                bytes.get(i).copied().unwrap_or_else(|| {
                    truncated.set(true);
                    0
                })
            },
            radix,
            matches!(OP, STRTOUL | STRTOULL),
            if matches!(OP, STRTOLL | STRTOULL | ATOLL) {
                64
            } else {
                32
            },
        );
        if truncated.get() {
            return 1;
        }
        (n, if consumed { i } else { 0 }, range)
    };
    // ERANGE and invalid pointers require guest errno or exception handling.
    if range {
        return 1;
    }
    if end != 0 {
        if !floating && end < src + len as u64 && end.saturating_add(8) > src {
            return 1;
        }
        let Some(dst) = cpu.fast.write(end, 8) else {
            return 1;
        };
        unsafe { dst.cast::<u64>().write_unaligned(src + used as u64) };
    }
    if floating {
        cpu.ymm[0][0] = value;
    } else {
        cpu.gpr[0] = value;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn incomplete_tokens_and_range_errors_leave_the_call_untouched() {
        let mut cpu = Cpu::default();
        let mut data = [0u8; 8192];
        cpu.fast.mem = data.as_mut_ptr() as usize;
        cpu.fast.len = data.len();
        cpu.fast.base = 0x10000;
        cpu.gpr[2] = cpu.fast.base + 4200;
        cpu.gpr[8] = 10;
        for (at, input, handler) in [
            (4094, "1e-2", number::<STRTOD> as Handler),
            (4094, "-123", number::<STRTOL>),
            (20, "1e999", number::<STRTOD>),
            (20, "2147483648", number::<STRTOL>),
        ] {
            data[at..at + input.len()].copy_from_slice(input.as_bytes());
            cpu.gpr[1] = cpu.fast.base + at as u64;
            let before = cpu.clone();
            let saved = data;
            assert_eq!(handler(&mut cpu), 1);
            assert_eq!(cpu, before);
            assert_eq!(data, saved);
        }
        data[20..24].copy_from_slice(b"  -!");
        assert_eq!(number::<STRTOL>(&mut cpu), 0);
        assert_eq!(cpu.gpr[0], 0);
        assert_eq!(
            u64::from_le_bytes(data[4200..4208].try_into().unwrap()),
            cpu.gpr[1]
        );
    }
}
