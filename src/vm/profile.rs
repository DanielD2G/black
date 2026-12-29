use super::*;
use std::fmt::Write;

mod calls;
#[cfg(any(target_os = "android", black_mac_vulkan, test))]
mod exits;
#[cfg(any(target_os = "android", black_mac_vulkan, test))]
mod links;
#[cfg(any(target_os = "android", black_mac_vulkan, test))]
pub(super) mod pc;

const LIMIT: usize = 131072;
#[cfg(any(target_os = "android", black_mac_vulkan, test))]
const FLUSH_LIMIT: usize = 4096;

#[derive(Default)]
struct Site {
    host: u64,
    conflict: u64,
    empty: u64,
    dirty: u64,
    trap: u64,
    interpreted: u64,
    imported: u64,
    compiled: u64,
}

#[derive(Default)]
pub(super) struct Profile {
    sites: HashMap<u64, Site>,
    dropped: u64,
    imports: u64,
    redirects: u64,
    native: u64,
    dirty: u64,
    pause: u64,
    fault: u64,
    budget: u64,
    returned: u64,
    indirect_import: u64,
    unlinked: u64,
    cold: u64,
    conflict: u64,
    empty: u64,
    forced: u64,
    evicted: u64,
    recompiled: u64,
    changed: u64,
    strings: u64,
    cpu: u64,
    ticks: u64,
    unloads: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, PartialOrd, Ord)]
enum Exit {
    Pause,
    Fault,
    Store,
    Budget,
    Return,
    Import,
    Unlinked,
    Cold,
    Empty,
    Conflict,
    Linked,
}

fn classify(
    ip: u64,
    cpu: &Cpu,
    chain: bool,
    table: &Dispatch,
    cache: &super::blocks::Blocks,
) -> Exit {
    if cpu.trap == 4 {
        Exit::Pause
    } else if cpu.trap != 0 {
        Exit::Fault
    } else if cpu.dirty != 0 {
        Exit::Store
    } else if cpu.remaining == 0 {
        Exit::Budget
    } else if ip == RETURN {
        Exit::Return
    } else if ip >= crate::pe::IMPORTS {
        Exit::Import
    } else if !chain {
        Exit::Unlinked
    } else if !cache.contains_key(&ip) {
        Exit::Cold
    } else {
        match table.links[Dispatch::index(ip)].target() {
            _ if table.secondary_hit(ip) => Exit::Linked,
            None => Exit::Empty,
            Some(other) if other != ip => Exit::Conflict,
            Some(_) => Exit::Linked,
        }
    }
}

impl Vm<'_> {
    pub(super) fn world_exit(&mut self, tier2: bool) {
        if let Some(load) = &mut self.sys.load
            && load.world.window.counting()
        {
            let reason = match classify(
                self.ip,
                &self.cpu,
                self.chain && !self.trace,
                &self.table,
                &self.cache,
            ) {
                Exit::Pause => "pause",
                Exit::Fault => "fault",
                Exit::Store => "store",
                Exit::Budget => "budget",
                Exit::Return => "return",
                Exit::Import => "import",
                Exit::Unlinked => "unlinked",
                Exit::Cold => "cold",
                Exit::Empty => "empty",
                Exit::Conflict => "conflict",
                Exit::Linked if tier2 => "linked2",
                Exit::Linked => "linked1",
            };
            load.world.window.native(tier2);
            load.world.window.site(self.ip, reason);
        }
    }
}

impl Profile {
    fn site(&mut self, ip: u64) -> Option<&mut Site> {
        if self.sites.len() >= LIMIT && !self.sites.contains_key(&ip) {
            self.dropped += 1;
            return None;
        }
        Some(self.sites.entry(ip).or_default())
    }
    pub(super) fn enter(&mut self, ip: u64) {
        if ip >= crate::pe::IMPORTS {
            self.imports += 1;
        } else if let Some(site) = self.site(ip) {
            site.host += 1;
        }
    }
    pub(super) fn redirect(&mut self) {
        self.redirects += 1;
    }
    pub(super) fn interpreted(&mut self, ip: u64, op: Mnemonic) {
        match op {
            Mnemonic::Rdtsc | Mnemonic::Rdtscp => self.ticks += 1,
            Mnemonic::Scasb
            | Mnemonic::Scasw
            | Mnemonic::Scasd
            | Mnemonic::Scasq
            | Mnemonic::Cmpsb
            | Mnemonic::Cmpsw
            | Mnemonic::Cmpsd
            | Mnemonic::Cmpsq
            | Mnemonic::Stosb
            | Mnemonic::Stosw
            | Mnemonic::Stosd
            | Mnemonic::Stosq
            | Mnemonic::Movsb
            | Mnemonic::Movsw
            | Mnemonic::Movsd
            | Mnemonic::Movsq => self.strings += 1,
            _ => self.cpu += 1,
        }
        if let Some(site) = self.site(ip) {
            site.interpreted += 1;
        }
    }
    pub(super) fn compiled(&mut self, ip: u64, changed: bool, evicted: u64) {
        self.evicted += evicted;
        self.changed += changed as u64;
        if let Some(site) = self.site(ip) {
            let seen = site.compiled != 0;
            site.compiled += 1;
            self.recompiled += (seen && !changed) as u64;
        }
    }
    #[inline(never)]
    pub(super) fn exit(
        &mut self,
        ip: u64,
        cpu: &Cpu,
        chain: bool,
        table: &Dispatch,
        cache: &super::blocks::Blocks,
        image: &Image,
    ) {
        self.native += 1;
        match classify(ip, cpu, chain, table, cache) {
            why @ (Exit::Pause | Exit::Fault) => {
                if why == Exit::Pause {
                    self.pause += 1;
                } else {
                    self.fault += 1;
                }
                if let Some(site) = self.site(ip) {
                    site.trap += 1;
                }
            }
            Exit::Store => {
                self.dirty += 1;
                if let Some(site) = self.site(ip) {
                    site.dirty += 1;
                }
            }
            Exit::Budget => self.budget += 1,
            Exit::Return => self.returned += 1,
            Exit::Import => {
                self.indirect_import += 1;
                if let Ok(ret) = image.read64(cpu.gpr[4])
                    && let Some(site) = self.site(ret)
                {
                    site.imported += 1;
                }
            }
            Exit::Unlinked => self.unlinked += 1,
            Exit::Cold => self.cold += 1,
            Exit::Empty => {
                self.empty += 1;
                if let Some(site) = self.site(ip) {
                    site.empty += 1;
                }
            }
            Exit::Conflict => {
                self.conflict += 1;
                if let Some(site) = self.site(ip) {
                    site.conflict += 1;
                }
            }
            Exit::Linked => self.forced += 1,
        }
    }
}

