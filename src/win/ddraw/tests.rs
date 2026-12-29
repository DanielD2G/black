use super::*;
use crate::win::DESKTOP_HWND;

struct Guest {
    sys: System,
    img: Image,
    p: u64,
}

impl Guest {
    fn new() -> Self {
        let img = crate::tests::vm(&[0xc3]).image;
        Self {
            sys: System::new(&img),
            p: img.stack - 16384,
            img,
        }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = self.img.stack - 128;
        for (reg, &arg) in [1, 2, 8, 9].into_iter().zip(args) {
            cpu.gpr[reg] = arg;
        }
        for (i, &value) in args.iter().skip(4).enumerate() {
            self.img
                .put64(cpu.gpr[4] + 40 + i as u64 * 8, value)
                .unwrap();
        }
        self.sys
            .call(name, &mut cpu, &mut self.img, false, &[])
            .unwrap();
        assert_eq!(cpu.gpr[4], self.img.stack - 120);
        cpu.gpr[0]
    }

    fn method(&mut self, obj: u64, slot: u64, args: &[u64]) -> u64 {
        let table = self.quad(obj);
        let addr = self.quad(table + 8 * slot);
        let name = self.sys.functions[&addr].clone();
        self.call(&name, &[&[obj][..], args].concat())
    }

    fn quad(&self, ptr: u64) -> u64 {
        self.img.read64(ptr).unwrap()
    }

    fn bytes(&self, ptr: u64, n: usize) -> &[u8] {
        read(&self.img, ptr, n).unwrap()
    }

    fn set(&mut self, ptr: u64, words: &[u32]) {
        let data = output(&mut self.img, ptr, words.len() * 4).unwrap();
        for (i, &v) in words.iter().enumerate() {
            put(data, i * 4, v);
        }
    }

    fn guid(&mut self, id: u128) {
        let mut bytes = id.to_be_bytes();
        bytes[0..4].reverse();
        bytes[4..6].reverse();
        bytes[6..8].reverse();
        output(&mut self.img, self.p + 32, 16)
            .unwrap()
            .copy_from_slice(&bytes);
    }

    fn factory(&mut self) -> u64 {
        self.guid(DRAW[V7]);
        assert_eq!(
            self.call("ddraw.dll!DirectDrawCreateEx", &[0, self.p, self.p + 32, 0]),
            0
        );
        self.quad(self.p)
    }

    fn device(&mut self) -> u64 {
        let dd = self.factory();
        assert_eq!(self.method(dd, 20, &[0, 8]), 0);
        dd
    }

    fn describe(&mut self, flags: u32, caps: u32, width: u32, height: u32) {
        let p = self.p + 128;
        output(&mut self.img, p, 136).unwrap().fill(0);
        self.set(p, &[136, flags, height, width]);
        self.set(p + 112, &[caps]);
    }

    fn create(&mut self, dd: u64) -> u64 {
        assert_eq!(self.method(dd, 6, &[self.p + 128, self.p + 8, 0]), 0);
        self.quad(self.p + 8)
    }

    fn fill(&mut self, s: u64, color: u32) -> u64 {
        let fx = self.p + 512;
        self.set(fx, &[128]);
        self.set(fx + 104, &[color]);
        self.method(s, 5, &[0, 0, 0, 0x400, fx])
    }

    fn lock(&mut self, s: u64) -> u64 {
        self.set(self.p + 320, &[136]);
        assert_eq!(self.method(s, 25, &[0, self.p + 320, 0, 0]), 0);
        self.quad(self.p + 360)
    }

    fn first(&mut self, s: u64) -> u32 {
        let at = self.lock(s);
        let result = word(self.bytes(at, 4), 0);
        assert_eq!(self.method(s, 32, &[0]), 0);
        result
    }
}

