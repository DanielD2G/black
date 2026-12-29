use super::*;
use crate::vm::fast::Threads;

fn call(sys: &mut System, img: &mut Image, op: &str, args: &[u64]) -> Result<u64> {
    let mut cpu = Cpu::default();
    cpu.gpr[4] = img.stack;
    for (&i, &v) in [1, 2, 8, 9].iter().zip(args) {
        cpu.gpr[i] = v;
    }
    for i in 4..12 {
        let v = args.get(i).copied().unwrap_or(0);
        img.put64(img.stack + 40 + (i as u64 - 4) * 8, v)?;
    }
    let result = sys.window(op, &cpu, img);
    sys.windows.pending = None;
    result
}

/// A thread that looks for messages and does not visit the dispatcher.
struct Poller {
    threads: Threads,
    cpu: Cpu,
    out: u64,
}

impl Poller {
    fn new(sys: &mut System, img: &mut Image) -> Self {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack;
        let mut poller = Self {
            threads: Threads::default(),
            cpu,
            out: img.stack - 256,
        };
        // Its first question is for the dispatcher.
        poller.leave(sys, img);
        assert!(!poller.empty(0));
        poller
    }

    fn leave(&mut self, sys: &mut System, img: &mut Image) {
        self.threads.prepare(&mut self.cpu, sys, img);
    }

    fn empty(&mut self, window: u64) -> bool {
        self.cpu.gpr[1] = self.out;
        self.cpu.gpr[2] = window;
        let before = self.cpu.clone();
        let peek = crate::vm::fast::resolve("user32.dll!PeekMessageW").unwrap();
        let quiet = peek(&mut self.cpu) == 0;
        assert!(!quiet || self.cpu.gpr[0] == 0);
        self.cpu.gpr[0] = before.gpr[0];
        assert_eq!(self.cpu, before);
        quiet
    }
}

#[test]
fn a_poll_goes_to_the_dispatcher_once_there_may_be_a_message() {
    let (mut sys, mut img, hwnd) = mouse_window();
    let mut poller = Poller::new(&mut sys, &mut img);
    let mut look = |sys: &mut System, img: &mut Image, op: &str, args: &[u64], again: bool| {
        call(sys, img, "ValidateRect", &[hwnd]).unwrap();
        while call(sys, img, "PeekMessageW", &[img.stack - 256, 0, 0, 0, 1]) == Ok(1) {}
        let windows = [0, u64::MAX, hwnd];
        for window in windows {
            poller.leave(sys, img);
            assert!(poller.empty(window), "before {op}");
        }
        assert!(!poller.empty(hwnd + 1));
        poller.leave(sys, img);
        // Another thread does it.
        img.tid += 1;
        call(sys, img, op, args).unwrap();
        img.tid -= 1;
        // The first answer starts a time that may be over at the second.
        let own = windows.map(|window| poller.empty(window));
        assert_eq!(own[0], again, "after {op}");
        assert!(again || own == [false; 3], "after {op}");
    };
    let posted = [hwnd, 0x401, 0, 0];
    look(&mut sys, &mut img, "GetForegroundWindow", &[], true);
    look(&mut sys, &mut img, "PostMessageW", &posted, false);
    look(&mut sys, &mut img, "PostThreadMessageW", &[1, 0x401], false);
    look(&mut sys, &mut img, "InvalidateRect", &[hwnd], false);
    look(&mut sys, &mut img, "ShowWindow", &[hwnd, 5], false);
    look(&mut sys, &mut img, "SetCursorPos", &[30, 30], false);
    look(&mut sys, &mut img, "SetWindowTextW", &[hwnd, 0], true);
}

#[test]
fn a_timer_ends_the_quiet_when_it_is_due() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let mut poller = Poller::new(&mut sys, &mut img);
    let interval = Duration::from_millis(30);
    poller.leave(&mut sys, &mut img);
    assert!(poller.empty(0));
    call(&mut sys, &mut img, "SetTimer", &[0, 0, 1_000_000, 0]).unwrap();
    assert!(!poller.empty(0));
    poller.leave(&mut sys, &mut img);
    assert!(poller.empty(0));
    // The next one that is due counts.
    let before = Instant::now();
    let timer = call(&mut sys, &mut img, "SetTimer", &[0, 0, 30, 0]).unwrap();
    let after = Instant::now();
    loop {
        poller.leave(&mut sys, &mut img);
        let now = Instant::now();
        if !poller.empty(0) {
            break;
        }
        assert!(now < after + interval);
    }
    assert!(before.elapsed() >= interval);
    let peek = [img.stack - 256, 0, 0, 0, 1];
    assert_eq!(call(&mut sys, &mut img, "PeekMessageW", &peek), Ok(1));
    call(&mut sys, &mut img, "KillTimer", &[0, timer]).unwrap();
    poller.leave(&mut sys, &mut img);
    assert!(poller.empty(0));
    // The dispatcher is asked now and then, even if nothing happens.
    std::thread::sleep(Duration::from_millis(2));
    assert!(!poller.empty(0));
    poller.leave(&mut sys, &mut img);
    assert!(poller.empty(0));
}

