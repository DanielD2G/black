use super::*;
use crate::pe::RETURN;

const THREAD_ID: &str = "kernel32.dll!GetCurrentThreadId";
const DYNAMIC: u64 = 0xffff_1000_0000_0020;

fn loop_vm(call: &[u8], target: u64) -> Vm<'static> {
    let mut code = call.to_vec();
    code.extend([0xff, 0xcb, 0x75, (-(call.len() as i8) - 4) as u8, 0xc3]); // dec ebx; jne; ret
    let mut v = crate::tests::vm(&code);
    if target == DYNAMIC {
        v.sys.functions.insert(target, THREAD_ID.into());
    } else {
        v.image.imports.insert(target, THREAD_ID.into());
    }
    let slot = v.image.entry + 128;
    v.image.put64(slot, target).unwrap();
    v.cpu.gpr[3] = 64;
    v.cpu.gpr[6] = slot - 24;
    v
}

#[test]
fn rip_register_and_vtable_calls_chain_to_the_return_block() {
    for (call, target) in [
        (&[0xff, 0x15, 122, 0, 0, 0][..], IMPORTS), // call [rip+122]
        (&[0x48, 0x8b, 0x3d, 121, 0, 0, 0, 0xff, 0xd7], IMPORTS), // mov rdi,[rip+121]; call rdi
        (&[0xff, 0x56, 24], DYNAMIC),               // call [rsi+24]
    ] {
        let mut fast = loop_vm(call, target);
        let mut slow = loop_vm(call, target);
        slow.chain = false;
        assert_eq!(fast.invoke(fast.image.entry), Ok(1));
        assert_eq!(slow.invoke(slow.image.entry), Ok(1));
        assert_eq!(fast.calls, 64);
        assert_eq!(fast.calls, slow.calls);
        assert_eq!(fast.blocks, slow.blocks);
        assert_eq!(fast.steps, slow.steps);
        assert_eq!(fast.cpu, slow.cpu);
        assert!(fast.image.mem == slow.image.mem);
        assert!(fast.returns < 12, "call {call:02x?} exits {}", fast.returns);
    }
}

const CALL: &[u8] = &[0xff, 0x56, 24];

fn warmed() -> Vm<'static> {
    warm(false)
}

fn warmed_site() -> Vm<'static> {
    warm(true)
}

fn warm(inspect_baseline: bool) -> Vm<'static> {
    let mut v = loop_vm(CALL, IMPORTS);
    if inspect_baseline {
        // These tests directly mutate or evict a tier-one Site.
        v.tier2 = None;
    }
    assert_eq!(v.invoke(v.image.entry), Ok(1));
    v.ip = v.image.entry;
    v.cpu.gpr[3] = 1;
    v.cpu.gpr[4] = v.image.stack;
    v.image.put64(v.image.stack, RETURN).unwrap();
    v
}

#[test]
fn a_thread_without_bound_calls_reports_its_first_miss() {
    // With every region from the disk cache no baseline call ever misses.
    let mut v = crate::tests::vm(&[0xc3]);
    let stack = v.image.stack - 8;
    v.image.put64(stack, 0x1234).unwrap();
    v.cpu.fast.attach(&v.image);
    v.cpu.gpr[4] = stack;
    v.cpu.remaining = 9;
    Cache::default().enter_lanes(&mut v.cpu, false);
    let (stop, ip) = lane_import(&mut v.cpu, IMPORTS).split();
    assert_eq!((stop, ip, v.cpu.jit.miss), (true, IMPORTS, 0x1234));
    assert_eq!((v.cpu.gpr[4], v.cpu.remaining), (stack, 9));
}

#[test]
fn exact_budgets_leave_either_the_call_frame_or_the_return_ip() {
    for budget in 1..=4 {
        let mut v = warmed();
        let before = v.calls;
        let ret = v.ip + CALL.len() as u64;
        v.limit = v.blocks + budget;
        let result = v.dispatch();
        assert_eq!(v.blocks, v.limit);
        assert_eq!(v.calls, before + u64::from(budget >= 2));
        assert_eq!(v.image.read64(v.image.stack - 8), Ok(ret));
        match budget {
            1 => assert_eq!((v.ip, v.cpu.gpr[4]), (IMPORTS, v.image.stack - 8)),
            2 => assert_eq!((v.ip, v.cpu.gpr[4]), (ret, v.image.stack)),
            3 => assert_eq!(v.ip, ret + 4),
            _ => assert_eq!(result, Ok(1)),
        }
        if budget < 4 {
            assert_eq!(result.as_ref().unwrap_err(), "dispatch limit");
        }
    }
}

