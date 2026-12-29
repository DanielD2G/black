use super::*;

struct Guest {
    sys: System,
    img: Image,
    handle: u64,
}

impl Guest {
    fn new(max: u64) -> Self {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let handle = sys.create_heap(&mut img, 0, 0, max).unwrap();
        assert_ne!(handle, 0);
        Self { sys, img, handle }
    }

    fn cached() -> Self {
        let mut g = Self::new(0);
        g.sys.private_heaps.get_mut(&g.handle).unwrap().cache = Some(Bins::default());
        g
    }

    fn call(&mut self, op: &str, flags: u32, ptr: u64, size: u64) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[1] = self.handle;
        cpu.gpr[2] = flags.into();
        cpu.gpr[8] = ptr;
        cpu.gpr[9] = size;
        self.sys.private_heap(op, &cpu, &mut self.img).unwrap()
    }

    fn alloc(&mut self, size: u64) -> u64 {
        let ptr = self.call("HeapAlloc", 0, size, 0);
        assert_ne!(ptr, 0);
        ptr
    }

    fn free(&mut self, ptr: u64) {
        assert_eq!(self.call("HeapFree", 0, ptr, 0), 1);
    }
}

#[test]
#[ignore = "ARM64 microbenchmark, pass --ignored --nocapture"]
fn heap_pressure_cost() {
    use std::time::Instant;
    let mut samples = [0; 9];
    let mut peak = 0;
    for ns in &mut samples {
        let mut g = Guest::new(0);
        let start = Instant::now();
        let mut sum = 0;
        for i in 1..=128 {
            let n = (16 + i) * CHUNK;
            let p = g.alloc(n);
            g.img.put64(p + n - 8, i).unwrap();
            sum += g.img.read64(p + n - 8).unwrap();
            peak = peak.max(g.img.windows.len());
            g.free(p);
        }
        assert_eq!(g.call("HeapDestroy", 0, 0, 0), 1);
        *ns = start.elapsed().as_nanos();
        assert_eq!(sum, 8256);
    }
    samples.sort_unstable();
    eprintln!(
        "128 allocations + destroy: {} ns, peak windows {peak}",
        samples[4]
    );
}

#[test]
fn cached_neighbors_allow_in_place_growth_and_coalesce_before_extension() {
    let mut g = Guest::cached();
    let a = g.alloc(33);
    let b = g.alloc(64);
    let c = g.alloc(80);
    let guard = g.alloc(32);
    g.img.put64(a + 25, 77).unwrap();
    g.img.put64(c, 66).unwrap();
    g.img.put64(guard, 55).unwrap();
    g.free(c);
    g.free(b);
    assert_eq!(g.call("HeapReAlloc", IN_PLACE | ZERO, a, 192), a);
    assert_eq!(g.img.read64(a + 25), Ok(77));
    assert_eq!(g.img.read64(c), Ok(0));
    assert_eq!(g.img.read64(guard), Ok(55));
    assert_eq!(g.call("HeapReAlloc", IN_PLACE, a, 193), 0);
    assert_eq!(g.call("HeapSize", 0, a, 0), 192);
    g.free(a);
    g.free(guard);
    assert_eq!(g.alloc(CHUNK - 16), a);
    assert_eq!(g.sys.private_heaps[&g.handle].committed, CHUNK);
}

#[test]
fn free_returns_large_reservations_even_after_shrinking() {
    let mut g = Guest::new(0);
    let before = (g.img.windows.len(), g.sys.reservations.len());
    let p = g.alloc(2 << 20);
    assert_eq!(g.call("HeapReAlloc", IN_PLACE, p, 32), p);
    g.free(p);
    assert_eq!((g.img.windows.len(), g.sys.reservations.len()), before);
    assert!(g.img.offset(p, 1).is_err());
}

