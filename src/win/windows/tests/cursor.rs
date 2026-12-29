use super::*;

mod raw;

const MOVE: u64 = 0x200;

fn call(sys: &mut System, img: &mut Image, op: &str, args: &[u64]) -> u64 {
    let mut cpu = Cpu::default();
    cpu.gpr[4] = img.stack;
    for (&i, &v) in [1, 2, 8, 9].iter().zip(args) {
        cpu.gpr[i] = v;
    }
    for (i, &v) in args.iter().skip(4).enumerate() {
        img.put64(img.stack + 40 + i as u64 * 8, v).unwrap();
    }
    sys.window(op, &cpu, img).unwrap()
}

fn peek(sys: &mut System, img: &mut Image, id: u64, remove: bool) -> Option<[u64; 4]> {
    let msg = img.stack - 768;
    let found = call(sys, img, "PeekMessageW", &[msg, 0, id, id, remove as u64]);
    if found == 0 {
        return None;
    }
    assert_eq!(read32(img, msg + 8), Ok(id as u32));
    let pos = pair(
        read32(img, msg + 36).unwrap() as i32,
        read32(img, msg + 40).unwrap() as i32,
    );
    assert_eq!(call(sys, img, "GetMessagePos", &[]), pos);
    Some([
        img.read64(msg).unwrap(),
        img.read64(msg + 16).unwrap(),
        img.read64(msg + 24).unwrap(),
        pos,
    ])
}

fn overlay(sys: &mut System, img: &mut Image, owner: u64, child: bool) -> u64 {
    let atom = sys.windows.items[&owner].atom;
    let (style, parent) = if child { (WS_CHILD, owner) } else { (0, 0) };
    let hwnd = call(
        sys,
        img,
        "CreateWindowExW",
        &[
            0,
            atom as u64,
            0,
            u64::from(style | WS_VISIBLE),
            14,
            21,
            50,
            40,
            parent,
            0,
            0,
            0,
        ],
    );
    assert_ne!(hwnd, 0);
    sys.windows.pending = None;
    hwnd
}

#[test]
fn owner_receives_the_clipped_warp_even_after_observing_an_intermediate_point() {
    let (mut sys, mut img, hwnd) = mouse_window();
    let owner = img.tid;
    let rect = img.stack - 512;
    display::write_rect(&mut img, rect, [11, 23, 68, 61]).unwrap();
    img.tid += 1;
    assert_eq!(call(&mut sys, &mut img, "SetCursorPos", &[36, 47]), 1);
    assert!(sys.sync.wake);
    assert_eq!(peek(&mut sys, &mut img, MOVE, true), None);
    img.tid = owner;
    assert_eq!(
        call(&mut sys, &mut img, "GetQueueStatus", &[0x10a]),
        0x20002
    );
    assert_eq!(
        peek(&mut sys, &mut img, MOVE, false),
        Some([hwnd, 0, pair(26, 27), pair(36, 47)])
    );
    assert_eq!(
        call(&mut sys, &mut img, "GetQueueStatus", &[0x10a]),
        0x20000
    );
    img.tid += 1;
    sys.sync.wake = false;
    assert_eq!(
        call(&mut sys, &mut img, "SetPhysicalCursorPos", &[96, 52]),
        1
    );
    assert_eq!(
        call(&mut sys, &mut img, "PostMessageW", &[hwnd, MOVE, 7, 123]),
        1
    );
    assert_eq!(call(&mut sys, &mut img, "ClipCursor", &[rect]), 1);
    assert!(sys.sync.wake);
    img.tid = owner;
    assert_eq!(
        call(&mut sys, &mut img, "GetQueueStatus", &[0x10a]),
        0x10a010a
    );
    assert_eq!(
        peek(&mut sys, &mut img, MOVE, true),
        Some([hwnd, 7, 123, pair(96, 52)])
    );
    assert_eq!(call(&mut sys, &mut img, "GetCursorPos", &[rect]), 1);
    assert_eq!(img.read64(rect), Ok(display::pack([67, 52])));
    assert_eq!(
        peek(&mut sys, &mut img, MOVE, true),
        Some([hwnd, 0, pair(57, 32), pair(67, 52)])
    );
    assert_eq!(call(&mut sys, &mut img, "ClipCursor", &[0]), 1);
    assert_eq!(sys.windows.point, [67, 52]);
    assert_eq!(peek(&mut sys, &mut img, MOVE, true), None);
}

