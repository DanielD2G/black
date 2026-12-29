use super::*;
use rustls_pki_types::{CertificateDer, pem::PemObject};

const COLLECTION: u64 = 11;
const BASE: u64 = 0x00e8_0000;
const UNSUPPORTED: u32 = 50;
const INVALID: u32 = 87;

#[derive(Default)]
pub(super) struct Stores {
    next: u16,
    collections: BTreeMap<u64, Vec<Member>>,
    memory: std::collections::BTreeSet<u64>,
}

struct Member {
    priority: u32,
    certs: Rc<[Vec<u8>]>,
}

impl Stores {
    fn retained(&self) -> usize {
        self.collections
            .values()
            .flatten()
            .flat_map(|m| m.certs.iter())
            .map(Vec::len)
            .sum()
    }

    pub(super) fn insert_message_certs(&mut self, certs: &[Vec<u8>]) -> Option<u64> {
        if self.next == u16::MAX
            || self.collections.len() >= 64
            || certs.len() > 64
            || self.retained() + certs.iter().map(Vec::len).sum::<usize>() > 16 << 20
        {
            return None;
        }
        self.next += 1;
        let id = BASE + u64::from(self.next);
        let members = certs
            .iter()
            .map(|raw| Member {
                priority: 0,
                certs: vec![raw.clone()].into(),
            })
            .collect();
        self.collections.insert(id, members);
        Some(id)
    }
}

/// The authorities that the device trusts, one file each or all in a bundle.
fn authorities() -> Rc<[Vec<u8>]> {
    let folder = [
        "/apex/com.android.conscrypt/cacerts",
        "/system/etc/security/cacerts",
    ]
    .iter()
    .find_map(|path| std::fs::read_dir(path).ok());
    let mut files: Vec<_> = match folder {
        Some(folder) => folder.flatten().map(|entry| entry.path()).collect(),
        None => vec!["/etc/ssl/cert.pem".into()],
    };
    files.sort();
    files
        .iter()
        .filter_map(|path| std::fs::read(path).ok())
        .flat_map(|text| {
            CertificateDer::pem_slice_iter(&text)
                .flatten()
                .map(|der| der.to_vec())
                .collect::<Vec<_>>()
        })
        .filter(|der| Certificate::from_der(der).is_ok())
        .collect()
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
                let memory = a == 2
                    || a > 65535 && byte_string(img, a, 128, None)?.eq_ignore_ascii_case(b"Memory");
                if !memory
                    && a != COLLECTION
                    && !(a > 65535
                        && byte_string(img, a, 128, None)?.eq_ignore_ascii_case(b"Collection"))
                {
                    return fail(img, UNSUPPORTED);
                }
                img.offset(sp, 48)?;
                if c != 0 || flags & !0xa004 != 0 || img.read64(sp + 40)? != 0 {
                    return fail(img, INVALID);
                }
                let stores = &mut self.certificates.stores;
                if stores.next == u16::MAX || stores.collections.len() >= 64 {
                    return fail(img, 8);
                }
                stores.next += 1;
                let handle = BASE + u64::from(stores.next);
                stores.collections.insert(handle, Vec::new());
                if memory {
                    stores.memory.insert(handle);
                }
                Ok(handle)
            }
            "CertOpenSystemStoreA" | "CertOpenSystemStoreW" => {
                let name = string(img, b, op.ends_with('W'))?;
                if b == 0 || name.is_empty() {
                    return fail(img, INVALID);
                }
                let certs = if name.eq_ignore_ascii_case("ROOT") {
                    authorities()
                } else {
                    Rc::new([])
                };
                let stores = &mut self.certificates.stores;
                if stores.next == u16::MAX
                    || stores.collections.len() >= 64
                    || stores.retained() + certs.iter().map(Vec::len).sum::<usize>() > 16 << 20
                {
                    return fail(img, 8);
                }
                stores.next += 1;
                let handle = BASE + u64::from(stores.next);
                let member = Member { priority: 0, certs };
                stores.collections.insert(handle, vec![member]);
                Ok(handle)
            }
            "CertEnumCertificatesInStore" => self.next_certificate(img, a, b),
            "CertCloseStore" => {
                if b as u32 & !3 != 0 {
                    return fail(img, INVALID);
                }
                self.certificates.stores.memory.remove(&a);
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
                let retained = stores.retained();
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
            "CertAddEncodedCertificateToStore" => self.add_encoded(img, cpu),
            "CertFindCertificateInStore" | "CertGetIssuerCertificateFromStore" => {
                self.find_certificate(img, cpu, op == "CertGetIssuerCertificateFromStore")
            }
            _ => self.decode_object(img, cpu, op == "CryptDecodeObjectEx"),
        }
    }
}

