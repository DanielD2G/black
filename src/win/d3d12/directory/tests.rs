use super::*;

#[test]
fn repeated_resolves_follow_the_image_at_a_reused_handle() {
    let d = Directory::default();
    d.learn_samples(33, 27);
    assert!(d.resolves(33, 28));
    assert!(d.resolves(33, 28));
    assert!(!d.resolves(33 | 1 << 56, 28));
    assert!(!d.resolves(32, 284));
    assert!(!d.resolves(33, 27));
    d.learn_samples(33, 41);
    assert!(!d.resolves(33, 28));
    assert!(d.resolves(33, 41));
    d.forget(33);
    assert!(!d.resolves(33, 41));
}

#[test]
fn threads_only_give_back_the_references_they_took() {
    let held = Held::default();
    held.known(1);
    assert_eq!(held.give(), None);
    assert_eq!([held.take(), held.take()], [Some(2), Some(3)]);
    held.known(4);
    assert_eq!(held.give(), Some(5));
    assert_eq!((held.drain(), held.drain()), (1, 0));
    assert_eq!((held.give(), held.take()), (None, Some(6)));
    assert_eq!(Held::default().take(), None);
}

#[test]
fn a_fence_answers_alone_only_while_nothing_new_was_signalled() {
    let p = Progress::default();
    assert_eq!(p.read(), None);
    p.reach(7);
    p.publish(false, true);
    assert_eq!(p.read(), Some(7));
    p.disturb();
    assert_eq!(p.read(), None);
    // A pending value may repeat for a moment, then the driver decides.
    p.publish(true, false);
    std::thread::sleep(std::time::Duration::from_micros(50));
    assert_eq!(p.read(), None);
    // While lists still wait, it repeats for longer.
    p.publish(true, false);
    let checked = p.checked.load(Ordering::Relaxed);
    p.publish(true, true);
    assert!(p.checked.load(Ordering::Relaxed) >= checked + QUEUED - RECHECK);
    p.reach(8);
    p.publish(false, false);
    assert_eq!(p.read(), Some(8));
}

/// One thread signals, one waits for each value, one looks.
#[test]
fn no_one_sleeps_through_a_signal_that_a_thread_made_alone() {
    const LAST: u64 = 100_000;
    let p = Progress::at(0);
    p.publish(false, false);
    p.open();
    // The value that somebody waits for, behind the lock of the device.
    let awaited = Mutex::new(None);
    let alone = AtomicU64::new(0);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for value in 1..=LAST {
                if p.signal(value).is_some() {
                    assert_eq!(p.read(), Some(value));
                    alone.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                let mut awaited = awaited.lock().unwrap();
                p.reach(value);
                p.publish(false, false);
                if awaited.is_some_and(|v| v <= value) {
                    *awaited = None;
                }
                if awaited.is_none() {
                    p.open();
                }
            }
        });
        scope.spawn(|| {
            let mut seen = 0;
            while seen != LAST {
                if let Some(value) = p.read() {
                    assert!(value >= seen);
                    seen = value;
                }
            }
        });
        scope.spawn(|| {
            let mut value = 1;
            while value <= LAST {
                {
                    let mut awaited = awaited.lock().unwrap();
                    if p.completed() < value {
                        *awaited = Some(value);
                    }
                }
                let start = Instant::now();
                while awaited.lock().unwrap().is_some() {
                    assert!(start.elapsed().as_secs() < 10, "nobody woke {value}");
                }
                assert!(p.current() >= value);
                value = p.current() + 3;
            }
        });
    });
    assert_ne!(alone.into_inner(), 0);
}

/// The program of a test, whose calls can end on its thread or go to the dispatcher.
#[cfg(black_mac_vulkan)]
struct Program {
    sys: System,
    img: Image,
    threads: crate::vm::fast::Threads,
    device: u64,
}

