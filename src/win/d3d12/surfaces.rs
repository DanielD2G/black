use super::*;

/// Every image, by handle. Each command looks up several.
pub(super) type Surfaces = crate::hash::Numbers<u64, Surface>;
mod attachments;
pub(super) use attachments::{Attachments, Windows};
mod views;

const INVALID: u64 = 0x80070057;
const NO_INTERFACE: u64 = 0x80004002;
pub(super) const UAV: u32 = 8;
const ALLOW_RTV: u32 = 1;
const ALLOW_DEPTH: u32 = 2;
const DEPTH_WRITE: u32 = 0x10;
const DEPTH_READ: u32 = 0x20;
/// Vertex and constant, index, and indirect argument buffers.
const BUFFER_READ: u32 = 0x203;
const ALLOW_UAV: u32 = 4;
pub(super) const DENY_SRV: u32 = 8;
pub(super) const SIMULTANEOUS: u32 = 0x20;

unsafe extern "C" {
    #[cfg(all(feature = "lab", feature = "apk"))]
    pub(super) fn black_surface_clear_depth12(
        gpu: *mut c_void,
        depth: *mut c_void,
        value: f32,
    ) -> i32;
    pub(super) fn black_surface_clear_depth_stencil12(
        gpu: *mut c_void,
        surface: *mut c_void,
        flags: u32,
        depth: f32,
        stencil: u32,
    ) -> i32;
    #[cfg(feature = "lab")]
    pub(super) fn black_msaa_create12(
        gpu: *mut c_void,
        w: u32,
        h: u32,
        format: u32,
        flags: u32,
        samples: u32,
        out: *mut *mut c_void,
    ) -> i32;
    #[cfg(feature = "lab")]
    pub(super) fn black_surface_resolve12(
        gpu: *mut c_void,
        dst: *mut c_void,
        src: *mut c_void,
        format: u32,
    ) -> i32;
    fn black_resolve_subresource12(
        gpu: *mut c_void,
        dst: *mut c_void,
        src: *mut c_void,
        format: u32,
        mode: u32,
        subresource: u32,
        area: *const u32,
        hints: u32,
        spent: *const c_void,
        dropped: *mut u32,
    ) -> i32;
    pub(super) fn black_surface_copy12(
        gpu: *mut c_void,
        dst: *mut c_void,
        to: u32,
        src: *mut c_void,
        from: u32,
    ) -> i32;
    // Creates one image and returns a surface for each of its layers.
    fn black_image_slices12(
        gpu: *mut c_void,
        desc: *const u32,
        count: u32,
        out: *mut *mut c_void,
    ) -> i32;
    fn black_image_create12(gpu: *mut c_void, desc: *const u32, out: *mut *mut c_void) -> i32;
    fn black_surface_hide12(raw: *mut c_void, surface: *mut c_void, hidden: i32);
    #[cfg(feature = "lab")]
    pub(super) fn black_gpu_clear_uav12(
        g: *mut c_void,
        s: *mut c_void,
        color: *const f32,
        mip: u32,
    ) -> i32;
    fn black_clear_layers12(
        g: *mut c_void,
        s: *mut c_void,
        color: *const f32,
        mip: u32,
        first: u32,
        count: u32,
        rects: *const [u32; 4],
        num_rects: u32,
    ) -> i32;
    fn black_clear_volume12(
        g: *mut c_void,
        s: *mut c_void,
        color: *const f32,
        first: u32,
        count: u32,
        mip: u32,
        rects: *const [u32; 4],
        num_rects: u32,
    ) -> i32;
    fn black_surface_retain12(s: *mut c_void);
    fn black_surface_read12(g: *mut c_void, s: *mut c_void, rendered: i32, finish: i32) -> i32;
    fn black_surface_release12(g: *mut c_void, s: *mut c_void);
    fn black_surface_view12(g: *mut c_void, s: *mut c_void, format: u32) -> i32;
    pub(super) fn black_surface_clear12(
        g: *mut c_void,
        s: *mut c_void,
        format: u32,
        color: *const f32,
    ) -> i32;
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Reference {
    pub(super) handle: u64,
    pub(super) serial: u64,
}

impl Reference {
    pub fn draw(self, call: pipeline::Call) -> Command {
        Command::Surface(Operation {
            key: self,
            action: Action::Draw(call),
        })
    }
}

pub(super) enum Action {
    Draw(pipeline::Call),
    Clear(u32, [f32; 4]),
    ClearDepth(u32, f32, u8),
    ClearUav(roots::ClearView, [f32; 4], Box<[[u32; 4]]>),
    Transition(u32, u32),
    /// The state that some of the subresources take.
    Partial(u32),
    /// Followed by draws that read the image inside a pass already open.
    Settle(u32, u32),
    Uav,
    CopyImage {
        src: Reference,
        from: u32,
        to: u32,
    },
    Transfer(memory::Operation),
}

pub(super) struct Operation {
    pub(super) key: Reference,
    pub(super) action: Action,
}

#[derive(Clone, Copy)]
pub(super) struct Resolve {
    pub(super) src: Reference,
    /// The one that the source has, which a render pass does not change.
    pub(super) state: u32,
    pub(super) dst: Option<Reference>,
    pub(super) subresource: u32,
    pub(super) area: [u32; 6],
    pub(super) format: u32,
    pub(super) mode: u32,
}

/// The mode that copies every sample.
const DECOMPRESS: u32 = 0;
/// The mode where every sample counts the same.
const AVERAGE: u32 = 3;

/// Part of an image that a program resolves.
pub(super) struct Region {
    pub(super) src: u64,
    pub(super) src_subresource: u32,
    pub(super) dst: u64,
    pub(super) subresource: u32,
    pub(super) format: u32,
    pub(super) mode: u32,
    /// The whole image when absent.
    pub(super) rect: Option<[u32; 4]>,
    /// Both images have the same size when absent.
    pub(super) at: Option<[u32; 2]>,
}

impl Resolve {
    pub(super) fn validate<'a>(
        &self,
        surfaces: &'a Surfaces,
        target_state: u32,
    ) -> Result<(&'a Surface, Option<&'a Surface>)> {
        let lookup = |key: Reference| {
            surfaces
                .get(&key.handle)
                .filter(|s| s.key == key)
                .ok_or("expired D3D12 resolve resource")
        };
        let src = lookup(self.src)?;
        let dst = self.dst.map(lookup).transpose()?;
        // An image that gets its own samples keeps the state of a source.
        let wanted = if self.dst == Some(self.src) {
            self.state
        } else {
            RESOLVE_DEST
        };
        if src.state != self.state || dst.map_or(target_state, |d| d.state) != wanted {
            return Err("D3D12 resolve state mismatch".into());
        }
        Ok((src, dst))
    }

    /// Returns whether the samples are gone, see samples.rs.
    pub(super) fn execute(
        &self,
        raw: *mut c_void,
        surfaces: &Surfaces,
        target_state: u32,
        hints: &pipeline::Hints,
    ) -> Result<bool> {
        let (src, dst) = self.validate(surfaces, target_state)?;
        #[cfg(feature = "lab")]
        {
            src.require_local()?;
            if let Some(d) = dst {
                d.require_local()?;
                if let Some(snapshot) = &d.snapshot {
                    snapshot.invalidate();
                }
            }
        }
        let out = dst.map_or(std::ptr::null_mut(), |d| d.raw);
        let mut dropped = 0;
        vk(
            unsafe {
                black_resolve_subresource12(
                    raw,
                    out,
                    src.raw,
                    self.format,
                    self.mode,
                    self.subresource,
                    self.area.as_ptr(),
                    hints.bits,
                    hints.spent,
                    &mut dropped,
                )
            },
            "multisample resolve",
        )?;
        Ok(dropped != 0)
    }
}

impl Graphics {
    pub(super) fn resolve_subresource(&mut self, call: &batch_args::ResolveCall) -> CallResult<()> {
        let region = Region {
            src: call.src.0,
            src_subresource: call.src.1,
            dst: call.dst.0,
            subresource: call.dst.1,
            format: call.format,
            mode: call.part.map_or(AVERAGE, |p| p.mode),
            rect: call.part.and_then(|p| p.rect),
            at: call.part.map(|p| p.at),
        };
        if self.lists[&self.current].kind != 0 || self.in_pass() {
            return Err("unsupported D3D12 resolve parameters".into());
        }
        // The format has to name one view of both images.
        if let Some(src) = self.surfaces.get(&region.src)
            && !resolves(src.desc[8], region.format)
        {
            self.misuse("a D3D12 resolve format that its source does not have");
            return Ok(());
        }
        let resolve = self.resolve_region(region, false)?;
        self.record(Command::Resolve(resolve))
    }

    /// A render pass resolves its targets in the state that it drew to them.
    pub(super) fn resolve_region(&self, region: Region, pass: bool) -> CallResult<Resolve> {
        let Region {
            src: source,
            dst: target,
            mut subresource,
            format,
            ..
        } = region;
        let decompress = region.mode == DECOMPRESS;
        if region.mode > AVERAGE || region.mode == AVERAGE && pipeline::integer_color(format) {
            return Err(format!(
                "unsupported D3D12 resolve mode={} format={format}",
                region.mode
            )
            .into());
        }
        let src = self
            .surfaces
            .get(&source)
            .ok_or("unknown D3D12 resolve source")?;
        let src = &self.surfaces[&src.layer_handle(region.src_subresource)?];
        if src.desc[9] <= 1 || !src.resolve_format(format) {
            return Err("invalid D3D12 multisample resolve source".into());
        }
        let size = (src.desc[4], src.desc[6]);
        let [l, t, r, b] = region.rect.unwrap_or([0, 0, size.0, size.1]);
        let [x, y] = region.at.unwrap_or_default();
        if l >= r || t >= b || r > size.0 || b > size.1 {
            return Err("invalid D3D12 resolve rectangle".into());
        }
        let area = [l, t, x, y, r - l, b - t];
        let fits = |w, h| {
            if region.at.is_some() {
                x <= w && y <= h && r - l <= w - x && b - t <= h - y
            } else {
                (w, h) == size
            }
        };
        let dst = if let Some(dst) = self.surfaces.get(&target) {
            let dst = if dst.layers > 1 {
                let slice = &self.surfaces[&dst.layer_handle(subresource)?];
                subresource = 0;
                slice
            } else {
                dst
            };
            let samples = if decompress { src.desc[9] } else { 1 };
            let levels = dst.desc[7] >> 16;
            let mip = subresource % levels.max(1);
            if !dst.resolve_format(format)
                || dst.desc[9] != samples
                || subresource >= levels * dst.image_layers()
                || !fits((dst.desc[4] >> mip).max(1), (dst.desc[6] >> mip).max(1))
            {
                return Err("invalid D3D12 resolve destination".into());
            }
            Some(dst.key)
        } else if self.is(Target, target)
            && region.mode == AVERAGE
            && subresource == 0
            && matches!(format, RGBA8 | BGRA8)
            && self.swap.format() == format
            && fits(self.texture.width, self.texture.height)
        {
            None
        } else {
            self.check_back_buffer(target)?;
            return Err("invalid D3D12 resolve back buffer".into());
        };
        Ok(Resolve {
            src: src.key,
            state: match (pass, src.desc[12] & ALLOW_DEPTH != 0) {
                (false, _) => RESOLVE_SOURCE,
                (true, false) => RENDER_TARGET,
                (true, true) => DEPTH_WRITE,
            },
            dst,
            area,
            subresource,
            format,
            mode: region.mode,
        })
    }
}

pub(super) struct Surface {
    pub(super) key: Reference,
    #[cfg(feature = "lab")]
    pub(super) snapshot: Option<Box<lab::Snapshot>>,
    pub(super) raw: *mut c_void,
    refs: u32,
    // Attachment slices have independent handles. Sampled arrays keep the layer count in desc.
    pub(super) layers: u32,
    pub(super) desc: [u32; 13],
    heap: [u32; 5],
    heap_flags: u32,
    pub(super) placement: Option<(u64, u64)>,
    pub(super) state: u32,
    // None until first use in this submission. Zero denotes an explicit state.
    promoted: std::cell::Cell<Option<u32>>,
    usage: Usage,
}

pub(super) fn family(format: u32) -> u32 {
    match format {
        1..=4 => 1,
        5..=8 => 5,
        9..=14 => 9,
        15..=18 => 15,
        19..=22 => 19,
        23..=25 => 23,
        27..=32 => 27,
        33..=38 => 33,
        39..=43 => 39,
        44..=47 => 44,
        48..=52 => 48,
        53..=59 => 53,
        60..=64 => 60,
        87 | 90 | 91 => 90,
        88 | 92 | 93 => 92,
        _ => layout::sample_family(format).map_or(format, |(base, _)| base),
    }
}

/// Whether an image of the format `source` resolves in this one.
pub(super) fn resolves(source: u32, format: u32) -> bool {
    !typeless(format) && family(format) == family(source)
}

pub(super) fn typeless(format: u32) -> bool {
    matches!(
        format,
        1 | 5
            | 9
            | 15
            | 19
            | 23
            | 27
            | 33
            | 39
            | 44
            | 48
            | 53
            | 60
            | 70
            | 73
            | 76
            | 79
            | 82
            | 90
            | 92
            | 94
            | 97
    )
}

fn accepts(desc: u32, view: u32) -> bool {
    !typeless(view) && (desc == view || typeless(desc) && family(view) == desc)
}

/// A typed sRGB image also has the UNORM view of its words.
fn target_view(desc: u32, view: u32) -> bool {
    accepts(desc, view) || matches!((desc, view), (29, RGBA8) | (91, BGRA8))
}

/// Direct3D rounds towards zero when it narrows a float, so a finite color stays
/// finite. Vulkan lets a clear turn one that is too large into an infinity.
fn storable(format: u32, color: [f32; 4]) -> [f32; 4] {
    const HALF: f32 = 65504.;
    let limits = match format {
        65 => return [color[3]; 4],
        88 | 93 => return [color[0], color[1], color[2], 1.],
        10 | 34 | 54 => [HALF; 4],
        26 => [65024., 65024., 64512., HALF],
        _ => return color,
    };
    std::array::from_fn(|i| {
        if color[i].is_finite() {
            color[i].clamp(-limits[i], limits[i])
        } else {
            color[i]
        }
    })
}

#[test]
fn finite_colors_stay_finite_in_small_floats() {
    let color = [f32::MAX, -f32::MAX, 1e5, f32::INFINITY];
    assert_eq!(
        storable(10, color),
        [65504., -65504., 65504., f32::INFINITY]
    );
    assert_eq!(storable(26, color)[..3], [65024., -65024., 64512.]);
    assert_eq!(storable(2, color), color);
    assert!(storable(34, [f32::NAN; 4])[0].is_nan());
}

fn color_view(desc: u32, view: u32) -> bool {
    target_view(desc, view) && !matches!(view, 19..=22 | 40 | 44..=47 | 55)
}

fn depth_format(resource: u32) -> Option<u32> {
    match resource {
        19 | 20 => Some(20),
        39 | 40 => Some(40),
        44 | 45 => Some(45),
        53 | 55 => Some(55),
        _ => None,
    }
}

// Bit order matches black_gpu_volume_formats12. A zero base denotes a typed-only format.
pub(super) fn volume_format(format: u32) -> Option<(u32, u32)> {
    match format {
        27..=29 => Some((27, 1)),
        87 | 90 | 91 => Some((90, 2)),
        60 | 61 => Some((60, 4)),
        R11G11B10_FLOAT => Some((0, 16)),
        RG16_FLOAT => Some((0, 1 << 6)),
        R16_FLOAT => Some((0, 1 << 8)),
        10 => Some((0, 1 << 10)),
        R32_FLOAT => Some((0, 1 << 12)),
        RG32_FLOAT => Some((0, 1 << 14)),
        RGBA32_FLOAT => Some((0, 1 << 16)),
        _ => None,
    }
}

#[cfg(feature = "lab")]
pub(super) fn float_volume(format: u32) -> bool {
    matches!(volume_format(format), Some((0, _)))
}

#[cfg(any(test, feature = "lab"))]
pub(super) fn volume_family(format: u32, w: u32, h: u32, levels: u32, flags: u32) -> Option<u32> {
    // Keep the same per-image texel budget as a 4096 by 4096 surface.
    if !(1..=2048).contains(&w)
        || !(1..=2048).contains(&h)
        || !(0x10001..=0x10800).contains(&levels)
        || u64::from(w * h) * u64::from(levels & 65535) > 4096 * 4096
    {
        return None;
    }
    let (base, bit) = volume_format(format)?;
    match flags {
        0 | DENY_SRV => Some(bit),
        ALLOW_UAV if matches!(base, 0 | 60) => Some(bit << 1),
        _ => None,
    }
}

pub(super) fn float_mip_format(format: u32) -> bool {
    matches!(
        format,
        R16_FLOAT | RG16_FLOAT | R32_FLOAT | RG32_FLOAT | R11G11B10_FLOAT
    )
}

// Keep the DXGI resource descriptor intact. Only the color chain uses an R32_FLOAT backing.
pub(super) fn mip_format(desc: &[u32; 13]) -> u32 {
    if desc[8] == 39 && float_mips(desc) {
        R32_FLOAT
    } else {
        desc[8]
    }
}

