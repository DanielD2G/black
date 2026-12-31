use super::*;
use crate::{pe::IMPORTS, win::windows::Callback};

const CREATE: &str = "dinput8.dll!DirectInput8Create";
const PAD: BlackPad = BlackPad {
    buttons: 0x9519,
    lx: i16::MIN,
    ly: i16::MIN,
    rx: i16::MAX,
    ry: 3,
    lt: 32,
    rt: 255,
};

fn words(img: &mut Image, p: u64, data: &[u32]) {
    let out = output(img, p, 4 * data.len()).unwrap();
    for (i, &value) in data.iter().enumerate() {
        put(out, i * 4, value);
    }
}

fn data_format(img: &mut Image, p: u64, size: u32, objects: &[(u64, u32, u32, u32)]) {
    words(img, p, &[32, 24, 1, size, objects.len() as u32]);
    img.put64(p + 24, p + 96).unwrap();
    for (i, &(guid, offset, kind, flags)) in objects.iter().enumerate() {
        let at = p + 96 + 24 * i as u64;
        img.put64(at, guid).unwrap();
        words(img, at + 8, &[offset, kind, flags]);
    }
}

#[test]
fn x64_enumerates_stops_creates_inside_callback_and_polls_through_vtables() {
    let mut code = vec![
        0x48, 0x83, 0xec, 0x28, 0x31, 0xc0, 0x48, 0x89, 0x44, 0x24, 0x20, 0x48, 0x89, 0xd9, 0xba,
        0, 8, 0, 0, 0x49, 0x89, 0xd8, 0x4c, 0x8d, 0x4b, 16, 0xff, 0xd6, // DirectInput8Create
        0x48, 0x8b, 0x4b, 16, 0x48, 0x8b, 1, 0xba, 4, 0, 0, 0, 0x49, 0x89, 0xf8, 0x49, 0x89, 0xd9,
        0xff, 0x50, 32, // EnumDevices
        0x89, 0x43, 80, 0x48, 0x8b, 0x4b, 24, 0x48, 0x85, 0xc9, 0x75, 5, 0x48, 0x83, 0xc4, 0x28,
        0xc3, 0x48, 0x8b, 1, 0x48, 0x8d, 0x53, 40, 0xff, 0x50, 88, // SetDataFormat
        0x48, 0x8b, 0x4b, 24, 0x48, 0x8b, 1, 0xff, 0x50, 56, // Acquire
        0x48, 0x8b, 0x4b, 24, 0x48, 0x8b, 1, 0xff, 0x90, 200, 0, 0, 0, // Poll
        0x48, 0x8b, 0x4b, 24, 0x48, 0x8b, 1, 0xba, 8, 0, 0, 0, 0x4c, 0x8d, 0x43, 72, 0xff, 0x50,
        72, 0x48, 0x83, 0xc4, 0x28, 0xc3, // GetDeviceState
    ];
    let callback = code.len();
    code.extend([
        0x48, 0x83, 0xec, 0x28, 0xff, 0x42, 32, 0x8b, 1, 0x89, 0x42, 36, 0x4c, 0x8d, 0x42, 24,
        0x4c, 0x8b, 0x52, 16, 0x48, 0x8d, 0x51, 4, 0x4c, 0x89, 0xd1, 0x48, 0x8b, 1, 0x45, 0x31,
        0xc9, 0xff, 0x50, 24, // CreateDevice returns DIENUM_STOP on success.
        0x48, 0x83, 0xc4, 0x28, 0xc3,
    ]);
    for attached in [false, true] {
        let mut v = crate::tests::vm(&code);
        let p = v.image.stack - 32768;
        output(&mut v.image, p, 16)
            .unwrap()
            .copy_from_slice(&INPUT_W);
        data_format(&mut v.image, p + 40, 8, &[(0, 0, 0x102, 0), (0, 5, 4, 0)]);
        v.image.imports.insert(IMPORTS, CREATE.into());
        v.cpu.gpr[3] = p;
        v.cpu.gpr[6] = IMPORTS;
        v.cpu.gpr[7] = v.image.entry + callback as u64;
        if attached {
            v.test_pad(1, PAD);
            v.test_pad(3, BlackPad::default());
        }
        assert_eq!(v.run(), Ok(0));
        assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
        assert_eq!(
            v.image.read64(p + 32),
            Ok(if attached { (1100 << 32) | 1 } else { 0 })
        );
        assert_eq!(
            v.image.read64(p + 72),
            Ok(if attached { (0x80 << 40) | 65535 } else { 0 })
        );
        assert_eq!(v.image.read64(p + 80), Ok(0));
    }
}

