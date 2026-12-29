//! Upscalers that a game brings in a library: XeSS, and FSR from 3.1 on. While one runs, the player
//! can have Snapdragon Game Super Resolution 2 take its place, see `d3d12/upscale.rs`. The library
//! stays loaded and gets every other call, so the player can have it back at any time.
use super::d3d12::{upscale, words};
use super::*;
use std::time::Duration;
use upscale::{Frame, INVERTED, Images, RANGE, RESET};

const XESS: &str = "libxess.dll";
/// The second one only picks a library that does the work.
const FFX: [&str; 2] = ["amd_fidelityfx_dx12.dll", "amd_fidelityfx_loader_dx12.dll"];
/// How often the display hears that a game still upscales. It forgets after a few seconds.
const REMIND: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Library {
    Xess = 1,
    Fsr = 2,
}

/// What the display shows of the upscaler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum State {
    Own = 0,
    Replaced = 1,
    /// The game does not say how deep the image is.
    NoDepth = 2,
    /// It gives something that GSR 2 cannot take.
    Unsupported = 3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Shown {
    library: Library,
    state: State,
    render: [u32; 2],
    size: [u32; 2],
}

#[derive(Clone, Copy, Debug)]
struct Context {
    size: [u32; 2],
    flags: u32,
    velocity: [f32; 2],
    jitter: [f32; 2],
    multiplier: f32,
    mask_limit: f32,
    replaced: bool,
}

impl Default for Context {
    fn default() -> Self {
        Self {
            size: [0; 2],
            flags: 0,
            velocity: [1.0; 2],
            jitter: [1.0; 2],
            multiplier: 1.0,
            mask_limit: 0.8,
            replaced: false,
        }
    }
}

#[derive(Default)]
pub(super) struct Scaler {
    xess: BTreeMap<u64, Context>,
    fsr: BTreeMap<u64, Context>,
    /// FSR contexts whose creation has not returned yet, by where the game wants them.
    made: BTreeMap<u64, Context>,
    shown: Option<(Shown, Instant)>,
}

/// Whether calls of a function have to go through Black, although a library of the game has it.
pub(super) fn watches(dll: &str, function: &str) -> bool {
    let watched = if dll == XESS {
        matches!(
            function,
            "xessD3D12Init"
                | "xessD3D12Execute"
                | "xessDestroyContext"
                | "xessSetExposureMultiplier"
                | "xessSetJitterScale"
                | "xessSetMaxResponsiveMaskValue"
                | "xessSetVelocityScale"
        )
    } else {
        FFX.contains(&dll)
            && matches!(
                function,
                "ffxCreateContext" | "ffxDestroyContext" | "ffxDispatch"
            )
    };
    watched && forced() != Some(false) && !crate::wow::enabled()
}

/// BLACK_GSR2, which decides instead of the player.
fn forced() -> Option<bool> {
    static FORCED: std::sync::LazyLock<Option<bool>> =
        std::sync::LazyLock::new(|| match std::env::var("BLACK_GSR2").as_deref() {
            Ok("0") => Some(false),
            Ok("1") => Some(true),
            _ => None,
        });
    *FORCED
}

#[cfg(all(target_os = "android", not(test)))]
mod display {
    unsafe extern "C" {
        fn black_local_scaler(library: u32, state: u32, render: *const u32, size: *const u32);
        fn black_local_replaces_scaler() -> i32;
    }

    pub(super) fn show(shown: &super::Shown) {
        let [library, state] = [shown.library as u32, shown.state as u32];
        unsafe { black_local_scaler(library, state, shown.render.as_ptr(), shown.size.as_ptr()) };
    }

    pub(super) fn wants() -> bool {
        (unsafe { black_local_replaces_scaler() }) != 0
    }
}

#[cfg(not(all(target_os = "android", not(test))))]
mod display {
    pub(super) fn show(_: &super::Shown) {}

    pub(super) fn wants() -> bool {
        false
    }
}

/// One request of a game, as both libraries mean it.
struct Call {
    library: Library,
    context: u64,
    list: u64,
    images: Images,
    frame: Frame,
    /// Set when the call has something that GSR 2 cannot take.
    refused: bool,
}

fn pair(words: &[u32]) -> [u32; 2] {
    [words[0], words[1]]
}

