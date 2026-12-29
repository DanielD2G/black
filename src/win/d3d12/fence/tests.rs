use super::*;

const DEVICE: u64 = 0x10000;
const QUEUE: u64 = 0x20000;
const A: u64 = 0x30000;
const B: u64 = 0x40000;

struct Guest {
    sys: System,
    img: Image,
}

impl Guest {
    fn new() -> Self {
        let img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let object = |address| Object { address, refs: 1 };
        sys.gpu12.objects[Device as usize] = object(DEVICE);
        sys.gpu12.queues.insert(QUEUE, (object(QUEUE), [0; 4]));
        for handle in [A, B] {
            sys.gpu12.fences.insert(
                handle,
                Timeline {
                    flags: 0,
                    refs: 1,
                    queued: None,
                    progress: directory::Progress::at(0),
                    events: Vec::new(),
                },
            );
        }
        Self { sys, img }
    }

    fn group(&mut self, targets: &[(u64, u64)], flags: u64, event: u64) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[1] = DEVICE;
        cpu.gpr[2] = self.img.gs + 0x400;
        cpu.gpr[8] = self.img.gs + 0x440;
        cpu.gpr[9] = targets.len() as u64;
        cpu.gpr[4] = self.img.stack;
        self.img.put64(cpu.gpr[4] + 40, flags).unwrap();
        self.img.put64(cpu.gpr[4] + 48, event).unwrap();
        for (i, &(handle, value)) in targets.iter().enumerate() {
            self.img.put64(cpu.gpr[2] + 8 * i as u64, handle).unwrap();
            self.img.put64(cpu.gpr[8] + 8 * i as u64, value).unwrap();
        }
        self.sys
            .d3d12("SetEventOnMultipleFenceCompletion", &cpu, &mut self.img)
            .unwrap()
    }

    fn call(&mut self, method: &str, handle: u64, b: u64, c: u64) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[1] = handle;
        cpu.gpr[2] = b;
        cpu.gpr[8] = c;
        self.sys.d3d12(method, &cpu, &mut self.img).unwrap()
    }

    fn park(&mut self) -> sync::Wait {
        let wait = self.sys.sync.pending.take().unwrap();
        assert!(!wait.alertable && !wait.retry_import() && wait.until.is_none());
        assert_eq!(self.poll(&wait), None);
        wait
    }

    fn poll(&mut self, wait: &sync::Wait) -> Option<u64> {
        let tid = self.img.tid;
        self.sys.poll_wait(&mut self.img, tid, wait).unwrap()
    }
}

#[test]
fn fence_group_waits_latch_each_threshold_and_wake_once() {
    let mut g = Guest::new();
    assert_eq!(g.group(&[(A, 3), (B, 7), (A, 5)], 0, 0), 0);
    let all = g.park();
    assert_eq!(g.group(&[(A, 5), (A, 3), (B, 9)], 1, 0), 0);
    let any = g.park();
    assert_eq!(g.call("FenceSignal", A, 2, 0), 0);
    assert!(!g.sys.sync.wake);
    assert_eq!(g.poll(&any), None);
    assert_eq!(g.call("QueueSignal", QUEUE, A, 3), 0);
    assert!(std::mem::take(&mut g.sys.sync.wake));
    assert_eq!(g.poll(&any), Some(0));
    assert_eq!(g.poll(&all), None);
    assert_eq!(g.call("FenceSignal", A, 5, 0), 0);
    assert_eq!(g.call("FenceSignal", A, 1, 0), 0);
    assert!(!g.sys.sync.wake);
    assert_eq!(g.poll(&all), None);
    assert_eq!(g.call("QueueSignal", QUEUE, B, 7), 0);
    assert!(std::mem::take(&mut g.sys.sync.wake));
    assert_eq!(g.poll(&all), Some(0));
    assert_eq!(g.call("FenceSignal", B, 9, 0), 0);
    assert!(!g.sys.sync.wake);
    assert!(g.sys.gpu12.fences.values().all(|f| f.events.is_empty()));
}

