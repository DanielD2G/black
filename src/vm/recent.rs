mod null;
use super::*;

#[derive(Default)]
pub(crate) struct History {
    pub(super) calls: [(u64, u32); 32],
    slots: [Option<Slot>; 32],
    workers: [Option<Worker>; 32],
}

struct Worker {
    tid: u32,
    parent: u32,
    caller: u64,
    entry: u64,
    argument: bool,
    preserved: Option<bool>,
}

struct Slot {
    caller: u64,
    index: u32,
    value: bool,
}

impl History {
    pub(super) fn record(&mut self, call: u64, ip: u64, tid: u32) {
        let pos = call as usize & 31;
        self.calls[pos] = (ip, tid);
        self.slots[pos] = None;
    }

    pub(super) fn storage(&mut self, call: u64, op: Option<&str>, caller: u64, cpu: &Cpu) {
        let value = match op {
            Some("FlsGetValue" | "FlsGetValue2" | "TlsGetValue" | "TlsGetValue2") => cpu.gpr[0],
            Some("FlsSetValue" | "TlsSetValue") if cpu.gpr[0] != 0 => cpu.gpr[2],
            _ => return,
        };
        self.slots[call as usize & 31] = Some(Slot {
            caller,
            index: cpu.gpr[1] as u32,
            value: value != 0,
        });
    }

    pub(super) fn spawn(&mut self, tid: u32, parent: u32, caller: u64, entry: u64, argument: bool) {
        self.workers[tid as usize & 31] = Some(Worker {
            tid,
            parent,
            caller,
            entry,
            argument,
            preserved: None,
        });
    }

    pub(super) fn started(&mut self, tid: u32, preserved: bool) {
        if let Some(worker) = &mut self.workers[tid as usize & 31]
            && worker.tid == tid
        {
            worker.preserved = Some(preserved);
        }
    }
}

fn class(nonzero: bool) -> &'static str {
    if nonzero { "nonnull" } else { "null" }
}

