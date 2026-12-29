use super::vector::*;
use super::*;
use crate::jit2::sse;
use iced_x86::Code;

fn simple(m: M) -> Option<u32> {
    Some(match m {
        M::Vaddps => 0x4e20d400,
        M::Vaddpd => 0x4e60d400,
        M::Vsubps => 0x4ea0d400,
        M::Vsubpd => 0x4ee0d400,
        M::Vmulps => 0x6e20dc00,
        M::Vmulpd => 0x6e60dc00,
        M::Vdivps => 0x6e20fc00,
        M::Vdivpd => 0x6e60fc00,
        M::Vhaddps => 0x6e20d400,
        M::Vhaddpd => 0x6e60d400,
        M::Vandps | M::Vandpd | M::Vpand => 0x4e201c00,
        M::Vorps | M::Vorpd | M::Vpor => 0x4ea01c00,
        M::Vxorps | M::Vxorpd | M::Vpxor => 0x6e201c00,
        M::Vpaddb => 0x4e208400,
        M::Vpaddw => 0x4e608400,
        M::Vpaddd => 0x4ea08400,
        M::Vpaddq => 0x4ee08400,
        M::Vpsubb => 0x6e208400,
        M::Vpsubw => 0x6e608400,
        M::Vpsubd => 0x6ea08400,
        M::Vpsubq => 0x6ee08400,
        M::Vpaddsb => 0x4e200c00,
        M::Vpaddsw => 0x4e600c00,
        M::Vpaddusb => 0x6e200c00,
        M::Vpaddusw => 0x6e600c00,
        M::Vpsubsb => 0x4e202c00,
        M::Vpsubsw => 0x4e602c00,
        M::Vpsubusb => 0x6e202c00,
        M::Vpsubusw => 0x6e602c00,
        M::Vpmullw => 0x4e609c00,
        M::Vpmulld => 0x4ea09c00,
        M::Vpavgb => 0x6e201400,
        M::Vpavgw => 0x6e601400,
        M::Vpminsb => 0x4e206c00,
        M::Vpminsw => 0x4e606c00,
        M::Vpminsd => 0x4ea06c00,
        M::Vpminub => 0x6e206c00,
        M::Vpminuw => 0x6e606c00,
        M::Vpminud => 0x6ea06c00,
        M::Vpmaxsb => 0x4e206400,
        M::Vpmaxsw => 0x4e606400,
        M::Vpmaxsd => 0x4ea06400,
        M::Vpmaxub => 0x6e206400,
        M::Vpmaxuw => 0x6e606400,
        M::Vpmaxud => 0x6ea06400,
        M::Vpcmpeqb => 0x6e208c00,
        M::Vpcmpeqw => 0x6e608c00,
        M::Vpcmpeqd => 0x6ea08c00,
        M::Vpcmpeqq => 0x6ee08c00,
        M::Vpcmpgtb => 0x4e203400,
        M::Vpcmpgtw => 0x4e603400,
        M::Vpcmpgtd => 0x4ea03400,
        M::Vpcmpgtq => 0x4ee03400,
        M::Vpunpcklbw => 0x4e003800,
        M::Vpunpcklwd => 0x4e403800,
        M::Vpunpckldq | M::Vunpcklps => 0x4e803800,
        M::Vpunpcklqdq | M::Vunpcklpd => 0x4ec03800,
        M::Vpunpckhbw => 0x4e007800,
        M::Vpunpckhwd => 0x4e407800,
        M::Vpunpckhdq | M::Vunpckhps => 0x4e807800,
        M::Vpunpckhqdq | M::Vunpckhpd => 0x4ec07800,
        _ => return None,
    })
}

