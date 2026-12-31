use super::*;

const LEVEL_11: u32 = 0xb000;
const LEVEL_12: u32 = 0xc000;
const UNSUPPORTED: u64 = 0x887a0004;
const INVALID: u64 = 0x80070057;
const FAIL: u64 = 0x80004005;
const R1_UNORM: u32 = 66;
const RGBA_TARGET: u64 = 1;
const UMA: u64 = 2;
const EXPERIMENTAL: u64 = 4;
const RGBA_SAMPLE: u64 = 8;
const RGBA_STORE: u64 = 16;
const BGRA_TARGET: u64 = 32;
const BGRA_SAMPLE: u64 = 64;
const RGBA_SRGB_SAMPLE: u64 = 128;
const BGRA_SRGB_SAMPLE: u64 = 256;
const D32_TARGET: u64 = 512;
const D32_SAMPLE: u64 = 1024;
const RGBA16_TARGET: u64 = 1 << 11;
const RGBA16_SAMPLE: u64 = 1 << 12;
const RGBA16_BLEND: u64 = 1 << 13;
const D32S8_TARGET: u64 = 1 << 14;
const R11_TARGET: u64 = 1 << 15;
const R11_SAMPLE: u64 = 1 << 16;
const R11_BLEND: u64 = 1 << 17;
const R11_STORAGE: u64 = 1 << 18;
const RGBA4X: u64 = 1 << 19;
const BGRA4X: u64 = 1 << 20;
const D32_4X: u64 = 1 << 21;
const R8_TARGET: u64 = 1 << 22;
const R8_SAMPLE: u64 = 1 << 23;
const R8_BLEND: u64 = 1 << 24;
const R8_STORAGE: u64 = 1 << 25;
const RGBA16_4X: u64 = 1 << 26;
const RGB10_TARGET: u64 = 1 << 27;
const RGB10_SAMPLE: u64 = 1 << 28;
const RGB10_BLEND: u64 = 1 << 29;
const RGB10_STORAGE: u64 = 1 << 30;
const R16_TARGET: u64 = 1 << 32;
const R16_SAMPLE: u64 = 1 << 33;
const R16_BLEND: u64 = 1 << 34;
const R16_STORAGE: u64 = 1 << 35;
const RG8_TARGET: u64 = 1 << 36;
const RG8_SAMPLE: u64 = 1 << 37;
const RG8_BLEND: u64 = 1 << 38;
const RG8_STORAGE: u64 = 1 << 39;
const RG16_TARGET: u64 = 1 << 40;
const RG16_SAMPLE: u64 = 1 << 41;
const RG16_BLEND: u64 = 1 << 42;
const RG16_STORAGE: u64 = 1 << 43;
const UNORM16_TARGET: u64 = 1 << 44;
const UNORM16_SAMPLE: u64 = 1 << 45;
const UNORM16_BLEND: u64 = 1 << 46;
const UNORM16_STORAGE: u64 = 1 << 47;
const UINT8_STORAGE: u64 = 1 << 48;
const UNORM16X4_TARGET: u64 = 1 << 53;
const UNORM16X4_SAMPLE: u64 = 1 << 54;
const UNORM16X4_BLEND: u64 = 1 << 55;
const UNORM16X4_STORAGE: u64 = 1 << 56;

// D3D12_FORMAT_SUPPORT1.
const BUFFER: u32 = 1;
const VERTICES: u32 = 2;
const INDICES: u32 = 4;
const TEXTURE_1D: u32 = 0x10;
const TEXTURE_2D: u32 = 0x20;
const TEXTURE_CUBE: u32 = 0x80;
const LOAD: u32 = 0x100;
const SAMPLE: u32 = 0x200;
const COMPARE: u32 = 0x400;
const MIPS: u32 = 0x1000;
const TARGET: u32 = 0x4000;
const BLEND: u32 = 0x8000;
const DEPTH: u32 = 0x1_0000;
const GATHER: u32 = 0x80_0000;
const WRITE: u32 = 0x200_0000;
const GATHER_COMPARE: u32 = 0x400_0000;
// D3D12_FORMAT_SUPPORT2. The first one is add, bitwise, compare and exchange.
const ATOMICS: u32 = 15;
const SIGNED_ATOMICS: u32 = 0x10;
const UNSIGNED_ATOMICS: u32 = 0x20;
const FETCH: u32 = 0x40;
const STORE: u32 = 0x80;

/// VkFormatFeatureFlagBits.
mod vulkan {
    pub(super) const SAMPLED: u32 = 1;
    pub(super) const STORAGE: u32 = 2;
    pub(super) const STORAGE_ATOMIC: u32 = 4;
    pub(super) const UNIFORM_TEXEL: u32 = 8;
    pub(super) const VERTEX: u32 = 0x40;
    pub(super) const COLOR: u32 = 0x80;
    pub(super) const BLEND: u32 = 0x100;
    pub(super) const DEPTH: u32 = 0x200;
    pub(super) const LINEAR: u32 = 0x1000;
}

// Low bits from black_gpu_shader_caps12. The next byte holds the subgroup
// size when both fragment and compute have the required wave operations.
const INDEXED: u32 = 1;
const INT64: u32 = 2;
const INT16: u32 = 4;
const FLUSH_TO_ZERO32: u32 = 8;
const ATOMIC_BUFFER64: u32 = 16;
const INT8: u32 = 32;
const ATOMIC_SHARED64: u32 = 64;
const DEMOTE: u32 = 128;
const RAW_BUFFER_ALIGNMENT: u32 = 1 << 16;
const FULL_HEAP_LIMITS: u32 = 1 << 17;
// Two bits for dxil_spirv::set_half. The first says that the device can
// calculate with 16 bits.
const HALF: u32 = 19;
const LOGIC: u32 = 1 << 21;
const DOTS: u32 = 1 << 22;

// Bit order matches array_storage_formats12 in native/dxgi.h.
pub(super) fn array_storage_bit(format: u32) -> u64 {
    match format {
        10 => 1 << 49,
        2..=4 => 1 << (48 + format),
        _ => 0,
    }
}

unsafe extern "C" {
    fn black_gpu_extended_colors12(raw: *mut c_void) -> u64;
    fn black_gpu_sample_formats12(raw: *mut c_void) -> u32;
    fn black_gpu_volume_formats12(raw: *mut c_void) -> u32;
    fn black_gpu_format_features12(raw: *mut c_void, format: u32, out: *mut u32);
    fn black_gpu_depth_supported12(raw: *mut c_void) -> u32;
    fn black_gpu_shader_caps12(raw: *mut c_void) -> u32;
    fn black_gpu_bounded12(raw: *mut c_void) -> u32;
    fn black_gpu_robust12(raw: *const c_void) -> i32;
    fn black_preload12(raw: *mut c_void, seed: &[u8; 32]);
}

#[derive(Clone, Default)]
pub(super) struct Caps {
    pub(super) index: u32,
    flags: u64,
    samples: u32,
    extended_colors: u64,
    volumes: u32,
    shader: u32,
    experiment: bool,
    /// What Vulkan does with images and with buffers of each DXGI format.
    formats: Arc<[[u32; 3]]>,
}

#[test]
fn mrt_needs_both_count_and_independent_masks() {
    let mut caps = Caps {
        flags: 4 << 59,
        ..Default::default()
    };
    assert!(caps.mrt(4, false));
    assert!(!caps.mrt(5, false));
    assert!(!caps.mrt(2, true));
    caps.flags |= 1 << 58;
    assert!(caps.mrt(4, true));
    assert!(!caps.mrt(5, true));
}