#[test]
fn factory_versions_legacy_descriptors_and_lifetime() {
    let mut g = Guest::new();
    let p = g.p;
    let dll = g.sys.module("ddraw").unwrap();
    assert_ne!(
        g.sys
            .resolve(&g.img, dll, "DirectDrawCreate".into())
            .unwrap(),
        0
    );
    assert_eq!(
        g.sys
            .resolve(&g.img, dll, "DirectDrawCreateMissing".into())
            .unwrap(),
        0
    );
    g.guid(DRAW[0]);
    assert_eq!(
        g.call("ddraw.dll!DirectDrawCreateEx", &[0, p, p + 32, 0]),
        INVALID
    );
    assert_eq!(
        g.call("ddraw.dll!DirectDrawCreate", &[0, p, 1]),
        NO_AGGREGATION
    );
    assert_eq!(g.call("ddraw.dll!DirectDrawCreate", &[0, p, 0]), 0);
    let dd = g.quad(p);
    g.guid(1);
    assert_eq!(g.method(dd, 0, &[p + 32, p + 8]), NO_INTERFACE);
    assert_eq!(g.quad(p + 8), 0);
    assert_eq!(g.method(dd, 20, &[0, 8]), 0);
    for (idx, id) in DRAW.iter().enumerate() {
        g.guid(*id);
        assert_eq!(g.method(dd, 0, &[p + 32, p + 8]), 0);
        let alias = g.quad(p + 8);
        g.set(p + 128, &[if idx < 2 { 120 } else { 136 }]);
        assert_eq!(g.method(alias, 12, &[p + 128]), 0);
        assert_eq!(word(g.bytes(p + 128, 136), 12), DESKTOP_MODE.width);
        assert_eq!(g.method(alias, 2, &[]), u64::from(idx == 0));
    }
    g.describe(7, 0x840, 3, 1);
    g.set(p + 128, &[120]);
    let s = g.create(dd);
    g.set(p + 320, &[120]);
    assert_eq!(g.method(s, 25, &[0, p + 320, 0, 0]), 0);
    assert_eq!(word(g.bytes(p + 320, 120), 16), 12);
    assert_eq!(g.method(s, 32, &[g.quad(p + 360)]), 0);
    assert_eq!(g.method(dd, 2, &[]), 1);
    assert_eq!(g.method(s, 2, &[]), 0);
    assert!(g.sys.ddraw.objects.is_empty());
}

#[test]
fn invalid_calls_do_not_publish_partial_surfaces_or_stale_locks() {
    let mut g = Guest::new();
    let p = g.p;
    let dd = g.factory();
    g.describe(7, 0x840, 4, 4);
    assert_eq!(g.method(dd, 6, &[p + 128, p + 8, 0]), dd_error(212));
    assert_eq!(g.method(dd, 20, &[0, 0x11]), INVALID);
    assert_eq!(g.method(dd, 20, &[0, 8]), 0);
    for (flags, caps, w, hr) in [
        (7, 0x4840, 4, INVALID_CAPS),
        (7, 0x840, 0, INVALID),
        (0x1007, 0x840, 4, dd_error(145)),
        (7, 0x840, u32::MAX, dd_error(480)),
        (7, 0x218, 4, INVALID_CAPS),
    ] {
        g.describe(flags, caps, w, 4);
        assert_eq!(g.method(dd, 6, &[p + 128, p + 8, 0]), hr);
        assert_eq!(g.quad(p + 8), 0);
    }
    g.describe(7, 0x840, 4, 4);
    assert_eq!(g.method(dd, 6, &[p + 128, u64::MAX, 0]), INVALID);
    assert_eq!(g.sys.ddraw.objects.len(), 1);
    let s = g.create(dd);
    assert_eq!(g.fill(s, 0x11223344), 0);
    let addr = g.lock(s);
    assert_ne!(addr, 0);
    assert_eq!(g.method(s, 25, &[0, p + 320, 0, 0]), BUSY);
    assert_eq!(g.quad(p + 360), 0);
    assert_eq!(g.fill(s, 0), BUSY);
    assert_eq!(g.method(s, 32, &[0]), 0);
    assert_eq!(g.method(s, 32, &[0]), dd_error(584));
    for rect in [
        [u32::MAX, 0, 2, 2],
        [2, 2, 2, 4],
        [0, 0, 5, 1],
        [0, 2, 3, 1],
    ] {
        g.set(p + 64, &rect);
        assert_eq!(g.method(s, 25, &[p + 64, p + 320, 0, 0]), INVALID);
        assert_eq!(g.method(s, 5, &[p + 64, s, 0, 0, 0]), BAD_RECT);
        assert_eq!(g.quad(p + 360), 0);
    }
    assert_eq!(g.method(s, 7, &[1, 0, s, 0, 0]), BAD_RECT);
    assert_eq!(g.method(s, 5, &[0, s, 0, 0x8000, 0]), INVALID);
    assert_eq!(g.method(s, 5, &[0, 0, 0, 0x400, u64::MAX]), INVALID);
    assert_eq!(g.first(s), 0x11223344);
}

