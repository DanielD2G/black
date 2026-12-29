use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::sync_channel;

const BASE: u64 = 0x140000000;
const IP: u64 = 0x180001000;
const SLOTS: usize = 8192;
const STRIDE: usize = 32;

const PUBLISH: &[u8] = &[
    0x48, 0x89, 0x07, // mov [rdi], rax
    0x0f, 0xae, 0xf8, // sfence
    0x48, 0x89, 0x8f, 0x80, 0, 0, 0, // mov [rdi + 128], rcx
];
const ACQUIRE: &[u8] = &[
    0x48, 0x8b, 0x8f, 0x80, 0, 0, 0, // mov rcx, [rdi + 128]
    0x0f, 0xae, 0xe8, // lfence
    0x48, 0x8b, 0x07, // mov rax, [rdi]
];

struct Kernel {
    code: Native,
    table: Box<Dispatch>,
    cpu: Cpu,
}

impl Kernel {
    fn new(bytes: &[u8]) -> Self {
        let mut table = Dispatch::new();
        let block = crate::arm::translate(
            IP,
            bytes,
            false,
            &mut Pages::new(),
            &mut table,
            &Default::default(),
        )
        .unwrap()
        .next()
        .unwrap()
        .1;
        assert_eq!(&*block.bytes, bytes);
        assert_eq!(block.count, 3);
        Self {
            code: block.code,
            table,
            cpu: Cpu::default(),
        }
    }

    fn run(&mut self, memory: &[AtomicU64], slot: usize, method: u64, entry: u64) -> (u64, u64) {
        self.cpu.gpr[0] = method;
        self.cpu.gpr[1] = entry;
        self.cpu.gpr[7] = BASE + (slot * STRIDE * 8) as u64;
        self.cpu.remaining = 1;
        // Only the two naturally aligned 64-bit fields are shared. Each lane owns its JIT and CPU.
        let next = Native::enter(
            self.code.ptr.as_ptr() as usize,
            &mut self.cpu,
            memory
                .as_ptr()
                .cast_mut()
                .cast::<u8>()
                .wrapping_sub(BASE as usize),
            &*self.table,
        );
        assert_eq!(self.cpu.trap, 0);
        assert_eq!(next, IP + PUBLISH.len() as u64);
        (self.cpu.gpr[0], self.cpu.gpr[1])
    }
}

fn pointers(i: usize) -> (u64, u64) {
    (0x140002000 + i as u64 * 16, 0x180003000 + i as u64 * 32)
}

#[test]
fn delegate_entry_acquires_published_method_on_two_arm64_threads() {
    let memory = (0..STRIDE * SLOTS)
        .map(|_| AtomicU64::new(0))
        .collect::<Vec<_>>();
    let mut reader = Kernel::new(ACQUIRE);
    let read = |reader: &mut Kernel, i| reader.run(&memory, i, !0, !0);
    let valid = |i, pair: (u64, u64)| {
        let (target, invoke) = pointers(i);
        pair == (0, 0) || pair == (target, 0) || pair == (target, invoke)
    };
    memory[16].store(pointers(0).1, Ordering::Relaxed);
    assert!(!valid(0, read(&mut reader, 0)));
    memory[16].store(0, Ordering::Relaxed);
    assert_eq!(read(&mut reader, 0), (0, 0));
    let (start, ready) = sync_channel(0);
    std::thread::scope(|scope| {
        let cells = &memory;
        let publisher = scope.spawn(move || {
            let mut writer = Kernel::new(PUBLISH);
            start.send(()).unwrap();
            for i in 0..SLOTS {
                let (method, invoke) = pointers(i);
                writer.run(cells, i, method, invoke);
            }
        });
        ready.recv().unwrap();
        for i in (0..SLOTS).rev() {
            let pair = read(&mut reader, i);
            assert!(valid(i, pair), "slot {i} observed {pair:x?}");
        }
        publisher.join().unwrap();
    });
    for i in 0..SLOTS {
        assert_eq!(read(&mut reader, i), pointers(i));
    }
}

#[test]
fn interrupt_preserves_remaining_budget_and_the_selected_branch() {
    for (code, rcx, delta, count) in [
        (&[0xeb, 0xfe][..], 0, 0, 1),
        (&[0xff, 0xc9, 0x75, 0xfc], 2, 0, 2),
        (&[0xff, 0xc9, 0x75, 0xfc], 1, 4, 2),
        (&[0xff, 0xc9, 0x75, 0x02], 2, 6, 2),
        (&[0xff, 0xc9, 0x75, 0x02], 1, 4, 2),
    ] {
        let mut vm = crate::tests::vm(code);
        let mut pages = Pages::new();
        let mut table = Dispatch::new();
        let body =
            crate::arm::translate(IP, code, false, &mut pages, &mut table, &Default::default())
                .unwrap()
                .next()
                .unwrap()
                .1
                .code;
        table.publish(body.link(IP));
        table.publish(body.link(IP + delta));
        let cpu = &mut vm.cpu;
        cpu.gpr[1] = rcx;
        cpu.remaining = 100;
        cpu.interrupt.store(2, Ordering::Release);
        let call = table.prepare(IP, cpu, &mut vm.image);
        assert_eq!(unsafe { call.run() }, IP + delta);
        assert_eq!((cpu.remaining, cpu.steps, cpu.trap), (99, count, 0));
        assert_eq!((cpu.fault, cpu.fault_address, cpu.completed), (0, 0, 0));
    }
}

