use super::*;
use crate::tests::vm;

#[test]
fn emits_inventory_forms_and_rejects_writes_to_cs() {
    fn emits(bytes: &[u8]) -> bool {
        let i = Decoder::new(64, bytes, DecoderOptions::NONE).decode();
        let mut e = Emit::default();
        e.instruction(&i, bytes).is_ok() && !e.words.is_empty()
    }
    for prefix in [&[][..], &[0x48]] {
        for code in [0xc1, 0xc9, 0xd1, 0xd9] {
            assert!(emits(&[&[0xf3], prefix, &[0x0f, 0xae, code]].concat()));
        }
    }
    for prefix in [&[][..], &[0x66]] {
        for op in [0xa0, 0xa1, 0xa8, 0xa9] {
            assert!(emits(&[prefix, &[0x0f, op]].concat()));
        }
    }
    for prefix in [&[][..], &[0x66], &[0x48]] {
        for op in [&[0x8e][..], &[0x8c], &[0x0f, 3], &[0x0f, 0]] {
            for addr in [&[1][..], &[4, 0x19], &[0xc1]] {
                let code = [prefix, op, addr].concat();
                assert!(emits(&code), "{code:x?}");
            }
        }
        assert!(!emits(&[prefix, &[0x8e, 0xc8]].concat()));
    }
}

#[test]
fn base_widths_canonical_boundaries_and_unchanged_selector() {
    for gs in [false, true] {
        let s = u8::from(gs) << 3;
        for wide in [true, false] {
            let rex = if wide { 0x49 } else { 0x41 };
            let mut v = vm(&[
                0xf3,
                rex,
                0x0f,
                0xae,
                0xd0 | s, // write r8
                0xf3,
                0x41,
                0x0f,
                0xae,
                0xc1 | s, // read r9d
                0xf3,
                0x48,
                0x0f,
                0xae,
                0xc0 | s, // read rax
                0xc3,
            ]);
            let selectors = v.cpu.selectors;
            let teb = v.image.teb;
            for input in [
                0,
                0x4344_4546_4748,
                0x7fff_ffff_ffff,
                0xffff_8000_0000_0000,
                u64::MAX,
            ] {
                v.cpu.gpr[8] = input;
                v.cpu.gpr[9] = u64::MAX;
                v.cpu.set_flags(0xcd5);
                let flags = v.cpu.flags();
                let low = u64::from(input as u32);
                let base = if wide { input } else { low };
                assert_eq!(v.run(), Ok(base));
                assert_eq!(v.cpu.gpr[8], input);
                assert_eq!(v.cpu.gpr[9], low);
                assert_eq!(
                    (v.cpu.fs, v.cpu.gs),
                    if gs { (0, base) } else { (base, teb) }
                );
                assert_eq!(v.cpu.selectors, selectors);
                assert_eq!((v.image.teb, v.cpu.teb, v.cpu.flags()), (teb, teb, flags));
            }
        }
        for input in [0x8000_0000_0000, 0xffff_7fff_ffff_ffff, 1 << 56] {
            let mut v = vm(&[0x90, 0xf3, 0x48, 0x0f, 0xae, 0xd3 | s, 0xc3]);
            v.cpu.gpr[3] = input;
            v.cpu.fs = 0x200;
            let before = v.cpu.clone();
            assert_eq!(v.run(), Err(format!("invalid segment value {input:#x}")));
            assert_eq!((v.ip, v.steps, v.cpu.fault), (v.image.entry + 1, 1, input));
            assert_eq!(
                (v.cpu.fs, v.cpu.gs, v.cpu.flags()),
                (before.fs, before.gs, before.flags())
            );
        }
    }
}

