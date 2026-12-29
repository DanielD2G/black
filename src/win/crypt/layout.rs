mod trust;
use der::{
    Encode,
    asn1::{BitString, ObjectIdentifier},
};
use x509_cert::Certificate;
use x509_cert::{spki::AlgorithmIdentifierOwned, time::Time};

// Build Wincrypt structures and their pointees in a single guest allocation.
pub(super) struct Layout {
    pub bytes: Vec<u8>,
    pointers: Vec<(usize, usize)>,
    /// Bytes in a pointer: 4 for the contexts of a 32-bit program, which looks
    /// into them itself.
    word: usize,
}

fn filetime(t: Time) -> u64 {
    (t.to_unix_duration().as_secs() + 11_644_473_600) * 10_000_000
}

impl Layout {
    fn new(word: usize, n: usize) -> Self {
        Self {
            bytes: vec![0; n],
            pointers: Vec::new(),
            word,
        }
    }

    pub fn relocate(&mut self, base: u64) {
        for &(at, off) in &self.pointers {
            self.bytes[at..at + self.word]
                .copy_from_slice(&(base + off as u64).to_le_bytes()[..self.word]);
        }
    }

    fn uint(&mut self, at: usize, n: u32) {
        self.bytes[at..at + 4].copy_from_slice(&n.to_le_bytes());
    }

    fn oid(&mut self, at: usize, oid: ObjectIdentifier) {
        self.pointers.push((at, self.bytes.len()));
        self.bytes.extend_from_slice(oid.to_string().as_bytes());
        self.bytes.push(0);
    }

    fn blob(&mut self, at: usize, bytes: &[u8]) {
        if !bytes.is_empty() {
            self.uint(at, bytes.len() as u32);
            self.pointers.push((at + self.word, self.bytes.len()));
            self.bytes.extend_from_slice(bytes);
        }
    }

    fn bits(&mut self, at: usize, bits: &BitString) {
        self.blob(at, bits.raw_bytes());
        self.uint(at + 2 * self.word, bits.unused_bits() as u32);
    }

    fn algorithm(&mut self, at: usize, alg: &AlgorithmIdentifierOwned) -> der::Result<()> {
        self.oid(at, alg.oid);
        if let Some(p) = &alg.parameters {
            self.blob(at + self.word, &p.to_der()?);
        }
        Ok(())
    }

    pub fn context(certificate: &Certificate, der: &[u8], store: u64) -> der::Result<Self> {
        Self::context_of(crate::wow::word() as usize, certificate, der, store)
    }

    fn context_of(
        word: usize,
        certificate: &Certificate,
        der: &[u8],
        store: u64,
    ) -> der::Result<Self> {
        // A blob takes two words, an algorithm or a string of bits three.
        let info = 5 * word;
        let ext = info + if word == 4 { 112 } else { 208 };
        let each = 4 * word;
        let tbs = &certificate.tbs_certificate;
        let extensions = tbs.extensions.as_deref().unwrap_or_default();
        let mut out = Self::new(word, ext + each * extensions.len());
        out.uint(0, 1);
        out.pointers.push((word, out.bytes.len()));
        out.bytes.extend_from_slice(der);
        out.uint(2 * word, der.len() as u32);
        out.pointers.push((3 * word, info));
        out.bytes[4 * word..5 * word].copy_from_slice(&store.to_le_bytes()[..word]);
        out.uint(info, tbs.version as u32);
        let mut serial = tbs.serial_number.as_bytes().to_vec();
        serial.reverse();
        out.blob(info + word, &serial);
        out.algorithm(info + 3 * word, &tbs.signature)?;
        out.blob(info + 6 * word, &tbs.issuer.to_der()?);
        let dates = info + 8 * word;
        out.bytes[dates..dates + 8]
            .copy_from_slice(&filetime(tbs.validity.not_before).to_le_bytes());
        out.bytes[dates + 8..dates + 16]
            .copy_from_slice(&filetime(tbs.validity.not_after).to_le_bytes());
        let rest = dates + 16;
        out.blob(rest, &tbs.subject.to_der()?);
        out.algorithm(rest + 2 * word, &tbs.subject_public_key_info.algorithm)?;
        out.bits(
            rest + 5 * word,
            &tbs.subject_public_key_info.subject_public_key,
        );
        if let Some(bits) = &tbs.issuer_unique_id {
            out.bits(rest + 8 * word, bits);
        }
        if let Some(bits) = &tbs.subject_unique_id {
            out.bits(rest + 11 * word, bits);
        }
        if !extensions.is_empty() {
            out.uint(rest + 14 * word, extensions.len() as u32);
            out.pointers.push((rest + 15 * word, ext));
            for (i, x) in extensions.iter().enumerate() {
                let at = ext + each * i;
                out.oid(at, x.extn_id);
                out.uint(at + word, u32::from(x.critical));
                out.blob(at + 2 * word, x.extn_value.as_bytes());
            }
        }
        Ok(out)
    }

