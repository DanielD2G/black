use super::*;
use std::net::{Ipv4Addr, Ipv6Addr};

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
                    let unsupported = self.resolve(image, module, "Unsupported".to_owned())?;
                    let enumerate =
                        self.resolve(image, module, "EnumerateSecurityPackagesW".to_owned())?;
                    let missing =
                        self.resolve(image, module, "QuerySecurityPackageInfoW".to_owned())?;
                    let table = self.alloc(image, 32 * 8)?;
                    for i in 0..32 {
                        let value = match i {
                            0 => 1,
                            1 => enumerate,
                            3 | 17 => missing,
                            5 | 18 | 19 | 23 | 27.. => 0,
                            _ => unsupported,
                        };
                        image.put64(table + 8 * i, value)?;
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
            ("secur32.dll" | "security.dll", "Unsupported") => 0x80090302,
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
            ("ws2_32.dll", "#23" | "socket" | "WSASocketW" | "WSASocketA") => {
                set_error(image, if self.winsock == 0 { 10093 } else { 10050 })?;
                u64::MAX
            }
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