impl Vm<'_> {
    pub(crate) fn report_calls(&self) {
        let Some(history) = &self.recent else { return };
        let site = |ip| {
            self.sys
                .fault_site(&self.image, ip)
                .unwrap_or_else(|| "unknown".into())
        };
        if self.image.code(self.ip).is_ok()
            && let Some(current) = self.sys.fault_site(&self.image, self.ip)
        {
            eprintln!("compat instruction site={current}");
        }
        if (self.image.imports.contains_key(&self.ip) || self.sys.functions.contains_key(&self.ip))
            && let Ok(ip) = self.image.read64(self.cpu.gpr[4])
            && let Some(caller) = self.sys.fault_site(&self.image, ip)
        {
            eprintln!("compat caller site={caller}");
            let imports =
                crate::arm::inspect::following_imports(&self.image, &self.sys.functions, ip);
            for name in imports.reachable {
                eprintln!("compat reachable_import={name}");
            }
            for name in imports.callees {
                eprintln!("compat callee_import={name}");
            }
        }
        if let Some(origin) = self.null_origin() {
            eprintln!(
                "compat null source={} site={} entry={} copies={}{}",
                origin.kind,
                site(origin.site),
                site(origin.entry),
                origin.copies,
                origin.detail,
            );
        }
        let tid = self.image.tid;
        if let Some(worker) = &history.workers[tid as usize & 31]
            && worker.tid == tid
        {
            let state = match worker.preserved {
                None => "starting",
                Some(true) => "preserved",
                Some(false) => "changed",
            };
            eprintln!(
                "compat worker tid={tid} parent={} entry={} caller={} argument={} rcx={state}",
                worker.parent,
                site(worker.entry),
                site(worker.caller),
                class(worker.argument)
            );
        }
        for n in self.calls.saturating_sub(32)..self.calls {
            let pos = n as usize & 31;
            let (ip, tid) = history.calls[pos];
            if let Some(name) = self
                .image
                .imports
                .get(&ip)
                .or_else(|| self.sys.functions.get(&ip))
            {
                if let Some(slot) = &history.slots[pos] {
                    eprintln!(
                        "call {name} tid={tid} caller={} slot={} value={}",
                        site(slot.caller),
                        slot.index,
                        class(slot.value)
                    );
                } else {
                    eprintln!("call {name} tid={tid}");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pe::IMPORTS;

    #[test]
    fn worker_preserves_argument_and_reads_own_fls_after_yield() {
        let mut code = vec![
            0x53, 0x48, 0x83, 0xec, 32, // push rbx; sub rsp,32
            0x48, 0x89, 0xcb, // mov rbx,rcx
            0x8b, 0x0b, 0xff, 0x53, 8, // FlsGetValue
            0x48, 0x89, 0x43, 32, 0x8b, 0x0b, 0x48, 0x89, 0xda, 0xff, 0x53,
            16, // FlsSetValue(slot,rbx)
            0xff, 0x53, 24, // SwitchToThread
            0x8b, 0x0b, 0xff, 0x53, 8, // FlsGetValue
            0x48, 0x89, 0x43, 40, 0x65, 0x48, 0x8b, 0x0c, 0x25, 0x58, 0, 0,
            0, // mov rcx,gs:[58h]
            0x48, 0x8b, 0x09, 0x48, 0x8b, 0x01, 0x48, 0x89, 0x43, 48, 0x48, 0x83, 0xc4, 32, 0x5b,
            0xc3,
        ];
        let tls = code.len() as u64;
        code.extend_from_slice(&[0x31, 0xc9, 0xc3]); // TLS callback clobbering RCX
        let mut vm = crate::tests::vm(&code);
        vm.image.tls.push(vm.image.entry + tls);
        vm.image.tls_template = 0x12345678u64.to_le_bytes().to_vec();
        vm.image.tls_size = 8;
        vm.recent = Some(Box::default());
        for (i, name) in [
            "api-ms-win-core-fibers-l1-1-0.dll!FlsGetValue",
            "api-ms-win-core-fibers-l1-1-0.dll!FlsSetValue",
            "api-ms-win-core-processthreads-l1-1-0.dll!SwitchToThread",
            "api-ms-win-core-processthreads-l1-1-0.dll!CreateThread",
            "api-ms-win-core-fibers-l1-1-0.dll!FlsAlloc",
            "api-ms-win-core-synch-l1-1-0.dll!WaitForSingleObject",
        ]
        .into_iter()
        .enumerate()
        {
            vm.image
                .imports
                .insert(IMPORTS + i as u64 * 16, name.into());
        }
        let slot = vm.invoke(IMPORTS + 64).unwrap();
        let p = vm.image.stack - 1024;
        for (i, arg) in [slot, IMPORTS, IMPORTS + 16, IMPORTS + 32, u64::MAX]
            .into_iter()
            .enumerate()
        {
            vm.image.put64(p + i as u64 * 8, arg).unwrap();
        }
        vm.cpu.gpr[1] = slot;
        vm.cpu.gpr[2] = p + 64;
        assert_eq!(vm.invoke(IMPORTS + 16), Ok(1));
        vm.cpu.gpr[1] = 0;
        vm.cpu.gpr[2] = 0;
        vm.cpu.gpr[8] = vm.image.entry;
        vm.cpu.gpr[9] = p;
        let worker = vm.invoke(IMPORTS + 48).unwrap();
        vm.cpu.gpr[1] = slot;
        assert_eq!(vm.invoke(IMPORTS), Ok(p + 64));
        vm.cpu.gpr[1] = worker;
        vm.cpu.gpr[2] = u32::MAX as u64;
        assert_eq!(vm.invoke(IMPORTS + 80), Ok(0));
        assert_eq!(vm.image.read64(p + 32), Ok(0));
        assert_eq!(vm.image.read64(p + 40), Ok(p));
        assert_eq!(vm.image.read64(p + 48), Ok(0x12345678));
        let history = vm.recent.unwrap();
        let worker = history.workers[2].as_ref().unwrap();
        assert_eq!(worker.parent, 1);
        assert!(worker.argument);
        assert_eq!(worker.preserved, Some(true));
        let slots: Vec<_> = history
            .calls
            .iter()
            .zip(history.slots)
            .filter_map(|(&(_, tid), s)| {
                let s = s?;
                (tid == 2).then_some((s.index as u64, s.value))
            })
            .collect();
        assert_eq!(slots, [(slot, false), (slot, true), (slot, true)]);
    }

    #[test]
    fn reused_history_entries_drop_previous_metadata() {
        let mut history = History::default();
        history.record(1, IMPORTS, 1);
        history.storage(1, Some("TlsGetValue"), RETURN, &Cpu::default());
        assert!(history.slots[1].is_some());
        history.record(33, IMPORTS + 16, 2);
        assert!(history.slots[1].is_none());
    }
}
