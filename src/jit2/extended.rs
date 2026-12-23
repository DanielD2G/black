//! Extensions share the region register file and fault/exit protocol. BMI,
//! LZCNT, POPCNT and MOVBE use the integer selector, including VEX encodings.
use super::{Cpu, Emit, ExitKind, Instruction, M, OpKind as Op, R, gpr};
use std::mem::offset_of;

mod arithmetic;
pub(super) mod cold;
mod control;
mod vector;
mod x87;

fn rr(op: u32, d: u32, a: u32, b: u32) -> u32 {
    op | b << 16 | a << 5 | d
}

// Branch around an ordinary exit. CBZ/TBZ preserve guest NZCV even on retry.
fn guard(e: &mut Emit, success: u32) {
    // x87 needs several guards with exactly the same pre-instruction state.
    // Branch back to the first unconditional retry instead of publishing a
    // separate cold stub for every condition. TBZ has the shorter range.
    if let Some(exit) = e.exits.last()
        && exit.kind == ExitKind::Bail(e.ip)
        && exit.completed == e.count as u64
        && e.words[exit.word] == 0x14000000
        && e.words.len() - exit.word <= 8192
    {
        let mask = if success & (1 << 25) != 0 {
            0x3fff
        } else {
            0x7ffff
        };
        let delta = (exit.word.wrapping_sub(e.words.len()) as u32) & mask;
        e.emit((success ^ (1 << 24)) | delta << 5);
        return;
    }
    e.emit(success | 2 << 5);
    e.exit(ExitKind::Bail(e.ip), None);
}

fn same_page(e: &mut Emit, a: u32, b: u32) {
    e.emit(rr(0xca000000, 16, a, b));
    e.emit(0xd34cfe10); // lsr x16,x16,#12
    guard(e, 0xb4000010);
}

fn mem(e: &mut Emit, bytes: usize, reg: u32, va: u32, store: bool) {
    let op = match bytes {
        1 => 0x38206800,
        2 => 0x78206800,
        4 => 0xb8206800,
        8 => 0xf8206800,
        _ => unreachable!(),
    };
    e.fault(rr(op | u32::from(!store) << 22, reg, 27, va));
}

fn write(e: &mut Emit, r: R, s: u32) {
    let d = gpr(r);
    match r.size() {
        2 => e.emit(0xb3403c00 | s << 5 | d),
        4 => e.emit(0x2a0003e0 | s << 16 | d),
        _ => e.mov(d, s),
    }
}

pub(super) fn uses_snapshot(i: &Instruction) -> bool {
    cold::supports(i)
}