#[test]
fn external_bgr_pitch_keeps_padding_and_copies_overlapping_rows() {
    let mut g = Guest::new();
    let p = g.p;
    let dd = g.device();
    let pixels = p + 4096;
    g.describe(0x180f, 0x840, 3, 3);
    g.set(p + 208, &[32, 0x40, 0, 24, 0xff0000, 0xff00, 0xff, 0]);
    g.img.put64(p + 168, pixels).unwrap();
    g.set(p + 144, &[8]);
    assert_eq!(g.method(dd, 6, &[p + 128, p + 8, 0]), INVALID);
    g.set(p + 144, &[10]);
    assert_eq!(g.method(dd, 6, &[p + 128, p + 8, 0]), INVALID);
    g.set(p + 144, &[12]);
    let s = g.create(dd);
    g.set(p + 320, &[136]);
    assert_eq!(g.method(s, 22, &[p + 320]), 0);
    assert_eq!(g.quad(p + 360), 0);
    assert_eq!(word(g.bytes(p + 320, 136), 4) & 0x800, 0);
    output(&mut g.img, pixels, 36).unwrap().fill(0x7c);
    assert_eq!(g.fill(s, 0xabcdef), 0);
    for line in g.bytes(pixels, 36).as_chunks::<12>().0 {
        assert_eq!(
            line,
            &[
                0xef, 0xcd, 0xab, 0xef, 0xcd, 0xab, 0xef, 0xcd, 0xab, 0x7c, 0x7c, 0x7c
            ]
        );
    }
    for (i, byte) in output(&mut g.img, pixels, 36)
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        *byte = i as u8;
    }
    g.set(p + 64, &[0, 0, 2, 2]);
    assert_eq!(g.method(s, 7, &[1, 1, s, p + 64, 0]), 0);
    assert_eq!(g.bytes(pixels + 15, 6), &[0, 1, 2, 3, 4, 5]);
    assert_eq!(g.bytes(pixels + 27, 6), &[12, 13, 14, 15, 16, 17]);
    g.set(p + 64, &[1, 1, 2, 2]);
    g.set(p + 320, &[136]);
    assert_eq!(g.method(s, 25, &[p + 64, p + 320, 0, 0]), 0);
    assert_eq!(g.quad(p + 360), pixels + 15);
    assert_eq!(g.method(s, 32, &[0]), 0);
    assert_eq!(g.method(s, 2, &[]), 0);
    assert_eq!(g.bytes(pixels + 27, 6), &[12, 13, 14, 15, 16, 17]);
}

