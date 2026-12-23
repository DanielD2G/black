mod hash;

use super::*;

const MESSAGE: &[u8] = b"Black verified";

// OpenSSL cms -sign -binary -nodetach -md sha256 -nosmimecap, RSA 2048, codeSigning.
pub(super) fn fixture() -> Vec<u8> {
    let text = include_str!("test.der.hex").lines().collect::<String>();
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn verifies_attached_cms_and_rejects_corruption() {
    let raw = fixture();
    let valid = verify::verify(&raw, 0).unwrap();
    assert_eq!(valid.content, MESSAGE);
    assert_eq!(valid.certs.len(), 1);
    assert_eq!(verify::verify(&raw, 1).err(), Some(0x8009200e));
    for at in [
        raw.windows(MESSAGE.len())
            .position(|w| w == MESSAGE)
            .unwrap(),
        raw.len() - 1,
    ] {
        let mut bad = raw.clone();
        bad[at] ^= 1;
        assert_eq!(verify::verify(&bad, 0).err(), Some(0x80090006));
    }
    for len in 0..raw.len() {
        assert!(verify::verify(&raw[..len], 0).is_err());
    }
    let mut padded = raw;
    padded.extend_from_slice(&[0; 3]);
    assert!(verify::verify(&padded, 0).is_ok());
    padded.push(1);
    assert!(verify::verify(&padded, 0).is_err());
}

pub(super) struct Guest {
    pub(super) system: System,
    pub(super) img: Image,
    pub(super) p: u64,
    n: u64,
}

impl Guest {
    pub(super) fn new() -> Self {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut system = System::new(&img);
        let p = system.alloc(&mut img, 8192).unwrap();
        img.put64(p, 32 | (0x10001 << 32)).unwrap();
        let der = fixture();
        let i = img.writable(p + 1024, der.len()).unwrap();
        img.mem[i..i + der.len()].copy_from_slice(&der);
        Self {
            system,
            img,
            p,
            n: der.len() as u64,
        }
    }
    pub(super) fn call(&mut self, op: &str, args: &[u64]) -> u64 {
        self.import("crypt32.dll", op, args)
    }
    fn import(&mut self, dll: &str, op: &str, args: &[u64]) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = self.img.stack;
        for (reg, &value) in [1, 2, 8, 9].into_iter().zip(args) {
            cpu.gpr[reg] = value;
        }
        for (i, &value) in args.iter().skip(4).enumerate() {
            self.img
                .put64(self.img.stack + 40 + i as u64 * 8, value)
                .unwrap();
        }
        self.system
            .call(&format!("{dll}!{op}"), &mut cpu, &mut self.img, false, b"")
            .unwrap();
        cpu.gpr[0]
    }
    pub(super) fn verify(&mut self, out: u64, size: u64, cert: u64) -> u64 {
        self.call(
            "CryptVerifyMessageSignature",
            &[self.p, 0, self.p + 1024, self.n, out, size, cert],
        )
    }
    fn last_error(&self) -> u32 {
        count(&self.img, self.img.teb + 0x68).unwrap()
    }
}

