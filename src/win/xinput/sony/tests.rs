use super::super::{
    Operation::{self, *},
    hid::tests::call,
};
use super::*;
use crate::win::{Image, paths, string};
use std::sync::atomic::{AtomicU64, Ordering};

#[test]
fn virtual_pad_has_one_xinput_identity_across_interfaces() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    sys.update_pad(0, Some(BlackPad::default()));
    let id = sys.pad_identity(0);
    assert_eq!(id.attributes(), (0x045e, 0x028e, 1));
    assert_eq!(sys.xinput_identity(0), Some(id.attributes()));
    assert_eq!(id.hardware(), "VID_045E&PID_028E&IG_00");
    assert!(id.path().contains(&id.hardware()));
    let out = img.stack - 64;
    assert_eq!(sys.input.execute(&mut img, CapsEx, 0, 1, out), Ok(0));
    assert_eq!(img.read64(out + 20).unwrap(), 0x0001_028e_045e);
}

fn device(product: u16, bus: HidBus, mode: HidMode) -> HidPad {
    HidPad {
        vendor: 0x054c,
        product,
        version: 0x1234,
        bus,
        mode,
    }
}

fn setup() -> (Image, System) {
    let img = crate::tests::vm(&[0xc3]).image;
    let sys = System::new(&img);
    (img, sys)
}

fn bytes(img: &Image, p: u64, n: usize) -> &[u8] {
    let off = img.offset(p, n).unwrap();
    &img.mem[off..off + n]
}

fn open(sys: &mut System, img: &mut Image, index: usize, overlapped: bool) -> u64 {
    let key = img.stack - 4096;
    let name = sys.hid_name(index);
    paths::write(img, key, &name, true, name.len()).unwrap();
    let flags = if overlapped { 0x4000_0000 } else { 0 };
    let h = call(
        sys,
        img,
        "CreateFileW",
        &[key, 0x8000_0000, 7, 0, 3, flags, 0],
    );
    assert_ne!(h, u64::MAX);
    h
}

#[test]
fn sony_usb_and_bluetooth_layouts_preserve_the_native_report_and_xinput_packet() {
    let (mut img, mut sys) = setup();
    let out = img.stack - 512;
    let n = out + 128;
    let normal = [
        1, 0, 0, 0, 0xf9, 0xf3, 19, 201, 0, 128, 255, 127, 255, 127, 0, 128,
    ];
    for (product, ds5) in [
        (0x05c4, false),
        (0x09cc, false),
        (0x0ce6, true),
        (0x0df2, true),
    ] {
        for (bus, id, len, base) in [
            (HidBus::Usb, 1, 64, 1),
            (HidBus::Bluetooth, 1, 10, 1),
            (
                HidBus::Bluetooth,
                if ds5 { 0x31 } else { 0x11 },
                78,
                if ds5 { 2 } else { 3 },
            ),
        ] {
            let dev = device(product, bus, HidMode::XInput);
            let mut data = vec![0x5a; len];
            data[0] = id;
            if ds5 && len != 10 {
                data[base..base + 10]
                    .copy_from_slice(&[0, 0, 255, 255, 19, 201, 7, 0xf1, 0xff, 0xfd]);
            } else {
                data[base..base + 9].copy_from_slice(&[0, 0, 255, 255, 0xf1, 0xff, 0xfd, 19, 201]);
            }
            let packet = u32::from_le_bytes(sys.input.slots[0].state[..4].try_into().unwrap()) + 1;
            assert_eq!(sys.update_hid_pad(0, dev, &data), Ok(true));
            assert_eq!(sys.update_hid_pad(0, dev, &data), Ok(false));
            assert_eq!(sys.input.execute(&mut img, State, 0, out, 0), Ok(0));
            let mut expected = normal;
            expected[..4].copy_from_slice(&packet.to_le_bytes());
            assert_eq!(bytes(&img, out, 16), expected);
            assert_eq!(sys.input.execute(&mut img, StateEx, 0, out, 0), Ok(0));
            expected[5] |= 4;
            assert_eq!(bytes(&img, out, 16), expected);
            let h = open(&mut sys, &mut img, 0, false);
            for _ in 0..2 {
                assert_eq!(
                    call(&mut sys, &mut img, "ReadFile", &[h, out, len as u64, n, 0]),
                    1
                );
                assert_eq!(img.read64(n).unwrap() as u32, len as u32);
                assert_eq!(bytes(&img, out, len), data);
            }
            assert_eq!(sys.xinput_identity(0), Some((0x045e, 0x028e, 0x1234)));
            assert!(sys.hid_name(0).contains("&IG_00#"));
            assert_eq!(call(&mut sys, &mut img, "CloseHandle", &[h]), 1);
            assert!(sys.update_pad(0, None));
        }
    }
}

