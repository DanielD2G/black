use super::*;
mod wininet;

const INVALID_HANDLE: u32 = 6;
const NOT_SUPPORTED: u32 = 50;
const INVALID_PARAMETER: u32 = 87;
const INSUFFICIENT_BUFFER: u32 = 122;
const NO_ACCESS: u32 = 998;
const OUT_OF_HANDLES: u32 = 12001;
const INVALID_OPTION: u32 = 12009;
const WRONG_TYPE: u32 = 12018;
const WRONG_STATE: u32 = 12019;
const CANNOT_CONNECT: u32 = 12029;
const INVALID_HEADER: u32 = 12153;
const MAX_UNITS: usize = 32768;

type Http<T> = std::result::Result<T, u32>;

pub(super) fn exports(op: &str) -> bool {
    matches!(
        op,
        "WinHttpOpen"
            | "WinHttpGetIEProxyConfigForCurrentUser"
            | "WinHttpGetProxyForUrl"
            | "WinHttpConnect"
            | "WinHttpOpenRequest"
            | "WinHttpCloseHandle"
            | "WinHttpSetOption"
            | "WinHttpQueryOption"
            | "WinHttpSetTimeouts"
            | "WinHttpAddRequestHeaders"
            | "WinHttpSendRequest"
            | "WinHttpReceiveResponse"
            | "WinHttpQueryHeaders"
            | "WinHttpReadData"
            | "WinHttpWebSocketCompleteUpgrade"
            | "WinHttpWebSocketClose"
            | "WinHttpWebSocketReceive"
            | "WinHttpWebSocketQueryCloseStatus"
    )
}

#[derive(Default)]
pub(super) struct Client {
    serial: u32,
    handles: BTreeMap<u64, Handle>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Session = 1,
    Connect = 2,
    Request = 3,
}

struct Handle {
    kind: Kind,
    session: u64,
    connection: u64,
    timeouts: [u32; 4],
    disabled: u32,
    upgrade: bool,
    header_units: usize,
}

fn dword(img: &Image, ptr: u64) -> Http<u32> {
    if ptr == 0 {
        return Err(INVALID_PARAMETER);
    }
    let off = img.offset(ptr, 4).map_err(|_| NO_ACCESS)?;
    Ok(u32::from_le_bytes(
        img.mem[off..off + 4].try_into().unwrap(),
    ))
}

fn unit(img: &Image, ptr: u64, index: usize) -> Http<u16> {
    let addr = ptr.checked_add((2 * index) as u64).ok_or(NO_ACCESS)?;
    let off = img.offset(addr, 2).map_err(|_| NO_ACCESS)?;
    Ok(u16::from_le_bytes([img.mem[off], img.mem[off + 1]]))
}

fn terminated(img: &Image, ptr: u64) -> Http<usize> {
    if ptr == 0 {
        return Err(INVALID_PARAMETER);
    }
    for i in 0..=MAX_UNITS {
        if unit(img, ptr, i)? == 0 {
            return Ok(i);
        }
    }
    Err(INVALID_PARAMETER)
}

// Keep only the size of validated fields. The offline transport never retains header values.
fn headers(img: &Image, ptr: u64, len: u32) -> Http<usize> {
    if ptr == 0 || len == 0 {
        return Err(INVALID_PARAMETER);
    }
    let len = if len == u32::MAX {
        terminated(img, ptr)?
    } else {
        len as usize
    };
    if len == 0 || len > MAX_UNITS {
        return Err(INVALID_HEADER);
    }
    let mut name = true;
    let mut start = 0;
    let mut i = 0;
    while i < len {
        let c = unit(img, ptr, i)?;
        if name {
            if c == 58 && i > start {
                name = false;
            } else if !(33..=126).contains(&c) || b"()<>@,;:\\\"/[]?={} ".contains(&(c as u8)) {
                return Err(INVALID_HEADER);
            }
        } else if c == 13 && i + 1 < len && unit(img, ptr, i + 1)? == 10 {
            i += 1;
            start = i + 1;
            name = true;
        } else if c < 32 && c != 9 || c == 127 {
            return Err(INVALID_HEADER);
        }
        i += 1;
    }
    if name && start != len {
        return Err(INVALID_HEADER);
    }
    Ok(len)
}