#[test]
fn guest_certificate_layout_name_usage_time_and_lifetime() {
    let mut g = Guest::new();
    let p = g.p;
    let (out, len, cert) = (p + 256, p + 64, p + 72);
    assert_eq!(g.verify(0, len, 0), 1);
    assert_eq!(count(&g.img, len).unwrap(), MESSAGE.len() as u32);
    assert_eq!(g.verify(out, len, cert), 1);
    assert_eq!(byte_string(&g.img, out, 64, None).unwrap(), MESSAGE);
    let ctx = g.img.read64(cert).unwrap();
    assert_ne!(ctx, 0);
    assert_eq!(count(&g.img, ctx).unwrap(), 1);
    let info = g.img.read64(ctx + 24).unwrap();
    let store = g.img.read64(ctx + 32).unwrap();
    let raw = &g.system.message_store(store).unwrap()[0];
    assert_eq!(count(&g.img, ctx + 16).unwrap(), raw.len() as u32);
    let der = g
        .img
        .offset(g.img.read64(ctx + 8).unwrap(), raw.len())
        .unwrap();
    assert_eq!(&g.img.mem[der..der + raw.len()], raw);
    assert_eq!(count(&g.img, info).unwrap(), 2);
    assert!(count(&g.img, info + 192).unwrap() >= 1);
    let not_before = g.img.read64(info + 64).unwrap();
    let not_after = g.img.read64(info + 72).unwrap();
    for (time, expected) in [
        (not_before - 1, u32::MAX as u64),
        (not_before, 0),
        (not_after, 0),
        (not_after + 1, 1),
    ] {
        g.img.put64(out, time).unwrap();
        assert_eq!(g.call("CertVerifyTimeValidity", &[out, info]), expected);
    }
    for (op, wide) in [("CertGetNameStringA", false), ("CertGetNameStringW", true)] {
        assert_eq!(g.call(op, &[ctx, 4, 0, 0, 0, 0]), 11);
        assert_eq!(g.call(op, &[ctx, 4, 0, 0, out, 11]), 11);
        assert_eq!(string(&g.img, out, wide).unwrap(), "Black Test");
        assert_eq!(g.call(op, &[ctx, 4, 0, 0, out, 4]), 4);
        assert_eq!(string(&g.img, out, wide).unwrap(), "Bla");
    }
    assert_eq!(g.call("CertGetEnhancedKeyUsage", &[ctx, 4, 0, len]), 0);
    assert_eq!(g.last_error(), NOT_FOUND);
    assert_eq!(g.call("CertGetEnhancedKeyUsage", &[ctx, 2, 0, len]), 1);
    let size = count(&g.img, len).unwrap() as u64;
    let usage = g.call("CryptMemAlloc", &[size]);
    assert_ne!(usage, 0);
    assert_eq!(g.call("CertGetEnhancedKeyUsage", &[ctx, 0, usage, len]), 1);
    assert_eq!(count(&g.img, usage).unwrap(), 1);
    let rg = g.img.read64(usage + 8).unwrap();
    assert_eq!(
        string(&g.img, g.img.read64(rg).unwrap(), false).unwrap(),
        "1.3.6.1.5.5.7.3.3"
    );
    g.call("CryptMemFree", &[usage]);
    assert!(g.system.certificates.memory.is_empty());
    assert_eq!(g.call("CertFreeCertificateContext", &[ctx]), 1);
    assert!(g.system.message_store(store).is_none());
    assert_eq!(g.call("CertFreeCertificateContext", &[ctx]), 0);
}

#[test]
fn guest_short_output_and_invalid_signatures_do_not_publish_contexts() {
    let mut g = Guest::new();
    let p = g.p;
    let (out, len, cert) = (p + 256, p + 64, p + 72);
    g.img.put64(out, 42).unwrap();
    g.img.put64(cert, 73).unwrap();
    g.img.put64(len, 1).unwrap();
    assert_eq!(g.verify(out, len, cert), 0);
    assert_eq!(g.last_error(), 234);
    assert_eq!(count(&g.img, len).unwrap(), MESSAGE.len() as u32);
    assert_eq!(g.img.read64(cert).unwrap(), 0);
    assert_eq!(g.img.read64(out).unwrap(), 42);
    g.img.put64(p + 16, 1).unwrap();
    assert_eq!(g.verify(out, len, cert), 0);
    assert_eq!(g.last_error(), 50);
    g.img.put64(p + 16, 0).unwrap();
    let end = g.img.writable(p + 1024 + g.n - 1, 1).unwrap();
    g.img.mem[end] ^= 1;
    g.img.put64(cert, 73).unwrap();
    assert_eq!(g.verify(out, len, cert), 0);
    assert_eq!(g.last_error(), 0x80090006);
    assert_eq!(g.img.read64(cert).unwrap(), 0);
    assert_eq!(g.img.read64(out).unwrap(), 42);
    assert!(g.system.certificates.entries.is_empty());
}

#[test]
fn decode_uses_two_pass_layout_and_rejects_short_or_invalid_payloads() {
    let mut g = Guest::new();
    let p = g.p;
    let input = p + 128;
    let size = p + 160;
    let out = p + 256;
    let encoded = b"\x17\r240101000000Z";
    let off = g.img.writable(input, encoded.len()).unwrap();
    g.img.mem[off..off + encoded.len()].copy_from_slice(encoded);
    let mut args = [0x10001, 17, input, encoded.len() as u64, 0, 0, size];
    assert_eq!(g.call("CryptDecodeObject", &args), 1);
    assert_eq!(count(&g.img, size).unwrap(), 8);
    args[5] = out;
    g.img.put64(size, 7).unwrap();
    assert_eq!(g.call("CryptDecodeObject", &args), 0);
    assert_eq!(g.last_error(), 234);
    assert_eq!(g.call("CryptDecodeObject", &args), 1);
    assert_eq!(g.img.read64(out).unwrap(), 133485408000000000);
    args[3] -= 1;
    assert_eq!(g.call("CryptDecodeObject", &args), 0);
    g.img.put64(input, 0xc000_0203_u64).unwrap();
    args[1] = 14;
    args[3] = 4;
    g.img.put64(size, 64).unwrap();
    assert_eq!(g.call("CryptDecodeObject", &args), 1);
    assert_eq!(g.img.read64(out + 8).unwrap(), out + 24);
    assert_eq!(count(&g.img, out).unwrap(), 1);
    assert_eq!(count(&g.img, out + 16).unwrap(), 0);
}

