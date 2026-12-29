use super::{chain, trust::VerifiedSigner, verify};
use der::{
    Decode, Encode, Sequence, Tag, Tagged,
    asn1::{GeneralizedTime, ObjectIdentifier as Oid, OctetStringRef, UintRef},
};
use rustls_pki_types::UnixTime;
use sha2::{Digest, Sha256};
use std::time::Duration;
use x509_cert::{attr::Attributes, ext::pkix::ExtendedKeyUsage, spki::AlgorithmIdentifierRef};

const RFC3161: Oid = Oid::new_unwrap("1.3.6.1.4.1.311.3.3.1");
const TST_INFO: Oid = Oid::new_unwrap("1.2.840.113549.1.9.16.1.4");
const SIGNING_CERT_V2: Oid = Oid::new_unwrap("1.2.840.113549.1.9.16.2.47");
const TSA: Oid = Oid::new_unwrap("1.3.6.1.5.5.7.3.8");
const SHA256: Oid = Oid::new_unwrap("2.16.840.1.101.3.4.2.1");

#[derive(Sequence)]
struct Imprint<'a> {
    algorithm: AlgorithmIdentifierRef<'a>,
    value: OctetStringRef<'a>,
}

#[derive(Sequence)]
struct TimeStamp<'a> {
    version: u8,
    policy: Oid,
    imprint: Imprint<'a>,
    serial: UintRef<'a>,
    generated: GeneralizedTime,
}

// ESSCertIDv2 with the default SHA-256 algorithm and no issuerSerial.
#[derive(Sequence)]
struct CertHash<'a> {
    digest: OctetStringRef<'a>,
}

#[derive(Sequence)]
struct SigningCert<'a> {
    hashes: Vec<CertHash<'a>>,
}

fn single(attrs: &Attributes, oid: Oid) -> Option<&der::asn1::Any> {
    let mut iter = attrs.iter().filter(|a| a.oid == oid);
    let first = iter.next()?;
    if iter.next().is_some() || first.values.len() != 1 {
        return None;
    }
    first.values.get(0)
}

pub(super) fn verify_token(primary: &verify::Verified, now: Duration) -> Option<VerifiedSigner> {
    let mut token = single(primary.signer_info.unsigned_attrs.as_ref()?, RFC3161)?
        .to_der()
        .ok()?;
    order_certificates(&mut token)?;
    let signed = verify::verify(&token, 0).ok()?;
    if !signed.single_signature || signed.content_type != TST_INFO {
        return None;
    }
    let stamp = TimeStamp::from_der(&signed.content).ok()?;
    let time = stamp.generated.to_unix_duration();
    let alg = stamp.imprint.algorithm;
    if stamp.version != 1
        || time > now
        || alg.oid != SHA256
        || alg
            .parameters
            .is_some_and(|p| p.tag() != Tag::Null || !p.value().is_empty())
        || stamp.imprint.value.as_bytes()
            != &Sha256::digest(primary.signer_info.signature.as_bytes())[..]
    {
        return None;
    }
    let (critical, eku) = signed
        .certificate
        .tbs_certificate
        .get::<ExtendedKeyUsage>()
        .ok()??;
    if !critical || eku.0 != [TSA] {
        return None;
    }
    let ess = single(signed.signer_info.signed_attrs.as_ref()?, SIGNING_CERT_V2)?;
    let cert: SigningCert<'_> = ess.decode_as().ok()?;
    if cert.hashes.len() != 1
        || cert.hashes[0].digest.as_bytes() != &Sha256::digest(&signed.certs[signed.signer])[..]
    {
        return None;
    }
    let at = UnixTime::since_unix_epoch(time);
    let chain = chain::timestamp_path(&signed, at)?;
    chain::verified_path(primary, at)?;
    Some(VerifiedSigner {
        signer: signed.signer_info,
        chain,
        time: (time.as_nanos() / 100) as u64 + 116_444_736_000_000_000,
    })
}