impl Caps {
    pub(super) fn mrt(&self, count: u32, independent: bool) -> bool {
        count <= ((self.flags >> 59) & 15) as u32 && (!independent || self.flags & (1 << 58) != 0)
    }

    pub(super) fn depth_clamp(&self) -> bool {
        self.flags & (1 << 57) != 0
    }

    pub(super) fn d32s8(&self) -> bool {
        self.flags & D32S8_TARGET != 0
    }

    pub(super) fn rgba16(&self, render: bool, sample: bool, blend: bool) -> bool {
        (!render || self.flags & RGBA16_TARGET != 0)
            && (!sample || self.flags & RGBA16_SAMPLE != 0)
            && (!blend || self.flags & RGBA16_BLEND != 0)
    }

    #[cfg(test)]
    pub(super) fn array_storage(&self, format: u32) -> bool {
        self.flags & array_storage_bit(format) != 0
    }

    // Each nibble in extended_colors mirrors target, sample, blend and storage in extra_colors12.
    fn extended(&self, format: u32) -> Option<u64> {
        let shift = match format {
            RG16_UNORM => 0,
            RGBA32_FLOAT => 4,
            R32_FLOAT => 8,
            RG32_FLOAT => 12,
            _ => return None,
        };
        Some((self.extended_colors >> shift) & 15)
    }
    pub(super) fn color_usage(&self, format: u32, flags: u32) -> bool {
        if let Some(bits) = self.extended(format) {
            return (matches!(flags, 0 | 1 | 5) || flags == 4 && format != RGBA32_FLOAT)
                && bits & 2 != 0
                && (flags & 1 == 0 || bits & 1 != 0)
                && (flags & 4 == 0 || bits & 8 != 0);
        }
        let (sample, target, storage) = match format {
            R8_UINT => return flags == 4 && self.flags & UINT8_STORAGE != 0,
            R10G10B10A2_UNORM => (RGB10_SAMPLE, RGB10_TARGET, RGB10_STORAGE),
            R11G11B10_FLOAT => (R11_SAMPLE, R11_TARGET, R11_STORAGE),
            RG8_TYPELESS | RG8_UNORM => (RG8_SAMPLE, RG8_TARGET, RG8_STORAGE),
            RG16_FLOAT => (RG16_SAMPLE, RG16_TARGET, RG16_STORAGE),
            RGBA16_UNORM => (UNORM16X4_SAMPLE, UNORM16X4_TARGET, UNORM16X4_STORAGE),
            R16_UNORM => (UNORM16_SAMPLE, UNORM16_TARGET, UNORM16_STORAGE),
            R16_TYPELESS | R16_FLOAT => (R16_SAMPLE, R16_TARGET, R16_STORAGE),
            60 | 61 => (R8_SAMPLE, R8_TARGET, R8_STORAGE),
            _ => return false,
        };
        let required = match flags {
            0 => sample,
            1 => sample | target,
            4 => sample | storage,
            5 => sample | target | storage,
            _ => return false,
        };
        self.flags & required == required
    }

    pub(super) fn color_target(&self, format: u32, blend: bool) -> bool {
        if let Some(bits) = self.extended(format) {
            return bits & 3 == 3 && (!blend || bits & 4 != 0);
        }
        let (target, blending) = match format {
            R10G10B10A2_UNORM => (RGB10_TARGET, RGB10_BLEND),
            R11G11B10_FLOAT => (R11_TARGET, R11_BLEND),
            RG8_UNORM => (RG8_TARGET, RG8_BLEND),
            RG16_FLOAT => (RG16_TARGET, RG16_BLEND),
            RGBA16_UNORM => (UNORM16X4_TARGET, UNORM16X4_BLEND),
            R16_UNORM => (UNORM16_TARGET, UNORM16_BLEND),
            R16_FLOAT => (R16_TARGET, R16_BLEND),
            61 | 65 => (R8_TARGET, R8_BLEND),
            _ => return false,
        };
        self.flags & target != 0 && (!blend || self.flags & blending != 0)
    }

    fn sample_counts(&self, format: u32) -> u32 {
        self.formats.get(format as usize).map_or(0, |f| f[2])
    }

    pub(super) fn msaa4(&self, format: u32) -> bool {
        if self.sample_counts(format) & 4 != 0 {
            return true;
        }
        let bit = match format {
            9 | 10 => RGBA16_4X,
            27 | RGBA8 => RGBA4X,
            90 | BGRA8 => BGRA4X,
            39 | 40 => D32_4X,
            _ => return false,
        };
        self.flags & bit != 0
    }

    pub(super) fn supports_volume(&self, bit: u32) -> bool {
        self.volumes & bit != 0
    }

    fn format_support(&self, format: u32) -> (u32, u32) {
        let (mut support, support2) = self.surface_support(format);
        if self.msaa4(format) && matches!(format, 10 | RGBA8 | BGRA8) {
            support |= 0x20_0000 | 0x4_0000;
        }
        if let Some((base, bit)) = surfaces::volume_format(format)
            && self.supports_volume(bit)
        {
            support |= 0x40;
            if format != base {
                support |= 0x200;
            }
        }
        let general = self.general_support(format);
        if self.sample_counts(format) & 12 != 0 && !surfaces::typeless(format) {
            if (support | general.0) & TARGET != 0 {
                support |= 0x20_0000;
                if !pipeline::integer_color(format) {
                    support |= 0x4_0000;
                }
            }
            if (support | general.0) & LOAD != 0 {
                support |= 0x40_0000;
            }
        }
        (support | general.0, support2 | general.1)
    }

    /// What resources, views and pipelines take from Vulkan for any format.
    fn general_support(&self, format: u32) -> (u32, u32) {
        let Some(&[image, buffer, _]) = self.formats.get(format as usize) else {
            return (0, 0);
        };
        let has = |bits: u32, bit: u32| bits & bit != 0;
        let depth = matches!(format, 20 | 40 | 45 | 55);
        let stencil = matches!(format, 22 | 47);
        let read_only = matches!(format, 21 | 22 | 46 | 47 | 67..=69 | 100..=102);
        let srgb = matches!(format, 29 | 72 | 75 | 78 | 91 | 93 | 99);
        let blocks = matches!(format, 70..=84 | 94..=99);
        let (mut one, mut two) = (0, 0);
        if has(image, vulkan::SAMPLED) {
            one |= TEXTURE_2D | TEXTURE_CUBE | MIPS;
            if !blocks && !depth {
                one |= TEXTURE_1D;
            }
        }
        if surfaces::typeless(format) {
            return (one, two);
        }
        if depth {
            if has(image, vulkan::DEPTH) {
                one |= DEPTH;
            }
            return (one, two);
        }
        if has(image, vulkan::SAMPLED) {
            one |= LOAD;
            if has(image, vulkan::LINEAR) && !stencil {
                one |= SAMPLE | GATHER;
                if matches!(format, 21 | R32_FLOAT | 46 | R16_UNORM) {
                    one |= COMPARE | GATHER_COMPARE;
                }
            }
        }
        if has(buffer, vulkan::UNIFORM_TEXEL) && !read_only && format != 65 {
            one |= BUFFER;
        }
        if has(buffer, vulkan::VERTEX) && !read_only && format != 65 {
            one |= VERTICES;
        }
        if matches!(format, 42 | 57) {
            one |= INDICES;
        }
        if has(image, vulkan::COLOR) && !read_only {
            one |= TARGET;
            if self.shader & LOGIC != 0 && pipeline::integer_color(format) {
                two |= 0x100;
            }
            if has(image, vulkan::BLEND) {
                one |= BLEND;
            }
        }
        if has(image, vulkan::STORAGE) && !read_only && !srgb && !matches!(format, BGRA8 | 88) {
            one |= WRITE;
            two |= STORE;
            // The formats that Direct3D 12 lets every shader read through a UAV.
            if matches!(format, 41..=43) {
                two |= FETCH;
            }
            if has(image, vulkan::STORAGE_ATOMIC) {
                two |= match format {
                    42 => ATOMICS | UNSIGNED_ATOMICS,
                    43 => ATOMICS | SIGNED_ATOMICS,
                    _ => 0,
                };
            }
        }
        (one, two)
    }