struct Guest {
    sys: System,
    img: Image,
    scratch: u64,
}

impl Guest {
    fn new() -> Self {
        let img = crate::tests::vm(&[0xc3]).image;
        Self {
            sys: System::new(&img),
            scratch: img.stack - 16384,
            img,
        }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = self.img.stack - 128;
        self.img
            .put64(cpu.gpr[4] + 40, args.get(4).copied().unwrap_or_default())
            .unwrap();
        for (reg, &arg) in [1, 2, 8, 9].into_iter().zip(args) {
            cpu.gpr[reg] = arg;
        }
        self.sys
            .call(name, &mut cpu, &mut self.img, false, &[])
            .unwrap();
        assert_eq!(cpu.gpr[4], self.img.stack - 120);
        cpu.gpr[0]
    }

    fn method(&mut self, object: u64, slot: u64, args: &[u64]) -> u64 {
        let table = self.img.read64(object).unwrap();
        let addr = self.img.read64(table + slot * 8).unwrap();
        let name = self.sys.functions[&addr].clone();
        self.call(&name, &[&[object][..], args].concat())
    }

    fn factory(&mut self, iid: Guid) -> u64 {
        let p = self.scratch;
        output(&mut self.img, p, 16).unwrap().copy_from_slice(&iid);
        assert_eq!(self.call(CREATE, &[self.img.base, 0x800, p, p + 16]), 0);
        self.img.read64(p + 16).unwrap()
    }

    fn device(&mut self, factory: u64, index: usize) -> u64 {
        let p = self.scratch;
        output(&mut self.img, p, 16)
            .unwrap()
            .copy_from_slice(&info::instance(index));
        assert_eq!(self.method(factory, 3, &[p, p + 24]), 0);
        self.img.read64(p + 24).unwrap()
    }
}

#[test]
fn creation_errors_presence_and_com_identity() {
    let mut g = Guest::new();
    let p = g.scratch;
    let dll = b"DINPUT8.dll\0";
    let name = b"DirectInput8Create\0";
    output(&mut g.img, p + 512, dll.len())
        .unwrap()
        .copy_from_slice(dll);
    output(&mut g.img, p + 544, name.len())
        .unwrap()
        .copy_from_slice(name);
    let module = g.call("kernel32.dll!LoadLibraryA", &[p + 512]);
    assert_ne!(module, 0);
    let addr = g.call("kernel32.dll!GetProcAddress", &[module, p + 544]);
    assert_eq!(g.sys.functions[&addr].as_ref(), CREATE);
    output(&mut g.img, p, 16).unwrap().copy_from_slice(&INPUT_A);
    for (hinst, ver, outer, error) in [
        (0, 0x800, 0, INVALID),
        (1, 0, 0, 0x80070015),
        (1, 0x700, 0, 0x80070481),
        (1, 0x801, 0, 0x8007047e),
        (1, 0x800, 1, NO_AGGREGATION),
    ] {
        g.img.put64(p + 16, u64::MAX).unwrap();
        assert_eq!(g.call(CREATE, &[hinst, ver, p, p + 16, outer]), error);
        assert_eq!(g.img.read64(p + 16), Ok(0));
    }
    assert_eq!(g.call(CREATE, &[1, 0x800, p, 0]), POINTER);
    assert_eq!(g.call(CREATE, &[1, 0x800, p + 32, p + 16]), NO_INTERFACE);
    let a = g.factory(INPUT_A);
    output(&mut g.img, p, 16).unwrap().copy_from_slice(&INPUT_W);
    assert_eq!(g.method(a, 0, &[p, p + 24]), 0);
    let w = g.img.read64(p + 24).unwrap();
    assert_ne!(w, a);
    assert_eq!(g.method(w, 1, &[]), 3);
    assert_eq!(g.method(a, 2, &[]), 2);
    assert_eq!(g.method(w, 0, &[p + 32, p + 24]), NO_INTERFACE);
    assert_eq!(g.img.read64(p + 24), Ok(0));
    output(&mut g.img, p, 16)
        .unwrap()
        .copy_from_slice(&info::instance(2));
    assert_eq!(g.method(w, 5, &[p]), 1);
    assert_eq!(g.method(a, 3, &[p, p + 24]), NOT_REGISTERED);
    assert_eq!(g.img.read64(p + 24), Ok(0));
    g.sys.update_pad(2, Some(PAD));
    assert_eq!(g.method(w, 5, &[p]), 0);
    let dev = g.device(a, 2);
    assert_eq!(g.method(w, 2, &[]), 1);
    assert_eq!(g.method(a, 2, &[]), 0);
    words(&mut g.img, p + 64, &[580]);
    assert_eq!(g.method(dev, 15, &[p + 64]), 0);
    let info = read(&g.img, p + 64, 580).unwrap();
    assert_eq!(&info[40..73], b"Controller (XBOX 360 For Windows)");
    assert_eq!(word(info, 20), 0x028e045e);
    assert_eq!(word(info, 576), 0x50001);
    assert_eq!(g.method(dev, 2, &[]), 0);
    assert!(g.sys.input.direct.objects.is_empty());
}

