use super::*;
use crate::pe::IMPORTS;

fn worker(code: &[u8], serial: bool) -> Vm<'static> {
    let mut vm = crate::tests::vm(code);
    vm.scheduler.parallel.disabled = serial;
    let argument = vm.image.stack - 256;
    vm.image.put64(argument, 0).unwrap();
    let child = vm
        .new_context(vm.image.entry, argument, 0, 0, false)
        .unwrap();
    vm.scheduler.queue.push_back(child);
    vm.image
        .imports
        .insert(IMPORTS, "kernel32.dll!WaitForSingleObject".into());
    vm.cpu.gpr[1] = HANDLE_BASE + 2;
    vm.cpu.gpr[2] = u32::MAX.into();
    vm
}

#[test]
fn real_and_serial_threads_preserve_memory_steps_and_exit_status() {
    let mut reference = None;
    for serial in [true, false] {
        let mut vm = worker(
            &[
                0xba, 100, 0, 0, 0, // mov edx,100
                0x01, 0x11, 0xff, 0xca, 0x75, 0xfa, // add [rcx],edx; dec edx; jnz
                0xb8, 42, 0, 0, 0, 0xc3,
            ],
            serial,
        );
        assert_eq!(vm.invoke(IMPORTS), Ok(0));
        assert_eq!(vm.image.tid, 1);
        assert_eq!(vm.image.teb, vm.image.gs);
        assert_eq!(vm.image.read64(vm.image.stack - 256), Ok(5050));
        assert_eq!(vm.scheduler.blocked, 0);
        assert_eq!(vm.scheduler.parallel.invocations != 0, !serial);
        assert_eq!(vm.scheduler.last_user_status, 42);
        assert_eq!(
            *reference.get_or_insert((vm.steps, vm.blocks)),
            (vm.steps, vm.blocks)
        );
        assert!(vm.scheduler.queue.is_empty());
        assert!(vm.scheduler.parallel.hosts.borrow().is_empty());
    }
}

#[test]
fn worker_fault_wakes_parked_owner_and_suspended_peer() {
    let mut vm = worker(&[0x0f, 0x0b], false);
    let suspended = vm.new_context(vm.image.entry, 0, 0, 0, true).unwrap();
    vm.scheduler.queue.push_back(suspended);
    let err = vm.invoke(IMPORTS).unwrap_err();
    assert!(err.contains("unhandled guest exception"), "{err}");
    assert_eq!(vm.image.tid, 2);
    assert!(!vm.scheduler.concurrent);
    assert!(vm.scheduler.parallel.hosts.borrow().is_empty());
}

#[test]
fn unaligned_locked_increment_retries_exclusively() {
    let mut vm = worker(&[0xf0, 0x48, 0xff, 0x41, 1, 0xc3], false);
    let p = vm.image.stack - 255;
    vm.image.put64(p, 99).unwrap();
    assert_eq!(vm.invoke(IMPORTS), Ok(0));
    assert_eq!(vm.image.read64(p), Ok(100));
}

#[test]
fn locked_worker_code_write_returns_to_the_world_lock_before_retry() {
    let mut vm = worker(
        &[
            0x90, 0x90, 0x90, 0xb8, 1, 0, 0, 0, // mov eax,1, aligned immediate
            0xf0, 0xff, 0x05, 0xf5, 0xff, 0xff, 0xff, // lock inc dword [rip-11]
            0xc3,
        ],
        false,
    );
    assert_eq!(vm.invoke(IMPORTS), Ok(0));
    assert_eq!(vm.scheduler.last_user_status, 1);
    assert_eq!(vm.image.read64(vm.image.entry + 4).unwrap() as u32, 2);
    assert_eq!(vm.invoke(vm.image.entry), Ok(2));
    assert_eq!(vm.image.read64(vm.image.entry + 4).unwrap() as u32, 3);
}

