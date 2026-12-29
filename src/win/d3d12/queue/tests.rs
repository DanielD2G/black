use super::*;
use flight::Flight;

const QUEUE: u64 = 0x20000;
const FENCE: u64 = 0x30000;
const LIST: u64 = 0x40000;
const POOL: u64 = 0x50000;

/// A program with one closed list, whose device is at the dispatcher.
struct Guest {
    sys: System,
    img: Image,
    gate: Arc<Gate>,
}

impl Guest {
    fn new() -> Self {
        let img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let gate = Arc::new(Gate::default());
        sys.parallel_graphics(&gate);
        let g = &mut sys.gpu12;
        let queue = Object {
            address: QUEUE,
            refs: 1,
        };
        g.queues.insert(QUEUE, (queue, [0; 4]));
        g.fences.insert(
            FENCE,
            Timeline {
                flags: 0,
                refs: 1,
                queued: None,
                progress: directory::Progress::at(0),
                events: Vec::new(),
            },
        );
        g.allocators.insert(
            POOL,
            Pool {
                refs: 1,
                ..Default::default()
            },
        );
        let list = CommandList {
            allocator: POOL,
            ..Default::default()
        };
        g.lists.insert(LIST, list);
        g.announce();
        Self { sys, img, gate }
    }

    fn cpu(&mut self, [this, b, c]: [u64; 3]) -> Cpu {
        let mut cpu = Cpu::default();
        [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]] = [this, b, c];
        cpu
    }

    /// Submits the list and a signal in the general path, as a thread does that
    /// finds the device at the dispatcher.
    fn submit(&mut self, value: u64) -> [dxgi::jobs::Job; 2] {
        let handles = self.img.gs + 0x400;
        self.img.put64(handles, LIST).unwrap();
        let execute = self.cpu([QUEUE, 1, handles]);
        let signal = self.cpu([QUEUE, FENCE, value]);
        [("ExecuteCommandLists", execute), ("QueueSignal", signal)].map(|(method, cpu)| {
            // The queue may not start before the second call is in it.
            if let Some(device) = &self.sys.gpu12.active {
                assert!(device.queued());
                self.sys.reclaim12().unwrap();
            }
            self.sys
                .queue_job12(method, &cpu, &self.img)
                .unwrap()
                .unwrap()
        })
    }

    fn device(&self) -> Lent {
        self.sys.gpu12.active.clone().unwrap()
    }
}

#[test]
fn an_idle_tick_may_only_send_an_uninterrupted_offscreen_batch() {
    let mut guest = Guest::new();
    let g = &mut guest.sys.gpu12;
    g.pending = true;
    g.buffer_only = true;
    assert!(!g.idle_batch());
    g.open = true;
    assert_eq!(g.idle_batch(), g.can_rotate());
    g.queue.items.push_back(Item::End(0, 0));
    assert!(!g.idle_batch());
    g.queue.items.clear();
    g.queue.commands = true;
    assert!(!g.idle_batch());
    g.queue.commands = false;
    g.queue.rendering = true;
    assert!(!g.idle_batch());
    g.queue.rendering = false;
    g.buffer_only = false;
    assert!(!g.idle_batch());
    g.pending = false;
    g.open = false;
}

#[test]
fn submissions_of_the_general_path_return_first_and_run_in_order() {
    let mut g = Guest::new();
    // Nothing runs while the memory map changes.
    g.gate.close();
    for job in g.submit(7) {
        assert!(job.run().finish(&mut g.sys).unwrap());
    }
    let device = g.device();
    {
        let slot = device.lock();
        let gpu = &slot.as_ref().unwrap().gpu;
        assert!(gpu.queue.covers(FENCE, 7) && !gpu.queue.covers(FENCE, 8));
        assert_eq!(gpu.fences[&FENCE].progress.current(), 0);
        assert!(gpu.submission.contains(POOL) && !gpu.settled());
    }
    assert!(!device.wait(&Until::Value(FENCE, 8), &|| false));
    g.gate.open(Context::default);
    assert!(device.wait(&Until::Value(FENCE, 7), &|| false));
    assert!(device.wait(&Until::Idle, &|| false));
    g.sys.finish_queue12(&g.img).unwrap();
    assert!(g.sys.gpu12.settled() && !g.sys.gpu12.submission.contains(POOL));
    assert!(g.sys.gpu12.home.is_none() && g.sys.gpu12.active.is_none());
}

#[test]
fn work_left_at_the_end_runs_there_and_nobody_waits_for_it() {
    let mut g = Guest::new();
    g.gate.close();
    drop(g.submit(3));
    let device = g.device();
    std::thread::scope(|scope| {
        let waits = scope.spawn(|| device.wait(&Until::Idle, &|| false));
        std::thread::sleep(Duration::from_millis(2));
        assert!(!waits.is_finished());
        g.gate.end();
        assert!(!waits.join().unwrap());
    });
    device.presents.store(AHEAD + 1, Ordering::Release);
    device.hold_back(&|| false);
    g.sys.finish_queue12(&g.img).unwrap();
    assert_eq!(g.sys.gpu12.fences[&FENCE].progress.current(), 3);
}

