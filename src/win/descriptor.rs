use super::*;

fn sid(s: &str) -> Option<Vec<u8>> {
    let s = match s {
        "SY" => "S-1-5-18",
        "WD" => "S-1-1-0",
        "BA" => "S-1-5-32-544",
        "BU" => "S-1-5-32-545",
        "AU" => "S-1-5-11",
        "AC" => "S-1-15-2-1",
        "LW" => "S-1-16-4096",
        "ME" => "S-1-16-8192",
        "HI" => "S-1-16-12288",
        s => s,
    };
    let mut parts = s.strip_prefix("S-1-")?.split('-');
    let authority = parts.next()?.parse::<u64>().ok()?;
    if authority >= 1 << 48 {
        return None;
    }
    let mut data = vec![1, 0];
    data.extend_from_slice(&authority.to_be_bytes()[2..]);
    for part in parts {
        if data[1] >= 15 {
            return None;
        }
        data[1] += 1;
        data.extend_from_slice(&part.parse::<u32>().ok()?.to_le_bytes());
    }
    Some(data)
}

fn mask(mut s: &str) -> Option<u32> {
    if let Some(hex) = s.strip_prefix("0x") {
        return u32::from_str_radix(hex, 16).ok();
    }
    let mut v = 0;
    while !s.is_empty() {
        let (op, tail) = s.split_at_checked(2)?;
        s = tail;
        v |= match op {
            "GA" => 0x10000000,
            "GX" => 0x20000000,
            "GW" => 0x40000000,
            "GR" => 0x80000000,
            "RC" => 0x20000,
            "SD" => 0x10000,
            "WD" => 0x40000,
            "WO" => 0x80000,
            "NW" => 1,
            "NR" => 2,
            "NX" => 4,
            _ => return None,
        };
    }
    Some(v)
}

fn parse(mut s: &str) -> Option<Vec<u8>> {
    let mut out = vec![0; 20];
    out[0] = 1;
    out[3] = 0x80;
    while !s.is_empty() {
        let (kind, next) = s.split_at_checked(2)?;
        s = next;
        let (slot, flag) = match kind {
            "D:" => (16, 4),
            "S:" => (12, 16),
            _ => return None,
        };
        if out[2] & flag != 0 {
            return None;
        }
        out[2] |= flag;
        let start = out.len();
        out[slot..slot + 4].copy_from_slice(&(start as u32).to_le_bytes());
        out.extend_from_slice(&[2, 0, 0, 0, 0, 0, 0, 0]);
        let mut count = 0u16;
        while let Some(list) = s.strip_prefix('(') {
            let (ace, tail) = list.split_once(')')?;
            s = tail;
            let mut parts = ace.split(';');
            let ty = match parts.next()? {
                "A" => 0,
                "D" => 1,
                "ML" => 17,
                _ => return None,
            };
            if (ty == 17) != (flag == 16) || !parts.next()?.is_empty() {
                return None;
            }
            let access = mask(parts.next()?)?;
            if !parts.next()?.is_empty() || !parts.next()?.is_empty() {
                return None;
            }
            let subject = sid(parts.next()?)?;
            if parts.next().is_some() {
                return None;
            }
            out.extend_from_slice(&[ty, 0, (8 + subject.len()) as u8, 0]);
            out.extend_from_slice(&access.to_le_bytes());
            out.extend_from_slice(&subject);
            count += 1;
        }
        let size = u16::try_from(out.len() - start).ok()?;
        out[start + 2..start + 4].copy_from_slice(&size.to_le_bytes());
        out[start + 4..start + 6].copy_from_slice(&count.to_le_bytes());
    }
    Some(out)
}