#[cfg(black_mac_vulkan)]
impl Program {
    fn new() -> Self {
        let img = crate::tests::vm(&[0xc3]).image;
        let sys = System::new(&img);
        let mut p = Self {
            sys,
            img,
            threads: Default::default(),
            device: 0,
        };
        let id = p.iid(Device);
        assert_eq!(p.call("D3D12CreateDevice", &[0, 0xb000, id, p.at(0)]), 0);
        p.device = p.img.read64(p.at(0)).unwrap();
        p
    }

    /// Room for what a call reads and writes.
    fn at(&self, offset: u64) -> u64 {
        self.img.stack - 4096 + offset
    }

    fn iid(&mut self, kind: Kind) -> u64 {
        let at = self.at(1024);
        self.words(
            1024,
            &std::array::from_fn::<u32, 4, _>(|i| (kind.iid() >> (32 * i)) as u32),
        );
        at
    }

    fn words(&mut self, offset: u64, words: &[u32]) -> u64 {
        let at = self.at(offset);
        swap::write(&mut self.img, at, words).unwrap();
        at
    }

    fn cpu(&mut self, args: &[u64]) -> Cpu {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = self.img.stack - 8192;
        for (i, &arg) in args.iter().enumerate() {
            match [1, 2, 8, 9].get(i) {
                Some(&r) => cpu.gpr[r] = arg,
                None => (self.img)
                    .put64(cpu.gpr[4] + 8 + 8 * i as u64, arg)
                    .unwrap(),
            }
        }
        cpu
    }

    /// As the dispatcher answers.
    fn call(&mut self, method: &str, args: &[u64]) -> u64 {
        let cpu = self.cpu(args);
        self.sys.d3d12(method, &cpu, &mut self.img).unwrap()
    }

    /// As the thread answers by itself, if it can.
    fn alone(&mut self, method: &str, args: &[u64]) -> Option<u64> {
        let mut cpu = self.cpu(args);
        let handler = crate::vm::fast::resolve(&format!("d3d12.dll!{method}"))?;
        self.threads.prepare(&mut cpu, &mut self.sys, &mut self.img);
        let done = handler(&mut cpu) == 0;
        done.then_some(cpu.gpr[0])
    }

    /// Calls a method that makes an object, whose last argument says where it goes.
    fn make(&mut self, method: &str, kind: Kind, args: &[u64]) -> u64 {
        let id = self.iid(kind);
        let args = [&[self.device], args, &[id, self.at(0)]].concat();
        assert_eq!(self.call(method, &args), 0, "{method}");
        self.img.read64(self.at(0)).unwrap()
    }

    fn buffer(&mut self, kind: u32, size: u32) -> u64 {
        let desc = self.words(512, &[1, 0, 0, 0, size, 0, 1, 0x10001, 0, 1, 0, 1, 0]);
        let heap = self.words(768, &[kind, 0, 0, 0, 0]);
        let state = [0, 0, 0xac3, 0x400][kind as usize];
        self.make(
            "CreateCommittedResource",
            Resource,
            &[heap, 0, desc, state, 0],
        )
    }

    fn device_refs(&self) -> u32 {
        self.sys.gpu12.objects[Device as usize].refs
    }
}

