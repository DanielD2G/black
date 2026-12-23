use cms::{
    cert::CertificateChoices,
    content_info::ContentInfo,
    signed_data::{SignedData, SignerIdentifier},
};
use der::{
    Decode, Encode, Reader, SliceReader, Tag, Tagged,
    asn1::{AnyRef, ObjectIdentifier as Oid},
};
use rsa::{Pkcs1v15Sign, RsaPublicKey, pkcs1::DecodeRsaPublicKey, traits::PublicKeyParts};
use sha2::{Digest, Sha256, Sha384, Sha512};
use x509_cert::{Certificate, ext::pkix::SubjectKeyIdentifier, spki::AlgorithmIdentifierOwned};

pub(super) const MAX_MESSAGE: usize = 4 << 20;
pub(super) const INVALID: u32 = 0x8009310b;
const BAD_ALGORITHM: u32 = 0x80090008;
const BAD_SIGNATURE: u32 = 0x80090006;
const NO_SIGNER: u32 = 0x8009200e;
const NO_CERT: u32 = 0x80092004;
const WRONG_TYPE: u32 = 0x8009200a;
const SIGNED: Oid = Oid::new_unwrap("1.2.840.113549.1.7.2");
const DATA: Oid = Oid::new_unwrap("1.2.840.113549.1.7.1");
pub(super) const SPC_INDIRECT_DATA: Oid = Oid::new_unwrap("1.3.6.1.4.1.311.2.1.4");
const NESTED_SIGNATURE: Oid = Oid::new_unwrap("1.3.6.1.4.1.311.2.4.1");
const CONTENT_TYPE: Oid = Oid::new_unwrap("1.2.840.113549.1.9.3");
const MESSAGE_DIGEST: Oid = Oid::new_unwrap("1.2.840.113549.1.9.4");
const RSA: Oid = Oid::new_unwrap("1.2.840.113549.1.1.1");

pub(super) struct Verified {
    pub certs: Vec<Vec<u8>>,
    pub signer: usize,
    pub certificate: Certificate,
    pub content: Vec<u8>,
    pub content_type: Oid,
    pub digest_alg: Oid,
    pub single_signature: bool,
    pub signer_info: cms::signed_data::SignerInfo,
}

