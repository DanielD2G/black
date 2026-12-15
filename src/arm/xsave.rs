use super::*;
use crate::native::Cpu;

const X87: u64 = 1;
const SSE: u64 = 2;
const AVX: u64 = 4;
const XCR0: u64 = X87 | SSE | AVX;
const WIDE: u64 = 1;
const SAVE: u64 = 2;

// Standard-format XSAVE keeps bytes 416..512 and the software-owned header
// fields intact. The emitter checks every selected span before entering here.
unsafe extern "C" fn transfer(
    cpu: &mut Cpu,
    legacy: *mut u8,
    header: *mut u8,
    upper: *mut u8,
    mode: u64,
    state: u64,
) -> u32 {
    let mask = cpu.gpr[0] & XCR0;
    let wide = mode & WIDE != 0;
    let mut fx = [0; 512];
    if mode & SAVE != 0 {
        if mask != 0 {
            x87::fxsave(cpu, &mut fx, wide);
            let area = unsafe { &mut *legacy.cast::<[u8; 416]>() };
            if mask & X87 != 0 {
                area[..24].copy_from_slice(&fx[..24]);
                area[32..160].copy_from_slice(&fx[32..160]);
            }
            if mask & (SSE | AVX) != 0 {
                area[24..32].copy_from_slice(&fx[24..32]);
            }
            if mask & SSE != 0 {
                area[160..].copy_from_slice(&fx[160..416]);
            }
            if mask & AVX != 0 {
                let high = unsafe { &mut *upper.cast::<[[u8; 16]; 16]>() };
                for (dst, reg) in high.iter_mut().zip(&cpu.ymm) {
                    dst[..8].copy_from_slice(&reg[2].to_le_bytes());
                    dst[8..].copy_from_slice(&reg[3].to_le_bytes());
                }
            }
        }
        // Without init-state tracking, all enabled components are in use.
        unsafe { header.cast::<u64>().write_unaligned(state | mask) };
        return 0;
    }

    let header = unsafe { &*header.cast::<[u8; 64]>() };
    if state & !XCR0 != 0 || header[8..].iter().any(|&v| v != 0) {
        return 1;
    }
    if mask == 0 {
        return 0;
    }
    let present = state & mask;
    // Merge into a private FX image so invalid MXCSR cannot partially restore
    // the x87 stack. Keep full pointers when a narrow restore skips x87.
    if mask & (X87 | SSE) != (X87 | SSE) {
        x87::fxsave(cpu, &mut fx, true);
    }
    if mask & X87 != 0 && present & X87 == 0 {
        fx[..24].fill(0);
        fx[..2].copy_from_slice(&0x037fu16.to_le_bytes());
        fx[32..160].fill(0);
    }
    if mask & SSE != 0 && present & SSE == 0 {
        fx[160..416].fill(0);
    }
    if present & X87 != 0 || mask & (SSE | AVX) != 0 {
        let area = unsafe { &*legacy.cast::<[u8; 416]>() };
        if present & X87 != 0 {
            fx[..24].copy_from_slice(&area[..24]);
            fx[32..160].copy_from_slice(&area[32..160]);
        }
        if mask & (SSE | AVX) != 0 {
            fx[24..28].copy_from_slice(&area[24..28]);
        }
        if present & SSE != 0 {
            fx[160..416].copy_from_slice(&area[160..]);
        }
    }
    if x87::fxrstor(cpu, &fx, wide || mask & X87 == 0) != 0 {
        return 1;
    }
    if present & AVX != 0 {
        let high = unsafe { &*upper.cast::<[[u8; 16]; 16]>() };
        for (src, reg) in high.iter().zip(&mut cpu.ymm) {
            reg[2] = u64::from_le_bytes(src[..8].try_into().unwrap());
            reg[3] = u64::from_le_bytes(src[8..].try_into().unwrap());
        }
    } else if mask & AVX != 0 {
        for reg in &mut cpu.ymm {
            reg[2..].fill(0);
        }
    }
    0
}

