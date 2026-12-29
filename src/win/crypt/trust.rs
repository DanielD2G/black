use super::*;
use rustls_pki_types::UnixTime;

pub(super) const GENERIC_VERIFY: [u8; 16] = [
    0x6b, 0xc5, 0xaa, 0, 0x44, 0xcd, 0xd0, 0x11, 0x8c, 0xc2, 0, 0xc0, 0x4f, 0xc2, 0x95, 0xee,
];
const NO_ACTION: u64 = 0x800b0002;
const BAD_SUBJECT: u64 = 0x800b0003;
const NO_SIGNATURE: u64 = 0x800b0100;
const BAD_DIGEST: u64 = 0x80096010;
const NO_TRUST: u64 = 0x800b0109;
const OFFLINE: u64 = 0x80092013;
const INVALID: u64 = 0x80070057;
const WSS_VERIFY_SPECIFIC: u32 = 1;
const WSS_GET_SECONDARY_SIG_COUNT: u32 = 2;

pub(super) const SIGNER: usize = 224;
pub(super) const CERTS: usize = SIGNER + 64;
pub(super) const CERT_SIZE: usize = 88;

pub(super) struct VerifiedFile {
    pub(super) primary: VerifiedSigner,
    pub(super) counter: Option<VerifiedSigner>,
}

pub(super) struct VerifiedSigner {
    pub(super) signer: cms::signed_data::SignerInfo,
    pub(super) chain: Vec<Vec<u8>>,
    pub(super) time: u64,
}

struct Provider {
    base: u64,
    size: usize,
    encoded: usize,
    contexts: Vec<u64>,
    primary_count: usize,
    counter: Option<u64>,
}

#[derive(Default)]
pub(super) struct States {
    next: u32,
    live: BTreeMap<u64, Option<Provider>>,
}

impl States {
    pub(super) fn reserved(&self) -> usize {
        self.live
            .values()
            .flatten()
            .map(|p| p.size + p.encoded)
            .sum()
    }

    fn lookup(&self, op: &str, cpu: &Cpu) -> Option<u64> {
        let key = cpu.gpr[1];
        let index = cpu.gpr[2] as u32 as usize;
        let mut providers = self.live.values().flatten();
        match op {
            "WTHelperProvDataFromStateData" => Some(self.live.get(&key)?.as_ref()?.base),
            "WTHelperGetProvSignerFromChain" if index == 0 => {
                let p = providers.find(|p| p.base == key)?;
                if cpu.gpr[8] as u32 == 0 {
                    Some(p.base + SIGNER as u64)
                } else if cpu.gpr[9] as u32 == 0 {
                    p.counter
                } else {
                    None
                }
            }
            "WTHelperGetProvCertFromChain" => {
                let p =
                    providers.find(|p| p.base + SIGNER as u64 == key || p.counter == Some(key))?;
                let count = if p.counter == Some(key) {
                    p.contexts.len() - p.primary_count
                } else {
                    p.primary_count
                };
                (index < count).then(|| key + 64 + (index * CERT_SIZE) as u64)
            }
            _ => None,
        }
    }
}

fn policy_name(img: &Image, ptr: u64) -> &'static str {
    if img.offset(ptr, 16).is_err() || count(img, ptr).ok() != Some(16) {
        return "invalid";
    }
    match count(img, ptr + 4) {
        Ok(1) => "serialized",
        Ok(2) => match img
            .read64(ptr + 8)
            .and_then(|p| byte_string(img, p, 128, None))
        {
            Ok(b"1.3.6.1.4.1.311.72.1.1") => "strong-sign-os-1",
            Ok(b"1.3.6.1.4.1.311.72.2.1") => "strong-key-os-1",
            Ok(_) => "other-oid",
            Err(_) => "invalid-oid",
        },
        _ => "unknown",
    }
}

