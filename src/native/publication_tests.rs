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
        assert_eq!(block.bytes, bytes);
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
            memory.as_ptr().cast(),
            size_of_val(memory),
            BASE,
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