    pub fn decoded(kind: u64, encoded: &[u8]) -> der::Result<Self> {
        use der::{Decode, asn1::OctetStringRef};
        use x509_cert::ext::pkix::ExtendedKeyUsage;
        let word = crate::wow::word() as usize;
        match kind {
            17 | 30 => {
                let mut out = Self::new(word, 8);
                let time = if kind == 17 {
                    Time::UtcTime(der::asn1::UtcTime::from_der(encoded)?)
                } else {
                    Time::from_der(encoded)?
                };
                out.bytes.copy_from_slice(&filetime(time).to_le_bytes());
                Ok(out)
            }
            14 | 26 => {
                let mut out = Self::new(word, 3 * word);
                out.bits(0, &BitString::from_der(encoded)?);
                Ok(out)
            }
            25 => {
                let mut out = Self::new(word, 2 * word);
                out.blob(0, OctetStringRef::from_der(encoded)?.as_bytes());
                Ok(out)
            }
            36 => Ok(Self::usage(&ExtendedKeyUsage::from_der(encoded)?.0)),
            _ => Err(der::ErrorKind::Failed.into()),
        }
    }

    pub fn usage(oids: &[ObjectIdentifier]) -> Self {
        let word = crate::wow::word() as usize;
        let mut out = Self::new(word, (2 + oids.len()) * word);
        if !oids.is_empty() {
            out.uint(0, oids.len() as u32);
            out.pointers.push((word, 2 * word));
            for (i, &oid) in oids.iter().enumerate() {
                out.oid((2 + i) * word, oid);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use der::Decode;
    use rustls_pki_types::{CertificateDer, pem::PemObject};

    #[test]
    fn contexts_follow_the_width_of_a_pointer() {
        let raw = CertificateDer::from_pem_slice(include_bytes!("digicert-trusted-root-g4.pem"))
            .unwrap()
            .to_vec();
        let certificate = Certificate::from_der(&raw).unwrap();
        for word in [4, 8] {
            let mut out = Layout::context_of(word, &certificate, &raw, 0x1234).unwrap();
            out.relocate(0x10000);
            let read = |at: usize| {
                let mut value = [0; 8];
                value[..word].copy_from_slice(&out.bytes[at..at + word]);
                u64::from_le_bytes(value) as usize
            };
            let encoded = read(word) - 0x10000;
            assert_eq!(&out.bytes[encoded..encoded + raw.len()], raw);
            assert_eq!(
                out.bytes[2 * word..2 * word + 4],
                (raw.len() as u32).to_le_bytes()
            );
            assert_eq!(read(4 * word), 0x1234);
            let info = read(3 * word) - 0x10000;
            assert_eq!(info, 5 * word);
            let subject = info + 8 * word + 16;
            let name = certificate.tbs_certificate.subject.to_der().unwrap();
            let at = read(subject + word) - 0x10000;
            assert_eq!(&out.bytes[at..at + name.len()], name);
            let extensions = certificate
                .tbs_certificate
                .extensions
                .as_deref()
                .unwrap_or_default();
            assert_eq!(out.bytes[subject + 14 * word], extensions.len() as u8);
        }
    }

    #[test]
    fn decoded_values_follow_the_width_of_a_pointer() {
        const BASE: usize = 0x10000;
        let decode = |kind, encoded: &[u8]| {
            let mut out = Layout::decoded(kind, encoded).unwrap();
            out.relocate(BASE as u64);
            out.bytes
        };
        for word in [4, 8] {
            let decode = |kind, encoded: &[u8]| match word {
                4 => crate::wow::narrow(|| decode(kind, encoded)),
                _ => decode(kind, encoded),
            };
            let read = |bytes: &[u8], at: usize| {
                let mut value = [0; 8];
                value[..word].copy_from_slice(&bytes[at..at + word]);
                usize::from_le_bytes(value)
            };
            let bits = decode(14, &[3, 3, 4, 0xab, 0xf0]);
            assert_eq!(bits.len(), 3 * word + 2);
            assert_eq!((bits[0], bits[2 * word]), (2, 4));
            assert_eq!(bits[read(&bits, word) - BASE..], [0xab, 0xf0]);
            let octets = decode(25, &[4, 3, 7, 8, 9]);
            assert_eq!((octets.len(), octets[0]), (2 * word + 3, 3));
            assert_eq!(octets[read(&octets, word) - BASE..], [7, 8, 9]);
            // Server and client authentication.
            let usage = decode(
                36,
                &[
                    0x30, 20, 6, 8, 43, 6, 1, 5, 5, 7, 3, 1, 6, 8, 43, 6, 1, 5, 5, 7, 3, 2,
                ],
            );
            assert_eq!(usage[0], 2);
            let list = read(&usage, word) - BASE;
            assert_eq!(list, 2 * word);
            for (i, oid) in [b"1.3.6.1.5.5.7.3.1\0", b"1.3.6.1.5.5.7.3.2\0"]
                .into_iter()
                .enumerate()
            {
                let at = read(&usage, list + i * word) - BASE;
                assert_eq!(&usage[at..at + oid.len()], oid);
            }
        }
    }
}