impl Client {
    fn insert(
        &mut self,
        kind: Kind,
        session: u64,
        connection: u64,
        timeouts: [u32; 4],
    ) -> Http<u64> {
        if self.handles.len() >= 4096 {
            return Err(OUT_OF_HANDLES);
        }
        self.serial = self.serial.checked_add(1).ok_or(OUT_OF_HANDLES)?;
        let id = 0x5748_0000_0000_0000 | u64::from(self.serial);
        self.handles.insert(
            id,
            Handle {
                kind,
                session,
                connection,
                timeouts,
                disabled: 0,
                upgrade: false,
                header_units: 0,
            },
        );
        Ok(id)
    }

    fn handle(&mut self, id: u64, kind: Kind) -> Http<&mut Handle> {
        let h = self.handles.get_mut(&id).ok_or(INVALID_HANDLE)?;
        if h.kind != kind {
            return Err(WRONG_TYPE);
        }
        Ok(h)
    }

    pub(super) fn call(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        if !exports(op) {
            return Err(format!("import winhttp.dll!{op}"));
        }
        // WebSocket I/O returns a DWORD directly. No socket exists without a successful upgrade.
        if matches!(
            op,
            "WinHttpWebSocketReceive"
                | "WinHttpWebSocketClose"
                | "WinHttpWebSocketQueryCloseStatus"
        ) {
            return Ok(if self.handles.contains_key(&cpu.gpr[1]) {
                WRONG_TYPE
            } else {
                INVALID_HANDLE
            } as u64);
        }
        let result = self.invoke(op, cpu, img);
        set_error(img, result.as_ref().err().copied().unwrap_or(0))?;
        Ok(result.unwrap_or(0))
    }

