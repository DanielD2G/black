use super::*;
use crate::pe::Window;
use crate::tests::vm;

fn decode(code: &[u8]) -> Instruction {
    Decoder::with_ip(64, code, 0x140001000, DecoderOptions::NONE).decode()
}

fn place(image: &mut Image, address: u64, target: u64, width: usize, cs: u16) {
    let p = image.writable(address, width + 2).unwrap();
    image.mem[p..p + width].copy_from_slice(&target.to_le_bytes()[..width]);
    image.mem[p + width..p + width + 2].copy_from_slice(&cs.to_le_bytes());
}

fn executable_window(image: &mut Image, start: u64) -> usize {
    let offset = image.mem.len();
    image.mem.resize(offset + 4096, 0);
    image.windows.push(Window {
        start,
        offset,
        size: 4096,
        protection: 0x40,
    });
    offset
}

#[test]
fn far_jump_call_and_return_at_every_width_with_and_without_cleanup() {
    for (width, prefix, target) in [
        (2, &[0x66][..], 0x3000u64),
        (4, &[][..], 0x8123_4000),
        (8, &[0x48][..], 0x1234_5678_9000),
    ] {
        for extra in [0u16, 0x8100] {
            let mut entry = vec![0x90];
            entry.extend(prefix);
            entry.extend([0xff, 0x2b]); // jmp far [rbx]
            let mut v = vm(&entry);
            let p = executable_window(&mut v.image, target);
            let mut code = vec![0x49, 0x89, 0xe2]; // mov r10,rsp
            code.extend(prefix);
            code.extend([0xff, 0x1f]); // call far [rdi]
            let after = target + code.len() as u64;
            code.extend([0x48, 0x89, 0xe0, 0x4c, 0x89, 0xd4, 0xc3]); // mov rax,rsp; mov rsp,r10; ret
            code.resize(64, 0xcc);
            code.extend([0x49, 0x89, 0xe3]); // mov r11,rsp
            code.extend(prefix);
            if extra == 0 {
                code.push(0xcb);
            } else {
                code.push(0xca);
                code.extend(extra.to_le_bytes());
            }
            v.image.mem[p..p + code.len()].copy_from_slice(&code);
            v.cpu.gpr[3] = v.image.gs + 0x501;
            v.cpu.gpr[7] = v.image.gs + 0x521;
            place(&mut v.image, v.cpu.gpr[3], target, width, 0x33);
            place(&mut v.image, v.cpu.gpr[7], target + 64, width, 0x30);
            v.cpu.set_flags(0xcd5);
            let flags = v.cpu.flags();
            let sp = v.image.stack;
            assert_eq!(v.run(), Ok(sp + u64::from(extra)), "width={width}");
            assert_eq!(v.cpu.gpr[10], sp);
            assert_eq!(v.cpu.gpr[11], sp - (2 * width) as u64);
            assert_eq!(v.cpu.gpr[4], sp + 8);
            assert_eq!(v.cpu.flags(), flags);
            assert_eq!(v.cpu.selectors.context()[0], 0x33);
            let frame = v.image.offset(v.cpu.gpr[11], 2 * width).unwrap();
            assert_eq!(
                &v.image.mem[frame..frame + width],
                &after.to_le_bytes()[..width]
            );
            assert_eq!(
                &v.image.mem[frame + width..frame + 2 * width],
                &0x33u64.to_le_bytes()[..width]
            );
        }
    }
}

#[test]
fn far_branch_reads_original_stack_address_and_ignores_selector_padding() {
    let mut v = vm(&[0xc3]);
    let call = decode(&[0x48, 0xff, 0x5c, 0x24, 0xf0]); // call far [rsp-16]
    let p = v.image.stack - 16;
    let target = v.image.entry + 8;
    v.cpu.gpr[4] = p + 16;
    place(&mut v.image, p, target, 8, 0x33);
    v.far_branch(&call).unwrap();
    assert_eq!((v.ip, v.cpu.gpr[4]), (target, p));
    assert_eq!(v.image.read64(p), Ok(call.next_ip()));
    v.image.put64(p + 8, 0xfeed_dead_ffff_0033).unwrap();
    v.far_branch(&decode(&[0x48, 0xcb])).unwrap();
    assert_eq!((v.ip, v.cpu.gpr[4]), (call.next_ip(), p + 16));
}

