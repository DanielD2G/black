use super::*;
use crate::dxil_spirv::Binding;

fn module(code: &[(u32, &[u32])]) -> Vec<u32> {
    let mut words = vec![0x07230203, 0x10300, 0, 64, 0];
    for (op, args) in code {
        words.push((args.len() as u32 + 1) << 16 | op);
        words.extend(*args);
    }
    words
}

// Types: 1 float, 2 v4, 3 v2, 4 uint, 5 bool. Constants: 6 zero, 7 one, 8 two, 9 three.
const TYPES: [(u32, &[u32]); 9] = [
    (22, &[1, 32]),
    (23, &[2, 1, 4]),
    (23, &[3, 1, 2]),
    (21, &[4, 32, 0]),
    (20, &[5]),
    (43, &[4, 6, 0]),
    (43, &[4, 7, 1]),
    (43, &[4, 8, 2]),
    (43, &[4, 9, 3]),
];

fn pixel(swap: bool, flat: bool) -> Shader {
    let order: [u32; 4] = if swap { [2, 1, 0, 3] } else { [0, 1, 2, 3] };
    let mut code: Vec<(u32, &[u32])> = vec![
        (71, &[20, 34, 0]),
        (71, &[20, 33, 1]),
        (71, &[21, 34, 0]),
        (71, &[21, 33, 2]),
        (71, &[22, 30, 2]),
        (71, &[23, 30, 0]),
    ];
    if flat {
        code.push((71, &[22, 14]));
    }
    code.extend(TYPES);
    let parts: Vec<[u32; 4]> = (0..4).map(|i| [1, 40 + i, 36, order[i as usize]]).collect();
    code.extend::<[(u32, &[u32]); 13]>([
        (25, &[10, 1, 1, 0, 0, 0, 1, 0]),
        (26, &[11]),
        (27, &[12, 10]),
        (32, &[13, 0, 10]),
        (32, &[14, 0, 11]),
        (32, &[15, 1, 3]),
        (32, &[16, 3, 2]),
        (59, &[13, 20, 0]),
        (59, &[14, 21, 0]),
        (59, &[15, 22, 1]),
        (59, &[16, 23, 3]),
        (54, &[1, 30, 0, 1]),
        (248, &[31]),
    ]);
    code.extend::<[(u32, &[u32]); 5]>([
        (61, &[10, 32, 20]),
        (61, &[11, 33, 21]),
        (61, &[3, 34, 22]),
        (86, &[12, 35, 32, 33]),
        (87, &[2, 36, 35, 34]),
    ]);
    code.extend(parts.iter().map(|p| (81, &p[..])));
    code.extend::<[(u32, &[u32]); 4]>([
        (80, &[2, 44, 40, 41, 42, 43]),
        (62, &[23, 44]),
        (253, &[]),
        (56, &[]),
    ]);
    let slot = |binding, kind| Binding {
        binding,
        kind,
        count: 1,
        ..Default::default()
    };
    Shader {
        words: module(&code),
        bindings: vec![slot(1, 0), slot(2, 3)],
        uav_components: 0,
    }
}

// position.xy = input.xy * scale, chosen through a branch on input.z.
fn vertex() -> Shader {
    let mut code: Vec<(u32, &[u32])> = vec![
        (71, &[20, 30, 0]),
        (71, &[21, 30, 1]),
        (71, &[22, 11, 0]),
        (71, &[23, 30, 2]),
        (71, &[24, 33, 5]),
        (71, &[10, 6, 16]),
        (72, &[11, 0, 35, 16]),
    ];
    code.extend(TYPES);
    code.extend::<[(u32, &[u32]); 36]>([
        (43, &[4, 60, 16]),
        (28, &[10, 2, 60]),
        (30, &[11, 10]),
        (32, &[12, 1, 2]),
        (32, &[13, 1, 3]),
        (32, &[14, 3, 2]),
        (32, &[15, 3, 3]),
        (32, &[16, 2, 11]),
        (32, &[17, 2, 2]),
        (46, &[1, 18]),
        (59, &[12, 20, 1]),
        (59, &[13, 21, 1]),
        (59, &[14, 22, 3]),
        (59, &[15, 23, 3]),
        (59, &[16, 24, 2]),
        (54, &[1, 30, 0, 1]),
        (248, &[31]),
        (61, &[2, 32, 20]),
        (61, &[3, 33, 21]),
        (81, &[1, 34, 32, 2]),
        (186, &[5, 35, 34, 18]),
        (247, &[37, 0]),
        (250, &[35, 36, 37]),
        (248, &[36]),
        (249, &[37]),
        (248, &[37]),
        (245, &[4, 38, 6, 31, 7, 36]),
        (65, &[17, 39, 24, 6, 38]),
        (61, &[2, 40, 39]),
        (133, &[2, 41, 32, 40]),
        (62, &[22, 41]),
        (62, &[23, 33]),
        (253, &[]),
        (56, &[]),
        (0, &[]),
        (0, &[]),
    ]);
    Shader {
        words: module(&code),
        bindings: vec![Binding {
            stage: 1,
            kind: 2,
            binding: 5,
            count: 1,
            ..Default::default()
        }],
        uav_components: 0,
    }
}

