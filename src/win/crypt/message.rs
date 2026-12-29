// Decoding a CMS envelope exposes its contents only. It does not confer trust.
use super::*;
use cms::{cert::CertificateChoices, signed_data::SignedData};
use der::Encode;
const MESSAGE_ERROR: u32 = 0x80091001;
const INVALID_TYPE: u32 = 0x80091004;

#[derive(Default)]
pub(super) struct Messages {
    serial: u32,
    entries: BTreeMap<u64, Message>,
}
struct Message {
    kind: u32,
    data: Option<Decoded>,
}
struct Decoded {
    raw: Vec<u8>,
    content: Vec<u8>,
    signers: u32,
    certs: Vec<Vec<u8>>,
}

fn decode(raw: &[u8], kind: u32) -> std::result::Result<(u32, Decoded), u32> {
    let env = verify::envelope(raw).map_err(|_| verify::INVALID)?;
    let mut data = Decoded {
        raw: raw.to_vec(),
        content: Vec::new(),
        signers: 0,
        certs: Vec::new(),
    };
    let detected = if env.content_type == Oid::new_unwrap("1.2.840.113549.1.7.1")
        && env.content.tag() == Tag::OctetString
    {
        data.content = env.content.value().to_vec();
        1
    } else if env.content_type == Oid::new_unwrap("1.2.840.113549.1.7.2") {
        let signed: SignedData = env.content.decode_as().map_err(|_| verify::INVALID)?;
        if let Some(content) = signed.encap_content_info.econtent {
            data.content = content.value().to_vec();
        }
        data.signers = signed.signer_infos.0.len() as u32;
        if let Some(certs) = signed.certificates {
            for choice in certs.0.iter() {
                if let CertificateChoices::Certificate(cert) = choice {
                    data.certs.push(cert.to_der().map_err(|_| verify::INVALID)?);
                }
            }
        }
        2
    } else {
        return Err(INVALID_TYPE);
    };
    if kind != 0 && kind != detected {
        return Err(INVALID_TYPE);
    }
    Ok((detected, data))
}

impl Messages {
    fn retained(&self) -> usize {
        self.entries
            .values()
            .filter_map(|e| e.data.as_ref())
            .map(|d| d.raw.len())
            .sum()
    }
    pub(super) fn call(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4];
        match op {
            "CryptMsgOpenToDecode" => {
                if a as u32 & 0xffff0000 != 0x10000 {
                    return fail(img, INVALID_ARGUMENT);
                }
                if d != 0 || img.read64(sp + 48)? != 0 || b as u32 != 0 {
                    return fail(img, 50);
                }
                if self.entries.len() >= 64 || self.serial == u32::MAX {
                    return fail(img, 8);
                }
                self.serial += 1;
                let id = 0x434d_5347_0000_0000 | u64::from(self.serial);
                self.entries.insert(
                    id,
                    Message {
                        kind: c as u32,
                        data: None,
                    },
                );
                Ok(id)
            }
            "CryptMsgClose" => {
                if a == 0 || self.entries.remove(&a).is_some() {
                    Ok(1)
                } else {
                    fail(img, 6)
                }
            }
            "CryptMsgUpdate" => {
                let n = c as u32 as usize;
                let retained = self.retained();
                let Some(msg) = self.entries.get_mut(&a) else {
                    return fail(img, 6);
                };
                if msg.data.is_some() || d as u32 == 0 {
                    return fail(img, MESSAGE_ERROR);
                }
                if n > verify::MAX_MESSAGE || retained + n > 16 << 20 {
                    return fail(img, 8);
                }
                let Ok(p) = img.offset(b, n) else {
                    return fail(img, 87);
                };
                match decode(&img.mem[p..p + n], msg.kind) {
                    Ok((kind, data)) => {
                        msg.kind = kind;
                        msg.data = Some(data);
                        Ok(1)
                    }
                    Err(code) => fail(img, code),
                }
            }
            "CryptMsgGetParam" => {
                let Some(msg) = self.entries.get(&a) else {
                    return fail(img, 6);
                };
                let Some(data) = &msg.data else {
                    return fail(img, MESSAGE_ERROR);
                };
                let size = img.read64(sp + 40)?;
                if size == 0 {
                    return fail(img, 87);
                }
                let value: &[u8] = match b as u32 {
                    1 => &msg.kind.to_le_bytes(),
                    2 => &data.content,
                    5 if msg.kind == 2 => &data.signers.to_le_bytes(),
                    11 if msg.kind == 2 => &(data.certs.len() as u32).to_le_bytes(),
                    12 if msg.kind == 2 => {
                        let Some(cert) = data.certs.get(c as u32 as usize) else {
                            return fail(img, 0x80091008);
                        };
                        cert
                    }
                    29 => &data.raw,
                    _ => return fail(img, INVALID_TYPE),
                };
                match capacity(img, d, size, value.len()) {
                    Err(_) => return fail(img, 87),
                    Ok(false) => return fail(img, 234),
                    Ok(true) => (),
                }
                if d != 0 && !value.is_empty() {
                    let p = img.writable(d, value.len())?;
                    img.mem[p..p + value.len()].copy_from_slice(value);
                }
                Ok(1)
            }
            _ => fail(img, 50),
        }
    }
}