#[cfg(black_mac_vulkan)]
#[test]
fn the_first_question_about_an_object_needs_no_dispatcher() {
    let mut p = Program::new();
    let texture = [3, 0, 0, 0, 64, 0, 32, 0x10002, 28, 1, 0, 0, 1];
    let buffer = [1, 0, 0, 0, 4096, 0, 1, 0x10001, 0, 1, 0, 1, 0];
    let queue = p.words(512, &[0, 0, 0, 0]);
    let queue = p.make("CreateCommandQueue", Queue, &[queue]);
    let heap = p.words(512, &[1 << 20, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0x44, 0]);
    let blocks = p.make("CreateHeap", MemoryHeap, &[heap]);
    let heap = p.words(512, &[0, 4, 1, 0]);
    let views = p.make("CreateDescriptorHeap", Heap, &[heap]);
    let desc = p.words(512, &texture);
    let heap = p.words(768, &[1, 0, 0, 0, 0]);
    let image = p.make("CreateCommittedResource", Resource, &[heap, 0, desc, 4, 0]);
    let desc = p.words(512, &[4, 0, 0, 0, 64, 0, 32, 0x10002, 28, 1, 0, 0, 0]);
    let heap = p.words(512 + 64, &[1 << 20, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0x44, 0]);
    let room = p.make("CreateHeap", MemoryHeap, &[heap]);
    let volume = p.make(
        "CreatePlacedResource",
        Resource,
        &[room, 65536, desc, 0x400, 0],
    );
    let desc = p.words(512, &buffer);
    let reserved = p.make("CreateReservedResource", Resource, &[desc, 0, 0]);
    let [upload, readback] = [2, 3].map(|kind| p.buffer(kind, 4096));
    let resources = [image, volume, reserved, upload, readback];
    let mut asked = 0;
    let mut same = |p: &mut Program, method: &str, args: &[u64], room: usize| {
        let (mine, other) = (p.at(2048), p.at(2560));
        for at in [mine, other] {
            let at = p.img.offset(at, 256).unwrap();
            p.img.mem[at..at + 256].fill(0xcd);
        }
        // Arguments below 256 are places in the room of this call.
        let place = |at: u64| -> Vec<_> {
            let place = |&a: &u64| if a & !255 == 256 { at + a - 256 } else { a };
            args.iter().map(place).collect()
        };
        let (alone, told) = (place(mine), place(other));
        let answer = p
            .alone(method, &alone)
            .unwrap_or_else(|| panic!("{method} {args:x?}"));
        let expected = p.call(method, &told);
        let relative = |v: u64, at: u64| if v == at { 0 } else { v };
        assert_eq!(
            relative(answer, mine),
            relative(expected, other),
            "{method} {args:x?}"
        );
        let [mine, other] = [mine, other].map(|at| p.img.bytes(at, room).unwrap().to_vec());
        assert_eq!(mine, other, "{method} {args:x?}");
        asked += 1;
    };
    // An address in the room of the call.
    const OUT: u64 = 256;
    same(&mut p, "QueueDesc", &[queue, OUT], 64);
    for object in [blocks, room, views].into_iter().chain(resources) {
        same(&mut p, "GetDesc", &[object, OUT], 64);
    }
    for object in resources {
        same(&mut p, "GetHeapProperties", &[object, OUT, OUT + 32], 64);
        same(&mut p, "GetHeapProperties", &[object, 0, OUT + 32], 64);
        same(&mut p, "GetHeapProperties", &[object, OUT, 0], 64);
        same(&mut p, "GetHeapProperties", &[object, 0, 0], 64);
    }
    let kinds = [Device, Queue, MemoryHeap, Resource, Fence];
    for (object, kind) in [(queue, Queue), (blocks, MemoryHeap), (p.device, Device)]
        .into_iter()
        .chain(resources.map(|r| (r, Resource)))
    {
        for other in kinds {
            let id = p.iid(other);
            same(&mut p, "QueryInterface", &[object, id, OUT], 16);
            if kind != Device {
                same(&mut p, "GetDevice", &[object, id, OUT], 16);
            }
        }
        same(&mut p, "QueryInterface", &[object, 0, OUT], 16);
        same(&mut p, "QueryInterface", &[object, OUT, 0], 16);
    }
    assert_eq!(asked, 1 + 8 + 20 + 7 * 12 + 7);
}