    fn surface_support(&self, format: u32) -> (u32, u32) {
        if let Some(bits) = self.extended(format)
            && bits & 2 != 0
        {
            let target = if self.color_target(format, true) {
                0xc000
            } else if self.color_target(format, false) {
                0x4000
            } else {
                0
            };
            let (view, store) = self.typed_store(format);
            return (0x220 | target | view, store);
        }
        let (target, sample) = match format {
            9 if self.flags & (RGBA16_TARGET | RGBA16_SAMPLE) != 0 => return (0x20, 0),
            10 => (RGBA16_TARGET, RGBA16_SAMPLE),
            R10G10B10A2_UNORM => (RGB10_TARGET, RGB10_SAMPLE),
            R11G11B10_FLOAT => (R11_TARGET, R11_SAMPLE),
            RG8_TYPELESS if self.flags & RG8_SAMPLE != 0 => return (0x20, 0),
            RG8_UNORM if self.flags & RG8_SAMPLE != 0 => (RG8_TARGET, RG8_SAMPLE),
            RG16_FLOAT if self.flags & RG16_SAMPLE != 0 => (RG16_TARGET, RG16_SAMPLE),
            R16_TYPELESS if self.flags & R16_SAMPLE != 0 => return (0x20, 0),
            RGBA16_UNORM => (UNORM16X4_TARGET, UNORM16X4_SAMPLE),
            R16_UNORM => (UNORM16_TARGET, UNORM16_SAMPLE),
            R16_FLOAT => (R16_TARGET, R16_SAMPLE),
            60 if self.flags & R8_SAMPLE != 0 => return (0x20, 0),
            61 if self.flags & R8_SAMPLE != 0 => (R8_TARGET, R8_SAMPLE),
            19 if self.d32s8() => return (0x20, 0),
            20 if self.d32s8() => return (0x10020, 0),
            39 if self.flags & D32_TARGET != 0 || self.color_usage(R32_FLOAT, 0) => {
                return (0x20, 0);
            }
            40 if self.flags & D32_TARGET != 0 => return (0x10020, 0),
            41 if self.flags & D32_SAMPLE != 0 => return (0x220, 0),
            RGBA8 => (RGBA_TARGET, RGBA_SAMPLE),
            BGRA8 => (BGRA_TARGET, BGRA_SAMPLE),
            29 if self.flags & RGBA_SRGB_SAMPLE != 0 => (RGBA_TARGET, RGBA_SRGB_SAMPLE),
            91 if self.flags & BGRA_SRGB_SAMPLE != 0 => (BGRA_TARGET, BGRA_SRGB_SAMPLE),
            27 if self.flags & (RGBA_TARGET | RGBA_SAMPLE) != 0 => return (0x20, 0),
            90 if self.flags & (BGRA_TARGET | BGRA_SAMPLE) != 0 => return (0x20, 0),
            _ => {
                let Some((base, bit)) = layout::sample_family(format) else {
                    return (0, 0);
                };
                return (
                    if self.samples & bit == 0 {
                        0
                    } else if base == format {
                        0x20
                    } else {
                        0x220
                    },
                    0,
                );
            }
        };
        let mut support = 0;
        if self.flags & target != 0 {
            support |= 0x20 | 0x4000;
            // Vulkan blends the formats of eight bits everywhere.
            if matches!(format, RGBA8 | 29 | BGRA8 | 91)
                || format == 10 && self.flags & RGBA16_BLEND != 0
                || self.color_target(format, true)
            {
                support |= 0x8000;
            }
        }
        if self.flags & sample != 0 {
            support |= 0x20 | 0x200;
        }
        let (view, store) = self.typed_store(format);
        if view != 0 {
            support |= 0x20;
        }
        (support | view, store)
    }

    /// A typed unordered access view, and the writes through it. Shaders declare
    /// those images without a format. Reads need a feature level that is not here.
    fn typed_store(&self, format: u32) -> (u32, u32) {
        let stores = match format {
            RGBA8 => self.flags & RGBA_STORE != 0,
            10 => self.flags & array_storage_bit(10) != 0,
            // The typeless names of these have the same storage and no views.
            RG8_TYPELESS | R16_TYPELESS | 60 | R8_UINT => false,
            _ => self.color_usage(format, 4) || self.color_usage(format, 5),
        };
        if stores { (0x0200_0000, 0x80) } else { (0, 0) }
    }

    pub(super) fn custom_heap(&self, kind: u32) -> [u32; 5] {
        let local = if self.flags & UMA != 0 { 1 } else { 2 };
        let (page, pool) = match kind {
            1 => (1, local),
            2 => (2, 1),
            3 => (3, 1),
            5 => (2, local),
            _ => (0, 0),
        };
        [4, page, pool, 1, 1]
    }

    fn permits(&self, level: u32, experiment: bool) -> bool {
        level == LEVEL_11 || (level == LEVEL_12 && experiment && self.flags & EXPERIMENTAL != 0)
    }

    fn wave_width(&self) -> u32 {
        let lanes = (self.shader >> 8) & 255;
        if self.shader & INT16 != 0 && (4..=128).contains(&lanes) {
            lanes
        } else {
            0
        }
    }

    fn shader_model(&self) -> u32 {
        // DXIL direct heaps are independent of feature-level 12's geometry
        // shader requirement. In the opt-in compiler profile validate each
        // shader's optional capabilities when creating its actual pipeline.
        if self.experiment
            && (self.flags & EXPERIMENTAL != 0
                || (self.shader & INDEXED != 0
                    && self.wave_width() != 0
                    && std::env::var("BLACK_EXPERIMENTAL_SM66").as_deref() == Ok("1")))
        {
            return 0x66;
        }
        if self.wave_width() == 0 {
            return 0x51;
        }
        // Optional features such as DXR are negotiated separately. DXIL
        // compute derivatives use subgroup quad operations. FP32 defaults
        // to flushing denormals. An explicit preserve mode is checked on
        // the shader module because not all Vulkan drivers provide it.
        if self.shader & (FLUSH_TO_ZERO32 | INDEXED) != FLUSH_TO_ZERO32 | INDEXED {
            return 0x60;
        }
        const SM66: u32 = INT64 | ATOMIC_BUFFER64 | INT8 | DEMOTE;
        if self.shader & SM66 == SM66 {
            0x66
        } else {
            0x65
        }
    }

    // The operations came with Shader Model 6.2.
    fn half(&self) -> bool {
        self.shader >> HALF & 1 != 0 && self.shader_model() >= 0x62
    }

    fn binding_tier(&self) -> u32 {
        let full = INDEXED | FULL_HEAP_LIMITS;
        if self.shader & full == full { 2 } else { 1 }
    }

