use super::{tests::record, *};

const SENTINEL: u64 = 0xaaaaaaaaaaaaaaaa;
const MARK: u64 = 0x9876543200000000;

struct Case {
    img: Image,
    sys: System,
    cpu: Cpu,
    sp: u64,
    args: u64,
    ctx: u64,
    frame: u64,
    data: u64,
    ptrs: u64,
}

impl Case {
    fn new(info: &[u8]) -> Self {
        let mut img = crate::tests::vm(&[0x90; 128]).image;
        let sys = System::new(&img);
        let sp = (img.stack - 1024) & !15;
        let ctx = sp - 2048;
        let args = ctx - 128;
        let frame = ctx + 1248;
        let data = frame + 8;
        let ptrs = frame + 16;
        let p = img.writable(ctx - 8, 2048).unwrap();
        img.mem[p..p + 2048].fill(0xaa);
        record(&mut img.mem[0x1100..], 0x1000, 0x1080, 0x1140);
        img.mem[0x1140..0x1140 + info.len()].copy_from_slice(info);
        img.put64(ctx + 152, sp).unwrap();
        for off in (0..1024).step_by(8) {
            img.put64(sp + off, MARK + off).unwrap();
        }
        for (offset, val) in [
            (0, img.entry + 120),
            (40, ctx),
            (48, data),
            (56, frame),
            (64, ptrs),
        ] {
            img.put64(args + offset, val).unwrap();
        }
        let mut cpu = Cpu::default();
        cpu.gpr[1] = 1;
        cpu.gpr[2] = img.base;
        cpu.gpr[4] = args;
        cpu.gpr[8] = img.entry + 16;
        cpu.gpr[9] = img.base + 0x1100;
        Self {
            img,
            sys,
            cpu,
            sp,
            args,
            ctx,
            frame,
            data,
            ptrs,
        }
    }

    fn run(&mut self) -> Result<u64> {
        self.sys.call(
            "ntdll.dll!RtlVirtualUnwind",
            &mut self.cpu,
            &mut self.img,
            false,
            &[],
        )?;
        assert_eq!(self.cpu.gpr[4], self.args + 8);
        assert_eq!(self.img.read64(self.ctx - 8), Ok(SENTINEL));
        assert_eq!(self.img.read64(self.ctx + 1232), Ok(SENTINEL));
        assert_eq!(self.img.read64(self.ptrs + 256), Ok(SENTINEL));
        Ok(self.cpu.gpr[0])
    }

    fn get(&self, addr: u64) -> u64 {
        self.img.read64(addr).unwrap()
    }

    fn reject(&mut self) {
        let before = data(&self.img, self.ctx - 8, 2048).unwrap().to_vec();
        let old = self.cpu.gpr;
        assert!(self.run().is_err());
        assert_eq!(self.cpu.gpr, old);
        assert_eq!(data(&self.img, self.ctx - 8, 2048).unwrap(), before);
    }
}

