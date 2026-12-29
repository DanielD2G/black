use super::number::*;
use super::*;

#[cfg(test)]
mod tests;

// Signed Q124. Separate binary exponents keep very small inputs out of the fixed-point tail.
const ONE: i128 = 1 << 124;
const PI: i128 = 0x3243f6a8885a308d313198a2e0370734;
const LN2: i128 = 0xb17217f7d1cf79abc9e3b39803f2f6b;
const LOG2E: i128 = 0x171547652b82fe1777d0ffda0d23a7d1;

const fn mul(a: i128, b: i128) -> i128 {
    let (x, y) = (a.unsigned_abs(), b.unsigned_abs());
    let (ah, al) = (x >> 64, x as u64 as u128);
    let (bh, bl) = (y >> 64, y as u64 as u128);
    let cross = ah * bl + al * bh + ((al * bl) >> 64);
    let n = ((ah * bh) << 4) + (cross >> 60);
    if (a ^ b) < 0 { -(n as i128) } else { n as i128 }
}

/// floor((2^192 - 1) / d) - 2^64 for a d with its top bit set. This and `digit` are
/// algorithms 6 and 4 of Moller and Granlund, "Improved division by invariant integers".
const fn reciprocal(d: u128) -> u64 {
    let (high, low) = ((d >> 64) as u64, d as u64);
    // Newton from 9 bits of the high word. Each step doubles them.
    let rough = (high >> 24) + 1;
    let v = 0x7fd00 / (high >> 55);
    let v = (v << 11) - ((v * v * rough) >> 40) - 1;
    let v = (v << 13) + ((v * ((1 << 60) - v * rough)) >> 47);
    let e = ((v >> 1) * (high & 1)).wrapping_sub(v.wrapping_mul(high.div_ceil(2)));
    let v = (v << 31).wrapping_add(((v as u128 * e as u128) >> 65) as u64);
    let n = v as u128 * high as u128 + high as u128;
    let mut v = v.wrapping_sub(((n >> 64) as u64).wrapping_add(high));
    let mut p = high.wrapping_mul(v).wrapping_add(low);
    if p < low {
        v -= 1;
        if p >= high {
            v -= 1;
            p -= high;
        }
        p = p.wrapping_sub(high);
    }
    let t = v as u128 * low as u128;
    p = p.wrapping_add((t >> 64) as u64);
    if p < (t >> 64) as u64 {
        v -= 1;
        if (p as u128) << 64 | t as u64 as u128 >= d {
            v -= 1;
        }
    }
    v
}

/// floor(a * 2^64 / d) and the remainder, for a < d and the reciprocal of d.
const fn digit(a: u128, d: u128, v: u64) -> (u64, u128) {
    let (high, low) = ((d >> 64) as u64, d as u64);
    let q = v as u128 * (a >> 64) + a;
    let (mut q, tail) = ((q >> 64) as u64, q as u64);
    let top = (a as u64).wrapping_sub(q.wrapping_mul(high));
    let mut r = ((top as u128) << 64)
        .wrapping_sub(q as u128 * low as u128)
        .wrapping_sub(d);
    q = q.wrapping_add(1);
    if (r >> 64) as u64 >= tail {
        q = q.wrapping_sub(1);
        r = r.wrapping_add(d);
    }
    if r >= d {
        q = q.wrapping_add(1);
        r -= d;
    }
    (q, r)
}

/// floor(|a| * 2^124 / |b|), for a quotient below 8.
const fn ratio(a: i128, b: i128) -> i128 {
    let (mut a, b) = (a.unsigned_abs(), b.unsigned_abs());
    let mut whole = 0;
    while a >= b {
        a -= b;
        whole += ONE;
    }
    let shift = b.leading_zeros();
    let (a, b) = (a << shift, b << shift);
    let v = reciprocal(b);
    let (high, a) = digit(a, b, v);
    let (low, _) = digit(a, b, v);
    whole + (((high as u128) << 64 | low as u128) >> 4) as i128
}

