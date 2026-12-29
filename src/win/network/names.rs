use super::*;
use socket::{address, get, put_address};
use std::net::{IpAddr, SocketAddr};

fn write_text(img: &mut Image, ptr: u64, s: &str, wide: bool) -> Result<()> {
    let step = if wide { 2 } else { 1 };
    let n = (s.len() + 1) * step;
    let p = img.writable(ptr, n)?;
    let dst = &mut img.mem[p..p + n];
    dst.fill(0);
    for (byte, c) in dst.iter_mut().step_by(step).zip(s.bytes()) {
        *byte = c;
    }
    Ok(())
}

/// Writes a pointer for the program, which a 32-bit one reads in 4 bytes.
fn put_word(img: &mut Image, ptr: u64, value: u64) -> Result<()> {
    if crate::wow::enabled() {
        img.put32(ptr, value as u32)
    } else {
        img.put64(ptr, value)
    }
}

fn error(img: &mut Image, code: u32, ptr: bool) -> Result<u64> {
    set_error(img, code)?;
    Ok(if ptr { 0 } else { code as u64 })
}

impl System {
    // Like Winsock's thread-local HOSTENT, valid until the next lookup by this thread.
    fn net_scratch(&mut self, img: &mut Image) -> Result<u64> {
        if let Some(ptr) = self.sockets.scratch.get(&img.tid) {
            return Ok(*ptr);
        }
        let ptr = self.alloc(img, 128)?;
        self.allocations.remove(&ptr);
        self.sockets.scratch.insert(img.tid, ptr);
        Ok(ptr)
    }
    pub(super) fn socket_names(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4];
        let wide = op.ends_with('W');
        match op {
            "#11" | "inet_addr" => {
                let ip = string(img, a, false)
                    .ok()
                    .and_then(|s| s.parse::<Ipv4Addr>().ok());
                Ok(ip.map_or(u32::MAX, |x| u32::from_le_bytes(x.octets())) as u64)
            }
            "#12" | "inet_ntoa" => {
                let ptr = self.net_scratch(img)?;
                write_text(
                    img,
                    ptr,
                    &Ipv4Addr::from((a as u32).to_le_bytes()).to_string(),
                    false,
                )?;
                Ok(ptr)
            }
            "freeaddrinfo" | "FreeAddrInfoW" | "FreeAddrInfoExW" => {
                if let Some(n) = self.sockets.addresses.remove(&a) {
                    self.allocations.insert(a, n);
                    self.free(a);
                }
                Ok(0)
            }
            "#53" | "getprotobyname" => {
                let name = string(img, a, false)
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let proto = match name.as_str() {
                    "tcp" => 6,
                    "udp" => 17,
                    "icmp" => 1,
                    _ => return error(img, 11004, true),
                };
                let ptr = self.net_scratch(img)?;
                let word = if crate::wow::enabled() { 4 } else { 8 };
                put_word(img, ptr, ptr + 32)?;
                put_word(img, ptr + word, ptr + 24)?;
                img.put64(ptr + 2 * word, proto)?;
                img.put64(ptr + 24, 0)?;
                write_text(img, ptr + 32, &name, false)?;
                Ok(ptr)
            }
            "#51" | "#52" | "gethostbyaddr" | "gethostbyname" => {
                if self.winsock == 0 {
                    return error(img, 10093, true);
                }
                let ip = if matches!(op, "#51" | "gethostbyaddr") {
                    if b as u32 != 4 || c as u32 != 2 {
                        return error(img, 10014, true);
                    }
                    let Ok(v) = get(img, a) else {
                        return error(img, 10014, true);
                    };
                    let ip = Ipv4Addr::from(v.to_le_bytes());
                    if !ip.is_loopback() {
                        return error(img, 11001, true);
                    }
                    ip
                } else {
                    let name = string(img, a, false).unwrap_or_default();
                    if name.is_empty()
                        || name.eq_ignore_ascii_case("BLACK")
                        || name.eq_ignore_ascii_case("localhost")
                    {
                        Ipv4Addr::LOCALHOST
                    } else if let Ok(ip) = name.parse() {
                        ip
                    } else {
                        return error(img, 11001, true);
                    }
                };
                let ptr = self.net_scratch(img)?;
                let word = if crate::wow::enabled() { 4 } else { 8 };
                for (i, x) in [ptr + 64, ptr + 32, 0x40002, ptr + 40, 0, ptr + 56, 0]
                    .into_iter()
                    .enumerate()
                {
                    let at = match i {
                        0..4 => i as u64 * word,
                        4 => 32,
                        _ => 40 + (i as u64 - 5) * word,
                    };
                    put_word(img, ptr + at, x)?;
                }
                img.put64(ptr + 56, u32::from_le_bytes(ip.octets()).into())?;
                write_text(
                    img,
                    ptr + 64,
                    if ip.is_loopback() {
                        "localhost"
                    } else {
                        "BLACK"
                    },
                    false,
                )?;
                Ok(ptr)
            }
            "getnameinfo" | "GetNameInfoW" => {
                let Ok(addr) = address(img, a, b as u32) else {
                    return error(img, 10014, false);
                };
                let service = img.read64(sp + 40)?;
                let size = img.read64(sp + 48)? as u32;
                let flags = img.read64(sp + 56)? as u32;
                let host = if flags & 2 == 0 && addr.ip().is_loopback() {
                    "localhost".to_owned()
                } else if flags & 4 != 0 {
                    return error(img, 11001, false);
                } else {
                    addr.ip().to_string()
                };
                for (ptr, cap, s) in [
                    (c, d as u32, host),
                    (service, size, addr.port().to_string()),
                ] {
                    if ptr != 0
                        && (cap as usize <= s.len() || write_text(img, ptr, &s, wide).is_err())
                    {
                        return error(img, 10014, false);
                    }
                }
                Ok(0)
            }
            _ => {
                let ex = op == "GetAddrInfoExW";
                let (hints, out) = if ex {
                    (img.read64(sp + 40)?, img.read64(sp + 48)?)
                } else {
                    (c, d)
                };
                if img.put64(out, 0).is_err() {
                    return error(img, 10014, false);
                }
                if self.winsock == 0 {
                    return error(img, 10093, false);
                }
                if ex && (img.read64(sp + 64)? != 0 || img.read64(sp + 72)? != 0) {
                    return error(img, 10045, false);
                }
                if a == 0 && b == 0 {
                    return error(img, 11001, false);
                }
                let (flags, family, kind, protocol) = if hints == 0 {
                    (0, 0, 0, 0)
                } else {
                    let Ok(x) = img.read64(hints) else {
                        return error(img, 10014, false);
                    };
                    let Ok(y) = img.read64(hints + 8) else {
                        return error(img, 10014, false);
                    };
                    (x as u32, (x >> 32) as u32, y as u32, (y >> 32) as u32)
                };
                if !matches!(family, 0 | 2 | 23) {
                    return error(img, 10047, false);
                }
                let port = if b == 0 {
                    0
                } else {
                    match string(img, b, wide).as_deref() {
                        Ok("http") => 80,
                        Ok("https") => 443,
                        Ok(s) => match s.parse::<u16>() {
                            Ok(n) => n,
                            Err(_) => return error(img, 10109, false),
                        },
                        _ => return error(img, 10014, false),
                    }
                };
                let name = if a == 0 {
                    String::new()
                } else {
                    let Ok(name) = string(img, a, wide) else {
                        return error(img, 10014, false);
                    };
                    name
                };
                // Never perform a blocking resolver call under the VM lock.
                let ip = if let Ok(ip) = name.parse::<IpAddr>() {
                    ip
                } else if a == 0
                    || flags & 4 == 0
                        && (name.eq_ignore_ascii_case("localhost")
                            || name.eq_ignore_ascii_case("black")
                            || name.is_empty())
                {
                    match (family, a == 0 && flags & 1 != 0) {
                        (23, true) => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
                        (23, false) => IpAddr::V6(Ipv6Addr::LOCALHOST),
                        (_, true) => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
                        (_, false) => IpAddr::V4(Ipv4Addr::LOCALHOST),
                    }
                } else {
                    return error(img, 11001, false);
                };
                if family != 0 && (family == 2) != ip.is_ipv4() {
                    return error(img, 11001, false);
                }
                if self.sockets.addresses.len() >= 4096 {
                    return error(img, 8, false);
                }
                let len = if ip.is_ipv4() { 16 } else { 28 };
                let Ok(ptr) = self.alloc(img, 256) else {
                    return error(img, 8, false);
                };
                let i = img.writable(ptr, 256)?;
                img.mem[i..i + 256].fill(0);
                img.put64(
                    ptr,
                    if ip.is_ipv4() {
                        2u64 << 32
                    } else {
                        23u64 << 32
                    },
                )?;
                img.put64(ptr + 8, u64::from(kind) | (u64::from(protocol) << 32))?;
                // The length, the name, the address and the next one.
                let word = if crate::wow::enabled() { 4 } else { 8 };
                put_word(img, ptr + 16, len)?;
                put_word(img, ptr + 16 + 2 * word, ptr + 80)?;
                if flags & 2 != 0 && !name.is_empty() {
                    put_word(img, ptr + 16 + word, ptr + 112)?;
                    write_text(img, ptr + 112, &name, wide)?;
                }
                put_address(img, ptr + 80, 0, SocketAddr::new(ip, port))
                    .map_err(|_| "addrinfo storage")?;
                let n = self.allocations.remove(&ptr).ok_or("addrinfo allocation")?;
                self.sockets.addresses.insert(ptr, n);
                img.put64(out, ptr)?;
                Ok(0)
            }
        }
    }
}

