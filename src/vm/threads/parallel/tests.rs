use super::*;

const READ: &[u8] = &[0x03, 0x02, 0xff, 0xc9, 0x75, 0xfa];
const XOR: &[u8] = &[0x31, 0xd8, 0xff, 0xc9, 0x75, 0xfa];

fn pair(other: &[u8]) -> Vm<'static> {
    let mut v = crate::tests::vm(&[READ, other].concat());
    v.ip = v.image.entry;
    let second = v.ip + READ.len() as u64;
    v.cpu.gpr[1] = QUANTUM + 1;
    v.cpu.gpr[2] = v.image.stack - 256;
    v.image.put64(v.cpu.gpr[2], 3).unwrap();
    v.cpu.gpr[3] = 0xabe;
    let mut cpu = v.cpu.clone();
    cpu.gpr[0] = 7;
    v.scheduler.queue.push_back(Context {
        cpu,
        ip: second,
        tid: 2,
        new: false,
        suspended: 0,
        apartment: None,
        wait: None,
    });
    v.table.sync(&v.image);
    for ip in [v.ip, second] {
        let code = v.image.code(ip).unwrap();
        let batch = arm::translate(ip, code, false, &mut v.pages, &mut v.table, &v.cache).unwrap();
        for (address, block) in batch {
            v.table.publish(block.code.link(address));
            v.install_block(address, block);
        }
    }
    v
}

#[test]
fn two_different_loops_match_serial_registers_flags_steps_and_partial_budget() {
    if capacity() < 2 {
        return;
    }
    let mut v = pair(XOR);
    let budget = 11 * SLICE;
    let mut a = v.cpu.clone();
    let mut b = v.scheduler.queue[0].cpu.clone();
    let other_ip = v.scheduler.queue[0].ip;
    for (ip, cpu) in [(v.ip, &mut a), (other_ip, &mut b)] {
        cpu.remaining = budget;
        assert_eq!(v.cache[&ip].code.run(cpu, &mut v.image, &v.table), ip);
    }
    v.cpu.steps = 317;
    v.steps = 317;
    v.blocks = 17;
    v.parallel_slices(17 + budget * 2 + 1);
    a.steps += b.steps + 317;
    assert_eq!(v.scheduler.parallel.batch.committed, 1);
    assert_eq!(v.blocks, 17 + 2 * budget);
    assert_eq!(v.steps, a.steps);
    assert_eq!(v.cpu, a);
    assert_eq!(v.scheduler.queue[0].cpu, b);
    assert_eq!(v.cpu.gpr[0], 3 * budget);
    assert_eq!(v.image.read64(v.cpu.gpr[2]).unwrap(), 3);
    assert_eq!(v.returns, 2);
}

fn unchanged(v: &mut Vm<'_>) {
    let before = (v.cpu.clone(), v.scheduler.queue[0].cpu.clone());
    v.parallel_slices(v.limit);
    assert_eq!(v.cpu, before.0);
    assert_eq!(v.scheduler.queue[0].cpu, before.1);
    assert_eq!((v.blocks, v.steps, v.returns), (0, 0, 0));
}

#[test]
fn faults_and_early_exits_discard_both_contexts_and_never_chain() {
    if capacity() < 2 {
        return;
    }
    // inc eax, test eax,1, jnz back. The following store must not execute.
    let early = [0xff, 0xc0, 0xa9, 1, 0, 0, 0, 0x75, 0xf7, 0x89, 0x02, 0xc3];
    for other in [READ, &early] {
        let mut v = pair(other);
        v.limit = 2 * QUANTUM;
        if other == READ {
            v.scheduler.queue[0].cpu.gpr[2] = u64::MAX;
        } else {
            let ip = v.scheduler.queue[0].ip + 9;
            let batch = arm::translate(
                ip,
                v.image.code(ip).unwrap(),
                false,
                &mut v.pages,
                &mut v.table,
                &v.cache,
            )
            .unwrap();
            for (address, block) in batch {
                v.table.publish(block.code.link(address));
                v.install_block(address, block);
            }
        }
        unchanged(&mut v);
        assert_eq!(v.scheduler.parallel.batch.rejected, 1);
        assert_eq!(v.image.read64(v.cpu.gpr[2]).unwrap(), 3);
        assert_eq!(v.table.links[Dispatch::index(v.ip)].target(), Some(v.ip));
    }
}

#[test]
fn never_speculate_stores_locks_calls_or_nonlocal_edges() {
    for code in [
        &[0x89, 0x02, 0xff, 0xc9, 0x75, 0xfa][..],
        &[0xf0, 0xff, 0x02, 0x75, 0xfb],
        &[0x50, 0xff, 0xc9, 0x75, 0xfb],
        &[0xff, 0xd0, 0x75, 0xfc],
        &[0x03, 0x02, 0xff, 0xc9, 0x75, 0xfb],
    ] {
        let mut v = pair(code);
        v.limit = 3 * QUANTUM;
        unchanged(&mut v);
        assert_eq!(v.scheduler.parallel.batch.rejected, 0);
        assert_eq!(v.image.read64(v.cpu.gpr[2]).unwrap(), 3);
    }
}

#[test]
fn packed_reads_preserve_sse_and_per_thread_rounding() {
    if capacity() < 2 {
        return;
    }
    // addss xmm0,[rdx] while ecx counts down. Round a half-ulp upward.
    let mut v = pair(&[0xf3, 0x0f, 0x58, 0x02, 0xff, 0xc9, 0x75, 0xf8]);
    v.image
        .put64(v.cpu.gpr[2], u64::from((2f32.powi(-24)).to_bits()))
        .unwrap();
    let child = &mut v.scheduler.queue[0];
    child.cpu.mxcsr = 0x5f80;
    child.cpu.ymm[0] = [0xdead_beef_3f80_0000, 33, 55, 77];
    let budget = SLICE * 8;
    v.parallel_slices(2 * budget);
    let child = &v.scheduler.queue[0];
    assert_eq!(
        child.cpu.ymm[0],
        [0xdead_beef_3f80_0000 + budget, 33, 55, 77]
    );
    assert_eq!(child.cpu.mxcsr, 0x5f80);
    assert_eq!(v.cpu.mxcsr, 0x1f80);
    assert_eq!(v.scheduler.parallel.batch.committed, 1);
}

#[test]
fn skip_stale_suspended_new_short_traced_and_disabled_work() {
    for case in 0..8 {
        let mut v = pair(READ);
        v.limit = 3 * QUANTUM;
        match case {
            0 => v.image.mem[4096] ^= 1,
            1 => v.scheduler.queue[0].suspended = 1,
            2 => v.scheduler.queue[0].new = true,
            3 => v.limit = SLICE,
            4 => v.trace = true,
            5 => v.disable_parallel(),
            6 => v.scheduler.queue[0].cpu.gpr[1] = 3,
            _ => v.chain = false,
        }
        unchanged(&mut v);
        assert_eq!(v.scheduler.parallel.batch.rejected, 0);
    }
}