#[test]
fn sustained_fragmentation_preserves_contents_and_every_byte_of_the_free_index() {
    for mut g in [Guest::cached(), Guest::new(8 * CHUNK)] {
        let mut slots = [(0u64, 0u64); 96];
        let mut seed = 123u32;
        for round in 0..96 {
            for i in 0..slots.len() {
                let j = (i * 37 + round) % slots.len();
                let (p, size) = slots[j];
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let n = 16 + ((seed as u64 >> 12) % 8192);
                if p != 0 {
                    assert_eq!(g.img.read64(p), Ok(j as u64));
                    assert_eq!(g.img.read64(p + size - 8), Ok(size));
                    if seed & 3 == 0 {
                        g.free(p);
                        slots[j] = (0, 0);
                        continue;
                    }
                }
                let dst = if p == 0 {
                    g.call("HeapAlloc", ZERO, n, 0)
                } else {
                    g.call("HeapReAlloc", ZERO | (seed & IN_PLACE), p, n)
                };
                if dst == 0 {
                    if p != 0 {
                        assert_eq!(g.call("HeapSize", 0, p, 0), size);
                        assert_eq!(g.img.read64(p), Ok(j as u64));
                        assert_eq!(g.img.read64(p + size - 8), Ok(size));
                    }
                    continue;
                }
                if p != 0 {
                    assert_eq!(g.img.read64(dst), Ok(j as u64));
                    if seed & IN_PLACE != 0 {
                        assert_eq!(dst, p);
                    }
                }
                if n >= size + 8 {
                    assert_eq!(g.img.read64(dst + n - 8), Ok(0));
                }
                g.img.put64(dst, j as u64).unwrap();
                g.img.put64(dst + n - 8, n).unwrap();
                slots[j] = (dst, n);
            }
            let h = &g.sys.private_heaps[&g.handle];
            let mut spans: Vec<_> = h.live.iter().map(|(&p, &n)| (p, capacity(n))).collect();
            spans.extend(h.free.iter().map(|(&p, &n)| (p, n)));
            assert_eq!(h.by_size.len(), h.free.len());
            assert!(h.free.iter().all(|(&p, &n)| h.by_size.contains(&(n, p))));
            if let Some(cache) = &h.cache {
                for (&n, bin) in &cache.slots {
                    spans.extend(bin.iter().map(|&p| (p, n)));
                }
            }
            spans.sort_unstable();
            assert!(spans.windows(2).all(|w| w[0].0 + w[0].1 <= w[1].0));
            assert_eq!(spans.iter().map(|&(_, n)| n).sum::<u64>() + 16, h.committed);
        }
        assert_eq!(g.call("HeapDestroy", 0, 0, 0), 1);
        assert!(g.sys.private_heaps.is_empty());
        assert!(g.img.windows.is_empty());
    }
}

#[test]
fn exhaustion_keeps_allocations_live_and_destroy_recovers_mapping_slots() {
    let mut g = Guest::new(0);
    let a = g.alloc(33);
    let b = g.alloc(1 << 20);
    g.img.put64(a, 77).unwrap();
    g.img.put64(b, 88).unwrap();
    let others = crate::pe::MAX_WINDOWS - g.img.windows.len();
    g.img
        .windows
        .extend((0..others as u64).map(|i| crate::pe::Window {
            start: (1 << 40) + i * PAGE,
            size: PAGE,
            offset: 0,
            protection: 2,
        }));
    assert_eq!(g.call("HeapAlloc", 0, 4 << 20, 0), 0);
    assert_eq!(g.call("HeapReAlloc", 0, b, 4 << 20), 0);
    assert_eq!(g.img.read64(g.img.teb + 0x68).unwrap() as u32, 8);
    assert_eq!(g.img.read64(a), Ok(77));
    assert_eq!(g.img.read64(b), Ok(88));
    assert_eq!(g.call("HeapSize", 0, b, 0), 1 << 20);
    assert_eq!(g.call("HeapDestroy", 0, 0, 0), 1);
    assert_eq!(g.img.windows.len(), crate::pe::MAX_WINDOWS - 2);
    assert!(g.img.offset(a, 1).is_err());
    assert!(g.img.offset(b, 1).is_err());
    assert_eq!(g.call("HeapDestroy", 0, 0, 0), 0);
    assert_ne!(g.sys.create_heap(&mut g.img, 0, 0, 0).unwrap(), 0);
}