#[test]
fn formats_polling_and_reconnection() {
    let mut g = Guest::new();
    let factory = g.factory(INPUT_W);
    g.sys.update_pad(2, Some(PAD));
    let dev = g.device(factory, 2);
    let f = g.scratch + 64;
    let out = g.scratch + 8192;
    assert_eq!(g.method(dev, 7, &[]), INVALID);
    assert_eq!(g.method(dev, 25, &[]), NOT_ACQUIRED);
    assert_eq!(g.method(dev, 9, &[80, out]), NOT_ACQUIRED);
    assert_eq!(g.method(dev, 13, &[0, 6]), INVALID_HANDLE);
    assert_eq!(g.method(dev, 13, &[0, 3]), INVALID);
    assert_eq!(g.method(dev, 13, &[0, 10]), 0);
    assert_eq!(g.method(dev, 10, &[24, out, out + 32]), NOT_BUFFERED);
    assert_eq!(g.method(dev, 18, &[]), UNSUPPORTED);
    for (size, buttons) in [(80u64, 32), (272, 128)] {
        let mut entries = Vec::new();
        for i in 0..8 {
            let ptr = f + 5000 + 16 * i;
            let mut id = object_guid(i as usize);
            if i >= 6 {
                id[0] = 0xe4;
            }
            output(&mut g.img, ptr, 16).unwrap().copy_from_slice(&id);
            entries.push((ptr, i as u32 * 4, 0x80ffff03, 0x100));
        }
        entries.extend((0..4).map(|i| (0, 32 + 4 * i, 0x80ffff10, 0)));
        entries.extend((0..buttons).map(|i| (0, 48 + i, 0x80ffff0c, 0)));
        if size == 272 {
            for aspect in 2..=4 {
                entries.extend((0..8).map(|i| {
                    (
                        f + 5000 + 16 * i,
                        176 + 32 * (aspect - 2) + 4 * i as u32,
                        0x80ffff03,
                        aspect * 256,
                    )
                }));
            }
        }
        data_format(&mut g.img, f, size as u32, &entries);
        assert_eq!(g.method(dev, 11, &[f]), 0);
        output(&mut g.img, f, 5000).unwrap().fill(0xcc);
        assert_eq!(g.method(dev, 7, &[]), 0);
        assert_eq!(g.method(dev, 7, &[]), 1);
        assert_eq!(g.method(dev, 11, &[f]), ACQUIRED);
        assert_eq!(g.method(dev, 13, &[0, 10]), ACQUIRED);
        assert_eq!(g.method(dev, 25, &[]), 0);
        output(&mut g.img, out - 1, 274).unwrap().fill(0xcc);
        assert_eq!(g.method(dev, 9, &[size - 1, out]), INVALID);
        assert_eq!(g.img.read64(out), Ok(0xcccccccccccccccc));
        assert_eq!(g.method(dev, 9, &[size, out]), 0);
        let bytes = read(&g.img, out - 1, size as usize + 2).unwrap();
        assert_eq!(bytes[0], 0xcc);
        assert_eq!(bytes[size as usize + 1], 0xcc);
        let state = &bytes[1..size as usize + 1];
        assert_eq!(
            [0, 4, 8, 12, 16, 20].map(|p| word(state, p)),
            [0, 65535, 16 * 257, 65535, 32765, 32768]
        );
        assert_eq!(&state[24..32], &[0; 8]);
        assert_eq!(&state[32..48], &[0xff; 16]);
        assert_eq!(
            &state[48..62],
            &[128, 0, 0, 128, 128, 0, 128, 0, 0, 0, 128, 0, 0, 128]
        );
        assert!(state[62..].iter().all(|&x| x == 0));
        g.sys.update_pad(2, None);
        assert_eq!(g.method(dev, 25, &[]), INPUT_LOST);
        assert_eq!(g.method(dev, 7, &[]), INPUT_LOST);
        g.sys.update_pad(2, Some(BlackPad::default()));
        assert_eq!(g.method(dev, 9, &[size, out]), INPUT_LOST);
        assert_eq!(g.method(dev, 7, &[]), 0);
        assert_eq!(g.method(dev, 9, &[size, out]), 0);
        assert_eq!(g.img.read64(out), Ok(0x800000008000));
        assert_eq!(g.method(dev, 8, &[]), 0);
        assert_eq!(g.method(dev, 8, &[]), 1);
        g.sys.update_pad(2, Some(PAD));
    }
}

