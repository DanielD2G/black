use super::{ConditionOp, LockOp};
use crate::{
    pe::{Image, Result},
    win::System,
};
use std::rc::Rc;

mod kind;
pub(super) use kind::{Kind, Own};

const SLOTS: usize = 64;

#[derive(Clone, Copy)]
pub(super) enum Route {
    Unbound,
    VulkanImport,
    XInput(crate::win::xinput::Operation),
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    D3d12(crate::win::d3d12::Method),
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    D3d11(crate::win::d3d11::Method),
    Strlen,
    ThreadId,
    ReadFile,
    Sleep,
    SleepEx,
    SwitchToThread,
    KeyState(bool),
    CreateSync,
    PostCompletion,
    Close,
    GetTls,
    GetTls2,
    SetTls,
    Lock(LockOp),
    Condition(ConditionOp),
    Other,
}

impl Route {
    pub(super) fn recording(self) -> bool {
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        if matches!(self, Self::D3d12(_) | Self::D3d11(_)) {
            return true;
        }
        false
    }

    #[inline]
    pub(super) fn count(
        self,
        ip: u64,
        image: &Image,
        cpu: &crate::native::Cpu,
        load: &mut crate::win::load::Load,
    ) {
        let calls = &mut load.calls;
        calls.entered += 1;
        calls.imports.entry((image.tid, ip)).or_default()[1] += 1;
        let (op, ms) = match self {
            Self::SwitchToThread => ("SwitchToThread", 0),
            Self::Sleep => ("Sleep", cpu.gpr[1] as u32),
            Self::SleepEx => ("SleepEx", cpu.gpr[1] as u32),
            Self::Condition(ConditionOp::SleepCs) => {
                ("SleepConditionVariableCS", cpu.gpr[8] as u32)
            }
            Self::Condition(ConditionOp::SleepSrw) => {
                ("SleepConditionVariableSRW", cpu.gpr[8] as u32)
            }
            Self::Condition(ConditionOp::WaitAddress) => ("WaitOnAddress", cpu.gpr[9] as u32),
            _ => return,
        };
        let pc = image.read64(cpu.gpr[4]).unwrap_or(0);
        *calls.sleeps.entry((image.tid, pc, op, ms)).or_default() += 1;
    }

    fn parse(name: &str) -> Self {
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        if let Some(method) = name
            .strip_prefix("d3d12.dll!")
            .and_then(crate::win::d3d12::Method::parse)
        {
            return Self::D3d12(method);
        }
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        if let Some(method) = name
            .strip_prefix("d3d11.dll!")
            .and_then(crate::win::d3d11::Method::parse)
        {
            return Self::D3d11(method);
        }
        if let Some(op) = crate::win::xinput::Operation::parse(name) {
            return Self::XInput(op);
        }
        match name {
            "user32.dll!GetKeyState" => return Self::KeyState(false),
            "user32.dll!GetAsyncKeyState" => return Self::KeyState(true),
            _ => {}
        }
        if matches!(
            name,
            "msvcrt.dll!strlen"
                | "ucrtbase.dll!strlen"
                | "vcruntime140.dll!strlen"
                | "api-ms-win-crt-string-l1-1-0.dll!strlen"
        ) {
            return Self::Strlen;
        }
        let kernel = name
            .strip_prefix("kernel32.dll!")
            .or_else(|| name.strip_prefix("kernelbase.dll!"))
            .or_else(|| {
                name.strip_prefix("api-ms-win-")?;
                let (dll, op) = name.split_once('!')?;
                (crate::win::api_set_host(dll) == "kernelbase.dll").then_some(op)
            });
        match kernel {
            Some("ReadFile") => Self::ReadFile,
            Some("GetCurrentThreadId") => Self::ThreadId,
            Some("Sleep") => Self::Sleep,
            Some("SleepEx") => Self::SleepEx,
            Some("SwitchToThread") => Self::SwitchToThread,
            Some(
                "CreateSemaphoreA" | "CreateSemaphoreW" | "CreateSemaphoreExA"
                | "CreateSemaphoreExW" | "CreateEventA" | "CreateEventW" | "CreateEventExA"
                | "CreateEventExW",
            ) => Self::CreateSync,
            Some("PostQueuedCompletionStatus") => Self::PostCompletion,
            Some("CloseHandle") => Self::Close,
            Some("TlsGetValue") => Self::GetTls,
            Some("TlsGetValue2") => Self::GetTls2,
            Some("TlsSetValue") => Self::SetTls,
            Some(op) => LockOp::parse(op)
                .map(Self::Lock)
                .or_else(|| ConditionOp::parse(op).map(Self::Condition))
                .unwrap_or(Self::Other),
            None => Self::Other,
        }
    }
}

