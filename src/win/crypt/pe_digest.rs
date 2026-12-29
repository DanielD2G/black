use der::{
    Decode, Sequence, Tag, Tagged,
    asn1::{AnyRef, BitStringRef, ObjectIdentifier as Oid, OctetStringRef},
};
use sha2::{Digest, Sha256, Sha384, Sha512};
use x509_cert::spki::AlgorithmIdentifierRef;

const PE_IMAGE: Oid = Oid::new_unwrap("1.3.6.1.4.1.311.2.1.15");
const SHA256: Oid = Oid::new_unwrap("2.16.840.1.101.3.4.2.1");
const SHA384: Oid = Oid::new_unwrap("2.16.840.1.101.3.4.2.2");
const SHA512: Oid = Oid::new_unwrap("2.16.840.1.101.3.4.2.3");

#[derive(Sequence)]
struct ImageData<'a> {
    flags: Option<BitStringRef<'a>>,
    file: AnyRef<'a>,
}

#[derive(Sequence)]
struct Attribute<'a> {
    kind: Oid,
    image: ImageData<'a>,
}

#[derive(Sequence)]
struct DigestInfo<'a> {
    algorithm: AlgorithmIdentifierRef<'a>,
    value: OctetStringRef<'a>,
}

#[derive(Sequence)]
struct Indirect<'a> {
    data: Attribute<'a>,
    digest: DigestInfo<'a>,
}

// SpcPeImageData's link can use the legacy explicit [0] wrapper. The flags
// and the link do not alter which bytes are hashed by the PE SIP.
fn link(mut link: AnyRef<'_>) -> Option<()> {
    if link.tag().octet() == 0xa0 {
        link = AnyRef::from_der(link.value()).ok()?;
    }
    let value = link.value();
    match link.tag().octet() {
        0x80 if value.is_ascii() => Some(()),
        0xa1 => {
            use der::{Reader, SliceReader};
            let mut r = SliceReader::new(value).ok()?;
            let id = OctetStringRef::decode(&mut r).ok()?;
            OctetStringRef::decode(&mut r).ok()?;
            (id.as_bytes().len() == 16 && r.is_finished()).then_some(())
        }
        0xa2 => {
            let file = AnyRef::from_der(value).ok()?;
            match file.tag().octet() {
                0x80 if file.value().len().is_multiple_of(2) => Some(()),
                0x81 if file.value().is_ascii() => Some(()),
                _ => None,
            }
        }
        _ => None,
    }
}

fn parse(indirect: &[u8]) -> Option<DigestInfo<'_>> {
    let msg = Indirect::from_der(indirect).ok()?;
    if msg.data.kind != PE_IMAGE
        || msg
            .digest
            .algorithm
            .parameters
            .is_some_and(|p| p.tag() != Tag::Null || !p.value().is_empty())
    {
        return None;
    }
    link(msg.data.image.file)?;
    let expected = match msg.digest.algorithm.oid {
        SHA256 => 32,
        SHA384 => 48,
        SHA512 => 64,
        _ => return None,
    };
    (msg.digest.value.as_bytes().len() == expected).then_some(msg.digest)
}

pub(super) fn algorithm(indirect: &[u8]) -> Option<Oid> {
    Some(parse(indirect)?.algorithm.oid)
}

fn word(bytes: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(bytes.get(at..)?.first_chunk::<2>().copied()?) as usize)
}

fn dword(bytes: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(bytes.get(at..)?.first_chunk::<4>().copied()?) as usize)
}