#[test]
fn a_device_that_someone_took_comes_back_to_those_who_wait_for_it() {
    let mut g = Guest::new();
    g.gate.close();
    drop(g.submit(3));
    let device = g.device();
    // Its thread has a use for the device while it looks for more work.
    let looks = |now| {
        while device.looking() != now {
            std::thread::yield_now();
        }
    };
    looks(true);
    g.gate.open(Context::default);
    g.sys.reclaim12().unwrap();
    g.sys.run_queue12(&g.img).unwrap();
    looks(false);
    // With nothing left to run it stays where it is.
    g.sys.resume_queue12(&g.img);
    assert!(g.sys.gpu12.active.is_none());
    // Its new owner may sleep now, so nobody waits for long.
    assert!(!device.wait(&Until::Idle, &|| false));
    device.presents.store(AHEAD + 1, Ordering::Release);
    device.hold_back(&|| false);
    assert!(!device.awaited());
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let waits = scope.spawn(|| {
            while !device.wait(&Until::Idle, &|| false) && !stop.load(Ordering::Acquire) {}
        });
        let start = Instant::now();
        while g.sys.gpu12.active.is_none() && start.elapsed() < Duration::from_secs(5) {
            g.sys.resume_queue12(&g.img);
        }
        stop.store(true, Ordering::Release);
        waits.join().unwrap();
    });
    assert!(g.sys.gpu12.active.is_some());
    g.sys.finish_queue12(&g.img).unwrap();
}

#[test]
fn a_later_value_of_a_fence_registers_without_touching_the_queue() {
    let mut g = Guest::new();
    g.gate.close();
    drop(g.submit(3));
    g.sys.reclaim12().unwrap();
    for (value, passes) in [(3, false), (4, true), (u64::MAX, true)] {
        let cpu = g.cpu([FENCE, value, 0]);
        assert_eq!(
            g.sys.gpu12.passes("SetEventOnCompletion", &cpu, &g.img),
            passes
        );
    }
    // A signal has run, but its batch has not.
    let gpu = &mut g.sys.gpu12;
    gpu.fences.get_mut(&FENCE).unwrap().queued = Some(2);
    gpu.pending = true;
    let cpu = Cpu::default();
    let event = g.sys.synchronize("CreateEventW", &cpu, &mut g.img).unwrap();
    let cpu = g.cpu([FENCE, 9, event]);
    let job = g
        .sys
        .prepare_graphics("d3d12.dll!SetEventOnCompletion", &cpu, &g.img);
    assert!(job.unwrap().is_none());
    assert_eq!(g.sys.d3d12("SetEventOnCompletion", &cpu, &mut g.img), Ok(0));
    let gpu = &mut g.sys.gpu12;
    assert!(gpu.pending && gpu.queue.busy() && !gpu.queue.flush);
    // The device sets it, once a signal gets there.
    assert!(gpu.fences[&FENCE].idle() && gpu.expected == 1);
    gpu.pending = false;
    gpu.queue = Queue::default();
    g.sys.finish_queue12(&g.img).unwrap();
}

#[test]
fn a_thread_with_the_world_lock_keeps_the_device() {
    let mut g = Guest::new();
    let (mut flight, mut r) = (Flight::default(), Recorder::default());
    flight.prepare(&mut r, &mut g.sys, &g.img);
    assert!(g.sys.gpu12.active.is_some());
    g.sys.hold_graphics(true);
    flight.prepare(&mut r, &mut g.sys, &g.img);
    assert!(g.sys.gpu12.active.is_none() && !g.sys.gpu12.queues.is_empty());
    let mut cpu = g.cpu([FENCE, 1, 0]);
    assert!(flight.call(&mut cpu, Operation::Wait, &r).is_none());
    // Its lists still record here.
    r.reset_allocator(POOL).unwrap();
    r.reset(LIST, POOL, 0).unwrap();
    r.close(LIST).unwrap();
    g.sys.finish_queue12(&g.img).unwrap();
}

#[test]
fn a_completed_fence_forgets_the_answer_that_polls_repeat() {
    let mut g = Guest::new();
    let mut cpu = g.cpu([FENCE, 0, 0]);
    let gpu = &mut g.sys.gpu12;
    gpu.enroll_fence(FENCE);
    let directory = gpu.directory.clone();
    // Lists still wait, so an old answer lasts longest.
    gpu.queue.items.push_back(Item::End(0, 0));
    for (value, prior) in [(5, false), (6, true)] {
        let fence = gpu.fences.get_mut(&FENCE).unwrap();
        fence.queued = Some(value);
        gpu.publish_answer("GetCompletedValue", FENCE);
        if prior {
            gpu.groups.prior.owe(FENCE, value);
            gpu.release_prior();
        } else {
            gpu.retire_submission();
        }
        assert_eq!(gpu.fences[&FENCE].progress.current(), value);
        assert!(directory.completed(&mut cpu).is_none());
    }
    gpu.queue = Queue::default();
}

