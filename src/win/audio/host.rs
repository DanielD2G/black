#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Endpoint {
    pub(super) id: u32,
    pub(super) rate: u32,
    pub(super) channels: u16,
    pub(super) name: &'static str,
}

impl Endpoint {
    pub(super) fn new(id: u32, rate: u32, channels: u32, name: &'static str) -> Option<Self> {
        if id == 0 || !(8_000..=192_000).contains(&rate) || !(1..=2).contains(&channels) {
            return None;
        }
        Some(Self {
            id,
            rate,
            channels: channels as u16,
            name,
        })
    }
}

#[cfg(target_os = "macos")]
pub(super) fn output() -> Option<Endpoint> {
    #[link(name = "CoreAudio", kind = "framework")]
    unsafe extern "C" {
        fn AudioObjectGetPropertyData(
            object: u32,
            address: *const u32,
            qualifier_size: u32,
            qualifier: *const u8,
            size: *mut u32,
            data: *mut u8,
        ) -> i32;
    }
    fn property<const N: usize>(id: u32, selector: &[u8; 4], scope: &[u8; 4]) -> Option<[u8; N]> {
        let address = [u32::from_be_bytes(*selector), u32::from_be_bytes(*scope), 0];
        let mut size = N as u32;
        let mut bytes = [0; N];
        let status = unsafe {
            AudioObjectGetPropertyData(
                id,
                address.as_ptr(),
                0,
                std::ptr::null(),
                &mut size,
                bytes.as_mut_ptr(),
            )
        };
        (status == 0 && size as usize == N).then_some(bytes)
    }
    let device = u32::from_ne_bytes(property(1, b"dOut", b"glob")?);
    if device == 0 || u32::from_ne_bytes(property(device, b"livn", b"glob")?) == 0 {
        return None;
    }
    let format = property::<40>(device, b"sfmt", b"outp")?;
    let channels = u32::from_ne_bytes(format[28..32].try_into().unwrap());
    let rate = f64::from_ne_bytes(format[..8].try_into().unwrap());
    Endpoint::new(device, rate as u32, channels, "CoreAudio default output")
}

#[cfg(target_os = "android")]
pub(super) fn output() -> Option<Endpoint> {
    super::android::output()
}

#[cfg(not(any(target_os = "macos", target_os = "android")))]
pub(super) fn output() -> Option<Endpoint> {
    None
}