#[test]
fn linear_address_wraps_after_truncating_only_the_offset() {
    for seg in [0x64, 0x65] {
        for split in [false, true] {
            let write = if seg == 0x64 { 0xd0 } else { 0xd8 };
            let mut v = vm(&[
                0xf3, 0x49, 0x0f, 0xae, write, seg, 0x67, 0x48, 0x89, 0x74, 0xbb,
                8, // [ebx+edi*4+8] = rsi
                seg, 0x48, 0x8b, 0x43, 12, // rax = [rbx+12]
                seg, 0x67, 0x48, 0x8d, 0x5c, 0xbb, 8, // lea rbx, [ebx+edi*4+8]
                0xc3,
            ]);
            v.split_stores = split;
            let p = v.image.gs + 0x403;
            let value = 0x4142_4344_4546_4748;
            v.cpu.gpr[8] = p;
            v.cpu.gpr[3] = (-12i64) as u64;
            v.cpu.gpr[7] = 0x1_0000_0001;
            v.cpu.gpr[6] = value;
            assert_eq!(v.run(), Ok(value));
            assert_eq!(v.image.read64(p), Ok(value));
            assert_eq!(v.cpu.gpr[3], 0);
        }
        let mut v = vm(&[seg, 0x67, 0x48, 0x8b, 4, 0x25, 0xf0, 0xff, 0xff, 0xff, 0xc3]);
        let p = v.image.gs + 0x403;
        let base = p - 0xffff_fff0;
        if seg == 0x64 {
            v.cpu.fs = base;
        } else {
            v.cpu.gs = base;
        }
        v.image.put64(p, 6).unwrap();
        assert_eq!(v.run(), Ok(6));
    }
}

#[test]
fn selector_access_uses_a_word_and_only_reload_replaces_the_base() {
    for prefix in [&[][..], &[0x66], &[0x48]] {
        for s in [0, 2, 3, 4, 5] {
            for operand in [0xc3, 0x03] {
                let code = [
                    prefix,
                    &[0x8e, operand | s << 3],
                    prefix,
                    &[0x8c, 0xc0 | s << 3, 0xc3],
                ]
                .concat();
                let mut v = vm(&code);
                let p = v.image.base + v.image.main_len as u64 - 2;
                for sel in [0u16, 3, 0x20, 0x23, 0x28, 0x2b, 0x33, 0x53] {
                    if s == 2 && !matches!(sel, 0x2b | 0x53) {
                        continue;
                    }
                    let word = u64::from(sel);
                    let pos = v.image.offset(p, 2).unwrap();
                    v.image.mem[pos..pos + 2].copy_from_slice(&sel.to_le_bytes());
                    v.cpu.gpr[3] = if operand == 3 { p } else { word | !0xffff };
                    v.cpu.gpr[0] = u64::MAX;
                    v.cpu.gs = v.image.gs;
                    v.cpu.fs = 0x4344_4546_4748;
                    v.cpu.set_flags(0xcd5);
                    let before = v.cpu.clone();
                    let result = if prefix == [0x66] {
                        word | !0xffff
                    } else {
                        word
                    };
                    assert_eq!(v.run(), Ok(result), "{code:x?} {word:#x}");
                    assert_eq!(v.cpu.fs, if s == 4 { 0 } else { before.fs });
                    assert_eq!(v.cpu.gs, if s == 5 { 0 } else { before.gs });
                    assert_eq!(v.cpu.flags(), before.flags());
                }
            }
        }
    }
}

