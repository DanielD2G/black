use super::*;
use crate::pe::IMPORTS;

const YIELD: u64 = IMPORTS;
const SORT: u64 = IMPORTS + 16;
const WAIT: u64 = IMPORTS + 32;
const FUNCTIONS: usize = 64;
const THREADS: u64 = 4;
const ROUNDS: u32 = 64;
/// A thread has this much for its state, and a page of code that it rewrites.
const STATE: u64 = 0x1000;

#[derive(Default)]
struct Asm(Vec<u8>);

impl Asm {
    fn put(&mut self, bytes: &[u8]) -> &mut Self {
        self.0.extend(bytes);
        self
    }
    fn imm(&mut self, value: u32) -> &mut Self {
        self.put(&value.to_le_bytes())
    }
    /// The opcode takes a distance of 32 bits to `target`.
    fn near(&mut self, op: &[u8], target: usize) -> &mut Self {
        self.put(op);
        self.imm((target as i64 - self.0.len() as i64 - 4) as u32)
    }
    fn import(&mut self, at: u64) -> &mut Self {
        self.put(&[0x48, 0xb8]).put(&at.to_le_bytes()); // mov rax,at
        self.put(&[0xff, 0xd0]) // call rax
    }
}

/// Returns the code and where its worker and its main function start.
fn program(iterations: u32) -> (Vec<u8>, usize, usize) {
    let mut a = Asm::default();
    let mut functions: Vec<usize> = Vec::new();
    for i in 0..FUNCTIONS {
        let k = (i as u32).wrapping_mul(0x9e37_79b9) | 1;
        let start = a.0.len();
        match i % 6 {
            0 => a.put(&[0x48, 0x05]).imm(k >> 1),  // add rax,k
            1 => a.put(&[0x48, 0x69, 0xc0]).imm(k), // imul rax,rax,k
            2 => a
                .put(&[0x3c, i as u8, 0x72, 7]) // cmp al,i; jb over
                .put(&[0x48, 0x2d])
                .imm(k >> 1) // sub rax,k
                .put(&[0xc3])
                .put(&[0x48, 0x35])
                .imm(k), // xor rax,k
            3 => a
                .put(&[0x50]) // push rax
                .near(&[0xe8], functions[i - 1]) // call
                .put(&[0x59, 0x48, 0x01, 0xc8]), // pop rcx; add rax,rcx
            4 => a.put(&[0xf0, 0x48, 0x01, 0x43, 0x40, 0x48, 0xd1, 0xc0]), // lock add [rbx+64],rax; rol rax,1
            _ => a
                .put(&[0xb9, 5, 0, 0, 0]) // mov ecx,5
                .put(&[0x48, 0x8d, 0x44, 0x08, 3]) // lea rax,[rax+rcx+3]
                .put(&[0xff, 0xc9, 0x75, 0xf7]), // dec ecx; jnz lea
        };
        a.put(&[0xc3]);
        functions.push(start);
    }
    // The comparison gives up its turn, with a native call in the middle.
    let compare = a.0.len();
    a.put(&[0x56, 0x57, 0x48, 0x83, 0xec, 40]); // push rsi; push rdi; sub rsp,40
    a.put(&[0x48, 0x89, 0xce, 0x48, 0x89, 0xd7]); // mov rsi,rcx; mov rdi,rdx
    a.import(YIELD);
    a.put(&[0x31, 0xc0, 0x31, 0xc9]); // xor eax,eax; xor ecx,ecx
    a.put(&[0x48, 0x8b, 0x16, 0x48, 0x3b, 0x17]); // mov rdx,[rsi]; cmp rdx,[rdi]
    a.put(&[0x0f, 0x97, 0xc0, 0x0f, 0x92, 0xc1, 0x29, 0xc8]); // seta al; setb cl; sub eax,ecx
    a.put(&[0x48, 0x83, 0xc4, 40, 0x5f, 0x5e, 0xc3]); // add rsp,40; pop rdi; pop rsi; ret

    let worker = a.0.len();
    a.put(&[0x53, 0x41, 0x54, 0x41, 0x55, 0x48, 0x83, 0xec, 48]); // push rbx,r12,r13; sub rsp,48
    a.put(&[0x48, 0x89, 0xcb, 0x41, 0xbc]).imm(iterations); // mov rbx,rcx; mov r12d,n
    a.put(&[0x48, 0x89, 0xc8]); // mov rax,rcx
    a.put(&[0x25]).imm(0xf000); // and eax,0xf000
    let top = a.0.len();
    for i in 0..FUNCTIONS {
        a.near(&[0xe8], functions[i * 29 % FUNCTIONS]);
    }
    // One of them through a register: lea rcx,first; and eax's bits pick `add` or `imul`.
    a.put(&[0x49, 0x89, 0xc5, 0x41, 0x83, 0xe5, 1]); // mov r13,rax; and r13d,1
    a.near(&[0x48, 0x8d, 0x0d], functions[0]); // lea rcx,f0
    a.put(&[0x4d, 0x6b, 0xed, (functions[1] - functions[0]) as u8]); // imul r13,r13,size
    a.put(&[0x4c, 0x01, 0xe9, 0xff, 0xd1]); // add rcx,r13; call rcx
    // Rewrite `mov eax,imm; ret` in the page of this thread, and call it.
    a.put(&[0x4c, 0x8b, 0x6b, 8, 0x48, 0x89, 0x43, 16]); // mov r13,[rbx+8]; mov [rbx+16],rax
    a.put(&[0x41, 0x89, 0x45, 1, 0x41, 0xff, 0xd5]); // mov [r13+1],eax; call r13
    a.put(&[0x48, 0x33, 0x43, 16, 0x48, 0x89, 0x43, 16]); // xor rax,[rbx+16]; mov [rbx+16],rax
    a.put(&[0x41, 0xf6, 0xc4, 7, 0x0f, 0x85]); // test r12b,7; jnz next
    let skip = a.0.len();
    a.imm(0);
    // Sort eight words that depend on what came before.
    a.put(&[0xb9, 8, 0, 0, 0]); // mov ecx,8
    a.put(&[0x48, 0x69, 0xc0]).imm(0x5bd1_e995); // imul rax,rax,k
    a.put(&[0x48, 0xd3, 0xc8, 0x48, 0x89, 0x44, 0xcb, 120]); // ror rax,cl; mov [rbx+rcx*8+120],rax
    a.put(&[0xff, 0xc9, 0x75, 0xee]); // dec ecx; jnz imul
    a.put(&[0x48, 0x8d, 0x8b]).imm(128); // lea rcx,[rbx+128]
    a.put(&[0xba, 8, 0, 0, 0, 0x41, 0xb8, 8, 0, 0, 0]); // mov edx,8; mov r8d,8
    a.near(&[0x4c, 0x8d, 0x0d], compare); // lea r9,compare
    a.import(SORT);
    a.put(&[0x48, 0x8b, 0x43, 16, 0x48, 0x33, 0x83]).imm(128); // mov rax,[rbx+16]; xor rax,[rbx+128]
    let next = a.0.len();
    a.0[skip..skip + 4].copy_from_slice(&((next - skip - 4) as u32).to_le_bytes());
    a.put(&[0x41, 0xff, 0xcc]); // dec r12d
    a.near(&[0x0f, 0x85], top); // jnz top
    a.put(&[0x48, 0x89, 0x43, 24]); // mov [rbx+24],rax
    a.put(&[0x48, 0x83, 0xc4, 48, 0x41, 0x5d, 0x41, 0x5c, 0x5b, 0xc3]);

    let main = a.0.len();
    a.put(&[0x48, 0x83, 0xec, 40]); // sub rsp,40
    a.near(&[0xe8], worker);
    for child in 0..THREADS - 1 {
        a.put(&[0xb9]).imm((HANDLE_BASE + 2 + child) as u32); // mov ecx,handle
        a.put(&[0xba]).imm(u32::MAX); // mov edx,INFINITE
        a.import(WAIT);
    }
    a.put(&[0x48, 0x83, 0xc4, 40, 0xc3]); // add rsp,40; ret
    (a.0, worker, main)
}