#[test]
fn sony_hats_buttons_and_sensor_only_changes_keep_their_own_meaning() {
    for (i, expected) in [1, 9, 8, 10, 2, 6, 4, 5].into_iter().enumerate() {
        assert_eq!(direction(i as u8, 0, 7), expected);
        assert_eq!(direction(i as u8 + 1, 1, 8), expected);
    }
    for (value, min, max) in [
        (8, 0, 7),
        (15, 0, 7),
        (0, 1, 8),
        (9, 1, 8),
        (3, 0, 8),
        (1, 8, 1),
    ] {
        assert_eq!(direction(value, min, max), 0);
    }
    let (_, mut sys) = setup();
    let dev = device(0x0ce6, HidBus::Usb, HidMode::Automatic);
    let mut report = [0; 64];
    report[..5].copy_from_slice(&[1, 127, 128, 128, 127]);
    report[8] = 8;
    for (i, button) in [
        0x4000, 0x1000, 0x2000, 0x8000, 0x100, 0x200, 0, 0, 0x20, 0x10, 0x40, 0x80, 0x400, 0, 0,
    ]
    .into_iter()
    .enumerate()
    {
        let bits = (1u32 << (i + 4)) | 8;
        report[8..11].copy_from_slice(&bits.to_le_bytes()[..3]);
        sys.update_hid_pad(0, dev, &report).unwrap();
        let pad = sys.input.pad(sys.pad_identity(0)).unwrap();
        assert_eq!(pad.buttons, button);
        assert_eq!((pad.lx, pad.ly, pad.rx, pad.ry), (-129, -129, 128, 128));
    }
    let state = sys.input.slots[0].state;
    report[7] = 99;
    report[50] = 0xcc;
    assert_eq!(sys.update_hid_pad(0, dev, &report), Ok(true));
    assert_eq!(sys.input.slots[0].state, state);
    let bad = HidPad {
        vendor: 0x1234,
        ..dev
    };
    assert!(sys.update_hid_pad(0, bad, &report).is_err());
    assert!(
        sys.update_hid_pad(0, HidPad { product: 1, ..dev }, &report)
            .is_err()
    );
    assert!(sys.update_hid_pad(4, dev, &report).is_err());
    for size in 0..64 {
        assert!(sys.update_hid_pad(0, dev, &report[..size]).is_err());
    }
    report[0] = 0x31;
    assert!(sys.update_hid_pad(0, dev, &report).is_err());
    assert_eq!(sys.input.slots[0].state, state);
    assert_eq!(sys.hid_identity(0), (0x054c, 0x0ce6, 0x1234));
}

#[test]
fn sony_capabilities_ex_and_battery_use_win64_registers_and_real_transport_data() {
    use crate::pe::IMPORTS;
    let mut code = vec![0x4c, 0x89, 0xd1, 0x4c, 0x89, 0xda, 0x48, 0xb8];
    code.extend(IMPORTS.to_le_bytes());
    code.extend([0xff, 0xe0]);
    let dev = device(0x0df2, HidBus::Bluetooth, HidMode::Automatic);
    let mut data = [0; 78];
    data[0] = 0x31;
    data[9] = 8;
    data[54] = 7;
    for (name, index, second) in [("xinput1_4.dll!#108", 1, 2), ("xinput1_3.dll!#7", 2, 0)] {
        let mut vm = crate::tests::vm(&code);
        vm.image.imports.insert(IMPORTS, name.into());
        let out = vm.image.stack - 512;
        assert_eq!(vm.update_hid_pad(2, dev, &data), Ok(true));
        vm.cpu.gpr[10] = index;
        vm.cpu.gpr[11] = second;
        vm.cpu.gpr[8] = if index == 1 { 1 } else { out };
        vm.cpu.gpr[9] = out;
        let start = vm.image.writable(out, 40).unwrap();
        vm.image.mem[start..start + 40].fill(0xaa);
        assert_eq!(vm.run(), Ok(0));
        assert!(vm.disconnect_hid_pad(2));
        assert!(!vm.disconnect_hid_pad(2));
        assert!(!vm.disconnect_hid_pad(u32::MAX));
        if index == 1 {
            assert_eq!(bytes(&vm.image, out, 6), [1, 1, 2, 0, 0xff, 0xf3]);
            assert_eq!(bytes(&vm.image, out + 16, 4), [0; 4]);
            assert_eq!(
                bytes(&vm.image, out + 20, 12),
                [0x5e, 4, 0x8e, 2, 0x34, 0x12, 0, 0, 0, 0, 0, 0]
            );
            assert_eq!(bytes(&vm.image, out + 32, 8), [0xaa; 8]);
        } else {
            assert_eq!(bytes(&vm.image, out, 3), [255, 2, 0xaa]);
        }
    }
    assert_eq!(
        Operation::parse("xinput1_4.dll!XInputGetCapabilitiesEx"),
        Some(CapsEx)
    );
    assert_eq!(
        Operation::parse("xinput1_4.dll!XInputGetBatteryInformation"),
        Some(Battery)
    );
    for name in [
        "xinput1_3.dll!#108",
        "xinput9_1_0.dll!#7",
        "xinput1_2.dll!XInputGetBatteryInformation",
    ] {
        assert_eq!(Operation::parse(name), None);
    }
}

