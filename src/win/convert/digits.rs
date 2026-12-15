use super::*;
use std::io::Write;

const CAP: usize = 349;

fn scientific(value: f64, precision: usize, buf: &mut [u8; CAP + 8]) -> i32 {
    let mut out = buf.as_mut_slice();
    write!(out, "{value:.precision$e}").unwrap();
    let end = CAP + 8 - out.len();
    let exponent = &buf[precision + 2 + usize::from(precision != 0)..end];
    let neg = exponent[0] == b'-';
    let exp = exponent[usize::from(neg)..]
        .iter()
        .fold(0, |n, &d| n * 10 + i32::from(d - b'0'));
    if neg { 1 - exp } else { 1 + exp }
}

pub(crate) fn digit_outputs(img: &Image, cpu: &Cpu, secure: bool) -> Result<[u64; 4]> {
    if !secure {
        return Ok([img.teb + 0x6100, CAP as u64, cpu.gpr[8], cpu.gpr[9]]);
    }
    let args = cpu.gpr[4].checked_add(40).ok_or("CRT arguments")?;
    let p = img.offset(args, 16)?;
    let read = |at| u64::from_le_bytes(img.mem[at..at + 8].try_into().unwrap());
    Ok([cpu.gpr[1], cpu.gpr[2], read(p), read(p + 8)])
}