// Encode an internationalized DNS label using the RFC 3492 delta/bias algorithm.
fn label(input: &str, strict: bool) -> Option<String> {
    if input.is_empty() || input.len() > 252 || input.chars().any(char::is_control) {
        return None;
    }
    if strict
        && (input.starts_with('-')
            || input.ends_with('-')
            || input
                .bytes()
                .any(|c| c.is_ascii() && !c.is_ascii_alphanumeric() && c != b'-'))
    {
        return None;
    }
    if input.is_ascii() {
        return (input.len() <= 63).then(|| input.to_owned());
    }
    let chars: Vec<u64> = input.to_lowercase().chars().map(|c| c as u64).collect();
    let digit = |n: u64| b"abcdefghijklmnopqrstuvwxyz0123456789"[n as usize] as char;
    let mut out = "xn--".to_owned();
    for &v in &chars {
        if v < 128 {
            out.push(v as u8 as char);
        }
    }
    let basic = out.len() - 4;
    if basic > 0 {
        out.push('-');
    }
    let (mut h, mut n, mut delta, mut bias) = (basic, 128, 0u64, 72u64);
    while h < chars.len() {
        let m = *chars.iter().filter(|&&x| x >= n).min()?;
        delta += (m - n) * (h as u64 + 1);
        n = m;
        for &x in &chars {
            if x < n {
                delta += 1;
            }
            if x != n {
                continue;
            }
            let (mut q, mut k) = (delta, 36u64);
            loop {
                let t = k.saturating_sub(bias).clamp(1, 26);
                if q < t {
                    break;
                }
                out.push(digit(t + (q - t) % (36 - t)));
                q = (q - t) / (36 - t);
                k += 36;
            }
            out.push(digit(q));
            let mut v = delta / if h == basic { 700 } else { 2 };
            v += v / (h as u64 + 1);
            bias = 0;
            while v > 455 {
                v /= 35;
                bias += 36;
            }
            bias += 36 * v / (v + 38);
            delta = 0;
            h += 1;
        }
        delta += 1;
        n += 1;
    }
    (out.len() <= 63).then_some(out)
}