#[test]
fn primary_chain_rotates_addresses_and_restores_video_budget() {
    let mut g = Guest::new();
    let p = g.p;
    let dd = g.device();
    assert_eq!(g.method(dd, 14, &[p + 8]), NOT_FOUND);
    assert_eq!(g.method(dd, 10, &[]), NOT_FOUND);
    g.describe(1, 0x200, 0, 0);
    let single = g.create(dd);
    assert_eq!(g.method(dd, 14, &[p + 8]), 0);
    assert_eq!(g.quad(p + 8), single);
    assert_eq!(g.method(single, 2, &[]), 1);
    assert_eq!(g.method(dd, 10, &[]), dd_error(582));
    assert_eq!(g.method(single, 2, &[]), 0);
    g.describe(0x21, 0x218, 0, 0);
    g.set(p + 148, &[2]);
    assert_eq!(g.method(dd, 6, &[p + 128, p + 8, 0]), NO_EXCLUSIVE);
    assert_eq!(g.method(dd, 20, &[DESKTOP_HWND, 0x11]), 0);
    assert_eq!(g.method(dd, 21, &[16, 8, 32, 75, 0]), 0);
    let front = g.create(dd);
    assert_eq!(g.method(dd, 6, &[p + 128, p + 8, 0]), dd_error(564));
    g.set(p + 64, &[4, 0, 0, 0]);
    assert_eq!(g.method(front, 12, &[p + 64, p + 8]), 0);
    let back = g.quad(p + 8);
    g.set(p + 64, &[16]);
    assert_eq!(g.method(back, 12, &[p + 64, p + 8]), 0);
    let last = g.quad(p + 8);
    let chain = [front, back, last];
    assert_eq!(g.sys.ddraw.video_bytes, 3 * 16 * 8 * 4);
    for (i, id) in chain.into_iter().enumerate() {
        assert_eq!(g.fill(id, (i + 1) as u32), 0);
    }
    let addr = g.lock(back);
    assert_eq!(g.method(front, 11, &[0, 0]), BUSY);
    assert_eq!(g.method(back, 32, &[0]), 0);
    assert_eq!(g.method(back, 11, &[0, 0]), dd_error(582));
    assert_eq!(g.method(front, 11, &[0, 0]), 0);
    assert_eq!(g.lock(front), addr);
    assert_eq!(g.method(front, 32, &[0]), 0);
    assert_eq!(chain.map(|s| g.first(s)), [2, 3, 1]);
    assert_eq!(g.method(dd, 14, &[p + 8]), 0);
    assert_eq!(g.quad(p + 8), last);
    assert_eq!(g.method(last, 2, &[]), 1);
    assert_eq!(g.method(dd, 10, &[]), 0);
    assert_eq!(g.method(dd, 10, &[]), 0);
    assert_eq!(chain.map(|s| g.first(s)), [1, 3, 2]);
    assert_eq!(g.method(front, 11, &[last, 0]), 0);
    assert_eq!(chain.map(|s| g.first(s)), [2, 3, 1]);
    assert_eq!(g.method(front, 11, &[last, 0]), 0);
    assert_eq!(chain.map(|s| g.first(s)), [1, 3, 2]);
    for id in [last, back, front] {
        assert_eq!(g.method(id, 2, &[]), 0);
    }
    assert_eq!(g.sys.ddraw.video_bytes, 0);
    assert_eq!(g.method(dd, 2, &[]), 0);
    assert!(g.sys.ddraw.objects.is_empty());
}

#[test]
fn destination_key_matches_only_the_three_bgr_bytes_per_pixel() {
    let mut g = Guest::new();
    let p = g.p;
    let dd = g.device();
    g.describe(0x1007, 0x840, 2, 1);
    g.set(p + 208, &[32, 0x40, 0, 24, 0xff0000, 0xff00, 0xff, 0]);
    let src = g.create(dd);
    let dst = g.create(dd);
    assert_eq!(g.fill(src, 0x332211), 0);
    let pixels = g.lock(dst);
    output(&mut g.img, pixels, 8)
        .unwrap()
        .copy_from_slice(&[1, 2, 3, 4, 5, 6, 0xfa, 0xfb]);
    assert_eq!(g.method(dst, 32, &[0]), 0);
    g.set(p + 64, &[0x060504, 0x060504]);
    assert_eq!(g.method(dst, 29, &[2, p + 64]), 0);
    assert_eq!(g.method(dst, 7, &[0, 0, src, 0, 2]), 0);
    assert_eq!(g.bytes(pixels, 8), &[1, 2, 3, 0x11, 0x22, 0x33, 0xfa, 0xfb]);
    g.set(p + 64, &[0x030201, 0x030201]);
    assert_eq!(g.method(dst, 29, &[2, p + 64]), 0);
    assert_eq!(g.method(dst, 5, &[0, src, 0, 0x2000, 0]), 0);
    assert_eq!(
        g.bytes(pixels, 8),
        &[0x11, 0x22, 0x33, 0x11, 0x22, 0x33, 0xfa, 0xfb]
    );
}