    pub(super) fn check(&self, img: &mut Image, feature: u32, ptr: u64, size: u32) -> u64 {
        let Ok(p) = img.writable(ptr, size as usize) else {
            return INVALID;
        };
        let read = |off| u32::from_le_bytes(img.mem[p + off..p + off + 4].try_into().unwrap());
        let write = |img: &mut Image, off: usize, v: u32| {
            img.mem[p + off..p + off + 4].copy_from_slice(&v.to_le_bytes())
        };
        match (feature, size) {
            (0, 60) => {
                img.mem[p..p + 60].fill(0);
                write(img, 4, u32::from(self.shader & LOGIC != 0));
                // Libraries only pick their 16-bit shaders if this says 16
                // bits as well. Minimum precision itself keeps using 32.
                write(img, 8, 2 * u32::from(self.half()));
                write(img, 16, self.binding_tier());
                write(img, 36, 26);
                write(img, 56, 1);
            }
            (1, 16) | (16, 20) if read(0) == 0 => {
                img.mem[p + 4..p + size as usize].fill(0);
                write(img, 8, u32::from(self.flags & UMA != 0));
            }
            (2, 24) => {
                let count = read(0) as usize;
                if !(1..=256).contains(&count) {
                    return INVALID;
                }
                let list = u64::from_le_bytes(img.mem[p + 8..p + 16].try_into().unwrap());
                let Ok(q) = img.offset(list, 4 * count) else {
                    return INVALID;
                };
                // Experimental creation never raises the advertised feature level.
                // Lower levels count too: the answer is the best one of the list.
                let best = img.mem[q..q + 4 * count]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|entry| u32::from_le_bytes(*entry))
                    .filter(|&level| level <= LEVEL_11)
                    .max()
                    .unwrap_or(0);
                write(img, 16, best);
                if best == 0 {
                    return UNSUPPORTED;
                }
            }
            // Buffers without a view format have no format.
            (3, 12) if read(0) == 0 => {
                write(img, 4, 1);
                write(img, 8, 0);
            }
            (3, 12) if !(1..=115).contains(&read(0)) => {
                img.mem[p + 4..p + 12].fill(0);
                return FAIL;
            }
            (3, 12) => {
                let (support, support2) = self.format_support(read(0));
                write(img, 4, support);
                write(img, 8, support2);
            }
            (4, 16) if read(4) == 0 => {
                write(img, 12, 0);
                return FAIL;
            }
            (4, 16) if read(8) <= 1 => {
                // One sample is not multisampling, so it has its only quality
                // level even in the formats that Black does not have.
                let supported = match read(4) {
                    1 => read(0) <= 115 && read(0) != R1_UNORM && read(8) == 0,
                    4 => read(8) == 0 && self.msaa4(read(0)),
                    8 => read(8) == 0 && self.sample_counts(read(0)) & 8 != 0,
                    _ => false,
                };
                write(img, 12, u32::from(supported));
            }
            (6, 8) => {
                write(img, 0, 26);
                write(img, 4, 40);
            }
            (5, 8) if matches!(read(0), 19..=22 | 44..=47 | 103..=105 | 110 | 130) => {
                img.mem[p + 4] = 2
            }
            (5, 8) if matches!(read(0), 0..=115 | 191) && read(0) != R1_UNORM => img.mem[p + 4] = 1,
            (7, 4) if matches!(read(0), 0x51 | 0x60..=0x66) => {
                let highest = read(0).min(self.shader_model());
                write(img, 0, highest);
            }
            (8, 24) => {
                let lanes = self.wave_width();
                write(img, 0, u32::from(lanes != 0));
                write(img, 4, lanes);
                write(img, 8, lanes);
                // Same fallback as vkd3d-proton without vendor core counts.
                write(img, 12, lanes * 32);
                write(img, 16, 0);
                write(img, 20, u32::from(self.shader & INT64 != 0));
            }
            (12, 4) if (1..=3).contains(&read(0)) => {
                let highest = read(0).min(2);
                write(img, 0, highest);
            }
            (20, 12) => {
                let normal = matches!(read(0), 0 | 2 | 3) && matches!(read(4), 0 | 100);
                write(img, 8, u32::from(normal));
            }
            (10 | 24 | 33, 8) if read(0) == 0 => write(img, 4, 0),
            (21, 20) => {
                img.mem[p..p + 20].fill(0);
                write(img, 8, 1);
            }
            (19, 4) => write(img, 0, 7), // Single PSO, library and in-process cache.
            (34, 16) if read(0) == 0 && read(4) == 0 => {}
            (48, 40) => {
                img.mem[p..p + 40].fill(0);
                write(img, 24, 2048);
                write(img, 28, 2048);
                write(img, 32, 1_000_000);
            }
            (53, 16) => {
                img.mem[p..p + 16].fill(0);
                write(img, 4, 10);
            }
            (37, 24) => {
                img.mem[p..p + 24].fill(0);
                write(img, 12, u32::from(self.shader & ATOMIC_SHARED64 != 0));
            }
            (40, 4) => {
                const HEAP_ATOMIC64: u32 = INDEXED | ATOMIC_BUFFER64 | RAW_BUFFER_ALIGNMENT;
                write(
                    img,
                    0,
                    u32::from(self.shader & HEAP_ATOMIC64 == HEAP_ATOMIC64),
                );
            }
            (42, 24)
            | (18 | 25 | 32 | 39 | 44..=46 | 49, 8)
            | (22 | 36 | 47, 4)
            | (30, 20)
            | (27 | 41 | 43, 12) => {
                img.mem[p..p + size as usize].fill(0);
            }
            (23, 12) => {
                img.mem[p..p + 12].fill(0);
                write(img, 8, u32::from(self.half()));
            }
            _ => return INVALID,
        }
        0
    }
}

impl Graphics {
    pub(super) fn check_feature(
        &mut self,
        img: &mut Image,
        feature: u32,
        ptr: u64,
        size: u32,
    ) -> u64 {
        let seen = &mut self.feature_queries;
        if seen.len() >= 256 {
            return self.capabilities.check(img, feature, ptr, size);
        }
        // Most questions fit on the stack. Feature levels are a list, and
        // two copies of it at different addresses ask the same question.
        let mut key = [feature, size, 0, 0, 0];
        let n = match feature {
            1 | 2 | 3 | 5 | 7 | 10 | 12 | 16 | 24 | 33 => 1,
            20 | 34 => 2,
            4 => 3,
            _ => 0,
        };
        let mut len = 2;
        if n != 0
            && size >= 4 * n
            && let Ok(data) = img.bytes(ptr, (4 * n) as usize)
        {
            for word in data.as_chunks::<4>().0 {
                key[len] = u32::from_le_bytes(*word);
                len += 1;
            }
        }
        let mut levels;
        let key = if feature == 2
            && size == 24
            && (1..=256).contains(&key[2])
            && let Ok(list) = img.read64(ptr + 8)
            && let Ok(data) = img.bytes(list, key[2] as usize * 4)
        {
            levels = [0; 3 + 256];
            levels[..3].copy_from_slice(&key[..3]);
            for (dst, word) in levels[3..].iter_mut().zip(data.as_chunks::<4>().0) {
                *dst = u32::from_le_bytes(*word);
            }
            &levels[..3 + key[2] as usize]
        } else {
            &key[..len]
        };
        let hr = self.capabilities.check(img, feature, ptr, size);
        if !seen.contains(key) {
            seen.insert(key.to_vec());
            let mut answer = Vec::new();
            if hr != INVALID
                && let Ok(data) = img.bytes(ptr, size as usize)
            {
                let start = if matches!(feature, 7 | 12) {
                    0
                } else {
                    n as usize
                };
                if feature == 2 {
                    answer.push(u32::from_le_bytes(data[16..20].try_into().unwrap()));
                } else if feature == 5 {
                    answer.push(u32::from(data[4]));
                } else {
                    answer.extend(
                        data.as_chunks::<4>()
                            .0
                            .iter()
                            .skip(start)
                            .copied()
                            .map(u32::from_le_bytes),
                    );
                }
            }
            eprintln!(
                "compat D3D12 feature={feature} size={size} input={:x?} hr={hr:#x} answer={answer:x?}",
                &key[2..]
            );
        }
        hr
    }
}

