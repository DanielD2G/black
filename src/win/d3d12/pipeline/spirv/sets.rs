//! Descriptor sets that outlive a submission, drawn the way sprite games do:
//! one table and one slice of constants for every draw.
use super::*;

unsafe extern "C" {
    static black_swap12: *const [usize; 5];
    fn black_gpu_staging(gpu: *mut c_void) -> i32;
    fn black_gpu_copy(gpu: *mut c_void) -> i32;
    fn black_gpu_read(gpu: *mut c_void, out: *mut u8, len: usize) -> i32;
    fn black_gpu_complete(gpu: *mut c_void, wait: i32) -> i32;
    fn black_gpu_clear(gpu: *mut c_void, color: *const f32) -> i32;
    fn black_image_create12(gpu: *mut c_void, desc: *const u32, out: *mut *mut c_void) -> i32;
    fn black_surface_view12(gpu: *mut c_void, surface: *mut c_void, format: u32) -> i32;
    fn black_surface_release12(gpu: *mut c_void, surface: *mut c_void);
    fn black_open_pass12(gpu: *const c_void) -> i32;
    fn black_sets12(gpu: *const c_void, out: *mut u32);
    fn black_lasting_sets12(gpu: *mut c_void, pipeline: *const c_void) -> u32;
    fn black_final_copy12(gpu: *mut c_void, surface: *mut c_void) -> i32;
    fn black_final_copied12(gpu: *mut c_void, surface: *mut c_void);
    fn black_heap_create12(
        gpu: *mut c_void,
        kind: u32,
        size: u64,
        zeroed: i32,
        out: *mut *mut c_void,
    ) -> i32;
    fn black_lab_readback12(heap: *mut c_void, offset: u64, len: usize) -> *mut u8;
    fn black_transfer_box12(
        gpu: *mut c_void,
        surface: *mut c_void,
        subresource: u32,
        heap: *mut c_void,
        start: u64,
        pitch: u32,
        rows: u32,
        area: *const regions::Area,
        write: i32,
        upload: *const u8,
    ) -> i32;
}

const SIDE: usize = 32;
const DRAWS: usize = 772;
const TEXTURES: usize = 180;

/// The bytes of an array in a header of the probes.
fn bytes(header: &str, name: &str) -> Vec<u8> {
    let (_, bytes) = header.split_once(&format!("{name}[] = {{")).unwrap();
    let (bytes, _) = bytes.split_once('}').unwrap();
    bytes
        .split_terminator(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect()
}

fn shader(name: &str) -> Vec<u8> {
    let fixtures = include_str!("../../../../../probes/dxil/fixtures.json");
    let key = format!("\"{name}\": \"");
    let text = &fixtures[fixtures.find(&key).unwrap() + key.len()..];
    let digit = |c| match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' => 62,
        _ => 63,
    };
    let mut bits = (0u32, 0);
    let mut out = Vec::new();
    for c in text.bytes().take_while(|c| !matches!(c, b'"' | b'=')) {
        bits = (bits.0 << 6 | u32::from(digit(c)), bits.1 + 6);
        if bits.1 >= 8 {
            bits.1 -= 8;
            out.push((bits.0 >> bits.1) as u8);
        }
    }
    out
}

struct Sprites {
    gpu: *mut c_void,
    // Null draws to the back buffer.
    target: *mut c_void,
    // The second color image, for pipelines with two.
    extra: *mut c_void,
    pipeline: Pipeline,
    textures: Vec<*mut c_void>,
    streams: [Stream; STREAMS],
}

fn texture(gpu: *mut c_void, red: usize) -> *mut c_void {
    let mut desc = [0; 13];
    (desc[0], desc[4], desc[6]) = (3, 1, 1);
    (desc[7], desc[8], desc[9], desc[12]) = (1 | 1 << 16, 28, 1, 1);
    let mut image = std::ptr::null_mut();
    let color = [red as f32 / 255.0, 0.0, 0.0, 1.0];
    unsafe {
        assert_eq!(black_image_create12(gpu, desc.as_ptr(), &mut image), 0);
        assert_eq!(black_surface_view12(gpu, image, 28), 0);
        let rc = surfaces::black_surface_clear12(gpu, image, 28, color.as_ptr());
        assert_eq!(rc, 0);
    }
    image
}

impl Sprites {
    fn pipeline(gpu: *mut c_void, format: u32, depth: u32) -> Pipeline {
        Self::pipeline_with(gpu, &[(format, 15)], depth)
    }

    // The shader only has a value for the first target.
    fn pipeline_with(gpu: *mut c_void, targets: &[(u32, u32)], depth: u32) -> Pipeline {
        let attributes = [Attribute::replay(0, 2, 0), Attribute::replay(1, 16, 16)];
        let shaders = ["sample_vs60", "sample_ps60"];
        Self::linked(gpu, shaders, &attributes, targets, depth)
    }

    fn linked(
        gpu: *mut c_void,
        shaders: [&str; 2],
        attributes: &[Attribute],
        targets: &[(u32, u32)],
        depth: u32,
    ) -> Pipeline {
        Self::changed(gpu, shaders, attributes, targets, depth, |_| ())
    }

    // Something can be done with the final modules before the device takes them.
    fn changed(
        gpu: *mut c_void,
        shaders: [&str; 2],
        attributes: &[Attribute],
        targets: &[(u32, u32)],
        depth: u32,
        change: impl FnOnce(&Blueprint),
    ) -> Pipeline {
        let [vertex, pixel] = shaders.map(shader);
        let vs = crate::dxil::compile(&vertex, 1).unwrap();
        let mut ps = crate::dxil::compile(&pixel, 0).unwrap();
        crate::dxil::link(&vertex, &pixel, &mut ps.words).unwrap();
        let mut graphics = Graphics {
            count: targets.len() as u32,
            samples: 1,
            topology: 3,
            attributes,
            depth_format: if depth == 0 { 0 } else { 40 },
            depth,
            ..Default::default()
        };
        for (i, &(format, write)) in targets.iter().enumerate() {
            (graphics.formats[i], graphics.writes[i]) = (format, write);
        }
        let (mut pipeline, mut blueprint) =
            draft(gpu, None, &[(1, &vs), (0, &ps)], Some(&graphics)).unwrap();
        change(&blueprint);
        pipeline.build(gpu, &mut blueprint).unwrap();
        pipeline.wait().unwrap();
        pipeline
    }