#[test]
fn a_signal_with_an_event_goes_into_the_queue_and_sets_it_there() {
    let mut g = Guest::new();
    let event = g
        .sys
        .synchronize("CreateEventW", &Cpu::default(), &mut g.img)
        .unwrap();
    // The program may close it. Whoever waits holds the object.
    let set = |g: &mut Guest| {
        let cpu = g.cpu([event, 0, 0]);
        let wait = g.sys.synchronize("WaitForSingleObject", &cpu, &mut g.img);
        wait == Ok(0)
    };
    g.gate.close();
    for (value, early) in [(1, true), (3, false)] {
        let cpu = g.cpu([FENCE, value, event]);
        if early {
            assert_eq!(g.sys.d3d12("SetEventOnCompletion", &cpu, &mut g.img), Ok(0));
        }
        drop(g.submit(value));
        if !early {
            // The queue still has to run it, and the call does not wait.
            g.sys.reclaim12().unwrap();
            let name = "d3d12.dll!SetEventOnCompletion";
            let job = g.sys.prepare_graphics(name, &cpu, &g.img);
            assert!(job.unwrap().is_none());
            assert_eq!(g.sys.d3d12("SetEventOnCompletion", &cpu, &mut g.img), Ok(0));
            assert!(g.sys.gpu12.queue.busy());
            g.sys.resume_queue12(&g.img);
        }
        assert!(!set(&mut g) && g.sys.expecting12());
        g.gate.open(Context::default);
        // Nobody asks for the device from here on.
        let start = Instant::now();
        while g.sys.expecting12() && start.elapsed() < Duration::from_secs(5) {
            std::thread::yield_now();
        }
        assert!(!g.sys.expecting12() && set(&mut g) && !set(&mut g));
        let device = g.device();
        let slot = device.lock();
        let gpu = &slot.as_ref().unwrap().gpu;
        assert!(gpu.fences[&FENCE].progress.current() == value && gpu.expected == 0);
        drop(slot);
        g.gate.close();
    }
    g.gate.open(Context::default);
    g.sys.finish_queue12(&g.img).unwrap();
}

#[test]
fn a_released_fence_and_a_failed_device_leave_no_event_behind() {
    let mut g = Guest::new();
    let event = g
        .sys
        .synchronize("CreateEventW", &Cpu::default(), &mut g.img)
        .unwrap();
    let cpu = g.cpu([FENCE, 2, event]);
    assert_eq!(g.sys.d3d12("SetEventOnCompletion", &cpu, &mut g.img), Ok(0));
    assert_eq!(g.sys.gpu12.expected, 1);
    let (mut flight, mut r) = (Flight::default(), Recorder::default());
    flight.prepare(&mut r, &mut g.sys, &g.img);
    let device = g.device();
    {
        let mut slot = device.lock();
        let owned = slot.as_mut().unwrap();
        owned.error = Some("lost".into());
        device.follow(owned);
        assert_eq!(owned.gpu.expected, 0);
        owned.error = None;
    }
    // Whoever waited comes and hears about it.
    let cpu = g.cpu([event, 0, 0]);
    let wait = g.sys.synchronize("WaitForSingleObject", &cpu, &mut g.img);
    assert_eq!(wait, Ok(0));
    g.sys.finish_queue12(&g.img).unwrap();
    let cpu = g.cpu([FENCE, 2, event]);
    assert_eq!(g.sys.d3d12("SetEventOnCompletion", &cpu, &mut g.img), Ok(0));
    let fence = g.sys.gpu12.fences.remove(&FENCE).unwrap();
    g.sys.gpu12.forget_events(&fence);
    assert_eq!(g.sys.gpu12.expected, 0);
}

#[test]
fn a_signal_that_the_program_waits_for_goes_to_the_dispatcher() {
    let mut g = Guest::new();
    let cpu = g.cpu([FENCE, 2, 0]);
    // This one waits in the call itself, for a value that nobody signalled yet.
    assert_eq!(g.sys.d3d12("SetEventOnCompletion", &cpu, &mut g.img), Ok(0));
    drop(g.sys.sync.pending.take());
    let (mut flight, mut r) = (Flight::default(), Recorder::default());
    flight.prepare(&mut r, &mut g.sys, &g.img);
    let mut cpu = g.cpu([QUEUE, FENCE, 2]);
    assert!(flight.call(&mut cpu, Operation::Signal, &r).is_none());
    g.sys.reclaim12().unwrap();
    assert_eq!(g.sys.gpu12.fences[&FENCE].progress.current(), 0);
    assert_eq!(g.sys.d3d12("QueueSignal", &cpu, &mut g.img), Ok(0));
    assert!(g.sys.gpu12.fences[&FENCE].idle());
    // From here on nobody has to hear about it.
    flight.prepare(&mut r, &mut g.sys, &g.img);
    [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]] = [QUEUE, FENCE, 3];
    assert!(flight.call(&mut cpu, Operation::Signal, &r).is_some());
    g.sys.finish_queue12(&g.img).unwrap();
    assert_eq!(g.sys.gpu12.fences[&FENCE].progress.current(), 3);
}

#[test]
fn a_reservation_holds_the_queue_only_for_a_moment() {
    let device = Device::new(Owned::new(Box::default(), 0, false));
    let reserved = device.reserve();
    assert!(device.asked());
    std::thread::sleep(Duration::from_nanos(HOLD) * 2);
    assert!(!device.asked());
    drop(reserved);
    let again = device.reserve();
    assert!(device.asked());
    drop(again);
    assert!(!device.asked());
}

#[cfg(black_mac_vulkan)]
#[test]
fn a_failed_list_reaches_the_program_that_polls_its_fence() {
    let mut g = Guest::new();
    let System { dxgi, gpu12, .. } = &mut g.sys;
    assert!(dxgi.device(0, &mut gpu12.raw).unwrap());
    // The back buffer is not a render target now.
    gpu12.lists.get_mut(&LIST).unwrap().commands = vec![Command::Clear([0.; 4])];
    gpu12.enroll_fence(FENCE);
    gpu12.publish_answer("GetCompletedValue", FENCE);
    let directory = gpu12.directory.clone();
    let mut cpu = g.cpu([FENCE, 0, 0]);
    assert!(directory.completed(&mut cpu).is_some());
    // The list may not fail before the signal is in the queue as well.
    g.gate.close();
    drop(g.submit(5));
    let device = g.device();
    g.gate.open(|| Context::view(&g.img));
    assert!(!device.wait(&Until::Value(FENCE, 5), &|| false));
    assert!(directory.completed(&mut cpu).is_none());
    let error = g.sys.reclaim12().unwrap_err();
    assert!(error.contains("state mismatch"), "{error}");
    g.gate.end();
    device.finish();
}