#[test]
fn questions_ignore_old_answers_and_keep_the_requested_levels() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let p = img.stack - 128;
    let mut g = Graphics::default();
    for offset in [32, 48] {
        img.put64(p, 1)?;
        img.put64(p + 8, p + offset)?;
        put32(&mut img, p + offset, LEVEL_11)?;
        assert_eq!(g.check_feature(&mut img, 2, p, 24), 0);
    }
    assert_eq!(g.feature_queries.len(), 1);
    put32(&mut img, p + 48, LEVEL_12)?;
    assert_eq!(g.check_feature(&mut img, 2, p, 24), UNSUPPORTED);
    for _ in 0..2 {
        put32(&mut img, p, 3)?;
        assert_eq!(g.check_feature(&mut img, 12, p, 4), 0);
    }
    assert_eq!(g.feature_queries.len(), 3);
    for feature in 100..400 {
        assert_eq!(g.check_feature(&mut img, feature, p, 4), INVALID);
    }
    assert_eq!(g.feature_queries.len(), 256);
    Ok(())
}

impl System {
    pub(super) fn device12(
        &mut self,
        img: &mut Image,
        adapter: u64,
        level: u32,
        iid: u64,
        out: u64,
    ) -> Result<u64> {
        if out != 0 {
            img.put64(out, 0)?;
        }
        let experimental = std::env::var_os("BLACK_EXPERIMENTAL_D3D12").as_deref()
            == Some(std::ffi::OsStr::new("1"));
        if !matches!(level, LEVEL_11 | 0xb100 | LEVEL_12 | 0xc100 | 0xc200) {
            return Ok(INVALID);
        }
        if level != LEVEL_11 && (level != LEVEL_12 || !experimental) {
            return Ok(UNSUPPORTED);
        }
        // Without a place for the device this only asks if there is one, and
        // the interface does not matter.
        if out != 0 {
            let Ok(p) = img.offset(iid, 16) else {
                return Ok(INVALID);
            };
            if !Device.supports(u128::from_le_bytes(img.mem[p..p + 16].try_into().unwrap())) {
                return Ok(0x80004002);
            }
        }
        let Some((index, flags)) = self.dxgi.capabilities12(adapter)? else {
            return Ok(if adapter == 0 { UNSUPPORTED } else { INVALID });
        };
        let caps = Caps {
            index,
            flags,
            experiment: experimental,
            ..Default::default()
        };
        let g = &mut self.gpu12;
        let accepted =
            caps.permits(level, experimental) && (g.raw.is_null() || g.capabilities.index == index);
        if experimental {
            eprintln!(
                "experimental D3D12 creation request {level:#x} adapter={index} prerequisites={flags:#x} accepted={accepted} advertised=11_0"
            );
        }
        if !accepted {
            return Ok(UNSUPPORTED);
        }
        if out == 0 {
            return Ok(1);
        }
        if !g.raw.is_null() {
            let obj = &mut g.objects[Device as usize];
            obj.refs = obj
                .refs
                .checked_add(1)
                .ok_or("D3D12 device reference overflow")?;
            img.put64(out, obj.address)?;
            return Ok(0);
        }
        let mut raw = std::ptr::null_mut();
        match self.dxgi.device(adapter, &mut raw) {
            Ok(true) => {}
            Ok(false) => return Ok(INVALID),
            Err(error) => {
                unsafe { black_gpu_destroy(raw) };
                eprintln!("D3D12 creation failed: {error}");
                return Ok(UNSUPPORTED);
            }
        }
        let remote = cfg!(feature = "lab") && std::env::var_os("BLACK_LAB_DIR").is_some();
        #[cfg(target_os = "android")]
        if !remote {
            dxgi::guest_memory(raw, img);
        }
        g.raw = raw;
        g.hire_driver();
        g.capabilities = caps;
        if unsafe { black_gpu_depth_supported12(raw) } != 0 {
            g.capabilities.flags |= D32_TARGET;
        }
        g.capabilities.extended_colors = unsafe { black_gpu_extended_colors12(raw) };
        g.capabilities.samples = unsafe { black_gpu_sample_formats12(raw) };
        g.capabilities.volumes = unsafe { black_gpu_volume_formats12(raw) };
        g.capabilities.formats = (0..=115)
            .map(|format| {
                let mut out = [0; 3];
                unsafe { black_gpu_format_features12(raw, format, out.as_mut_ptr()) };
                out
            })
            .collect();
        crate::dxil_spirv::set_bounded(if remote {
            0
        } else {
            unsafe { black_gpu_bounded12(raw) }
        });
        // Nobody checks the indices of a draw that did not see the device.
        if !remote && unsafe { black_gpu_robust12(raw) } != 0 {
            g.converter.start();
            let converter = Arc::clone(&g.converter);
            g.use_spares(&converter);
        }
        if !remote && let Some(seed) = crate::dxil_spirv::cache::preload_seed() {
            unsafe { black_preload12(raw, &seed) };
        }
        if !remote && std::env::var("BLACK_DXIL").as_deref() != Ok("black") {
            g.capabilities.shader = unsafe { black_gpu_shader_caps12(raw) };
        }
        eprintln!(
            "compat D3D12 binding tier={} INDEXED={} FULL_HEAP_LIMITS={}",
            g.capabilities.binding_tier(),
            g.capabilities.shader & INDEXED != 0,
            g.capabilities.shader & FULL_HEAP_LIMITS != 0,
        );
        crate::dxil_spirv::set_half(g.capabilities.shader >> HALF & 3);
        crate::dxil_spirv::set_dots(g.capabilities.shader & DOTS != 0);
        self.create12(img, Device, iid, out)?;
        self.gpu12.equip();
        Ok(0)
    }
}

#[cfg(test)]
const STORES: (u32, u32) = (0x0200_0000, 0x80);

#[test]
fn four_sample_quality_is_per_format_without_shader_loads() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let p = img.stack - 128;
    for (flag, typed, base) in [
        (RGBA16_4X, 10, 9),
        (RGBA4X, 28, 27),
        (BGRA4X, 87, 90),
        (D32_4X, 40, 39),
    ] {
        let caps = Caps {
            flags: flag | RGBA16_TARGET | RGBA_TARGET | BGRA_TARGET | D32_TARGET,
            ..Default::default()
        };
        for format in [
            9, 10, 19, 20, 24, 26, 27, 28, 29, 39, 40, 41, 61, 87, 90, 91,
        ] {
            let enabled = format == typed || format == base;
            let support = caps.format_support(format).0;
            assert_eq!(support & 0x40_0000, 0);
            assert_eq!(support & 0x4_0000 != 0, format == typed && typed != 40);
            for (count, flags) in [(2, 0), (4, 0), (4, 1), (8, 0)] {
                put32(&mut img, p, format)?;
                put32(&mut img, p + 4, count)?;
                put32(&mut img, p + 8, flags)?;
                assert_eq!(caps.check(&mut img, 4, p, 16), 0);
                let expected = u32::from(enabled && count == 4 && flags == 0);
                assert_eq!(words::<1>(&img, p + 12)?, [expected]);
            }
        }
    }
    Ok(())
}