#[test]
fn sony_rejects_short_outputs_and_unreported_battery_without_touching_memory() {
    let (mut img, mut sys) = setup();
    let end = img.base + img.main_len as u64;
    let out = img.stack - 512;
    img.put64(out, u64::MAX).unwrap();
    assert_eq!(sys.input.execute(&mut img, Battery, 0, 0, out), Ok(1167));
    sys.update_pad(0, Some(BlackPad::default()));
    assert_eq!(sys.input.execute(&mut img, Battery, 0, 0, out), Ok(50));
    assert_eq!(sys.input.execute(&mut img, CapsEx, 0, 0, out + 8), Ok(0));
    assert_eq!(bytes(&img, out + 28, 6), [0x5e, 4, 0x8e, 2, 1, 0]);
    let dev = device(0x09cc, HidBus::Bluetooth, HidMode::Automatic);
    let mut data = [0; 78];
    data[0] = 1;
    sys.update_hid_pad(0, dev, &data[..10]).unwrap();
    assert_eq!(sys.input.execute(&mut img, Battery, 0, 0, out), Ok(50));
    data[0] = 0x11;
    data[32] = 0x0f;
    sys.update_hid_pad(0, dev, &data).unwrap();
    assert_eq!(sys.input.execute(&mut img, Battery, 0, 0, out), Ok(50));
    for (op, index, b, c) in [
        (CapsEx, 4, 0, out),
        (CapsEx, 0, 2, out),
        (CapsEx, 0, 0, 0),
        (Battery, 0, 2, out),
        (Battery, 0, 0, 0),
    ] {
        assert_eq!(sys.input.execute(&mut img, op, index, b, c), Ok(160));
    }
    assert_eq!(sys.input.execute(&mut img, Battery, 0, 1, out), Ok(50));
    assert_eq!(img.read64(out), Ok(u64::MAX));
    data[32] = 10;
    sys.update_hid_pad(0, dev, &data).unwrap();
    assert!(sys.input.execute(&mut img, Battery, 0, 0, end - 1).is_err());
    assert!(sys.input.execute(&mut img, CapsEx, 0, 0, end - 31).is_err());
    assert_eq!(sys.input.execute(&mut img, CapsEx, 0, 0, end - 32), Ok(0));
    assert_eq!(sys.input.execute(&mut img, Battery, 0, 0, end - 2), Ok(0));
    assert_eq!(bytes(&img, end - 2, 2), [255, 3]);
}

