use super::*;

impl Vm<'_> {
    pub(in crate::vm) fn finish_call_stats(&mut self) {
        // Headless PE probes and embedded runs have no Present boundary.
        if self
            .sys
            .load
            .as_ref()
            .is_some_and(|l| !l.calls.active && !l.calls.imports.is_empty())
        {
            self.close_calls(0, self.blocks);
        }
    }

    pub(super) fn close_calls(&mut self, api: u8, count: u64) {
        let Some(load) = self.sys.load.as_mut() else {
            return;
        };
        let mut calls = std::mem::take(&mut load.calls);
        if calls.active || api == 0 {
            let mut totals = [0u64; 2];
            let mut rows = std::collections::BTreeMap::<(u32, String), [u64; 2]>::new();
            for ((tid, target), hits) in calls.imports.drain() {
                // A redirected CRT call may target the actual DLL address.
                let ip = if target < crate::pe::IMPORTS {
                    self.sys
                        .libraries
                        .redirects
                        .iter()
                        .position(|&v| v == target)
                        .map_or(target, |i| crate::pe::IMPORTS + 16 * i as u64)
                } else {
                    target
                };
                let name = self
                    .image
                    .imports
                    .get(&ip)
                    .or_else(|| self.sys.functions.get(&ip))
                    .map_or_else(|| format!("unknown+{target:#x}"), |s| token(s));
                let entry = rows.entry((tid, name)).or_default();
                for i in 0..2 {
                    entry[i] += hits[i];
                    totals[i] += hits[i];
                }
            }
            let [fast, dispatcher] = totals;
            let sleep = calls.sleeps.values().sum::<u64>();
            eprintln!(
                "compat imports{api} count={count} fast={fast} dispatcher={dispatcher} sleep={sleep}"
            );
            for ((tid, name), [fast, dispatcher]) in rows {
                eprintln!(
                    "compat import_calls{api} count={count} tid={tid} fast={fast} dispatcher={dispatcher} name={name}"
                );
            }
            for ((tid, pc, op, ms), n) in calls.sleeps.drain() {
                let caller = self
                    .sys
                    .module_site(&self.image, pc)
                    .map_or_else(|| format!("{pc:#x}"), |s| token(&s.0));
                eprintln!(
                    "compat sleep_calls{api} count={count} tid={tid} caller={caller} op={op} ms={ms} n={n}"
                );
            }
        }
        // Discard startup on the first Present. Do not mix it with the
        // first measured frame, or with an independent headless invocation.
        calls.imports.clear();
        calls.sleeps.clear();
        calls.active = api != 0;
        self.sys.load.as_mut().unwrap().calls = calls;
    }
}

// Keep guest-controlled names on one line and out of the numeric fields.
fn token(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for byte in name.bytes() {
        if byte.is_ascii_graphic() && !matches!(byte, b'%' | b'=') {
            out.push(byte as char);
        } else {
            write!(out, "%{byte:02X}").unwrap();
        }
    }
    out
}