pub(super) fn idn(img: &mut Image, cpu: &Cpu) -> Result<u64> {
    let (flags, src, n, out) = (cpu.gpr[1] as u32, cpu.gpr[2], cpu.gpr[8] as i32, cpu.gpr[9]);
    let cap = img.read64(cpu.gpr[4] + 40)? as i32;
    if flags & !3 != 0 {
        return error(img, 1004, true);
    }
    if src == 0 || n == 0 || !(-1..=4096).contains(&n) || cap < 0 {
        return error(img, 87, true);
    }
    let mut term = n == -1;
    let name = if term {
        string(img, src, true)
    } else {
        let Ok(p) = img.offset(src, n as usize * 2) else {
            return error(img, 87, true);
        };
        let mut data = img.mem[p..p + n as usize * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect::<Vec<_>>();
        if data.last() == Some(&0) {
            term = true;
            data.pop();
        }
        String::from_utf16(&data).map_err(|_| "idn".to_owned())
    };
    let Ok(name) = name else {
        return error(img, 1113, true);
    };
    let name = name.replace(['。', '．', '｡'], ".");
    let mut ascii = String::new();
    for item in name.split_terminator('.') {
        let Some(part) = label(item, flags & 2 != 0) else {
            return error(img, 123, true);
        };
        if !ascii.is_empty() {
            ascii.push('.');
        }
        ascii.push_str(&part);
    }
    if ascii.is_empty() || ascii.len() > 253 {
        return error(img, 123, true);
    }
    if name.ends_with('.') {
        ascii.push('.');
    }
    let need = ascii.len() + term as usize;
    if cap != 0 {
        if (cap as usize) < need {
            return error(img, 122, true);
        }
        let Ok(p) = img.writable(out, need * 2) else {
            return error(img, 87, true);
        };
        for (chunk, v) in img.mem[p..p + need * 2]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(ascii.bytes().chain([0]))
        {
            chunk.copy_from_slice(&[v, 0]);
        }
    }
    Ok(need as u64)
}
