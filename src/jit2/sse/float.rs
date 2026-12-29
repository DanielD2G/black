use super::*;
use crate::jit2::flags::{Order, RAW};
use RflagsBits as F;

// FCVTZS saturates and maps NaN to zero. Replace unordered and out-of-range
// lanes with the exactly representable x86 integer indefinite before converting.
// The negative boundary maps to itself. No FCMP here, since CVT preserves flags.
fn checked(e: &mut Emit, s: u32, double: bool, wide: bool, scalar: bool, round: bool) {
    let precision = u32::from(double) << 22;
    // Consecutive packed conversions can share v2. Match the whole
    // MOVI/FACGT/BSL/FCVTZS sequence, allowing arbitrary source and destination.
    let reuse = !double
        && !wide
        && matches!(e.words.as_slice(),
        [.., 0x4f0665e2, cmp, select, convert]
            if *cmp == rr(0x6ea0ec00, 1, 2, (select >> 5) & 31)
            && *select & !(31 << 5) == 0x6e621c01
            && *convert & !15 == 0x4ea1b830);
    let mut src = s;
    if round {
        let op = if scalar { 0x1e27c000 } else { 0x6ea19800 }; // FRINTI
        e.emit(op | precision | s << 5 | 3);
        src = 3;
    }
    if double {
        e.imm(
            0,
            if wide {
                0xc3e0000000000000
            } else {
                0xc1e0000000000000
            },
        );
        e.emit(0x4e080c02); // DUP v2.2d, x0
    } else if !reuse {
        e.emit(if wide { 0x4f0667e2 } else { 0x4f0665e2 }); // MOVI -2^63 or -2^31
    }
    e.emit(rr(
        0x6ea0ec00 | precision | u32::from(scalar) << 28,
        1,
        2,
        src,
    )); // FACGT
    e.emit(rr(0x6e601c00, 1, src, 2)); // BSL
}

pub(super) fn to_int(e: &mut Emit, m: M, s: u32, r: Register) {
    let double = matches!(m, M::Cvtsd2si | M::Cvttsd2si);
    let wide = r.is_gpr64();
    checked(
        e,
        s,
        double,
        wide,
        true,
        matches!(m, M::Cvtsd2si | M::Cvtss2si),
    );
    e.emit(0x1e380020 | u32::from(wide) << 31 | u32::from(double) << 22 | gpr(r));
}

fn comi(e: &mut Emit, d: u32, s: u32, double: bool, live: u32) {
    if live == 0 {
        return;
    }
    e.emit(rr(0x1e202000 | u32::from(double) << 22, 0, d, s));
    if live != RAW {
        flags(e, Order::Unknown, live);
    }
}

/// Turn the NZCV of an FCMP into guest flags.
pub(in crate::jit2) fn flags(e: &mut Emit, order: Order, live: u32) {
    if live & (F::PF | F::AF) != 0 {
        // Unordered sets PF. Always clear AF.
        e.emit(match order {
            Order::Unknown => 0x9a9f67fd,   // cset x29,vc
            Order::Ordered => 0xd280003d,   // mov x29,#1
            Order::Unordered => 0xaa1f03fd, // mov x29,xzr
        });
    }
    if live & (F::ZF | F::CF | F::SF | F::OF) != 0 {
        // Ordered FCMP has the required Z and inverted carry. Unordered
        // requires both x86 bits set, hence Z=1 and C=0 in NZCV.
        if order != Order::Unordered {
            e.emit(0xd53b4200);
            e.emit(0x92630400); // AND x0, x0, #0x60000000
        }
        match order {
            Order::Unknown => {
                e.emit(0xd2a80001);
                e.emit(0x9a806020); // CSEL x0, x1, x0, VS
            }
            Order::Ordered => {}
            Order::Unordered => e.emit(0xd2a80000),
        }
        e.emit(0xd51b4200);
    }
}

fn compare(e: &mut Emit, d: u32, s: u32, shape: u32, pred: u8, out: u32) {
    let eq = 0x4e20e400 | shape;
    match pred & 3 {
        0 => e.emit(rr(eq, out, d, s)),
        1 => e.emit(rr(0x6ea0e400 | shape, out, s, d)),
        2 => e.emit(rr(0x6e20e400 | shape, out, s, d)),
        _ => {
            e.emit(rr(eq, 2, d, d));
            e.emit(rr(eq, 3, s, s));
            e.emit(rr(0x4e201c00, out, 2, 3)); // ordered
        }
    }
    if matches!(pred & 7, 3..=6) {
        e.emit(0x6e205800 | out << 5 | out); // NOT
    }
}