struct Outcome {
    registers: [u64; 16],
    memory: Vec<u8>,
    steps: u64,
}

fn run(forgetting: Forgetting, iterations: u32) -> (Vm<'static>, Outcome) {
    let (code, worker, main) = program(iterations);
    let mut vm = crate::tests::vm(&[0xc3]);
    vm.forgetting = forgetting;
    for (at, name) in [
        (YIELD, "kernel32.dll!SwitchToThread"),
        (SORT, "msvcrt.dll!qsort"),
        (WAIT, "kernel32.dll!WaitForSingleObject"),
    ] {
        vm.image.imports.insert(at, name.into());
    }
    let mut allocate = |size, protection| {
        let sys = &mut vm.sys;
        sys.virtual_alloc(&mut vm.image, 0, size, 0x3000, protection)
            .unwrap()
    };
    let entry = allocate(0x4000, 0x40);
    let states = allocate(THREADS * STATE, 4);
    let rewritten = allocate(THREADS * 0x4000, 0x40);
    for (i, chunk) in code.chunks(8).enumerate() {
        let mut word = [0; 8];
        word[..chunk.len()].copy_from_slice(chunk);
        let at = entry + i as u64 * 8;
        vm.image.put64(at, u64::from_le_bytes(word)).unwrap();
    }
    for i in 0..THREADS {
        let page = rewritten + i * 0x4000;
        vm.image.put64(page, 0xc300_0000_00b8).unwrap(); // mov eax,0; ret
        vm.image.put64(states + i * STATE + 8, page).unwrap();
    }
    for i in 1..THREADS {
        let state = states + i * STATE;
        let child = vm.new_context(entry + worker as u64, state, 0, 0, false);
        vm.scheduler.queue.push_back(child.unwrap());
    }
    vm.limit = 1 << 40;
    vm.scheduler.until = 0; // Give every guest thread its own host thread now.
    vm.cpu.gpr[1] = states;
    assert_eq!(vm.invoke(entry + main as u64), Ok(0));
    let mut memory = Vec::new();
    for at in (states..states + THREADS * STATE).step_by(8) {
        memory.extend(vm.image.read64(at).unwrap().to_le_bytes());
    }
    let outcome = Outcome {
        registers: vm.cpu.gpr,
        memory,
        steps: vm.steps,
    };
    (vm, outcome)
}

