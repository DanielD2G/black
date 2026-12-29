//! Compile straight-line scalar-double expressions across pure math imports.
//! D8..D15 survive host calls. No CPU writes occur until all results are
//! normal, so an exceptional argument can retry on the ordinary CRT path.
use super::super::jit::Site;
use super::*;

pub(super) struct Expression {
    registers: Vec<usize>,
    targets: Vec<(usize, u64)>,
    code: Vec<u32>,
    entry: Option<Native>,
}

#[link(name = "m")]
unsafe extern "C" {
    fn sin(x: f64) -> f64;
    fn cos(x: f64) -> f64;
    fn tan(x: f64) -> f64;
    fn atan(x: f64) -> f64;
    fn atan2(x: f64, y: f64) -> f64;
    fn exp(x: f64) -> f64;
    fn log(x: f64) -> f64;
    fn pow(x: f64, y: f64) -> f64;
    fn sqrt(x: f64) -> f64;
    fn floor(x: f64) -> f64;
    fn ceil(x: f64) -> f64;
    fn fmod(x: f64, y: f64) -> f64;
}

pub(super) fn supported(handler: Handler) -> bool {
    function(handler).is_some()
}

fn function(handler: Handler) -> Option<usize> {
    macro_rules! choose {
        ($($f:ident),*) => {$(
            if let Some(f)=super::super::crt::resolve(concat!("msvcrt.dll!",stringify!($f)))
                && std::ptr::fn_addr_eq(f,handler) { return Some($f as *const () as usize) }
        )*};
    }
    choose!(
        sin, cos, tan, atan, atan2, exp, log, pow, sqrt, floor, ceil, fmod
    );
    None
}

impl Expression {
    pub(super) fn calls(&self) -> u64 {
        self.targets.len() as u64
    }

    pub(super) fn publish(&mut self, pages: &mut Pages, old: Option<&mut Self>) -> Option<()> {
        if let Some(old) = old
            && old.code == self.code
        {
            self.entry = old.entry.take();
        }
        if self.entry.is_none() {
            self.entry = Some(pages.publish(&self.code).ok()?.entry(0));
        }
        Some(())
    }

