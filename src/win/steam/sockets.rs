use super::{Image, Interface, Result};
use std::collections::BTreeSet;
use std::ffi::c_void;

pub(super) const VERSION: &str = "SteamNetworkingSockets012";
const IDENTITY: usize = 8 + 128;
const STATUS: usize = 4 + 256;

#[repr(align(8))]
struct Output([u8; STATUS]);

#[derive(Default)]
pub(super) struct Groups(BTreeSet<u32>, BTreeSet<u32>);

impl Groups {
    pub(super) unsafe fn close(&mut self, native: Interface) {
        for socket in std::mem::take(&mut self.1) {
            unsafe {
                method!(native, 6, unsafe extern "C" fn(Interface, u32) -> bool)(native, socket)
            };
        }
        for handle in std::mem::take(&mut self.0) {
            unsafe {
                method!(native, 25, unsafe extern "C" fn(Interface, u32) -> bool)(native, handle)
            };
        }
    }

    pub(super) unsafe fn call(
        &mut self,
        native: Interface,
        slot: usize,
        [arg, second, third]: [u64; 3],
        image: &mut Image,
    ) -> Result<u64> {
        unsafe {
            match slot {
                2 => {
                    let count = second as i32;
                    if !(0..=64).contains(&count) {
                        return Err("Steam socket option count".into());
                    }
                    let mut options = [[0u64; 2]; 64];
                    for (i, option) in options[..count as usize].iter_mut().enumerate() {
                        let at = third
                            .checked_add(i as u64 * 16)
                            .ok_or("Steam argument overflow")?;
                        let kind = image.read64(at)?;
                        // Strings and callbacks are guest pointers.
                        if !matches!(kind >> 32, 1..=3) {
                            return Err(format!("Steam socket option {kind:#x}"));
                        }
                        *option = [kind, image.read64(at + 8)?];
                    }
                    let socket = method!(
                        native,
                        2,
                        unsafe extern "C" fn(Interface, i32, i32, *const [u64; 2]) -> u32
                    )(native, arg as i32, count, options.as_ptr());
                    if socket != 0 {
                        self.1.insert(socket);
                    }
                    Ok(u64::from(socket))
                }
                6 => {
                    let socket = arg as u32;
                    if !self.1.remove(&socket) {
                        return Ok(0);
                    }
                    Ok(u64::from(method!(
                        native,
                        6,
                        unsafe extern "C" fn(Interface, u32) -> bool
                    )(native, socket)))
                }
                21 => {
                    let dst = image.writable(arg, IDENTITY)?;
                    let mut data = Output([0; STATUS]);
                    let ok = method!(native, 21, unsafe extern "C" fn(Interface, *mut u8) -> bool)(
                        native,
                        data.0.as_mut_ptr(),
                    );
                    image.mem[dst..dst + IDENTITY].copy_from_slice(&data.0[..IDENTITY]);
                    Ok(u64::from(ok))
                }
                22 => Ok(
                    method!(native, 22, unsafe extern "C" fn(Interface) -> i32)(native) as u32
                        as u64,
                ),
                23 => {
                    let mut data = Output([0; STATUS]);
                    let query =
                        method!(native, 23, unsafe extern "C" fn(Interface, *mut u8) -> i32);
                    let status = if arg == 0 {
                        query(native, std::ptr::null_mut())
                    } else {
                        let dst = image.writable(arg, STATUS)?;
                        let status = query(native, data.0.as_mut_ptr());
                        image.mem[dst..dst + STATUS].copy_from_slice(&data.0);
                        status
                    };
                    Ok(status as u32 as u64)
                }
                24 => {
                    let handle =
                        method!(native, 24, unsafe extern "C" fn(Interface) -> u32)(native);
                    if handle != 0 {
                        self.0.insert(handle);
                    }
                    Ok(u64::from(handle))
                }
                25 => {
                    let handle = arg as u32;
                    if !self.0.contains(&handle) {
                        return Ok(0);
                    }
                    let removed = method!(native, 25, unsafe extern "C" fn(Interface, u32) -> bool)(
                        native, handle,
                    );
                    if removed {
                        self.0.remove(&handle);
                    }
                    Ok(u64::from(removed))
                }
                26 => {
                    let group = second as u32;
                    if group != 0 && !self.0.contains(&group) {
                        return Ok(0);
                    }
                    Ok(u64::from(method!(
                        native,
                        26,
                        unsafe extern "C" fn(Interface, u32, u32) -> bool
                    )(native, arg as u32, group)))
                }
                27 => {
                    let room = (third as i32).clamp(0, 256) as usize;
                    let group = arg as u32;
                    if room == 0 || !self.0.contains(&group) {
                        return Ok(if room == 0 { 0 } else { u64::from(u32::MAX) });
                    }
                    image.writable(second, room * 8)?;
                    let mut messages = [std::ptr::null_mut::<c_void>(); 256];
                    let count =
                        method!(
                            native,
                            27,
                            unsafe extern "C" fn(Interface, u32, *mut *mut c_void, i32) -> i32
                        )(native, group, messages.as_mut_ptr(), room as i32);
                    // A message carries Steam's own pointers and functions. None can arrive
                    // while opening connections is unsupported.
                    if count > 0 {
                        return Err(format!("unsupported Valve.{VERSION} incoming messages"));
                    }
                    Ok(count as u32 as u64)
                }
                _ => Err(format!("unsupported Valve.{VERSION}.{slot}")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[repr(C)]
    struct Client {
        table: *mut *mut c_void,
        next: u32,
        accept: bool,
        released: Vec<u32>,
        queries: u32,
    }

    unsafe extern "C" fn create(this: Interface) -> u32 {
        unsafe { (*this.cast::<Client>()).next }
    }
    unsafe extern "C" fn destroy(this: Interface, group: u32) -> bool {
        let client = unsafe { &mut *this.cast::<Client>() };
        client.released.push(group);
        client.accept
    }
    unsafe extern "C" fn identity(this: Interface, dst: *mut u8) -> bool {
        unsafe {
            (*this.cast::<Client>()).queries += 1;
            dst.write_bytes(0x45, 136);
        }
        false
    }
    unsafe extern "C" fn init(_: Interface) -> i32 {
        -100
    }
    unsafe extern "C" fn status(this: Interface, dst: *mut u8) -> i32 {
        unsafe { (*this.cast::<Client>()).queries += 1 };
        if dst.is_null() {
            return 1;
        }
        unsafe {
            dst.cast::<i32>().write(-101);
            dst.add(259).write(0x61);
        }
        -101
    }

    unsafe extern "C" fn assign(_: Interface, connection: u32, group: u32) -> bool {
        connection == 3 && group == 17
    }
    unsafe extern "C" fn receive(_: Interface, group: u32, _: *mut *mut c_void, room: i32) -> i32 {
        if group == 17 { 0 } else { room }
    }

    unsafe extern "C" fn listen(_: Interface, port: i32, n: i32, from: *const [u64; 2]) -> u32 {
        let [kind, value] = unsafe { *from };
        assert_eq!((port, n, kind, value), (-1, 1, 1 << 32 | 9, 5000));
        44
    }

    #[test]
    fn listen_sockets_copy_scalar_options_and_close_once() {
        let mut table = [std::ptr::null_mut(); 28];
        let mut state = client(&mut table);
        state.accept = true;
        let native = std::ptr::addr_of_mut!(state).cast();
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut groups = Groups::default();
        let p = img.stack - 64;
        img.put64(p, 1 << 32 | 9).unwrap();
        img.put64(p + 8, 5000).unwrap();
        let port = u64::from(u32::MAX);
        unsafe {
            assert_eq!(groups.call(native, 2, [port, 1, p], &mut img), Ok(44));
            assert!(groups.call(native, 2, [port, 65, p], &mut img).is_err());
            img.put64(p, 5 << 32 | 201).unwrap();
            assert!(groups.call(native, 2, [port, 1, p], &mut img).is_err());
            assert_eq!(groups.call(native, 6, [43, 0, 0], &mut img), Ok(0));
            assert_eq!(groups.call(native, 6, [44, 0, 0], &mut img), Ok(1));
            assert_eq!(groups.call(native, 6, [44, 0, 0], &mut img), Ok(0));
        }
        assert_eq!(state.released, [44]);
    }

    fn client(table: &mut [*mut c_void; 28]) -> Client {
        table[2] = listen as *mut c_void;
        table[6] = destroy as *mut c_void;
        table[26] = assign as *mut c_void;
        table[27] = receive as *mut c_void;
        table[21] = identity as *mut c_void;
        table[22] = init as *mut c_void;
        table[23] = status as *mut c_void;
        table[24] = create as *mut c_void;
        table[25] = destroy as *mut c_void;
        Client {
            table: table.as_mut_ptr(),
            next: 0,
            accept: false,
            released: vec![],
            queries: 0,
        }
    }

    #[test]
    fn forwards_only_owned_groups_and_closes_live_handles_before_release() {
        let mut table = [std::ptr::null_mut(); 28];
        let mut state = client(&mut table);
        let native = std::ptr::addr_of_mut!(state).cast();
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut groups = Groups::default();
        unsafe {
            assert_eq!(groups.call(native, 24, [0, 0, 0], &mut img), Ok(0));
            assert_eq!(groups.call(native, 25, [0, 0, 0], &mut img), Ok(0));
            assert_eq!(groups.call(native, 25, [5, 0, 0], &mut img), Ok(0));
            assert!(state.released.is_empty());
            let id = 0xfedcba98u32;
            state.next = id;
            assert_eq!(groups.call(native, 24, [0, 0, 0], &mut img), Ok(id.into()));
            assert_eq!(groups.call(native, 25, [id.into(), 0, 0], &mut img), Ok(0));
            state.accept = true;
            assert_eq!(
                groups.call(native, 25, [0x12345678fedcba98, 0, 0], &mut img),
                Ok(1)
            );
            assert_eq!(groups.call(native, 25, [id.into(), 0, 0], &mut img), Ok(0));
            state.next = 17;
            assert_eq!(groups.call(native, 24, [0, 0, 0], &mut img), Ok(17));
            let p = img.stack - 64;
            assert_eq!(groups.call(native, 26, [3, 17, 0], &mut img), Ok(1));
            assert_eq!(groups.call(native, 26, [3, 18, 0], &mut img), Ok(0));
            assert_eq!(groups.call(native, 27, [17, p, 4], &mut img), Ok(0));
            assert_eq!(
                groups.call(native, 27, [18, p, 4], &mut img),
                Ok(0xffff_ffff)
            );
            assert!(
                groups
                    .call(native, 27, [17, u64::MAX, 4], &mut img)
                    .is_err()
            );
            groups.close(native);
            groups.close(native);
            assert_eq!(state.released, [id, id, 17]);
            assert!(groups.call(native, 28, [0, 0, 0], &mut img).is_err());
        }
    }

    #[test]
    fn validates_output_before_native_calls_and_propagates_status() {
        let mut table = [std::ptr::null_mut(); 28];
        let mut state = client(&mut table);
        let native = std::ptr::addr_of_mut!(state).cast();
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut groups = Groups::default();
        let p = img.stack - 512;
        let offset = img.writable(p, 261).unwrap();
        img.mem[offset..offset + 261].fill(0xff);
        unsafe {
            assert!(groups.call(native, 21, [0, 0, 0], &mut img).is_err());
            assert!(groups.call(native, 23, [u64::MAX, 0, 0], &mut img).is_err());
            assert_eq!(state.queries, 0);
            assert_eq!(groups.call(native, 21, [p, 0, 0], &mut img), Ok(0));
            assert_eq!(&img.mem[offset..offset + 136], &[0x45; 136]);
            assert_eq!(img.mem[offset + 136], 0xff);
            assert_eq!(
                groups.call(native, 22, [0, 0, 0], &mut img),
                Ok(0xffff_ff9c)
            );
            assert_eq!(groups.call(native, 23, [0, 0, 0], &mut img), Ok(1));
            assert_eq!(
                groups.call(native, 23, [p, 0, 0], &mut img),
                Ok(0xffff_ff9b)
            );
            assert_eq!(&img.mem[offset..offset + 4], &(-101i32).to_le_bytes());
            assert_eq!(&img.mem[offset + 258..offset + 261], &[0, 0x61, 0xff]);
            assert_eq!(state.queries, 3);
        }
    }
}
