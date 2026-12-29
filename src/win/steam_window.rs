//! Tells the Steam session that the game has a window.
//!
//! Black draws on its own Android surface, so the session's compositor never
//! sees one. Steam then keeps its launch screen in front, and its spinner is
//! rendered behind the game at 60 Hz. On Adreno 840 that takes 1.3 ms of GPU
//! time each turn and lowers Hades II from 165 to 138 FPS. An empty window
//! that carries the app id takes the focus instead, and it never repaints.
use std::io::{Error, Read, Result, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

const CARDINAL: u32 = 6;
const STRING: u32 = 31;
const WM_NAME: u32 = 39;

/// The window lives as long as the connection.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(super) struct Window(#[allow(dead_code)] UnixStream);

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
impl Window {
    pub(super) fn open(app: u32) -> Result<Self> {
        let display = std::env::var("DISPLAY").map_err(|_| Error::other("no X display"))?;
        let number = number(&display).ok_or_else(|| Error::other("not a local X display"))?;
        let root = std::env::var("DDNATV_ROOT").unwrap_or_default();
        let mut stream = UnixStream::connect(format!("{root}/tmp/.X11-unix/X{number}"))?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        create(&mut stream, app)?;
        Ok(Self(stream))
    }
}

fn number(display: &str) -> Option<u32> {
    let (host, rest) = display.split_once(':')?;
    if !matches!(host, "" | "unix") {
        return None;
    }
    rest.split('.').next()?.parse().ok()
}

fn request(op: u8, detail: u8, body: &[u8]) -> Vec<u8> {
    let words = body.len().div_ceil(4) + 1;
    let mut out = vec![op, detail];
    out.extend((words as u16).to_le_bytes());
    out.extend(body);
    out.resize(words * 4, 0);
    out
}

fn property(window: u32, name: u32, kind: u32, format: u8, data: &[u8]) -> Vec<u8> {
    let count = data.len() as u32 / u32::from(format / 8);
    let words = [window, name, kind, u32::from(format), count];
    let mut body = words.map(u32::to_le_bytes).concat();
    body.extend(data);
    request(18, 0, &body)
}

fn create(x: &mut (impl Read + Write), app: u32) -> Result<()> {
    // Little endian, protocol 11.0, no authorization.
    x.write_all(&[b'l', 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0])?;
    let mut head = [0; 8];
    x.read_exact(&mut head)?;
    let mut setup = vec![0; usize::from(u16::from_le_bytes([head[6], head[7]])) * 4];
    x.read_exact(&mut setup)?;
    if head[0] != 1 {
        return Err(Error::other("the X server refused the connection"));
    }
    let bytes = |at: usize, n: usize| {
        setup
            .get(at..at + n)
            .ok_or_else(|| Error::other("short X setup"))
    };
    let word = |at| bytes(at, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let short = |at| bytes(at, 2).map(|b| u16::from_le_bytes(b.try_into().unwrap()));
    let window = word(4)?;
    // The first screen follows the vendor name and the pixmap formats.
    let screen =
        32 + usize::from(short(16)?).next_multiple_of(4) + usize::from(bytes(21, 1)?[0]) * 8;
    let (root, width, height) = (word(screen)?, short(screen + 20)?, short(screen + 22)?);

    let name = b"STEAM_GAME";
    let mut body = vec![name.len() as u8, 0, 0, 0];
    body.extend(name);
    x.write_all(&request(16, 0, &body))?;
    let mut reply = [0; 32];
    x.read_exact(&mut reply)?;
    if reply[0] != 1 {
        return Err(Error::other("no STEAM_GAME atom"));
    }
    let game = u32::from_le_bytes(reply[8..12].try_into().unwrap());

    // At the origin, without a border, with a black background.
    let mut body = [window, root, 0].map(u32::to_le_bytes).concat();
    for v in [width, height, 0, 1] {
        body.extend(v.to_le_bytes());
    }
    body.extend([0u32, 2, 0].map(u32::to_le_bytes).concat());
    let mut out = request(1, 0, &body);
    out.extend(property(window, WM_NAME, STRING, 8, b"Black"));
    out.extend(property(window, game, CARDINAL, 32, &app.to_le_bytes()));
    out.extend(request(8, 0, &window.to_le_bytes()));
    // Ask for the focus: a reply proves that the server took the requests before.
    out.extend(request(43, 0, &[]));
    x.write_all(&out)?;
    loop {
        x.read_exact(&mut reply)?;
        match reply[0] {
            0 => {
                return Err(Error::other(format!(
                    "X error {} in request {}",
                    reply[1], reply[10]
                )));
            }
            1 => return Ok(()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_displays_have_a_socket() {
        assert_eq!(number(":1"), Some(1));
        assert_eq!(number("unix:0.0"), Some(0));
        assert_eq!(number("host:0"), None);
        assert_eq!(number("wayland-0"), None);
    }

    fn setup() -> Vec<u8> {
        let mut data = vec![0; 32 + 8 + 2 * 8 + 40];
        data[4..8].copy_from_slice(&0x60_0000u32.to_le_bytes());
        data[16] = 6; // the vendor name takes eight bytes with padding
        data[21] = 2;
        let screen = 32 + 8 + 16;
        data[screen..screen + 4].copy_from_slice(&0x2a_u32.to_le_bytes());
        data[screen + 20..screen + 24].copy_from_slice(&[0xe0, 0x0b, 0x70, 0x07]);
        let mut out = vec![1, 0, 11, 0, 0, 0, (data.len() / 4) as u8, 0];
        out.extend(data);
        out
    }

    fn serve(last: [u8; 32]) -> (Result<()>, Vec<u8>) {
        let (mut client, mut server) = UnixStream::pair().unwrap();
        let thread = std::thread::spawn(move || {
            let mut hello = [0; 12];
            server.read_exact(&mut hello).unwrap();
            assert_eq!(hello, [b'l', 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            server.write_all(&setup()).unwrap();
            let mut atom = [0; 20];
            server.read_exact(&mut atom).unwrap();
            assert_eq!(&atom[..8], &[16, 0, 5, 0, 10, 0, 0, 0]);
            assert_eq!(&atom[8..18], b"STEAM_GAME");
            let mut reply = [0; 32];
            (reply[0], reply[8]) = (1, 77);
            server.write_all(&reply).unwrap();
            // An unrelated event may arrive first.
            server.write_all(&[34; 32]).unwrap();
            server.write_all(&last).unwrap();
            let mut rest = Vec::new();
            server.read_to_end(&mut rest).unwrap();
            rest
        });
        let result = create(&mut client, 1_145_350);
        drop(client);
        (result, thread.join().unwrap())
    }

    #[test]
    fn maps_a_window_that_carries_the_app() {
        let mut done = [0; 32];
        done[0] = 1;
        let (result, sent) = serve(done);
        result.unwrap();
        let mut requests = Vec::new();
        let mut rest = &sent[..];
        while !rest.is_empty() {
            let len = usize::from(u16::from_le_bytes([rest[2], rest[3]])) * 4;
            requests.push(&rest[..len]);
            rest = &rest[len..];
        }
        let ops: Vec<u8> = requests.iter().map(|r| r[0]).collect();
        assert_eq!(ops, [1, 18, 18, 8, 43]);
        let words = |r: &[u8]| -> Vec<u32> {
            r.chunks(4)
                .map(|w| u32::from_le_bytes(w.try_into().unwrap()))
                .collect()
        };
        let size = 0x0770_0be0;
        assert_eq!(
            words(requests[0])[1..],
            [0x60_0000, 0x2a, 0, size, 1 << 16, 0, 2, 0]
        );
        assert_eq!(&requests[1][24..29], b"Black");
        assert_eq!(
            words(requests[2])[1..],
            [0x60_0000, 77, CARDINAL, 32, 1, 1_145_350]
        );
        assert_eq!(words(requests[3])[1..], [0x60_0000]);
    }

    #[test]
    fn a_protocol_error_is_reported() {
        let mut error = [0; 32];
        (error[1], error[10]) = (3, 1);
        assert_eq!(
            serve(error).0.unwrap_err().to_string(),
            "X error 3 in request 1"
        );
    }
}
