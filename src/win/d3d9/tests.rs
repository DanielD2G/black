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

    fn get(&self, addr: u64) -> u64 {
        self.img.read64(addr).unwrap()
    }
    fn set(&mut self, addr: u64, values: &[u32]) {
        write(&mut self.img, addr, values).unwrap();
    }
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = self.img.stack - 192;
        for (r, &arg) in [1, 2, 8, 9].into_iter().zip(args) {
            cpu.gpr[r] = arg;
        }
        for (i, &arg) in args.iter().enumerate().skip(4) {
            self.img
                .put64(cpu.gpr[4] + 8 * (i + 1) as u64, arg)
                .unwrap();
        }
        self.sys
            .call(name, &mut cpu, &mut self.img, false, &[])
            .unwrap();
        assert_eq!(cpu.gpr[4], self.img.stack - 184);
        cpu.gpr[0]
    }

    fn method(&mut self, id: u64, slot: u64, args: &[u64]) -> u64 {
        let method = self.get(self.get(id) + slot * 8);
        let name = self.sys.functions[&method].clone();
        self.call(&name, &[&[id][..], args].concat())
    }

    fn factory(&mut self) -> u64 {
        let d3d = self.call("d3d9.dll!Direct3DCreate9", &[32]);
        assert_ne!(d3d, 0);
        d3d
    }

    fn device(&mut self) -> u64 {
        let factory = self.factory();
        let p = self.p;
        self.set(p, &[8, 8, 21, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 1, 0, 0]);
        assert_eq!(
            self.method(factory, 16, &[0, 1, DESKTOP_HWND, 0x20, p, p + 64]),
            0
        );
        assert_eq!(self.method(factory, 2, &[]), 1);
        self.get(p + 64)
    }

    fn back(&mut self, dev: u64) -> u64 {
        assert_eq!(self.method(dev, 18, &[0, 0, 0, self.p + 80]), 0);
        self.get(self.p + 80)
    }

    fn plain(&mut self, dev: u64, w: u64, h: u64, pool: u64) -> u64 {
        assert_eq!(self.method(dev, 36, &[w, h, 21, pool, self.p + 88, 0]), 0);
        self.get(self.p + 88)
    }

    fn pixels(&mut self, s: u64, n: usize) -> Vec<u32> {
        let data = self.p + 128;
        assert_eq!(self.method(s, 13, &[data, 0, 16]), 0);
        let ptr = self.get(data + 8);
        let values = read(&self.img, ptr, n * 4)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(u32::from_le_bytes)
            .collect();
        assert_eq!(self.method(s, 14, &[]), 0);
        values
    }

    fn vertices(&mut self, positions: &[(f32, f32, u32)]) -> u64 {
        let p = self.p + 1024;
        for (i, &(x, y, color)) in positions.iter().enumerate() {
            self.set(
                p + i as u64 * 20,
                &[x.to_bits(), y.to_bits(), 0, 1f32.to_bits(), color],
            );
        }
        p
    }
}

#[test]
fn unsupported_modes_and_present_fail_without_creating_a_device() {
    let mut g = Guest::new();
    let p = g.p;
    let factory = g.factory();
    assert_eq!(g.method(factory, 4, &[]), 1);
    assert_eq!(g.method(factory, 8, &[1, p]), INVALID);
    assert_eq!(g.method(factory, 8, &[0, p]), 0);
    assert_eq!(
        g.get(p),
        u64::from(DESKTOP_MODE.width) | (u64::from(DESKTOP_MODE.height) << 32)
    );
    assert_eq!(g.method(factory, 10, &[0, 1, 22, 1, 1, 21]), 0);
    assert_eq!(g.method(factory, 10, &[0, 1, 22, 1, 3, 21]), UNAVAILABLE);
    assert_eq!(g.method(factory, 11, &[0, 1, 22, 1, 2, p]), UNAVAILABLE);
    g.set(p, &[16, 16, 21, 1, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0]);
    for (at, value, hr) in [
        (8, 99, UNAVAILABLE),
        (16, 2, UNAVAILABLE),
        (40, 0, UNAVAILABLE),
        (44, 1, UNAVAILABLE),
        (0, u32::MAX, INVALID),
        (4, 1 << 30, INVALID),
    ] {
        let original = g.get(p + at) as u32;
        g.set(p + at, &[value]);
        assert_eq!(
            g.method(factory, 16, &[0, 1, DESKTOP_HWND, 0x20, p, p + 64]),
            hr
        );
        assert_eq!(g.get(p + 64), 0);
        assert_eq!(g.sys.d3d9.objects.len(), 1);
        assert_eq!(g.sys.d3d9.allocated, 0);
        g.set(p + at, &[original]);
    }
    assert_eq!(g.method(factory, 2, &[]), 0);
    let dev = g.device();
    assert_eq!(g.method(dev, 17, &[0, 0, 0, 0]), UNAVAILABLE);
    assert_eq!(g.method(dev, 89, &[0x144]), UNAVAILABLE);
    assert_eq!(g.method(dev, 57, &[7, 1]), UNAVAILABLE);
    assert_eq!(g.method(dev, 2, &[]), 0);
    assert!(g.sys.d3d9.objects.is_empty());
}

