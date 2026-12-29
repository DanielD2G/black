use super::Location;
use std::sync::atomic::{AtomicI32, Ordering::*};

static LOG: AtomicI32 = AtomicI32::new(-1);
#[cfg(target_os = "android")]
static LOGD: AtomicI32 = AtomicI32::new(-1);

// Pin a duplicate for the lifetime of the process. Replacing or closing it
// concurrently with a fatal signal could redirect a write to an unrelated fd.
#[cfg(any(test, all(target_os = "android", feature = "apk")))]
#[unsafe(no_mangle)]
pub(super) extern "C" fn black_crash_fd(fd: i32) {
    let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
    if copy >= 0 && LOG.compare_exchange(-1, copy, Release, Relaxed).is_err() {
        unsafe { libc::close(copy) };
    }
}

pub(super) fn prepare() {
    #[cfg(target_os = "android")]
    {
        use std::os::{fd::IntoRawFd, unix::net::UnixDatagram};
        if let Ok(socket) = UnixDatagram::unbound()
            && socket.set_nonblocking(true).is_ok()
            && socket.connect("/dev/socket/logdw").is_ok()
        {
            LOGD.store(socket.into_raw_fd(), Release);
        }
    }
}

struct Line {
    bytes: [u8; 256],
    len: usize,
}

impl Line {
    fn push(&mut self, text: &[u8]) {
        let end = self.len + text.len();
        self.bytes[self.len..end].copy_from_slice(text);
        self.len = end;
    }

    fn number(&mut self, label: &[u8], mut n: u64, base: u64) {
        self.push(label);
        let mut buf = [0; 20];
        let mut i = buf.len();
        loop {
            i -= 1;
            buf[i] = b"0123456789abcdef"[(n % base) as usize];
            n /= base;
            if n == 0 {
                break;
            }
        }
        self.push(&buf[i..]);
    }

    fn write(&self, fd: i32, start: usize) {
        if fd >= 0 {
            unsafe { libc::write(fd, self.bytes.as_ptr().add(start).cast(), self.len - start) };
        }
    }
}

pub(super) fn report(sig: i32, guest_tid: u32, pc: u64, loc: &Location) {
    #[cfg(target_os = "android")]
    let (tid, errno) = unsafe { (libc::gettid() as u64, *libc::__errno()) };
    #[cfg(not(target_os = "android"))]
    let tid = unsafe { libc::pthread_self() } as u64;
    let mut line = Line {
        bytes: [0; 256],
        len: 0,
    };
    #[cfg(target_os = "android")]
    {
        // logd's packed logdw header: main buffer, thread id and realtime.
        // No liblog calls, lazy socket setup or logging thread on this path.
        let mut ts = unsafe { std::mem::zeroed() };
        unsafe { libc::clock_gettime(libc::CLOCK_REALTIME, &mut ts) };
        line.push(&[0]);
        line.push(&(tid as u16).to_le_bytes());
        line.push(&(ts.tv_sec as u32).to_le_bytes());
        line.push(&(ts.tv_nsec as u32).to_le_bytes());
        line.push(b"\x06BlackJIT\0");
    }
    let start = line.len;
    let ip = loc
        .site
        .filter(|s| s.completed() != u64::MAX)
        .map_or(loc.ip, |s| s.ip);
    line.number(b"Black fatal sig=", sig as u64, 10);
    line.number(b" tid=", tid, 10);
    line.number(b" guest_tid=", guest_tid.into(), 10);
    line.number(b" ip=0x", ip, 16);
    line.number(b" block=0x", loc.block as u64, 16);
    line.number(b" pc=0x", pc, 16);
    line.push(b"\n");
    line.write(LOG.load(Acquire), start);
    #[cfg(target_os = "android")]
    {
        line.push(&[0]);
        line.write(LOGD.load(Acquire), 0);
        line.len -= 1;
    }
    line.write(libc::STDERR_FILENO, start);
    #[cfg(target_os = "android")]
    unsafe {
        *libc::__errno() = errno
    };
}