#[test]
fn invalid_selector_fault_preserves_flags_registers_and_stack() {
    for (op, sel) in [
        (0xd3, 0),
        (0xd3, 0x28),
        (0xd3, 0x33),
        (0xe3, 0x2f),
        (0xeb, 0x10),
        (0xdb, 0xffff),
    ] {
        let mut v = vm(&[0x39, 0xc0, 0x8e, op, 0x31, 0xff, 0xc3]);
        let selectors = v.cpu.selectors;
        v.cpu.gpr[3] = sel | !0xffff;
        v.cpu.gpr[7] = 5;
        assert_eq!(v.run(), Err(format!("invalid segment value {sel:#x}")));
        assert_eq!(v.cpu.flags(), 0x246);
        assert_eq!((v.ip, v.steps), (v.image.entry + 2, 1));
        assert_eq!(v.cpu.selectors, selectors);
        assert_eq!((v.cpu.gpr[7], v.cpu.gs), (5, v.image.gs));
    }
    for prefix in [&[][..], &[0x66]] {
        let mut v = vm(&[prefix, &[0x0f, 0xa9, 0xc3]].concat());
        let before = v.cpu.selectors;
        assert_eq!(v.run(), Err("invalid segment value 0xff00".into()));
        assert_eq!(
            (v.cpu.gpr[4], v.cpu.gs, v.cpu.selectors),
            (v.image.stack, v.image.gs, before)
        );
    }
}

#[test]
fn pushes_and_pops_use_the_encoded_width_and_independent_bases() {
    for (prefix, width) in [(&[][..], 8), (&[0x66][..], 2)] {
        for (push, pop, sel) in [(0xa0, 0xa9, 0x53), (0xa8, 0xa1, 0x2b)] {
            let mut v = vm(&[
                prefix,
                &[0x0f, push, 0x48, 0x89, 0xe0],
                prefix,
                &[0x0f, pop, 0xc3],
            ]
            .concat());
            v.cpu.set_flags(0xcd5);
            v.cpu.fs = 0x1337;
            let before = v.cpu.clone();
            let p = v.image.stack - 8;
            v.image.put64(p, u64::MAX).unwrap();
            assert_eq!(v.run(), Ok(v.image.stack - width));
            assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
            assert_eq!(
                v.image.read64(p),
                Ok(if width == 8 {
                    sel
                } else {
                    (sel << 48) | 0xffff_ffff_ffff
                })
            );
            let context = v.cpu.selectors.context();
            assert_eq!((context[3], context[4]), (sel as u16, sel as u16));
            assert_eq!(
                (v.cpu.fs, v.cpu.gs),
                if pop == 0xa9 {
                    (before.fs, 0)
                } else {
                    (0, before.gs)
                }
            );
            assert_eq!(v.cpu.flags(), before.flags());
        }
    }
}

#[test]
fn limit_uses_guest_descriptors_and_updates_only_zf() {
    for prefix in [&[][..], &[0x66], &[0x48]] {
        for operand in [0xc3, 3] {
            let mut v = vm(&[prefix, &[0x0f, 3, operand, 0xc3]].concat());
            let p = v.image.gs + 0x405;
            for id in [0, 5, 63] {
                v.cpu.processor = id;
                for sel in [
                    0u64, 3, 4, 0x13, 0x20, 0x23, 0x28, 0x2b, 0x2f, 0x33, 0x40, 0x50, 0x53, 0xffff,
                ] {
                    let limit = match sel & !3 {
                        0x20 | 0x28 => Some(0xffff_ffff),
                        0x30 => Some(0),
                        0x50 => Some(id << 14 | 0x3c00),
                        _ => None,
                    };
                    let old = 0x1234_5678_9abc_def0;
                    v.image.put64(p, sel | !0xffff).unwrap();
                    v.cpu.gpr[3] = if operand == 3 { p } else { sel | !0xffff };
                    v.cpu.gpr[0] = old;
                    v.cpu.set_flags(0xc95 | u64::from(limit.is_none()) << 6);
                    let expected_flags = v.cpu.flags() ^ 0x40;
                    let result = limit.map_or(old, |l| {
                        if prefix == [0x66] {
                            (old & !0xffff) | (l & 0xffff)
                        } else {
                            l
                        }
                    });
                    assert_eq!(v.run(), Ok(result), "selector={sel:x} prefix={prefix:x?}");
                    assert_eq!(v.cpu.flags(), expected_flags);
                }
            }
        }
    }
}

