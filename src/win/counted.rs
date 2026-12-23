use super::*;

fn init_counted_string(image: &mut Image, dst: u64, src: u64, wide: bool) -> Result<()> {
    let out = image.writable(dst, 16)?;
    let width = if wide { 2 } else { 1 };
    let limit = 65536 - width * 2;
    let mut len = 0usize;
    let mut capacity = 0;
    if src != 0 {
        while len < limit {
            let ptr = src.checked_add(len as u64).ok_or("string overflow")?;
            let n = (4096 - (ptr as usize & 4095)).min(limit - len);
            let n = (n / width).max(1) * width;
            let p = image.offset(ptr, n)?;
            let bytes = &image.mem[p..p + n];
            let end = if wide {
                bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .position(|unit| *unit == [0, 0])
            } else {
                bytes.iter().position(|&byte| byte == 0)
            };
            if let Some(end) = end {
                len += end * width;
                break;
            }
            len += n;
        }
        capacity = len + width;
    }
    image.mem[out..out + 2].copy_from_slice(&(len as u16).to_le_bytes());
    image.mem[out + 2..out + 4].copy_from_slice(&(capacity as u16).to_le_bytes());
    image.mem[out + 8..out + 16].copy_from_slice(&src.to_le_bytes());
    Ok(())
}

#[test]
fn counted_strings_keep_raw_guest_bytes_and_lengths() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let dst = img.stack - 32;
    let src = (img.stack & !4095) - 4096 - 2;
    img.put64(src, 0x41_d8ff).unwrap();
    for (ptr, wide, header) in [
        (0, true, 0),
        (src, false, 0x40003),
        (src, true, 0x60004),
        (src + 3, false, 0x10000),
        (src + 4, true, 0x20000),
    ] {
        init_counted_string(&mut img, dst, ptr, wide).unwrap();
        assert_eq!(img.read64(dst).unwrap() as u32, header);
        assert_eq!(img.read64(dst + 8).unwrap(), ptr);
    }
    assert!(init_counted_string(&mut img, dst, u64::MAX, true).is_err());
}

const BUFFER_OVERFLOW: u64 = 0x80000005;
const INVALID_PARAMETER: u64 = 0xc000000d;
const INVALID_PARAMETER_2: u64 = 0xc00000f0;
const NO_MEMORY: u64 = 0xc0000017;

impl System {
    pub(super) fn counted_string(&mut self, op: &str, image: &mut Image, cpu: &Cpu) -> Result<u64> {
        let [dst, src] = [cpu.gpr[1], cpu.gpr[2]];
        match op {
            "RtlInitAnsiString" | "RtlInitString" | "RtlInitUnicodeString" => {
                init_counted_string(image, dst, src, op == "RtlInitUnicodeString")?;
                Ok(0)
            }
            "RtlFreeUnicodeString" | "RtlFreeAnsiString" => {
                let out = image.writable(dst, 16)?;
                let addr = image.read64(dst + 8)?;
                if addr != 0 {
                    self.free(addr).ok_or("invalid counted string allocation")?;
                }
                image.mem[out..out + 4].fill(0);
                image.mem[out + 8..out + 16].fill(0);
                Ok(0)
            }
            "RtlAnsiStringToUnicodeString" | "RtlUnicodeStringToAnsiString" => self
                .convert_counted(
                    image,
                    dst,
                    src,
                    op == "RtlAnsiStringToUnicodeString",
                    cpu.gpr[8] as u8 != 0,
                ),
            _ => Err(format!("unsupported counted string function {op}")),
        }
    }

