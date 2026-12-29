mod ldap;
mod names;
mod socket;
use super::*;
pub(super) use socket::Sockets;
use std::net::{Ipv4Addr, Ipv6Addr};

/// What a table of security functions has behind its version. The private ones
/// refuse, but keep their name, which says what their arguments are.
pub(super) const SECURITY: [&str; 26] = [
    "EnumerateSecurityPackagesW",
    "SSPI::QueryCredentialsAttributesW",
    "AcquireCredentialsHandleW",
    "SSPI::FreeCredentialsHandle",
    "",
    "SSPI::InitializeSecurityContextW",
    "SSPI::AcceptSecurityContext",
    "SSPI::CompleteAuthToken",
    "SSPI::DeleteSecurityContext",
    "SSPI::ApplyControlToken",
    "SSPI::QueryContextAttributesW",
    "SSPI::ImpersonateSecurityContext",
    "SSPI::RevertSecurityContext",
    "SSPI::MakeSignature",
    "SSPI::VerifySignature",
    "SSPI::FreeContextBuffer",
    "QuerySecurityPackageInfoW",
    "",
    "",
    "SSPI::ExportSecurityContext",
    "SSPI::ImportSecurityContextW",
    "SSPI::AddCredentialsW",
    "",
    "SSPI::QuerySecurityContextToken",
    "SSPI::EncryptMessage",
    "SSPI::DecryptMessage",
];