#[test]
fn faults_never_commit_a_partial_segment_access() {
    for op in [
        &[0x8e, 0x2b][..],
        &[0x48, 0x0f, 3, 3],
        &[0x8c, 0x23],
        &[0x48, 0x89, 3],
    ] {
        let mut v = vm(&[&[0x90, 0x64][..], op, &[0xc3]].concat());
        let end = v.image.base + v.image.main_len as u64;
        let p = v.image.offset(end - 1, 1).unwrap();
        v.image.mem[p] = 0x2b;
        v.cpu.fs = end - 7;
        v.cpu.gpr[3] = 6;
        v.cpu.gpr[0] = 0xdead_beef;
        v.cpu.set_flags(0xcd5);
        let before = v.cpu.clone();
        assert!(v.run().unwrap_err().contains("memory access"));
        assert_eq!(
            (v.ip, v.steps, v.cpu.fault),
            (v.image.entry + 1, 1, end - 1)
        );
        assert_eq!(
            (v.cpu.gpr[0], v.cpu.gs, v.cpu.selectors, v.cpu.flags()),
            (before.gpr[0], before.gs, before.selectors, before.flags())
        );
        assert_eq!(v.image.mem[p], 0x2b);
    }
    for op in [0xa0, 0xa1, 0xa8, 0xa9] {
        let mut v = vm(&[0x48, 0x89, 0xdc, 0x0f, op, 0xc3]);
        v.cpu.gpr[3] = 3;
        let before = v.cpu.clone();
        assert!(v.run().unwrap_err().contains("memory access"));
        assert_eq!((v.ip, v.cpu.gpr[4]), (v.image.entry + 3, 3));
        assert_eq!(
            v.cpu.fault,
            if op & 1 == 0 { 3u64.wrapping_sub(8) } else { 3 }
        );
        assert_eq!((v.cpu.gs, v.cpu.selectors), (before.gs, before.selectors));
    }
}

#[test]
fn fs_indexed_string_bit_and_gather_use_guest_memory() {
    let mut v = vm(&[
        0xf3, 0x49, 0x0f, 0xae, 0xd0, // wrfsbase r8
        0x64, 0x67, 0xf0, 0x0f, 0xab, 0x3b, // lock bts [fs:ebx],edi
        0x64, 0x67, 0xd7, // xlat [fs:ebx+al]
        0x0f, 0xb6, 0xd0, // movzx edx, al
        0x64, 0x67, 0xac, // lodsb [fs:esi]
        0x64, 0x67, 0xc4, 0xe2, 0x69, 0x93, 4, 0x8d, 0, 0, 0, 0, // vgatherqps
        0xc3,
    ]);
    let p = v.image.gs + 0x500;
    v.image.put64(p, 0x8877_6655_4433_2200).unwrap();
    v.cpu.gpr[8] = p;
    v.cpu.gpr[0] = 1;
    v.cpu.gpr[3] = 0xffff_ffff;
    v.cpu.gpr[7] = 11;
    v.cpu.gpr[6] = 0x1_0000_0001;
    v.cpu.ymm[1] = [1 << 32, (1 << 32) + 1, 0, 0];
    v.cpu.ymm[2] = [u64::MAX; 4];
    assert_eq!(v.run(), Ok(0x22));
    assert_eq!(v.cpu.gpr[2], 8);
    assert_eq!(v.cpu.gpr[6], 2);
    assert_eq!(v.cpu.ymm[0], [0x8877_6655_4433_2208, 0, 0, 0]);
    assert_eq!(v.cpu.ymm[2], [0; 4]);
}

#[test]
fn null_ldtr_and_selector_stores_write_two_bytes_to_memory() {
    for prefix in [&[][..], &[0x66], &[0x48]] {
        let mut v = vm(&[
            prefix,
            &[0x0f, 0, 0xc0],
            prefix,
            &[0x0f, 0, 3],
            prefix,
            &[0x8c, 0x6b, 3, 0xc3],
        ]
        .concat());
        let p = v.image.gs + 0x401;
        v.image.put64(p, u64::MAX).unwrap();
        v.cpu.gpr[3] = p;
        v.cpu.gpr[0] = u64::MAX;
        assert_eq!(v.run(), Ok(if prefix == [0x66] { !0xffff } else { 0 }));
        assert_eq!(v.image.read64(p), Ok(0xffff_ff00_2bff_0000));
    }
}