fn out(v: i128, exp: i32, sign: u16, cw: u16) -> (Raw, u16) {
    finish(
        v.unsigned_abs(),
        BIAS + 3 + exp,
        sign ^ if v < 0 { SIGN } else { 0 },
        cw | 0x300,
    )
}

fn parts(x: Raw) -> (i128, i32, u16) {
    let (m, e) = split(x);
    let (m, e2) = normalize(m, e & SPECIAL);
    ((m as i128) << 61, e2 - BIAS, e & SIGN)
}

fn expm1(x: Raw, cw: u16) -> (Raw, u16) {
    let (m, e) = split(x);
    if m == 0 {
        return (x, 0);
    }
    if e & SPECIAL == SPECIAL {
        return (if e & SIGN == 0 { x } else { integer(-1) }, 0);
    }
    let (m, exp, sign) = parts(x);
    if exp >= 0 {
        if exp == 0 && m == ONE {
            return (if sign == 0 { x } else { pack(INTEGER, 0xbffe) }, 32);
        }
        return (x, 32);
    }
    let a = mul(m, LN2);
    let z = a.checked_shr((-exp) as u32).unwrap_or(0) * if sign == 0 { 1 } else { -1 };
    let (mut sum, mut term) = (a, a);
    for i in 2..40 {
        term = mul(term, z) / i;
        if term == 0 {
            break;
        }
        sum += term;
    }
    let (v, f) = out(sum, exp, sign, cw);
    (v, f | 32)
}

fn log2(x: Raw, y: Raw, plus: bool, cw: u16) -> (Raw, u16) {
    let (a, xe) = split(x);
    let (b, ye) = split(y);
    let sign = ye & SIGN;
    let neg = xe & SIGN != 0;
    let abs = (xe & SPECIAL, a);
    let unit = (BIAS as u16, INTEGER);
    if a == 0 && plus {
        return if ye & SPECIAL == SPECIAL {
            (INDEFINITE, 1)
        } else {
            (pack(0, sign ^ xe & SIGN), 0)
        };
    }
    if a == 0 || (neg && plus && abs == unit) {
        return if b == 0 {
            (INDEFINITE, 1)
        } else {
            (pack(INTEGER, SPECIAL | (sign ^ SIGN)), 4)
        };
    }
    if neg && (!plus || abs > unit) {
        return (INDEFINITE, 1);
    }
    if xe & SPECIAL == SPECIAL {
        return if b == 0 {
            (INDEFINITE, 1)
        } else {
            (pack(INTEGER, SPECIAL | sign), 0)
        };
    }
    let negative = if plus { neg } else { abs < unit };
    let result_sign = sign ^ if negative { SIGN } else { 0 };
    if !plus && abs == unit {
        return if ye & SPECIAL == SPECIAL {
            (INDEFINITE, 1)
        } else {
            (pack(0, sign), 0)
        };
    }
    if ye & SPECIAL == SPECIAL {
        return (pack(INTEGER, SPECIAL | result_sign), 0);
    }
    if b == 0 {
        return (pack(0, result_sign), 0);
    }
    let (ym, ey, _) = parts(y);
    let (mut m, mut e, _) = parts(x);
    // Keep the exponent of x - 1 separate when a Q124 quotient would lose significant bits.
    let near_one = |m: i128, e: i32| {
        let x = m.checked_shr((-e) as u32).unwrap_or(0) * if negative { -1 } else { 1 };
        let factor = ONE - x / 2 + mul(x, x) / 3;
        out(mul(mul(m, ym), mul(factor, LOG2E)), e + ey, result_sign, cw)
    };
    if plus {
        if e < -32 {
            return near_one(m, e);
        }
        if e >= 0 {
            m += ONE.checked_shr(e as u32).unwrap_or(0);
        } else {
            m = ONE + (m >> -e) * if neg { -1 } else { 1 };
            e = 0;
        }
        if m >= 2 * ONE {
            m >>= 1;
            e += 1;
        }
        if m < ONE {
            let shift = m.leading_zeros() - 3;
            m <<= shift;
            e -= shift as i32;
        }
    }
    if m > ONE + ONE / 2 {
        m >>= 1;
        e += 1;
    }
    if e == 0 && (m - ONE).abs() < ONE >> 32 {
        let delta = (m - ONE).abs();
        let shift = delta.leading_zeros() - 3;
        return near_one(delta << shift, -(shift as i32));
    }
    let z = ratio(m - ONE, m + ONE) * if m < ONE { -1 } else { 1 };
    let mut term = z;
    let mut sum = z;
    let sq = mul(z, z);
    for i in (3..101).step_by(2) {
        term = mul(term, sq);
        if term == 0 {
            break;
        }
        sum += term / i;
    }
    let frac = mul(2 * sum, LOG2E);
    let (v, f) = if e == 0 {
        let shift = frac.unsigned_abs().leading_zeros() - 3;
        out(mul(frac << shift, ym), ey - shift as i32, sign, cw)
    } else {
        out(
            mul(((e as i128) << 108) + (frac >> 16), ym),
            ey + 16,
            sign,
            cw,
        )
    };
    (v, f | if z != 0 { 32 } else { 0 })
}