impl System {
    fn decode_object(&mut self, img: &mut Image, cpu: &Cpu, extended: bool) -> Result<u64> {
        let (encoding, mut kind, bytes, n) = (
            cpu.gpr[1] as u32,
            cpu.gpr[2],
            cpu.gpr[8],
            cpu.gpr[9] as u32 as usize,
        );
        let sp = cpu.gpr[4];
        img.offset(sp, 64)?;
        let flags = img.read64(sp + 40)? as u32;
        let offset = if extended { 8 } else { 0 };
        if extended && img.read64(sp + 48)? != 0 {
            return fail(img, UNSUPPORTED);
        }
        let mut out = img.read64(sp + 48 + offset)?;
        let size = img.read64(sp + 56 + offset)?;
        let allocate = extended && flags == 0x8000;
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
        if !matches!(kind, 14 | 17 | 25 | 26 | 30 | 36) || (flags != 0 && !allocate) {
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
        if allocate {
            let word = crate::wow::word() as usize;
            if img.writable(out, word).is_err() || img.writable(size, 4).is_err() {
                return fail(img, INVALID);
            }
            let Ok(addr) = self.alloc(img, len as u64) else {
                return fail(img, 8);
            };
            img.put_word(out, addr)?;
            out = addr;
            capacity(img, 0, size, len)?;
        } else if !capacity(img, out, size, len)? {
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

impl System {
    fn add_encoded(&mut self, img: &mut Image, cpu: &Cpu) -> Result<u64> {
        let [store, encoding, src, len] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let n = len as u32 as usize;
        let disposition = img.read64(cpu.gpr[4] + 40)? as u32;
        let out = img.read64(cpu.gpr[4] + 48)?;
        if out != 0 && img.put64(out, 0).is_err() {
            return fail(img, INVALID);
        }
        if !self.certificates.stores.memory.contains(&store) {
            return fail(img, 6);
        }
        if encoding & 0xffff != 1 || n == 0 || n > 65536 {
            return fail(img, INVALID);
        }
        if !(1..=4).contains(&disposition) {
            return fail(img, UNSUPPORTED);
        }
        let Ok(p) = img.offset(src, n) else {
            return fail(img, INVALID);
        };
        let raw = &img.mem[p..p + n];
        let Ok(cert) = Certificate::from_der(raw) else {
            return fail(img, verify::INVALID);
        };
        let collections = &self.certificates.stores.collections;
        let retained = self.certificates.stores.retained();
        let members = &collections[&store];
        let duplicate = members.iter().any(|m| m.certs[0] == raw);
        if duplicate && disposition == 1 {
            return fail(img, 0x80092005);
        }
        if members.len() >= 64 || retained + n > 16 << 20 {
            return fail(img, 8);
        }
        let certs: Rc<[Vec<u8>]> = vec![raw.to_vec()].into();
        if out != 0 {
            let ctx = self.store_context(img, store, &cert, certs.clone(), 0)?;
            if ctx == 0 {
                return Ok(0);
            }
            img.put64(out, ctx)?;
        }
        if !duplicate || disposition == 4 {
            self.certificates
                .stores
                .collections
                .get_mut(&store)
                .unwrap()
                .push(Member { priority: 0, certs });
        }
        Ok(1)
    }

    fn store_context(
        &mut self,
        img: &mut Image,
        store: u64,
        cert: &Certificate,
        certs: Rc<[Vec<u8>]>,
        signer: usize,
    ) -> Result<u64> {
        let Ok(mut layout) = Layout::context(cert, &certs[signer], store) else {
            return fail(img, verify::INVALID);
        };
        let len = layout.bytes.len();
        if !self.certificates.fits(len, &certs, 1) {
            return fail(img, 8);
        }
        let Ok(ptr) = self.alloc(img, len as u64) else {
            return fail(img, 8);
        };
        let allocation = self
            .allocations
            .remove(&ptr)
            .ok_or("certificate allocation")?;
        layout.relocate(ptr);
        let p = img.writable(ptr, len)?;
        img.mem[p..p + len].copy_from_slice(&layout.bytes);
        self.certificates.entries.insert(
            ptr,
            Context {
                store,
                allocation: Some(allocation),
                certs,
                signer,
            },
        );
        Ok(ptr)
    }

    /// The certificate after `previous`, which the call releases.
    fn next_certificate(&mut self, img: &mut Image, store: u64, previous: u64) -> Result<u64> {
        let last = self
            .certificates
            .entries
            .get(&previous)
            .map(|entry| (entry.certs.clone(), entry.signer));
        if previous != 0 && !self.free_context(previous) {
            return fail(img, INVALID);
        }
        let Some(members) = self.certificates.stores.collections.get(&store) else {
            return fail(img, INVALID);
        };
        let mut all = members
            .iter()
            .flat_map(|member| (0..member.certs.len()).map(move |index| (&member.certs, index)));
        if let Some((certs, signer)) = last {
            all.find(|(other, index)| Rc::ptr_eq(other, &certs) && *index == signer);
        }
        let next = all.find_map(|(certs, index)| {
            let cert = Certificate::from_der(&certs[index]).ok()?;
            Some((certs.clone(), index, cert))
        });
        let Some((certs, index, cert)) = next else {
            return fail(img, NOT_FOUND);
        };
        self.store_context(img, store, &cert, certs, index)
    }

    fn find_certificate(&mut self, img: &mut Image, cpu: &Cpu, issuer: bool) -> Result<u64> {
        let [store, subject, previous, kind] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let previous = if issuer {
            previous
        } else {
            img.read64(cpu.gpr[4] + 48)?
        };
        if previous != 0 || !issuer && kind as u32 != 0 {
            return fail(img, NOT_FOUND);
        }
        let issuer_name = if issuer {
            if kind != 0 && count(img, kind)? != 0 {
                return fail(img, UNSUPPORTED);
            }
            let Some(cert) = self.signer_cert(subject) else {
                return fail(img, INVALID);
            };
            Some(cert.tbs_certificate.issuer)
        } else {
            None
        };
        let Some(members) = self.certificates.stores.collections.get(&store) else {
            return fail(img, NOT_FOUND);
        };
        for member in members {
            for (index, raw) in member.certs.iter().enumerate() {
                let Ok(cert) = Certificate::from_der(raw) else {
                    continue;
                };
                if issuer_name
                    .as_ref()
                    .is_none_or(|dn| *dn == cert.tbs_certificate.subject)
                {
                    return self.store_context(img, store, &cert, member.certs.clone(), index);
                }
            }
        }
        fail(img, NOT_FOUND)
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

    #[test]
    fn the_root_store_lists_the_authorities_of_the_device() {
        let mut g = super::super::tests::Guest::new();
        let name = g.p + 0x2000;
        for (i, unit) in "Root\0".encode_utf16().enumerate() {
            let at = g.img.writable(name + 2 * i as u64, 2).unwrap();
            g.img.mem[at..at + 2].copy_from_slice(&unit.to_le_bytes());
        }
        let store = g.call("CertOpenSystemStoreW", &[0, name]);
        assert_ne!(store, 0);
        let mut found = Vec::new();
        let mut context = 0;
        loop {
            context = g.call("CertEnumCertificatesInStore", &[store, context]);
            if context == 0 {
                break;
            }
            assert_eq!(g.system.certificates.entries.len(), 1);
            let at = g.img.read64(context + 8).unwrap();
            let len = count(&g.img, context + 16).unwrap() as usize;
            let at = g.img.offset(at, len).unwrap();
            found.push(g.img.mem[at..at + len].to_vec());
        }
        assert_eq!(found, authorities()[..]);
        assert!(g.system.certificates.entries.is_empty());
        assert_eq!(g.call("CertCloseStore", &[store, 0]), 1);
    }
}
