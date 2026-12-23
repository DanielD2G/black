mod aes_key;
use super::*;
use sha2::{Sha256, Sha384, Sha512, digest::DynDigest};

const VERIFY_CONTEXT: u32 = 0xf0000000;
const SILENT: u32 = 0x40;
const USER_DATA: u32 = 1;
const RSA_AES: u32 = 24;
const INVALID: u32 = 87;
const NO_PROVIDER: u32 = 0x80090017;
const BAD_FLAGS: u32 = 0x80090009;
const BAD_UID: u32 = 0x80090001;
const BAD_KEY: u32 = 0x80090003;
const BAD_ALGORITHM: u32 = 0x80090008;
const BAD_TYPE: u32 = 0x8009000a;
const BAD_HASH_STATE: u32 = 0x8009000c;
const HP_ALGID: u32 = 1;
const HP_HASHVAL: u32 = 2;
const HP_HASHSIZE: u32 = 4;

#[derive(Default)]
pub(super) struct Providers {
    next: u32,
    handles: BTreeMap<u64, Provider>,
    hashes: BTreeMap<u64, Hash>,
    keys: BTreeMap<u64, aes_key::Key>,
}

struct Provider {
    kind: u32,
    refs: u32,
}

struct Hash {
    provider: u64,
    algorithm: u32,
    state: HashState,
}

enum HashState {
    Active(Box<dyn DynDigest + Send>),
    Finished(Box<[u8]>),
}

fn provider_type(name: &str) -> Option<u32> {
    match name {
        "Microsoft Base Cryptographic Provider v1.0"
        | "Microsoft Enhanced Cryptographic Provider v1.0"
        | "Microsoft Strong Cryptographic Provider" => Some(1),
        "Microsoft RSA SChannel Cryptographic Provider" => Some(12),
        "Microsoft Enhanced RSA and AES Cryptographic Provider"
        | "Microsoft Enhanced RSA and AES Cryptographic Provider (Prototype)" => Some(RSA_AES),
        _ => None,
    }
}

fn fifth(cpu: &Cpu) -> Result<u64> {
    cpu.gpr[4]
        .checked_add(40)
        .ok_or_else(|| "provider arguments".into())
}

impl Providers {
    fn acquire(&mut self, img: &mut Image, cpu: &Cpu, wide: bool) -> Result<u64> {
        let [out, container, name] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let kind = cpu.gpr[9] as u32;
        let flags = count(img, fifth(cpu)?)?;
        if !(1..=999).contains(&kind) {
            return fail(img, 0x80090014);
        }
        if out == 0 || img.writable(out, 8).is_err() {
            return fail(img, INVALID);
        }
        let width = if wide { 2 } else { 1 };
        let name = if name == 0 {
            String::new()
        } else {
            let Ok(text) = string(img, name, wide) else {
                return fail(img, INVALID);
            };
            if img
                .offset(name, (text.encode_utf16().count() + 1) * width)
                .is_err()
            {
                return fail(img, INVALID);
            }
            text
        };
        if name.is_empty() {
            if !matches!(kind, 1 | 12 | 21 | RSA_AES) {
                return fail(img, NO_PROVIDER);
            }
        } else {
            match provider_type(&name) {
                None => return fail(img, 0x80090019),
                Some(id) if id != kind => return fail(img, 0x8009001b),
                _ => {}
            }
        }
        if flags & !SILENT != VERIFY_CONTEXT {
            return fail(img, BAD_FLAGS);
        }
        if container != 0 {
            let Ok(p) = img.offset(container, width) else {
                return fail(img, INVALID);
            };
            if img.mem[p..p + width].iter().any(|&x| x != 0) {
                return fail(img, BAD_FLAGS);
            }
        }
        if self.handles.len() >= 4096 || self.next == u32::MAX {
            return fail(img, 8);
        }
        let handle = 0x4353_5000_0000_0000 | u64::from(self.next + 1);
        img.put64(out, handle)?;
        self.next += 1;
        self.handles.insert(handle, Provider { kind, refs: 1 });
        Ok(1)
    }

    fn create_hash(&mut self, img: &mut Image, cpu: &Cpu) -> Result<u64> {
        let provider = cpu.gpr[1];
        let algorithm = cpu.gpr[2] as u32;
        let Some(context) = self.handles.get(&provider) else {
            return fail(img, INVALID);
        };
        let out = img.read64(fifth(cpu)?)?;
        if cpu.gpr[8] != 0 || out == 0 || img.writable(out, 8).is_err() {
            return fail(img, INVALID);
        }
        if cpu.gpr[9] as u32 != 0 {
            return fail(img, BAD_FLAGS);
        }
        if self.hashes.len() >= 4096 || self.next == u32::MAX {
            return fail(img, 8);
        }
        let digest: Box<dyn DynDigest + Send> = match (context.kind, algorithm) {
            (1 | 12 | RSA_AES, 0x8003) => Box::<md5::Md5>::default(),
            (1 | 12 | RSA_AES, 0x8004) => Box::<sha1::Sha1>::default(),
            (RSA_AES, 0x800c) => Box::<Sha256>::default(),
            (RSA_AES, 0x800d) => Box::<Sha384>::default(),
            (RSA_AES, 0x800e) => Box::<Sha512>::default(),
            _ => {
                img.put64(out, 0)?;
                let error = match (context.kind, algorithm) {
                    (1 | 12 | RSA_AES, 0x8005 | 0x8009) => BAD_KEY,
                    _ => BAD_ALGORITHM,
                };
                return fail(img, error);
            }
        };
        let handle = 0x4841_5300_0000_0000 | u64::from(self.next + 1);
        img.put64(out, handle)?;
        self.next += 1;
        self.hashes.insert(
            handle,
            Hash {
                provider,
                algorithm,
                state: HashState::Active(digest),
            },
        );
        Ok(1)
    }
}