    pub(super) fn api_set_presence(
        &self,
        image: &mut Image,
        name: u64,
        schema: u64,
        present: u64,
    ) -> Result<u64> {
        let in_schema = image.writable(schema, 1)?;
        let available = image.writable(present, 1)?;
        image.mem[in_schema] = 0;
        image.mem[available] = 0;
        let header = image.read64(name)? as u32;
        let len = (header & 0xffff) as usize;
        if len == 0 || len > (header >> 16) as usize || len > 512 || !len.is_multiple_of(2) {
            return Ok(INVALID_PARAMETER);
        }
        let p = image.offset(image.read64(name + 8)?, len)?;
        let mut buf = [0; 260];
        for (dst, &[lo, hi]) in buf.iter_mut().zip(image.mem[p..p + len].as_chunks::<2>().0) {
            if hi != 0 || !lo.is_ascii() {
                return Ok(INVALID_PARAMETER);
            }
            *dst = lo.to_ascii_lowercase();
        }
        let mut end = len / 2;
        if !buf[..end].ends_with(b".dll") {
            buf[end..end + 4].copy_from_slice(b".dll");
            end += 4;
        }
        let dll = std::str::from_utf8(&buf[..end]).map_err(|_| "API set namespace")?;
        let contract = &dll[..end - 4];
        let Some((family, version)) = contract.rsplit_once("-l") else {
            return Ok(INVALID_PARAMETER);
        };
        if !family.starts_with("api-") && !family.starts_with("ext-")
            || !family
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
            || version.split('-').count() != 3
            || !version
                .split('-')
                .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        {
            return Ok(INVALID_PARAMETER);
        }
        if let Some(host) = api_set::target(dll) {
            image.mem[in_schema] = 1;
            image.mem[available] = u8::from(self.modules.contains_key(host));
        }
        Ok(0)
    }

    fn convert_counted(
        &mut self,
        image: &mut Image,
        dst: u64,
        src: u64,
        wide: bool,
        allocate: bool,
    ) -> Result<u64> {
        image.offset(src, 16)?;
        let out = image.writable(dst, 16)?;
        let header = image.read64(src)? as u32;
        let bytes = (header & 0xffff) as usize;
        let input = image.read64(src + 8)?;
        if bytes > (header >> 16) as usize
            || (!wide && bytes & 1 != 0)
            || (bytes != 0 && input == 0)
        {
            return Ok(INVALID_PARAMETER);
        }
        let width = if wide { 2 } else { 1 };
        let mut len = if wide { bytes * 2 } else { bytes / 2 };
        let required = len + width;
        if required > u16::MAX as usize {
            return Ok(INVALID_PARAMETER_2);
        }
        let from = if bytes == 0 {
            0
        } else {
            image.offset(input, bytes)?
        };
        let mut status = 0;
        let addr = if allocate {
            match self.alloc(image, required as u64) {
                Ok(addr) => addr,
                Err(e)
                    if matches!(e.as_str(), "heap extension failed" | "guest heap exhausted") =>
                {
                    return Ok(NO_MEMORY);
                }
                Err(e) => return Err(e),
            }
        } else {
            let cap = (image.read64(dst)? as u32 >> 16) as usize;
            if cap < required {
                // A short ANSI destination receives a terminated prefix. UTF-16 needs full space.
                if wide || cap == 0 {
                    image.mem[out..out + 2].copy_from_slice(&(len as u16).to_le_bytes());
                    return Ok(BUFFER_OVERFLOW);
                }
                len = cap - 1;
                status = BUFFER_OVERFLOW;
            }
            image.read64(dst + 8)?
        };
        if addr == 0 {
            return Ok(INVALID_PARAMETER);
        }
        let to = image.writable(addr, len + width)?;
        if bytes != 0 && from < to + len + width && to < from + bytes {
            if allocate {
                self.free(addr);
            }
            return Ok(INVALID_PARAMETER);
        }
        // Two views can alias the same backing file despite disjoint virtual addresses.
        let src = image.mem[from..from + bytes].to_vec();
        let dst = &mut image.mem[to..to + len + width];
        if wide {
            for (out, &c) in dst[..len].as_chunks_mut::<2>().0.iter_mut().zip(src.iter()) {
                *out = cp1252_decode(c).to_le_bytes();
            }
        } else {
            for (out, &c) in dst[..len].iter_mut().zip(src.as_chunks::<2>().0) {
                *out = cp1252_encode(u16::from_le_bytes(c)).unwrap_or(b'?');
            }
        }
        dst[len..].fill(0);
        image.mem[out..out + 2].copy_from_slice(&(len as u16).to_le_bytes());
        if allocate {
            image.mem[out + 2..out + 4].copy_from_slice(&(required as u16).to_le_bytes());
            image.mem[out + 8..out + 16].copy_from_slice(&addr.to_le_bytes());
        }
        Ok(status)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: &str = "RtlAnsiStringToUnicodeString";
    const ANSI: &str = "RtlUnicodeStringToAnsiString";

    fn call(sys: &mut System, img: &mut Image, op: &str, dst: u64, src: u64, allocate: u64) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack;
        cpu.gpr[1] = dst;
        cpu.gpr[2] = src;
        cpu.gpr[8] = allocate;
        sys.call(&format!("ntdll.dll!{op}"), &mut cpu, img, false, &[])
            .unwrap();
        cpu.gpr[0]
    }