#[test]
fn far_branch_wraps_the_effective_address_before_adding_gs() {
    let mut v = vm(&[0xc3]);
    let i = decode(&[0x65, 0x67, 0x48, 0xff, 0x6c, 0xb3, 0x08]);
    v.cpu.gpr[3] = 0xffff_ffff_ffff_fff8;
    v.cpu.gpr[6] = 0x1_0000_0140;
    let target = v.image.entry;
    place(&mut v.image, v.cpu.gs + 0x500, target, 8, 0x32);
    let cpu = v.cpu.clone();
    v.far_branch(&i).unwrap();
    assert_eq!((v.ip, v.cpu), (target, cpu));
}

fn reject(v: &mut Vm<'_>, i: &Instruction) {
    let ip = v.ip;
    let cpu = v.cpu.clone();
    assert!(v.far_branch(i).is_err());
    assert_eq!((&v.cpu, v.ip), (&cpu, ip));
}

#[test]
fn invalid_far_targets_and_incomplete_frames_commit_nothing() {
    let mut v = vm(&[0xc3]);
    let call = decode(&[0x48, 0xff, 0x1b]);
    let jump = decode(&[0x48, 0xff, 0x2b]);
    let ret = decode(&[0x48, 0xca, 0xff, 0xff]);
    let target = v.image.entry;
    let source = v.image.gs + 0x500;
    let sp = v.image.stack - 32;
    v.ip = target;
    v.cpu.gpr[3] = source;
    v.cpu.set_flags(0xcd5);
    v.image.put64(sp - 16, 11).unwrap();
    v.image.put64(sp - 8, 22).unwrap();
    for (dst, cs) in [
        (target, 0),
        (target, 0x10),
        (target, 0x23),
        (target, 0x2b),
        (target, 0x37),
        (target, 0x53),
        (source, 0x33),
        (1 << 47, 0x33),
    ] {
        place(&mut v.image, source, dst, 8, cs);
        v.cpu.gpr[4] = sp;
        reject(&mut v, &call);
        reject(&mut v, &jump);
        v.cpu.gpr[4] = source;
        reject(&mut v, &ret);
        assert_eq!(v.image.read64(sp - 16), Ok(11));
        assert_eq!(v.image.read64(sp - 8), Ok(22));
    }
    for cs in 0x30..0x33 {
        place(&mut v.image, source, target, 8, cs);
        reject(&mut v, &ret);
    }
    let end = v.image.base + v.image.main_len as u64;
    v.cpu.gpr[4] = end - 10;
    place(&mut v.image, end - 10, target, 8, 0x33);
    reject(&mut v, &ret);
    v.cpu.gpr[3] = end - 9;
    reject(&mut v, &jump);

    place(&mut v.image, source, target, 8, 0x33);
    v.cpu.gpr[3] = source;
    v.cpu.gpr[4] = v.image.entry + 8;
    let before = v.image.read64(target).unwrap();
    reject(&mut v, &call);
    assert_eq!(v.image.read64(target), Ok(before));
}

#[test]
fn far_call_flushes_links_only_when_the_frame_overwrites_code() {
    let mut v = vm(&[0xc3]);
    let target = v.image.entry;
    let source = v.image.gs + 0x500;
    let call = decode(&[0x48, 0xff, 0x1b]);
    v.image.permissions[1] = 0x20;
    executable_window(&mut v.image, 0x3000);
    place(&mut v.image, source, target, 8, 0x33);
    v.cpu.gpr[3] = source;
    let body = v.pages.publish(&[0xd65f03c0]).unwrap().entry(0);
    v.table.publish(body.link(target));
    for (sp, preserve) in [(v.image.stack, true), (0x3100, false)] {
        assert!(v.table.can_resume(target, &v.image));
        v.cpu.gpr[4] = sp;
        v.far_branch(&call).unwrap();
        assert_eq!(v.table.can_resume(target, &v.image), preserve);
    }
}

#[test]
fn near_branches_and_compatibility_mode_stay_out_of_far_transfer() {
    for bytes in [&[0xff, 0x13][..], &[0xff, 0x23], &[0xc3], &[0xc2, 0, 1]] {
        assert!(!far_transfer(&decode(bytes)));
    }
    for bits in [16, 32] {
        for bytes in [&[0xff, 0x1b][..], &[0xff, 0x2b], &[0xcb]] {
            let i = Decoder::new(bits, bytes, DecoderOptions::NONE).decode();
            assert!(!far_transfer(&i));
        }
    }
}