#[test]
fn capture_reports_caller_control_integer_segments_and_fxsave() {
    for dll in [
        "kernel32",
        "kernelbase",
        "ntdll",
        "api-ms-win-core-rtlsupport-l1-1-0",
    ] {
        let mut t = Case::new(&[]);
        let cpu = &mut t.cpu;
        cpu.gpr = std::array::from_fn(|i| MARK + i as u64);
        cpu.gpr[1] = t.ctx;
        cpu.gpr[4] = t.args;
        cpu.ymm = std::array::from_fn(|i| [MARK + i as u64, !i as u64, 12, 34]);
        cpu.mxcsr = 0x5f80;
        cpu.x87_control = 0x37f;
        cpu.set_flags(0xcd7);
        let mut src = [0u8; 768];
        src[258..260].copy_from_slice(&0x3800u16.to_le_bytes());
        src[260] = 0x80;
        src[288..298].fill(0x5a);
        cpu.x87.restore(&src);
        let mut regs = cpu.gpr;
        let ret = t.img.read64(t.args).unwrap();
        t.sys
            .call(
                &format!("{dll}.dll!RtlCaptureContext"),
                cpu,
                &mut t.img,
                false,
                &[],
            )
            .unwrap();
        regs[4] += 8;
        let ctx = data(&t.img, t.ctx, CONTEXT_SIZE).unwrap();
        assert_eq!(word(&ctx[48..]), 0x10000f);
        assert_eq!(word(&ctx[52..]), 0x5f80);
        assert_eq!(
            &ctx[56..68],
            &[0x33, 0, 0x2b, 0, 0x2b, 0, 0x53, 0, 0x2b, 0, 0x2b, 0]
        );
        assert_eq!(word(&ctx[68..]), cpu.flags() as u32);
        assert!(
            ctx[..48]
                .iter()
                .chain(&ctx[72..120])
                .chain(&ctx[672..])
                .all(|b| *b == 0xaa)
        );
        assert_eq!(word(&ctx[256..]), 0x3800037f);
        assert_eq!(ctx[260], 0x80);
        assert_eq!(&ctx[288..298], &[0x5a; 10]);
        assert_eq!(word(&ctx[280..]), 0x5f80);
        assert_eq!(word(&ctx[284..]), 0xffff);
        for (i, reg) in regs.iter().enumerate() {
            assert_eq!(t.get(t.ctx + 120 + i as u64 * 8), *reg);
            assert_eq!(t.get(t.ctx + 416 + i as u64 * 16), MARK + i as u64);
            assert_eq!(t.get(t.ctx + 424 + i as u64 * 16), !i as u64);
        }
        assert_eq!(t.get(t.ctx + 248), ret);
        regs[0] = ret;
        assert_eq!(t.cpu.gpr, regs);
        assert_eq!(t.get(t.ctx - 8), SENTINEL);
        assert_eq!(t.get(t.ctx + 1232), SENTINEL);
    }
}

#[test]
fn capture_faults_before_modifying_output() {
    let mut t = Case::new(&[]);
    let readonly = t.sys.virtual_alloc(&mut t.img, 0, 4096, 0x3000, 2).unwrap();
    for addr in [
        readonly,
        t.ctx + 8,
        t.img.base + t.img.main_len as u64 - 256,
        u64::MAX - 15,
    ] {
        t.cpu.gpr[1] = addr;
        assert!(
            t.sys
                .call(
                    "kernel32.dll!RtlCaptureContext",
                    &mut t.cpu,
                    &mut t.img,
                    false,
                    &[]
                )
                .is_err()
        );
        assert_eq!(t.cpu.gpr[4], t.args);
        assert_eq!(t.get(t.ctx + 56), SENTINEL);
    }
}

#[test]
fn leaf_and_zero_code_record_have_distinct_handler_data_contracts() {
    for kind in [0, 1, 2, 3] {
        let mut t = Case::new(&[]);
        t.cpu.gpr[9] = 0;
        t.cpu.gpr[1] = kind;
        t.img.put64(t.args + 64, 0).unwrap();
        assert_eq!(t.run(), Ok(0));
        assert_eq!(t.get(t.ctx + 248), MARK);
        assert_eq!(t.get(t.ctx + 152), t.sp + 8);
        assert_eq!(t.get(t.frame), t.sp);
        assert_eq!(t.get(t.data), if kind == 0 { SENTINEL } else { 0 });
        let mut t = Case::new(&[9, 0, 0, 0, 0x70, 0x10, 0, 0]);
        t.cpu.gpr[1] = kind;
        t.img.mem[0x1010] = 0xc3;
        let matches = kind & 1 != 0;
        assert_eq!(t.run(), Ok(if matches { t.img.entry + 0x70 } else { 0 }));
        assert_eq!(
            t.get(t.data),
            if matches {
                t.img.base + 0x1148
            } else {
                SENTINEL
            }
        );
        assert_eq!(t.get(t.ctx + 248), MARK);
        assert_eq!(t.get(t.ptrs + 128), SENTINEL);
    }
}

