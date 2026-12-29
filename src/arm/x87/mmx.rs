mod convert;
mod packed;
mod store;
use super::*;

const BASE: usize = std::mem::offset_of!(Cpu, x87);
const STATUS: u32 = ((BASE + std::mem::offset_of!(State, status)) / 2) as u32;
const USED: u32 = (BASE + std::mem::offset_of!(State, used)) as u32;

fn mm_offset(r: R) -> u32 {
    debug_assert!(r.is_mm());
    (BASE + std::mem::offset_of!(State, stack) + r.number() * size_of::<Raw>()) as u32
}

fn mm_disp(r: R) -> u32 {
    (mm_offset(r) - BASE as u32) << 12
}

fn xmm_slot(r: R) -> Result<u32> {
    if !r.is_xmm() || r.number() >= 16 {
        return Err("invalid XMM register".into());
    }
    Ok((std::mem::offset_of!(Cpu, ymm) / 8 + r.number() * 4) as u32)
}

impl Emit {
    pub(super) fn pending_x87(&mut self) {
        self.emit(0x79400009 | (STATUS << 10));
        let skip = self.words.len();
        self.emit(0);
        self.imm(10, 5);
        self.put(TRAP, 10);
        self.imm(10, self.count);
        self.put(DONE, 10);
        self.imm(0, self.ip);
        self.emit(RET);
        self.words[skip] = 0x36380009 | (((self.words.len() - skip) as u32) << 5);
    }

    pub(in crate::arm) fn mmx(&mut self, i: &Instruction) -> Result<()> {
        self.xmm_cache = Default::default();
        let m = i.mnemonic();
        let src = i.op1_register();
        let chain = self
            .mmx_chain
            .take()
            .filter(|(end, _)| *end == self.words.len());
        let empty = matches!(m, M::Emms | M::Femms);
        let transition = chain.is_none() && (empty || src.is_mm() || i.op0_register().is_mm());
        if transition && !self.x87_checked {
            self.pending_x87();
        }
        if empty {
            self.emit(0x3900001f | (USED << 10));
            return Ok(());
        }
        let mut valid = chain.map_or(0, |(_, mask)| mask);
        let mut restore_fpcr = None;
        if m == M::Maskmovq {
            self.maskmovq(i)?;
        } else if matches!(
            m,
            M::Movd
                | M::Movntq
                | M::Movdq2q
                | M::Movq2dq
                | M::Cvtpi2ps
                | M::Cvtpi2pd
                | M::Cvtps2pi
                | M::Cvtpd2pi
                | M::Cvttps2pi
                | M::Cvttpd2pi
        ) || (m == M::Movq && !(src.is_mm() && i.op0_register().is_mm()))
        {
            self.mmx_move(i)?;
            valid = 0;
        } else {
            restore_fpcr = self.mmx_packed(i, valid)?;
            if i.op0_register().is_mm() {
                valid |= 1 << i.op0_register().number();
            }
        }
        // Commit TOP and tags only after any guest memory guard has succeeded.
        if transition {
            self.emit(0x79400009 | (STATUS << 10));
            self.emit(0x33150be9);
            self.emit(0x79000009 | (STATUS << 10));
            self.imm(9, 255);
            self.emit(0x39000009 | (USED << 10));
        }
        if let Some(word) = restore_fpcr {
            self.emit(word);
        }
        if valid != 0 {
            self.mmx_chain = Some((self.words.len(), valid));
        }
        Ok(())
    }