// Reuse the SSE lane operations after resolving VEX operands. These codes
// supply only the mnemonic, never an address or a register assignment.
fn legacy(m: M) -> Option<Code> {
    Some(match m {
        M::Vaddss => Code::Addss_xmm_xmmm32,
        M::Vaddsd => Code::Addsd_xmm_xmmm64,
        M::Vsubss => Code::Subss_xmm_xmmm32,
        M::Vsubsd => Code::Subsd_xmm_xmmm64,
        M::Vmulss => Code::Mulss_xmm_xmmm32,
        M::Vmulsd => Code::Mulsd_xmm_xmmm64,
        M::Vdivss => Code::Divss_xmm_xmmm32,
        M::Vdivsd => Code::Divsd_xmm_xmmm64,
        M::Vsqrtss => Code::Sqrtss_xmm_xmmm32,
        M::Vsqrtsd => Code::Sqrtsd_xmm_xmmm64,
        M::Vminss => Code::Minss_xmm_xmmm32,
        M::Vminsd => Code::Minsd_xmm_xmmm64,
        M::Vminps => Code::Minps_xmm_xmmm128,
        M::Vminpd => Code::Minpd_xmm_xmmm128,
        M::Vmaxss => Code::Maxss_xmm_xmmm32,
        M::Vmaxsd => Code::Maxsd_xmm_xmmm64,
        M::Vmaxps => Code::Maxps_xmm_xmmm128,
        M::Vmaxpd => Code::Maxpd_xmm_xmmm128,
        M::Vcvtsd2ss => Code::Cvtsd2ss_xmm_xmmm64,
        M::Vcvtss2sd => Code::Cvtss2sd_xmm_xmmm32,
        M::Vcvtdq2ps => Code::Cvtdq2ps_xmm_xmmm128,
        M::Vcvtps2dq => Code::Cvtps2dq_xmm_xmmm128,
        M::Vcvttps2dq => Code::Cvttps2dq_xmm_xmmm128,
        M::Vcvtdq2pd => Code::Cvtdq2pd_xmm_xmmm64,
        M::Vcvtps2pd => Code::Cvtps2pd_xmm_xmmm64,
        M::Vcvtpd2ps => Code::Cvtpd2ps_xmm_xmmm128,
        M::Vcvtpd2dq => Code::Cvtpd2dq_xmm_xmmm128,
        M::Vcvttpd2dq => Code::Cvttpd2dq_xmm_xmmm128,
        M::Vroundps => Code::Roundps_xmm_xmmm128_imm8,
        M::Vroundpd => Code::Roundpd_xmm_xmmm128_imm8,
        M::Vroundss => Code::Roundss_xmm_xmmm32_imm8,
        M::Vroundsd => Code::Roundsd_xmm_xmmm64_imm8,
        M::Vcomiss => Code::Comiss_xmm_xmmm32,
        M::Vcomisd => Code::Comisd_xmm_xmmm64,
        M::Vucomiss => Code::Ucomiss_xmm_xmmm32,
        M::Vucomisd => Code::Ucomisd_xmm_xmmm64,
        M::Vcmpps => Code::Cmpps_xmm_xmmm128_imm8,
        M::Vcmppd => Code::Cmppd_xmm_xmmm128_imm8,
        M::Vcmpss => Code::Cmpss_xmm_xmmm32_imm8,
        M::Vcmpsd => Code::Cmpsd_xmm_xmmm64_imm8,
        M::Vmovsldup => Code::Movsldup_xmm_xmmm128,
        M::Vmovshdup => Code::Movshdup_xmm_xmmm128,
        M::Vrcpps => Code::Rcpps_xmm_xmmm128,
        M::Vrsqrtps => Code::Rsqrtps_xmm_xmmm128,
        M::Vandnps => Code::Andnps_xmm_xmmm128,
        M::Vandnpd => Code::Andnpd_xmm_xmmm128,
        M::Vpandn => Code::Pandn_xmm_xmmm128,
        M::Vpmulhw => Code::Pmulhw_xmm_xmmm128,
        M::Vpmulhuw => Code::Pmulhuw_xmm_xmmm128,
        M::Vpmaddwd => Code::Pmaddwd_xmm_xmmm128,
        M::Vpmuldq => Code::Pmuldq_xmm_xmmm128,
        M::Vpmuludq => Code::Pmuludq_xmm_xmmm128,
        M::Vpacksswb => Code::Packsswb_xmm_xmmm128,
        M::Vpackssdw => Code::Packssdw_xmm_xmmm128,
        M::Vpackuswb => Code::Packuswb_xmm_xmmm128,
        M::Vpackusdw => Code::Packusdw_xmm_xmmm128,
        M::Vshufps => Code::Shufps_xmm_xmmm128_imm8,
        M::Vshufpd => Code::Shufpd_xmm_xmmm128_imm8,
        M::Vpshufd => Code::Pshufd_xmm_xmmm128_imm8,
        M::Vpshufb => Code::Pshufb_xmm_xmmm128,
        M::Vpshuflw => Code::Pshuflw_xmm_xmmm128_imm8,
        M::Vpshufhw => Code::Pshufhw_xmm_xmmm128_imm8,
        M::Vpmovsxbw => Code::Pmovsxbw_xmm_xmmm64,
        M::Vpmovsxbd => Code::Pmovsxbd_xmm_xmmm32,
        M::Vpmovsxbq => Code::Pmovsxbq_xmm_xmmm16,
        M::Vpmovsxwd => Code::Pmovsxwd_xmm_xmmm64,
        M::Vpmovsxwq => Code::Pmovsxwq_xmm_xmmm32,
        M::Vpmovsxdq => Code::Pmovsxdq_xmm_xmmm64,
        M::Vpmovzxbw => Code::Pmovzxbw_xmm_xmmm64,
        M::Vpmovzxbd => Code::Pmovzxbd_xmm_xmmm32,
        M::Vpmovzxbq => Code::Pmovzxbq_xmm_xmmm16,
        M::Vpmovzxwd => Code::Pmovzxwd_xmm_xmmm64,
        M::Vpmovzxwq => Code::Pmovzxwq_xmm_xmmm32,
        M::Vpmovzxdq => Code::Pmovzxdq_xmm_xmmm64,
        _ => return None,
    })
}