impl System {
    // Read only via the guest filesystem. Never interpret an untrusted Windows
    // path as a host filename. For PE inputs use the same ranges as WinTrust.
    pub(in crate::win) fn query_crypt(
        &mut self,
        cpu: &Cpu,
        img: &mut Image,
        source: &[u8],
    ) -> Result<u64> {
        const NO_MATCH: u32 = 0x80092009;
        let [ty, obj, contents, formats] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if !matches!(ty as u32, 1 | 2) || obj == 0 {
            return fail(img, INVALID_ARGUMENT);
        }
        let sp = cpu.gpr[4];
        img.offset(sp, 96)?;
        let encoding = img.read64(sp + 48)?;
        let content = img.read64(sp + 56)?;
        let format = img.read64(sp + 64)?;
        let store = img.read64(sp + 72)?;
        let msg = img.read64(sp + 80)?;
        let ctx = img.read64(sp + 88)?;
        for ptr in [encoding, content, format] {
            if ptr != 0 && img.writable(ptr, 4).is_err() {
                return fail(img, INVALID_ARGUMENT);
            }
        }
        for ptr in [store, msg, ctx] {
            if ptr != 0 && img.put64(ptr, 0).is_err() {
                return fail(img, INVALID_ARGUMENT);
            }
        }
        if formats & 2 == 0 {
            return fail(img, NO_MATCH);
        }
        let file;
        let raw = if ty as u32 == 1 {
            let Ok(path) = string(img, obj, true) else {
                return fail(img, INVALID_ARGUMENT);
            };
            let Some(data) = self.trust_file(Some(&path), 0, source) else {
                return fail(img, NO_MATCH);
            };
            file = data;
            file.as_slice()
        } else {
            let word = crate::wow::word();
            if img.offset(obj, 2 * word as usize).is_err() {
                return fail(img, INVALID_ARGUMENT);
            }
            let n = count(img, obj)? as usize;
            if n > verify::MAX_MESSAGE {
                return fail(img, NO_MATCH);
            }
            let Ok(i) = img.offset(img.read_word(obj + u64::from(word))?, n) else {
                return fail(img, INVALID_ARGUMENT);
            };
            &img.mem[i..i + n]
        };
        let embedded = contents & 0x400 != 0 && raw.starts_with(b"MZ");
        let raw = if embedded {
            let Some(data) = pe_digest::message(raw) else {
                return fail(img, NO_MATCH);
            };
            data
        } else {
            raw
        };
        if raw.len() > verify::MAX_MESSAGE {
            return fail(img, NO_MATCH);
        }
        let Ok((kind, data)) = decode(raw, 0) else {
            return fail(img, NO_MATCH);
        };
        let content_id = match (embedded, kind) {
            (true, 2) => 10u32,
            (false, 2) => 8,
            (false, 1) => 9,
            _ => return fail(img, NO_MATCH),
        };
        if contents & (1 << content_id) == 0 {
            return fail(img, NO_MATCH);
        }
        let messages = &mut self.certificates.messages;
        if msg != 0
            && (messages.entries.len() >= 64
                || messages.serial == u32::MAX
                || messages.retained() + data.raw.len() > 16 << 20)
        {
            return fail(img, 8);
        }
        if store != 0 {
            let Some(id) = self.certificates.stores.insert_message_certs(&data.certs) else {
                return fail(img, 8);
            };
            img.put64(store, id)?;
        }
        if msg != 0 {
            messages.serial += 1;
            let id = 0x434d_5347_0000_0000 | u64::from(messages.serial);
            messages.entries.insert(
                id,
                Message {
                    kind,
                    data: Some(data),
                },
            );
            img.put64(msg, id)?;
        }
        for (ptr, value) in [(encoding, 0x10001u32), (content, content_id), (format, 1)] {
            if ptr != 0 {
                let p = img.writable(ptr, 4)?;
                img.mem[p..p + 4].copy_from_slice(&value.to_le_bytes());
            }
        }
        Ok(1)
    }
}