pub(super) fn float_mips(desc: &[u32; 13]) -> bool {
    desc[0] == 3
        && desc[7] & 65535 == 1
        && desc[7] >> 16 > 1
        && desc[9..11] == [1, 0]
        && (desc[8] == 39 || float_mip_format(desc[8]))
        && matches!(desc[12], 0 | ALLOW_UAV)
}

fn storage_texture_desc(desc: &[u32; 13]) -> bool {
    desc[0] == 3
        && (1..=2048).contains(&(desc[7] & 65535))
        && features::array_storage_bit(desc[8]) != 0
        && desc[9] == 1
        && desc[12] == ALLOW_UAV
}

#[cfg(test)]
fn storage_texture_uav(desc: &[u32; 13], mut view: [u32; 10]) -> bool {
    if layout::texture_mips(desc).is_none() {
        return false;
    }
    let mut surface = test_texture(desc[12], UAV);
    surface.desc = *desc;
    if view[0] == 0 {
        view[0] = desc[8];
    }
    surface.shader_range(&view, true).is_some()
}

#[cfg(test)]
pub(super) fn takes_storage_view(format: u32) -> bool {
    let desc = test_texture(ALLOW_UAV, UAV).desc;
    let desc = std::array::from_fn(|i| if i == 8 { format } else { desc[i] });
    storage_texture_uav(&desc, [format, 4, 0, 0, 0, 0, 0, 0, 0, 0])
}

fn resolve_view(resource: u32) -> Option<u32> {
    match resource {
        1 | 2 => Some(2),
        9 | 10 => Some(10),
        15 | 16 => Some(16),
        23 | 24 => Some(24),
        33 | 34 => Some(34),
        39 | 41 => Some(41),
        48 | 49 => Some(49),
        53 | 54 => Some(54),
        60 | 61 => Some(61),
        11 | 26 | 29 | 35 | 56 | 91 => Some(resource),
        27 | RGBA8 => Some(RGBA8),
        90 | BGRA8 => Some(BGRA8),
        _ => None,
    }
}

// An integer clear stores raw bits, but Vulkan converts the clear value to the
// format of the image. Return the color that produces the same bits.
fn clear_bits(image: u32, words: [u32; 4]) -> [f32; 4] {
    let unorm = |bits: [u32; 4]| {
        std::array::from_fn(|i| {
            let max = (1u32 << bits[i]) - 1;
            (words[i] & max) as f32 / max as f32
        })
    };
    let low = |bits: [u32; 4], signed: bool| {
        std::array::from_fn(|i| {
            let word = words[i] << (32 - bits[i]);
            f32::from_bits(if signed {
                (word as i32 >> (32 - bits[i])) as u32
            } else {
                word >> (32 - bits[i])
            })
        })
    };
    let half = |v: u32| {
        let (e, m) = ((v >> 10) & 31, (v & 1023) as f32 / 1024.);
        let magnitude = match e {
            0 => m * 2f32.powi(-14),
            // Not a number, but the native side stores these bits, see ones.h.
            31 => f32::from_bits(0x7f80_0000 | (v & 1023) << 13),
            _ => (1. + m) * 2f32.powi(e as i32 - 15),
        };
        if v & 0x8000 != 0 {
            -magnitude
        } else {
            magnitude
        }
    };
    match resolve_view(image).or(Some(image)) {
        Some(65) => [(words[3] & 255) as f32 / 255.; 4],
        Some(RGBA8 | BGRA8 | 49 | 61) => unorm([8; 4]),
        Some(24) => unorm([10, 10, 10, 2]),
        Some(11 | 35 | 56) => unorm([16; 4]),
        Some(10 | 34 | 54) => words.map(half),
        Some(26) => [
            half((words[0] & 2047) << 4),
            half((words[1] & 2047) << 4),
            half((words[2] & 1023) << 5),
            1.,
        ],
        // The stored bits are the low ones, while Vulkan saturates. The lowest
        // value of an SNORM is the same as the one after it.
        Some(12 | 36 | 57) => low([16; 4], false),
        Some(30 | 50 | R8_UINT) => low([8; 4], false),
        Some(25) => low([10, 10, 10, 2], false),
        Some(14 | 38 | 59) => low([16; 4], true),
        Some(32 | 52 | 64) => low([8; 4], true),
        Some(13 | 37 | 58) => words.map(|v| (f32::from(v as i16) / 32767.).max(-1.)),
        Some(31 | 51 | 63) => words.map(|v| (f32::from(v as i8) / 127.).max(-1.)),
        _ => words.map(f32::from_bits),
    }
}

/// The bits that a normalized view gives to a color, when its image has another format.
fn normalized_bits(image: u32, view: u32, color: [f32; 4]) -> Option<[u32; 4]> {
    let (low, max) = match view {
        11 | 35 | 56 => (0., 65535.),
        13 | 37 | 58 => (-1., 32767.),
        31 | 51 | 63 => (-1., 127.),
        _ => return None,
    };
    typeless(image).then(|| color.map(|v| (v.clamp(low, 1.) * max).round() as i32 as u32))
}

/// The color that a view gives to a clear. Direct3D turns it into integers for a view that
/// has them.
pub(super) fn view_color(view: u32, color: [f32; 4]) -> [f32; 4] {
    let (bits, signed) = match view {
        3 | 7 | 17 | 42 => ([32; 4], false),
        12 | 36 | 57 => ([16; 4], false),
        25 => ([10, 10, 10, 2], false),
        30 | 50 | 62 => ([8; 4], false),
        4 | 8 | 18 | 43 => ([32; 4], true),
        14 | 38 | 59 => ([16; 4], true),
        32 | 52 | 64 => ([8; 4], true),
        _ => return storable(view, color),
    };
    std::array::from_fn(|i| {
        let low = if signed { -1i64 << (bits[i] - 1) } else { 0 };
        let high = low + (1 << bits[i]) - 1;
        f32::from_bits((color[i] as i64).clamp(low, high) as u32)
    })
}

#[test]
fn alpha_and_unused_channels_of_a_clear() {
    let color = [0.1, 0.2, 0.3, 0.4];
    assert_eq!(view_color(65, color)[0], 0.4);
    assert_eq!(clear_bits(65, [0, 1, 2, 0x1cc])[0], 0.8);
    for format in [88, 93] {
        assert_eq!(view_color(format, color), [0.1, 0.2, 0.3, 1.]);
    }
}

#[test]
fn integer_views_turn_the_color_of_a_clear_into_integers() {
    let bits = |view, color| view_color(view, color).map(f32::to_bits);
    assert_eq!(bits(42, [1., -1., 1.9, f32::NAN]), [1, 0, 1, 0]);
    assert_eq!(
        bits(3, [5e9, 4e9, 0., -0.]),
        [u32::MAX, 4_000_000_000, 0, 0]
    );
    assert_eq!(bits(57, [70000., 65535., 2.5, 0.5]), [65535, 65535, 2, 0]);
    assert_eq!(bits(25, [2000., 1., 0., 9.]), [1023, 1, 0, 3]);
    assert_eq!(bits(30, [1.9, -1., 300., f32::INFINITY]), [1, 0, 255, 255]);
    let least = [-128i32 as u32, 127, -1i32 as u32, 0];
    assert_eq!(bits(32, [-200., 200., -1.5, -0.5]), least);
    assert_eq!(
        bits(43, [-1e10, 1e10, -7., 7.]),
        [1 << 31, i32::MAX as u32, -7i32 as u32, 7]
    );
    assert_eq!(view_color(54, [1., 0.5, -1., 1e5]), [1., 0.5, -1., 65504.]);
}

#[test]
fn normalized_views_give_their_bits_to_typeless_images() {
    let color = [1., 0.5, -1., f32::NAN];
    assert_eq!(normalized_bits(53, 56, color), Some([65535, 32768, 0, 0]));
    assert_eq!(
        normalized_bits(9, 13, color),
        Some([32767, 16384, -32767i32 as u32, 0])
    );
    assert_eq!(normalized_bits(27, 31, color).unwrap()[2] & 255, 0x81);
    assert_eq!(normalized_bits(56, 56, color), None);
    assert_eq!(normalized_bits(53, 54, color), None);
}

#[test]
fn integer_clears_keep_their_bits_on_float_and_normalized_images() {
    let odd = clear_bits(53, [0xffff, 0x7c01, 0x7c00, 0xfc00]).map(f32::to_bits);
    assert_eq!(odd, [0xffff_e000, 0x7f80_2000, 0x7f80_0000, 0xff80_0000]);
    assert_eq!(clear_bits(28, [255, 0, 51, 0x1ff]), [1., 0., 0.2, 1.]);
    assert_eq!(
        clear_bits(10, [0x3c00, 0xc000, 0, 0x3800]),
        [1., -2., 0., 0.5]
    );
    assert_eq!(clear_bits(26, [0x3c0, 0x400, 0x1e0, 7]), [1., 2., 1., 1.]);
    assert_eq!(clear_bits(41, [7, 0, 0, 0])[0].to_bits(), 7);
    assert_eq!(clear_bits(42, [u32::MAX; 4])[3].to_bits(), u32::MAX);
    let bits = |format, words| clear_bits(format, words).map(f32::to_bits);
    assert_eq!(bits(57, [0x12345, 0, 0, 0])[0], 0x2345);
    assert_eq!(bits(30, [0x123, 0xff, 0x100, 1]), [0x23, 0xff, 0, 1]);
    assert_eq!(bits(25, [0x401, 0, 0, 7]), [1, 0, 0, 3]);
    assert_eq!(
        bits(38, [0x18000, 0x7fff, 0, 0])[..2],
        [-32768i32 as u32, 0x7fff]
    );
    assert_eq!(
        clear_bits(31, [0x7f, 0x81, 0x80, 0x100]),
        [1., -1., -1., 0.]
    );
}

fn valid_texture_state(desc: &[u32; 13], state: u32) -> bool {
    // The reads that only buffers have say nothing about an image.
    let state = if state & !(GENERIC_READ | DEPTH_READ) == 0 {
        state & !BUFFER_READ
    } else {
        state
    };
    if state == RESOLVE_SOURCE {
        return desc[9] > 1;
    }
    if state == RESOLVE_DEST {
        return desc[0] == 3;
    }
    if desc[12] & ALLOW_DEPTH != 0 {
        if state == COPY_DEST {
            return true;
        }
        if state & COPY_SOURCE != 0 {
            return state & DEPTH_WRITE == 0 && valid_state(desc[12], state & !COPY_SOURCE);
        }
    }
    valid_state(desc[12], state)
}

/// COMMON decays to any read. Other states name how shaders may use the image.
fn shader_state(state: u32) -> bool {
    state == 0 || state & (UAV | 0x20 | 0x40 | 0x80) != 0
}

