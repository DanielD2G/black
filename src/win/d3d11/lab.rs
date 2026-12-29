use super::dxbc;
use crate::pe::Result;
use crate::win::xinput::BlackPad;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

#[cfg(feature = "apk")]
pub(in crate::win) mod receiver;
mod wire;
pub(in crate::win) use wire::{Link, MAX};

mod commands;
#[cfg(black_mac_vulkan)]
mod profile;
#[cfg(feature = "apk")]
mod render;
pub(super) use commands::Client;

const SETUP: u32 = 30;
pub(in crate::win) const INITIAL_INPUT: u32 = 1;
const FRAME: u32 = 31;
const BATCH: u32 = 32;
const LARGE: u32 = 33;
const READBACK: u32 = 34;
const POLL: u32 = 35;
const RESET: u32 = 36;
const TIMED_FRAME: u32 = 37;
const FRAME_QUERIES: usize = 64;
const ACK: u32 = 3;
pub(in crate::win) const FINISH: u32 = 5;

const TARGET: u32 = 40;
const CLEAR: u32 = 41;
const SHADER: u32 = 42;
const DROP_SHADER: u32 = 43;
const PROGRAM: u32 = 44;
const DROP_PROGRAM: u32 = 45;
const DRAW: u32 = 46;
const FLUSH: u32 = 47;
const OFFSCREEN: u32 = 48;
const COMPUTE: u32 = 49;
const DROP_COMPUTE: u32 = 50;
const DISPATCH: u32 = 51;
pub(super) const CREATE_QUERY: u32 = 52;
pub(super) const MARK_QUERY: u32 = 53;
pub(super) const DROP_QUERY: u32 = 54;
pub(super) const BLEND: u32 = 55;
pub(super) const RASTER: u32 = 56;
pub(super) const SCISSOR: u32 = 60;
pub(super) const STENCIL: u32 = 61;
const QUERY_REPLY: usize = 32;
const MAX_REPEAT: u32 = 256;
fn repeat_limit(threads: [u32; 3], groups: [u32; 3]) -> u32 {
    let invocations = threads.into_iter().chain(groups).product::<u32>();
    MAX_REPEAT.min((1 << 26) / invocations)
}
const MAX_DRAWS: usize = 32768;
const MAX_PAYLOAD: usize = 64 << 20;
const MAX_ARGS: usize = 128;
const DRAW_HEAD: usize = 16;

pub(in crate::win) fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}
fn put(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}
pub(in crate::win) fn append<const N: usize>(bytes: &mut Vec<u8>, values: [u32; N]) {
    for v in values {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
}
fn private_dir(path: &Path) -> io::Result<u32> {
    let metadata = fs::symlink_metadata(path)?;
    if !path.is_absolute()
        || !metadata.is_dir()
        || metadata.mode() & 0o077 != 0
        || metadata.uid() != unsafe { libc::geteuid() }
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(metadata.uid())
}

#[cfg(all(black_mac_vulkan, feature = "apk"))]
pub fn mac_lab_receiver(path: &Path) -> io::Result<()> {
    let uid = private_dir(path)?;
    let mut offer = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path.join("offer"))?;
    let info = offer.metadata()?;
    if !info.is_file() || info.len() != 34 || info.uid() != uid {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut data = [0u8; 34];
    offer.read_exact(&mut data)?;
    let port = u16::from_le_bytes(data[..2].try_into().unwrap());
    let peer: wire::Key = data[2..].try_into().unwrap();
    let ticket = wire::Ticket::new()?;
    let temp = path.join("peer.tmp");
    let mut out = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&temp)?;
    out.write_all(&peer)?;
    out.write_all(&ticket.public)?;
    drop(out);
    fs::hard_link(&temp, path.join("peer"))?;
    fs::remove_file(temp)?;
    let mut link = ticket.connect(port, peer)?;
    receiver::render(&mut link).map_err(|_| io::Error::other("session failed"))
}

pub(in crate::win) fn publish(path: &Path) -> io::Result<wire::Link> {
    let uid = private_dir(path)?;
    let endpoint = wire::Endpoint::new()?;
    let (port, key) = endpoint.address()?;
    let temp = path.join("offer.tmp");
    let offer = path.join("offer");
    let peer = path.join("peer");
    let mut out = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&temp)?;
    let mut data = [0u8; 34];
    data[..2].copy_from_slice(&port.to_le_bytes());
    data[2..].copy_from_slice(&key);
    out.write_all(&data)?;
    drop(out);
    fs::rename(temp, &offer)?;
    let deadline = Instant::now() + Duration::from_secs(35);
    let mut input = loop {
        match fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&peer)
        {
            Ok(file) => break file,
            Err(e) if e.kind() == io::ErrorKind::NotFound && Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(8))
            }
            Err(e) => return Err(e),
        }
    };
    let meta = input.metadata()?;
    if !meta.is_file() || meta.len() != 64 || meta.uid() != uid {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut pins = [0; 64];
    input.read_exact(&mut pins)?;
    if pins[..32] != key {
        return Err(io::ErrorKind::InvalidData.into());
    }
    fs::remove_file(peer)?;
    fs::remove_file(offer)?;
    endpoint.listen(pins[32..].try_into().unwrap())
}

pub(in crate::win) fn read_ack(link: &mut Link, sequence: u32) -> Result<Option<BlackPad>> {
    let mut ack = [0; 24];
    let n = link
        .recv(&mut ack)
        .map_err(|e| format!("display receive: {e}"))?;
    feedback(&ack[..n], sequence)
}

pub(in crate::win) fn feedback(ack: &[u8], sequence: u32) -> Result<Option<BlackPad>> {
    if ack.len() != 24 || word(ack, 0) != ACK || word(ack, 4) != sequence || word(ack, 8) > 1 {
        return Err("invalid display feedback".into());
    }
    let short = |i| i16::from_le_bytes([ack[i], ack[i + 1]]);
    Ok((word(ack, 8) == 1).then(|| BlackPad {
        buttons: short(12) as u16,
        lx: short(14),
        ly: short(16),
        rx: short(18),
        ry: short(20),
        lt: ack[22],
        rt: ack[23],
    }))
}