    fn invoke(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Http<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let arg = |offset| {
            img.read64(cpu.gpr[4].checked_add(offset).ok_or(NO_ACCESS)?)
                .map_err(|_| NO_ACCESS)
        };
        match op {
            "WinHttpGetIEProxyConfigForCurrentUser" => {
                if a == 0 {
                    return Err(INVALID_PARAMETER);
                }
                let p = img.writable(a, 32).map_err(|_| NO_ACCESS)?;
                img.mem[p..p + 32].fill(0);
                img.mem[p] = 1; // default automatic detection, no configured PAC URL
                Ok(1)
            }
            "WinHttpGetProxyForUrl" => {
                self.handle(a, Kind::Session)?;
                if b == 0 || c == 0 || d == 0 {
                    return Err(INVALID_PARAMETER);
                }
                let flags = dword(img, c)?;
                img.offset(c, 32).map_err(|_| NO_ACCESS)?;
                if flags & 3 == 0
                    || flags & 1 != 0 && dword(img, c + 4)? == 0
                    || flags & 2 != 0 && img.read64(c + 8).map_err(|_| NO_ACCESS)? == 0
                {
                    return Err(INVALID_PARAMETER);
                }
                if flags & 0x200 != 0 {
                    let p = img.writable(d, 24).map_err(|_| NO_ACCESS)?;
                    img.mem[p..p + 24].fill(0);
                    img.mem[p] = 1;
                    return Ok(1);
                }
                Err(if flags & 2 != 0 { 12167 } else { 12180 })
            }
            "WinHttpOpen" => {
                if arg(40)? as u32 != 0 || matches!(b as u32, 3 | 4) {
                    return Err(NOT_SUPPORTED);
                }
                if b as u32 > 1 || c != 0 || d != 0 {
                    return Err(INVALID_PARAMETER);
                }
                if a != 0 {
                    terminated(img, a)?;
                }
                self.insert(Kind::Session, 0, 0, [0, 20000, 30000, 30000])
            }
            "WinHttpConnect" => {
                if d as u32 != 0 || terminated(img, b)? == 0 {
                    return Err(INVALID_PARAMETER);
                }
                self.handle(a, Kind::Session)?;
                self.insert(Kind::Connect, a, 0, [0; 4])
            }
            "WinHttpOpenRequest" => {
                let session = self.handle(a, Kind::Connect)?.session;
                let timeouts = self.handle(session, Kind::Session)?.timeouts;
                if arg(56)? as u32 & !0x0080_01cc != 0 || arg(48)? != 0 {
                    return Err(NOT_SUPPORTED);
                }
                for ptr in [b, c, d, arg(40)?] {
                    if ptr != 0 {
                        terminated(img, ptr)?;
                    }
                }
                self.insert(Kind::Request, session, a, timeouts)
            }
            "WinHttpCloseHandle" => {
                let h = self.handles.remove(&a).ok_or(INVALID_HANDLE)?;
                if h.kind != Kind::Request {
                    self.handles
                        .retain(|_, child| child.session != a && child.connection != a);
                }
                Ok(1)
            }
            "WinHttpSetTimeouts" => {
                let values = [b as i32, c as i32, d as i32, arg(40)? as i32];
                if values.iter().any(|&v| v < -1) {
                    return Err(INVALID_PARAMETER);
                }
                let h = self.handles.get_mut(&a).ok_or(INVALID_HANDLE)?;
                if h.kind == Kind::Connect {
                    return Err(WRONG_TYPE);
                }
                h.timeouts = values.map(|v| v.max(0) as u32);
                h.timeouts[1] = values[1] as u32;
                Ok(1)
            }
            "WinHttpSetOption" => {
                let h = self.handles.get_mut(&a).ok_or(INVALID_HANDLE)?;
                match b as u32 {
                    63 | 114 if h.kind != Kind::Request => return Err(WRONG_TYPE),
                    63 => {
                        if d as u32 != 4 {
                            return Err(INSUFFICIENT_BUFFER);
                        }
                        let flags = dword(img, c)?;
                        if flags & !15 != 0 {
                            return Err(NOT_SUPPORTED);
                        }
                        h.disabled |= flags;
                    }
                    114 if c == 0 && d as u32 == 0 => h.upgrade = true,
                    114 => return Err(INVALID_PARAMETER),
                    _ => return Err(INVALID_OPTION),
                }
                Ok(1)
            }
            "WinHttpQueryOption" => {
                let h = self.handles.get(&a).ok_or(INVALID_HANDLE)?;
                let value = match b as u32 {
                    9 => h.kind as u32,
                    2 | 3 | 5 | 6 if h.kind == Kind::Connect => return Err(WRONG_TYPE),
                    2 => h.timeouts[0],
                    3 => h.timeouts[1],
                    5 => h.timeouts[2],
                    6 => h.timeouts[3],
                    _ => return Err(INVALID_OPTION),
                };
                let size = dword(img, d)?;
                let n = img.writable(d, 4).map_err(|_| NO_ACCESS)?;
                if c == 0 || size < 4 {
                    img.mem[n..n + 4].copy_from_slice(&4u32.to_le_bytes());
                    return Err(INSUFFICIENT_BUFFER);
                }
                let p = img.writable(c, 4).map_err(|_| NO_ACCESS)?;
                img.mem[p..p + 4].copy_from_slice(&value.to_le_bytes());
                img.mem[n..n + 4].copy_from_slice(&4u32.to_le_bytes());
                Ok(1)
            }
            "WinHttpAddRequestHeaders" => {
                let h = self.handle(a, Kind::Request)?;
                if d as u32 != 0x20000000 {
                    return Err(NOT_SUPPORTED);
                }
                let size = headers(img, b, c as u32)?;
                if size > MAX_UNITS - h.header_units {
                    return Err(INVALID_HEADER);
                }
                h.header_units += size;
                Ok(1)
            }
            "WinHttpSendRequest" => {
                self.handle(a, Kind::Request)?;
                let bytes = arg(40)? as u32;
                if bytes > arg(48)? as u32 || bytes != 0 && d == 0 {
                    return Err(INVALID_PARAMETER);
                }
                if b != 0 && c as u32 != 0 {
                    headers(img, b, c as u32)?;
                }
                Err(CANNOT_CONNECT)
            }
            "WinHttpReadData" => {
                self.handle(a, Kind::Request)?;
                if d != 0 {
                    let p = img.writable(d, 4).map_err(|_| NO_ACCESS)?;
                    img.mem[p..p + 4].fill(0);
                }
                Err(WRONG_STATE)
            }
            "WinHttpReceiveResponse"
            | "WinHttpQueryHeaders"
            | "WinHttpWebSocketCompleteUpgrade" => {
                self.handle(a, Kind::Request)?;
                Err(WRONG_STATE)
            }
            _ => Err(NOT_SUPPORTED),
        }
    }
}

#[cfg(test)]
mod tests;
