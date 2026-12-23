use super::*;

const LEVEL_11: u32 = 0xb000;
const LEVEL_12: u32 = 0xc000;
const UNSUPPORTED: u64 = 0x887a0004;
const INVALID: u64 = 0x80070057;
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
    fn black_gpu_depth_supported12(raw: *mut c_void) -> u32;
    fn black_gpu_shader_caps12(raw: *mut c_void) -> u32;
    fn black_gpu_bounded12(raw: *mut c_void) -> i32;
    fn black_gpu_robust12(raw: *const c_void) -> i32;
    fn black_preload12(raw: *mut c_void, seed: &[u8; 32]);
}

#[derive(Clone, Copy, Default)]
pub(super) struct Caps {
    pub(super) index: u32,
    flags: u64,
    samples: u32,
    extended_colors: u64,
    volumes: u32,
    shader: u32,
    experiment: bool,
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
            61 => (R8_TARGET, R8_BLEND),
            _ => return false,
        };
        self.flags & target != 0 && (!blend || self.flags & blending != 0)
    }

    pub(super) fn msaa4(&self, format: u32) -> bool {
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
        (support, support2)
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
            return (0x220 | target, 0);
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
            29 => (0, RGBA_SRGB_SAMPLE),
            91 => (0, BGRA_SRGB_SAMPLE),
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
            if format == 10 && self.flags & RGBA16_BLEND != 0 || self.color_target(format, true) {
                support |= 0x8000;
            }
        }
        if self.flags & sample != 0 {
            support |= 0x20 | 0x200;
        }
        if format == RGBA8 && self.flags & RGBA_STORE != 0 {
            // SPIR-V declares non-readable Rgba8 storage images.
            (support | 0x20 | 0x0200_0000, 0x80)
        } else {
            (support, 0)
        }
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
                let full = INDEXED | FULL_HEAP_LIMITS;
                write(img, 16, if self.shader & full == full { 2 } else { 1 });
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
                let found = img.mem[q..q + 4 * count]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|entry| u32::from_le_bytes(*entry) == LEVEL_11);
                if !found {
                    write(img, 16, 0);
                    return UNSUPPORTED;
                }
                write(img, 16, LEVEL_11);
            }
            (3, 12) if (1..=115).contains(&read(0)) => {
                let (support, support2) = self.format_support(read(0));
                write(img, 4, support);
                write(img, 8, support2);
            }
            (4, 16)
                if (1..=115).contains(&read(0))
                    && matches!(read(4), 1 | 2 | 4 | 8 | 16 | 32)
                    && read(8) <= 1 =>
            {
                let supported = read(8) == 0
                    && match read(4) {
                        1 => self.format_support(read(0)).0 != 0,
                        4 => self.msaa4(read(0)),
                        _ => false,
                    };
                write(img, 12, u32::from(supported));
            }
            (6, 8) => {
                write(img, 0, 26);
                write(img, 4, 40);
            }
            (5, 8) if matches!(read(0), 19..=22 | 44..=47 | 103..=105 | 130) => img.mem[p + 4] = 2,
            (5, 8) if matches!(read(0), 1..=115 | 191) => img.mem[p + 4] = 1,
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
            | (23 | 27 | 41 | 43, 12) => {
                img.mem[p..p + size as usize].fill(0);
            }
            _ => return INVALID,
        }
        0
    }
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
        if level != LEVEL_11 && (level != LEVEL_12 || !experimental) {
            return Ok(UNSUPPORTED);
        }
        let Ok(p) = img.offset(iid, 16) else {
            return Ok(INVALID);
        };
        if !Device.supports(u128::from_le_bytes(img.mem[p..p + 16].try_into().unwrap())) {
            return Ok(0x80004002);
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
        g.raw = raw;
        g.capabilities = caps;
        if unsafe { black_gpu_depth_supported12(raw) } != 0 {
            g.capabilities.flags |= D32_TARGET;
        }
        g.capabilities.extended_colors = unsafe { black_gpu_extended_colors12(raw) };
        g.capabilities.samples = unsafe { black_gpu_sample_formats12(raw) };
        g.capabilities.volumes = unsafe { black_gpu_volume_formats12(raw) };
        let remote = cfg!(feature = "lab") && std::env::var_os("BLACK_LAB_DIR").is_some();
        crate::dxil_spirv::set_bounded(!remote && unsafe { black_gpu_bounded12(raw) } != 0);
        // Nobody checks the indices of a draw that did not see the device.
        if !remote && unsafe { black_gpu_robust12(raw) } != 0 {
            g.converter.start();
        }
        if !remote && let Some(seed) = crate::dxil_spirv::cache::preload_seed() {
            unsafe { black_preload12(raw, &seed) };
        }
        if !remote && std::env::var("BLACK_DXIL").as_deref() != Ok("black") {
            g.capabilities.shader = unsafe { black_gpu_shader_caps12(raw) };
        }
        self.create12(img, Device, iid, out)?;
        self.gpu12.equip();
        Ok(0)
    }
}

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
fn array_storage_is_per_format_and_does_not_grant_typed_uav_shader_access() {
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
        assert_eq!(caps.format_support(10), (0x4220, 0));
        for view in 2..=4 {
            assert_eq!(caps.format_support(view), (0, 0));
            assert_eq!(layout::sampled_view(view), view == RGBA32_FLOAT);
        }
    }
}

#[test]
fn r8_render_targets_do_not_grant_shader_writes_or_multisampling() {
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
    assert_eq!(caps.format_support(61), (0xc220, 0));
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
    assert_eq!(caps.format_support(61), (0xc260, 0));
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
fn color_usage_requires_storage_but_does_not_advertise_shader_writes() {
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
        assert_eq!(caps.format_support(format), (0xc220, 0));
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
        assert_eq!(caps.format_support(f), (0xc220, 0));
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
    assert_eq!(caps.format_support(RGBA8), (0x4020, 0));
    assert_eq!(caps.format_support(BGRA8), (0x220, 0));
    assert_eq!(caps.format_support(29), (0x220, 0));
    assert_eq!(caps.format_support(91), (0, 0));
    caps.flags |= BGRA_TARGET | BGRA_SRGB_SAMPLE | RGBA_SAMPLE | RGBA_STORE;
    assert_eq!(caps.format_support(RGBA8), (0x0200_4220, 0x80));
    assert_eq!(caps.format_support(BGRA8), (0x4220, 0));
    assert_eq!(caps.format_support(91), (0x220, 0));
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
            if flags & RGBA_TARGET != 0 { 0x4020 } else { 0 }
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
