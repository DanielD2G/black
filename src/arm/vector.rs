mod convert;
mod crypto;
mod dot;
mod fused;
mod gather;
mod ifma;
mod immediate;
mod lanes;
mod masked;
mod packed;
mod permute;
pub(crate) mod reciprocal;
mod scalar;
mod sha512;
mod sse4a;
mod stream;
mod strings;
mod test_bits;
mod vnni;
use super::*;
use iced_x86::EncodingKind;
use strings::Length;

fn reg(r: R) -> Result<u32> {
    if !(r.is_xmm() || r.is_ymm()) || r.number() >= 16 {
        return Err("unsupported vector register".into());
    }
    Ok(13 + r.number() as u32 * 2)
}

impl Emit {
    fn scalar_store_word(i: &Instruction, double: bool, v: u32) -> Result<u32> {
        Self::lane_store_word(i.op0_register(), double, v)
    }
    fn lane_store_word(r: R, double: bool, v: u32) -> Result<u32> {
        let idx = reg(r)?;
        Ok(if double {
            0xfd000000 | (idx << 11) | v
        } else {
            0xbd000000 | (idx << 12) | v
        })
    }
    fn scalar_store(&mut self, i: &Instruction, double: bool, v: u32) -> Result<()> {
        self.emit(Self::scalar_store_word(i, double, v)?);
        Ok(())
    }
    fn conversion_store(&mut self, i: &Instruction, double: bool) -> Result<()> {
        if i.encoding() == EncodingKind::Legacy {
            return self.scalar_store(i, double, 0);
        }
        self.vload(i, 1, 1, 0, 16)?;
        self.emit(if double { 0x6e080401 } else { 0x6e040401 });
        self.vstore(i, 1, 0, 16)
    }
    fn vector_mem(&mut self, i: &Instruction, size: usize, write: bool) -> Result<()> {
        self.checked_vector_mem(i, size, write, false)
    }
    fn checked_vector_mem(
        &mut self,
        i: &Instruction,
        size: usize,
        write: bool,
        aligned: bool,
    ) -> Result<()> {
        if i.memory_size().size() != size {
            return Err("vector width mismatch".into());
        }
        self.address(i, true)?;
        if aligned {
            self.alignment(size);
        }
        // Q loads use the indexed form. Pair and broadcast instructions
        // require a base register, as do the separate halves of a YMM operand.
        if size != 16 {
            self.pointer();
        }
        self.wrote |= write;
        Ok(())
    }
    fn vload(&mut self, i: &Instruction, k: u32, v: u32, half: u32, size: usize) -> Result<()> {
        if i.op_kind(k) == Op::Memory {
            if half == 0 && matches!(size, 8 | 16) {
                let op = if size == 8 { 0xfc606800 } else { 0x3ce06800 };
                return self.scalar_read(i, size, op | v);
            }
            self.vector_mem(i, size, false)?;
            self.load_half(size, half, v)
        } else {
            let index = reg(i.op_register(k))? + half;
            self.emit(0x3dc00000 | (index << 10) | v)
        }
        Ok(())
    }
    fn load_half(&mut self, size: usize, half: u32, v: u32) {
        if size == 16 {
            self.indexed(0x3ce06800 | v);
            return;
        }
        // Some AVX operations publish the low result before computing the high
        // one. Touch the final byte first so a page fault leaves both intact.
        if size == 32 && half == 0 {
            self.access(0x39407dbf);
        }
        self.access(0x3dc001a0 | (half << 10) | v);
    }
    fn vstore(&mut self, i: &Instruction, v: u32, half: u32, size: usize) -> Result<()> {
        if i.op0_kind() == Op::Memory {
            if i.memory_size().size() != size {
                return Err("vector width mismatch".into());
            }
            self.address(i, true)?;
            if size == 32 {
                if half == 0 {
                    self.probe(32, true);
                } else {
                    self.pointer();
                }
                self.access(0x3d8001a0 | (half << 10) | v);
            } else {
                self.indexed(if size == 8 { 0xfc206800 } else { 0x3ca06800 } | v);
            }
            self.wrote = true;
        } else {
            let index = reg(i.op0_register())? + half;
            self.emit(0x3d800000 | (index << 10) | v);
            if size <= 16 && i.encoding() == EncodingKind::VEX {
                self.emit(0x4f00e403);
                self.emit(0x3d800003 | ((index + 1) << 10));
            }
        }
        Ok(())
    }
    fn scalar_source(&mut self, i: &Instruction, k: u32, v: u32, double: bool) -> Result<()> {
        if i.op_kind(k) == Op::Memory {
            let (size, op) = if double {
                (8, 0xfc606800)
            } else {
                (4, 0xbc606800)
            };
            self.scalar_read(i, size, op | v)
        } else {
            self.vload(i, k, v, 0, 16)
        }
    }
    fn packed_source(&mut self, i: &Instruction) -> Result<usize> {
        let input = if i.op1_kind() == Op::Memory {
            i.memory_size().size()
        } else {
            i.op1_register().size()
        };
        match input {
            16 => self.vload(i, 1, 0, 0, 16)?,
            32 if i.op1_kind() == Op::Memory => {
                self.vector_mem(i, 32, false)?;
                self.access(0xad4005a0);
            }
            32 => self.emit(0xad400400 | (reg(i.op1_register())? << 15)),
            _ => return Err("packed source width".into()),
        }
        Ok(input)
    }
    fn packed_to_dwords(&mut self, i: &Instruction) -> Result<()> {
        let double = matches!(
            i.mnemonic(),
            M::Cvttpd2dq | M::Vcvttpd2dq | M::Cvtpd2dq | M::Vcvtpd2dq
        );
        let round = matches!(
            i.mnemonic(),
            M::Cvtpd2dq | M::Vcvtpd2dq | M::Cvtps2dq | M::Vcvtps2dq
        );
        let input = self.packed_source(i)?;
        // FACGT rejects unordered lanes and |value| >= 2^31. Replace them with -2^31
        // before FCVTZS, since ARM saturates overflow and converts NaN to zero.
        if double {
            self.emit(0xd2f83c05);
            self.emit(0x4e080ca2);
        } else {
            self.emit(0x4f0665e2);
        }
        let precision = u32::from(double) << 22;
        for lane in 0..input as u32 / 16 {
            if round {
                self.emit(0x6ea19800 | precision | (lane << 5) | lane);
            }
            self.emit(0x6ea0ec43 | precision | (lane << 16));
            self.emit(0x6ee31c40 | lane);
            self.emit(0x4ea1b800 | precision | (lane << 5) | lane);
        }
        if double {
            self.emit(if input == 16 { 0x0ea12800 } else { 0x4e811800 });
        } else if input == 32 {
            self.emit(0xad000400 | (reg(i.op0_register())? << 15));
            return Ok(());
        }
        self.vstore(i, 0, 0, 16)
    }
    fn widen(&mut self, i: &Instruction, mut lane: u32, target: u32, signed: bool) -> Result<()> {
        let wide = i.op0_register().is_ymm();
        let bytes = (if wide { 32 } else { 16 }) * lane / target;
        if i.op1_kind() == Op::Memory && bytes < 8 {
            self.scalar_read(
                i,
                bytes as usize,
                if bytes == 2 { 0x7c606800 } else { 0xbc606800 },
            )?;
        } else {
            self.vload(i, 1, 0, 0, bytes as usize)?;
        }
        while lane < target {
            let extend = 0x0f00a400 | (u32::from(!signed) << 29) | (lane << 19);
            lane *= 2;
            if wide && lane == target {
                self.emit(extend | 0x40000001);
            }
            self.emit(extend);
        }
        if i.encoding() == EncodingKind::Legacy {
            return self.vstore(i, 0, 0, 16);
        }
        if !wide {
            self.emit(0x6f00e401);
        }
        self.emit(0xad000400 | (reg(i.op0_register())? << 15));
        Ok(())
    }

