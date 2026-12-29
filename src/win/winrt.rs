use super::*;
mod gaming;

const E_INVALIDARG: u64 = 0x80070057;
const E_POINTER: u64 = 0x80004003;
const E_BOUNDS: u64 = 0x8000000b;
const E_OUTOFMEMORY: u64 = 0x8007000e;
const NOT_INITIALIZED: u64 = 0x800401f0;
const CLASS_NOT_REGISTERED: u64 = 0x80040154;
const HEADER: usize = 24;
const MAX_UNITS: u32 = (((256 << 20) - HEADER - 2) / 2) as u32;

#[derive(Default)]
pub(super) struct Strings {
    owned: BTreeMap<u64, Entry>,
    gaming: gaming::State,
    empty: u64,
    registrations: BTreeSet<u64>,
    next_registration: u64,
}

struct Entry {
    len: u32,
    refs: u32,
}

#[derive(Default, Clone, Copy)]
struct View {
    ptr: u64,
    len: u32,
}

impl View {
    fn bytes(self) -> usize {
        self.len as usize * 2
    }
    fn offset(self, image: &Image) -> Result<usize> {
        if self.len == 0 {
            Ok(0)
        } else {
            image.offset(self.ptr, self.bytes())
        }
    }
    fn units(self, image: &Image) -> Result<impl Iterator<Item = u16> + '_> {
        let p = self.offset(image)?;
        Ok(image.mem[p..p + self.bytes()]
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes))
    }
    fn header(self, image: &mut Image, addr: u64, borrowed: bool) -> Result<()> {
        let p = image.writable(addr, HEADER)?;
        let data = &mut image.mem[p..p + HEADER];
        data[..4].copy_from_slice(&(borrowed as u32).to_le_bytes());
        data[4..8].copy_from_slice(&self.len.to_le_bytes());
        data[8..16].fill(0);
        data[16..24].copy_from_slice(&self.ptr.to_le_bytes());
        Ok(())
    }
}

fn put32(image: &mut Image, addr: u64, value: u32) -> Result<()> {
    let p = image.writable(addr, 4)?;
    image.mem[p..p + 4].copy_from_slice(&value.to_le_bytes());
    Ok(())
}

impl Strings {
    fn get(&self, img: &Image, h: u64) -> Result<View> {
        if h == 0 {
            return Ok(View::default());
        }
        if let Some(e) = self.owned.get(&h) {
            if e.refs == 0 {
                return Err("HSTRING_BUFFER has not been promoted".into());
            }
            return Ok(View {
                ptr: h + HEADER as u64,
                len: e.len,
            });
        }
        // A fast-pass header can live on a guest stack and needs no deletion.
        let p = img.offset(h, HEADER)?;
        let d = &img.mem[p..p + HEADER];
        if d[0] & 1 == 0 {
            return Err("invalid HSTRING".into());
        }
        Ok(View {
            len: u32::from_le_bytes(d[4..8].try_into().unwrap()),
            ptr: u64::from_le_bytes(d[16..24].try_into().unwrap()),
        })
    }
}

impl System {
    pub(super) fn has_process_token(&self, token: u64) -> bool {
        let index = token.wrapping_sub(0xfe0000);
        token == (-4i64) as u64 || (index < 64 && self.process_tokens & (1 << index) != 0)
    }

    pub(super) fn app_policy(
        &self,
        img: &mut Image,
        name: &str,
        token: u64,
        out: u64,
    ) -> Result<u64> {
        if !self.has_process_token(token) {
            return Ok(6);
        }
        // Unpackaged desktop processes choose their own COM apartment per thread.
        let value: u32 = match name {
            "AppPolicyGetThreadInitializationType"
            | "AppPolicyGetProcessTerminationMethod"
            | "AppPolicyGetLifecycleManagement" => 0,
            "AppPolicyGetShowDeveloperDiagnostic" | "AppPolicyGetClrCompat" => 1,
            "AppPolicyGetWindowingModel" => 2,
            _ => return Err(format!("unsupported application policy {name}")),
        };
        let Ok(p) = img.writable(out, 4) else {
            return Ok(87);
        };
        img.mem[p..p + 4].copy_from_slice(&value.to_le_bytes());
        Ok(0)
    }

