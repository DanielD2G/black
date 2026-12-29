use super::number::*;
use super::*;

fn constant(m: M, cw: u16) -> Raw {
    let (n, e) = match m {
        M::Fld1 => return pack(INTEGER, 0x3fff),
        M::Fldz => return [0; 10],
        M::Fldl2t => (0xd49a784bcd1b8afeu64, 0x4000),
        M::Fldl2e => (0xb8aa3b295c17f0bc, 0x3fff),
        M::Fldpi => (0xc90fdaa22168c235, 0x4000),
        M::Fldlg2 => (0x9a209a84fbcff799, 0x3ffd),
        M::Fldln2 => (0xb17217f7d1cf79ac, 0x3ffe),
        _ => unreachable!(),
    };
    let rc = cw >> 10 & 3;
    let rounded = if m == M::Fldl2t {
        n + u64::from(rc == 2)
    } else {
        n - u64::from(rc & 1 != 0)
    };
    pack(rounded, e)
}

impl State {
    fn pop(&mut self) {
        let top = self.top();
        self.used &= !(1 << top);
        self.status = (self.status & !TOP) | ((((top + 1) & 7) as u16) << 11);
    }
    fn write(&mut self, slot: usize, v: Raw) {
        self.stack[slot] = v;
        self.used |= 1 << slot;
    }
    fn read(&self, slot: usize) -> (Raw, u16) {
        if self.used & (1 << slot) == 0 {
            (INDEFINITE, 0x41)
        } else {
            (self.stack[slot], 0)
        }
    }
    fn push(&mut self, cw: u16, (v, f): (Raw, u16)) -> u32 {
        let next = (self.top() + 7) & 7;
        let (v, f) = if self.used & (1 << next) != 0 {
            (INDEFINITE, C1 | 0x41)
        } else {
            (v, f)
        };
        if self.exception(cw, f) {
            return 1;
        }
        self.set_top(next);
        self.status |= f & C1;
        self.write(next, v);
        0
    }
}

pub(super) fn compare(x: Raw, y: Raw, quiet: bool) -> (u16, u16) {
    if let Some((_, ie)) = exceptional(x, y) {
        return (C0 | C2 | C3, if quiet { ie } else { 1 });
    }
    let (a, xe) = split(x);
    let (b, ye) = split(y);
    let neg = xe & SIGN != 0;
    let ord = ((xe & SPECIAL).max(1), a).cmp(&((ye & SPECIAL).max(1), b));
    let cc = if a == 0 && b == 0 || ord.is_eq() && xe & SIGN == ye & SIGN {
        C3
    } else if (xe ^ ye) & SIGN != 0 {
        if neg { C0 } else { 0 }
    } else if ord.is_lt() ^ neg {
        C0
    } else {
        0
    };
    (cc, denorm(x) | denorm(y))
}

pub(super) unsafe fn input(ptr: *mut Raw, size: usize, m: M) -> (Raw, u16) {
    let value = unsafe {
        match size {
            2 => ptr.cast::<i16>().read_unaligned() as i64,
            4 => ptr.cast::<i32>().read_unaligned() as i64,
            8 => ptr.cast::<i64>().read_unaligned(),
            _ => unreachable!(),
        }
    };
    if matches!(
        m,
        M::Fild
            | M::Fiadd
            | M::Fisub
            | M::Fisubr
            | M::Fimul
            | M::Fidiv
            | M::Fidivr
            | M::Ficom
            | M::Ficomp
    ) {
        (integer(value), 0)
    } else {
        real(value as u64, size)
    }
}

pub(super) fn helper(m: M) -> unsafe extern "C" fn(&mut Cpu, *mut Raw, u32) -> u32 {
    match m {
        M::Fld => execute::<{ M::Fld as u32 }>,
        M::Fild => execute::<{ M::Fild as u32 }>,
        M::Fstp => execute::<{ M::Fstp as u32 }>,
        M::Fadd => execute::<{ M::Fadd as u32 }>,
        M::Faddp => execute::<{ M::Faddp as u32 }>,
        M::Fmul => execute::<{ M::Fmul as u32 }>,
        M::Fmulp => execute::<{ M::Fmulp as u32 }>,
        _ => execute::<0>,
    }
}