#[test]
fn a_released_heap_ends_once_the_queue_has_passed_its_last_use() {
    let mut g = Guest::new();
    g.sys.gpu12.objects[Device as usize] = Object {
        address: POOL + 0x100,
        refs: 1,
    };
    let at = g.img.gs + 0x500;
    // Four descriptors, and any interface.
    for (i, word) in [4 << 32, 0, 0, 0x46000000000000c0].into_iter().enumerate() {
        g.img.put64(at + i as u64 * 8, word).unwrap();
    }
    let mut heaps = [0; 2];
    for heap in &mut heaps {
        let mut cpu = g.cpu([POOL + 0x100, at, at + 16]);
        cpu.gpr[9] = at + 32;
        assert_eq!(g.sys.d3d12("CreateDescriptorHeap", &cpu, &mut g.img), Ok(0));
        *heap = g.img.read64(at + 32).unwrap();
    }
    let release = |g: &mut Guest, heap| {
        let cpu = g.cpu([heap, 0, 0]);
        let job = g.sys.prepare_graphics("d3d12.dll!Release", &cpu, &g.img);
        assert!(job.unwrap().is_none());
        assert_eq!(g.sys.d3d12("Release", &cpu, &mut g.img), Ok(0));
    };
    let held = |g: &Guest| heaps.map(|h| g.sys.gpu12.roots.heap_references(h).is_some());
    g.gate.close();
    drop(g.submit(3));
    g.sys.reclaim12().unwrap();
    release(&mut g, heaps[0]);
    drop(g.submit(4));
    g.sys.reclaim12().unwrap();
    release(&mut g, heaps[1]);
    assert!(g.sys.gpu12.queue.busy() && held(&g) == [true; 2]);
    // The list and the signal before the first release.
    let q = &mut g.sys.gpu12.queue;
    while q.taken[0] < 3 {
        assert!(q.spent().is_none());
        q.next(false).unwrap();
    }
    let poll = g.cpu([FENCE, 0, 0]);
    // Not in the middle of what comes next.
    g.sys.gpu12.queue.commands = true;
    g.sys.d3d12("GetCompletedValue", &poll, &mut g.img).unwrap();
    assert_eq!(held(&g), [true; 2]);
    g.sys.gpu12.queue.commands = false;
    g.sys.d3d12("GetCompletedValue", &poll, &mut g.img).unwrap();
    assert_eq!(held(&g), [false, true]);
    g.sys.gpu12.queue.clear();
    g.sys.d3d12("GetCompletedValue", &poll, &mut g.img).unwrap();
    assert_eq!(held(&g), [false; 2]);
    assert_eq!(g.sys.gpu12.objects[Device as usize].refs, 1);
    g.sys.finish_queue12(&g.img).unwrap();
}

#[test]
fn a_compute_queue_overtakes_what_it_does_not_wait_for() {
    // Graphics brings value 1 of a fence, and compute answers with value 2.
    let run = |passing: bool| {
        let mut q = Queue::default();
        for item in [
            Item::End(10, 0),
            Item::Signal(FENCE, 1, 0),
            Item::End(11, 0),
            Item::End(12, 0),
        ] {
            q.push(item, false);
        }
        q.wait_for(FENCE, 1, true);
        q.push(Item::End(20, 0), true);
        q.push(Item::Signal(FENCE + 1, 2, 0), true);
        q.wait_for(FENCE + 1, 2, false);
        q.push(Item::End(13, 0), false);
        assert!(q.covers(FENCE + 1, 2) && !q.covers(FENCE + 1, 3) && !q.overtaking());
        let mut order = Vec::new();
        while let Some((item, apart)) = q.next(passing) {
            assert_eq!(
                apart,
                matches!(item, Item::End(20, 0) | Item::Signal(_, 2, 0))
            );
            match item {
                Item::End(kind, 0) => order.push(kind),
                Item::Signal(_, value, 0) => order.push(value as u32),
                Item::Join(_) => order.push(0),
                _ => unreachable!(),
            }
        }
        assert!(!q.busy());
        order
    };
    assert_eq!(run(false), [10, 1, 20, 2, 11, 12, 0, 13]);
    // An open pass goes on until graphics need the answer.
    assert_eq!(run(true), [10, 1, 11, 12, 20, 2, 0, 13]);
}