pub(super) fn scalar_op(m: M) -> Option<u32> {
    Some(match m {
        M::Addss | M::Addsd => 0x1e202800,
        M::Subss | M::Subsd => 0x1e203800,
        M::Mulss | M::Mulsd => 0x1e200800,
        M::Divss | M::Divsd => 0x1e201800,
        _ => return None,
    })
}

pub(super) fn sqrt(e: &mut Emit, out: u32, s: u32, scalar: bool, double: bool) {
    let precision = u32::from(double) << 22;
    // ARM returns positive default NaN for negative numbers. SSE
    // preserves the source sign for every result, including -0,
    // quieted NaNs and the negative indefinite. Save it before a
    // potentially in-place FSQRT, then change only the sign bits.
    let (ushr, sli) = if double {
        (0x6f410402, 0x6f7f5440)
    } else {
        (0x6f210402, 0x6f3f5440)
    };
    let op = if scalar { 0x1e21c000 } else { 0x6ea1f800 };
    e.emit(ushr | s << 5);
    e.emit(op | precision | s << 5 | out);
    e.emit(sli | out);
}

fn indexed_mul(d: u32, v: u32, src: u32, lane: u32) -> u32 {
    0x4f809000 | (lane & 1) << 21 | (lane >> 1) << 11 | src << 16 | v << 5 | d
}

