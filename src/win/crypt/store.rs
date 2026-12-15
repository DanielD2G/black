use super::*;

const COLLECTION: u64 = 11;
const BASE: u64 = 0x00e8_0000;
const UNSUPPORTED: u32 = 50;
const INVALID: u32 = 87;

#[derive(Default)]
pub(super) struct Stores {
    next: u16,
    collections: BTreeMap<u64, Vec<Member>>,
}

struct Member {
    priority: u32,
    certs: Rc<[Vec<u8>]>,
}

impl System {
    pub(super) fn certificate_store(
        &mut self,
        op: &str,
        img: &mut Image,
        cpu: &Cpu,
    ) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4];
        match op {
            "CertOpenStore" => {
                let flags = d as u32;
                if self.guest_debug {
                    eprintln!(
                        "compat CertOpenStore provider={} flags={flags:#x} encoding={:#x}",
                        if a <= 65535 { a } else { 0 },
                        b as u32
                    );
                }
                if a != COLLECTION
                    && !(a > 65535
                        && byte_string(img, a, 128, None)?.eq_ignore_ascii_case(b"Collection"))
                {
                    return fail(img, UNSUPPORTED);
                }
                img.offset(sp, 48)?;
                if c != 0 || flags & !0x8004 != 0 || img.read64(sp + 40)? != 0 {
                    return fail(img, INVALID);
                }
                let stores = &mut self.certificates.stores;
                if stores.next == u16::MAX || stores.collections.len() >= 64 {
                    return fail(img, 8);
                }
                stores.next += 1;
                let handle = BASE + u64::from(stores.next);
                stores.collections.insert(handle, Vec::new());
                Ok(handle)
            }
            "CertCloseStore" => {
                if b as u32 & !3 != 0 {
                    return fail(img, INVALID);
                }
                if a != 0 && self.certificates.stores.collections.remove(&a).is_none() {
                    return fail(img, 6);
                }
                Ok(1)
            }
            "CertAddStoreToCollection" => {
                if c as u32 != 0 {
                    return fail(img, UNSUPPORTED);
                }
                let Some(sibling) = self.certificates.entries.values().find(|e| e.store == b)
                else {
                    return fail(img, 6);
                };
                let stores = &mut self.certificates.stores;
                let retained = stores
                    .collections
                    .values()
                    .flatten()
                    .flat_map(|m| m.certs.iter())
                    .map(Vec::len)
                    .sum::<usize>();
                let Some(members) = stores.collections.get_mut(&a) else {
                    return fail(img, 6);
                };
                if members.len() >= 64
                    || retained + sibling.certs.iter().map(Vec::len).sum::<usize>() > 16 << 20
                {
                    return fail(img, 8);
                }
                let priority = d as u32;
                let at = members.partition_point(|m| m.priority >= priority);
                members.insert(
                    at,
                    Member {
                        priority,
                        certs: Rc::clone(&sibling.certs),
                    },
                );
                Ok(1)
            }
            _ => self.decode_object(img, cpu),
        }
    }
}

impl System {
    fn decode_object(&self, img: &mut Image, cpu: &Cpu) -> Result<u64> {
        let (encoding, mut kind, bytes, n) = (
            cpu.gpr[1] as u32,
            cpu.gpr[2],
            cpu.gpr[8],
            cpu.gpr[9] as u32 as usize,
        );
        let sp = cpu.gpr[4];
        img.offset(sp, 64)?;
        let flags = img.read64(sp + 40)? as u32;
        let out = img.read64(sp + 48)?;
        let size = img.read64(sp + 56)?;
        if kind > 65535 {
            kind = match byte_string(img, kind, 128, None)? {
                b"1.2.840.113549.1.9.5" => 17,
                b"2.5.29.15" => 14,
                b"2.5.29.37" => 36,
                b"2.5.29.14" => 25,
                _ => 0,
            };
        }
        if self.guest_debug {
            eprintln!(
                "compat CryptDecodeObject type={kind} encoding={encoding:#x} flags={flags:#x} bytes={n}"
            );
        }
        if !matches!(kind, 14 | 17 | 25 | 26 | 30 | 36) || flags != 0 {
            return fail(img, UNSUPPORTED);
        }
        if size == 0 || !matches!(encoding, 1 | 0x10001 | 0x10000) || n > 65536 {
            return fail(img, INVALID);
        }
        let pos = img.offset(bytes, n)?;
        let Ok(mut data) = Layout::decoded(kind, &img.mem[pos..pos + n]) else {
            return fail(img, verify::INVALID);
        };
        let len = data.bytes.len();
        if !capacity(img, out, size, len)? {
            return fail(img, 234);
        }
        if out != 0 {
            data.relocate(out);
            let index = img.writable(out, len)?;
            img.mem[index..index + len].copy_from_slice(&data.bytes);
        }
        Ok(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn collection_retains_certificates_and_orders_siblings() {
        let mut g = super::super::tests::Guest::new();
        let cert = g.p + 72;
        assert_eq!(g.verify(0, 0, cert), 1);
        let ctx = g.img.read64(cert).unwrap();
        let signed = g.img.read64(ctx + 32).unwrap();
        let store = g.call("CertOpenStore", &[11, 0, 0, 0, 0]);
        assert_ne!(store, 0);
        for priority in [0, 1, 7, 0] {
            assert_eq!(
                g.call("CertAddStoreToCollection", &[store, signed, 0, priority]),
                1
            );
        }
        assert_eq!(g.call("CertFreeCertificateContext", &[ctx]), 1);
        let entries = &g.system.certificates.stores.collections[&store];
        assert_eq!(
            entries.iter().map(|m| m.priority).collect::<Vec<u32>>(),
            [7, 1, 0, 0]
        );
        assert!(Certificate::from_der(&entries[0].certs[0]).is_ok());
        assert_eq!(
            g.call("CertAddStoreToCollection", &[store, signed, 0, 0]),
            0
        );
        assert_eq!(g.call("CertCloseStore", &[store, 0]), 1);
        assert_eq!(g.call("CertCloseStore", &[store, 0]), 0);
    }
}