#[test]
fn palette_updates_are_visible_to_color_conversion_and_color_keys() {
    let mut g = Guest::new();
    let p = g.p;
    let dd = g.device();
    g.describe(0x1007, 0x840, 3, 1);
    g.set(p + 208, &[32, 0x60, 0, 8]);
    let src = g.create(dd);
    g.describe(7, 0x840, 3, 1);
    let dst = g.create(dd);
    let ptr = g.lock(src);
    g.set(ptr, &[0x00020100]);
    assert_eq!(g.method(src, 32, &[0]), 0);
    assert_eq!(g.method(dst, 5, &[0, src, 0, 0, 0]), NO_PALETTE);
    g.set(p + 1024, &[0x00332211, 0x00665544, 0x00998877]);
    assert_eq!(g.method(dd, 5, &[0x44, p + 1024, p + 8, 0]), 0);
    let palette = g.quad(p + 8);
    assert_eq!(g.method(src, 31, &[palette]), 0);
    assert_eq!(g.method(palette, 2, &[]), 1);
    assert_eq!(g.method(src, 20, &[p + 8]), 0);
    assert_eq!(g.quad(p + 8), palette);
    assert_eq!(g.method(palette, 4, &[0, 255, 2, p + 2048]), INVALID);
    assert_eq!(g.method(palette, 4, &[0, 1, 1, p + 2048]), 0);
    assert_eq!(word(g.bytes(p + 2048, 4), 0), 0x00665544);
    g.set(p + 2048, &[0x00ccbbaa]);
    assert_eq!(g.method(palette, 6, &[0, 2, 1, p + 2048]), 0);
    assert_eq!(g.method(palette, 2, &[]), 1);
    assert_eq!(g.fill(dst, 0x123456), 0);
    g.set(p + 64, &[1, 2]);
    assert_eq!(g.method(src, 29, &[9, p + 64]), dd_error(220));
    assert_eq!(g.method(src, 29, &[8, p + 64]), 0);
    assert_eq!(g.method(src, 16, &[8, p + 80]), 0);
    assert_eq!(g.quad(p + 80), 0x100000001);
    assert_eq!(g.method(dst, 7, &[0, 0, src, 0, 1]), 0);
    let pixels = g.lock(dst);
    assert_eq!(
        g.bytes(pixels, 12),
        &[
            0x33, 0x22, 0x11, 0, 0x56, 0x34, 0x12, 0, 0xcc, 0xbb, 0xaa, 0
        ]
    );
    assert_eq!(g.method(dst, 32, &[0]), 0);
    assert_eq!(g.method(src, 2, &[]), 0);
    assert_eq!(g.method(dst, 2, &[]), 0);
    assert_eq!(g.method(dd, 2, &[]), 0);
    assert!(g.sys.ddraw.objects.is_empty());
}