pub(super) fn arithmetic(e: &mut Emit, i: &Instruction, live: u32) -> bool {
    let m = i.mnemonic();
    let d = i.op0_register();
    if let Some(op) = simple(m) {
        let a = i.op1_register();
        let cached = d.is_ymm().then(|| forwarded(e, a)).flatten();
        let [b, bh] = source(e, i, 2);
        e.emit(rr(op, lo(d), lo(a), b));
        if d.is_ymm() {
            // source() uses v4 and v5 for a memory operand and v5 for a
            // register. Keep only scratch values unaffected by this load.
            let ah = cached
                .filter(|v| matches!(v, 0..=3|6..=7))
                .unwrap_or_else(|| high(e, a, 6));
            e.emit(rr(op, 6, ah, bh));
            save(e, d, 6);
        } else {
            clear(e, d);
        }
        return true;
    }
    if matches!(m, M::Vsqrtps | M::Vsqrtpd) {
        let src = source(e, i, 1);
        let op = 0x6ea1f800 | u32::from(m == M::Vsqrtpd) << 22;
        e.emit(op | src[0] << 5 | lo(d));
        if d.is_ymm() {
            e.emit(op | src[1] << 5 | 6);
            save(e, d, 6);
        } else {
            clear(e, d);
        }
        return true;
    }
    let Some(code) = legacy(m) else {
        return fused(e, i);
    };
    if matches!(m, M::Vcmpps | M::Vcmppd | M::Vcmpss | M::Vcmpsd) && i.immediate8() & 8 != 0 {
        compare_high(e, i);
        return true;
    }
    let mut op = *i;
    op.set_code(code);
    let last = i.op_count() - 1;
    let k = last - u32::from(i.op_kind(last) == Op::Immediate8);
    let mut src = source(e, i, k);
    if matches!(m, M::Vcomiss | M::Vcomisd | M::Vucomiss | M::Vucomisd) {
        return sse::binary(e, &op, lo(d), src[0], live);
    }
    let a = i.op1_register();
    if d.is_ymm() && k == 1 && !a.is_ymm() && (a.is_xmm() || i.memory_size().size() != 32) {
        // Widening: each destination half consumes half of the narrow source.
        let bytes = if i.op1_kind() == Op::Memory {
            i.memory_size().size()
        } else {
            match m {
                M::Vpmovsxbq | M::Vpmovzxbq => 4,
                M::Vpmovsxbd | M::Vpmovzxbd | M::Vpmovsxwq | M::Vpmovzxwq => 8,
                _ => 16,
            }
        };
        e.emit(rr(0x6e000000 | (bytes as u32) << 10, 5, src[0], src[0]));
        src[1] = 5;
    }
    if d.is_xmm() && (a.is_ymm() || i.op1_kind() == Op::Memory && i.memory_size().size() == 32) {
        // Narrowing: the SSE operation produces two dwords per half.
        if !sse::binary(e, &op, 6, src[1], live) || !sse::binary(e, &op, lo(d), src[0], live) {
            return false;
        }
        insert(e, 8, lo(d), 1, 6, 0);
        clear(e, d);
        return true;
    }
    for (n, &input) in src.iter().take(1 + usize::from(d.is_ymm())).enumerate() {
        let mut s = input;
        let out = if n == 0 { lo(d) } else { 6 };
        if k == 2 {
            if n == 0 {
                if out == s && a != d {
                    copy(e, 4, s);
                    s = 4;
                }
                copy(e, out, lo(a));
                e.zeros.copied(out, lo(a));
            } else {
                high(e, a, out);
                if m == M::Vshufpd {
                    op.set_immediate8(i.immediate8() >> 2);
                }
            }
        }
        if !sse::binary(e, &op, out, s, live) {
            return false;
        }
        if n == 1 {
            save(e, d, out);
        }
    }
    if d.is_xmm() {
        clear(e, d);
    }
    true
}