fn valid_state(flags: u32, state: u32) -> bool {
    if flags & ALLOW_DEPTH != 0 {
        return state == DEPTH_WRITE
            || (state & !(DEPTH_READ | 0xc0) == 0 && (state & 0xc0 == 0 || flags & DENY_SRV == 0));
    }
    match state {
        RENDER_TARGET => flags & ALLOW_RTV != 0,
        UAV => flags & ALLOW_UAV != 0,
        COPY_DEST => true,
        _ => state & !GENERIC_READ == 0 && (state & 0xc0 == 0 || flags & DENY_SRV == 0),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct DepthView {
    pub(super) key: Reference,
    pub(super) format: u32,
    pub(super) samples: u32,
    pub(super) layers: u32,
    pub(super) read_only: bool,
    pub(super) stencil_read_only: bool,
}

impl Graphics {
    pub(super) fn depth_view(&self, descriptor: batch_args::View) -> Result<DepthView> {
        self.roots.dsv(descriptor.handle)?;
        self.depth_descriptor(descriptor)
    }

    pub(super) fn depth_range(&self, img: &Image, handle: u64) -> Result<DepthView> {
        let ptr = self.roots.dsv(handle)?;
        self.depth_descriptor(batch_args::View::load(img, ptr)?)
    }
    pub(super) fn depth_descriptor(&self, descriptor: batch_args::View) -> Result<DepthView> {
        let key = Reference {
            handle: descriptor.resource,
            serial: descriptor.serial,
        };
        let [format, packed, first, count] = descriptor.fields;
        let (mip, flags) = (packed >> 8, packed & 255);
        if !matches!((format, flags), (40 | 55, 0..=1) | (20 | 45, 0..=3)) {
            return Err("invalid D3D12 depth descriptor".into());
        }
        let surface = self
            .surfaces
            .get(&key.handle)
            .filter(|s| {
                s.key == key
                    && s.desc[12] & ALLOW_DEPTH != 0
                    && depth_format(s.desc[8]) == Some(format)
            })
            .ok_or("expired D3D12 depth descriptor")?;
        let layers = surface.layers.max(surface.image_layers());
        if mip >= surface.desc[7] >> 16 || first >= layers || count == 0 || count > layers - first {
            return Err("invalid D3D12 depth subresource range".into());
        }
        let key = if surface.windowed(mip) {
            self.windows
                .get(&key.handle)
                .and_then(|list| list.iter().find(|w| w.mip == mip))
                .ok_or("missing D3D12 depth window")?
                .first
                .relative(first)
        } else {
            key.relative(first)
        };
        Ok(DepthView {
            key,
            format,
            samples: surface.desc[9],
            layers: count,
            read_only: flags & 1 != 0,
            stencil_read_only: flags & 2 != 0,
        })
    }
}

impl DepthView {
    /// A view that only reads still clears. The flags limit draws.
    pub(super) fn clear(self, flags: u32, depth: f32, stencil: u8) -> Result<Action> {
        // A format without stencil has nothing to clear there.
        let stencils = matches!(self.format, 20 | 45);
        let used = if stencils { flags } else { flags & !2 };
        if !(1..=3).contains(&flags) || used & 1 != 0 && depth.is_nan() {
            return Err("invalid D3D12 depth clear".into());
        }
        Ok(Action::ClearDepth(
            used,
            if used & 1 == 0 {
                0.0
            } else {
                depth.clamp(0., 1.)
            },
            stencil,
        ))
    }

    /// The planes that a draw would write and this view only reads: 2 for
    /// depth and 4 for stencil. Direct3D 12 drops those writes.
    pub(super) fn locked(&self, mode: u32, stencil_write: bool) -> u32 {
        u32::from(self.read_only && mode & 16 != 0) << 1
            | u32::from(self.stencil_read_only && stencil_write) << 2
    }

    pub(super) fn resolve_draw(
        &self,
        surfaces: &Surfaces,
        stencil_write: bool,
    ) -> Result<*mut c_void> {
        if stencil_write && !matches!(self.format, 20 | 45) {
            return Err("D3D12 stencil write to a view without stencil".into());
        }
        self.resolve(surfaces)
    }

    pub(super) fn resolve(&self, surfaces: &Surfaces) -> Result<*mut c_void> {
        let s = surfaces
            .get(&self.key.handle)
            .filter(|s| s.key == self.key)
            .ok_or("expired D3D12 depth surface")?;
        if s.desc[12] & ALLOW_DEPTH == 0 {
            return Err("D3D12 depth view of a color surface".into());
        }
        Ok(s.raw)
    }
}

#[derive(Clone, Default)]
pub(super) struct Usage(std::rc::Rc<std::cell::RefCell<Vec<Reference>>>);

impl Usage {
    pub(super) fn finish(&self, surfaces: &mut Surfaces, copy_queue: bool) {
        for key in self.0.borrow_mut().drain(..) {
            if let Some(surface) = surfaces.get_mut(&key.handle).filter(|s| s.key == key) {
                surface.decay(copy_queue);
            }
        }
    }
}

impl Surface {
    pub(super) fn layer_handle(&self, layer: u32) -> Result<u64> {
        if layer >= self.layers {
            return Err("D3D12 texture array slice out of bounds".into());
        }
        Ok(if layer == 0 {
            self.key.handle
        } else {
            // Only the first slice owns a COM object. Sibling keys lie outside guest memory.
            (1 << 63) | (self.key.serial + u64::from(layer))
        })
    }

    /// The surface that holds a subresource, and which one of its own it is.
    pub(super) fn slice(&self, index: u32) -> Result<(u64, u32)> {
        if self.layers == 1 {
            return Ok((self.key.handle, index));
        }
        // The stencil planes follow the depth planes of every slice.
        let plane = index / self.layers;
        if plane >= self.planes() {
            return Err("D3D12 texture array slice out of bounds".into());
        }
        Ok((self.layer_handle(index % self.layers)?, plane))
    }

    fn resolve_format(&self, format: u32) -> bool {
        self.desc[0] == 3 && resolves(self.desc[8], format)
    }

    fn promotable(&self, state: u32) -> bool {
        let flags = self.desc[12];
        flags & ALLOW_DEPTH == 0
            && (state == COPY_DEST
                || flags & SIMULTANEOUS != 0
                || state & !(COPY_SOURCE | 0xc0) == 0)
            && valid_texture_state(&self.desc, state)
    }

    pub(super) fn references(&self) -> u32 {
        self.refs
    }

    fn described(&self) -> [u32; 14] {
        let mut desc = self.desc;
        if self.layers > 1 {
            desc[7] = 0x10000 | self.layers;
        }
        layout::answered(desc)
    }

    fn home(&self) -> directory::Home {
        if self.heap[0] == 0 {
            return directory::Home::Nowhere;
        }
        directory::Home::Heap(memory::asked_heap(self.heap), self.heap_flags)
    }

    fn track(&self, state: u32) {
        if self.promoted.replace(Some(state)).is_none() {
            self.usage.0.borrow_mut().push(self.key);
        }
    }

    // Windows runs a command whose resource is in another state. The Vulkan
    // layout and dependency follow each use, so only the resource flags matter.
    fn access(&self, required: u32) -> bool {
        if self.state != 0 {
            if self.state & required != required {
                return valid_texture_state(&self.desc, required);
            }
            if self.desc[12] & SIMULTANEOUS != 0 || matches!(required, COPY_SOURCE | COPY_DEST) {
                self.track(0);
            }
            return true;
        }
        let current = self.promoted.get().unwrap_or(0);
        if !self.promotable(current | required) {
            return valid_texture_state(&self.desc, required);
        }
        self.track(current | required);
        true
    }

    pub(super) fn copy_state(&self, op: &memory::Operation) -> Result<u32> {
        let memory::Operation::Texture { upload, mip, .. } = op else {
            return Err("invalid D3D12 surface transfer".into());
        };
        let required = if *upload { COPY_DEST } else { COPY_SOURCE };
        self.copy_access(required, *mip)
    }

    pub(super) fn region_target(&self, mip: u32, state: u32) -> Result<*mut c_void> {
        self.copy_access(state, mip)?;
        if self.raw.is_null() && self.heap[0] == 0 {
            return Err("paged D3D12 texture requires a resident image".into());
        }
        if state == COPY_DEST {
            return self.draw_target();
        }
        #[cfg(feature = "lab")]
        self.require_local()?;
        Ok(self.raw)
    }

    pub(super) fn copy_access(&self, required: u32, mip: u32) -> Result<u32> {
        if !self.access(required) {
            return Err(format!(
                "D3D12 texture copy state explicit={:#x} promoted={:#x} required={required:#x} format={} flags={:#x} mip={mip}",
                self.state,
                self.promoted.get().unwrap_or(0),
                self.desc[8],
                self.desc[12]
            ));
        }
        Ok(required)
    }

    /// Tells the heaps that name this image whether shaders may use it now.
    pub(super) fn show(&self, raw: *mut c_void) {
        unsafe { black_surface_hide12(raw, self.raw, i32::from(!shader_state(self.state))) };
    }

    pub(super) fn transition(&mut self, before: u32, after: u32) -> bool {
        // Windows does not compare StateBefore with the tracked state.
        if !valid_texture_state(&self.desc, before) {
            return false;
        }
        self.track(0);
        self.state = after;
        true
    }

    fn decay(&mut self, copy_queue: bool) {
        if let Some(implicit) = self.promoted.take() {
            if copy_queue || self.desc[12] & SIMULTANEOUS != 0 {
                self.state = 0;
            } else if implicit == COPY_DEST {
                // Promoted reads start in COMMON. A promoted write survives on direct queues.
                self.state = COPY_DEST;
            }
        }
    }

    pub(super) fn committed(&self) -> bool {
        self.placement.is_none()
    }

    pub(super) fn check_clear_target(&self, format: u32) -> Result<()> {
        if self.desc[12] & ALLOW_UAV == 0
            || self.desc[9] != 1
            || !accepts(self.desc[8], format) && mip_format(&self.desc) != format
        {
            return Err(format!(
                "invalid D3D12 UAV clear target view={format} desc={:?}",
                self.desc
            ));
        }
        Ok(())
    }
    pub fn check_storage(&self, serial: u64, format: u32) -> Result<()> {
        if self.key.serial != serial {
            return Err("expired D3D12 UAV".into());
        }
        let supported = match format {
            RGBA8 => self.desc[12] & ALLOW_UAV != 0 && accepts(self.desc[8], format),
            R32_FLOAT | RG32_FLOAT => {
                self.desc[0] == 3
                    && self.desc[7] == 0x10001
                    && self.desc[8] == format
                    && self.desc[9..11] == [1, 0]
                    && matches!(self.desc[12], 4 | 5)
            }
            _ => false,
        };
        if !supported {
            return Err("invalid D3D12 UAV view".into());
        }
        Ok(())
    }

    fn allocate_image(gpu: *mut c_void, desc: &[u32; 13], out: &mut *mut c_void) -> i32 {
        unsafe { black_image_create12(gpu, desc.as_ptr(), out) }
    }

    #[cfg(feature = "lab")]
    pub(super) fn allocate_local(&mut self, gpu: *mut c_void) -> Result<*mut c_void> {
        if self.raw.is_null() {
            vk(
                Self::allocate_image(gpu, &self.desc, &mut self.raw),
                "create local transfer image",
            )?;
        }
        Ok(self.raw)
    }

    #[cfg(feature = "lab")]
    pub fn require_local(&self) -> Result<()> {
        if self.raw.is_null()
            || self
                .snapshot
                .as_deref()
                .is_some_and(lab::Snapshot::stale_local)
        {
            return Err("D3D12 surface resides on the display GPU".into());
        }
        Ok(())
    }

    pub(super) fn draw_target(&self) -> Result<*mut c_void> {
        if self.raw.is_null() && self.heap[0] == 0 {
            return Err("paged D3D12 texture requires a resident image".into());
        }
        #[cfg(feature = "lab")]
        self.require_local()?;
        #[cfg(feature = "lab")]
        if let Some(snapshot) = &self.snapshot {
            snapshot.invalidate();
        }
        Ok(self.raw)
    }

    pub fn storage(&self, serial: u64, format: u32) -> Result<*mut c_void> {
        self.check_storage(serial, format)?;
        #[cfg(feature = "lab")]
        self.require_local()?;
        #[cfg(feature = "lab")]
        if let Some(snapshot) = &self.snapshot {
            snapshot.invalidate();
        }
        Ok(self.raw)
    }

    pub fn sampled(
        &self,
        serial: u64,
        format: u32,
        pixel: bool,
        target: *mut c_void,
    ) -> Result<*mut c_void> {
        #[cfg(feature = "lab")]
        self.require_local()?;
        self.check_sample(serial, format, pixel)?;
        if self.raw == target {
            return Err("D3D12 shader resource is also a render target".into());
        }
        Ok(self.raw)
    }

    pub fn matches_binding(&self, view: u32, layers: u32) -> bool {
        match (self.desc[0], view) {
            (2, 2) => layers == d3d11::Binding::TEXTURE1D,
            (3, 4) => layers == 1,
            (4, 8) => layers == u32::MAX - 1,
            _ => false,
        }
    }

    pub fn check_sample(&self, serial: u64, format: u32, pixel: bool) -> Result<()> {
        if self.key.serial != serial {
            return Err("expired D3D12 shader resource".into());
        }
        if self.desc[9] != 1
            || self.desc[12] & DENY_SRV != 0
            || !accepts(mip_format(&self.desc), format)
            // The legacy sampler only indexes the two canonical views of a family.
            || self.desc[8] == 9 && format != 10
            || format == RGBA32_FLOAT && storage_texture_desc(&self.desc)
            || !(layout::sampled_view(format)
                || format == RGBA32_UINT
                    && pixel
                    && storage_texture_desc(&self.desc)
                    && self.desc[7] == 0x10001)
        {
            return Err("invalid D3D12 shader resource view".into());
        }
        let required = if pixel { 0x80 } else { 0x40 };
        if !self.access(required) {
            return Err("D3D12 shader resource state mismatch".into());
        }
        Ok(())
    }

    pub(super) fn image_layers(&self) -> u32 {
        if self.desc[0] != 4 {
            self.desc[7] & 65535
        } else {
            1
        }
    }

    /// Whether every layer lives in the one image that this surface has.
    fn whole_array(&self) -> bool {
        self.layers == 1 && self.image_layers() > 1
    }

    pub(super) fn planes(&self) -> u32 {
        1 + u32::from(matches!(self.desc[8], 19 | 20 | 44 | 45))
    }

    /// The texel size of a subresource when a copy can reinterpret it as a depth or
    /// stencil plane. Direct3D 12 only allows that between a plane and a color image.
    fn plane_bytes(&self, index: u32) -> Option<u32> {
        let plane = (self.desc[7] >> 16) * self.image_layers();
        match self.desc[8] {
            19 | 20 | 44 | 45 if index >= plane => Some(1),
            19 | 20 | 39 | 40 | 44 | 45 => Some(4),
            53 | 55 => Some(2),
            70..=84 | 94..=99 => None,
            format => layout::packed_rows(format, 1, 1).map(|(bytes, _)| bytes),
        }
    }

    /// Whether it holds depth, whose planes are copied one by one.
    fn holds_depth(&self) -> bool {
        self.planes() > 1 || self.desc[8] == 40 || self.desc[12] & ALLOW_DEPTH != 0
    }

    /// The size of a subresource for a copy, where the depth and stencil planes
    /// follow every mip and layer.
    pub(super) fn image_extent(&self, index: u32) -> Option<[u32; 3]> {
        let plane = (self.desc[7] >> 16) * self.image_layers();
        if self.desc[9] != 1 {
            // A multisampled image has a single mip.
            return (index < plane * self.planes()).then_some([self.desc[4], self.desc[6], 1]);
        }
        if !self.holds_depth() {
            return self.copy_extent(index);
        }
        (index < plane * self.planes()).then(|| {
            let mip = index % plane % (self.desc[7] >> 16);
            [self.desc[4], self.desc[6], 1].map(|n| (n >> mip).max(1))
        })
    }

    pub(super) fn copy_extent(&self, index: u32) -> Option<[u32; 3]> {
        let levels = self.desc[7] >> 16;
        if index >= levels * self.image_layers()
            || self.desc[9] != 1
            || matches!(self.desc[8], 19..=22 | 44..=47)
            || self.desc[12] & ALLOW_DEPTH != 0 && self.desc[8] != 40
        {
            return None;
        }
        let mip = if index < levels {
            index
        } else {
            index % levels
        };
        let depth = if self.desc[0] == 4 {
            self.desc[7] & 65535
        } else {
            1
        };
        Some([self.desc[4], self.desc[6], depth].map(|n| (n >> mip).max(1)))
    }
    pub(super) fn copy_into(
        &self,
        from: u32,
        dst: &Self,
        to: u32,
        region: CopyRegion,
    ) -> CallResult<Command> {
        let a = self.image_extent(from);
        let b = dst.image_extent(to);
        if self.key == dst.key && from == to
            || self.desc[0] != dst.desc[0]
            || self.desc[9] != dst.desc[9]
            || family(mip_format(&self.desc)) != family(mip_format(&dst.desc))
                && !self
                    .plane_bytes(from)
                    .is_some_and(|n| dst.plane_bytes(to) == Some(n))
            || a != b
            || !a.is_some_and(|extent| region.full(extent))
        {
            return Err(format!(
                "unsupported D3D12 image copy src={}:{}:{}:{}:{from}:{a:?} dst={}:{}:{}:{}:{to}:{b:?} same={} {region:?}",
                self.desc[0],
                self.desc[8],
                self.desc[9],
                self.desc[7],
                dst.desc[0],
                dst.desc[8],
                dst.desc[9],
                dst.desc[7],
                self.key == dst.key
            ).into());
        }
        Ok(dst.operation(Action::CopyImage {
            src: self.key,
            from,
            to,
        }))
    }
    pub fn transfer(&self, format: u32, w: u32, h: u32, subresource: u32) -> bool {
        // No buffer holds several samples.
        let extent = self.image_extent(subresource).filter(|_| self.desc[9] == 1);
        let Some([width, height, _]) = extent else {
            return false;
        };
        let resource = self.desc[8];
        let compatible = if self.holds_depth() {
            // A buffer holds the texels of one plane, without those of the other.
            match self.plane_bytes(subresource) {
                Some(1) => matches!(format, 60..=64),
                Some(2) => matches!(format, 53..=59),
                _ => matches!(format, 39..=43),
            }
        } else {
            // Texels of a color image move as they are to any format of its family.
            let depth = matches!(format, 19..=22 | 40 | 44..=47 | 55);
            resource == format
                || !depth && family(resource) == family(format)
                || resource != 39 && accepts(resource, format)
        };
        if !compatible {
            return false;
        }
        (w == width && h == height)
            || (matches!(resource, 70..=84 | 94..=99)
                && w == width.next_multiple_of(4)
                && h == height.next_multiple_of(4))
    }
    pub fn operation(&self, action: Action) -> Command {
        Command::Surface(Operation {
            key: self.key,
            action,
        })
    }
    pub fn barrier(&self, kind: u64, layer: u32, before: u32, after: u32) -> Result<Command> {
        let flags = self.desc[12];
        let action = match kind {
            0 if (layer == u32::MAX
                || (layer == 0
                    && self.desc[7] >> 16 == 1
                    && self.image_layers() == 1
                    && !matches!(self.desc[8], 19 | 20)))
                && valid_texture_state(&self.desc, before)
                && valid_texture_state(&self.desc, after) =>
            {
                Action::Transition(before, after)
            }
            0 if layer < (self.desc[7] >> 16) * self.image_layers() * 2
                && valid_texture_state(&self.desc, before)
                && valid_texture_state(&self.desc, after) =>
            {
                Action::Partial(after)
            }
            2 if flags & ALLOW_UAV != 0 => Action::Uav,
            _ => {
                return Err(format!(
                    "invalid D3D12 color surface barrier kind={kind:#x} subresource={layer} {before:#x} to {after:#x} desc={:?}",
                    self.desc
                ));
            }
        };
        Ok(self.operation(action))
    }
    pub(super) fn view(&self, raw: *mut c_void, format: u32) -> Result<u32> {
        if self.desc[0] == 2 && format == 0 && matches!(self.desc[8], 27 | 90) {
            return Err("D3D12 typeless Texture1D requires an explicit typed view".into());
        }
        let format = if format == 0 { self.desc[8] } else { format };
        if !color_view(self.desc[8], format) {
            return Err(format!(
                "incompatible D3D12 surface format {} and view {format}",
                self.desc[8]
            ));
        }
        #[cfg(feature = "lab")]
        if self.raw.is_null() {
            return Ok(format);
        }
        vk(
            unsafe { black_surface_view12(raw, self.raw, format) },
            "color image view",
        )?;
        Ok(format)
    }
    pub(super) fn write_rtv(
        &self,
        raw: *mut c_void,
        img: &mut Image,
        fmt: u32,
        handle: u64,
    ) -> Result<()> {
        if self.desc[12] & ALLOW_RTV == 0 {
            return Err("D3D12 surface lacks render-target support".into());
        }
        let format = self.view(raw, fmt)?;
        img.put64(handle, self.key.handle)?;
        img.put64(handle + 8, self.key.serial)?;
        put32(img, handle + 16, format)?;
        put32(img, handle + 20, 0)?;
        put32(img, handle + 24, 1)?;
        put32(img, handle + 28, 0)
    }
    #[cfg(test)]
    pub fn rtv_format(&self, img: &Image, ptr: u64) -> Result<u32> {
        self.color_format(batch_args::View::load(img, ptr)?)
    }
    #[cfg(test)]
    pub(super) fn color_format(&self, view: batch_args::View) -> Result<u32> {
        let (format, layers) = self.color_descriptor(view)?;
        if layers != (0..1) {
            return Err("unsupported D3D12 layered RTV draw".into());
        }
        Ok(format)
    }
    pub(super) fn color_descriptor(
        &self,
        view: batch_args::View,
    ) -> Result<(u32, std::ops::Range<u32>)> {
        let [format, first, count, mip] = view.fields;
        if self.desc[12] & ALLOW_RTV == 0
            || view.serial != self.key.serial
            || first >= self.layers
            || count == 0
            || count > self.layers - first
            || mip != 0
            || !target_view(self.desc[8], format)
        {
            return Err("invalid or expired D3D12 surface RTV".into());
        }
        Ok((format, first..first + count))
    }
}

fn overwritten_clear(
    commands: &[Command],
    key: Reference,
    view: &roots::ClearView,
    rects: &[[u32; 4]],
) -> usize {
    // A scoped barrier has no other consumers between consecutive clears of the same view.
    let (previous, count) = match commands {
        [
            ..,
            Command::Surface(op),
            Command::Surface(Operation {
                key: k,
                action: Action::Uav,
            }),
        ] if *k == key => (op, 2),
        [.., Command::Surface(op)] => (op, 1),
        _ => return 0,
    };
    if previous.key == key
        && let Action::ClearUav(old, _, area) = &previous.action
        && view == old
        && (rects.is_empty() || rects == area.as_ref())
    {
        count
    } else {
        0
    }
}

impl Graphics {
    pub(super) fn clear_uav(&mut self, call: &batch_args::UavClear) -> CallResult<()> {
        if self.lists[&self.current].kind == 3 {
            return Err("D3D12 UAV clear on copy list".into());
        }
        let resource = call.resource;
        if self.memory.owns(Resource, resource) {
            return self.clear_buffer(call);
        }
        let surface = self
            .surfaces
            .get(&resource)
            .ok_or("unknown D3D12 UAV clear resource")?;
        let levels = surface.desc[7] >> 16;
        let view = self.roots.clear_view(call, surface.key, levels)?;
        let [format, dim, first, n] = view.desc;
        let color = call.values.map(f32::from_bits);
        let bits = if call.integer {
            Some(call.values)
        } else {
            normalized_bits(surface.desc[8], format, color)
        };
        let color = match bits {
            Some(bits) => clear_bits(surface.desc[8], bits),
            None => storable(format, color),
        };
        let whole = surface.whole_array();
        let layers = if whole {
            surface.image_layers()
        } else {
            surface.layers
        };
        let mip = view.mip();
        let first = if dim == 4 { 0 } else { first };
        if mip >= surface.desc[7] >> 16 {
            return Err("invalid D3D12 UAV clear mip".into());
        }
        let (first, n) = if dim == 8 {
            let depth = ((surface.desc[7] & 65535) >> mip).max(1);
            if surface.desc[0] != 4 || first >= depth || n == 0 || n > depth - first {
                return Err("invalid D3D12 volume UAV clear range".into());
            }
            // The view retains FirstWSlice and WSize. One command covers the entire range.
            (0, 1)
        } else {
            (first, n)
        };
        if first >= layers
            || n == 0
            || n != u32::MAX && n > layers - first
            || (dim == 4 && layers != 1 && !whole)
            || !accepts(surface.desc[8], format)
            || surface.desc[12] & ALLOW_UAV == 0
        {
            return Err(format!(
                "invalid D3D12 UAV clear subresources view={:?} desc={:?}",
                view.desc, surface.desc
            )
            .into());
        }
        // One command covers the layers that share an image.
        let end = match n {
            _ if whole => 1,
            u32::MAX => layers,
            n => first + n,
        };
        let first = if whole { 0 } else { first };
        let mut rects = Vec::new();
        if !call.rects.is_empty() {
            let (width, height) = (
                (surface.desc[4] >> mip).max(1),
                (surface.desc[6] >> mip).max(1),
            );
            let mut full = false;
            for rect in &call.rects {
                let [l, t, r, b] = rect.map(|edge| edge as i32);
                if l > r || t > b {
                    return Err("invalid D3D12 UAV clear rectangle".into());
                }
                let (l, t) = (l.max(0) as u32, t.max(0) as u32);
                let (r, b) = ((r.max(0) as u32).min(width), (b.max(0) as u32).min(height));
                if [l, t, r, b] == [0, 0, width, height] {
                    full = true;
                    rects.clear();
                } else if !full && l < r && t < b {
                    rects.push([l, t, r, b]);
                }
            }
            if !full && rects.is_empty() {
                return Ok(());
            }
        }
        let mut rects = rects.into_boxed_slice();
        for layer in first..end {
            let id = self.surfaces[&resource].layer_handle(layer)?;
            let target = &self.surfaces[&id];
            let n = overwritten_clear(&self.commands, target.key, &view, &rects);
            if n != 0 {
                self.commands.truncate(self.commands.len() - n);
                // A coalesced clear can remove the boundary of a lifetime hint.
                if let Some(list) = self.lists.get_mut(&self.current) {
                    while list
                        .discards
                        .last()
                        .is_some_and(|&(at, _)| at > self.commands.len())
                    {
                        list.discards.pop();
                    }
                }
            }
            let area = if layer + 1 == end {
                std::mem::take(&mut rects)
            } else {
                rects.clone()
            };
            self.record(target.operation(Action::ClearUav(view, color, area)))?;
        }
        Ok(())
    }
}

impl Operation {
    pub(super) fn copy_pair<'a>(
        &self,
        surfaces: &'a Surfaces,
    ) -> Result<(&'a Surface, &'a Surface, u32, u32)> {
        let Action::CopyImage { src, from, to } = self.action else {
            return Err("invalid D3D12 image copy command".into());
        };
        let lookup = |key: Reference| {
            surfaces
                .get(&key.handle)
                .filter(|s| s.key == key)
                .ok_or("expired D3D12 copy surface")
        };
        let src = lookup(src)?;
        let dst = lookup(self.key)?;
        src.copy_access(COPY_SOURCE, from)?;
        dst.copy_access(COPY_DEST, to)?;
        Ok((src, dst, from, to))
    }

    pub(super) fn copy_images(
        &self,
        gpu: Option<*mut c_void>,
        surfaces: &mut Surfaces,
    ) -> Result<()> {
        let (src, dst, from, to) = self.copy_pair(surfaces)?;
        if let Some(raw) = gpu {
            #[cfg(feature = "lab")]
            {
                src.require_local()?;
                dst.require_local()?;
            }
            vk(
                unsafe { black_surface_copy12(raw, dst.raw, to, src.raw, from) },
                "copy image subresource",
            )?;
        }
        #[cfg(feature = "lab")]
        if dst.snapshot.is_some() || gpu.is_none() {
            let source = src.key.handle;
            let mut dest = surfaces
                .get_mut(&self.key.handle)
                .unwrap()
                .snapshot
                .take()
                .ok_or("missing D3D12 copy destination")?;
            let data = surfaces[&source].snapshot.as_deref();
            let result = dest.copy_from(data, from, to, gpu.is_some());
            if gpu.is_some() && result.is_ok() {
                dest.sync_local();
            }
            surfaces.get_mut(&self.key.handle).unwrap().snapshot = Some(dest);
            result?;
        }
        Ok(())
    }

    pub fn execute(
        &self,
        raw: *mut c_void,
        img: &dyn Guest,
        surfaces: &mut Surfaces,
        memory: &mut memory::Memory,
        samples: &mut pipeline::Execution<'_>,
    ) -> Result<bool> {
        if matches!(self.action, Action::CopyImage { .. }) {
            self.copy_images(Some(raw), surfaces)?;
            return Ok(true);
        }
        let s = surfaces
            .get_mut(&self.key.handle)
            .filter(|s| s.key.serial == self.key.serial)
            .ok_or("expired D3D12 color surface")?;
        match &self.action {
            Action::Transition(before, after) | Action::Settle(before, after)
                if s.transition(*before, *after) =>
            {
                static EARLY_READ: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
                    std::env::var("BLACK_TILE_READ12").as_deref() == Ok("1")
                });
                if matches!(*after, 0x40 | 0x80 | 0xc0)
                    && matches!(*before, COPY_DEST | RENDER_TARGET)
                {
                    let rendered = *before == RENDER_TARGET;
                    let finish =
                        rendered && (*EARLY_READ || matches!(self.action, Action::Settle(..)));
                    vk(
                        unsafe {
                            black_surface_read12(raw, s.raw, i32::from(rendered), i32::from(finish))
                        },
                        "transition texture to shader read",
                    )?;
                }
                s.show(raw);
                samples.transition();
                return Ok(false);
            }
            Action::Draw(call)
                if s.desc[12] & ALLOW_RTV != 0
                    || (s.desc[12] & ALLOW_DEPTH != 0 && call.depth_only()) =>
            {
                call.execute(raw, memory, s.draw_target()?, surfaces, samples)?;
            }
            Action::ClearDepth(0, ..) => return Ok(false),
            Action::ClearDepth(flags, value, stencil) if s.desc[12] & ALLOW_DEPTH != 0 => {
                #[cfg(feature = "lab")]
                if let Some(snapshot) = &s.snapshot {
                    snapshot.invalidate();
                }
                vk(
                    unsafe {
                        black_surface_clear_depth_stencil12(
                            raw,
                            s.raw,
                            *flags,
                            *value,
                            u32::from(*stencil),
                        )
                    },
                    "clear depth surface",
                )?;
            }
            Action::Clear(format, color) if s.desc[12] & ALLOW_RTV != 0 => {
                #[cfg(feature = "lab")]
                s.allocate_local(raw)?;
                #[cfg(feature = "lab")]
                if let Some(snapshot) = &s.snapshot {
                    snapshot.invalidate();
                }
                vk(
                    unsafe { black_surface_clear12(raw, s.raw, *format, color.as_ptr()) },
                    "clear color surface",
                )?;
            }
            Action::ClearUav(view, color, rects) => {
                s.check_clear_target(view.desc[0])?;
                let dest = s.draw_target()?;
                if view.desc[1] == 8 {
                    vk(
                        unsafe {
                            black_clear_volume12(
                                raw,
                                dest,
                                color.as_ptr(),
                                view.desc[2],
                                view.desc[3],
                                view.mip(),
                                rects.as_ptr(),
                                rects.len() as u32,
                            )
                        },
                        "clear volume UAV",
                    )?;
                } else if view.desc[0] == RGBA8
                    && !rects.is_empty()
                    && s.desc[7] >> 16 == 1
                    && !s.whole_array()
                {
                    pipeline::clear_rects(raw, dest, color, rects)?;
                } else {
                    let (first, n) = if s.whole_array() && view.desc[1] == 5 {
                        let first = view.desc[2];
                        (first, view.desc[3].min(s.image_layers() - first))
                    } else {
                        (0, 1)
                    };
                    vk(
                        unsafe {
                            black_clear_layers12(
                                raw,
                                dest,
                                color.as_ptr(),
                                view.mip(),
                                first,
                                n,
                                rects.as_ptr(),
                                rects.len() as u32,
                            )
                        },
                        "clear UAV",
                    )?;
                }
            }
            Action::Transfer(_) if s.desc[12] & ALLOW_DEPTH != 0 && s.desc[8] != 40 => {
                return Err("unsupported D3D12 depth copy".into());
            }
            Action::Transfer(op) => {
                let state = s.copy_state(op)?;
                #[cfg(feature = "lab")]
                if (s.raw.is_null()
                    || s.snapshot
                        .as_deref()
                        .is_some_and(lab::Snapshot::stale_local))
                    && let Some((data, pitch, mip)) = memory.texture_data(img, op)?
                {
                    if s.desc[7] >> 16 > 1
                        && s.snapshot.as_deref().is_some_and(lab::Snapshot::remote)
                    {
                        return Err("D3D12 local upload would lose display mip contents".into());
                    }
                    s.snapshot
                        .as_mut()
                        .ok_or("missing D3D12 display snapshot")?
                        .write(data, pitch, mip)?;
                    return Ok(false);
                }
                #[cfg(feature = "lab")]
                if matches!(op, memory::Operation::Texture { upload: false, .. }) {
                    s.require_local()?;
                } else {
                    s.allocate_local(raw)?;
                }
                let copied = memory.execute(raw, img, op, state, s.raw)?;
                #[cfg(feature = "lab")]
                if let Some(snapshot) = &mut s.snapshot
                    && let Some((bytes, pitch, mip)) = memory.texture_data(img, op)?
                {
                    snapshot.write(bytes, pitch, mip)?;
                    snapshot.sync_local();
                }
                return Ok(copied);
            }
            // The next access to this image emits its Vulkan dependency, including GENERAL to GENERAL.
            Action::Uav if s.desc[12] & ALLOW_UAV != 0 => return Ok(false),
            // The native image tracks every mip, so a partial transition only ends cached bindings.
            // Shaders may read some of it again, whatever the rest is doing.
            Action::Partial(after) => {
                if shader_state(*after) {
                    unsafe { black_surface_hide12(raw, s.raw, 0) };
                }
                samples.transition();
                return Ok(false);
            }
            _ => return Err("D3D12 color surface state mismatch".into()),
        }
        Ok(true)
    }
}

