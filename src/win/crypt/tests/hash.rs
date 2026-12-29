use super::*;

const VERIFY: u64 = 0xf0000000;
const DLL: &str = "advapi32.dll";

impl Guest {
    fn provider(&mut self, kind: u64) -> u64 {
        let args = [self.p, 0, 0, kind, VERIFY];
        assert_eq!(self.import(DLL, "CryptAcquireContextW", &args), 1);
        self.img.read64(self.p).unwrap()
    }

    fn hash(&mut self, provider: u64, algorithm: u64) -> u64 {
        let args = [provider, algorithm, 0, 0, self.p];
        assert_eq!(self.import(DLL, "CryptCreateHash", &args), 1);
        self.img.read64(self.p).unwrap()
    }

    fn hash_error(&mut self, op: &str, args: &[u64], error: u32) {
        assert_eq!(self.import(DLL, op, args), 0, "{op}");
        assert_eq!(self.last_error(), error, "{op}");
    }
}

#[test]
fn streaming_sha2_vectors_and_parameter_widths() {
    let mut g = Guest::new();
    let provider = g.provider(24);
    let (input, size, out) = (g.p + 128, g.p + 16, g.p + 33);
    g.img.put64(input, 0x636261).unwrap();
    for (algorithm, expected) in [
        (0x8003, "900150983cd24fb0d6963f7d28e17f72"),
        (0x8004, "a9993e364706816aba3e25717850c26c9cd0d89d"),
        (
            0x800c,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ),
        (
            0x800d,
            "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7",
        ),
        (
            0x800e,
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f",
        ),
    ] {
        let hash = g.hash(provider, algorithm);
        let len = expected.len() / 2;
        assert_eq!(g.import(DLL, "CryptHashData", &[hash, input, 1, 0]), 1);
        for (id, word) in [(1, algorithm as u32), (4, len as u32)] {
            let args = [hash, id, out, size, 0];
            g.img.put64(size, 0x12345678_00000003).unwrap();
            g.hash_error("CryptGetHashParam", &args, 234);
            assert_eq!(g.img.read64(size).unwrap(), 0x12345678_00000004);
            assert_eq!(g.import(DLL, "CryptGetHashParam", &args), 1);
            assert_eq!(count(&g.img, out).unwrap(), word);
        }
        assert_eq!(
            g.import(DLL, "CryptGetHashParam", &[hash, 2, 0, size, 0]),
            1
        );
        assert_eq!(count(&g.img, size).unwrap(), len as u32);
        assert_eq!(g.import(DLL, "CryptHashData", &[hash, 0, 0, 0]), 1);
        assert_eq!(g.import(DLL, "CryptHashData", &[hash, input + 1, 2, 1]), 1);
        let p = g.img.writable(out - 1, len + 2).unwrap();
        g.img.mem[p..p + len + 2].fill(0x55);
        g.img.put64(size, (len - 1) as u64).unwrap();
        let args = [hash, 2, out, size, 0];
        g.hash_error("CryptGetHashParam", &args, 234);
        assert!(g.img.mem[p..p + len + 2].iter().all(|&b| b == 0x55));
        g.hash_error("CryptHashData", &[hash, input, 1, 0], 0x8009000c);
        for _ in 0..2 {
            assert_eq!(g.import(DLL, "CryptGetHashParam", &args), 1);
            let bytes = &g.img.mem[p + 1..p + 1 + len];
            assert_eq!(hex(bytes), expected);
            assert_eq!((g.img.mem[p], g.img.mem[p + len + 1]), (0x55, 0x55));
            g.img.mem[p + 1] = 0;
        }
        assert_eq!(g.import(DLL, "CryptDestroyHash", &[hash]), 1);
        g.hash_error("CryptDestroyHash", &[hash], 87);
        g.hash_error("CryptGetHashParam", &args, 87);
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn hashes_are_independent_and_expire_on_last_provider_release() {
    let mut g = Guest::new();
    let first = g.provider(24);
    let second = g.provider(24);
    let a = g.hash(first, 0x800c);
    let b = g.hash(second, 0x800c);
    let c = g.hash(second, 0x800c);
    let p = g.p;
    assert_eq!(g.import(DLL, "CryptContextAddRef", &[first, 0, 0]), 1);
    assert_eq!(g.import(DLL, "CryptReleaseContext", &[first, 0]), 1);
    assert_eq!(g.import(DLL, "CryptHashData", &[a, p, 1, 0]), 1);
    assert_eq!(g.import(DLL, "CryptReleaseContext", &[first, 0]), 1);
    g.hash_error("CryptHashData", &[a, p, 1, 0], 87);
    g.hash_error("CryptDestroyHash", &[a], 87);
    g.hash_error("CryptCreateHash", &[first, 0x800c, 0, 0, p], 87);
    let input = g.img.writable(p + 128, 1000).unwrap();
    g.img.mem[input..input + 1000].fill(b'a');
    for _ in 0..1000 {
        assert_eq!(g.import(DLL, "CryptHashData", &[b, p + 128, 1000, 0]), 1);
    }
    for (hash, expected) in [
        (
            b,
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0",
        ),
        (
            c,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ),
    ] {
        g.img.put64(p, 64).unwrap();
        assert_eq!(
            g.import(DLL, "CryptGetHashParam", &[hash, 2, p + 8, p, 0]),
            1
        );
        assert_eq!(count(&g.img, p).unwrap(), 32);
        let i = g.img.offset(p + 8, 32).unwrap();
        assert_eq!(hex(&g.img.mem[i..i + 32]), expected);
        g.hash_error("CryptHashData", &[hash, 0, 0, 0], 0x8009000c);
        assert_eq!(g.import(DLL, "CryptDestroyHash", &[hash]), 1);
    }
    assert_eq!(g.import(DLL, "CryptReleaseContext", &[second, 0]), 1);
}

#[test]
fn provider_type_errors_and_unsupported_inputs_do_not_create_hashes() {
    let mut g = Guest::new();
    let p = g.p;
    let acquire = "CryptAcquireContextA";
    let create = "CryptCreateHash";
    let name = b"Microsoft Enhanced RSA and AES Cryptographic Provider (Prototype)\0";
    let start = g.img.writable(p + 128, name.len()).unwrap();
    g.img.mem[start..start + name.len()].copy_from_slice(name);
    g.hash_error(acquire, &[p, 0, p + 128, 1, VERIFY], 0x8009001b);
    g.hash_error(acquire, &[p, 0, p + 129, 24, VERIFY], 0x80090019);
    g.hash_error(acquire, &[p, p + 128, 0, 24, VERIFY], 0x80090009);
    g.hash_error(acquire, &[p, 0, 0, 0, VERIFY], 0x80090014);
    assert_eq!(g.import(DLL, acquire, &[p, 0, p + 128, 24, VERIFY]), 1);
    let provider = g.img.read64(p).unwrap();
    g.hash_error(create, &[provider, 0x800c, 1, 0, p], 87);
    g.hash_error(create, &[provider, 0x800c, 0, 0, 0], 87);
    g.hash_error(create, &[provider, 0x800c, 0, 0, u64::MAX], 87);
    g.hash_error(create, &[provider, 0x800c, 0, 1, p], 0x80090009);
    assert_eq!(g.img.read64(p).unwrap(), provider);
    for kind in [1, 12, 21] {
        let other = g.provider(kind);
        g.hash_error(create, &[other, 0x800c, 0, 0, p], 0x80090008);
        assert_eq!(g.img.read64(p).unwrap(), 0);
        assert_eq!(g.import(DLL, "CryptReleaseContext", &[other, 0]), 1);
    }
    for alg in [0x8005, 0x8009] {
        g.hash_error(create, &[provider, alg, 0, 0, p], 0x80090003);
        assert_eq!(g.img.read64(p).unwrap(), 0);
    }
    for alg in [0x8001, 0x8002, 0xffff] {
        g.img.put64(p, u64::MAX).unwrap();
        g.hash_error(create, &[provider, alg, 0, 0, p], 0x80090008);
        assert_eq!(g.img.read64(p).unwrap(), 0);
    }
    let h = g.hash(provider, 0x800c);
    g.hash_error(create, &[h, 0x800c, 0, 0, p], 87);
    g.hash_error("CryptDestroyHash", &[provider], 87);
    g.hash_error("CryptHashData", &[h, 0, 1, 0], 87);
    g.hash_error("CryptHashData", &[h, u64::MAX, 2, 0], 87);
    g.hash_error("CryptHashData", &[h, p, 1, 2], 0x80090009);
    g.hash_error("CryptGetHashParam", &[h, 2, p, 0, 0], 87);
    g.hash_error("CryptGetHashParam", &[h, 2, p, u64::MAX, 0], 87);
    g.img.put64(p, 4).unwrap();
    g.hash_error("CryptGetHashParam", &[h, 1, u64::MAX, p, 0], 87);
    g.hash_error("CryptGetHashParam", &[h, 3, 0, p, 0], 0x8009000a);
    g.hash_error("CryptGetHashParam", &[h, 2, p + 8, p, 1], 0x80090009);
    assert_eq!(g.import(DLL, "CryptHashData", &[h, p, 1, 0]), 1);
}