#[test]
fn a_compute_group_stays_whole_and_comes_back_when_there_is_no_room() {
    let mut q = Queue::default();
    q.push(Item::End(1, 0), false);
    q.push(Item::End(2, 0), true);
    q.push(Item::End(3, 0), true);
    let (item, apart) = q.next(false).unwrap();
    assert!(apart && matches!(item, Item::End(2, 0)) && q.overtaking());
    q.put_back(item, apart);
    assert!(matches!(q.next(false), Some((Item::End(2, 0), true))));
    // Its next list follows, even if graphics opened a pass before it.
    q.apart = true;
    assert!(matches!(q.next(true), Some((Item::End(3, 0), true))));
    q.apart = false;
    assert!(matches!(q.next(false), Some((Item::End(1, 0), false))));
    // It is expected again for a few frames, and only by the queue's own thread.
    assert!(!q.expects_compute());
    q.paced = true;
    assert!(q.expects_compute());
    // Nothing can come before the signal that it waits for.
    q.wait_for(FENCE, 1, true);
    q.push(Item::Signal(FENCE, 2, 0), false);
    assert!(!q.expects_compute() && q.next(false).is_some());
    assert!(q.expects_compute());
    // It gets two calls each time, so graphics need not wait after those.
    q.wait_for(FENCE, 2, true);
    for more in [true, false] {
        assert!(q.expects_compute());
        q.push(Item::End(4, 0), true);
        assert_eq!(q.expects_compute(), more);
    }
    q.wait_for(FENCE, 2, true);
    assert!(!q.expects_compute());
    q.push(Item::Signal(FENCE, 3, 0), false);
    q.ahead.clear();
    assert!(!q.expects_compute() && q.next(false).is_some());
    assert!(q.expects_compute());
    q.counts[1] += RECENT + 1;
    assert!(!q.expects_compute());
}

#[test]
fn a_stop_reaches_a_flight_while_someone_holds_the_device() {
    let device = Device::default();
    device.presents.store(AHEAD + 1, Ordering::Release);
    for path in 0..3 {
        std::thread::scope(|scope| {
            let slot = device.lock();
            let moved = device.moved.0.lock().unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            let device = &device;
            let waiter = scope.spawn(move || {
                let checked = Cell::new(false);
                let stop = || checked.replace(true);
                match path {
                    0 => assert!(device.lent(&stop).is_none()),
                    1 => assert!(!device.wait(&Until::Idle, &stop)),
                    _ => device.hold_back(&stop),
                }
                let _ = tx.send(());
            });
            let stopped = rx.recv_timeout(Duration::from_secs(1));
            drop((slot, moved));
            waiter.join().unwrap();
            assert!(stopped.is_ok());
            assert!(!device.asked() && !device.awaited());
        });
    }
}

#[test]
fn a_stop_wins_even_when_the_device_is_free() {
    let device = Device::default();
    assert!(device.lent(&|| true).is_none());
    assert!(device.flight_lock(&|| true).is_none());
    assert!(!device.asked());
}

#[test]
fn cpu_signals_must_not_pass_a_signal_on_the_same_fence() {
    let mut guest = Guest::new();
    let mut cpu = guest.cpu([FENCE, 4, 0]);
    cpu.gpr[4] = guest.img.stack - 64;
    guest.img.put64(cpu.gpr[4] + 40, FENCE).unwrap();
    let g = &mut guest.sys.gpu12;
    g.queue.items.push_back(Item::End(0, 0));
    for method in [
        "MakeResident",
        "Evict",
        "SetResidencyPriority",
        "LoadGraphicsPipeline",
        "LoadComputePipeline",
        "LoadPipeline",
        "StorePipeline",
        "Serialize",
    ] {
        assert!(!g.stops(method, &cpu, &guest.img), "{method}");
    }
    let check = |g: &Graphics, passes| {
        for method in ["FenceSignal", "EnqueueMakeResident"] {
            assert_eq!(g.passes(method, &cpu, &guest.img), passes, "{method}");
        }
    };
    check(g, true);
    g.queue.push(Item::Signal(FENCE, 0, 0), true);
    check(g, false);
    g.queue.ahead.clear();
    g.fences.get_mut(&FENCE).unwrap().queued = Some(3);
    check(g, false);
}

#[test]
fn the_device_sets_the_event_of_a_signal_that_a_thread_makes() {
    let mut g = Guest::new();
    let event = g
        .sys
        .synchronize("CreateEventW", &Cpu::default(), &mut g.img)
        .unwrap();
    let cpu = g.cpu([FENCE, 2, event]);
    assert_eq!(g.sys.d3d12("SetEventOnCompletion", &cpu, &mut g.img), Ok(0));
    let set = |g: &mut Guest| {
        let cpu = g.cpu([event, 0, 0]);
        g.sys.synchronize("WaitForSingleObject", &cpu, &mut g.img) == Ok(0)
    };
    let (mut flight, mut r) = (Flight::default(), Recorder::default());
    for (value, reached) in [(1, false), (2, true)] {
        flight.prepare(&mut r, &mut g.sys, &g.img);
        let mut cpu = g.cpu([FENCE, value, 0]);
        assert!(flight.call(&mut cpu, Operation::FenceSignal, &r).is_some());
        assert_eq!((cpu.gpr[0], set(&mut g)), (0, reached));
    }
    // A signal of the queue on the same fence comes first.
    g.gate.close();
    drop(g.submit(3));
    let mut cpu = g.cpu([FENCE, 4, 0]);
    flight.prepare(&mut r, &mut g.sys, &g.img);
    assert!(flight.call(&mut cpu, Operation::FenceSignal, &r).is_none());
    g.gate.open(Context::default);
    g.sys.finish_queue12(&g.img).unwrap();
    assert_eq!(g.sys.gpu12.fences[&FENCE].progress.current(), 3);
}