pub(super) fn emit(e: &mut Emit, i: &Instruction, d: u32, s: u32, live: u32) -> bool {
    let m = i.mnemonic();
    let scalar = matches!(
        m,
        M::Addss
            | M::Addsd
            | M::Subss
            | M::Subsd
            | M::Mulss
            | M::Mulsd
            | M::Divss
            | M::Divsd
            | M::Sqrtss
            | M::Sqrtsd
            | M::Minss
            | M::Minsd
            | M::Maxss
            | M::Maxsd
            | M::Cmpss
            | M::Cmpsd
            | M::Cvtsd2ss
            | M::Cvtss2sd
            | M::Roundss
            | M::Roundsd
    );
    let double = matches!(
        m,
        M::Addsd
            | M::Addpd
            | M::Subsd
            | M::Subpd
            | M::Mulsd
            | M::Mulpd
            | M::Divsd
            | M::Divpd
            | M::Sqrtsd
            | M::Sqrtpd
            | M::Minsd
            | M::Minpd
            | M::Maxsd
            | M::Maxpd
            | M::Cmpsd
            | M::Cmppd
            | M::Cvtss2sd
            | M::Comisd
            | M::Ucomisd
            | M::Cvtpd2dq
            | M::Cvttpd2dq
            | M::Roundsd
            | M::Roundpd
    );
    let width = if double { 8 } else { 4 };
    // One instruction that writes only the result can do it in place.
    let in_place = scalar
        && e.zeros.above(width, d)
        && (scalar_op(m).is_some() || matches!(m, M::Cvtss2sd | M::Cvtsd2ss));
    let out = if scalar && !in_place { 1 } else { d };
    let precision = u32::from(double) << 22;
    let shape = precision | u32::from(scalar) << 28;
    match m {
        M::Addss
        | M::Addsd
        | M::Subss
        | M::Subsd
        | M::Mulss
        | M::Mulsd
        | M::Divss
        | M::Divsd
        | M::Addps
        | M::Addpd
        | M::Subps
        | M::Subpd
        | M::Mulps
        | M::Mulpd
        | M::Divps
        | M::Divpd => {
            let op = match m {
                M::Addps | M::Addpd => 0x4e20d400,
                M::Subps | M::Subpd => 0x4ea0d400,
                M::Mulps | M::Mulpd => 0x6e20dc00,
                M::Divps | M::Divpd => 0x6e20fc00,
                _ => scalar_op(m).unwrap(),
            };
            if m == M::Mulps
                && let Some((reg, lane)) = e.broadcast_lane
                && (reg == d || reg == s)
            {
                e.emit(indexed_mul(d, if d == reg { s } else { d }, reg, lane));
                if d == reg {
                    e.broadcast_lane = None;
                }
                return true;
            }
            if !scalar && let Some(prev) = e.words.last_mut() {
                let src = (*prev >> 5) & 31;
                // The next operation consumes a copied stack operand. Fold
                // the copy into Rn; both operands can alias the old Rd.
                if *prev == rr(0x4ea01c00, d, src, src) {
                    *prev = rr(op | precision, d, src, if s == d { src } else { s });
                    return true;
                }
                if m == M::Mulps
                    && e.finite_operand
                    && *prev & !((3 << 19) | (31 << 5)) == 0x4e040400 | d
                {
                    let lane = (*prev >> 19) & 3;
                    *prev = indexed_mul(d, s, src, lane);
                    return true;
                }
            }
            e.emit(rr(op | precision, out, d, s));
        }
        M::Sqrtss | M::Sqrtsd | M::Sqrtps | M::Sqrtpd => {
            sqrt(e, out, s, scalar, double);
        }
        M::Minss | M::Minsd | M::Minps | M::Minpd | M::Maxss | M::Maxsd | M::Maxps | M::Maxpd => {
            // SSE takes the second operand on equal signed zeros and unordered lanes.
            let min = matches!(m, M::Minss | M::Minsd | M::Minps | M::Minpd);
            let (a, b) = if min { (s, d) } else { (d, s) };
            e.emit(rr(0x6ea0e400 | shape, 1, a, b));
            if scalar {
                e.emit(rr(0x6e601c00, 1, d, s)); // BSL
            } else {
                e.emit(rr(0x6ee01c00, d, s, 1)); // BIF
            }
        }
        M::Comiss | M::Comisd | M::Ucomiss | M::Ucomisd => comi(e, d, s, double, live),
        M::Cmpss | M::Cmpsd | M::Cmpps | M::Cmppd => compare(e, d, s, shape, i.immediate8(), out),
        M::Cvtdq2ps => e.emit(0x4e21d800 | s << 5 | d),
        M::Cvtdq2pd => {
            e.emit(0x0f20a401 | s << 5); // SXTL
            e.emit(0x4e61d820 | d);
        }
        M::Cvtps2pd => e.emit(0x0e617800 | s << 5 | d),
        M::Cvtpd2ps => e.emit(0x0e616800 | s << 5 | d),
        M::Cvtss2sd => e.emit(0x1e22c000 | s << 5 | out),
        M::Cvtsd2ss => e.emit(0x1e624000 | s << 5 | out),
        M::Cvttps2dq | M::Cvtps2dq if e.packed_limits => {
            // All floats close enough to either i32 boundary are integral.
            // A single entry check permits FCVTNS without FRINTI or changing
            // the overflow/NaN predicate. Truncation is independent of MXCSR.
            let nearest = m == M::Cvtps2dq && e.default_rounding;
            let src = if m == M::Cvtps2dq && !nearest {
                e.emit(0x6ea19803 | s << 5);
                3
            } else {
                s
            };
            // Compare and convert independently. Insert x86 indefinite
            // for unordered or out-of-range lanes after FCVTZS.
            if !e.bounded_conversion {
                e.emit(rr(0x6ea0ec00, 1, 14, src));
            }
            let op = if nearest { 0x4e21a800 } else { 0x4ea1b800 };
            e.emit(op | src << 5 | d);
            if !e.bounded_conversion {
                e.emit(rr(0x6ee01c00, d, 15, 1));
            }
        }
        M::Cvttpd2dq | M::Cvtpd2dq | M::Cvttps2dq | M::Cvtps2dq => {
            checked(
                e,
                s,
                double,
                false,
                false,
                matches!(m, M::Cvtpd2dq | M::Cvtps2dq),
            );
            if double {
                e.emit(0x4ee1b821);
                e.emit(0x0ea12820 | d); // XTN clears the upper 64 bits.
            } else {
                e.emit(0x4ea1b820 | d);
            }
        }
        M::Roundps | M::Roundpd | M::Roundss | M::Roundsd => {
            let mode = (i.immediate8() & 7).min(4) as usize;
            let ops = if scalar {
                [0x1e244000, 0x1e254000, 0x1e24c000, 0x1e25c000, 0x1e27c000]
            } else {
                [0x4e218800, 0x4e219800, 0x4ea18800, 0x4ea19800, 0x6ea19800]
            };
            e.emit(ops[mode] | precision | s << 5 | out);
        }
        _ => return false,
    }
    if scalar && !in_place {
        insert(e, width, d, 0, out, 0);
    }
    true
}