#[test]
fn sony_native_hid_identity_caps_usages_and_hotplug_are_device_scoped() {
    let (mut img, mut sys) = setup();
    let (out, n, key, buf, ov) = (
        img.stack - 1024,
        img.stack - 1280,
        img.stack - 1600,
        img.stack - 1800,
        img.stack - 1904,
    );
    let dev = device(0x0ce6, HidBus::Usb, HidMode::Native);
    let mut data = [0; 64];
    data[..11].copy_from_slice(&[1, 120, 119, 11, 92, 73, 5, 42, 0x25, 0, 1]);
    sys.update_hid_pad(1, dev, &data).unwrap();
    sys.update_hid_pad(2, dev, &data).unwrap();
    let name = sys.hid_name(1);
    assert!(name.contains("VID_054C&PID_0CE6#"));
    assert_ne!(name, sys.hid_name(2));
    assert_eq!(sys.input.execute(&mut img, State, 1, out, 0), Ok(1167));
    img.put64(n, 2).unwrap();
    assert_eq!(
        call(&mut sys, &mut img, "GetRawInputDeviceList", &[out, n, 16]),
        2
    );
    let raw = img.read64(out).unwrap();
    img.put64(n, 512).unwrap();
    img.put64(out, 32).unwrap();
    assert_eq!(
        call(
            &mut sys,
            &mut img,
            "GetRawInputDeviceInfoW",
            &[raw, 0x2000000b, out, n]
        ),
        32
    );
    assert_eq!(
        bytes(&img, out + 8, 12),
        [0x4c, 5, 0, 0, 0xe6, 12, 0, 0, 0x34, 0x12, 0, 0]
    );
    assert_eq!(
        call(
            &mut sys,
            &mut img,
            "GetRawInputDeviceInfoW",
            &[raw, 0x20000007, key, n]
        ),
        name.len() as u64 + 1
    );
    assert_eq!(string(&img, key, true).unwrap(), name);
    let h = open(&mut sys, &mut img, 1, true);
    img.put64(out, 12).unwrap();
    assert_eq!(call(&mut sys, &mut img, "HidD_GetAttributes", &[h, out]), 1);
    assert_eq!(bytes(&img, out + 4, 6), [0x4c, 5, 0xe6, 12, 0x34, 0x12]);
    assert_eq!(
        call(&mut sys, &mut img, "HidD_GetProductString", &[h, out, 96]),
        1
    );
    assert_eq!(string(&img, out, true).unwrap(), "Wireless Controller");
    assert_eq!(
        call(
            &mut sys,
            &mut img,
            "HidD_GetSerialNumberString",
            &[h, out, 96]
        ),
        0
    );
    assert_eq!(
        call(&mut sys, &mut img, "HidD_GetPreparsedData", &[h, n]),
        1
    );
    let descriptor = img.read64(n).unwrap();
    let success = 0x110000;
    assert_eq!(
        call(&mut sys, &mut img, "HidP_GetCaps", &[descriptor, out]),
        success
    );
    assert_eq!(bytes(&img, out + 4, 2), [64, 0]);
    assert_eq!(bytes(&img, out + 48, 4), [7, 0, 22, 0]);
    img.put64(n, 7).unwrap();
    assert_eq!(
        call(
            &mut sys,
            &mut img,
            "HidP_GetValueCaps",
            &[0, out, n, descriptor]
        ),
        success
    );
    assert_eq!(bytes(&img, out + 6 * 72 + 56, 1), [0x39]);
    assert_eq!(bytes(&img, out + 6 * 72 + 16, 3), [1, 0, 4]);
    img.put64(ov + 24, 0).unwrap();
    assert_eq!(
        call(&mut sys, &mut img, "ReadFile", &[h, buf, 64, 0, ov]),
        1
    );
    assert_eq!(
        call(&mut sys, &mut img, "GetOverlappedResult", &[h, ov, n, 0]),
        1
    );
    assert_eq!(img.read64(n).unwrap() as u32, 64);
    assert_eq!(bytes(&img, buf, 64), data);
    for (usage, expected) in [
        (0x30, 120),
        (0x31, 119),
        (0x32, 11),
        (0x35, 92),
        (0x33, 73),
        (0x34, 5),
        (0x39, 5),
    ] {
        assert_eq!(
            call(
                &mut sys,
                &mut img,
                "HidP_GetUsageValue",
                &[0, 1, 0, usage, out, descriptor, buf, 64]
            ),
            success
        );
        assert_eq!(img.read64(out).unwrap() as u32, expected);
    }
    img.put64(n, 15).unwrap();
    assert_eq!(
        call(
            &mut sys,
            &mut img,
            "HidP_GetUsages",
            &[0, 9, 0, out, n, descriptor, buf, 64]
        ),
        success
    );
    assert_eq!(bytes(&img, out, 4), [2, 0, 13, 0]);
    img.put64(n, 22).unwrap();
    assert_eq!(
        call(
            &mut sys,
            &mut img,
            "HidP_GetData",
            &[0, out, n, descriptor, buf, 64]
        ),
        success
    );
    assert_eq!(img.read64(n).unwrap() as u32, 9);
    assert_eq!(img.read64(out + 64), Ok(21 | 5u64 << 32));
    assert_eq!(
        call(
            &mut sys,
            &mut img,
            "HidP_InitializeReportForID",
            &[0, 1, descriptor, buf, 64]
        ),
        success
    );
    assert_eq!(bytes(&img, buf + 8, 1), [15]);
    assert_eq!(
        call(&mut sys, &mut img, "HidD_FreePreparsedData", &[descriptor]),
        1
    );
    assert!(sys.update_pad(1, None));
    sys.update_hid_pad(1, dev, &data).unwrap();
    assert_ne!(name, sys.hid_name(1));
    assert_eq!(
        call(&mut sys, &mut img, "ReadFile", &[h, buf, 64, 0, ov]),
        0
    );
    assert_eq!(
        call(
            &mut sys,
            &mut img,
            "GetRawInputDeviceInfoW",
            &[raw, 0x20000007, key, n]
        ),
        u64::from(u32::MAX)
    );
    assert_eq!(call(&mut sys, &mut img, "CloseHandle", &[h]), 1);
}