#[test]
fn a_thread_cannot_pass_a_signal_that_is_in_the_queue() {
    let mut g = Guest::new();
    g.sys.gpu12.enroll_fence(FENCE);
    let directory = g.sys.gpu12.directory.clone();
    let mut cpu = g.cpu([FENCE, 1, 0]);
    assert!(directory.signal(&mut cpu).is_some());
    g.gate.close();
    drop(g.submit(3));
    let mut cpu = g.cpu([FENCE, 4, 0]);
    assert!(directory.signal(&mut cpu).is_none());
    g.gate.open(Context::default);
    g.sys.finish_queue12(&g.img).unwrap();
    assert_eq!(g.sys.gpu12.fences[&FENCE].progress.current(), 3);
}

#[test]
fn a_dispatcher_wait_follows_a_signal_still_in_the_queue() {
    let mut guest = Guest::new();
    guest.gate.close();
    drop(guest.submit(7));
    guest.sys.reclaim12().unwrap();
    let cpu = guest.cpu([QUEUE, FENCE, 7]);
    let job = guest.sys.submit12("QueueWait", &cpu, &guest.img).unwrap();
    guest.gate.open(Context::default);
    assert!(job.unwrap().run().finish(&mut guest.sys).unwrap());
    guest.sys.finish_queue12(&guest.img).unwrap();
    assert_eq!(guest.sys.gpu12.fences[&FENCE].progress.current(), 7);
}

#[test]
fn the_queue_only_times_a_requested_turn() {
    let device = Device::default();
    let mut reads = 0;
    let yielded = device.breathe_with(|| {
        reads += 1;
        Instant::now()
    });
    assert!(!yielded);
    assert_eq!(reads, 0);
    device.wanted.store(1, Ordering::Release);
    let yielded = device.breathe_with(|| {
        reads += 1;
        if reads == 2 {
            device.wanted.store(0, Ordering::Release);
        }
        Instant::now()
    });
    assert!(yielded);
    assert_eq!(reads, 2);
}

/// Makes calls while another thread has the device, and says for each whether it
/// had to wait for that.
fn ask_beside(g: &mut Guest, calls: &[(&str, [u64; 4])]) -> Vec<bool> {
    let device = g.sys.lend12(&g.img).unwrap().unwrap();
    let busy = device.lock();
    let mut waited = Vec::new();
    for &(method, args) in calls {
        let mut cpu = Cpu::default();
        [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]] = args;
        let name = format!("dxgi.dll!{method}");
        let job = g.sys.prepare_graphics(&name, &cpu, &g.img).unwrap();
        if job.is_none() {
            let done = g.sys.dxgi_call(method, &cpu, &mut g.img);
            assert!(done.is_ok(), "{method} {done:?}");
        }
        waited.push(job.is_some());
    }
    drop(busy);
    waited
}

#[test]
fn what_a_program_asks_of_adapters_and_outputs_does_not_need_the_device() {
    let mut g = Guest::new();
    let [factory, output, chain, adapter] = g.sys.dxgi_objects(&mut g.img).unwrap();
    let out = g.img.stack - 1024;
    let calls = [
        ("EnumOutputs", [adapter, 0, out, 0]),
        ("GetDesc", [output, out, 0, 0]),
        ("Release", [output, 0, 0, 0]),
        // The last one ends it, and the next puts it back.
        ("Release", [output, 0, 0, 0]),
        ("EnumOutputs", [adapter, 0, out, 0]),
        ("MakeWindowAssociation", [factory, 0, 0, 0]),
        ("AddRef", [chain, 0, 0, 0]),
        ("Release", [chain, 0, 0, 0]),
    ];
    assert_eq!(ask_beside(&mut g, &calls), [false; 8]);
    assert!(g.sys.gpu12.active.is_some());
    // Those that end or make a chain do, and so does an object that is not here.
    let calls = [
        ("Release", [chain, 0, 0, 0]),
        ("CreateSwapChain", [factory, QUEUE, 0, 0]),
        ("ResizeBuffers", [chain, 0, 0, 0]),
        ("GetParent", [out, 0, 0, 0]),
    ];
    assert_eq!(ask_beside(&mut g, &calls), [true; 4]);
    g.sys.finish_queue12(&g.img).unwrap();
}

#[test]
fn an_adapter_that_ends_gives_back_the_object_of_the_device_that_it_held() {
    let mut g = Guest::new();
    let [_, output, _, adapter] = g.sys.dxgi_objects(&mut g.img).unwrap();
    let tag = g.img.stack - 1024;
    g.img.put64(tag, 7).unwrap();
    let mut cpu = Cpu::default();
    [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]] = [adapter, tag, FENCE];
    let refs = g.sys.gpu12.fences[&FENCE].refs;
    g.sys
        .dxgi_call("SetPrivateDataInterface", &cpu, &mut g.img)
        .unwrap();
    assert_eq!(g.sys.gpu12.fences[&FENCE].refs, refs + 1);
    // The output keeps its adapter, and is the one that ends both.
    let calls = [
        ("Release", [adapter, 0, 0, 0]),
        ("Release", [output, 0, 0, 0]),
    ];
    assert_eq!(ask_beside(&mut g, &calls), [false, true]);
    let last = g.cpu([output, 0, 0]);
    g.sys.dxgi_call("Release", &last, &mut g.img).unwrap();
    assert_eq!(g.sys.gpu12.fences[&FENCE].refs, refs);
}

