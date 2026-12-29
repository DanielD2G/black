mod binary;
mod chain;
mod cng;
mod layout;
mod message;
mod pe_digest;
mod provider;
mod store;
mod timestamp;
mod trust;
mod verify;

use super::*;
use der::{Decode, Tag, Tagged, asn1::ObjectIdentifier as Oid};
use layout::Layout;
use x509_cert::{
    Certificate,
    ext::pkix::{ExtendedKeyUsage, IssuerAltName, SubjectAltName, name::GeneralName},
};

const STORE: u64 = 0x00e9_0000;
const NOT_FOUND: u32 = 0x80092004;
const INVALID_ARGUMENT: u32 = 0x80070057;

#[derive(Default)]
pub(super) struct Contexts {
    next: u16,
    providers: provider::Providers,
    cng: cng::Cng,
    messages: message::Messages,
    stores: store::Stores,
    trust: trust::States,
    entries: BTreeMap<u64, Context>,
    memory: BTreeMap<u64, usize>,
}

struct Context {
    store: u64,
    allocation: Option<usize>,
    certs: Rc<[Vec<u8>]>,
    signer: usize,
}

impl Contexts {
    fn fits(&self, size: usize, certs: &[Vec<u8>], count: usize) -> bool {
        let used = self
            .entries
            .values()
            .filter_map(|e| {
                e.allocation
                    .map(|bytes| bytes + e.certs.iter().map(Vec::len).sum::<usize>())
            })
            .sum::<usize>();
        self.entries.len() + count <= 64
            && used + self.trust.reserved() + size + certs.iter().map(Vec::len).sum::<usize>()
                <= 16 << 20
    }
}

fn fail(img: &mut Image, code: u32) -> Result<u64> {
    set_error(img, code)?;
    Ok(0)
}

pub(super) fn retrieve_offline(cpu: &Cpu, img: &mut Image) -> Result<u64> {
    if cpu.gpr[1] == 0 || img.read64(cpu.gpr[4] + 40)? == 0 {
        return fail(img, 87);
    }
    // No URL cache. A cache-only miss never attempts an HTTP connection.
    let cache_only = cpu.gpr[8] & 6 == 2;
    fail(img, if cache_only { 2 } else { 12029 })
}

impl System {
    // Wine msasn1/main.c, ASN1_CreateModule. The callback tables belong to
    // the caller and remain guest addresses throughout the module's lifetime.
    pub(super) fn asn1_module(&mut self, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let sp = cpu.gpr[4];
        let encoder = img.read64(sp + 40)?;
        let decoder = img.read64(sp + 48)?;
        let free = img.read64(sp + 56)?;
        let sizes = img.read64(sp + 64)?;
        if [encoder, decoder, free, sizes].contains(&0) {
            return Ok(0);
        }
        let magic = img.read64(sp + 72)? as u32;
        let rule = cpu.gpr[2] as u32;
        let module = self.alloc(img, 48)?;
        img.put64(module, u64::from(magic) | (u64::from(rule) << 32))?;
        img.put64(module + 8, (cpu.gpr[8] & 0xffff_ffff) | (cpu.gpr[9] << 32))?;
        img.put64(module + 16, free)?;
        img.put64(module + 24, sizes)?;
        if rule & 0x703 != 0 {
            img.put64(module + 32, encoder)?;
            img.put64(module + 40, decoder)?;
        }
        Ok(module)
    }
}

fn count(img: &Image, ptr: u64) -> Result<u32> {
    let p = img.offset(ptr, 4)?;
    Ok(u32::from_le_bytes(img.mem[p..p + 4].try_into().unwrap()))
}

fn capacity(img: &mut Image, out: u64, size: u64, len: usize) -> Result<bool> {
    let cap = if out != 0 {
        count(img, size)? as usize
    } else {
        0
    };
    let p = img.writable(size, 4)?;
    img.mem[p..p + 4].copy_from_slice(&(len as u32).to_le_bytes());
    if out != 0 && cap < len {
        return Ok(false);
    }
    if out != 0 {
        img.writable(out, len)?;
    }
    Ok(true)
}