    fn empty_string(&mut self, img: &mut Image) -> Result<u64> {
        if self.winrt.empty == 0 {
            self.winrt.empty = self.alloc(img, 2)?;
        }
        Ok(self.winrt.empty)
    }
    fn new_string(
        &mut self,
        img: &mut Image,
        out: u64,
        pieces: &[View],
        mutable: u64,
    ) -> Result<u64> {
        if out == 0 {
            return Ok(E_INVALIDARG);
        }
        img.put64(out, 0)?;
        let Some(len) = pieces.iter().try_fold(0u32, |n, v| n.checked_add(v.len)) else {
            return Ok(E_INVALIDARG);
        };
        if len == 0 {
            if mutable != 0 {
                let empty = self.empty_string(img)?;
                img.put64(mutable, empty)?;
            }
            return Ok(0);
        }
        if len > MAX_UNITS {
            return Ok(E_OUTOFMEMORY);
        }
        if mutable == 0 {
            for v in pieces {
                if v.len != 0 && v.ptr == 0 {
                    return Ok(E_POINTER);
                }
                v.offset(img)?;
            }
        } else {
            img.writable(mutable, 8)?;
        }
        let size = HEADER + len as usize * 2 + 2;
        let Ok(h) = self.alloc(img, size as u64) else {
            return Ok(E_OUTOFMEMORY);
        };
        let view = View {
            ptr: h + HEADER as u64,
            len,
        };
        view.header(img, h, false)?;
        let mut d = img.writable(h, size)? + HEADER;
        if mutable != 0 {
            img.put64(mutable, view.ptr)?;
        } else {
            for v in pieces {
                let s = v.offset(img)?;
                img.mem.copy_within(s..s + v.bytes(), d);
                d += v.bytes();
            }
        }
        self.winrt.owned.insert(
            h,
            Entry {
                len,
                refs: u32::from(mutable == 0),
            },
        );
        img.put64(out, h)?;
        Ok(0)
    }