#[cfg(black_mac_vulkan)]
#[test]
fn references_that_threads_took_reach_the_dispatcher() {
    let mut p = Program::new();
    let r = p.buffer(2, 4096);
    let before = p.device_refs().into();
    // A child counts as a reference to its device, whoever asks.
    assert_eq!(p.alone("AddRef", &[p.device]), Some(before + 1));
    let other = p.buffer(2, 4096);
    assert_eq!(p.alone("AddRef", &[p.device]), Some(before + 3));
    assert_eq!(p.call("Release", &[other]), 0);
    assert_eq!(p.alone("Release", &[p.device]), Some(before + 1));
    assert_eq!(p.call("Release", &[p.device]), before);
    assert_eq!(p.alone("Release", &[p.device]), None);

    let (id, out) = (p.iid(Resource), p.at(0));
    assert_eq!(p.alone("QueryInterface", &[r, id, out]), Some(0));
    assert_eq!(p.img.read64(out), Ok(r));
    assert_eq!(p.call("QueryInterface", &[r, id, out]), 0);
    assert_eq!(p.alone("AddRef", &[r]), Some(4));
    assert_eq!(p.call("AddRef", &[r]), 5);
    // The dispatcher has them all now, and gives them back.
    assert_eq!(p.alone("Release", &[r]), None);
    for left in (0..5).rev() {
        assert_eq!(p.call("Release", &[r]), left);
    }
    assert_eq!(p.alone("GetDesc", &[r, out]), None);
    assert_eq!(p.alone("AddRef", &[r]), None);
}

#[cfg(black_mac_vulkan)]
#[test]
fn the_last_reference_ends_on_the_thread_and_the_device_follows() {
    let mut p = Program::new();
    let alone = u64::from(p.device_refs());
    let block = p.words(512, &[1 << 20, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0x44, 0]);
    let blocks = p.make("CreateHeap", MemoryHeap, &[block]);
    let desc = p.words(512, &[3, 0, 0, 0, 64, 0, 32, 0x10002, 28, 1, 0, 0, 0]);
    let placed = p.make(
        "CreatePlacedResource",
        Resource,
        &[blocks, 65536, desc, 0x400, 0],
    );
    let heap = p.words(768, &[1, 0, 0, 0, 0]);
    let image = p.make(
        "CreateCommittedResource",
        Resource,
        &[heap, 0, desc, 0x400, 0],
    );
    let [hidden, upload, readback] = [1, 2, 3].map(|kind| p.buffer(kind, 4096));
    assert_eq!(p.alone("AddRef", &[p.device]), Some(alone + 7));
    assert_eq!(p.alone("Map", &[upload, 0, 0, p.at(0)]), Some(0));
    let used = p.sys.gpu12.memory.bytes;
    // The heap goes before the image that stands in it.
    let objects = [blocks, placed, image, hidden, upload, readback];
    for (gone, object) in (1..).zip(objects) {
        assert_eq!(p.alone("AddRef", &[object]), Some(2));
        assert_eq!(p.alone("Release", &[object]), Some(1));
        assert_eq!(p.alone("Release", &[object]), Some(0), "{gone}");
        assert_eq!(p.alone("Release", &[object]), None);
        assert_eq!(p.alone("GetDesc", &[object, p.at(0)]), None);
        // The device lost a child for whoever asks.
        assert_eq!(p.alone("AddRef", &[p.device]), Some(alone + 8 - gone));
        assert_eq!(p.alone("Release", &[p.device]), Some(alone + 7 - gone));
    }
    assert_eq!(p.sys.gpu12.memory.bytes, used);
    let g = &p.sys.gpu12;
    assert_eq!((g.surfaces.len(), g.late()), (2, 6));
    // The next call that has the device ends them all.
    let next = p.buffer(1, 4096);
    let g = &p.sys.gpu12;
    assert_eq!((g.surfaces.len(), g.late()), (0, 0));
    assert_eq!(g.memory.references(blocks), None);
    assert_eq!(g.memory.references(upload), None);
    assert_eq!(g.uploads.writes.mapped(), 0);
    assert!(g.memory.bytes < used);
    assert_eq!(p.alone("Release", &[next]), Some(0));
    assert_eq!(p.call("Release", &[p.device]), alone);
    assert_eq!(p.device_refs(), alone as u32);
}