    fn mmx_move(&mut self, i: &Instruction) -> Result<()> {
        let m = i.mnemonic();
        let src = i.op1_register();
        let dst = i.op0_register();
        if src.is_mm() {
            self.emit(0x91000009 | (mm_offset(src) << 10));
            self.emit(0xf9400125);
        } else if matches!(m, M::Cvtps2pi | M::Cvtpd2pi | M::Cvttps2pi | M::Cvttpd2pi) {
            self.float_pair_to_mm(i)?;
        } else if m == M::Movdq2q {
            self.get(A, xmm_slot(src)?);
        } else {
            self.load(i, 1, A)?;
        }
        if dst.is_mm() {
            self.emit(0x91000009 | (mm_offset(dst) << 10));
            self.emit(0xf9000125);
            self.imm(10, 65535);
            self.emit(0x7900112a);
        } else if matches!(m, M::Movq | M::Movd | M::Movntq) {
            self.store(i, A)?;
        } else {
            let slot = xmm_slot(dst)?;
            match m {
                M::Movq2dq => {
                    self.put(slot, A);
                    self.put(slot + 1, 31);
                }
                M::Cvtpi2ps => {
                    self.mm_to_singles();
                    self.emit(0xfd000000 | (slot << 10));
                }
                M::Cvtpi2pd => {
                    self.words
                        .extend_from_slice(&[0x9e6700a0, 0x0f20a400, 0x4e61d800]);
                    self.emit(0x3d800000 | ((slot / 2) << 10));
                }
                _ => return Err("unsupported MMX form".into()),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::vm;

    #[test]
    fn physical_slots_ignore_top_and_emms_keeps_bits() {
        for empty in [false, true] {
            let mut code = vec![
                0xf2, 0x0f, 0xd6, 0xf9, 0x0f, 0x6f, 0xf7, 0xf3, 0x0f, 0xd6, 0xc6,
            ];
            if empty {
                code.extend([0x0f, 0x77]);
            }
            code.push(0xc3);
            let mut v = vm(&code);
            v.cpu.x87.status = TOP | C2;
            v.cpu.x87.used = 1;
            v.cpu.x87.stack[0] = pack(0x1234, 9);
            let x = 0x81234567feed1234;
            v.cpu.ymm[0] = [1, 2, 3, 4];
            v.cpu.ymm[1] = [x, 6, 7, 8];
            v.run().unwrap();
            assert_eq!(v.cpu.ymm[0], [x, 0, 3, 4]);
            assert_eq!(v.cpu.ymm[1], [x, 6, 7, 8]);
            assert_eq!(v.cpu.x87.status, C2);
            assert_eq!(v.cpu.x87.used, if empty { 0 } else { 255 });
            assert_eq!(v.cpu.x87.stack[0], pack(0x1234, 9));
            assert_eq!(v.cpu.x87.stack[6], pack(x, 0xffff));
            assert_eq!(v.cpu.x87.stack[7], pack(x, 0xffff));
        }
    }

    #[test]
    fn conversions_and_memory_roundtrip() {
        for (a, b) in [
            (0, 1),
            (-1, 17),
            (i32::MAX, i32::MIN),
            (16777217, -16777219),
        ] {
            let mut v = vm(&[
                0x0f, 0x6f, 0x38, 0x0f, 0x7f, 0x3b, 0x0f, 0x2a, 0xc7, 0x66, 0x0f, 0x2a, 0xcf, 0xc3,
            ]);
            let raw = u64::from(a as u32) | (u64::from(b as u32) << 32);
            let p = v.image.gs + 0x401;
            v.image.put64(p, raw).unwrap();
            v.cpu.gpr[0] = p;
            v.cpu.gpr[3] = p + 13;
            v.cpu.ymm[0] = [1, 2, 3, 4];
            v.cpu.ymm[1] = [5, 6, 7, 8];
            v.run().unwrap();
            assert_eq!(v.image.read64(p + 13).unwrap(), raw);
            let single = u64::from((a as f32).to_bits()) | (u64::from((b as f32).to_bits()) << 32);
            assert_eq!(v.cpu.ymm[0], [single, 2, 3, 4]);
            assert_eq!(
                v.cpu.ymm[1],
                [(a as f64).to_bits(), (b as f64).to_bits(), 7, 8]
            );
        }
    }

    #[test]
    fn faults_leave_tags_top_and_data_intact() {
        for op in [0x6f, 0x7f] {
            for pending in [0, 128] {
                let mut v = vm(&[0x0f, op, 0x38, 0xc3]);
                v.cpu.gpr[0] = 0;
                v.cpu.x87.status = TOP | C1 | pending;
                v.cpu.x87.used = 128;
                v.cpu.x87.stack[7] = pack(7, 11);
                let reason = v.run().unwrap_err();
                if pending == 0 {
                    assert!(reason.contains("memory access"), "{reason}");
                } else {
                    assert_eq!(reason, "unmasked x87 exception");
                }
                assert_eq!(v.cpu.x87.status, TOP | C1 | pending);
                assert_eq!(v.cpu.x87.used, 128);
                assert_eq!(v.cpu.x87.stack[7], pack(7, 11));
            }
        }
        let mut v = vm(&[0x66, 0x0f, 0x2a, 0x00, 0xc3]);
        let p = v.image.gs + 0x401;
        v.image.put64(p, 3).unwrap();
        v.cpu.gpr[0] = p;
        v.cpu.x87.status = TOP | 128;
        v.run().unwrap();
        assert_eq!(v.cpu.ymm[0][0], 3f64.to_bits());
        assert_eq!(v.cpu.x87.status, TOP | 128);
        assert_eq!(v.cpu.x87.used, 0);
    }
}
