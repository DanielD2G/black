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