#[test]
fn cross_page_write_keeps_the_writer_and_unrelated_peer_links() {
    let mut vm = worker(&[0xc3], false);
    let writer = vm.image.entry;
    let target = vm.image.base + 2 * crate::pe::arena::page_size() as u64 + 8;
    let code = vm.pages.publish(&[0xd65f03c0]).unwrap().entry(0);
    let peer = vm.scheduler.queue.back_mut().unwrap();
    let table = peer.table.get_or_insert_with(Dispatch::new);
    for ip in [writer, target] {
        assert!(table.track(&vm.image, ip..ip + 1));
        table.publish(code.link(ip));
    }
    vm.scheduler.concurrent = true;
    vm.cpu.trap = 1;
    vm.cpu.fault_address = target;
    vm.cpu.fault_write = true;
    vm.finish_native(writer, false).unwrap();
    assert_eq!(vm.cpu.dirty, 0);
    let table = vm.scheduler.queue.back().unwrap().table.as_ref().unwrap();
    assert_eq!(table.links[Dispatch::index(writer)].target(), Some(writer));
    assert_eq!(table.links[Dispatch::index(target)].target(), None);
}

#[test]
fn last_worker_parking_interrupts_native_infinite_sleep() {
    let vm = crate::tests::vm(&[0xc3]);
    let parallel = &vm.scheduler.parallel;
    let host = Arc::<Host>::default();
    parallel.hosts.borrow_mut().insert(2, host.clone());
    let active = &vm.sys.sync.active;
    active.store(2, Ordering::Release);
    let mut wait = sync::NativeWait::default();
    wait.prepare(&vm.sys, 2);
    let mut cpu = Cpu::default();
    cpu.gpr[1] = u32::MAX.into();
    host.running
        .store(&raw mut cpu.interrupt, Ordering::Release);
    thread::scope(|s| {
        let sleeper = s.spawn(|| wait.sleep(&cpu, false));
        while active.load(Ordering::Acquire) == 2 && !sleeper.is_finished() {
            thread::yield_now();
        }
        parallel.inactive(active);
        assert_eq!(sleeper.join().unwrap(), None);
    });
    assert_eq!(cpu.interrupt.load(Ordering::Acquire), 1);
    assert_eq!(active.load(Ordering::Acquire), 1);
}

#[test]
fn tso_first_peer_retires_relaxed_code_and_handles_unaligned_access() {
    let mut vm = crate::tests::vm(&[
        0x48, 0x89, 0x11, // mov [rcx],rdx
        0x48, 0x8b, 0x01, // mov rax,[rcx]
        0xc3,
    ]);
    vm.tier2 = None;
    let ip = vm.image.entry;
    let addr = vm.image.stack - 256;
    vm.cpu.gpr[1] = addr;
    vm.cpu.gpr[2] = 42;
    assert_eq!(vm.invoke(ip), Ok(42));
    assert!(vm.cache.contains_key(&ip));
    let _child = vm.new_context(ip, addr, 0, 0, true).unwrap();
    if crate::tso::for_threads(true) != crate::tso::for_threads(false) {
        assert!(vm.cache.is_empty());
        assert_eq!(vm.cache_slots, 0);
        assert!(vm.order.is_empty());
    }
    for offset in 0..8 {
        let value = 0xfedc_ba98_7654_3210 + offset;
        vm.cpu.gpr[1] = addr + offset;
        vm.cpu.gpr[2] = value;
        assert_eq!(vm.invoke(ip), Ok(value));
        assert_eq!(vm.image.read64(addr + offset), Ok(value));
    }
}

