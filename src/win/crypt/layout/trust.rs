use super::*;
use crate::win::crypt::trust::{CERT_SIZE, CERTS, SIGNER, VerifiedFile, VerifiedSigner};
use der::Decode;
use x509_cert::attr::Attributes;

impl Layout {
    fn wide(&mut self, at: usize, value: u64) {
        self.bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }

    fn array(&mut self, at: usize, len: usize) -> usize {
        let off = self.bytes.len().next_multiple_of(8);
        self.pointers.push((at, off));
        self.bytes.resize(off + len, 0);
        off
    }

    fn attrs(&mut self, at: usize, attrs: Option<&Attributes>) -> der::Result<()> {
        let Some(attrs) = attrs.filter(|a| !a.is_empty()) else {
            return Ok(());
        };
        self.uint(at, attrs.len() as u32);
        let mut p = self.array(at + 8, 24 * attrs.len());
        for attr in attrs.iter() {
            self.oid(p, attr.oid);
            self.uint(p + 8, attr.values.len() as u32);
            let values = self.array(p + 16, 16 * attr.values.len());
            for (i, value) in attr.values.iter().enumerate() {
                self.blob(values + 16 * i, &value.to_der()?);
            }
            p += 24;
        }
        Ok(())
    }

    fn signer_info(&mut self, signer: usize, file: &VerifiedSigner) -> der::Result<()> {
        let info = &file.signer;
        let p = self.array(signer + 32, 136);
        self.uint(p, info.version as u32);
        let leaf = Certificate::from_der(&file.chain[0])?.tbs_certificate;
        self.blob(p + 8, &leaf.issuer.to_der()?);
        let mut serial = leaf.serial_number.as_bytes().to_vec();
        serial.reverse();
        self.blob(p + 24, &serial);
        self.algorithm(p + 40, &info.digest_alg)?;
        self.algorithm(p + 64, &info.signature_algorithm)?;
        self.blob(p + 88, info.signature.as_bytes());
        self.attrs(p + 104, info.signed_attrs.as_ref())?;
        self.attrs(p + 120, info.unsigned_attrs.as_ref())
    }

    pub(in crate::win::crypt) fn provider(
        file: &VerifiedFile,
        store: u64,
        data: u64,
        hwnd: u64,
        opened: bool,
    ) -> der::Result<(Self, Vec<usize>)> {
        // x64 CRYPT_PROVIDER_DATA, CRYPT_PROVIDER_SGNR and contiguous CRYPT_PROVIDER_CERT records.
        let mut out = Self::new(8, CERTS + CERT_SIZE * file.primary.chain.len());
        out.uint(0, SIGNER as u32);
        out.wide(8, data);
        out.uint(16, u32::from(opened));
        out.wide(24, hwnd);
        let guid = out.array(32, 16);
        out.bytes[guid..guid + 16].copy_from_slice(&crate::win::crypt::trust::GENERIC_VERIFY);
        let count = 1 + usize::from(file.counter.is_some());
        out.uint(88, count as u32);
        let stores = out.array(96, 8 * count);
        for i in 0..count {
            out.wide(stores + i * 8, store + i as u64);
        }
        out.uint(104, 0x10001);
        out.uint(120, 1);
        out.pointers.push((128, SIGNER));
        out.oid(168, ObjectIdentifier::new_unwrap("1.3.6.1.5.5.7.3.3"));
        out.wide(180, file.primary.time);
        out.uint(200, 0x00010000);
        let mut contexts = out.append_signer(SIGNER, store, &file.primary)?;
        if let Some(counter) = &file.counter {
            let next = out.array(SIGNER + 48, 64 + CERT_SIZE * counter.chain.len());
            out.uint(SIGNER + 44, 1);
            out.uint(next + 24, 0x10);
            contexts.extend(out.append_signer(next, store + 1, counter)?);
        }
        Ok((out, contexts))
    }

    fn append_signer(
        &mut self,
        signer: usize,
        store: u64,
        file: &VerifiedSigner,
    ) -> der::Result<Vec<usize>> {
        let n = file.chain.len();
        let certs = signer + 64;
        self.uint(signer, 64);
        self.wide(signer + 4, file.time);
        self.uint(signer + 12, n as u32);
        self.pointers.push((signer + 16, certs));
        self.signer_info(signer, file)?;

        let chain = self.array(signer + 56, 72);
        self.uint(chain, 72);
        self.uint(chain + 12, 1);
        let simple_ptr = self.array(chain + 16, 8);
        let simple = self.array(simple_ptr, 40);
        self.uint(simple, 40);
        self.uint(simple + 12, n as u32);
        let elements = self.array(simple + 16, n * 8);
        let mut contexts = Vec::with_capacity(n);
        for (i, der) in file.chain.iter().enumerate() {
            let p = certs + i * CERT_SIZE;
            self.uint(p, CERT_SIZE as u32);
            let is_root = i + 1 == n;
            self.uint(p + 20, u32::from(is_root));
            self.uint(p + 24, u32::from(is_root));
            // The pinned anchor is trusted independently of its self-signature.
            if !is_root {
                self.uint(p + 36, 0x11000000);
            }
            let element = self.array(elements + i * 8, 56);
            self.uint(element, 56);
            self.pointers.push((p + 80, element));
            let ctx = Self::context(&Certificate::from_der(der)?, der, store)?;
            let start = self.array(p + 8, ctx.bytes.len());
            self.bytes[start..].copy_from_slice(&ctx.bytes);
            self.pointers.extend(
                ctx.pointers
                    .into_iter()
                    .map(|(a, b)| (a + start, b + start)),
            );
            self.pointers.push((element + 8, start));
            contexts.push(start);
        }
        Ok(contexts)
    }
}