#[test]
fn process_heap_in_place_growth_reclaims_multiple_sizes_and_preserves_the_tail() {
    let mut g = Guest::new(0);
    g.handle = g.img.process_heap();
    let p = g.alloc(48);
    let b = g.alloc(32);
    let c = g.alloc(64);
    let fence = g.alloc(16);
    g.img.put64(p, 7).unwrap();
    g.img.put64(c, 8).unwrap();
    g.img.put64(fence, 9).unwrap();
    g.free(c);
    g.free(b);
    assert_eq!(g.call("HeapReAlloc", IN_PLACE, p, 145), 0);
    assert_eq!(g.call("HeapReAlloc", IN_PLACE | ZERO, p, 128), p);
    assert_eq!(g.img.read64(p), Ok(7));
    assert_eq!(g.img.read64(c), Ok(0));
    assert_eq!(g.img.read64(fence), Ok(9));
    assert_eq!(g.alloc(16), p + 128);
    assert_eq!(g.call("HeapReAlloc", IN_PLACE, p, 0), p);
    assert_eq!(g.call("HeapSize", 0, p, 0), 0);
    assert_eq!(g.call("HeapAlloc", 0, u64::MAX, 0), 0);
    assert_eq!(g.call("HeapDestroy", 0, 0, 0), 0);
    g.free(0);
    g.free(p);
}

#[test]
fn partially_live_groups_reuse_every_hole_without_more_commit() {
    for process in [false, true] {
        let mut g = Guest::new(0);
        if process {
            g.handle = g.img.process_heap();
        } else {
            let mut cpu = Cpu::default();
            let mode = g.img.stack - 64;
            g.img.put64(mode, 2).unwrap();
            cpu.gpr[1] = g.handle;
            cpu.gpr[8] = mode;
            cpu.gpr[9] = 4;
            assert_eq!(
                g.sys
                    .heap_information("HeapSetInformation", &cpu, &mut g.img),
                Ok(1)
            );
        }
        let size = CHUNK / 32;
        let mut keep = BTreeMap::new();
        let mut holes = BTreeSet::new();
        // The first private region reserves 16 bytes for its heap header.
        for _ in 0..(8 * 32 - 1) {
            let p = g.alloc(size);
            if *keep.entry(p / CHUNK).or_insert(p) == p {
                g.img.put64(p, p).unwrap();
                g.img.put64(p + size - 8, !p).unwrap();
            } else {
                assert!(holes.insert(p));
            }
        }
        assert!(keep.len() >= 8);
        let usage = |g: &Guest| {
            let committed = g.sys.private_heaps.get(&g.handle).map(|h| h.committed);
            (committed, g.sys.heap, g.img.mem.len(), g.img.windows.len())
        };
        let peak = usage(&g);
        if !process {
            assert_eq!(peak.0, Some(8 * CHUNK));
        }
        for round in 0..16 {
            if round % 2 == 0 {
                for &p in &holes {
                    g.free(p);
                }
            } else {
                for &p in holes.iter().rev() {
                    g.free(p);
                }
            }
            let reused: BTreeSet<_> = (0..holes.len()).map(|_| g.alloc(size)).collect();
            assert_eq!(reused, holes);
            assert_eq!(usage(&g), peak);
            for &p in keep.values() {
                assert_eq!(g.img.read64(p), Ok(p));
                assert_eq!(g.img.read64(p + size - 8), Ok(!p));
            }
        }
        for p in holes.into_iter().chain(keep.into_values()) {
            g.free(p);
        }
    }
}