#[test]
fn first_clip_and_release_do_not_invent_a_move_to_an_unknown_origin() {
    let (mut sys, mut img, hwnd) = mouse_window();
    let rect = img.stack - 512;
    display::write_rect(&mut img, rect, [0, 0, 101, 91]).unwrap();
    assert_eq!(
        call(&mut sys, &mut img, "MoveWindow", &[hwnd, 0, 0, 100, 90, 0]),
        1
    );
    assert_eq!(call(&mut sys, &mut img, "ClipCursor", &[rect]), 1);
    assert_eq!(call(&mut sys, &mut img, "ClipCursor", &[0]), 1);
    assert_eq!(peek(&mut sys, &mut img, MOVE, true), None);
    assert_eq!(call(&mut sys, &mut img, "SetCursorPos", &[0, 0]), 1);
    assert_eq!(peek(&mut sys, &mut img, MOVE, true), Some([hwnd, 0, 0, 0]));
    display::write_rect(&mut img, rect, [31, 13, 55, 48]).unwrap();
    assert_eq!(call(&mut sys, &mut img, "ClipCursor", &[rect]), 1);
    assert_eq!(call(&mut sys, &mut img, "ClipCursor", &[0]), 1);
    assert_eq!(
        peek(&mut sys, &mut img, MOVE, true),
        Some([hwnd, 0, pair(31, 13), pair(31, 13)])
    );
    assert_eq!(sys.windows.point, [31, 13]);
}

#[test]
fn stationary_cursor_retargets_on_z_order_child_shape_and_transparency_changes() {
    let (mut sys, mut img, base) = mouse_window();
    let child = overlay(&mut sys, &mut img, base, true);
    let top = overlay(&mut sys, &mut img, base, false);
    let pos = pair(34, 49);
    let front = Some([top, 0, pair(20, 28), pos]);
    let back = Some([child, 0, pair(10, 8), pos]);
    assert_eq!(call(&mut sys, &mut img, "SetCursorPos", &[34, 49]), 1);
    assert_eq!(peek(&mut sys, &mut img, MOVE, true), front);
    assert_eq!(track(&mut sys, &mut img, top, 2), 1);
    assert_eq!(
        call(
            &mut sys,
            &mut img,
            "SetWindowPos",
            &[top, 1, 0, 0, 0, 0, 0x13]
        ),
        1
    );
    assert_eq!(
        peek(&mut sys, &mut img, 0x2a3, true),
        Some([top, 0, 0, pos])
    );
    assert_eq!(peek(&mut sys, &mut img, MOVE, true), back);
    assert_eq!(
        call(
            &mut sys,
            &mut img,
            "SetWindowPos",
            &[top, 0, 0, 0, 0, 0, 0x13]
        ),
        1
    );
    assert_eq!(peek(&mut sys, &mut img, MOVE, true), front);
    let outer = call(&mut sys, &mut img, "CreateRectRgn", &[0, 0, 50, 40]);
    let hole = call(&mut sys, &mut img, "CreateRectRgn", &[20, 28, 21, 29]);
    assert_eq!(
        call(&mut sys, &mut img, "CombineRgn", &[outer, outer, hole, 4]),
        3
    );
    assert_eq!(
        call(&mut sys, &mut img, "SetWindowRgn", &[999, outer, 0]),
        0
    );
    assert_eq!(
        call(&mut sys, &mut img, "SetWindowRgn", &[top, outer, 0]),
        1
    );
    assert_eq!(call(&mut sys, &mut img, "DeleteObject", &[outer]), 0);
    assert_eq!(call(&mut sys, &mut img, "GetWindowRgn", &[top, hole]), 3);
    assert_eq!(call(&mut sys, &mut img, "PtInRegion", &[hole, 20, 28]), 0);
    assert_eq!(call(&mut sys, &mut img, "PtInRegion", &[hole, 21, 28]), 1);
    assert_eq!(call(&mut sys, &mut img, "DeleteObject", &[hole]), 1);
    assert_eq!(peek(&mut sys, &mut img, MOVE, true), back);
    assert_eq!(
        call(&mut sys, &mut img, "SetWindowRgn", &[top, outer, 0]),
        0
    );
    assert_eq!(peek(&mut sys, &mut img, MOVE, true), None);
    assert_eq!(call(&mut sys, &mut img, "SetWindowRgn", &[top, 0, 1]), 1);
    assert_eq!(peek(&mut sys, &mut img, MOVE, true), front);
    for (ex, event) in [(0x20, None), (0x80020, back), (0x80000, front)] {
        call(
            &mut sys,
            &mut img,
            "SetWindowLongW",
            &[top, (-20i64) as u64, ex],
        );
        assert_eq!(peek(&mut sys, &mut img, MOVE, true), event);
    }
    call(&mut sys, &mut img, "ShowWindow", &[top, 0]);
    assert_eq!(peek(&mut sys, &mut img, MOVE, true), back);
    call(&mut sys, &mut img, "ShowWindow", &[base, 6]);
    call(&mut sys, &mut img, "SetCursorPos", &[35, 49]);
    assert_eq!(peek(&mut sys, &mut img, MOVE, true), None);
}