#[test]
fn clipper_coalesces_overlaps_validates_region_lengths_and_tracks_windows() {
    let mut g = Guest::new();
    let p = g.p;
    let dd = g.device();
    assert_eq!(g.method(dd, 4, &[0, p + 8, 0]), 0);
    let clip = g.quad(p + 8);
    let input = p + 1024;
    let size = p + 2048;
    let dest = p + 2064;
    assert_eq!(g.method(clip, 3, &[0, 0, size]), dd_error(205));
    g.set(
        input,
        &[32, 1, 3, 48, 0, 0, 6, 3, 2, 1, 6, 3, 0, 0, 3, 2, 1, 0, 2, 1],
    );
    assert_eq!(g.method(clip, 7, &[input, 0]), 0);
    for expected in [1, 0] {
        assert_eq!(g.method(clip, 6, &[size]), 0);
        assert_eq!(word(g.bytes(size, 4), 0), expected);
    }
    for header in [
        [32, 1, u32::MAX, 0],
        [32, 1, 2, 31],
        [16, 1, 3, 48],
        [32, 2, 3, 48],
    ] {
        g.set(input, &header);
        assert_eq!(g.method(clip, 7, &[input, 0]), dd_error(110));
    }
    assert_eq!(g.method(clip, 7, &[u64::MAX - 8, 0]), INVALID);
    g.set(p + 64, &[1, 0, 5, 3]);
    assert_eq!(g.method(clip, 3, &[p + 64, 0, size]), 0);
    assert_eq!(word(g.bytes(size, 4), 0), 80);
    g.set(size, &[79]);
    output(&mut g.img, dest, 88).unwrap().fill(0x7e);
    assert_eq!(g.method(clip, 3, &[p + 64, dest, size]), dd_error(566));
    assert_eq!(g.bytes(dest, 88), &[0x7e; 88]);
    assert_eq!(g.method(clip, 3, &[p + 64, dest, size]), 0);
    let region = g.bytes(dest, 88);
    assert_eq!(region[80..], [0x7e; 8]);
    assert_eq!(clipper::bounds(region), [32, 1, 3, 48]);
    assert_eq!(clipper::bounds(&region[16..]), [1, 0, 5, 3]);
    assert_eq!(clipper::bounds(&region[32..]), [1, 0, 3, 1]);
    assert_eq!(clipper::bounds(&region[48..]), [1, 1, 5, 2]);
    assert_eq!(clipper::bounds(&region[64..]), [2, 2, 5, 3]);
    assert_eq!(g.method(clip, 8, &[0, DESKTOP_HWND]), 0);
    assert_eq!(g.method(clip, 4, &[p + 8]), 0);
    assert_eq!(g.quad(p + 8), DESKTOP_HWND);
    assert_eq!(g.method(clip, 7, &[0, 0]), dd_error(567));
    assert_eq!(g.method(clip, 3, &[0, dest, size]), 0);
    assert_eq!(word(g.bytes(size, 4), 0), 48);
    assert_eq!(
        clipper::bounds(g.bytes(dest + 32, 16)),
        [0, 0, DESKTOP_MODE.width as i32, DESKTOP_MODE.height as i32]
    );
    assert_eq!(g.method(clip, 8, &[0, 0]), 0);
    assert_eq!(g.method(clip, 3, &[0, 0, size]), 0);
    assert_eq!(word(g.bytes(size, 4), 0), 80);
    assert_eq!(g.method(clip, 2, &[]), 0);
    assert_eq!(g.method(dd, 2, &[]), 0);
}

