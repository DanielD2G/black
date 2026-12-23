//! ISteamNetworkingUtils 004: relay status, ping locations, addresses and scalar settings.
use super::{Cpu, Image, Interface, Result, byte_string};
use std::ffi::{c_char, c_void};

pub(super) const VERSION: &str = "SteamNetworkingUtils004";
pub(super) const METHODS: u64 = 25;
const RELAY_STATUS: usize = 4 * 4 + 256;
const LOCATION: usize = 512;
const ADDRESS: usize = 18;
const IDENTITY: usize = 8 + 128;
const TEXT: usize = 4096;

// Steam's structures hold 32-bit fields, while a guest may place them at any address.
#[repr(align(8))]
struct Local([u8; LOCATION]);

impl Local {
    const ZERO: Self = Self([0; LOCATION]);

    fn read(image: &Image, address: u64, size: usize) -> Result<Self> {
        let from = image.offset(address, size)?;
        let mut local = Self::ZERO;
        local.0[..size].copy_from_slice(&image.mem[from..from + size]);
        Ok(local)
    }
}

fn store(image: &mut Image, address: u64, data: &[u8]) -> Result<()> {
    if data.is_empty() {
        return Ok(());
    }
    let to = image.writable(address, data.len())?;
    image.mem[to..to + data.len()].copy_from_slice(data);
    Ok(())
}

fn text(image: &Image, address: u64) -> Result<Vec<u8>> {
    let mut text = byte_string(image, address, TEXT - 1, None)?.to_vec();
    text.push(0);
    Ok(text)
}