impl Hash {
    fn update(&mut self, img: &mut Image, data: u64, len: usize, flags: u32) -> Result<u64> {
        if flags & !USER_DATA != 0 {
            return fail(img, BAD_FLAGS);
        }
        let HashState::Active(digest) = &mut self.state else {
            return fail(img, BAD_HASH_STATE);
        };
        if len != 0 {
            let Ok(start) = img.offset(data, len) else {
                return fail(img, INVALID);
            };
            digest.update(&img.mem[start..start + len]);
        }
        Ok(1)
    }

    fn parameter(&mut self, img: &mut Image, cpu: &Cpu) -> Result<u64> {
        let (param, out, size) = (cpu.gpr[2] as u32, cpu.gpr[8], cpu.gpr[9]);
        if size == 0 || img.writable(size, 4).is_err() {
            return fail(img, INVALID);
        }
        if count(img, fifth(cpu)?)? != 0 {
            return fail(img, BAD_FLAGS);
        }
        // RSAENH finalizes before checking capacity, but only for a non-null buffer.
        if param == HP_HASHVAL
            && out != 0
            && let HashState::Active(digest) = &mut self.state
        {
            self.state = HashState::Finished(digest.finalize_reset());
        }
        let data: &[u8] = match param {
            HP_ALGID => &self.algorithm.to_le_bytes(),
            HP_HASHSIZE => {
                let len = match &self.state {
                    HashState::Active(digest) => digest.output_size(),
                    HashState::Finished(value) => value.len(),
                };
                &(len as u32).to_le_bytes()
            }
            HP_HASHVAL => match &self.state {
                HashState::Finished(value) => value,
                HashState::Active(digest) => {
                    capacity(img, 0, size, digest.output_size())?;
                    return Ok(1);
                }
            },
            _ => return fail(img, BAD_TYPE),
        };
        match capacity(img, out, size, data.len()) {
            Err(_) => return fail(img, INVALID),
            Ok(false) => return fail(img, 234),
            Ok(true) if out != 0 => {
                let p = img.writable(out, data.len())?;
                img.mem[p..p + data.len()].copy_from_slice(data);
            }
            Ok(true) => {}
        }
        Ok(1)
    }
}

impl System {
    pub(in crate::win) fn provider(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let providers = &mut self.certificates.providers;
        match op {
            "CryptAcquireContextW" | "CryptAcquireContextA" => {
                return providers.acquire(img, cpu, op.ends_with('W'));
            }
            "CryptImportKey" => return providers.import(img, cpu),
            "CryptDestroyKey" => {
                return if providers.keys.remove(&a).is_some() {
                    Ok(1)
                } else {
                    fail(img, INVALID)
                };
            }
            "CryptEncrypt" | "CryptDecrypt" => {
                let Some(key) = providers.keys.get_mut(&a) else {
                    return fail(img, BAD_KEY);
                };
                return key.cipher(img, cpu, op == "CryptEncrypt");
            }
            "CryptCreateHash" => return providers.create_hash(img, cpu),
            "CryptDestroyHash" => {
                return if providers.hashes.remove(&a).is_some() {
                    Ok(1)
                } else {
                    fail(img, INVALID)
                };
            }
            "CryptHashData" | "CryptGetHashParam" => {
                let Some(hash) = providers.hashes.get_mut(&a) else {
                    return fail(img, INVALID);
                };
                return if op == "CryptHashData" {
                    hash.update(img, b, c as u32 as usize, d as u32)
                } else {
                    hash.parameter(img, cpu)
                };
            }
            _ => {}
        }
        let Some(context) = providers.handles.get_mut(&a) else {
            return fail(img, BAD_UID);
        };
        match op {
            "CryptGenRandom" => {
                let n = b as u32;
                if c == 0 && n != 0 {
                    return fail(img, INVALID);
                }
                self.random_bytes(img, c, n)?;
            }
            "CryptContextAddRef" => {
                if b != 0 || c as u32 != 0 || context.refs == u32::MAX {
                    return fail(img, INVALID);
                }
                context.refs += 1;
            }
            "CryptReleaseContext" => {
                context.refs -= 1;
                if context.refs == 0 {
                    providers.handles.remove(&a);
                    providers.hashes.retain(|_, hash| hash.provider != a);
                    providers.keys.retain(|_, key| key.provider != a);
                }
                if b as u32 != 0 {
                    return fail(img, BAD_FLAGS);
                }
            }
            _ => return Err("unsupported cryptographic provider operation".into()),
        }
        Ok(1)
    }
}
