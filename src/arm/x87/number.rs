use super::*;

pub(super) const SIGN: u16 = 0x8000;
pub(super) const BIAS: i32 = 16383;
const QUIET: u64 = INTEGER >> 1;
const WIDE: u128 = 1 << 127;

#[inline]
pub(super) fn invalid(v: Raw) -> bool {
    let (m, e) = split(v);
    e & SPECIAL != 0 && m < INTEGER
}

#[inline]
pub(super) fn nan(v: Raw) -> bool {
    let (m, e) = split(v);
    e & SPECIAL == SPECIAL && m > INTEGER
}

#[inline]
pub(super) fn exceptional(x: Raw, y: Raw) -> Option<(Raw, u16)> {
    if invalid(x) || invalid(y) {
        return Some((INDEFINITE, 1));
    }
    if !nan(x) && !nan(y) {
        return None;
    }
    let (a, ae) = split(x);
    let (b, be) = split(y);
    let ie = (nan(x) && a & QUIET == 0) || (nan(y) && b & QUIET == 0);
    let r = if !nan(y) || (nan(x) && (a, !ae) > (b, !be)) {
        pack(a | QUIET, ae)
    } else {
        pack(b | QUIET, be)
    };
    Some((r, u16::from(ie)))
}

#[inline]
pub(super) fn denorm(v: Raw) -> u16 {
    let (m, e) = split(v);
    if e & SPECIAL == 0 && m != 0 { 2 } else { 0 }
}

pub(super) fn integer(n: i64) -> Raw {
    result(n.unsigned_abs(), BIAS + 63, if n < 0 { SIGN } else { 0 })
}

#[inline]
pub(super) fn real(bits: u64, size: usize) -> (Raw, u16) {
    let (p, bias) = if size == 4 { (23, 127) } else { (52, 1023) };
    let sign = ((bits >> (size * 8 - 1)) as u16) << 15;
    let e = ((bits >> p) as i32) & (2 * bias + 1);
    let m = (bits << (64 - p)) >> 1;
    if e == 0 {
        (result(m, BIAS + 1 - bias, sign), if m == 0 { 0 } else { 2 })
    } else if e > 2 * bias {
        (pack(m | INTEGER, sign | SPECIAL), 0)
    } else {
        (pack(m | INTEGER, sign | (BIAS + e - bias) as u16), 0)
    }
}

#[inline]
fn upward(cw: u16, sign: u16) -> bool {
    matches!((cw >> 10 & 3, sign), (1, SIGN) | (2, 0))
}

#[inline]
fn round(m: u128, shift: u32, sign: u16, cw: u16) -> (u128, u16) {
    if shift == 0 {
        return (m, 0);
    }
    let base = m.checked_shr(shift).unwrap_or(0);
    let rem = if shift > 128 {
        u128::from(m != 0)
    } else {
        m << (128 - shift)
    };
    if rem == 0 {
        return (base, 0);
    }
    let inc = if cw & 0xc00 == 0 {
        rem > WIDE || (rem == WIDE && base & 1 != 0)
    } else {
        upward(cw, sign)
    };
    (base + u128::from(inc), 32 | if inc { C1 } else { 0 })
}

// m has its leading one in bit 127. Bit zero also records any discarded tail.
#[inline]
fn rounded(m: u128, mut e: i32, sign: u16, cw: u16, precision: u32, bias: i32) -> (u64, u16, u16) {
    let (mut n, mut flags) = round(m, 128 - precision + (1 - e).max(0) as u32, sign, cw);
    if n == 1 << precision {
        n >>= 1;
        e += 1;
    }
    if e > 2 * bias {
        return if cw & 0xc00 == 0 || upward(cw, sign) {
            (INTEGER, (2 * bias + 1) as u16, 40 | C1)
        } else {
            (u64::MAX << (64 - precision), (2 * bias) as u16, 40)
        };
    }
    let m = (n as u64) << (64 - precision);
    if e <= 0 {
        e = i32::from(m >= INTEGER);
        if flags & 32 != 0 {
            flags |= 16;
        }
    }
    (m, e as u16, flags)
}

#[inline]
pub(super) fn finish(m: u128, e: i32, sign: u16, cw: u16) -> (Raw, u16) {
    if m == 0 {
        return (pack(0, sign), 0);
    }
    let p = match cw >> 8 & 3 {
        0 => 24,
        2 => 53,
        _ => 64,
    };
    let shift = m.leading_zeros();
    let (m, e, f) = rounded(m << shift, e - shift as i32, sign, cw, p, BIAS);
    (pack(m, e | sign), f)
}

