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
                completed: 0,
                queued: None,
                progress: Default::default(),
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
        assert_eq!(gpu.fences[&FENCE].completed, 0);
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
    assert_eq!(g.sys.gpu12.fences[&FENCE].completed, 3);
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
        assert_eq!(g.sys.gpu12.passes("SetEventOnCompletion", &cpu), passes);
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
    gpu.queue.items.push_back(Item::End(0));
    for (value, prior) in [(5, false), (6, true)] {
        let fence = gpu.fences.get_mut(&FENCE).unwrap();
        fence.queued = Some(value);
        gpu.publish_answer("GetCompletedValue", FENCE, 0, &Context::default());
        if prior {
            gpu.groups.prior.owe(FENCE, value);
            gpu.release_prior();
        } else {
            gpu.retire_submission();
        }
        assert_eq!(gpu.fences[&FENCE].completed, value);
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
        assert!(gpu.fences[&FENCE].completed == value && gpu.expected == 0);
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
    assert_eq!(g.sys.gpu12.fences[&FENCE].completed, 0);
    assert_eq!(g.sys.d3d12("QueueSignal", &cpu, &mut g.img), Ok(0));
    assert!(g.sys.gpu12.fences[&FENCE].idle());
    // From here on nobody has to hear about it.
    flight.prepare(&mut r, &mut g.sys, &g.img);
    [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]] = [QUEUE, FENCE, 3];
    assert!(flight.call(&mut cpu, Operation::Signal, &r).is_some());
    g.sys.finish_queue12(&g.img).unwrap();
    assert_eq!(g.sys.gpu12.fences[&FENCE].completed, 3);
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
    gpu12.publish_answer("GetCompletedValue", FENCE, 0, &Context::default());
    let directory = gpu12.directory.clone();
    let mut cpu = g.cpu([FENCE, 0, 0]);
    assert!(directory.completed(&mut cpu).is_some());
    g.gate.show(Context::view(&g.img));
    drop(g.submit(5));
    let device = g.device();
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
            Item::End(10),
            Item::Signal(FENCE, 1),
            Item::End(11),
            Item::End(12),
        ] {
            q.push(item, false);
        }
        q.wait_for(FENCE, 1, true);
        q.push(Item::End(20), true);
        q.push(Item::Signal(FENCE + 1, 2), true);
        q.wait_for(FENCE + 1, 2, false);
        q.push(Item::End(13), false);
        assert!(q.covers(FENCE + 1, 2) && !q.covers(FENCE + 1, 3) && !q.overtaking());
        let mut order = Vec::new();
        while let Some((item, apart)) = q.next(passing) {
            assert_eq!(apart, matches!(item, Item::End(20) | Item::Signal(_, 2)));
            match item {
                Item::End(kind) => order.push(kind),
                Item::Signal(_, value) => order.push(value as u32),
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
    q.push(Item::End(1), false);
    q.push(Item::End(2), true);
    q.push(Item::End(3), true);
    let (item, apart) = q.next(false).unwrap();
    assert!(apart && matches!(item, Item::End(2)) && q.overtaking());
    q.put_back(item, apart);
    assert!(matches!(q.next(false), Some((Item::End(2), true))));
    // Its next list follows, even if graphics opened a pass before it.
    q.apart = true;
    assert!(matches!(q.next(true), Some((Item::End(3), true))));
    q.apart = false;
    assert!(matches!(q.next(false), Some((Item::End(1), false))));
    // It is expected again for a few frames, and only by the queue's own thread.
    assert!(!q.expects_compute());
    q.paced = true;
    assert!(q.expects_compute());
    // Nothing can come before the signal that it waits for.
    q.wait_for(FENCE, 1, true);
    q.push(Item::Signal(FENCE, 2), false);
    assert!(!q.expects_compute() && q.next(false).is_some());
    assert!(q.expects_compute());
    // It gets two calls each time, so graphics need not wait after those.
    q.wait_for(FENCE, 2, true);
    for more in [true, false] {
        assert!(q.expects_compute());
        q.push(Item::End(4), true);
        assert_eq!(q.expects_compute(), more);
    }
    q.wait_for(FENCE, 2, true);
    assert!(!q.expects_compute());
    q.push(Item::Signal(FENCE, 3), false);
    q.ahead.clear();
    assert!(!q.expects_compute() && q.next(false).is_some());
    assert!(q.expects_compute());
    q.counts[1] += RECENT + 1;
    assert!(!q.expects_compute());
}