#[cfg(black_mac_vulkan)]
#[test]
fn a_device_that_a_thread_got_from_its_last_child_lives_on() {
    let mut p = Program::new();
    // The program lets go of the device and keeps a child.
    let child = p.buffer(2, 4096);
    while p.device_refs() > 1 {
        p.call("Release", &[p.device]);
    }
    let (id, out) = (p.iid(Device), p.at(0));
    assert_eq!(p.alone("GetDevice", &[child, id, out]), Some(0));
    assert_eq!(p.alone("Release", &[child]), Some(0));
    // The next call ends the child and still has a device.
    let child = p.buffer(2, 4096);
    assert_eq!(p.device_refs(), 2);

    // The same when the dispatcher ends the child.
    assert_eq!(p.call("Release", &[p.device]), 1);
    let id = p.iid(Device);
    assert_eq!(p.alone("GetDevice", &[child, id, out]), Some(0));
    assert_eq!(p.call("Release", &[child]), 0);
    assert_eq!(p.device_refs(), 1);
    p.buffer(2, 4096);
}

#[cfg(black_mac_vulkan)]
#[test]
fn what_an_end_costs_decides_who_does_it() {
    let mut p = Program::new();
    // Memory that others may need.
    let big = p.buffer(1, 48 << 20);
    assert_eq!(p.alone("Release", &[big]), None);
    assert_eq!(p.call("Release", &[big]), 0);
    // The tiles of a reserved resource.
    let desc = p.words(512, &[1, 0, 0, 0, 1 << 16, 0, 1, 0x10001, 0, 1, 0, 1, 0]);
    let reserved = p.make("CreateReservedResource", Resource, &[desc, 0, 0]);
    assert_eq!(p.alone("Release", &[reserved]), None);
    assert_eq!(p.call("Release", &[reserved]), 0);
    // An interface of the program that ends with the object.
    let [object, tag] = [0; 2].map(|_| p.buffer(1, 4096));
    let name = p.words(1024, &[1, 2, 3, 4]);
    let args = [object, name, tag];
    assert_eq!(p.call("SetPrivateDataInterface", &args), 0);
    assert_eq!(p.alone("Release", &[tag]), None);
    assert_eq!(p.call("Release", &[tag]), 1);
    assert_eq!(p.alone("Release", &[object]), None);
    assert_eq!(p.call("Release", &[object]), 0);
    assert_eq!(p.sys.gpu12.memory.references(tag), None);
    // So many that the next call would take long. That one ends them in order.
    let many: Vec<_> = (0..70).map(|_| p.buffer(1, 4096)).collect();
    let ended = |p: &mut Program, r: &&u64| p.alone("Release", &[**r]).is_some();
    assert_eq!(many.iter().take_while(|r| ended(&mut p, r)).count(), 64);
    assert_eq!(p.call("Release", &[many[64]]), 0);
    assert_eq!(p.sys.gpu12.late(), 0);
    assert_eq!(many[65..].iter().filter(|r| ended(&mut p, r)).count(), 5);
}

/// Threads that drop their references at the same time.
#[test]
fn one_thread_ends_an_object_and_each_hears_a_different_number() {
    const THREADS: usize = 4;
    const HANDLE: u64 = 0x1230;
    const TURNS: usize = 20_000;
    let d = Directory::default();
    // What the device counts, behind the lock of the dispatcher, and who heard what.
    let device = std::sync::Mutex::new(0u64);
    let heard: [AtomicU64; THREADS] = Default::default();
    let barrier = std::sync::Barrier::new(THREADS);
    let share = || {
        let mut cpu = Cpu::default();
        cpu.gpr[1] = HANDLE;
        for turn in 0..TURNS {
            if barrier.wait().is_leader() {
                // Some references are known to the device, the others not.
                let known = 1 + (turn % THREADS) as u64;
                *device.lock().unwrap() = known;
                d.admit(HANDLE, Resource);
                d.loosen(HANDLE, 0);
                d.cards.read().unwrap()[&HANDLE].held.known(known);
                for _ in known..THREADS as u64 {
                    d.refer::<true>(&mut cpu).unwrap();
                }
            }
            barrier.wait();
            let left = match d.refer::<false>(&mut cpu) {
                Some(()) => cpu.gpr[0],
                None => {
                    let mut device = device.lock().unwrap();
                    *device += u64::from(d.referred(HANDLE));
                    *device -= 1;
                    if *device == 0 {
                        d.forget(HANDLE);
                    } else {
                        d.cards.read().unwrap()[&HANDLE].held.known(*device);
                    }
                    *device
                }
            };
            heard[left as usize].fetch_add(1, Ordering::Relaxed);
            if barrier.wait().is_leader() {
                let left = *device.lock().unwrap();
                match d.parted() {
                    // The device ends the one that it still counts.
                    Some(handle) => assert_eq!((handle, left), (HANDLE, 1)),
                    None => assert_eq!(left, 0),
                }
                assert_eq!(d.parted(), None);
                assert!(!d.cards.read().unwrap().contains_key(&HANDLE));
            }
            barrier.wait();
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..THREADS {
            scope.spawn(share);
        }
    });
    assert!(
        heard
            .iter()
            .all(|n| n.load(Ordering::Relaxed) == TURNS as u64)
    );
}

