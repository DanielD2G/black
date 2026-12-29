use super::*;
use socket2::{Domain, Socket, Type};
use std::{
    io,
    net::{Shutdown, SocketAddr},
    os::fd::AsRawFd,
};

type Net<T> = std::result::Result<T, u32>;
const FAULT: u32 = 10014;
const INVALID: u32 = 10022;
const WOULD_BLOCK: u32 = 10035;
const NOT_SOCKET: u32 = 10038;
const UNSUPPORTED: u32 = 10045;
const FAMILY: u32 = 10047;
const UNREACHABLE: u32 = 10051;
const DISCONNECTED: u32 = 10057;

#[derive(Default)]
pub(in crate::win) struct Sockets {
    serial: u32,
    open: BTreeMap<u64, Endpoint>,
    pub(super) addresses: BTreeMap<u64, usize>,
    pub(super) scratch: BTreeMap<u32, u64>,
    pub(super) ldap: super::ldap::Directory,
    pub(super) echo: std::collections::BTreeSet<u64>,
}
struct Endpoint {
    host: Option<Socket>,
    family: u32,
    kind: u32,
    local: Option<SocketAddr>,
    options: BTreeMap<(u32, u32), u32>,
    event: u64,
    mask: u32,
    pending: u32,
}

fn wsa(err: io::Error) -> u32 {
    match err.raw_os_error().unwrap_or_default() {
        libc::EINTR => 10004,
        libc::EACCES | libc::EPERM => 10013,
        libc::EINVAL => INVALID,
        libc::EMFILE | libc::ENFILE => 10024,
        libc::EAGAIN | libc::EINPROGRESS => WOULD_BLOCK,
        libc::EALREADY => 10037,
        libc::EBADF | libc::ENOTSOCK => NOT_SOCKET,
        libc::EDESTADDRREQ => 10039,
        libc::EMSGSIZE => 10040,
        libc::EPROTOTYPE => 10041,
        libc::ENOPROTOOPT => 10042,
        libc::EPROTONOSUPPORT => 10043,
        libc::EOPNOTSUPP => UNSUPPORTED,
        libc::EAFNOSUPPORT => FAMILY,
        libc::EADDRINUSE => 10048,
        libc::EADDRNOTAVAIL => 10049,
        libc::ENETUNREACH => UNREACHABLE,
        libc::ECONNABORTED => 10053,
        libc::ECONNRESET | libc::EPIPE => 10054,
        libc::ENOBUFS => 10055,
        libc::EISCONN => 10056,
        libc::ENOTCONN => DISCONNECTED,
        libc::ETIMEDOUT => 10060,
        libc::ECONNREFUSED => 10061,
        libc::EHOSTUNREACH => 10065,
        _ => 10050,
    }
}

pub(super) fn address(img: &Image, ptr: u64, len: u32) -> Net<SocketAddr> {
    if !(2..=i32::MAX as u32).contains(&len) {
        return Err(FAULT);
    }
    let p = img.offset(ptr, 2).map_err(|_| FAULT)?;
    let family = u16::from_le_bytes(img.mem[p..p + 2].try_into().unwrap());
    let n = match family {
        2 => 16,
        23 => 28,
        _ => return Err(FAMILY),
    };
    if (len as usize) < n {
        return Err(FAULT);
    }
    let p = img.offset(ptr, n).map_err(|_| FAULT)?;
    let v = &img.mem[p..p + n];
    let port = u16::from_be_bytes([v[2], v[3]]);
    if family == 2 {
        Ok(SocketAddr::from((
            <[u8; 4]>::try_from(&v[4..8]).unwrap(),
            port,
        )))
    } else {
        Ok(SocketAddr::V6(std::net::SocketAddrV6::new(
            Ipv6Addr::from(<[u8; 16]>::try_from(&v[8..24]).unwrap()),
            port,
            u32::from_be_bytes(v[4..8].try_into().unwrap()),
            u32::from_le_bytes(v[24..28].try_into().unwrap()),
        )))
    }
}

