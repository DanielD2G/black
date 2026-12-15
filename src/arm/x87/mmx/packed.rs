mod now;
#[cfg(test)]
mod tests;
use super::*;

impl Emit {
    fn load_mm(&mut self, src: R, dst: u32, valid: u8) {
        if valid & (1 << src.number()) != 0 {
            self.emit(0x1e604000 | ((16 + src.number() as u32) << 5) | dst);
        } else {
            self.emit(0xfc400120 | mm_disp(src) | dst);
        }
    }
    pub(super) fn mmx_packed(&mut self, i: &Instruction, valid: u8) -> Result<Option<u32>> {
        let m = i.mnemonic();
        let dst = i.op0_register();
        let src = i.op1_register();
        if !dst.is_mm() && !matches!(m, M::Pextrw | M::Pmovmskb) {
            return Err("unsupported MMX destination".into());
        }
        match i.op1_kind() {
            Op::Register if src.is_mm() => (),
            Op::Memory if m != M::Pinsrw => {
                // PUNPCKL reads just four bytes, including at a page boundary.
                let n = width(i, 1)?;
                let load = match n {
                    4 => 0xbc606801,
                    8 => 0xfc606801,
                    _ => return Err("unsupported MMX memory width".into()),
                };
                self.scalar_read(i, n, load)?;
            }
            Op::Immediate8 => (),
            _ if m == M::Pinsrw => self.load(i, 1, A)?,
            _ => return Err("unsupported MMX source".into()),
        }
        let restore_fpcr = if i.encoding() == iced_x86::EncodingKind::D3NOW
            && !matches!(
                m,
                M::Pi2fw | M::Pf2iw | M::Pf2id | M::Pmulhrw | M::Pswapd | M::Pavgusb
            ) {
            Some(self.now_fpcr(m, valid != 0 && src.is_mm()))
        } else {
            None
        };
        self.emit(0x91000009 | ((BASE as u32) << 10));
        if src.is_mm() {
            self.load_mm(src, 1, valid);
        }
        if !dst.is_mm() {
            if m == M::Pextrw {
                self.emit(0x0e023c25 | (u32::from(i.immediate8() & 3) << 18));
            } else {
                self.imm(A, 0x8040201008040201);
                self.words.extend_from_slice(&[
                    0x2f090421, 0x9e6700a2, 0x0e229c22, 0x0e31b842, 0x0e013c45,
                ]);
            }
            self.store(i, A)?;
            return Ok(None);
        }
        if !matches!(
            m,
            M::Movq
                | M::Pabsb
                | M::Pabsw
                | M::Pabsd
                | M::Pshufw
                | M::Pi2fw
                | M::Pi2fd
                | M::Pf2iw
                | M::Pf2id
                | M::Pswapd
                | M::Pfrcp
                | M::Pfrsqrt
        ) {
            self.load_mm(dst, 0, valid);
        }
        if restore_fpcr.is_some() {
            self.mmx_float(m)?;
        } else {
            self.mmx_alu(i)?;
        }
        self.emit(0x1e604050 | dst.number() as u32);
        self.emit(0xfc000122 | mm_disp(dst));
        self.imm(10, 65535);
        self.emit(0x7800012a | (mm_disp(dst) + (8 << 12)));
        Ok(restore_fpcr)
    }