/// atan(t) for 0 <= t <= 1, less than 2^7 units from the real one.
const fn arc(t: i128) -> i128 {
    let rotate = t > ONE * 2 / 5;
    let z = if rotate { -ratio(ONE - t, ONE + t) } else { t };
    let sq = -mul(z, z);
    let (mut term, mut s, mut i) = (z, z, 3);
    while i < 151 {
        term = mul(term, sq);
        if term == 0 {
            break;
        }
        s += term / i;
        i += 2;
    }
    if rotate { s + PI / 4 } else { s }
}

static ARCS: [i128; 65] = {
    let mut arcs = [0; 65];
    let mut j = 0;
    while j <= 64 {
        arcs[j] = arc(j as i128 * (ONE / 64));
        j += 1;
    }
    arcs
};

/// atan(n / d) for 0 <= n <= d, and how far from `arc` it may be. d is a number
/// from ONE to 2 * ONE.
fn near(n: i128, d: i128) -> (i128, u128) {
    // atan(n / d) = atan(c) + atan(z) with c = j / 64 the closest one, so z is at
    // most 1/128. Only the bits of a tiny n that round off can be lost here.
    let j = ((n >> 64) as f64 / (d >> 64) as f64 * 64.0 + 0.5) as usize;
    let c = j as i128;
    let z = n - (d >> 6) * c;
    let q = ratio(z, d + (n >> 6) * c);
    // The series z - z^3 / 3 + ... . All but its first term are below 2^-15 of
    // it, which leaves 2^-74 of z with 64 bits for them.
    let a = (q >> 54) as u64; // Q70
    let w = ((a as u128 * a as u128) >> 64) as u64; // Q76
    let times = |p: u64| ((w as u128 * p as u128) >> 64) as u64;
    let mut p = u64::MAX / 11;
    for k in [9, 7, 5, 3] {
        p = u64::MAX / k - (times(p) >> 12);
    }
    let s = q - ((a as u128 * times(p) as u128) >> 22) as i128;
    let s = if z < 0 { -s } else { s };
    (ARCS[j] + s, (q >> 74) as u128 + (1 << 10))
}

/// Whether every number up to `error` away from `v` rounds to 64 bits as `v`,
/// whatever the rounding mode.
fn certain(v: i128, error: u128) -> bool {
    let v = v.unsigned_abs();
    let shift = v.leading_zeros();
    // The bits that round off, where only 0 and 1/2 are special.
    let (tail, error) = ((v << shift) as u64, error << shift);
    error < 1 << 61 && (u128::from(tail) + error) & (INTEGER as u128 - 1) > 2 * error
}