struct PendingImages {
    gpu: *mut c_void,
    first: *mut c_void,
    extra: Vec<*mut c_void>,
}

impl PendingImages {
    fn take(&mut self) -> *mut c_void {
        self.extra
            .pop()
            .unwrap_or_else(|| std::mem::take(&mut self.first))
    }
}

impl Drop for PendingImages {
    fn drop(&mut self) {
        while !self.first.is_null() {
            let image = self.take();
            unsafe { black_surface_release12(self.gpu, image) };
        }
    }
}

impl System {
    pub(super) fn create_surface12(
        &mut self,
        img: &mut Image,
        ResourceArgs {
            state,
            clear,
            iid,
            out,
        }: ResourceArgs,
        mut desc: [u32; 13],
        heap: [u32; 5],
        heap_flags: u32,
        placement: Option<(u64, u64)>,
    ) -> Result<u64> {
        if out != 0 {
            img.put64(out, 0)?;
        }
        let Some(mips) = layout::texture_mips(&desc) else {
            return Ok(INVALID);
        };
        let [
            dim,
            _,
            _,
            _,
            w,
            _,
            h,
            levels,
            format,
            samples,
            _,
            tiling,
            flags,
        ] = desc;
        let slices = levels & 65535;
        desc[7] = (mips << 16) | slices;
        if tiling != 0 && !(tiling == 2 && heap[0] == 0)
            || flags & !(ALLOW_RTV | ALLOW_DEPTH | ALLOW_UAV | DENY_SRV | SIMULTANEOUS) != 0
        {
            return Ok(0x887a0004);
        }
        let depth = flags & ALLOW_DEPTH != 0;
        if !valid_texture_state(&desc, state)
            || depth
                && (dim == 4
                    || flags & (ALLOW_UAV | SIMULTANEOUS) != 0
                    || depth_format(format).is_none())
            || !depth && matches!(format, 20 | 40 | 45 | 55)
            || matches!(format, 21 | 22 | 46 | 47)
            || flags & ALLOW_UAV != 0 && matches!(format, 29 | 91 | 93)
        {
            return Ok(INVALID);
        }
        if clear != 0 {
            let [view] = words::<1>(img, clear)?;
            if depth && depth_format(format) != Some(view)
                || !depth && (flags & ALLOW_RTV == 0 || !color_view(format, view))
            {
                return Ok(INVALID);
            }
        }
        // Single-mip attachment slices have independent render state in the
        // existing draw path. Keep cube faces, mip chains and sampled arrays together.
        let cube = samples == 1
            && w == h
            && slices.is_multiple_of(6)
            && flags & DENY_SRV == 0
            && typeless(format);
        let paged = heap[0] == 0 && layout::allocation(&desc).is_some_and(|(n, _)| n > 1 << 30);
        let layers = if dim == 3 && mips == 1 && flags & 3 != 0 && !cube && !paged {
            desc[7] = 0x10001;
            slices
        } else {
            1
        };
        if iid == 0 {
            return Ok(NO_INTERFACE);
        }
        let p = img.offset(iid, 16)?;
        if !Resource.supports(u128::from_le_bytes(img.mem[p..p + 16].try_into().unwrap())) {
            return Ok(NO_INTERFACE);
        }
        if out == 0 {
            return Ok(
                match unsafe {
                    black_image_create12(self.gpu12.raw, desc.as_ptr(), std::ptr::null_mut())
                } {
                    0 => 1,
                    -8 | -11 => 0x887a0004,
                    _ => INVALID,
                },
            );
        }
        #[cfg(feature = "lab")]
        let external = self.gpu12.swap.remote.is_some();
        #[cfg(not(feature = "lab"))]
        let external = false;
        let mut local = PendingImages {
            gpu: self.gpu12.raw,
            first: std::ptr::null_mut(),
            extra: Vec::new(),
        };
        desc[1] = 0;
        if !external && !paged {
            // Identical placements share Vulkan layout, contents and lifetime. Other
            // placements exchange packed bytes at the guest aliasing barrier.
            let alias = placement.and_then(|(heap, offset)| {
                let g = &self.gpu12;
                g.memory
                    .textures
                    .range((heap, offset, 0)..=(heap, offset, u64::MAX))
                    .map(|&(_, _, handle)| &g.surfaces[&handle])
                    .find(|s| s.layers == layers && s.desc == desc && !s.raw.is_null())
            });
            let mut shared = vec![std::ptr::null_mut(); layers as usize];
            let mut rc = 0;
            if layers > 1 && alias.is_none() {
                // Slices of one image can be drawn one by one and sampled as an array.
                rc = unsafe {
                    black_image_slices12(self.gpu12.raw, desc.as_ptr(), layers, shared.as_mut_ptr())
                };
            }
            for slice in 0..layers {
                let mut raw = shared[(layers - 1 - slice) as usize];
                let rc = if rc != 0 || !raw.is_null() {
                    rc
                } else if let Some(s) = alias {
                    // PendingImages pops siblings before the first image.
                    raw = self.gpu12.surfaces[&s.layer_handle(layers - 1 - slice)?].raw;
                    unsafe { black_surface_retain12(raw) };
                    0
                } else {
                    Surface::allocate_image(self.gpu12.raw, &desc, &mut raw)
                };
                if rc != 0 {
                    return match rc {
                        -1 | -2 => Ok(0x8007000e),
                        -8 | -11 => Ok(0x887a0004),
                        code => vk(code, "create color surface").map(|_| 0),
                    };
                }
                if slice == 0 {
                    local.first = raw;
                } else {
                    local.extra.push(raw);
                }
            }
        }
        let handle = self.child12(img, Resource, iid, out)?;
        let g = &mut self.gpu12;
        let device = &mut g.objects[Device as usize];
        device.refs = device
            .refs
            .checked_add(1)
            .ok_or("D3D12 device reference overflow")?;
        if samples > 1 {
            g.directory.learn_samples(handle, format);
        }
        for layer in 0..layers {
            g.serial += 1;
            let key = Reference {
                handle: if layer == 0 {
                    handle
                } else {
                    (1 << 63) | g.serial
                },
                serial: g.serial,
            };
            g.surfaces.insert(
                key.handle,
                Surface {
                    key,
                    #[cfg(feature = "lab")]
                    snapshot: (external || std::env::var_os("BLACK_LAB_DIR").is_some()).then(
                        || {
                            Box::new(
                                lab::Snapshot::new(
                                    w,
                                    h,
                                    mip_format(&desc),
                                    if dim == 4 { slices } else { 0 },
                                    mips,
                                )
                                .with_layers(if dim != 4 && layers == 1 { slices } else { 1 }),
                            )
                        },
                    ),
                    raw: local.take(),
                    refs: 1,
                    layers: if layer == 0 { layers } else { 1 },
                    desc,
                    heap,
                    heap_flags,
                    placement,
                    state,
                    promoted: Default::default(),
                    usage: g.surface_usage.clone(),
                },
            );
        }
        let s = &g.surfaces[&handle];
        let bytes = directory::Bytes::Image;
        (g.directory).describe(handle, &s.described(), s.home(), bytes);
        // Tiles of a reserved image go one by one.
        if heap[0] != 0 {
            let own = placement.is_none().then(|| layout::allocation(&desc));
            (g.directory).loosen(handle, own.flatten().map_or(0, |(bytes, _)| bytes));
        }
        Ok(0)
    }
    pub(super) fn surface_call12(
        &mut self,
        method: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<u64> {
        let [ptr, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let g = &mut self.gpu12;
        let s = g
            .surfaces
            .get_mut(&ptr)
            .ok_or("unknown D3D12 color surface")?;
        match method {
            "QueryInterface" | "GetDevice" => {
                if b == 0 || c == 0 {
                    return Ok(0x80004003);
                }
                let p = img.offset(b, 16)?;
                let id = u128::from_le_bytes(img.mem[p..p + 16].try_into().unwrap());
                img.put64(c, 0)?;
                let device = method == "GetDevice";
                if !(if device { Device } else { Resource }).supports(id) {
                    return Ok(NO_INTERFACE);
                }
                if !device {
                    self.call12("AddRef", cpu, img)?;
                    img.put64(c, ptr)?;
                    return Ok(0);
                }
                let obj = &mut g.objects[Device as usize];
                obj.refs = (obj.refs)
                    .checked_add(1)
                    .ok_or("D3D12 device reference overflow")?;
                img.put64(c, obj.address)?;
            }
            "AddRef" => {
                s.refs = s
                    .refs
                    .checked_add(1)
                    .ok_or("D3D12 color reference overflow")?;
                return Ok(u64::from(s.refs));
            }
            "Release" => {
                s.refs -= 1;
                if s.refs != 0 {
                    return Ok(u64::from(s.refs));
                }
                g.close_windows(ptr);
                let s = &g.surfaces[&ptr];
                if !g.resolved.release(g.raw, s.key) && !s.raw.is_null() {
                    unsafe { black_surface_release12(g.raw, s.raw) };
                }
                let placement = s.placement;
                let reserved = s.heap[0] == 0;
                let serial = s.key.serial;
                for i in 1..s.layers {
                    let sibling = g
                        .surfaces
                        .remove(&((1 << 63) | (serial + u64::from(i))))
                        .unwrap();
                    if !sibling.raw.is_null() {
                        unsafe { black_surface_release12(g.raw, sibling.raw) };
                    }
                }
                g.surfaces.remove(&ptr);
                g.pipeline.forget();
                g.names.remove(&ptr);
                g.objects[Device as usize].refs -= 1;
                if let Some(place) = placement {
                    self.unplace_texture12(img, place, ptr)?;
                } else {
                    g.memory.priorities.remove(&ptr);
                }
                if reserved {
                    self.release_tiles12(img, ptr)?;
                }
                self.free(ptr);
            }
            "GetDesc" => {
                swap::write(img, b, &s.described())?;
                return Ok(b);
            }
            "GetHeapProperties" if s.heap[0] == 0 => return Ok(INVALID),
            "GetHeapProperties" => {
                if b != 0 {
                    swap::write(img, b, &memory::asked_heap(s.heap))?;
                }
                if c != 0 {
                    put32(img, c, s.heap_flags)?;
                }
            }
            "SetName" => {
                if b == 0 {
                    g.names.remove(&ptr);
                } else {
                    g.names.insert(ptr, string(img, b, true)?);
                }
            }
            "GetGPUVirtualAddress" => return Ok(0),
            "Map" => {
                if d != 0 {
                    img.put64(d, 0)?;
                }
                return Ok(INVALID);
            }
            _ => return Err(format!("unsupported D3D12 color surface call {method}")),
        }
        Ok(0)
    }
}

#[cfg(test)]
mod depth_arrays;

#[test]
fn d32_views_require_live_matching_depth_state() {
    let key = Reference {
        handle: 1,
        serial: 2,
    };
    let desc = [3, 0, 0, 0, 64, 0, 64, 0x10001, 39, 1, 0, 0, ALLOW_DEPTH];
    let resource = Surface {
        key,
        #[cfg(feature = "lab")]
        snapshot: None,
        raw: std::ptr::null_mut(),
        refs: 1,
        layers: 1,
        desc,
        heap: [0; 5],
        heap_flags: 0,
        placement: None,
        state: DEPTH_WRITE,
        promoted: Default::default(),
        usage: Default::default(),
    };
    assert!(
        resource
            .barrier(0, u32::MAX, DEPTH_WRITE, DEPTH_READ)
            .is_ok()
    );
    assert!(resource.barrier(0, 0, DEPTH_WRITE, RENDER_TARGET).is_err());
    assert!(resource.barrier(0, 0, DEPTH_WRITE, UAV).is_err());
    assert!(!valid_state(ALLOW_RTV, DEPTH_WRITE));
    assert!(accepts(39, 40));
    assert!(accepts(39, 41));
    assert!(!accepts(40, 41));
    assert!(!accepts(40, 39));
    assert!(!layout::sampled_view(39) && !layout::sampled_view(40));
    assert!(layout::sampled_view(41));
    assert!(resource.check_sample(2, 41, true).is_ok());
    for state in [0x40, 0x80, 0xc0, DEPTH_READ | 0x80, DEPTH_READ | 0xc0] {
        assert!(resource.barrier(0, 0, DEPTH_WRITE, state).is_ok());
        assert!(!valid_state(ALLOW_DEPTH | DENY_SRV, state));
        assert!(!valid_state(ALLOW_DEPTH, state | DEPTH_WRITE));
    }
    let mut resources = Surfaces::from_iter([(key.handle, resource)]);
    let writable = DepthView {
        key,
        format: 40,
        samples: 1,
        layers: 1,
        read_only: false,
        stencil_read_only: false,
    };
    let reader = DepthView {
        read_only: true,
        ..writable
    };
    let cleared = |action| matches!(action, Ok(Action::ClearDepth(1, 1., _)));
    assert!(cleared(writable.clear(3, 1.5, 1)));
    assert!(matches!(
        writable.clear(2, 0., 1),
        Ok(Action::ClearDepth(0, ..))
    ));
    assert!(writable.clear(1, f32::NAN, 0).is_err());
    // A clear also writes through a view that only reads.
    assert!(cleared(reader.clear(1, 1., 0)));
    let ds = DepthView {
        format: 20,
        ..reader
    };
    assert!(ds.resolve_draw(&resources, true).is_ok());
    assert!(reader.resolve_draw(&resources, true).is_err());
    assert_eq!(ds.locked(1, true), 0);
    assert_eq!(ds.locked(19, true), 2);
    assert!(ds.clear(1, 0., 0).is_ok());
    assert!(ds.clear(2, f32::NAN, 255).is_ok());
    let ds = DepthView {
        read_only: false,
        stencil_read_only: true,
        ..ds
    };
    assert_eq!(ds.locked(19, true), 4);
    assert_eq!(ds.locked(19, false), 0);
    assert!(accepts(19, 20) && !accepts(20, 40));
    assert!(!layout::sampled_view(21) && !layout::sampled_view(22));
    for state in [DEPTH_WRITE, DEPTH_READ, DEPTH_READ | 0x80] {
        resources.get_mut(&1).unwrap().state = state;
        assert!(writable.resolve(&resources).is_ok());
        assert!(reader.resolve(&resources).is_ok());
    }
    let resource = resources.get_mut(&1).unwrap();
    assert!(resource.check_sample(2, 41, true).is_ok());
    assert!(resource.check_sample(2, 41, false).is_ok());
    assert!(resource.check_sample(2, 40, true).is_err());
    assert!(resource.check_sample(3, 41, true).is_err());
    resource.state = 0x40;
    assert!(resource.check_sample(2, 41, false).is_ok());
    resource.desc[12] |= DENY_SRV;
    assert!(resource.check_sample(2, 41, false).is_err());
    assert!(reader.resolve(&resources).is_ok());
    resources.get_mut(&1).unwrap().state = DEPTH_READ;
    resources.get_mut(&1).unwrap().key.serial += 1;
    assert!(reader.resolve(&resources).is_err());
}

#[test]
fn resolve_checks_list_subresources_and_serials_before_submitting() -> Result<()> {
    for (base, typed) in [(9, 10), (27, RGBA8), (90, BGRA8)] {
        check_resolve(base, typed)?;
    }
    Ok(())
}

#[cfg(test)]
fn check_resolve(base: u32, typed: u32) -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut g = Graphics::default();
    g.current = 10;
    g.recording = true;
    g.lists.insert(10, CommandList::default());
    let mut src = test_texture(ALLOW_RTV, RENDER_TARGET);
    src.desc = [3, 0, 0, 0, 128, 0, 64, 0x10001, base, 4, 0, 0, ALLOW_RTV];
    assert!(!src.transfer(typed, 128, 64, 0));
    assert!(src.barrier(0, 0, RENDER_TARGET, RESOLVE_SOURCE).is_ok());
    let mut dst = test_texture(ALLOW_RTV, RENDER_TARGET);
    dst.key = Reference {
        handle: 2,
        serial: 4,
    };
    dst.desc = [3, 0, 0, 0, 128, 0, 64, 0x10001, typed, 1, 0, 0, ALLOW_RTV];
    assert!(dst.barrier(0, 0, RENDER_TARGET, RESOLVE_DEST).is_ok());
    assert!(dst.barrier(0, 0, RENDER_TARGET, RESOLVE_SOURCE).is_err());
    let mut cpu = Cpu::default();
    let sp = img.stack - 256;
    cpu.gpr[1] = g.current;
    cpu.gpr[2] = dst.key.handle;
    cpu.gpr[4] = sp;
    cpu.gpr[9] = src.key.handle;
    g.surfaces.insert(src.key.handle, src);
    g.surfaces.insert(dst.key.handle, dst);
    img.put64(sp + 40, 0)?;
    let record =
        |g: &mut Graphics, img: &Image| g.record_command(Method::ResolveSubresource, &cpu, img);
    for format in [0, 9, 10, 26, 27, 28, 29, 61, 87, 90, 91] {
        if format == typed {
            continue;
        }
        put32(&mut img, sp + 48, format)?;
        assert!(record(&mut g, &img)?);
        let fits = !typeless(format) && family(format) == base;
        assert_eq!(g.lists[&10].invalid, !fits);
        assert_eq!(g.commands.drain(..).count(), usize::from(fits));
        g.lists.get_mut(&10).unwrap().invalid = false;
    }
    put32(&mut img, sp + 48, typed)?;
    put32(&mut img, sp + 40, 1)?;
    assert!(record(&mut g, &img).is_err());
    put32(&mut img, sp + 40, 0)?;
    g.lists.get_mut(&10).unwrap().kind = 3;
    assert!(record(&mut g, &img).is_err());
    g.lists.get_mut(&10).unwrap().kind = 0;
    g.surfaces.get_mut(&2).unwrap().desc[4] = 127;
    assert!(record(&mut g, &img).is_err());
    g.surfaces.get_mut(&2).unwrap().desc[4] = 128;
    assert!(record(&mut g, &img)?);
    assert_eq!(g.recorded_target, 0);
    let [Command::Resolve(op)] = &g.commands[..] else {
        panic!()
    };
    assert!(op.validate(&g.surfaces, PRESENT).is_err());
    g.surfaces.get_mut(&1).unwrap().state = RESOLVE_SOURCE;
    assert!(op.validate(&g.surfaces, PRESENT).is_err());
    g.surfaces.get_mut(&2).unwrap().state = RESOLVE_DEST;
    assert!(op.validate(&g.surfaces, PRESENT)?.1.is_some());
    g.surfaces.get_mut(&2).unwrap().key.serial += 1;
    assert!(op.validate(&g.surfaces, PRESENT).is_err());
    Ok(())
}

#[cfg(feature = "lab")]
#[test]
fn multisample_views_distinguish_msaa_from_single_sample_dimensions() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let ptr = img.stack - 512;
    let handle = ptr + 64;
    let mut image = test_texture(ALLOW_RTV, RENDER_TARGET);
    image.desc = [3, 0, 0, 0, 128, 0, 64, 0x10001, 27, 4, 0, 0, ALLOW_RTV];
    let raw = std::ptr::null_mut();
    for (fmt, dim, ok) in [(28, 6, true), (28, 4, false), (29, 6, true), (87, 6, false)] {
        put32(&mut img, ptr, fmt)?;
        put32(&mut img, ptr + 4, dim)?;
        assert_eq!(image.rtv(raw, &mut img, ptr, handle).is_ok(), ok);
    }
    assert!(
        image
            .shader_descriptor(raw, &img, ptr, false, &mut [0; 64])
            .is_err()
    );
    for format in [9, 10] {
        image.desc[8] = format;
        put32(&mut img, ptr, 10)?;
        put32(&mut img, ptr + 4, 6)?;
        image.rtv(raw, &mut img, ptr, handle)?;
        assert_eq!(image.rtv_format(&img, handle)?, 10);
        assert_eq!(image.rtv(raw, &mut img, 0, handle).is_ok(), format == 10);
        put32(&mut img, ptr, 9)?;
        assert!(image.rtv(raw, &mut img, ptr, handle).is_err());
    }
    image.desc[8] = 40;
    image.desc[12] = ALLOW_DEPTH;
    image.dsv(raw, &mut img, 0, handle)?;
    put32(&mut img, ptr, 40)?;
    put32(&mut img, ptr + 8, 0)?;
    for dim in [3, 5] {
        put32(&mut img, ptr + 4, dim)?;
        assert_eq!(image.dsv(raw, &mut img, ptr, handle).is_ok(), dim == 5);
    }
    Ok(())
}