#[derive(Clone, Copy)]
enum Sign {
    Add,
    Sub,
    NegAdd,
    NegSub,
    AddSub,
    SubAdd,
}

fn fused(e: &mut Emit, i: &Instruction) -> bool {
    use Sign::*;
    // Operand order also determines the choice of NaN payload on ARM.
    let (order, sign, scalar, double) = match i.mnemonic() {
        M::Vfmadd132ps => ([0, 2, 1], Add, false, false),
        M::Vfmadd132pd => ([0, 2, 1], Add, false, true),
        M::Vfmadd132ss => ([0, 2, 1], Add, true, false),
        M::Vfmadd132sd => ([0, 2, 1], Add, true, true),
        M::Vfmadd213ps => ([1, 0, 2], Add, false, false),
        M::Vfmadd213pd => ([1, 0, 2], Add, false, true),
        M::Vfmadd213ss => ([1, 0, 2], Add, true, false),
        M::Vfmadd213sd => ([1, 0, 2], Add, true, true),
        M::Vfmadd231ps => ([1, 2, 0], Add, false, false),
        M::Vfmadd231pd => ([1, 2, 0], Add, false, true),
        M::Vfmadd231ss => ([1, 2, 0], Add, true, false),
        M::Vfmadd231sd => ([1, 2, 0], Add, true, true),
        M::Vfmsub132ps => ([0, 2, 1], Sub, false, false),
        M::Vfmsub132pd => ([0, 2, 1], Sub, false, true),
        M::Vfmsub132ss => ([0, 2, 1], Sub, true, false),
        M::Vfmsub132sd => ([0, 2, 1], Sub, true, true),
        M::Vfmsub213ps => ([1, 0, 2], Sub, false, false),
        M::Vfmsub213pd => ([1, 0, 2], Sub, false, true),
        M::Vfmsub213ss => ([1, 0, 2], Sub, true, false),
        M::Vfmsub213sd => ([1, 0, 2], Sub, true, true),
        M::Vfmsub231ps => ([1, 2, 0], Sub, false, false),
        M::Vfmsub231pd => ([1, 2, 0], Sub, false, true),
        M::Vfmsub231ss => ([1, 2, 0], Sub, true, false),
        M::Vfmsub231sd => ([1, 2, 0], Sub, true, true),
        M::Vfnmadd132ps => ([0, 2, 1], NegAdd, false, false),
        M::Vfnmadd132pd => ([0, 2, 1], NegAdd, false, true),
        M::Vfnmadd132ss => ([0, 2, 1], NegAdd, true, false),
        M::Vfnmadd132sd => ([0, 2, 1], NegAdd, true, true),
        M::Vfnmadd213ps => ([1, 0, 2], NegAdd, false, false),
        M::Vfnmadd213pd => ([1, 0, 2], NegAdd, false, true),
        M::Vfnmadd213ss => ([1, 0, 2], NegAdd, true, false),
        M::Vfnmadd213sd => ([1, 0, 2], NegAdd, true, true),
        M::Vfnmadd231ps => ([1, 2, 0], NegAdd, false, false),
        M::Vfnmadd231pd => ([1, 2, 0], NegAdd, false, true),
        M::Vfnmadd231ss => ([1, 2, 0], NegAdd, true, false),
        M::Vfnmadd231sd => ([1, 2, 0], NegAdd, true, true),
        M::Vfnmsub132ps => ([0, 2, 1], NegSub, false, false),
        M::Vfnmsub132pd => ([0, 2, 1], NegSub, false, true),
        M::Vfnmsub132ss => ([0, 2, 1], NegSub, true, false),
        M::Vfnmsub132sd => ([0, 2, 1], NegSub, true, true),
        M::Vfnmsub213ps => ([1, 0, 2], NegSub, false, false),
        M::Vfnmsub213pd => ([1, 0, 2], NegSub, false, true),
        M::Vfnmsub213ss => ([1, 0, 2], NegSub, true, false),
        M::Vfnmsub213sd => ([1, 0, 2], NegSub, true, true),
        M::Vfnmsub231ps => ([1, 2, 0], NegSub, false, false),
        M::Vfnmsub231pd => ([1, 2, 0], NegSub, false, true),
        M::Vfnmsub231ss => ([1, 2, 0], NegSub, true, false),
        M::Vfnmsub231sd => ([1, 2, 0], NegSub, true, true),
        M::Vfmaddsub132ps => ([0, 2, 1], AddSub, false, false),
        M::Vfmaddsub132pd => ([0, 2, 1], AddSub, false, true),
        M::Vfmaddsub213ps => ([1, 0, 2], AddSub, false, false),
        M::Vfmaddsub213pd => ([1, 0, 2], AddSub, false, true),
        M::Vfmaddsub231ps => ([1, 2, 0], AddSub, false, false),
        M::Vfmaddsub231pd => ([1, 2, 0], AddSub, false, true),
        M::Vfmsubadd132ps => ([0, 2, 1], SubAdd, false, false),
        M::Vfmsubadd132pd => ([0, 2, 1], SubAdd, false, true),
        M::Vfmsubadd213ps => ([1, 0, 2], SubAdd, false, false),
        M::Vfmsubadd213pd => ([1, 0, 2], SubAdd, false, true),
        M::Vfmsubadd231ps => ([1, 2, 0], SubAdd, false, false),
        M::Vfmsubadd231pd => ([1, 2, 0], SubAdd, false, true),
        _ => return false,
    };
    let (d, a) = (i.op0_register(), i.op1_register());
    let b = source(e, i, 2);
    let precision = u32::from(double) << 22;
    for (n, &input) in b.iter().take(1 + usize::from(d.is_ymm())).enumerate() {
        let args = if n == 0 {
            [lo(d), lo(a), input]
        } else {
            [high(e, d, 6), high(e, a, 7), input]
        };
        let [x, y, z] = order.map(|k: usize| args[k]);
        if scalar {
            let op = match sign {
                Add => 0x1f000000,
                Sub => 0x1f208000,
                NegAdd => 0x1f008000,
                NegSub => 0x1f200000,
                _ => unreachable!(),
            };
            e.emit(rr(op | precision | z << 10, 0, x, y));
            insert(e, if double { 8 } else { 4 }, lo(d), 0, 0, 0);
        } else {
            // Negating the addend must not clobber either multiplicand.
            let out = if z == args[0] && (matches!(sign, Add | NegAdd) || (z != x && z != y)) {
                z
            } else {
                0
            };
            match sign {
                Add | NegAdd => copy(e, out, z),
                Sub | NegSub => e.emit(0x6ea0f800 | precision | z << 5 | out),
                AddSub | SubAdd => {
                    e.emit(0x4f046403);
                    if double {
                        e.emit(0x5f605463);
                        if matches!(sign, SubAdd) {
                            e.emit(0x6e034063);
                        }
                    } else {
                        e.emit(if matches!(sign, AddSub) {
                            0x6f600463
                        } else {
                            0x4f605463
                        });
                    }
                    e.emit(rr(0x6e201c00, out, z, 3));
                }
            }
            let neg = u32::from(matches!(sign, NegAdd | NegSub)) << 23;
            e.emit(rr(0x4e20cc00 | precision | neg, out, x, y));
            if n == 0 {
                copy(e, lo(d), out);
            } else {
                save(e, d, out);
            }
        }
    }
    if d.is_xmm() {
        clear(e, d);
    }
    true
}