fn name(cert: &Certificate, issuer: bool, kind: u32, attr: Option<Oid>) -> Option<String> {
    const CN: Oid = Oid::new_unwrap("2.5.4.3");
    const OU: Oid = Oid::new_unwrap("2.5.4.11");
    const O: Oid = Oid::new_unwrap("2.5.4.10");
    const EMAIL: Oid = Oid::new_unwrap("1.2.840.113549.1.9.1");
    let tbs = &cert.tbs_certificate;
    let alt = if issuer {
        tbs.get::<IssuerAltName>().ok()?.map(|(_, a)| a.0)
    } else {
        tbs.get::<SubjectAltName>().ok()?.map(|(_, a)| a.0)
    }
    .unwrap_or_default();
    let dn = if issuer { &tbs.issuer } else { &tbs.subject };
    let dn = if dn.0.is_empty() {
        alt.iter()
            .find_map(|n| match n {
                GeneralName::DirectoryName(n) => Some(n),
                _ => None,
            })
            .unwrap_or(dn)
    } else {
        dn
    };
    let field = |oid: Option<Oid>| {
        let v = &dn
            .0
            .iter()
            .flat_map(|rdn| rdn.0.iter())
            .find(|x| oid.is_none_or(|o| x.oid == o))?
            .value;
        let b = v.value();
        match v.tag() {
            Tag::Utf8String | Tag::PrintableString | Tag::Ia5String => {
                std::str::from_utf8(b).ok().map(str::to_owned)
            }
            Tag::BmpString if b.len().is_multiple_of(2) => String::from_utf16(
                &b.as_chunks::<2>()
                    .0
                    .iter()
                    .map(|w| u16::from_be_bytes(*w))
                    .collect::<Vec<_>>(),
            )
            .ok(),
            _ => None,
        }
    };
    let mail = || {
        alt.iter().find_map(|n| match n {
            GeneralName::Rfc822Name(s) => Some(s.to_string()),
            _ => None,
        })
    };
    let text = match kind {
        1 => mail().or_else(|| field(Some(EMAIL))),
        3 => field(attr),
        4 | 5 => [CN, OU, O, EMAIL]
            .into_iter()
            .find_map(|oid| field(Some(oid)))
            .or_else(mail)
            .or_else(|| field(None)),
        6 => alt
            .iter()
            .find_map(|n| match n {
                GeneralName::DnsName(s) => Some(s.to_string()),
                _ => None,
            })
            .or_else(|| field(Some(CN))),
        7 => alt.iter().find_map(|n| match n {
            GeneralName::UniformResourceIdentifier(s) => Some(s.to_string()),
            _ => None,
        }),
        _ => None,
    }?;
    (!text.contains('\0')).then_some(text)
}

impl System {
    #[cfg(test)]
    pub(super) fn message_store(&self, handle: u64) -> Option<&[Vec<u8>]> {
        self.certificates
            .entries
            .values()
            .find(|entry| entry.store == handle)
            .map(|entry| entry.certs.as_ref())
    }

    fn free_context(&mut self, address: u64) -> bool {
        let entries = &mut self.certificates.entries;
        let Some(size) = entries.get(&address).and_then(|entry| entry.allocation) else {
            return false;
        };
        entries.remove(&address);
        self.allocations.insert(address, size);
        self.free(address);
        true
    }

    fn signer_cert(&self, p: u64) -> Option<Certificate> {
        let entry = self.certificates.entries.get(&p)?;
        Certificate::from_der(entry.certs.get(entry.signer)?).ok()
    }

    fn crypt_alloc(&mut self, img: &mut Image, len: usize) -> Result<u64> {
        if self.certificates.memory.len() >= 4096
            || len > 16 << 20
            || self.certificates.memory.values().sum::<usize>() + len > 32 << 20
        {
            return fail(img, 8);
        }
        let addr = self.alloc(img, len as u64)?;
        let size = self
            .allocations
            .remove(&addr)
            .ok_or("missing crypt32 allocation")?;
        self.certificates.memory.insert(addr, size);
        Ok(addr)
    }