#[test]
fn compatibility_teb_limit_tracks_the_virtual_processor() {
    let mut v = vm(&[
        0x48, 0xc7, 0xc1, 0xfe, 0xff, 0xff, 0xff, // current thread
        0x4c, 0x89, 0xc2, 0x48, 0x83, 0xec, 40, 0xff, 0xd3, 0x48, 0x83, 0xc4, 40, 0xb8, 0x53, 0, 0,
        0, 0x0f, 3, 0xc0, 0xc1, 0xe8, 14, 0xf3, 0x41, 0x0f, 0xc7, 0xf8, 0xc3,
    ]);
    v.image.imports.insert(
        crate::pe::IMPORTS,
        "kernel32.dll!SetThreadAffinityMask".into(),
    );
    v.cpu.gpr[3] = crate::pe::IMPORTS;
    for id in [0, u64::from(crate::win::logical_processors() - 1), 0] {
        v.cpu.gpr[8] = 1 << id;
        assert_eq!(v.run(), Ok(id));
        assert_eq!(v.cpu.gpr[8], id);
    }
}

#[test]
fn switching_threads_preserves_private_bases_selectors_and_teb() {
    use crate::pe::IMPORTS;
    let mut code = vec![
        0x48, 0x83, 0xec, 56, 0x31, 0xc0, 0x48, 0x89, 0x44, 0x24, 32, 0x48, 0x89, 0x44, 0x24, 40,
        0x4c, 0x8b, 0x43, 24, 0x49, 0x89, 0xd9, // r8 = worker, r9 = data
        0xf3, 0x48, 0x0f, 0xae, 0xd3, 0xf3, 0x48, 0x0f, 0xae, 0xdb, // both bases = data
        0xb8, 0x23, 0, 0, 0, 0x8e, 0xd8, // ds = 23h
        0xff, 0x13, // CreateThread
        0x48, 0x89, 0xc1, 0xba, 0xff, 0xff, 0xff, 0xff, 0xff, 0x53, 8, // WaitForSingleObject
        0xf3, 0x48, 0x0f, 0xae, 0xc8, 0x48, 0x83, 0xc4, 56, 0xc3,
    ];
    let worker = code.len() as u64;
    code.extend([
        0x53, 0x48, 0x83, 0xec, 32, 0x48, 0x89, 0xcb, 0xf3, 0x48, 0x0f, 0xae, 0xc0, 0x48, 0x89,
        0x43, 32, // initial FS
        0xf3, 0x48, 0x0f, 0xae, 0xc8, 0x48, 0x89, 0x43, 40, // initial GS
        0x65, 0x48, 0x8b, 4, 0x25, 0x30, 0, 0, 0, 0x48, 0x89, 0x43, 48, 0x8c, 0xd8, 0x48, 0x89,
        0x43, 56, // initial DS
        0xb8, 0x53, 0, 0, 0, 0x8e, 0xd8, 0x48, 0x8d, 0x43, 8, 0xf3, 0x48, 0x0f, 0xae, 0xd0, 0x48,
        0x8d, 0x43, 16, 0xf3, 0x48, 0x0f, 0xae, 0xd8, 0xff, 0x53, 16, // SwitchToThread
        0xf3, 0x48, 0x0f, 0xae, 0xc0, 0x48, 0x89, 0x43, 64, 0xf3, 0x48, 0x0f, 0xae, 0xc8, 0x48,
        0x89, 0x43, 72, 0x8c, 0xd8, 0x48, 0x89, 0x43, 80, 0x48, 0x83, 0xc4, 32, 0x5b, 0xc3,
    ]);
    let mut v = vm(&code);
    let data = v.image.stack - 1024;
    let teb = v.image.teb;
    for (index, name) in ["CreateThread", "WaitForSingleObject", "SwitchToThread"]
        .into_iter()
        .enumerate()
    {
        let target = IMPORTS + index as u64 * 16;
        v.image
            .imports
            .insert(target, format!("kernel32.dll!{name}").into());
        v.image.put64(data + index as u64 * 8, target).unwrap();
    }
    v.image.put64(data + 24, v.image.entry + worker).unwrap();
    v.image.put64(data + 32, u64::MAX).unwrap();
    v.cpu.gpr[3] = data;
    assert_eq!(v.run(), Ok(data));
    assert_eq!(v.thread_counts().0, 2);
    assert!(v.thread_counts().1 >= 4);
    assert_eq!(
        (v.cpu.fs, v.cpu.gs, v.cpu.teb, v.image.teb),
        (data, data, teb, teb)
    );
    assert_eq!(v.cpu.selectors.context()[1], 0x23);
    let child = v.image.read64(data + 40).unwrap();
    assert_ne!(child, teb);
    assert_ne!(child, 0);
    for (offset, value) in [
        (32, 0),
        (48, child),
        (56, 0x2b),
        (64, data + 8),
        (72, data + 16),
        (80, 0x53),
    ] {
        assert_eq!(v.image.read64(data + offset), Ok(value), "offset={offset}");
    }
}