#[cfg(feature = "lab")]
#[test]
fn sampled_combined_usage_accepts_typed_rtv_and_uav_but_rejects_compute_writes() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let ptr = img.stack - 384;
    let handle = ptr + 96;
    let gpu = std::ptr::null_mut();
    for (format, view, pages, pitch, row) in [
        (60, 61, 3, 512, 384),
        (61, 61, 3, 512, 384),
        (34, 34, 9, 1536, 1536),
        (48, 49, 5, 768, 768),
        (49, 49, 5, 768, 768),
        (53, 54, 5, 768, 768),
        (54, 54, 5, 768, 768),
        (56, 56, 5, 768, 768),
        (11, 11, 18, 3072, 3072),
    ] {
        let mut image = test_texture(5, RENDER_TARGET);
        image.desc = [3, 0, 0, 0, 384, 0, 384, 0x10001, format, 1, 0, 0, 5];
        assert_eq!(
            layout::allocation(&image.desc),
            Some((pages * 65536, 65536))
        );
        assert_eq!(
            layout::transfer_len(view, 384, 384, pitch),
            Some(u64::from(383 * pitch + row))
        );
        assert_eq!(image.rtv(gpu, &mut img, 0, handle).is_ok(), format == view);
        for (i, v) in [view, 4, 0, 0, 0, 0].into_iter().enumerate() {
            put32(&mut img, ptr + 4 * i as u64, v)?;
        }
        image.rtv(gpu, &mut img, ptr, handle)?;
        assert_eq!(image.rtv_format(&img, handle)?, view);
        image.shader_descriptor(gpu, &img, ptr, true, &mut [0; 64])?;
        assert!(image.transition(RENDER_TARGET, UAV));
        assert!(image.check_storage(3, view).is_err());
        assert!(image.transition(UAV, COPY_SOURCE | 0x80));
        assert!(image.check_sample(3, view, true).is_ok());
        assert!(!image.transfer(28, 384, 384, 0));
        put32(&mut img, ptr, 62)?;
        assert_eq!(image.rtv(gpu, &mut img, ptr, handle).is_ok(), format == 60);
        assert_eq!(
            image
                .shader_descriptor(gpu, &img, ptr, true, &mut [0; 64])
                .is_ok(),
            format == 60
        );
    }
    Ok(())
}