#[test]
fn fence_group_skips_ready_targets_and_deferred_signals_skip_stale_waits() {
    let mut g = Guest::new();
    assert_eq!(g.call("FenceSignal", A, 2, 0), 0);
    assert_eq!(g.group(&[(A, 2), (B, 1)], 1, 0), 0);
    assert_eq!(g.group(&[(A, 2), (B, 0)], 0, 0), 0);
    assert!(g.sys.sync.pending.is_none());
    assert_eq!(g.group(&[(A, 2), (B, 1)], 0, 0), 0);
    let all = g.park();
    assert!(g.sys.gpu12.fences[&A].events.is_empty());
    assert_eq!(g.group(&[(A, 3), (B, 1)], 1, 0), 0);
    let any = g.park();
    assert!(!g.sys.gpu12.fences.get_mut(&A).unwrap().defer(4));
    assert_eq!(g.call("FenceSignal", B, 1, 0), 0);
    assert_eq!(g.poll(&any), Some(0));
    assert_eq!(g.poll(&all), Some(0));
    let a = g.sys.gpu12.fences.get_mut(&A).unwrap();
    assert!(a.defer(4));
    assert_eq!(a.queued, Some(4));
    assert!(a.events.is_empty());
}

#[test]
fn fence_single_wait_and_event_can_share_a_future_signal() {
    let mut g = Guest::new();
    let threshold = 1_u64 << 40;
    let mut cpu = Cpu::default();
    let event = g.sys.synchronize("CreateEventW", &cpu, &mut g.img).unwrap();
    assert_ne!(event, 0);
    assert_eq!(g.group(&[(A, threshold), (B, 2)], 1, event), 0);
    assert!(g.sys.sync.pending.is_none());
    assert_eq!(g.call("SetEventOnCompletion", A, threshold, 0), 0);
    let single = g.park();
    cpu.gpr[1] = event;
    assert_eq!(
        g.sys
            .synchronize("WaitForSingleObject", &cpu, &mut g.img)
            .unwrap(),
        0x102
    );
    assert_eq!(g.call("QueueSignal", QUEUE, A, threshold), 0);
    assert_eq!(g.poll(&single), Some(0));
    assert_eq!(
        g.sys
            .synchronize("WaitForSingleObject", &cpu, &mut g.img)
            .unwrap(),
        0
    );
    assert_eq!(g.call("FenceSignal", B, 2, 0), 0);
    assert_eq!(
        g.sys
            .synchronize("WaitForSingleObject", &cpu, &mut g.img)
            .unwrap(),
        0x102
    );
    assert_eq!(g.call("SetEventOnCompletion", A, threshold, 0), 0);
    assert!(g.sys.sync.pending.is_none());
    g.sys.sync.close(event);
}

#[test]
fn fence_group_rejects_errors_before_arming_or_parking() {
    let mut g = Guest::new();
    for status in [
        g.group(&[], 0, 0),
        g.group(&[(A, 1)], 2, 0),
        g.group(&[(A, 1)], 0, u64::MAX),
        g.group(&[(A, 1), (0, 2)], 0, 0),
    ] {
        assert_eq!(status, dxgi::INVALID_ARG);
    }
    let f = g.sys.gpu12.fences.get_mut(&B).unwrap();
    for _ in 0..4096 {
        assert!(f.notify(2, 1, &mut g.sys.sync));
    }
    assert_eq!(g.group(&[(A, 1), (B, 2)], 0, 0), 0x8007000e);
    assert_eq!(g.call("SetEventOnCompletion", B, 2, 0), 0x8007000e);
    assert!(g.sys.gpu12.fences[&A].events.is_empty());
    assert!(g.sys.sync.pending.is_none());
}