#[test]
fn clipped_self_blit_reads_original_pixels_and_maps_extreme_destinations() {
    let mut g = Guest::new();
    let p = g.p;
    let dd = g.device();
    g.describe(7, 0x840, 8, 1);
    let s = g.create(dd);
    let pixels = g.lock(s);
    g.set(pixels, &[0, 1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(g.method(s, 32, &[0]), 0);
    assert_eq!(g.method(s, 15, &[p + 8]), dd_error(568));
    assert_eq!(
        g.call("ddraw.dll!DirectDrawCreateClipper", &[0, p + 8, 0]),
        0
    );
    let clip = g.quad(p + 8);
    assert_eq!(g.method(s, 28, &[clip]), 0);
    assert_eq!(g.method(clip, 2, &[]), 1);
    assert_eq!(g.fill(s, 99), dd_error(205));
    assert_eq!(g.method(s, 15, &[p + 8]), 0);
    assert_eq!(g.quad(p + 8), clip);
    g.set(
        p + 1024,
        &[32, 1, 2, 32, 2, 0, 8, 1, 2, 0, 5, 1, 6, 0, 8, 1],
    );
    assert_eq!(g.method(clip, 7, &[p + 1024, 0]), 0);
    assert_eq!(g.method(s, 7, &[0, 0, s, 0, 0]), dd_error(574));
    let check = |g: &Guest, values: [u32; 8]| {
        let line = g.bytes(pixels, 32);
        assert_eq!(
            std::array::from_fn::<_, 8, _>(|i| word(line, 4 * i)),
            values
        );
    };
    g.set(p + 64, &[2, 0, 8, 1, 0, 0, 6, 1]);
    assert_eq!(g.method(s, 5, &[p + 64, s, p + 80, 0, 0]), 0);
    check(&g, [0, 1, 0, 1, 2, 5, 4, 5]);
    g.set(p + 64, &[(-2i32) as u32, 0, 6, 1]);
    assert_eq!(g.method(s, 5, &[p + 64, s, 0, 0, 0]), 0);
    check(&g, [0, 1, 2, 5, 4, 5, 4, 5]);
    g.set(
        p + 64,
        &[
            0x80000000,
            0x80000000,
            0x7fffffff,
            0x7fffffff,
            0,
            0,
            u32::MAX,
            1,
        ],
    );
    assert_eq!(g.method(s, 5, &[p + 64, s, p + 80, 0, 0]), BAD_RECT);
    check(&g, [0, 1, 2, 5, 4, 5, 4, 5]);
    assert_eq!(g.method(s, 5, &[p + 64, s, 0, 0, 0]), 0);
    check(&g, [0, 1, 4, 4, 4, 5, 4, 4]);
    assert_eq!(g.fill(s, 9), 0);
    check(&g, [0, 1, 9, 9, 9, 5, 9, 9]);
    assert_eq!(g.method(s, 2, &[]), 0);
    assert_eq!(g.method(clip, 2, &[]), 0);
    assert_eq!(g.method(dd, 2, &[]), 0);
    assert!(g.sys.ddraw.objects.is_empty());
}

#[test]
fn clipped_self_blit_mirrors_and_scales_the_original_rectangle() {
    let mut g = Guest::new();
    let p = g.p;
    let dd = g.device();
    g.describe(7, 0x840, 8, 8);
    let s = g.create(dd);
    assert_eq!(
        g.call("ddraw.dll!DirectDrawCreateClipper", &[0, p + 8, 0]),
        0
    );
    let clip = g.quad(p + 8);
    assert_eq!(g.method(s, 28, &[clip]), 0);
    g.set(
        p + 1024,
        &[32, 1, 2, 32, 2, 3, 6, 5, 2, 3, 4, 5, 5, 3, 6, 5],
    );
    assert_eq!(g.method(clip, 7, &[p + 1024, 0]), 0);
    g.set(p + 512, &[128, 0x10]);
    for (rects, samples) in [
        ([2, 2, 6, 6, 1, 1, 7, 7], [37, 36, 33, 21, 20, 17]),
        // The second piece reads pixels 34 and 26, overwritten by the first.
        ([1, 1, 7, 7, 2, 2, 6, 6], [36, 36, 34, 28, 28, 26]),
    ] {
        let pixels = g.lock(s);
        let mut expected = std::array::from_fn::<_, 64, _>(|i| i as u32);
        g.set(pixels, &expected);
        assert_eq!(g.method(s, 32, &[0]), 0);
        g.set(p + 64, &rects);
        assert_eq!(g.method(s, 5, &[p + 64, s, p + 80, 0x800, p + 512]), 0);
        for (i, sample) in [26, 27, 29, 34, 35, 37].into_iter().zip(samples) {
            expected[i] = sample;
        }
        let data = g.bytes(pixels, 64 * 4);
        assert_eq!(
            std::array::from_fn::<_, 64, _>(|i| word(data, 4 * i)),
            expected
        );
    }
    assert_eq!(g.method(s, 2, &[]), 0);
    assert_eq!(g.method(clip, 2, &[]), 0);
    assert_eq!(g.method(dd, 2, &[]), 0);
}

#[test]
fn mirrored_blit_and_overridden_destination_key_respect_source_origin() {
    let mut g = Guest::new();
    let p = g.p;
    let dd = g.device();
    g.describe(7, 0x840, 4, 2);
    let src = g.create(dd);
    let dst = g.create(dd);
    let px = g.lock(src);
    g.set(px, &[22, 1, 2, 3, 33, 4, 5, 6]);
    assert_eq!(g.method(src, 32, &[0]), 0);
    let out = g.lock(dst);
    g.set(out, &[9, 7, 8, 0, 10, 9, 8, 0]);
    assert_eq!(g.method(dst, 32, &[0]), 0);
    g.set(p + 64, &[0, 0, 3, 2, 1, 0, 4, 2]);
    g.set(p + 512, &[128, 0x10]);
    g.set(p + 624, &[8, 9]);
    assert_eq!(g.method(dst, 5, &[p + 64, src, p + 80, 0x4800, p + 512]), 0);
    let data = g.bytes(out, 32);
    assert_eq!(
        std::array::from_fn::<_, 8, _>(|i| word(data, 4 * i)),
        [6, 7, 4, 0, 10, 2, 1, 0]
    );
}
