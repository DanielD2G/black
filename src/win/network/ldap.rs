use super::*;

const SERVER_DOWN: u64 = 81;
const PARAM_ERROR: u64 = 89;

#[derive(Default)]
pub(super) struct Directory {
    serial: u32,
    sessions: std::collections::BTreeSet<u64>,
    messages: BTreeMap<u32, u64>,
}

impl System {
    pub(super) fn ldap(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let directory = &mut self.sockets.ldap;
        let valid = directory.sessions.contains(&a);
        let status = match op {
            "#143" | "ldap_init" | "ldap_initA" | "ldap_initW" => {
                if directory.serial == u32::MAX || directory.sessions.len() >= 4096 {
                    set_error(img, 90)?;
                    return Ok(0);
                }
                directory.serial += 1;
                let id = 0x4c44_4150_0000_0000 | u64::from(directory.serial);
                directory.sessions.insert(id);
                return Ok(id);
            }
            "#13" | "#46" | "ldap_unbind_s" | "ldap_unbind" => {
                if directory.sessions.remove(&a) {
                    0
                } else {
                    PARAM_ERROR
                }
            }
            "#211" | "ldap_set_option" | "ldap_set_optionA" | "ldap_set_optionW" => {
                if !valid {
                    PARAM_ERROR
                } else {
                    match b as u32 {
                        0x11 if matches!(socket::get(img, c), Ok(2 | 3)) => 0,
                        0x08 | 0x09 if c <= 1 => 0,
                        _ => PARAM_ERROR,
                    }
                }
            }
            "#10" | "ldap_abandon" => {
                if valid {
                    0
                } else {
                    PARAM_ERROR
                }
            }
            "#60" | "ldap_simple_bind_s" | "ldap_simple_bind_sA" | "ldap_simple_bind_sW" => {
                if valid { SERVER_DOWN } else { PARAM_ERROR }
            }
            "#50" | "ldap_search_s" | "ldap_search_sA" | "ldap_search_sW" => {
                let out = img.read64(cpu.gpr[4] + 56)?;
                if !valid || img.put64(out, 0).is_err() {
                    PARAM_ERROR
                } else {
                    SERVER_DOWN
                }
            }
            "#16" | "LdapGetLastError" => return Ok(img.read64(img.teb + 0x68)? as u32 as u64),
            "#22" | "ldap_err2string" | "ldap_err2stringA" => {
                let (code, text) = match a as u32 {
                    0 => (0, "Success"),
                    81 => (81, "Server Down"),
                    89 => (89, "Parameter Error"),
                    88 => (88, "User Cancelled"),
                    _ => (u32::MAX, "Unknown Error"),
                };
                if let Some(ptr) = directory.messages.get(&code) {
                    return Ok(*ptr);
                }
                let ptr = self.alloc(img, text.len() as u64 + 1)?;
                self.allocations.remove(&ptr);
                let p = img.writable(ptr, text.len() + 1)?;
                img.mem[p..p + text.len()].copy_from_slice(text.as_bytes());
                img.mem[p + text.len()] = 0;
                self.sockets.ldap.messages.insert(code, ptr);
                return Ok(ptr);
            }
            "#41"
            | "#79"
            | "#200"
            | "#301"
            | "ldap_msgfree"
            | "ldap_value_free_len"
            | "ldap_memfree"
            | "ber_free" => return Ok(0),
            _ => {
                set_error(img, PARAM_ERROR as u32)?;
                return Ok(0);
            }
        };
        set_error(img, status as u32)?;
        Ok(status)
    }
}
