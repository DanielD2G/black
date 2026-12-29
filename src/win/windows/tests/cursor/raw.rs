use super::*;

const INPUT: u64 = 0xff;
const RID_INPUT: u64 = 0x10000003;
const RID_HEADER: u64 = 0x10000005;
const ERROR: u64 = u32::MAX as u64;

fn register(sys: &mut System, img: &mut Image, hwnd: u64, flags: u32) -> u64 {
    let p = img.stack - 400;
    img.put64(p, (u64::from(flags) << 32) | 0x20001).unwrap();
    img.put64(p + 8, hwnd).unwrap();
    call(sys, img, "RegisterRawInputDevices", &[p, 1, 16])
}

fn read(sys: &mut System, img: &mut Image, h: u64, cmd: u64, out: u64, size: u64) -> u64 {
    call(sys, img, "GetRawInputData", &[h, cmd, out, size, 24])
}

fn buffered(sys: &mut System, img: &mut Image, out: u64, size: u64) -> u64 {
    call(sys, img, "GetRawInputBuffer", &[out, size, 24])
}

#[test]
fn raw_motion_keeps_each_unclipped_delta_and_only_the_last_legacy_move() {
    let (mut sys, mut img, hwnd) = mouse_window();
    let (out, size) = (img.stack - 640, img.stack - 520);
    call(&mut sys, &mut img, "SetForegroundWindow", &[hwnd]);
    assert_eq!(register(&mut sys, &mut img, 0, 0), 1);
    call(&mut sys, &mut img, "SetCursorPos", &[41, 37]);
    assert!(peek(&mut sys, &mut img, MOVE, true).is_some());
    display::write_rect(&mut img, out, [31, 29, 45, 43]).unwrap();
    call(&mut sys, &mut img, "ClipCursor", &[out]);
    assert_eq!(peek(&mut sys, &mut img, INPUT, true), None);
    call(&mut sys, &mut img, "mouse_event", &[1, 2, 1, 0, 7]);
    call(&mut sys, &mut img, "ShowCursor", &[0]);
    call(
        &mut sys,
        &mut img,
        "mouse_event",
        &[0x801, 89, (-35i64) as u64, 30, 0x9876543210],
    );
    assert_eq!(sys.windows.point, [44, 29]);
    assert_eq!(
        call(&mut sys, &mut img, "GetQueueStatus", &[0x50a]),
        0x4020402
    );
    let first = peek(&mut sys, &mut img, INPUT, false).unwrap();
    assert_eq!(first, [hwnd, 0, first[2], pair(43, 38)]);
    assert_eq!(peek(&mut sys, &mut img, INPUT, true), Some(first));
    assert_eq!(read(&mut sys, &mut img, first[2], RID_INPUT, 0, size), 0);
    assert_eq!(read32(&img, size), Ok(48));
    assert_eq!(read(&mut sys, &mut img, first[2], RID_INPUT, out, size), 48);
    assert_eq!(img.read64(out + 36), Ok(display::pack([2, 1])));
    let [dest, wp, second, pos] = peek(&mut sys, &mut img, INPUT, true).unwrap();
    assert_eq!((dest, wp, pos), (hwnd, 0, pair(44, 29)));
    assert_ne!(second, first[2]);
    assert_eq!(
        read(&mut sys, &mut img, first[2], RID_INPUT, 0, size),
        ERROR
    );
    assert_eq!(read32(&img, img.teb + 0x68), Ok(6));
    assert_eq!(read(&mut sys, &mut img, second, RID_INPUT, out, size), 48);
    assert_eq!(img.read64(out), Ok(48 << 32));
    assert_eq!(img.read64(out + 8), Ok(1));
    assert_eq!(img.read64(out + 16), Ok(0));
    assert_eq!(read32(&img, out + 24), Ok(0));
    assert_eq!(read32(&img, out + 28), Ok(30 << 16 | 0x400));
    assert_eq!(read32(&img, out + 32), Ok(0));
    assert_eq!(img.read64(out + 36), Ok(display::pack([89, -35])));
    assert_eq!(read32(&img, out + 44), Ok(0x76543210));
    assert_eq!(
        peek(&mut sys, &mut img, MOVE, true),
        Some([hwnd, 0, pair(34, 9), pair(44, 29)])
    );
    assert_eq!(peek(&mut sys, &mut img, MOVE, true), None);
    assert_eq!(peek(&mut sys, &mut img, INPUT, true), None);
}