unsafe extern "C" fn execute<const OP: u32>(cpu: &mut Cpu, ptr: *mut Raw, code: u32) -> u32 {
    let code = if OP == 0 { code } else { code & !0x1ff | OP };
    let (cw, flags) = (cpu.x87_control as u16, cpu.flags());
    let mut changed = None;
    let trap = unsafe { step(&mut cpu.x87, cw, flags, ptr, code, &mut changed) };
    if let Some(f) = changed {
        cpu.set_flags((flags & Cpu::USER_FLAGS) | f);
    }
    trap
}

/// One instruction on any stack. Comparisons for EFLAGS leave them in `out`.
#[inline(always)]
pub(super) unsafe fn step(
    s: &mut State,
    cw: u16,
    flags: u64,
    ptr: *mut Raw,
    code: u32,
    out: &mut Option<u64>,
) -> u32 {
    let m = M::try_from((code & 0x1ff) as usize).unwrap();
    let size = ((code >> 9) & 15) as usize;
    let t = s.top();
    let r = (t + (code >> 13 & 7) as usize) & 7;
    let (x, xf) = s.read(t);
    s.status &= !C1;
    match m {
        M::Fld1 | M::Fldz | M::Fldpi | M::Fldl2t | M::Fldl2e | M::Fldln2 | M::Fldlg2 => {
            return s.push(cw, (constant(m, cw), 0));
        }
        M::Fld | M::Fild => {
            let value = if size == 0 {
                s.read(r)
            } else {
                let (v, f) = unsafe { input(ptr, size, m) };
                exceptional(v, v).unwrap_or((v, f))
            };
            return s.push(cw, value);
        }
        M::Fbld => return s.push(cw, (from_bcd(unsafe { ptr.read() }), 0)),
        M::Fbstp => {
            let (v, f) = bcd(x, cw);
            if s.exception(cw, f | xf) {
                return 1;
            }
            unsafe { ptr.write(v) };
            s.pop();
        }
        M::Fpatan | M::Fyl2x | M::Fyl2xp1 => {
            let next = (t + 1) & 7;
            let (y, yf) = s.read(next);
            let (r, f) = transcendental::binary(m, x, y, cw);
            if s.exception(cw, xf | yf | f) {
                return 1;
            }
            s.write(next, r);
            s.pop();
        }
        M::Fsin | M::Fcos | M::Fsincos | M::Fptan | M::F2xm1 => {
            let push = matches!(m, M::Fsincos | M::Fptan);
            let (v, w, f) = if push && s.used & (1 << ((t + 7) & 7)) != 0 {
                (INDEFINITE, INDEFINITE, 0x41 | C1)
            } else {
                transcendental::unary(m, x, cw)
            };
            if m != M::F2xm1 {
                s.status &= !C2;
            }
            if s.exception(cw, f | xf) {
                return 1;
            }
            if f & C2 == 0 {
                if push {
                    s.push(cw, (w, f));
                }
                s.write(t, v);
            }
        }
        M::Fxtract => {
            let (mantissa, exponent, f) = if s.used & (1 << ((t + 7) & 7)) != 0 {
                (INDEFINITE, INDEFINITE, 0x41 | C1)
            } else {
                extract(x)
            };
            if s.push(cw, (mantissa, f | xf)) != 0 {
                return 1;
            }
            s.write(t, exponent);
        }
        M::Fscale | M::Fprem1 => {
            let (y, yf) = s.read((t + 1) & 7);
            let (v, f) = if m == M::Fscale {
                scale(x, y, cw)
            } else {
                s.status &= !(C0 | C2 | C3);
                reduce(x, y, true)
            };
            if s.exception(cw, f | xf | yf) {
                return 1;
            }
            s.write(t, v);
        }
        M::Ffreep => {
            s.used &= !(1 << r);
            s.pop();
        }
        M::Fst | M::Fstp | M::Fist | M::Fistp | M::Fisttp => {
            if size == 0 {
                if s.exception(cw, xf) {
                    return 1;
                }
                s.write(r, x);
            } else {
                let (n, f) = if matches!(m, M::Fst | M::Fstp) {
                    to_real(x, size, cw)
                } else {
                    to_int(x, size, if m == M::Fisttp { cw | 0xc00 } else { cw })
                };
                if s.exception(cw, f | xf) {
                    return 1;
                }
                unsafe {
                    match size {
                        2 => ptr.cast::<u16>().write_unaligned(n as u16),
                        4 => ptr.cast::<u32>().write_unaligned(n as u32),
                        8 => ptr.cast::<u64>().write_unaligned(n),
                        _ => unreachable!(),
                    }
                }
            }
            if !matches!(m, M::Fst | M::Fist) {
                s.pop();
            }
        }
        M::Fxam => {
            let (a, e) = split(s.stack[t]);
            let cc = if xf != 0 {
                C3 | C0
            } else if invalid(x) {
                0
            } else if nan(x) {
                C0
            } else if e & SPECIAL == SPECIAL {
                C2 | C0
            } else if a == 0 {
                C3
            } else if e & SPECIAL == 0 {
                C3 | C2
            } else {
                C2
            };
            s.status = (s.status & !(C0 | C2 | C3)) | cc | ((e & SIGN) >> 6);
        }
        M::Fabs | M::Fchs | M::Frndint | M::Fsqrt => {
            let (v, f) = if xf != 0 {
                (x, xf)
            } else {
                match m {
                    M::Fabs => pack_sign(x, false),
                    M::Fchs => pack_sign(x, x[9] & 128 == 0),
                    M::Frndint => integral(x, cw),
                    _ => sqrt(x, cw),
                }
            };
            if s.exception(cw, f) {
                return 1;
            }
            s.write(t, v);
        }
        M::Fxch
        | M::Fcmovb
        | M::Fcmovbe
        | M::Fcmove
        | M::Fcmovu
        | M::Fcmovnb
        | M::Fcmovnbe
        | M::Fcmovne
        | M::Fcmovnu => {
            let (y, yf) = s.read(r);
            let take = match m {
                M::Fcmovb => flags & 1 != 0,
                M::Fcmovnb => flags & 1 == 0,
                M::Fcmovbe => flags & 65 != 0,
                M::Fcmovnbe => flags & 65 == 0,
                M::Fcmove => flags & 64 != 0,
                M::Fcmovne => flags & 64 == 0,
                M::Fcmovu => flags & 4 != 0,
                M::Fcmovnu => flags & 4 == 0,
                _ => true,
            };
            if s.exception(cw, xf | yf) {
                return 1;
            }
            if m == M::Fxch {
                s.write(r, x);
                s.write(t, y);
            } else if xf | yf != 0 {
                s.write(t, INDEFINITE);
            } else if take {
                s.write(t, y);
            }
        }
        _ => {
            let (y, yf) = if size != 0 {
                unsafe { input(ptr, size, m) }
            } else if m == M::Ftst {
                ([0; 10], 0)
            } else if matches!(m, M::Fcompp | M::Fucompp) {
                s.read((t + 1) & 7)
            } else {
                s.read(r)
            };
            if matches!(
                m,
                M::Fcom
                    | M::Fcomp
                    | M::Fcompp
                    | M::Ficom
                    | M::Ficomp
                    | M::Fucom
                    | M::Fucomp
                    | M::Fucompp
                    | M::Fcomi
                    | M::Fcomip
                    | M::Fucomi
                    | M::Fucomip
                    | M::Ftst
            ) {
                let quiet = matches!(
                    m,
                    M::Fucom | M::Fucomp | M::Fucompp | M::Fucomi | M::Fucomip
                );
                let (cc, exc) = compare(x, y, quiet);
                if s.exception(cw, exc | xf | yf) {
                    return 1;
                }
                if matches!(
                    m,
                    M::Fcomp
                        | M::Ficomp
                        | M::Fucomp
                        | M::Fcomip
                        | M::Fucomip
                        | M::Fcompp
                        | M::Fucompp
                ) {
                    s.pop();
                }
                if matches!(m, M::Fcompp | M::Fucompp) {
                    s.pop();
                }
                if matches!(m, M::Fcomi | M::Fcomip | M::Fucomi | M::Fucomip) {
                    *out = Some(u64::from(cc >> 8));
                } else {
                    s.status = (s.status & !(C0 | C2 | C3)) | cc;
                }
            } else {
                let (dest, a, b) = if code & 0x10000 != 0 {
                    (r, y, x)
                } else {
                    (t, x, y)
                };
                let (v, f) = if (xf | yf) & 0x40 != 0 {
                    (INDEFINITE, 0x41)
                } else {
                    arithmetic(m, a, b, cw)
                };
                if s.exception(cw, f | yf) {
                    return 1;
                }
                s.write(dest, v);
                if matches!(
                    m,
                    M::Faddp | M::Fsubp | M::Fsubrp | M::Fmulp | M::Fdivp | M::Fdivrp
                ) {
                    s.pop();
                }
            }
        }
    }
    0
}

fn pack_sign(mut x: Raw, negative: bool) -> (Raw, u16) {
    x[9] = (x[9] & 127) | (u8::from(negative) << 7);
    (x, 0)
}