fn map_page(v: &mut crate::vm::Vm<'_>, start: u64, byte: u8) -> usize {
    let offset = v.image.mem.len();
    v.image.mem.resize(offset + 4096, byte);
    v.image.windows.push(crate::pe::Window {
        start,
        size: 4096,
        offset,
        protection: 4,
    });
    offset
}

#[test]
fn segmented_strings_wrap_esi_before_adding_the_base_and_leave_es_flat() {
    for seg in [0x64, 0x65] {
        for reverse in [false, true] {
            for width in [1usize, 2, 4, 8] {
                for (op, prefix) in [(0xa4, 0xf3), (0xa6, 0xf3), (0xa6, 0xf2)] {
                    let mut code = vec![0x4c, 0x89, 0xc1, seg, 0x67, prefix];
                    if width == 2 {
                        code.push(0x66);
                    }
                    if width == 8 {
                        code.push(0x48);
                    }
                    code.extend([op + u8::from(width != 1), 0xc3]);
                    let mut v = vm(&code);
                    let base = 0x5_0000_0000;
                    if seg == 0x64 {
                        v.cpu.fs = base;
                    } else {
                        v.cpu.gs = base;
                    }
                    map_page(&mut v, base + 0xffff_f000, 0x11);
                    map_page(&mut v, base, 0x22);
                    let dest = 0x2000_0000;
                    let out = map_page(&mut v, dest, 0);
                    let pos = if reverse { width } else { 0 };
                    let offset = if reverse {
                        0
                    } else {
                        0x1_0000_0000 - width as u64
                    };
                    if op == 0xa6 && prefix == 0xf3 {
                        v.image.mem[out..out + width].fill(0x11);
                        v.image.mem[out + width..out + 2 * width].fill(0x22);
                    }
                    v.cpu.set_flags(if reverse { 0xcd5 } else { 0x8d5 });
                    let before = v.cpu.flags();
                    v.cpu.gpr[6] = (1 << 33) | offset;
                    v.cpu.gpr[7] = (1 << 34) | dest | pos as u64;
                    v.cpu.gpr[8] = (1 << 32) | 2;
                    assert_eq!(v.run(), Ok(0), "{code:x?} reverse={reverse}");
                    assert_eq!(v.cpu.gpr[1], 0);
                    let step = if reverse {
                        -(2 * width as i64)
                    } else {
                        2 * width as i64
                    };
                    assert_eq!(
                        v.cpu.gpr[6],
                        u64::from(offset.wrapping_add_signed(step) as u32)
                    );
                    assert_eq!(v.cpu.gpr[7], (dest + pos as u64).wrapping_add_signed(step));
                    if op == 0xa4 {
                        assert_eq!(&v.image.mem[out..out + width], &[0x11; 8][..width]);
                        assert_eq!(
                            &v.image.mem[out + width..out + width * 2],
                            &[0x22; 8][..width]
                        );
                        assert_eq!(v.cpu.flags(), before);
                    } else {
                        assert_eq!(v.cpu.flags() & 0x41, if prefix == 0xf3 { 0x40 } else { 0 });
                    }
                }
            }
        }
    }
}