#[test]
fn metadata_filters_and_properties_match_the_hid_collection() {
    let mut g = Guest::new();
    let factory = g.factory(INPUT_A);
    let callback = g.img.entry;
    let p = g.scratch + 64;
    g.sys.update_pad(0, Some(PAD));
    g.sys.update_pad(3, Some(PAD));
    for (class, flags, status) in [
        (5, 0, INVALID),
        (0, 8, INVALID),
        (3, 0, 0),
        (4, 0x100, 0),
        (0x14, 0, 0),
    ] {
        assert_eq!(g.method(factory, 4, &[class, callback, p, flags]), status);
        assert!(g.sys.windows.pending.is_none());
    }
    assert_eq!(g.method(factory, 4, &[4, 0, p, 0]), INVALID);
    assert_eq!(g.method(factory, 4, &[0x15, callback, p, 1]), 0);
    let Some(Callback::Enumerate(calls)) = g.sys.windows.pending.take() else {
        panic!()
    };
    assert_eq!(calls.len(), 2);
    for (call, i) in calls.iter().zip([0, 3]) {
        assert_eq!(call.proc, callback);
        assert_eq!(call.args[1], p);
        assert_eq!(guid_at(&g.img, call.args[0] + 4), Ok(info::instance(i)));
    }
    let dev = g.device(factory, 3);
    words(&mut g.img, p, &[44]);
    assert_eq!(g.method(dev, 3, &[p]), 0);
    let caps = read(&g.img, p, 44).unwrap();
    assert_eq!([8, 12, 16, 20].map(|i| word(caps, i)), [0x10215, 6, 14, 0]);
    assert_eq!(word(caps, 4) & 0x101, 1);
    for (flags, count) in [(3, 6), (12, 14), (0, 20)] {
        assert_eq!(g.method(dev, 4, &[callback, p, flags]), 0);
        let Some(Callback::Enumerate(objects)) = g.sys.windows.pending.take() else {
            panic!()
        };
        assert_eq!(objects.len(), count);
        for call in objects {
            let desc = read(&g.img, call.args[0], 316).unwrap().to_vec();
            let id = word(&desc, 24);
            let usage = word(&desc, 304).rotate_left(16);
            assert_eq!(word(&desc, 0), 316);
            for (obj, how) in [(id, 2), (usage, 3)] {
                words(&mut g.img, p, &[316]);
                assert_eq!(g.method(dev, 14, &[p, obj as u64, how]), 0);
                assert_eq!(read(&g.img, p, 316).unwrap(), desc);
            }
        }
    }
    words(&mut g.img, p, &[552, 16, 0, 0]);
    assert_eq!(g.method(dev, 5, &[12, p]), 0);
    assert_eq!(guid_at(&g.img, p + 16), Ok(hid::GUID));
    let path = hid::name(3)
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    assert_eq!(read(&g.img, p + 32, path.len()).unwrap(), path);
    words(&mut g.img, p, &[20, 16, 0, 0]);
    assert_eq!(g.method(dev, 5, &[24, p]), 0);
    assert_eq!(word(read(&g.img, p, 20).unwrap(), 16), 0x028e045e);
    assert_eq!(g.method(dev, 6, &[24, p]), DENIED);
    assert_eq!(g.method(dev, 6, &[1, p]), UNSUPPORTED);
    g.sys.update_pad(3, None);
    words(&mut g.img, p, &[24]);
    assert_eq!(g.method(dev, 3, &[p]), 0);
    assert_eq!(word(read(&g.img, p, 24).unwrap(), 4) & 1, 0);
}