pub(super) fn to_real(v: Raw, size: usize, cw: u16) -> (u64, u16) {
    let (p, bias) = if size == 4 { (23, 127) } else { (52, 1023) };
    let (m, e) = split(v);
    let sign = e & SIGN;
    let (m, e, f) = if let Some((q, f)) = exceptional(v, v) {
        (split(q).0, (2 * bias + 1) as u16, f)
    } else if e & SPECIAL == SPECIAL {
        (INTEGER, (2 * bias + 1) as u16, 0)
    } else if m == 0 {
        (0, 0, 0)
    } else {
        let (m, e) = normalize(m, e & SPECIAL);
        rounded((m as u128) << 64, e - BIAS + bias, sign, cw, p + 1, bias)
    };
    let sign = if invalid(v) { SIGN } else { sign };
    (
        (u64::from(sign) << (size * 8 - 16)) | (u64::from(e) << p) | ((m & !INTEGER) >> (63 - p)),
        f,
    )
}

pub(super) fn to_int(v: Raw, size: usize, cw: u16) -> (u64, u16) {
    let (m, e) = split(v);
    let limit = 1u64 << (size * 8 - 1);
    let shift = BIAS + 63 - i32::from(e & SPECIAL);
    if shift < 0 || invalid(v) {
        return (limit, 1);
    }
    let (n, flags) = round(m.into(), shift as u32, e & SIGN, cw);
    let n = n as u64;
    if n > limit || (n == limit && e & SIGN == 0) {
        return (limit, 1);
    }
    (if e & SIGN == 0 { n } else { n.wrapping_neg() }, flags)
}

pub(super) fn integral(v: Raw, cw: u16) -> (Raw, u16) {
    if let Some(r) = exceptional(v, v) {
        return r;
    }
    let (m, e) = split(v);
    let shift = BIAS + 63 - i32::from(e & SPECIAL);
    if shift <= 0 {
        return (v, 0);
    }
    let (n, f) = round(m.into(), shift as u32, e & SIGN, cw);
    (result(n as u64, BIAS + 63, e & SIGN), f | denorm(v))
}

pub(super) fn sqrt(v: Raw, cw: u16) -> (Raw, u16) {
    if let Some(r) = exceptional(v, v) {
        return r;
    }
    let (m, e) = split(v);
    if m == 0 {
        return (v, 0);
    }
    if e & SIGN != 0 {
        return (INDEFINITE, 1);
    }
    if e == SPECIAL {
        return (v, 0);
    }
    let (m, e) = normalize(m, e);
    let e = e - BIAS;
    let n = (m as u128) << (63 + (e & 1));
    let r = n.isqrt();
    let rem = n - r * r;
    let tail = (u128::from(rem > r) << 63) | u128::from(rem != 0);
    let (raw, f) = finish((r << 64) | tail, BIAS + (e >> 1), 0, cw);
    (raw, f | denorm(v))
}

#[inline(always)]
pub(super) fn arithmetic(op: M, x: Raw, y: Raw, cw: u16) -> (Raw, u16) {
    if let Some(r) = exceptional(x, y) {
        return r;
    }
    let (x, y) = if matches!(
        op,
        M::Fsubr | M::Fsubrp | M::Fisubr | M::Fdivr | M::Fdivrp | M::Fidivr
    ) {
        (y, x)
    } else {
        (x, y)
    };
    let (a, xe) = split(x);
    let (b, ye) = split(y);
    let sign = (xe ^ ye) & SIGN;
    let (ex, ey) = (xe & SPECIAL, ye & SPECIAL);
    let (ai, bi) = (ex == SPECIAL, ey == SPECIAL);
    let flags = denorm(x) | denorm(y);
    let (a, ex) = if a == 0 { (0, 0) } else { normalize(a, ex) };
    let (b, ey) = if b == 0 { (0, 0) } else { normalize(b, ey) };
    let (v, f) = match op {
        M::Fmul | M::Fmulp | M::Fimul => {
            if (ai && b == 0) || (bi && a == 0) {
                return (INDEFINITE, 1);
            }
            if ai || bi {
                return (pack(INTEGER, SPECIAL | sign), flags);
            }
            finish(a as u128 * b as u128, ex + ey - BIAS + 1, sign, cw)
        }
        M::Fdiv | M::Fdivp | M::Fidiv | M::Fdivr | M::Fdivrp | M::Fidivr => {
            if (ai && bi) || (a == 0 && b == 0) {
                return (INDEFINITE, 1);
            }
            if ai || b == 0 {
                return (pack(INTEGER, SPECIAL | sign), if ai { flags } else { 4 });
            }
            if bi || a == 0 {
                return (pack(0, sign), flags);
            }
            let adjust = i32::from(a < b);
            let n = (a as u128) << (63 + adjust);
            let b = b as u128;
            let (q, r) = (n / b, n % b);
            let tail = (u128::from(2 * r >= b) << 63) | u128::from(r != 0 && 2 * r != b);
            finish((q << 64) | tail, ex - ey + BIAS - adjust, sign, cw)
        }
        _ => {
            let sx = xe & SIGN;
            let sy = (ye & SIGN)
                ^ if matches!(op, M::Fadd | M::Fiadd | M::Faddp) {
                    0
                } else {
                    SIGN
                };
            if ai && bi && sx != sy {
                return (INDEFINITE, 1);
            }
            if ai || bi {
                return (pack(INTEGER, SPECIAL | if ai { sx } else { sy }), flags);
            }
            let (a, ex, b, ey, mut sign) = if b == 0 || (a != 0 && (ex, a) >= (ey, b)) {
                (a, ex, b, ey, sx)
            } else {
                (b, ey, a, ex, sy)
            };
            let delta = (ex - ey).clamp(0, 127) as u32;
            let large = (a as u128) << 63;
            let small = (b as u128) << 63;
            let small = (small >> delta) | u128::from(small.trailing_zeros() < delta);
            let sum = if sx == sy {
                large + small
            } else {
                large - small
            };
            if sum == 0 && sx != sy {
                sign = if cw & 0xc00 == 0x400 { SIGN } else { 0 };
            }
            finish(sum, ex + 1, sign, cw)
        }
    };
    (v, f | flags)
}

