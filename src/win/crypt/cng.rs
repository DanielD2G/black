// CNG objects belong to this guest process. ncrypt forwards BCrypt calls to
// bcrypt, including the handles returned from either module.
use super::*;
use rsa::{BigUint, RsaPrivateKey, RsaPublicKey, traits::PublicKeyParts};
use sha2::digest::DynDigest;

const INVALID: u64 = 0xc000000d;
const HANDLE: u64 = 0xc0000008;
const UNSUPPORTED: u64 = 0xc0000002;
const SMALL: u64 = 0xc0000023;
const NTE_INVALID_HANDLE: u64 = 0x80090026;
const NTE_INVALID_PARAMETER: u64 = 0x80090027;
const NTE_NOT_SUPPORTED: u64 = 0x80090029;
const NTE_BAD_FLAGS: u64 = 0x80090009;
const NTE_BAD_DATA: u64 = 0x80090005;
const REUSABLE: u32 = 0x20;
const HMAC: u32 = 8;

#[derive(Default)]
pub(super) struct Cng {
    serial: u32,
    objects: BTreeMap<u64, Object>,
}
enum Object {
    Algorithm(Algorithm),
    Hash(Hash),
    Provider,
    Public,
    Private(Box<RsaPrivateKey>),
}

#[derive(Clone, Copy)]
struct Algorithm {
    name: &'static str,
    len: usize,
    flags: u32,
}

// ObjectLength is the caller workspace size from Wine's bcrypt algorithm table.
// Actual state lives outside guest memory.
const ALGS: [(&str, usize); 6] = [
    ("MD5", 16),
    ("SHA1", 20),
    ("SHA256", 32),
    ("SHA384", 48),
    ("SHA512", 64),
    ("RNG", 0),
];
impl Algorithm {
    fn new((name, len): (&'static str, usize), flags: u32) -> Self {
        Self { name, len, flags }
    }
    fn block(self) -> usize {
        if self.len > 32 { 128 } else { 64 }
    }
    fn digest(self) -> Box<dyn DynDigest + Send> {
        match self.name {
            "MD5" => Box::<md5::Md5>::default(),
            "SHA1" => Box::<sha1::Sha1>::default(),
            "SHA256" => Box::<sha2::Sha256>::default(),
            "SHA384" => Box::<sha2::Sha384>::default(),
            "SHA512" => Box::<sha2::Sha512>::default(),
            _ => unreachable!(),
        }
    }
}

struct Hash {
    alg: Algorithm,
    digest: Box<dyn DynDigest + Send>,
    ipad: Vec<u8>,
    finished: bool,
}
impl Hash {
    fn new(alg: Algorithm, key: &[u8]) -> Self {
        let mut digest = alg.digest();
        let mut ipad = Vec::new();
        if alg.flags & HMAC != 0 {
            if key.len() > alg.block() {
                digest.update(key);
                ipad.extend_from_slice(&digest.finalize_reset());
            } else {
                ipad.extend_from_slice(key);
            }
            ipad.resize(alg.block(), 0);
            for x in &mut ipad {
                *x ^= 0x36;
            }
            digest.update(&ipad);
        }
        Self {
            alg,
            digest,
            ipad,
            finished: false,
        }
    }
    fn finish(&mut self, out: &mut [u8]) {
        let mut result = self.digest.finalize_reset();
        if !self.ipad.is_empty() {
            let opad: Vec<_> = self.ipad.iter().map(|b| b ^ 0x36 ^ 0x5c).collect();
            self.digest.update(&opad);
            self.digest.update(&result);
            result = self.digest.finalize_reset();
            self.digest.update(&self.ipad);
        }
        out.copy_from_slice(&result);
        self.finished = self.alg.flags & REUSABLE == 0;
    }
}

fn bytes(img: &Image, ptr: u64, len: u64) -> Option<&[u8]> {
    let n = len as u32 as usize;
    if n == 0 {
        return Some(&[]);
    }
    let i = img.offset(ptr, n).ok()?;
    Some(&img.mem[i..i + n])
}

impl Cng {
    fn put(&mut self, img: &mut Image, ptr: u64, obj: Object, storage: bool) -> u64 {
        if self.serial == u32::MAX || self.objects.len() >= 4096 {
            return if storage { 0x8009000e } else { 0xc0000017 };
        }
        let handle = 0x434e_4700_0000_0000 | u64::from(self.serial + 1);
        if ptr == 0 || img.put64(ptr, handle).is_err() {
            return if storage {
                NTE_INVALID_PARAMETER
            } else {
                INVALID
            };
        }
        self.serial += 1;
        self.objects.insert(handle, obj);
        0
    }
    fn algorithm(&self, h: u64) -> Option<Algorithm> {
        match h {
            0x21 | 0x31 | 0x41 | 0x51 | 0x61 => {
                Some(Algorithm::new(ALGS[(h as usize >> 4) - 2], 0))
            }
            0x91 | 0xa1 | 0xb1 | 0xc1 | 0xd1 => {
                Some(Algorithm::new(ALGS[(h as usize >> 4) - 9], HMAC))
            }
            0x81 => Some(Algorithm::new(ALGS[5], 0)),
            _ => match self.objects.get(&h)? {
                Object::Algorithm(alg) => Some(*alg),
                _ => None,
            },
        }
    }
    fn property(&self, img: &mut Image, cpu: &Cpu) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let alg = match self.objects.get(&a) {
            Some(Object::Hash(hash)) => hash.alg,
            _ => match self.algorithm(a) {
                Some(x) => x,
                None => return Ok(HANDLE),
            },
        };
        let Ok(name) = string(img, b, true) else {
            return Ok(INVALID);
        };
        let val = match name.as_str() {
            "AlgorithmName" => alg
                .name
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
            "HashDigestLength" if alg.len > 0 => (alg.len as u32).to_le_bytes().to_vec(),
            "ObjectLength" if alg.len > 0 => (match alg.len {
                16 => 274u32,
                20 => 278,
                32 => 286,
                _ => 382,
            })
            .to_le_bytes()
            .to_vec(),
            "HashBlockLength" if alg.len > 0 => (alg.block() as u32).to_le_bytes().to_vec(),
            _ => return Ok(0xc00000bb),
        };
        let size = img.read64(cpu.gpr[4] + 40)?;
        let Ok(p) = img.writable(size, 4) else {
            return Ok(INVALID);
        };
        img.mem[p..p + 4].copy_from_slice(&(val.len() as u32).to_le_bytes());
        if c != 0 {
            if (d as u32 as usize) < val.len() {
                return Ok(SMALL);
            }
            let Ok(i) = img.writable(c, val.len()) else {
                return Ok(INVALID);
            };
            img.mem[i..i + val.len()].copy_from_slice(&val);
        }
        Ok(0)
    }
}