    fn verify_signature(&mut self, img: &mut Image, cpu: &Cpu) -> Result<u64> {
        let (params, index, data, n) = (
            cpu.gpr[1],
            cpu.gpr[2] as u32 as usize,
            cpu.gpr[8],
            cpu.gpr[9] as u32 as usize,
        );
        let sp = cpu.gpr[4];
        img.offset(sp, 64)?;
        let out = img.read64(sp + 40)?;
        let size = img.read64(sp + 48)?;
        let context = img.read64(sp + 56)?;
        if context != 0 {
            img.put64(context, 0)?;
        }
        if params == 0 || data == 0 || n == 0 || n > verify::MAX_MESSAGE {
            return fail(img, INVALID_ARGUMENT);
        }
        let bytes = count(img, params)?;
        if self.guest_debug {
            eprintln!(
                "compat CryptVerifyMessageSignature header={bytes} index={index} bytes={n} output={} size={} context={}",
                out != 0,
                size != 0,
                context != 0
            );
        }
        if !matches!(bytes, 32 | 40) {
            return fail(img, INVALID_ARGUMENT);
        }
        img.offset(params, bytes as usize)?;
        let encoding = count(img, params + 4)?;
        if self.guest_debug {
            eprintln!(
                "compat CryptVerifyMessageSignature encoding={encoding:#x} provider={} callback={} strong={}",
                img.read64(params + 8)? != 0,
                img.read64(params + 16)? != 0,
                bytes == 40 && img.read64(params + 32)? != 0
            );
        }
        if encoding != 0x10001 {
            return fail(img, INVALID_ARGUMENT);
        }
        if img.read64(params + 8)? != 0
            || img.read64(params + 16)? != 0
            || bytes == 40 && img.read64(params + 32)? != 0
        {
            return fail(img, 50);
        }
        // Some callers pass WIN_CERTIFICATE.dwLength with the bCertificate pointer.
        // Exclude the header only for an exact revision 2 PKCS#7 record.
        let n = if n > 8
            && data.checked_sub(8).and_then(|p| img.read64(p).ok())
                == Some(0x0002_0200_0000_0000 | n as u64)
        {
            n - 8
        } else {
            n
        };
        let offset = img.offset(data, n)?;
        let signed = match verify::verify(&img.mem[offset..offset + n], index) {
            Ok(s) => s,
            Err(e) => return fail(img, e),
        };
        if size != 0 && !capacity(img, out, size, signed.content.len())? {
            return fail(img, 234);
        }
        if context != 0 {
            if self.certificates.entries.len() >= 64 || self.certificates.next == u16::MAX {
                return fail(img, 8);
            }
            let store = STORE + self.certificates.next as u64 + 1;
            let Ok(mut layout) =
                Layout::context(&signed.certificate, &signed.certs[signed.signer], store)
            else {
                return fail(img, verify::INVALID);
            };
            let len = layout.bytes.len();
            if !self.certificates.fits(len, &signed.certs, 1) {
                return fail(img, 8);
            }
            let ptr = self.alloc(img, len as u64)?;
            let bytes = self
                .allocations
                .remove(&ptr)
                .ok_or("missing certificate context")?;
            layout.relocate(ptr);
            let p = img.writable(ptr, len)?;
            img.mem[p..p + len].copy_from_slice(&layout.bytes);
            self.certificates.entries.insert(
                ptr,
                Context {
                    store,
                    allocation: Some(bytes),
                    certs: signed.certs.into(),
                    signer: signed.signer,
                },
            );
            self.certificates.next += 1;
            img.put64(context, ptr)?;
        }
        if out != 0 && size != 0 {
            let n = signed.content.len();
            let p = img.writable(out, n)?;
            img.mem[p..p + n].copy_from_slice(&signed.content);
        }
        Ok(1)
    }