#[test]
fn short_address_rep_fault_keeps_completed_elements_and_zero_count_skips_memory() {
    for op in [0xa4, 0xa6] {
        for count in [0, 2] {
            let mut v = vm(&[0x4c, 0x89, 0xc1, 0x64, 0x67, 0xf3, op, 0xc3]);
            v.cpu.fs = 0x5_0000_0000;
            let dest = 0x2000_0000;
            let out = map_page(&mut v, dest, 0xa5);
            let base = v.cpu.fs;
            map_page(&mut v, base, 0xa5);
            v.cpu.gpr[6] = if count == 0 { u64::MAX } else { 4095 };
            v.cpu.gpr[7] = dest;
            v.cpu.gpr[8] = 1 << 32 | count;
            v.cpu.set_flags(0x895);
            let flags = v.cpu.flags();
            if count == 0 {
                assert_eq!(v.run(), Ok(0));
                assert_eq!(
                    (v.cpu.gpr[1], v.cpu.gpr[6], v.cpu.gpr[7]),
                    (1 << 32, u64::MAX, dest)
                );
                assert_eq!(v.cpu.flags(), flags);
            } else {
                if op == 0xa4 {
                    v.image.mem[out..out + 2].fill(0x56);
                }
                assert!(v.run().unwrap_err().contains("memory access"));
                assert_eq!((v.ip, v.cpu.fault), (v.image.entry + 3, base + 4096));
                assert_eq!(
                    (v.cpu.gpr[1], v.cpu.gpr[6], v.cpu.gpr[7]),
                    (1, 4096, dest + 1)
                );
                if op == 0xa4 {
                    assert_eq!(&v.image.mem[out..out + 2], &[0xa5, 0x56]);
                }
            }
        }
    }
}

#[test]
fn segmented_copy_and_compare_stop_at_the_first_mismatch() {
    for short in [false, true] {
        for prefix in [0x64, 0x65] {
            let size = if short { &[0x67][..] } else { &[] };
            let mut v = vm(&[
                &[0xb9, 4, 0, 0, 0, prefix][..],
                size,
                &[0xf3, 0xa4],
                &[
                    0x48, 0x83, 0xee, 4, 0x48, 0x83, 0xef, 4, 0xc6, 0x47, 1, 0xee,
                ],
                &[0xb9, 4, 0, 0, 0, prefix],
                size,
                &[0xf3, 0xa6, 0xc3],
            ]
            .concat());
            let base = v.image.gs + 0x500;
            if prefix == 0x64 {
                v.cpu.fs = base;
            } else {
                v.cpu.gs = base;
            }
            v.image.put64(base + 2, 0x44332211).unwrap();
            let dst = 0x2000_0000;
            let out = map_page(&mut v, dst, 0);
            v.cpu.gpr[6] = 2;
            v.cpu.gpr[7] = dst;
            assert_eq!(v.run(), Ok(0));
            assert_eq!(&v.image.mem[out..out + 4], &[0x11, 0xee, 0x33, 0x44]);
            assert_eq!((v.cpu.gpr[6], v.cpu.gpr[7], v.cpu.gpr[1]), (4, dst + 2, 2));
            assert_eq!(v.cpu.flags() & 0x41, 1);
        }
    }
}