// Predicates 8..15 do not have a legacy SSE equivalent. The signaling bit
// has no effect on the mask for Black's masked SIMD exceptions.
fn compare_high(e: &mut Emit, i: &Instruction) {
    let m = i.mnemonic();
    let pred = i.immediate8() & 15;
    let scalar = matches!(m, M::Vcmpss | M::Vcmpsd);
    let double = matches!(m, M::Vcmpsd | M::Vcmppd);
    let shape = u32::from(scalar) << 28 | u32::from(double) << 22;
    let (d, a) = (i.op0_register(), i.op1_register());
    let [b, h] = source(e, i, 2);
    for n in 0..=u32::from(d.is_ymm()) {
        let (x, y) = if n == 0 {
            (lo(a), b)
        } else {
            (high(e, a, 6), h)
        };
        match pred {
            8 | 12 => {
                e.emit(rr(0x6ea0e400 | shape, 1, x, y));
                e.emit(rr(0x6ea0e400 | shape, 2, y, x));
                e.emit(rr(0x4ea01c00, 1, 1, 2));
            }
            9 | 13 => e.emit(rr(0x6e20e400 | shape, 1, x, y)),
            10 | 14 => e.emit(rr(0x6ea0e400 | shape, 1, x, y)),
            11 => e.emit(0x4f00e401),
            15 => e.emit(0x4f07e7e1),
            _ => unreachable!(),
        }
        if pred <= 10 {
            e.emit(0x6e205821);
        }
        if scalar {
            copy(e, lo(d), x);
            insert(e, if double { 8 } else { 4 }, lo(d), 0, 1, 0);
        } else if n == 0 {
            copy(e, lo(d), 1);
        } else {
            save(e, d, 1);
        }
    }
    if d.is_xmm() {
        clear(e, d);
    }
}