fn corner(x: f32, y: f32, u: f32, v: f32) -> Vertex {
    let mut all = [(u32::MAX, [0.0; 4]); 32];
    all[0] = (0, [x, y, 1.0, 1.0]);
    all[1] = (1, [u, v, 0.0, 1.0]);
    all
}

#[test]
fn a_view_with_other_channels_is_not_a_copy() {
    let mut view = [28, 4, 0, 1, 0, 1, 4, 0, 0, 0, 0, 0, 0];
    assert_eq!(plain_view(&view, 28), Ok(()));
    assert_eq!(plain_view(&view, 87), Err("view"));
    view[8] = 0x160a; // red and blue exchanged
    assert_eq!(plain_view(&view, 28), Err("mapping"));
}

#[test]
fn only_exact_full_copies_are_recognized() {
    let copy = Copy::new(&[(1, vertex()), (0, pixel(false, false))]).unwrap();
    assert_eq!((copy.image, copy.sampler), (1, 2));
    assert!(Copy::new(&[(1, vertex()), (0, pixel(true, false))]).is_none());
    assert!(Copy::new(&[(1, vertex()), (0, pixel(false, true))]).is_none());

    // Member offset 16, element one: the scale that maps half units to clip space.
    let mut data = [0f32; 12];
    data[8..].copy_from_slice(&[2.0, 2.0, 0.5, 1.0]);
    let check = |v: &[_], strip, cull, data: &[f32]| {
        let bytes = data
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>();
        let quad = Quad {
            vertices: v,
            strip,
            cull,
            ccw: false,
        };
        copy.covers(&quad, &|slot| (slot == 0).then_some(&raw const bytes[..]))
    };
    let [a, b, c, d] = [
        corner(-0.5, 0.5, 0.0, 0.0),
        corner(0.5, 0.5, 1.0, 0.0),
        corner(0.5, -0.5, 1.0, 1.0),
        corner(-0.5, -0.5, 0.0, 1.0),
    ];
    assert_eq!(check(&[a, b, c, a, c, d], false, 0, &data), Ok(()));
    assert_eq!(check(&[a, b, c, a, c, d], false, 2, &data), Ok(()));
    assert_eq!(check(&[a, b, d, c], true, 0, &data), Ok(()));
    assert_eq!(check(&[a, b, c, a, c, d], false, 1, &data), Err("culled"));
    assert_eq!(check(&[a, b, c, a, b, d], false, 0, &data), Err("overlap"));
    assert_eq!(check(&[a, b, c, a, b, c], false, 0, &data), Err("overlap"));
    assert_eq!(
        check(&[a, b, b, a, c, d], false, 0, &data),
        Err("degenerate")
    );
    let shifted = corner(0.5, 0.5, 1.0 - 1.0 / 3040.0, 0.0);
    assert_eq!(
        check(&[a, shifted, c, a, c, d], false, 0, &data),
        Err("scale")
    );
    // The remembered answer lasts only while every constant it used does.
    assert_eq!(check(&[a, b, c, a, c, d], false, 0, &data), Ok(()));
    data[0] = 9.0;
    assert_eq!(check(&[a, b, c, a, c, d], false, 0, &data), Ok(()));
    data[8] = 1.0;
    assert_eq!(check(&[a, b, c, a, c, d], false, 0, &data), Err("scale"));
    assert_eq!(
        check(&[a, b, c, a, c, d], false, 0, &data[..4]),
        Err("position")
    );
}