    pub(super) fn winrt_call(
        &mut self,
        img: &mut Image,
        op: &str,
        [a, b, c, d]: [u64; 4],
        trace: bool,
    ) -> Result<u64> {
        match op {
            "WindowsCreateStringReference" => {
                if d == 0 {
                    return Ok(E_INVALIDARG);
                }
                img.put64(d, 0)?;
                if c == 0 {
                    return Ok(E_INVALIDARG);
                }
                let s = View {
                    ptr: a,
                    len: b as u32,
                };
                if s.len == 0 {
                    return Ok(0);
                }
                if a == 0 {
                    return Ok(E_POINTER);
                }
                let end = img.offset(a, s.bytes() + 2)? + s.bytes();
                if img.mem[end..end + 2] != [0, 0] {
                    return Ok(E_INVALIDARG);
                }
                s.header(img, c, true)?;
                img.put64(d, c)?;
            }
            "WindowsCreateString" => {
                return self.new_string(
                    img,
                    c,
                    &[View {
                        ptr: a,
                        len: b as u32,
                    }],
                    0,
                );
            }
            "WindowsDuplicateString" => {
                if b == 0 {
                    return Ok(E_INVALIDARG);
                }
                if let Some(e) = self.winrt.owned.get_mut(&a) {
                    if e.refs == 0 {
                        return Ok(E_INVALIDARG);
                    }
                    let Some(n) = e.refs.checked_add(1) else {
                        return Ok(E_OUTOFMEMORY);
                    };
                    img.put64(b, a)?;
                    e.refs = n;
                } else {
                    let view = self.winrt.get(img, a)?;
                    return self.new_string(img, b, &[view], 0);
                }
            }
            "WindowsDeleteString" | "WindowsDeleteStringBuffer" => {
                let buffer = op == "WindowsDeleteStringBuffer";
                if let Some(e) = self.winrt.owned.get_mut(&a) {
                    if buffer != (e.refs == 0) {
                        return Ok(E_INVALIDARG);
                    }
                    if e.refs > 1 {
                        e.refs -= 1;
                    } else {
                        self.winrt.owned.remove(&a);
                        self.free(a).ok_or("freed HSTRING backing")?;
                    }
                } else if buffer {
                    return Ok(if a == 0 { E_POINTER } else { E_INVALIDARG });
                }
            }
            "WindowsGetStringRawBuffer" => {
                let s = self.winrt.get(img, a)?;
                if b != 0 {
                    put32(img, b, s.len)?;
                }
                return if s.len == 0 {
                    self.empty_string(img)
                } else {
                    Ok(s.ptr)
                };
            }
            "WindowsGetStringLen" => return Ok(self.winrt.get(img, a)?.len as u64),
            "WindowsIsStringEmpty" => return Ok(u64::from(self.winrt.get(img, a)?.len == 0)),
            "WindowsStringHasEmbeddedNull" => {
                if b == 0 {
                    return Ok(E_INVALIDARG);
                }
                let found = self.winrt.get(img, a)?.units(img)?.any(|c| c == 0);
                put32(img, b, found as u32)?;
            }
            "WindowsCompareStringOrdinal" => {
                if c == 0 {
                    return Ok(E_INVALIDARG);
                }
                let x = self.winrt.get(img, a)?;
                let y = self.winrt.get(img, b)?;
                let order = if x.ptr == y.ptr {
                    x.len.cmp(&y.len)
                } else {
                    x.units(img)?.cmp(y.units(img)?)
                };
                put32(img, c, order as i32 as u32)?;
            }
            "WindowsConcatString" => {
                let views = [self.winrt.get(img, a)?, self.winrt.get(img, b)?];
                return self.new_string(img, c, &views, 0);
            }
            "WindowsSubstring" | "WindowsSubstringWithSpecifiedLength" => {
                let view = self.winrt.get(img, a)?;
                let start = b as u32;
                let (out, len) = if op == "WindowsSubstring" {
                    (c, view.len.saturating_sub(start))
                } else {
                    (d, c as u32)
                };
                if out == 0 {
                    return Ok(E_INVALIDARG);
                }
                img.put64(out, 0)?;
                let Some(end) = start.checked_add(len) else {
                    return Ok(E_INVALIDARG);
                };
                if end > view.len {
                    return Ok(E_BOUNDS);
                }
                let ptr = view
                    .ptr
                    .checked_add(start as u64 * 2)
                    .ok_or("HSTRING substring pointer")?;
                return self.new_string(img, out, &[View { ptr, len }], 0);
            }
            "WindowsPreallocateStringBuffer" => {
                if b == 0 || c == 0 {
                    return Ok(E_POINTER);
                }
                let len = a as u32;
                if len > (u32::MAX - HEADER as u32 - 2) / 2 {
                    return Ok(0x80080011);
                }
                return self.new_string(img, c, &[View { ptr: 0, len }], b);
            }
            "WindowsPromoteStringBuffer" => {
                if b == 0 {
                    return Ok(E_POINTER);
                }
                img.put64(b, 0)?;
                if a == 0 {
                    return Ok(0);
                }
                let Some(e) = self.winrt.owned.get_mut(&a) else {
                    return Ok(E_INVALIDARG);
                };
                let end = img.offset(a + HEADER as u64 + 2 * e.len as u64, 2)?;
                if e.refs != 0 || img.mem[end..end + 2] != [0, 0] {
                    return Ok(E_INVALIDARG);
                }
                e.refs = 1;
                img.put64(b, a)?;
            }
            // As in Wine combase/roapi.c, no restricted error object or
            // language exception is manufactured for an unsupported runtime.
            "RoSetErrorReportingFlags" => self.ro_flags = a as u32,
            "RoGetErrorReportingFlags" => {
                if a == 0 {
                    return Ok(E_POINTER);
                }
                put32(img, a, self.ro_flags)?;
            }
            "GetRestrictedErrorInfo" | "SetRestrictedErrorInfo" => {
                if op == "GetRestrictedErrorInfo" && a != 0 {
                    img.put64(a, 0)?;
                }
                return Ok(0x80004001);
            }
            "RoOriginateError"
            | "RoOriginateErrorW"
            | "RoTransformError"
            | "RoOriginateLanguageException" => return Ok(0),
            "RoRegisterForApartmentShutdown" | "RoRegisterActivationFactories" => {
                let out = if op == "RoRegisterForApartmentShutdown" {
                    let hr =
                        self.winrt_call(img, "RoGetApartmentIdentifier", [b, 0, 0, 0], trace)?;
                    if hr != 0 {
                        return Ok(hr);
                    }
                    c
                } else {
                    if a == 0 || b == 0 || c as u32 == 0 || d == 0 {
                        return Ok(E_INVALIDARG);
                    }
                    d
                };
                if out != 0 {
                    if self.winrt.registrations.len() >= 65536 {
                        return Ok(E_OUTOFMEMORY);
                    }
                    self.winrt.next_registration += 1;
                    let cookie = self.winrt.next_registration;
                    img.put64(out, cookie)?;
                    self.winrt.registrations.insert(cookie);
                }
            }
            "RoUnregisterForApartmentShutdown" | "RoRevokeActivationFactories" => {
                if !self.winrt.registrations.remove(&a) && op == "RoUnregisterForApartmentShutdown"
                {
                    return Ok(E_INVALIDARG);
                }
            }
            "RoGetApartmentIdentifier" => {
                if a == 0 {
                    return Ok(E_POINTER);
                }
                let Some(kind) = self.apartment_kind() else {
                    return Ok(NOT_INITIALIZED);
                };
                img.put64(a, if kind == 0 { 1 } else { 1 + img.tid as u64 })?;
            }
            "RoActivateInstance" | "RoGetActivationFactory" => {
                let factory = op == "RoGetActivationFactory";
                let out = if factory { c } else { b };
                if out == 0 {
                    return Ok(E_POINTER);
                }
                img.put64(out, 0)?;
                if self.apartment_kind().is_none() {
                    return Ok(NOT_INITIALIZED);
                }
                if factory {
                    if b == 0 {
                        return Ok(E_POINTER);
                    }
                    img.offset(b, 16)?;
                }
                let class = self.winrt.get(img, a)?;
                if class.len == 0 {
                    return Ok(E_INVALIDARG);
                }
                class.offset(img)?;
                if let Some(index) = self.gaming_class(img, a) {
                    return Ok(if factory {
                        self.gaming_activate(img, index, b, out)
                    } else {
                        0x80004001
                    });
                }
                if trace {
                    let name = class.units(img)?.take(256).collect::<Vec<_>>();
                    eprintln!(
                        "unregistered WinRT class {:?}",
                        String::from_utf16_lossy(&name)
                    );
                }
                return Ok(CLASS_NOT_REGISTERED);
            }
            "RoGetAgileReference" => {
                if d == 0 {
                    return Ok(E_POINTER);
                }
                img.put64(d, 0)?;
                if b == 0 || c == 0 {
                    return Ok(E_POINTER);
                }
                if a as u32 > 1 {
                    return Ok(E_INVALIDARG);
                }
                if self.apartment_kind().is_none() {
                    return Ok(NOT_INITIALIZED);
                }
                return Ok(0x80004001);
            }
            _ => return Err(format!("unsupported WinRT operation {op}")),
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_policy_requires_a_live_process_token_and_does_not_initialize_winrt() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let p = img.stack - 32;
        let token = (-4i64) as u64;
        let name = "AppPolicyGetThreadInitializationType";
        img.put64(p, u64::MAX).unwrap();
        for invalid in [0, 1, u64::MAX, 0xfe0000, 0xfe0040] {
            assert_eq!(sys.app_policy(&mut img, name, invalid, p), Ok(6));
        }
        assert_eq!(sys.app_policy(&mut img, name, token, 0), Ok(87));
        assert_eq!(img.read64(p).unwrap(), u64::MAX);
        assert_eq!(sys.app_policy(&mut img, name, token, p), Ok(0));
        assert_eq!(img.read64(p).unwrap(), 0xffffffff00000000);
        assert!(sys.apartment_kind().is_none());
        sys.process_tokens = 1 << 63;
        assert_eq!(
            sys.app_policy(&mut img, "AppPolicyGetWindowingModel", 0xfe003f, p),
            Ok(0)
        );
        assert_eq!(img.read64(p).unwrap(), 0xffffffff00000002);
    }

    #[test]
    fn borrowed_strings_do_not_allocate_and_duplicate_survives_release() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let p = img.stack - 1024;
        let (h, out, copy) = (p + 16, p + 48, p + 56);
        let heap = sys.heap;
        img.put64(p, 0xd800_0000_0041).unwrap();
        for _ in 0..1024 {
            assert_eq!(
                sys.winrt_call(
                    &mut img,
                    "WindowsCreateStringReference",
                    [p, 3, h, out],
                    false
                ),
                Ok(0)
            );
            assert_eq!(img.read64(out), Ok(h));
            assert_eq!(
                sys.winrt_call(&mut img, "WindowsGetStringRawBuffer", [h, 0, 0, 0], false),
                Ok(p)
            );
        }
        assert_eq!(sys.heap, heap);
        assert!(sys.winrt.owned.is_empty());
        assert_eq!(
            sys.winrt_call(&mut img, "WindowsDuplicateString", [h, copy, 0, 0], false),
            Ok(0)
        );
        let owned = img.read64(copy).unwrap();
        assert_ne!(h, owned);
        assert_eq!(
            sys.winrt_call(
                &mut img,
                "WindowsDuplicateString",
                [owned, out, 0, 0],
                false
            ),
            Ok(0)
        );
        assert_eq!(img.read64(out), Ok(owned));
        assert_eq!(
            sys.winrt_call(&mut img, "WindowsDeleteString", [owned, 0, 0, 0], false),
            Ok(0)
        );
        img.put64(p, 0).unwrap();
        let raw = sys
            .winrt_call(
                &mut img,
                "WindowsGetStringRawBuffer",
                [owned, out, 0, 0],
                false,
            )
            .unwrap();
        assert_eq!(img.read64(raw), Ok(0xd800_0000_0041));
        assert_eq!(img.read64(out).unwrap() as u32, 3);
        assert_eq!(
            sys.winrt_call(&mut img, "WindowsDeleteString", [owned, 0, 0, 0], false),
            Ok(0)
        );
        assert!(sys.winrt.owned.is_empty());
        assert!(sys.allocations.is_empty());
    }