impl System {
    pub(in crate::win) fn cng(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4];
        let state = &mut self.certificates.cng;
        Ok(match op {
            "ProcessPrng" => {
                u64::from(b <= u32::MAX as u64 && self.random_bytes(img, a, b as u32).is_ok())
            }
            "BCryptGenRandom" => {
                if !(a == 0 && d & 2 != 0
                    || state.algorithm(a).is_some_and(|alg| alg.name == "RNG"))
                {
                    return Ok(HANDLE);
                }
                if b == 0 || self.random_bytes(img, b, c as u32).is_err() {
                    INVALID
                } else {
                    0
                }
            }
            "BCryptOpenAlgorithmProvider" => {
                if a == 0 || b == 0 {
                    return Ok(INVALID);
                }
                let Ok(name) = string(img, b, true) else {
                    return Ok(INVALID);
                };
                let Some(&entry) = ALGS.iter().find(|x| x.0 == name) else {
                    return Ok(UNSUPPORTED);
                };
                if d as u32 & !(HMAC | REUSABLE) != 0
                    || c != 0
                        && string(img, c, true).as_deref() != Ok("Microsoft Primitive Provider")
                {
                    return Ok(UNSUPPORTED);
                }
                state.put(
                    img,
                    a,
                    Object::Algorithm(Algorithm::new(entry, d as u32)),
                    false,
                )
            }
            "BCryptCloseAlgorithmProvider" | "BCryptDestroyHash" => {
                let hash = op == "BCryptDestroyHash";
                if matches!(
                    (hash, state.objects.get(&a)),
                    (true, Some(Object::Hash(_))) | (false, Some(Object::Algorithm(_)))
                ) {
                    state.objects.remove(&a);
                    0
                } else if hash {
                    INVALID
                } else {
                    HANDLE
                }
            }
            "BCryptGetProperty" => return state.property(img, cpu),
            "BCryptCreateHash" | "BCryptHash" => {
                let Some(mut alg) = state.algorithm(a) else {
                    return Ok(HANDLE);
                };
                if alg.len == 0 {
                    return Ok(0xc00000bb);
                }
                let (key, len) = if op == "BCryptHash" {
                    (b, c)
                } else {
                    (img.read64(sp + 40)?, img.read64(sp + 48)?)
                };
                let Some(secret) = bytes(img, key, len) else {
                    return Ok(INVALID);
                };
                if op == "BCryptHash" {
                    let mut hash = Hash::new(alg, secret);
                    let Some(data) = bytes(img, d, img.read64(sp + 40)?) else {
                        return Ok(INVALID);
                    };
                    hash.digest.update(data);
                    let out = img.read64(sp + 48)?;
                    if img.read64(sp + 56)? as u32 as usize != alg.len {
                        return Ok(INVALID);
                    }
                    let Ok(p) = img.writable(out, alg.len) else {
                        return Ok(INVALID);
                    };
                    hash.finish(&mut img.mem[p..p + alg.len]);
                    0
                } else {
                    let flags = img.read64(sp + 56)? as u32;
                    if flags & !REUSABLE != 0 {
                        return Ok(UNSUPPORTED);
                    }
                    alg.flags |= flags;
                    state.put(img, b, Object::Hash(Hash::new(alg, secret)), false)
                }
            }
            "BCryptHashData" | "BCryptFinishHash" => {
                let Some(Object::Hash(hash)) = state.objects.get_mut(&a) else {
                    return Ok(HANDLE);
                };
                if hash.finished {
                    return Ok(INVALID);
                }
                if op == "BCryptHashData" {
                    let Some(data) = bytes(img, b, c) else {
                        return Ok(INVALID);
                    };
                    hash.digest.update(data);
                } else {
                    let size = hash.alg.len;
                    if b == 0 || c as u32 as usize != size {
                        return Ok(INVALID);
                    }
                    let Ok(p) = img.writable(b, size) else {
                        return Ok(INVALID);
                    };
                    hash.finish(&mut img.mem[p..p + size]);
                }
                0
            }
            "NCryptOpenStorageProvider" => {
                if c as u32 != 0 {
                    return Ok(NTE_BAD_FLAGS);
                }
                if b != 0
                    && string(img, b, true).as_deref()
                        != Ok("Microsoft Software Key Storage Provider")
                {
                    return Ok(0x80090013);
                }
                state.put(img, a, Object::Provider, true)
            }
            "NCryptFreeObject" | "NCryptDeleteKey" => {
                match state.objects.get(&a) {
                    Some(Object::Public | Object::Private(_)) => (),
                    Some(Object::Provider) if op == "NCryptFreeObject" => (),
                    _ => return Ok(NTE_INVALID_HANDLE),
                }
                state.objects.remove(&a);
                0
            }
            "NCryptImportKey" => {
                if !matches!(state.objects.get(&a), Some(Object::Provider)) {
                    return Ok(NTE_INVALID_HANDLE);
                }
                if b != 0 || d != 0 {
                    return Ok(NTE_NOT_SUPPORTED);
                }
                if img.read64(sp + 64)? as u32 & !0x40 != 0 {
                    return Ok(NTE_BAD_FLAGS);
                }
                let out = img.read64(sp + 40)?;
                let Ok(name) = string(img, c, true) else {
                    return Ok(NTE_INVALID_PARAMETER);
                };
                let Some(data) = bytes(img, img.read64(sp + 48)?, img.read64(sp + 56)?) else {
                    return Ok(NTE_INVALID_PARAMETER);
                };
                let Some(key) = rsa_blob(&name, data) else {
                    return Ok(NTE_INVALID_PARAMETER);
                };
                state.put(img, out, key, true)
            }
            "NCryptDecrypt" => {
                let key = match state.objects.get(&a) {
                    Some(Object::Private(k)) => k,
                    Some(Object::Public) => return Ok(0x8009000b),
                    _ => return Ok(NTE_INVALID_HANDLE),
                };
                let out = img.read64(sp + 40)?;
                let cap = img.read64(sp + 48)? as u32 as usize;
                let size = img.read64(sp + 56)?;
                let flags = img.read64(sp + 64)? as u32 & !0x40;
                let Ok(n) = img.writable(size, 4) else {
                    return Ok(NTE_INVALID_PARAMETER);
                };
                let Some(input) = bytes(img, b, c) else {
                    return Ok(NTE_INVALID_PARAMETER);
                };
                if input.len() != key.size() {
                    return Ok(NTE_BAD_DATA);
                }
                let decoded = match flags {
                    2 => key.decrypt(rsa::Pkcs1v15Encrypt, input),
                    4 => {
                        if d == 0 || img.offset(d, 20).is_err() {
                            return Ok(NTE_INVALID_PARAMETER);
                        }
                        if count(img, d + 16)? != 0 {
                            return Ok(NTE_NOT_SUPPORTED);
                        }
                        let pad = match string(img, img.read64(d)?, true).as_deref() {
                            Ok("SHA1") => rsa::Oaep::new::<sha1::Sha1>(),
                            Ok("SHA256") => rsa::Oaep::new::<sha2::Sha256>(),
                            Ok("SHA384") => rsa::Oaep::new::<sha2::Sha384>(),
                            Ok("SHA512") => rsa::Oaep::new::<sha2::Sha512>(),
                            _ => return Ok(NTE_NOT_SUPPORTED),
                        };
                        key.decrypt(pad, input)
                    }
                    1 => return Ok(NTE_NOT_SUPPORTED),
                    _ => return Ok(NTE_BAD_FLAGS),
                };
                let Ok(data) = decoded else {
                    return Ok(NTE_BAD_DATA);
                };
                img.mem[n..n + 4].copy_from_slice(&(data.len() as u32).to_le_bytes());
                if out != 0 {
                    if cap < data.len() {
                        return Ok(0x80090028);
                    }
                    if !data.is_empty() {
                        let Ok(p) = img.writable(out, data.len()) else {
                            return Ok(NTE_INVALID_PARAMETER);
                        };
                        img.mem[p..p + data.len()].copy_from_slice(&data);
                    }
                }
                0
            }
            _ => return Err(format!("unsupported CNG operation {op}")),
        })
    }
}