    fn new(gpu: *mut c_void, format: u32) -> Self {
        let pipeline = Self::pipeline(gpu, format, 0);
        // One triangle over the whole viewport.
        let corners = [[-1.0f32, 1.0], [3.0, 1.0], [-1.0, -3.0]]
            .iter()
            .flat_map(|&[x, y]| [x, y, 1.0, 1.0, 0.5, 0.5, 0.0, 1.0])
            .flat_map(f32::to_le_bytes)
            .collect::<Vec<_>>();
        let size = corners.len() as u32;
        let rc = unsafe { black_gpu_upload_geometry(gpu, 1, size, corners.as_ptr(), 0, size) };
        assert_eq!(rc, 0);
        let mut streams = [Stream::default(); STREAMS];
        (streams[0].id, streams[0].stride) = (1, 32);
        Self {
            gpu,
            target: std::ptr::null_mut(),
            extra: std::ptr::null_mut(),
            pipeline,
            textures: (0..TEXTURES).map(|i| texture(gpu, i + 1)).collect(),
            streams,
        }
    }

    // Constants differ for every draw. Each third one samples the border.
    fn draw(&self, i: usize, seed: usize) {
        // Both buffers start here. uvScale[7] is zero, so tint is the coordinate.
        let mut constants = [0f32; 36];
        constants[..2].fill(if i % 3 == 2 { 3.0 } else { 0.5 });
        constants[4] = (i + seed * DRAWS) as f32;
        let cell = [(i % SIDE) as f32, (i / SIDE) as f32, 1.0, 1.0, 0.0, 1.0];
        let output = (&self.pipeline, std::ptr::null_mut());
        self.submit(output, i % TEXTURES, constants, cell);
    }

    fn submit(
        &self,
        (pipeline, depth): (&Pipeline, *mut c_void),
        texture: usize,
        constants: [f32; 36],
        cell: [f32; 6],
    ) {
        let mut writes = Vec::with_capacity(3);
        for slot in &*pipeline.slots {
            let mut item = Bound12 {
                resource: std::ptr::null(),
                format: 0,
                sampler: [0; 13],
            };
            match slot.kind {
                0 => {
                    item.resource = self.textures[texture];
                    item.format = 28;
                    item.sampler[..7].copy_from_slice(&[28, 4, 0, 1, 0, 1, 4]);
                }
                2 => {
                    item.resource = constants.as_ptr().cast();
                    item.format = std::mem::size_of_val(&constants) as u32;
                }
                _ => item.sampler[1..4].fill(4),
            }
            writes.push(Write {
                binding: slot.binding,
                element: 0,
                item,
            });
        }
        self.issue(pipeline, depth, &mut writes, cell);
    }

    fn issue(&self, pipeline: &Pipeline, depth: *mut c_void, writes: &mut [Write], cell: [f32; 6]) {
        let nil = std::ptr::null_mut();
        let mut extra = [nil; 7];
        extra[0] = self.extra;
        let mut limits = [0; STREAMS];
        limits[0] = 96;
        unsafe {
            let rc = black_bind_spirv12(
                self.gpu,
                pipeline.handle.0,
                std::ptr::null(),
                std::ptr::null(),
                writes.as_mut_ptr(),
                writes.len() as u32,
                self.streams.as_ptr(),
                self.target,
                depth,
                extra.as_ptr(),
                1,
                0,
                u32::MAX,
                0,
            );
            assert_eq!(rc, 0);
            // VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST
            assert_eq!(black_gpu_topology12(self.gpu, 3, 0), 0);
            let rc = black_gpu_draw_instanced(
                self.gpu,
                cell.as_ptr(),
                self.streams.as_ptr(),
                0,
                3,
                std::ptr::null(),
                limits.as_ptr(),
                [0, 0, SIDE as u32, SIDE as u32].as_ptr(),
                1,
                0,
                0,
                [0; 4].as_ptr(),
            );
            assert_eq!(rc, 0);
        }
    }

    fn frame(&self, seed: usize) {
        let color = [0.0, 0.0, 0.0, 1.0];
        let rc = unsafe {
            if self.target.is_null() {
                black_gpu_clear(self.gpu, color.as_ptr())
            } else {
                surfaces::black_surface_clear12(self.gpu, self.target, 87, color.as_ptr())
            }
        };
        assert_eq!(rc, 0);
        for i in 0..DRAWS {
            self.draw(i, seed);
        }
    }

    fn check(&self, red: impl Fn(usize) -> usize) {
        self.check_bytes(|i| [red(i) as u8, 0, 0, 255]);
    }

    fn check_bytes(&self, texel: impl Fn(usize) -> [u8; 4]) {
        let mut data = vec![0; SIDE * SIDE * 4];
        unsafe {
            assert_eq!(black_gpu_copy(self.gpu), 0);
            assert_eq!(black_gpu_read(self.gpu, data.as_mut_ptr(), data.len()), 0);
        }
        for (i, p) in data.chunks(4).enumerate() {
            let expected = match i {
                DRAWS.. => [0, 0, 0, 255],
                _ if i % 3 == 2 => [0; 4],
                _ => texel(i % TEXTURES),
            };
            assert_eq!(p, expected, "cell {i}");
        }
    }

    fn present(&self) {
        type Publish = unsafe extern "C" fn(*mut c_void, i32, *mut c_void, *mut i32) -> i32;
        unsafe {
            assert_eq!(black_gpu_complete(self.gpu, 1), 0);
            let publish: Publish = std::mem::transmute((*black_swap12)[2]);
            let rc = publish(self.gpu, -1, std::ptr::null_mut(), &mut 0);
            assert_eq!(rc, 0);
        }
    }

    fn counts(&self) -> [u32; 2] {
        let mut out = [0; 3];
        unsafe { black_sets12(self.gpu, out.as_mut_ptr()) };
        [out[0], out[1]]
    }
}

fn with_sprites(format: u32, f: impl FnOnce(Sprites)) {
    type Create = unsafe extern "C" fn(*mut c_void, u32, u32, u32) -> i32;
    with_gpu(|gpu| {
        unsafe {
            let create: Create = std::mem::transmute((*black_swap12)[0]);
            assert_eq!(create(gpu, SIDE as u32, SIDE as u32, 3), 0);
            assert_eq!(black_gpu_staging(gpu), 0);
        }
        f(Sprites::new(gpu, format));
    });
}