    fn broadcast(&mut self, i: &Instruction, size: usize) -> Result<()> {
        let dest = reg(i.op0_register())?;
        if size == 16 {
            self.vload(i, 1, 0, 0, 16)?;
        } else if i.op1_kind() == Op::Memory {
            self.vector_mem(i, size, false)?;
            self.access(0x4d40c1a0 | (size.ilog2() << 10));
        } else {
            self.vload(i, 1, 0, 0, 16)?;
            self.emit(0x4e000400 | ((size as u32) << 16));
        }
        // STP writes both YMM halves after reading any aliased source.
        let upper = if i.op0_register().is_xmm() {
            self.emit(0x6f00e401);
            1
        } else {
            0
        };
        self.emit(0xad000000 | (dest << 15) | (upper << 10));
        Ok(())
    }

    pub(super) fn vector(&mut self, i: &Instruction) -> Result<()> {
        if !matches!(i.encoding(), EncodingKind::Legacy | EncodingKind::VEX) {
            return Err("vector encoding".into());
        }
        let m = i.mnemonic();
        let cached = self.xmm_cache;
        match m {
            M::Movss | M::Movntss => return self.sse_move(i, 4),
            M::Movsd | M::Movntsd => return self.sse_move(i, 8),
            M::Movaps | M::Movups | M::Movdqa | M::Movdqu | M::Movapd | M::Movupd => {
                return self.sse_move(i, 16);
            }
            M::Mulsd
            | M::Mulss
            | M::Addsd
            | M::Addss
            | M::Subsd
            | M::Subss
            | M::Divsd
            | M::Divss => return self.sse_arithmetic(i),
            M::Ucomisd
            | M::Ucomiss
            | M::Comisd
            | M::Comiss
            | M::Vucomisd
            | M::Vucomiss
            | M::Vcomisd
            | M::Vcomiss => {
                let double = matches!(m, M::Ucomisd | M::Comisd | M::Vucomisd | M::Vcomisd);
                let width = if double { 8 } else { 4 };
                let lhs = self.xmm_read(i.op0_register(), width)?;
                let rhs = if i.op1_kind() == Op::Memory {
                    self.scalar_source(i, 1, 1, double)?;
                    1
                } else {
                    self.xmm_read(i.op1_register(), width)?
                };
                self.rr(if double { 0x1e602000 } else { 0x1e202000 }, 0, lhs, rhs);
                // Ordered FCMP already has Z and !CF. Unordered needs ZF=PF=CF=1.
                self.words.extend_from_slice(&[
                    0xd53b4208, 0x92630508, // mrs x8,nzcv / and x8,x8,#0x60000000
                    0xd2a80009, 0x9a886128, // mov x9,#0x40000000 / csel x8,x9,x8,vs
                    0x9a9f67e9, 0xa9082408, // cset x9,vc / stp x8,x9,[x0,#128]
                ]);
                self.nzcv = Some(M::Comiss);
                return Ok(());
            }
            _ => self.xmm_cache = Default::default(),
        }
        match m {
            M::Vcvtps2ph => return self.pack_half(i),
            M::Vcvtneps2bf16 => return self.pack_bfloat(i),
            M::Vcvtneeph2ps
            | M::Vcvtneoph2ps
            | M::Vcvtneebf162ps
            | M::Vcvtneobf162ps
            | M::Vbcstnesh2ps
            | M::Vbcstnebf162ps => return self.expand_half(i),
            M::Vpdpbusd | M::Vpdpbusds | M::Vpdpwssd | M::Vpdpwssds => return self.vnni(i),
            M::Vpdpbssd
            | M::Vpdpbssds
            | M::Vpdpbsud
            | M::Vpdpbsuds
            | M::Vpdpbuud
            | M::Vpdpbuuds
            | M::Vpdpwsud
            | M::Vpdpwsuds
            | M::Vpdpwusd
            | M::Vpdpwusds
            | M::Vpdpwuud
            | M::Vpdpwuuds => return self.vnni_extended(i),
            M::Vpmadd52huq | M::Vpmadd52luq => return self.ifma(i),
            M::Extrq | M::Insertq => return self.sse4a(i),
            M::Vgatherdps
            | M::Vgatherdpd
            | M::Vgatherqps
            | M::Vgatherqpd
            | M::Vpgatherdd
            | M::Vpgatherdq
            | M::Vpgatherqd
            | M::Vpgatherqq => return self.gather(i),
            M::Maskmovdqu | M::Vmaskmovdqu => return self.masked_move(i, 1),
            M::Vmaskmovps | M::Vpmaskmovd => return self.masked_move(i, 4),
            M::Vmaskmovpd | M::Vpmaskmovq => return self.masked_move(i, 8),
            M::Roundss | M::Vroundss => return self.round_float(i, true, false),
            M::Roundsd | M::Vroundsd => return self.round_float(i, true, true),
            M::Roundps | M::Vroundps => return self.round_float(i, false, false),
            M::Roundpd | M::Vroundpd => return self.round_float(i, false, true),
            M::Pcmpistri | M::Vpcmpistri => return self.compare_strings(i, Length::Implicit, true),
            M::Pcmpistrm | M::Vpcmpistrm => {
                return self.compare_strings(i, Length::Implicit, false);
            }
            M::Pcmpestri | M::Vpcmpestri => return self.compare_strings(i, Length::Dword, true),
            M::Pcmpestrm | M::Vpcmpestrm => return self.compare_strings(i, Length::Dword, false),
            M::Pcmpestri64 | M::Vpcmpestri64 => {
                return self.compare_strings(i, Length::Qword, true);
            }
            M::Pcmpestrm64 | M::Vpcmpestrm64 => {
                return self.compare_strings(i, Length::Qword, false);
            }
            M::Pmovsxbw | M::Vpmovsxbw => return self.widen(i, 1, 2, true),
            M::Pmovsxbd | M::Vpmovsxbd => return self.widen(i, 1, 4, true),
            M::Pmovsxbq | M::Vpmovsxbq => return self.widen(i, 1, 8, true),
            M::Pmovsxwd | M::Vpmovsxwd => return self.widen(i, 2, 4, true),
            M::Pmovsxwq | M::Vpmovsxwq => return self.widen(i, 2, 8, true),
            M::Pmovsxdq | M::Vpmovsxdq => return self.widen(i, 4, 8, true),
            M::Pmovzxbw | M::Vpmovzxbw => return self.widen(i, 1, 2, false),
            M::Pmovzxbd | M::Vpmovzxbd => return self.widen(i, 1, 4, false),
            M::Pmovzxbq | M::Vpmovzxbq => return self.widen(i, 1, 8, false),
            M::Pmovzxwd | M::Vpmovzxwd => return self.widen(i, 2, 4, false),
            M::Pmovzxwq | M::Vpmovzxwq => return self.widen(i, 2, 8, false),
            M::Pmovzxdq | M::Vpmovzxdq => return self.widen(i, 4, 8, false),
            M::Vpbroadcastb => return self.broadcast(i, 1),
            M::Vpbroadcastw => return self.broadcast(i, 2),
            M::Vbroadcastss | M::Vpbroadcastd => return self.broadcast(i, 4),
            M::Vbroadcastsd | M::Vpbroadcastq => return self.broadcast(i, 8),
            M::Vbroadcastf128 | M::Vbroadcasti128 => return self.broadcast(i, 16),
            _ => {}
        }
        if matches!(m, M::Vmovsd | M::Vmovss) {
            let double = m == M::Vmovsd;
            if i.op0_kind() == Op::Memory {
                self.get(A, reg(i.op1_register())? * 2);
                return self.store(i, A);
            }
            let dst = reg(i.op0_register())? * 2;
            if i.op1_kind() == Op::Memory {
                self.load(i, 1, A)?;
                self.put(dst, A);
                self.put(dst + 1, 31)
            } else {
                let src = reg(i.op1_register())? * 2;
                self.get(A, reg(i.op2_register())? * 2);
                self.get(B, src + 1);
                self.put(dst + 1, B);
                if double {
                    self.put(dst, A)
                } else {
                    self.get(B, src);
                    self.put(dst, B);
                    self.emit(0xb9000000 | (dst << 11) | A)
                }
            }
            self.put(dst + 2, 31);
            self.put(dst + 3, 31);
            return Ok(());
        }
        if matches!(m, M::Sqrtss | M::Sqrtsd | M::Vsqrtss | M::Vsqrtsd) {
            let double = matches!(m, M::Sqrtsd | M::Vsqrtsd);
            self.scalar_source(i, i.op_count() - 1, 0, double)?;
            // x86 requires a negative indefinite NaN for a negative square root.
            self.emit(if double { 0x7f410401 } else { 0x2f210401 });
            self.emit(if double { 0x1e61c000 } else { 0x1e21c000 });
            self.emit(if double { 0x7f7f5420 } else { 0x2f3f5420 });
            return self.conversion_store(i, double);
        }
        if matches!(
            m,
            M::Movlhps
                | M::Movhlps
                | M::Movlps
                | M::Movhps
                | M::Movlpd
                | M::Movhpd
                | M::Vmovlhps
                | M::Vmovhlps
                | M::Vmovlps
                | M::Vmovhps
                | M::Vmovlpd
                | M::Vmovhpd
        ) {
            let high = matches!(m, M::Movhps | M::Movhpd | M::Vmovhps | M::Vmovhpd);
            let src = i.op_count() - 1;
            if i.op_kind(src) == Op::Memory {
                self.load(i, src, A)?
            } else {
                let lane = high || matches!(m, M::Movhlps | M::Vmovhlps);
                self.get(A, reg(i.op_register(src))? * 2 + u32::from(lane));
            }
            if i.op0_kind() == Op::Memory {
                return self.store(i, A);
            }
            let dst = reg(i.op0_register())? * 2;
            let lane = u32::from(high || matches!(m, M::Movlhps | M::Vmovlhps));
            if i.encoding() == EncodingKind::VEX {
                self.get(B, reg(i.op1_register())? * 2 + (1 - lane));
                self.put(dst + (1 - lane), B);
                self.put(dst + 2, 31);
                self.put(dst + 3, 31);
            }
            self.put(dst + lane, A);
            return Ok(());
        }
        let element: u32 = match m {
            M::Pextrb | M::Vpextrb => 1,
            M::Pextrw | M::Vpextrw => 2,
            M::Pextrd | M::Vpextrd | M::Extractps | M::Vextractps => 4,
            M::Pextrq | M::Vpextrq => 8,
            _ => 0,
        };
        if let Some(lanes) = 16_u32.checked_div(element) {
            let lane = i.immediate8() as u32 & (lanes - 1);
            let index = reg(i.op1_register())? * lanes + lane;
            self.emit(0x39400000 | (element.trailing_zeros() << 30) | (index << 10) | A);
            return self.store(i, A);
        }
        if matches!(
            m,
            M::Pmovmskb | M::Vpmovmskb | M::Movmskps | M::Vmovmskps | M::Movmskpd | M::Vmovmskpd
        ) {
            let bits = match m {
                M::Movmskps | M::Vmovmskps => 4,
                M::Movmskpd | M::Vmovmskpd => 2,
                _ => 16,
            };
            let n = i.op1_register().size();
            if !matches!(n, 16 | 32) {
                return Err("mask width".into());
            }
            for half in 0..(n as u32 / 16) {
                self.vload(i, 1, 0, half, n)?;
                match bits {
                    4 => {
                        self.emit(0x6f210400);
                        self.emit(0x6f611400);
                    }
                    2 => self.emit(0x6f410400),
                    _ => {
                        self.emit(0x6f090400);
                        self.emit(0x6f191400);
                        self.emit(0x6f321400);
                        self.emit(0x6f641400);
                    }
                }
                self.emit(0x0e013c05);
                self.emit(0x0e113c06);
                self.emit(0x2a0600a5 | (bits << 9));
                if half == 0 {
                    self.mov(OUT, A)
                } else {
                    self.rr(0xaa000000 | (bits << 10), OUT, OUT, A)
                }
            }
            return self.store(i, OUT);
        }
        if matches!(
            m,
            M::Minsd
                | M::Minss
                | M::Maxsd
                | M::Maxss
                | M::Vminsd
                | M::Vminss
                | M::Vmaxsd
                | M::Vmaxss
        ) {
            let double = matches!(m, M::Minsd | M::Maxsd | M::Vminsd | M::Vmaxsd);
            let last = i.op_count() - 1;
            self.vload(i, last - 1, 0, 0, 16)?;
            self.scalar_source(i, last, 1, double)?;
            self.emit(if double { 0x1e612000 } else { 0x1e212000 });
            let cond = if matches!(m, M::Minsd | M::Minss | M::Vminsd | M::Vminss) {
                4
            } else {
                12
            };
            let op = 0x1e210c00 | (cond << 12) | if double { 1 << 22 } else { 0 };
            if i.encoding() == EncodingKind::VEX {
                self.emit(op | 2);
                self.emit(if double { 0x6e080440 } else { 0x6e040440 });
                return self.vstore(i, 0, 0, 16);
            }
            self.emit(op);
            return self.scalar_store(i, double, 0);
        }
        if matches!(
            m,
            M::Cvttsd2si
                | M::Cvttss2si
                | M::Vcvttsd2si
                | M::Vcvttss2si
                | M::Cvtsd2si
                | M::Cvtss2si
                | M::Vcvtsd2si
                | M::Vcvtss2si
        ) {
            let double = matches!(m, M::Cvttsd2si | M::Vcvttsd2si | M::Cvtsd2si | M::Vcvtsd2si);
            let wide = width(i, 0)? == 8;
            if i.op1_kind() == Op::Memory {
                self.load(i, 1, A)?;
                self.emit(if double { 0x9e6700a0 } else { 0x1e2700a0 });
            } else {
                self.emit(0x3dc00000 | (reg(i.op1_register())? << 10));
            }
            if matches!(m, M::Cvtsd2si | M::Cvtss2si | M::Vcvtsd2si | M::Vcvtss2si) {
                self.emit(if double { 0x1e67c000 } else { 0x1e27c000 });
            }
            // x86 returns the integer indefinite value for NaN and positive overflow.
            let sign = if wide { 1u64 << 63 } else { 1u64 << 31 };
            self.imm(
                B,
                if double {
                    (sign as f64).to_bits()
                } else {
                    (sign as f32).to_bits() as u64
                },
            );
            self.emit(if double { 0x9e6700c1 } else { 0x1e2700c1 });
            self.emit(0x1e380005 | (u32::from(wide) << 31) | (u32::from(double) << 22));
            self.emit(if double { 0x1e612000 } else { 0x1e212000 });
            self.imm(B, sign);
            self.emit(0x9a8630a5);
            return self.store(i, A);
        }
        if matches!(m, M::Cvtsi2sd | M::Cvtsi2ss | M::Vcvtsi2sd | M::Vcvtsi2ss) {
            let src = i.op_count() - 1;
            let double = matches!(m, M::Cvtsi2sd | M::Vcvtsi2sd);
            let wide = width(i, src)? == 8;
            self.load(i, src, A)?;
            self.emit(0x1e2200a0 | (u32::from(wide) << 31) | (u32::from(double) << 22));
            return self.conversion_store(i, double);
        }
        if matches!(m, M::Cvtsd2ss | M::Cvtss2sd | M::Vcvtsd2ss | M::Vcvtss2sd) {
            let src = i.op_count() - 1;
            let double = matches!(m, M::Cvtss2sd | M::Vcvtss2sd);
            self.scalar_source(i, src, 0, !double)?;
            self.emit(if double { 0x1e22c000 } else { 0x1e624000 });
            return self.conversion_store(i, double);
        }
        if matches!(m, M::Movq | M::Movd | M::Vmovq | M::Vmovd) {
            let n = if matches!(m, M::Movd | M::Vmovd) {
                4
            } else {
                8
            };
            if i.op1_register().is_xmm() {
                self.get(A, reg(i.op1_register())? * 2);
                self.narrow(A, n, false);
            } else {
                self.load(i, 1, A)?
            }
            if i.op0_register().is_xmm() {
                let s = reg(i.op0_register())? * 2;
                self.put(s, A);
                self.put(s + 1, 31);
                if i.encoding() == EncodingKind::VEX {
                    self.put(s + 2, 31);
                    self.put(s + 3, 31)
                }
            } else {
                self.store(i, A)?
            }
            return Ok(());
        }
        if matches!(m, M::Vzeroupper | M::Vzeroall) {
            self.emit(0x4f00e400);
            for idx in 13..45 {
                if m == M::Vzeroall || idx % 2 == 0 {
                    self.emit(0x3d800000 | (idx << 10))
                }
            }
            return Ok(());
        }
        let size = if i.op0_kind() == Op::Memory {
            i.op1_register().size()
        } else {
            i.op0_register().size()
        };
        if !matches!(size, 16 | 32) {
            return Err("vector size".into());
        }
        match m {
            M::Ptest | M::Vptest | M::Vtestps | M::Vtestpd => return self.test_bits(i, size),
            M::Aesdec
            | M::Aesdeclast
            | M::Aesenc
            | M::Aesenclast
            | M::Aesimc
            | M::Aeskeygenassist
            | M::Vaesdec
            | M::Vaesdeclast
            | M::Vaesenc
            | M::Vaesenclast
            | M::Vaesimc
            | M::Vaeskeygenassist
            | M::Pclmulqdq
            | M::Vpclmulqdq
            | M::Sha1msg1
            | M::Sha1msg2
            | M::Sha1nexte
            | M::Sha1rnds4
            | M::Sha256msg1
            | M::Sha256msg2
            | M::Sha256rnds2 => return self.crypto(i, size),
            M::Vsha512msg1 | M::Vsha512msg2 | M::Vsha512rnds2 => return self.sha512(i),
            M::Blendps
            | M::Vblendps
            | M::Blendpd
            | M::Vblendpd
            | M::Pblendw
            | M::Vpblendw
            | M::Vpblendd
            | M::Shufpd
            | M::Vshufpd
            | M::Palignr
            | M::Vpalignr
            | M::Dpps
            | M::Vdpps
            | M::Dppd
            | M::Vdppd
            | M::Mpsadbw
            | M::Vmpsadbw => {
                return self.packed_immediate(i, size);
            }
            M::Movntdqa | M::Vmovntdqa => {
                self.checked_vector_mem(i, size, false, true)?;
                for half in 0..size as u32 / 16 {
                    self.load_half(size, half, 0);
                    self.vstore(i, 0, half, size)?;
                }
            }
            M::Movddup | M::Vmovddup => {
                if size == 32 && i.op1_kind() == Op::Memory {
                    self.vector_mem(i, 32, false)?;
                }
                for half in 0..size as u32 / 16 {
                    if size == 32 && i.op1_kind() == Op::Memory {
                        self.load_half(size, half, 0);
                    } else {
                        self.vload(i, 1, 0, half, 8)?;
                    }
                    self.emit(0x4e080400);
                    self.vstore(i, 0, half, size)?;
                }
            }
            M::Phminposuw | M::Vphminposuw => {
                if i.op1_kind() == Op::Memory {
                    self.checked_vector_mem(i, 16, false, i.encoding() == EncodingKind::Legacy)?;
                    self.indexed(0x3ce06800);
                } else {
                    self.vload(i, 1, 0, 0, 16)?;
                }
                // UMINV gives the value. The first set byte in the equality mask breaks ties.
                self.words.extend_from_slice(&[
                    0x6e71a802, 0x4e020441, 0x6e618c01, 0x0f088421, 0x9e660025, 0xdac000a5,
                    0xdac010a5, 0xd343fca5, 0x4e061ca2,
                ]);
                self.vstore(i, 2, 0, 16)?;
            }
            M::Vaddss
            | M::Vsubss
            | M::Vmulss
            | M::Vdivss
            | M::Vaddsd
            | M::Vsubsd
            | M::Vmulsd
            | M::Vdivsd => {
                let double = matches!(m, M::Vaddsd | M::Vsubsd | M::Vmulsd | M::Vdivsd);
                let code = match m {
                    M::Vaddss | M::Vaddsd => 0x1e212802,
                    M::Vsubss | M::Vsubsd => 0x1e213802,
                    M::Vmulss | M::Vmulsd => 0x1e210802,
                    _ => 0x1e211802,
                };
                self.vload(i, 1, 0, 0, 16)?;
                self.scalar_source(i, 2, 1, double)?;
                self.emit(code | if double { 1 << 22 } else { 0 });
                self.emit(if double { 0x6e080440 } else { 0x6e040440 });
                self.vstore(i, 0, 0, 16)?;
            }
            M::Psllw
            | M::Vpsllw
            | M::Psrlw
            | M::Vpsrlw
            | M::Psraw
            | M::Vpsraw
            | M::Pslld
            | M::Vpslld
            | M::Psrld
            | M::Vpsrld
            | M::Psrad
            | M::Vpsrad
            | M::Psllq
            | M::Vpsllq
            | M::Psrlq
            | M::Vpsrlq => {
                let bits = match m {
                    M::Psllw | M::Vpsllw | M::Psrlw | M::Vpsrlw | M::Psraw | M::Vpsraw => 16,
                    M::Psllq | M::Vpsllq | M::Psrlq | M::Vpsrlq => 64,
                    _ => 32,
                };
                let left = matches!(
                    m,
                    M::Psllw | M::Vpsllw | M::Pslld | M::Vpslld | M::Psllq | M::Vpsllq
                );
                let signed = matches!(m, M::Psraw | M::Vpsraw | M::Psrad | M::Vpsrad);
                if i.op_kind(i.op_count() - 1) != Op::Immediate8 {
                    // x86 uses the entire low qword as a single unsigned count.
                    // NEON consumes a signed byte per lane, so clamp before broadcasting.
                    let last = i.op_count() - 1;
                    if i.op_kind(last) == Op::Memory {
                        self.vector_mem(i, 16, false)?;
                        self.indexed(0x3ce06801);
                        self.emit(0x9e660025); // fmov x5, d1
                    } else {
                        self.get(A, reg(i.op_register(last))? * 2);
                    }
                    self.imm(B, bits as u64);
                    self.emit(0xeb0600bf);
                    self.emit(0x9a8630a5);
                    if !left {
                        self.emit(0xcb0503e5);
                    }
                    self.emit(0x4e000ca1 | ((bits / 8) << 16));
                    let width = (bits.trailing_zeros() - 3) << 22;
                    let word = if signed { 0x4e214402 } else { 0x6e214402 } | width;
                    for half in 0..size as u32 / 16 {
                        self.vload(i, last - 1, 0, half, size)?;
                        self.emit(word);
                        self.vstore(i, 2, half, size)?;
                    }
                    return Ok(());
                }
                let n = (i.immediate8() as u32).min(bits);
                let word = if n == 0 {
                    0x4ea01c02
                } else if left && n == bits {
                    0x4f00e402
                } else if left {
                    0x4f005402 | ((bits + n) << 16)
                } else {
                    (if signed { 0x4f000402 } else { 0x6f000402 }) | ((bits * 2 - n) << 16)
                };
                for half in 0..size as u32 / 16 {
                    self.vload(i, i.op_count() - 2, 0, half, size)?;
                    self.emit(word);
                    self.vstore(i, 2, half, size)?;
                }
            }
            M::Psrldq | M::Vpsrldq | M::Pslldq | M::Vpslldq => {
                let right = matches!(m, M::Psrldq | M::Vpsrldq);
                let bytes = i.immediate8() as u32;
                for half in 0..(size as u32 / 16) {
                    self.vload(i, i.op_count() - 2, 0, half, size)?;
                    self.emit(0x4f00e401);
                    if bytes >= 16 {
                        self.emit(0x4f00e400)
                    } else if bytes != 0 {
                        self.emit(if right {
                            0x6e010000 | (bytes << 11)
                        } else {
                            0x6e000020 | ((16 - bytes) << 11)
                        })
                    }
                    self.vstore(i, 0, half, size)?
                }
            }
            M::Movsldup | M::Vmovsldup | M::Movshdup | M::Vmovshdup => {
                let high = matches!(m, M::Movshdup | M::Vmovshdup);
                for half in 0..size as u32 / 16 {
                    self.vload(i, 1, 0, half, size)?;
                    self.emit(if high { 0x4e806802 } else { 0x4e802802 });
                    self.vstore(i, 2, half, size)?;
                }
            }
            M::Pshuflw | M::Vpshuflw | M::Pshufhw | M::Vpshufhw => {
                let top = u32::from(matches!(m, M::Pshufhw | M::Vpshufhw));
                let mask = i.immediate8() as u32;
                for half in 0..size as u32 / 16 {
                    self.vload(i, 1, 0, half, size)?;
                    if mask == (mask & 3) * 0x55 {
                        self.emit(0x4e020402 | ((top * 4 + (mask & 3)) << 18));
                        self.emit(0x6e080402 | ((1 - top) << 20) | ((1 - top) << 14));
                    } else {
                        self.emit(0x4ea01c02);
                        for lane in 0..4 {
                            let j = (mask >> (2 * lane)) & 3;
                            if lane != j {
                                self.emit(
                                    0x6e020402 | ((top * 4 + lane) << 18) | ((top * 4 + j) << 12),
                                );
                            }
                        }
                    }
                    self.vstore(i, 2, half, size)?;
                }
            }
            M::Shufps | M::Vshufps | M::Pshufd | M::Vpshufd | M::Vpermilps
                if i.op_kind(i.op_count() - 1) == Op::Immediate8 =>
            {
                let second = i.op_count() - 2;
                if !matches!(m, M::Shufps | M::Vshufps)
                    || i.op_register(second - 1) == i.op_register(second)
                {
                    return self.shuffle_dwords(i, size);
                }
                let mask = u32::from(i.immediate8());
                for half in 0..size as u32 / 16 {
                    self.vload(i, second - 1, 0, half, size)?;
                    self.vload(i, second, 1, half, size)?;
                    for lane in 0..4 {
                        let j = (mask >> (2 * lane)) & 3;
                        let source = u32::from(lane >= 2);
                        self.emit(0x6e040402 | (lane << 19) | (j << 13) | (source << 5))
                    }
                    self.vstore(i, 2, half, size)?
                }
            }
            M::Vperm2f128
            | M::Vperm2i128
            | M::Vpermd
            | M::Vpermps
            | M::Vpermilpd
            | M::Vpermilps
            | M::Vpermq
            | M::Vpermpd => self.permute(i, size)?,
            M::Cvttpd2dq
            | M::Vcvttpd2dq
            | M::Cvtpd2dq
            | M::Vcvtpd2dq
            | M::Cvttps2dq
            | M::Vcvttps2dq
            | M::Cvtps2dq
            | M::Vcvtps2dq => self.packed_to_dwords(i)?,
            M::Cvtdq2ps | M::Vcvtdq2ps | M::Sqrtps | M::Vsqrtps => {
                for half in 0..(size as u32 / 16) {
                    self.vload(i, 1, 0, half, size)?;
                    if matches!(m, M::Cvtdq2ps | M::Vcvtdq2ps) {
                        self.emit(0x4e21d800);
                    } else {
                        // Preserve each input sign, including x86 indefinite NaNs.
                        self.emit(0x6f210402);
                        self.emit(0x6ea1f800);
                        self.emit(0x6f3f5440);
                    }
                    self.vstore(i, 0, half, size)?
                }
            }
            M::Pinsrb | M::Vpinsrb => self.insert_integer(i, 1)?,
            M::Pinsrw | M::Vpinsrw => self.insert_integer(i, 2)?,
            M::Pinsrd | M::Vpinsrd => self.insert_integer(i, 4)?,
            M::Pinsrq | M::Vpinsrq => self.insert_integer(i, 8)?,
            M::Insertps | M::Vinsertps => self.insert_ps(i)?,
            M::Cmpps
            | M::Vcmpps
            | M::Cmppd
            | M::Vcmppd
            | M::Cmpss
            | M::Vcmpss
            | M::Cmpsd
            | M::Vcmpsd => self.compare_float(i, size)?,
            M::Rcpss | M::Vrcpss | M::Rsqrtss | M::Vrsqrtss => self.reciprocal(i)?,
            M::Rsqrtps | M::Vrsqrtps | M::Sqrtpd | M::Vsqrtpd => {
                let reciprocal = matches!(m, M::Rsqrtps | M::Vrsqrtps);
                if reciprocal {
                    self.emit(0x4f03f602);
                }
                for half in 0..(size as u32 / 16) {
                    self.vload(i, 1, 0, half, size)?;
                    if reciprocal {
                        self.emit(0x6ea1f801);
                        self.emit(0x6e21fc41);
                    } else {
                        self.emit(0x6f410402);
                        self.emit(0x6ee1f801);
                        self.emit(0x6f7f5441);
                    }
                    self.vstore(i, 1, half, size)?;
                }
            }
            M::Rcpps | M::Vrcpps => {
                for half in 0..(size as u32 / 16) {
                    self.vload(i, 1, 0, half, size)?;
                    self.words
                        .extend_from_slice(&reciprocal::estimate(0, 0, 1, 2));
                    self.vstore(i, 0, half, size)?
                }
            }
            M::Cvtdq2pd | M::Vcvtdq2pd => {
                self.vload(i, 1, 0, 0, size / 2)?;
                self.emit(0x0f20a401);
                self.emit(0x4e61d821);
                if size == 32 {
                    self.emit(0x4f20a402);
                    self.emit(0x4e61d842);
                    self.vstore(i, 2, 1, size)?;
                }
                self.vstore(i, 1, 0, size)?
            }
            M::Vextractf128 | M::Vextracti128 => {
                self.vload(i, 1, 0, u32::from(i.immediate8() & 1), 32)?;
                self.vstore(i, 0, 0, 16)?;
            }
            M::Vinsertf128 | M::Vinserti128 => {
                let half = u32::from(i.immediate8() & 1);
                self.vload(i, 1, 0, 1 - half, 32)?;
                self.vload(i, 2, 1, 0, 16)?;
                self.vstore(i, 0, 1 - half, 32)?;
                self.vstore(i, 1, half, 32)?
            }
            M::Cvtpd2ps | M::Vcvtpd2ps => {
                let input = if i.op1_kind() == Op::Memory {
                    i.memory_size().size()
                } else {
                    i.op1_register().size()
                };
                self.vload(i, 1, 0, 0, input)?;
                self.emit(0x0e616801);
                if input == 32 {
                    self.vload(i, 1, 2, 1, input)?;
                    self.emit(0x4e616841)
                }
                self.vstore(i, 1, 0, 16)?
            }
            M::Cvtps2pd | M::Vcvtps2pd | M::Vcvtph2ps => {
                let shift = if m == M::Vcvtph2ps { 0 } else { 1 << 22 };
                self.vload(i, 1, 0, 0, size / 2)?;
                self.emit(0x0e217801 | shift);
                if size == 32 {
                    self.emit(0x4e217802 | shift)
                }
                self.vstore(i, 1, 0, size)?;
                if size == 32 {
                    self.vstore(i, 2, 1, size)?
                }
            }
            M::Movntdq | M::Vmovntdq | M::Movntps | M::Vmovntps | M::Movntpd | M::Vmovntpd => {
                if i.op0_kind() != Op::Memory || i.memory_size().size() != size {
                    return Err("invalid streaming store".into());
                }
                self.address(i, true)?;
                self.alignment(size);
                self.wrote = true;
                self.vload(i, 1, 0, 0, size)?;
                if size == 32 {
                    self.vload(i, 1, 1, 1, size)?;
                    self.pointer();
                    self.access(0xac0005a0);
                } else {
                    self.indexed(0x3ca06800)
                }
            }
            M::Lddqu
            | M::Vlddqu
            | M::Vmovaps
            | M::Vmovups
            | M::Vmovdqa
            | M::Vmovdqu
            | M::Vmovapd
            | M::Vmovupd => {
                if size == 32 && i.op0_kind() == Op::Memory {
                    self.vector_mem(i, size, true)?;
                    // STP can commit the first Q register before faulting on
                    // the second. Only a split page needs both write probes.
                    let same_page = self.crosses_page(32);
                    self.probe(32, true);
                    self.words[same_page] =
                        0x54000009 | (((self.words.len() - same_page) as u32) << 5);
                    self.vload(i, 1, 0, 0, size)?;
                    self.vload(i, 1, 1, 1, size)?;
                    self.access(0xad0005a0);
                } else if size == 32 && i.op1_kind() == Op::Memory {
                    self.vector_mem(i, size, false)?;
                    self.access(0xad4005a0);
                    self.vstore(i, 0, 0, size)?;
                    self.vstore(i, 1, 1, size)?;
                } else {
                    for half in 0..(size as u32 / 16) {
                        self.vload(i, 1, 0, half, size)?;
                        self.vstore(i, 0, half, size)?
                    }
                }
            }
            M::Blendvps
            | M::Vblendvps
            | M::Blendvpd
            | M::Vblendvpd
            | M::Pblendvb
            | M::Vpblendvb => {
                let explicit = i.encoding() == EncodingKind::VEX;
                let first = u32::from(explicit);
                let shift = match m {
                    M::Blendvps | M::Vblendvps => 0x4f210442,
                    M::Blendvpd | M::Vblendvpd => 0x4f410442,
                    _ => 0x4f090442,
                };
                for half in 0..size as u32 / 16 {
                    self.vload(i, first, 0, half, size)?;
                    self.vload(i, first + 1, 1, half, size)?;
                    if explicit {
                        self.vload(i, 3, 2, half, size)?;
                    } else {
                        self.emit(0x3dc00002 | (reg(R::XMM0)? << 10));
                    }
                    self.emit(shift);
                    self.emit(0x6e601c22);
                    self.vstore(i, 2, half, size)?;
                }
            }
            M::Pabsb | M::Vpabsb | M::Pabsw | M::Vpabsw | M::Pabsd | M::Vpabsd => {
                let abs = match m {
                    M::Pabsb | M::Vpabsb => 0x4e20b802,
                    M::Pabsw | M::Vpabsw => 0x4e60b802,
                    _ => 0x4ea0b802,
                };
                for half in 0..size as u32 / 16 {
                    self.vload(i, 1, 0, half, size)?;
                    self.emit(abs);
                    self.vstore(i, 2, half, size)?;
                }
            }
            _ => {
                let opcode = match m {
                    M::Punpcklbw | M::Vpunpcklbw => 0x4e013802,
                    M::Punpckhbw | M::Vpunpckhbw => 0x4e017802,
                    M::Punpcklwd | M::Vpunpcklwd => 0x4e413802,
                    M::Punpckhwd | M::Vpunpckhwd => 0x4e417802,
                    M::Pcmpeqw | M::Vpcmpeqw => 0x6e618c02,
                    M::Pcmpeqb | M::Vpcmpeqb => 0x6e218c02,
                    M::Pcmpeqd | M::Vpcmpeqd => 0x6ea18c02,
                    M::Unpcklps | M::Vunpcklps | M::Punpckldq | M::Vpunpckldq => 0x4e813802,
                    M::Unpckhps | M::Vunpckhps | M::Punpckhdq | M::Vpunpckhdq => 0x4e817802,
                    M::Unpckhpd | M::Vunpckhpd | M::Punpckhqdq | M::Vpunpckhqdq => 0x4ec17802,
                    M::Unpcklpd | M::Vunpcklpd | M::Punpcklqdq | M::Vpunpcklqdq => 0x4ec13802,
                    M::Andnps | M::Vandnps | M::Andnpd | M::Vandnpd | M::Pandn | M::Vpandn => {
                        0x4e601c22
                    }
                    M::Pcmpeqq | M::Vpcmpeqq => 0x6ee18c02,
                    M::Pcmpgtb | M::Vpcmpgtb => 0x4e213402,
                    M::Pcmpgtq | M::Vpcmpgtq => 0x4ee13402,
                    M::Paddb | M::Vpaddb => 0x4e218402,
                    M::Psubb | M::Vpsubb => 0x6e218402,
                    M::Paddsb | M::Vpaddsb => 0x4e210c02,
                    M::Paddsw | M::Vpaddsw => 0x4e610c02,
                    M::Pavgb | M::Vpavgb => 0x6e211402,
                    M::Pavgw | M::Vpavgw => 0x6e611402,
                    M::Paddusb | M::Vpaddusb => 0x6e210c02,
                    M::Paddusw | M::Vpaddusw => 0x6e610c02,
                    M::Psubsb | M::Vpsubsb => 0x4e212c02,
                    M::Psubsw | M::Vpsubsw => 0x4e612c02,
                    M::Psubusb | M::Vpsubusb => 0x6e212c02,
                    M::Psubusw | M::Vpsubusw => 0x6e612c02,
                    M::Pmullw | M::Vpmullw => 0x4e619c02,
                    M::Pmulld | M::Vpmulld => 0x4ea19c02,
                    M::Pminsb | M::Vpminsb => 0x4e216c02,
                    M::Pminsw | M::Vpminsw => 0x4e616c02,
                    M::Pminsd | M::Vpminsd => 0x4ea16c02,
                    M::Pminub | M::Vpminub => 0x6e216c02,
                    M::Pminuw | M::Vpminuw => 0x6e616c02,
                    M::Pminud | M::Vpminud => 0x6ea16c02,
                    M::Pmaxsb | M::Vpmaxsb => 0x4e216402,
                    M::Pmaxsw | M::Vpmaxsw => 0x4e616402,
                    M::Pmaxsd | M::Vpmaxsd => 0x4ea16402,
                    M::Pmaxub | M::Vpmaxub => 0x6e216402,
                    M::Pmaxuw | M::Vpmaxuw => 0x6e616402,
                    M::Pmaxud | M::Vpmaxud => 0x6ea16402,
                    M::Paddw | M::Vpaddw => 0x4e618402,
                    M::Paddq | M::Vpaddq => 0x4ee18402,
                    M::Psubw | M::Vpsubw => 0x6e618402,
                    M::Psubq | M::Vpsubq => 0x6ee18402,
                    M::Pcmpgtd | M::Vpcmpgtd => 0x4ea13402,
                    M::Pcmpgtw | M::Vpcmpgtw => 0x4e613402,
                    M::Haddps | M::Vhaddps => 0x6e21d402,
                    M::Haddpd | M::Vhaddpd => 0x6e61d402,
                    M::Paddd | M::Vpaddd => 0x4ea18402,
                    M::Psubd | M::Vpsubd => 0x6ea18402,
                    M::Addpd | M::Vaddpd => 0x4e61d402,
                    M::Subpd | M::Vsubpd => 0x4ee1d402,
                    M::Mulpd | M::Vmulpd => 0x6e61dc02,
                    M::Divpd | M::Vdivpd => 0x6e61fc02,
                    M::Vaddps | M::Addps => 0x4e21d402,
                    M::Vsubps | M::Subps => 0x4ea1d402,
                    M::Vmulps | M::Mulps => 0x6e21dc02,
                    M::Vdivps | M::Divps => 0x6e21fc02,
                    M::Vxorps | M::Xorps | M::Vxorpd | M::Xorpd | M::Pxor | M::Vpxor => 0x6e211c02,
                    M::Vorps | M::Orps | M::Vorpd | M::Orpd | M::Por | M::Vpor => 0x4ea11c02,
                    M::Vandps | M::Andps | M::Vandpd | M::Andpd | M::Pand | M::Vpand => 0x4e211c02,
                    _ => return self.packed_sequence(i, size),
                };
                // Legacy register pairs consume and update the same XMM cache
                // as MOVDQU. Still spill each result for a precise later fault.
                // Only the ordinary V2 = op(V0,V1) encoding is interchangeable.
                if size == 16
                    && i.encoding() == EncodingKind::Legacy
                    && i.op0_register().is_xmm()
                    && i.op1_register().is_xmm()
                    && opcode & 0x1f03ff == 0x10002
                {
                    if let Some((next, ..)) = &mut self.xmm_address
                        && *next == i.ip()
                    {
                        *next = i.next_ip();
                    }
                    self.xmm_cache = cached;
                    let lhs = self.xmm_read(i.op0_register(), 16)?;
                    let rhs = self.xmm_read(i.op1_register(), 16)?;
                    self.rr(opcode & !0x1f03ff, lhs, lhs, rhs);
                    self.xmm_cache[i.op0_register().number()].zero_from = None;
                    return self.vstore(i, lhs, 0, 16);
                }
                self.binary_sequence(i, size, &[opcode])?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