fn ranges(file: &[u8]) -> Option<([&[u8]; 3], &[u8])> {
    if !file.starts_with(b"MZ") {
        return None;
    }
    let pe = dword(file, 60)?;
    let header = file.get(pe..)?;
    if pe < 64 || !header.starts_with(b"PE\0\0") {
        return None;
    }
    let count = word(header, 6)?;
    if !(1..=96).contains(&count) {
        return None;
    }
    let opt_end = 24 + word(header, 20)?;
    let opt = header.get(24..opt_end)?;
    let dirs = match word(opt, 0)? {
        0x10b => 96,
        0x20b => 112,
        _ => return None,
    };
    let n = dword(opt, dirs - 4)?;
    if n <= 4 || n > opt.len().checked_sub(dirs)? / 8 {
        return None;
    }
    let size = dword(opt, 60)?;
    let cert = dword(opt, dirs + 32)?;
    let cert_len = dword(opt, dirs + 36)?;
    if cert_len < 8
        || !cert_len.is_multiple_of(8)
        || !cert.is_multiple_of(8)
        || cert.checked_add(cert_len)? != file.len()
        || size > cert
    {
        return None;
    }
    let table_end = opt_end + 40 * count;
    if pe.checked_add(table_end)? > size {
        return None;
    }

    // For packed sections, sorting by PointerToRawData gives one continuous
    // stream including the overlay before the certificate table. Reject gaps
    // and overlaps rather than leaving bytes outside SUM_OF_BYTES_HASHED.
    let mut sections = [(0, 0); 96];
    let mut used = 0;
    for section in header.get(opt_end..table_end)?.as_chunks::<40>().0 {
        let len = dword(section, 16)?;
        if len != 0 {
            sections[used] = (dword(section, 20)?, len);
            used += 1;
        }
    }
    sections[..used].sort_unstable();
    let mut end = size;
    for &(start, len) in &sections[..used] {
        if start != end {
            return None;
        }
        end = start.checked_add(len)?;
        if end > cert {
            return None;
        }
    }

    let checksum = pe + 24 + 64;
    let directory = pe + 24 + dirs + 32;
    Some((
        [
            file.get(..checksum)?,
            file.get(checksum + 4..directory)?,
            file.get(directory + 8..cert)?,
        ],
        &file[cert..],
    ))
}

pub(super) fn message(file: &[u8]) -> Option<&[u8]> {
    let (_, table) = ranges(file)?;
    let size = dword(table, 0)?;
    if size <= 8
        || size.next_multiple_of(8) != table.len()
        || word(table, 4)? != 0x200
        || word(table, 6)? != 2
        || table.get(size..)?.iter().any(|b| *b != 0)
    {
        return None;
    }
    table.get(8..size)
}

fn matches<D: Digest>(parts: [&[u8]; 3], expected: &[u8]) -> bool {
    let mut hash = D::new();
    for bytes in parts {
        hash.update(bytes);
    }
    &hash.finalize()[..] == expected
}