pub(super) fn put_address(img: &mut Image, ptr: u64, size: u64, addr: SocketAddr) -> Net<()> {
    let n = if addr.is_ipv4() { 16 } else { 28 };
    if size != 0 && get(img, size)? < n {
        return Err(FAULT);
    }
    let p = img.writable(ptr, n as usize).map_err(|_| FAULT)?;
    let v = &mut img.mem[p..p + n as usize];
    v.fill(0);
    v[2..4].copy_from_slice(&addr.port().to_be_bytes());
    match addr {
        SocketAddr::V4(a) => {
            v[0] = 2;
            v[4..8].copy_from_slice(&a.ip().octets());
        }
        SocketAddr::V6(a) => {
            v[0] = 23;
            v[4..8].copy_from_slice(&a.flowinfo().to_be_bytes());
            v[8..24].copy_from_slice(&a.ip().octets());
            v[24..].copy_from_slice(&a.scope_id().to_le_bytes());
        }
    }
    if size != 0 {
        put(img, size, n)?;
    }
    Ok(())
}
pub(super) fn get(img: &Image, addr: u64) -> Net<u32> {
    let p = img.offset(addr, 4).map_err(|_| FAULT)?;
    Ok(u32::from_le_bytes(img.mem[p..p + 4].try_into().unwrap()))
}
pub(super) fn put(img: &mut Image, addr: u64, value: u32) -> Net<()> {
    let p = img.writable(addr, 4).map_err(|_| FAULT)?;
    img.mem[p..p + 4].copy_from_slice(&value.to_le_bytes());
    Ok(())
}
impl Sockets {
    pub(super) fn cleanup(&mut self) {
        self.open.clear();
    }
    fn insert(&mut self, family: u32, kind: u32, host: Option<Socket>) -> Net<u64> {
        if self.open.len() >= 4096 || self.serial == u32::MAX {
            return Err(10024);
        }
        self.serial += 1;
        // Guest socket values are often narrowed to int by C libraries.
        let id = 0x4100_0000u64 + u64::from(self.serial);
        self.open.insert(
            id,
            Endpoint {
                host,
                family,
                kind,
                local: None,
                options: Default::default(),
                event: 0,
                mask: 0,
                pending: 0,
            },
        );
        Ok(id)
    }
    fn socket(&mut self, family: u32, kind: u32, protocol: u32) -> Net<u64> {
        let domain = match family {
            2 => Domain::IPV4,
            23 => Domain::IPV6,
            _ => return Err(FAMILY),
        };
        let ty = match kind {
            1 => Type::STREAM,
            2 => Type::DGRAM,
            _ => return Err(10044),
        };
        if protocol != 0 && !matches!((protocol, kind), (6, 1) | (17, 2)) {
            return Err(10043);
        }
        let host = if std::env::var_os("BLACK_NET").as_deref() == Some(std::ffi::OsStr::new("1")) {
            let sock = Socket::new(domain, ty, None).map_err(wsa)?;
            sock.set_nonblocking(true).map_err(wsa)?;
            Some(sock)
        } else {
            None
        };
        self.insert(family, kind, host)
    }
    fn handle(&mut self, id: u64) -> Net<&mut Endpoint> {
        self.open.get_mut(&id).ok_or(NOT_SOCKET)
    }
    fn ready(&self, id: u64, events: u16) -> u16 {
        let Some(endpoint) = self.open.get(&id) else {
            return 4;
        };
        let Some(sock) = &endpoint.host else { return 0 };
        let mut poll = libc::pollfd {
            fd: sock.as_raw_fd(),
            events: 0,
            revents: 0,
        };
        if events & 0x300 != 0 {
            poll.events |= libc::POLLIN
        }
        if events & 0x10 != 0 {
            poll.events |= libc::POLLOUT
        }
        if events & 0x400 != 0 {
            poll.events |= libc::POLLPRI
        }
        // SAFETY: one valid pollfd, borrowed fd and a zero timeout. Never
        // sleep while the guest process lock is held.
        if unsafe { libc::poll(&mut poll, 1, 0) } <= 0 {
            return 0;
        }
        let mut bits = 0;
        for (native, win) in [
            (libc::POLLERR, 1),
            (libc::POLLHUP, 2),
            (libc::POLLNVAL, 4),
            (libc::POLLOUT, 16),
            (libc::POLLIN, 256),
            (libc::POLLPRI, 1024),
        ] {
            if poll.revents & native != 0 {
                bits |= win;
            }
        }
        bits
    }
    fn poll(&self, img: &mut Image, list: u64, n: u32) -> Net<u64> {
        if n == 0 || n > 4096 {
            return Err(INVALID);
        }
        let p = img.writable(list, n as usize * 16).map_err(|_| FAULT)?;
        let mut count = 0;
        for item in img.mem[p..p + n as usize * 16].as_chunks_mut::<16>().0 {
            let id = u64::from_le_bytes(item[..8].try_into().unwrap());
            let mask = u16::from_le_bytes(item[8..10].try_into().unwrap());
            let bits = self.ready(id, mask);
            item[10..12].copy_from_slice(&bits.to_le_bytes());
            count += u64::from(bits != 0);
        }
        Ok(count)
    }
    fn select(&self, img: &mut Image, sets: [u64; 3]) -> Net<u64> {
        let mut any = false;
        let mut count = 0;
        for (set, mask) in sets.into_iter().zip([0x100u16, 0x10, 0x400]) {
            if set == 0 {
                continue;
            }
            let n = get(img, set)?;
            if n > 4096 {
                return Err(INVALID);
            }
            any |= n != 0;
            // The count takes the place of the first one.
            let word = crate::wow::word();
            img.writable(set, ((1 + n) * word) as usize)
                .map_err(|_| FAULT)?;
            let mut ready = 0;
            for i in 1..=n {
                let id = img
                    .read_word(set + u64::from(i * word))
                    .map_err(|_| FAULT)?;
                let bits = self.ready(id, mask);
                if bits & 4 != 0 {
                    return Err(NOT_SOCKET);
                }
                if bits & mask != 0
                    || mask == 0x100 && bits & 2 != 0
                    || mask == 0x400 && bits & 1 != 0
                {
                    ready += 1;
                    img.put_word(set + u64::from(ready * word), id)
                        .map_err(|_| FAULT)?;
                }
            }
            put(img, set, ready)?;
            count += u64::from(ready);
        }
        if !any {
            return Err(INVALID);
        }
        Ok(count)
    }
}

