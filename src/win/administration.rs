// Guest token rights, the local service database and classic ETW registrations.
// All state belongs to System. None of these operations affect the host.
use super::*;

const QUERY: u32 = 8;
const ADJUST: u32 = 32;
const CHANGE_NOTIFY: u64 = 23;
const PRIVILEGES: &[&str] = &[
    "CreateToken",
    "AssignPrimaryToken",
    "LockMemory",
    "IncreaseQuota",
    "MachineAccount",
    "Tcb",
    "Security",
    "TakeOwnership",
    "LoadDriver",
    "SystemProfile",
    "Systemtime",
    "ProfileSingleProcess",
    "IncreaseBasePriority",
    "CreatePagefile",
    "CreatePermanent",
    "Backup",
    "Restore",
    "Shutdown",
    "Debug",
    "Audit",
    "SystemEnvironment",
    "ChangeNotify",
    "RemoteShutdown",
    "Undock",
    "SyncAgent",
    "EnableDelegation",
    "ManageVolume",
    "Impersonate",
    "CreateGlobal",
    "TrustedCredManAccess",
    "Relabel",
    "IncreaseWorkingSet",
    "TimeZone",
    "CreateSymbolicLink",
    "DelegateSessionUserImpersonate",
];

#[derive(Default)]
pub(super) struct State {
    query: u64,
    adjust: u64,
    notify_disabled: bool,
    notify_removed: bool,
    managers: BTreeSet<u64>,
    next: u64,
}

fn fail(img: &mut Image, code: u32) -> Result<u64> {
    set_error(img, code)?;
    Ok(0)
}

fn local(img: &Image, name: u64, wide: bool) -> bool {
    name == 0
        || string(img, name, wide).is_ok_and(|s| {
            s.is_empty() || s == "." || s.trim_start_matches(r"\\").eq_ignore_ascii_case("BLACK")
        })
}

impl System {
    pub(super) fn open_token(
        &mut self,
        img: &mut Image,
        process: u64,
        access: u32,
        out: u64,
    ) -> Result<u64> {
        if process != u64::MAX {
            return fail(img, 6);
        }
        if access & !(QUERY | ADJUST | 0x20000) != 0 {
            return fail(img, 5);
        }
        let index = self.process_tokens.trailing_ones();
        if index == 64 {
            return fail(img, 8);
        }
        if img.put64(out, 0xfe0000 + u64::from(index)).is_err() {
            return fail(img, 998);
        }
        let bit = 1 << index;
        self.process_tokens |= bit;
        let state = &mut self.administration;
        state.query &= !bit;
        state.adjust &= !bit;
        if access & QUERY != 0 {
            state.query |= bit;
        }
        if access & ADJUST != 0 {
            state.adjust |= bit;
        }
        Ok(1)
    }

    pub(super) fn token_query_denied(&self, token: u64) -> bool {
        self.has_process_token(token)
            && token != (-4i64) as u64
            && self.administration.query & (1 << (token - 0xfe0000)) == 0
    }

    pub(super) fn adjust_token(&mut self, img: &mut Image, cpu: &Cpu) -> Result<u64> {
        let (token, disable, new, cap) = (
            cpu.gpr[1],
            cpu.gpr[2] as u32 != 0,
            cpu.gpr[8],
            cpu.gpr[9] as u32,
        );
        if !self.has_process_token(token) {
            return fail(img, 6);
        }
        let prev = img.read64(cpu.gpr[4] + 40)?;
        let state = &mut self.administration;
        if token == (-4i64) as u64
            || state.adjust & (1 << (token - 0xfe0000)) == 0
            || (prev != 0 && state.query & (1 << (token - 0xfe0000)) == 0)
        {
            return fail(img, 5);
        }
        // The unprivileged player has only SeChangeNotifyPrivilege. Unknown
        // LUIDs yield TRUE with ERROR_NOT_ALL_ASSIGNED, even in a mixed request.
        let mut disabled = state.notify_disabled || disable;
        let mut removed = state.notify_removed;
        let mut missing = false;
        if !disable {
            let Ok(p) = img.offset(new, 4) else {
                return fail(img, 998);
            };
            let count = u32::from_le_bytes(img.mem[p..p + 4].try_into().unwrap()) as usize;
            if count > 65535 {
                return fail(img, 87);
            }
            let Ok(p) = img.offset(new, 4 + 12 * count) else {
                return fail(img, 998);
            };
            for item in img.mem[p + 4..p + 4 + 12 * count].as_chunks::<12>().0 {
                if u64::from_le_bytes(item[..8].try_into().unwrap()) != CHANGE_NOTIFY || removed {
                    missing = true;
                    continue;
                }
                let attrs = u32::from_le_bytes(item[8..].try_into().unwrap());
                removed = attrs & 4 != 0;
                disabled = attrs & 2 == 0;
            }
        }
        if prev != 0 {
            let changed = !removed && disabled != state.notify_disabled;
            let size = if changed { 16u32 } else { 4 };
            let len = img.read64(cpu.gpr[4] + 48)?;
            let Ok(p) = img.writable(len, 4) else {
                return fail(img, 998);
            };
            img.mem[p..p + 4].copy_from_slice(&size.to_le_bytes());
            if cap < size {
                return fail(img, 122);
            }
            let Ok(p) = img.writable(prev, size as usize) else {
                return fail(img, 998);
            };
            img.mem[p..p + 4].copy_from_slice(&u32::from(changed).to_le_bytes());
            if changed {
                img.mem[p + 4..p + 12].copy_from_slice(&CHANGE_NOTIFY.to_le_bytes());
                let attrs = if state.notify_disabled { 1u32 } else { 3 };
                img.mem[p + 12..p + 16].copy_from_slice(&attrs.to_le_bytes());
            }
        }
        state.notify_removed = removed;
        state.notify_disabled = disabled;
        set_error(img, if missing { 1300 } else { 0 })?;
        Ok(1)
    }