#[test]
fn prolog_obeys_instruction_boundaries_and_frame_establishment() {
    for (offset, ret, frame, pushed) in [
        (0, 0, 0, false),
        (1, 8, 0, true),
        (4, 8, 0, true),
        (5, 40, 0, true),
        (8, 56, 16, true),
        (9, 56, 16, true),
    ] {
        let mut t = Case::new(&[
            9, 9, 3, 0x15, 8, 3, 5, 0x32, 1, 0x50, 0, 0, 0x70, 0x10, 0, 0,
        ]);
        t.cpu.gpr[8] = t.img.entry + offset;
        t.img.put64(t.ctx + 160, t.sp + 32).unwrap();
        let inside = offset < 9;
        assert_eq!(t.run(), Ok(if inside { 0 } else { t.img.entry + 0x70 }));
        assert_eq!(t.get(t.ctx + 248), MARK + ret);
        assert_eq!(t.get(t.ctx + 152), t.sp + ret + 8);
        assert_eq!(t.get(t.frame), t.sp + frame);
        assert_eq!(
            t.get(t.ctx + 160),
            if pushed { MARK + ret - 8 } else { t.sp + 32 }
        );
        assert_eq!(
            t.get(t.ptrs + 128 + 40),
            if pushed { t.sp + ret - 8 } else { SENTINEL }
        );
        assert_eq!(
            t.get(t.data),
            if inside {
                SENTINEL
            } else {
                t.img.base + 0x1150
            }
        );
    }
}

#[test]
fn version_two_slots_large_allocations_and_near_far_saves() {
    let mut t = Case::new(&[
        2, 12, 17, 0, 7, 0x16, 0x00, 0x0f, 11, 0xf9, 80, 0, 0, 0, 10, 0x68, 1, 0, 9, 0xc5, 64, 0,
        0, 0, 8, 0x34, 1, 0, 7, 0x11, 0, 1, 0, 0, 4, 1, 8, 0,
    ]);
    assert_eq!(t.run(), Ok(0));
    assert_eq!(t.get(t.ctx + 248), MARK + 320);
    assert_eq!(t.get(t.ctx + 152), t.sp + 328);
    for (index, off) in [(3, 8), (12, 64)] {
        assert_eq!(t.get(t.ctx + 120 + index * 8), MARK + off);
        assert_eq!(t.get(t.ptrs + 128 + index * 8), t.sp + off);
    }
    for (index, off) in [(6, 16), (15, 80)] {
        assert_eq!(t.get(t.ctx + 416 + index * 16), MARK + off);
        assert_eq!(t.get(t.ctx + 424 + index * 16), MARK + off + 8);
        assert_eq!(t.get(t.ptrs + index * 8), t.sp + off);
    }
    assert_eq!(t.get(t.ctx + 416), SENTINEL);
    assert_eq!(t.get(t.ctx + 120), SENTINEL);
    assert_eq!(t.get(t.ptrs + 128 + 32), SENTINEL);
    assert_eq!(t.get(t.ptrs + 8), SENTINEL);
}

#[test]
fn chain_and_indirection_use_primary_handler_and_initial_save_base() {
    let mut t = Case::new(&[0x21, 2, 1, 0, 1, 0x30, 0, 0]);
    record(&mut t.img.mem[0x1148..], 0x1080, 0x10a0, 0x1161);
    record(&mut t.img.mem[0x1160..], 0x1080, 0x10a0, 0x1180);
    t.img.mem[0x1180..0x1190].copy_from_slice(&[
        0x11, 3, 3, 0, 3, 0x64, 0, 0, 2, 0x32, 0, 0, 0x70, 0x10, 0, 0,
    ]);
    t.cpu.gpr[1] = 2;
    assert_eq!(t.run(), Ok(t.img.entry + 0x70));
    assert_eq!(t.get(t.data), t.img.base + 0x1190);
    assert_eq!(t.get(t.ctx + 144), MARK);
    assert_eq!(t.get(t.ctx + 168), MARK);
    assert_eq!(t.get(t.ctx + 248), MARK + 40);
    assert_eq!(t.get(t.ctx + 152), t.sp + 48);
}

#[test]
fn machine_frame_does_not_pop_an_extra_address() {
    for (arg, off) in [(0x0a, 8), (0x1a, 16)] {
        let mut t = Case::new(&[9, 1, 2, 0, 1, 0x50, 0, arg, 0x70, 0x10, 0, 0]);
        t.img.put64(t.sp + off + 24, t.sp + 128).unwrap();
        assert_eq!(t.run(), Ok(t.img.entry + 0x70));
        assert_eq!(t.get(t.ctx + 248), MARK + off);
        assert_eq!(t.get(t.ctx + 152), t.sp + 128);
        assert_eq!(t.get(t.ctx + 160), MARK);
        assert_eq!(t.get(t.frame), t.sp);
    }
}