#[test]
fn packed_hdr_handles_combined_rtv_and_uav_flags_without_aliasing_rgba8() {
    let mut image = test_texture(ALLOW_RTV | ALLOW_UAV, RENDER_TARGET);
    image.desc = [3, 0, 0, 0, 768, 0, 768, 0x10001, 26, 1, 0, 0, 5];
    assert_eq!(layout::transfer_len(26, 768, 768, 3072), Some(2359296));
    assert_eq!(layout::transfer_len(26, 768, 768, 3071), None);
    assert!(image.transfer(26, 768, 768, 0));
    assert!(!image.transfer(28, 768, 768, 0));
    assert!(!image.transfer(26, 768, 768, 1));
    assert!(image.check_sample(3, 26, true).is_ok());
    assert!(image.barrier(0, 0, RENDER_TARGET, UAV).is_ok());
    assert!(image.transition(RENDER_TARGET, UAV));
    assert!(image.check_storage(3, 26).is_err());
    assert!(image.check_storage(3, RGBA8).is_err());
    assert!(image.transition(UAV, COPY_SOURCE | 0x80));
    assert!(image.access(COPY_SOURCE));
    assert!(image.check_sample(3, 26, true).is_ok());
    assert!(image.check_sample(3, RGBA8, true).is_err());
    assert!(image.check_sample(3, 26, false).is_ok());
}

#[test]
fn rgba16_unorm_keeps_typed_views_and_checks_the_selected_mip() {
    let mut image = test_texture(0, COPY_SOURCE);
    image.desc = [3, 0, 0, 0, 1920, 0, 1080, 0x10001, RGBA16_UNORM, 1, 0, 0, 5];
    assert_eq!(layout::allocation(&image.desc), Some((254 * 65536, 65536)));
    assert_eq!(
        layout::packed_rows(RGBA16_UNORM, 1920, 1080),
        Some((15360, 1080))
    );
    assert!(image.transfer(11, 1920, 1080, 0));
    assert!(image.transfer(9, 1920, 1080, 0));
    assert!(!image.transfer(11, 1920, 1080, 1));
    assert!(image.barrier(0, 2, COPY_SOURCE, UAV).is_err());
    assert!(image.barrier(0, 0, COPY_SOURCE, UAV).is_ok());
    for other in [9, 10, 12, 13, 14, 34, 56] {
        assert!(!accepts(RGBA16_UNORM, other));
        assert_eq!(accepts(other, RGBA16_UNORM), other == 9);
        assert_eq!(image.transfer(other, 1920, 1080, 0), other < 15);
    }
    let mut dst = test_texture(0, COPY_DEST);
    dst.key.handle = image.key.handle + 1;
    dst.desc = [3, 0, 0, 0, 960, 0, 540, 0x10001, 10, 1, 0, 0, 0];
    image.desc[7] = 0x20001;
    image.desc[12] = 0;
    let full = CopyRegion {
        dst: [0; 3],
        bounds: None,
    };
    assert!(image.copy_into(1, &dst, 0, full).is_ok());
    assert!(image.copy_into(0, &dst, 0, full).is_err());
    assert!(image.copy_into(2, &dst, 0, full).is_err());
    assert!(image.copy_into(1, &dst, 1, full).is_err());
    dst.desc[8] = 34;
    assert!(image.copy_into(1, &dst, 0, full).is_err());
}

#[test]
fn rgba16_uses_float_views_and_eight_byte_texels_without_trailing_padding() {
    for format in [9, 10] {
        let mut image = Surface {
            key: Reference {
                handle: 1,
                serial: 7,
            },
            #[cfg(feature = "lab")]
            snapshot: None,
            raw: std::ptr::null_mut(),
            refs: 1,
            layers: 1,
            desc: [3, 0, 0, 0, 48, 0, 32, 0x10001, format, 1, 0, 0, ALLOW_RTV],
            heap: [0; 5],
            heap_flags: 0,
            placement: None,
            state: RENDER_TARGET,
            promoted: Default::default(),
            usage: Default::default(),
        };
        assert!(image.transfer(9, 48, 32, 0));
        assert!(image.transfer(10, 48, 32, 0));
        assert!(image.transfer(11, 48, 32, 0));
        assert!(!image.transfer(10, 47, 32, 0));
        assert!(!image.transfer(28, 48, 32, 0));
        assert!(image.check_sample(7, 10, true).is_ok());
        assert!(image.barrier(0, 0, RENDER_TARGET, 0x80).is_ok());
        assert!(image.barrier(0, 0, RENDER_TARGET, UAV).is_err());
        image.state = 0x80;
        assert!(image.check_sample(7, 10, true).is_ok());
        assert!(image.check_sample(7, 9, true).is_err());
        assert!(image.check_sample(7, 11, true).is_err());
        assert_eq!(
            image
                .shader_range(&[11, 4, 5768, 0, 0, 1, 0, 0, 0, 0], false)
                .is_some(),
            format == 9
        );
        assert!(image.check_sample(7, 10, false).is_ok());
        assert!(image.check_sample(8, 10, true).is_err());
        assert_eq!(layout::transfer_len(format, 48, 32, 256), None);
        assert_eq!(
            layout::transfer_len(format, 48, 32, 512),
            Some(31 * 512 + 384)
        );
        assert_eq!(
            layout::transfer_len(format, 960, 540, 7680),
            Some(960 * 540 * 8)
        );
    }
}

#[cfg(test)]
pub(super) fn test_texture(flags: u32, state: u32) -> Surface {
    Surface {
        key: Reference {
            handle: 1,
            serial: 3,
        },
        #[cfg(feature = "lab")]
        snapshot: None,
        raw: std::ptr::null_mut(),
        refs: 1,
        layers: 1,
        desc: [3, 0, 0, 0, 1472, 0, 960, 0x10001, 60, 1, 0, 0, flags],
        heap: [0; 5],
        heap_flags: 0,
        placement: None,
        state,
        promoted: Default::default(),
        usage: Default::default(),
    }
}

#[test]
fn uint4_sampling_is_limited_to_one_pixel_shader_subresource() {
    let mut s = test_texture(ALLOW_UAV, 0xc0);
    s.desc[8] = RGBA32_UINT;
    assert!(s.check_sample(3, RGBA32_UINT, true).is_ok());
    assert!(s.check_sample(3, RGBA32_FLOAT, true).is_err());
    assert!(s.check_sample(3, RGBA32_UINT, false).is_err());
    for subresources in [0x10002, 0x20001] {
        s.desc[7] = subresources;
        assert!(s.check_sample(3, RGBA32_UINT, true).is_err());
    }
}

#[test]
fn scalar_storage_requires_one_typed_uav_subresource() {
    for flags in [4, 5] {
        let mut s = test_texture(flags, UAV);
        s.desc[8] = RG32_FLOAT;
        assert!(s.check_storage(3, RG32_FLOAT).is_ok());
        assert!(s.check_storage(3, R32_FLOAT).is_err());
        s.desc[8] = R32_FLOAT;
        assert!(s.check_storage(3, RG32_FLOAT).is_err());
        assert!(s.check_storage(3, R32_FLOAT).is_ok());
        assert!(s.check_storage(4, R32_FLOAT).is_err());
        assert!(s.check_storage(3, RGBA8).is_err());
        for (index, bad) in [
            (0, 2),
            (0, 4),
            (7, 0x10002),
            (7, 0x20001),
            (8, 39),
            (8, 40),
            (8, 42),
            (9, 4),
            (10, 1),
            (12, 1),
            (12, 6),
        ] {
            let prev = std::mem::replace(&mut s.desc[index], bad);
            assert!(s.check_storage(3, R32_FLOAT).is_err());
            s.desc[index] = prev;
        }
        s.state = COPY_SOURCE;
        assert!(s.check_storage(3, R32_FLOAT).is_ok());
    }
}

#[test]
fn typed_color_inputs_do_not_expose_storage_or_depth() {
    let mut s = test_texture(ALLOW_RTV, 0x80);
    for f in [RGBA32_FLOAT, RG32_FLOAT, R32_FLOAT, RG16_UNORM] {
        s.desc[8] = f;
        assert!(s.check_sample(3, f, true).is_ok());
        assert!(s.check_sample(3, f + 1, true).is_err());
        assert!(s.check_sample(3, 40, true).is_err());
    }
    s.desc[8] = RGBA32_FLOAT;
    s.desc[12] = ALLOW_UAV;
    assert!(storage_texture_desc(&s.desc));
    assert!(s.check_sample(3, RGBA32_FLOAT, true).is_err());
}