pub(super) fn emit(e: &mut Emit, i: &Instruction, live: u32) -> bool {
    match i.mnemonic() {
        M::Mov
            if i.op0_register().is_segment_register() || i.op1_register().is_segment_register() =>
        {
            control::segment(e, i)
        }
        M::Stmxcsr | M::Vstmxcsr | M::Ldmxcsr | M::Vldmxcsr => control::mxcsr(e, i),
        M::Leave | M::Enter => control::frame(e, i),
        M::Pushf | M::Pushfq | M::Popf | M::Popfq | M::Lahf | M::Sahf => control::flags(e, i),
        M::Movq | M::Movd if i.op0_register().is_mm() || i.op1_register().is_mm() => x87::mmx(e, i),
        M::Xlatb => {
            e.emit(0x53001d00); // uxtb w0,w8
            e.emit(if i.memory_base() == R::EBX {
                0x0b000160
            } else {
                0x8b000160
            });
            if matches!(i.segment_prefix(), R::FS | R::GS) {
                let base = if i.segment_prefix() == R::FS {
                    offset_of!(Cpu, fs)
                } else {
                    offset_of!(Cpu, gs)
                };
                e.emit(0xf9400381 | (base as u32 / 8) << 10);
                e.emit(0x8b010000);
            }
            mem(e, 1, 1, 0, false);
            e.emit(0xb3401c28);
        }
        M::Wait
        | M::Fnstcw
        | M::Fnstsw
        | M::Fnclex
        | M::Fprem
        | M::Fldcw
        | M::Fxsave
        | M::Fxsave64
        | M::Fcom
        | M::Fcomi
        | M::Fcomip
        | M::Fucomi
        | M::Fucomip
        | M::Fiadd
        | M::Fisub
        | M::Fisubr
        | M::Fimul
        | M::Fidiv
        | M::Fidivr
        | M::Ficom
        | M::Fnstenv
        | M::Ficomp => return x87::precise(e, i),
        M::Emms | M::Femms => x87::mmx(e, i),
        M::Ffree | M::Fincstp | M::Fdecstp | M::Fnop => x87::stack_op(e, i),
        M::Movmskps | M::Movmskpd | M::Pmovmskb if i.op1_register().is_xmm() => {
            vector::movemask(e, i)
        }
        M::Blendvps | M::Blendvpd | M::Pblendvb => vector::blend(e, i),
        M::Pabsb | M::Pabsw | M::Pabsd if i.op0_register().is_xmm() => vector::abs(e, i),
        M::Psllw | M::Pslld | M::Psllq | M::Psrlw | M::Psrld | M::Psrlq | M::Psraw | M::Psrad
            if i.op0_register().is_xmm() && i.op1_kind() != Op::Immediate8 =>
        {
            vector::shift(e, i)
        }
        M::Pextrb | M::Pextrw | M::Pextrd | M::Pextrq | M::Extractps
            if i.op1_register().is_xmm() =>
        {
            vector::element(e, i, false)
        }
        M::Pinsrb | M::Pinsrw | M::Pinsrd | M::Pinsrq if i.op0_register().is_xmm() => {
            vector::element(e, i, true)
        }
        M::Pmaddubsw | M::Pmulhrsw | M::Psignb | M::Psignw | M::Psignd
            if i.op0_register().is_xmm() =>
        {
            arithmetic::packed(e, i)
        }
        M::Cld | M::Std => {
            let slot = ((offset_of!(Cpu, user_flags) / 8) as u32) << 10;
            e.emit(0xf9400380 | slot);
            e.imm(1, Cpu::DF);
            e.emit(if i.mnemonic() == M::Cld {
                0x8a210000
            } else {
                0xaa010000
            });
            e.emit(0xf9000380 | slot);
        }
        M::Fld
        | M::Fld1
        | M::Fldz
        | M::Fild
        | M::Fst
        | M::Fstp
        | M::Fist
        | M::Fistp
        | M::Fisttp
        | M::Fadd
        | M::Faddp
        | M::Fmul
        | M::Fmulp
        | M::Fsub
        | M::Fsubp
        | M::Fsubr
        | M::Fsubrp
        | M::Fdiv
        | M::Fdivp
        | M::Fdivr
        | M::Fdivrp => return x87::emit(e, i),
        M::Cpuid => control::cpuid(e),
        M::Xgetbv => super::service::xgetbv(e, i),
        M::Pause => {
            // Preserve the linked fall-through when there is no peer to run.
            e.emit(0xd503203f);
            e.emit(0x39400380 | (offset_of!(Cpu, pause_switch) as u32) << 10);
            let skip = e.words.len();
            e.emit(0x34000000);
            e.imm(0, 4);
            e.emit(0xf9000380 | ((offset_of!(Cpu, trap) / 8) as u32) << 10);
            #[cfg(test)]
            if super::memory::in_vm() {
                e.steps(1);
            }
            e.imm(0, i.next_ip());
            e.emit(0xf94007e1);
            e.emit(0xd61f0020);
            let delta = e.words.len() - skip;
            e.words[skip] |= (delta as u32) << 5;
        }
        M::Prefetch
        | M::Prefetchw
        | M::Prefetchwt1
        | M::Prefetchnta
        | M::Prefetcht0
        | M::Prefetcht1
        | M::Prefetcht2
        | M::Endbr64 => {}
        M::Rdsspq | M::Rdsspd => {} // CPUID does not expose shadow stacks.
        M::Aesenc | M::Aesenclast | M::Aesdec | M::Aesdeclast | M::Aesimc => {
            if !std::arch::is_aarch64_feature_detected!("aes") {
                return false;
            }
            let d = 16 + i.op0_register().number() as u32;
            let src = if i.op1_kind() == Op::Memory {
                e.addr(i, 0);
                e.emit(0x92400c01);
                guard(e, 0xb4000001);
                e.fault(0x3ce06b61);
                1
            } else {
                16 + i.op1_register().number() as u32
            };
            if i.mnemonic() == M::Aesimc {
                e.emit(0x4e287800 | src << 5 | d);
            } else {
                // AES-NI adds its key after the round. Use a zero ARM key
                // and a temporary so an aliased key stays intact until EOR.
                e.emit(rr(0x4ea01c00, 0, d, d));
                e.emit(0x4f00e402);
                e.emit(if matches!(i.mnemonic(), M::Aesenc | M::Aesenclast) {
                    0x4e284840
                } else {
                    0x4e285840
                });
                match i.mnemonic() {
                    M::Aesenc => e.emit(0x4e286800),
                    M::Aesdec => e.emit(0x4e287800),
                    _ => (),
                }
                e.emit(rr(0x6e201c00, d, 0, src));
            }
        }
        M::Sfence => e.emit(0xd5033abf),
        M::Lfence => e.emit(0xd50339bf),
        M::Mfence => e.emit(0xd5033bbf),
        M::Movntps | M::Movntdq | M::Movntpd | M::Vmovntps | M::Vmovntdq | M::Vmovntpd => {
            e.addr(i, 0);
            let vector = i.op1_register();
            let mask = vector.size() as u64 - 1;
            e.imm(1, mask);
            e.emit(0x8a010001);
            guard(e, 0xb4000001);
            vector::moves(e, i);
        }
        _ if cold::supports(i) => return cold::packed(e, i),
        _ if i.encoding() == iced_x86::EncodingKind::VEX => return vector::emit(e, i, live),
        _ => return false,
    }
    true
}