    pub(super) fn crypt(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        match op {
            "CryptBinaryToStringA" | "CryptBinaryToStringW" => {
                binary::encode(img, cpu, op.ends_with('W'))
            }
            "CertFreeCertificateChain" => Ok(0),
            "CertGetCertificateChain" => {
                let out = img.read64(cpu.gpr[4] + 64)?;
                if out != 0 && img.put64(out, 0).is_err()
                    || b == 0
                    || img.read64(cpu.gpr[4] + 40)? == 0
                {
                    return fail(img, INVALID_ARGUMENT);
                }
                // A certificate store alone does not establish a trusted chain.
                fail(img, 50)
            }
            "CertVerifyCertificateChainPolicy" => fail(
                img,
                if b == 0 || d == 0 {
                    INVALID_ARGUMENT
                } else {
                    50
                },
            ),
            "CryptMsgOpenToDecode" | "CryptMsgUpdate" | "CryptMsgGetParam" | "CryptMsgClose" => {
                self.certificates.messages.call(op, cpu, img)
            }
            "CertOpenSystemStoreA"
            | "CertOpenSystemStoreW"
            | "CertEnumCertificatesInStore"
            | "CertFindCertificateInStore"
            | "CertGetIssuerCertificateFromStore"
            | "CertAddEncodedCertificateToStore"
            | "CryptDecodeObjectEx"
            | "CertOpenStore"
            | "CertCloseStore"
            | "CertAddStoreToCollection"
            | "CryptDecodeObject" => self.certificate_store(op, img, cpu),
            "CryptVerifyMessageSignature" => {
                let ok = self.verify_signature(img, cpu)?;
                if self.guest_debug {
                    let error = if ok == 0 {
                        count(img, img.teb + 0x68)?
                    } else {
                        0
                    };
                    eprintln!("compat CryptVerifyMessageSignature result={ok} error={error:#x}");
                }
                Ok(ok)
            }
            "CryptMemAlloc" => self.crypt_alloc(img, a as u32 as usize),
            "CryptMemFree" => {
                if a != 0 {
                    let Some(size) = self.certificates.memory.remove(&a) else {
                        return fail(img, 87);
                    };
                    self.allocations.insert(a, size);
                    self.free(a);
                }
                Ok(0)
            }
            "CertFreeCertificateContext" => {
                if a != 0 && !self.free_context(a) {
                    return fail(img, 87);
                }
                Ok(1)
            }
            "CertVerifyTimeValidity" => {
                let now = if a != 0 {
                    img.read64(a)?
                } else {
                    let delta = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_err(|_| "clock before Unix epoch")?;
                    (delta.as_nanos() / 100) as u64 + 116_444_736_000_000_000
                };
                img.offset(b, 80)?;
                Ok(if now < img.read64(b + 64)? {
                    u32::MAX as u64
                } else if now > img.read64(b + 72)? {
                    1
                } else {
                    0
                })
            }
            "CertGetEnhancedKeyUsage" => {
                let flags = b as u32;
                if d == 0 || !matches!(flags, 0 | 2 | 4) {
                    return fail(img, 87);
                }
                let Some(cert) = self.signer_cert(a) else {
                    return fail(img, 87);
                };
                if flags == 4 {
                    return fail(img, NOT_FOUND);
                }
                let Ok(eku) = cert.tbs_certificate.get::<ExtendedKeyUsage>() else {
                    return fail(img, verify::INVALID);
                };
                if flags == 2 && eku.is_none() {
                    return fail(img, NOT_FOUND);
                }
                let status = if eku.is_none() { NOT_FOUND } else { 0 };
                let mut result = Layout::usage(&eku.map(|(_, usage)| usage.0).unwrap_or_default());
                let len = result.bytes.len();
                if !capacity(img, c, d, len)? {
                    return fail(img, 234);
                }
                if c != 0 {
                    result.relocate(c);
                    let p = img.writable(c, len)?;
                    img.mem[p..p + len].copy_from_slice(&result.bytes);
                }
                set_error(img, status)?;
                Ok(1)
            }
            "CertGetNameStringA" | "CertGetNameStringW" => {
                let Some(cert) = self.signer_cert(a) else {
                    return fail(img, 87);
                };
                let kind = b as u32;
                if !matches!(kind, 1 | 3..=7) || c as u32 & !1 != 0 {
                    return fail(img, 50);
                }
                let attr = if kind == 3 {
                    if d == 0 {
                        return fail(img, 87);
                    }
                    let Some(id) = std::str::from_utf8(byte_string(img, d, 128, None)?)
                        .ok()
                        .and_then(|s| s.parse().ok())
                    else {
                        return fail(img, 87);
                    };
                    Some(id)
                } else {
                    None
                };
                let s = name(&cert, c as u32 == 1, kind, attr).unwrap_or_default();
                let sp = cpu.gpr[4];
                img.offset(sp, 56)?;
                let out = img.read64(sp + 40)?;
                let cap = img.read64(sp + 48)? as u32 as usize;
                let wide = op.ends_with('W');
                let n = s.encode_utf16().count() + 1;
                if cap == 0 || out == 0 {
                    return Ok(n as u64);
                }
                let count = n.min(cap);
                let width = if wide { 2 } else { 1 };
                let index = img.writable(out, width * count)?;
                for (i, unit) in s.encode_utf16().take(count - 1).chain([0]).enumerate() {
                    let p = index + i * width;
                    if wide {
                        img.mem[p..p + 2].copy_from_slice(&unit.to_le_bytes());
                    } else {
                        img.mem[p] = cp1252_encode(unit).unwrap_or(b'?');
                    }
                }
                Ok(count as u64)
            }
            _ => Err("unsupported crypt32 operation".into()),
        }
    }
}

#[cfg(test)]
mod tests;