#[test]
fn fence_group_only_drains_queued_members_after_validation() -> Result<()> {
    let mut guest = Guest::new();
    guest.sys.gpu12.fences.get_mut(&A).unwrap().queued = Some(7);
    let mut cpu = Cpu::default();
    cpu.gpr[1] = DEVICE;
    cpu.gpr[2] = guest.img.gs + 0x400;
    cpu.gpr[8] = guest.img.gs + 0x440;
    cpu.gpr[9] = 1;
    cpu.gpr[4] = guest.img.stack;
    guest.img.put64(cpu.gpr[4] + 40, 0)?;
    guest.img.put64(cpu.gpr[4] + 48, 0)?;
    guest.img.put64(cpu.gpr[8], 7)?;
    guest.img.put64(cpu.gpr[2], B)?;
    assert!(!guest.sys.wait_for_group(&cpu, &guest.img)?);
    guest.img.put64(cpu.gpr[2], A)?;
    assert!(guest.sys.wait_for_group(&cpu, &guest.img)?);
    cpu.gpr[9] = 2;
    guest.img.put64(cpu.gpr[2] + 8, 0)?;
    assert!(!guest.sys.wait_for_group(&cpu, &guest.img)?);
    assert_eq!(guest.sys.gpu12.fences[&A].queued, Some(7));
    Ok(())
}

#[test]
fn a_thread_signals_by_itself_until_someone_needs_to_hear() {
    let mut g = Guest::new();
    g.sys.gpu12.enroll_fence(A);
    let directory = g.sys.gpu12.directory.clone();
    let alone = |value| {
        let mut cpu = Cpu::default();
        [cpu.gpr[1], cpu.gpr[2]] = [A, value];
        let answer = directory.signal(&mut cpu).map(|()| cpu.gpr[0]);
        let mut cpu = Cpu::default();
        cpu.gpr[1] = A;
        let read = directory.completed(&mut cpu).map(|()| cpu.gpr[0]);
        assert!(answer.is_none() || (answer, read) == (Some(0), Some(value)));
        answer.is_some()
    };
    // The processor can take a value back as well.
    assert!(alone(5) && alone(2) && alone(4));
    assert_eq!(g.call("GetCompletedValue", A, 0, 0), 4);

    // One that waits hears the signal from the dispatcher.
    assert_eq!(g.call("SetEventOnCompletion", A, 6, 0), 0);
    let wait = g.park();
    assert!(!alone(6));
    assert_eq!(g.call("FenceSignal", A, 6, 0), 0);
    assert_eq!(g.poll(&wait), Some(0));
    assert!(alone(7));
    // What is reached already leaves nobody waiting.
    assert_eq!(g.call("SetEventOnCompletion", A, 7, 0), 0);
    assert!(g.sys.sync.pending.is_none());
    assert!(alone(8));
    let event = g
        .sys
        .synchronize("CreateEventW", &Cpu::default(), &mut g.img)
        .unwrap();
    assert_eq!(g.group(&[(A, 9), (B, 1)], 1, event), 0);
    assert!(!alone(9));
    assert_eq!(g.call("FenceSignal", A, 9, 0), 0);
    assert!(alone(10));

    // A queue that waits for it goes on with the signal.
    assert_eq!(g.call("QueueWait", QUEUE, A, 11), 0);
    assert!(!alone(11));
    assert_eq!(g.call("FenceSignal", A, 11, 0), 0);
    assert!(g.sys.gpu12.held.is_empty());
    assert!(alone(12));
    // One that signals it has its order.
    assert_eq!(g.call("QueueSignal", QUEUE, A, 13), 0);
    assert!(!alone(14));
    assert_eq!(g.call("GetCompletedValue", A, 0, 0), 13);
    assert_eq!(g.call("FenceSignal", A, 14, 0), 0);
    assert!(alone(15));
    // Also while the device still has work before that order.
    g.sys.gpu12.pending = true;
    assert!(g.sys.gpu12.queue_signal(A, 17));
    assert!(!alone(3));
    let mut cpu = Cpu::default();
    cpu.gpr[1] = A;
    assert!(directory.completed(&mut cpu).is_none());
    g.sys.gpu12.pending = false;
    g.sys.gpu12.fences.get_mut(&A).unwrap().queued = None;
    assert_eq!(g.call("FenceSignal", A, 17, 0), 0);
    assert!(alone(18));

    g.sys.lose12();
    assert!(!alone(16));
    let removed = g.call("FenceSignal", A, 16, 0);
    assert_eq!(removed, dxgi::DEVICE_REMOVED);
    assert_eq!(g.call("GetCompletedValue", A, 0, 0), u64::MAX);
}