pub(super) fn check(file: &[u8], indirect: &[u8]) -> bool {
    let (Some(info), Some((parts, _))) = (parse(indirect), ranges(file)) else {
        return false;
    };
    let expected = info.value.as_bytes();
    match info.algorithm.oid {
        SHA256 => matches::<Sha256>(parts, expected),
        SHA384 => matches::<Sha384>(parts, expected),
        SHA512 => matches::<Sha512>(parts, expected),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPT: usize = 0x98;
    const CERT: usize = 0x608;
    const TABLE: usize = OPT + 240;
    const DIR: usize = OPT + 144;

    fn put(bytes: &mut [u8], off: usize, num: u32) {
        bytes[off..off + 4].copy_from_slice(&num.to_le_bytes());
    }

    fn pe(plus: bool) -> Vec<u8> {
        let mut b = vec![0u8; CERT + 16];
        let dirs = if plus { 112 } else { 96 };
        let opt_len = dirs + 128;
        b[..2].copy_from_slice(b"MZ");
        put(&mut b, 0x3c, 0x80);
        b[0x80..0x82].copy_from_slice(b"PE");
        b[0x86] = 3;
        b[0x94] = opt_len as u8;
        put(&mut b, OPT, if plus { 0x20b } else { 0x10b });
        put(&mut b, OPT + 60, 0x200);
        put(&mut b, OPT + dirs - 4, 16);
        put(&mut b, OPT + dirs + 32, CERT as u32);
        put(&mut b, OPT + dirs + 36, 16);
        let sections = OPT + opt_len;
        for (i, start) in [0x400, 0x200].into_iter().enumerate() {
            put(&mut b, sections + 40 * i + 16, 0x200);
            put(&mut b, sections + 40 * i + 20, start);
        }
        b[0x200..0x400].fill(0x41);
        b[0x400..0x600].fill(0x42);
        b[0x600..CERT].fill(0x43);
        put(&mut b, CERT, 13);
        put(&mut b, CERT + 4, 0x00020200);
        b
    }

    fn indirect(file: &[u8], plus: bool, id: u8) -> Vec<u8> {
        let dir = if plus { DIR } else { DIR - 16 };
        let mut stream = file[..CERT].to_vec();
        stream.drain(dir..dir + 8);
        stream.drain(OPT + 64..OPT + 68);
        let digest = match id {
            1 => Sha256::digest(stream).to_vec(),
            2 => Sha384::digest(stream).to_vec(),
            _ => Sha512::digest(stream).to_vec(),
        };
        let n = digest.len() as u8;
        let mut der = vec![0x30, n + 44, 0x30, 23];
        der.extend([6, 10, 0x2b, 6, 1, 4, 1, 0x82, 0x37, 2, 1, 15]);
        der.extend([0x30, 9, 3, 1, 0, 0xa0, 4, 0xa2, 2, 0x80, 0]);
        der.extend([0x30, n + 17, 0x30, 13]);
        der.extend([6, 9, 0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, id, 5, 0, 4, n]);
        der.extend_from_slice(&digest);
        der
    }

    #[test]
    fn pe32_and_plus_cover_headers_sections_and_overlay() {
        for plus in [false, true] {
            for (id, oid) in [(1, SHA256), (2, SHA384), (3, SHA512)] {
                let mut file = pe(plus);
                let content = indirect(&file, plus, id);
                assert_eq!(algorithm(&content), Some(oid));
                assert!(check(&file, &content));
                file[OPT + 64..OPT + 68].fill(0xa5);
                file[CERT + 8] ^= 1;
                assert!(check(&file, &content));
                for off in [
                    3,
                    OPT + 63,
                    OPT + 68,
                    0x1ff,
                    0x200,
                    0x400,
                    0x5ff,
                    0x600,
                    CERT - 1,
                ] {
                    file[off] ^= 1;
                    assert!(!check(&file, &content), "{off:x}");
                    file[off] ^= 1;
                }
            }
        }
    }

    #[test]
    fn malformed_spc_or_inconsistent_digest_is_rejected() {
        let file = pe(true);
        let content = indirect(&file, true, 1);
        for n in 0..content.len() {
            assert!(!check(&file, &content[..n]));
        }
        for i in [0, 15, 16, 21, 24, 31, 43, 44, 46, 47, 48, content.len() - 1] {
            let mut bad = content.clone();
            bad[i] ^= 1;
            assert!(!check(&file, &bad), "byte {i}");
        }
        let mut extra = content;
        extra.push(0);
        assert!(!check(&file, &extra));
    }

    #[test]
    fn malformed_layouts_fail_even_with_recomputed_digest() {
        let file = pe(true);
        let content = indirect(&file, true, 1);
        for n in 0..file.len() {
            assert!(!check(&file[..n], &content));
        }
        for (off, n) in [
            (60, u32::MAX),
            (0x86, 97),
            (0x94, 110),
            (OPT, 0),
            (OPT + 60, 511),
            (OPT + 108, 4),
            (OPT + 108, u32::MAX),
            (DIR, 0),
            (DIR, u32::MAX),
            (DIR + 4, 0),
            (DIR + 4, u32::MAX),
            (TABLE + 16, u32::MAX),
            (TABLE + 20, 0x200),
            (TABLE + 20, 0x401),
            (TABLE + 20, u32::MAX),
            (TABLE + 56, 0x201),
            (TABLE + 60, 0x1ff),
        ] {
            let mut bad = file.clone();
            put(&mut bad, off, n);
            assert!(!check(&bad, &indirect(&bad, true, 1)), "{off:x}={n}");
        }
        let mut trailing = file;
        trailing.push(0);
        assert!(!check(&trailing, &content));
        put(&mut trailing, DIR + 4, 17);
        assert!(!check(&trailing, &content));
    }
}