// RFC 5652 permits BER for the outer CMS container. Keep signed attributes and
// individual X.509 encodings byte-for-byte, ordering only the certificate SET.
fn order_certificates(token: &mut [u8]) -> Option<()> {
    use der::asn1::AnyRef;
    use der::{Reader, SliceReader};
    let outer = AnyRef::from_der(token).ok()?;
    let mut fields = SliceReader::new(outer.value()).ok()?;
    Oid::decode(&mut fields).ok()?;
    let payload = AnyRef::decode(&mut fields).ok()?;
    if payload.tag().octet() != 0xa0 || !fields.is_finished() {
        return None;
    }
    let body = AnyRef::from_der(payload.value()).ok()?;
    let mut fields = SliceReader::new(body.value()).ok()?;
    for _ in 0..3 {
        AnyRef::decode(&mut fields).ok()?;
    }
    let certs = AnyRef::decode(&mut fields).ok()?;
    if certs.tag().octet() != 0xa0 {
        return None;
    }
    let bytes = certs.value();
    let end = token
        .len()
        .checked_sub(usize::try_from(fields.remaining_len()).ok()?)?;
    let start = end.checked_sub(bytes.len())?;
    let mut cert_reader = SliceReader::new(bytes).ok()?;
    let mut parts = Vec::new();
    while !cert_reader.is_finished() {
        let start = usize::try_from(cert_reader.position()).ok()?;
        if parts.len() >= 64 || AnyRef::decode(&mut cert_reader).ok()?.tag() != Tag::Sequence {
            return None;
        }
        let end = usize::try_from(cert_reader.position()).ok()?;
        parts.push(&bytes[start..end]);
    }
    if !parts.is_sorted() {
        parts.sort_unstable();
        let ordered = parts.concat();
        token.get_mut(start..end)?.copy_from_slice(&ordered);
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unrelated_and_malformed_certificate_sets() {
        let mut input = super::super::tests::fixture();
        assert!(order_certificates(&mut input).is_some());
        let msg = verify::verify(&input, 0).unwrap();
        assert!(verify_token(&msg, Duration::MAX).is_none());
        for end in 0..input.len() {
            let mut short = input[..end].to_vec();
            assert!(order_certificates(&mut short).is_none());
        }
    }

    #[test]
    #[ignore = "requires locally supplied PE images with a currently trusted RFC 3161 signer"]
    fn verifies_timestamp_binding_and_rejects_tampering() {
        use super::super::pe_digest;
        let paths = std::env::var_os("BLACK_TIMESTAMP_PE").unwrap();
        let mut count = 0;
        for path in std::env::split_paths(&paths) {
            let file = std::fs::read(path).unwrap();
            let mut primary = verify::verify(pe_digest::message(&file).unwrap(), 0).unwrap();
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap();
            let ts = verify_token(&primary, now).expect("missing verified timestamp");
            assert!(ts.chain.len() >= 2);
            assert!(verify_token(&primary, Duration::ZERO).is_none());
            let signature = primary.signer_info.signature.clone();
            primary.signer_info.signature =
                der::asn1::OctetString::new(vec![0; signature.as_bytes().len()]).unwrap();
            assert!(verify_token(&primary, now).is_none());
            primary.signer_info.signature = signature;
            let token = single(
                primary.signer_info.unsigned_attrs.as_ref().unwrap(),
                RFC3161,
            )
            .unwrap();
            let mut raw = token.to_der().unwrap();
            *raw.last_mut().unwrap() ^= 1;
            let bad = x509_cert::attr::Attribute {
                oid: RFC3161,
                values: vec![der::asn1::Any::from_der(&raw).unwrap()]
                    .try_into()
                    .unwrap(),
            };
            primary.signer_info.unsigned_attrs = Some(vec![bad].try_into().unwrap());
            assert!(verify_token(&primary, now).is_none());
            count += 1;
        }
        assert!(count > 0);
    }
}