#[test]
fn a_nested_callback_lets_the_thread_it_waits_for_run() {
    // The child starts its sum once the comparison has begun, which waits for it.
    let child = [
        0x83, 0x79, 8, 0, 0x74, 0xfa, // cmp dword [rcx+8],0; je
        0xba, 100, 0, 0, 0, // mov edx,100
        0x01, 0x11, 0xff, 0xca, 0x75, 0xfa, // add [rcx],edx; dec edx; jnz
        0xb8, 42, 0, 0, 0, 0xc3,
    ];
    let mut code = child.to_vec();
    code.extend([
        0x48, 0x83, 0xec, 40, // sub rsp,40
        0x48, 0x8b, 0x01, 0xc7, 0, 1, 0, 0, 0, // mov rax,[rcx]; mov dword [rax],1
        0xb9, 2, 0x30, 0, 0, // mov ecx,HANDLE_BASE+2
        0xba, 0xff, 0xff, 0xff, 0xff, // mov edx,INFINITE
        0x48, 0xb8, // mov rax,IMPORTS
    ]);
    code.extend(IMPORTS.to_le_bytes());
    code.extend([
        0xff, 0xd0, // call rax
        0x48, 0x83, 0xc4, 40, // add rsp,40
        0x83, 0xc8, 1, // or eax,1
        0xc3,
    ]);
    let mut vm = worker(&code, false);
    vm.image
        .imports
        .insert(IMPORTS + 16, "msvcrt.dll!bsearch".into());
    let array = vm.image.stack - 512;
    let flag = vm.image.stack - 248;
    for (at, value) in [(flag, 0), (array, flag), (array + 8, flag)] {
        vm.image.put64(at, value).unwrap();
    }
    vm.limit = 1 << 32;
    vm.scheduler.until = 0; // Give every guest thread its own host thread now.
    vm.cpu.gpr[1] = array;
    vm.cpu.gpr[2] = array + 8;
    vm.cpu.gpr[8] = 1;
    vm.cpu.gpr[9] = 8;
    let callback = vm.image.entry + child.len() as u64;
    vm.image.put64(vm.image.stack + 40, callback).unwrap();
    vm.invoke(IMPORTS + 16).unwrap();
    assert_eq!(vm.image.read64(vm.image.stack - 256), Ok(5050));
    assert_eq!((vm.image.tid, vm.depth), (1, 0));
    assert_eq!(vm.scheduler.blocked, 0);
    assert!(vm.scheduler.queue.is_empty());
}

#[test]
fn a_nested_callback_gives_up_its_turn_and_the_world_lock() {
    // The comparison asks for a sum and only gives up its turn until it is there.
    let child = [
        0x83, 0x79, 8, 0, 0x74, 0xfa, // cmp dword [rcx+8],0; je
        0xba, 100, 0, 0, 0, // mov edx,100
        0x01, 0x11, 0xff, 0xca, 0x75, 0xfa, // add [rcx],edx; dec edx; jnz
        0xb8, 42, 0, 0, 0, 0xc3,
    ];
    let mut code = child.to_vec();
    code.extend([
        0x48, 0x83, 0xec, 40, // sub rsp,40
        0x48, 0x8b, 0x01, 0xc7, 0, 1, 0, 0, 0, // mov rax,[rcx]; mov dword [rax],1
        0x48, 0x89, 0x44, 0x24, 32, // mov [rsp+32],rax
        0x48, 0xb8, // mov rax,IMPORTS
    ]);
    code.extend(IMPORTS.to_le_bytes());
    code.extend([
        0x31, 0xc9, 0xff, 0xd0, // xor ecx,ecx; call rax
        0x48, 0x8b, 0x44, 0x24, 32, // mov rax,[rsp+32]
        0x81, 0x78, 0xf8, 0xba, 0x13, 0, 0, // cmp dword [rax-8],5050
        0x75, 0xe4, // jne to the second mov
        0x48, 0x83, 0xc4, 40, // add rsp,40
        0x83, 0xc8, 1, // or eax,1
        0xc3,
    ]);
    for name in ["SwitchToThread", "Sleep"] {
        let mut vm = worker(&code, false);
        vm.image
            .imports
            .insert(IMPORTS, format!("kernel32.dll!{name}").into());
        vm.image
            .imports
            .insert(IMPORTS + 16, "msvcrt.dll!bsearch".into());
        let array = vm.image.stack - 512;
        let flag = vm.image.stack - 248;
        for (at, value) in [(flag, 0), (array, flag), (array + 8, flag)] {
            vm.image.put64(at, value).unwrap();
        }
        vm.limit = 1 << 24;
        vm.scheduler.until = 0; // Give every guest thread its own host thread now.
        vm.cpu.gpr[1] = array;
        vm.cpu.gpr[2] = array + 8;
        vm.cpu.gpr[8] = 1;
        vm.cpu.gpr[9] = 8;
        let callback = vm.image.entry + child.len() as u64;
        vm.image.put64(vm.image.stack + 40, callback).unwrap();
        vm.invoke(IMPORTS + 16).unwrap();
        assert_eq!(vm.image.read64(vm.image.stack - 256), Ok(5050), "{name}");
        assert_eq!((vm.image.tid, vm.depth), (1, 0));
    }
}