impl Emit {
    fn xsave_span(&mut self, len: usize, write: bool, dst: u32) -> usize {
        let fault = self.checked_range::<false>(len, write, 1);
        self.mov(dst, PTR);
        if write {
            self.words
                .extend_from_slice(&[0xeb11019f, 0x9a9f27eb, 0xaa0b0129]);
        }
        fault
    }

    pub(super) fn xsave(&mut self, i: &Instruction) -> Result<bool> {
        let write = matches!(i.mnemonic(), M::Xsave | M::Xsave64);
        let wide = matches!(i.mnemonic(), M::Xsave64 | M::Xrstor64);
        self.xmm_cache = Default::default();
        self.wrote |= write;
        self.address(i, true)?;
        self.mov(A, VA);
        self.mov(9, 31);
        self.emit(0xf240159f);
        let alignment = self.words.len();
        self.emit(0);
        self.emit(0x910800ac);
        let fault = self.xsave_span(if write { 8 } else { 64 }, write, 6);
        self.words[alignment] = 0x54000001 | (((fault - alignment) as u32) << 5);
        self.mov(VA, A);
        self.get(10, 0);
        self.emit(0x9240094a);
        self.emit(0xf94000c5);
        if !write {
            // x10 selects actual reads. SSE or AVX always loads MXCSR, even
            // when the header requests initial XMM or YMM state.
            self.words
                .extend_from_slice(&[0x8a0a00ab, 0xaa4a054a, 0x927f014a, 0xaa0b014a]);
        }
        self.mov(7, 31);
        self.mov(8, 31);
        let legacy = self.words.len();
        self.emit(0);
        self.xsave_span(416, write, 7);
        let avx = self.words.len();
        self.emit(0);
        self.emit(0x9109018c);
        self.xsave_span(256, write, 8);
        self.words[legacy] = 0xb400000a | (((self.words.len() - legacy) as u32) << 5);
        self.words[avx] = 0x3610000a | (((self.words.len() - avx) as u32) << 5);

        self.words
            .extend_from_slice(&[0xa9bc07e0, 0xa9010fe2, 0xa9027be4, 0xa9037fe9]);
        self.mov(1, 7);
        self.mov(2, 6);
        self.mov(3, 8);
        self.imm(4, (u64::from(write) * SAVE) | (u64::from(wide) * WIDE));
        self.imm(16, transfer as *const () as u64);
        self.emit(0xd63f0200);
        self.mov(A, 0);
        self.words
            .extend_from_slice(&[0xa94333f1, 0xa9427be4, 0xa9410fe2, 0xa8c407e0]);
        if write {
            return Ok(false);
        }
        let ok = self.words.len();
        self.emit(0);
        self.imm(10, 9);
        self.put(TRAP, 10);
        self.imm(10, self.count);
        self.put(DONE, 10);
        self.imm(0, self.ip);
        self.emit(RET);
        self.words[ok] = 0x34000005 | (((self.words.len() - ok) as u32) << 5);
        self.imm(OUT, i.next_ip());
        self.dispatch = true;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::vm;

    fn code(wide: bool, save: bool) -> Vec<u8> {
        let mut code = vec![0xba, 0xff, 0xff, 0xff, 0xff];
        if wide {
            code.push(0x48);
        }
        code.extend([0x0f, 0xae, if save { 0x23 } else { 0x2b }, 0xc3]);
        code
    }

    fn sample(cpu: &mut Cpu) {
        let mut fx = [0; 512];
        fx[..2].copy_from_slice(&0x77fu16.to_le_bytes());
        fx[2..4].copy_from_slice(&0x3800u16.to_le_bytes());
        fx[4] = 0x80;
        fx[8..16].copy_from_slice(&0x123456789abcdef0u64.to_le_bytes());
        fx[16..24].copy_from_slice(&0x88aa778866554433u64.to_le_bytes());
        fx[24..28].copy_from_slice(&0x3f80u32.to_le_bytes());
        fx[39..42].copy_from_slice(&[0x80, 0xff, 0x3f]);
        assert_eq!(x87::fxrstor(cpu, &fx, true), 0);
        cpu.ymm = std::array::from_fn(|j| [1 + j as u64, 2 + j as u64, 3 + j as u64, 4 + j as u64]);
    }

    #[test]
    fn save_masks_preserve_excluded_components_and_software_bytes() {
        for wide in [false, true] {
            let mut v = vm(&code(wide, true));
            let base = v.image.gs + 0x400;
            let p = v.image.offset(base, 832).unwrap();
            v.cpu.gpr[3] = base;
            sample(&mut v.cpu);
            for mask in 0..=7 {
                v.image.mem[p..p + 832].fill(0xaa);
                v.cpu.gpr[0] = mask | 0xffff_ff00;
                let initial = v.cpu.ymm;
                let mut expected = [0xaa; 832];
                let mut fx = [0; 512];
                x87::fxsave(&v.cpu, &mut fx, wide);
                if mask & X87 != 0 {
                    expected[..24].copy_from_slice(&fx[..24]);
                    expected[32..160].copy_from_slice(&fx[32..160]);
                }
                if mask & (SSE | AVX) != 0 {
                    expected[24..32].copy_from_slice(&fx[24..32]);
                }
                if mask & SSE != 0 {
                    expected[160..416].copy_from_slice(&fx[160..416]);
                }
                if mask & AVX != 0 {
                    for (j, reg) in initial.iter().enumerate() {
                        let off = 576 + j * 16;
                        expected[off..off + 8].copy_from_slice(&reg[2].to_le_bytes());
                        expected[off + 8..off + 16].copy_from_slice(&reg[3].to_le_bytes());
                    }
                }
                expected[512] |= mask as u8;
                assert_eq!(v.run(), Ok(mask | 0xffff_ff00));
                assert_eq!(&v.image.mem[p..p + 832], &expected, "{wide} {mask}");
                assert_eq!(v.cpu.ymm, initial);
            }
        }
    }

    #[test]
    fn restore_masks_init_or_merge_each_component() {
        for wide in [false, true] {
            let mut v = vm(&code(wide, false));
            let base = v.image.gs + 0x400;
            v.cpu.gpr[3] = base;
            let p = v.image.offset(base, 832).unwrap();
            v.image.mem[p..p + 832].fill(0);
            v.image.put64(base, 0x27f).unwrap();
            v.image.put64(base + 8, 0xabcdef9876543210).unwrap();
            v.image.put64(base + 24, 0x5f80).unwrap();
            v.image.mem[p + 160..p + 416].fill(0x55);
            v.image.mem[p + 576..p + 832].fill(0x66);
            for mask in 0..=7 {
                for state in 0..=7 {
                    sample(&mut v.cpu);
                    let old = v.cpu.ymm;
                    v.cpu.gpr[0] = mask;
                    v.image.put64(base + 512, state).unwrap();
                    assert_eq!(v.run(), Ok(mask));
                    let mut fx = [0; 512];
                    x87::fxsave(&v.cpu, &mut fx, true);
                    let ip = if mask & X87 == 0 {
                        0x123456789abcdef0
                    } else if state & X87 == 0 {
                        0
                    } else if wide {
                        0xabcdef9876543210
                    } else {
                        0x76543210
                    };
                    assert_eq!(u64::from_le_bytes(fx[8..16].try_into().unwrap()), ip);
                    assert_eq!(
                        v.cpu.x87_control,
                        if mask & X87 == 0 {
                            0x77f
                        } else if state & X87 == 0 {
                            0x37f
                        } else {
                            0x27f
                        }
                    );
                    assert_eq!(
                        v.cpu.mxcsr,
                        if mask & (SSE | AVX) != 0 {
                            0x5f80
                        } else {
                            0x3f80
                        }
                    );
                    for (reg, mut expected) in v.cpu.ymm.iter().zip(old) {
                        if mask & SSE != 0 {
                            expected[..2].fill(if state & SSE == 0 {
                                0
                            } else {
                                0x5555555555555555
                            });
                        }
                        if mask & AVX != 0 {
                            expected[2..].fill(if state & AVX == 0 {
                                0
                            } else {
                                0x6666666666666666
                            });
                        }
                        assert_eq!(*reg, expected, "{wide} {mask} {state}");
                    }
                }
            }
        }
    }

    #[test]
    fn xsave64_roundtrip_across_clobbers_and_mxcsr_dispatch() {
        let mut v = vm(&[
            0x48, 0x0f, 0xae, 0x23, // xsave64 [rbx]
            0xc5, 0xfc, 0x77, 0xdb, 0xe3, // vzeroall, fninit
            0x0f, 0xae, 0x16, // ldmxcsr [rsi]
            0x48, 0x0f, 0xae, 0x2b, // xrstor64 [rbx]
            0xc4, 0xe3, 0x79, 0x1d, 0xc1, 4, // vcvtps2ph xmm1,xmm0,MXCSR
            0xc3,
        ]);
        let base = v.image.gs + 0x400;
        let p = v.image.offset(base, 840).unwrap();
        v.image.mem[p..p + 840].fill(0);
        v.image.put64(base + 832, 0x5f80).unwrap();
        v.cpu.gpr[3] = base;
        v.cpu.gpr[6] = base + 832;
        v.cpu.gpr[0] = 7;
        sample(&mut v.cpu);
        v.cpu.ymm[0][0] = 0xbf801000_3f801000;
        v.cpu.ymm[0][1] = 0;
        let old = v.cpu.x87.clone();
        let mut expected = v.cpu.ymm;
        expected[1] = [0xbc013c00, 0, 0, 0];
        assert_eq!(v.run(), Ok(7));
        assert_eq!(v.cpu.ymm, expected);
        assert_eq!(v.cpu.x87, old);
        assert_eq!(v.cpu.mxcsr, 0x3f80);
        assert_eq!(v.cpu.x87_control, 0x77f);
    }

    #[test]
    fn invalid_restore_is_atomic() {
        for (offset, bad) in [(512, 8), (520, 1u64 << 63), (528, 1), (24, 0x10000)] {
            let mut v = vm(&code(true, false));
            let base = v.image.gs + 0x400;
            let p = v.image.offset(base, 832).unwrap();
            v.image.mem[p..p + 832].fill(0);
            v.image.put64(base + 512, 7).unwrap();
            v.image.put64(base + offset, bad).unwrap();
            v.cpu.gpr[3] = base;
            v.cpu.gpr[0] = 7;
            sample(&mut v.cpu);
            let old = (v.cpu.x87.clone(), v.cpu.ymm, v.cpu.mxcsr, v.cpu.x87_control);
            assert_eq!(v.run().unwrap_err(), "invalid XRSTOR state");
            assert_eq!(
                (v.cpu.x87.clone(), v.cpu.ymm, v.cpu.mxcsr, v.cpu.x87_control),
                old
            );
        }
    }

    #[test]
    fn alignment_permissions_and_omitted_upper_area() {
        for save in [false, true] {
            for (mask, state, misaligned, fault) in [
                (7, 7, false, true),
                (3, 7, false, false),
                (7, 3, false, save),
                (0, 0, true, true),
            ] {
                let mut v = vm(&code(false, save));
                let page = 0x6f40_0010_0000;
                let offset = v.image.mem.len();
                v.image.mem.resize(offset + 4096, 0);
                v.image.windows.push(crate::pe::Window {
                    start: page,
                    size: 4096,
                    offset,
                    protection: 4,
                });
                let base = page + 4096 - 576 - u64::from(misaligned);
                v.image.put64(base + 512, state).unwrap();
                v.cpu.gpr[0] = mask;
                v.cpu.gpr[3] = base;
                sample(&mut v.cpu);
                let old = v.cpu.ymm;
                if fault {
                    assert!(v.run().unwrap_err().contains("memory access"));
                    assert_eq!(v.image.read64(base), Ok(0));
                    assert_eq!(v.cpu.ymm, old);
                } else {
                    assert_eq!(v.run(), Ok(mask));
                }
            }
        }
        let mut v = vm(&code(false, true));
        v.cpu.gpr[0] = 7;
        v.cpu.gpr[3] = v.image.base;
        assert!(v.run().unwrap_err().contains("memory access"));
    }
}