/// The module with zero in every output.
fn blank(words: &[u32]) -> Vec<u32> {
    use super::instructions::{emit, ops};
    use crate::hash::Numbers;
    let mut types = Numbers::default();
    let mut nulls: Vec<(u32, u32)> = Vec::new();
    let mut next = words[3];
    for op in ops(words) {
        match op[0] & 65535 {
            // Constants and what a function works out start with their type and id.
            41..=61 | 65..=70 | 74.. if op.len() > 2 => {
                types.entry(op[2]).or_insert(op[1]);
            }
            62 if !nulls.iter().any(|(ty, _)| *ty == types[&op[2]]) => {
                nulls.push((types[&op[2]], next));
                next += 1;
            }
            _ => (),
        }
    }
    let mut out = words[..5].to_vec();
    out[3] = next;
    let mut inside = false;
    for op in ops(words) {
        if op[0] & 65535 == 54 && !std::mem::replace(&mut inside, true) {
            nulls
                .iter()
                .for_each(|&(ty, id)| emit(&mut out, 46, &[ty, id]));
        }
        match op[0] & 65535 {
            62 => {
                let zero = nulls.iter().find(|(ty, _)| *ty == types[&op[2]]).unwrap();
                emit(&mut out, 62, &[op[1], zero.1]);
            }
            _ => out.extend_from_slice(op),
        }
    }
    out
}

#[test]
fn a_file_takes_the_place_of_the_shader_of_a_game() {
    const DIR: &str = "BLACK_SHADER_SWAP_DIR";
    let name = "a_file_takes_the_place_of_the_shader_of_a_game";
    let Some(dir) = std::env::var_os(DIR).map(std::path::PathBuf::from) else {
        let dir = std::env::temp_dir().join(format!("black-swap-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--nocapture", name])
            .env(DIR, &dir)
            .output();
        std::fs::remove_dir_all(&dir).unwrap();
        let output = output.unwrap();
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{output:?}");
        assert_eq!(said.matches("compat vk12 swap=").count(), 1, "{said}");
        return;
    };
    with_sprites(28, |mut game| {
        // The pipeline of the game looked for the file before there was one.
        game.frame(0);
        game.check(|i| i + 1);
        game.present();
        let attributes = [Attribute::replay(0, 2, 0), Attribute::replay(1, 16, 16)];
        let shaders = ["sample_vs60", "sample_ps60"];
        // Another write mask makes it another pipeline.
        let targets = [(28, 7)];
        game.pipeline = Sprites::changed(game.gpu, shaders, &attributes, &targets, 0, |b| {
            let digest: String = b.digest[..4].iter().map(|b| format!("{b:02x}")).collect();
            let (_, words) = b.code.iter().find(|(stage, _)| *stage == 0).unwrap();
            let bytes: Vec<u8> = blank(words).iter().flat_map(|w| w.to_le_bytes()).collect();
            std::fs::write(dir.join(format!("{digest}-stage0.spv")), bytes).unwrap();
        });
        game.frame(1);
        let mut data = vec![0; SIDE * SIDE * 4];
        unsafe {
            assert_eq!(black_gpu_copy(game.gpu), 0);
            assert_eq!(black_gpu_read(game.gpu, data.as_mut_ptr(), data.len()), 0);
        }
        // The mask leaves the alpha of the clear.
        assert!(data.chunks(4).all(|p| p == [0, 0, 0, 255]));
    });
}

#[test]
fn sets_survive_frames_but_not_their_images() {
    with_sprites(28, |mut game| {
        for seed in 0..4 {
            game.frame(seed);
            game.check(|i| i + 1);
            game.present();
        }
        let before = game.counts();
        game.frame(4);
        game.check(|i| i + 1);
        game.present();
        let after = game.counts();
        // Handles decide the positions, so too many can still share one.
        let written = after[0] - before[0];
        assert!(written < DRAWS as u32 / 20, "{written} sets written");
        assert_eq!(written + after[1] - before[1], DRAWS as u32);

        // Vulkan may hand out the same handles again for the new images.
        let mut replace = || {
            for i in [5, 60, 61, 179] {
                unsafe { black_surface_release12(game.gpu, game.textures[i]) };
                game.textures[i] = texture(game.gpu, i + 40);
            }
            let before = game.counts();
            game.frame(5);
            game.present();
            game.counts()[0] - before[0]
        };
        // The sets of the other textures stay, unless a handle that ended has the place
        // of the sampler that all of them share.
        let written = (0..4).map(|_| replace()).min().unwrap();
        assert!((4..DRAWS as u32 / 20).contains(&written), "{written} sets");
        for seed in 6..9 {
            game.frame(seed);
            game.check(|i| {
                i + if matches!(i, 5 | 60 | 61 | 179) {
                    40
                } else {
                    1
                }
            });
            game.present();
        }
        for image in std::mem::take(&mut game.textures) {
            unsafe { black_surface_release12(game.gpu, image) };
        }
    });
}

// Hades II keeps three copies of eight upload buffers, up to 64 MiB each, and reads
// a few KiB of them. All of them together do not fit in the geometry pool.
#[test]
fn upload_buffers_take_room_only_for_what_lists_read() {
    const CAPACITY: u32 = 26 << 20;
    with_sprites(28, |mut game| {
        let corners: Vec<u8> = [[-1.0f32, 1.0], [3.0, 1.0], [-1.0, -3.0]]
            .iter()
            .flat_map(|&[x, y]| [x, y, 1.0, 1.0, 0.5, 0.5, 0.0, 1.0])
            .flat_map(f32::to_le_bytes)
            .collect();
        let hold = |id, end| {
            let mut fresh = 0;
            let rc = unsafe { black_gpu_hold_upload12(game.gpu, id, CAPACITY, end, &mut fresh) };
            assert_eq!(rc, 0, "buffer {id} up to {end}");
            fresh != 0
        };
        let upload = |id| {
            let (data, size) = (corners.as_ptr(), corners.len() as u32);
            unsafe { black_gpu_upload_geometry(game.gpu, id, CAPACITY, data, 0, size) }
        };
        let used = 2..26;
        for id in used.clone() {
            assert!(hold(id, 96) && !hold(id, 96));
            assert_eq!(upload(id), 0);
        }
        // More of a buffer keeps what this batch uploaded before.
        assert!(hold(2, 1 << 20) && !hold(2, 96));
        // Nothing goes past what the lists said that they read.
        let data = corners.as_ptr();
        let rc = unsafe { black_gpu_upload_geometry(game.gpu, 3, CAPACITY, data, 8192, 96) };
        assert_ne!(rc, 0);
        game.streams[0].id = 2;
        game.frame(0);
        game.check(|i| i + 1);
        game.present();

        // Whole buffers push out those that this batch did not ask for, and go
        // past the budget rather than fail when it needs them all.
        for seed in 1..4 {
            for id in used.clone().take(12) {
                let mut fresh = 0;
                let (gpu, end, size) = (game.gpu, CAPACITY, corners.len() as u32);
                let rc = unsafe { black_gpu_hold_upload12(gpu, id, CAPACITY, end, &mut fresh) };
                assert_eq!(rc, 0, "whole buffer {id}");
                let rc = unsafe { black_gpu_upload_geometry(gpu, id, CAPACITY, data, 0, size) };
                assert_eq!(rc, 0);
            }
            game.streams[0].id = 1 + seed as u32;
            game.frame(seed);
            game.check(|i| i + 1);
            game.present();
        }
    });
}