    // D0 is the old destination, D1 the source. Only D2's low 64 bits are committed.
    fn mmx_alu(&mut self, i: &Instruction) -> Result<()> {
        let ops: &[u32] = match i.mnemonic() {
            M::Movq => &[0x1e604022],
            M::Paddb => &[0x0e218402],
            M::Paddw => &[0x0e618402],
            M::Paddd => &[0x0ea18402],
            M::Paddq => &[0x4ee18402],
            M::Psubb => &[0x2e218402],
            M::Psubw => &[0x2e618402],
            M::Psubd => &[0x2ea18402],
            M::Psubq => &[0x6ee18402],
            M::Pcmpeqb => &[0x2e218c02],
            M::Pcmpeqw => &[0x2e618c02],
            M::Pcmpeqd => &[0x2ea18c02],
            M::Pcmpgtb => &[0x0e213402],
            M::Pcmpgtw => &[0x0e613402],
            M::Pcmpgtd => &[0x0ea13402],
            M::Punpcklbw => &[0x0e013802],
            M::Punpcklwd => &[0x0e413802],
            M::Punpckldq => &[0x0e813802],
            M::Punpckhbw => &[0x0e017802],
            M::Punpckhwd => &[0x0e417802],
            M::Punpckhdq => &[0x0e817802],
            M::Paddsb => &[0x0e210c02],
            M::Paddsw => &[0x0e610c02],
            M::Psubsb => &[0x0e212c02],
            M::Psubsw => &[0x0e612c02],
            M::Paddusb => &[0x2e210c02],
            M::Paddusw => &[0x2e610c02],
            M::Psubusb => &[0x2e212c02],
            M::Psubusw => &[0x2e612c02],
            M::Pavgb | M::Pavgusb => &[0x2e211402],
            M::Pavgw => &[0x2e611402],
            M::Pmullw => &[0x0e619c02],
            M::Pminub => &[0x2e216c02],
            M::Pminsw => &[0x0e616c02],
            M::Pmaxub => &[0x2e216402],
            M::Pmaxsw => &[0x0e616402],
            M::Phaddw => &[0x0e61bc02],
            M::Phaddd => &[0x0ea1bc02],
            M::Pand => &[0x0e211c02],
            M::Por => &[0x0ea11c02],
            M::Pxor => &[0x2e211c02],
            M::Pandn => &[0x0e601c22],
            M::Pabsb => &[0x0e20b822],
            M::Psignb => &[0x0e208822, 0x0e20a823, 0x2e228462, 0x0e229c02],
            M::Pabsw => &[0x0e60b822],
            M::Psignw => &[0x0e608822, 0x0e60a823, 0x2e628462, 0x0e629c02],
            M::Pabsd => &[0x0ea0b822],
            M::Psignd => &[0x0ea08822, 0x0ea0a823, 0x2ea28462, 0x0ea29c02],
            M::Phaddsw => &[0x0e411802, 0x0e415803, 0x0e630c42],
            M::Phsubsw => &[0x0e411802, 0x0e415803, 0x0e632c42],
            M::Phsubw => &[0x0e411802, 0x0e415803, 0x2e638442],
            M::Phsubd => &[0x0e811802, 0x0e815803, 0x2ea38442],
            M::Packsswb => &[0x6e180420, 0x0e214802],
            M::Packssdw => &[0x6e180420, 0x0e614802],
            M::Packuswb => &[0x6e180420, 0x2e212802],
            M::Pmulhw => &[0x0e61c002, 0x0f108442],
            M::Pmulhuw => &[0x2e61c002, 0x0f108442],
            M::Pmulhrw => &[0x0e61c002, 0x0f108c42],
            M::Pswapd => &[0x0ea00822],
            M::Pi2fw => &[0x0f305422, 0x0f300442, 0x0e21d842],
            M::Pf2id => &[0x0ea1b822],
            M::Pf2iw => &[0x0ea1b822, 0x0e614842, 0x0f10a442],
            M::Pmulhrsw => &[0x0e61c002, 0x0f118c42],
            M::Pmaddwd => &[0x0e61c002, 0x4ea2bc42],
            M::Pmuludq => &[0x2ea1c002],
            M::Psadbw => &[0x2e217402, 0x2e303842],
            M::Pshufb => &[0x0f04e4e2, 0x0e221c21, 0x0e010002],
            M::Pmaddubsw => &[0x2f08a400, 0x0f08a421, 0x4e619c02, 0x4e602842, 0x0e614842],
            M::Pinsrw => {
                self.emit(0x4e021ca0 | (u32::from(i.immediate8() & 3) << 18));
                &[0x0ea01c02]
            }
            M::Pshufw => {
                let control = i.immediate8();
                let first = u32::from(control & 3);
                if control.rotate_left(first * 2) == 0xe4 {
                    self.emit(0x2e010022 | (first << 12));
                    return Ok(());
                }
                if control == (control & 3) * 0x55 {
                    self.emit(0x0e020422 | (first << 18));
                    return Ok(());
                }
                let mut indices = 0u64;
                for lane in 0..4 {
                    let index = (control >> (lane * 2)) & 3;
                    indices |= (u64::from(index * 2) * 0x101 + 0x100) << (lane * 16);
                }
                self.imm(A, indices);
                &[0x9e6700a0, 0x0e000022]
            }
            M::Palignr => {
                let n = u32::from(i.immediate8());
                if n < 8 {
                    self.emit(0x2e000022 | (n << 11));
                } else {
                    self.emit(0x0f00e402);
                    if n < 16 {
                        self.emit(0x2e020002 | ((n - 8) << 11));
                    }
                }
                return Ok(());
            }
            M::Psllw | M::Psrlw | M::Psraw => return self.mmx_shift(i, 16),
            M::Pslld | M::Psrld | M::Psrad => return self.mmx_shift(i, 32),
            M::Psllq | M::Psrlq => return self.mmx_shift(i, 64),
            _ => return Err("unsupported packed MMX operation".into()),
        };
        self.words.extend_from_slice(ops);
        Ok(())
    }

    fn mmx_shift(&mut self, i: &Instruction, bits: u32) -> Result<()> {
        let left = matches!(i.mnemonic(), M::Psllw | M::Pslld | M::Psllq);
        let signed = matches!(i.mnemonic(), M::Psraw | M::Psrad);
        if i.op1_kind() == Op::Immediate8 {
            let n = u32::from(i.immediate8()).min(bits);
            self.emit(if n == 0 {
                0x0ea01c02
            } else if left && n == bits {
                0x0f00e402
            } else if left {
                0x4f005402 | ((bits + n) << 16)
            } else {
                (if signed { 0x4f000402 } else { 0x6f000402 }) | ((bits * 2 - n) << 16)
            });
        } else {
            // NEON takes signed bytes, x86 one unsigned 64-bit count.
            self.emit(0x9e660025);
            self.imm(B, u64::from(bits));
            self.emit(0xeb0600bf);
            self.emit(0x9a8630a5);
            if !left {
                self.emit(0xcb0503e5);
            }
            self.emit(0x4e000ca1 | ((bits / 8) << 16));
            let width = (bits.trailing_zeros() - 3) << 22;
            self.emit((if signed { 0x4e214402 } else { 0x6e214402 }) | width);
        }
        Ok(())
    }
}