#[test]
fn publishing_on_a_live_page_keeps_old_links_executable_until_interrupt() {
    let mut pages = Pages::new();
    let mut vm = crate::tests::vm(&[0xeb, 0xfe]);
    let mut table = Dispatch::new();
    let body = crate::arm::translate(
        IP,
        &[0xeb, 0xfe],
        false,
        &mut pages,
        &mut table,
        &Default::default(),
    )
    .unwrap()
    .next()
    .unwrap()
    .1
    .code;
    table.publish(body.link(IP));
    pages.share();
    assert!(pages.is_shared());
    let budget = 1 << 34;
    let mut cpu = Cpu {
        remaining: budget,
        ..Default::default()
    };
    let call = table.prepare(IP, &mut cpu, &mut vm.image);
    // The owner keeps all mappings, guest memory, CPU and dispatch pinned
    // until join. Only the generated code accesses Cpu except for interrupt.
    struct Worker(Invocation);
    unsafe impl Send for Worker {}
    impl Worker {
        fn run(self) -> u64 {
            unsafe { self.0.run() }
        }
    }
    let interrupt = call.interrupt();
    let worker = Worker(call);
    let next = std::thread::scope(|scope| {
        let thread = scope.spawn(move || worker.run());
        for _ in 0..256 {
            pages.publish(&[0xd65f03c0]).unwrap();
        }
        assert_eq!(pages.mappings, 1);
        drop(body);
        // Move to a different page and release the final owner of the first.
        pages.publish(&vec![0xd65f03c0; pages.unit() / 4]).unwrap();
        assert_eq!(pages.active_bytes(), 2 * pages.unit());
        unsafe { (*interrupt).store(1, Ordering::Release) };
        thread.join().unwrap()
    });
    assert_eq!(next, IP);
    assert!((1..budget).contains(&cpu.steps));
    assert_eq!(cpu.steps + cpu.remaining, budget);
}

#[test]
fn contended_guest_xadd_returns_each_ticket_with_its_own_flags() {
    const LANES: usize = 4;
    const N: usize = 4096;
    let memory = [const { AtomicU64::new(0) }; 64];
    let start = std::sync::Barrier::new(LANES);
    let lane = || {
        let mut table = Dispatch::new();
        let code = crate::arm::translate(
            IP,
            &[0xf0, 0x48, 0x0f, 0xc1, 0x07],
            false,
            &mut Pages::new(),
            &mut table,
            &Default::default(),
        )
        .unwrap()
        .next()
        .unwrap()
        .1
        .code;
        let mut cpu = Cpu {
            concurrent: 1,
            ..Default::default()
        };
        cpu.gpr[7] = BASE;
        let mut tickets = Vec::with_capacity(N);
        start.wait();
        for _ in 0..N {
            cpu.remaining = 1;
            cpu.gpr[0] = 1;
            let next = Native::enter(
                code.ptr.as_ptr() as usize,
                &mut cpu,
                memory
                    .as_ptr()
                    .cast_mut()
                    .cast::<u8>()
                    .wrapping_sub(BASE as usize),
                &*table,
            );
            let old = cpu.gpr[0];
            assert_eq!((next, cpu.trap, cpu.remaining), (IP + 5, 0, 0));
            let parity = u64::from(((old + 1) as u8).count_ones().is_multiple_of(2));
            let aux = u64::from(old & 15 == 15);
            assert_eq!(cpu.flags() & 0x8d5, parity << 2 | aux << 4);
            tickets.push(old);
        }
        tickets
    };
    let mut tickets = std::thread::scope(|s| {
        let handles: Vec<_> = (0..LANES).map(|_| s.spawn(lane)).collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect::<Vec<_>>()
    });
    tickets.sort_unstable();
    assert!(tickets.into_iter().eq(0..(N * LANES) as u64));
    assert_eq!(memory[0].load(Ordering::Relaxed), (N * LANES) as u64);
}

#[test]
fn split_publications_share_a_page_from_both_ends() {
    let mut pages = Pages::new();
    let plain = pages.publish(&[1, 2, 3]).unwrap();
    let mut split = |hot: usize, cold: usize| {
        let mut far = 0;
        let (code, words) = pages
            .publish_split(hot, cold, 32 << 10, |gap| {
                far = gap;
                (0..(hot + cold) as u32).collect()
            })
            .unwrap();
        let read = |i: usize| unsafe { (code.address(i) as *const u32).read() };
        assert_eq!(words.len(), hot + cold);
        assert!((0..hot + cold).all(|i| read(i) == i as u32 && read(i) == words[i]));
        let [a, b] = code.spans();
        assert_eq!((a.len(), b.len()), (hot * 4, cold * 4));
        assert_eq!((b.start - a.end) / 4, far);
        assert!(b.end - a.start <= 32 << 10 || hot + cold > 8 << 10);
        (code, a, b)
    };
    let (mut first, a, b) = split(5, 6);
    let (_second, c, d) = split(7, 3);
    // Hot parts follow each other, and cold ones grow towards them.
    assert_eq!(a.start, plain.address(0) + 16);
    assert_eq!(c.start, a.start + 32);
    assert_eq!(b.start - 16, d.start);
    first.patch_words(3, &[77, 78]).unwrap();
    first.patch_words(9, &[79, 80]).unwrap();
    let words: Vec<_> = (0..11)
        .map(|i| unsafe { (first.address(i) as *const u32).read() })
        .collect();
    assert_eq!(words, [0, 1, 2, 77, 78, 5, 6, 7, 8, 79, 80]);
    // Fill the page to its last word, then ask for more than its ends reach.
    let (_rest, e, _) = split((d.start - c.end) / 4 - 9, 4);
    assert!(e.start > c.start && e.end < d.start);
    let (_large, f, g) = split(8000, 9000);
    assert_eq!(f.end, g.start);
    let (_next, h, _) = split(4, 4);
    assert!(h.start < f.start || h.start >= g.end);
}