#[test]
fn epilog_uses_remaining_instructions_and_frame_register_rule() {
    let code = [0x49, 0x8d, 0x65, 0xf0, 0x41, 0x5c, 0x5d, 0xc2, 0x10, 0];
    for (offset, ret) in [(0, 48), (4, 16), (6, 8), (7, 0)] {
        let mut t = Case::new(&[9, 1, 1, 0x1d, 1, 3, 0, 0, 0x70, 0x10, 0, 0]);
        t.img.mem[0x1010..0x1010 + code.len()].copy_from_slice(&code);
        t.cpu.gpr[8] += offset;
        t.img.put64(t.ctx + 224, t.sp + 48).unwrap();
        assert_eq!(t.run(), Ok(0));
        assert_eq!(t.get(t.data), SENTINEL);
        assert_eq!(t.get(t.ctx + 248), MARK + ret);
        assert_eq!(t.get(t.ctx + 152), t.sp + ret + 24);
        assert_eq!(t.get(t.frame), t.sp + ret + 16);
        assert_eq!(
            t.get(t.ptrs + 128 + 12 * 8),
            if offset < 6 {
                t.sp + ret - 16
            } else {
                SENTINEL
            }
        );
        assert_eq!(
            t.get(t.ctx + 160),
            if offset < 7 { MARK + ret - 8 } else { SENTINEL }
        );
    }
}

#[test]
fn epilog_distinguishes_tail_calls_and_body_lookalikes() {
    let cases: &[(&[u8], Option<u64>)] = &[
        (&[0x48, 0x83, 0xc4, 16, 0xf3, 0xc3], Some(16)),
        (&[0x48, 0x81, 0xc4, 0, 1, 0, 0, 0xc3], Some(256)),
        (&[0x48, 0x8d, 0xa5, 0, 1, 0, 0, 0xc3], Some(256)),
        (&[0x48, 0x83, 0xc4, 16, 0x5b, 0x90, 0xc3], None),
        (&[0x5b, 0xeb, 0x7f], Some(8)),
        (&[0x5b, 0xeb, 0x02], None),
        (&[0xe9, 0xe0, 0xff, 0xff, 0xff], Some(0)),
        (&[0xe9, 0xf0, 0xff, 0xff, 0xff], None),
        (&[0xff, 0x25, 0, 0, 0, 0], Some(0)),
        (&[0xff, 0xe0], None),
        (&[0x48, 0xff, 0xe0], Some(0)),
        (&[0x49, 0xff, 0xe0], None),
    ];
    for &(code, ret) in cases {
        let mut t = Case::new(&[9, 1, 1, 0, 1, 0x32, 0, 0, 0x70, 0x10, 0, 0]);
        t.img.mem[0x1010..0x1010 + code.len()].copy_from_slice(code);
        t.img.put64(t.ctx + 160, t.sp).unwrap();
        assert_eq!(
            t.run(),
            Ok(if ret.is_none() { t.img.entry + 0x70 } else { 0 }),
            "{code:x?}"
        );
        assert_eq!(t.get(t.ctx + 248), MARK + ret.unwrap_or(32));
        assert_eq!(t.get(t.frame), t.sp);
        if ret.is_none() {
            assert_eq!(t.get(t.ctx + 144), SENTINEL);
        }
    }
}

#[test]
fn registered_sibling_fragments_are_not_tail_calls() {
    let mut t = Case::new(&[0x21, 1, 1, 0, 1, 0x32, 0, 0]);
    t.img.mem[0x1010..0x1012].copy_from_slice(&[0xeb, 0x6e]);
    record(&mut t.img.mem[0x1148..], 0x1080, 0x10a0, 0x1160);
    t.img.mem[0x1160..0x1168].copy_from_slice(&[9, 1, 0, 0, 0x70, 0x10, 0, 0]);
    let mut args = Cpu::default();
    args.gpr[1] = t.img.base + 0x1148;
    args.gpr[2] = 1;
    args.gpr[8] = t.img.base;
    assert_eq!(
        t.sys
            .function_table("RtlAddFunctionTable", &args, &mut t.img),
        Ok(1)
    );
    assert_eq!(t.run(), Ok(t.img.entry + 0x70));
    assert_eq!(t.get(t.ctx + 248), MARK + 32);
    assert_eq!(t.get(t.data), t.img.base + 0x1168);
}