#[test]
fn a_nested_callback_blocks_again_without_the_world_lock() {
    // The first wait of a call site goes through the dispatcher and later ones
    // are native. The child signals only after it had the dispatcher itself, so
    // a native wait that kept the world lock would run into its time limit.
    const WAIT: u64 = IMPORTS;
    const SORT: u64 = IMPORTS + 16;
    const SET: u64 = IMPORTS + 32;
    const SLOW: u64 = IMPORTS + 48;
    const ENTER: u64 = IMPORTS + 64;
    const LEAVE: u64 = IMPORTS + 80;
    const TURNS: u32 = 6;
    fn call(code: &mut Vec<u8>, target: u64, ecx: u64, edx: u32) {
        code.extend([0x48, 0xb9]); // mov rcx,imm64
        code.extend(ecx.to_le_bytes());
        code.push(0xba); // mov edx,imm32
        code.extend(edx.to_le_bytes());
        code.extend([0x48, 0xb8]); // mov rax,imm64
        code.extend(target.to_le_bytes());
        code.extend([0xff, 0xd0]); // call rax
    }
    for section in [false, true] {
        let mut vm = crate::tests::vm(&[0xc3]);
        for (at, name) in [
            (WAIT, "WaitForSingleObject"),
            (SET, "SetEvent"),
            (SLOW, "SetErrorMode"),
            (ENTER, "EnterCriticalSection"),
            (LEAVE, "LeaveCriticalSection"),
            (IMPORTS + 96, "CreateEventA"),
            (IMPORTS + 112, "InitializeCriticalSection"),
        ] {
            vm.image.imports.insert(at, format!("kernel32.dll!{name}").into());
        }
        vm.image.imports.insert(SORT, "msvcrt.dll!qsort".into());
        let mut event = || {
            vm.cpu.gpr[1..3].fill(0);
            vm.cpu.gpr[8..10].fill(0);
            vm.invoke(IMPORTS + 96).unwrap()
        };
        let [ask, answer, taken] = [event(), event(), event()];
        let lock = vm.image.stack - 320;
        vm.cpu.gpr[1] = lock;
        vm.invoke(IMPORTS + 112).unwrap();

        // Child: TURNS times wait for a question and answer it slowly. With a
        // section it answers by leaving the one that the callback wants.
        let mut code = vec![0x53, 0x48, 0x83, 0xec, 32, 0xbb]; // push rbx; sub rsp,32; mov ebx,imm32
        code.extend(TURNS.to_le_bytes());
        let top = code.len();
        call(&mut code, WAIT, ask, u32::MAX);
        if section {
            call(&mut code, ENTER, lock, 0);
            call(&mut code, SET, taken, 0);
        }
        for _ in 0..50 {
            call(&mut code, SLOW, 1, 0);
        }
        if section {
            call(&mut code, LEAVE, lock, 0);
        }
        call(&mut code, SET, answer, 0);
        code.extend([0xff, 0xcb, 0x0f, 0x85]); // dec ebx; jnz top
        code.extend((top as i32 - code.len() as i32 - 4).to_le_bytes());
        code.extend([0x48, 0x83, 0xc4, 32, 0x5b, 0xc3]); // add rsp,32; pop rbx; ret

        // Comparison: the array points at the turns left and the failed waits.
        let compare = code.len() as u64;
        code.extend([0x48, 0x83, 0xec, 40]); // sub rsp,40
        code.extend([0x48, 0x8b, 0x01, 0x48, 0x89, 0x44, 0x24, 32]); // mov rax,[rcx]; mov [rsp+32],rax
        code.extend([0xff, 0x08, 0x0f, 0x88]); // dec dword [rax]; js out
        let out = code.len();
        code.extend([0; 4]);
        call(&mut code, SET, ask, 0);
        if section {
            call(&mut code, WAIT, taken, 5000);
            call(&mut code, ENTER, lock, 0);
            call(&mut code, LEAVE, lock, 0);
        }
        call(&mut code, WAIT, answer, 5000);
        code.extend([0x48, 0x8b, 0x4c, 0x24, 32, 0x09, 0x41, 4]); // mov rcx,[rsp+32]; or [rcx+4],eax
        let end = code.len();
        code[out..out + 4].copy_from_slice(&((end - out - 4) as u32).to_le_bytes());
        code.extend([0x31, 0xc0, 0x48, 0x83, 0xc4, 40, 0xc3]); // xor eax,eax; add rsp,40; ret

        let entry = vm.sys.virtual_alloc(&mut vm.image, 0, 0x4000, 0x3000, 0x40).unwrap();
        for (i, chunk) in code.chunks(8).enumerate() {
            let mut word = [0; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            vm.image.put64(entry + i as u64 * 8, u64::from_le_bytes(word)).unwrap();
        }
        let child = vm.new_context(entry, 0, 0, 0, false).unwrap();
        vm.scheduler.queue.push_back(child);
        let array = vm.image.stack - 512;
        let state = vm.image.stack - 248;
        vm.image.put64(state, TURNS.into()).unwrap();
        for i in 0..8 {
            vm.image.put64(array + i * 8, state).unwrap();
        }
        vm.limit = 1 << 32;
        vm.scheduler.until = 0;
        vm.cpu.gpr[1] = array;
        vm.cpu.gpr[2] = 8;
        vm.cpu.gpr[8] = 8;
        vm.cpu.gpr[9] = entry + compare;
        vm.invoke(SORT).unwrap();
        let left = vm.image.read64(state).unwrap();
        assert!((left as i32) < 0, "only some turns ran: {left:#x}");
        assert_eq!(left >> 32, 0, "a wait failed, section={section}");
        assert_eq!((vm.image.tid, vm.depth), (1, 0));
    }
}

/// A machine with a file on disk, open for overlapped reads that end in a port.
struct Disk {
    dir: std::path::PathBuf,
    vm: Vm<'static>,
    file: u64,
    port: u64,
}

impl Drop for Disk {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.dir).unwrap();
    }
}