#[test]
fn raw_handles_are_thread_local_and_validate_the_full_guest_range() {
    let (mut sys, mut img, hwnd) = mouse_window();
    let (out, size) = (img.stack - 640, img.stack - 520);
    call(&mut sys, &mut img, "SetForegroundWindow", &[hwnd]);
    assert_eq!(register(&mut sys, &mut img, hwnd, 0x30), 1);
    img.tid += 1;
    sys.sync.wake = false;
    call(&mut sys, &mut img, "mouse_event", &[1, 31, 29, 0, 0]);
    assert!(sys.sync.wake);
    assert_eq!(peek(&mut sys, &mut img, INPUT, true), None);
    img.tid -= 1;
    let h = peek(&mut sys, &mut img, INPUT, true).unwrap()[2];
    assert_eq!(peek(&mut sys, &mut img, MOVE, true), None);
    img.tid += 1;
    assert_eq!(read(&mut sys, &mut img, h, RID_INPUT, 0, size), ERROR);
    assert_eq!(read32(&img, img.teb + 0x68), Ok(6));
    img.tid -= 1;
    img.put64(out + 24, u64::MAX).unwrap();
    assert_eq!(read(&mut sys, &mut img, h, RID_HEADER, 0, size), 0);
    assert_eq!(read32(&img, size), Ok(24));
    assert_eq!(read(&mut sys, &mut img, h, RID_HEADER, out, size), 24);
    assert_eq!(img.read64(out), Ok(48 << 32));
    assert_eq!(img.read64(out + 24), Ok(u64::MAX));
    assert_eq!(read(&mut sys, &mut img, h, RID_INPUT, out, size), ERROR);
    assert_eq!(read32(&img, img.teb + 0x68), Ok(122));
    assert_eq!(read32(&img, size), Ok(24));
    for (cmd, header) in [(RID_INPUT, 16), (0, 24)] {
        assert_eq!(
            call(
                &mut sys,
                &mut img,
                "GetRawInputData",
                &[h, cmd, out, size, header]
            ),
            ERROR
        );
        assert_eq!(read32(&img, img.teb + 0x68), Ok(87));
    }
    let tail = img.base + img.main_len as u64 - 8;
    img.put64(tail, 123).unwrap();
    write32(&mut img, size, 48).unwrap();
    assert_eq!(read(&mut sys, &mut img, h, RID_INPUT, tail, size), ERROR);
    assert_eq!(read32(&img, img.teb + 0x68), Ok(998));
    assert_eq!(img.read64(tail), Ok(123));
    sys.windows.key_exit(img.tid);
    assert_eq!(read(&mut sys, &mut img, h, RID_HEADER, 0, size), ERROR);
}

#[test]
fn buffer_reads_only_raw_packets_survives_unregister_and_handles_exact_fit() {
    let (mut sys, mut img, hwnd) = mouse_window();
    let (out, size) = (img.stack - 640, img.stack - 520);
    call(&mut sys, &mut img, "SetForegroundWindow", &[hwnd]);
    assert_eq!(register(&mut sys, &mut img, hwnd, 0x30), 1);
    call(&mut sys, &mut img, "PostMessageW", &[hwnd, INPUT, 88, 99]);
    for x in 1..=4 {
        call(&mut sys, &mut img, "mouse_event", &[1, x, 0, 0, x]);
    }
    assert_eq!(register(&mut sys, &mut img, 0, 1), 1);
    assert_eq!(buffered(&mut sys, &mut img, 0, size), 0);
    assert_eq!(read32(&img, size), Ok(48));
    write32(&mut img, size, 47).unwrap();
    img.put64(out, u64::MAX).unwrap();
    assert_eq!(buffered(&mut sys, &mut img, out, size), ERROR);
    assert_eq!(read32(&img, size), Ok(48));
    assert_eq!(img.read64(out), Ok(u64::MAX));
    assert_eq!(buffered(&mut sys, &mut img, u64::MAX, size), ERROR);
    assert_eq!(read32(&img, img.teb + 0x68), Ok(998));
    assert_eq!(buffered(&mut sys, &mut img, out, size), ERROR);
    assert_eq!(read32(&img, img.teb + 0x68), Ok(122));
    assert_eq!(read32(&img, out + 36), Ok(1));
    write32(&mut img, size, 49).unwrap();
    assert_eq!(buffered(&mut sys, &mut img, out, size), 1);
    assert_eq!(read32(&img, out + 36), Ok(2));
    assert_eq!(read32(&img, size), Ok(49));
    write32(&mut img, size, 96).unwrap();
    assert_eq!(buffered(&mut sys, &mut img, out, size), 2);
    assert_eq!(read32(&img, out + 36), Ok(3));
    assert_eq!(read32(&img, out + 48 + 36), Ok(4));
    assert_eq!(buffered(&mut sys, &mut img, out, size), 0);
    assert_eq!(read32(&img, size), Ok(0));
    assert_eq!(
        call(&mut sys, &mut img, "GetQueueStatus", &[0x508]),
        0x1080108
    );
    assert_eq!(
        peek(&mut sys, &mut img, INPUT, true),
        Some([hwnd, 88, 99, 0])
    );
    assert_eq!(read(&mut sys, &mut img, 99, RID_INPUT, 0, size), ERROR);
    assert_eq!(peek(&mut sys, &mut img, INPUT, true), None);
}