#[test]
fn array_storage_is_per_format_and_only_grants_its_own_typed_writes() {
    for (bit, format) in [10, 2, 3, 4].into_iter().enumerate() {
        let mut caps = Caps {
            flags: RGBA16_SAMPLE | RGBA16_TARGET,
            ..Default::default()
        };
        assert!(!caps.array_storage(format));
        caps.flags |= 1 << (49 + bit);
        for candidate in [1, 2, 3, 4, 5, 9, 10, 11] {
            assert_eq!(caps.array_storage(candidate), candidate == format);
        }
        let stores = if format == 10 { STORES } else { (0, 0) };
        assert_eq!(caps.format_support(10), (0x4220 | stores.0, stores.1));
        for view in 2..=4 {
            assert_eq!(caps.format_support(view), (0, 0));
            assert_eq!(layout::sampled_view(view), view == RGBA32_FLOAT);
        }
    }
}

#[test]
fn r8_render_targets_do_not_grant_multisampling() {
    let mut caps = Caps {
        flags: R8_SAMPLE | R8_TARGET,
        ..Default::default()
    };
    assert_eq!(caps.format_support(60), (0x20, 0));
    assert_eq!(caps.format_support(61), (0x4220, 0));
    assert!(!caps.msaa4(61));
    assert!(caps.color_target(61, false));
    assert!(!caps.color_target(61, true));
    assert!(!caps.color_target(60, false));
    assert!(caps.color_usage(60, 1));
    assert!(!caps.color_usage(61, 5));
    caps.flags |= R8_STORAGE | R8_BLEND;
    assert!(caps.color_target(61, true));
    assert_eq!(caps.format_support(60), (0x20, 0));
    assert_eq!(caps.format_support(61), (0xc220 | STORES.0, STORES.1));
    assert_eq!(caps.format_support(62), (0, 0));
    for format in [60, 61] {
        for flags in 0..=15 {
            assert_eq!(
                caps.color_usage(format, flags),
                matches!(flags, 0 | 1 | 4 | 5)
            );
        }
    }
    caps.volumes = 4;
    assert_eq!(caps.format_support(61), (0xc260 | STORES.0, STORES.1));
    assert!(!caps.supports_volume(8));
}

#[test]
fn integer_storage_is_not_a_float_attachment() {
    let mut caps = Caps::default();
    assert!(!caps.color_usage(R8_UINT, 4));
    caps.flags = UINT8_STORAGE;
    for flags in 0..=15 {
        assert_eq!(caps.color_usage(R8_UINT, flags), flags == 4);
    }
    assert!(!caps.color_target(R8_UINT, false));
    assert!(!caps.color_usage(61, 4));
    assert!(!layout::sampled_view(R8_UINT));
}

#[test]
fn color_usage_and_typed_writes_require_storage() {
    for (format, sample, target, blend, storage) in [
        (
            RG16_FLOAT,
            RG16_SAMPLE,
            RG16_TARGET,
            RG16_BLEND,
            RG16_STORAGE,
        ),
        (RG8_UNORM, RG8_SAMPLE, RG8_TARGET, RG8_BLEND, RG8_STORAGE),
        (
            R16_UNORM,
            UNORM16_SAMPLE,
            UNORM16_TARGET,
            UNORM16_BLEND,
            UNORM16_STORAGE,
        ),
        (
            RGBA16_UNORM,
            UNORM16X4_SAMPLE,
            UNORM16X4_TARGET,
            UNORM16X4_BLEND,
            UNORM16X4_STORAGE,
        ),
        (R16_FLOAT, R16_SAMPLE, R16_TARGET, R16_BLEND, R16_STORAGE),
        (
            R11G11B10_FLOAT,
            R11_SAMPLE,
            R11_TARGET,
            R11_BLEND,
            R11_STORAGE,
        ),
        (
            R10G10B10A2_UNORM,
            RGB10_SAMPLE,
            RGB10_TARGET,
            RGB10_BLEND,
            RGB10_STORAGE,
        ),
    ] {
        let mut caps = Caps::default();
        assert_eq!(caps.format_support(format), (0, 0));
        caps.flags = sample;
        assert!(caps.color_usage(format, 0));
        assert!(!caps.color_usage(format, 1));
        assert_eq!(caps.format_support(format), (0x220, 0));
        caps.flags |= target;
        assert!(caps.color_usage(format, 1));
        assert!(!caps.color_usage(format, 5));
        assert!(caps.color_target(format, false));
        assert!(!caps.color_target(format, true));
        assert_eq!(caps.format_support(format), (0x4220, 0));
        caps.flags |= storage | blend;
        assert!(caps.color_target(format, true));
        assert_eq!(caps.format_support(format), (0xc220 | STORES.0, STORES.1));
        for flags in 0..=15 {
            assert_eq!(
                caps.color_usage(format, flags),
                matches!(flags, 0 | 1 | 4 | 5)
            );
        }
        let mut img = crate::tests::vm(&[0xc3]).image;
        let p = img.stack - 512;
        img.put64(p, u64::from(format)).unwrap();
        assert_eq!(caps.check(&mut img, 5, p, 8), 0);
        assert_eq!(img.read64(p + 4).unwrap() as u8, 1);
    }
}

#[test]
fn typed_writes_are_only_for_formats_that_take_a_view() {
    let caps = Caps {
        flags: !0,
        extended_colors: !0,
        ..Default::default()
    };
    let stores = (1..=115).filter(|&f| caps.format_support(f).1 != 0);
    let stores: Vec<_> = stores.collect();
    assert_eq!(
        stores,
        [2, 10, 11, 16, 24, 26, 28, 34, 35, 41, 49, 54, 56, 61]
    );
    for format in stores {
        assert_eq!(caps.format_support(format).0 & STORES.0, STORES.0);
        assert!(surfaces::takes_storage_view(format), "{format}");
    }
}

#[test]
fn format_support_follows_vulkan_and_the_kind_of_view() {
    use vulkan::*;
    let all = |image, buffer| Caps {
        formats: vec![[image, buffer, 0]; 116].into(),
        ..Default::default()
    };
    let image = SAMPLED | LINEAR | COLOR | STORAGE | STORAGE_ATOMIC;
    let image = image | vulkan::BLEND | vulkan::DEPTH;
    let caps = all(image, UNIFORM_TEXEL | VERTEX);
    // Every view of an ordinary color, but no typed load that games must ask for.
    assert_eq!(caps.format_support(RGBA8), (0x280_d3b3, 0x80));
    assert_eq!(caps.format_support(42), (0x280_d3b7, 0xef));
    assert_eq!(caps.format_support(43).1, 0xdf);
    let compare = COMPARE | GATHER_COMPARE;
    assert_eq!(caps.format_support(R32_FLOAT).0 & compare, compare);
    // A typeless format only names the images, and a depth format its attachment.
    assert_eq!(caps.format_support(39), (0x10b0, 0));
    assert_eq!(caps.format_support(40), (0x1_10a0, 0));
    // Shaders store no sRGB. Stencil is not filtered. A8 has no buffer view.
    assert_eq!(caps.format_support(29), (0x80_d3b3, 0));
    assert_eq!(caps.format_support(47), (0x11b0, 0));
    assert_eq!(caps.format_support(65), (0x280_d3b0, 0x80));
    assert_eq!(caps.format_support(116), (0, 0));

    assert_eq!(all(SAMPLED | COLOR, 0).format_support(36), (0x51b0, 0));
    assert_eq!(Caps::default().format_support(36), (0, 0));
}