fn atan(x: Raw, y: Raw, cw: u16) -> (Raw, u16) {
    let (a, xe) = split(x);
    let (b, ye) = split(y);
    let (sx, sy) = (xe & SIGN, ye & SIGN);
    let (xi, yi) = (xe & SPECIAL == SPECIAL, ye & SPECIAL == SPECIAL);
    let angle = if xi && yi {
        PI / 4
    } else if b == 0 || xi {
        0
    } else if a == 0 || yi {
        PI / 2
    } else {
        let (a, ex, _) = parts(x);
        let (b, ey, _) = parts(y);
        let invert = (ey, b) > (ex, a);
        let (n, d) = if invert { (a, b) } else { (b, a) };
        let delta = (ey - ex).unsigned_abs();
        if delta > 40 && !invert && sx == 0 {
            return out(ratio(n, d), -(delta as i32), sy, cw);
        }
        let turn = |s: i128| {
            let s = if invert { PI / 2 - s } else { s };
            if sx != 0 { PI - s } else { s }
        };
        let (s, error) = near(n.checked_shr(delta).unwrap_or(0), d);
        if certain(turn(s), error) {
            return out(turn(s), 0, sy, cw);
        }
        let s = arc(ratio(n, d).checked_shr(delta).unwrap_or(0));
        return out(turn(s), 0, sy, cw);
    };
    out(if sx != 0 { PI - angle } else { angle }, 0, sy, cw)
}

pub(super) fn binary(m: M, x: Raw, y: Raw, cw: u16) -> (Raw, u16) {
    if let Some(r) = exceptional(x, y) {
        return r;
    }
    let (v, f) = if m == M::Fpatan {
        atan(x, y, cw)
    } else {
        log2(x, y, m == M::Fyl2xp1, cw)
    };
    (v, f | denorm(x) | denorm(y))
}

// Intel x87 reduces angles against a 66-bit value of pi.
fn sincos(m: i128, e: i32) -> (i128, i128) {
    const HALF_PI: u128 = 0x3243f6a8885a308d3;
    let (quadrant, z) = if e < -1 {
        (0, m >> -e)
    } else {
        let n = ((m as u128) >> 61) << (e + 2);
        let (q, r) = (n / HALF_PI, n % HALF_PI);
        let up = u128::from(r > HALF_PI / 2);
        ((q + up) & 3, ((r as i128) - (up * HALF_PI) as i128) << 59)
    };
    let zz = -mul(z, z);
    let (mut s, mut c, mut a, mut b) = (z, ONE, z, ONE);
    for n in (2..44).step_by(2) {
        a = mul(a, zz) / (n * (n + 1));
        b = mul(b, zz) / (n * (n - 1));
        if a == 0 && b == 0 {
            break;
        }
        s += a;
        c += b;
    }
    match quadrant {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

pub(super) fn unary(op: M, x: Raw, cw: u16) -> (Raw, Raw, u16) {
    if let Some((r, f)) = exceptional(x, x) {
        return (r, r, f);
    }
    if op == M::F2xm1 {
        let (r, f) = expm1(x, cw);
        return (r, r, f | denorm(x));
    }
    let (m, e) = split(x);
    let one = integer(1);
    if m == 0 {
        return (if op == M::Fcos { one } else { x }, one, 0);
    }
    if e & SPECIAL == SPECIAL {
        return (INDEFINITE, INDEFINITE, 1);
    }
    let (m, exp, sign) = parts(x);
    if exp >= 63 {
        return (x, x, C2);
    }
    let ((s, sf), (c, cf)) = if exp < -34 {
        let above = op == M::Fptan;
        let tiny = (m as u128) << 2;
        (
            finish(
                if above { tiny + 1 } else { tiny - 1 },
                BIAS + 1 + exp,
                sign,
                cw | 0x300,
            ),
            out(ONE - 1, 0, 0, cw),
        )
    } else {
        let (s, c) = sincos(m, exp);
        if op == M::Fptan {
            let shift = c.unsigned_abs().leading_zeros() - 3;
            let t = ratio(s, c << shift);
            (
                out(
                    t,
                    shift as i32,
                    sign ^ if (s ^ c) < 0 { SIGN } else { 0 },
                    cw,
                ),
                (one, 0),
            )
        } else {
            (out(s, 0, sign, cw), out(c, 0, 0, cw))
        }
    };
    let f = denorm(x) | 32;
    match op {
        M::Fcos => (c, one, cf | f),
        M::Fsincos => (s, c, sf | cf | f),
        _ => (s, one, sf | f),
    }
}
