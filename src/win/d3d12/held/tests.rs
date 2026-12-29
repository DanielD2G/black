use super::*;
use flight::{Flight, Operation};

const FIRST: u64 = 0x20000;
const SECOND: u64 = 0x21000;
const FENCES: [u64; 3] = [0x30000, 0x31000, 0x32000];
const LIST: u64 = 0x40000;
const POOL: u64 = 0x50000;

/// Two queues, three fences and a closed list.
struct Guest {
    sys: System,
    img: Image,
}

impl Guest {
    fn new() -> Self {
        let img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let g = &mut sys.gpu12;
        for address in [FIRST, SECOND] {
            let queue = Object { address, refs: 1 };
            g.queues.insert(address, (queue, [0; 4]));
        }
        for id in FENCES {
            let fence = Timeline {
                flags: 0,
                refs: 1,
                queued: None,
                progress: directory::Progress::at(0),
                events: Vec::new(),
            };
            g.fences.insert(id, fence);
        }
        let pool = Pool {
            refs: 1,
            ..Default::default()
        };
        g.allocators.insert(POOL, pool);
        let list = CommandList {
            allocator: POOL,
            ..Default::default()
        };
        g.lists.insert(LIST, list);
        g.announce();
        Self { sys, img }
    }

    fn cpu([this, b, c]: [u64; 3]) -> Cpu {
        let mut cpu = Cpu::default();
        [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]] = [this, b, c];
        cpu
    }

    /// The call as a thread makes it that the fast path sent here.
    fn call(&mut self, method: &str, args: [u64; 3]) -> Result<u64> {
        let cpu = Self::cpu(args);
        let name = format!("d3d12.dll!{method}");
        while let Some(job) = self.sys.prepare_graphics(&name, &cpu, &self.img)? {
            if job.run().finish(&mut self.sys)? {
                return Ok(0);
            }
        }
        self.sys.d3d12(method, &cpu, &mut self.img)
    }

    /// Ends the last reference to something that the device made.
    fn release(&mut self, handle: u64) {
        self.sys.gpu12.objects[Device as usize] = Object {
            address: 0x10000,
            refs: 2,
        };
        assert_eq!(self.call("Release", [handle, 0, 0]), Ok(0));
    }

    fn completed(&self) -> [u64; 3] {
        FENCES.map(|id| self.sys.gpu12.fences[&id].progress.current())
    }
}

#[test]
fn orders_after_a_future_signal_run_once_another_queue_brings_it() {
    let mut g = Guest::new();
    let [a, b, c] = FENCES;
    assert_eq!(g.call("QueueWait", [FIRST, a, 2]), Ok(0));
    assert_eq!(g.call("QueueSignal", [FIRST, b, 5]), Ok(0));
    // The other queue waits for the first one, and its signal comes back to it.
    assert_eq!(g.call("QueueWait", [SECOND, b, 5]), Ok(0));
    assert_eq!(g.call("QueueSignal", [SECOND, c, 7]), Ok(0));
    assert_eq!(g.call("QueueWait", [FIRST, c, 7]), Ok(0));
    assert_eq!(g.call("QueueSignal", [FIRST, b, 6]), Ok(0));
    assert_eq!(g.completed(), [0; 3]);
    // An earlier value is not enough.
    assert_eq!(g.call("FenceSignal", [a, 1, 0]), Ok(0));
    assert_eq!(g.completed(), [1, 0, 0]);
    assert_eq!(g.call("FenceSignal", [a, 2, 0]), Ok(0));
    assert_eq!(g.completed(), [2, 6, 7]);
    assert!(g.sys.gpu12.held.is_empty());
    // A wait that a signal already covers holds nothing.
    assert_eq!(g.call("QueueWait", [FIRST, a, 2]), Ok(0));
    assert!(g.sys.gpu12.held.is_empty());
}

#[test]
fn a_wait_that_was_met_stays_met_when_the_processor_takes_the_fence_back() {
    let mut g = Guest::new();
    let [a, b, c] = FENCES;
    assert_eq!(g.call("QueueWait", [FIRST, a, 1]), Ok(0));
    assert_eq!(g.call("QueueSignal", [FIRST, c, 1]), Ok(0));
    assert_eq!(g.call("QueueWait", [FIRST, b, 1]), Ok(0));
    assert_eq!(g.call("QueueWait", [FIRST, a, 8]), Ok(0));
    assert_eq!(g.call("QueueSignal", [FIRST, c, 2]), Ok(0));
    assert_eq!(g.call("FenceSignal", [a, 8, 0]), Ok(0));
    // This one is met as it comes.
    assert_eq!(g.call("QueueWait", [FIRST, a, 7]), Ok(0));
    assert_eq!(g.call("QueueSignal", [FIRST, c, 3]), Ok(0));
    assert_eq!(g.call("FenceSignal", [a, 0, 0]), Ok(0));
    assert_eq!(g.completed(), [0, 0, 1]);
    assert_eq!(g.call("FenceSignal", [b, 1, 0]), Ok(0));
    assert_eq!(g.completed(), [0, 1, 3]);
    assert!(g.sys.gpu12.held.is_empty());
}