#[test]
fn extended_color_formats_need_per_format_features() {
    let mut caps = Caps::default();
    for (i, f) in [RG16_UNORM, RGBA32_FLOAT, R32_FLOAT, RG32_FLOAT]
        .into_iter()
        .enumerate()
    {
        let shift = 4 * i;
        caps.extended_colors = 1 << shift;
        assert!(!caps.color_usage(f, 1));
        assert!(!caps.color_target(f, false));
        caps.extended_colors = 2 << shift;
        assert!(caps.color_usage(f, 0));
        assert_eq!(caps.format_support(f), (0x220, 0));
        caps.extended_colors = 3 << shift;
        assert!(caps.color_target(f, false));
        assert!(!caps.color_target(f, true));
        assert!(!caps.color_usage(f, 5));
        assert_eq!(caps.format_support(f), (0x4220, 0));
        caps.extended_colors = 15 << shift;
        assert!(caps.color_target(f, true));
        assert_eq!(caps.color_usage(f, 4), f != RGBA32_FLOAT);
        assert!(caps.color_usage(f, 5));
        for usage in [2, 3, 6, 7, 8, 12, 13] {
            assert!(!caps.color_usage(f, usage));
        }
        assert_eq!(caps.format_support(f), (0xc220 | STORES.0, STORES.1));
        assert!(!caps.msaa4(f));
        for other in [
            RG16_UNORM,
            RGBA32_FLOAT,
            R32_FLOAT,
            RG32_FLOAT,
            3,
            36,
            39,
            40,
            42,
        ] {
            assert_eq!(caps.color_target(other, true), f == other);
        }
    }
    assert!(!caps.array_storage(RGBA32_FLOAT));
    assert_eq!(caps.format_support(40), (0, 0));
}

#[test]
fn rgba16_target_sampling_and_blending_follow_device_support() {
    let mut caps = Caps::default();
    assert_eq!(caps.format_support(9), (0, 0));
    assert_eq!(caps.format_support(10), (0, 0));
    caps.flags = RGBA16_SAMPLE;
    assert_eq!(caps.format_support(9), (0x20, 0));
    assert_eq!(caps.format_support(10), (0x220, 0));
    assert!(!caps.rgba16(true, false, false));
    caps.flags = RGBA16_TARGET;
    assert!(caps.rgba16(true, false, false));
    assert!(!caps.rgba16(true, true, false));
    assert_eq!(caps.format_support(10), (0x4020, 0));
    caps.flags |= RGBA16_SAMPLE;
    assert!(!caps.rgba16(true, false, true));
    assert_eq!(caps.format_support(10), (0x4220, 0));
    caps.flags |= RGBA16_BLEND;
    assert!(caps.rgba16(true, true, true));
    assert_eq!(caps.format_support(10), (0xc220, 0));
    assert_eq!(caps.format_support(11), (0, 0));
}

#[test]
fn volume_support_tracks_texture_families_and_typed_views() {
    let mut caps = Caps {
        flags: BGRA_SAMPLE | RGBA_SAMPLE,
        volumes: 1,
        ..Default::default()
    };
    assert_eq!(caps.format_support(27), (0x60, 0));
    assert_eq!(caps.format_support(28), (0x260, 0));
    assert_eq!(caps.format_support(29), (0x240, 0));
    assert_eq!(caps.format_support(87), (0x220, 0));
    assert_eq!(caps.format_support(90), (0x20, 0));
    caps.volumes = 2;
    assert_eq!(caps.format_support(87), (0x260, 0));
    assert_eq!(caps.format_support(90), (0x60, 0));
    assert_eq!(caps.format_support(91), (0x240, 0));
    assert_eq!(caps.format_support(27), (0x20, 0));
    assert_eq!(caps.format_support(40), (0, 0));
    assert_eq!(caps.format_support(61), (0, 0));
    caps.volumes = 4;
    assert!(!caps.supports_volume(8));
    caps.volumes |= 8;
    assert!(caps.supports_volume(8));
    assert_eq!(caps.format_support(60), (0x40, 0));
    assert_eq!(caps.format_support(61), (0x240, 0));
    assert_eq!(caps.format_support(62), (0, 0));
    caps.samples = 1;
    assert_eq!(caps.format_support(60), (0x60, 0));
    assert_eq!(caps.format_support(61), (0x260, 0));
    caps.volumes = 16;
    assert_eq!(caps.format_support(26), (0x240, 0));
    assert!(!caps.supports_volume(32));
    caps.volumes |= 32;
    assert!(caps.supports_volume(32));
    assert_eq!(caps.format_support(26), (0x240, 0));
    caps.volumes = 0;
    assert_eq!(caps.format_support(61), (0x220, 0));
}

#[test]
fn d32_sample_capability_is_separate_from_depth_writes() {
    let mut caps = Caps {
        flags: D32_TARGET,
        ..Default::default()
    };
    assert_eq!(caps.format_support(39), (0x20, 0));
    assert_eq!(caps.format_support(40), (0x10020, 0));
    assert_eq!(caps.format_support(41), (0, 0));
    caps.flags |= D32_SAMPLE;
    assert_eq!(caps.format_support(41), (0x220, 0));
    assert_eq!(caps.format_support(40), (0x10020, 0));
    assert_eq!(caps.format_support(20), (0, 0));
    caps.flags = D32S8_TARGET;
    assert_eq!(caps.format_support(19), (0x20, 0));
    assert_eq!(caps.format_support(20), (0x10020, 0));
    for format in [21, 22, 39, 40, 41] {
        assert_eq!(caps.format_support(format), (0, 0));
    }
    caps.extended_colors = 2 << 8;
    assert_eq!(caps.format_support(39), (0x20, 0));
    assert_eq!(caps.format_support(40), (0, 0));
    assert_eq!(caps.format_support(R32_FLOAT), (0x220, 0));
}

#[test]
fn report_only_supported_color_usages() {
    let mut caps = Caps::default();
    for format in [27, RGBA8, 29, BGRA8, 90, 91] {
        assert_eq!(caps.format_support(format), (0, 0));
    }
    caps.flags = RGBA_TARGET | BGRA_SAMPLE | RGBA_SRGB_SAMPLE;
    assert_eq!(caps.format_support(27), (0x20, 0));
    assert_eq!(caps.format_support(90), (0x20, 0));
    assert_eq!(caps.format_support(RGBA8), (0xc020, 0));
    assert_eq!(caps.format_support(BGRA8), (0x220, 0));
    assert_eq!(caps.format_support(29), (0xc220, 0));
    assert_eq!(caps.format_support(91), (0, 0));
    caps.flags |= BGRA_TARGET | BGRA_SRGB_SAMPLE | RGBA_SAMPLE | RGBA_STORE;
    assert_eq!(caps.format_support(RGBA8), (0x0200_c220, 0x80));
    assert_eq!(caps.format_support(BGRA8), (0xc220, 0));
    assert_eq!(caps.format_support(91), (0xc220, 0));
    for (index, base) in [60, 48, 70, 73, 76, 79, 82, 94, 97, 33]
        .into_iter()
        .enumerate()
    {
        let bit = 1 << index;
        caps.samples = !bit;
        assert_eq!(caps.format_support(base), (0, 0));
        assert_eq!(caps.format_support(base + 1), (0, 0));
        caps.samples = bit;
        assert_eq!(caps.format_support(base), (0x20, 0));
        assert!(!layout::sampled_view(base));
        for view in base + 1..=base + if base == 33 || base >= 70 { 2 } else { 1 } {
            assert_eq!(caps.format_support(view), (0x220, 0));
            assert!(layout::sampled_view(view));
        }
    }
}