const READ: u64 = IMPORTS;
const RECEIVE: u64 = IMPORTS + 16;
const SLEEP: u64 = IMPORTS + 32;

impl Disk {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::current_dir()
            .unwrap()
            .join(format!(".black-disk-{}-{id}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("fixture.exe"), b"fixture").unwrap();
        std::fs::write(dir.join("data.bin"), [7; 4096]).unwrap();
        let mut vm = crate::tests::vm(&[0xc3]);
        vm.limit = 1 << 32;
        vm.sys.mount_dll_fixture(&dir);
        for (at, name) in [
            (READ, "ReadFile"),
            (RECEIVE, "GetQueuedCompletionStatus"),
            (SLEEP, "WaitForSingleObject"),
            (IMPORTS + 48, "CreateFileA"),
            (IMPORTS + 64, "CreateIoCompletionPort"),
            (IMPORTS + 80, "CreateEventA"),
        ] {
            vm.image
                .imports
                .insert(at, format!("kernel32.dll!{name}").into());
        }
        let name = vm.image.stack - 512;
        vm.image
            .put64(name, u64::from_le_bytes(*b"data.bin"))
            .unwrap();
        vm.image.put64(name + 8, 0).unwrap();
        let mut disk = Self {
            dir,
            vm,
            file: 0,
            port: 0,
        };
        let overlapped = 0x4000_0000;
        disk.file = disk.call(IMPORTS + 48, &[name, 0x8000_0000, 1, 0, 3, overlapped, 0]);
        disk.port = disk.call(IMPORTS + 64, &[disk.file, 0, 9, 1]);
        assert!(disk.file != u64::MAX && disk.port != 0);
        disk
    }

    fn registers(&mut self, args: &[u64]) -> Cpu {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = self.vm.image.stack;
        for (i, &arg) in args.iter().enumerate() {
            match [1, 2, 8, 9].get(i) {
                Some(&r) => cpu.gpr[r] = arg,
                None => {
                    let at = self.vm.image.stack + 8 * (i as u64 + 1);
                    self.vm.image.put64(at, arg).unwrap();
                }
            }
        }
        cpu
    }

    fn call(&mut self, import: u64, args: &[u64]) -> u64 {
        let cpu = self.registers(args);
        for r in [1, 2, 8, 9] {
            self.vm.cpu.gpr[r] = cpu.gpr[r];
        }
        self.vm.invoke(import).unwrap()
    }

    fn event(&mut self) -> u64 {
        self.call(IMPORTS + 80, &[0, 0, 0, 0])
    }

    /// Where request number `i` lives: its OVERLAPPED, results and data.
    fn request(&self, i: u64) -> u64 {
        self.vm.image.stack - 1024 - 256 * i
    }

    fn submit(&mut self, i: u64) {
        let ov = self.request(i);
        for word in 0..4 {
            self.vm.image.put64(ov + 8 * word, 0).unwrap();
        }
        let cpu = self.registers(&[self.file, ov + 128, 64, 0, ov]);
        let vm = &mut self.vm;
        assert!(vm.sys.submit_read(&mut vm.image, &cpu).unwrap().is_some());
    }

    /// A guest thread that waits for the port, or else for `event`.
    fn waiter(&mut self, tid: u32, event: Option<u64>) {
        let ov = self.request(tid.into());
        let forever = u32::MAX.into();
        let args = match event {
            None => vec![self.port, ov + 32, ov + 40, ov + 48, forever],
            Some(event) => vec![event, forever],
        };
        let cpu = self.registers(&args);
        let vm = &mut self.vm;
        if event.is_none() {
            vm.sys
                .completion_port("GetQueuedCompletionStatus", &cpu, &mut vm.image)
        } else {
            vm.sys
                .synchronize("WaitForSingleObject", &cpu, &mut vm.image)
        }
        .unwrap();
        let host = Arc::<Host>::default();
        let wait = vm.sys.sync.pending.take().unwrap();
        wait.subscribe(&host.parker);
        assert_eq!(wait.directed(), event.is_some());
        vm.scheduler.parallel.hosts.borrow_mut().insert(tid, host);
        vm.scheduler.blocked += 1;
        vm.scheduler.queue.push_back(Box::new(Context {
            tid,
            wait: Some(wait),
            ..Default::default()
        }));
    }

    fn context(&mut self, tid: u32) -> &mut Context {
        let mut queue = self.vm.scheduler.queue.iter_mut();
        queue.find(|ctx| ctx.tid == tid).unwrap()
    }

    /// Carries out one read and delivers it. Returns the threads to wake.
    fn deliver(&mut self, reads: &Reads) -> Vec<u32> {
        assert!(reads.work());
        let mut world = World {
            vm: &mut self.vm,
            slot: Some(Box::new(Context {
                table: Some(Dispatch::new()),
                ..Default::default()
            })),
            result: None,
            last: 1,
            checkpoint: u64::MAX,
            idle_since: None,
            servicing: false,
        };
        let woken = world.deliver().unwrap();
        assert!(world.result.is_none());
        let hosts = self.vm.scheduler.parallel.hosts.borrow();
        let tid = |parker: &Arc<Parker>| {
            let mut hosts = hosts.iter();
            *hosts
                .find(|(_, host)| Arc::ptr_eq(&host.parker, parker))
                .unwrap()
                .0
        };
        woken.iter().map(tid).collect()
    }
}

#[test]
fn a_delivered_read_wakes_only_the_thread_that_waited() {
    let mut disk = Disk::new();
    let event = disk.event();
    disk.submit(0);
    let reads = disk.vm.sys.unserved_reads().unwrap();
    assert!(disk.vm.sys.unserved_reads().is_none());
    for tid in 2..6 {
        disk.waiter(tid, (tid != 4).then_some(event));
    }
    assert_eq!(disk.deliver(&reads), [4]);
    assert_eq!(disk.context(4).ready, Some(1));
    assert_eq!(disk.vm.scheduler.blocked, 3);
    let ov = disk.request(0);
    let image = &disk.vm.image;
    assert_eq!(image.read64(disk.request(4) + 48), Ok(ov));
    assert_eq!(
        [ov, ov + 8, ov + 128, ov + 184].map(|p| image.read64(p).unwrap()),
        [0, 64, 0x0707_0707_0707_0707, 0x0707_0707_0707_0707]
    );
    // The packet has gone, and its reader has not run yet.
    disk.submit(1);
    assert!(disk.deliver(&reads).is_empty());
    assert_eq!(
        disk.call(RECEIVE, &[disk.port, ov + 32, ov + 40, ov + 48, 0]),
        1
    );
}

#[test]
fn a_suspended_thread_finds_its_packet_when_it_resumes() {
    let mut disk = Disk::new();
    let event = disk.event();
    disk.submit(0);
    let reads = disk.vm.sys.unserved_reads().unwrap();
    disk.waiter(2, None);
    disk.waiter(3, Some(event));
    disk.context(2).suspended = 1;
    // Nobody can run, which a thread that is not suspended has to find out.
    assert_eq!(disk.deliver(&reads), [3]);
    let ctx = disk.context(2);
    assert_eq!(ctx.ready, None);
    ctx.suspended = 0;
    let wait = ctx.wait.take().unwrap();
    let vm = &mut disk.vm;
    assert_eq!(vm.sys.poll_wait(&mut vm.image, 2, &wait), Ok(Some(1)));
}

#[test]
fn a_read_nobody_waits_for_wakes_one_thread_at_most() {
    let mut disk = Disk::new();
    let event = disk.event();
    disk.submit(0);
    disk.submit(1);
    let reads = disk.vm.sys.unserved_reads().unwrap();
    for tid in 2..5 {
        disk.waiter(tid, Some(event));
    }
    // Another read can still wake someone.
    assert!(disk.deliver(&reads).is_empty());
    // After the last one, a thread looks whether the program can go on at all.
    assert_eq!(disk.deliver(&reads), [2]);
    // There is no need while one of them runs, or is about to.
    disk.submit(2);
    disk.context(3).ready = Some(0);
    assert!(disk.deliver(&reads).is_empty());
    disk.context(3).ready = None;
    disk.submit(3);
    disk.vm.scheduler.queue.push_back(Box::default());
    assert!(disk.deliver(&reads).is_empty());
}

#[test]
fn a_packet_that_starts_a_callback_calls_the_dispatcher() {
    let mut disk = Disk::new();
    let event = disk.event();
    disk.submit(0);
    let reads = disk.vm.sys.unserved_reads().unwrap();
    disk.waiter(2, Some(event));
    disk.waiter(3, Some(event));
    let vm = &mut disk.vm;
    for (id, handle) in [(1, event), (2, disk.port)] {
        let wait = vm.sys.sync.pool_wait(handle, None).unwrap();
        vm.scheduler.pools.armed.insert(id, wait);
    }
    vm.blocks = 77;
    assert_eq!(disk.deliver(&reads), [2, 3]);
    assert_eq!(disk.vm.scheduler.until, 77);
}

#[test]
fn sleeping_threads_stay_asleep_while_another_reads() {
    const TURNS: u32 = 200;
    const SLEEPERS: u32 = 6;
    fn call(code: &mut Vec<u8>, target: u64, args: &[u64]) {
        for (&arg, load) in args.iter().zip([
            &[0x48, 0xb9][..], // mov rcx,imm64
            &[0x48, 0xba],     // mov rdx,imm64
            &[0x49, 0xb8],     // mov r8,imm64
            &[0x49, 0xb9],     // mov r9,imm64
            &[0x48, 0xb8],     // mov rax,imm64
        ]) {
            code.extend(load);
            code.extend(arg.to_le_bytes());
        }
        if args.len() > 4 {
            code.extend([0x48, 0x89, 0x44, 0x24, 32]); // mov [rsp+32],rax
        }
        code.extend([0x48, 0xb8]); // mov rax,imm64
        code.extend(target.to_le_bytes());
        code.extend([0xff, 0xd0]); // call rax
    }
    let mut disk = Disk::new();
    let event = disk.event();
    let (file, port, ov) = (disk.file, disk.port, disk.request(0));
    for word in 0..16 {
        disk.vm.image.put64(ov + 8 * word, 0).unwrap();
    }
    // The reader waits for each of its reads and counts them.
    let mut code = vec![0x53, 0x56, 0x48, 0x83, 0xec, 56, 0xbb]; // push rbx; push rsi; sub rsp,56; mov ebx,imm32
    code.extend(TURNS.to_le_bytes());
    code.extend([0x31, 0xf6]); // xor esi,esi
    let top = code.len();
    call(&mut code, READ, &[file, ov + 128, 64, 0, ov]);
    let forever = u32::MAX.into();
    call(
        &mut code,
        RECEIVE,
        &[port, ov + 32, ov + 40, ov + 48, forever],
    );
    code.extend([0x01, 0xc6, 0xff, 0xcb, 0x0f, 0x85]); // add esi,eax; dec ebx; jnz top
    code.extend((top as i32 - code.len() as i32 - 4).to_le_bytes());
    code.extend([0x89, 0xf0, 0x48, 0x83, 0xc4, 56, 0x5e, 0x5b, 0xc3]); // mov eax,esi; add rsp,56; pop rsi; pop rbx; ret
    let sleeper = code.len() as u64;
    code.extend([0x48, 0x83, 0xec, 40]); // sub rsp,40
    call(&mut code, SLEEP, &[event, forever]);
    code.extend([0x48, 0x83, 0xc4, 40, 0xc3]); // add rsp,40; ret

    let vm = &mut disk.vm;
    let entry = vm
        .sys
        .virtual_alloc(&mut vm.image, 0, 0x4000, 0x3000, 0x40)
        .unwrap();
    for (i, chunk) in code.chunks(8).enumerate() {
        let mut word = [0; 8];
        word[..chunk.len()].copy_from_slice(chunk);
        vm.image
            .put64(entry + i as u64 * 8, u64::from_le_bytes(word))
            .unwrap();
    }
    for i in 0..=SLEEPERS {
        let start = if i == 0 { entry } else { entry + sleeper };
        let child = vm.new_context(start, 0, 0, 0, false).unwrap();
        vm.scheduler.queue.push_back(child);
    }
    vm.scheduler.until = 0;
    // The main thread waits for the reader, which is the first child.
    assert_eq!(disk.call(SLEEP, &[HANDLE_BASE + 2, forever]), 0);
    let vm = &disk.vm;
    assert_eq!(vm.scheduler.last_user_status, TURNS);
    assert!(
        vm.scheduler.switches < u64::from(TURNS),
        "{}",
        vm.scheduler.switches
    );
    assert!(!vm.sys.pending_file_io());
}

#[cfg(target_os = "macos")]
#[test]
fn a_slow_join_waits_for_native_return_before_reading_the_next_pc() {
    let host = Host::default();
    let word = AtomicU32::new(0);
    thread::scope(|s| {
        for next in 1..=4 {
            let flight = host.flight();
            word.store(0, Ordering::Relaxed);
            host.publish(std::ptr::from_ref(&word).cast_mut());
            let waiter = s.spawn(|| {
                host.interrupt();
                host.join_jit(Instant::now() - PATIENCE);
                host.next.load(Ordering::Relaxed)
            });
            while word.load(Ordering::Acquire) == 0 {
                thread::yield_now();
            }
            thread::sleep(Duration::from_millis(1));
            assert!(!waiter.is_finished());
            host.next.store(next, Ordering::Relaxed);
            host.retire();
            drop(flight);
            assert_eq!(waiter.join().unwrap(), next);
        }
    });
    assert_eq!(host.natives.load(Ordering::Relaxed), 0);
}