// The program writes its geometry where the device can read it. Black copied it
// all the same, which took 1.3 GB and 140 MB a frame of a large game.
#[test]
fn draws_read_the_upload_heap_itself() {
    const SIZE: u32 = 65536;
    with_sprites(28, |mut game| {
        let gpu = game.gpu;
        let corners = |far: f32| -> Vec<u8> {
            [[-1.0f32, 1.0], [far, 1.0], [-1.0, -far]]
                .iter()
                .flat_map(|&[x, y]| [x, y, 1.0, 1.0, 0.5, 0.5, 0.0, 1.0])
                .flat_map(f32::to_le_bytes)
                .collect()
        };
        let mut heap = std::ptr::null_mut();
        let rc = unsafe { black_heap_create12(gpu, 2, 2 * u64::from(SIZE), 0, &mut heap) };
        assert_eq!(rc, 0);
        let at = u64::from(SIZE);
        let place = unsafe { black_lab_readback12(heap, at, SIZE as usize) };
        let write = |bytes: &[u8]| unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), place, bytes.len());
        };
        let borrow = |heap, at, end| {
            let mut fresh = 0;
            let rc = unsafe { black_gpu_borrow_upload12(gpu, 2, SIZE, end, heap, at, &mut fresh) };
            (rc == 0).then_some(fresh != 0)
        };
        let upload = |src: *const u8| {
            let rc = unsafe { black_gpu_upload_geometry(gpu, 2, SIZE, src, 0, 96) };
            assert_eq!(rc, 0);
        };
        assert_eq!(borrow(heap, at + 1, 96), None, "past the heap");
        game.streams[0].id = 2;

        write(&corners(3.0));
        assert_eq!(borrow(heap, at, 96), Some(true));
        assert_eq!(borrow(heap, at, SIZE), Some(false));
        upload(place);
        game.frame(0);
        game.check(|i| i + 1);
        game.present();

        // Nobody uploads this one: an empty triangle, written in place.
        write(&corners(-1.0));
        assert_eq!(borrow(heap, at, 96), Some(false));
        game.frame(1);
        let mut data = vec![0; SIDE * SIDE * 4];
        unsafe {
            assert_eq!(black_gpu_copy(gpu), 0);
            assert_eq!(black_gpu_read(gpu, data.as_mut_ptr(), data.len()), 0);
        }
        assert!(data.chunks(4).all(|p| p == [0, 0, 0, 255]));
        game.present();

        // A heap apart from the memory of the program gets the bytes from there.
        borrow(heap, at, 96).unwrap();
        upload(corners(3.0).as_ptr());
        game.frame(2);
        // The recorded draws keep the heap, and the buffer does not name it any more.
        unsafe { memory::black_heap_release12(gpu, heap) };
        game.check(|i| i + 1);
        game.present();
        let mut fresh = 0;
        let rc = unsafe { black_gpu_hold_upload12(gpu, 2, SIZE, 96, &mut fresh) };
        assert_eq!((rc, fresh), (0, 1));
        upload(corners(3.0).as_ptr());
        game.frame(3);
        game.check(|i| i + 1);
        game.present();
    });
}

// Vulkan can give the handle of a destroyed view or buffer to a new one. The
// sets that name it have to end with it, and only those.
#[test]
fn a_set_lasts_as_long_as_what_it_names() {
    with_sprites(28, |mut game| {
        let nil = std::ptr::null_mut();
        let lasting = |p: &Pipeline| unsafe { black_lasting_sets12(game.gpu, p.handle.0) };
        let sprite = |red| {
            game.cover((&game.pipeline, nil), red, 1.0);
            game.shown()
        };
        let raw = Sprites::linked(game.gpu, ["raw_vs", "raw_ps"], &[], &[(28, 15)], 0);
        let buffer = |heap: *mut c_void| {
            let mut writes: Vec<_> = (raw.slots.iter())
                .map(|slot| {
                    let mut item = Bound12 {
                        resource: heap,
                        format: 32,
                        sampler: [0; 13],
                    };
                    item.sampler[3] = 1;
                    if slot.kind == 2 {
                        item.resource = [0u32; 4].as_ptr().cast();
                        (item.format, item.sampler[3]) = (16, 0);
                    }
                    Write {
                        binding: slot.binding,
                        element: 0,
                        item,
                    }
                })
                .collect();
            let side = SIDE as f32;
            game.issue(&raw, nil, &mut writes, [0.0, 0.0, side, side, 0.0, 1.0]);
            game.shown()
        };
        // Another handle can share the place of a destroyed one, and then sets end
        // that could have lasted. The addresses decide that, so each round has to
        // lose enough, and one of them no more than it must.
        let mut exact = [false; 2];
        for first in [1, 9, 17] {
            for red in first..first + 8 {
                assert_eq!(usize::from(sprite(red)), red);
            }
            let heaps = [(); 3].map(|()| {
                let mut heap = nil;
                let rc = unsafe { black_heap_create12(game.gpu, 1, 65536, 1, &mut heap) };
                assert_eq!(rc, 0);
                heap
            });
            for heap in heaps {
                assert_eq!(buffer(heap), 0);
            }
            let mut before = [&game.pipeline, &raw].map(lasting);
            assert!(first != 1 || before == [8, 3], "{before:?}");
            for ended in 0..2 {
                if ended == 0 {
                    unsafe { black_surface_release12(game.gpu, game.textures[first + 2]) };
                } else {
                    unsafe { memory::black_heap_release12(game.gpu, heaps[1]) };
                }
                sprite(first);
                sprite(first);
                let now = [&game.pipeline, &raw].map(lasting);
                let lost = [0, 1].map(|i| before[i] - now[i]);
                assert!(lost[ended] >= 1, "{before:?} {now:?}");
                exact[ended] |= lost[ended] == 1 && lost[1 - ended] == 0;
                before = now;
            }
        }
        assert_eq!(exact, [true; 2]);

        let last = texture(game.gpu, 50);
        game.textures[3] = last;
        game.cover((&game.pipeline, nil), 4, 1.0);
        assert_eq!(game.shown(), 50);
    });
}