#[test]
fn typeless_r32_mips_keep_the_resource_format_and_require_typed_color_views() {
    let mut image = test_texture(ALLOW_UAV, UAV);
    image.desc = [3, 0, 0, 0, 480, 0, 270, 0x90001, 39, 1, 0, 0, ALLOW_UAV];
    assert_eq!(layout::allocation(&image.desc), Some((0xb0000, 65536)));
    assert_eq!(mip_format(&image.desc), R32_FLOAT);
    assert!(!float_mip_format(39));
    assert!(image.check_clear_target(R32_FLOAT).is_ok());
    assert!(image.check_storage(3, R32_FLOAT).is_err());
    assert!(image.check_sample(3, R32_FLOAT, true).is_ok());
    for mip in 0..=9 {
        let view = [R32_FLOAT, 4, mip, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(storage_texture_uav(&image.desc, view), mip < 9);
        for format in [39, 41, 42, 43] {
            assert_eq!(
                image.transfer(format, (480 >> mip).max(1), (270 >> mip).max(1), mip),
                mip < 9
            );
        }
    }
    assert!(!image.transfer(40, 480, 270, 0));
    assert!(!image.transfer(39, 1, 2, 8));
    assert!(image.transition(UAV, 0x80));
    assert!(image.check_clear_target(R32_FLOAT).is_ok());
    assert!(image.check_sample(3, R32_FLOAT, true).is_ok());
    assert!(image.check_sample(3, R32_FLOAT, false).is_ok());
    assert!(image.check_sample(4, R32_FLOAT, true).is_err());
    for format in [0, 16, 39, 40, 42, 43] {
        assert!(image.check_sample(3, format, true).is_err());
        assert_eq!(
            storage_texture_uav(&image.desc, [format, 4, 8, 0, 0, 0, 0, 0, 0, 0]),
            matches!(format, 42 | 43)
        );
    }
    assert_eq!(image.desc[8], 39);
    image.desc[12] = 0;
    assert_eq!(mip_format(&image.desc), R32_FLOAT);
    assert!(!storage_texture_uav(
        &image.desc,
        [R32_FLOAT, 4, 8, 0, 0, 0, 0, 0, 0, 0]
    ));
    image.desc[12] = ALLOW_DEPTH;
    assert_eq!(mip_format(&image.desc), 39);
    assert!(image.copy_extent(0).is_none());
}

#[test]
fn typed_float_mips_validate_each_level_and_plane() {
    let mut s = test_texture(ALLOW_UAV, UAV);
    for (format, size) in [
        (R16_FLOAT, 0x170000),
        (RG16_FLOAT, 0x2d0000),
        (R11G11B10_FLOAT, 0x2d0000),
        (R32_FLOAT, 0x2d0000),
        (RG32_FLOAT, 0x5a0000),
    ] {
        s.desc = [3, 0, 0, 0, 960, 0, 576, 0x70001, format, 1, 0, 0, ALLOW_UAV];
        assert!(s.check_clear_target(format).is_ok());
        assert!(s.check_clear_target(28).is_err());
        assert!(s.transition(UAV, COPY_SOURCE));
        assert!(s.check_clear_target(format).is_ok());
        assert!(s.transition(COPY_SOURCE, UAV));
        assert!(float_mips(&s.desc));
        assert_eq!(layout::allocation(&s.desc), Some((size, 65536)));
        assert!(s.check_storage(3, format).is_err());
        for mip in 0..=7 {
            let view = [format, 4, mip, 0, 0, 0, 0, 0, 0, 0];
            assert_eq!(storage_texture_uav(&s.desc, view), mip < 7);
            assert_eq!(s.transfer(format, 960 >> mip, 576 >> mip, mip), mip < 7);
        }
        for view in [
            [format, 4, 6, 1, 0, 0, 0, 0, 0, 0],
            [format, 5, 6, 0, 2, 0, 0, 0, 0, 0],
            [28, 4, 6, 0, 0, 0, 0, 0, 0, 0],
        ] {
            assert!(!storage_texture_uav(&s.desc, view));
        }
        for (index, value) in [
            (0, 4),
            (7, 0x70002),
            (7, 0x10001),
            (9, 4),
            (10, 1),
            (12, 5),
            (8, 40),
        ] {
            let mut bad = s.desc;
            bad[index] = value;
            assert!(!float_mips(&bad));
        }
    }
}

#[test]
fn storage_texture_2d_uses_single_layer_and_checks_each_uav_mip() {
    let mut s = test_texture(ALLOW_UAV, UAV);
    s.desc = [3, 0, 0, 0, 512, 0, 512, 0x50001, 10, 1, 0, 0, ALLOW_UAV];
    assert_eq!(layout::allocation(&s.desc), Some((0x2b0000, 65536)));
    assert!(s.barrier(0, u32::MAX, UAV, COPY_SOURCE).is_ok());
    assert!(s.barrier(0, 0, UAV, COPY_SOURCE).is_ok());
    for format in [2, 3, 4, 10] {
        s.desc[8] = format;
        assert!(storage_texture_desc(&s.desc));
        assert!(s.check_storage(3, format).is_err());
        assert!(storage_texture_uav(&s.desc, [0, 4, 0, 0, 0, 0, 0, 0, 0, 0]));
        for mip in 0..=5 {
            let side = 512 >> mip;
            assert_eq!(s.transfer(format, side, side, mip), mip < 5);
            for view in [
                [format, 4, mip, 0, 0, 0, 0, 0, 0, 0],
                [format, 5, mip, 0, 1, 0, 0, 0, 0, 0],
            ] {
                assert_eq!(storage_texture_uav(&s.desc, view), mip < 5);
            }
        }
        for view in [
            [format, 4, 0, 1, 0, 0, 0, 0, 0, 0],
            [format, 4, u32::MAX, 0, 0, 0, 0, 0, 0, 0],
            [format, 5, 0, 1, 1, 0, 0, 0, 0, 0],
            [format, 5, 0, 0, 2, 0, 0, 0, 0, 0],
            [9, 4, 0, 0, 0, 0, 0, 0, 0, 0],
        ] {
            assert!(!storage_texture_uav(&s.desc, view));
        }
    }
}

#[test]
fn rgba_storage_images_keep_rtv_and_validates_uav_subresources() {
    let desc = [
        3,
        0,
        0,
        0,
        1920,
        0,
        1080,
        0x10001,
        10,
        1,
        0,
        0,
        ALLOW_RTV | ALLOW_UAV,
    ];
    assert_eq!(layout::allocation(&desc), Some((0xfe0000, 65536)));
    let mut wide = desc;
    wide[8] = RGBA32_FLOAT;
    assert!(!storage_texture_desc(&wide));
    assert!(storage_texture_uav(
        &wide,
        [RGBA32_FLOAT, 4, 0, 0, 0, 0, 0, 0, 0, 0]
    ));
    assert!(!storage_texture_uav(&wide, [10, 4, 0, 0, 0, 0, 0, 0, 0, 0]));
    assert!(!storage_texture_desc(&desc));
    assert!(valid_texture_state(&desc, RENDER_TARGET));
    assert!(valid_texture_state(&desc, UAV));
    let view = [10, 4, 0, 0, 0, 0, 0, 0, 0, 0];
    assert!(storage_texture_uav(&desc, view));
    for (index, value) in [(0, 11), (2, 1), (3, 1)] {
        let mut bad = view;
        bad[index] = value;
        assert!(!storage_texture_uav(&desc, bad));
    }
    for (index, value) in [(0, 4), (7, 0x10002), (7, 0x20001), (8, 9), (9, 4), (12, 1)] {
        let mut bad = desc;
        bad[index] = value;
        assert_eq!(
            storage_texture_uav(&bad, view),
            matches!((index, value), (7, 0x10002 | 0x20001) | (8, 9))
        );
    }
}

#[test]
fn rgba16_storage_array_limits_subresources_and_uav_ranges() {
    let mut s = test_texture(ALLOW_UAV, UAV);
    s.desc = [3, 0, 0, 0, 256, 0, 256, 0x80006, 10, 1, 0, 0, ALLOW_UAV];
    assert!(storage_texture_desc(&s.desc));
    assert_eq!(layout::allocation(&s.desc), Some((0x400000, 65536)));
    assert!(s.barrier(2, 0, 0, 0).is_ok());
    assert!(s.barrier(0, u32::MAX, UAV, COPY_SOURCE).is_ok());
    assert!(s.check_storage(3, 10).is_err());
    assert!(s.check_storage(3, RGBA8).is_err());
    assert!(!s.matches_binding(5, 6));
    for (sub, side) in [(0, 256), (7, 2), (8, 256), (40, 256), (47, 2)] {
        assert!(s.transfer(10, side, side, sub));
        assert!(!s.transfer(10, side * 2, side, sub));
    }
    assert!(!s.transfer(10, 256, 256, 48));
    let slice = [10, 5, 7, 3, 3, 0, 0, 0, 0, 0];
    assert!(storage_texture_uav(&s.desc, slice));
    assert!(storage_texture_uav(&s.desc, [0, 5, 0, 0, 6, 0, 0, 0, 0, 0]));
    for (i, n) in [(0, 9), (1, 4), (2, 8), (3, 6), (4, 0), (4, 4), (5, 1)] {
        let mut view = slice;
        view[i] = n;
        assert!(!storage_texture_uav(&s.desc, view));
    }
    for (i, n) in [
        (0, 4),
        (7, 0x80000),
        (7, 0x80801),
        (8, 9),
        (8, 95),
        (9, 4),
        (12, ALLOW_RTV | ALLOW_UAV),
    ] {
        let mut desc = s.desc;
        desc[i] = n;
        assert!(!storage_texture_desc(&desc));
        assert_eq!(
            storage_texture_uav(&desc, slice),
            i == 8 && n == 9 || i == 12
        );
    }
}

#[test]
fn rgba32_storage_arrays_keep_typed_views_and_raw_footprints_separate() {
    for format in 2..=4 {
        let mut s = test_texture(ALLOW_UAV, UAV);
        s.desc = [3, 0, 0, 0, 64, 0, 64, 0x60066, format, 1, 0, 0, ALLOW_UAV];
        assert!(storage_texture_desc(&s.desc));
        assert_eq!(layout::allocation(&s.desc), Some((0x880000, 65536)));
        assert!(s.barrier(0, u32::MAX, UAV, COPY_SOURCE).is_ok());
        assert!(s.check_storage(3, format).is_err());
        let slice = [format, 5, 5, 99, 3, 0, 0, 0, 0, 0];
        assert!(storage_texture_uav(&s.desc, slice));
        for (sub, side) in [(0, 64), (5, 2), (6, 64), (606, 64), (611, 2)] {
            assert!(s.transfer(format, side, side, sub));
            assert!(s.transfer(1, side, side, sub));
            assert_eq!(
                layout::packed_rows(format, side, side),
                Some((side * 16, side))
            );
        }
        assert!(!s.transfer(format, 64, 64, 612));
        for other in [1, 2, 3, 4, 10] {
            let mut view = slice;
            view[0] = other;
            assert_eq!(storage_texture_uav(&s.desc, view), format == other);
            assert_eq!(accepts(format, other), format == other);
        }
        for (i, n) in [(2, 6), (3, 100), (4, 4), (5, 1)] {
            let mut view = slice;
            view[i] = n;
            assert!(!storage_texture_uav(&s.desc, view));
        }
    }
}

#[test]
fn bc_arrays_keep_mips_faces_and_layer_ranges_distinct() {
    let mut s = test_texture(0, COPY_DEST);
    s.desc = [3, 0, 4096, 0, 256, 0, 256, 0x60066, 95, 1, 0, 0, 0];
    assert_eq!(layout::allocation(&s.desc), Some((0x880000, 4096)));
    for (sub, side) in [(0, 256), (1, 128), (5, 8), (6, 256), (611, 8)] {
        assert!(s.transfer(95, side, side, sub));
        assert!(!s.transfer(95, side * 2, side, sub));
        assert!(s.transfer(96, side, side, sub));
        assert!(!s.transfer(98, side, side, sub));
    }
    assert!(!s.transfer(95, 256, 256, 612));
    assert!(!s.transfer(95, 256, 256, u32::MAX));
    assert!(s.barrier(0, u32::MAX, COPY_DEST, COPY_SOURCE).is_ok());
    assert!(s.barrier(0, 0, COPY_DEST, COPY_SOURCE).is_ok());
    let array = [95, 5, 5768, 0, 0, 6, 0, 102, 0, 0];
    let cube = [95, 10, 5768, 0, 0, 6, 0, 17, 0, 0];
    for desc in [
        array,
        cube,
        [95, 10, 5768, 0, 4, 2, 96, 1, 0, 0],
        [95, 9, 5768, 0, 0, u32::MAX, 0, 0, 0, 0],
    ] {
        assert!(s.shader_range(&desc, false).is_some());
    }
    for (mut view, i, n) in [
        (array, 4, 1),
        (array, 5, 0),
        (array, 6, 102),
        (array, 7, 103),
        (array, 8, 1),
        (cube, 6, 1),
        (cube, 6, 6),
        (cube, 7, 18),
        (cube, 7, 0),
    ] {
        view[i] = n;
        assert!(s.shader_range(&view, false).is_none());
    }
    s.desc[6] = 128;
    assert!(s.shader_range(&cube, false).is_none());
}

#[test]
fn simultaneous_texture_promotes_per_submission_and_requires_write_barriers() {
    let mut image = test_texture(SIMULTANEOUS, COPY_DEST);
    image.decay(false);
    assert_eq!(image.state, COPY_DEST);
    assert!(image.access(COPY_DEST));
    assert!(image.check_sample(3, 61, true).is_ok());
    image.decay(false);
    assert_eq!(image.state, 0);
    assert!(image.check_sample(3, 61, true).is_ok());
    assert!(image.check_sample(3, 61, false).is_ok());
    assert!(image.access(COPY_SOURCE));
    assert!(image.access(COPY_DEST));
    assert!(image.transition(0xc0 | COPY_SOURCE, COPY_DEST));
    assert!(image.access(COPY_SOURCE));
    image.decay(false);
    assert!(image.transition(COPY_DEST, 0x80));
    assert!(image.check_sample(3, 61, true).is_ok());
    assert!(image.check_sample(3, 61, false).is_ok());
    image.decay(false);
    assert!(image.access(COPY_DEST));
    assert!(image.access(COPY_SOURCE));
    assert!(image.transition(COPY_DEST, 0));
    assert!(image.access(COPY_SOURCE));
    image.decay(false);
    image.desc[12] = 0;
    assert!(image.access(COPY_DEST));
    image.decay(false);
    assert_eq!(image.state, COPY_DEST);
    assert!(image.transition(0, 0x80));
    assert!(image.transition(COPY_DEST, 0x80));
    image.decay(false);
    assert_eq!(image.state, 0x80);
}

#[test]
fn ordinary_texture_joins_implicit_reads_and_honors_explicit_transitions() {
    let mut s = test_texture(0, 0);
    assert!(s.check_sample(3, 61, true).is_ok());
    assert!(s.check_sample(3, 61, false).is_ok());
    assert!(s.access(COPY_SOURCE));
    assert_eq!(s.promoted.get(), Some(COPY_SOURCE | 0xc0));
    assert!(s.access(COPY_DEST));
    assert!(s.transition(COPY_SOURCE | 0xc0, COPY_DEST));
    assert!(s.access(COPY_DEST));
    assert!(s.transition(COPY_DEST, COPY_SOURCE | 0x80));
    assert!(s.access(COPY_SOURCE));
    assert!(s.check_sample(3, 61, true).is_ok());
    assert!(s.check_sample(3, 61, false).is_ok());
    s.decay(false);
    assert_eq!(s.state, COPY_SOURCE | 0x80);
    assert!(s.access(COPY_DEST));
    assert!(s.transition(COPY_SOURCE | 0x80, 0));
    assert!(s.access(COPY_SOURCE));
    s.decay(false);
    assert_eq!(s.state, 0);
    assert!(s.transition(COPY_SOURCE, COPY_DEST));
    assert!(s.access(COPY_SOURCE));
}

#[test]
fn texture_decay_tracks_only_touched_resources_once_per_submission() {
    let image = test_texture(0, 0);
    let usage = image.usage.clone();
    let mut untouched = test_texture(0, COPY_SOURCE);
    untouched.key.handle = 2;
    untouched.usage = usage.clone();
    let mut surfaces = Surfaces::from_iter([(1, image), (2, untouched)]);
    for _ in 0..7 {
        assert!(surfaces[&1].access(COPY_DEST));
    }
    assert_eq!(usage.0.borrow().len(), 1);
    assert!(surfaces[&1].access(COPY_SOURCE));
    usage.finish(&mut surfaces, true);
    assert_eq!(surfaces[&1].state, 0);
    assert_eq!(surfaces[&2].state, COPY_SOURCE);
    assert!(surfaces[&1].access(COPY_SOURCE));
    assert!(surfaces[&2].access(COPY_SOURCE));
    usage.finish(&mut surfaces, false);
    assert_eq!(surfaces[&1].state, 0);
    assert_eq!(surfaces[&2].state, COPY_SOURCE);
    assert!(surfaces[&1].access(COPY_DEST));
    assert!(surfaces[&2].access(COPY_SOURCE));
    usage.finish(&mut surfaces, true);
    assert!(usage.0.borrow().is_empty());
    assert_eq!(surfaces[&1].state, 0);
    assert_eq!(surfaces[&2].state, 0);
    assert!(surfaces[&1].access(COPY_DEST));
    usage.finish(&mut surfaces, false);
    assert_eq!(surfaces[&1].state, COPY_DEST);
    assert!(surfaces[&1].access(COPY_SOURCE));
}

#[test]
fn promotion_never_fabricates_depth_render_or_denied_shader_access() {
    let mut depth = test_texture(ALLOW_DEPTH, 0);
    assert!(depth.access(0x80));
    assert!(depth.access(DEPTH_READ));
    assert!(depth.access(COPY_DEST));
    assert!(!depth.access(RENDER_TARGET));
    assert!(!depth.access(UAV));
    assert_eq!(depth.promoted.get(), None);
    assert!(depth.transition(DEPTH_WRITE, DEPTH_READ));
    let mut image = test_texture(ALLOW_RTV | ALLOW_UAV | DENY_SRV, 0);
    assert!(!image.access(0x40));
    assert!(image.access(RENDER_TARGET));
    assert!(image.access(UAV));
    assert!(image.usage.0.borrow().is_empty());
    assert!(image.transition(0, RENDER_TARGET));
}

#[test]
fn bc7_views_and_copy_footprints() {
    let mut image = Surface {
        key: Reference {
            handle: 1,
            serial: 3,
        },
        #[cfg(feature = "lab")]
        snapshot: None,
        raw: std::ptr::null_mut(),
        refs: 1,
        layers: 1,
        desc: [3, 0, 0, 0, 13, 0, 7, 0x10001, 97, 1, 0, 0, 0],
        heap: [0; 5],
        heap_flags: 0,
        placement: None,
        state: COPY_DEST,
        promoted: Default::default(),
        usage: Default::default(),
    };
    assert!(image.transfer(97, 16, 8, 0));
    assert!(image.transfer(98, 13, 7, 0));
    assert!(!image.transfer(98, 12, 8, 0));
    assert!(!image.transfer(28, 16, 8, 0));
    assert!(!image.transfer(97, 8, 4, 1));
    image.desc[7] = 0x40001;
    assert!(image.transfer(97, 8, 4, 1));
    assert!(image.transfer(98, 6, 3, 1));
    assert!(!image.transfer(98, 16, 8, 1));
    assert!(image.transfer(97, 4, 4, 3));
    assert!(!image.transfer(97, 4, 4, 4));
    assert!(!image.transfer(97, 4, 4, u32::MAX));
    assert!(image.barrier(0, 0, COPY_DEST, 0x80).is_ok());
    assert!(image.barrier(0, u32::MAX, COPY_DEST, 0x80).is_ok());
    image.desc[7] = 0x10001;
    assert!(image.check_sample(3, 98, true).is_ok());
    assert!(image.barrier(0, 0, COPY_DEST, RENDER_TARGET).is_err());
    assert!(image.barrier(0, 0, COPY_DEST, UAV).is_err());
    image.state = 0x80;
    for view in [98, 99] {
        assert!(image.check_sample(3, view, true).is_ok());
        assert!(image.check_sample(4, view, true).is_err());
        assert!(image.check_sample(3, view, false).is_ok());
    }
    assert!(image.check_sample(3, 97, true).is_err());
    image.desc[8] = 98;
    assert!(image.check_sample(3, 99, true).is_err());
    image.desc[12] = DENY_SRV;
    assert!(image.check_sample(3, 98, true).is_err());
    assert_eq!(layout::transfer_len(60, 1024, 508, 1024), Some(520192));
    assert_eq!(layout::transfer_len(49, 7, 5, 256), Some(1038));
    assert_eq!(layout::transfer_len(35, 32, 32, 256), Some(8064));
    assert!(accepts(33, 34) && accepts(33, 35) && accepts(35, 35));
    assert!(!accepts(33, 33) && !accepts(34, 35) && !accepts(35, 34));
    assert_eq!(layout::transfer_len(70, 7, 5, 256), Some(272));
    assert_eq!(layout::transfer_len(79, 5, 8, 256), Some(272));
    assert_eq!(layout::transfer_len(94, 3, 3, 256), Some(16));
    assert_eq!(layout::transfer_len(97, 1, 1, 256), Some(16));
    assert_eq!(layout::transfer_len(98, 13, 7, 256), Some(320));
    assert_eq!(layout::transfer_len(99, 16, 8, 256), Some(320));
    assert_eq!(layout::transfer_len(97, 1284, 724, 5120), None);
    assert_eq!(
        layout::transfer_len(97, 1284, 724, 5376),
        Some(180 * 5376 + 5136)
    );
    assert_eq!(layout::transfer_len(28, 16, 8, 256), Some(1856));
}

#[test]
fn float_volumes_keep_their_own_sample_and_storage_limits() {
    for (format, bit, bytes) in [
        (26, 4, 4),
        (34, 6, 4),
        (54, 8, 2),
        (10, 10, 8),
        (41, 12, 4),
        (16, 14, 8),
        (2, 16, 16),
    ] {
        let mut image = test_texture(ALLOW_UAV, UAV);
        image.desc = [4, 0, 0, 0, 256, 0, 144, 0x10040, format, 1, 0, 0, ALLOW_UAV];
        assert_eq!(
            layout::allocation(&image.desc),
            Some((256 * 144 * 64 * bytes, 65536))
        );
        assert_eq!(volume_family(format, 256, 144, 0x10040, 0), Some(1 << bit));
        assert_eq!(
            volume_family(format, 256, 144, 0x10040, ALLOW_UAV),
            Some(2 << bit)
        );
        assert_eq!(
            volume_family(format, 256, 144, 0x10040, ALLOW_UAV | ALLOW_RTV),
            None
        );
        assert!(image.check_clear_target(format).is_ok());
        assert!(image.check_storage(3, format).is_err());
        assert!(image.transition(UAV, COPY_SOURCE | 0xc0));
        assert!(image.check_sample(3, format, true).is_ok());
        assert!(image.transfer(format, 256, 144, 0));
    }
    for invalid in [1, 9, 15, 33, 35, 39, 53, 56] {
        assert_eq!(volume_family(invalid, 256, 144, 0x10040, ALLOW_UAV), None);
    }
}

#[test]
fn packed_hdr_volume_checks_usage_size_and_states() {
    let mut image = test_texture(ALLOW_UAV, UAV);
    image.desc = [4, 0, 0, 0, 256, 0, 144, 0x10040, 26, 1, 0, 0, ALLOW_UAV];
    assert_eq!(layout::allocation(&image.desc), Some((9437184, 65536)));
    for flags in [0, DENY_SRV] {
        assert_eq!(volume_family(26, 256, 144, 0x10040, flags), Some(16));
    }
    assert_eq!(volume_family(26, 256, 144, 0x10040, ALLOW_UAV), Some(32));
    for extra in [ALLOW_RTV, ALLOW_DEPTH, DENY_SRV, SIMULTANEOUS] {
        assert_eq!(
            volume_family(26, 256, 144, 0x10040, ALLOW_UAV | extra),
            None
        );
    }
    for (w, h, levels) in [
        (0, 1, 0x10001),
        (2049, 1, 0x10001),
        (1, 1, 0x10801),
        (256, 144, 0x20040),
        (2048, 2048, 0x10005),
    ] {
        assert_eq!(volume_family(26, w, h, levels, ALLOW_UAV), None);
    }
    assert!(image.check_clear_target(26).is_ok());
    assert!(image.check_clear_target(10).is_err());
    assert!(image.check_storage(3, 26).is_err());
    assert!(image.check_sample(3, 26, true).is_ok());
    assert!(image.transition(UAV, COPY_SOURCE | 0xc0));
    assert!(image.access(COPY_SOURCE));
    assert!(image.check_clear_target(26).is_ok());
    assert!(image.check_sample(3, 26, true).is_ok());
    assert!(image.check_sample(3, 61, true).is_err());
    assert!(image.transfer(26, 256, 144, 0));
    assert!(!image.transfer(26, 256, 144, 1));
}

#[cfg(feature = "lab")]
#[test]
fn packed_hdr_volume_uav_normalizes_the_selected_depth_range() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let ptr = img.gs + 0x800;
    let mut image = test_texture(ALLOW_UAV, UAV);
    image.desc = [4, 0, 0, 0, 17, 0, 9, 0x10005, 26, 1, 0, 0, ALLOW_UAV];
    let mut expected = [0u8; 64];
    image.shader_descriptor(std::ptr::null_mut(), &img, 0, true, &mut expected)?;
    let mut encode = |view: [u32; 5]| {
        for (i, v) in view.into_iter().enumerate() {
            put32(&mut img, ptr + (i * 4) as u64, v)?;
        }
        let mut buf = [0u8; 64];
        image.shader_descriptor(std::ptr::null_mut(), &img, ptr, true, &mut buf)?;
        Ok::<_, String>(buf)
    };
    assert_eq!(encode([26, 8, 0, 0, 5])?, expected);
    let partial = encode([26, 8, 0, 1, 4])?;
    assert_eq!(partial, encode([26, 8, 0, 1, u32::MAX])?);
    assert_ne!(partial, expected);
    assert_eq!(encode([26, 8, 0, 0, u32::MAX])?, expected);
    for view in [
        [26, 8, 0, 0, 0],
        [26, 8, 0, 1, 5],
        [26, 8, 0, 0, 6],
        [61, 8, 0, 0, 5],
        [26, 8, 1, 0, 5],
        [26, 4, 0, 0, 5],
    ] {
        assert!(encode(view).is_err());
    }
    Ok(())
}