#[test]
fn a_chain_says_whether_it_covers_the_display_while_the_queue_has_it() {
    let mut g = Guest::new();
    let [_, output, chain, _] = g.sys.dxgi_objects(&mut g.img).unwrap();
    let [state, shown] = [g.img.stack - 1024, g.img.stack - 1016];
    for (full, expected) in [(false, 0), (true, output)] {
        g.sys.reclaim12().unwrap();
        g.sys.gpu12.swap.show(full);
        for at in [state, shown] {
            g.img.put64(at, 7).unwrap();
        }
        let calls = [("GetFullscreenState", [chain, state, shown, 0])];
        assert_eq!(ask_beside(&mut g, &calls), [false]);
        assert_eq!(g.img.read64(state), Ok(full.into()));
        assert_eq!(g.img.read64(shown), Ok(expected));
    }
    g.sys.reclaim12().unwrap();
    g.sys.gpu12.swap = Default::default();
    g.sys.finish_queue12(&g.img).unwrap();
}

#[test]
fn a_direct_wait_after_a_cpu_signal_does_not_need_the_device() {
    let mut guest = Guest::new();
    let gpu = &mut guest.sys.gpu12;
    gpu.objects[Kind::Device as usize] = Object {
        address: 7,
        refs: 1,
    };
    gpu.publish_device();
    gpu.directory.admit(QUEUE, Kind::Queue);
    gpu.directory
        .describe(QUEUE, &[0, 0, 0, 1], Default::default(), Default::default());
    gpu.enroll_fence(FENCE);
    let mut r = Recorder::default();
    r.prepare(gpu);
    // There is no active device. Only Flight::answer can accept these waits.
    let flight = Flight::default();
    let mut signal = guest.cpu([FENCE, 0, 0]);
    let mut wait = guest.cpu([QUEUE, FENCE, 0]);
    for value in [1, 2, 1 << 32, 7] {
        signal.gpr[2] = value;
        assert_eq!(r.directory().signal(&mut signal), Some(()));
        wait.gpr[8] = value;
        wait.gpr[0] = 88;
        assert_eq!(flight.call(&mut wait, Operation::QueueWait, &r), Some(()));
        assert_eq!(wait.gpr[0], 0);
    }
    // A QueueSignal closes independent access before it enters the queue.
    // Even a smaller wait, already met by the old value, must use that queue.
    guest.gate.close();
    drop(guest.submit(12));
    for value in [7, 12, 13] {
        wait.gpr[8] = value;
        wait.gpr[0] = 88;
        assert_eq!(flight.call(&mut wait, Operation::QueueWait, &r), None);
        assert_eq!(wait.gpr[0], 88);
    }
    signal.gpr[2] = 13;
    assert_eq!(r.directory().signal(&mut signal), None);
    guest.gate.open(Context::default);
    guest.sys.finish_queue12(&guest.img).unwrap();
    assert_eq!(guest.sys.gpu12.fences[&FENCE].progress.current(), 12);
}

#[test]
fn an_answered_compute_wait_still_tracks_its_round_and_keeps_the_fence_open() {
    const COMPUTE: u64 = QUEUE + 8;
    let mut guest = Guest::new();
    let mut signal = guest.cpu([FENCE, 5, 0]);
    let mut wait = guest.cpu([COMPUTE, FENCE, 5]);
    let gpu = &mut guest.sys.gpu12;
    let desc = [2, 0, 0, 1];
    gpu.queues.insert(
        COMPUTE,
        (
            Object {
                address: COMPUTE,
                refs: 1,
            },
            desc,
        ),
    );
    gpu.directory.admit(COMPUTE, Kind::Queue);
    gpu.directory
        .describe(COMPUTE, &desc, Default::default(), Default::default());
    gpu.enroll_fence(FENCE);
    assert_eq!(gpu.directory.signal(&mut signal), Some(()));
    assert_eq!(gpu.directory.ready_wait(&mut wait), None);
    gpu.queue.push(Item::End(0, 0), false);
    assert!(gpu.enqueue_wait(COMPUTE, FENCE, 5));
    if gpu.computes(COMPUTE) {
        assert_eq!((gpu.queue.link, gpu.queue.round.value), (FENCE, 5));
    }
    signal.gpr[2] = 6;
    assert_eq!(gpu.directory.signal(&mut signal), Some(()));
    assert!(!gpu.enqueue_wait(COMPUTE, FENCE, 7));
    signal.gpr[2] = 7;
    assert_eq!(gpu.directory.signal(&mut signal), None);
    gpu.queue.clear();
}

#[test]
fn a_contended_flight_can_still_be_interrupted() {
    let device = Device {
        gate: Some(Arc::new(Gate::default())),
        ..Default::default()
    };
    let slot = device.lock();
    let start = Instant::now();
    let result = device.flight_lock(&|| start.elapsed() >= 3 * SPIN);
    assert!(result.is_none());
    assert!(!device.asked());
    assert!(!device.borrowing.load(Ordering::Acquire));
    drop(slot);
    assert!(device.flight_lock(&|| false).is_some());
}

#[test]
fn polling_a_signalled_open_batch_requests_a_submit_without_an_event() {
    let mut g = Guest::new();
    let poll = g.cpu([FENCE, 0, 0]);
    let gpu = &mut g.sys.gpu12;
    gpu.enroll_fence(FENCE);
    gpu.pending = true;
    gpu.open = true;
    gpu.signal_in_order(FENCE, 9);
    gpu.queue.items.push_back(Item::End(0, 0));
    assert!(gpu.fences[&FENCE].events.is_empty() && !gpu.queue.flush);
    assert_eq!(g.sys.d3d12("GetCompletedValue", &poll, &mut g.img), Ok(0));
    let gpu = &mut g.sys.gpu12;
    assert!(gpu.queue.flush && gpu.queue.between());
    assert_eq!(gpu.fences[&FENCE].queued, Some(9));
    gpu.queue.clear();
    assert!(gpu.queue.ready(gpu.open));
    gpu.pending = false;
    gpu.open = false;
    gpu.retire_submission();
    assert_eq!(g.sys.d3d12("GetCompletedValue", &poll, &mut g.img), Ok(9));
}