    #[test]
    #[cfg(black_inventory)]
    fn inventory_contracts() {
        use std::fmt::Write;
        let path = std::env::var_os("BLACK_CONTRACT_INVENTORY").unwrap();
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let desc = img.stack - 64;
        let data = desc - 512;
        let mut rows = String::from("contract\tblack_host\tntstatus\tin_schema\tpresent\n");
        for contract in std::fs::read_to_string(&path).unwrap().lines() {
            assert!(contract.is_ascii() && contract.len() < 256);
            paths::write(&mut img, data, contract, true, contract.len()).unwrap();
            init_counted_string(&mut img, desc, data, true).unwrap();
            assert_eq!(
                img.read64(desc).unwrap() as u16 as usize,
                2 * contract.len()
            );
            img.put64(desc + 16, 0).unwrap();
            let status = call(
                &mut sys,
                &mut img,
                "ApiSetQueryApiSetPresenceEx",
                desc,
                desc + 16,
                desc + 17,
            );
            let flags = img.read64(desc + 16).unwrap();
            writeln!(
                rows,
                "{contract}\t{}\t{status:#x}\t{}\t{}",
                crate::win::api_set_host(contract),
                flags & 255,
                flags >> 8
            )
            .unwrap();
        }
        std::fs::write(path, rows).unwrap();
    }