#[test]
fn stale_sites_do_not_bypass_redirects_target_guards_or_trace() {
    let mut v = warmed();
    let guest = v.image.entry + 256;
    v.image.put64(guest, 0xc30000004db8).unwrap(); // mov eax,77; ret
    v.image.put64(v.image.entry + 128, guest).unwrap();
    assert_eq!(v.dispatch(), Ok(77));
    assert_eq!(v.calls, 64);

    let mut v = warmed();
    v.image.put64(guest, 0xc30000004db8).unwrap();
    // Keep the original token in the slot while the loader redirects it.
    v.sys.libraries.redirects = vec![guest].into();
    assert_eq!(v.dispatch(), Ok(77));
    assert_eq!(v.calls, 64);

    let mut v = warmed();
    v.api_trace = true;
    let before = v.returns;
    assert_eq!(v.dispatch(), Ok(1));
    assert!(v.returns >= before + 3);
}

#[test]
fn invalidation_and_declined_handlers_keep_the_original_frame() {
    extern "C" fn decline(_: &mut Cpu) -> u32 {
        1
    }
    for invalidate in [false, true] {
        let mut v = warmed_site();
        let ret = v.ip + CALL.len() as u64;
        let site = &mut v.table.imports.sites[Site::index(ret)];
        assert_eq!(site.target, IMPORTS);
        site.handler = Some(decline);
        if invalidate {
            v.table.clear_links();
            v.image.put64(ret, 0xc30000002ab8).unwrap();
        }
        assert_eq!(v.dispatch(), Ok(if invalidate { 42 } else { 1 }));
        assert_eq!(v.calls, 65);
        assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
        assert_eq!(v.image.read64(v.image.stack - 8), Ok(ret));
    }
}

#[test]
fn present_boundary_commits_once_and_keeps_the_warm_site() {
    extern "C" fn present(cpu: &mut Cpu) -> u32 {
        cpu.gpr[0] = 99;
        cpu.end_present_flight();
        0
    }
    let mut v = warmed_site();
    let ret = v.ip + CALL.len() as u64;
    v.table.imports.sites[Site::index(ret)].handler = Some(present);
    v.cpu.gpr[3] = 3;
    let exits = v.returns;
    assert_eq!(v.dispatch(), Ok(99));
    assert_eq!(v.calls, 67);
    assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
    assert_eq!(v.cpu.dirty, 0);
    assert!(v.returns >= exits + 4);
}

#[test]
fn dirty_handler_commits_once_before_revalidating_the_successor() {
    extern "C" fn write_code(cpu: &mut Cpu) -> u32 {
        cpu.gpr[0] = 99;
        cpu.dirty = 1;
        0
    }
    let mut v = warmed_site();
    let ret = v.ip + CALL.len() as u64;
    let site = &mut v.table.imports.sites[Site::index(ret)];
    assert_eq!(site.ret, ret);
    site.handler = Some(write_code);
    let exits = v.returns;
    assert_eq!(v.dispatch(), Ok(99));
    assert_eq!(v.calls, 65);
    assert_eq!(v.cpu.dirty, 0);
    assert!(v.table.imports.sites[Site::index(ret)].handler.is_none());
    assert!(v.returns >= exits + 2);
}

#[test]
fn a_continuation_survives_link_displacement_but_not_eviction() {
    let mut v = warmed_site();
    let ret = v.ip + CALL.len() as u64;
    let code = &v.cache[&ret].code;
    v.table.publish(code.link(ret + 4096));
    let exits = v.returns;
    assert_eq!(v.dispatch(), Ok(1));
    assert_eq!(v.returns, exits + 1);
    assert_eq!(v.table.imports.sites[Site::index(ret)].ret, ret);
    v.table.unlink(ret);
    assert!(v.table.imports.sites[Site::index(ret)].handler.is_none());
}