#[test]
fn delivery_keeps_distinct_executions_through_retry_and_restore() {
    let capture = delivery::tests::Capture::default();
    let mut guest = Guest::new();
    let gpu = &mut guest.sys.gpu12;
    capture.run(|| {
        let list = gpu.lists.get_mut(&LIST).unwrap();
        list.creation = delivery::event(Mark::Create, LIST, 5, 0);
        list.accepted_close(LIST, delivery::event(Mark::Close, LIST, 5, POOL));
        for guest in [3, 4] {
            let _call = delivery::call(1, guest, || 123, QUEUE);
            assert!(gpu.enqueue_lists(&[LIST], 0, gpu.back()).unwrap());
        }
        let (first, apart) = gpu.queue.next(false).unwrap();
        let first_id = first.origin();
        gpu.queue.put_back(first, apart);
        let mut ids = vec![];
        while let Some((item, _)) = gpu.queue.next(false) {
            if let Item::Execute(sub) = item {
                ids.push(sub.origin);
            }
        }
        assert_eq!(ids.len(), 2);
        assert_eq!(ids[0], first_id);
        assert_ne!(ids[0], ids[1]);
        gpu.queue.restore(vec![Item::End(0, ids[1])]);
        assert_eq!(gpu.queue.next(false).unwrap().0.origin(), ids[1]);
        let rows = capture.rows();
        let links: Vec<_> = rows.iter().filter(|r| r.mark == Mark::Execute).collect();
        let recording = rows.iter().find(|r| r.mark == Mark::Recording).unwrap();
        assert_eq!(recording.args, [LIST, rows[0].id, rows[1].id]);
        assert_eq!(links.len(), 2);
        assert_ne!(links[0].call, links[1].call);
        for (link, item) in links.into_iter().zip(ids) {
            assert_eq!(link.args, [LIST, recording.args[2], item]);
        }
    });
}

#[test]
fn delivery_preserves_the_producer_when_another_call_notifies_and_two_lists_share_a_batch() {
    let capture = delivery::tests::Capture::default();
    capture.run(|| {
        let wake = producer::Wake::default();
        let mut trace = Trace::default();
        trace.park(&wake, None);
        assert!(wake.armed());
        // The queue owns its Rc recordings. Only the IDs cross threads.
        let [producer, first, second, end] = std::thread::scope(|s| {
            s.spawn(|| {
                capture.run(|| {
                    let mut guest = Guest::new();
                    let gpu = &mut guest.sys.gpu12;
                    const OTHER: u64 = LIST + 0x100;
                    gpu.lists.insert(
                        OTHER,
                        CommandList {
                            allocator: POOL,
                            ..Default::default()
                        },
                    );
                    let producer = {
                        let _call = delivery::call(1, 3, || 123, QUEUE);
                        assert!(gpu.enqueue_lists(&[LIST, OTHER], 0, gpu.back()).unwrap());
                        delivery::current_call()
                    };
                    {
                        let _other = delivery::call(3, 4, || 555, QUEUE);
                        gpu.queue.trace_ready(&wake, 1);
                        wake.ready();
                        wake.ready();
                    }
                    let mut take = || gpu.queue.next(false).unwrap().0;
                    let [
                        Item::Execute(first),
                        Item::Execute(second),
                        Item::End(0, end),
                    ] = [take(), take(), take()]
                    else {
                        panic!("wrong Execute order")
                    };
                    [producer, first.origin, second.origin, end]
                })
            })
            .join()
            .unwrap()
        });
        trace.woke(&wake);
        assert!(!wake.armed());
        drop(delivery::active(first, Mark::Start));
        {
            let _running = delivery::active(first, Mark::Continue);
            delivery::black_delivery_open(1, 2, 100, 110);
        }
        {
            let _running = delivery::active(second, Mark::Start);
            delivery::event(Mark::Turn, 1, 2, 110);
        }
        {
            let _running = delivery::active(end, Mark::Start);
            delivery::black_delivery_submit(1, 2, 200);
        }
        let rows = capture.rows();
        let row = |mark| rows.iter().find(|r| r.mark == mark).unwrap();
        assert_eq!(row(Mark::Item).call, producer);
        assert_ne!(row(Mark::Ready).call, producer);
        assert_eq!(rows.iter().filter(|r| r.mark == Mark::Ready).count(), 1);
        assert_eq!(row(Mark::Wake).args[0], row(Mark::Ready).args[0]);
        assert_eq!(row(Mark::Heads).args, [0, first, 0]);
        assert_eq!(row(Mark::Execute).args, [LIST, 0, first]);
        assert_eq!(row(Mark::Published).args, [end, 2, 0]);
        assert_eq!(row(Mark::Open).item, first);
        assert_eq!(row(Mark::Open).args, [1, 2, 110]);
        assert_eq!(row(Mark::Attempt).args, [1, 2, 100]);
        assert_eq!(row(Mark::Turn).item, second);
        assert_eq!(row(Mark::Submit).item, end);
        assert_eq!(row(Mark::Submit).args, [1, 2, 200]);
    });
}