fn floats(words: &[u32]) -> [f32; 2] {
    pair(words).map(f32::from_bits)
}

fn long(words: &[u32]) -> u64 {
    u64::from(words[0]) | u64::from(words[1]) << 32
}

/// The vectors say where each pixel was, and the shader wants the way back in clip space.
fn motion_scale(uv: [f32; 2]) -> [f32; 2] {
    uv.map(|n| -2.0 * n)
}

impl Context {
    /// `xess_d3d12_execute_params_t`.
    fn xess(&self, img: &Image, context: u64, list: u64, at: u64) -> Result<Call> {
        const HIGH_RES: u32 = 1;
        const INVERTED_DEPTH: u32 = 2;
        const EXPOSURE_TEXTURE: u32 = 4;
        const MASK: u32 = 8;
        const NDC: u32 = 0x10;
        const LDR: u32 = 0x40;
        const JITTERED: u32 = 0x80;
        let w: [u32; 30] = words(img, at)?;
        let on = |flag| self.flags & flag != 0;
        let render = pair(&w[16..]);
        let field = if on(HIGH_RES) { self.size } else { render };
        let velocity: [f32; 2] = std::array::from_fn(|i| {
            if on(NDC) {
                self.velocity[i] * [0.5, -0.5][i]
            } else {
                self.velocity[i] / field[i] as f32
            }
        });
        let [x, y] = floats(&w[12..]);
        let scale = if on(EXPOSURE_TEXTURE) || on(LDR) {
            1.0
        } else {
            f32::from_bits(w[14])
        };
        let given = |flag, handle| if on(flag) { handle } else { 0 };
        let mut flags = 0;
        for (set, flag) in [
            (on(INVERTED_DEPTH), INVERTED),
            (!on(LDR), RANGE),
            (w[15] != 0, RESET),
        ] {
            flags |= if set { flag } else { 0 };
        }
        Ok(Call {
            library: Library::Xess,
            context,
            list,
            images: Images {
                color: long(&w[0..]),
                motion: long(&w[2..]),
                depth: long(&w[4..]),
                exposure: given(EXPOSURE_TEXTURE, long(&w[6..])),
                mask: given(MASK, long(&w[8..])),
                output: long(&w[10..]),
            },
            frame: Frame {
                context,
                render,
                size: self.size,
                color_base: pair(&w[18..]),
                motion_base: pair(&w[20..]),
                depth_base: pair(&w[22..]),
                mask_base: pair(&w[24..]),
                output_base: pair(&w[28..]),
                motion_scale: motion_scale(velocity),
                motion_ratio: std::array::from_fn(|i| field[i] as f32 / render[i].max(1) as f32),
                jitter: [x * self.jitter[0], y * self.jitter[1]],
                light: scale * self.multiplier,
                mask_limit: self.mask_limit,
                fov: 1.0,
                flags,
            },
            refused: on(JITTERED),
        })
    }

    /// `ffxDispatchDescUpscale`.
    fn fsr(&self, img: &Image, context: u64, at: u64) -> Result<Call> {
        const HDR: u32 = 1;
        const HIGH_RES: u32 = 2;
        const JITTERED: u32 = 4;
        const INVERTED_DEPTH: u32 = 8;
        let w: [u32; 108] = words(img, at)?;
        let on = |flag| self.flags & flag != 0;
        // 48 bytes each.
        let image = |n: usize| long(&w[6 + 12 * n..]);
        let render = pair(&w[94..]);
        let size = match pair(&w[96..]) {
            [0, _] | [_, 0] => self.size,
            size => size,
        };
        let field = if on(HIGH_RES) { size } else { render };
        let scale = floats(&w[92..]);
        let before = f32::from_bits(w[101]);
        let tall = (f32::from_bits(w[105]) * 0.5).tan();
        let fov = tall * render[0] as f32 / render[1].max(1) as f32;
        let mut flags = 0;
        for (set, flag) in [
            (on(INVERTED_DEPTH), INVERTED),
            (on(HDR), RANGE),
            (w[102] & 0xff != 0, RESET),
        ] {
            flags |= if set { flag } else { 0 };
        }
        Ok(Call {
            library: Library::Fsr,
            context,
            list: long(&w[4..]),
            images: Images {
                color: image(0),
                depth: image(1),
                motion: image(2),
                exposure: image(3),
                mask: image(4),
                output: image(6),
            },
            frame: Frame {
                context,
                render,
                size,
                motion_scale: motion_scale(std::array::from_fn(|i| {
                    scale[i] / field[i].max(1) as f32
                })),
                motion_ratio: std::array::from_fn(|i| field[i] as f32 / render[i].max(1) as f32),
                jitter: floats(&w[90..]),
                light: if before > 0.0 { before.recip() } else { 1.0 },
                mask_limit: 0.9,
                fov: if fov.is_finite() && fov > 0.0 {
                    fov
                } else {
                    1.0
                },
                flags,
                ..Default::default()
            },
            refused: on(JITTERED),
        })
    }
}