#[test]
fn ephemeral_provider_fallback_random_boundaries_and_release() {
    let mut g = Guest::new();
    let p = g.p;
    let dll = "advapi32.dll";
    let op = "CryptAcquireContextW";
    assert_eq!(g.import(dll, op, &[p, 0, 0, 22, 0xf0000000]), 0);
    assert_eq!(g.last_error(), 0x80090017);
    assert_eq!(g.import(dll, op, &[p, 0, 0, 1, 0]), 0);
    assert_eq!(g.import(dll, op, &[p, 0, 0, 1, 0xf0000000]), 1);
    let h = g.img.read64(p).unwrap();
    assert_ne!(h, 0);
    assert_eq!(g.import(dll, "CryptContextAddRef", &[h, 0, 0]), 1);
    assert_eq!(g.import(dll, "CryptReleaseContext", &[h, 0]), 1);
    let start = g.img.writable(p + 256, 34).unwrap();
    g.img.mem[start..start + 34].fill(0xab);
    assert_eq!(g.import(dll, "CryptGenRandom", &[h, 32, p + 257]), 1);
    assert_eq!(g.img.mem[start], 0xab);
    assert_eq!(g.img.mem[start + 33], 0xab);
    assert_ne!(&g.img.mem[start + 1..start + 33], &[0xab; 32]);
    assert_eq!(g.import(dll, "CryptReleaseContext", &[h, 0]), 1);
    assert_eq!(g.import(dll, "CryptGenRandom", &[h, 32, p + 257]), 0);
    assert_eq!(g.import(dll, "CryptReleaseContext", &[h, 0]), 0);
}

#[test]
fn pkcs_record_length_requires_exact_header_and_valid_signature() {
    let mut g = Guest::new();
    let p = g.p;
    let data = p + 1024;
    let der = g.n;
    g.n = der.next_multiple_of(8) + 8;
    let tag = 0x0002_0200_0000_0000 | g.n;
    let pos = g.img.writable(data + der, (g.n - der) as usize).unwrap();
    g.img.mem[pos..pos + (g.n - der) as usize].fill(0);
    for wrong in [0, tag - 1, tag ^ (1 << 48), tag ^ (1 << 40)] {
        g.img.put64(data - 8, wrong).unwrap();
        assert_eq!(g.verify(0, p + 64, p + 72), 0);
        assert_eq!(g.img.read64(p + 72).unwrap(), 0);
    }
    g.img.put64(data - 8, tag).unwrap();
    assert_eq!(g.verify(0, p + 64, p + 72), 1);
    assert_ne!(g.img.read64(p + 72).unwrap(), 0);
    g.img.mem[pos - 1] ^= 1;
    assert_eq!(g.verify(0, p + 64, p + 72), 0);
    assert_eq!(g.last_error(), 0x80090006);
    assert_eq!(g.img.read64(p + 72).unwrap(), 0);
}

#[test]
fn signed_message_and_memory_store_own_their_certificates() {
    let mut g = Guest::new();
    let p = g.p;
    let msg = g.call("CryptMsgOpenToDecode", &[0x10001, 0, 0, 0, 0, 0]);
    assert_ne!(msg, 0);
    assert_eq!(g.call("CryptMsgUpdate", &[msg, p + 1024, g.n, 1]), 1);
    assert_eq!(g.call("CryptMsgGetParam", &[msg, 12, 0, 0, p + 64]), 1);
    let n = count(&g.img, p + 64).unwrap() as u64;
    assert!(n < 4096);
    assert_eq!(
        g.call("CryptMsgGetParam", &[msg, 12, 0, p + 4096, p + 64]),
        1
    );
    assert_eq!(g.call("CryptMsgClose", &[msg]), 1);
    let store = g.call("CertOpenStore", &[2, 0, 0, 0, 0]);
    assert_ne!(store, 0);
    assert_eq!(
        g.call(
            "CertAddEncodedCertificateToStore",
            &[store, 1, p + 4096, n, 1, p + 72]
        ),
        1
    );
    let first = g.img.read64(p + 72).unwrap();
    let second = g.call("CertFindCertificateInStore", &[store, 1, 0, 0, 0, 0]);
    assert_ne!(first, second);
    assert_ne!(second, 0);
    assert_eq!(g.call("CertFreeCertificateContext", &[first]), 1);
    assert_eq!(g.call("CertCloseStore", &[store, 0]), 1);
    assert!(g.system.signer_cert(second).is_some());
    assert_eq!(g.call("CertFreeCertificateContext", &[second]), 1);
}