    pub(super) fn execute(&self, cpu: &mut Cpu, first: u32, n: u32) -> bool {
        if self.targets.iter().any(|&(r, ip)| cpu.gpr[r] != ip)
            || self.registers.iter().any(|&r| cpu.ymm[r][1] != 0)
        {
            return false;
        }
        let Some(entry) = &self.entry else {
            return false;
        };
        // The page stays pinned by the Plan throughout this flight. The
        // emitted function follows AAPCS64, taking CPU, start and trip count.
        let call: unsafe extern "C" fn(&mut Cpu, u32, u32) -> u32 =
            unsafe { std::mem::transmute(entry.address()) };
        unsafe { call(cpu, first, n) != 0 }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn parse(
        prefix: &[Instruction],
        body: &[Instruction],
        counter: usize,
        bound: usize,
        target: u64,
        handler: Handler,
        sites: &[Site],
    ) -> Option<Self> {
        if counter == 0 || bound == 0 || prefix.iter().any(|i| !i.op0_register().is_xmm()) {
            return None;
        }
        // Every supported operation accepts and returns its first argument
        // in D0. Keep XMM0 there for the entire expression, including across
        // consecutive calls. All other live scalars need callee-saved lanes.
        let physical = |i: usize| if i == 0 { 0 } else { 7 + i as u32 };
        let mut registers = vec![0, 1];
        let mut alloc = |r: R| -> Option<u32> {
            if !r.is_xmm() || r.number() >= 16 {
                return None;
            }
            let i = registers
                .iter()
                .position(|&v| v == r.number())
                .unwrap_or_else(|| {
                    registers.push(r.number());
                    registers.len() - 1
                });
            (i <= 8).then_some(physical(i))
        };
        let mut targets = Vec::new();
        let mut ops = Vec::new();
        let mut callees = Vec::new();
        let mut setup = Vec::new();
        // Use a vector register copy (eligible for move elimination). Only
        // the low double is live at host ABI boundaries.
        let copy = |d: u32, s: u32| 0x4ea01c00 | d | (s << 5) | (s << 16);
        let mut abort = Vec::new();
        for i in prefix.iter().chain(body) {
            let a = i.op0_register();
            let b = i.op1_register();
            match i.mnemonic() {
                M::Call => {
                    if !a.is_gpr64() || [0, counter].contains(&a.number()) {
                        return None;
                    }
                    let (ip, h) = if i.next_ip() == body.last()?.next_ip() {
                        (target, handler)
                    } else {
                        let site = sites.get(Site::index(i.next_ip()))?;
                        if site.ret != i.next_ip() {
                            return None;
                        }
                        (site.target, site.handler?)
                    };
                    targets.push((a.number(), ip));
                    let p = function(h)?;
                    if [
                        atan2 as *const () as usize,
                        pow as *const () as usize,
                        fmod as *const () as usize,
                    ]
                    .contains(&p)
                    {
                        ops.push(copy(1, physical(1)));
                    }
                    // Pin host call targets in x23..x28 across the loop.
                    let reg = if let Some(r) = callees.iter().position(|&v| v == p) {
                        23 + r as u32
                    } else {
                        if callees.len() == 6 {
                            return None;
                        }
                        let r = 23 + callees.len() as u32;
                        callees.push(p);
                        for shift in 0..4 {
                            let part = (p >> (16 * shift)) as u32 & 0xffff;
                            if shift == 0 || part != 0 {
                                setup.push(
                                    (if shift == 0 { 0xd2800000 } else { 0xf2800000 })
                                        | (shift << 21)
                                        | (part << 5)
                                        | r,
                                );
                            }
                        }
                        r
                    };
                    // Reject zeros, denormals and non-finite results.
                    ops.extend([
                        0xd63f0000 | (reg << 5),
                        0x9e660009,
                        0xd374f929,
                        0x51000529,
                        0x711ff93f,
                    ]);
                    abort.push(ops.len());
                    ops.push(0);
                }
                M::Movaps | M::Movapd | M::Movupd | M::Movups | M::Movsd
                    if a.is_xmm() && b.is_xmm() =>
                {
                    ops.push(copy(alloc(a)?, alloc(b)?));
                }
                M::Xorps | M::Xorpd if a == b => ops.push(0x9e6703e0 | alloc(a)?),
                M::Addsd | M::Subsd | M::Mulsd | M::Divsd => {
                    let base = match i.mnemonic() {
                        M::Addsd => 0x1e602800,
                        M::Subsd => 0x1e603800,
                        M::Mulsd => 0x1e600800,
                        _ => 0x1e601800,
                    };
                    let d = alloc(a)?;
                    ops.push(base | d | (d << 5) | (alloc(b)? << 16));
                }
                M::Movzx
                    if a == R::EAX
                        && (b.is_gpr8() || b.is_gpr16())
                        && b.full_register().number() == counter
                        && !matches!(b, R::AH | R::BH | R::CH | R::DH) =>
                {
                    ops.push(if b.is_gpr8() { 0x12001e96 } else { 0x12003e96 });
                }
                M::Mov if a == R::EAX && b.is_gpr32() && b.number() == counter => {
                    ops.push(0x2a1403f6)
                }
                M::Inc if a == R::EAX => ops.push(0x110006d6),
                M::Cvtsi2sd if b == R::EAX => ops.push(0x1e6202c0 | alloc(a)?),
                _ => return None,
            }
        }
        let mut code = vec![
            // Save x19..x28, frame/link and d8..d15 on a 16-byte boundary.
            0xa9b653f3, 0xa9015bf5, 0xa9027bfd, 0x6d0327e8, 0x6d042fea, 0x6d0537ec, 0x6d063fee,
            0xa90763f7, 0xa9086bf9, 0xa90973fb,
            // x19=Cpu, w20=index, w21=end, x22=guest RAX
            0xaa0003f3, 0x2a0103f4, 0x0b020035, 0xf9400276,
        ];
        let lanes = |base: u32| {
            registers.iter().enumerate().map(move |(d, &r)| {
                let offset = std::mem::offset_of!(Cpu, ymm) + 32 * r;
                base | ((offset as u32 / 8) << 10) | (19 << 5) | physical(d)
            })
        };
        code.extend(setup);
        code.extend(lanes(0xfd400000));
        let start = code.len();
        code.extend(ops);
        code.extend([0x11000694, 0x6b15029f]);
        code.push(0x54000001 | (((start as i32 - code.len() as i32) as u32 & 0x7ffff) << 5));
        code.extend(lanes(0xfd000000));
        code.extend([0xf9000276, 0x52800020, 0x14000002]);
        for at in abort {
            let at = start + at;
            code[at] = 0x54000002 | (((code.len() - at) as u32) << 5);
        }
        code.extend([
            0x52800000, 0xa94973fb, 0xa9486bf9, 0xa94763f7, 0x6d463fee, 0x6d4537ec, 0x6d442fea,
            0x6d4327e8, 0xa9427bfd, 0xa9415bf5, 0xa8ca53f3, 0xd65f03c0,
        ]);
        Some(Self {
            registers,
            targets,
            code,
            entry: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pe::IMPORTS;

    #[test]
    fn consecutive_imports_pass_d0_and_preserve_other_live_scalars() {
        let Some(sin) = crate::vm::fast::resolve("msvcrt.dll!sin") else {
            return;
        };
        let atan2 = crate::vm::fast::resolve("msvcrt.dll!atan2").unwrap();
        let body: Vec<_> = Decoder::new(
            64,
            &[
                0x66, 0x41, 0x0f, 0x28, 0xc7, // movapd xmm0,xmm15
                0xff, 0xd3, // call rbx
                0x41, 0xff, 0xd4, // call r12
            ],
            DecoderOptions::NONE,
        )
        .into_iter()
        .collect();
        let mut sites = vec![Site::default(); crate::vm::fast::jit::SLOTS];
        let ret = body[1].next_ip();
        sites[Site::index(ret)] = Site {
            ret,
            target: IMPORTS,
            handler: Some(sin),
            next: 0,
        };
        let mut expr = Expression::parse(&[], &body, 6, 7, IMPORTS + 16, atan2, &sites).unwrap();
        let mut pages = Pages::new();
        expr.publish(&mut pages, None).unwrap();
        let mut cpu = Cpu::default();
        cpu.gpr[3] = IMPORTS;
        cpu.gpr[12] = IMPORTS + 16;
        for i in 1..=128 {
            cpu.ymm[15][0] = (i as f64 / 129.0).to_bits();
            cpu.ymm[1][0] = (i as f64 - 63.5).to_bits();
            let mut expected = cpu.clone();
            expected.ymm[0][0] = expected.ymm[15][0];
            assert_eq!(sin(&mut expected), 0);
            assert_eq!(atan2(&mut expected), 0);
            assert!(expr.execute(&mut cpu, 1, 3));
            assert_eq!(cpu, expected);
        }
    }
}