#[test]
fn r8_volume_requires_typed_3d_views_and_a_complete_footprint() {
    for format in [60, 61] {
        let mut image = test_texture(0, 0);
        image.desc = [4, 0, 0, 0, 64, 0, 64, 0x10040, format, 1, 0, 0, 0];
        assert_eq!(volume_family(format, 64, 64, 0x10040, 0), Some(4));
        assert_eq!(volume_family(format, 64, 64, 0x10040, DENY_SRV), Some(4));
        assert_eq!(volume_family(format, 64, 64, 0x10040, ALLOW_UAV), Some(8));
        assert_eq!(volume_family(format, 64, 64, 0x20040, 0), None);
        assert!(image.matches_binding(8, u32::MAX - 1));
        assert!(!image.matches_binding(4, 1));
        assert!(image.check_sample(3, 61, true).is_ok());
        assert!(image.check_sample(3, 60, true).is_err());
        assert!(image.check_sample(3, 62, true).is_err());
        assert!(image.transfer(61, 64, 64, 0));
        assert!(image.transfer(60, 64, 64, 0));
        assert!(image.transfer(62, 64, 64, 0));
        assert!(!image.transfer(56, 64, 64, 0));
        assert!(!image.transfer(61, 64, 64, 1));
        assert_eq!(
            layout::transfer_len_3d(format, 64, 64, 64, 256),
            Some(4095 * 256 + 64)
        );
        assert_eq!(layout::transfer_len_3d(format, 64, 64, 64, 63), None);
    }
    assert_eq!(volume_family(62, 64, 64, 0x10040, 0), None);
}

#[test]
fn storage_capable_r8_volume_preserves_copy_and_sample_state_checks() {
    for format in [60, 61] {
        let mut image = test_texture(ALLOW_UAV, UAV);
        image.desc = [4, 0, 0, 0, 64, 0, 64, 0x10040, format, 1, 0, 0, ALLOW_UAV];
        assert!(image.transfer(61, 64, 64, 0));
        assert!(image.check_storage(3, 61).is_err());
        assert!(image.check_storage(3, RGBA8).is_err());
        assert!(image.access(COPY_DEST));
        assert!(image.check_sample(3, 61, true).is_ok());
        assert!(image.barrier(0, 0, UAV, COPY_DEST).is_ok());
        assert!(image.transition(UAV, COPY_DEST));
        assert!(image.access(COPY_DEST));
        assert!(image.transition(COPY_DEST, COPY_SOURCE | 0xc0));
        assert!(image.access(COPY_SOURCE));
        assert!(image.check_sample(3, 61, true).is_ok());
        assert!(image.check_sample(3, 61, false).is_ok());
        assert!(image.check_sample(3, 60, false).is_err());
        assert!(image.transition(COPY_SOURCE | 0xc0, UAV));
        assert!(image.access(COPY_SOURCE));
    }
    for format in [27, 28, 29, 62, 87, 90, 91] {
        assert_eq!(volume_family(format, 64, 64, 0x10040, ALLOW_UAV), None);
    }
    for extra in [ALLOW_RTV, ALLOW_DEPTH, DENY_SRV, SIMULTANEOUS] {
        assert_eq!(volume_family(61, 64, 64, 0x10040, ALLOW_UAV | extra), None);
    }
    assert_eq!(volume_family(61, 64, 64, 0x20040, ALLOW_UAV), None);
}

#[cfg(feature = "lab")]
#[test]
fn r8_volume_uav_descriptor_bounds_depth_slices_and_requires_a_typed_view() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let ptr = img.gs + 0x800;
    let mut image = test_texture(ALLOW_UAV, UAV);
    image.desc = [4, 0, 0, 0, 64, 0, 64, 0x10040, 61, 1, 0, 0, ALLOW_UAV];
    let mut encoded = [0u8; 64];
    let mut encode = |image: &Surface, view: Option<[u32; 5]>| {
        let address = if let Some(view) = view {
            for (i, v) in view.into_iter().enumerate() {
                put32(&mut img, ptr + (i * 4) as u64, v)?;
            }
            ptr
        } else {
            0
        };
        image.shader_descriptor(std::ptr::null_mut(), &img, address, true, &mut encoded)?;
        Ok::<[u32; 16], String>(std::array::from_fn(|i| {
            u32::from_le_bytes(encoded[i * 4..i * 4 + 4].try_into().unwrap())
        }))
    };
    let full = [61, 8, 0, 0, 64];
    let words = encode(&image, None)?;
    assert_eq!(&words[..9], &[2, 0, 1, 0, 61, 8, 0, 0, 64]);
    assert_eq!(&words[14..], &[3, 0]);
    assert_eq!(encode(&image, Some(full))?, words);
    assert!(encode(&image, Some([61, 8, 0, 0, u32::MAX])).is_ok());
    for (index, value) in [
        (0, 60),
        (0, 62),
        (1, 4),
        (2, 1),
        (3, 1),
        (4, 0),
        (3, u32::MAX),
        (4, 65),
    ] {
        let mut invalid = full;
        invalid[index] = value;
        assert!(encode(&image, Some(invalid)).is_err());
    }
    image.desc[8] = 60;
    assert!(encode(&image, None).is_err());
    assert_eq!(encode(&image, Some(full))?, words);
    image.desc[12] = 0;
    assert!(encode(&image, Some(full)).is_err());
    Ok(())
}

#[test]
fn single_mip_volume_bounds_and_srv_dimension() {
    for format in [87, 90, 91] {
        assert_eq!(volume_family(format, 32, 32, 0x10020, 0), Some(2));
    }
    assert_eq!(volume_family(27, 1, 1, 0x10001, DENY_SRV), Some(1));
    for levels in [0, 0x10000, 0x10801, 0x20001] {
        assert_eq!(volume_family(90, 32, 32, levels, 0), None);
    }
    assert_eq!(volume_family(90, 2048, 2048, 0x10005, 0), None);
    assert_eq!(volume_family(90, 32, 32, 0x10020, ALLOW_RTV), None);
    assert_eq!(volume_family(40, 32, 32, 0x10020, 0), None);
    let mut srv = [87, 8, 5768, 0, 0, 1, 0, 0, 0, 0];
    let valid_srv_dimension = |dim, view| {
        let mut surface = test_texture(0, 0);
        surface.desc[0] = dim;
        surface.desc[8] = 87;
        surface.shader_range(&view, false).is_some()
    };
    assert!(valid_srv_dimension(4, srv));
    assert!(!valid_srv_dimension(3, srv));
    srv[1] = 4;
    assert!(valid_srv_dimension(3, srv));
    assert!(!valid_srv_dimension(4, srv));
    assert_eq!(layout::transfer_len_3d(90, 32, 32, 32, 256), Some(262016));
    assert_eq!(layout::transfer_len_3d(90, 32, 32, 32, 127), None);
    assert_eq!(layout::transfer_len_3d(90, 32, 32, 0, 256), None);
    assert_eq!(layout::transfer_len_3d(90, 32, 32, u32::MAX, 256), None);
}

#[test]
fn complete_copy_boxes_follow_the_selected_subresource() {
    let full = CopyRegion {
        dst: [0; 3],
        bounds: Some([0, 0, 0, 8, 8, 1]),
    };
    let mut a = test_texture(0, COPY_SOURCE);
    a.desc = [3, 0, 4096, 0, 256, 0, 256, 0x60066, 95, 1, 0, 0, 0];
    let mut b = test_texture(0, COPY_DEST);
    b.desc = a.desc;
    b.key = Reference {
        handle: 2,
        serial: 4,
    };
    assert!(a.copy_into(611, &b, 5, full).is_ok());
    assert!(
        a.copy_into(
            5,
            &b,
            611,
            CopyRegion {
                bounds: None,
                ..full
            }
        )
        .is_ok()
    );
    assert!(
        a.copy_into(
            5,
            &b,
            611,
            CopyRegion {
                dst: [1, 0, 0],
                ..full
            }
        )
        .is_err()
    );
    for idx in 0..6 {
        let mut region = full;
        region.bounds.as_mut().unwrap()[idx] ^= 1;
        assert!(a.copy_into(5, &b, 611, region).is_err());
    }
    for (from, to) in [(612, 5), (5, 612), (5, 4), (4, 5), (0, 0)] {
        assert!(a.copy_into(from, &b, to, full).is_err());
    }
    assert!(a.copy_into(5, &a, 5, full).is_err());
    b.desc[8] = 94;
    assert!(a.copy_into(5, &b, 5, full).is_ok());
    b.desc[8] = 98;
    assert!(a.copy_into(5, &b, 5, full).is_err());
    b.desc = a.desc;
    b.desc[9] = 4;
    assert!(a.copy_into(5, &b, 5, full).is_err());
    b.desc[9] = 1;
    b.desc[8] = 40;
    a.desc[8] = 40;
    assert!(a.copy_into(5, &b, 5, full).is_ok());
    a.desc = [4, 0, 0, 0, 8, 0, 8, 0x10008, 61, 1, 0, 0, 0];
    b.desc = a.desc;
    assert!(a.copy_into(0, &b, 0, full).is_err());
    assert!(
        a.copy_into(
            0,
            &b,
            0,
            CopyRegion {
                bounds: Some([0, 0, 0, 8, 8, 8]),
                ..full
            }
        )
        .is_ok()
    );
}

#[cfg(all(feature = "lab", test))]
#[test]
fn copy_images_check_lifetimes_states_and_promotion_before_writing() -> Result<()> {
    let mut a = test_texture(0, COPY_SOURCE | 0x80);
    let mut b = test_texture(0, 0);
    b.key = Reference {
        handle: 2,
        serial: 4,
    };
    a.snapshot = Some(Box::new(lab::Snapshot::new(1472, 960, 60, 0, 1)));
    b.snapshot = Some(Box::new(lab::Snapshot::new(1472, 960, 60, 0, 1)));
    let Command::Surface(op) = a.copy_into(
        0,
        &b,
        0,
        CopyRegion {
            dst: [0; 3],
            bounds: None,
        },
    )?
    else {
        unreachable!()
    };
    let mut images = Surfaces::from_iter([(1, a), (2, b)]);
    op.copy_images(None, &mut images)?;
    assert_eq!(images[&2].promoted.get(), Some(COPY_DEST));
    images.get_mut(&2).unwrap().state = COPY_SOURCE;
    images.get_mut(&1).unwrap().state = COPY_DEST;
    op.copy_images(None, &mut images)?;
    images.get_mut(&1).unwrap().key.serial += 1;
    assert!(
        op.copy_images(None, &mut images)
            .unwrap_err()
            .contains("expired")
    );
    Ok(())
}

#[test]
fn floating_target_arrays_validate_shapes_uav_ranges_and_states() {
    for (format, bytes) in [(RGBA32_FLOAT, 16u64), (10, 8)] {
        let desc = [3, 0, 0, 0, 256, 0, 256, 0x1000d, format, 1, 0, 0, 5];
        assert_eq!(
            layout::allocation(&desc),
            Some((256 * 256 * 13 * bytes, 65536))
        );
        let view = [format, 5, 0, 2, 11, 0, 0, 0, 0, 0];
        for (slot, value, ok) in [
            (0, 4, false),
            (7, 0x10001, false),
            (7, 0x10801, false),
            (7, 0x2000d, true),
            (8, 4, false),
            (9, 4, false),
            (12, 4, true),
        ] {
            let mut other = desc;
            other[slot] = value;
            assert_eq!(storage_texture_uav(&other, view), ok);
        }
        assert!(storage_texture_uav(&desc, view));
        for (slot, value) in [
            (0, 4),
            (1, 4),
            (2, 1),
            (3, 13),
            (3, u32::MAX),
            (4, 0),
            (4, 12),
            (5, 1),
        ] {
            let mut bad = view;
            bad[slot] = value;
            assert!(!storage_texture_uav(&desc, bad));
        }
        let mut all = view;
        all[4] = u32::MAX;
        assert!(storage_texture_uav(&desc, all));
        let mut s = test_texture(5, RENDER_TARGET);
        s.desc = desc;
        s.desc[7] = 0x10001;
        s.layers = 13;
        assert!(s.check_clear_target(format).is_ok());
        assert!(s.transition(RENDER_TARGET, UAV));
        assert!(s.check_clear_target(format).is_ok());
        assert!(s.check_clear_target(RGBA8).is_err());
        assert!(s.check_storage(s.key.serial, format).is_err());
        assert!(s.layer_handle(13).is_err());
    }
}

#[test]
fn layered_rtv_clear_ranges_cannot_be_bound_for_single_slice_draws() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut s = test_texture(5, RENDER_TARGET);
    s.layers = 13;
    s.desc[8] = RGBA32_FLOAT;
    let p = img.stack - 128;
    img.put64(p, s.key.handle)?;
    img.put64(p + 8, s.key.serial)?;
    swap::write(&mut img, p + 16, &[RGBA32_FLOAT, 3, 10])?;
    assert_eq!(
        s.color_descriptor(batch_args::View::load(&img, p)?)?,
        (RGBA32_FLOAT, 3..13)
    );
    assert!(s.rtv_format(&img, p).is_err());
    for (first, n) in [(0, 0), (3, 11), (13, 1), (1, u32::MAX), (u32::MAX, 1)] {
        swap::write(&mut img, p + 20, &[first, n])?;
        assert!(
            s.color_descriptor(batch_args::View::load(&img, p)?)
                .is_err()
        );
    }
    swap::write(&mut img, p + 20, &[0, 1])?;
    assert_eq!(s.rtv_format(&img, p)?, RGBA32_FLOAT);
    img.put64(p + 8, s.key.serial + 1)?;
    assert!(
        s.color_descriptor(batch_args::View::load(&img, p)?)
            .is_err()
    );
    Ok(())
}

pub(super) struct ClearRects {
    pub(super) target: Option<Reference>,
    pub(super) format: u32,
    pub(super) flags: u32,
    pub(super) value: [f32; 4],
    pub(super) rects: std::sync::Arc<[[u32; 4]]>,
}

impl ClearRects {
    pub(super) fn read(
        image: &Image,
        count: u32,
        stack: u64,
    ) -> Result<std::sync::Arc<[[u32; 4]]>> {
        if count == 0 {
            return Ok(Default::default());
        }
        let ptr = image.read64(stack)?;
        image.offset(ptr, count as usize * 16)?;
        let mut rects = Vec::with_capacity(count as usize);
        for i in 0..count {
            rects.push(words(image, ptr + u64::from(i) * 16)?);
        }
        Ok(rects.into())
    }

    pub(super) fn execute(
        &self,
        raw: *mut c_void,
        surfaces: &Surfaces,
        state: u32,
        next: Option<&Command>,
    ) -> Result<()> {
        unsafe extern "C" {
            fn black_clear_rects12(
                raw: *mut c_void,
                surface: *mut c_void,
                format: u32,
                flags: u32,
                value: *const f32,
                rects: *const u32,
                count: u32,
            ) -> i32;
        }
        let target = if let Some(key) = self.target {
            let expected = if self.flags == 0 {
                RENDER_TARGET
            } else {
                DEPTH_WRITE
            };
            let s = surfaces
                .get(&key.handle)
                .filter(|s| s.key == key && s.state == expected)
                .ok_or("expired D3D12 rectangular clear or invalid state")?;
            // A rectangle opens a pass of its own. If the next barrier makes
            // the previous color readable, settle its layout here so the
            // first draw can stay in that pass. The guest barrier still
            // validates the transition and publishes the image in order.
            if self.flags == 0
                && let Some(Command::Surface(Operation {
                    key: from,
                    action: Action::Transition(RENDER_TARGET, 0x40 | 0x80 | 0xc0),
                })) = next
                && from.handle != key.handle
                && crate::trial::on(crate::trial::BEFORE_RECTS)
                && let Some(prev) = surfaces.get(&from.handle)
                && prev.key == *from
                && prev.state == RENDER_TARGET
                && s.desc[7] == 0x10001
                && prev.desc[7] == 0x10001
                && prev.raw != s.raw
            {
                vk(
                    unsafe { black_surface_read12(raw, prev.raw, 1, 1) },
                    "prepare color before rectangle clear",
                )?;
            }
            #[cfg(feature = "lab")]
            if let Some(snapshot) = &s.snapshot {
                snapshot.invalidate();
            }
            s.raw
        } else if state == RENDER_TARGET {
            std::ptr::null_mut()
        } else {
            return Err("D3D12 back buffer clear state".into());
        };
        vk(
            unsafe {
                black_clear_rects12(
                    raw,
                    target,
                    self.format,
                    self.flags,
                    self.value.as_ptr(),
                    self.rects.as_ptr().cast(),
                    self.rects.len() as u32,
                )
            },
            "clear attachment rectangles",
        )
    }
}