#[test]
fn rejects_bad_formats_and_respects_offsets_ranges_and_exclusivity() {
    let mut g = Guest::new();
    g.sys.update_pad(1, Some(PAD));
    let factory = g.factory(INPUT_A);
    let dev = g.device(factory, 1);
    let second = g.device(factory, 1);
    let f = g.scratch + 64;
    let p = f + 1024;
    let state = p + 512;
    for (offset, kind, expected) in [
        (5, 2, INVALID),
        (4, 0x602, INVALID),
        (0, 0x10, INVALID),
        (0, 0x804, 0),
        (0, 0x80000010, 0),
        (u32::MAX, 0x80000010, INVALID),
    ] {
        data_format(&mut g.img, f, 8, &[(0, offset, kind, 0)]);
        assert_eq!(g.method(dev, 11, &[f]), expected);
    }
    data_format(&mut g.img, f, 8, &[(0, 4, 2, 0), (0, 6, 0x304, 0)]);
    assert_eq!(g.method(dev, 11, &[f]), INVALID);
    data_format(&mut g.img, f, 8, &[(0, 4, 2, 0), (0, 0, 0x304, 0)]);
    g.img.put64(f + 24, u64::MAX).unwrap();
    assert_eq!(g.method(dev, 11, &[f]), POINTER);
    g.img.put64(f + 24, f + 96).unwrap();
    words(&mut g.img, f + 8, &[2]);
    assert_eq!(g.method(dev, 11, &[f]), UNSUPPORTED);
    words(&mut g.img, f + 8, &[1]);
    for handle in [dev, second] {
        assert_eq!(g.method(handle, 11, &[f]), 0);
    }
    assert_eq!(g.method(dev, 13, &[super::super::DESKTOP_HWND, 9]), 0);
    assert_eq!(g.method(dev, 7, &[]), 0);
    assert_eq!(g.method(second, 7, &[]), DENIED);
    assert_eq!(g.method(dev, 9, &[8, state]), 0);
    assert_eq!(g.img.read64(state), Ok(128));
    words(&mut g.img, p, &[24, 16, 4, 1, (-1000i32) as u32, 1000]);
    assert_eq!(g.method(dev, 6, &[4, p]), 0);
    words(&mut g.img, p, &[24, 16, 2, 2, 0, 0]);
    assert_eq!(g.method(dev, 5, &[4, p]), 0);
    assert_eq!(
        g.img.read64(p + 16),
        Ok((1000 << 32) | ((-1000i32) as u32 as u64))
    );
    assert_eq!(g.method(dev, 9, &[8, state]), 0);
    assert_eq!(g.img.read64(state), Ok(((-1000i64) as u64) << 32 | 128));
    g.sys.update_pad(
        1,
        Some(BlackPad {
            lx: 1200,
            ..Default::default()
        }),
    );
    words(&mut g.img, p, &[20, 16, 0x10030, 3, 10001]);
    assert_eq!(g.method(dev, 6, &[5, p]), INVALID);
    words(&mut g.img, p + 16, &[500]);
    assert_eq!(g.method(dev, 6, &[5, p]), 0);
    assert_eq!(g.method(dev, 9, &[8, state]), 0);
    assert_eq!(g.img.read64(state), Ok(0));
    assert_eq!(g.method(dev, 9, &[8, u64::MAX]), POINTER);
    assert_eq!(g.method(dev, 2, &[]), 0);
    assert_eq!(g.method(second, 7, &[]), 0);
    assert_eq!(g.method(second, 9, &[8, state]), 0);
    assert_eq!(g.img.read64(state), Ok(33968 << 32));
}

#[test]
#[ignore = "ARM64 microbenchmark, pass --ignored --nocapture"]
fn state_cost() {
    use std::{hint::black_box, time::Instant};
    let mut g = Guest::new();
    let p = g.scratch;
    let objects = (0..6)
        .map(|i| (0, 4 * i, 0xffff03, 0x100))
        .chain((0..4).map(|i| (0, 32 + 4 * i, 0x80ffff10, 0)))
        .chain((0..128).map(|i| (0, 48 + i, 0x80ffff0c, 0)))
        .collect::<Vec<_>>();
    data_format(&mut g.img, p, 272, &objects);
    let mut f = Format::parse(&g.img, p).unwrap();
    let axes = [Axis::default(); AXES];
    const N: u32 = 50_000;
    for changed in [false, true] {
        for cache in [false, true] {
            let mut timings = [0.; 5];
            let mut bytes = [0; 272];
            for ns in &mut timings {
                let mut sum = 0;
                let start = Instant::now();
                for i in 0..N {
                    let mut pad = PAD;
                    if changed {
                        pad.lx += (i & 1) as i16;
                    }
                    if !cache {
                        f.invalidate();
                    }
                    bytes.copy_from_slice(f.poll(black_box(pad), &axes, true));
                    sum += word(black_box(&bytes), 0);
                }
                *ns = start.elapsed().as_nanos() as f64 / f64::from(N);
                assert_eq!(sum, if changed { N / 2 } else { 0 });
                assert_eq!(bytes[48], 128);
                assert_eq!(word(&bytes, 32), u32::MAX);
            }
            timings.sort_by(f64::total_cmp);
            eprintln!(
                "DirectInput 272 bytes changed={changed} cache={cache} {:.2} ns/state",
                timings[2]
            );
        }
    }
}