#[test]
fn opt_in_preserves_feature_level_and_checks_shader_profile() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let p = img.stack - 512;
    for flags in [0, RGBA_TARGET, RGBA_TARGET | UMA | EXPERIMENTAL] {
        let caps = Caps {
            flags,
            ..Default::default()
        };
        assert!(caps.permits(LEVEL_11, false));
        assert!(!caps.permits(LEVEL_12, false));
        assert_eq!(caps.permits(LEVEL_12, true), flags & EXPERIMENTAL != 0);
        assert!(!caps.permits(0xc100, true));
        img.put64(p, 3).unwrap();
        img.put64(p + 8, p + 32).unwrap();
        img.put64(p + 32, 0xc000_0000_c100).unwrap();
        img.put64(p + 40, LEVEL_11 as u64).unwrap();
        assert_eq!(caps.check(&mut img, 2, p, 24), 0);
        assert_eq!(img.read64(p + 16).unwrap() as u32, LEVEL_11);
        img.put64(p, 2).unwrap();
        assert_eq!(caps.check(&mut img, 2, p, 24), UNSUPPORTED);
        assert_eq!(img.read64(p + 16).unwrap() as u32, 0);
        img.put64(p, RGBA8 as u64).unwrap();
        assert_eq!(caps.check(&mut img, 3, p, 12), 0);
        assert_eq!(
            img.read64(p + 4).unwrap(),
            if flags & RGBA_TARGET != 0 { 0xc020 } else { 0 }
        );
        assert_eq!(caps.check(&mut img, 3, p, 8), INVALID);
        assert_eq!(caps.check(&mut img, 3, 0, 12), INVALID);
        assert_eq!(caps.check(&mut img, 0, p, 60), 0);
        img.put64(p, 0x66).unwrap();
        assert_eq!(caps.check(&mut img, 7, p, 4), 0);
        assert_eq!(img.read64(p).unwrap(), 0x51);
        let test = Caps {
            experiment: true,
            ..caps
        };
        img.put64(p, 0x66).unwrap();
        assert_eq!(test.check(&mut img, 7, p, 4), 0);
        assert_eq!(
            img.read64(p).unwrap(),
            if flags & EXPERIMENTAL != 0 {
                0x66
            } else {
                0x51
            }
        );
        img.put64(p, 0x67).unwrap();
        assert_eq!(test.check(&mut img, 7, p, 4), INVALID);
    }
}

#[test]
fn shader_model_clamps_requests_and_reports_enabled_wave_ops() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let p = img.stack - 128;
    let wave = (64 << 8) | INT16;
    let full = wave | FLUSH_TO_ZERO32 | INDEXED | INT64 | INT8 | ATOMIC_BUFFER64 | DEMOTE;
    for (shader, max, lanes, tier) in [
        (0, 0x51, 0, 1),
        ((64 << 8) | INT64, 0x51, 0, 1),
        (INT16 | INT64, 0x51, 0, 1),
        (wave | INDEXED, 0x60, 64, 1),
        (wave | FLUSH_TO_ZERO32, 0x60, 64, 1),
        (wave | FLUSH_TO_ZERO32 | INDEXED | INT64, 0x65, 64, 1),
        (full & !ATOMIC_BUFFER64, 0x65, 64, 1),
        (full & !INT8, 0x65, 64, 1),
        (full & !DEMOTE, 0x65, 64, 1),
        (full, 0x66, 64, 1),
        (full | RAW_BUFFER_ALIGNMENT | ATOMIC_SHARED64, 0x66, 64, 1),
        (full | FULL_HEAP_LIMITS, 0x66, 64, 2),
        (full | FULL_HEAP_LIMITS | ATOMIC_SHARED64, 0x66, 64, 2),
        ((full | FULL_HEAP_LIMITS) & !INDEXED, 0x60, 64, 1),
    ] {
        let caps = Caps {
            shader,
            ..Default::default()
        };
        for requested in [0x51, 0x60, 0x64, 0x65, 0x66] {
            img.put64(p, requested)?;
            assert_eq!(caps.check(&mut img, 7, p, 4), 0);
            assert_eq!(img.read64(p)?, requested.min(max));
        }
        assert_eq!(caps.check(&mut img, 0, p, 60), 0);
        assert_eq!(words::<1>(&img, p + 16)?, [tier]);
        assert_eq!(caps.check(&mut img, 8, p, 20), INVALID);
        assert_eq!(caps.check(&mut img, 37, p, 24), 0);
        assert_eq!(
            words::<6>(&img, p)?,
            [0, 0, 0, u32::from(shader & ATOMIC_SHARED64 != 0), 0, 0]
        );
        assert_eq!(caps.check(&mut img, 40, p, 4), 0);
        assert_eq!(
            words::<1>(&img, p)?,
            [u32::from(shader & RAW_BUFFER_ALIGNMENT != 0)]
        );
        assert_eq!(caps.check(&mut img, 8, p, 24), 0);
        assert_eq!(
            words::<6>(&img, p)?,
            [
                u32::from(lanes > 0),
                lanes,
                lanes,
                32 * lanes,
                0,
                u32::from(shader & INT64 != 0),
            ]
        );
    }
    Ok(())
}

#[test]
fn halves_need_the_device_and_shader_model_6_2() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let p = img.stack - 128;
    let old = (64 << 8) | INT16 | FLUSH_TO_ZERO32;
    let new = old | INDEXED | INT64;
    let (half, modes) = (1 << HALF, 2 << HALF);
    for (shader, native) in [
        (0, 0),
        (half, 0),
        (old | half, 0),
        (new, 0),
        (new | half, 1),
        (new | half | modes, 1),
    ] {
        let caps = Caps {
            shader,
            ..Default::default()
        };
        assert_eq!(caps.check(&mut img, 0, p, 60), 0);
        assert_eq!(words::<1>(&img, p + 8)?, [2 * native]);
        for at in [0, 4] {
            img.put64(p + at, u64::MAX)?;
        }
        assert_eq!(caps.check(&mut img, 23, p, 12), 0);
        assert_eq!(words::<3>(&img, p)?, [0, 0, native]);
    }
    Ok(())
}

#[test]
fn query_modern_options_without_raytracing_mesh_or_variable_shading() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let p = img.stack - 128;
    let caps = Caps::default();
    for (feature, size) in [
        (27, 12),
        (30, 20),
        (32, 8),
        (37, 24),
        (39, 8),
        (40, 4),
        (41, 12),
        (42, 24),
        (43, 12),
        (44, 8),
        (45, 8),
        (46, 8),
        (47, 4),
        (49, 8),
    ] {
        let start = img.writable(p, 64)?;
        img.mem[start..start + 64].fill(0xff);
        assert_eq!(caps.check(&mut img, feature, p, size - 1), INVALID);
        assert_eq!(caps.check(&mut img, feature, p, size), 0);
        assert!(
            img.mem[start..start + size as usize]
                .iter()
                .all(|&x| x == 0)
        );
        assert_eq!(img.mem[start + size as usize], 255);
    }
    assert_eq!(caps.check(&mut img, 48, p, 40), 0);
    assert_eq!(words::<3>(&img, p + 24)?, [2048, 2048, 1_000_000]);
    assert_eq!(caps.check(&mut img, 6, p, 8), 0);
    assert_eq!(words::<2>(&img, p)?, [26, 40]);
    assert_eq!(caps.custom_heap(1), [4, 1, 2, 1, 1]);
    assert_eq!(Caps { flags: UMA, ..caps }.custom_heap(1), [4, 1, 1, 1, 1]);
    Ok(())
}

#[test]
fn repeated_level_queries_use_no_temporary_allocation() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut g = Graphics::default();
    let p = img.stack - 2048;
    img.put64(p, 256)?;
    img.put64(p + 8, p + 32)?;
    for i in 0..256 {
        put32(&mut img, p + 32 + i * 4, LEVEL_11)?;
    }
    assert_eq!(g.check_feature(&mut img, 2, p, 24), 0);
    let before = crate::native::allocations();
    assert_eq!(g.check_feature(&mut img, 2, p, 24), 0);
    assert_eq!(crate::native::allocations(), before);
    assert_eq!(g.feature_queries.len(), 1);
    Ok(())
}