impl System {
    pub(super) fn convert_descriptor(
        &mut self,
        img: &mut Image,
        cpu: &Cpu,
        wide: bool,
    ) -> Result<u64> {
        let [s, rev, out, size] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        img.put64(out, 0)?;
        if rev as u32 != 1 {
            set_error(img, 1305)?;
            return Ok(0);
        }
        let Some(data) = parse(&string(img, s, wide)?) else {
            set_error(img, 1338)?;
            return Ok(0);
        };
        let addr = self.alloc(img, data.len() as u64)?;
        let p = img.writable(addr, data.len())?;
        img.mem[p..p + data.len()].copy_from_slice(&data);
        img.put64(out, addr)?;
        if size != 0 {
            let p = img.writable(size, 4)?;
            img.mem[p..p + 4].copy_from_slice(&(data.len() as u32).to_le_bytes());
        }
        Ok(1)
    }
    pub(super) fn build_descriptor(
        &mut self,
        img: &mut Image,
        cpu: &Cpu,
        wide: bool,
    ) -> Result<u64> {
        let sp = cpu.gpr[4];
        let old = img.read64(sp + 56)?;
        let size = img.read64(sp + 64)?;
        let out = img.read64(sp + 72)?;
        let aces = cpu.gpr[8] as u32;
        let audit = img.read64(sp + 40)? as u32;
        if cpu.gpr[1] != 0 || cpu.gpr[2] != 0 || aces > 64 || audit != 0 {
            return Ok(50);
        }
        let Some(&n) = self.allocations.get(&old) else {
            return Ok(1338);
        };
        if !(20..=131100).contains(&n) {
            return Ok(1338);
        }
        let src = img.offset(old, n)?;
        let mut bytes = img.mem[src..src + n].to_vec();
        let dacl = u32::from_le_bytes(bytes[16..20].try_into().unwrap()) as usize;
        if dacl < 20 || dacl + 8 > bytes.len() {
            return Ok(1338);
        }
        let len = u16::from_le_bytes(bytes[dacl + 2..dacl + 4].try_into().unwrap()) as usize;
        if len < 8 || dacl + len > bytes.len() {
            return Ok(1338);
        }
        let mut count = u16::from_le_bytes(bytes[dacl + 4..dacl + 6].try_into().unwrap());
        let mut extra = Vec::new();
        for i in 0..aces as u64 {
            let item = cpu.gpr[9] + 48 * i;
            let access = img.read64(item)?;
            let mode = access >> 32;
            let flags = img.read64(item + 8)? as u32;
            let form = img.read64(item + 24)? >> 32;
            if mode != 1 || form != 1 || flags > 255 {
                return Err(format!("trustee mode={mode} form={form} flags={flags}"));
            }
            let name = string(img, img.read64(item + 40)?, wide)?;
            let who = match name
                .to_ascii_lowercase()
                .rsplit(char::from(92))
                .next()
                .unwrap()
            {
                "current_user" | "player" => "S-1-5-21-1-1-1-1000",
                "everyone" => "WD",
                "system" => "SY",
                "users" => "BU",
                "administrators" => "BA",
                _ => return Ok(1332),
            };
            let who = sid(who).ok_or("invalid account identifier")?;
            extra.extend_from_slice(&[0, flags as u8, (who.len() + 8) as u8, 0]);
            extra.extend_from_slice(&(access as u32).to_le_bytes());
            extra.extend_from_slice(&who);
            count = count.checked_add(1).ok_or("too many trustees")?;
        }
        let new_len = u16::try_from(len + extra.len()).map_err(|_| "ACL limit")?;
        for off in [4, 8, 12] {
            let v = u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
            if v as usize >= dacl + len {
                let v = v
                    .checked_add(extra.len() as u32)
                    .ok_or("descriptor offset")?;
                bytes[off..off + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        bytes[dacl + 2..dacl + 4].copy_from_slice(&new_len.to_le_bytes());
        bytes[dacl + 4..dacl + 6].copy_from_slice(&count.to_le_bytes());
        bytes.splice(dacl + len..dacl + len, extra);
        let n = bytes.len();
        let ptr = self.alloc(img, n as u64)?;
        let p = img.writable(ptr, n)?;
        img.mem[p..p + n].copy_from_slice(&bytes);
        let len = img.writable(size, 4)?;
        img.mem[len..len + 4].copy_from_slice(&(n as u32).to_le_bytes());
        img.put64(out, ptr)?;
        Ok(0)
    }
}

#[test]
fn relative_offsets_and_rejected_descriptors() {
    let data = parse("D:(A;;GR;;;WD)S:(ML;;NW;;;LW)").unwrap();
    assert_eq!(&data[..4], &[1, 0, 0x14, 0x80]);
    assert_eq!(&data[12..20], &[48, 0, 0, 0, 20, 0, 0, 0]);
    assert_eq!(&data[20..28], &[2, 0, 28, 0, 1, 0, 0, 0]);
    assert_eq!(data[56], 17);
    assert_eq!(data.len(), 76);
    for invalid in [
        "D:(A;;ZZ;;;WD)",
        "S:(A;;GA;;;SY)",
        "D:(A;;GA;;;S-2-5-18)",
        "D:D:",
        "D:(A;",
        "D:(A;;GW;;;SY;extra)",
    ] {
        assert!(parse(invalid).is_none());
    }
}