/// PM_QS_*: the kinds of message that PeekMessage is limited to.
const PAINT: u64 = 0x20 << 16;
const POSTED: u64 = 0x98 << 16;
const INPUT: u64 = 0x407 << 16;
const SENT: u64 = 0x40 << 16;

#[test]
fn peek_only_finds_the_kinds_it_was_asked_for() {
    let (mut sys, mut img, hwnd) = mouse_window();
    let out = img.stack - 256;
    while call(&mut sys, &mut img, "PeekMessageW", &[out, 0, 0, 0, 1]) == Ok(1) {
        call(&mut sys, &mut img, "ValidateRect", &[hwnd]).unwrap();
    }
    let all = [PAINT, POSTED, INPUT, SENT];
    let mut look = |op: &str, args: &[u64], kind: u64, id: u64| {
        call(&mut sys, &mut img, op, args).unwrap();
        for other in all.into_iter().filter(|other| *other != kind) {
            let peek = [out, 0, 0, 0, 1 | other];
            let found = call(&mut sys, &mut img, "PeekMessageW", &peek);
            assert_eq!(found, Ok(0), "{op} {other:x}");
        }
        for options in [0, kind, kind | SENT, kind | 1] {
            let peek = [out, 0, 0, 0, options];
            let found = call(&mut sys, &mut img, "PeekMessageW", &peek);
            assert_eq!(found, Ok(1), "{op} {options:x}");
            assert_eq!(img.read64(out + 8).unwrap() as u32 as u64, id, "{op}");
        }
        call(&mut sys, &mut img, "ValidateRect", &[hwnd]).unwrap();
        let rest = call(&mut sys, &mut img, "PeekMessageW", &[out, 0, 0, 0, 1]);
        assert_eq!(rest, Ok(0), "{op}");
    };
    look("PostMessageW", &[hwnd, 0x401, 0, 0], POSTED, 0x401);
    look("PostQuitMessage", &[0], POSTED, 0x12);
    look("InvalidateRect", &[hwnd], PAINT, 0xf);
    look("SetCursorPos", &[30, 30], INPUT, 0x200);
}

#[test]
fn a_thread_that_only_serves_sent_messages_stays_out_of_the_dispatcher() {
    let (mut sys, mut img, hwnd) = mouse_window();
    let mut poller = Poller::new(&mut sys, &mut img);
    call(&mut sys, &mut img, "PostMessageW", &[hwnd, 0x401, 0, 0]).unwrap();
    poller.leave(&mut sys, &mut img);
    // Its own message is still there.
    assert!(!poller.empty(0));
    for (options, alone) in [
        (SENT, true),
        (SENT | 2, true),
        (SENT | 1, true),
        (SENT | POSTED, false),
        (PAINT, false),
    ] {
        img.put64(img.stack + 40, options).unwrap();
        assert_eq!(poller.empty(0), alone, "{options:x}");
        assert_eq!(poller.empty(hwnd), alone, "{options:x}");
        assert!(!poller.empty(hwnd + 1), "{options:x}");
    }
}