#[track_caller]
fn same(a: &Outcome, b: &Outcome, what: &str) {
    assert_eq!(a.registers, b.registers, "{what}");
    assert!(a.memory == b.memory, "{what}: other memory");
    assert_eq!(a.steps, b.steps, "{what}");
}

fn at_random(seed: u64) -> Forgetting {
    Forgetting {
        chance: Some(seed),
        ..Forgetting::new(Some(0))
    }
}

#[test]
fn threads_that_forget_their_code_at_any_moment_compute_the_same() {
    let (vm, reference) = run(Forgetting::new(Some(0)), ROUNDS);
    assert_eq!(vm.forgetting.generations, 0);
    for seed in 1..=6 {
        let (vm, outcome) = run(at_random(seed * 0x1234_5678_9abd), ROUNDS);
        same(&reference, &outcome, &format!("seed {seed}"));
        assert!(vm.forgetting.generations > 20, "{}", vm.forgetting.text());
    }
    for limit in [1, 13, 100] {
        let (vm, outcome) = run(Forgetting::new(Some(limit)), ROUNDS);
        same(&reference, &outcome, &format!("limit {limit}"));
        assert!(vm.forgetting.generations > 1, "{}", vm.forgetting.text());
    }
}

#[test]
fn a_full_cache_starts_again_and_returns_its_pages() {
    let (kept, _) = run(Forgetting::new(Some(0)), 40);
    let (mut vm, _) = run(Forgetting::new(Some(40)), 40);
    assert!(kept.cache.len() > 150, "{}", kept.cache.len());
    assert!(vm.cache.len() < 60, "{}", vm.cache.len());
    while vm.forgetting.busy() {
        vm.forgetting.free_some();
    }
    assert_eq!(
        (vm.forgetting.left(), vm.forgetting.retired_bytes()),
        (0, 0)
    );
    assert_eq!(vm.pages.retired_bytes(), 0);
    assert!(vm.pages.active_bytes() < kept.pages.active_bytes());
}

/// The budget after each of these generations, given by their first address.
fn budgets(limit: usize, each: u64, generations: &[u64]) -> Vec<usize> {
    let mut vm = crate::tests::vm(&[0xc3]);
    let page = vm.pages.publish(&[0xd65f03c0]).unwrap();
    vm.share_translations();
    vm.forgetting = Forgetting::new(None);
    vm.forgetting.limit = limit;
    let fill = |&first: &u64| {
        for ip in first..first + each {
            let block = Block {
                mixed: Default::default(),
                code: page.entry(0),
                bytes: Box::new([0xc3]),
                count: 1,
                slots: 1,
            };
            vm.install_block(ip * 16, block);
        }
        vm.forget_blocks();
        assert_eq!(vm.cache.len(), 0);
        vm.forgetting.limit
    };
    generations.iter().map(fill).collect()
}

#[test]
fn the_budget_grows_only_when_the_same_blocks_return() {
    // The last has 600 of the thousand before.
    assert_eq!(budgets(1000, 1000, &[0, 1000, 1400]), [1000, 1000, 2000]);
    assert_eq!(budgets(1000, 1000, &[0, 1000, 2000, 3000, 4000]), [1000; 5]);
}

#[test]
fn the_budget_grows_for_a_round_of_more_blocks_than_it_holds() {
    assert_eq!(
        budgets(1000, 1000, &[0, 1000, 2000, 0]),
        [1000, 1000, 1000, 2000]
    );
}

#[test]
fn a_program_that_needs_more_than_the_most_keeps_its_blocks() {
    assert_eq!(budgets(MOST, 1000, &[0, 1000, 0]), [MOST, MOST, usize::MAX]);
}

