use super::*;

struct Guest {
    sys: System,
    img: Image,
}

impl Guest {
    fn new() -> Self {
        let img = crate::tests::vm(&[0xc3]).image;
        Self {
            sys: System::new(&img),
            img,
        }
    }

    fn call(&mut self, op: &str, args: &[u64]) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = self.img.stack;
        for (reg, &arg) in [1, 2, 8, 9].into_iter().zip(args) {
            cpu.gpr[reg] = arg;
        }
        for (i, &arg) in args.iter().skip(4).enumerate() {
            self.img
                .put64(self.img.stack + 40 + i as u64 * 8, arg)
                .unwrap();
        }
        self.sys
            .call(
                &format!("winhttp.dll!{op}"),
                &mut cpu,
                &mut self.img,
                false,
                b"",
            )
            .unwrap();
        cpu.gpr[0]
    }

    fn fail(&mut self, op: &str, args: &[u64], code: u32) {
        assert_eq!(self.call(op, args), 0, "{op}");
        assert_eq!(
            self.img.read64(self.img.teb + 0x68).unwrap() as u32,
            code,
            "{op}"
        );
    }

    fn wide(&mut self, s: &str) -> u64 {
        let ptr = self.img.stack + 128;
        for (i, unit) in s.encode_utf16().chain([0]).enumerate() {
            let off = self.img.writable(ptr + 2 * i as u64, 2).unwrap();
            self.img.mem[off..off + 2].copy_from_slice(&unit.to_le_bytes());
        }
        ptr
    }

    fn request(&mut self, session: u64) -> (u64, u64) {
        let host = self.wide("test.invalid");
        let c = self.call("WinHttpConnect", &[session, host, 443, 0]);
        let r = self.call("WinHttpOpenRequest", &[c, 0, 0, 0, 0, 0, 0x800000]);
        assert!(c != 0 && r != 0 && c != r);
        (c, r)
    }
}

#[test]
fn synchronous_only_and_no_pending_requests() {
    let mut g = Guest::new();
    let module = g.sys.module("WINHTTP").unwrap();
    assert_eq!(
        g.sys
            .resolve(&g.img, module, "WinHttpSetStatusCallback".into())
            .unwrap(),
        0
    );
    assert_ne!(
        g.sys
            .resolve(&g.img, module, "WinHttpSendRequest".into())
            .unwrap(),
        0
    );
    g.fail("WinHttpOpen", &[0, 1, 0, 0, 0x10000000], NOT_SUPPORTED);
    g.fail("WinHttpOpen", &[0, 4, 0, 0, 0], NOT_SUPPORTED);
    g.fail("WinHttpOpen", &[0, 2, 0, 0, 0], INVALID_PARAMETER);
    let s = g.call("WinHttpOpen", &[0, 0, 0, 0, 0]);
    let (c, r) = g.request(s);
    g.fail("WinHttpOpenRequest", &[c, 0, 0, 0, 0, 1, 0], NOT_SUPPORTED);
    g.fail("WinHttpSendRequest", &[c, 0, 0, 0, 0, 0, 0], WRONG_TYPE);
    g.fail(
        "WinHttpSendRequest",
        &[r, 0, 0, 0, 1, 1, 0],
        INVALID_PARAMETER,
    );
    for _ in 0..2 {
        g.fail("WinHttpSendRequest", &[r, 0, 0, 0, 0, 0, 0], CANNOT_CONNECT);
        g.fail("WinHttpReceiveResponse", &[r, 0], WRONG_STATE);
    }
    assert_eq!(
        g.call("WinHttpWebSocketReceive", &[r]),
        u64::from(WRONG_TYPE)
    );
    assert_eq!(g.img.read64(g.img.teb + 0x68).unwrap() as u32, WRONG_STATE);
}