pub(super) fn scale(x: Raw, y: Raw, cw: u16) -> (Raw, u16) {
    if let Some(r) = exceptional(x, y) {
        return r;
    }
    let (a, xe) = split(x);
    let (b, ye) = split(y);
    let f = denorm(x) | denorm(y);
    if ye & SPECIAL == SPECIAL {
        if (a == 0 && ye & SIGN == 0) || (xe & SPECIAL == SPECIAL && ye & SIGN != 0) {
            return (INDEFINITE, 1);
        }
        return (
            if ye & SIGN == 0 {
                pack(INTEGER, SPECIAL | xe & SIGN)
            } else {
                pack(0, xe & SIGN)
            },
            f,
        );
    }
    if a == 0 || xe & SPECIAL == SPECIAL {
        return (x, f);
    }
    let n = if (ye & SPECIAL) as i32 >= BIAS + 16 {
        65536
    } else {
        b.checked_shr((BIAS + 63 - i32::from(ye & SPECIAL)) as u32)
            .unwrap_or(0) as i32
    };
    let (a, e) = normalize(a, xe & SPECIAL);
    let (r, flags) = finish(
        (a as u128) << 64,
        if ye & SIGN == 0 { e + n } else { e - n },
        xe & SIGN,
        cw | 0x300,
    );
    (r, f | flags)
}

pub(super) fn extract(x: Raw) -> (Raw, Raw, u16) {
    if let Some((v, f)) = exceptional(x, x) {
        return (v, v, f);
    }
    let (a, e) = split(x);
    if a == 0 {
        return (x, pack(INTEGER, SPECIAL | SIGN), 4);
    }
    if e & SPECIAL == SPECIAL {
        return (x, pack(INTEGER, SPECIAL), 0);
    }
    let (m, exp) = normalize(a, e & SPECIAL);
    (
        pack(m, BIAS as u16 | e & SIGN),
        integer(i64::from(exp - BIAS)),
        denorm(x),
    )
}

pub(super) fn bcd(v: Raw, cw: u16) -> (Raw, u16) {
    let (n, f) = to_int(v, 8, cw);
    let mut n = (n as i64).unsigned_abs();
    if f & 1 != 0 || n >= 1_000_000_000_000_000_000 {
        return ([0, 0, 0, 0, 0, 0, 0, 0xc0, 0xff, 0xff], 1);
    }
    let mut digits = [0; 10];
    for d in &mut digits[..9] {
        *d = (n % 10 + 16 * (n / 10 % 10)) as u8;
        n /= 100;
    }
    digits[9] = v[9] & 128;
    (digits, f)
}

pub(super) fn from_bcd(digits: Raw) -> Raw {
    let mut n = 0;
    for &d in digits[..9].iter().rev() {
        n = n * 100 + u64::from(d >> 4) * 10 + u64::from(d & 15);
    }
    result(n, BIAS + 63, u16::from(digits[9] & 128) << 8)
}
