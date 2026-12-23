use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::fmt::Write;

pub(super) fn encode(img: &mut Image, cpu: &Cpu, wide: bool) -> Result<u64> {
    let (src, len, flags, out) = (
        cpu.gpr[1],
        cpu.gpr[2] as u32 as usize,
        cpu.gpr[8] as u32,
        cpu.gpr[9],
    );
    let size = img.read64(cpu.gpr[4] + 40)?;
    if src == 0 || size == 0 || len > 32 << 20 {
        return fail(img, 87);
    }
    let Ok(i) = img.offset(src, len) else {
        return fail(img, 87);
    };
    let data = &img.mem[i..i + len];
    let sep = if flags & 0x80000000 != 0 {
        "\n"
    } else if flags & 0x40000000 != 0 {
        ""
    } else {
        "\r\n"
    };
    let mut text = String::new();
    let format = flags & 0x0fffffff;
    match format {
        0 | 1 | 3 | 9 => {
            let label = match format {
                0 => "CERTIFICATE",
                3 => "NEW CERTIFICATE REQUEST",
                9 => "X509 CRL",
                _ => "",
            };
            if !label.is_empty() {
                write!(text, "-----BEGIN {label}-----{sep}").unwrap();
            }
            for line in data.chunks(48) {
                STANDARD.encode_string(line, &mut text);
                text.push_str(sep);
            }
            if !label.is_empty() {
                write!(text, "-----END {label}-----{sep}").unwrap();
            }
        }
        4 | 12 => {
            for (i, v) in data.iter().enumerate() {
                if i != 0 && format == 4 {
                    text.push_str(match i % 16 {
                        0 => sep,
                        8 => "  ",
                        _ => " ",
                    });
                }
                write!(text, "{v:02x}").unwrap();
            }
            text.push_str(sep);
        }
        _ => return fail(img, 87),
    }
    let Ok(n) = img.writable(size, 4) else {
        return fail(img, 87);
    };
    let need = text.len() + 1;
    let cap = count(img, size)? as usize;
    if out == 0 || cap < need {
        if out == 0 || format != 12 {
            img.mem[n..n + 4].copy_from_slice(&(need as u32).to_le_bytes());
        }
        return if out == 0 { Ok(1) } else { fail(img, 234) };
    }
    let width = if wide { 2 } else { 1 };
    let Ok(p) = img.writable(out, need * width) else {
        return fail(img, 87);
    };
    let dst = &mut img.mem[p..p + need * width];
    dst.fill(0);
    for (v, byte) in dst.iter_mut().step_by(width).zip(text.bytes()) {
        *v = byte;
    }
    img.mem[n..n + 4].copy_from_slice(&(text.len() as u32).to_le_bytes());
    Ok(1)
}