// The shader returns the four floats of a buffer at an offset from constants.
// Both come from upload memory, which a program fills again for every list.
#[test]
fn copies_of_upload_memory_last_one_list_and_one_batch() {
    with_sprites(28, |game| {
        let pipeline = Sprites::linked(game.gpu, ["raw_vs", "raw_ps"], &[], &[(28, 15)], 0);
        let side = SIDE as f32;
        let draw = |colors: &[[f32; 4]; 2], offsets: &[u32; 4], stamp: u32| {
            let mut writes: Vec<_> = pipeline
                .slots
                .iter()
                .map(|slot| {
                    let mut item = Bound12 {
                        resource: std::ptr::from_ref(colors).cast(),
                        format: 32,
                        sampler: [0; 13],
                    };
                    if slot.kind == 2 {
                        item.resource = std::ptr::from_ref(offsets).cast();
                        item.format = 16;
                    }
                    item.sampler[4] = stamp;
                    Write {
                        binding: slot.binding,
                        element: 0,
                        item,
                    }
                })
                .collect();
            assert_eq!(writes.len(), 2);
            let cell = [0.0, 0.0, side, side, 0.0, 1.0];
            game.issue(&pipeline, std::ptr::null_mut(), &mut writes, cell);
        };
        let color = |red: u8| [f32::from(red) / 255.0, 0.0, 0.0, 1.0];
        let mut colors = [color(10), color(11)];
        let mut offsets = [0; 4];
        draw(&colors, &offsets, 1);
        assert_eq!(game.shown(), 10);

        // The next batch puts other copies where those were.
        let others = ([color(20), color(21)], [16, 0, 0, 0]);
        draw(&others.0, &others.1, 1);
        draw(&colors, &offsets, 1);
        assert_eq!(game.shown(), 10);

        // Another list finds new bytes at both addresses.
        draw(&colors, &offsets, 2);
        colors = [color(30), color(31)];
        draw(&colors, &offsets, 3);
        assert_eq!(game.shown(), 30);
        draw(&colors, &offsets, 4);
        offsets[0] = 16;
        draw(&colors, &offsets, 5);
        assert_eq!(game.shown(), 31);

        // Memory of the translator has no stamp and can change at any time.
        draw(&colors, &offsets, 0);
        colors[1] = color(40);
        draw(&colors, &offsets, 0);
        assert_eq!(game.shown(), 40);

        // Within a list the first copy serves every command.
        draw(&colors, &offsets, 6);
        colors[1] = color(50);
        draw(&colors, &offsets, 6);
        assert_eq!(game.shown(), 40);
    });
}

// The display is RGBA and the game draws in BGRA. Shaders cannot tell which one
// holds their surface, but copies that see its bytes must find BGRA.
#[test]
fn bgra_surfaces_are_presented_until_their_bytes_are_read() {
    with_sprites(87, |mut game| {
        let mut desc = [0; 13];
        (desc[0], desc[4], desc[6]) = (3, SIDE as u32, SIDE as u32);
        (desc[7], desc[8], desc[9], desc[12]) = (1 | 1 << 16, 90, 1, 1);
        let mut heap = std::ptr::null_mut();
        unsafe {
            assert_eq!(black_heap_create12(game.gpu, 1, 65536, 1, &mut heap), 0);
            let rc = black_image_create12(game.gpu, desc.as_ptr(), &mut game.target);
            assert_eq!(rc, 0);
        }
        // Surface bytes to a buffer to the back buffer.
        let bytes = |game: &Sprites| {
            let area = regions::Area {
                src: [0; 3],
                dst: [0; 3],
                size: [SIDE as u32, SIDE as u32, 1],
            };
            for (image, write) in [(game.target, 0), (std::ptr::null_mut(), 1)] {
                let nil = std::ptr::null();
                let (pitch, rows) = (256, SIDE as u32);
                let rc = unsafe {
                    black_transfer_box12(
                        game.gpu, image, 0, heap, 0, pitch, rows, &area, write, nil,
                    )
                };
                assert_eq!(rc, 0);
            }
            game.check_bytes(|i| [0, 0, i as u8 + 1, 255]);
        };
        for seed in 0..12 {
            game.frame(seed);
            let traded = unsafe { black_final_copy12(game.gpu, game.target) };
            assert_eq!(traded, i32::from((3..9).contains(&seed)), "frame {seed}");
            if traded == 1 {
                game.check(|i| i + 1);
            } else {
                bytes(&game);
                unsafe { black_final_copied12(game.gpu, game.target) };
            }
            game.present();
            // The presented image still holds the pixels of the surface.
            if seed == 8 {
                bytes(&game);
                game.present();
            }
        }
        let used = std::mem::take(&mut game.textures);
        for image in used.into_iter().chain([game.target]) {
            unsafe { black_surface_release12(game.gpu, image) };
        }
    });
}

#[test]
#[ignore = "timing; compare with BLACK_SETS12=0"]
fn sprite_recording_cost() {
    with_sprites(28, |game| {
        let mut times = Vec::new();
        for seed in 0..240 {
            let start = std::time::Instant::now();
            game.frame(seed);
            times.push(start.elapsed().as_nanos() as u64);
            // Reading submits, so every frame is a new batch.
            game.check(|i| i + 1);
            game.present();
        }
        times.drain(..40);
        times.sort_unstable();
        let [sets, hits] = game.counts();
        let median = times[times.len() / 2];
        eprintln!(
            "record_us={} ns_per_draw={} sets={sets} hits={hits}",
            median / 1000,
            median / DRAWS as u64
        );
    });
}

const LESS: u32 = 3;
const WRITE: u32 = 16;

impl Sprites {
    fn image(gpu: *mut c_void, format: u32, usage: u32) -> *mut c_void {
        let mut desc = [0; 13];
        (desc[0], desc[4], desc[6]) = (3, SIDE as u32, SIDE as u32);
        (desc[7], desc[8], desc[9], desc[12]) = (1 | 1 << 16, format, 1, usage);
        let mut image = std::ptr::null_mut();
        let rc = unsafe { black_image_create12(gpu, desc.as_ptr(), &mut image) };
        assert_eq!(rc, 0);
        image
    }

    fn cover(&self, output: (&Pipeline, *mut c_void), red: usize, z: f32) {
        let mut constants = [0f32; 36];
        constants[..2].fill(0.5);
        let side = SIDE as f32;
        self.submit(output, red - 1, constants, [0.0, 0.0, side, side, 0.0, z]);
    }

    fn finish(&self) {
        unsafe { black_gpu_pass12(self.gpu, 0) };
    }