// Nothing that a program can do with its windows may give a thread a message
// while that thread still says by itself that there is none.
#[test]
fn whatever_gives_a_message_ends_the_quiet() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let atom = register_class(&mut sys.windows, &mut img);
    let mut poller = Poller::new(&mut sys, &mut img);
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 8) % n
    };
    let (place, text) = (img.stack - 1024, img.stack - 1200);
    paths::write(&mut img, text, "Text", true, 4).unwrap();
    let special = [0, HWND_MESSAGE, DESKTOP_HWND];
    let mut handles = special.to_vec();
    let mut done = BTreeMap::<&str, [u32; 2]>::new();
    let mut quiet = 0;
    for _ in 0..60_000 {
        // Windows more often than the rest. Those that went stay for a while.
        if random(32) == 0 {
            handles.retain(|w| special.contains(w) || sys.windows.items.contains_key(w));
        }
        let mut pick = || {
            let first = if random(4) == 0 || handles.len() < 4 {
                0
            } else {
                3
            };
            handles[first + random((handles.len() - first) as u64) as usize]
        };
        let (a, b) = (pick(), pick());
        let n = random(256);
        let size = 10 + random(50);
        let (op, args): (&str, Vec<u64>) = match random(34) {
            0 | 1 if sys.windows.items.len() < 6 => {
                let style = [0, u64::from(WS_VISIBLE), 0x5000_0000, 0x4000_0000][n as usize % 4];
                (
                    "CreateWindowExW",
                    vec![0x80000, atom, 0, style, 5, 5, size, size, b, 7],
                )
            }
            2 => ("ShowWindow", vec![a, n % 12]),
            3 => (
                "SetWindowPos",
                vec![
                    a,
                    0,
                    5,
                    5,
                    size,
                    size,
                    [0x40, 0x80, 3, 8, 0][n as usize % 5],
                ],
            ),
            4 => ("MoveWindow", vec![a, 5, 5, size, size, n % 2]),
            5 => ("SetWindowPlacement", vec![a, place]),
            6 => ("InvalidateRect", vec![a]),
            7 => (
                "SetWindowLongPtrW",
                vec![a, -16i32 as u32 as u64, u64::from(WS_VISIBLE) * (n % 2)],
            ),
            8 => ("SetWindowLongPtrW", vec![a, -8i32 as u32 as u64, b]),
            9 => ("SetParent", vec![a, b]),
            10 => ("SetLayeredWindowAttributes", vec![a, 0, 9, 2]),
            11 => ("SetWindowRgn", vec![a, 0, 1]),
            12 => ("SetDlgItemTextW", vec![a, 7, text]),
            13 => ("SetTimer", vec![a, n % 3, 10, 0]),
            14 => ("KillTimer", vec![a, n % 3]),
            15 => ("PostMessageW", vec![a, 0x400 + n]),
            16 => ("PostThreadMessageW", vec![1 + n % 2, 0x400 + n]),
            17 if n < 40 => ("PostQuitMessage", vec![]),
            18 => ("SetCursorPos", vec![n % 80, size]),
            19 => ("mouse_event", vec![1 << (n % 5), n % 9, 1]),
            20 => ("keybd_event", vec![0x41 + n % 20, 0, 2 * (n % 2)]),
            21 => ("TrackMouseEvent", vec![place + 64]),
            22 => ("SetFocus", vec![a]),
            23 => ("SetForegroundWindow", vec![a]),
            24 => ("SetCapture", vec![a]),
            25 => ("ReleaseCapture", vec![]),
            26 => ("EnableWindow", vec![a, n % 2]),
            27 => ("RegisterRawInputDevices", vec![place + 128, 1, 16]),
            28 => ("RegisterDeviceNotificationW", vec![a, place + 192, 0]),
            29 => ("DestroyWindow", vec![a]),
            30 => {
                // A window that is destroyed goes once it has been told.
                sys.windows.remove(a);
                ("IsWindow", vec![a])
            }
            31 => {
                sys.update_pad((n % 4) as u32, (n < 128).then(Default::default));
                ("GetFocus", vec![])
            }
            32 => ("UpdateWindow", vec![a]),
            _ => ("BeginPaint", vec![a, place + 256]),
        };
        for (at, value) in [
            (0, 44 | (n % 2) << 32),
            (8, n % 2),
            (28, 0),
            (36, size | size << 32),
            (64, 24 | 2 << 32),
            (72, a),
            (128, 1 | [2, 6][n as usize % 2] << 16),
            (136, b),
            (192, 32 | 5 << 32),
        ] {
            img.put64(place + at, value).unwrap();
        }
        img.tid = 1 + (n % 3 == 0) as u32;
        let result = call(&mut sys, &mut img, op, &args);
        done.entry(op).or_default()[usize::from(matches!(result, Ok(n) if n != 0))] += 1;
        if op == "CreateWindowExW"
            && let Ok(hwnd @ 1..) = result
        {
            handles.push(hwnd);
        }
        if handles.len() > 12 {
            handles.remove(3);
        }
        img.tid = 1;
        let window = if random(4) == 0 {
            a
        } else {
            [0, u64::MAX][n as usize % 2]
        };
        let peek = |sys: &mut System, img: &mut Image, window: u64, remove: u64| {
            call(
                sys,
                img,
                "PeekMessageW",
                &[img.stack - 256, window, 0, 0, remove],
            )
        };
        // The dispatcher answers first, as a timer may be due in between.
        let error = img.teb + 0x68;
        write32(&mut img, error, 77).unwrap();
        let found = peek(&mut sys, &mut img, window, 0);
        if poller.empty(window) {
            quiet += 1;
            assert_eq!(found, Ok(0), "{op} {args:x?}");
            assert_eq!(read32(&img, error), Ok(77), "{op} {args:x?} {window:x}");
        }
        if random(3) == 0 {
            if random(2) == 0 {
                for _ in 0..200 {
                    if peek(&mut sys, &mut img, 0, 1) != Ok(1) {
                        break;
                    }
                    let hwnd = img.read64(img.stack - 256).unwrap();
                    let _ = call(&mut sys, &mut img, "ValidateRect", &[hwnd]);
                }
            }
            poller.leave(&mut sys, &mut img);
        }
    }
    let idle: Vec<_> = done.iter().filter(|(_, n)| n[1] == 0).collect();
    eprintln!("{quiet} {done:?}");
    assert!(quiet > 5000, "{quiet} {idle:?}");
}