#[test]
fn raw_registration_selects_focus_or_sink_and_rejects_partial_updates() {
    let (mut sys, mut img, hwnd) = mouse_window();
    let (out, size) = (img.stack - 640, img.stack - 520);
    let other = overlay(&mut sys, &mut img, hwnd, false);
    call(&mut sys, &mut img, "SetForegroundWindow", &[hwnd]);
    assert_eq!(register(&mut sys, &mut img, 0, 0), 1);
    call(&mut sys, &mut img, "SetFocus", &[other]);
    call(&mut sys, &mut img, "mouse_event", &[1, 1, 2, 0, 0]);
    assert_eq!(peek(&mut sys, &mut img, INPUT, true).unwrap()[0], other);
    assert_eq!(register(&mut sys, &mut img, hwnd, 0x100), 1);
    img.put64(out, 0x1_0002_0001).unwrap();
    img.put64(out + 8, 0).unwrap();
    img.put64(out + 16, 0x100_0006_0001).unwrap();
    img.put64(out + 24, 0).unwrap();
    assert_eq!(
        call(&mut sys, &mut img, "RegisterRawInputDevices", &[out, 2, 16]),
        0
    );
    assert_eq!(read32(&img, img.teb + 0x68), Ok(87));
    write32(&mut img, size, 1).unwrap();
    assert_eq!(
        call(
            &mut sys,
            &mut img,
            "GetRegisteredRawInputDevices",
            &[out, size, 16]
        ),
        1
    );
    assert_eq!(img.read64(out), Ok(0x100_0002_0001));
    assert_eq!(img.read64(out + 8), Ok(hwnd));
    call(&mut sys, &mut img, "SetForegroundWindow", &[0]);
    call(
        &mut sys,
        &mut img,
        "mouse_event",
        &[0x1000, 0, 0, (-60i64) as u64, 42],
    );
    let [dest, wp, h, _] = peek(&mut sys, &mut img, INPUT, true).unwrap();
    assert_eq!((dest, wp), (hwnd, 1));
    write32(&mut img, size, 48).unwrap();
    assert_eq!(read(&mut sys, &mut img, h, RID_INPUT, out, size), 48);
    assert_eq!(img.read64(out + 16), Ok(1));
    assert_eq!(read32(&img, out + 28), Ok(0xffc40800));
    sys.windows.remove(hwnd);
    assert_eq!(read(&mut sys, &mut img, h, RID_INPUT, 0, size), ERROR);
    assert!(sys.windows.raw_devices.is_empty());
}

#[test]
fn a_partial_raw_read_preserves_interleaved_posts_and_the_remaining_packets() {
    let (mut sys, mut img, hwnd) = mouse_window();
    let (out, size) = (img.stack - 640, img.stack - 520);
    call(&mut sys, &mut img, "SetForegroundWindow", &[hwnd]);
    assert_eq!(register(&mut sys, &mut img, hwnd, 0x30), 1);
    for i in 1..=6 {
        call(&mut sys, &mut img, "mouse_event", &[1, i, 0, 0, i]);
        call(
            &mut sys,
            &mut img,
            "PostMessageW",
            &[hwnd, INPUT, 90 + i, 77],
        );
    }
    write32(&mut img, size, 96).unwrap();
    for i in [1, 3, 5] {
        assert_eq!(buffered(&mut sys, &mut img, out, size), 2);
        assert_eq!(read32(&img, out + 44), Ok(i));
        assert_eq!(read32(&img, out + 92), Ok(i + 1));
    }
    for i in 1..=6 {
        assert_eq!(
            peek(&mut sys, &mut img, INPUT, true),
            Some([hwnd, 90 + i, 77, i * (i + 1) / 2])
        );
    }
    assert_eq!(peek(&mut sys, &mut img, INPUT, true), None);
}