// Bound SET sorting and nesting before decoding allocating CMS / X.509 types.
fn bounded(data: &[u8], depth: u8, budget: &mut usize) -> der::Result<bool> {
    if depth == 0 {
        return Ok(false);
    }
    let mut reader = SliceReader::new(data)?;
    let mut fields = 0;
    while !reader.is_finished() {
        fields += 1;
        if *budget == 0 || fields > 128 {
            return Ok(false);
        }
        *budget -= 1;
        let item = AnyRef::decode(&mut reader)?;
        if item.tag().is_constructed() && !bounded(item.value(), depth - 1, budget)? {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn envelope(raw: &[u8]) -> der::Result<ContentInfo> {
    let mut reader = SliceReader::new(raw)?;
    let item = AnyRef::decode(&mut reader)?;
    // WIN_CERTIFICATE can include zero padding up to the next eight-byte boundary.
    let end = usize::try_from(reader.position())?;
    if raw.len() - end > 7
        || raw[end..].iter().any(|&c| c != 0)
        || !bounded(item.value(), 32, &mut 8192)?
    {
        return Err(Tag::Sequence.value_error());
    }
    item.decode_as()
}

fn simple(alg: &AlgorithmIdentifierOwned) -> bool {
    alg.parameters
        .as_ref()
        .is_none_or(|p| p.tag() == Tag::Null && p.value().is_empty())
}

fn matches(cert: &Certificate, sid: &SignerIdentifier) -> bool {
    let tbs = &cert.tbs_certificate;
    match sid {
        SignerIdentifier::IssuerAndSerialNumber(id) => {
            id.issuer == tbs.issuer && id.serial_number == tbs.serial_number
        }
        SignerIdentifier::SubjectKeyIdentifier(id) => {
            matches!(tbs.get::<SubjectKeyIdentifier>(), Ok(Some((_,ref key))) if key == id)
        }
    }
}

// Only the CMS signature is checked here. Chain policy and PE file hashes belong to WinVerifyTrust.
pub(super) fn verify(raw: &[u8], index: usize) -> Result<Verified, u32> {
    if raw.len() > MAX_MESSAGE {
        return Err(INVALID);
    }
    let outer = envelope(raw).map_err(|_| INVALID)?;
    if outer.content_type != SIGNED {
        return Err(WRONG_TYPE);
    }
    let signed: SignedData = outer.content.decode_as().map_err(|_| INVALID)?;
    if signed.to_der().map_err(|_| INVALID)? != outer.content.to_der().map_err(|_| INVALID)? {
        return Err(INVALID);
    }
    let signer = signed.signer_infos.0.get(index).ok_or(NO_SIGNER)?;
    if !simple(&signer.digest_alg)
        || !simple(&signer.signature_algorithm)
        || !signed
            .digest_algorithms
            .iter()
            .any(|a| a.oid == signer.digest_alg.oid && simple(a))
    {
        return Err(BAD_ALGORITHM);
    }
    type Hash = fn(&[u8]) -> Vec<u8>;
    let (hash, padding, sig_oid): (Hash, _, _) = match signer.digest_alg.oid {
        oid if oid == Oid::new_unwrap("2.16.840.1.101.3.4.2.1") => (
            |s| Sha256::digest(s).to_vec(),
            Pkcs1v15Sign::new::<Sha256>(),
            Oid::new_unwrap("1.2.840.113549.1.1.11"),
        ),
        oid if oid == Oid::new_unwrap("2.16.840.1.101.3.4.2.2") => (
            |s| Sha384::digest(s).to_vec(),
            Pkcs1v15Sign::new::<Sha384>(),
            Oid::new_unwrap("1.2.840.113549.1.1.12"),
        ),
        oid if oid == Oid::new_unwrap("2.16.840.1.101.3.4.2.3") => (
            |s| Sha512::digest(s).to_vec(),
            Pkcs1v15Sign::new::<Sha512>(),
            Oid::new_unwrap("1.2.840.113549.1.1.13"),
        ),
        _ => return Err(BAD_ALGORITHM),
    };
    if signer.signature_algorithm.oid != RSA && signer.signature_algorithm.oid != sig_oid {
        return Err(BAD_ALGORITHM);
    }
    let info = signed.encap_content_info;
    let inner = info.econtent.ok_or(WRONG_TYPE)?;
    if inner.tag() != Tag::OctetString
        && !(info.econtent_type == SPC_INDIRECT_DATA && inner.tag() == Tag::Sequence)
    {
        return Err(WRONG_TYPE);
    }
    // PKCS#7 Authenticode signs the SEQUENCE value, excluding the tag and length (RFC 5652 5.2.1).
    let digest = hash(inner.value());
    let signed_hash = if let Some(attrs) = &signer.signed_attrs {
        let attribute = |oid| {
            let mut a = attrs.iter().filter(|a| a.oid == oid);
            let first = a.next().ok_or(BAD_SIGNATURE)?;
            if a.next().is_some() || first.values.len() != 1 {
                return Err(BAD_SIGNATURE);
            }
            first.values.get(0).ok_or(BAD_SIGNATURE)
        };
        let md = attribute(MESSAGE_DIGEST)?;
        if md.tag() != Tag::OctetString
            || md.value() != digest
            || attribute(CONTENT_TYPE)?
                .decode_as::<Oid>()
                .map_err(|_| INVALID)?
                != info.econtent_type
        {
            return Err(BAD_SIGNATURE);
        }
        hash(&attrs.to_der().map_err(|_| INVALID)?)
    } else if info.econtent_type == DATA {
        digest
    } else {
        return Err(BAD_SIGNATURE);
    };
    let entries = signed.certificates.ok_or(NO_CERT)?.0;
    if entries.len() > 64 {
        return Err(INVALID);
    }
    let mut certs = Vec::with_capacity(entries.len());
    let mut found = None;
    let mut total = 0;
    for entry in entries.iter() {
        let CertificateChoices::Certificate(cert) = entry else {
            continue;
        };
        if matches(cert, &signer.sid) && found.replace((certs.len(), cert)).is_some() {
            return Err(INVALID);
        }
        let bytes = cert.to_der().map_err(|_| INVALID)?;
        total += bytes.len();
        if total > 1 << 20 {
            return Err(INVALID);
        }
        certs.push(bytes);
    }
    let (signer_id, certificate) = found.ok_or(NO_CERT)?;
    let spki = &certificate.tbs_certificate.subject_public_key_info;
    if spki.algorithm.oid != RSA || !simple(&spki.algorithm) {
        return Err(BAD_ALGORITHM);
    }
    let key_bytes = spki.subject_public_key.as_bytes().ok_or(INVALID)?;
    if key_bytes.len() > 544 {
        return Err(INVALID);
    }
    let key = RsaPublicKey::from_pkcs1_der(key_bytes).map_err(|_| INVALID)?;
    if key.n().bits() < 2048 || key.size() > 512 || signer.signature.as_bytes().len() != key.size()
    {
        return Err(BAD_SIGNATURE);
    }
    key.verify(padding, &signed_hash, signer.signature.as_bytes())
        .map_err(|_| BAD_SIGNATURE)?;
    let content = if inner.tag() == Tag::OctetString {
        inner.value().to_vec()
    } else {
        inner.to_der().map_err(|_| INVALID)?
    };
    Ok(Verified {
        certs,
        signer: signer_id,
        certificate: certificate.clone(),
        content_type: info.econtent_type,
        digest_alg: signer.digest_alg.oid,
        single_signature: signed.signer_infos.0.len() == 1
            && [&signer.signed_attrs, &signer.unsigned_attrs]
                .into_iter()
                .flatten()
                .all(|attrs| attrs.iter().all(|a| a.oid != NESTED_SIGNATURE)),
        signer_info: signed
            .signer_infos
            .0
            .into_vec()
            .into_iter()
            .nth(index)
            .ok_or(NO_SIGNER)?,
        content,
    })
}

#[test]
fn nested_signature_is_not_a_single_signer_for_trust_policy() {
    use der::asn1::Any;
    use x509_cert::attr::Attribute;

    let raw = super::tests::fixture();
    assert!(verify(&raw, 0).unwrap().single_signature);
    let mut outer = envelope(&raw).unwrap();
    let mut signed: SignedData = outer.content.decode_as().unwrap();
    let mut signer = signed.signer_infos.0.get(0).unwrap().clone();
    let nested = Attribute {
        oid: NESTED_SIGNATURE,
        values: vec![Any::new(Tag::OctetString, raw).unwrap()]
            .try_into()
            .unwrap(),
    };
    signer.unsigned_attrs = Some(vec![nested].try_into().unwrap());
    signed.signer_infos.0 = vec![signer].try_into().unwrap();
    outer.content = Any::encode_from(&signed).unwrap();
    assert!(
        !verify(&outer.to_der().unwrap(), 0)
            .unwrap()
            .single_signature
    );
}