    fn ahead(&self, depth: *mut c_void, unwritten: bool) {
        let nil = std::ptr::null_mut();
        unsafe { black_gpu_pass_ahead12(self.gpu, depth, u32::from(unwritten), nil) };
    }

    /// Which depth the open pass has and whether it keeps it. Passes
    /// without dynamic rendering answer whatever the caller expects.
    fn expect_pass(&self, depth: bool, kept: bool) {
        let pass = unsafe { black_open_pass12(self.gpu) };
        let expected = 1 | i32::from(depth) << 1 | i32::from(kept) << 2;
        assert!(pass < 0 || pass == expected, "{pass} is not {expected}");
    }

    fn clear_depth(&self, depth: *mut c_void, z: f32) {
        let rc = unsafe { surfaces::black_surface_clear_depth_stencil12(self.gpu, depth, 1, z, 0) };
        assert_eq!(rc, 0);
    }

    /// Copies an image to the back buffer to look at it.
    fn shown_of(&self, heap: *mut c_void, image: *mut c_void) -> u8 {
        let area = regions::Area {
            src: [0; 3],
            dst: [0; 3],
            size: [SIDE as u32, SIDE as u32, 1],
        };
        for (image, write) in [(image, 0), (std::ptr::null_mut(), 1)] {
            let rc = unsafe {
                let (pitch, rows) = (256, SIDE as u32);
                let none = std::ptr::null();
                black_transfer_box12(self.gpu, image, 0, heap, 0, pitch, rows, &area, write, none)
            };
            assert_eq!(rc, 0);
        }
        self.shown()
    }

    /// Which attachments the open pass does not store because no draw touches them.
    #[track_caller]
    fn expect_idle(&self, idle: i32) {
        let pass = unsafe { black_open_pass12(self.gpu) };
        assert!(
            pass < 0 || pass >> 8 == idle,
            "{:#x} is not {idle:#x}",
            pass >> 8
        );
    }

    fn shown(&self) -> u8 {
        let mut data = vec![0; SIDE * SIDE * 4];
        unsafe {
            assert_eq!(black_gpu_copy(self.gpu), 0);
            assert_eq!(black_gpu_read(self.gpu, data.as_mut_ptr(), data.len()), 0);
        }
        assert!(data.chunks(4).all(|p| p == &data[..4]), "{:?}", &data[..8]);
        self.present();
        data[0]
    }
}

// Promises that no draw writes the depth, some of them broken. The image must
// hold every write either way, and the pass must know when to keep it.
#[test]
fn passes_that_only_test_depth_leave_it_in_memory() {
    with_sprites(28, |game| {
        let [test, write] =
            [LESS, LESS | WRITE].map(|depth| Sprites::pipeline(game.gpu, 28, depth));
        let depth = Sprites::image(game.gpu, 40, 2);
        let (test, write) = ((&test, depth), (&write, depth));
        let promise = |unwritten| game.ahead(std::ptr::null_mut(), unwritten);

        // A clear waiting for the pass still reaches memory.
        game.clear_depth(depth, 1.0);
        promise(true);
        game.cover(test, 1, 0.9);
        game.expect_pass(true, false);
        game.finish();
        promise(false);
        game.cover(write, 2, 0.5);
        game.finish();
        promise(true);
        game.cover(test, 3, 0.4);
        game.expect_pass(true, true);
        game.cover(test, 4, 0.6);
        game.finish();
        game.cover(test, 5, 0.6);
        assert_eq!(game.shown(), 3);

        // A draw breaks the promise in the middle of the pass.
        game.cover(test, 6, 0.4);
        game.expect_pass(true, true);
        game.cover(write, 7, 0.3);
        game.expect_pass(true, false);
        game.finish();
        game.cover(test, 8, 0.4);
        assert_eq!(game.shown(), 7);

        // So does a clear.
        game.cover(test, 9, 0.2);
        game.expect_pass(true, true);
        game.clear_depth(depth, 0.1);
        game.cover(test, 10, 0.2);
        game.finish();
        game.cover(test, 11, 0.2);
        assert_eq!(game.shown(), 9);
        unsafe { black_surface_release12(game.gpu, depth) };
    });
}