    #[test]
    fn invalid_handles_cannot_free_guest_allocations() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let p = sys.alloc(&mut img, 64).unwrap();
        let out = img.stack - 128;
        assert_eq!(
            sys.winrt_call(&mut img, "WindowsDeleteString", [p, 0, 0, 0], false),
            Ok(0)
        );
        assert_eq!(
            sys.winrt_call(&mut img, "WindowsDeleteStringBuffer", [p, 0, 0, 0], false),
            Ok(E_INVALIDARG)
        );
        assert_eq!(sys.free(p), Some(64));
        assert_eq!(
            sys.winrt_call(
                &mut img,
                "WindowsPreallocateStringBuffer",
                [2, out, out + 8, 0],
                false
            ),
            Ok(0)
        );
        let h = img.read64(out + 8).unwrap();
        let ptr = img.read64(out).unwrap();
        let terminator = img.writable(ptr + 4, 2).unwrap();
        img.mem[terminator] = 1;
        assert_eq!(
            sys.winrt_call(
                &mut img,
                "WindowsPromoteStringBuffer",
                [h, out, 0, 0],
                false
            ),
            Ok(E_INVALIDARG)
        );
        assert_eq!(img.read64(out), Ok(0));
        assert_eq!(
            sys.winrt_call(&mut img, "WindowsDeleteStringBuffer", [h, 0, 0, 0], false),
            Ok(0)
        );
        assert!(sys.allocations.is_empty());
    }
}