    pub(super) fn register_trace(&mut self, img: &mut Image, cpu: &Cpu) -> Result<u64> {
        let count = cpu.gpr[9] as u32 as usize;
        let list = img.read64(cpu.gpr[4] + 40)?;
        let out = img.read64(cpu.gpr[4] + 64)?;
        if self.event_sources.len() >= 1024 {
            return Ok(8);
        }
        let Ok(p) = img.offset(cpu.gpr[8], 16) else {
            return Ok(87);
        };
        let provider = img.mem[p..p + 16].try_into().unwrap();
        if count > 65535
            || (count != 0 && img.writable(list, count * 16).is_err())
            || img.writable(out, 8).is_err()
        {
            return Ok(87);
        }
        self.last_source += 1;
        let id = 0xed00_0000 + self.last_source;
        for i in 0..count {
            img.put64(list + (i * 16 + 8) as u64, id)?;
        }
        img.put64(out, id)?;
        self.event_sources.insert(id, provider);
        Ok(0)
    }
}

impl State {
    pub(super) fn call(
        &mut self,
        img: &mut Image,
        op: &str,
        a: u64,
        b: u64,
        c: u64,
    ) -> Result<u64> {
        let wide = op.ends_with('W');
        match op {
            "LookupPrivilegeValueA" | "LookupPrivilegeValueW" => {
                if !local(img, a, wide) {
                    return fail(img, 1722);
                }
                let Ok(name) = string(img, b, wide) else {
                    return fail(img, 1313);
                };
                let lower = name.to_ascii_lowercase();
                let Some(index) = lower
                    .strip_prefix("se")
                    .and_then(|s| s.strip_suffix("privilege"))
                    .and_then(|s| PRIVILEGES.iter().position(|v| v.eq_ignore_ascii_case(s)))
                else {
                    return fail(img, 1313);
                };
                if img.put64(c, index as u64 + 2).is_err() {
                    return fail(img, 998);
                }
                Ok(1)
            }
            "OpenSCManagerA" | "OpenSCManagerW" => {
                if !local(img, a, wide) {
                    return fail(img, 1722);
                }
                if b != 0
                    && !string(img, b, wide)
                        .is_ok_and(|s| s.is_empty() || s.eq_ignore_ascii_case("ServicesActive"))
                {
                    return fail(img, 1065);
                }
                if c as u32 & !0xa0020015 != 0 {
                    return fail(img, 5);
                }
                if self.managers.len() >= 1024 {
                    return fail(img, 8);
                }
                self.next += 1;
                let h = 0x5343_0000_0000 + self.next;
                self.managers.insert(h);
                Ok(h)
            }
            "OpenServiceA" | "OpenServiceW" if self.managers.contains(&a) => {
                // The process-local SCM has no installed services.
                if !string(img, b, wide).is_ok_and(|s| {
                    !s.is_empty() && !s.contains(['/', '\\']) && s.encode_utf16().count() <= 256
                }) {
                    return fail(img, 123);
                }
                fail(img, 1060)
            }
            "CloseServiceHandle" if self.managers.remove(&a) => Ok(1),
            _ => fail(img, 6),
        }
    }
}