#[test]
fn vertex_formats_decode_like_the_input_assembler() {
    let floats = [1.5f32, -2.0, 0.25, 4.0].map(f32::to_le_bytes).concat();
    assert_eq!(decode(2, &floats), Some([1.5, -2.0, 0.25, 4.0]));
    assert_eq!(decode(6, &floats), Some([1.5, -2.0, 0.25, 1.0]));
    assert_eq!(decode(16, &floats), Some([1.5, -2.0, 0.0, 1.0]));
    assert_eq!(decode(16, &floats[..7]), None);
    let halves = [0x3c00u16, 0xc000, 0x0001, 0x7c00]
        .map(u16::to_le_bytes)
        .concat();
    assert_eq!(decode(34, &halves), Some([1.0, -2.0, 0.0, 1.0]));
    assert_eq!(decode(10, &halves), None);
    assert_eq!(decode(28, &[255, 0, 51, 255]), Some([1.0, 0.0, 0.2, 1.0]));
}

#[cfg(black_mac_vulkan)]
mod images {
    use super::*;
    use surfaces::black_surface_clear12;

    unsafe extern "C" {
        static black_swap12: *const [usize; 6];
        fn black_gpu_clear(gpu: *mut c_void, color: *const f32) -> i32;
        fn black_gpu_staging(gpu: *mut c_void) -> i32;
        fn black_gpu_copy(gpu: *mut c_void) -> i32;
        fn black_gpu_read(gpu: *mut c_void, out: *mut u8, len: usize) -> i32;
        fn black_gpu_complete(gpu: *mut c_void, wait: i32) -> i32;
        fn black_image_create12(gpu: *mut c_void, desc: *const u32, out: *mut *mut c_void) -> i32;
        fn black_surface_view12(gpu: *mut c_void, surface: *mut c_void, format: u32) -> i32;
        fn black_surface_release12(gpu: *mut c_void, surface: *mut c_void);
        fn black_exchanges12(gpu: *const c_void) -> u64;
        fn black_heap_create12(
            gpu: *mut c_void,
            kind: u32,
            size: u64,
            zeroed: i32,
            out: *mut *mut c_void,
        ) -> i32;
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

    const SIZE: u32 = 16;
    type Create = unsafe extern "C" fn(*mut c_void, u32, u32, u32) -> i32;
    type Publish = unsafe extern "C" fn(*mut c_void, i32, *mut c_void, *mut i32) -> i32;

    struct Game {
        gpu: *mut c_void,
        image: *mut c_void,
        heap: *mut c_void,
    }

    impl Game {
        fn image(gpu: *mut c_void) -> *mut c_void {
            let mut desc = [0; 13];
            desc[0] = 3;
            desc[4] = SIZE;
            desc[6] = SIZE;
            desc[7] = 1 | 1 << 16;
            desc[8] = 28;
            desc[9] = 1;
            desc[12] = 1;
            let mut image = std::ptr::null_mut();
            unsafe {
                assert_eq!(black_image_create12(gpu, desc.as_ptr(), &mut image), 0);
                assert_eq!(black_surface_view12(gpu, image, 28), 0);
            }
            image
        }

        fn clear(&self, red: u8) {
            let color = [f32::from(red) / 255.0, 0.0, 0.0, 1.0];
            let rc = unsafe { black_surface_clear12(self.gpu, self.image, 28, color.as_ptr()) };
            assert_eq!(rc, 0);
        }

        // The final pass: a trade, or an ordinary copy in place of the draw.
        fn copy(&self) -> bool {
            unsafe {
                let traded = black_final_copy12(self.gpu, self.image);
                assert!(traded >= 0);
                if traded == 0 {
                    self.read();
                    black_final_copied12(self.gpu, self.image);
                }
                traded == 1
            }
        }

        // Image to buffer to back buffer.
        fn read(&self) {
            let area = regions::Area {
                src: [0; 3],
                dst: [0; 3],
                size: [SIZE, SIZE, 1],
            };
            for (image, write) in [(self.image, 0), (std::ptr::null_mut(), 1)] {
                let rc = unsafe {
                    black_transfer_box12(
                        self.gpu,
                        image,
                        0,
                        self.heap,
                        0,
                        256,
                        SIZE,
                        &area,
                        write,
                        std::ptr::null(),
                    )
                };
                assert_eq!(rc, 0);
            }
        }

        fn shown(&self) -> u8 {
            let mut data = vec![0; (SIZE * SIZE * 4) as usize];
            unsafe {
                assert_eq!(black_gpu_copy(self.gpu), 0);
                assert_eq!(black_gpu_read(self.gpu, data.as_mut_ptr(), data.len()), 0);
            }
            assert!(
                data.chunks(4).all(|p| p == [data[0], 0, 0, 255]),
                "{:?}",
                &data[..8]
            );
            data[0]
        }

        fn present(&self) {
            unsafe {
                assert_eq!(black_gpu_complete(self.gpu, 1), 0);
                let publish: Publish = std::mem::transmute((*black_swap12)[2]);
                let mut connected = 0;
                assert_eq!(
                    publish(self.gpu, -1, std::ptr::null_mut(), &mut connected),
                    0
                );
            }
        }
    }

    #[test]
    fn traded_images_keep_every_pixel() {
        spirv::with_gpu(|gpu| {
            unsafe {
                let create: Create = std::mem::transmute((*black_swap12)[0]);
                assert_eq!(create(gpu, SIZE, SIZE, 3), 0);
                assert_eq!(black_gpu_staging(gpu), 0);
            }
            let mut heap = std::ptr::null_mut();
            assert_eq!(
                unsafe { black_heap_create12(gpu, 1, 65536, 1, &mut heap) },
                0
            );
            let mut game = Game {
                gpu,
                image: Game::image(gpu),
                heap,
            };
            let mut trades = 0;
            for frame in 1..=12 {
                game.clear(frame);
                let traded = game.copy();
                // The third clear after a copy settles the pattern and changes images.
                assert_eq!(traded, frame > 3, "frame {frame}");
                trades += u64::from(traded);
                assert_eq!(game.shown(), frame);
                game.present();
            }
            assert_eq!(unsafe { black_exchanges12(gpu) }, trades);
            // Read last frame's pixels after they were presented.
            game.read();
            assert_eq!(game.shown(), 12);
            game.present();
            // The surprise costs a while without trades, and never a wrong pixel.
            for frame in 20..24 {
                game.clear(frame);
                assert!(!game.copy());
                assert_eq!(game.shown(), frame);
                game.present();
            }
            unsafe { black_surface_release12(gpu, game.image) };

            // A new image starts over. Drawing on the presented image must not
            // reach the pixels that the surface still owns.
            game.image = Game::image(gpu);
            for frame in 30..36 {
                game.clear(frame);
                let traded = game.copy();
                assert_eq!(traded, frame > 32);
                if frame == 35 {
                    let color = [1.0, 0.0, 0.0, 1.0];
                    assert_eq!(unsafe { black_gpu_clear(gpu, color.as_ptr()) }, 0);
                    assert_eq!(game.shown(), 255);
                } else {
                    assert_eq!(game.shown(), frame);
                }
                game.present();
            }
            game.read();
            assert_eq!(game.shown(), 35);
            game.present();

            // Other images behind the chain leave the surface its pixels, and it can
            // trade with those that come.
            let resize = |size| unsafe {
                assert_eq!(black_gpu_complete(gpu, 1), 0);
                let resize: Create = std::mem::transmute((*black_swap12)[5]);
                assert_eq!(resize(gpu, size, size, 2), 0);
                assert_eq!(black_gpu_staging(gpu), 0);
            };
            unsafe { black_surface_release12(gpu, game.image) };
            game.image = Game::image(gpu);
            for frame in 40..46 {
                game.clear(frame);
                assert_eq!(game.copy(), frame > 42);
                game.present();
            }
            resize(SIZE * 2);
            resize(SIZE);
            game.read();
            assert_eq!(game.shown(), 45);
            game.present();
            for frame in 50..56 {
                game.clear(frame);
                assert_eq!(game.copy(), frame > 52, "frame {frame}");
                assert_eq!(game.shown(), frame);
                game.present();
            }
            unsafe { black_surface_release12(gpu, game.image) };
        });
    }
}