#[test]
fn closure_invalidates_only_descendants_and_never_reuses_handles() {
    let mut g = Guest::new();
    let a = g.call("WinHttpOpen", &[0, 1, 0, 0, 0]);
    let b = g.call("WinHttpOpen", &[0, 0, 0, 0, 0]);
    let (c1, r1) = g.request(a);
    let (c2, r2) = g.request(a);
    let (_, r3) = g.request(b);
    assert_eq!(g.call("WinHttpCloseHandle", &[c1]), 1);
    g.fail("WinHttpCloseHandle", &[r1], INVALID_HANDLE);
    g.fail(
        "WinHttpSendRequest",
        &[r2, 0, 0, 0, 0, 0, 0],
        CANNOT_CONNECT,
    );
    assert_eq!(g.call("WinHttpCloseHandle", &[a]), 1);
    for h in [c1, c2, r1, r2, a] {
        g.fail("WinHttpCloseHandle", &[h], INVALID_HANDLE);
    }
    g.fail(
        "WinHttpSendRequest",
        &[r3, 0, 0, 0, 0, 0, 0],
        CANNOT_CONNECT,
    );
    assert_eq!(g.call("WinHttpCloseHandle", &[b]), 1);
    assert!(g.sys.http.handles.is_empty());
    g.sys.http.serial = u32::MAX;
    g.fail("WinHttpOpen", &[0, 1, 0, 0, 0], OUT_OF_HANDLES);
}

#[test]
fn invalid_pointers_and_lengths_do_not_change_options() {
    let mut g = Guest::new();
    let s = g.call("WinHttpOpen", &[0, 1, 0, 0, 0]);
    g.fail("WinHttpConnect", &[s, u64::MAX, 0, 0], NO_ACCESS);
    assert_eq!(
        g.call("WinHttpSetTimeouts", &[s, u64::MAX, u64::MAX, 75, 90]),
        1
    );
    let (_, r) = g.request(s);
    g.fail(
        "WinHttpSetTimeouts",
        &[r, 1, 1, 1, 0xfffffffe],
        INVALID_PARAMETER,
    );
    g.fail("WinHttpSetOption", &[r, 63, u64::MAX, 4], NO_ACCESS);
    g.fail("WinHttpSetOption", &[r, 63, 0, 1], INSUFFICIENT_BUFFER);
    g.fail("WinHttpSetOption", &[r, 114, 1, 0], INVALID_PARAMETER);
    g.fail("WinHttpSetOption", &[r, 999, 0, 0], INVALID_OPTION);
    let p = g.img.stack + 128;
    g.img.put64(p, 0x1234567800000004).unwrap();
    g.fail("WinHttpQueryOption", &[r, 9, u64::MAX, p], NO_ACCESS);
    assert_eq!(g.img.read64(p).unwrap(), 0x1234567800000004);
    let h = &g.sys.http.handles[&r];
    assert_eq!(h.timeouts, [0, u32::MAX, 75, 90]);
    assert_eq!(h.disabled, 0);
    assert!(!h.upgrade);
}

#[test]
fn headers_are_bounded_and_validated_without_storing_values() {
    let mut g = Guest::new();
    let s = g.call("WinHttpOpen", &[0, 0, 0, 0, 0]);
    let (_, r) = g.request(s);
    for bad in [": empty", "a b: c", "field", "X: y\nb: c", "X: x\r\n: y"] {
        let ptr = g.wide(bad);
        g.fail(
            "WinHttpAddRequestHeaders",
            &[r, ptr, u64::MAX, 0x20000000],
            INVALID_HEADER,
        );
    }
    let ptr = g.wide("X: y\r\nB: c\r\n");
    g.fail(
        "WinHttpAddRequestHeaders",
        &[r, ptr, MAX_UNITS as u64 + 1, 0x20000000],
        INVALID_HEADER,
    );
    assert_eq!(
        g.call("WinHttpAddRequestHeaders", &[r, ptr, 4, 0x20000000]),
        1
    );
    assert_eq!(
        g.call("WinHttpAddRequestHeaders", &[r, ptr, u64::MAX, 0x20000000]),
        1
    );
    assert_eq!(g.sys.http.handles[&r].header_units, 16);
}