/// What the other threads wait for when a full cache goes, and in each turn
/// after that. The tables are as full as those of threads that ran for long.
#[test]
#[ignore = "latency of a stop, run alone in release mode"]
fn latency_of_forgetting_a_full_cache() {
    let mut vm = crate::tests::vm(&[0xc3]);
    vm.share_translations();
    vm.forgetting = Forgetting::new(None);
    let sites = |n: usize| {
        let site = |i: usize| crate::native::FaultSite {
            word: 8 + i * 9,
            ip: i as u64 * 4,
            completed: i as u64,
            stack: 0,
        };
        (0..n).map(site).collect()
    };
    for i in 0..BLOCKS as u64 {
        let ip = 0x1_4000_0000 + i * 23;
        let code = vm.pages.publish(&[0xd503201f; 60]).unwrap();
        let block = Block {
            mixed: Default::default(),
            code: code.entry_with_ip(ip, 0, sites(5), 59),
            bytes: vec![0x90; 22].into(),
            count: 5,
            slots: 1,
        };
        vm.install_block(ip, block);
    }
    for tid in 2..42 {
        let mut table = Dispatch::new();
        for (&ip, block) in vm.cache.iter().skip(tid as usize * 1000).take(30_000) {
            table.publish(block.code.link(ip));
        }
        vm.scheduler.queue.push_back(Box::new(Context {
            table: Some(table),
            tid,
            ..Default::default()
        }));
    }
    let before = vm.pages.active_bytes();
    vm.forget();
    assert_eq!(vm.cache.len(), 0);
    let mut turns = Vec::new();
    let mut returns = 0;
    let began = Instant::now();
    while vm.forgetting.busy() || Pages::pending_returns() {
        let start = Instant::now();
        let budget = &mut vm.forgetting.cleanup;
        if !budget.available(start) {
            std::thread::sleep(PERIOD.saturating_sub(budget.start.unwrap().elapsed()));
            continue;
        }
        returns += usize::from(!vm.forgetting.busy());
        vm.forget();
        turns.push(start.elapsed());
    }
    eprintln!("elapsed={:?} return turns={returns}", began.elapsed());
    let total: Duration = turns.iter().sum();
    turns.sort_unstable();
    eprintln!(
        "forgot {} MiB of code: stop={:?} turns={} total={total:?} median={:?} p99={:?} longest={:?}",
        before >> 20,
        vm.forgetting.longest,
        turns.len(),
        turns[turns.len() / 2],
        turns[turns.len() * 99 / 100],
        turns.last().unwrap(),
    );
    assert_eq!(vm.forgetting.retired_bytes(), 0);
}

#[test]
fn cleanup_shares_time_across_turns_and_does_not_bank_idle_time() {
    let mut budget = Cleanup::default();
    let start = Instant::now();
    assert!(budget.available(start));
    budget.spent += SHARE / 2;
    assert!(budget.available(start + SHARE));
    budget.spent += SHARE / 2;
    for _ in 0..4000 {
        assert!(!budget.available(start + PERIOD - Duration::from_nanos(1)));
    }
    assert!(budget.available(start + PERIOD));
    assert!(budget.available(start + PERIOD * 100));
    budget.spent = SHARE;
    assert!(!budget.available(start + PERIOD * 100 + SHARE));
}

#[test]
fn cleanup_catches_up_with_overlapping_or_large_retirements() {
    let start = Instant::now();
    let mut budget = Cleanup::default();
    assert!(budget.available(start));
    budget.spent = SHARE;
    budget.retired(false, RETIRED_LIMIT - 1);
    assert!(!budget.available(start));
    budget.retired(true, 1);
    assert!(budget.available(start));
    budget.retired(false, RETIRED_LIMIT);
    assert!(budget.available(start));
    budget.spent = SHARE * 10;
    assert!(!budget.available(start));
}

#[test]
fn consecutive_evictions_bound_the_backlog_even_without_idle_turns() {
    let mut vm = crate::tests::vm(&[0xc3]);
    vm.share_translations();
    vm.forgetting = Forgetting::new(Some(1));
    for ip in 1..=32 {
        let page = vm.pages.publish(&[0xd65f03c0]).unwrap();
        vm.install_block(
            ip,
            Block {
                mixed: Default::default(),
                code: page.entry(0),
                bytes: Box::new([0xc3]),
                count: 1,
                slots: 1,
            },
        );
        vm.forget();
        assert_eq!(vm.forgetting.generations, ip);
        assert!(vm.forgetting.left() <= 2);
        assert!(vm.forgetting.pages.len() <= 2);
        if ip > 1 {
            assert!(vm.forgetting.cleanup.catching_up);
        }
    }
    while vm.forgetting.busy() {
        vm.forgetting.free_some();
    }
    assert_eq!(vm.forgetting.retired_bytes(), 0);
}