#[test]
fn a_new_invocation_observes_a_replaced_import_and_the_current_thread() {
    let mut v = warmed();
    v.depth = 1;
    v.image.tid = 37;
    assert_eq!(v.dispatch(), Ok(37));
    v.image
        .imports
        .insert(IMPORTS, "kernel32.dll!GetCurrentThread".into());
    v.cpu.gpr[3] = 8;
    assert_eq!(v.invoke(v.image.entry), Ok(u64::MAX - 1));
    assert_eq!(v.calls, 73);
}

#[test]
fn two_rel32_callers_share_an_iat_thunk_without_sharing_returns() {
    // Both calls jump to the thunk at +64. Its IAT slot lives at +128.
    let callers = [0xe8, 59, 0, 0, 0, 0xe8, 54, 0, 0, 0];
    let run = |chain| {
        let mut v = loop_vm(&callers, IMPORTS);
        let entry = v.image.entry;
        v.image.put64(entry + 64, 0x003a25ff).unwrap(); // jmp [rip+58]
        v.chain = chain;
        assert_eq!(v.invoke(entry), Ok(1));
        assert_eq!(v.calls, 128);
        assert_eq!(v.image.read64(v.image.stack - 8), Ok(entry + 10));
        if chain {
            assert!(v.returns < 16, "exits {}", v.returns);
            for ret in [entry + 5, entry + 10] {
                assert_eq!(v.table.imports.sites[Site::index(ret)].ret, ret);
            }
        }
        (v.blocks, v.steps, v.cpu)
    };
    assert_eq!(run(true), run(false));
}

#[test]
fn thunk_and_indirect_returns_two_kib_apart_stay_linked() {
    check_site_pair(0x802);
}

#[test]
fn both_tags_survive_a_folded_hash_collision_and_unlink_independently() {
    // Return offsets 5 and 0x804 fold to the same index.
    check_site_pair(0x801);
}

fn check_site_pair(offset: usize) {
    let mut pe = crate::tests::pe(&[0xe8, 59, 0, 0, 0, 0xe9, 0xf8, 7, 0, 0]);
    let section = 0x98 + 240;
    for offset in [section + 8, section + 16] {
        pe[offset..offset + 4].copy_from_slice(&0x1000u32.to_le_bytes());
    }
    pe.resize(512 + 4096, 0);
    pe[512 + 64..512 + 70].copy_from_slice(&[0xff, 0x25, 58, 0, 0, 0]);
    pe[518..522].copy_from_slice(&(offset as i32 - 10).to_le_bytes());
    let tail = &mut pe[512 + offset..][..12];
    tail[..7].copy_from_slice(&[0xff, 0x56, 24, 0xff, 0xcb, 0x0f, 0x85]);
    tail[7..11].copy_from_slice(&(-(offset as i32 + 11)).to_le_bytes());
    tail[11] = 0xc3;
    let run = |chain| {
        let mut v = Vm::new(crate::pe::Image::parse(&pe).unwrap());
        v.tier2 = None;
        v.chain = chain;
        let entry = v.image.entry;
        v.image.imports.insert(IMPORTS, THREAD_ID.into());
        v.image.put64(entry + 128, IMPORTS).unwrap();
        v.cpu.gpr[3] = 64;
        v.cpu.gpr[6] = entry + 128 - 24;
        assert_eq!(v.invoke(entry), Ok(1));
        assert_eq!(v.calls, 128);
        let a = entry + 5;
        let b = entry + offset as u64 + 3;
        let collision = Site::index(a) == Site::index(b);
        if chain && (!collision || *super::super::options::SITE_PAIRS) {
            assert!(v.returns < 16, "exits {}", v.returns);
            let cached = |cache: &Cache, ret| cache.sites.iter().any(|s| s.ret == ret);
            let cache = &mut v.table.imports;
            assert!(cached(cache, a) && cached(cache, b));
            cache.unlink(b);
            assert!(cached(cache, a) && !cached(cache, b));
            cache.invalidate();
            assert!(!cached(cache, a));
        }
        (v.blocks, v.steps, v.cpu)
    };
    assert_eq!(run(true), run(false));
}

