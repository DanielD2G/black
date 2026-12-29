//! The DXIL compiler accepts DXC containers from trusted local executables.

// Standalone rustc probes intentionally measure the compiler without the disk cache.
#[cfg(any(black_mac_vulkan, target_os = "android"))]
#[path = "shader_cache.rs"]
pub(crate) mod cache;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct Binding {
    pub stage: u32,
    /// SRV, UAV, CBV, sampler or UAV counter, in that order.
    pub kind: u32,
    pub space: u32,
    pub reg: u32,
    pub binding: u32,
    /// Number of descriptors, or u32::MAX for an unbounded range.
    pub count: u32,
    /// One for direct SM 6.6 descriptor heap indexing.
    pub heap: u32,
    /// Vulkan VkDescriptorType.
    pub descriptor: u32,
    /// Element bytes for structured SRVs and UAVs with a fixed register, and
    /// the bytes that a constant buffer declares. Zero if unknown.
    pub stride: u32,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct Shader {
    pub words: Vec<u32>,
    pub bindings: Vec<Binding>,
    /// Common RWTexture2D store width, or zero for unknown or mixed widths.
    pub uav_components: u32,
}

static BOUNDED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The descriptors that the device bounds, so shaders need no guards for them.
/// The bits are those of `black_dxil_bounds`.
pub(crate) fn set_bounded(_bounded: u32) {
    #[cfg(black_tessellation)]
    {
        unsafe extern "C" {
            fn black_dxil_bounded(bounded: i32);
        }
        unsafe { black_dxil_bounded(_bounded as i32) };
        BOUNDED.store(_bounded, std::sync::atomic::Ordering::Relaxed);
    }
}

pub(crate) fn bounds() -> u32 {
    BOUNDED.load(std::sync::atomic::Ordering::Relaxed)
}

static DOTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The device has instructions for products of four packed bytes.
pub(crate) fn set_dots(_dots: bool) {
    #[cfg(black_tessellation)]
    {
        unsafe extern "C" {
            fn black_dxil_dots(packed: i32);
        }
        unsafe { black_dxil_dots(_dots.into()) };
        DOTS.store(_dots, std::sync::atomic::Ordering::Relaxed);
    }
}

pub(crate) fn dots() -> bool {
    DOTS.load(std::sync::atomic::Ordering::Relaxed)
}

static HALF: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// What a shader with 16-bit numbers of its own asks from the device, as in
/// `black_dxil_half_controls`. Zero if the device does not run them.
pub(crate) fn set_half(_controls: u32) {
    #[cfg(black_tessellation)]
    {
        unsafe extern "C" {
            fn black_dxil_half(controls: i32);
        }
        unsafe { black_dxil_half(_controls as i32) };
        HALF.store(_controls, std::sync::atomic::Ordering::Relaxed);
    }
}

pub(crate) fn half() -> u32 {
    HALF.load(std::sync::atomic::Ordering::Relaxed)
}

/// `BLACK_SHARED_STRAIGHT12=0` branches around every access to a groupshared
/// array. Otherwise the converter only does it where nothing else is as safe.
pub(crate) fn straight() -> bool {
    static STRAIGHT: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var("BLACK_SHARED_STRAIGHT12").as_deref() != Ok("0"));
    *STRAIGHT
}

/// `BLACK_INDEX_LIMIT12=0` checks every offset into a structured buffer for
/// overflow. Otherwise its index is limited once for all the fields.
pub(crate) fn minimum() -> bool {
    static MINIMUM: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var("BLACK_INDEX_LIMIT12").as_deref() != Ok("0"));
    *MINIMUM
}

/// Comes with each frame that the program shows.
pub(crate) fn frame() {
    #[cfg(any(black_mac_vulkan, target_os = "android"))]
    cache::frame();
}

pub fn compile(code: &[u8], stage: u32) -> Result<Shader, i32> {
    compile_inner(code, stage, false)
}

/// Requires shaderStorageImageReadWithoutFormat or specialization before pipeline creation.
pub fn compile_typed_uav(code: &[u8], stage: u32) -> Result<Shader, i32> {
    compile_inner(code, stage, true)
}

#[cfg(black_tessellation)]
fn compile_inner(code: &[u8], stage: u32, typed: bool) -> Result<Shader, i32> {
    #[cfg(any(black_mac_vulkan, target_os = "android"))]
    if let Some(dir) = cache::directory() {
        return cache::translate(dir, code, stage, typed);
    }
    compile_uncached(code, stage, typed)
}

#[cfg(black_tessellation)]
fn compile_uncached(code: &[u8], stage: u32, typed: bool) -> Result<Shader, i32> {
    compile_groups(code, stage, typed, straight())
}

#[cfg(black_tessellation)]
pub(crate) fn compile_groups(
    code: &[u8],
    stage: u32,
    typed: bool,
    straight: bool,
) -> Result<Shader, i32> {
    #[repr(C)]
    #[derive(Default)]
    struct Output {
        words: *const u32,
        word_count: usize,
        bindings: *const Binding,
        binding_count: usize,
        uav_components: u32,
    }

    unsafe extern "C" {
        fn black_dxil_compile(code: *const u8, bytes: usize, stage: u32, out: *mut Output) -> i32;
        fn black_dxil_compile_typed_uav(
            code: *const u8,
            bytes: usize,
            stage: u32,
            out: *mut Output,
        ) -> i32;
        fn black_dxil_straight(straight: i32);
        fn black_dxil_minimum(minimum: i32);
        fn black_dxil_free(out: *mut Output);
    }

    impl Drop for Output {
        fn drop(&mut self) {
            unsafe { black_dxil_free(self) };
        }
    }

    let mut out = Output::default();
    let compiler = if typed {
        black_dxil_compile_typed_uav
    } else {
        black_dxil_compile
    };
    unsafe {
        black_dxil_straight(straight.into());
        black_dxil_minimum(minimum().into());
    }
    let status = unsafe { compiler(code.as_ptr(), code.len(), stage, &mut out) };
    if status != 0 {
        return Err(status);
    }
    // The two arrays belong to a single C allocation valid until Output drops.
    let words = unsafe { std::slice::from_raw_parts(out.words, out.word_count) }.to_vec();
    let bindings = if out.binding_count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(out.bindings, out.binding_count) }.to_vec()
    };
    Ok(Shader {
        words,
        bindings,
        uav_components: out.uav_components,
    })
}

#[cfg(not(black_tessellation))]
fn compile_inner(_: &[u8], _: u32, _: bool) -> Result<Shader, i32> {
    Err(-5)
}
