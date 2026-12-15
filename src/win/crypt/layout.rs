mod trust;
use der::{
    Encode,
    asn1::{BitString, ObjectIdentifier},
};
use x509_cert::Certificate;
use x509_cert::{spki::AlgorithmIdentifierOwned, time::Time};

// Build x64 Wincrypt structures and their pointees in a single guest allocation.
pub(super) struct Layout {
    pub bytes: Vec<u8>,
    pointers: Vec<(usize, usize)>,
}

fn filetime(t: Time) -> u64 {
    (t.to_unix_duration().as_secs() + 11_644_473_600) * 10_000_000
}

impl Layout {
    fn new(n: usize) -> Self {
        Self {
            bytes: vec![0; n],
            pointers: Vec::new(),
        }
    }

    pub fn relocate(&mut self, base: u64) {
        for &(at, off) in &self.pointers {
            self.bytes[at..at + 8].copy_from_slice(&(base + off as u64).to_le_bytes());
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
            self.pointers.push((at + 8, self.bytes.len()));
            self.bytes.extend_from_slice(bytes);
        }
    }

    fn bits(&mut self, at: usize, bits: &BitString) {
        self.blob(at, bits.raw_bytes());
        self.uint(at + 16, bits.unused_bits() as u32);
    }

    fn algorithm(&mut self, at: usize, alg: &AlgorithmIdentifierOwned) -> der::Result<()> {
        self.oid(at, alg.oid);
        if let Some(p) = &alg.parameters {
            self.blob(at + 8, &p.to_der()?);
        }
        Ok(())
    }

    pub fn context(certificate: &Certificate, der: &[u8], store: u64) -> der::Result<Self> {
        const INFO: usize = 40;
        const EXT: usize = INFO + 208;
        let tbs = &certificate.tbs_certificate;
        let ext = tbs.extensions.as_deref().unwrap_or_default();
        let mut out = Self::new(EXT + 32 * ext.len());
        out.uint(0, 1);
        out.pointers.push((8, out.bytes.len()));
        out.bytes.extend_from_slice(der);
        out.uint(16, der.len() as u32);
        out.pointers.push((24, INFO));
        out.bytes[32..40].copy_from_slice(&store.to_le_bytes());
        out.uint(INFO, tbs.version as u32);
        let mut serial = tbs.serial_number.as_bytes().to_vec();
        serial.reverse();
        out.blob(INFO + 8, &serial);
        out.algorithm(INFO + 24, &tbs.signature)?;
        out.blob(INFO + 48, &tbs.issuer.to_der()?);
        out.bytes[INFO + 64..INFO + 72]
            .copy_from_slice(&filetime(tbs.validity.not_before).to_le_bytes());
        out.bytes[INFO + 72..INFO + 80]
            .copy_from_slice(&filetime(tbs.validity.not_after).to_le_bytes());
        out.blob(INFO + 80, &tbs.subject.to_der()?);
        out.algorithm(INFO + 96, &tbs.subject_public_key_info.algorithm)?;
        out.bits(INFO + 120, &tbs.subject_public_key_info.subject_public_key);
        if let Some(bits) = &tbs.issuer_unique_id {
            out.bits(INFO + 144, bits);
        }
        if let Some(bits) = &tbs.subject_unique_id {
            out.bits(INFO + 168, bits);
        }
        if !ext.is_empty() {
            out.uint(INFO + 192, ext.len() as u32);
            out.pointers.push((INFO + 200, EXT));
            for (i, x) in ext.iter().enumerate() {
                let at = EXT + 32 * i;
                out.oid(at, x.extn_id);
                out.uint(at + 8, u32::from(x.critical));
                out.blob(at + 16, x.extn_value.as_bytes());
            }
        }
        Ok(out)
    }

    pub fn decoded(kind: u64, encoded: &[u8]) -> der::Result<Self> {
        use der::{Decode, asn1::OctetStringRef};
        use x509_cert::ext::pkix::ExtendedKeyUsage;
        match kind {
            17 | 30 => {
                let mut out = Self::new(8);
                let time = if kind == 17 {
                    Time::UtcTime(der::asn1::UtcTime::from_der(encoded)?)
                } else {
                    Time::from_der(encoded)?
                };
                out.bytes.copy_from_slice(&filetime(time).to_le_bytes());
                Ok(out)
            }
            14 | 26 => {
                let mut out = Self::new(24);
                out.bits(0, &BitString::from_der(encoded)?);
                Ok(out)
            }
            25 => {
                let mut out = Self::new(16);
                out.blob(0, OctetStringRef::from_der(encoded)?.as_bytes());
                Ok(out)
            }
            36 => Ok(Self::usage(&ExtendedKeyUsage::from_der(encoded)?.0)),
            _ => Err(der::ErrorKind::Failed.into()),
        }
    }

    pub fn usage(oids: &[ObjectIdentifier]) -> Self {
        let mut out = Self::new(16 + oids.len() * 8);
        if !oids.is_empty() {
            out.uint(0, oids.len() as u32);
            out.pointers.push((8, 16));
            for (i, &oid) in oids.iter().enumerate() {
                out.oid(16 + i * 8, oid);
            }
        }
        out
    }
}
