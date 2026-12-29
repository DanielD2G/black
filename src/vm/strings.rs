use super::*;
use iced_x86::{Instruction, OpKind};

pub(crate) fn compare(i: &Instruction) -> bool {
    (i.op1_kind() == OpKind::MemoryESRDI
        && matches!(
            i.mnemonic(),
            Mnemonic::Scasb | Mnemonic::Scasw | Mnemonic::Scasd | Mnemonic::Scasq
        ))
        || (i.op0_kind() == OpKind::MemorySegRSI
            && i.op1_kind() == OpKind::MemoryESRDI
            && matches!(
                i.mnemonic(),
                Mnemonic::Cmpsb | Mnemonic::Cmpsw | Mnemonic::Cmpsd | Mnemonic::Cmpsq
            ))
}

fn read(img: &Image, addr: u64, width: usize) -> Result<u64> {
    let pos = img.offset(addr, width)?;
    let mut bytes = [0; 8];
    bytes[..width].copy_from_slice(&img.mem[pos..pos + width]);
    Ok(u64::from_le_bytes(bytes))
}

fn flags(cpu: &mut Cpu, a: u64, b: u64, width: usize) {
    let sign = 1u64 << (width * 8 - 1);
    let value = a.wrapping_sub(b);
    let overflow = (a ^ b) & (a ^ value) & sign != 0;
    cpu.nzcv = (u64::from(value & sign != 0) << 31)
        | (u64::from(a == b) << 30)
        | (u64::from(a >= b) << 29)
        | (u64::from(overflow) << 28);
    cpu.parity = ((a ^ b) << 32) | (value & 255);
}

fn scan_bytes(img: &Image, ptr: u64, needle: u8, count: u64) -> Result<(u64, u64)> {
    let len = (4096 - (ptr & 4095)).min(count) as usize;
    let Ok(off) = img.offset(ptr, len) else {
        return Ok((1, read(img, ptr, 1)?));
    };
    let buf = &img.mem[off..off + len];
    let hit = unsafe { libc::memchr(buf.as_ptr().cast(), needle.into(), len) };
    let last = if hit.is_null() {
        len - 1
    } else {
        hit as usize - buf.as_ptr() as usize
    };
    Ok(((last + 1) as u64, buf[last] as u64))
}