impl Scaler {
    /// The context of a call, which says how the game set it up.
    fn context(&mut self, library: Library, id: u64) -> Option<&mut Context> {
        match library {
            Library::Xess => self.xess.get_mut(&id),
            Library::Fsr => self.fsr.get_mut(&id),
        }
    }

    /// Finds an FSR context by its value, which exists since its creation returned.
    fn settle(&mut self, at: u64, id: u64) {
        if !self.fsr.contains_key(&id)
            && let Some(context) = self.made.remove(&at)
        {
            self.fsr.insert(id, context);
        }
    }

    fn show(&mut self, shown: Shown) {
        let new = self.shown.as_ref().is_none_or(|(old, _)| *old != shown);
        if !new && self.shown.as_ref().is_some_and(|s| s.1.elapsed() < REMIND) {
            return;
        }
        // Some games draw at another size in each frame.
        let sizes = |s: &Shown| (s.library, s.state, s.size);
        if self
            .shown
            .as_ref()
            .is_none_or(|(old, _)| sizes(old) != sizes(&shown))
        {
            let [w, h] = shown.render;
            let [x, y] = shown.size;
            eprintln!(
                "compat upscaler {:?} {w}x{h} to {x}x{y}, GSR 2 {:?}",
                shown.library, shown.state
            );
        }
        display::show(&shown);
        self.shown = Some((shown, Instant::now()));
    }
}

impl System {
    /// The address of a function that `watches` names, for a game that looks it up.
    pub(super) fn scaler_gate(&mut self, img: &Image, dll: &str, function: &str) -> Result<u64> {
        let name = format!("{dll}!{function}");
        let known = img.imports.iter().chain(&self.functions);
        if let Some((&address, _)) = known.into_iter().find(|(_, s)| s.as_ref() == name) {
            return Ok(address);
        }
        if self.functions.len() >= 4096 {
            return Err("too many dynamic symbols".into());
        }
        let address = SYMBOLS + self.functions.len() as u64 * 16;
        self.functions.insert(address, name.into());
        Ok(address)
    }

