use super::{Image, Interface, Result};
use std::collections::BTreeSet;
use std::ffi::c_void;

pub(super) const VERSION: &str = "SteamNetworkingSockets012";
const IDENTITY: usize = 8 + 128;
const STATUS: usize = 4 + 256;

#[repr(align(8))]
struct Output([u8; STATUS]);

#[derive(Default)]
pub(super) struct Groups(BTreeSet<u32>);

impl Groups {
    pub(super) unsafe fn close(&mut self, native: Interface) {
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
        arg: u64,
        image: &mut Image,
    ) -> Result<u64> {
        unsafe {
            match slot {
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

    fn client(table: &mut [*mut c_void; 26]) -> Client {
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
        let mut table = [std::ptr::null_mut(); 26];
        let mut state = client(&mut table);
        let native = std::ptr::addr_of_mut!(state).cast();
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut groups = Groups::default();
        unsafe {
            assert_eq!(groups.call(native, 24, 0, &mut img), Ok(0));
            assert_eq!(groups.call(native, 25, 0, &mut img), Ok(0));
            assert_eq!(groups.call(native, 25, 5, &mut img), Ok(0));
            assert!(state.released.is_empty());
            let id = 0xfedcba98u32;
            state.next = id;
            assert_eq!(groups.call(native, 24, 0, &mut img), Ok(id.into()));
            assert_eq!(groups.call(native, 25, id.into(), &mut img), Ok(0));
            state.accept = true;
            assert_eq!(groups.call(native, 25, 0x12345678fedcba98, &mut img), Ok(1));
            assert_eq!(groups.call(native, 25, id.into(), &mut img), Ok(0));
            state.next = 17;
            assert_eq!(groups.call(native, 24, 0, &mut img), Ok(17));
            groups.close(native);
            groups.close(native);
            assert_eq!(state.released, [id, id, 17]);
            assert!(groups.call(native, 26, 0, &mut img).is_err());
        }
    }

    #[test]
    fn validates_output_before_native_calls_and_propagates_status() {
        let mut table = [std::ptr::null_mut(); 26];
        let mut state = client(&mut table);
        let native = std::ptr::addr_of_mut!(state).cast();
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut groups = Groups::default();
        let p = img.stack - 512;
        let offset = img.writable(p, 261).unwrap();
        img.mem[offset..offset + 261].fill(0xff);
        unsafe {
            assert!(groups.call(native, 21, 0, &mut img).is_err());
            assert!(groups.call(native, 23, u64::MAX, &mut img).is_err());
            assert_eq!(state.queries, 0);
            assert_eq!(groups.call(native, 21, p, &mut img), Ok(0));
            assert_eq!(&img.mem[offset..offset + 136], &[0x45; 136]);
            assert_eq!(img.mem[offset + 136], 0xff);
            assert_eq!(groups.call(native, 22, 0, &mut img), Ok(0xffff_ff9c));
            assert_eq!(groups.call(native, 23, 0, &mut img), Ok(1));
            assert_eq!(groups.call(native, 23, p, &mut img), Ok(0xffff_ff9b));
            assert_eq!(&img.mem[offset..offset + 4], &(-101i32).to_le_bytes());
            assert_eq!(&img.mem[offset + 258..offset + 261], &[0, 0x61, 0xff]);
            assert_eq!(state.queries, 3);
        }
    }
}