fn validate(file: &[u8], now: std::time::Duration) -> std::result::Result<VerifiedFile, u64> {
    let raw = pe_digest::message(file).ok_or(NO_SIGNATURE)?;
    let signed = verify::verify(raw, 0).map_err(|_| BAD_DIGEST)?;
    if !signed.single_signature {
        return Err(BAD_SUBJECT);
    }
    if signed.content_type != verify::SPC_INDIRECT_DATA
        || pe_digest::algorithm(&signed.content) != Some(signed.digest_alg)
        || !pe_digest::check(file, &signed.content)
    {
        return Err(BAD_DIGEST);
    }
    let chain = chain::verified_path(&signed, UnixTime::since_unix_epoch(now)).ok_or(NO_TRUST)?;
    let counter = timestamp::verify_token(&signed, now);
    Ok(VerifiedFile {
        primary: VerifiedSigner {
            signer: signed.signer_info,
            chain,
            time: (now.as_nanos() / 100) as u64 + 116_444_736_000_000_000,
        },
        counter,
    })
}

impl System {
    pub(in crate::win) fn trust_helper(&self, op: &str, cpu: &Cpu) -> u64 {
        let addr = self.certificates.trust.lookup(op, cpu);
        if self.guest_debug {
            if op == "WTHelperGetProvSignerFromChain" {
                let valid = self
                    .certificates
                    .trust
                    .live
                    .values()
                    .flatten()
                    .any(|p| p.base == cpu.gpr[1]);
                let counter = cpu.gpr[8] as u32 != 0;
                eprintln!(
                    "compat {op} found={} provider={valid} index={} counter={counter} counter_index={}",
                    addr.is_some(),
                    cpu.gpr[2] as u32,
                    if counter { cpu.gpr[9] as u32 } else { 0 }
                );
            } else {
                eprintln!("compat {op} found={}", addr.is_some());
            }
        }
        addr.unwrap_or(0)
    }

    fn create_provider(
        &mut self,
        img: &mut Image,
        file: VerifiedFile,
        data: u64,
        hwnd: u64,
        opened: bool,
    ) -> Result<Option<Provider>> {
        let store_count = 1 + u16::from(file.counter.is_some());
        if self.certificates.next.checked_add(store_count).is_none() {
            return Ok(None);
        }
        let store = STORE + self.certificates.next as u64 + 1;
        let Ok((mut layout, offsets)) = Layout::provider(&file, store, data, hwnd, opened) else {
            return Ok(None);
        };
        let size = layout.bytes.len();
        let counter_len = file
            .counter
            .iter()
            .flat_map(|signer| &signer.chain)
            .map(Vec::len)
            .sum::<usize>();
        if !self
            .certificates
            .fits(size + counter_len, &file.primary.chain, offsets.len())
        {
            return Ok(None);
        }
        let base = self.alloc(img, size as u64)?;
        layout.relocate(base);
        let start = img.writable(base, size)?;
        img.mem[start..start + size].copy_from_slice(&layout.bytes);
        self.allocations
            .remove(&base)
            .ok_or("missing trust allocation")?;
        let contexts: Vec<_> = offsets.into_iter().map(|off| base + off as u64).collect();
        let primary_count = file.primary.chain.len();
        let counter = file.counter.as_ref().map(|_| {
            u64::from_le_bytes(layout.bytes[SIGNER + 48..SIGNER + 56].try_into().unwrap())
        });
        let encoded = counter_len + file.primary.chain.iter().map(Vec::len).sum::<usize>();
        let mut context = contexts.iter();
        for (i, verified) in std::iter::once(file.primary)
            .chain(file.counter)
            .enumerate()
        {
            let certs: Rc<[Vec<u8>]> = verified.chain.into();
            for (signer, &ptr) in context.by_ref().take(certs.len()).enumerate() {
                self.certificates.entries.insert(
                    ptr,
                    Context {
                        allocation: None,
                        store: store + i as u64,
                        certs: Rc::clone(&certs),
                        signer,
                    },
                );
            }
        }
        self.certificates.next += store_count;
        Ok(Some(Provider {
            base,
            size,
            encoded,
            contexts,
            primary_count,
            counter,
        }))
    }