// BCRYPT_RSAKEY_BLOB has a little-endian header and big-endian components.
fn rsa_blob(name: &str, data: &[u8]) -> Option<Object> {
    let mut words = data
        .get(..24)?
        .as_chunks::<4>()
        .0
        .iter()
        .map(|v| u32::from_le_bytes(*v) as usize);
    let [magic, bits, e, n, p, q] = std::array::from_fn(|_| words.next().unwrap());
    if !(512..=4096).contains(&bits) || bits != n * 8 || e == 0 || e > 8 {
        return None;
    }
    let mut data = &data[24..];
    let mut take = |len| {
        let (v, rest) = data.split_at_checked(len)?;
        data = rest;
        Some(BigUint::from_bytes_be(v))
    };
    let exponent = take(e)?;
    let modulus = take(n)?;
    if modulus.bits() != bits {
        return None;
    }
    RsaPublicKey::new(modulus.clone(), exponent.clone()).ok()?;
    match (name, magic) {
        ("RSAPUBLICBLOB" | "PUBLICBLOB", 0x31415352) if p == 0 && q == 0 => Some(Object::Public),
        ("RSAPRIVATEBLOB" | "PRIVATEBLOB", 0x32415352) | ("RSAFULLPRIVATEBLOB", 0x33415352)
            if p > 0 && q > 0 && p + q == n =>
        {
            let (prime1, prime2) = (take(p)?, take(q)?);
            if prime1 <= BigUint::from(2u32)
                || prime2 <= BigUint::from(2u32)
                || &prime1 * &prime2 != modulus
            {
                return None;
            }
            if magic == 0x33415352 && data.len() < 2 * p + q + n {
                return None;
            }
            let key = RsaPrivateKey::from_p_q(prime1, prime2, exponent).ok()?;
            Some(Object::Private(Box::new(key)))
        }
        _ => None,
    }
}