    /// Follows a call to an upscaler, and answers it when GSR 2 does the work.
    pub(super) fn scaler(
        &mut self,
        dll: &str,
        function: &str,
        cpu: &Cpu,
        img: &Image,
    ) -> Result<Option<u64>> {
        if !watches(dll, function) {
            return Ok(None);
        }
        let [a, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let real = |n: usize| f32::from_bits(cpu.ymm[n][0] as u32);
        let scaler = &mut self.scaler;
        // The library answers for what cannot be read.
        let call = match function {
            "xessD3D12Init" => {
                let Ok(w) = words::<4>(img, b) else {
                    return Ok(None);
                };
                let context = scaler.xess.entry(a).or_default();
                context.size = pair(&w);
                context.flags = w[3];
                return Ok(None);
            }
            "xessSetVelocityScale" => {
                scaler.xess.entry(a).or_default().velocity = [real(1), real(2)];
                return Ok(None);
            }
            "xessSetJitterScale" => {
                scaler.xess.entry(a).or_default().jitter = [real(1), real(2)];
                return Ok(None);
            }
            "xessSetExposureMultiplier" => {
                scaler.xess.entry(a).or_default().multiplier = real(1);
                return Ok(None);
            }
            "xessSetMaxResponsiveMaskValue" => {
                scaler.xess.entry(a).or_default().mask_limit = real(1).clamp(0.0, 1.0);
                return Ok(None);
            }
            "xessDestroyContext" => {
                let gone = scaler.xess.remove(&a);
                return self.leave_scaler(a, gone).map(|()| None);
            }
            "ffxCreateContext" => {
                const UPSCALE: u64 = 0x10000;
                scaler.made.remove(&a);
                let Ok([kind, _, _, _, flags, _, _, w, h]) = words(img, b) else {
                    return Ok(None);
                };
                if u64::from(kind) == UPSCALE {
                    let size = [w, h];
                    scaler.made.insert(
                        a,
                        Context {
                            size,
                            flags,
                            ..Default::default()
                        },
                    );
                }
                return Ok(None);
            }
            "ffxDestroyContext" => {
                let Ok(id) = img.read64(a) else {
                    return Ok(None);
                };
                scaler.settle(a, id);
                let gone = scaler.fsr.remove(&id);
                return self.leave_scaler(id, gone).map(|()| None);
            }
            "ffxDispatch" => {
                const UPSCALE: u64 = 0x10001;
                let (Ok(UPSCALE), Ok(id)) = (img.read64(b), img.read64(a)) else {
                    return Ok(None);
                };
                scaler.settle(a, id);
                match scaler.fsr.get(&id) {
                    Some(context) => context.fsr(img, id, b),
                    None => return Ok(None),
                }
            }
            _ => match scaler.xess.get(&a) {
                Some(context) => context.xess(img, a, b, c),
                None => return Ok(None),
            },
        };
        match call {
            Ok(call) => self.replace_scaler(call),
            Err(_) => Ok(None),
        }
    }

    fn leave_scaler(&mut self, id: u64, context: Option<Context>) -> Result<()> {
        if context.is_some_and(|c| c.replaced) {
            self.reclaim12()?;
            self.join_graphics(true)?;
            self.gpu12.forget_upscale(id);
        }
        Ok(())
    }

    fn replace_scaler(&mut self, call: Call) -> Result<Option<u64>> {
        let Call {
            library,
            context: id,
            list,
            images,
            mut frame,
            refused,
        } = call;
        let wanted = forced().unwrap_or_else(display::wants);
        let known = self.scaler.context(library, id).copied();
        let before = known.is_some_and(|c| c.replaced);
        self.reclaim12()?;
        self.join_graphics(true)?;
        let mut state = if images.depth == 0 {
            State::NoDepth
        } else if refused || !self.gpu12.upscales(&images, &frame) {
            State::Unsupported
        } else {
            State::Own
        };
        if wanted && state == State::Own {
            // What it remembers is from before the game's own one took over.
            if !before {
                frame.flags |= RESET;
            }
            state = if self.gpu12.record_upscale(list, &images, frame)? {
                State::Replaced
            } else {
                State::Unsupported
            };
        }
        let replaced = state == State::Replaced;
        if before && !replaced {
            self.gpu12.forget_upscale(id);
        }
        if let Some(context) = self.scaler.context(library, id) {
            context.replaced = replaced;
        }
        self.scaler.show(Shown {
            library,
            state,
            render: frame.render,
            size: frame.size,
        });
        Ok(replaced.then_some(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(img: &mut Image, at: u64, words: &[(usize, u32)]) {
        for &(index, value) in words {
            let p = img.offset(at + index as u64 * 4, 4).unwrap();
            img.mem[p..p + 4].copy_from_slice(&value.to_le_bytes());
        }
    }

    fn near(a: [f32; 2], b: [f32; 2]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6)
    }

    #[test]
    fn xess_calls_mean_the_same_in_every_unit_of_vectors() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let at = img.stack - 512;
        put(
            &mut img,
            at,
            &[(0, 10), (2, 20), (4, 30), (6, 40), (8, 50), (10, 60)],
        );
        let sizes = [(16, 853), (17, 533), (18, 1), (23, 2), (28, 3)];
        put(&mut img, at, &sizes);
        let reals = [(12, 0.25f32), (13, -0.5), (14, 4.0)].map(|(i, v)| (i, v.to_bits()));
        put(&mut img, at, &reals);
        let mut context = Context {
            size: [1280, 800],
            velocity: [2.0, 3.0],
            multiplier: 0.5,
            ..Default::default()
        };
        let call = context.xess(&img, 7, 8, at)?;
        assert_eq!((call.context, call.list, call.refused), (7, 8, false));
        let i = call.images;
        assert_eq!([i.color, i.motion, i.depth, i.output], [10, 20, 30, 60]);
        // Neither was announced, so what is there has no meaning.
        assert_eq!([i.exposure, i.mask], [0, 0]);
        let f = call.frame;
        assert_eq!([f.render, f.size], [[853, 533], [1280, 800]]);
        assert_eq!(
            [f.color_base[0], f.depth_base[1], f.output_base[0]],
            [1, 2, 3]
        );
        assert_eq!((f.jitter, f.light, f.flags), ([0.25, -0.5], 2.0, RANGE));
        assert!(near(f.motion_scale, [-4.0 / 853.0, -6.0 / 533.0]));
        assert_eq!(f.motion_ratio, [1.0; 2]);

        // Those of Cyberpunk 2077: the vectors go up in clip space.
        context.flags = 0x1e;
        let call = context.xess(&img, 7, 8, at)?;
        assert_eq!([call.images.exposure, call.images.mask], [40, 50]);
        assert!(near(call.frame.motion_scale, [-2.0, 3.0]));
        assert_eq!(
            (call.frame.light, call.frame.flags),
            (0.5, RANGE | INVERTED)
        );

        context.flags = 0x81;
        let call = context.xess(&img, 7, 8, at)?;
        assert!(call.refused);
        assert!(near(
            call.frame.motion_ratio,
            [1280.0 / 853.0, 800.0 / 533.0]
        ));
        assert!(near(call.frame.motion_scale, [-4.0 / 1280.0, -6.0 / 800.0]));
        Ok(())
    }

    #[test]
    fn fsr_dispatches_are_read_where_the_library_has_them() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let at = img.stack - 1024;
        put(
            &mut img,
            at,
            &[
                (4, 9),
                (6, 10),
                (18, 30),
                (30, 20),
                (42, 40),
                (54, 50),
                (66, 70),
                (78, 60),
            ],
        );
        put(&mut img, at, &[(94, 640), (95, 400), (102, 1)]);
        let reals = [
            (90, 0.25f32),
            (91, 0.5),
            (92, 640.0),
            (93, 400.0),
            (101, 4.0),
            (105, 1.0),
        ]
        .map(|(i, v)| (i, v.to_bits()));
        put(&mut img, at, &reals);
        let context = Context {
            size: [1280, 800],
            flags: 1 | 8,
            ..Default::default()
        };
        let call = context.fsr(&img, 5, at)?;
        let i = call.images;
        assert_eq!(call.list, 9);
        assert_eq!([i.color, i.depth, i.motion], [10, 30, 20]);
        assert_eq!([i.exposure, i.mask, i.output], [40, 50, 60]);
        let f = call.frame;
        assert_eq!([f.render, f.size], [[640, 400], [1280, 800]]);
        assert!(near(f.motion_scale, [-2.0; 2]) && near(f.jitter, [0.25, 0.5]));
        assert_eq!((f.light, f.flags), (0.25, RANGE | INVERTED | RESET));
        assert!((f.fov - 0.5f32.tan() * 1.6).abs() < 1e-6);
        put(&mut img, at, &[(96, 1920), (97, 1200)]);
        assert_eq!(context.fsr(&img, 5, at)?.frame.size, [1920, 1200]);
        Ok(())
    }

    #[test]
    fn an_fsr_context_is_known_by_its_value_once_it_has_one() {
        let mut scaler = Scaler::default();
        scaler.made.insert(100, Context::default());
        scaler.settle(200, 1);
        assert!(scaler.fsr.is_empty());
        scaler.settle(100, 1);
        assert!(scaler.made.is_empty() && scaler.context(Library::Fsr, 1).is_some());
        assert!(scaler.context(Library::Xess, 1).is_none());
    }

    #[test]
    fn only_what_upscales_goes_through_black() {
        for (dll, function, watched) in [
            (XESS, "xessD3D12Execute", true),
            (XESS, "xessGetVersion", false),
            (FFX[0], "ffxDispatch", true),
            (FFX[1], "ffxCreateContext", true),
            (FFX[0], "ffxQuery", false),
            ("other.dll", "ffxDispatch", false),
        ] {
            assert_eq!(watches(dll, function), watched, "{dll}!{function}");
        }
    }
}
