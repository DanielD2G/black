//! A game that hands its image, depth and vectors to an upscaler gets Snapdragon Game Super
//! Resolution 2 in its place. `scaler.rs` reads what each library asks for. See `native/gsr212.h`.
use super::surfaces::{Reference, Surface, Surfaces};
use super::*;

pub(in crate::win) const INVERTED: u32 = 1;
const MASK: u32 = 2;
pub(in crate::win) const RANGE: u32 = 4;
const EXPOSURE: u32 = 8;
pub(in crate::win) const RESET: u32 = 16;

/// The images of a call, by handle. Zero is one that the game did not give.
#[derive(Clone, Copy, Default, Debug)]
pub(in crate::win) struct Images<T = u64> {
    pub color: T,
    pub motion: T,
    pub depth: T,
    pub mask: T,
    pub exposure: T,
    pub output: T,
}

/// The same as `GsrFrame12`.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
#[repr(C)]
pub(in crate::win) struct Frame {
    pub context: u64,
    /// What the game drew, and what it wants.
    pub render: [u32; 2],
    pub size: [u32; 2],
    pub color_base: [u32; 2],
    pub motion_base: [u32; 2],
    pub depth_base: [u32; 2],
    pub mask_base: [u32; 2],
    pub output_base: [u32; 2],
    pub motion_scale: [f32; 2],
    pub motion_ratio: [f32; 2],
    pub jitter: [f32; 2],
    pub light: f32,
    pub mask_limit: f32,
    pub fov: f32,
    pub flags: u32,
}

const _: () = assert!(size_of::<Frame>() == 104);

unsafe extern "C" {
    fn black_gsr12(gpu: *mut c_void, images: *const [*mut c_void; 6], frame: *const Frame) -> i32;
    fn black_gsr_forget12(gpu: *mut c_void, context: u64);
}

pub(super) struct Upscale {
    images: Images<Reference>,
    frame: Frame,
}

impl Images<Reference> {
    fn all(&self) -> [Reference; 6] {
        [
            self.color,
            self.motion,
            self.depth,
            self.mask,
            self.exposure,
            self.output,
        ]
    }
}

impl Upscale {
    pub(super) fn names(&self, image: Reference) -> bool {
        self.images.all().contains(&image)
    }

    pub(super) fn execute(&self, raw: *mut c_void, surfaces: &Surfaces) -> Result<()> {
        let mut images = [std::ptr::null_mut(); 6];
        for (out, key) in images.iter_mut().zip(self.images.all()) {
            if key == Reference::default() {
                continue;
            }
            let surface = surfaces
                .get(&key.handle)
                .filter(|s| s.key == key)
                .ok_or("expired D3D12 upscaling resource")?;
            #[cfg(feature = "lab")]
            {
                surface.require_local()?;
                if key == self.images.output
                    && let Some(snapshot) = &surface.snapshot
                {
                    snapshot.invalidate();
                }
            }
            *out = surface.raw;
        }
        vk(
            unsafe { black_gsr12(raw, &images, &self.frame) },
            "GSR 2 upscaling",
        )
    }
}

/// The part of an image that a call names, when the passes can use it.
fn part(surface: &Surface, base: [u32; 2], size: [u32; 2]) -> bool {
    let desc = &surface.desc;
    let fits = |all: u32, base: u32, size: u32| base <= all && size <= all - base;
    desc[0] == 3
        && desc[9] == 1
        && !pipeline::integer_color(desc[8])
        && fits(desc[4], base[0], size[0])
        && fits(desc[6], base[1], size[1])
}

impl Graphics {
    /// Whether the passes can take these images as they are.
    pub(in crate::win) fn upscales(&self, images: &Images, frame: &Frame) -> bool {
        const NONE: [u32; 2] = [0; 2];
        let vectors: [f32; 2] =
            std::array::from_fn(|i| (frame.render[i] as f32 * frame.motion_ratio[i]).round());
        let has = |handle: u64, base, size: [u32; 2]| {
            self.surfaces
                .get(&handle)
                .is_some_and(|s| part(s, base, size))
        };
        let optional = |handle, base, size| handle == 0 || has(handle, base, size);
        let whole = [frame.render, frame.size].concat();
        whole.iter().all(|n| (1..=16384).contains(n))
            && has(images.color, frame.color_base, frame.render)
            && has(images.depth, frame.depth_base, frame.render)
            && has(images.motion, frame.motion_base, vectors.map(|n| n as u32))
            && has(images.output, frame.output_base, frame.size)
            && optional(images.mask, frame.mask_base, frame.render)
            && optional(images.exposure, NONE, [1; 2])
    }

    /// Puts the upscaling in a list. False if the list cannot have it.
    pub(in crate::win) fn record_upscale(
        &mut self,
        list: u64,
        images: &Images,
        mut frame: Frame,
    ) -> Result<bool> {
        self.adopt(list)?;
        if !self.list_call(list) {
            return Ok(false);
        }
        self.select_list(list);
        let kind = self.lists[&list].kind;
        let usable = self.recording && !self.in_pass() && kind == 0;
        if !usable || !self.upscales(images, &frame) {
            self.show(list);
            return Ok(false);
        }
        let key = |handle: u64| match handle {
            0 => Reference::default(),
            _ => self.surfaces[&handle].key,
        };
        let images = Images {
            color: key(images.color),
            motion: key(images.motion),
            depth: key(images.depth),
            mask: key(images.mask),
            exposure: key(images.exposure),
            output: key(images.output),
        };
        for (bit, image) in [(MASK, images.mask), (EXPOSURE, images.exposure)] {
            if image != Reference::default() {
                frame.flags |= bit;
            }
        }
        let done = self.record(Command::Upscale(Box::new(Upscale { images, frame })));
        self.show(list);
        match done {
            Ok(()) => Ok(true),
            Err(CallError::Failure(cause)) => Err(cause),
            Err(_) => Ok(false),
        }
    }

    /// Frees the images that an upscaler kept from one frame to the next.
    pub(in crate::win) fn forget_upscale(&mut self, context: u64) {
        if !self.raw.is_null() {
            unsafe { black_gsr_forget12(self.raw, context) };
        }
    }
}
