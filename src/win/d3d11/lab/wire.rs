use snow::{Builder, TransportState};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

const CHACHA: &str = "Noise_KK_25519_ChaChaPoly_SHA256";
const AES: &str = "Noise_KK_25519_AESGCM_SHA256";
const PURPOSE: &[u8] = b"DroidDeck Black | local test | GPU batches v1";
const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;
const WAIT: Duration = Duration::from_secs(5);
pub const MAX: usize = 65535 - 16;
pub type Key = [u8; 32];

fn local_protocol() -> &'static str {
    // Both endpoints run on the same host. Never negotiate a fallback on the socket.
    if std::arch::is_aarch64_feature_detected!("aes")
        && std::arch::is_aarch64_feature_detected!("pmull")
    {
        AES
    } else {
        CHACHA
    }
}

fn bad(_: impl std::fmt::Debug) -> io::Error {
    ErrorKind::InvalidData.into()
}

pub struct Ticket {
    protocol: &'static str,
    private: Zeroizing<Vec<u8>>,
    pub public: Key,
    deadline: Instant,
}
impl Ticket {
    pub fn new() -> io::Result<Self> {
        Self::generate(local_protocol())
    }
    fn generate(protocol: &'static str) -> io::Result<Self> {
        let pair = Builder::new(protocol.parse().map_err(bad)?)
            .generate_keypair()
            .map_err(bad)?;
        Ok(Self {
            protocol,
            private: Zeroizing::new(pair.private),
            public: pair.public.try_into().map_err(bad)?,
            deadline: Instant::now() + Duration::from_secs(15),
        })
    }
    fn accept(self, mut stream: TcpStream, peer: Key, client: bool) -> io::Result<Link> {
        if stream.peer_addr()?.ip() != LOCAL
            || stream.local_addr()?.ip() != LOCAL
            || Instant::now() >= self.deadline
            || peer == [0; 32]
            || peer == self.public
        {
            return Err(ErrorKind::PermissionDenied.into());
        }
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(WAIT))?;
        stream.set_write_timeout(Some(WAIT))?;
        let b = Builder::new(self.protocol.parse().map_err(bad)?)
            .prologue(PURPOSE)
            .map_err(bad)?
            .local_private_key(&self.private)
            .map_err(bad)?
            .remote_public_key(&peer)
            .map_err(bad)?;
        let mut h = if client {
            b.build_initiator()
        } else {
            b.build_responder()
        }
        .map_err(bad)?;
        let mut record = [0; 48];
        let end = self.deadline.min(Instant::now() + WAIT);
        for send in [client, !client] {
            if send {
                if h.write_message(&[], &mut record).map_err(bad)? != record.len() {
                    return Err(bad(()));
                }
                stream.write_all(&record)?;
            } else {
                let mut payload = [0; 48];
                read_until(&mut stream, &mut record, end)?;
                if h.read_message(&record, &mut payload).map_err(bad)? != 0 {
                    return Err(bad(()));
                }
            }
        }
        if !h.is_handshake_finished() || Instant::now() >= end {
            return Err(bad(()));
        }
        Ok(Link {
            stream,
            state: h.into_transport_mode().map_err(bad)?,
            buffer: vec![0; MAX + 18],
            partial: 0,
            receiver: client,
        })
    }
    #[cfg(any(feature = "apk", test))]
    pub fn connect(self, port: u16, peer: Key) -> io::Result<Link> {
        if port < 1024 || Instant::now() >= self.deadline {
            return Err(ErrorKind::PermissionDenied.into());
        }
        let stream = TcpStream::connect_timeout(&std::net::SocketAddr::from((LOCAL, port)), WAIT)?;
        self.accept(stream, peer, true)
    }
}
pub struct Endpoint {
    ticket: Ticket,
    socket: TcpListener,
}
impl Endpoint {
    pub fn new() -> io::Result<Self> {
        Self::bind(Ticket::new()?)
    }
    fn bind(ticket: Ticket) -> io::Result<Self> {
        let socket = TcpListener::bind((LOCAL, 0))?;
        socket.set_nonblocking(true)?;
        Ok(Self {
            ticket: Ticket {
                deadline: Instant::now() + Duration::from_secs(40),
                ..ticket
            },
            socket,
        })
    }
    pub fn address(&self) -> io::Result<(u16, Key)> {
        Ok((self.socket.local_addr()?.port(), self.ticket.public))
    }
    pub fn listen(self, peer: Key) -> io::Result<Link> {
        loop {
            match self.socket.accept() {
                Ok((s, _)) => {
                    drop(self.socket);
                    s.set_nonblocking(false)?;
                    return self.ticket.accept(s, peer, false);
                }
                Err(e)
                    if e.kind() == ErrorKind::WouldBlock
                        && Instant::now() < self.ticket.deadline =>
                {
                    std::thread::sleep(Duration::from_millis(1))
                }
                Err(e) => return Err(e),
            }
        }
    }
}
fn read_until(s: &mut TcpStream, mut bytes: &mut [u8], end: Instant) -> io::Result<()> {
    while !bytes.is_empty() {
        if Instant::now() >= end {
            return Err(ErrorKind::TimedOut.into());
        }
        match s.read(bytes) {
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(n) => bytes = &mut bytes[n..],
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
pub struct Link {
    stream: TcpStream,
    state: TransportState,
    buffer: Vec<u8>,
    partial: usize,
    receiver: bool,
}
impl Link {
    #[cfg(all(feature = "apk", any(target_os = "android", black_mac_vulkan)))]
    pub fn shutdown_handle(&self) -> io::Result<TcpStream> {
        self.stream.try_clone()
    }
    pub fn feedback_ready(&self) -> io::Result<bool> {
        use std::os::fd::AsRawFd;
        let mut feedback = [0u8; 2 + 24 + 16];
        let n = unsafe {
            libc::recv(
                self.stream.as_raw_fd(),
                feedback.as_mut_ptr().cast(),
                feedback.len(),
                libc::MSG_PEEK | libc::MSG_DONTWAIT,
            )
        };
        if n < 0 {
            let error = io::Error::last_os_error();
            return match error.kind() {
                ErrorKind::WouldBlock | ErrorKind::Interrupted => Ok(false),
                _ => Err(error),
            };
        }
        if n == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        if n >= 2 && feedback[..2] != 40u16.to_le_bytes() {
            return Err(bad(()));
        }
        Ok(n as usize == feedback.len())
    }
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    pub fn wait_readable(&self, limit: Duration) -> io::Result<()> {
        use std::os::fd::AsRawFd;
        let mut fd = libc::pollfd {
            fd: self.stream.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = limit.as_millis().min(i32::MAX as u128) as i32;
        if ms == 0 {
            std::thread::sleep(limit);
        } else if unsafe { libc::poll(&mut fd, 1, ms) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != ErrorKind::Interrupted {
                return Err(error);
            }
        }
        Ok(())
    }
    pub fn send(&mut self, data: &[u8]) -> io::Result<()> {
        if self.partial != 0 || data.is_empty() || data.len() > MAX {
            return Err(bad(()));
        }
        let len = ((data.len() + 16) as u16).to_le_bytes();
        self.buffer[..2].copy_from_slice(&len);
        let written = self
            .state
            .write_message_with_additional_data(&len, data, &mut self.buffer[2..])
            .map_err(bad)?;
        self.stream.write_all(&self.buffer[..written + 2])
    }
    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    pub fn receive_exact(&mut self, out: &mut [u8], wait: bool) -> io::Result<bool> {
        use std::os::fd::AsRawFd;
        if out.is_empty() || out.len() > MAX || self.partial > out.len() + 18 {
            return Err(bad(()));
        }
        let record = &mut self.buffer[..out.len() + 18];
        let want = ((out.len() + 16) as u16).to_le_bytes();
        let deadline = Instant::now() + WAIT;
        loop {
            if self.partial >= 2 && record[..2] != want {
                return Err(bad(()));
            }
            if self.partial == record.len() {
                break;
            }
            let dst = &mut record[self.partial..];
            if wait {
                let n = if self.partial < 2 {
                    2 - self.partial
                } else {
                    dst.len()
                };
                read_until(&mut self.stream, &mut dst[..n], deadline)?;
                self.partial += n;
            } else {
                let n = unsafe {
                    libc::recv(
                        self.stream.as_raw_fd(),
                        dst.as_mut_ptr().cast(),
                        dst.len(),
                        libc::MSG_DONTWAIT,
                    )
                };
                if n == 0 {
                    return Err(ErrorKind::UnexpectedEof.into());
                }
                if n < 0 {
                    let e = io::Error::last_os_error();
                    return match e.kind() {
                        ErrorKind::WouldBlock | ErrorKind::Interrupted => Ok(false),
                        _ => Err(e),
                    };
                }
                self.partial += n as usize;
            }
        }
        let n = self
            .state
            .read_message_with_additional_data(&want, &record[2..], out)
            .map_err(bad)?;
        if n != out.len() {
            return Err(bad(()));
        }
        self.partial = 0;
        Ok(true)
    }

    #[cfg(any(feature = "apk", test))]
    pub fn recv_bulk(&mut self, out: &mut [u8]) -> io::Result<()> {
        let size = out
            .len()
            .checked_sub(16)
            .filter(|n| *n > 0)
            .ok_or_else(|| bad(()))?;
        for start in (0..size).step_by(MAX) {
            let end = (start + MAX).min(size);
            if self.recv(&mut out[start..end + 16])? != end - start {
                return Err(bad(()));
            }
        }
        Ok(())
    }

    pub fn recv(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.partial != 0 {
            return Err(bad(()));
        }
        let mut header = [0; 2];
        let mut deadline = Instant::now() + WAIT;
        if self.receiver {
            // A game may spend several seconds loading assets between GPU batches.
            let idle = deadline + Duration::from_secs(25);
            loop {
                match self.stream.read(&mut header) {
                    Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                    Ok(n) => {
                        deadline = Instant::now() + WAIT;
                        read_until(&mut self.stream, &mut header[n..], deadline)?;
                        break;
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                        ) && Instant::now() < idle => {}
                    Err(e) => return Err(e),
                }
            }
        } else {
            read_until(&mut self.stream, &mut header, deadline)?;
        }
        let n = u16::from_le_bytes(header) as usize;
        if n <= 16 || n - 16 > out.len() {
            return Err(bad(()));
        }
        read_until(&mut self.stream, &mut self.buffer[..n], deadline)?;
        self.state
            .read_message_with_additional_data(&header, &self.buffer[..n], out)
            .map_err(bad)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn connected() -> (Link, Link) {
        connected_with(local_protocol())
    }
    fn connected_with(protocol: &'static str) -> (Link, Link) {
        let vm = Endpoint::bind(Ticket::generate(protocol).unwrap()).unwrap();
        let apk = Ticket::generate(protocol).unwrap();
        let (port, peer) = vm.address().unwrap();
        let key = apk.public;
        let t = std::thread::spawn(move || apk.connect(port, peer).unwrap());
        (vm.listen(key).unwrap(), t.join().unwrap())
    }

    #[test]
    fn both_local_protocols_require_matching_peers() {
        for (protocol, other) in [(AES, CHACHA), (CHACHA, AES)] {
            let (mut vm, mut apk) = connected_with(protocol);
            let mut out = [0; 32];
            vm.send(b"request").unwrap();
            assert_eq!(apk.recv(&mut out).unwrap(), 7);
            assert_eq!(&out[..7], b"request");
            apk.send(b"feedback").unwrap();
            assert_eq!(vm.recv(&mut out).unwrap(), 8);
            assert_eq!(&out[..8], b"feedback");

            let vm = Endpoint::bind(Ticket::generate(protocol).unwrap()).unwrap();
            let apk = Ticket::generate(other).unwrap();
            let (port, peer) = vm.address().unwrap();
            let key = apk.public;
            let client = std::thread::spawn(move || apk.connect(port, peer).is_err());
            assert!(vm.listen(key).is_err());
            assert!(client.join().unwrap());
        }
    }

    #[test]
    #[ignore = "paired local renderer transport measurement"]
    fn measure_frame_transfers() {
        fn measure(protocol: &'static str, burst: bool) -> u128 {
            const FRAMES: u8 = 8;
            let (mut vm, mut apk) = connected_with(protocol);
            // Model a 31-packet geometry stream, a split command batch and an optional 4 MiB upload.
            let mut lengths = vec![MAX - 23; 22];
            lengths.extend([7552; 9]);
            lengths.extend([MAX; 4]);
            lengths.push(11200);
            if burst {
                lengths.extend([MAX - 27; 64]);
                lengths.push(2816);
            }
            let payload: Vec<u8> = (0..MAX).map(|i| i as u8).collect();
            let mut expected = payload.clone();
            let mut out = vec![0; MAX + 16];
            let sizes = lengths.clone();
            let tx = std::thread::spawn(move || {
                let mut data = payload;
                let mut ack = [0; 24];
                let mut elapsed = Duration::ZERO;
                for frame in 0..=FRAMES {
                    let start = Instant::now();
                    data[1] = frame;
                    for (i, &len) in sizes.iter().enumerate() {
                        data[0] = i as u8;
                        vm.send(&data[..len]).unwrap();
                    }
                    assert_eq!(vm.recv(&mut ack).unwrap(), 24);
                    assert_eq!(ack, [frame; 24]);
                    if frame != 0 {
                        elapsed += start.elapsed();
                    }
                }
                elapsed.as_micros() / u128::from(FRAMES)
            });
            for frame in 0..=FRAMES {
                expected[1] = frame;
                for (i, &len) in lengths.iter().enumerate() {
                    expected[0] = i as u8;
                    assert_eq!(apk.recv(&mut out).unwrap(), len);
                    assert_eq!(&out[..len], &expected[..len]);
                }
                apk.send(&[frame; 24]).unwrap();
            }
            tx.join().unwrap()
        }
        for burst in [false, true] {
            for n in 0..36 {
                let (chacha, aes) = if n % 2 == 0 {
                    (measure(CHACHA, burst), measure(AES, burst))
                } else {
                    let aes = measure(AES, burst);
                    (measure(CHACHA, burst), aes)
                };
                if n >= 4 {
                    eprintln!("frame_transfer burst={burst} chacha_us={chacha} aes_us={aes}");
                }
            }
        }
    }

    #[test]
    #[ignore = "manual measurement of authenticated texture transfers"]
    fn measure_renderer_link() {
        let (mut vm, mut apk) = connected();
        let packets = 128;
        let send = std::thread::spawn(move || {
            let mut data: Vec<_> = (0..MAX).map(|i| i as u8).collect();
            let start = Instant::now();
            for i in 0..packets {
                data[0] = i as u8;
                vm.send(&data).unwrap();
            }
            let mut ack = [0u8; 1];
            assert_eq!(vm.recv(&mut ack).unwrap(), 1);
            assert_eq!(ack, [1]);
            start.elapsed()
        });
        let mut expected: Vec<_> = (0..MAX).map(|i| i as u8).collect();
        let mut out = vec![0; MAX + 16];
        for i in 0..packets {
            expected[0] = i as u8;
            assert_eq!(apk.recv(&mut out).unwrap(), MAX);
            assert_eq!(&out[..MAX], &expected);
        }
        apk.send(&[1]).unwrap();
        let elapsed = send.join().unwrap();
        eprintln!(
            "renderer_link bytes={} elapsed_us={}",
            MAX * packets,
            elapsed.as_micros()
        );
    }

    #[test]
    fn only_authenticated_receiver_can_wait_across_idle_reads() {
        let (mut vm, mut apk) = connected();
        for link in [&mut vm, &mut apk] {
            link.stream
                .set_read_timeout(Some(Duration::from_millis(12)))
                .unwrap();
        }
        assert!(matches!(
            vm.recv(&mut [0; 4]).unwrap_err().kind(),
            ErrorKind::WouldBlock | ErrorKind::TimedOut
        ));
        let send = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(65));
            vm.send(b"test").unwrap();
        });
        let mut data = [0; 4];
        assert_eq!(apk.recv(&mut data).unwrap(), data.len());
        assert_eq!(&data, b"test");
        send.join().unwrap();
        assert_eq!(
            apk.recv(&mut data).unwrap_err().kind(),
            ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn polls_feedback_without_consuming_it() {
        let (mut vm, mut apk) = connected();
        assert!(!vm.feedback_ready().unwrap());
        apk.send(&[7; 24]).unwrap();
        let end = Instant::now() + WAIT;
        while !vm.feedback_ready().unwrap() {
            assert!(Instant::now() < end);
            std::thread::yield_now();
        }
        let mut ack = [0; 24];
        assert_eq!(vm.recv(&mut ack).unwrap(), 24);
        assert_eq!(ack, [7; 24]);
        assert!(!vm.feedback_ready().unwrap());
        drop(apk);
        while matches!(vm.feedback_ready(), Ok(false)) {
            assert!(Instant::now() < end);
            std::thread::yield_now();
        }
        assert!(vm.feedback_ready().is_err());
    }
    #[test]
    fn reads_partial_records_without_blocking_a_fence_poll() {
        let (mut vm, mut apk) = connected();
        let text = vec![3u8; MAX];
        let mut out = vec![0u8; MAX];
        let mut record = vec![0u8; MAX + 16];
        let len = u16::MAX.to_le_bytes();
        apk.state
            .write_message_with_additional_data(&len, &text, &mut record)
            .unwrap();
        assert!(!vm.receive_exact(&mut out, false).unwrap());
        apk.stream.write_all(&len).unwrap();
        apk.stream.write_all(&record[..50]).unwrap();
        let end = Instant::now() + WAIT;
        while vm.partial < 52 {
            assert!(!vm.receive_exact(&mut out, false).unwrap());
            assert!(Instant::now() < end);
            std::thread::yield_now();
        }
        assert!(vm.send(&[0; 4]).is_err());
        apk.stream.write_all(&record[50..]).unwrap();
        assert!(vm.receive_exact(&mut out, true).unwrap());
        assert_eq!(out, text);
        apk.send(&[9; 24]).unwrap();
        assert_eq!(vm.recv(&mut out).unwrap(), 24);
        assert_eq!(&out[..24], &[9; 24]);
        apk.send(&[0; 5]).unwrap();
        assert!(vm.receive_exact(&mut out, true).is_err());
    }

    #[test]
    fn rejects_expired_ticket_and_invalid_port() {
        let mut expired = Ticket::new().unwrap();
        let vm = Endpoint::new().unwrap();
        let (port, peer) = vm.address().unwrap();
        expired.deadline = Instant::now();
        assert!(expired.connect(port, peer).is_err());
        assert!(Ticket::new().unwrap().connect(443, peer).is_err());
    }
    #[test]
    fn bulk_records_share_tag_space_and_require_exact_lengths() {
        let (mut vm, mut apk) = connected();
        let send = std::thread::spawn(move || {
            vm.send(&vec![0x42; MAX]).unwrap();
            vm.send(&vec![0x43; MAX]).unwrap();
            vm.send(&[0x44; 5]).unwrap();
            vm.send(&[1; 7]).unwrap();
            vm.send(&[1; 4]).unwrap();
        });
        let mut out = vec![0; 2 * MAX + 5 + 16];
        apk.recv_bulk(&mut out).unwrap();
        assert!(out[..MAX].iter().all(|&x| x == 0x42));
        assert!(out[MAX..2 * MAX].iter().all(|&x| x == 0x43));
        assert_eq!(&out[2 * MAX..2 * MAX + 5], &[0x44; 5]);
        assert!(apk.recv_bulk(&mut out[..16]).is_err());
        assert!(apk.recv_bulk(&mut out[..16 + 5]).is_err());
        assert!(apk.recv_bulk(&mut out[..16 + 5]).is_err());
        send.join().unwrap();
    }

    #[test]
    fn rejects_invalid_length() {
        let (mut vm, mut apk) = connected();
        assert!(vm.send(&[]).is_err());
        assert!(vm.send(&vec![1; MAX + 1]).is_err());
        let data = vec![0x42; MAX];
        let t = std::thread::spawn(move || {
            vm.send(&data).unwrap();
            vm.stream.write_all(&16u16.to_le_bytes()).unwrap();
        });
        let mut got = vec![0; MAX];
        assert_eq!(apk.recv(&mut got).unwrap(), MAX);
        assert!(got.iter().all(|&b| b == 0x42));
        assert!(apk.recv(&mut got).is_err());
        t.join().unwrap();
    }
    #[test]
    fn rejects_unpinned_clients() {
        let vm = Endpoint::new().unwrap();
        let expected = Ticket::new().unwrap();
        let outsider = Ticket::new().unwrap();
        let (port, peer) = vm.address().unwrap();
        let t = std::thread::spawn(move || outsider.connect(port, peer).is_err());
        assert!(vm.listen(expected.public).is_err());
        assert!(t.join().unwrap());
    }
    #[test]
    fn rejects_replay() {
        let (mut vm, mut apk) = connected();
        vm.send(b"one").unwrap();
        let mut out = [0; 3];
        assert_eq!(apk.recv(&mut out).unwrap(), 3);
        vm.stream.write_all(&vm.buffer[..21]).unwrap();
        assert!(apk.recv(&mut out).is_err());
    }
    #[test]
    fn rejects_tampered_ciphertext() {
        let (mut vm, mut apk) = connected();
        let mut buf = [0u8; 21];
        let header = 19u16.to_le_bytes();
        buf[..2].copy_from_slice(&header);
        vm.state
            .write_message_with_additional_data(&header, b"one", &mut buf[2..])
            .unwrap();
        buf[2] ^= 1;
        vm.stream.write_all(&buf).unwrap();
        assert!(apk.recv(&mut [0; 3]).is_err());
    }
    #[test]
    fn rejects_wrong_server() {
        let vm = Endpoint::new().unwrap();
        let apk = Ticket::new().unwrap();
        let (port, _) = vm.address().unwrap();
        let wrong = Ticket::new().unwrap().public;
        let key = apk.public;
        let t = std::thread::spawn(move || apk.connect(port, wrong).is_err());
        assert!(vm.listen(key).is_err());
        assert!(t.join().unwrap());
    }
}