// Each half takes independent inputs in v0 and v1. Narrowing is delayed
// until the pairwise sum so that PMADDUBSW saturates only its final result.
pub(super) fn packed(e: &mut Emit, i: &Instruction) {
    let d = i.op0_register();
    let k = i.op_count() - 1;
    let a = i.op_register(k - 1);
    let [b, bh] = source(e, i, k);
    for upper in [false, true] {
        if upper {
            if !d.is_ymm() {
                break;
            }
            high(e, a, 0);
            copy(e, 1, bh);
        } else {
            copy(e, 0, lo(a));
            copy(e, 1, b);
        }
        let ops: &[u32] = match i.mnemonic() {
            M::Pmaddubsw | M::Vpmaddubsw => &[
                0x2f08a402, 0x0f08a423, 0x4e639c42, 0x4e602842, 0x6f08a400, 0x4f08a421, 0x4e619c00,
                0x4e602800, 0x0e614842, 0x4e614802,
            ],
            M::Pmulhrsw | M::Vpmulhrsw => &[0x0e61c002, 0x4e61c003, 0x0f118c42, 0x4f118c62],
            M::Vpsllvd => &[0x4f010402, 0x6ea26c21, 0x6ea14402],
            M::Vpsrlvd => &[0x4f010402, 0x6ea26c21, 0x6ea0b821, 0x6ea14402],
            M::Vpsravd => &[0x4f010402, 0x6ea26c21, 0x6ea0b821, 0x4ea14402],
            M::Vpsllvq => &[0x6f7a0422, 0x4ee09842, 0x6ee14400, 0x4e201c42],
            M::Vpsrlvq => &[0x6f7a0422, 0x4ee09842, 0x6ee0b821, 0x6ee14400, 0x4e201c42],
            m => {
                let lane = match m {
                    M::Psignb | M::Vpsignb => 0,
                    M::Psignw | M::Vpsignw => 1,
                    _ => 2,
                };
                for op in [0x4e208822, 0x4e20a823, 0x6e228462, 0x4e229c02] {
                    e.emit(op | lane << 22);
                }
                &[]
            }
        };
        for &op in ops {
            e.emit(op);
        }
        if upper {
            save(e, d, 2);
        } else {
            copy(e, lo(d), 2);
        }
    }
    if k == 2 && d.is_xmm() {
        clear(e, d);
    }
}