#[test]
fn foreground_device_loses_exclusivity_when_its_window_is_hidden() {
    let mut g = Guest::new();
    let class = g.scratch + 64;
    words(&mut g.img, class, &[80]);
    g.img.put64(class + 8, g.img.entry).unwrap();
    g.img.put64(class + 64, class + 96).unwrap();
    output(&mut g.img, class + 96, 4)
        .unwrap()
        .copy_from_slice(b"Pad\0");
    let atom = g.call("user32.dll!RegisterClassExA", &[class]);
    let window = g.call("user32.dll!CreateWindowExA", &[0, atom]);
    assert_ne!(window, 0);
    g.sys.windows.pending.take();
    g.sys.update_pad(0, Some(PAD));
    let input = g.factory(INPUT_W);
    let exclusive = g.device(input, 0);
    let shared = g.device(input, 0);
    data_format(&mut g.img, class, 4, &[(0, 0, 2, 0)]);
    for dev in [exclusive, shared] {
        assert_eq!(g.method(dev, 11, &[class]), 0);
    }
    assert_eq!(g.method(exclusive, 13, &[window, 5]), 0);
    assert_eq!(g.method(exclusive, 7, &[]), DENIED);
    g.call("user32.dll!ShowWindow", &[window, 5]);
    assert_eq!(g.method(exclusive, 7, &[]), 0);
    assert_eq!(g.method(shared, 7, &[]), DENIED);
    g.call("user32.dll!ShowWindow", &[window, 0]);
    assert_eq!(g.method(shared, 7, &[]), 0);
    assert_eq!(g.method(exclusive, 25, &[]), INPUT_LOST);
    g.call("user32.dll!ShowWindow", &[window, 5]);
    assert_eq!(g.method(exclusive, 7, &[]), DENIED);
    assert_eq!(g.method(shared, 8, &[]), 0);
    assert_eq!(g.method(exclusive, 7, &[]), 0);
}

const CO_CREATE: &str = "ole32.dll!CoCreateInstance";

impl Guest {
    fn co_create(&mut self, iid: Guid) -> u64 {
        let p = self.scratch + 256;
        output(&mut self.img, p, 16)
            .unwrap()
            .copy_from_slice(&CLASS8);
        output(&mut self.img, p + 16, 16)
            .unwrap()
            .copy_from_slice(&iid);
        assert_eq!(self.call(CO_CREATE, &[p, 0, 23, p + 16, p + 32]), 0);
        self.img.read64(p + 32).unwrap()
    }
}

#[test]
fn com_activation_checks_output_apartment_context_and_aggregation() {
    let mut g = Guest::new();
    let p = g.scratch;
    output(&mut g.img, p, 16).unwrap().copy_from_slice(&CLASS8);
    output(&mut g.img, p + 16, 16)
        .unwrap()
        .copy_from_slice(&INPUT_A);
    let out = p + 32;
    g.img.put64(out, u64::MAX).unwrap();
    assert_eq!(g.call(CO_CREATE, &[p, 0, 1, p + 16, 0]), POINTER);
    assert_eq!(g.call(CO_CREATE, &[p, 0, 1, p + 16, out]), 0x800401f0);
    assert_eq!(g.img.read64(out), Ok(0));
    assert_eq!(g.call("ole32.dll!CoInitializeEx", &[0, 0]), 0);
    for (outer, context, iid, hr) in [
        (0, 4, p + 16, NOT_REGISTERED),
        (p, 1, p + 16, NO_AGGREGATION),
        (0, 1, p, NO_INTERFACE),
        (0, 1, 0, POINTER),
    ] {
        g.img.put64(out, u64::MAX).unwrap();
        assert_eq!(g.call(CO_CREATE, &[p, outer, context, iid, out]), hr);
        assert_eq!(g.img.read64(out), Ok(0));
        assert!(g.sys.input.direct.objects.is_empty());
    }
    for iid in [INPUT_A, INPUT_W, UNKNOWN] {
        let factory = g.co_create(iid);
        assert_eq!(g.method(factory, 1, &[]), 2);
        assert_eq!(g.method(factory, 2, &[]), 1);
        assert_eq!(g.method(factory, 2, &[]), 0);
    }
    g.call("ole32.dll!CoUninitialize", &[]);
    assert_eq!(g.call(CO_CREATE, &[p, 0, 1, p + 16, out]), 0x800401f0);
    assert_eq!(g.img.read64(out), Ok(0));
}