pub(in crate::win) fn digits(img: &mut Image, cpu: &Cpu, op: &str) -> Result<u64> {
    let secure = op.ends_with("_s");
    let fixed = op.starts_with("_f");
    let [dst, cap, dec, sign] = digit_outputs(img, cpu, secure)?;
    let (bits, count) = if secure {
        (cpu.ymm[2][0], cpu.gpr[9] as i32)
    } else {
        (cpu.ymm[0][0], cpu.gpr[2] as i32)
    };
    let error = |img: &mut Image, code| {
        errno(img, code)?;
        Ok(if secure { u64::from(code) } else { 0 })
    };
    if dst == 0 || cap == 0 || dec == 0 || sign == 0 || (!fixed && !secure && count == 0) {
        return error(img, 22);
    }
    let dp = img.writable(dec, 4)?;
    let sp = img.writable(sign, 4)?;
    let value = f64::from_bits(bits).abs();
    let mut buf = [0u8; CAP + 8];
    let mut point = if fixed && value.is_finite() {
        scientific(value, 18, &mut buf)
    } else {
        1
    };
    let requested = i64::from(count) + if fixed { i64::from(point) } else { 0 };
    // The CRT reserves a carry digit and a terminator before rounding.
    let max = (CAP - 2) as i64;
    let n = if secure {
        requested
    } else {
        requested.min(max)
    };
    if n.max(0) as u64 + 2 > cap || n > max {
        let p = img.writable(dst, 1)?;
        img.mem[p] = 0;
        return error(img, 34);
    }
    let mut len = n.max(0) as usize;
    if !value.is_finite() {
        let text: &[u8] = if value.is_infinite() {
            b"1#INF"
        } else if bits == 0xfff8_0000_0000_0000 {
            b"1#IND"
        } else if bits & (1 << 51) == 0 {
            b"1#SNAN"
        } else {
            b"1#QNAN"
        };
        buf[..len].fill(b'0');
        let take = text.len().min(len);
        buf[..take].copy_from_slice(&text[..take]);
    } else if n > 0 {
        let old = point;
        point = scientific(value, len - 1, &mut buf);
        if len > 1 {
            buf.copy_within(2..=len, 1);
        }
        float::adjust_half(&mut buf[..len], value.to_bits(), n as i32 - point);
        if fixed && point > old {
            buf[len] = b'0';
            len += 1;
        }
    } else if fixed && n == 0 && buf[0] >= b'5' {
        buf[0] = b'1';
        point += 1;
        len = 1;
    }
    buf[len] = 0;
    let p = img.writable(dst, len + 1)?;
    img.mem[p..p + len + 1].copy_from_slice(&buf[..=len]);
    img.mem[dp..dp + 4].copy_from_slice(&point.to_le_bytes());
    img.mem[sp..sp + 4].copy_from_slice(&((bits >> 63) as u32).to_le_bytes());
    Ok(if secure { 0 } else { dst })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_spans_and_storage_are_checked_per_thread() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack - 96;
        cpu.ymm[0][0] = 1.5f64.to_bits();
        cpu.gpr[8] = img.stack - 16;
        cpu.gpr[9] = img.stack - 12;
        assert_eq!(digits(&mut img, &cpu, "_ecvt"), Ok(0));
        assert_eq!(img.read64(img.teb + 0x6050).unwrap() as u32, 22);
        cpu.gpr[2] = i32::MAX as u64;
        let a = digits(&mut img, &cpu, "_ecvt").unwrap();
        let p = img.offset(a, CAP).unwrap();
        assert_eq!(&img.mem[p..p + 2], b"15");
        assert_eq!(img.mem[p + CAP - 2], 0);
        img.teb = img.stack - 0x8000;
        cpu.ymm[0][0] = 2f64.to_bits();
        cpu.gpr[2] = 3;
        let b = digits(&mut img, &cpu, "_fcvt").unwrap();
        assert_ne!(a, b);
        assert_eq!(&img.mem[p..p + 2], b"15");
        assert_eq!(digits(&mut img, &cpu, "_ecvt"), Ok(b));
        img.put64(cpu.gpr[4] + 40, cpu.gpr[8]).unwrap();
        img.put64(cpu.gpr[4] + 48, cpu.gpr[9]).unwrap();
        cpu.gpr[1] = b;
        cpu.ymm[2][0] = 1.25f64.to_bits();
        cpu.gpr[9] = 2;
        assert_eq!(digits(&mut img, &cpu, "_fcvt_s"), Ok(34));
        assert_eq!(img.read64(b).unwrap() as u8, 0);
        assert_eq!(img.read64(img.teb + 0x6050).unwrap() as u32, 34);
        cpu.gpr[2] = 5;
        cpu.gpr[1] = u64::MAX;
        assert!(digits(&mut img, &cpu, "_fcvt_s").is_err());
        cpu.gpr[1] = 0;
        assert_eq!(digits(&mut img, &cpu, "_ecvt_s"), Ok(22));
    }

    #[test]
    fn significand_position_and_legacy_rounding_use_the_win64_abi() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let mut cpu = Cpu::default();
        let dec = img.stack - 80;
        let sign = dec + 4;
        let dest = img.stack - 1024;
        for (base, value, count, digits, point) in [
            ("_ecvt", -0.0125_f64, 6, "125000", -1_i32),
            ("_ecvt", -0.0, 3, "000", 1),
            ("_ecvt", 2.5, 1, "3", 1),
            ("_ecvt", 1.25, 2, "13", 1),
            ("_ecvt", 9.999, 3, "100", 2),
            ("_ecvt", f64::from_bits(1), 5, "49407", -323),
            ("_ecvt", f64::MAX, 4, "1798", 309),
            ("_fcvt", 9.999, 2, "1000", 2),
            ("_fcvt", -0.006, 2, "1", -1),
            ("_fcvt", 0.0000123, 2, "", -4),
            ("_fcvt", 123.45, -1, "12", 3),
            ("_fcvt", 2.5, 0, "3", 1),
            ("_fcvt", 0., 3, "0000", 1),
        ] {
            for secure in [false, true] {
                cpu.gpr[4] = img.stack - 192;
                let mut name = format!("api-ms-win-crt-convert-l1-1-0.dll!{base}");
                if secure {
                    name.push_str("_s");
                    cpu.gpr[1] = dest;
                    cpu.gpr[2] = CAP as u64;
                    cpu.ymm[2][0] = value.to_bits();
                    cpu.gpr[9] = count as u64;
                    img.put64(cpu.gpr[4] + 40, dec).unwrap();
                    img.put64(cpu.gpr[4] + 48, sign).unwrap();
                } else {
                    cpu.ymm[0][0] = value.to_bits();
                    cpu.gpr[2] = count as u64;
                    cpu.gpr[8] = dec;
                    cpu.gpr[9] = sign;
                }
                errno(&mut img, 19).unwrap();
                sys.call(&name, &mut cpu, &mut img, false, &[]).unwrap();
                assert_eq!(cpu.gpr[0], if secure { 0 } else { img.teb + 0x6100 });
                let p = img
                    .offset(if secure { dest } else { cpu.gpr[0] }, digits.len() + 1)
                    .unwrap();
                assert_eq!(
                    &img.mem[p..p + digits.len()],
                    digits.as_bytes(),
                    "{name} {value} {count}"
                );
                assert_eq!(img.mem[p + digits.len()], 0);
                assert_eq!(img.read64(dec).unwrap() as i32, point);
                assert_eq!(
                    img.read64(sign).unwrap() as u32,
                    u32::from(value.is_sign_negative())
                );
                assert_eq!(img.read64(img.teb + 0x6050).unwrap() as u32, 19);
            }
        }
    }
}