#[test]
fn render_target_binding_retains_storage_and_not_external_refs() {
    let mut g = Guest::new();
    let dev = g.device();
    let back = g.back(dev);
    let p = g.p + 256;
    assert_eq!(g.method(dev, 28, &[4, 3, 21, 0, 0, 0, p, 0]), 0);
    let rt = g.get(p);
    assert_eq!(g.method(dev, 37, &[0, rt]), 0);
    assert_eq!(g.method(rt, 2, &[]), 0);
    assert_eq!(g.method(dev, 48, &[p]), 0);
    assert_eq!(g.get(p + 8), 4 | (3 << 32));
    assert_eq!(g.method(dev, 43, &[0, 0, 1, 0x11223344, 0, 0]), 0);
    assert_eq!(g.method(dev, 38, &[0, p]), 0);
    assert_eq!(g.get(p), rt);
    let copy = g.plain(dev, 4, 3, 2);
    assert_eq!(g.method(dev, 32, &[rt, copy]), 0);
    assert_eq!(g.pixels(copy, 12), [0x11223344; 12]);
    assert_eq!(g.method(rt, 2, &[]), 0);
    assert_eq!(g.method(dev, 37, &[0, copy]), INVALID);
    assert_eq!(g.method(dev, 37, &[0, back]), 0);
    assert!(!g.sys.d3d9.objects.contains_key(&rt));
    assert_eq!(g.method(copy, 2, &[]), 0);
    assert_eq!(g.method(dev, 2, &[]), 1);
    assert_eq!(g.method(back, 3, &[p]), 0);
    assert_eq!(g.get(p), dev);
    assert_eq!(g.method(dev, 2, &[]), 1);
    assert_eq!(g.method(back, 2, &[]), 0);
    assert_eq!(g.sys.d3d9.allocated, 0);
    assert!(g.sys.d3d9.objects.is_empty());
}

#[test]
fn partial_clear_intersects_viewport_scissor_and_target() {
    let mut g = Guest::new();
    let dev = g.device();
    let back = g.back(dev);
    let p = g.p + 256;
    assert_eq!(g.method(dev, 43, &[0, 0, 1, 7, 0, 0]), 0);
    g.set(p, &[1, 2, 6, 5, 0, 1f32.to_bits()]);
    assert_eq!(g.method(dev, 47, &[p]), 0);
    g.set(p, &[u32::MAX, 0, 9, 1]);
    assert_eq!(g.method(dev, 47, &[p]), INVALID);
    g.set(p, &[3, 1, 8, 7]);
    assert_eq!(g.method(dev, 75, &[p]), 0);
    assert_eq!(g.method(dev, 57, &[174, 1]), 0);
    g.set(p, &[0, 1, 4, 8, 5, 3, 8, 5]);
    assert_eq!(g.method(dev, 43, &[2, p, 1, 99, 0, 0]), 0);
    assert_eq!(g.method(dev, 43, &[2, u64::MAX, 1, 10, 0, 0]), INVALID);
    let pixels = g.pixels(back, 64);
    for (i, &pixel) in pixels.iter().enumerate() {
        let (x, y) = (i % 8, i / 8);
        let set = x == 3 && (2..7).contains(&y) || (5..7).contains(&x) && (3..5).contains(&y);
        assert_eq!(pixel, if set { 99 } else { 7 }, "{x},{y}");
    }
}