struct Entry {
    ip: u64,
    name: Rc<str>,
    route: Route,
    kind: Kind,
}

pub(super) struct Cache {
    hot: Box<[[Option<Entry>; 2]; SLOTS]>,
    // A busy context can cycle through more than two COM slots with
    // identical cache indices. Never decode evicted names a second time.
    evicted: crate::hash::Numbers<u64, Entry>,
}

impl Default for Cache {
    fn default() -> Self {
        Self {
            hot: Box::new(std::array::from_fn(|_| [None, None])),
            evicted: Default::default(),
        }
    }
}

impl Cache {
    fn slot(ip: u64) -> usize {
        ((ip >> 4) ^ (ip >> 11) ^ (ip >> 44)) as usize & (SLOTS - 1)
    }

    // Names are append-only within an invocation. The caller can edit the image between runs.
    pub(super) fn clear(&mut self) {
        self.hot.fill_with(|| [None, None]);
        self.evicted.clear();
    }

    #[cfg(any(target_os = "android", black_mac_vulkan))]
    pub(super) fn cached(&self, ip: u64) -> Option<(&str, Route)> {
        let index = Self::slot(ip);
        self.hot[index]
            .iter()
            .flatten()
            .find(|entry| entry.ip == ip)
            .map(|entry| (entry.name.as_ref(), entry.route))
    }