#[test]
fn sony_automatic_handoff_requires_two_valid_reads_and_last_consumer_release() {
    static MOTOR: AtomicU64 = AtomicU64::new(0);
    fn motor(index: u32, left: u16, right: u16) -> u32 {
        assert_eq!(index, 1);
        MOTOR.store(u64::from(left) | u64::from(right) << 16, Ordering::Relaxed);
        0
    }
    let (mut img, mut sys) = setup();
    let n = img.stack - 128;
    let out = n - 256;
    let dev = device(0x05c4, HidBus::Usb, HidMode::Automatic);
    let mut report = [0; 64];
    report[0] = 1;
    report[5] = 8;
    report[30] = 0x11;
    for i in [0, 1] {
        sys.update_hid_pad(i, dev, &report).unwrap();
    }
    let first = open(&mut sys, &mut img, 1, false);
    let second = open(&mut sys, &mut img, 1, false);
    assert_eq!(sys.input.execute(&mut img, Battery, 1, 0, out), Ok(0));
    assert_eq!(bytes(&img, out, 2), [1, 1]);
    assert!(sys.set_pad_vibration(1, Some(motor)));
    img.put64(out, 0x20001).unwrap();
    assert_eq!(sys.input.execute(&mut img, Set, 1, out, 0), Ok(0));
    assert_eq!(MOTOR.load(Ordering::Relaxed), 0x20001);
    for file in [first, second] {
        img.put64(out, 12).unwrap();
        assert_eq!(
            call(&mut sys, &mut img, "HidD_GetAttributes", &[file, out]),
            1
        );
        assert_eq!(
            call(&mut sys, &mut img, "ReadFile", &[file, out, 63, n, 0]),
            0
        );
        assert_eq!(
            call(&mut sys, &mut img, "ReadFile", &[file, out, 64, n, 0]),
            1
        );
    }
    assert_eq!(sys.input.execute(&mut img, State, 1, out, 0), Ok(0));
    assert_eq!(MOTOR.load(Ordering::Relaxed), 0x20001);
    for file in [first, second] {
        assert_eq!(
            call(&mut sys, &mut img, "ReadFile", &[file, out, 64, n, 0]),
            1
        );
        assert_eq!(sys.xinput_identity(1), None);
        assert_eq!(MOTOR.load(Ordering::Relaxed), 0);
        for (op, b, c) in [
            (State, out, 0),
            (StateEx, out, 0),
            (Set, out, 0),
            (Caps, 1, out),
            (CapsEx, 1, out),
            (Battery, 0, out),
        ] {
            assert_eq!(sys.input.execute(&mut img, op, 1, b, c), Ok(1167));
        }
        assert_eq!(sys.input.execute(&mut img, State, 0, out, 0), Ok(0));
    }
    assert_eq!(call(&mut sys, &mut img, "CloseHandle", &[first]), 1);
    assert_eq!(sys.input.execute(&mut img, State, 1, out, 0), Ok(1167));
    report[5] = 0x28;
    sys.update_hid_pad(1, dev, &report).unwrap();
    assert_eq!(call(&mut sys, &mut img, "CloseHandle", &[second]), 1);
    assert_eq!(sys.input.execute(&mut img, State, 1, out, 0), Ok(0));
    assert_eq!(bytes(&img, out + 4, 2), [0, 0x10]);
    assert_eq!(MOTOR.load(Ordering::Relaxed), 0);
    assert_eq!(sys.hid_identity(1), (0x054c, 0x05c4, 0x1234));
    assert_eq!(sys.xinput_identity(1), Some((0x045e, 0x028e, 0x1234)));
}