#[test]
fn com_uninitialized_validates_arguments_before_state() {
    let mut g = Guest::new();
    let p = g.scratch;
    let callback = g.img.entry;
    assert_eq!(g.call("ole32.dll!CoInitializeEx", &[0, 2]), 0);
    let factory = g.co_create(INPUT_A);
    output(&mut g.img, p, 16)
        .unwrap()
        .copy_from_slice(&info::instance(2));
    g.sys.update_pad(2, Some(PAD));
    for (id, hr) in [(0, POINTER), (p, NOT_INITIALIZED)] {
        g.img.put64(p + 16, u64::MAX).unwrap();
        assert_eq!(g.method(factory, 3, &[id, 0, 0]), POINTER);
        assert_eq!(g.method(factory, 3, &[id, p + 16, 0]), hr);
        assert_eq!(g.img.read64(p + 16), Ok(0));
        assert_eq!(g.method(factory, 5, &[id]), hr);
    }
    for (class, proc, flags, hr) in [
        (0, 0, 0, INVALID),
        (0, callback, 0, NOT_INITIALIZED),
        (4, callback, 1, NOT_INITIALIZED),
        (4, callback, u32::MAX as u64, INVALID),
        (5, callback, 0, INVALID),
    ] {
        assert_eq!(g.method(factory, 4, &[class, proc, 0, flags]), hr);
        assert!(g.sys.windows.pending.is_none());
    }
    assert_eq!(g.method(factory, 6, &[0, 0]), NOT_INITIALIZED);
    assert_eq!(g.method(factory, 6, &[0, 1]), INVALID);
    assert_eq!(g.method(factory, 6, &[0xdeadbeef, 1]), INVALID_HANDLE);
    assert_eq!(g.method(factory, 2, &[]), 0);
}

#[test]
fn com_interfaces_share_initialization_and_lifetime_per_instance() {
    let mut g = Guest::new();
    let p = g.scratch;
    let out = p + 64;
    let module = g.img.base;
    assert_eq!(g.call("ole32.dll!CoInitializeEx", &[0, 0]), 0);
    let a = g.co_create(INPUT_A);
    let other = g.co_create(INPUT_W);
    g.img.put64(out, u64::MAX).unwrap();
    assert_eq!(g.method(a, 0, &[0, out]), POINTER);
    assert_eq!(g.img.read64(out), Ok(u64::MAX));
    output(&mut g.img, p, 16)
        .unwrap()
        .copy_from_slice(&DEVICE_A);
    assert_eq!(g.method(a, 0, &[p, out]), NO_INTERFACE);
    assert_eq!(g.img.read64(out), Ok(0));
    output(&mut g.img, p, 16).unwrap().copy_from_slice(&INPUT_W);
    assert_eq!(g.method(a, 0, &[p, 0]), POINTER);
    assert_eq!(g.method(a, 0, &[p, out]), 0);
    let w = g.img.read64(out).unwrap();
    assert_ne!(a, w);
    output(&mut g.img, p, 16).unwrap().copy_from_slice(&UNKNOWN);
    assert_eq!(g.method(a, 0, &[p, out]), 0);
    assert_eq!(g.img.read64(out), Ok(w));
    output(&mut g.img, p, 16)
        .unwrap()
        .copy_from_slice(&info::instance(2));
    for (hinst, version, hr) in [
        (0, 0x800, INVALID),
        (module, 0, NOT_INITIALIZED),
        (module, 0x7ff, 0x80070481),
        (module, 0x801, 0x8007047e),
    ] {
        assert_eq!(g.method(w, 7, &[hinst, version]), hr);
        assert_eq!(g.method(a, 5, &[p]), NOT_INITIALIZED);
    }
    assert_eq!(g.method(w, 7, &[module, 0x800]), 0);
    assert_eq!(g.method(a, 7, &[module, 0x800]), 0);
    assert_eq!(g.method(w, 7, &[module, 0]), NOT_INITIALIZED);
    assert_eq!(g.method(a, 5, &[p]), 1);
    assert_eq!(g.method(other, 5, &[p]), NOT_INITIALIZED);
    g.sys.update_pad(2, Some(PAD));
    assert_eq!(g.method(a, 5, &[p]), 0);
    let device = g.device(w, 2);
    assert_eq!(g.method(w, 2, &[]), 2);
    assert_eq!(g.method(a, 2, &[]), 1);
    assert_eq!(g.method(w, 2, &[]), 0);
    assert_eq!(g.method(other, 2, &[]), 0);
    assert_eq!(g.method(device, 2, &[]), 0);
    assert!(g.sys.input.direct.objects.is_empty());
}