impl Endpoint {
    fn option(
        &mut self,
        img: &mut Image,
        set: bool,
        level: u32,
        opt: u32,
        val: u64,
        len: u64,
    ) -> Net<u64> {
        if (if set { len as u32 } else { get(img, len)? }) < 4 {
            return Err(FAULT);
        }
        let key = (level, opt);
        if let (0xffff, 0x2004 | 0x2005, false) = (level, opt, set) {
            return self.protocol(img, opt == 0x2005, val, len);
        }
        let default = match key {
            (0xffff, 0x1008) if !set => self.kind,
            (0xffff, 0x1007) if !set => match &self.host {
                Some(s) => s.take_error().map_err(wsa)?.map_or(0, wsa),
                None => 0,
            },
            (0xffff, 0x1001 | 0x1002) => 65536,
            (0xffff, 4 | 8 | 0x20 | 0x80 | 0x1005 | 0x1006) | (6, 1) | (41, 27) => 0,
            _ => return Err(10042),
        };
        if !set {
            put(img, val, self.options.get(&key).copied().unwrap_or(default))?;
            put(img, len, 4)?;
        } else {
            let value = get(img, val)?;
            if let Some(s) = &self.host {
                match key {
                    (0xffff, 4) => s.set_reuse_address(value != 0),
                    (0xffff, 8) => s.set_keepalive(value != 0),
                    (0xffff, 0x20) => s.set_broadcast(value != 0),
                    (0xffff, 0x1001) => s.set_send_buffer_size(value as usize),
                    (0xffff, 0x1002) => s.set_recv_buffer_size(value as usize),
                    (0xffff, 0x80) if value & 0xffff != 0 && value >> 16 != 0 => {
                        return Err(UNSUPPORTED);
                    }
                    (0xffff, 0x80) => s.set_linger(if value & 0xffff == 0 {
                        None
                    } else {
                        Some(std::time::Duration::ZERO)
                    }),
                    (6, 1) => s.set_tcp_nodelay(value != 0),
                    (41, 27) => s.set_only_v6(value != 0),
                    _ => Ok(()),
                }
                .map_err(wsa)?;
            }
            self.options.insert(key, value);
        }
        Ok(0)
    }