#[test]
fn foreign_context_is_limited_to_a_live_guest_thread_stack() {
    let mut t = Case::new(&[1, 0, 0, 0]);
    let teb = t
        .sys
        .virtual_alloc(&mut t.img, 0, 0x4000, 0x3000, 4)
        .unwrap();
    assert_ne!(teb, 0);
    t.img.put64(teb + 8, teb + 0x4000).unwrap();
    t.img.put64(teb + 16, teb + 0x2000).unwrap();
    t.img.put64(teb + 0x3ff8, MARK).unwrap();
    t.img.put64(t.ctx + 152, teb + 0x3ff8).unwrap();
    t.reject();
    t.sys.enter_tls(teb);
    assert_eq!(t.run(), Ok(0));
    assert_eq!(t.get(t.ctx + 248), MARK);
    assert_eq!(t.get(t.ctx + 152), teb + 0x4000);
    t.cpu.gpr[4] = t.args;
    t.reject();
    t.sys.exit_tls(teb);
    t.img.put64(t.ctx + 152, teb + 0x3ff8).unwrap();
    t.reject();
}

#[test]
fn malformed_metadata_and_stack_do_not_publish_partial_results() {
    for info in [
        &[3, 0, 0, 0][..],
        &[0x29, 0, 0, 0],
        &[1, 1, 2, 0, 1, 0x50, 1, 0x11],
        &[2, 1, 1, 0, 1, 6],
        &[1, 1, 1, 0, 1, 7],
        &[1, 1, 2, 0, 1, 0x0a, 1, 0x50],
        &[1, 1, 1, 0, 1, 0x0a],
        &[1, 1, 1, 0, 1, 3],
        &[1, 1, 1, 0, 1, 0x40],
        &[1, 1, 3, 0, 1, 0x11, 0xff, 0xff, 0xff, 0xff],
        &[9, 1, 1, 0, 1, 0x50, 0, 0, 0xff, 0xff, 0xff, 0xff],
    ] {
        Case::new(info).reject();
    }
    let mut t = Case::new(&[0x21, 1, 1, 0, 1, 0x50, 0, 0]);
    record(&mut t.img.mem[0x1148..], 0x1000, 0x1080, 0x1140);
    t.reject();
    record(&mut t.img.mem[0x1100..], 0x1000, 0x1080, 0x1101);
    t.reject();
    let mut t = Case::new(&[1, 1, 1, 0, 1, 0x50]);
    let top = t.get(t.img.teb + 8);
    let low = t.get(t.img.teb + 16);
    for sp in [top - 8, top, low - 8, t.sp + 4, u64::MAX - 7] {
        t.img.put64(t.ctx + 152, sp).unwrap();
        t.reject();
    }
    t.img.put64(t.ctx + 152, t.sp).unwrap();
    t.cpu.gpr[8] = t.img.entry + 127;
    t.img.mem[0x107f] = 0xc2;
    t.reject();
    t.cpu.gpr[8] += 1;
    t.reject();
    t.cpu.gpr[8] -= 10;
    t.cpu.gpr[2] = u64::MAX - 4;
    t.reject();
}

#[test]
fn invalid_outputs_fail_atomically_even_after_successful_decode() {
    let mut t = Case::new(&[9, 1, 1, 0, 1, 0x50, 0, 0, 0x70, 0x10, 0, 0]);
    let readonly = t.sys.virtual_alloc(&mut t.img, 0, 4096, 0x3000, 2).unwrap();
    let truncated = t.img.base + t.img.main_len as u64 - 4;
    for off in [40, 48, 56, 64] {
        let old = t.get(t.args + off);
        for ptr in [u64::MAX, readonly, truncated] {
            t.img.put64(t.args + off, ptr).unwrap();
            t.reject();
        }
        t.img.put64(t.args + off, old).unwrap();
    }
    t.cpu.gpr[1] = 4;
    t.reject();
    t.cpu.gpr[1] = 0;
    t.img.put64(t.args + 48, 0).unwrap();
    assert_eq!(t.run(), Ok(0));
    assert_eq!(t.get(t.data), SENTINEL);
}

