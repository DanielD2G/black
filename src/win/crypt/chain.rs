use super::verify::Verified;
use der::Decode;
use rsa::{Pkcs1v15Sign, RsaPublicKey, pkcs1::DecodeRsaPublicKey, traits::PublicKeyParts};
use rustls_pki_types::{
    AlgorithmIdentifier, CertificateDer, InvalidSignature, SignatureVerificationAlgorithm,
    UnixTime, alg_id, pem::PemObject,
};
use sha2::{Digest, Sha256, Sha384, Sha512};
use std::sync::OnceLock;
use webpki::{EndEntityCert, KeyUsage, anchor_from_trusted_cert};
use x509_cert::{Certificate, ext::pkix::KeyUsage as KeyBits};

const ROOT: &[u8] = include_bytes!("digicert-trusted-root-g4.pem");
const CODE_SIGNING: &[u8] = &[0x2b, 6, 1, 5, 5, 7, 3, 3];

#[derive(Debug)]
enum Rsa {
    Sha256,
    Sha384,
    Sha512,
}

impl SignatureVerificationAlgorithm for Rsa {
    fn public_key_alg_id(&self) -> AlgorithmIdentifier {
        alg_id::RSA_ENCRYPTION
    }

    fn signature_alg_id(&self) -> AlgorithmIdentifier {
        match self {
            Self::Sha256 => alg_id::RSA_PKCS1_SHA256,
            Self::Sha384 => alg_id::RSA_PKCS1_SHA384,
            Self::Sha512 => alg_id::RSA_PKCS1_SHA512,
        }
    }

    fn verify_signature(
        &self,
        public_key: &[u8],
        message: &[u8],
        signature: &[u8],
    ) -> Result<(), InvalidSignature> {
        if public_key.len() > 544 {
            return Err(InvalidSignature);
        }
        let key = RsaPublicKey::from_pkcs1_der(public_key).map_err(|_| InvalidSignature)?;
        if key.n().bits() < 2048 || key.size() > 512 || key.size() != signature.len() {
            return Err(InvalidSignature);
        }
        match self {
            Self::Sha256 => key.verify(
                Pkcs1v15Sign::new::<Sha256>(),
                &Sha256::digest(message),
                signature,
            ),
            Self::Sha384 => key.verify(
                Pkcs1v15Sign::new::<Sha384>(),
                &Sha384::digest(message),
                signature,
            ),
            Self::Sha512 => key.verify(
                Pkcs1v15Sign::new::<Sha512>(),
                &Sha512::digest(message),
                signature,
            ),
        }
        .map_err(|_| InvalidSignature)
    }
}

fn root() -> Option<&'static CertificateDer<'static>> {
    static PINNED: OnceLock<Option<CertificateDer<'static>>> = OnceLock::new();
    PINNED
        .get_or_init(|| {
            let der = CertificateDer::from_pem_slice(ROOT).ok()?;
            let hash = Sha256::digest(der.as_ref());
            (format!("{hash:x}")
                == "552f7bdcf1a7af9e6ce672017f4f12abf77240c78e761ac203d1d9d20ac89988")
                .then_some(der)
        })
        .as_ref()
}

pub(super) fn verified_path(signed: &Verified, now: UnixTime) -> Option<Vec<Vec<u8>>> {
    verify_usage(signed, now, CODE_SIGNING)
}

pub(super) fn timestamp_path(signed: &Verified, now: UnixTime) -> Option<Vec<Vec<u8>>> {
    verify_usage(signed, now, &[0x2b, 6, 1, 5, 5, 7, 3, 8])
}

fn verify_usage(signed: &Verified, now: UnixTime, purpose: &'static [u8]) -> Option<Vec<Vec<u8>>> {
    let root = root()?;
    let anchor = anchor_from_trusted_cert(root).ok()?;
    let leaf = signed.certs.get(signed.signer)?;
    let der = CertificateDer::from(leaf.as_slice());
    let end = EndEntityCert::try_from(&der).ok()?;
    if !matches!(signed.certificate.tbs_certificate.get::<KeyBits>(), Ok(Some((_,bits))) if bits.digital_signature())
    {
        return None;
    }
    let intermediates = signed
        .certs
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != signed.signer)
        .map(|(_, b)| CertificateDer::from(b.as_slice()))
        .collect::<Vec<_>>();
    let anchors = [anchor];
    let path = end
        .verify_for_usage(
            &[&Rsa::Sha256, &Rsa::Sha384, &Rsa::Sha512],
            &anchors,
            &intermediates,
            now,
            KeyUsage::required(purpose),
            None,
            None,
        )
        .ok()?;
    let mut chain = vec![leaf.clone()];
    for cert in path.intermediate_certificates() {
        let ca = Certificate::from_der(cert.der().as_ref()).ok()?;
        if !matches!(ca.tbs_certificate.get::<KeyBits>(), Ok(Some((_,bits))) if bits.key_cert_sign())
        {
            return None;
        }
        chain.push(cert.der().as_ref().to_vec());
    }
    chain.push(root.as_ref().to_vec());
    Some(chain)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_an_independent_root_can_anchor_the_code_signing_chain() {
        assert!(anchor_from_trusted_cert(root().unwrap()).is_ok());
        let raw = super::super::tests::fixture();
        let message = super::super::verify::verify(&raw, 0).unwrap();
        assert!(
            verified_path(
                &message,
                UnixTime::since_unix_epoch(std::time::Duration::from_secs(1_800_000_000))
            )
            .is_none()
        );
    }
}