    fn close_provider(&mut self, handle: u64) -> bool {
        let Some(state) = self.certificates.trust.live.remove(&handle) else {
            return false;
        };
        if let Some(provider) = state {
            for ptr in provider.contexts {
                self.certificates.entries.remove(&ptr);
            }
            self.allocations.insert(provider.base, provider.size);
            self.free(provider.base);
        }
        true
    }

    pub(in crate::win) fn win_verify_trust(
        &mut self,
        img: &mut Image,
        hwnd: u64,
        action: u64,
        data: u64,
        source: &[u8],
    ) -> Result<u64> {
        let debug = self.guest_debug;
        let reject = |reason: &str, result: u64| {
            if debug {
                eprintln!("compat WinVerifyTrust reject={reason} result={result:#x}");
            }
            Ok(result)
        };
        if action == 0 || data == 0 {
            return reject("null-argument", INVALID);
        }
        let guid = img.offset(action, 16)?;
        if img.mem[guid..guid + 16] != GENERIC_VERIFY {
            return reject("action", NO_ACTION);
        }
        let len = count(img, data)?;
        if !matches!(len, 80 | 88) {
            return reject("data-size", INVALID);
        }
        img.offset(data, len as usize)?;
        let revocation = count(img, data + 28)?;
        let choice = count(img, data + 32)?;
        let state = count(img, data + 48)?;
        let flags = count(img, data + 72)?;
        if self.guest_debug {
            eprintln!(
                "compat WinVerifyTrust size={len} choice={choice} state={state} flags={flags:#x} revocation={revocation}"
            );
        }
        if state == 2 {
            let h = img.read64(data + 56)?;
            img.writable(data + 56, 8)?;
            if h != 0 && !self.close_provider(h) {
                return reject("close-state", INVALID);
            }
            img.put64(data + 56, 0)?;
            return Ok(0);
        }
        if choice != 1 || state > 1 {
            return reject("subject-or-state", BAD_SUBJECT);
        }
        if img.read64(data + 8)? != 0 || img.read64(data + 16)? != 0 {
            return reject("provider-data", BAD_SUBJECT);
        }
        if state == 1 {
            img.writable(data + 56, 8)?;
            if img.read64(data + 56)? != 0 {
                return reject("existing-state", INVALID);
            }
            let states = &self.certificates.trust;
            if states.next == u32::MAX || states.live.len() >= 64 {
                return reject("state-limit", 0x8007000e);
            }
        }
        let info = img.read64(data + 40)?;
        if info == 0 || count(img, info)? != 32 {
            return reject("file-info", INVALID);
        }
        img.offset(info, 32)?;
        if img.read64(info + 24)? != 0 {
            return reject("known-subject", BAD_SUBJECT);
        }
        let settings = if len == 88 { img.read64(data + 80)? } else { 0 };
        let outputs = if settings != 0 {
            if img.offset(settings, 32).is_err() || count(img, settings)? != 32 {
                return reject("signature-size", INVALID);
            }
            let index = count(img, settings + 4)?;
            let options = count(img, settings + 8)?;
            let policy_ptr = img.read64(settings + 24)?;
            let policy = policy_ptr != 0;
            if self.guest_debug {
                eprintln!(
                    "compat WinVerifyTrust signature_flags={options:#x} index={index} policy={policy}"
                );
            }
            if options & !(WSS_VERIFY_SPECIFIC | WSS_GET_SECONDARY_SIG_COUNT) != 0 {
                return reject("signature-flags", INVALID);
            }
            if policy {
                if debug {
                    eprintln!(
                        "compat WinVerifyTrust unsupported_policy={}",
                        policy_name(img, policy_ptr)
                    );
                }
                return reject("signature-policy", BAD_SUBJECT);
            }
            if options & WSS_VERIFY_SPECIFIC != 0 && index != 0 {
                return reject("signature-index", NO_SIGNATURE);
            }
            let (offset, size) = if options & WSS_GET_SECONDARY_SIG_COUNT != 0 {
                (12, 8)
            } else {
                (16, 4)
            };
            let start = img.writable(settings + offset, size)?;
            Some(start..start + size)
        } else {
            None
        };
        let name = img.read64(info + 8)?;
        let handle = img.read64(info + 16)?;
        let path = if name == 0 {
            None
        } else {
            Some(string(img, name, true)?)
        };
        let mut provider = None;
        let result = if revocation != 0 || flags & 0xe0 != 0 {
            OFFLINE
        } else if flags & !0x3810 != 0 {
            BAD_SUBJECT
        } else if let Some(file) = self.trust_file(path.as_deref(), handle, source) {
            let time = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| "invalid verification time")?;
            match validate(&file, time) {
                Err(code) => code,
                Ok(verified) => {
                    if state == 1 {
                        provider = self.create_provider(
                            img,
                            verified,
                            data,
                            hwnd,
                            handle == 0 || handle == u64::MAX,
                        )?;
                        if provider.is_none() {
                            return reject("provider-limit", 0x8007000e);
                        }
                    }
                    0
                }
            }
        } else {
            0x80070002
        };
        if self.guest_debug {
            eprintln!(
                "compat WinVerifyTrust path={} handle={} result={result:#x}",
                name != 0,
                handle != 0
            );
        }
        if result == 0
            && let Some(outputs) = outputs
        {
            // Only a single verified signer can reach here. Its index and secondary count are zero.
            img.mem[outputs].fill(0);
        }
        if state == 1 {
            let states = &mut self.certificates.trust;
            states.next += 1;
            let h = 0x5754_4400_0000_0000 | u64::from(states.next);
            img.put64(data + 56, h)?;
            states.live.insert(h, provider);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Guest;
    use super::*;

    fn setup() -> Guest {
        let mut g = Guest::new();
        let p = g.p;
        let start = g.img.writable(p, 512).unwrap();
        g.img.mem[start..start + 512].fill(0);
        g.img.mem[start..start + 16].copy_from_slice(&GENERIC_VERIFY);
        g.img.put64(p + 32, 88).unwrap();
        g.img.put64(p + 56, 2).unwrap();
        g.img.put64(p + 64, 1).unwrap();
        g.img.put64(p + 72, p + 128).unwrap();
        g.img.put64(p + 80, 1).unwrap();
        g.img.put64(p + 104, 0x1000).unwrap();
        g.img.put64(p + 128, 32).unwrap();
        g.img.put64(p + 136, p + 192).unwrap();
        paths::write(&mut g.img, p + 192, r"C:\game.exe", true, 32).unwrap();
        g
    }
    fn call(g: &mut Guest, file: &[u8]) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = g.img.stack;
        cpu.gpr[2] = g.p;
        cpu.gpr[8] = g.p + 32;
        g.system
            .call(
                "wintrust.dll!WinVerifyTrust",
                &mut cpu,
                &mut g.img,
                false,
                file,
            )
            .unwrap();
        cpu.gpr[0]
    }
    const PROVIDER: &str = "WTHelperProvDataFromStateData";
    const SIGNER_QUERY: &str = "WTHelperGetProvSignerFromChain";
    const CERT: &str = "WTHelperGetProvCertFromChain";