#[test]
fn lock_update_and_nearest_stretch_validate_ranges_and_resource_owners() {
    let mut g = Guest::new();
    let dev = g.device();
    let back = g.back(dev);
    let src = g.plain(dev, 2, 2, 2);
    let gpu = g.plain(dev, 2, 2, 0);
    let p = g.p + 256;
    assert_eq!(g.method(src, 13, &[p, 0, 0]), 0);
    let addr = g.get(p + 8);
    assert_eq!(g.get(p) as u32, 8);
    g.set(addr, &[1, 2, 3, 4]);
    assert_eq!(g.method(src, 13, &[p, 0, 0]), INVALID);
    assert_eq!(g.method(dev, 30, &[src, 0, gpu, 0]), INVALID);
    assert_eq!(g.method(src, 14, &[]), 0);
    assert_eq!(g.method(src, 14, &[]), INVALID);
    g.set(p, &[0, 0, 3, 2]);
    assert_eq!(g.method(src, 13, &[p + 64, p, 0]), INVALID);
    assert_eq!(g.method(dev, 30, &[src, p, gpu, 0]), INVALID);
    g.set(p, &[u32::MAX, 0]);
    assert_eq!(g.method(dev, 30, &[src, 0, gpu, p]), INVALID);
    assert_eq!(g.method(dev, 30, &[src, 0, gpu, 0]), 0);
    assert_eq!(g.method(dev, 34, &[gpu, 0, back, 0, 2]), UNAVAILABLE);
    assert_eq!(g.method(dev, 34, &[gpu, 0, back, 0, 1]), 0);
    for (i, pixel) in g.pixels(back, 64).into_iter().enumerate() {
        assert_eq!(pixel, 1 + (i % 8 / 4 + i / 32 * 2) as u32);
    }
    let other = g.device();
    assert_eq!(g.method(other, 32, &[back, src]), INVALID);
    assert_eq!(g.method(other, 37, &[0, back]), INVALID);
}

#[test]
fn gradient_culling_and_invalid_vertices_are_atomic() {
    let mut g = Guest::new();
    let dev = g.device();
    let back = g.back(dev);
    let ptr = g.vertices(&[
        (0., 0., 0xffff0000),
        (8., 0., 0xff00ff00),
        (0., 8., 0xff0000ff),
    ]);
    assert_eq!(g.method(dev, 89, &[0x44]), 0);
    assert_eq!(g.method(dev, 83, &[4, 1, ptr, 20]), INVALID);
    assert_eq!(g.method(dev, 41, &[]), 0);
    assert_eq!(g.method(dev, 41, &[]), INVALID);
    assert_eq!(g.method(dev, 83, &[4, 1, ptr, 20]), 0);
    let pixels = g.pixels(back, 64);
    assert_eq!(pixels[0], 0xffff0000);
    assert_eq!(pixels[18], 0xff804040);
    assert_eq!(pixels[36], 0);
    assert_eq!(g.method(dev, 57, &[22, 2]), 0);
    assert_eq!(g.method(dev, 43, &[0, 0, 1, 23, 0, 0]), 0);
    assert_eq!(g.method(dev, 83, &[4, 1, ptr, 20]), 0);
    assert_eq!(g.method(dev, 57, &[22, 1]), 0);
    g.set(ptr + 60, &[f32::NAN.to_bits(), 0, 0, 1f32.to_bits(), 0]);
    assert_eq!(g.method(dev, 83, &[4, 2, ptr, 20]), INVALID);
    assert_eq!(g.method(dev, 83, &[4, 1, ptr, 19]), INVALID);
    assert_eq!(g.method(dev, 83, &[4, 1, u64::MAX, 20]), INVALID);
    assert_eq!(g.method(dev, 83, &[4, u32::MAX as u64, ptr, 20]), INVALID);
    assert_eq!(g.method(dev, 42, &[]), 0);
    assert_eq!(g.method(dev, 42, &[]), INVALID);
    assert_eq!(g.pixels(back, 64), [23; 64]);
}

#[test]
fn indexed_strip_and_fan_share_edges_once_with_alpha_and_write_mask() {
    let mut g = Guest::new();
    let dev = g.device();
    let back = g.back(dev);
    let c = 0x80ff0000;
    let ptr = g.vertices(&[
        (0., 0., 0),
        (1., 1., c),
        (7., 1., c),
        (1., 7., c),
        (7., 7., c),
    ]);
    let indices = g.p + 512;
    assert_eq!(g.method(dev, 89, &[0x44]), 0);
    for (key, value) in [(19, 5), (20, 6), (27, 1), (168, 1)] {
        assert_eq!(g.method(dev, 57, &[key, value]), 0);
    }
    assert_eq!(g.method(dev, 41, &[]), 0);
    for (kind, order) in [(5, [1, 2, 3, 4]), (6, [1, 2, 4, 3])] {
        assert_eq!(g.method(dev, 43, &[0, 0, 1, 0xff001122, 0, 0]), 0);
        let args = [kind, 1, 4, 2, indices, 102, ptr, 20];
        g.set(indices, &[1, 2, 3, 0]);
        assert_eq!(g.method(dev, 84, &args), INVALID);
        g.set(indices, &order);
        assert_eq!(g.method(dev, 84, &args), 0);
        for (i, pixel) in g.pixels(back, 64).into_iter().enumerate() {
            let inside = (1..7).contains(&(i % 8)) && (1..7).contains(&(i / 8));
            assert_eq!(
                pixel,
                if inside { 0xff801122 } else { 0xff001122 },
                "kind {kind} at {i}"
            );
        }
    }
    assert_eq!(g.method(dev, 42, &[]), 0);
}