#[test]
fn a_held_list_keeps_its_commands_and_leaves_the_other_queue_alone() {
    let mut g = Guest::new();
    let [a, b, c] = FENCES;
    let handles = g.img.gs + 0x400;
    g.img.put64(handles, LIST).unwrap();
    assert_eq!(g.call("QueueWait", [FIRST, a, 1]), Ok(0));
    assert_eq!(g.call("ExecuteCommandLists", [FIRST, 1, handles]), Ok(0));
    assert_eq!(g.call("QueueSignal", [FIRST, b, 1]), Ok(0));
    assert!(g.sys.gpu12.submission.contains(POOL));
    assert!(g.sys.gpu12.lists[&LIST].submitted.is_some());
    // The same list runs now in the other queue, which has nothing to wait for.
    assert_eq!(g.call("ExecuteCommandLists", [SECOND, 1, handles]), Ok(0));
    assert_eq!(g.call("QueueSignal", [SECOND, c, 1]), Ok(0));
    assert_eq!(g.completed(), [0, 0, 1]);
    assert!(g.sys.gpu12.submission.contains(POOL));
    // Its commands belong to those who will still run them.
    g.sys.gpu12.select_list(LIST);
    assert!(g.sys.gpu12.recall_commands().is_err());
    assert_eq!(g.call("QueueSignal", [SECOND, a, 1]), Ok(0));
    assert_eq!(g.completed(), [1, 1, 1]);
    assert!(!g.sys.gpu12.submission.contains(POOL));
    g.sys.gpu12.recall_commands().unwrap();
}

#[test]
fn a_list_that_draws_on_the_target_can_be_held_more_than_once() {
    const BACK: u64 = 0x60000;
    let mut g = Guest::new();
    let [a, b, _] = FENCES;
    let handles = g.img.gs + 0x400;
    g.img.put64(handles, LIST).unwrap();
    let graphics = &mut g.sys.gpu12;
    graphics.objects[Target as usize] = Object {
        address: BACK,
        refs: 1,
    };
    graphics.select_list(LIST);
    graphics.recorded_target = BACK;
    assert_eq!(g.call("QueueWait", [FIRST, a, 1]), Ok(0));
    assert!(!g.sys.gpu12.held.frames());
    for _ in 0..2 {
        assert_eq!(g.call("ExecuteCommandLists", [FIRST, 1, handles]), Ok(0));
        assert!(g.sys.gpu12.held.frames());
    }
    assert_eq!(g.call("QueueSignal", [FIRST, b, 1]), Ok(0));
    assert_eq!(g.call("FenceSignal", [a, 1, 0]), Ok(0));
    assert_eq!(g.completed(), [1, 1, 0]);
    assert!(!g.sys.gpu12.submission.contains(POOL));
}

#[test]
fn threads_submit_through_the_dispatcher_while_a_queue_waits() {
    let mut g = Guest::new();
    let [a, b, _] = FENCES;
    let signal = |g: &mut Guest| {
        let (mut flight, mut r) = (Flight::default(), Recorder::default());
        flight.prepare(&mut r, &mut g.sys, &g.img);
        assert!(g.sys.gpu12.active.is_some());
        let mut cpu = Guest::cpu([FIRST, b, 3]);
        let done = flight.call(&mut cpu, Operation::Signal, &r).is_some();
        g.sys.reclaim12().unwrap();
        done
    };
    g.sys.gpu12.submitter = Some(g.img.tid);
    assert_eq!(g.call("QueueWait", [FIRST, a, 1]), Ok(0));
    assert!(!signal(&mut g));
    assert_eq!(g.completed(), [0; 3]);
    // Nobody can signal a fence that is gone.
    let fence = g.sys.gpu12.fences.remove(&a).unwrap();
    g.sys.release12(&mut g.img).unwrap();
    g.sys.gpu12.fences.insert(a, fence);
    assert!(signal(&mut g));
    assert_eq!(g.completed(), [0, 3, 0]);
}

#[test]
fn a_released_queue_takes_its_orders_with_it() {
    let mut g = Guest::new();
    let [a, b, _] = FENCES;
    let handles = g.img.gs + 0x400;
    g.img.put64(handles, LIST).unwrap();
    assert_eq!(g.call("QueueWait", [FIRST, a, 1]), Ok(0));
    assert_eq!(g.call("ExecuteCommandLists", [FIRST, 1, handles]), Ok(0));
    assert_eq!(g.call("QueueSignal", [FIRST, b, 1]), Ok(0));
    assert_eq!(g.call("ResetAllocator", [POOL, 0, 0]), Ok(0x80004005));
    g.release(FIRST);
    // Nobody will run the list any more.
    assert_eq!(g.call("ResetAllocator", [POOL, 0, 0]), Ok(0));
    assert_eq!(g.call("FenceSignal", [a, 1, 0]), Ok(0));
    assert_eq!(g.completed(), [1, 0, 0]);
}

#[test]
fn a_released_fence_ends_its_waits() {
    let mut g = Guest::new();
    let [a, b, _] = FENCES;
    let events = [(); 2].map(|()| {
        let none = Cpu::default();
        let event = g.sys.synchronize("CreateEventW", &none, &mut g.img);
        event.unwrap()
    });
    // The dispatcher sets one of them and the device the other.
    assert_eq!(g.call("SetEventOnCompletion", [a, 9, events[0]]), Ok(0));
    let signal = g.sys.sync.event_signal(events[1]).unwrap();
    let fence = g.sys.gpu12.fences.get_mut(&a).unwrap();
    assert!(fence.expect(9, signal));
    g.sys.gpu12.expected = 1;
    for value in [1, 2] {
        assert_eq!(g.call("QueueWait", [FIRST, a, 9 + value]), Ok(0));
        assert_eq!(g.call("QueueSignal", [FIRST, b, value]), Ok(0));
    }
    assert_eq!(g.completed(), [0; 3]);
    g.release(a);
    assert!(g.sys.gpu12.held.is_empty());
    assert_eq!(g.sys.gpu12.fences[&b].progress.current(), 2);
    assert_eq!(g.sys.gpu12.expected, 0);
    for event in events {
        let mut cpu = Cpu::default();
        cpu.gpr[1] = event;
        let wait = g.sys.synchronize("WaitForSingleObject", &cpu, &mut g.img);
        assert_eq!(wait, Ok(0));
    }
}