    /// Writes a WSAPROTOCOL_INFO with what Windows says of its own provider.
    fn protocol(&self, img: &mut Image, wide: bool, out: u64, len: u64) -> Net<u64> {
        const TEXT: usize = 116;
        let size = TEXT + if wide { 512 } else { 256 };
        if (get(img, len)? as usize) < size {
            return Err(FAULT);
        }
        let stream = self.kind == 1;
        let six = self.family == 23;
        let address = if six { 28 } else { 16 };
        let mut info = vec![0; size];
        for (at, value) in [
            (0, if stream { 0x20066 } else { 0x20609 }),
            (16, 8),
            (40, 1),
            (72, 2),
            (76, self.family),
            (80, address),
            (84, address),
            (88, self.kind),
            (92, if stream { 6 } else { 17 }),
            (108, if stream { 0 } else { 0xfff7 }),
        ] {
            info[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        let provider = 0xe70f1aa0_ab8b_11cf_8ca3_00805f48a192_u128.to_be_bytes();
        for (at, from) in [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15]
            .into_iter()
            .enumerate()
        {
            info[20 + at] = provider[from];
        }
        let name = match (stream, six) {
            (true, false) => "MSAFD Tcpip [TCP/IP]",
            (true, true) => "MSAFD Tcpip [TCP/IPv6]",
            (false, false) => "MSAFD Tcpip [UDP/IP]",
            (false, true) => "MSAFD Tcpip [UDP/IPv6]",
        };
        let width = if wide { 2 } else { 1 };
        for (at, letter) in name.bytes().enumerate() {
            info[TEXT + at * width] = letter;
        }
        let at = img.writable(out, size).map_err(|_| FAULT)?;
        img.mem[at..at + size].copy_from_slice(&info);
        put(img, len, size as u32)?;
        Ok(0)
    }

    fn transfer(&self, img: &mut Image, op: &str, cpu: &Cpu) -> Net<u64> {
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let arg = |off| img.read64(cpu.gpr[4] + off).map_err(|_| FAULT);
        let recv = matches!(op, "recv" | "recvfrom" | "WSARecv");
        let wsa_call = matches!(op, "WSARecv" | "WSASend");
        let (ptr, len, flags) = if wsa_call {
            if arg(48)? != 0 || arg(56)? != 0 || c as u32 != 1 {
                return Err(UNSUPPORTED);
            }
            img.offset(b, 16).map_err(|_| FAULT)?;
            img.writable(d, 4).map_err(|_| FAULT)?;
            (
                img.read64(b + 8).map_err(|_| FAULT)?,
                get(img, b)?,
                if recv {
                    get(img, arg(40)?)?
                } else {
                    arg(40)? as u32
                },
            )
        } else {
            (b, c as u32, d as u32)
        };
        if len > i32::MAX as u32 {
            return Err(FAULT);
        }
        if flags & !7 != 0 {
            return Err(UNSUPPORTED);
        }
        let (addr, size) = if matches!(op, "sendto" | "recvfrom") {
            (arg(40)?, arg(48)?)
        } else {
            (0, 0)
        };
        let Some(sock) = &self.host else {
            return Err(if op == "sendto" {
                UNREACHABLE
            } else if self.kind == 2 && recv {
                WOULD_BLOCK
            } else {
                DISCONNECTED
            });
        };
        let n = len as usize;
        let transferred = if recv {
            let p = if n == 0 {
                0
            } else {
                img.writable(ptr, n).map_err(|_| FAULT)?
            };
            let buf = &mut img.mem[p..p + n];
            // SAFETY: the guest range is writable and initialized. Socket::recv
            // only writes bytes and cannot uninitialize any of the buffer.
            let buf = unsafe { std::slice::from_raw_parts_mut(buf.as_mut_ptr().cast(), n) };
            if op == "recvfrom" && addr != 0 {
                if size == 0 {
                    return Err(FAULT);
                }
                let (got, peer) = sock.recv_from_with_flags(buf, flags as i32).map_err(wsa)?;
                put_address(img, addr, size, peer.as_socket().ok_or(FAMILY)?)?;
                got
            } else {
                sock.recv_with_flags(buf, flags as i32).map_err(wsa)?
            }
        } else {
            let p = if n == 0 {
                0
            } else {
                img.offset(ptr, n).map_err(|_| FAULT)?
            };
            let buf = &img.mem[p..p + n];
            if op == "sendto" && addr != 0 {
                let peer = address(img, addr, size as u32)?;
                sock.send_to_with_flags(buf, &peer.into(), flags as i32)
                    .map_err(wsa)?
            } else {
                sock.send_with_flags(buf, flags as i32).map_err(wsa)?
            }
        };
        if wsa_call {
            put(img, d, transferred as u32)?;
            if recv {
                let flags = img.read64(cpu.gpr[4] + 40).map_err(|_| FAULT)?;
                put(img, flags, 0)?;
            }
            Ok(0)
        } else {
            Ok(transferred as u64)
        }
    }
}

impl System {
    pub(super) fn socket_call(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Net<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let arg = |off| img.read64(cpu.gpr[4] + off).map_err(|_| FAULT);
        let sockets = &mut self.sockets;
        match op {
            "socket" | "WSASocketA" | "WSASocketW" => {
                return sockets.socket(a as u32, b as u32, c as u32);
            }
            "closesocket" => return sockets.open.remove(&a).map(|_| 0).ok_or(NOT_SOCKET),
            "select" => return sockets.select(img, [b, c, d]),
            "WSAPoll" => return sockets.poll(img, a, b as u32),
            "WSAAsyncGetHostByName" | "WSACancelAsyncRequest" => return Err(UNSUPPORTED),
            _ => (),
        }
        let s = sockets.handle(a)?;
        match op {
            "bind" | "connect" => {
                let addr = address(img, b, c as u32)?;
                if addr.is_ipv4() != (s.family == 2) {
                    return Err(FAMILY);
                }
                if op == "bind" {
                    if s.local.is_some() {
                        return Err(INVALID);
                    }
                    if let Some(sock) = &s.host {
                        sock.bind(&addr.into()).map_err(wsa)?;
                    }
                    s.local = Some(addr);
                } else if let Some(sock) = &s.host {
                    sock.connect(&addr.into()).map_err(wsa)?;
                } else {
                    if s.mask & 16 != 0 {
                        s.pending |= 16;
                        self.sync.signal(s.event, true);
                    }
                    return Err(UNREACHABLE);
                }
            }
            "listen" => {
                if s.kind != 1 {
                    return Err(UNSUPPORTED);
                }
                if s.local.is_none() {
                    return Err(INVALID);
                }
                if let Some(sock) = &s.host {
                    sock.listen((b as i32).clamp(1, 4096)).map_err(wsa)?;
                }
            }
            "accept" => {
                let (sock, addr) = s.host.as_ref().ok_or(WOULD_BLOCK)?.accept().map_err(wsa)?;
                sock.set_nonblocking(true).map_err(wsa)?;
                if b != 0 {
                    if c == 0 {
                        return Err(FAULT);
                    }
                    put_address(img, b, c, addr.as_socket().ok_or(FAMILY)?)?;
                }
                let family = s.family;
                return sockets.insert(family, 1, Some(sock));
            }
            "getsockname" | "getpeername" => {
                if c == 0 {
                    return Err(FAULT);
                }
                let addr = if let Some(sock) = &s.host {
                    (if op == "getsockname" {
                        sock.local_addr()
                    } else {
                        sock.peer_addr()
                    })
                    .map_err(wsa)?
                    .as_socket()
                    .ok_or(FAMILY)?
                } else if op == "getsockname" {
                    s.local.ok_or(INVALID)?
                } else {
                    return Err(DISCONNECTED);
                };
                put_address(img, b, c, addr)?;
            }
            "setsockopt" | "getsockopt" => {
                return s.option(img, op == "setsockopt", b as u32, c as u32, d, arg(40)?);
            }
            "ioctlsocket" | "WSAIoctl" => {
                let extended = op == "WSAIoctl";
                let ptr = if extended && b as u32 == 0x4004667f {
                    arg(40)?
                } else {
                    c
                };
                let count = if extended { arg(56)? } else { 0 };
                let transferred = match b as u32 {
                    0x8004667e => {
                        if get(img, ptr)? == 0 && s.mask != 0 {
                            return Err(INVALID);
                        }
                        0
                    }
                    0x4004667f => {
                        let mut amount = 0i32;
                        if let Some(sock) = &s.host {
                            // SAFETY: FIONREAD writes one int to the supplied local.
                            if unsafe { libc::ioctl(sock.as_raw_fd(), libc::FIONREAD, &mut amount) }
                                != 0
                            {
                                return Err(wsa(io::Error::last_os_error()));
                            }
                        }
                        put(img, ptr, amount as u32)?;
                        4
                    }
                    0x9800000c if extended && s.kind == 2 => 0,
                    _ => return Err(UNSUPPORTED),
                };
                if count != 0 {
                    put(img, count, transferred)?;
                }
            }
            "send" | "sendto" | "recv" | "recvfrom" | "WSARecv" | "WSASend" => {
                return s.transfer(img, op, cpu);
            }
            "shutdown" | "WSASendDisconnect" => {
                let how = match if op == "WSASendDisconnect" {
                    1
                } else {
                    b as u32
                } {
                    0 => Shutdown::Read,
                    1 => Shutdown::Write,
                    2 => Shutdown::Both,
                    _ => return Err(INVALID),
                };
                s.host
                    .as_ref()
                    .ok_or(DISCONNECTED)?
                    .shutdown(how)
                    .map_err(wsa)?;
            }
            "WSAEventSelect" => {
                if c as u32 != 0 && !self.sync.is_event(b) {
                    return Err(INVALID);
                }
                s.event = b;
                s.mask = c as u32;
                s.pending = 0;
            }
            "WSAEnumNetworkEvents" => {
                let p = img.writable(c, 44).map_err(|_| FAULT)?;
                if b != 0 && !self.sync.signal(b, false) {
                    return Err(INVALID);
                }
                img.mem[p..p + 44].fill(0);
                put(img, c, s.pending)?;
                if s.pending & 16 != 0 {
                    put(img, c + 20, UNREACHABLE)?;
                }
                s.pending = 0;
            }
            _ => return Err(UNSUPPORTED),
        }
        Ok(0)
    }
}