/// Threads ask about an address that changes its owner all the time.
#[test]
fn an_address_never_answers_for_who_had_it_before() {
    const HANDLE: u64 = 0x1230;
    const ROOM: u64 = 4096;
    let d = Directory::default();
    // Twice the turn, and one more while it changes. A queue has the even ones, a
    // buffer the odd ones, and their words say the turn.
    let now = AtomicU64::new(1);
    let over = AtomicBool::new(false);
    let ask = || {
        let mut room = [0u32; 64];
        let mut cpu = Cpu::default();
        cpu.fast.base = ROOM;
        cpu.fast.mem = room.as_mut_ptr() as usize;
        cpu.fast.len = std::mem::size_of_val(&room);
        let at = cpu.fast.mem as *mut u32;
        let mut answers = 0;
        while !over.load(Ordering::Acquire) || answers == 0 {
            let first = now.load(Ordering::Acquire);
            [cpu.gpr[1], cpu.gpr[2]] = [HANDLE, ROOM + 64];
            if d.desc(&mut cpu).is_some() {
                let words = unsafe { at.add(16).cast::<[u32; 14]>().read_volatile() };
                let turn = u64::from(words[0]);
                assert!(first / 2 <= turn && turn <= now.load(Ordering::Acquire).div_ceil(2));
                let len = if turn.is_multiple_of(2) { 4 } else { 14 };
                assert!(words[..len].iter().all(|&w| u64::from(w) == turn));
                answers += 1;
            }
            for kind in [Queue, Resource] {
                let first = now.load(Ordering::Acquire);
                unsafe { at.cast::<u128>().write_volatile(kind.iid()) };
                [cpu.gpr[2], cpu.gpr[8]] = [ROOM, ROOM + 32];
                let done = d.query::<false>(&mut cpu).is_some();
                if done && first.is_multiple_of(2) && first == now.load(Ordering::Acquire) {
                    let owner = if (first / 2).is_multiple_of(2) {
                        Queue
                    } else {
                        Resource
                    };
                    assert_eq!(cpu.gpr[0] == 0, kind == owner);
                }
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(ask);
        }
        for turn in 1..=50_000u64 {
            now.store(2 * turn - 1, Ordering::Release);
            d.forget(HANDLE);
            let (kind, len) = if turn % 2 == 0 {
                (Queue, 4)
            } else {
                (Resource, 14)
            };
            d.admit(HANDLE, kind);
            d.describe(
                HANDLE,
                &[turn as u32; 14][..len],
                Home::Unknown,
                Bytes::Unknown,
            );
            now.store(2 * turn, Ordering::Release);
        }
        over.store(true, Ordering::Release);
    });
}