#[test]
fn a_tail_jump_to_guest_code_does_not_require_a_readable_stack() {
    // The target restores the valid stack. The thunk itself never reads it in x64.
    let mut v = crate::tests::vm(&[
        0x48, 0x89, 0xe3, // mov rbx,rsp
        0x31, 0xe4, // xor esp,esp
        0xff, 0x25, 5, 0, 0, 0, // jmp [rip+5]
        0x48, 0x89, 0xdc, // mov rsp,rbx
        0xc3,
    ]);
    v.image
        .put64(v.image.entry + 16, v.image.entry + 11)
        .unwrap();
    assert_eq!(v.invoke(v.image.entry), Ok(0));
}

#[test]
fn watched_write_retires_the_continuation_before_reentry() {
    let mut v = warmed_site();
    let ret = v.ip + CALL.len() as u64;
    let slot = Site::index(ret);
    assert_eq!(v.table.imports.sites[slot].ret, ret);

    // This PE has read/write data immediately after the executable section.
    // A host page can cover both, even when the guest protects them separately.
    let mut ctx = super::super::Context::default();
    ctx.attach(&v.image);
    assert!(ctx.read(ret, 8).is_some());
    assert!(ctx.write(ret, 8).is_none());
    assert!(ctx.write(v.image.stack, 8).is_some());
    assert!(ctx.read(v.image.jit_len() as u64 - 1, 2).is_none());
    assert!(ctx.write(v.image.base - 1, 2).is_none());

    v.image.put64(ret, 0xc30000002ab8).unwrap();
    v.table.retire(&v.image);
    assert!(v.table.imports.sites[slot].handler.is_none());
    assert_eq!(v.dispatch(), Ok(42));
    assert_eq!(v.calls, 65);
}

#[test]
fn optimized_calls_to_one_target_share_its_handler_from_any_site() {
    let mut v = crate::tests::vm(&[0xc3]);
    let mut threads = crate::vm::fast::Threads::default();
    threads.prepare(&mut v.cpu, &mut v.sys, &mut v.image);
    let id = resolve(THREAD_ID).unwrap();
    let mut lanes = vec![Lane::default(); LANES];
    // Every import of a large program has room at the same time.
    for i in 0..1024 {
        Lane::bind(&mut lanes, IMPORTS + 16 * i, Some(id));
    }
    assert!((0..1024).all(|i| lanes.iter().any(|l| l.target == IMPORTS + 16 * i)));
    lanes.fill(Lane::default());
    // Three targets of one set: the least recently bound one leaves.
    let same: Vec<_> = (0..1 << 20)
        .map(|i| IMPORTS + 16 * i)
        .filter(|&t| Lane::index(t) == Lane::index(IMPORTS))
        .take(3)
        .collect();
    Lane::bind(&mut lanes, same[0], Some(id));
    Lane::bind(&mut lanes, same[1], None);
    v.cpu.jit.lanes = lanes.as_ptr() as usize;
    v.cpu.remaining = 100;
    let (sp, entry) = (v.image.stack - 64, v.image.entry);
    let mut call = |cpu: &mut Cpu, ret: u64, target: u64| {
        v.image.put64(sp, ret).unwrap();
        cpu.gpr[4] = sp;
        cpu.jit.miss = 0;
        let result = lane_import(cpu, target).split();
        (result, cpu.gpr[4] - sp, cpu.jit.miss)
    };
    for ret in [entry, entry + 5, 0x1234_5678] {
        assert_eq!(call(&mut v.cpu, ret, same[0]), ((false, ret), 8, 0));
        // No handler: straight to the dispatcher, without another binding.
        assert_eq!(call(&mut v.cpu, ret, same[1]), ((true, same[1]), 0, 0));
        // Unknown: the dispatcher learns the target.
        assert_eq!(call(&mut v.cpu, ret, same[2]), ((true, same[2]), 0, ret));
    }
    assert_eq!((v.cpu.jit.calls, v.cpu.remaining), (3, 97));
    Lane::bind(&mut lanes, same[2], Some(id));
    let ret = entry;
    assert_eq!(call(&mut v.cpu, ret, same[2]), ((false, ret), 8, 0));
    assert_eq!(call(&mut v.cpu, ret, same[1]), ((true, same[1]), 0, 0));
    assert_eq!(call(&mut v.cpu, ret, same[0]), ((true, same[0]), 0, ret));
}
