// CryptoAPI PLAINTEXTKEYBLOB, CBC with the provider's default zero IV.
// Never touch the caller's buffer or advance the chain on a size query.
use super::*;
use aes::{
    Aes128, Aes192, Aes256,
    cipher::{BlockDecrypt, BlockEncrypt, KeyInit},
};

pub(super) struct Key {
    pub(super) provider: u64,
    secret: Vec<u8>,
    chain: [u8; 16],
}

impl Providers {
    pub(super) fn import(&mut self, img: &mut Image, cpu: &Cpu) -> Result<u64> {
        let [provider, blob, size, wrap] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let Some(ctx) = self.handles.get(&provider) else {
            return fail(img, BAD_UID);
        };
        let out = img.read64(cpu.gpr[4] + 48)?;
        if wrap != 0 || img.writable(out, 8).is_err() {
            return fail(img, INVALID);
        }
        if count(img, fifth(cpu)?)? & !1 != 0 {
            return fail(img, BAD_FLAGS);
        }
        let n = size as u32 as usize;
        let Ok(i) = img.offset(blob, n) else {
            return fail(img, INVALID);
        };
        if n < 12 || img.mem[i..i + 4] != [8, 2, 0, 0] {
            return fail(img, BAD_TYPE);
        }
        if ctx.kind != RSA_AES {
            return fail(img, BAD_ALGORITHM);
        }
        let bytes = match count(img, blob + 4)? {
            0x660e => 16,
            0x660f => 24,
            0x6610 => 32,
            _ => return fail(img, BAD_ALGORITHM),
        };
        if count(img, blob + 8)? as usize != bytes || n != 12 + bytes {
            return fail(img, 0x80090004);
        }
        if self.keys.len() >= 4096 || self.next == u32::MAX {
            return fail(img, 8);
        }
        let secret = img.mem[i + 12..i + n].to_vec();
        self.next += 1;
        let id = 0x4b45_5900_0000_0000 | u64::from(self.next);
        self.keys.insert(
            id,
            Key {
                provider,
                secret,
                chain: [0; 16],
            },
        );
        img.put64(out, id)?;
        Ok(1)
    }
}

fn cbc<
    C: BlockDecrypt
        + BlockEncrypt
        + KeyInit
        + aes::cipher::BlockSizeUser<BlockSize = aes::cipher::consts::U16>,
>(
    key: &[u8],
    chain: &mut [u8; 16],
    data: &mut [u8],
    encrypt: bool,
) {
    let cipher = C::new_from_slice(key).unwrap();
    for block in data.as_chunks_mut::<16>().0 {
        if encrypt {
            for (b, iv) in block.iter_mut().zip(*chain) {
                *b ^= iv;
            }
            cipher.encrypt_block((&mut block[..]).into());
            chain.copy_from_slice(block);
        } else {
            let next = *block;
            cipher.decrypt_block((&mut block[..]).into());
            for (b, iv) in block.iter_mut().zip(*chain) {
                *b ^= iv;
            }
            *chain = next;
        }
    }
}

impl Key {
    pub(super) fn cipher(&mut self, img: &mut Image, cpu: &Cpu, encrypt: bool) -> Result<u64> {
        let last = cpu.gpr[8] as u32 != 0;
        if cpu.gpr[2] != 0 {
            return fail(img, 0x80090002);
        }
        if cpu.gpr[9] as u32 != 0 {
            return fail(img, BAD_FLAGS);
        }
        let ptr = img.read64(cpu.gpr[4] + 40)?;
        let size = img.read64(cpu.gpr[4] + 48)?;
        let Ok(pos) = img.writable(size, 4) else {
            return fail(img, INVALID);
        };
        let len = count(img, size)? as usize;
        if (!encrypt || !last) && !len.is_multiple_of(16) || !encrypt && len == 0 {
            return fail(img, 0x80090004);
        }
        let need = if last && encrypt {
            (len / 16 + 1) * 16
        } else {
            len
        };
        if need > u32::MAX as usize {
            return fail(img, 0x80090004);
        }
        if encrypt && (ptr == 0 || (count(img, cpu.gpr[4] + 56)? as usize) < need) {
            img.mem[pos..pos + 4].copy_from_slice(&(need as u32).to_le_bytes());
            return if ptr == 0 { Ok(1) } else { fail(img, 234) };
        }
        let Ok(i) = img.writable(ptr, need) else {
            return fail(img, INVALID);
        };
        let data = &mut img.mem[i..i + need];
        data[len..].fill((need - len) as u8);
        let mut chain = self.chain;
        match self.secret.len() {
            16 => cbc::<Aes128>(&self.secret, &mut chain, data, encrypt),
            24 => cbc::<Aes192>(&self.secret, &mut chain, data, encrypt),
            32 => cbc::<Aes256>(&self.secret, &mut chain, data, encrypt),
            _ => unreachable!(),
        }
        self.chain = if last { [0; 16] } else { chain };
        let n = if !encrypt && last {
            let pad = data[len - 1] as usize;
            if !(1..=16).contains(&pad) || data[len - pad..].iter().any(|&v| v as usize != pad) {
                return fail(img, 0x80090005);
            }
            len - pad
        } else {
            need
        };
        img.mem[pos..pos + 4].copy_from_slice(&(n as u32).to_le_bytes());
        Ok(1)
    }
}