impl Vm<'_> {
    /// Name the guest blocks the host sampler has seen. Runs on the VM
    /// thread while the module and unwind tables are current.
    pub(crate) fn perf_symbols(&self) {
        let pending = crate::native::perf::take_pending();
        if pending.is_empty() {
            return;
        }
        let mut function = self.sys.sampled_functions(&self.image);
        let lines = pending
            .into_iter()
            .map(|ip| {
                let name = |ip| {
                    self.sys
                        .module_site(&self.image, ip)
                        .map_or_else(|| "?".to_string(), |(site, _)| site)
                };
                let f = function(ip).map_or_else(|| "?".to_string(), name);
                format!("G {ip:x} {} {f}", name(ip))
            })
            .collect();
        crate::native::perf::resolved(lines);
    }
}

impl Vm<'_> {
    pub(crate) fn enable_profile(&mut self) {
        self.profile = Some(Box::default());
    }
    #[inline]
    pub(super) fn clear_unloaded_links(&mut self) {
        let full = self.table.clear_links();
        if let Some(load) = self.sys.load.as_mut() {
            load.flush(full);
            #[cfg(any(target_os = "android", black_mac_vulkan, test))]
            self.record_flush(full);
        }
        if let Some(p) = self.profile.as_mut() {
            p.unloads += 1;
        }
    }
    fn rva(&self, ip: u64) -> Option<String> {
        if !self.image.exec.iter().any(|range| range.contains(&ip)) {
            return None;
        }
        if (self.image.base..self.image.gs).contains(&ip) {
            return Some(format!("main+{:#x}", ip - self.image.base));
        }
        self.sys
            .libraries
            .entries
            .iter()
            .enumerate()
            .find_map(|(index, entry)| {
                entry
                    .module
                    .contains(ip)
                    .then(|| format!("dll{index}+{:#x}", ip - entry.module.base))
            })
    }
    pub(crate) fn profile_report(&self) -> Option<String> {
        let p = self.profile.as_ref()?;
        let mut text = String::new();
        writeln!(
            text,
            "profile host={} native={} imports={} redirects={} strings={} cpu={} ticks={}",
            self.returns,
            p.native,
            p.imports - p.redirects,
            p.redirects,
            p.strings,
            p.cpu,
            p.ticks
        )
        .unwrap();
        writeln!(text,"profile exits uncached={} conflict={} empty={} linked_exit={} store={} pause={} fault={} budget={} import={} return={} unlinked={}",p.cold,p.conflict,p.empty,p.forced,p.dirty,p.pause,p.fault,p.budget,p.indirect_import,p.returned,p.unlinked).unwrap();
        writeln!(
            text,
            "profile cache compiled={} evictions={} recompiled={} changed={} sites={} dropped={} active_bytes={}",
            self.compiled,
            p.evicted,
            p.recompiled,
            p.changed,
            p.sites.len(),
            p.dropped,
            self.pages.active_bytes()
        )
        .unwrap();
        let (pages, faults, mixed) = self.image.code_watch().counts();
        writeln!(text, "profile flush unload={} invalidated_pages={pages} code_write_faults={faults} mixed_pages={mixed}", p.unloads).unwrap();
        let mut sites = p
            .sites
            .iter()
            .filter(|(_, s)| s.host != 0 || s.imported != 0)
            .collect::<Vec<_>>();
        sites.sort_unstable_by_key(|(ip, s)| (std::cmp::Reverse(s.host + s.imported), **ip));
        for (name, s) in sites
            .iter()
            .filter_map(|(ip, s)| self.rva(**ip).map(|r| (r, *s)))
            .take(12)
        {
            writeln!(text,"profile rva={name} host={} conflict={} empty={} store={} trap={} interpreted={} import_return={} compiled={}",s.host,s.conflict,s.empty,s.dirty,s.trap,s.interpreted,s.imported,s.compiled).unwrap();
        }
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_rewritten_fifo_head_can_expand_and_evict_multiple_neighbors() {
        let mut vm = crate::tests::vm(&[0xc3]);
        vm.enable_profile();
        let page = vm.pages.publish(&[0xd65f03c0]).unwrap();
        let block = |slots| super::Block {
            mixed: Default::default(),
            code: page.entry(0),
            bytes: Box::new([0xc3]),
            count: 1,
            slots,
        };
        for address in 1..=4096 {
            vm.install_limited(address, block(1), 4096, usize::MAX);
        }
        vm.table.publish(vm.cache[&2].code.link(2));
        vm.install_limited(1, block(3), 4096, usize::MAX);
        assert_eq!((vm.cache_slots, vm.cache.len()), (4096, 4094));
        assert_eq!(vm.order.len(), vm.cache.len());
        assert_eq!(vm.order.front(), Some(&4));
        assert_eq!(vm.order.back(), Some(&1));
        assert_eq!(vm.cache[&1].slots, 3);
        assert!(!vm.cache.contains_key(&2) && !vm.cache.contains_key(&3));
        assert!(vm.table.links[2].target().is_none());
        vm.install_limited(1, block(1), 4096, usize::MAX);
        assert_eq!(vm.cache_slots, 4094);
        let p = vm.profile.unwrap();
        assert_eq!((p.evicted, p.changed), (2, 2));
    }

    #[test]
    fn jit_budget_grows_only_after_repeated_translations() {
        let mut pressure = crate::vm::CachePressure::default();
        let max = crate::vm::CACHE_BYTES;
        for ip in 0..200000 {
            assert!(pressure.budget(ip) < max);
        }
        assert!(pressure.seen.len() <= 8192);
        assert_eq!(pressure.slots(), 65_536);
        for ip in 196000..200000 {
            pressure.budget(ip);
        }
        assert_eq!(pressure.budget(500000), max);
        assert_eq!(pressure.slots(), 131_072);
        assert_eq!(pressure.seen.capacity(), 0);
    }

    #[test]
    fn page_budget_counts_shared_code_once_and_unlinks_evictions() {
        let mut vm = crate::tests::vm(&[0xc3]);
        let block = |code| super::Block {
            mixed: Default::default(),
            code,
            bytes: Box::new([0xc3]),
            count: 1,
            slots: 1,
        };
        let first = vm.pages.publish(&[0xd65f03c0, 0xd65f03c0]).unwrap();
        let limit = vm.pages.active_bytes();
        vm.install_limited(1, block(first.entry(0)), 100, limit);
        vm.install_limited(2, block(first.entry(1)), 100, limit);
        drop(first);
        assert_eq!(vm.pages.active_bytes(), limit);
        assert_eq!(vm.cache.len(), 2);
        for ip in [1, 2] {
            vm.table.publish(vm.cache[&ip].code.link(ip));
        }
        let next = vm.pages.publish(&vec![0xd65f03c0; limit / 4]).unwrap();
        vm.install_limited(3, block(next.entry(0)), 100, limit);
        assert_eq!(vm.pages.active_bytes(), limit);
        assert_eq!(vm.cache.len(), 1);
        for ip in [1, 2] {
            assert!(vm.table.links[ip].target().is_none());
        }
        vm.install_limited(3, block(next.entry(0)), 100, 1);
        assert!(vm.cache.contains_key(&3));
        assert_eq!(vm.cache_slots, 1);
    }

    #[test]
    fn byte_classifiers_keep_the_c_locale_and_the_import_contract() {
        use crate::pe::IMPORTS;
        for dll in [
            "api-ms-win-crt-string-l1-1-0.dll",
            "ucrtbase.dll",
            "msvcrt.dll",
        ] {
            let mut vm = crate::tests::vm(&[0xc3]);
            vm.enable_profile();
            for (op, count) in [
                ("isalpha", 52),
                ("isalnum", 62),
                ("iscntrl", 33),
                ("isdigit", 10),
                ("isgraph", 94),
                ("islower", 26),
                ("isprint", 95),
                ("ispunct", 32),
                ("isspace", 6),
                ("isupper", 26),
                ("isxdigit", 22),
                ("isblank", 2),
                ("isascii", 128),
                ("__isascii", 128),
            ] {
                vm.image
                    .imports
                    .insert(IMPORTS, format!("{dll}!{op}").into());
                let mut total = 0;
                for c in 0..=255 {
                    vm.cpu.gpr[1] = 0xa5a5_0000_0000_0000 | c;
                    let result = vm.invoke(IMPORTS).unwrap();
                    assert!(result <= 1);
                    if op == "isspace" {
                        assert_eq!(result, u64::from(matches!(c, 9..=13 | 32)));
                    }
                    total += result;
                }
                assert_eq!(total, count, "{dll}!{op}");
                for invalid in [0x120, u64::MAX] {
                    vm.cpu.gpr[1] = invalid;
                    assert_eq!(vm.invoke(IMPORTS), Ok(0));
                }
                assert_eq!(vm.cpu.gpr[4], vm.image.stack + 8);
            }
            assert_eq!(vm.calls, 14 * 258);
            assert_eq!(vm.blocks, vm.calls);
            assert_eq!(vm.profile.as_ref().unwrap().imports, vm.calls);
            assert_eq!(vm.profile.as_ref().unwrap().unloads, 0);
        }
        assert_eq!(
            crate::win::byte_classify("other.dll", "isspace", 32, 0),
            None
        );
        assert_eq!(
            crate::win::byte_classify("msvcrt.dll", "isunknown", 255, 0),
            None
        );
    }

    #[test]
    fn byte_ctype_imports_respect_dll_mask_and_calling_convention() {
        use crate::pe::IMPORTS;
        for traced in [false, true] {
            let mut vm = crate::tests::vm(&[0xc3]);
            vm.api_trace = traced;
            vm.enable_profile();
            for (op, c, mask, expected) in [
                ("_isctype", 65, 0xff, 0x81),
                ("_isctype", 97, 0x103, 2),
                ("_isctype", 32, 0x48, 0x48),
                ("_isctype", 9, 0x40, 0),
                ("_isctype", 0x120, 0xff, 0),
                ("_isctype", u32::MAX, 0xff, 0),
                ("__iscsym", 48, 0, 1),
                ("__iscsymf", 48, 0, 0),
                ("__iscsymf", 95, 0, 1),
                ("__toascii", 0xe0, 0, 96),
                ("_toupper", 0, 0, 0xffff_ffe0),
                ("_tolower", 97, 0, 129),
                ("toupper", 97, 0, 65),
                ("tolower", u32::MAX, 0, 0xffff_ffff),
            ] {
                let api = if op == "__toascii" {
                    "api-ms-win-crt-convert-l1-1-0.dll"
                } else {
                    "api-ms-win-crt-string-l1-1-0.dll"
                };
                for dll in [api, "msvcrt.dll", "ucrtbase.dll"] {
                    vm.image
                        .imports
                        .insert(IMPORTS, format!("{dll}!{op}").into());
                    vm.cpu.gpr[1] = 0xaaaa_5555_0000_0000 | u64::from(c);
                    vm.cpu.gpr[2] = 0x1234_5678_0000_0000 | mask;
                    assert_eq!(vm.invoke(IMPORTS), Ok(expected), "{dll}!{op}");
                    assert_eq!(vm.cpu.gpr[4], vm.image.stack + 8);
                }
            }
            assert_eq!(vm.blocks, vm.calls);
            assert_eq!(vm.profile.as_ref().unwrap().unloads, 0);
            for op in [
                "other.dll!_isctype",
                "api-ms-win-crt-convert-l1-1-0.dll!isalpha",
                "api-ms-win-crt-string-l1-1-0.dll!__toascii",
            ] {
                vm.image.imports.insert(IMPORTS, op.into());
                vm.cpu.gpr[1] = 256;
                assert_eq!(vm.invoke(IMPORTS), Ok(0), "{op}");
                assert_eq!(vm.image.read64(vm.image.teb + 0x68).unwrap() as u32, 127);
            }
            vm.image
                .imports
                .insert(IMPORTS, "msvcrt.dll!toupper".into());
            vm.cpu.gpr[1] = 256;
            assert!(vm.invoke(IMPORTS).is_err());
        }
    }

    #[test]
    fn read_only_crt_returns_match_unlinked_execution() {
        use crate::pe::IMPORTS;
        let run = |chain, permission| {
            let mut code = vec![0xbb, 8, 0, 0, 0, 0x48, 0xbe];
            code.extend(IMPORTS.to_le_bytes());
            code.extend([0xff, 0xd6, 0xff, 0xcb, 0x75, 0xfa, 0xc3]);
            let mut v = crate::tests::vm(&code);
            v.tier2 = None; // Inspect the baseline dispatch table.
            v.chain = chain;
            v.image.permissions[1] = permission;
            let a = v.image.stack - 256;
            let b = a + 16;
            v.image
                .put64(a, u64::from_le_bytes(*b"abcac\0\0\0"))
                .unwrap();
            v.image
                .put64(b, u64::from_le_bytes(*b"ca\0\0\0\0\0\0"))
                .unwrap();
            for (op, arg, expected) in [
                ("strlen", 0, 5),
                ("strchr", 99, a + 2),
                ("strrchr", 99, a + 4),
                ("strstr", b, a + 2),
                ("strpbrk", b, a),
                ("strspn", b, 1),
                ("strcspn", b, 0),
                ("strcmp", b, 0xffff_fffe),
                ("strcoll", b, 0xffff_fffe),
                ("strncmp", b, 0xffff_fffe),
                ("_stricmp", b, 0xffff_fffe),
                ("_strnicmp", b, 0xffff_fffe),
            ] {
                v.image
                    .imports
                    .insert(IMPORTS, format!("ucrtbase.dll!{op}").into());
                v.cpu.gpr[1] = a;
                v.cpu.gpr[2] = arg;
                v.cpu.gpr[8] = 1;
                assert_eq!(v.invoke(v.image.entry), Ok(expected), "{op}");
                assert_eq!(
                    v.table.can_resume(v.image.entry + 17, &v.image),
                    chain && permission == 0x20
                );
            }
            assert_eq!(v.calls, 96);
            assert!(v.image.offset(0, 1).is_err());
            v.image
                .imports
                .insert(IMPORTS, "ucrtbase.dll!strlen".into());
            v.cpu.gpr[1] = 0;
            assert!(v.invoke(v.image.entry).is_err());
            (v.cpu, v.blocks, v.calls, v.image.mem.to_vec())
        };
        for permission in [0x20, 0x40] {
            let a = run(false, permission);
            let b = run(true, permission);
            assert_eq!((a.0, a.1, a.2), (b.0, b.1, b.2));
            assert!(a.3 == b.3);
        }
    }

    #[test]
    fn private_crt_exports_are_exact_and_keep_side_effects() {
        use crate::pe::IMPORTS;
        use crate::win::byte_import;
        const PRIVATE: &str = "api-ms-win-crt-private-l1-1-0.dll";
        const UCRT: &str = "ucrtbase.dll";
        let wrapped = [
            "isalpha",
            "isalnum",
            "isblank",
            "iscntrl",
            "isdigit",
            "isgraph",
            "islower",
            "isprint",
            "ispunct",
            "isspace",
            "isupper",
            "isxdigit",
            "tolower",
            "toupper",
            "_tolower",
            "_toupper",
            "_isctype",
            "__pctype_func",
            "_stricmp",
            "_strnicmp",
            "strcoll",
        ];
        for op in wrapped {
            for dll in [PRIVATE, UCRT] {
                let name = format!("{dll}!_o_{op}");
                assert_eq!(byte_import(&name), Some((UCRT, op)));
            }
        }
        for op in ["strchr", "strrchr", "strstr"] {
            let name = format!("{PRIVATE}!{op}");
            assert_eq!(byte_import(&name), Some((UCRT, op)));
        }
        for trace in [true, false] {
            let mut v = crate::tests::vm(&[0xc3]);
            v.api_trace = trace;
            v.enable_profile();
            let a = v.image.stack - 128;
            v.image
                .put64(a, u64::from_le_bytes(*b"abca\0\0\0\0"))
                .unwrap();
            for (op, x, y, expected) in [
                ("strchr", a, 97, a),
                ("strrchr", a, 97, a + 3),
                ("strstr", a, a + 2, a + 2),
                ("_o_isspace", 32, 0, 1),
                ("_o__isctype", 65, 0xff, 0x81),
                ("_o__stricmp", a, a, 0),
                ("_o_strcoll", 0, a, i32::MAX as u64),
            ] {
                v.image
                    .imports
                    .insert(IMPORTS, format!("{PRIVATE}!{op}").into());
                v.cpu.gpr[1] = x;
                v.cpu.gpr[2] = y;
                assert_eq!(v.invoke(IMPORTS), Ok(expected), "{op}");
                if op == "_o_strcoll" {
                    assert_eq!(v.image.read64(v.image.teb + 0x6050).unwrap() as u32, 22);
                }
            }
            v.image
                .imports
                .insert(IMPORTS, format!("{PRIVATE}!_o___pctype_func").into());
            let table = v.invoke(IMPORTS).unwrap();
            assert_eq!(v.image.read64(table + 130).unwrap() as u16, 0x181);
            for (dll, op) in [
                (PRIVATE, "strlen"),
                (PRIVATE, "strspn"),
                (PRIVATE, "_o_strlen"),
                (PRIVATE, "_o___isascii"),
                (PRIVATE, "_o__isctype_l"),
                (PRIVATE, "_o_strchr"),
                (UCRT, "_o__o_isalpha"),
                (UCRT, "_o_strncmp"),
                (UCRT, "_o___toascii"),
                (UCRT, "_o_isalpha!suffix"),
                (UCRT, "_o_IsAlpha"),
                ("msvcrt.dll", "_o_isalpha"),
                ("api-ms-win-crt-string-l1-1-0.dll", "_o_isspace"),
                ("api-ms-win-crt-private-l1-1-1.dll", "strchr"),
                ("other.dll", "strchr"),
            ] {
                let name = format!("{dll}!{op}");
                assert_eq!(byte_import(&name), Some((dll, op)));
                v.image.imports.insert(IMPORTS, name.into());
                v.cpu.gpr[1] = a;
                assert_eq!(v.invoke(IMPORTS), Ok(0), "{dll}!{op}");
                assert_eq!(v.image.read64(v.image.teb + 0x68).unwrap() as u32, 127);
            }
        }
    }

    #[test]
    fn digit_outputs_do_not_flush_unrelated_links() {
        use crate::pe::IMPORTS;
        for secure in [true, false] {
            for code in 0u64..=3 {
                let mut v = crate::tests::vm(&[0xc3]);
                let name = if secure { "_fcvt_s" } else { "_ecvt" };
                v.image
                    .imports
                    .insert(IMPORTS, format!("ucrtbase.dll!{name}").into());
                v.enable_profile();
                let stack = v.image.stack;
                let out = |i| {
                    if code == i {
                        v.image.entry + 128
                    } else {
                        stack - 512 - i * 32
                    }
                };
                let [dst, dec, sign] = [out(1), out(2), out(3)];
                if secure {
                    v.cpu.ymm[2][0] = 1.25f64.to_bits();
                    v.cpu.gpr[1] = dst;
                    v.cpu.gpr[2] = 16;
                    v.cpu.gpr[9] = 1;
                    v.image.put64(stack + 40, dec).unwrap();
                    v.image.put64(stack + 48, sign).unwrap();
                } else {
                    v.cpu.ymm[0][0] = 1.25f64.to_bits();
                    v.cpu.gpr[2] = 2;
                    v.cpu.gpr[8] = dec;
                    v.cpu.gpr[9] = sign;
                }
                let result = v.invoke(IMPORTS).unwrap();
                let addr = if secure { dst } else { result };
                assert_eq!(v.image.read64(addr).unwrap() as u16, 0x3331);
            }
        }
    }

    #[test]
    fn printf_does_not_flush_unrelated_links() {
        use crate::pe::IMPORTS;
        for wide in [false, true] {
            let mut v = crate::tests::vm(&[0xc3]);
            let api = if wide {
                "__stdio_common_vswprintf"
            } else {
                "__stdio_common_vsprintf"
            };
            v.image.imports.insert(
                IMPORTS,
                format!("api-ms-win-crt-stdio-l1-1-0.dll!{api}").into(),
            );
            v.enable_profile();
            let sp = v.image.stack;
            let fmt = sp - 512;
            let arg = fmt - 32;
            v.image
                .put64(fmt, if wide { 0x0067_0025 } else { 0x6725 })
                .unwrap();
            v.image.put64(arg, 42.0f64.to_bits()).unwrap();
            v.image.put64(sp + 48, arg).unwrap();
            for addr in [sp - 256, v.image.entry + 16] {
                v.cpu.gpr[1] = 0;
                v.cpu.gpr[2] = addr;
                v.cpu.gpr[8] = 16;
                v.cpu.gpr[9] = fmt;
                assert_eq!(v.invoke(IMPORTS), Ok(2));
                assert_eq!(
                    v.image.read64(addr),
                    Ok(if wide { 0x0032_0034 } else { 0x3234 })
                );
            }
        }
    }

    #[test]
    fn empty_profile_has_no_output_and_does_not_change_guest_state() {
        let code = [0xb9, 6, 0, 0, 0, 0xff, 0xc9, 0x75, 0xfc, 0xc3];
        let mut reference = crate::tests::vm(&code);
        let mut traced = crate::tests::vm(&code);
        traced.enable_profile();
        assert_eq!(reference.run(), traced.run());
        assert_eq!(reference.cpu, traced.cpu);
        assert_eq!(reference.image.mem, traced.image.mem);
        assert_eq!(reference.returns, traced.returns);
        assert_eq!(reference.compiled, traced.compiled);
        assert_eq!(reference.blocks, traced.blocks);
        assert!(reference.profile_report().is_none());
        let report = traced.profile_report().unwrap();
        assert!(report.lines().all(|line| line.starts_with("profile ")));
        assert!(report.contains("rva=main+0x1000"));
        assert!(!report.contains("0x1400"));
        assert!(report.contains("return=1"));
    }

    #[test]
    fn interpreted_and_native_exits_remain_distinct() {
        let mut v = crate::tests::vm(&[
            0x31, 0xc9, 0xf3, 0xaa, 0xf3, 0x90, 0x31, 0xc0, 0x0f, 0xa2, 0xc3,
        ]);
        v.enable_profile();
        v.run().unwrap();
        let p = v.profile.as_ref().unwrap();
        assert_eq!((p.strings, p.pause, p.cpu), (1, 1, 1));
        assert_eq!(p.native + 2, v.returns);
        assert_eq!(p.dirty, 0);
    }

    #[test]
    fn flush_report_never_contains_arbitrary_import_names() {
        let mut vm =
            crate::tests::vm(&[0x48, 0xb8, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xd0, 0xc3]);
        vm.enable_profile();
        vm.image
            .imports
            .insert(crate::pe::IMPORTS, "private.dll!hidden".into());
        assert_eq!(vm.run(), Ok(0));
        assert_eq!(vm.image.read64(vm.image.teb + 0x68).unwrap() as u32, 127);
        let report = vm.profile_report().unwrap();
        assert!(report.contains("profile flush unload=0 invalidated_pages="));
        assert!(!report.contains("private") && !report.contains("hidden"));
    }

    #[test]
    fn counter_buffer_can_invalidate_code_but_ordinary_data_preserves_links() {
        for executable in [true, false] {
            let mut code = [0x90; 23];
            code[..2].copy_from_slice(&[0x48, 0xb9]);
            code[10..12].copy_from_slice(&[0x48, 0xb8]);
            code[12..20].copy_from_slice(&crate::pe::IMPORTS.to_le_bytes());
            code[20..].copy_from_slice(&[0xff, 0xd0, 0xc3]);
            let mut vm = crate::tests::vm(&code);
            let out = if executable {
                vm.image.entry + 64
            } else {
                vm.image.stack - 512
            };
            vm.image.put64(vm.image.entry + 2, out).unwrap();
            vm.image.imports.insert(
                crate::pe::IMPORTS,
                "kernel32.dll!QueryPerformanceFrequency".into(),
            );
            vm.enable_profile();
            assert_eq!(vm.run(), Ok(1));
            assert_eq!(vm.image.read64(out), Ok(1_000_000_000));
            let ip = vm.image.entry;
            let link = vm.table.links[super::Dispatch::index(ip)].target();
            assert_eq!(link, (!executable).then_some(ip));
        }
    }

    #[test]
    fn registry_key_handles_invalidate_overlapping_code_even_on_failure() {
        use crate::pe::IMPORTS;
        for (name, extended) in [
            ("advapi32.dll!RegOpenKeyExA", true),
            ("api-ms-win-core-registry-l1-1-0.dll!RegOpenKeyExW", true),
            ("advapi32.dll!RegOpenKeyA", false),
            ("advapi32.dll!RegOpenKeyW", false),
        ] {
            for (overlap, missing) in [(false, false), (false, true), (true, false), (true, true)] {
                let mut vm = crate::tests::vm(&[0xc3]);
                vm.enable_profile();
                vm.image.imports.insert(IMPORTS, name.into());
                vm.image
                    .imports
                    .insert(IMPORTS + 8, "advapi32.dll!RegCloseKey".into());
                let out = vm.image.exec[0].end - u64::from(overlap);
                vm.image.put64(out, u64::MAX).unwrap();
                vm.cpu.gpr[1] = if missing { 0x80000003 } else { 0x80000001 };
                vm.cpu.gpr[2] = 0;
                vm.cpu.gpr[8] = if extended { 0 } else { out };
                vm.cpu.gpr[9] = 1;
                vm.image
                    .put64(
                        vm.image.stack + 40,
                        if extended { out } else { vm.image.entry },
                    )
                    .unwrap();
                assert_eq!(vm.invoke(IMPORTS), Ok(if missing { 2 } else { 0 }));
                let handle = vm.image.read64(out).unwrap();
                if missing {
                    assert_eq!(handle, 0);
                } else {
                    assert!((0x9000..0x9400).contains(&handle));
                    vm.cpu.gpr[1] = handle;
                    assert_eq!(vm.invoke(IMPORTS + 8), Ok(0));
                }
            }
        }
    }

    #[test]
    fn unwind_imports_accept_executable_outputs() {
        use crate::pe::IMPORTS;
        for (op, count) in [
            ("RtlCaptureContext", 1),
            ("RtlLookupFunctionEntry", 1),
            ("RtlVirtualUnwind", 4),
        ] {
            for overlap in 0..=count {
                let mut vm = crate::tests::vm(&[0xc3]);
                vm.enable_profile();
                vm.image
                    .imports
                    .insert(IMPORTS, format!("ntdll.dll!{op}").into());
                let sp = vm.image.stack;
                let code = vm.image.entry + 16;
                let ctx = if overlap == 0 {
                    code
                } else {
                    (sp - 2048) & !15
                };
                match op {
                    "RtlCaptureContext" => vm.cpu.gpr[1] = ctx,
                    "RtlLookupFunctionEntry" => {
                        vm.cpu.gpr[1] = vm.image.entry;
                        vm.cpu.gpr[2] = ctx;
                    }
                    _ => {
                        vm.cpu.gpr[1] = 1;
                        vm.image.put64(ctx + 152, sp - 16).unwrap();
                        for (i, p) in [ctx, sp - 48, sp - 56, sp - 512].into_iter().enumerate() {
                            vm.image
                                .put64(sp + 40 + 8 * i as u64, if overlap == i { code } else { p })
                                .unwrap();
                        }
                    }
                }
                vm.invoke(IMPORTS).unwrap();
                assert_eq!(vm.cpu.gpr[4], sp + 8);
            }
        }
    }

    #[test]
    fn unwind_cleanup_handles_executable_return_slots() {
        for executable in [false, true] {
            let mut vm = crate::tests::vm(&[0xc3]);
            vm.enable_profile();
            let callback = vm.image.entry;
            let stack = if executable {
                callback + 64
            } else {
                vm.image.stack - 128
            };
            let action = crate::win::UnwindAction::Cleanup {
                callback,
                object: 0,
                indirect: false,
                frame: 0,
            };
            vm.run_cleanups(stack, vec![action]).unwrap();
        }
    }

    #[test]
    fn cursor_handles_are_values_but_cursor_position_writes_memory() {
        use crate::pe::IMPORTS;
        let mut vm = crate::tests::vm(&[0xc3]);
        vm.enable_profile();
        for (i, op) in ["SetCursor", "GetCursor", "ShowCursor", "GetCursorPos"]
            .iter()
            .enumerate()
        {
            vm.image
                .imports
                .insert(IMPORTS + 8 * i as u64, format!("user32.dll!{op}").into());
        }
        let addr = vm.image.entry + 64;
        vm.cpu.gpr[1] = addr;
        vm.invoke(IMPORTS).unwrap();
        assert_eq!(vm.invoke(IMPORTS + 8), Ok(addr));
        vm.invoke(IMPORTS + 16).unwrap();
        vm.cpu.gpr[1] = addr;
        assert_eq!(vm.invoke(IMPORTS + 24), Ok(1));
    }

    #[test]
    fn interface_poll_preserves_unrelated_links() {
        use crate::pe::IMPORTS;
        for wide in ["W", "A"] {
            for (teb_code, interface_code) in [(false, false), (false, true), (true, false)] {
                let mut vm = crate::tests::vm(&[0xc3]);
                if teb_code {
                    vm.image.teb = vm.image.entry;
                }
                vm.enable_profile();
                for (n, method) in [
                    format!("SetupDiGetClassDevs{wide}"),
                    "SetupDiEnumDeviceInterfaces".into(),
                    "SetupDiDestroyDeviceInfoList".into(),
                ]
                .into_iter()
                .enumerate()
                {
                    vm.image.imports.insert(
                        IMPORTS + n as u64 * 8,
                        format!("setupapi.dll!{method}").into(),
                    );
                }
                vm.cpu.gpr[9] = 4 | 16;
                let set = vm.invoke(IMPORTS).unwrap();
                assert_ne!(set, u64::MAX);
                let out = if interface_code {
                    vm.image.entry + 16
                } else {
                    vm.image.stack - 128
                };
                vm.image.put64(vm.image.stack + 40, out).unwrap();
                vm.cpu.gpr[1] = set;
                assert_eq!(vm.invoke(IMPORTS + 8), Ok(0));
                assert_eq!(vm.image.read64(vm.image.teb + 0x68).unwrap() as u32, 259);
                vm.cpu.gpr[1] = set;
                assert_eq!(vm.invoke(IMPORTS + 16), Ok(1));
            }
        }
    }

    #[test]
    fn semaphore_calls_preserve_unrelated_links() {
        use crate::pe::IMPORTS;
        for executable in [true, false] {
            let mut vm = crate::tests::vm(&[0xc3]);
            if executable {
                vm.image.teb = vm.image.entry;
            }
            vm.enable_profile();
            vm.image
                .imports
                .insert(IMPORTS, "kernel32.dll!CreateSemaphoreExW".into());
            vm.image
                .imports
                .insert(IMPORTS + 8, "kernel32.dll!CloseHandle".into());
            vm.cpu.gpr[8] = 1;
            vm.image.put64(vm.image.stack + 40, 0).unwrap();
            let handle = vm.invoke(IMPORTS).unwrap();
            assert_ne!(handle, 0);
            vm.cpu.gpr[1] = handle;
            assert_eq!(vm.invoke(IMPORTS + 8), Ok(1));
            vm.cpu.gpr[1] = handle;
            assert_eq!(vm.invoke(IMPORTS + 8), Ok(0));
            assert_eq!(vm.image.read64(vm.image.teb + 0x68).unwrap() as u32, 6);
        }
    }

    #[test]
    fn current_thread_import_follows_guest_and_respects_redirects() {
        use crate::pe::IMPORTS;
        for dll in [
            "kernel32.dll",
            "kernelbase.dll",
            "api-ms-win-core-processthreads-l1-1-0.dll",
        ] {
            let run = |traced| {
                let mut v = crate::tests::vm(&[0xb8, 77, 0, 0, 0, 0xc3]);
                v.enable_profile();
                v.api_trace = traced;
                v.depth = 1;
                v.image
                    .imports
                    .insert(IMPORTS, format!("{dll}!GetCurrentThreadId").into());
                let last_error = v.image.teb + 0x68;
                v.image.put64(last_error, 0x12345678).unwrap();
                for tid in [1, 0xf0001234, 3] {
                    v.image.tid = tid;
                    assert_eq!(v.invoke(IMPORTS), Ok(tid as u64));
                    assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
                    assert_eq!(v.image.read64(last_error), Ok(0x12345678));
                }
                v.sys.sync.wake = true;
                assert_eq!(v.invoke(IMPORTS), Ok(3));
                assert!(!v.sys.sync.wake);
                v.sys.libraries.redirects = vec![v.image.entry].into();
                assert_eq!(v.invoke(IMPORTS), Ok(77));
                v.sys.libraries.redirects = Default::default();
                v.image
                    .imports
                    .insert(IMPORTS, "kernel32.dll!GetCurrentThread".into());
                assert_eq!(v.invoke(IMPORTS), Ok(u64::MAX - 1));
                (v.blocks, v.calls, v.returns)
            };
            assert_eq!(run(false), run(true));
        }
        let mut vm = crate::tests::vm(&[0xc3]);
        vm.image
            .imports
            .insert(IMPORTS, "other.dll!GetCurrentThreadId".into());
        assert_eq!(vm.invoke(IMPORTS), Ok(0));
        assert_eq!(vm.image.read64(vm.image.teb + 0x68).unwrap() as u32, 127);
    }

    #[test]
    fn direct_lock_imports_match_traced_calls_and_protect_executable_owners() {
        use crate::pe::IMPORTS;
        for (dll, executable) in [
            ("kernel32.dll", false),
            ("kernelbase.dll", false),
            ("api-ms-win-core-synch-l1-2-0.dll", false),
            ("kernel32.dll", true),
            ("api-ms-win-core-synch-l1-2-0.dll", true),
        ] {
            let run = |traced| {
                let mut v = crate::tests::vm(&[0xc3]);
                let lock = if executable {
                    v.image.entry + 128
                } else {
                    v.image.stack - 128
                };
                v.enable_profile();
                v.api_trace = traced;
                let mut results = Vec::new();
                for (i, op) in [
                    "InitializeCriticalSection",
                    "EnterCriticalSection",
                    "TryEnterCriticalSection",
                    "LeaveCriticalSection",
                    "LeaveCriticalSection",
                    "InitializeSRWLock",
                    "AcquireSRWLockShared",
                    "TryAcquireSRWLockExclusive",
                    "ReleaseSRWLockShared",
                    "AcquireSRWLockExclusive",
                    "TryAcquireSRWLockShared",
                    "ReleaseSRWLockExclusive",
                ]
                .into_iter()
                .enumerate()
                {
                    let import = IMPORTS + i as u64 * 16;
                    v.image.imports.insert(import, format!("{dll}!{op}").into());
                    v.cpu.gpr[1] = lock;
                    results.push((
                        v.invoke(import).unwrap(),
                        v.image.read64(lock).unwrap(),
                        v.image.read64(lock + 8).unwrap(),
                        v.image.read64(lock + 16).unwrap(),
                    ));
                }
                assert_eq!(results[2].0, 1);
                assert_eq!(results[2].2 >> 32, 2);
                assert_eq!(results[4].3, 0);
                assert_eq!(results[7].0, 0);
                assert_eq!(results[10].0, 0);
                assert_eq!(results[11].1, 0);
                assert!(!v.sys.sync.wake && v.sys.sync.pending.is_none());
                (results, v.blocks, v.calls, v.returns)
            };
            assert_eq!(run(false), run(true));
        }
    }

    #[test]
    fn a_resumed_lock_checks_the_actual_write_destination() {
        for executable in [true, false] {
            let mut vm = crate::tests::vm(&[0xc3]);
            vm.enable_profile();
            let addr = if executable {
                vm.image.entry + 64
            } else {
                vm.image.stack - 512
            };
            let mut call = |name| {
                vm.cpu.gpr[4] = vm.image.stack;
                vm.cpu.gpr[1] = addr;
                vm.sys
                    .call(name, &mut vm.cpu, &mut vm.image, false, &[])
                    .unwrap();
            };
            call("kernel32.dll!AcquireSRWLockExclusive");
            call("kernel32.dll!AcquireSRWLockExclusive");
            call("kernel32.dll!ReleaseSRWLockExclusive");
            assert_eq!(vm.image.read64(addr), Ok(0));
            let wait = vm.sys.sync.pending.take().unwrap();
            vm.rotate(Some(wait), crate::win::load::Switch::Wait)
                .unwrap();
            assert_eq!(vm.image.read64(addr), Ok(1));
        }
    }

    fn page_alias_loop(modify: bool) -> crate::vm::Vm<'static> {
        let mut pe = crate::tests::pe(&[0xb9, 100, 0, 0, 0, 0x31, 0xc0, 0xe9, 0xf4, 0x0f, 0, 0]);
        pe[0x98 + 56..0x98 + 60].copy_from_slice(&0x4000u32.to_le_bytes());
        let section = 0x98 + 240;
        for offset in [section + 8, section + 16] {
            pe[offset..offset + 4].copy_from_slice(&0x2100u32.to_le_bytes());
        }
        pe.resize(512 + 0x2100, 0);
        pe[0x1200..0x1207].copy_from_slice(&[0xff, 0xc0, 0xe9, 0xf9, 0x0f, 0, 0]);
        pe[0x2200..0x2209].copy_from_slice(&[0xff, 0xc9, 0x0f, 0x85, 0xf8, 0xef, 0xff, 0xff, 0xc3]);
        if modify {
            // After the loop, replace the secondary target with NOP, NOP, RET, then jump to it.
            pe[0x2208..0x2217].copy_from_slice(&[
                0xc7, 0x05, 0xee, 0xef, 0xff, 0xff, 0x90, 0x90, 0xc3, 0x90, 0xe9, 0xe9, 0xef, 0xff,
                0xff,
            ]);
        }
        let mut vm = crate::vm::Vm::new(crate::pe::Image::parse(&pe).unwrap());
        vm.limit = 1000;
        vm.enable_profile();
        vm
    }

    #[test]
    fn page_aliases_stay_linked_and_check_the_budget() {
        let mut vm = page_alias_loop(false);
        assert_eq!(vm.run(), Ok(100));
        assert_eq!(vm.returns, 4);
        assert_eq!(vm.blocks, 202);
        assert_eq!(vm.compiled, 4);
        assert_eq!(vm.profile.as_ref().unwrap().conflict, 0);
        let mut limited = page_alias_loop(false);
        limited.limit = 41;
        assert_eq!(limited.run(), Err("dispatch limit".to_string()));
        assert_eq!(limited.blocks, 41);
        assert_eq!(limited.profile.as_ref().unwrap().budget, 1);
    }

    #[test]
    fn modifying_a_secondary_target_forces_revalidation() {
        let mut vm = page_alias_loop(true);
        let page = crate::pe::arena::page_size() as u64;
        let target = vm.image.base + 0x2000;
        let writer = vm.image.base + 0x3008;
        assert_eq!(vm.run(), Ok(100));
        let p = vm.profile.as_ref().unwrap();
        // The writer retains its links on a separate host page. The modified
        // target must still be recompiled once on both 4K and 16K hosts.
        assert_eq!(p.dirty, u64::from(target / page == writer / page));
        assert_eq!(p.changed, 1);
    }

    #[test]
    fn condition_waits_check_lock_writes_on_release_and_resume() {
        for srw in [false, true] {
            for executable in [false, true] {
                let mut vm = crate::tests::vm(&[0xc3]);
                let lock = if executable {
                    vm.image.entry + 64
                } else {
                    vm.image.stack - 512
                };
                let cv = vm.image.stack - 256;
                let mut acquire = |name: &str| {
                    vm.cpu.gpr[4] = vm.image.stack;
                    vm.cpu.gpr[1] = lock;
                    vm.sys
                        .call(name, &mut vm.cpu, &mut vm.image, false, &[])
                        .unwrap();
                };
                let wait = if srw {
                    acquire("kernel32.dll!AcquireSRWLockExclusive");
                    "kernel32.dll!SleepConditionVariableSRW"
                } else {
                    acquire("kernel32.dll!InitializeCriticalSection");
                    acquire("kernel32.dll!EnterCriticalSection");
                    "kernel32.dll!SleepConditionVariableCS"
                };
                vm.image.imports.insert(crate::pe::IMPORTS, wait.into());
                vm.enable_profile();
                vm.cpu.gpr[1] = cv;
                vm.cpu.gpr[2] = lock;
                vm.cpu.gpr[8] = 0;
                vm.cpu.gpr[9] = 0;
                assert_eq!(vm.invoke(crate::pe::IMPORTS), Ok(0));
                assert_eq!(vm.image.read64(vm.image.teb + 0x68).unwrap() as u32, 1460);
                let slot = if srw { lock } else { lock + 16 };
                assert_eq!(vm.image.read64(slot), Ok(1));
            }
        }
    }

    #[test]
    fn recycling_aligned_allocations_invalidates_executable_padding() {
        use crate::pe::IMPORTS;
        let alignment = 16384;
        for realloc in [false, true] {
            let mut vm = crate::tests::vm(&[0xc3]);
            vm.tier2 = None; // Inspect the baseline dispatch table.
            for (i, name) in [
                "malloc",
                "_aligned_malloc",
                "_aligned_free",
                "_aligned_realloc",
            ]
            .into_iter()
            .enumerate()
            {
                vm.image.imports.insert(
                    IMPORTS + 16 * i as u64,
                    format!("api-ms-win-crt-heap-l1-1-0.dll!{name}").into(),
                );
            }
            let initial = vm.image.process_heap() + 16;
            vm.cpu.gpr[1] =
                (initial + 8192).next_multiple_of(alignment) - initial - 8192 + alignment;
            let old = vm.invoke(IMPORTS).unwrap();
            vm.image.put64(old, 123).unwrap();
            vm.cpu.gpr[1] = 16;
            vm.cpu.gpr[2] = alignment;
            let addr = vm.invoke(IMPORTS + 16).unwrap();
            assert_eq!(vm.sys.aligned_backing(addr), Some((addr - 8192, alignment)));
            let code = if realloc { addr + 4096 } else { addr - 4096 };
            vm.cpu.gpr[4] = vm.image.stack;
            vm.cpu.gpr[1] = code;
            vm.cpu.gpr[2] = 8;
            vm.cpu.gpr[8] = 0x40;
            vm.cpu.gpr[9] = vm.image.stack - 512;
            vm.sys
                .call(
                    "kernel32.dll!VirtualProtect",
                    &mut vm.cpu,
                    &mut vm.image,
                    false,
                    &[],
                )
                .unwrap();
            assert_eq!(vm.cpu.gpr[0], 1);
            vm.image.put64(code, 0x0000_c300_0000_2ab8).unwrap();
            assert_eq!(vm.invoke(code), Ok(42));
            vm.enable_profile();
            vm.cpu.gpr[1] = addr;
            assert_eq!(vm.invoke(IMPORTS + 32), Ok(0));
            let slot = super::Dispatch::index(code);
            assert_eq!(vm.table.links[slot].target(), Some(code));
            let next = if realloc {
                vm.cpu.gpr[1] = old;
                vm.cpu.gpr[2] = 16;
                vm.cpu.gpr[8] = alignment;
                vm.invoke(IMPORTS + 48)
            } else {
                vm.cpu.gpr[1] = 16;
                vm.cpu.gpr[2] = alignment;
                vm.invoke(IMPORTS + 16)
            };
            assert_eq!(next, Ok(addr));
            assert_eq!(vm.image.read64(addr), Ok(if realloc { 123 } else { 0 }));
            assert_eq!(vm.image.read64(code), Ok(0));
            assert_eq!(vm.table.links[slot].target(), None);
            assert!(!vm.table.secondary_hit(code));
        }
    }

    #[test]
    fn recycling_an_executable_heap_block_invalidates_its_link() {
        let mut vm = crate::tests::vm(&[
            0xb9, 16, 0, 0, 0, 0x48, 0xb8, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xd0, 0xc3,
        ]);
        vm.enable_profile();
        vm.image
            .imports
            .insert(crate::pe::IMPORTS, "msvcrt.dll!malloc".into());
        let addr = vm.run().unwrap();
        vm.cpu.gpr[4] = vm.image.stack;
        vm.cpu.gpr[1] = addr;
        vm.cpu.gpr[2] = 16;
        vm.cpu.gpr[8] = 0x40;
        vm.cpu.gpr[9] = vm.image.stack - 512;
        vm.sys
            .call(
                "kernel32.dll!VirtualProtect",
                &mut vm.cpu,
                &mut vm.image,
                false,
                &[],
            )
            .unwrap();
        assert_eq!(vm.cpu.gpr[0], 1);
        vm.image.put64(addr, 0x0000_c300_0000_2ab8).unwrap();
        assert_eq!(vm.invoke(addr), Ok(42));
        let slot = super::Dispatch::index(addr);
        assert_eq!(vm.table.links[slot].target(), Some(addr));
        vm.cpu.gpr[4] = vm.image.stack;
        vm.cpu.gpr[1] = addr;
        vm.sys
            .call("msvcrt.dll!free", &mut vm.cpu, &mut vm.image, false, &[])
            .unwrap();
        assert_eq!(vm.invoke(vm.image.entry), Ok(addr));
        assert_eq!(vm.image.read64(addr), Ok(0));
        assert_ne!(vm.table.links[slot].target(), Some(addr));
        assert!(!vm.table.secondary_hit(addr));
    }
}

#[test]
fn shared_translations_have_no_eviction_queue() {
    let mut vm = crate::tests::vm(&[0xc3]);
    let page = vm.pages.publish(&[0xd65f03c0]).unwrap();
    let block = || Block {
        mixed: Default::default(),
        code: page.entry(0),
        bytes: Box::new([0xc3]),
        count: 1,
        slots: 1,
    };
    vm.install_block(1, block());
    assert_eq!(vm.order.len(), 1);
    vm.share_translations();
    vm.install_block(2, block());
    assert_eq!(vm.order.capacity(), 0);
    assert_eq!(vm.cache.len(), 2);
}
