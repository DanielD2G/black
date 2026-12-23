use super::*;

// The UCRT returns one malloc-owned block, including all the strings pointed
// to by the two arrays in __lc_time_data (msvcrt/locale.c in Wine).
fn time_names(sys: &mut System, img: &mut Image) -> Result<u64> {
    let mut names = Vec::with_capacity(43);
    for list in [&time::DAYS[..], &time::MONTHS[..]] {
        names.extend(list.iter().map(|s| &s[..3]));
        names.extend_from_slice(list);
    }
    names.extend(["AM", "PM", "M/d/yyyy", "dddd, MMMM d, yyyy", "HH:mm:ss"]);
    let bytes: usize = names.iter().map(|s| s.len() + 1).sum();
    let header = 43 * 8 * 2 + 16;
    let base = sys.alloc(img, (header + bytes.next_multiple_of(2) + 2 * bytes) as u64)?;
    let mut data = base + header as u64;
    img.put64(base + 43 * 8, 1 | (1 << 32))?;
    img.put64(base + header as u64 - 8, 0)?;
    for wide in [false, true] {
        data = data.next_multiple_of(2);
        for (i, text) in names.iter().enumerate() {
            img.put64(base + if wide { 352 } else { 0 } + 8 * i as u64, data)?;
            paths::write(img, data, text, wide, text.len())?;
            data += (text.len() as u64 + 1) << wide as u32;
        }
    }
    Ok(base)
}

pub(super) fn names(sys: &mut System, img: &mut Image, op: &str) -> Result<u64> {
    if op.ends_with("tnames") {
        return time_names(sys, img);
    }
    let names = if op.ends_with("days") {
        &time::DAYS[..]
    } else {
        &time::MONTHS[..]
    };
    let mut s = String::new();
    for name in names {
        s.push(':');
        s.push_str(&name[..3]);
        s.push(':');
        s.push_str(name);
    }
    let wide = op.starts_with("_W_");
    let buf = sys.alloc(img, (s.len() as u64 + 1) << wide as u32)?;
    paths::write(img, buf, &s, wide, s.len())?;
    Ok(buf)
}

pub(super) fn timespec(img: &mut Image, out: u64, base: u32, long: bool) -> Result<u64> {
    if out == 0 {
        convert::errno(img, 22)?;
        return Ok(0);
    }
    if base != 1 {
        return Ok(0);
    }
    let Ok(t) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return Ok(0);
    };
    if !long && t.as_secs() > i32::MAX as u64 {
        return Ok(0);
    }
    let width = if long { 8 } else { 4 };
    let p = img.writable(out, width + 4)?;
    img.mem[p..p + width].copy_from_slice(&t.as_secs().to_le_bytes()[..width]);
    img.mem[p + width..p + width + 4]
        .copy_from_slice(&(t.subsec_nanos() / 100 * 100).to_le_bytes());
    Ok(1)
}

pub(super) fn bounded_length(img: &Image, mut ptr: u64, max: u64, wide: bool) -> Result<u64> {
    let step = 1 + wide as usize;
    let mut count = 0;
    while count < max {
        let n = ((4096 - (ptr as usize & 4095)) / step)
            .max(1)
            .min((max - count) as usize);
        let p = img.offset(ptr, n * step)?;
        if let Some(end) = img.mem[p..p + n * step]
            .chunks_exact(step)
            .position(|ch| ch.iter().all(|&b| b == 0))
        {
            return Ok(count + end as u64);
        }
        ptr = ptr
            .checked_add((n * step) as u64)
            .ok_or("string address overflow")?;
        count += n as u64;
    }
    Ok(count)
}

pub(super) fn itow(img: &mut Image, value: i32, out: u64, cap: u64, radix: u32) -> Result<u64> {
    let valid = out != 0 && cap > 0;
    if valid {
        paths::write(img, out, "", true, 0)?;
    }
    if !valid || !(2..=36).contains(&radix) {
        convert::errno(img, 22)?;
        return Ok(22);
    }
    let neg = value < 0 && radix == 10;
    let mut n = if neg {
        value.unsigned_abs()
    } else {
        value as u32
    };
    let mut digits = Vec::with_capacity(32);
    loop {
        digits.push(char::from_digit(n % radix, radix).unwrap());
        n /= radix;
        if n == 0 {
            break;
        }
    }
    if neg {
        digits.push('-');
    }
    if cap <= digits.len() as u64 {
        convert::errno(img, 34)?;
        return Ok(34);
    }
    let text: String = digits.into_iter().rev().collect();
    paths::write(img, out, &text, true, text.len())?;
    Ok(0)
}

impl System {
    pub(super) fn crt_cwd(&mut self, img: &mut Image, buf: u64, cap: i32) -> Result<u64> {
        if cap < 0 || (buf != 0 && cap == 0) {
            convert::errno(img, 22)?;
            return Ok(0);
        }
        let cwd = self.files.directory().to_owned();
        let n = paths::units(&cwd, true);
        let ptr = if buf == 0 {
            let size = (n + 1).max(cap as usize) * 2;
            let Ok(p) = self.alloc(img, size as u64) else {
                convert::errno(img, 12)?;
                return Ok(0);
            };
            p
        } else if n >= cap as usize {
            convert::errno(img, 34)?;
            return Ok(0);
        } else {
            buf
        };
        paths::write(img, ptr, &cwd, true, n)?;
        Ok(ptr)
    }
}
