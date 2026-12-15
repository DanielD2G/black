use super::{
    ACK, put,
    wire::{Key, Link, MAX, Ticket},
    word,
};
use crate::win::xinput::BlackPad;
use std::{
    net::{Shutdown, TcpStream},
    sync::Mutex,
};

fn feedback(seq: u32, connected: bool, pad: [u8; 12]) -> [u8; 24] {
    let mut ack = [0; 24];
    put(&mut ack, 0, ACK);
    put(&mut ack, 4, seq);
    put(&mut ack, 8, connected as u32);
    ack[12..24].copy_from_slice(&pad);
    ack
}
struct Pending {
    public: Key,
    ticket: Option<Ticket>,
    close: Option<TcpStream>,
}

static SESSION: Mutex<Option<Pending>> = Mutex::new(None);

#[unsafe(no_mangle)]
unsafe extern "C" fn black_lab_prepare(output: *mut Key) -> i32 {
    let Ok(mut slot) = SESSION.lock() else {
        return -1;
    };
    if slot.is_some() {
        return -1;
    }
    let Ok(ticket) = Ticket::new() else { return -1 };
    let public = ticket.public;
    *slot = Some(Pending {
        public,
        ticket: Some(ticket),
        close: None,
    });
    unsafe {
        *output = public;
    }
    0
}

#[unsafe(no_mangle)]
unsafe extern "C" fn black_lab_cancel(local: *const Key) {
    let local = unsafe { *local };
    if let Ok(mut slot) = SESSION.lock()
        && slot.as_ref().is_some_and(|s| s.public == local)
        && let Some(connection) = slot.take().and_then(|s| s.close)
    {
        let _ = connection.shutdown(Shutdown::Both);
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn black_lab_run(local: *const Key, peer: *const Key, port: u16) -> i32 {
    let (local, peer) = unsafe { (*local, *peer) };
    if authorize(local, peer, port).is_ok() {
        0
    } else {
        -1
    }
}
fn authorize(local: Key, peer: Key, port: u16) -> Result<(), ()> {
    let ticket = SESSION
        .lock()
        .map_err(|_| ())?
        .as_mut()
        .filter(|s| s.public == local)
        .and_then(|s| s.ticket.take())
        .ok_or(())?;
    let mut link = ticket.connect(port, peer).map_err(|_| ())?;
    let close = link.shutdown_handle().map_err(|_| ())?;
    SESSION
        .lock()
        .map_err(|_| ())?
        .as_mut()
        .filter(|s| s.public == local)
        .ok_or(())?
        .close = Some(close);
    render(&mut link)
}

#[cfg(black_mac_vulkan)]
pub(in crate::win) unsafe fn black_gpu_buffered(_enabled: i32) {}

#[cfg(not(black_mac_vulkan))]
unsafe extern "C" {
    pub(in crate::win) fn black_gpu_buffered(enabled: i32);
}
fn display_error(message: &str) {
    #[cfg(target_os = "android")]
    {
        unsafe extern "C" {
            fn __android_log_write(
                priority: i32,
                tag: *const std::ffi::c_char,
                text: *const std::ffi::c_char,
            ) -> i32;
        }
        if let Ok(s) = std::ffi::CString::new(message) {
            unsafe {
                __android_log_write(6, c"BlackLab".as_ptr(), s.as_ptr());
            }
        }
    }
    #[cfg(not(target_os = "android"))]
    eprintln!("{message}");
}

pub(super) fn render(link: &mut Link) -> Result<(), ()> {
    // Snow's ring resolver can open in place when the output also fits the authentication tag.
    let mut data = vec![0; MAX + 16];
    let n = link
        .recv(&mut data)
        .map_err(|e| display_error(&format!("Black display setup: {e}")))?;
    if n >= 4 && word(&data, 0) == crate::win::d3d12::lab::SETUP12 {
        return crate::win::d3d12::lab::render(link, &mut data, n).map_err(|e| {
            display_error(&format!("Black D3D12 display: {e}"));
        });
    }
    super::render::run(link, &mut data, n).map_err(|e| {
        display_error(&format!("Black D3D11 display: {e}"));
    })
}

pub(in crate::win) fn initial_input() -> [u8; 24] {
    #[cfg(target_os = "android")]
    {
        current_input(0)
    }
    #[cfg(black_mac_vulkan)]
    {
        // The test controller is neutral until the first presented frame.
        let connected = std::env::var("BLACK_LAB_PAD").as_deref() == Ok("1");
        pad_feedback(0, connected as i32, BlackPad::default())
    }
}

#[cfg(target_os = "android")]
pub(in crate::win) fn current_input(sequence: u32) -> [u8; 24] {
    unsafe extern "C" {
        fn black_controller_snapshot(pad: *mut BlackPad) -> i32;
    }
    let mut pad = BlackPad::default();
    let connected = unsafe { black_controller_snapshot(&mut pad) };
    pad_feedback(sequence, connected, pad)
}

pub(in crate::win) fn pad_feedback(last: u32, connected: i32, pad: BlackPad) -> [u8; 24] {
    let [a, b] = pad.buttons.to_le_bytes();
    let [c, d] = pad.lx.to_le_bytes();
    let [e, f] = pad.ly.to_le_bytes();
    let [g, h] = pad.rx.to_le_bytes();
    let [i, j] = pad.ry.to_le_bytes();
    feedback(
        last,
        connected != 0,
        [a, b, c, d, e, f, g, h, i, j, pad.lt, pad.rt],
    )
}