#[test]
fn lookup_resolves_registered_indirection_without_losing_fragment_pc() {
    let mut t = Case::new(&[1, 1, 1, 0, 1, 0x30, 0, 0]);
    record(&mut t.img.mem[0x1100..], 0x1000, 0x1080, 0x1121);
    record(&mut t.img.mem[0x1120..], 0x1080, 0x10a0, 0x1140);
    let mut args = Cpu::default();
    args.gpr[1] = t.img.base + 0x1100;
    args.gpr[2] = 1;
    args.gpr[8] = t.img.base;
    assert_eq!(
        t.sys
            .function_table("RtlAddFunctionTable", &args, &mut t.img),
        Ok(1)
    );
    args.gpr[1] = t.cpu.gpr[8];
    args.gpr[2] = t.args + 24;
    let found = t
        .sys
        .function_table("RtlLookupFunctionEntry", &args, &mut t.img)
        .unwrap();
    assert_eq!(found, t.img.base + 0x1120);
    assert_eq!(t.get(t.args + 24), t.img.base);
    t.cpu.gpr[9] = found;
    assert_eq!(t.run(), Ok(0));
    assert_eq!(t.get(t.ctx + 248), MARK + 8);
    assert_eq!(t.get(t.ctx + 144), MARK);
    record(&mut t.img.mem[0x1120..], 0x1080, 0x10a0, 0x1101);
    t.img.put64(t.args + 24, SENTINEL).unwrap();
    assert!(
        t.sys
            .function_table("RtlLookupFunctionEntry", &args, &mut t.img)
            .is_err()
    );
    assert_eq!(t.get(t.args + 24), SENTINEL);
}

#[test]
fn rejects_metadata_spilling_into_adjacent_teb_memory() {
    let mut t = Case::new(&[]);
    record(&mut t.img.mem[0x1100..], 0x1000, 0x1080, 0x1ffc);
    t.img.mem[0x1ffc..0x2002].copy_from_slice(&[1, 1, 1, 0, 1, 0x30]);
    t.reject();
    record(&mut t.img.mem[0x1100..], 0x1000, 0x1080, 0x1ff8);
    t.img.mem[0x1ff8..0x2004].copy_from_slice(&[9, 1, 1, 0, 1, 0x30, 0, 0, 0x70, 0x10, 0, 0]);
    t.reject();
}

#[test]
fn guest_seh_frames_lead_back_to_the_interrupted_stack() {
    let mut t = Case::new(&[]);
    t.sys.bind_guest_code(&mut t.img, 0).unwrap();
    let table = t
        .sys
        .unwind
        .fixed
        .values()
        .next()
        .expect("guest SEH module");
    let base = table.base;
    assert_eq!(table.count, 3);
    for (rva, machine) in [(0x1002, 0xc00), (0x1042, 0x630), (0x1082, 0x500)] {
        let pc = base + rva;
        let function = t.sys.lookup_function(&t.img, pc).unwrap();
        assert_eq!(function.0, base);
        assert_eq!(
            t.sys.module_site(&t.img, pc).unwrap().0,
            format!("black-seh+{rva:#x}")
        );
        let sp = t.sp - 4096;
        t.img.put64(sp + machine, t.img.entry).unwrap();
        t.img.put64(sp + machine + 24, t.sp).unwrap();
        t.img.put64(sp + 0xc0, 42).unwrap();
        t.img.put64(sp + 0x2c8, 73).unwrap();
        let mut stack = Stack {
            sp,
            top: t.img.stack,
            regs: [0; 16],
        };
        let mut ymm = [[0; 4]; 16];
        assert_eq!(
            stack.caller(&t.img, pc, Some(function), Some(&mut ymm)),
            Some(t.img.entry)
        );
        assert_eq!(stack.sp, t.sp);
        if rva == 0x1082 {
            assert_eq!(stack.regs[3], 42);
            assert_eq!(ymm[15][1], 73);
        }
    }
}