#[test]
fn send_input_preserves_no_coalesce_capture_and_absolute_bounds() {
    let (mut sys, mut img, hwnd) = mouse_window();
    let p = img.stack - 512;
    call(&mut sys, &mut img, "SetCapture", &[hwnd]);
    let at = img.writable(p, 120).unwrap();
    img.mem[at..at + 120].fill(0);
    for (i, flags, x, y) in [(0, 0xe001, 65535, 0), (40, 0x8001, 0, 65535), (80, 3, 5, 1)] {
        img.put64(p + i + 8, display::pack([x, y])).unwrap();
        write32(&mut img, p + i + 20, flags).unwrap();
    }
    assert_eq!(call(&mut sys, &mut img, "SendInput", &[3, p, 40]), 2);
    assert_eq!(read32(&img, img.teb + 0x68), Ok(50));
    let [_, _, w, h] = desktop();
    for (x, y) in [(w - 1, 0), (0, h - 1)] {
        assert_eq!(
            peek(&mut sys, &mut img, MOVE, true),
            Some([hwnd, 0, pair(x - 10, y - 20), pair(x, y)])
        );
    }
    assert_eq!(sys.windows.point, [0, h - 1]);
    assert_eq!(call(&mut sys, &mut img, "ReleaseCapture", &[]), 1);
    assert_eq!(peek(&mut sys, &mut img, MOVE, true), None);
    img.put64(p, 0x30_0002_0001).unwrap();
    img.put64(p + 8, hwnd).unwrap();
    assert_eq!(
        call(&mut sys, &mut img, "RegisterRawInputDevices", &[p, 1, 16]),
        1
    );
    assert_eq!(call(&mut sys, &mut img, "SetCursorPos", &[14, 27]), 1);
    assert_eq!(sys.windows.point, [14, 27]);
    assert_eq!(peek(&mut sys, &mut img, MOVE, true), None);
}

#[test]
fn signed_partial_wheel_deltas_use_screen_points_and_ignore_zero() {
    let (mut sys, mut img, hwnd) = mouse_window();
    call(&mut sys, &mut img, "SetCursorPos", &[30, 44]);
    assert!(peek(&mut sys, &mut img, MOVE, true).is_some());
    call(&mut sys, &mut img, "keybd_event", &[0x10, 0x2a, 0, 0]);
    for (flags, id, delta) in [(0x800, 0x20a, -30i32), (0x1000, 0x20e, 120)] {
        call(
            &mut sys,
            &mut img,
            "mouse_event",
            &[flags, 0, 0, delta as u64, 77],
        );
        call(&mut sys, &mut img, "mouse_event", &[flags, 0, 0, 0, 88]);
        let pos = pair(30, 44);
        let wp = (u64::from(delta as u16) << 16) | 4;
        assert_eq!(
            peek(&mut sys, &mut img, id, true),
            Some([hwnd, wp, pos, pos])
        );
        assert_eq!(call(&mut sys, &mut img, "GetMessageExtraInfo", &[]), 77);
        assert_eq!(peek(&mut sys, &mut img, id, true), None);
    }
    assert_eq!(peek(&mut sys, &mut img, MOVE, true), None);
}