pub(super) unsafe fn call(
    native: Interface,
    slot: usize,
    cpu: &mut Cpu,
    image: &mut Image,
) -> Result<u64> {
    let [a, b, c] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
    let int = |value: i32| value as u32 as u64;
    unsafe {
        match slot {
            1 => {
                let mut status = Local::ZERO;
                let query = method!(native, 1, unsafe extern "C" fn(Interface, *mut u8) -> i32);
                if a == 0 {
                    return Ok(int(query(native, std::ptr::null_mut())));
                }
                image.writable(a, RELAY_STATUS)?;
                let available = query(native, status.0.as_mut_ptr());
                store(image, a, &status.0[..RELAY_STATUS])?;
                Ok(int(available))
            }
            2 => {
                image.writable(a, LOCATION)?;
                let mut location = Local::ZERO;
                let age = method!(native, 2, unsafe extern "C" fn(Interface, *mut u8) -> f32)(
                    native,
                    location.0.as_mut_ptr(),
                );
                store(image, a, &location.0)?;
                cpu.ymm[0][0] = u64::from(age.to_bits());
                cpu.ymm[0][1] = 0;
                Ok(cpu.gpr[0])
            }
            3 => {
                let (from, to) = (
                    Local::read(image, a, LOCATION)?,
                    Local::read(image, b, LOCATION)?,
                );
                Ok(int(method!(
                    native,
                    3,
                    unsafe extern "C" fn(Interface, *const u8, *const u8) -> i32
                )(
                    native, from.0.as_ptr(), to.0.as_ptr()
                )))
            }
            4 => {
                let to = Local::read(image, a, LOCATION)?;
                Ok(int(method!(
                    native,
                    4,
                    unsafe extern "C" fn(Interface, *const u8) -> i32
                )(native, to.0.as_ptr())))
            }
            5 | 20 | 23 => {
                let input = Local::read(
                    image,
                    a,
                    match slot {
                        5 => LOCATION,
                        20 => ADDRESS,
                        _ => IDENTITY,
                    },
                )?;
                let size = if slot == 5 {
                    i64::from(c as i32)
                } else {
                    c as i64
                };
                if size <= 0 {
                    return Ok(0);
                }
                let size = (size as usize).min(TEXT);
                image.writable(b, size)?;
                let mut out = [0u8; TEXT];
                let (from, to) = (input.0.as_ptr(), out.as_mut_ptr().cast::<c_char>());
                match slot {
                    5 => method!(
                        native,
                        5,
                        unsafe extern "C" fn(Interface, *const u8, *mut c_char, i32)
                    )(native, from, to, size as i32),
                    20 => {
                        let stack = cpu.gpr[4]
                            .checked_add(40)
                            .ok_or("Steam argument overflow")?;
                        let port = image.read64(stack)? as u8 != 0;
                        method!(
                            native,
                            20,
                            unsafe extern "C" fn(Interface, *const u8, *mut c_char, usize, bool)
                        )(native, from, to, size, port)
                    }
                    _ => method!(
                        native,
                        23,
                        unsafe extern "C" fn(Interface, *const u8, *mut c_char, usize)
                    )(native, from, to, size),
                }
                // Only the text is Steam's result; the rest of the guest's buffer stays as it was.
                let end = out[..size].iter().position(|&x| x == 0).unwrap_or(size - 1);
                out[end] = 0;
                store(image, b, &out[..=end])?;
                Ok(0)
            }
            6 => {
                let source = text(image, a)?;
                image.writable(b, LOCATION)?;
                let mut location = Local::ZERO;
                let ok = method!(
                    native,
                    6,
                    unsafe extern "C" fn(Interface, *const c_char, *mut u8) -> bool
                )(native, source.as_ptr().cast(), location.0.as_mut_ptr());
                if ok {
                    store(image, b, &location.0)?;
                }
                Ok(u64::from(ok))
            }
            7 => {
                let age = f32::from_bits(cpu.ymm[1][0] as u32);
                Ok(u64::from(method!(
                    native,
                    7,
                    unsafe extern "C" fn(Interface, f32) -> bool
                )(native, age)))
            }
            8 => {
                let mut relay = 0u32;
                if b != 0 {
                    image.writable(b, 4)?;
                }
                let ping = method!(
                    native,
                    8,
                    unsafe extern "C" fn(Interface, u32, *mut u32) -> i32
                )(native, a as u32, &mut relay);
                if b != 0 {
                    store(image, b, &relay.to_le_bytes())?;
                }
                Ok(int(ping))
            }
            // Both take one 32-bit argument and return an integer or an enumeration.
            9 | 14 => Ok(int(method!(
                native,
                slot,
                unsafe extern "C" fn(Interface, u32) -> i32
            )(native, a as u32))),
            10 => Ok(int(method!(
                native,
                10,
                unsafe extern "C" fn(Interface) -> i32
            )(native))),
            11 => {
                let room = (b as i32).clamp(0, 1024) as usize;
                if room > 0 {
                    image.writable(a, room * 4)?;
                }
                let mut points = vec![0u32; room.max(1)];
                let count = method!(
                    native,
                    11,
                    unsafe extern "C" fn(Interface, *mut u32, i32) -> i32
                )(native, points.as_mut_ptr(), room as i32);
                let filled = (count.max(0) as usize).min(room);
                let bytes: Vec<u8> = points[..filled]
                    .iter()
                    .flat_map(|point| point.to_le_bytes())
                    .collect();
                store(image, a, &bytes)?;
                Ok(int(count))
            }
            12 => Ok(method!(native, 12, unsafe extern "C" fn(Interface) -> i64)(native) as u64),
            13 => {
                // Diagnostics only. Steam calls the function from its own threads, where no
                // guest context exists, so the text is not delivered.
                if b != 0 {
                    eprintln!("Steam networking diagnostics requested, level {}", a as i32);
                }
                Ok(0)
            }
            16 => {
                let stack = cpu.gpr[4]
                    .checked_add(40)
                    .ok_or("Steam argument overflow")?;
                let kind = image.read64(stack)? as u32;
                let value = image.read64(stack.checked_add(8).ok_or("Steam argument overflow")?)?;
                let mut data = [0u64; TEXT / 8];
                let from = if value == 0 {
                    std::ptr::null()
                } else {
                    let bytes = match kind {
                        1 | 3 => 4,
                        2 | 5 => 8,
                        4 => 0,
                        _ => return Err(format!("Steam networking value type {kind}")),
                    };
                    let copy = if bytes == 0 {
                        text(image, value)?
                    } else {
                        let at = image.offset(value, bytes)?;
                        image.mem[at..at + bytes].to_vec()
                    };
                    if kind == 5 && copy.iter().any(|&x| x != 0) {
                        // A guest function pointer; Steam cannot call it directly.
                        return Err(format!(
                            "unsupported Steam networking callback {}",
                            a as i32
                        ));
                    }
                    let to = data.as_mut_ptr().cast::<u8>();
                    std::ptr::copy_nonoverlapping(copy.as_ptr(), to, copy.len());
                    to.cast_const()
                };
                Ok(u64::from(method!(
                    native,
                    16,
                    unsafe extern "C" fn(Interface, i32, i32, isize, i32, *const u8) -> bool
                )(
                    native,
                    a as i32,
                    b as i32,
                    c as isize,
                    kind as i32,
                    from,
                )))
            }
            21 | 24 => {
                let size = if slot == 21 { ADDRESS } else { IDENTITY };
                let source = text(image, b)?;
                image.writable(a, size)?;
                let mut value = Local::ZERO;
                let ok = method!(
                    native,
                    slot,
                    unsafe extern "C" fn(Interface, *mut u8, *const c_char) -> bool
                )(native, value.0.as_mut_ptr(), source.as_ptr().cast());
                store(image, a, &value.0[..size])?;
                Ok(u64::from(ok))
            }
            22 => {
                let address = Local::read(image, a, ADDRESS)?;
                Ok(int(method!(
                    native,
                    22,
                    unsafe extern "C" fn(Interface, *const u8) -> i32
                )(native, address.0.as_ptr())))
            }
            _ => Err(format!("unsupported Valve.{VERSION}.{slot}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[repr(C)]
    struct Client {
        table: *mut *mut c_void,
        age: f32,
        config: (i32, i32, isize, i32, [u8; 4]),
    }

    unsafe extern "C" fn status(_: Interface, out: *mut u8) -> i32 {
        if !out.is_null() {
            unsafe {
                out.cast::<i32>().write(100);
                out.add(RELAY_STATUS - 1).write(7);
            }
        }
        100
    }
    unsafe extern "C" fn ping(_: Interface, out: *mut u8) -> f32 {
        unsafe { out.add(LOCATION - 1).write(9) };
        2.5
    }
    unsafe extern "C" fn points(_: Interface, out: *mut u32, room: i32) -> i32 {
        for i in 0..room.min(3) {
            unsafe { out.add(i as usize).write(70 + i as u32) };
        }
        if room == 0 { 3 } else { room.min(3) }
    }
    unsafe extern "C" fn fresh(this: Interface, age: f32) -> bool {
        unsafe { (*this.cast::<Client>()).age = age };
        true
    }
    unsafe extern "C" fn set(
        this: Interface,
        value: i32,
        scope: i32,
        object: isize,
        kind: i32,
        data: *const u8,
    ) -> bool {
        unsafe {
            (*this.cast::<Client>()).config =
                (value, scope, object, kind, data.cast::<[u8; 4]>().read());
        }
        true
    }
    unsafe extern "C" fn show(
        _: Interface,
        from: *const u8,
        to: *mut c_char,
        n: usize,
        port: bool,
    ) {
        assert!(n == 48 && port);
        unsafe {
            to.write(from.read() as c_char);
            to.add(1).write(0);
        }
    }

    #[test]
    fn follows_the_win64_call_layout_and_checks_guest_memory() {
        let mut table = [std::ptr::null_mut::<c_void>(); METHODS as usize];
        table[1] = status as *mut c_void;
        table[2] = ping as *mut c_void;
        table[7] = fresh as *mut c_void;
        table[11] = points as *mut c_void;
        table[16] = set as *mut c_void;
        table[20] = show as *mut c_void;
        let mut client = Client {
            table: table.as_mut_ptr(),
            age: 0.0,
            config: Default::default(),
        };
        let native: Interface = std::ptr::addr_of_mut!(client).cast();
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut cpu = Cpu::default();
        let out = img.stack - 2048;
        let at = img.writable(out, 1024).unwrap();
        img.mem[at..at + 1024].fill(0xee);
        unsafe {
            assert_eq!(call(native, 1, &mut cpu, &mut img), Ok(100));
            cpu.gpr[2] = out;
            assert_eq!(call(native, 1, &mut cpu, &mut img), Ok(100));
            assert_eq!(img.mem[at..at + 4], 100i32.to_le_bytes());
            assert_eq!(
                img.mem[at + RELAY_STATUS - 1..at + RELAY_STATUS + 1],
                [7, 0xee]
            );
            assert!(call(native, 2, &mut cpu, &mut img).is_ok());
            assert_eq!(cpu.ymm[0][0], u64::from(2.5f32.to_bits()));
            assert_eq!(img.mem[at + LOCATION - 1..at + LOCATION + 1], [9, 0xee]);
            cpu.ymm[1][0] = u64::from(1e10f32.to_bits());
            assert_eq!(call(native, 7, &mut cpu, &mut img), Ok(1));
            assert_eq!(client.age, 1e10);

            // A null list asks only for the number of points.
            [cpu.gpr[2], cpu.gpr[8]] = [0, 0];
            assert_eq!(call(native, 11, &mut cpu, &mut img), Ok(3));
            [cpu.gpr[2], cpu.gpr[8]] = [out + 900, 2];
            assert_eq!(call(native, 11, &mut cpu, &mut img), Ok(2));
            assert_eq!(img.read64(out + 900), Ok(71 << 32 | 70));
            assert_eq!(img.mem[at + 908], 0xee);

            cpu.gpr[4] = img.stack - 512;
            let stack = cpu.gpr[4];
            img.put64(stack + 40, 1).unwrap();
            img.put64(stack + 48, out + 600).unwrap();
            img.put64(out + 600, 0x0403_0201).unwrap();
            [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]] = [24, 1, 0];
            assert_eq!(call(native, 16, &mut cpu, &mut img), Ok(1));
            assert_eq!(client.config, (24, 1, 0, 1, [1, 2, 3, 4]));
            img.put64(stack + 40, 5).unwrap();
            assert!(call(native, 16, &mut cpu, &mut img).is_err());

            img.put64(stack + 40, 1).unwrap();
            [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]] = [out + 600, out + 700, 48];
            assert_eq!(call(native, 20, &mut cpu, &mut img), Ok(0));
            assert_eq!(img.mem[at + 700..at + 703], [1, 0, 0xee]);

            cpu.gpr[2] = u64::MAX;
            assert!(call(native, 1, &mut cpu, &mut img).is_err());
            assert!(call(native, 0, &mut cpu, &mut img).is_err());
        }
    }
}