#[test]
fn sony_directinput_keeps_physical_guids_and_switches_only_bridge_vidpid() {
    use crate::win::{
        string,
        xinput::{HidBus, HidMode, HidPad},
    };
    for mode in [HidMode::Native, HidMode::Automatic, HidMode::XInput] {
        let mut g = Guest::new();
        let device = HidPad {
            vendor: 0x054c,
            product: 0x09cc,
            version: 1,
            bus: HidBus::Usb,
            mode,
        };
        let mut report = [0; 64];
        report[0] = 1;
        report[5] = 0x28;
        g.sys.update_hid_pad(1, device, &report).unwrap();
        let factory = g.factory(INPUT_W);
        let p = g.scratch + 64;
        let callback = g.img.entry;
        assert_eq!(g.method(factory, 4, &[4, callback, 0, 1]), 0);
        let Some(Callback::Enumerate(calls)) = g.sys.windows.pending.take() else {
            panic!()
        };
        assert_eq!(calls.len(), 1);
        let info = calls[0].args[0];
        let instance = guid_at(&g.img, info + 4).unwrap();
        assert_ne!(instance, info::instance(1));
        assert_eq!(g.img.read64(info + 20).unwrap() as u32, 0x09cc054c);
        assert_eq!(
            string(&g.img, info + 40, true).unwrap(),
            "Wireless Controller"
        );
        assert_eq!(g.method(factory, 5, &[info + 20]), 0);
        assert_eq!(g.method(factory, 3, &[info + 4, p]), 0);
        let dev = g.img.read64(p).unwrap();
        words(&mut g.img, p, &[552, 16, 0, 0]);
        assert_eq!(g.method(dev, 5, &[12, p]), 0);
        let path = string(&g.img, p + 32, true).unwrap();
        assert_eq!(path, g.sys.hid_name(1));
        assert!(path.contains("VID_054C&PID_09CC"));
        assert_eq!(path.contains("&IG_01"), mode == HidMode::XInput);
        let h = g.call("kernel32.dll!CreateFileW", &[p + 32, 0x8000_0000, 7, 0, 3]);
        assert_ne!(h, u64::MAX);
        let vidpid = |g: &mut Guest| {
            words(&mut g.img, p, &[20, 16, 0, 0]);
            assert_eq!(g.method(dev, 5, &[24, p]), 0);
            g.img.read64(p + 16).unwrap() as u32
        };
        let initial = if mode == HidMode::Native {
            0x09cc054c
        } else {
            0x028e045e
        };
        assert_eq!(vidpid(&mut g), initial);
        for i in 1..=2 {
            assert_eq!(g.call("kernel32.dll!ReadFile", &[h, p, 64, p + 120, 0]), 1);
            let claimed = mode == HidMode::Automatic && i == 2;
            assert_eq!(vidpid(&mut g), if claimed { 0x09cc054c } else { initial });
        }
        words(&mut g.img, p, &[1100]);
        assert_eq!(g.method(dev, 15, &[p]), 0);
        assert_eq!(guid_at(&g.img, p + 4), Ok(instance));
        assert_eq!(g.img.read64(p + 20).unwrap() as u32, 0x09cc054c);
        assert_eq!(g.call("kernel32.dll!CloseHandle", &[h]), 1);
        assert_eq!(vidpid(&mut g), initial);
        assert!(g.sys.disconnect_hid_pad(1));
        g.sys.update_hid_pad(1, device, &report).unwrap();
        assert_eq!(g.method(factory, 5, &[info + 4]), 1);
        words(&mut g.img, p, &[44]);
        assert_eq!(g.method(dev, 3, &[p]), 0);
        assert_eq!(g.img.read64(p + 4).unwrap() & 1, 0);
        words(&mut g.img, p, &[552, 16, 0, 0]);
        assert_eq!(g.method(dev, 5, &[12, p]), 0);
        assert_eq!(string(&g.img, p + 32, true).unwrap(), path);
        assert_ne!(g.sys.hid_name(1), path);
        assert_eq!(g.method(dev, 2, &[]), 0);
        assert_eq!(g.method(factory, 2, &[]), 0);
    }
}