#[test]
fn threads_that_share_an_object_always_hear_a_right_number() {
    const HANDLE: u64 = 0x1230;
    let d = Directory::default();
    d.admit(HANDLE, Resource);
    // What the device counts, behind the lock of the dispatcher.
    let device = std::sync::Mutex::new(1u64);
    let dispatch = |change: i64| {
        let mut device = device.lock().unwrap();
        *device += u64::from(d.referred(HANDLE));
        *device = device.checked_add_signed(change).unwrap();
        d.cards.read().unwrap()[&HANDLE].held.known(*device);
        *device
    };
    let share = |mut slow: u64| {
        let mut cpu = Cpu::default();
        cpu.gpr[1] = HANDLE;
        for _ in 0..50_000 {
            slow = slow
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let refs = if slow >> 60 != 0 && d.refer::<true>(&mut cpu).is_some() {
                cpu.gpr[0]
            } else {
                dispatch(1)
            };
            assert!((2..=5).contains(&refs), "{refs}");
            let refs = match d.refer::<false>(&mut cpu) {
                Some(()) => cpu.gpr[0],
                None => dispatch(-1),
            };
            assert!((1..=4).contains(&refs), "{refs}");
        }
    };
    std::thread::scope(|scope| {
        for seed in 1..=4 {
            scope.spawn(move || share(seed));
        }
    });
    assert_eq!(dispatch(0), 1);
}

#[cfg(black_mac_vulkan)]
#[test]
fn a_thread_maps_a_buffer_as_the_dispatcher_does() {
    const INVALID: u64 = dxgi::INVALID_ARG;
    let mut p = Program::new();
    let [hidden, upload, readback] = [1, 2, 3].map(|kind| p.buffer(kind, 4096));
    let desc = p.words(512, &[3, 0, 0, 0, 64, 0, 32, 0x10002, 28, 1, 0, 0, 0]);
    let heap = p.words(768, &[1, 0, 0, 0, 0]);
    let image = p.make(
        "CreateCommittedResource",
        Resource,
        &[heap, 0, desc, 0x400, 0],
    );
    let desc = p.words(512, &[1, 0, 0, 0, 1 << 16, 0, 1, 0x10001, 0, 1, 0, 1, 0]);
    let reserved = p.make("CreateReservedResource", Resource, &[desc, 0, 0]);

    let writes = p.sys.gpu12.uploads.writes.clone();
    let [mine, other] = [p.at(2048), p.at(2056)];
    assert_eq!(p.alone("Unmap", &[upload, 0, 0]), None);
    assert_eq!(p.alone("Map", &[upload, 0, 0, mine]), Some(0));
    assert_eq!(p.call("Map", &[upload, 0, 0, other]), 0);
    let address = p.img.read64(mine).unwrap();
    assert_eq!(p.img.read64(other), Ok(address));
    assert_ne!(address, 0);
    assert_eq!(p.alone("Map", &[upload, 0, 0, 0]), Some(0));
    assert_eq!((writes.mapped(), writes.turn()), (3, 3));
    // Either one ends what the other began.
    assert_eq!(p.call("Unmap", &[upload, 0, 0]), 0);
    assert_eq!(p.alone("Unmap", &[upload, 0, 0]), Some(0));
    assert_eq!(p.alone("Unmap", &[upload, 0, 0]), Some(0));
    assert_eq!((writes.mapped(), writes.turn()), (0, 3));
    // The dispatcher says what is wrong with one too many.
    assert_eq!(p.alone("Unmap", &[upload, 0, 0]), None);

    let range = p.at(1024);
    for (start, end, status) in [
        (0, 0, 0),
        (4096, 4096, 0),
        (16, 4096, 0),
        (0, 4097, INVALID),
        (32, 16, INVALID),
        (1 << 32, 1 << 33, INVALID),
    ] {
        p.img.put64(range, start).unwrap();
        p.img.put64(range + 8, end).unwrap();
        for part in [0, 1, 1 << 32] {
            let status = if part == 1 { INVALID } else { status };
            for method in ["Map", "Unmap"] {
                let args = [upload, part, range, mine];
                assert_eq!(
                    p.alone(method, &args),
                    Some(status),
                    "{method} {start} {end}"
                );
                let args = [upload, part, range, other];
                assert_eq!(p.call("Map", &args), status, "{method} {start} {end}");
            }
        }
    }
    p.img.put64(range, 0).unwrap();
    p.img.put64(range + 8, 16).unwrap();
    for (object, method) in [
        (hidden, "Map"),
        (hidden, "Unmap"),
        (reserved, "Map"),
        (image, "Map"),
    ] {
        for out in [mine, other] {
            p.img.put64(out, 7).unwrap();
        }
        let answer = p.call(method, &[object, 0, range, other]);
        assert_eq!(answer, INVALID);
        assert_eq!(p.alone(method, &[object, 0, range, mine]), Some(answer));
        assert_eq!(p.img.read64(mine), p.img.read64(other), "{method}");
    }
    // What the device wrote is in its place before the program can know of it.
    assert_eq!(p.alone("Unmap", &[readback, 0, 0]), None);
    for (args, status) in [([0, 0], 0), ([0, range], 0), ([1, 0], INVALID)] {
        let [part, range] = args;
        assert_eq!(p.call("Map", &[readback, part, range, other]), status);
        let answer = p.alone("Map", &[readback, part, range, mine]);
        assert_eq!(answer, Some(status));
        assert_eq!(p.img.read64(mine), p.img.read64(other));
        // The program may not say that it wrote there.
        let status = if range != 0 { INVALID } else { status };
        assert_eq!(p.call("Unmap", &[readback, part, range]), status);
        assert_eq!(p.alone("Unmap", &[readback, part, range]), Some(status));
    }

    // One that ends while it is mapped stops counting.
    let writes = p.sys.gpu12.uploads.writes.clone();
    assert_ne!(writes.mapped(), 0);
    assert_eq!(p.call("Release", &[upload]), 0);
    assert_eq!(writes.mapped(), 0);
    assert_eq!(p.alone("Map", &[upload, 0, 0, mine]), None);
}