    #[inline]
    pub(super) fn resolve(
        &mut self,
        ip: u64,
        image: &Image,
        sys: &System,
    ) -> Result<(&Rc<str>, Route, Kind)> {
        let index = Self::slot(ip);
        let slots = &mut self.hot[index];
        if let Some(hit) = slots
            .iter()
            .position(|slot| slot.as_ref().is_some_and(|entry| entry.ip == ip))
        {
            let entry = slots[hit].as_ref().unwrap();
            return Ok((&entry.name, entry.route, entry.kind));
        }
        let next = if let Some(entry) = self.evicted.remove(&ip) {
            entry
        } else {
            let import = image.imports.get(&ip);
            let name = import
                .or_else(|| sys.functions.get(&ip))
                .ok_or("invalid import address")?;
            Entry {
                ip,
                name: name.clone(),
                route: if import.is_some() && !System::builtin_import(name) {
                    Route::Unbound
                } else if import.is_some() && name.starts_with("vulkan-1.dll!") {
                    Route::VulkanImport
                } else {
                    Route::parse(name)
                },
                kind: Kind::parse(name),
            }
        };
        if let Some(old) = slots[1].take() {
            self.evicted.insert(old.ip, old);
        }
        slots[1] = slots[0].take();
        let entry = slots[0].insert(next);
        Ok((&entry.name, entry.route, entry.kind))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pe::{IMPORTS, RETURN};

    #[test]
    fn routes_distinguish_modules_aliases_and_exact_symbols() {
        assert!(matches!(
            Route::parse("api-ms-win-core-synch-l1-2-0.dll!WakeByAddressAll"),
            Route::Condition(ConditionOp::Wake {
                all: true,
                by_address: true
            })
        ));
        assert!(matches!(
            Route::parse("kernelbase.dll!TryAcquireSRWLockShared"),
            Route::Lock(LockOp::TryAcquire { shared: true })
        ));
        assert!(matches!(
            Route::parse("kernel32.dll!TlsGetValue2"),
            Route::GetTls2
        ));
        assert!(matches!(
            Route::parse("vcruntime140.dll!strlen"),
            Route::Strlen
        ));
        assert!(matches!(
            Route::parse("api-ms-win-core-synch-l1-2-0.dll!CreateEventW"),
            Route::CreateSync
        ));
        assert!(matches!(
            Route::parse("kernel32.dll!PostQueuedCompletionStatus"),
            Route::PostCompletion
        ));
        assert!(matches!(
            Route::parse("kernelbase.dll!CloseHandle"),
            Route::Close
        ));
        assert!(matches!(
            Route::parse("user32.dll!GetAsyncKeyState"),
            Route::KeyState(true)
        ));
        assert!(matches!(
            Route::parse("xinput1_4.dll!XInputGetState"),
            Route::XInput(crate::win::xinput::Operation::State)
        ));
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        assert!(matches!(
            Route::parse("d3d12.dll!OMSetStencilRef"),
            Route::D3d12(crate::win::d3d12::Method::OMSetStencilRef)
        ));
        for symbol in [
            "d3d12.dllx!OMSetStencilRef",
            "d3d12.dll",
            "api-ms-win-core-com-l1-1-0.dll!EnterCriticalSection",
            "kernelbase.dll!GetCurrentThreadIdA",
            "kernel32.dll!GetAsyncKeyState",
            "kernel32.dll!CreateSemaphore",
            "kernelbase.dll!PostQueuedCompletionStatusEx",
            "user32.dll!PostQueuedCompletionStatus",
            "user32.dll!CloseHandle",
            "user32.dll!GetKeyStateEx",
            "xinput1_5.dll!XInputGetState",
            "other.dll!TlsGetValue",
            "kernel32.dll!strlen",
            "ucrtbase.dll!strlenX",
        ] {
            assert!(matches!(Route::parse(symbol), Route::Other), "{symbol}");
        }
    }

    #[test]
    fn posting_completion_preserves_opaque_values_and_reports_invalid_handles() {
        for trace in [false, true] {
            let mut v = crate::tests::vm(&[0xc3]);
            v.api_trace = trace;
            for (i, symbol) in [
                "kernel32.dll!CreateIoCompletionPort",
                "kernelbase.dll!PostQueuedCompletionStatus",
                "kernel32.dll!GetQueuedCompletionStatus",
            ]
            .into_iter()
            .enumerate()
            {
                v.image
                    .imports
                    .insert(IMPORTS + 16 * i as u64, symbol.into());
            }
            let out = v.image.stack - 256;
            v.image.put64(v.image.stack + 40, 0).unwrap();
            let mut call = |index: u64, args: [u64; 4]| {
                for (reg, value) in [1, 2, 8, 9].into_iter().zip(args) {
                    v.cpu.gpr[reg] = value;
                }
                let result = v.invoke(IMPORTS + 16 * index).unwrap();
                assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
                (result, v.image.read64(v.image.teb + 0x68).unwrap() as u32)
            };
            let port = call(0, [u64::MAX, 0, 0, 1]).0;
            assert_ne!(port, 0);
            assert_eq!(call(1, [0, 1, 2, 3]), (0, 6));
            assert_eq!(call(1, [port, 42, u64::MAX - 1, u64::MAX]), (1, 6));
            assert_eq!(call(2, [port, out, out + 8, out + 16]).0, 1);
            assert_eq!(v.image.read64(out).unwrap() as u32, 42);
            assert_eq!(v.image.read64(out + 8), Ok(u64::MAX - 1));
            assert_eq!(v.image.read64(out + 16), Ok(u64::MAX));
        }
    }

    #[test]
    fn sync_and_key_routes_match_generic_calls_on_errors_and_state_changes() {
        for trace in [false, true] {
            let mut vm = crate::tests::vm(&[0xc3]);
            vm.api_trace = trace;
            for (i, name) in [
                "kernelbase.dll!CreateSemaphoreExW",
                "kernel32.dll!SetHandleInformation",
                "kernel32.dll!CloseHandle",
                "user32.dll!keybd_event",
                "user32.dll!GetAsyncKeyState",
                "user32.dll!GetKeyState",
                "user32.dll!SetKeyboardState",
            ]
            .into_iter()
            .enumerate()
            {
                vm.image
                    .imports
                    .insert(IMPORTS + 16 * i as u64, name.into());
            }
            let last = vm.image.teb + 0x68;
            let keys = vm.image.stack - 512;
            let offset = vm.image.writable(keys, 256).unwrap();
            vm.image.mem[offset..offset + 256].fill(0);
            vm.image.mem[offset + 65] = 0x80;
            vm.image.put64(vm.image.stack + 40, 0).unwrap();
            vm.image.put64(vm.image.stack + 48, 0x1f0003).unwrap();
            let mut call = |index: u64, args: [u64; 4]| {
                for (reg, arg) in [1, 2, 8, 9].into_iter().zip(args) {
                    vm.cpu.gpr[reg] = arg;
                }
                let status = vm.invoke(IMPORTS + 16 * index).unwrap();
                assert_eq!(vm.cpu.gpr[4], vm.image.stack + 8);
                (status, vm.image.read64(last).unwrap() as u32)
            };
            assert_eq!(call(0, [0, 2, 1, 0]), (0, 87));
            let h = call(0, [0, 0, 1, 0]).0;
            assert_ne!(h, 0);
            assert_eq!(call(1, [h, 2, 2, 0]).0, 1);
            assert_eq!(call(2, [h, 0, 0, 0]), (0, 5));
            assert_eq!(call(1, [h, 2, 0, 0]).0, 1);
            assert_eq!(call(2, [h, 0, 0, 0]).0, 1);
            assert_eq!(call(2, [h, 0, 0, 0]), (0, 6));
            call(3, [65, 30, 0, 0]);
            assert_eq!(call(4, [65, 0, 0, 0]).0, 0x8001);
            assert_eq!(call(4, [65, 0, 0, 0]).0, 0x8000);
            assert_eq!(call(5, [65, 0, 0, 0]).0, 0);
            assert_eq!(call(6, [keys, 0, 0, 0]).0, 1);
            assert_eq!(call(5, [65, 0, 0, 0]).0, 0xff80);
            call(3, [65, 30, 2, 0]);
            assert_eq!(call(4, [65, 0, 0, 0]).0, 0);
        }
    }

    #[test]
    fn sleep_counters_keep_timeout_and_caller_on_cache_hits() {
        let mut vm = crate::tests::vm(&[0xc3]);
        let mut cache = Cache::default();
        let mut load = crate::win::load::Load::new();
        vm.cpu.gpr[4] = vm.image.stack;
        vm.image.put64(vm.image.stack, 0x1234).unwrap();
        vm.cpu.gpr[1] = 0x1_0000_0001;
        vm.cpu.gpr[8] = 99;
        vm.cpu.gpr[9] = 0xffff_ffff;
        for (i, (op, ms)) in [
            ("Sleep", 1),
            ("SleepEx", 1),
            ("SwitchToThread", 0),
            ("SleepConditionVariableCS", 99),
            ("SleepConditionVariableSRW", 99),
            ("WaitOnAddress", u32::MAX),
        ]
        .into_iter()
        .enumerate()
        {
            let ip = IMPORTS + 16 * i as u64;
            vm.image
                .imports
                .insert(ip, format!("kernel32.dll!{op}").into());
            for _ in 0..2 {
                let (_, route, _) = cache.resolve(ip, &vm.image, &vm.sys).unwrap();
                route.count(ip, &vm.image, &vm.cpu, &mut load);
            }
            let calls = &mut load.calls;
            calls.fast(vm.image.tid, ip, 3);
            assert_eq!(calls.entered, (i as u64 + 1) * 5);
            assert_eq!(calls.imports[&(vm.image.tid, ip)], [3, 2]);
            assert_eq!(calls.sleeps[&(vm.image.tid, 0x1234, op, ms)], 2);
        }
    }

    #[test]
    fn cached_routes_track_their_names_across_eviction_and_clear() {
        let mut vm = crate::tests::vm(&[0xc3]);
        let mut cache = Cache::default();
        let a = IMPORTS;
        let b = a + (1 << 20);
        let c = a + (1 << 21);
        vm.image
            .imports
            .insert(a, "kernel32.dll!EnterCriticalSection".into());
        vm.image
            .imports
            .insert(b, "kernel32.dll!LeaveCriticalSection".into());
        vm.sys
            .functions
            .insert(c, "kernelbase.dll!TlsGetValue".into());
        for ip in [a, b, a, c, b, c, a] {
            let (name, route, _) = cache.resolve(ip, &vm.image, &vm.sys).unwrap();
            assert!(matches!(
                (name.as_ref(), route),
                (
                    "kernel32.dll!EnterCriticalSection",
                    Route::Lock(LockOp::Enter)
                ) | (
                    "kernel32.dll!LeaveCriticalSection",
                    Route::Lock(LockOp::Leave)
                ) | ("kernelbase.dll!TlsGetValue", Route::GetTls)
            ));
        }
        assert_eq!(cache.evicted.len(), 1);
        cache.clear();
        assert!(cache.evicted.is_empty());
        vm.image
            .imports
            .insert(a, "plugin.dll!EnterCriticalSection".into());
        assert!(matches!(
            cache.resolve(a, &vm.image, &vm.sys).unwrap().1,
            Route::Unbound
        ));
    }

    #[test]
    fn collisions_use_the_full_address_and_do_not_cache_misses() {
        let mut vm = crate::tests::vm(&[0xc3]);
        let mut cache = Cache::default();
        let a = IMPORTS + 16;
        let b = IMPORTS + 128 * 16;
        let c = a + 8;
        let dynamic = 0xffff_1000_0000_0000;
        for (ip, op) in [(a, "A"), (b, "B"), (c, "C")] {
            vm.image.imports.insert(ip, op.into());
        }
        assert!(matches!(
            cache.resolve(dynamic, &vm.image, &vm.sys),
            Err(message) if message == "invalid import address"
        ));
        vm.sys.functions.insert(dynamic, "dynamic".into());
        for ip in [a, b, a, dynamic, b, dynamic, c, a, c, b] {
            let expected = vm
                .image
                .imports
                .get(&ip)
                .or_else(|| vm.sys.functions.get(&ip))
                .unwrap();
            assert!(Rc::ptr_eq(
                cache.resolve(ip, &vm.image, &vm.sys).unwrap().0,
                expected
            ));
            assert!(cache.resolve(ip + 1, &vm.image, &vm.sys).is_err());
        }
        cache.clear();
        for name in vm.image.imports.values().chain(vm.sys.functions.values()) {
            assert_eq!(Rc::strong_count(name), 1);
        }
    }

    #[test]
    fn warm_names_never_override_redirects_or_cache_return_values() {
        let mut vm = crate::tests::vm(&[0xb8, 77, 0, 0, 0, 0xc3]);
        vm.depth = 1;
        vm.image
            .imports
            .insert(IMPORTS, "kernel32.dll!GetCurrentThreadId".into());
        assert_eq!(vm.invoke(IMPORTS), Ok(1));
        let run = |vm: &mut crate::vm::Vm<'_>| {
            vm.ip = IMPORTS;
            vm.cpu.gpr[4] = vm.image.stack;
            vm.image.put64(vm.image.stack, RETURN).unwrap();
            vm.dispatch()
        };
        vm.image.tid = 17;
        assert_eq!(run(&mut vm), Ok(17));
        let calls = vm.calls;
        vm.sys.libraries.redirects = vec![vm.image.entry].into();
        assert_eq!(run(&mut vm), Ok(77));
        assert_eq!(vm.calls, calls);
        vm.sys.libraries.redirects = Default::default();
        assert_eq!(run(&mut vm), Ok(17));
        vm.image
            .imports
            .insert(IMPORTS, "kernel32.dll!GetCurrentThread".into());
        assert_eq!(vm.invoke(IMPORTS), Ok(u64::MAX - 1));
        vm.image.imports.remove(&IMPORTS);
        assert_eq!(vm.invoke(IMPORTS).unwrap_err(), "invalid import address");
    }
}