// An effect without depth between draws that test it, on one color image.
#[test]
fn effects_share_the_pass_of_the_draws_around_them() {
    with_sprites(28, |mut game| {
        game.target = Sprites::image(game.gpu, 28, 1);
        let [test, write] =
            [LESS, LESS | WRITE].map(|depth| Sprites::pipeline(game.gpu, 28, depth));
        let depth = Sprites::image(game.gpu, 40, 2);
        let nil = std::ptr::null_mut();
        let effect = (&game.pipeline, nil);
        let mut heap = std::ptr::null_mut();
        let rc = unsafe { black_heap_create12(game.gpu, 1, 65536, 1, &mut heap) };
        assert_eq!(rc, 0);
        let shown = || game.shown_of(heap, game.target);
        // The first ones draw apart while a worker compiles the variant.
        let mut joined = 0;
        for _ in 0..400 {
            game.ahead(nil, false);
            game.clear_depth(depth, 1.0);
            game.cover((&write, depth), 1, 0.5);
            game.finish();
            game.ahead(depth, true);
            game.cover(effect, 2, 0.9);
            joined += i32::from(unsafe { black_open_pass12(game.gpu) } & 2 != 0);
            game.cover((&test, depth), 3, 0.6);
            game.expect_pass(true, true);
            assert_eq!(shown(), 2);
            if joined == 3 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(joined > 1);
        // Without a hint it stays in the pass that is open.
        game.ahead(nil, false);
        game.cover((&test, depth), 4, 0.4);
        game.expect_pass(true, false);
        game.cover(effect, 5, 0.9);
        game.expect_pass(true, false);
        game.cover((&test, depth), 6, 0.6);
        assert_eq!(shown(), 5);
        // And it opens its own when nobody needs a depth.
        game.cover(effect, 7, 0.9);
        game.expect_pass(false, false);
        game.cover((&test, depth), 8, 0.4);
        game.expect_pass(true, false);
        assert_eq!(shown(), 8);
        for image in [depth, game.target] {
            unsafe { black_surface_release12(game.gpu, image) };
        }
    });
}

// Promises about which color images a pass touches, some of them broken. Those
// it does not must keep what they held.
#[test]
fn passes_leave_the_images_that_no_draw_touches_in_memory() {
    with_sprites(28, |mut game| {
        const DEPTH: i32 = 256;
        let gpu = game.gpu;
        let [first, none] =
            [15, 0].map(|write| Sprites::pipeline_with(gpu, &[(28, write), (28, 0)], 1));
        let test = Sprites::pipeline_with(gpu, &[(28, 15), (28, 0)], LESS);
        let depth = Sprites::image(gpu, 40, 2);
        (game.target, game.extra) = (Sprites::image(gpu, 28, 1), Sprites::image(gpu, 28, 1));
        let mut heap = std::ptr::null_mut();
        let rc = unsafe { black_heap_create12(gpu, 1, 65536, 1, &mut heap) };
        assert_eq!(rc, 0);
        let clear = |image, red: u8| {
            let color = [f32::from(red) / 255.0, 0.0, 0.0, 1.0];
            let rc = unsafe { surfaces::black_surface_clear12(gpu, image, 28, color.as_ptr()) };
            assert_eq!(rc, 0);
        };
        let promise = |touched| unsafe { black_gpu_pass_colors12(gpu, touched) };
        let shown = || [game.target, game.extra].map(|image| game.shown_of(heap, image));

        // Clears that wait for the pass still reach memory.
        clear(game.target, 20);
        clear(game.extra, 21);
        game.clear_depth(depth, 1.0);
        promise(1);
        game.cover((&first, depth), 1, 0.5);
        game.expect_idle(0);
        assert_eq!(shown(), [1, 21]);
        // Now nothing waits, so only the first image goes in and out.
        game.cover((&first, depth), 2, 0.5);
        game.expect_idle(2 | DEPTH);
        assert_eq!(shown(), [2, 21]);

        // Draws break the promise in the middle of the pass.
        promise(0);
        game.cover((&none, depth), 3, 0.5);
        game.expect_idle(3 | DEPTH);
        game.cover((&first, depth), 4, 0.5);
        game.expect_idle(2 | DEPTH);
        game.cover((&test, depth), 5, 0.5);
        game.expect_idle(2);
        game.cover((&test, depth), 6, 1.0);
        assert_eq!(shown(), [5, 21]);
        // Each of those passes does not make the same mistake again.
        game.cover((&none, depth), 3, 0.5);
        game.expect_idle(2 | DEPTH);
        game.cover((&first, depth), 6, 0.5);
        game.expect_idle(2 | DEPTH);
        assert_eq!(shown(), [6, 21]);
        game.cover((&first, depth), 6, 0.5);
        game.expect_idle(2);

        // Clears break it too.
        let old = depth;
        let depth = Sprites::image(gpu, 40, 2);
        game.clear_depth(depth, 1.0);
        game.cover((&test, depth), 6, 0.5);
        game.finish();
        game.cover((&first, depth), 7, 0.5);
        game.expect_idle(2 | DEPTH);
        clear(game.extra, 22);
        game.cover((&none, depth), 8, 0.5);
        game.expect_idle(1 | DEPTH);
        assert_eq!(shown(), [7, 22]);
        game.cover((&first, depth), 9, 0.5);
        game.clear_depth(depth, 0.5);
        game.cover((&test, depth), 10, 0.7);
        assert_eq!(shown(), [9, 22]);

        promise(u32::MAX);
        game.cover((&first, depth), 11, 0.5);
        game.expect_idle(0);
        assert_eq!(shown(), [11, 22]);

        // The back buffer has a clear of its own, and each of its three images
        // makes the mistake once.
        promise(0);
        let images = [old, depth, game.target, game.extra];
        game.target = std::ptr::null_mut();
        for red in 30u8..36 {
            game.cover((&none, depth), 12, 0.5);
            game.expect_idle(if red < 33 { 3 | DEPTH } else { 2 | DEPTH });
            let color = [f32::from(red) / 255.0, 0.0, 0.0, 1.0];
            assert_eq!(unsafe { black_gpu_clear(gpu, color.as_ptr()) }, 0);
            assert_eq!(game.shown(), red);
        }
        for image in images {
            unsafe { black_surface_release12(gpu, image) };
        }
    });
}

#[test]
fn only_groupshared_stores_that_can_leave_their_array_branch() {
    let code = shader("cs_shared");
    let branches = |straight| {
        let shader = crate::dxil_spirv::compile_groups(&code, 5, false, straight).unwrap();
        let count = |op| {
            super::instructions::ops(&shader.words)
                .filter(|w| w[0] & 65535 == op)
                .count()
        };
        // OpSelectionMerge and OpSelect, without the guards of buffers.
        (count(247) - count(68), count(169))
    };
    let (guarded, straight) = (branches(false), branches(true));
    // The probe has an `if`, stores past the end once and reads there once.
    assert_eq!(straight.0, 2);
    assert!(guarded.0 >= 8, "{guarded:?}");
    assert_eq!(straight.1, guarded.1 + 2);
}

#[test]
fn a_clear_needs_the_same_color_in_every_tile() {
    with_gpu(|gpu| {
        for (name, extent, ones) in [
            ("cs_zero", [16, 16, 2], 0),
            ("cs_solid", [16, 16, 2], 0b1100),
            ("cs_mixed", [0; 3], 0),
        ] {
            let cs = crate::dxil_spirv::compile(&shader(name), 5).unwrap();
            let (_, blueprint) = draft(gpu, None, &[(5, &cs)], None).unwrap();
            assert_eq!(blueprint.grid, clears::Grid { extent, ones }, "{name}");
        }
    });
}

#[test]
fn a_clear_must_cover_the_entire_grid_once() {
    with_gpu(|gpu| {
        let cs = crate::dxil_spirv::compile(&shader("cs_zero"), 5).unwrap();
        let (_, blueprint) = draft(gpu, None, &[(5, &cs)], None).unwrap();
        let words = &blueprint.code[0].1;
        assert_eq!(
            clears::grid(words),
            Some(clears::Grid {
                extent: [16, 16, 2],
                ones: 0
            })
        );

        // A constant decorated WorkgroupSize takes precedence over LocalSize.
        let uint = instructions::ops(words)
            .find(|op| op[0] & 65535 == 21 && op[2..] == [32, 0])
            .unwrap()[1];
        let vector = instructions::ops(words)
            .find(|op| op[0] & 65535 == 23 && op[2..] == [uint, 3])
            .unwrap()[1];
        let mut smaller = words[..5].to_vec();
        let one = words[3];
        let size = one + 1;
        smaller[3] += 2;
        let mut decorated = false;
        for op in instructions::ops(words) {
            if op[0] & 65535 == 71 && !decorated {
                instructions::emit(&mut smaller, 71, &[size, 11, 25]);
                decorated = true;
            }
            if op[0] & 65535 == 54 {
                instructions::emit(&mut smaller, 43, &[uint, one, 1]);
                instructions::emit(&mut smaller, 44, &[vector, size, one, one, one]);
            }
            smaller.extend_from_slice(op);
        }
        assert!(clears::grid(&smaller).is_none());

        let stores: Vec<_> = instructions::ops_from(words, 5)
            .filter_map(|(at, op)| (op[0] & 65535 == 99).then_some(at))
            .collect();
        assert_eq!(stores.len(), 4);
        let mut repeated = words.clone();
        repeated[stores[3] + 2] = words[stores[2] + 2];
        assert!(clears::grid(&repeated).is_none());
        let mut gap = words.clone();
        gap.drain(stores[1]..stores[1] + 4);
        assert!(clears::grid(&gap).is_none());

        let float = instructions::ops(words)
            .find(|op| op[0] & 65535 == 22)
            .unwrap()[1];
        let mut colored = words.clone();
        let at = instructions::ops_from(words, 5)
            .find(|(_, op)| op[0] & 65535 == 43 && op[1] == float && op[3] == 0)
            .unwrap()
            .0;
        colored[at + 3] = 1f32.to_bits();
        assert_eq!(
            clears::grid(&colored),
            Some(clears::Grid {
                extent: [16, 16, 2],
                ones: 15
            })
        );
        for value in [0.5f32, -0., f32::NAN] {
            colored[at + 3] = value.to_bits();
            assert!(clears::grid(&colored).is_none());
        }
    });
}

#[test]
fn a_scalar_store_needs_no_format_lookup() {
    with_gpu(|gpu| {
        // cs_space replicates one value in every channel of its storage image.
        let cs = crate::dxil_spirv::compile(&shader("cs_space"), 5).unwrap();
        let (pipeline, blueprint) = draft(gpu, None, &[(5, &cs)], None).unwrap();
        assert_eq!(pipeline.volume_sets, 0);
        let words = &blueprint.code[0].1;
        assert!(instructions::ops(words).any(|i| i[0] & 65535 == 99));
    });
}

#[test]
fn a_fixed_storage_image_needs_one_window_read() {
    with_gpu(|gpu| {
        // cs_static writes one float4 to u0. Only its A8 flag needs a read.
        let cs = crate::dxil_spirv::compile(&shader("cs_static"), 5).unwrap();
        let (pipeline, blueprint) = draft(gpu, None, &[(5, &cs)], None).unwrap();
        assert_eq!(pipeline.volume_sets, 1);
        assert_eq!(pipeline.window_words, 2);
        let binding = pipeline.slots.len() as u32;
        let words = &blueprint.code[0].1;
        let map = instructions::ops(words)
            .find_map(|op| match (op[0] & 65535, &op[1..]) {
                (71, &[var, 33, slot]) if slot == binding => Some(var),
                _ => None,
            })
            .unwrap();
        let accesses = instructions::ops(words)
            .filter(|op| matches!(op[0] & 65535, 65 | 66) && op[3] == map)
            .count();
        assert_eq!(accesses, 1);
    });
}

#[test]
fn a_constant_buffer_ends_where_its_shader_declares_it() {
    with_gpu(|gpu| {
        let half = include_str!("../../../../../probes/dxil/half.h");
        // It reads `singles[id]`, so the converter gives its array 64 KiB.
        let shader = crate::dxil_spirv::compile(&bytes(half, "alone"), 5).unwrap();
        let rows = shader.bindings.iter().find(|b| b.kind == 2 && b.reg == 0);
        let bytes = rows.unwrap().stride;
        assert_eq!(bytes.next_multiple_of(16), 80);
        let sizes = uniforms::sizes(&shader.words);
        assert_eq!(sizes.get(&rows.unwrap().binding), Some(&65536));
        let (pipeline, layout) = draft(gpu, None, &[(5, &shader)], None).unwrap();
        let slot = |s: &Binding| s.kind == 2 && s.reg == 0;
        let at = pipeline.slots.iter().position(slot).unwrap();
        assert_eq!(pipeline.info[at].uniform, 80);
        assert_eq!(layout.slots.iter().find(|s| slot(s)).unwrap().stride, 0);
    });
}

#[test]
fn plain_table_digest() {
    with_gpu(|gpu| {
        let vertex = shader("sample_vs60");
        let pixel = shader("sample_ps60");
        let vs = crate::dxil::compile(&vertex, 1).unwrap();
        let mut ps = crate::dxil::compile(&pixel, 0).unwrap();
        crate::dxil::link(&vertex, &pixel, &mut ps.words).unwrap();
        let (_, blueprint) =
            draft(gpu, None, &[(1, &vs), (0, &ps)], Some(&Graphics::default())).unwrap();
        assert_eq!(
            blueprint.digest.as_slice(),
            &[
                108, 130, 121, 205, 62, 5, 245, 33, 205, 149, 220, 5, 52, 218, 35, 81, 65, 120,
                200, 183, 75, 19, 219, 81, 103, 82, 156, 121, 210, 255, 25, 104
            ]
        );
    });
}

#[test]
fn texture_tables_need_no_private_maps() {
    with_gpu(|gpu| {
        if !resident::supported(gpu) {
            return;
        }
        let tables = include_str!("../../../../../probes/dxil/tables.h");
        let compile = |name, stage| crate::dxil::compile(&bytes(tables, name), stage).unwrap();
        let vs = compile("cell_vs", 1);
        let ps = compile("array_ps", 0);
        let graphics = Graphics {
            count: 1,
            samples: 1,
            topology: 3,
            ..Default::default()
        };
        let (pipeline, layout) = draft(gpu, None, &[(1, &vs), (0, &ps)], Some(&graphics)).unwrap();
        assert_eq!(pipeline.indirect.len(), 2);
        assert_eq!(layout.slots.iter().filter(|s| s.heap == 2).count(), 0);
        assert!(pipeline.resident);
        let starts: Vec<_> = layout
            .slots
            .iter()
            .filter(|s| s.heap == 6)
            .map(|s| s.stride)
            .collect();
        assert_eq!(starts, [0, 1]);
    });
}

#[test]
fn consecutive_draws_share_the_last_set_without_hashing() {
    with_sprites(28, |game| {
        let mut counts = [0; 3];
        for red in [1, 2, 1] {
            for _ in 0..64 {
                game.cover((&game.pipeline, std::ptr::null_mut()), red, 1.0);
            }
        }
        unsafe { black_sets12(game.gpu, counts.as_mut_ptr()) };
        assert_eq!(game.shown(), 1);
        assert_eq!(counts, [2, 190, 189]);
    });
}