#[test]
fn a_met_wait_preserves_independent_signals_but_a_future_wait_blocks_them() {
    let p = Progress::at(1 << 32);
    p.open();
    assert!(p.allows_wait(0));
    assert!(p.allows_wait(1 << 32));
    assert_eq!(p.signal(7), Some(()));
    // Compare the full width, even when the processor rewound the fence.
    assert!(!p.allows_wait((1 << 32) + 7));
    assert_eq!(p.signal(8), None);
    assert!(p.allows_wait(7));
    assert_eq!(p.signal(8), None);
    assert_eq!(p.current(), 7);
}

#[test]
fn only_a_live_direct_queue_may_answer_a_wait_from_the_directory() {
    const Q: u64 = 3;
    const F: u64 = 5;
    let d = Directory::default();
    let p = Progress::at(9);
    p.publish(false, false);
    p.open();
    d.fences.write().unwrap().insert(F, p.clone());
    let check = |queue, fence, value, done| {
        let mut cpu = Cpu::default();
        [cpu.gpr[0], cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]] = [88, queue, fence, value];
        assert_eq!(d.ready_wait(&mut cpu).is_some(), done);
        assert_eq!(cpu.gpr[0], if done { 0 } else { 88 });
    };
    check(Q, F, 0, false);
    d.admit(Q, Queue);
    check(Q, F, 0, false); // No description yet.
    for kind in [2, 3, 0] {
        d.describe(Q, &[kind, 0, 0, 1], Home::Unknown, Bytes::Unknown);
        check(Q, F, 9, kind == 0);
    }
    check(Q, F + 1, 0, false);
    check(Q, F, 8, true);
    check(Q, F, 9, true);
    assert_eq!(p.signal(10), Some(()));
    check(Q, F, 10, true);
    check(Q, F, 11, false);
    d.forget(Q);
    d.admit(Q, Resource);
    d.describe(Q, &[0, 0, 0, 1], Home::Unknown, Bytes::Unknown);
    p.open();
    check(Q, F, 10, false);
    d.admit(Q, Queue);
    d.describe(Q, &[0, 0, 0, 1], Home::Unknown, Bytes::Unknown);
    check(Q, F, 10, true);
    d.forget(F);
    check(Q, F, 10, false);
}