#[test]
fn repeated_read_only_queries_preserve_dispatch_limits_and_counters() {
    use crate::pe::IMPORTS;
    let mut code = vec![0x48, 0xbb]; // mov rbx, import
    code.extend(IMPORTS.to_le_bytes());
    code.extend([0xbf, 8, 0, 0, 0, 0xff, 0xd3, 0xff, 0xcf, 0x75, 0xfa, 0xc3]);
    for name in ["kernel32.dll!GetCurrentThreadId", "user32.dll!GetKeyState"] {
        for limit in 1..=32 {
            let run = |profile, baseline| {
                let mut v = crate::tests::vm(&code);
                if baseline {
                    v.tier2 = None;
                }
                v.image.permissions[1] = 0x20;
                v.image.imports.insert(IMPORTS, name.into());
                v.limit = limit;
                if profile {
                    v.enable_profile();
                }
                let result = v.run();
                if limit == 32 {
                    assert!(result.is_ok());
                    assert_eq!(v.calls, 8);
                }
                ((result, v.blocks, v.steps, v.calls, v.ip), v.returns)
            };
            let (native, exits) = run(false, true);
            let (traced, reference) = run(true, true);
            assert_eq!(native, traced, "{name} at {limit}");
            assert_eq!(run(false, false).0, traced, "{name} at {limit}");
            if name == "kernel32.dll!GetCurrentThreadId" {
                assert!(exits <= reference);
                if limit == 32 {
                    assert!(exits < reference);
                }
            } else {
                assert_eq!(exits, reference);
            }
        }
    }
}