    #[test]
    fn contract_presence_respects_counted_names_and_writes_boolean_bytes() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let desc = img.stack - 64;
        let data = img.stack - 320;
        for (name, status, flag) in [
            ("API-MS-WIN-Core-Registry-L1-1-0.dll", 0, 1),
            ("api-ms-win-core-version-l1-1-1", 0, 1),
            ("api-ms-win-core-io-l1-1-1", 0, 1),
            ("api-ms-win-core-winrt-string-l1-1-0", 0, 1),
            ("api-ms-win-security-systemfunctions-l1-1-0.dll", 0, 1),
            ("EXT-MS-WIN-ADVAPI32-NPUSERNAME-L1-1-0", 0, 1),
            ("api-ms-win-crt-heap-l1-1-0.dll", 0, 1),
            ("api-ms-win-core-absent-l1-1-0", 0, 0),
            ("api-ms-win-core-file-l1-2-9", 0, 0),
            ("api-ms-win-core-com-private-l1-1-0", 0, 0),
            ("api-ms-win-core-registry-l9-1-0", 0, 0),
            ("api-ms-win-crt-heap-l1-1-1", 0, 0),
            ("api-ms-win-core-io-l1-1-1.dll.dll", INVALID_PARAMETER, 0),
            ("invalid.dll", INVALID_PARAMETER, 0),
        ] {
            paths::write(&mut img, data, name, true, name.len()).unwrap();
            init_counted_string(&mut img, desc, data, true).unwrap();
            img.put64(desc + 16, u64::MAX).unwrap();
            assert_eq!(
                call(
                    &mut sys,
                    &mut img,
                    "ApiSetQueryApiSetPresenceEx",
                    desc,
                    desc + 16,
                    desc + 18
                ),
                status
            );
            assert_eq!(
                img.read64(desc + 16).unwrap(),
                0xffff_ffff_ff00_ff00 | flag | (flag << 16)
            );
        }
    }

    #[test]
    fn imported_names_cannot_make_an_api_set_or_its_missing_host_present() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let unknown = "api-ms-win-core-absent-l1-1-0.dll";
        let known = "api-ms-win-core-fibers-l1-1-1.dll";
        for (i, contract) in [unknown, known].into_iter().enumerate() {
            img.imports.insert(
                crate::pe::IMPORTS + i as u64 * 16,
                format!("{contract}!FlsAlloc").into(),
            );
        }
        let mut sys = System::new(&img);
        sys.modules.remove("kernelbase.dll");
        let desc = img.stack - 64;
        let data = desc - 256;
        for (contract, flags) in [(unknown, 0), (known, 1)] {
            paths::write(&mut img, data, contract, true, contract.len()).unwrap();
            init_counted_string(&mut img, desc, data, true).unwrap();
            img.put64(desc + 16, 0).unwrap();
            assert_eq!(
                sys.api_set_presence(&mut img, desc, desc + 16, desc + 17),
                Ok(0)
            );
            assert_eq!(img.read64(desc + 16), Ok(flags));
            assert_eq!(sys.module(contract), None);
            assert_eq!(sys.load_library(&mut img, contract, 0, false), Ok(0));
            assert_eq!(img.read64(img.teb + 0x68).unwrap() as u32, 126);
        }
    }

    #[test]
    fn allocated_counted_strings_roundtrip_all_bytes_and_free() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let first = img.stack - 96;
        let wide = first + 16;
        let ansi = first + 32;
        let input = first - 256;
        let p = img.writable(input, 256).unwrap();
        for (i, b) in img.mem[p..p + 256].iter_mut().enumerate() {
            *b = i as u8;
        }
        img.put64(first, 0x0100_0100).unwrap();
        img.put64(first + 8, input).unwrap();
        let before = sys.allocations.len();
        assert_eq!(call(&mut sys, &mut img, WIDE, wide, first, 1), 0);
        assert_eq!(img.read64(wide), Ok(0x0202_0200));
        let buf = img.read64(wide + 8).unwrap();
        assert_eq!(sys.allocations.get(&buf), Some(&514));
        assert_eq!(img.read64(buf + 256).unwrap() as u16, 0x20ac);
        assert_eq!(img.read64(buf + 506).unwrap() >> 48, 0);
        assert_eq!(call(&mut sys, &mut img, ANSI, ansi, wide, 1), 0);
        assert_eq!(img.read64(ansi), Ok(0x0101_0100));
        let q = img.offset(img.read64(ansi + 8).unwrap(), 257).unwrap();
        assert_eq!(img.mem[p..p + 256], img.mem[q..q + 256]);
        assert_eq!(img.mem[q + 256], 0);
        for (op, desc) in [("RtlFreeAnsiString", ansi), ("RtlFreeUnicodeString", wide)] {
            assert_eq!(call(&mut sys, &mut img, op, desc, 0, 0), 0);
            assert_eq!(img.read64(desc), Ok(0));
            assert_eq!(img.read64(desc + 8), Ok(0));
        }
        assert_eq!(sys.allocations.len(), before);
    }

    #[test]
    fn caller_buffers_truncate_ansi_and_preserve_guards() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let a = img.stack - 96;
        let w = a + 16;
        img.put64(a, 0x0003_0003).unwrap();
        img.put64(a + 8, a + 32).unwrap();
        img.put64(a + 32, 0xffff_ffff_ffe9_0080).unwrap();
        img.put64(w, 0x0007_0000).unwrap();
        img.put64(w + 8, a + 40).unwrap();
        img.put64(a + 40, u64::MAX).unwrap();
        assert_eq!(call(&mut sys, &mut img, WIDE, w, a, 0), BUFFER_OVERFLOW);
        assert_eq!(img.read64(a + 40), Ok(u64::MAX));
        img.put64(w, 0x0008_0000).unwrap();
        assert_eq!(call(&mut sys, &mut img, WIDE, w, a, 0x100), 0);
        assert_eq!(img.read64(w), Ok(0x0008_0006));
        assert_eq!(img.read64(a + 40), Ok(0x0000_00e9_0000_20ac));
        img.put64(a + 40, 0x0000_00e9_2603_20ac).unwrap();
        assert_eq!(call(&mut sys, &mut img, ANSI, a, w, 0), BUFFER_OVERFLOW);
        assert_eq!(img.read64(a), Ok(0x0003_0002));
        assert_eq!(img.read64(a + 32), Ok(0xffff_ffff_ff00_3f80));
    }

    #[test]
    fn empty_and_unrepresentable_lengths() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let src = img.stack - 96;
        let dst = src + 16;
        assert_eq!(call(&mut sys, &mut img, WIDE, dst, src, 1), 0);
        assert_eq!(img.read64(dst), Ok(0x0002_0000));
        let before = sys.allocations.len();
        img.put64(src + 8, src - 65536).unwrap();
        img.put64(src, 0x7fff_7fff).unwrap();
        assert_eq!(
            call(&mut sys, &mut img, WIDE, dst, src, 1),
            INVALID_PARAMETER_2
        );
        assert_eq!(
            call(&mut sys, &mut img, ANSI, dst, src, 1),
            INVALID_PARAMETER
        );
        assert_eq!(sys.allocations.len(), before);
    }
}