impl System {
    pub(super) fn network(
        &mut self,
        dll: &str,
        function: &str,
        cpu: &Cpu,
        image: &mut Image,
    ) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        Ok(match (dll, function) {
            (
                "secur32.dll" | "security.dll",
                "InitSecurityInterfaceW" | "InitSecurityInterfaceA",
            ) => {
                if self.security_interface == 0 {
                    let module = self.module(dll).ok_or("missing security interface")?;
                    let word = u64::from(crate::wow::word());
                    let table = self.alloc(image, 32 * word)?;
                    let start = image.writable(table, 32 * word as usize)?;
                    image.mem[start..start + 32 * word as usize].fill(0);
                    image.put_word(table, 1)?;
                    for (at, name) in (1..).zip(SECURITY).filter(|(_, name)| !name.is_empty()) {
                        let function = self.resolve(image, module, name.to_owned())?;
                        image.put_word(table + word * at, crate::wow::gate(function))?;
                    }
                    self.security_interface = table;
                }
                self.security_interface
            }
            (
                "secur32.dll" | "security.dll",
                "EnumerateSecurityPackagesW" | "EnumerateSecurityPackagesA",
            ) => {
                let p = image.writable(a, 4)?;
                image.mem[p..p + 4].fill(0);
                image.put64(b, 0)?;
                0
            }
            (
                "secur32.dll" | "security.dll",
                "QuerySecurityPackageInfoA"
                | "QuerySecurityPackageInfoW"
                | "AcquireCredentialsHandleA"
                | "AcquireCredentialsHandleW",
            ) => 0x80090305,
            ("secur32.dll" | "security.dll", name) if name.starts_with("SSPI::") => 0x80090302,
            ("iphlpapi.dll", "GetAdaptersAddresses") => {
                let len = image.read64(cpu.gpr[4] + 40)?;
                if len == 0 || !matches!(a as u32, 0 | 2 | 23) {
                    87
                } else {
                    let p = image.writable(len, 4)?;
                    image.mem[p..p + 4].fill(0);
                    232
                }
            }
            ("secur32.dll" | "security.dll", "EncryptMessage" | "DecryptMessage") => 0x80090301,
            (
                "wldap32.dll",
                "#10"
                | "#13"
                | "#16"
                | "#22"
                | "#26"
                | "#27"
                | "#30"
                | "#32"
                | "#33"
                | "#35"
                | "#41"
                | "#46"
                | "#50"
                | "#60"
                | "#79"
                | "#143"
                | "#200"
                | "#211"
                | "#301"
                | "ldap_init"
                | "ldap_initA"
                | "ldap_initW"
                | "ldap_set_option"
                | "ldap_set_optionA"
                | "ldap_set_optionW"
                | "ldap_simple_bind_s"
                | "ldap_simple_bind_sA"
                | "ldap_simple_bind_sW"
                | "ldap_search_s"
                | "ldap_search_sA"
                | "ldap_search_sW"
                | "ldap_first_entry"
                | "ldap_next_entry"
                | "ldap_get_dn"
                | "ldap_first_attribute"
                | "ldap_next_attribute"
                | "ldap_get_values_len"
                | "ldap_msgfree"
                | "ldap_unbind_s"
                | "ldap_unbind"
                | "ldap_abandon"
                | "ldap_value_free_len"
                | "ldap_memfree"
                | "ber_free"
                | "ldap_err2string"
                | "ldap_err2stringA"
                | "LdapGetLastError",
            ) => self.ldap(function, cpu, image)?,
            ("normaliz.dll", "IdnToAscii") => names::idn(image, cpu)?,
            ("iphlpapi.dll", "GetIfEntry") => {
                if a == 0 {
                    87
                } else {
                    2
                }
            }
            ("iphlpapi.dll", "if_nametoindex") => {
                set_error(image, 11001)?;
                0
            }
            ("iphlpapi.dll", "GetNetworkParams") => {
                // FIXED_INFO on Win64 includes the aligned IP_ADDR_STRING.
                let size = 600;
                if b == 0 {
                    87
                } else if let Ok(cap) = socket::get(image, b) {
                    if socket::put(image, b, size).is_err() {
                        87
                    } else if a == 0 || cap < size {
                        111
                    } else if let Ok(p) = image.writable(a, size as usize) {
                        image.mem[p..p + size as usize].fill(0);
                        image.mem[p..p + 5].copy_from_slice(b"BLACK");
                        image.mem[p + 320] = 8;
                        0
                    } else {
                        87
                    }
                } else {
                    87
                }
            }
            ("iphlpapi.dll" | "icmp.dll", "IcmpCreateFile") => {
                let id = (0x49430000..0x49431000).find(|id| !self.sockets.echo.contains(id));
                if let Some(id) = id {
                    self.sockets.echo.insert(id);
                    id
                } else {
                    set_error(image, 8)?;
                    u64::MAX
                }
            }
            ("iphlpapi.dll" | "icmp.dll", "IcmpCloseHandle") => {
                if self.sockets.echo.remove(&a) {
                    1
                } else {
                    set_error(image, 6)?;
                    0
                }
            }
            ("iphlpapi.dll" | "icmp.dll", "IcmpSendEcho") => {
                set_error(
                    image,
                    if self.sockets.echo.contains(&a) {
                        11002
                    } else {
                        6
                    },
                )?;
                0
            }
            ("ws2_32.dll", "#151" | "__WSAFDIsSet") => {
                let n = socket::get(image, b).unwrap_or(0);
                let word = u64::from(crate::wow::word());
                u64::from(
                    n <= 4096
                        && (1..=n)
                            .any(|i| image.read_word(b + word * u64::from(i)).ok() == Some(a)),
                )
            }
            ("ws2_32.dll", "WSACreateEvent") => {
                let mut event = Cpu::default();
                event.gpr[2] = 1;
                event.gpr[4] = cpu.gpr[4];
                self.synchronize("CreateEventW", &event, image)?
            }
            (
                "ws2_32.dll",
                "WSACloseEvent" | "WSASetEvent" | "WSAResetEvent" | "WSAWaitForMultipleEvents",
            ) => {
                let op = match function {
                    "WSACloseEvent" => "CloseHandle",
                    "WSASetEvent" => "SetEvent",
                    "WSAResetEvent" => "ResetEvent",
                    _ => "WaitForMultipleObjectsEx",
                };
                if op != "WaitForMultipleObjectsEx" && !self.sync.is_event(a) {
                    set_error(image, 6)?;
                    0
                } else {
                    self.synchronize(op, cpu, image)?
                }
            }
            (
                "ws2_32.dll",
                "#1"
                | "#2"
                | "#3"
                | "#4"
                | "#5"
                | "#6"
                | "#7"
                | "#10"
                | "#13"
                | "#16"
                | "#17"
                | "#18"
                | "#19"
                | "#20"
                | "#21"
                | "#22"
                | "#23"
                | "#103"
                | "#108"
                | "accept"
                | "bind"
                | "closesocket"
                | "connect"
                | "getpeername"
                | "getsockname"
                | "getsockopt"
                | "ioctlsocket"
                | "listen"
                | "recv"
                | "recvfrom"
                | "select"
                | "send"
                | "sendto"
                | "setsockopt"
                | "shutdown"
                | "socket"
                | "WSAAsyncGetHostByName"
                | "WSACancelAsyncRequest"
                | "WSASocketA"
                | "WSASocketW"
                | "WSARecv"
                | "WSASend"
                | "WSASendDisconnect"
                | "WSAIoctl"
                | "WSAPoll"
                | "WSAEventSelect"
                | "WSAEnumNetworkEvents",
            ) => {
                let op = match function {
                    "#1" => "accept",
                    "#2" => "bind",
                    "#3" => "closesocket",
                    "#4" => "connect",
                    "#5" => "getpeername",
                    "#6" => "getsockname",
                    "#7" => "getsockopt",
                    "#10" => "ioctlsocket",
                    "#13" => "listen",
                    "#16" => "recv",
                    "#17" => "recvfrom",
                    "#18" => "select",
                    "#19" => "send",
                    "#20" => "sendto",
                    "#21" => "setsockopt",
                    "#22" => "shutdown",
                    "#23" => "socket",
                    "#103" => "WSAAsyncGetHostByName",
                    "#108" => "WSACancelAsyncRequest",
                    op => op,
                };
                let result = if self.winsock == 0 {
                    Err(10093)
                } else {
                    self.socket_call(op, cpu, image)
                };
                match result {
                    Ok(v) => v,
                    Err(e) => {
                        set_error(image, e)?;
                        match op {
                            "socket" | "accept" | "WSASocketA" | "WSASocketW" => u64::MAX,
                            "WSAAsyncGetHostByName" => 0,
                            _ => u32::MAX as u64,
                        }
                    }
                }
            }
            (
                "ws2_32.dll",
                "#11" | "#12" | "#51" | "#52" | "#53" | "inet_addr" | "inet_ntoa" | "gethostbyaddr"
                | "gethostbyname" | "getprotobyname" | "getaddrinfo" | "GetAddrInfoW"
                | "GetAddrInfoExW" | "getnameinfo" | "GetNameInfoW" | "freeaddrinfo"
                | "FreeAddrInfoW" | "FreeAddrInfoExW",
            ) => self.socket_names(function, cpu, image)?,
            ("ws2_32.dll", "#57" | "gethostname") => {
                if self.winsock == 0 || (b as i32) < 6 || a == 0 {
                    set_error(image, if self.winsock == 0 { 10093 } else { 10014 })?;
                    u32::MAX as u64
                } else {
                    let p = image.writable(a, 6)?;
                    image.mem[p..p + 6].copy_from_slice(b"BLACK\0");
                    0
                }
            }
            ("ws2_32.dll", "#115" | "WSAStartup") => {
                let major = a as u8;
                let minor = (a >> 8) as u8;
                if major == 0 {
                    10092
                } else if b == 0 {
                    10014
                } else {
                    let ver = match major {
                        1 => 1 | (u16::from(minor.min(1)) << 8),
                        2 => 2 | (u16::from(minor.min(2)) << 8),
                        _ => 0x202,
                    };
                    let p = image.writable(b, 408)?;
                    image.mem[p..p + 408].fill(0);
                    image.mem[p..p + 2].copy_from_slice(&ver.to_le_bytes());
                    image.mem[p + 2..p + 4].copy_from_slice(&0x202u16.to_le_bytes());
                    image.mem[p + 16..p + 30].copy_from_slice(b"Black WinSock2");
                    self.winsock = self.winsock.saturating_add(1);
                    0
                }
            }
            ("ws2_32.dll", "#116" | "WSACleanup") => {
                if self.winsock == 0 {
                    set_error(image, 10093)?;
                    u32::MAX as u64
                } else {
                    self.winsock -= 1;
                    if self.winsock == 0 {
                        self.sockets.cleanup();
                    }
                    0
                }
            }
            ("ws2_32.dll", "#111" | "WSAGetLastError") => {
                image.read64(image.teb + 0x68)? & 0xffffffff
            }
            ("ws2_32.dll", "#112" | "WSASetLastError") => {
                set_error(image, a as u32)?;
                0
            }
            ("ws2_32.dll", "#8" | "#14" | "htonl" | "ntohl") => (a as u32).swap_bytes() as u64,
            ("ws2_32.dll", "#9" | "#15" | "htons" | "ntohs") => (a as u16).swap_bytes() as u64,

            ("ws2_32.dll", "inet_ntop" | "InetNtopA") => {
                let mut text = String::with_capacity(46);
                use std::fmt::Write;
                match a as u32 {
                    2 => {
                        let p = image.offset(b, 4)?;
                        let octets: [u8; 4] = image.mem[p..p + 4].try_into().unwrap();
                        write!(&mut text, "{}", Ipv4Addr::from(octets)).unwrap();
                    }
                    23 => {
                        let p = image.offset(b, 16)?;
                        let octets: [u8; 16] = image.mem[p..p + 16].try_into().unwrap();
                        write!(&mut text, "{}", Ipv6Addr::from(octets)).unwrap();
                    }
                    _ => {
                        set_error(image, 10047)?;
                        return Ok(0);
                    }
                }
                if c == 0 || d <= text.len() as u64 {
                    set_error(image, 10022)?;
                    0
                } else {
                    let p = image.writable(c, text.len() + 1)?;
                    image.mem[p..p + text.len()].copy_from_slice(text.as_bytes());
                    image.mem[p + text.len()] = 0;
                    c
                }
            }
            ("ws2_32.dll", "inet_pton" | "InetPtonA") => {
                let text = string(image, b, false)?;
                match a as u32 {
                    2 => {
                        if let Ok(addr) = text.parse::<Ipv4Addr>() {
                            let p = image.writable(c, 4)?;
                            image.mem[p..p + 4].copy_from_slice(&addr.octets());
                            1
                        } else {
                            0
                        }
                    }
                    23 => {
                        if let Ok(addr) = text.parse::<Ipv6Addr>() {
                            let p = image.writable(c, 16)?;
                            image.mem[p..p + 16].copy_from_slice(&addr.octets());
                            1
                        } else {
                            0
                        }
                    }
                    _ => {
                        set_error(image, 10047)?;
                        u32::MAX as u64
                    }
                }
            }
            _ => return Err(format!("import {dll}!{function}")),
        })
    }
}
