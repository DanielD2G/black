use super::*;
use crate::{
    jit2::{compile, flow},
    native::Cpu,
};
use std::{fs, time::Instant};

#[test]
fn saved_code_depends_on_the_space_for_module_handles() {
    let key = |gib| fingerprint([0; 32], (0, 0), gib << 30).unwrap();
    assert_ne!(key(64usize), key(128));
    assert_ne!(key(128), key(192));
}

struct Scratch(PathBuf);
impl Scratch {
    fn new(name: &str) -> Self {
        Self(PathBuf::from(format!(
            ".local/cycles/aot-test-{}-{name}",
            std::process::id()
        )))
    }
    fn cache(&self) -> Cache {
        Cache {
            store: Some(disk::Store::isolated(self.0.clone())),
            started: true,
            modules: Default::default(),
        }
    }
    fn file(&self) -> PathBuf {
        fs::read_dir(&self.0)
            .unwrap()
            .flatten()
            .map(|d| d.path())
            .find(|p| p.extension().is_some_and(|x| x == "n2"))
            .unwrap()
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fresh(image: &Image, ip: u64) -> Emit {
    memory::with_image(image, || {
        stats::startup(|| {
            compile(
                ip,
                |p| {
                    let b = image.code(p).ok()?;
                    Some(b[..b.len().min(15)].to_vec())
                },
                |p, t| t <= p,
            )
        })
    })
    .unwrap()
}

#[test]
fn rejects_wrong_key_changed_source_and_tampering() {
    let tmp = Scratch::new("corrupt");
    let mut image = Image::parse(&crate::tests::pe(&[0xeb, 30])).unwrap();
    image.mem[4096 + 32] = 0xc3;
    let ip = image.entry;
    let mut cold = tmp.cache();
    cold.start(&image);
    cold.finish();
    let path = tmp.file();
    let data = fs::read(&path).unwrap();
    let mut warm = tmp.cache();
    let (e, src) = warm.lookup(&image, ip).unwrap();
    assert!(src.len() >= 2 && e.startup);
    image.mem[4096 + 32] = 0x90;
    assert!(warm.lookup(&image, ip).is_none());
    image.mem[4096 + 32] = 0xc3;
    assert!(warm.lookup(&image, ip).is_some());
    drop(warm);
    for i in [0, 5, 36, data.len() - 1] {
        let mut bad = data.clone();
        bad[i] ^= 1;
        fs::write(&path, bad).unwrap();
        assert!(tmp.cache().lookup(&image, ip).is_none());
    }
    fs::write(&path, &data[..data.len() - 1]).unwrap();
    assert!(tmp.cache().lookup(&image, ip).is_none());
    fs::write(&path, &data).unwrap();
    fs::write(tmp.0.join("unit.key"), [0x55; 32]).unwrap();
    assert!(tmp.cache().lookup(&image, ip).is_none());
}

#[test]
fn relocates_fault_ips_and_exits_but_rejects_embedded_vas() {
    for (code, movable) in [
        (&b"\x48\x8b\x07\xc3"[..], true),
        (&b"\x48\x8d\x05\x04\0\0\0\xc3"[..], false),
        (&b"\xe8\x20\0\0\0\xc3"[..], true),
        // mov eax,0x5000; call rax
        (&b"\xb8\0\x50\0\0\xff\xd0"[..], false),
    ] {
        let mut bytes = crate::tests::pe(code);
        let image = Image::parse(&bytes).unwrap();
        let e = fresh(&image, image.entry);
        let encoded = format::encode(
            &image,
            image.base,
            8192,
            &e,
            &[(image.entry, image.code(image.entry).unwrap().to_vec())],
        )
        .unwrap();
        bytes[0x98 + 24..0x98 + 32].copy_from_slice(&0x180000000u64.to_le_bytes());
        let shifted = Image::parse(&bytes).unwrap();
        let hit = format::decode(&encoded, &shifted, shifted.base, shifted.entry);
        assert_eq!(hit.is_some(), movable);
        if let Some((actual, src)) = hit {
            let expected = fresh(&shifted, shifted.entry);
            if code[0] == 0xe8 {
                let mut stack = [0u64; 2];
                let mut cpu = Cpu::default();
                cpu.gpr[4] = 16;
                let pc =
                    unsafe { flow::publish_once(&actual).run(&mut cpu, stack.as_mut_ptr().cast()) };
                assert_eq!(pc, shifted.entry + 37);
                assert_eq!(stack[1], shifted.entry + 5);
                assert_eq!(cpu.gpr[4], 8);
            }
            assert_eq!(
                format::encode(&shifted, shifted.base, 8192, &actual, &src),
                format::encode(&shifted, shifted.base, 8192, &expected, &src)
            );
        }
    }
}

// One PE with disconnected functions known only through its exception table.
// BLACK_AOT_CASES controls the size of the seeded differential corpus.
#[test]
fn fuzz_mapped_against_fresh() {
    let tmp = Scratch::new("diff");
    let cases: usize = std::env::var("BLACK_AOT_CASES").map_or(256, |s| s.parse().unwrap());
    assert!((1..=65536).contains(&cases));
    let mut seed = 0x6253_d198_4a26_7dfbu64;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    const STRIDE: usize = 96;
    let mut pe = crate::tests::pe(&[0xc3]);
    let len = (cases * (STRIDE + 12)).next_multiple_of(4096);
    pe.resize(512 + len, 0xcc);
    let mut put =
        |p: usize, value: usize| pe[p..p + 4].copy_from_slice(&(value as u32).to_le_bytes());
    put(0x98 + 56, len + 4096);
    put(0x98 + 240 + 8, len);
    put(0x98 + 240 + 16, len);
    put(0x98 + 112 + 24, 4096 + cases * STRIDE);
    put(0x98 + 112 + 28, cases * 12);
    for k in 0..cases {
        let mut code = Vec::new();
        for _ in 0..16 {
            let x = random();
            match x % 9 {
                0 => code.extend([0x48, 0x01, 0xc8]),
                1 => code.extend([0x48, 0x83, 0xf0, x as u8]),
                2 => code.extend([0x0f, 0x57, 0xc1]),
                3 => code.extend([0x48, 0x89, 0x47, (x & 63) as u8]),
                4 => code.extend([0x48, 0x8b, 0x4f, (x & 63) as u8]),
                5 => code.extend([0x48, 0xc1, 0xc0, (x & 63) as u8]),
                6 => code.extend([0x66, 0x0f, 0xfe, 0xc1]),
                7 => code.extend([0x0f, 0x95, 0xc2]),
                _ => code.extend([0x48, 0x0f, 0xaf, 0xd0]),
            }
        }
        code.extend([0xff, 0xe3]); // jmp rbx
        let off = 512 + k * STRIDE;
        pe[off..off + code.len()].copy_from_slice(&code);
        let p = 512 + cases * STRIDE + k * 12;
        let begin = (4096 + k * STRIDE) as u32;
        pe[p..p + 4].copy_from_slice(&begin.to_le_bytes());
        pe[p + 4..p + 8].copy_from_slice(&(begin + code.len() as u32).to_le_bytes());
    }
    let image = Image::parse(&pe).unwrap();
    let mut cache = tmp.cache();
    let start = Instant::now();
    cache.start(&image);
    cache.finish();
    let cold = start.elapsed();
    let mut cache = tmp.cache();
    let t = Instant::now();
    cache.start(&image);
    let mapped = t.elapsed();
    let mut lookup = std::time::Duration::ZERO;
    let mut compile = lookup;
    for k in 0..cases {
        let ip = image.entry + (k * STRIDE) as u64;
        let t = Instant::now();
        let (cached, src) = cache
            .lookup(&image, ip)
            .unwrap_or_else(|| panic!("miss {k}"));
        lookup += t.elapsed();
        let t = Instant::now();
        let fresh = fresh(&image, ip);
        compile += t.elapsed();
        assert_eq!(cached.count, 17);
        assert_eq!(
            format::encode(&image, image.base, len + 4096, &cached, &src),
            format::encode(&image, image.base, len + 4096, &fresh, &src)
        );
        // publish_once has no statistics buffer and must not enter an
        // instrumented trace. Compare its full wire representation above.
        if stats::enabled() {
            continue;
        }
        let a = flow::publish_once(&cached);
        let b = flow::publish_once(&fresh);
        for _ in 0..8 {
            let mut cpu = Cpu {
                gpr: std::array::from_fn(|_| random()),
                ymm: std::array::from_fn(|_| std::array::from_fn(|_| random())),
                ..Default::default()
            };
            cpu.gpr[7] = 0;
            cpu.set_flags(random());
            let mut other = cpu.clone();
            let mut data: [u8; 80] = std::array::from_fn(|_| random() as u8);
            let mut copy = data;
            // All memory accesses are [rdi+0..63], at most eight bytes.
            let left = unsafe { a.run(&mut cpu, data.as_mut_ptr()) };
            let right = unsafe { b.run(&mut other, copy.as_mut_ptr()) };
            assert_eq!(left, right, "ip case {k}");
            assert_eq!(cpu, other, "state case {k}");
            assert_eq!(data, copy, "memory case {k}");
        }
    }
    eprintln!("AOT cases={cases} cold={cold:?} map={mapped:?} lookup={lookup:?} fresh={compile:?}");
}

#[test]
fn memory_order_is_part_of_disk_and_worker_identity() {
    let tmp = Scratch::new("order");
    // MOV EAX,[RCX] / MOV [RCX+4],EAX / RET.
    let image = Image::parse(&crate::tests::pe(&[0x8b, 1, 0x89, 0x41, 4, 0xc3])).unwrap();
    let mut cold = tmp.cache();
    for mode in [0, 1, 2] {
        crate::tso::with_mode(mode, || cold.start(&image));
    }
    cold.finish();
    let mut warm = tmp.cache();
    let mut stored: Vec<Vec<u8>> = vec![];
    for mode in [2, 0, 1] {
        crate::tso::with_mode(mode, || {
            let (e, src) = warm.lookup(&image, image.entry).unwrap();
            let expected = fresh(&image, image.entry);
            let access = |emit: &Emit| {
                emit.sites
                    .iter()
                    .map(|s| emit.words[s.word])
                    .collect::<Vec<_>>()
            };
            assert_eq!(access(&e), access(&expected));
            assert_eq!(e.sites.len(), 3);
            let barriers = e
                .words
                .iter()
                .filter(|w| matches!(**w, 0xd5033bbf | 0xd50339bf | 0xd5033abf))
                .count();
            assert_eq!(barriers, [0, 3, 6][mode as usize]);
            for wire in &stored {
                assert!(format::decode(wire, &image, image.base, image.entry).is_none());
            }
            stored.push(format::encode(&image, image.base, image.main_len, &e, &src).unwrap());
        });
    }
}

#[test]
fn budget_mode_is_part_of_the_cache_contract() {
    let tmp = Scratch::new("budget");
    let image = Image::parse(&crate::tests::pe(&[0x31, 0xc0, 0xc3])).unwrap();
    let mut wires = vec![];
    for mode in [true, false] {
        crate::jit2::with_unbounded(mode, || {
            let mut cold = tmp.cache();
            cold.start(&image);
            assert!(
                cold.modules[super::mode(&image)][0]
                    .shared()
                    .worker
                    .is_some()
            );
            cold.finish();
            let mut warm = tmp.cache();
            let (e, src) = warm.lookup(&image, image.entry).unwrap();
            assert_eq!(e.unbounded, mode);
            assert!(
                warm.modules[super::mode(&image)][0]
                    .shared()
                    .worker
                    .is_none()
            );
            wires.push(format::encode(&image, image.base, image.main_len, &e, &src).unwrap());
        });
    }
    for (mode, wire) in [false, true].into_iter().zip(wires) {
        crate::jit2::with_unbounded(mode, || {
            assert!(format::decode(&wire, &image, image.base, image.entry).is_none());
        });
    }
}

#[test]
fn direct_edges_and_runtime_overlay_survive_a_second_open() {
    let tmp = Scratch::new("complete");
    // test ecx,ecx / je +3 / xor eax,eax / ret / mov eax,1 / ret
    let image = Image::parse(&crate::tests::pe(&[
        0x85, 0xc9, 0x74, 3, 0x31, 0xc0, 0xc3, 0xb8, 1, 0, 0, 0, 0xc3,
    ]))
    .unwrap();
    let mut cold = tmp.cache();
    cold.start(&image);
    cold.finish();
    let original = fs::read(tmp.file()).unwrap();
    let mut warm = tmp.cache();
    for offset in [0, 4, 7] {
        assert!(warm.lookup(&image, image.entry + offset).is_some());
    }
    let (mut e, source) = warm.lookup(&image, image.entry).unwrap();
    assert!(e.startup);
    e.startup = false;
    warm.record(&image, image.entry, &e, &source);
    warm.finish();
    assert_eq!(fs::read(tmp.file()).unwrap(), original);
    let mut second = tmp.cache();
    assert!(!second.lookup(&image, image.entry).unwrap().0.startup);
    assert!(second.lookup(&image, image.entry + 7).is_some());
    assert!(
        second.modules[super::mode(&image)][0]
            .shared()
            .worker
            .is_none()
    );
    drop(second);
    // A truncated overlay must not mask a valid static record.
    fs::write(tmp.file().with_extension("hot"), [0; 12]).unwrap();
    assert!(tmp.cache().lookup(&image, image.entry).unwrap().0.startup);
}

#[test]
fn unfinished_stream_does_not_replace_a_complete_module() {
    let tmp = Scratch::new("stream");
    let store = disk::Store::isolated(tmp.0.clone());
    let id = [0x42; 32];
    let file = store.module(id);
    let mut writer = file.writer().unwrap();
    for i in (0..5000_u32).rev() {
        writer.append(i, &i.to_le_bytes()).unwrap();
    }
    assert!(!store.module(id).mapped());
    writer.finish(&file).unwrap();
    let mut next = file.writer().unwrap();
    next.append(1, &[0xff]).unwrap();
    assert!(next.append(2, &[]).is_err());
    drop(next);
    let mapped = store.module(id);
    assert_eq!(mapped.len(), 5000);
    for i in 0..5000_u32 {
        assert_eq!(mapped.read(i).unwrap(), i.to_le_bytes());
    }
    assert!(mapped.read(5000).is_none());
    assert!(!store.module([0x43; 32]).mapped());
}

#[test]
fn timestamp_service_has_no_patchable_exit_and_resumes_at_a_cached_block() {
    let tmp = Scratch::new("service");
    let mut bytes = crate::tests::pe(&[0x0f, 0x31, 0xc3]);
    let image = Image::parse(&bytes).unwrap();
    let mut cold = tmp.cache();
    cold.start(&image);
    cold.finish();
    let mut warm = tmp.cache();
    let (e, source) = warm.lookup(&image, image.entry).unwrap();
    assert_eq!(e.count, 1);
    assert!(e.exits.is_empty());
    assert!(warm.lookup(&image, image.entry + 2).is_some());
    let wire = format::encode(&image, image.base, image.main_len, &e, &source).unwrap();
    bytes[0x98 + 24..0x98 + 32].copy_from_slice(&0x180000000u64.to_le_bytes());
    let shifted = Image::parse(&bytes).unwrap();
    assert!(format::decode(&wire, &shifted, shifted.base, shifted.entry).is_none());
}

#[test]
fn warm_baseline_rechecks_the_entire_prefetched_span() {
    let tmp = Scratch::new("baseline");
    let store = disk::Store::isolated(tmp.0.clone());
    let id = [0x3c; 32];
    let ip = 0x140001000;
    let original = [0xb8, 42, 0, 0, 0, 0xc3];
    let changed = [0xb8, 43, 0, 0, 0, 0xc3];
    let mut cold = Baseline::new(&store, id, false);
    assert!(cold.take(ip, &original).is_none());
    cold.record(ip, &original);
    cold.record(ip + 32, &original);
    drop(cold);
    assert_eq!(store.baseline(id).len(), 2);
    assert!(!store.module(id).mapped());
    let warm = Baseline::new(&store, id, true);
    let start = std::time::Instant::now();
    while warm.waiting() < 2 {
        assert!(
            start.elapsed().as_secs() < 20,
            "baseline compilation timed out"
        );
        std::thread::yield_now();
    }
    assert!(warm.take(ip, &changed).is_none());
    assert!(warm.take(ip + 64, &original).is_none());
    let mut pages = crate::native::Pages::new();
    let batch = warm.take(ip + 32, &original).unwrap();
    let block = batch.publish_one(&mut pages).unwrap();
    assert_eq!((&block.bytes[..], block.count), (&original[..], 2));
    // Each one is there once.
    assert!(warm.take(ip + 32, &original).is_none());
}

#[test]
fn shared_snapshot_becomes_visible_before_guest_shutdown() {
    let tmp = Scratch::new("shared");
    let image = Image::parse(&crate::tests::pe(&[0x31, 0xc0, 0xc3])).unwrap();
    let mut first = tmp.cache();
    let mut second = tmp.cache();
    first.start(&image);
    second.start(&image);
    let a = first.modules[super::mode(&image)][0].shared();
    let b = second.modules[super::mode(&image)][0].shared();
    assert!(std::ptr::eq(a, b));
    a.worker
        .as_ref()
        .unwrap()
        .lock()
        .unwrap()
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    assert!(b.file.get().unwrap().mapped());
    let (mut e, src) = first.lookup(&image, image.entry).unwrap();
    assert!(e.startup);
    e.startup = false;
    first.record(&image, image.entry, &e, &src);
    assert!(!second.lookup(&image, image.entry).unwrap().0.startup);
    first.finish();
    second.finish();
    let mut warm = tmp.cache();
    assert!(!warm.lookup(&image, image.entry).unwrap().0.startup);
    assert!(
        warm.modules[super::mode(&image)][0]
            .shared()
            .worker
            .is_none()
    );
}

#[test]
fn verifies_both_pages_even_outside_the_instruction_span() {
    let tmp = Scratch::new("cross-page");
    let mut bytes = crate::tests::pe(&[0xc3]);
    bytes.resize(512 + 8192, 0);
    for (offset, n) in [
        (16, 8190u32),
        (56, 12288),
        (240 + 8, 8192),
        (240 + 16, 8192),
    ] {
        bytes[0x98 + offset..0x98 + offset + 4].copy_from_slice(&n.to_le_bytes());
    }
    bytes[512 + 4094..512 + 4100].copy_from_slice(&[0xb8, 42, 0, 0, 0, 0xc3]);
    let mut image = Image::parse(&bytes).unwrap();
    let ip = image.entry;
    let mut cold = tmp.cache();
    cold.start(&image);
    cold.finish();
    let mut warm = tmp.cache();
    for offset in [4100, 9000] {
        assert!(warm.lookup(&image, ip).is_some());
        image.mem[offset] ^= 1;
        assert!(warm.lookup(&image, ip).is_none());
        image.mem[offset] ^= 1;
    }
}

#[test]
fn mixed_and_regular_overlays_are_distinct_in_unbounded_mode() {
    let tmp = Scratch::new("mixed");
    let image = Image::parse(&crate::tests::pe(&[0x89, 0x07, 0x31, 0xc0, 0xc3])).unwrap();
    let ip = image.entry;
    crate::jit2::with_unbounded(true, || {
        let mut cold = tmp.cache();
        for mixed in [false, true] {
            let t = memory::with_image(&image, || {
                crate::jit2::compiler::build(
                    ip,
                    Prediction::default(),
                    |p| image.code(p).ok(),
                    mixed,
                )
            });
            cold.record_variant(
                &image,
                ip,
                Prediction::default(),
                mixed,
                &t.emit.unwrap(),
                &t.source,
            );
        }
        cold.finish();
        let mut warm = tmp.cache();
        for mixed in [true, false] {
            let (e, _) = warm
                .lookup_variant(&image, ip, Prediction::default(), mixed, false)
                .unwrap();
            assert_eq!(e.unbounded, !mixed);
            assert_eq!(e.count == 1, mixed);
        }
    });
}

#[test]
fn large_android_modules_default_to_runtime_regions() {
    assert_eq!(walk_limit(None, true), 32 << 20);
    assert_eq!(walk_limit(Some("auto"), true), 32 << 20);
    assert_eq!(walk_limit(Some("1"), true), u64::MAX);
    assert_eq!(walk_limit(None, false), u64::MAX);
    assert_eq!(walk_limit(Some("hot"), false), 0);
}

#[test]
fn runtime_cache_survives_without_a_static_index_and_checks_source() {
    let tmp = Scratch::new("hot-only");
    let mut image = Image::parse(&crate::tests::pe(&[0x31, 0xc0, 0xc3])).unwrap();
    let ip = image.entry;
    let id = fingerprint(
        image.pe_hashes[0].2,
        memory::bounds(&image),
        image.jit_len(),
    )
    .unwrap();
    let open = |image: &Image| {
        let mut cache = tmp.cache();
        let store = cache.store.as_ref().unwrap();
        let slot = store.shared(id);
        let generation = slot.get_or_init(|| Shared::hot_only(store, id));
        assert!(generation.worker.is_none() && generation.file.get().is_none());
        cache.start(image);
        cache
    };
    let mut cold = open(&image);
    assert!(cold.lookup(&image, ip).is_none());
    let mut emitted = fresh(&image, ip);
    emitted.startup = false;
    cold.record(&image, ip, &emitted, &[(ip, vec![0x31, 0xc0, 0xc3])]);
    cold.finish();
    let mut warm = open(&image);
    assert!(!warm.store.as_ref().unwrap().module(id).mapped());
    assert!(!warm.lookup(&image, ip).unwrap().0.startup);
    image.mem[4096] ^= 1;
    assert!(warm.lookup(&image, ip).is_none());
}

#[test]
fn readers_keep_their_snapshot_and_a_full_overlay_stays_readable() {
    let tmp = Scratch::new("overlay-limit");
    let image = Image::parse(&crate::tests::pe(&[0x31, 0xc0, 0xc3])).unwrap();
    let ip = image.entry;
    let mut cache = tmp.cache();
    let id = fingerprint(
        image.pe_hashes[0].2,
        memory::bounds(&image),
        image.jit_len(),
    )
    .unwrap();
    let store = cache.store.as_ref().unwrap();
    let slot = store.shared(id);
    let shared = slot.get_or_init(|| Shared::hot_only(store, id));
    let mut e = fresh(&image, ip);
    let src = [(ip, vec![0x31, 0xc0, 0xc3])];
    e.startup = true;
    cache.record(&image, ip, &e, &src);
    let old = shared
        .pending
        .lock()
        .unwrap()
        .regions
        .values()
        .next()
        .unwrap()
        .clone();
    e.startup = false;
    cache.record(&image, ip, &e, &src);
    assert!(
        format::decode(&old, &image, image.base, ip)
            .unwrap()
            .0
            .startup
    );
    assert!(!cache.lookup(&image, ip).unwrap().0.startup);
    {
        let mut pending = shared.pending.lock().unwrap();
        assert_eq!(
            pending.bytes,
            pending.regions.values().next().unwrap().len()
        );
        // Leave one slot and fill it through the normal writer.
        for i in 0..HOT_REGIONS - 2 {
            pending.regions.insert(0x80000000 + i as u32, old.clone());
        }
    }
    cache.record(&image, ip + 1, &e, &src);
    assert!(shared.full.load(Ordering::Relaxed));
    e.startup = true;
    cache.record(&image, ip, &e, &src);
    assert!(!cache.lookup(&image, ip).unwrap().0.startup);
    shared.pending.lock().unwrap().regions.clear();
}