#[test]
fn repeated_rip_relative_far_calls_restore_the_caller_stack() {
    let measure = std::env::var_os("BLACK_MEASURE_FAR").is_some();
    let n: u32 = if measure { 100_000 } else { 32 };
    let mut code = vec![0x45, 0x31, 0xc0, 0x41, 0xb9]; // xor r8d,r8d; mov r9d,n
    code.extend(n.to_le_bytes());
    code.extend([
        0x48, 0xff, 0x1d, 16, 0, 0, 0, // call far [rip+16]
        0x41, 0xff, 0xc9, 0x75, 0xf4, // dec r9d; jnz call
        0x4c, 0x89, 0xc0, 0xc3, // mov rax,r8; ret
    ]);
    let callee = code.len() as u64;
    code.extend([0x49, 0xff, 0xc0, 0x48, 0xcb]); // inc r8; retfq
    let mut v = vm(&code);
    let entry = v.image.entry;
    place(&mut v.image, entry + 32, entry + callee, 8, 0x33);
    v.limit = 10_000_000;
    let mut times = Vec::new();
    for _ in 0..if measure { 8 } else { 1 } {
        let start = std::time::Instant::now();
        let result = v.run();
        times.push(start.elapsed().as_nanos());
        assert_eq!(result, Ok(u64::from(n)));
        assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
    }
    if measure {
        times[1..].sort_unstable();
        println!(
            "CALL far + RETFQ iterations={n} warm_median_ns={}",
            times[4]
        );
    }
}

#[test]
fn iretq_restores_user_frame_and_flags_without_switching_privilege() {
    let mut v = vm(&[0x48, 0xcf, 0xcc, 0x9c, 0x58, 0xc3]);
    let code = v.image.entry;
    let sp = v.image.stack;
    let frame = [code + 3, 0xf000_0000_0033, 0x20_3ed7, sp, 0xeeee_002b];
    for (n, value) in frame.iter().enumerate() {
        v.image.put64(sp - 40 + n as u64 * 8, *value).unwrap();
    }
    v.cpu.gpr[7] = 0xfeed_cafe;
    v.cpu.gpr[4] = sp - 40;
    v.far_branch(&decode(&[0x48, 0xcf])).unwrap();
    assert_eq!(
        (v.ip, v.cpu.gpr[4], v.cpu.gpr[7]),
        (code + 3, sp, 0xfeed_cafe)
    );
    assert_eq!(v.cpu.flags(), 0x20_0ed7);
    let mut v = vm(&[
        0x6a, 0x2b, 0x48, 0x8d, 0x44, 0x24, 0x08, 0x50, 0x68, 0x03, 0x02, 0, 0, 0x6a, 0x33, 0x48,
        0x8d, 0x05, 0x04, 0, 0, 0, 0x50, 0x48, 0xcf, 0xcc, 0x9c, 0x58, 0xc3,
    ]);
    assert_eq!(v.run(), Ok(0x203));
}

#[test]
fn iretq_rejects_incomplete_or_unsupported_frames_without_partial_changes() {
    let mut v = vm(&[0x48, 0xcf, 0xc3]);
    let i = decode(&[0x48, 0xcf]);
    for (slot, invalid) in [
        (0, 1 << 47),
        (0, 0),
        (1, 0x30),
        (1, 0x23),
        (2, 0x100),
        (2, 0x4000),
        (2, 0x20000),
        (3, u64::MAX),
        (4, 0x10),
    ] {
        let mut frame = [v.image.entry + 2, 0x33, 0x202, v.image.stack, 0x2b];
        frame[slot] = invalid;
        v.cpu.gpr[4] = v.image.stack - 40;
        for (n, value) in frame.iter().enumerate() {
            v.image.put64(v.cpu.gpr[4] + n as u64 * 8, *value).unwrap();
        }
        let before = (v.ip, v.cpu.clone());
        assert!(v.far_branch(&i).is_err());
        assert_eq!((v.ip, &v.cpu), (before.0, &before.1));
    }
    v.cpu.gpr[4] = v.image.base + v.image.main_len as u64 - 32;
    let before = (v.ip, v.cpu.clone());
    assert!(v.far_branch(&i).is_err());
    assert_eq!((v.ip, &v.cpu), (before.0, &before.1));
}