pub(super) fn execute(cpu: &mut Cpu, img: &Image, i: &Instruction) -> Result<bool> {
    let width = i.memory_size().size();
    let repeated = i.has_rep_prefix() || i.has_repne_prefix();
    let scan = i.op0_kind() != OpKind::MemorySegRSI;
    let base = cpu.segment_base(i.segment_prefix());
    let forward = cpu.user_flags & Cpu::DF == 0;
    let mask = u64::MAX >> (64 - width * 8);
    let mut remaining = if repeated { cpu.gpr[1] } else { 1 };
    let mut budget = 65536;
    while remaining != 0 {
        let a = if scan {
            cpu.gpr[0] & mask
        } else {
            read(img, base.wrapping_add(cpu.gpr[6]), width)?
        };
        let (n, b) = if scan && forward && width == 1 && i.has_repne_prefix() {
            scan_bytes(img, cpu.gpr[7], a as u8, remaining.min(budget))?
        } else {
            (1, read(img, cpu.gpr[7], width)?)
        };
        let step = n * width as u64;
        let step = if forward { step } else { step.wrapping_neg() };
        if !scan {
            cpu.gpr[6] = cpu.gpr[6].wrapping_add(step);
        }
        cpu.gpr[7] = cpu.gpr[7].wrapping_add(step);
        remaining -= n;
        if repeated {
            cpu.gpr[1] = remaining;
        }
        flags(cpu, a, b, width);
        if remaining == 0 || (a == b) == i.has_repne_prefix() {
            break;
        }
        budget -= n;
        if budget == 0 {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unbounded_search_stops_on_last_mapped_byte_and_count_zero_preserves_flags() {
        let mut v = crate::tests::vm(&[0xf2, 0xae, 0xc3]);
        let end = v.image.base + v.image.main_len as u64;
        let ptr = end - 4103;
        let p = v.image.writable(ptr, 4103).unwrap();
        v.image.mem[p..p + 4103].fill(42);
        v.image.mem[p + 4102] = 0;
        let i = Decoder::with_ip(64, &[0xf2, 0xae], 0, DecoderOptions::NONE).decode();
        v.cpu.gpr[1] = u64::MAX;
        v.cpu.gpr[7] = ptr;
        assert_eq!(execute(&mut v.cpu, &v.image, &i), Ok(true));
        assert_eq!(v.cpu.gpr[7], end);
        assert_eq!(v.cpu.gpr[1], u64::MAX - 4103);
        assert_eq!(v.cpu.flags() & 0x8d5, 0x44);
        v.cpu.gpr[1] = 0;
        v.cpu.set_flags(0x8d5);
        assert_eq!(execute(&mut v.cpu, &v.image, &i), Ok(true));
        assert_eq!(v.cpu.gpr[7], end);
        assert_eq!(v.cpu.flags() & 0x8d5, 0x8d5);
    }

    #[test]
    fn compare_string_flags_match_subtraction_for_all_byte_pairs() {
        let mut cpu = Cpu::default();
        for a in 0..=255u64 {
            for b in 0..=255u64 {
                flags(&mut cpu, a, b, 1);
                let (value, overflow) = (a as i8).overflowing_sub(b as i8);
                let expected = u64::from(a < b)
                    | (u64::from(value.count_ones().is_multiple_of(2)) << 2)
                    | (u64::from(a & 15 < b & 15) << 4)
                    | (u64::from(value == 0) << 6)
                    | (u64::from(value < 0) << 7)
                    | (u64::from(overflow) << 11);
                assert_eq!(cpu.flags() & 0x8d5, expected, "{a} - {b}");
            }
        }
    }

    #[test]
    fn compares_forward_and_reverse_with_repeat_prefixes_and_single_step() {
        for width in [1usize, 2, 4, 8] {
            for scan in [false, true] {
                for reverse in [false, true] {
                    for prefix in [0, 0xf2, 0xf3] {
                        let mut code = vec![0xb9, 7, 0, 0, 0];
                        if prefix != 0 {
                            code.push(prefix);
                        }
                        if width == 2 {
                            code.push(0x66);
                        }
                        if width == 8 {
                            code.push(0x48);
                        }
                        code.push(if scan { 0xae } else { 0xa6 } + u8::from(width != 1));
                        code.push(0xc3);
                        let mut v = crate::tests::vm(&code);
                        let step = if reverse {
                            -(width as i64)
                        } else {
                            width as i64
                        };
                        let source = v.image.stack - 256;
                        let dest = v.image.stack - 128;
                        let first = if prefix == 0xf3 { 0 } else { 1 };
                        for n in 0..3 {
                            let p = v
                                .image
                                .writable(dest.wrapping_add_signed(n * step), width)
                                .unwrap();
                            v.image.mem[p..p + width].fill(if n < 2 { first } else { 1 - first });
                            let p = v
                                .image
                                .writable(source.wrapping_add_signed(n * step), width)
                                .unwrap();
                            v.image.mem[p..p + width].fill(0);
                        }
                        v.cpu.user_flags = if reverse { Cpu::DF } else { 0 };
                        v.cpu.gpr[6] = source;
                        v.cpu.gpr[7] = dest;
                        assert_eq!(v.run(), Ok(0));
                        let n = if prefix == 0 { 1 } else { 3 };
                        assert_eq!(v.cpu.gpr[1], if prefix == 0 { 7 } else { 4 });
                        assert_eq!(
                            v.cpu.gpr[6],
                            if scan {
                                source
                            } else {
                                source.wrapping_add_signed(n * step)
                            }
                        );
                        assert_eq!(v.cpu.gpr[7], dest.wrapping_add_signed(n * step));
                        assert_eq!(v.cpu.flags() & 0x41, if prefix == 0xf2 { 0x40 } else { 1 });
                        assert_eq!(v.cpu.user_flags & Cpu::DF != 0, reverse);
                    }
                }
            }
        }
    }
}