    fn helper(g: &mut Guest, op: &str, ptr: u64, index: u64, counter: u64) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = g.img.stack;
        cpu.gpr[1] = ptr;
        cpu.gpr[2] = index;
        cpu.gpr[8] = counter;
        g.system
            .call(
                &format!("wintrust.dll!{op}"),
                &mut cpu,
                &mut g.img,
                false,
                &[],
            )
            .unwrap();
        cpu.gpr[0]
    }

    #[test]
    fn rejects_unknown_policy_unsigned_input_and_unavailable_revocation() {
        let mut g = setup();
        let p = g.p;
        let file = [0; 100];
        assert_eq!(call(&mut g, &file), NO_SIGNATURE);
        let state = g.img.read64(p + 88).unwrap();
        assert_ne!(state, 0);
        for op in [PROVIDER, SIGNER_QUERY, CERT] {
            for invalid in [0, state, u64::MAX, p] {
                assert_eq!(helper(&mut g, op, invalid, 0, 0), 0);
            }
        }
        assert_eq!(g.system.certificates.trust.reserved(), 0);
        assert!(g.system.certificates.entries.is_empty());
        g.img.put64(p + 80, 2).unwrap();
        assert_eq!(call(&mut g, &file), 0);
        assert_eq!(g.img.read64(p + 88).unwrap(), 0);
        g.img.put64(p + 88, state).unwrap();
        assert_eq!(call(&mut g, &file), INVALID);
        g.img.put64(p + 80, 0).unwrap();
        g.img.put64(p + 104, 0x40).unwrap();
        assert_eq!(call(&mut g, &file), OFFLINE);
        g.img.put64(p + 104, 0x200).unwrap();
        assert_eq!(call(&mut g, &file), BAD_SUBJECT);
        g.img.put64(p, 0).unwrap();
        assert_eq!(call(&mut g, &file), NO_ACTION);
    }

    fn signature_settings(g: &mut Guest, index: u32, options: u32) -> u64 {
        let ptr = g.p + 320;
        g.img.put64(g.p + 112, ptr).unwrap();
        g.img.put64(ptr, 32 | (u64::from(index) << 32)).unwrap();
        g.img
            .put64(ptr + 8, u64::from(options) | (u64::from(u32::MAX) << 32))
            .unwrap();
        g.img.put64(ptr + 16, u64::MAX).unwrap();
        ptr
    }

    #[test]
    fn rejects_unsupported_settings_without_writing_results_or_allocating_state() {
        let mut g = setup();
        let file = [0; 100];
        let ptr = signature_settings(&mut g, 1, WSS_VERIFY_SPECIFIC);
        assert_eq!(call(&mut g, &file), NO_SIGNATURE);
        signature_settings(&mut g, 0, 4);
        assert_eq!(call(&mut g, &file), INVALID);
        signature_settings(&mut g, 0, WSS_GET_SECONDARY_SIG_COUNT);
        g.img.put64(ptr + 24, ptr + 128).unwrap();
        assert_eq!(call(&mut g, &file), BAD_SUBJECT);
        assert_eq!(policy_name(&g.img, u64::MAX), "invalid");
        g.img.put64(ptr + 128, 16 | (2 << 32)).unwrap();
        g.img.put64(ptr + 136, ptr + 160).unwrap();
        let id = "1.3.6.1.4.1.311.72.1.1";
        paths::write(&mut g.img, ptr + 160, id, false, id.len()).unwrap();
        assert_eq!(policy_name(&g.img, ptr + 128), "strong-sign-os-1");
        assert_eq!(call(&mut g, &file), BAD_SUBJECT);
        g.img.put64(ptr + 24, 0).unwrap();
        g.img.put64(ptr, 24).unwrap();
        assert_eq!(call(&mut g, &file), INVALID);
        assert_eq!(g.img.read64(ptr + 12).unwrap(), u64::MAX);
        assert_eq!(g.img.read64(g.p + 88).unwrap(), 0);
        assert!(g.system.certificates.trust.live.is_empty());
    }

    #[test]
    fn legacy_layout_ignores_signature_pointer_and_failed_checks_leave_outputs_alone() {
        let mut g = setup();
        let file = [0; 100];
        let ptr = signature_settings(&mut g, 0, WSS_GET_SECONDARY_SIG_COUNT);
        g.img.put64(g.p + 80, 0).unwrap();
        assert_eq!(call(&mut g, &file), NO_SIGNATURE);
        assert_eq!(g.img.read64(ptr + 12).unwrap(), u64::MAX);
        g.img.put64(g.p + 32, 80).unwrap();
        g.img.put64(g.p + 112, u64::MAX).unwrap();
        assert_eq!(call(&mut g, &file), NO_SIGNATURE);
    }

    fn check_provider(g: &mut Guest, file: &[u8]) {
        let expected =
            validate(file, SystemTime::now().duration_since(UNIX_EPOCH).unwrap()).unwrap();
        let state = g.img.read64(g.p + 88).unwrap();
        let data = helper(g, PROVIDER, state, 0, 0);
        assert_ne!(data, 0);
        assert_eq!(helper(g, PROVIDER, state, 0, 0), data);
        assert_eq!(count(&g.img, data).unwrap(), 224);
        assert_eq!(count(&g.img, data + 120).unwrap(), 1);
        let signer = helper(g, SIGNER_QUERY, data, 0, 0);
        assert_eq!(signer, g.img.read64(data + 128).unwrap());
        assert_eq!(count(&g.img, signer).unwrap(), 64);
        assert_eq!(helper(g, SIGNER_QUERY, data, 1, 0), 0);
        let mut invalid = Cpu::default();
        invalid.gpr[1] = data;
        invalid.gpr[8] = 1;
        invalid.gpr[9] = 1;
        assert_eq!(g.system.trust_helper(SIGNER_QUERY, &invalid), 0);
        let counter = helper(g, SIGNER_QUERY, data, 0, 1);
        assert_eq!(counter, g.img.read64(signer + 48).unwrap());
        if let Some(ts) = &expected.counter {
            assert_ne!(counter, 0);
            assert_eq!(count(&g.img, counter + 24).unwrap(), 0x10);
            assert_eq!(g.img.read64(counter + 4).unwrap(), ts.time);
            assert_eq!(count(&g.img, signer + 44).unwrap(), 1);
            for (i, der) in ts.chain.iter().enumerate() {
                let cert = helper(g, CERT, counter, i as u64, 0);
                let ctx = g.img.read64(cert + 8).unwrap();
                let start = g
                    .img
                    .offset(g.img.read64(ctx + 8).unwrap(), der.len())
                    .unwrap();
                assert_eq!(g.img.mem[start..start + der.len()], *der);
            }
            assert_eq!(helper(g, CERT, counter, ts.chain.len() as u64, 0), 0);
        } else {
            assert_eq!(counter, 0);
        }
        assert_eq!(
            g.img.read64(signer + 4).unwrap(),
            g.img.read64(data + 180).unwrap()
        );
        let cms = g.img.read64(signer + 32).unwrap();
        assert_eq!(
            count(&g.img, cms + 88).unwrap() as usize,
            expected.primary.signer.signature.as_bytes().len()
        );
        let chain = g.img.read64(signer + 56).unwrap();
        let simple = g.img.read64(g.img.read64(chain + 16).unwrap()).unwrap();
        let elements = g.img.read64(simple + 16).unwrap();
        let n = expected.primary.chain.len();
        assert_eq!(count(&g.img, signer + 12).unwrap() as usize, n);
        assert_eq!(count(&g.img, simple + 12).unwrap() as usize, n);
        assert_eq!(helper(g, CERT, signer, n as u64, 0), 0);
        assert_eq!(helper(g, CERT, data, 0, 0), 0);
        let mut leaf = 0;
        for (i, der) in expected.primary.chain.iter().enumerate() {
            let cert = helper(g, CERT, signer, i as u64, 0);
            assert_eq!(cert, g.img.read64(signer + 16).unwrap() + 88 * i as u64);
            assert_eq!(count(&g.img, cert).unwrap(), 88);
            assert_eq!(count(&g.img, cert + 20).unwrap(), u32::from(i + 1 == n));
            let ctx = g.img.read64(cert + 8).unwrap();
            let element = g.img.read64(elements + 8 * i as u64).unwrap();
            assert_eq!(g.img.read64(cert + 80).unwrap(), element);
            assert_eq!(g.img.read64(element + 8).unwrap(), ctx);
            assert_eq!(count(&g.img, ctx + 16).unwrap() as usize, der.len());
            let start = g
                .img
                .offset(g.img.read64(ctx + 8).unwrap(), der.len())
                .unwrap();
            assert_eq!(g.img.mem[start..start + der.len()], *der);
            let info = g.img.read64(ctx + 24).unwrap();
            if i == 0 {
                leaf = ctx;
                assert_eq!(g.call("CertFreeCertificateContext", &[ctx]), 0);
            }
            assert!(g.call("CertGetNameStringW", &[ctx, 4, 0, 0, 0, 0]) > 1);
            assert_eq!(g.call("CertVerifyTimeValidity", &[signer + 4, info]), 0);
        }
        assert!(g.system.certificates.trust.reserved() > 0);
        g.img.put64(g.p + 80, 2).unwrap();
        assert_eq!(call(g, file), 0);
        assert!(g.system.certificates.entries.is_empty());
        assert_eq!(g.system.certificates.trust.reserved(), 0);
        assert_eq!(helper(g, PROVIDER, state, 0, 0), 0);
        assert_eq!(helper(g, SIGNER_QUERY, data, 0, 0), 0);
        assert_eq!(helper(g, CERT, signer, 0, 0), 0);
        assert_eq!(helper(g, CERT, counter, 0, 0), 0);
        assert_eq!(g.call("CertGetNameStringW", &[leaf, 4, 0, 0, 0, 0]), 0);
    }

    #[test]
    #[ignore = "requires a locally supplied signed PE and a currently valid code signing chain"]
    fn verify_local_pe_and_reject_changes() {
        let paths = std::env::var_os("BLACK_SIGNED_PE").unwrap();
        let mut tested = 0;
        for path in std::env::split_paths(&paths) {
            let mut file = std::fs::read(path).unwrap();
            let mut g = setup();
            signature_settings(&mut g, 0, WSS_GET_SECONDARY_SIG_COUNT | WSS_VERIFY_SPECIFIC);
            assert_eq!(call(&mut g, &file), 0);
            check_provider(&mut g, &file);
            g.img.put64(g.p + 80, 0).unwrap();
            let ptr = signature_settings(&mut g, 0, WSS_VERIFY_SPECIFIC);
            assert_eq!(call(&mut g, &file), 0);
            assert_eq!(count(&g.img, ptr + 12).unwrap(), u32::MAX);
            assert_eq!(count(&g.img, ptr + 16).unwrap(), 0);
            signature_settings(&mut g, 0, WSS_GET_SECONDARY_SIG_COUNT);
            assert_eq!(call(&mut g, &file), 0);
            assert_eq!(g.img.read64(ptr + 12).unwrap(), 0);
            assert_eq!(count(&g.img, ptr + 20).unwrap(), u32::MAX);
            assert_eq!(
                validate(&file, std::time::Duration::ZERO).err(),
                Some(NO_TRUST)
            );
            file[32] ^= 1;
            signature_settings(&mut g, 0, WSS_GET_SECONDARY_SIG_COUNT);
            assert_eq!(call(&mut g, &file), BAD_DIGEST);
            assert_eq!(g.img.read64(ptr + 12).unwrap(), u64::MAX);
            tested += 1;
        }
        assert!(tested > 0);
        eprintln!(
            "validated {tested} signed images, rejected altered images and out-of-period chains"
        );
    }
}
