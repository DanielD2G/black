use super::*;

// Use a separate handle table and tag so a WinHTTP handle cannot be closed
// through WinINet even when both allocators have issued the same serial.
const TAG: u64 = 0x0001_0000_0000_0000;

impl Client {
    pub(in crate::win) fn internet(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let result = self.internet_call(op, cpu, img);
        if let Err(error) = result {
            set_error(img, error)?;
        }
        Ok(result.unwrap_or(0))
    }

    fn internet_call(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Http<u64> {
        let [a, b, c, d] = [cpu.gpr[1] ^ TAG, cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let text = |addr| string(img, addr, op.ends_with('W')).map_err(|_| INVALID_PARAMETER);
        let arg = |offset| img.read64(cpu.gpr[4] + offset).map_err(|_| NO_ACCESS);
        match op {
            "InternetOpenA" | "InternetOpenW" => {
                if !matches!(b as u32, 0 | 1 | 3 | 4) || b as u32 == 3 && c == 0 {
                    return Err(INVALID_PARAMETER);
                }
                Ok(self.insert(Kind::Session, 0, 0, [0, 60000, 30000, 30000])? ^ TAG)
            }
            "InternetConnectA" | "InternetConnectW" => {
                self.handle(a, Kind::Session)?;
                if b == 0 || text(b)?.is_empty() {
                    return Err(INVALID_PARAMETER);
                }
                if arg(48)? as u32 != 3 {
                    return Err(NOT_SUPPORTED);
                }
                Ok(self.insert(Kind::Connect, a, 0, [0; 4])? ^ TAG)
            }
            "HttpOpenRequestA" | "HttpOpenRequestW" => {
                let session = self.handle(a, Kind::Connect)?.session;
                let timeouts = self.handle(session, Kind::Session)?.timeouts;
                Ok(self.insert(Kind::Request, session, a, timeouts)? ^ TAG)
            }
            "InternetOpenUrlA" | "InternetOpenUrlW" => {
                self.handle(a, Kind::Session)?;
                if b == 0 || text(b)?.is_empty() {
                    return Err(12005);
                }
                Err(CANNOT_CONNECT)
            }
            "HttpSendRequestA" | "HttpSendRequestW" => {
                self.handle(a, Kind::Request)?;
                if d == 0 && arg(40)? as u32 != 0 {
                    return Err(INVALID_PARAMETER);
                }
                Err(CANNOT_CONNECT)
            }
            "HttpAddRequestHeadersA" | "HttpAddRequestHeadersW" => {
                let handle = self.handle(a, Kind::Request)?;
                if b == 0 {
                    return Err(INVALID_PARAMETER);
                }
                let len = if c as u32 == u32::MAX {
                    text(b)?.len()
                } else {
                    c as u32 as usize
                };
                if len > MAX_UNITS - handle.header_units {
                    return Err(INVALID_HEADER);
                }
                handle.header_units += len;
                Ok(1)
            }
            "InternetGetConnectedState" => {
                let ptr = cpu.gpr[1];
                if ptr != 0 {
                    let p = img.writable(ptr, 4).map_err(|_| NO_ACCESS)?;
                    img.mem[p..p + 4].copy_from_slice(&0x20u32.to_le_bytes());
                }
                Ok(0)
            }
            "InternetReadFile"
            | "InternetQueryDataAvailable"
            | "HttpQueryInfoA"
            | "HttpQueryInfoW" => {
                self.handle(a, Kind::Request)?;
                let n = match op {
                    "InternetReadFile" => d,
                    "InternetQueryDataAvailable" => b,
                    _ => 0,
                };
                if n != 0 {
                    let p = img.writable(n, 4).map_err(|_| NO_ACCESS)?;
                    img.mem[p..p + 4].fill(0);
                }
                Err(WRONG_STATE)
            }
            "InternetSetOptionA"
            | "InternetSetOptionW"
            | "InternetQueryOptionA"
            | "InternetQueryOptionW" => {
                let h = self.handles.get_mut(&a).ok_or(INVALID_HANDLE)?;
                let index = match b as u32 {
                    2 => 1,
                    5 => 2,
                    6 => 3,
                    9 => 0,
                    _ => return Err(INVALID_OPTION),
                };
                if op.starts_with("InternetSet") {
                    if index == 0 {
                        return Err(12011);
                    }
                    if d as u32 != 4 {
                        return Err(INVALID_PARAMETER);
                    }
                    h.timeouts[index] = dword(img, c)?;
                } else {
                    let len = dword(img, d)?;
                    let p = img.writable(d, 4).map_err(|_| NO_ACCESS)?;
                    img.mem[p..p + 4].copy_from_slice(&4u32.to_le_bytes());
                    if len < 4 || c == 0 {
                        return Err(INSUFFICIENT_BUFFER);
                    }
                    let value = if index == 0 {
                        match h.kind {
                            Kind::Session => 1,
                            Kind::Connect => 4,
                            Kind::Request => 13,
                        }
                    } else {
                        h.timeouts[index]
                    };
                    let p = img.writable(c, 4).map_err(|_| NO_ACCESS)?;
                    img.mem[p..p + 4].copy_from_slice(&value.to_le_bytes());
                }
                Ok(1)
            }
            "InternetCloseHandle" => {
                let h = self.handles.remove(&a).ok_or(INVALID_HANDLE)?;
                if h.kind != Kind::Request {
                    self.handles
                        .retain(|_, v| v.session != a && v.connection != a);
                }
                Ok(1)
            }
            _ => Err(NOT_SUPPORTED),
        }
    }
}
