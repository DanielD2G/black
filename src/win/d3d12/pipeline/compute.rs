use super::*;
mod images;
mod partition;
mod sums;
mod window;
#[cfg(all(feature = "lab", feature = "apk"))]
pub(super) use window::check_window;

#[cfg(all(test, black_fixed_compute))]
mod fixed;

#[test]
fn compute_rejects_non_image_uavs_and_invalid_physical_slots() {
    use d3d11::Binding;
    let image = Binding {
        number: 0,
        vectors: 0,
        layers: 1,
    };
    let target = Binding {
        number: 160,
        ..image
    };
    let raw = Binding {
        number: 1,
        layers: Binding::RAW,
        ..image
    };
    let cb = Binding {
        number: 144,
        layers: 0,
        vectors: 1,
    };
    let scalar = Binding {
        vectors: 1,
        ..target
    };
    assert!(validate_bindings(&[scalar, cb, image, raw]).is_ok());
    assert!(
        validate_bindings(&[Binding {
            vectors: 3,
            ..target
        }])
        .is_err()
    );
    let pair = Binding {
        vectors: 2,
        ..target
    };
    assert!(validate_bindings(&[pair, cb, image, raw]).is_ok());
    assert!(check_uav_format(&pair, RG32_FLOAT).is_ok());
    assert!(check_uav_format(&pair, R32_FLOAT).is_err());
    assert!(check_uav_format(&scalar, RG32_FLOAT).is_err());
    assert!(check_uav_format(&target, RG32_FLOAT).is_err());
    assert!(check_uav_format(&target, RGBA8).is_ok());
    assert!(check_uav_format(&target, R32_FLOAT).is_err());
    assert!(check_uav_format(&scalar, RGBA8).is_err());
    assert!(check_uav_format(&scalar, R32_FLOAT).is_ok());
    assert!(validate_bindings(&[target, cb, image, raw]).is_ok());
    assert!(validate_bindings(&[cb, image, raw]).is_err());
    for bad in [
        target,
        Binding { number: 161, ..raw },
        Binding {
            number: 168,
            ..target
        },
        Binding { number: 158, ..cb },
        Binding { number: 128, ..raw },
        Binding { number: 127, ..cb },
        Binding {
            number: 167,
            layers: u32::MAX - 1,
            ..target
        },
    ] {
        assert!(validate_bindings(&[target, bad]).is_err());
    }
}

unsafe extern "C" {
    #[cfg(all(feature = "ssbo-dxil", feature = "wave-dxil"))]
    fn black_gpu_maximal12(gpu: *mut c_void, words: *const u32, bytes: usize) -> i32;
    #[cfg(feature = "ssbo-dxil")]
    fn black_gpu_storage_limits12(
        gpu: *mut c_void,
        alignment: *mut u64,
        bytes: *mut u64,
        slots: *mut u32,
    ) -> i32;
    fn black_gpu_compute12(
        gpu: *mut c_void,
        program: u32,
        words: *const u32,
        size_bytes: usize,
        bindings: *const d3d11::Binding,
        count: u32,
        items: *const Bound12,
        x: u32,
        y: u32,
        z: u32,
    ) -> i32;
}

pub(in crate::win::d3d12) struct Kernel {
    pub(super) id: u32,
    native: Option<spirv::Pipeline>,
    // The general form of a fixed-register kernel, built once a descriptor needs it.
    general: std::sync::OnceLock<Result<spirv::Pipeline>>,
    source_form: Option<Box<crate::dxil_spirv::Shader>>,
    // Root bindings of the general form when its registers differ.
    general_plan: Option<roots::SamplingPlan>,
    pub(super) signature: roots::InputSignature,
    plan: roots::SamplingPlan,
    #[cfg(feature = "ssbo-dxil")]
    storage: Option<Box<roots::StoragePlan>>,
    pub(super) shader: d3d11::ComputeShader,
    #[cfg(feature = "lab")]
    pub(super) source: Option<Box<[u8]>>,
}

#[cfg(all(feature = "lab", feature = "apk"))]
pub(super) fn compile(bytes: &[u8]) -> Result<d3d11::ComputeShader> {
    let shader = if crate::dxil::selected(bytes) {
        let module = crate::dxil::compile(bytes, 5)?;
        images::display(bytes, &module)?.0
    } else {
        compile_mapped(bytes, &mut d3d11::Registers12::default())?
    };
    if shader.partition
        || shader.sum_pitch.is_some()
        || shader.linear.is_some()
        || shader.scatter.is_some()
    {
        return Err("display cannot bind DEFAULT buffers".into());
    }
    if shader.bindings.is_empty() {
        return Err("empty D3D12 display kernel".into());
    }
    Ok(shader)
}

fn compile_mapped(
    bytes: &[u8],
    registers: &mut d3d11::Registers12,
) -> Result<d3d11::ComputeShader> {
    #[cfg(all(test, black_fixed_compute))]
    let shader = fixed::compile(bytes, registers)?;
    #[cfg(not(all(test, black_fixed_compute)))]
    let shader = d3d11::compile_compute12(bytes, registers)?;
    if shader.partition {
        partition::validate(&shader)?;
    } else if let Some(pitch) = shader.sum_pitch {
        sums::validate(&shader, pitch)?;
    } else if !shader.bindings.is_empty() {
        validate_bindings(&shader.bindings)?;
    }
    Ok(shader)
}

fn validate_bindings(bindings: &[d3d11::Binding]) -> Result<()> {
    use d3d11::{BUFFER_BASE, SAMPLER_BASE, STAGE_SLOTS};
    let mut seen = [0u64; 3];
    let mut output = false;
    let mut linear = false;
    if bindings
        .iter()
        .any(|b| b.number == STAGE_SLOTS && b.layers == d3d11::Binding::SCATTER)
    {
        let mut roles = 0;
        for b in bindings {
            let role = match (b.number, b.vectors, b.layers) {
                (1, 0, d3d11::Binding::RAW) => 1,
                (144, 1, 0) => 2,
                (0 | 2, 1..=512, d3d11::Binding::RAW) => 4,
                (0 | 2, 0, 1) => 8,
                (128, 0, 0) => 16,
                (160, 1..=512, d3d11::Binding::SCATTER) => 32,
                _ => return Err("invalid D3D12 scatter binding".into()),
            };
            roles |= role;
        }
        if bindings.len() != 6
            || roles != 63
            || !bindings.iter().any(|b| b.number == 0)
            || !bindings.iter().any(|b| b.number == 2)
        {
            return Err("invalid D3D12 scatter layout".into());
        }
        return Ok(());
    }
    if bindings.len() > 64 {
        return Err("too many D3D12 compute bindings".into());
    }
    for b in bindings {
        let valid = match b.number {
            ..SAMPLER_BASE => b.vectors == 0 && matches!(b.layers, 1 | d3d11::Binding::RAW),
            SAMPLER_BASE..BUFFER_BASE => b.vectors == 0 && b.layers == 0,
            n if n < BUFFER_BASE + 14 => (1..=4096).contains(&b.vectors) && b.layers == 0,
            n if (STAGE_SLOTS..STAGE_SLOTS + 8).contains(&n) => {
                output = true;
                if b.layers == d3d11::Binding::FLOAT_BUFFER {
                    linear = true;
                    n == STAGE_SLOTS && b.vectors == 1
                } else {
                    b.vectors <= 2 && b.layers == 1
                }
            }
            _ => false,
        };
        if !valid {
            return Err("unsupported D3D12 compute binding".into());
        }
        let word = &mut seen[b.number as usize / 64];
        let bit = 1 << (b.number % 64);
        if *word & bit != 0 {
            return Err("duplicate D3D12 compute binding".into());
        }
        *word |= bit;
    }
    if linear
        && !(bindings.len() == 5
            && bindings.iter().all(|b| match b.number {
                0 => b.layers == 1,
                1 => b.layers == d3d11::Binding::RAW,
                128 | 160 => true,
                144 => b.vectors == 1,
                _ => false,
            }))
    {
        return Err("invalid linear buffer layout".into());
    }
    if !output {
        return Err("missing D3D12 compute UAV".into());
    }
    Ok(())
}

impl Kernel {
    pub(super) fn parse(
        signature: &roots::Named,
        img: &dyn Guest,
        ptr: u64,
        _raw: *mut c_void,
    ) -> Result<(Self, Option<spirv::Blueprint>)> {
        // The Win64 cached pipeline descriptor starts at byte 32 after padding the node mask.
        img.bytes(ptr, 56)?;
        let signature = signature.compute()?;
        let size = img.read64(ptr + 16)?;
        if !(1..=1 << 20).contains(&size)
            || words::<1>(img, ptr + 24)?[0] > 1
            || img.read64(ptr + 40)? != 0
            || words::<1>(img, ptr + 48)? != [0]
        {
            return Err("unsupported D3D12 compute pipeline state".into());
        }
        let bytes = img.bytes(img.read64(ptr + 8)?, size as usize)?;
        if crate::dxil::selected(bytes) {
            return Self::converted(signature, bytes, _raw);
        }
        match Self::compiled(&signature, bytes, _raw) {
            Ok(kernel) => Ok((kernel, None)),
            Err(error)
                if cfg!(feature = "lab") && std::env::var_os("BLACK_LAB_DIR").is_some()
                    || !crate::dxil::convertible(bytes) =>
            {
                Err(error)
            }
            Err(error) => Self::converted(signature, bytes, _raw)
                .map_err(|general| format!("{error} | converted: {general}")),
        }
    }

    /// Goes through the general converter, for DXIL and for the DXBC that
    /// Black's own compiler rejects.
    fn converted(
        signature: roots::InputSignature,
        bytes: &[u8],
        _raw: *mut c_void,
    ) -> Result<(Self, Option<spirv::Blueprint>)> {
        let typed = spirv::typed_loads(_raw);
        let module = crate::dxil::compile_for(bytes, 5, typed)
            .inspect_err(|_| d3d11::Program::diagnostic12(bytes, 5))?;
        let threads = crate::dxil::threads(&module.words).ok_or("missing DXIL local size")?;
        d3d11::validate_dispatch(threads, [1; 3])?;
        #[cfg(feature = "lab")]
        let display = std::env::var_os("BLACK_LAB_DIR").is_some();
        #[cfg(feature = "lab")]
        let compact = if display
            && module
                .bindings
                .iter()
                .any(|b| b.kind == 1 && b.descriptor == 7)
        {
            let mut slots = Vec::new();
            let mut shader = d3d11::compile_storage12(bytes, &mut slots)?;
            images::display_slots(&module, &mut shader, &slots)?;
            let (layout, plan) =
                roots::StoragePlan::build(&signature, &shader.bindings, &slots)?;
            let kernel = Self {
                id: 0,
                signature,
                plan,
                shader,
                native: None,
                general: Default::default(),
                source_form: None,
                general_plan: None,
                storage: Some(Box::new(layout)),
                source: None,
            };
            return Ok((kernel, None));
        } else if display {
            Some(images::display(bytes, &module)?)
        } else if crate::dxil::selected(bytes) {
            images::specialize(bytes, &module)
        } else {
            None
        };
        #[cfg(not(feature = "lab"))]
        let compact = crate::dxil::selected(bytes)
            .then(|| images::specialize(bytes, &module))
            .flatten();
        let module = crate::dxil::typed_loads(bytes, 5, module, typed);
        if let Some((shader, registers)) = compact {
            let plan = signature.dispatch_sampling(&shader.bindings, &registers)?;
            let general_plan = signature.spirv_plan(&module.bindings, true).ok();
            let kernel = Self {
                id: 0,
                signature,
                plan,
                shader,
                native: None,
                general: Default::default(),
                source_form: general_plan.is_some().then(|| Box::new(module)),
                general_plan,
                #[cfg(feature = "ssbo-dxil")]
                storage: None,
                #[cfg(feature = "lab")]
                source: display.then(|| bytes.into()),
            };
            return Ok((kernel, None));
        }
        let (native, blueprint) =
            spirv::draft(_raw, Some(&signature), &[(5, &module)], None)?;
        let kernel = Self {
            id: 0,
            signature,
            plan: native.plan(),
            native: Some(native),
            general: Default::default(),
            source_form: None,
            general_plan: None,
            shader: d3d11::ComputeShader {
                words: blueprint.identity(),
                threads,
                bindings: Vec::new(),
                partition: false,
                sum_pitch: None,
                scatter: None,
                linear: None,
                window: None,
            },
            #[cfg(feature = "ssbo-dxil")]
            storage: None,
            #[cfg(feature = "lab")]
            source: None,
        };
        Ok((kernel, Some(blueprint)))
    }

    fn compiled(
        signature: &roots::InputSignature,
        bytes: &[u8],
        _raw: *mut c_void,
    ) -> Result<Self> {
        let mut registers = d3d11::Registers12::default();
        #[cfg(feature = "ssbo-dxil")]
        let mut storage = None;
        let (shader, plan) = match compile_mapped(bytes, &mut registers) {
            Ok(shader) => {
                let plan = signature.dispatch_sampling(&shader.bindings, &registers)?;
                (shader, plan)
            }
            Err(error) => {
                #[cfg(feature = "ssbo-dxil")]
                let mut slots = Vec::new();
                #[cfg(feature = "ssbo-dxil")]
                let buffer = d3d11::compile_storage12(bytes, &mut slots);
                #[cfg(all(feature = "ssbo-dxil", feature = "wave-dxil"))]
                let buffer = match buffer {
                    Ok(plain) => Ok(plain),
                    Err(_) => {
                        let wave = d3d11::compile_maximal12(bytes, &mut slots);
                        if let Ok(ref shader) = wave
                            && unsafe {
                                black_gpu_maximal12(
                                    _raw,
                                    shader.words.as_ptr(),
                                    shader.words.len() * 4,
                                )
                            } == 0
                        {
                            d3d11::Program::diagnostic12(bytes, 5);
                            return Err(
                                "missing D3D12 maximal reconvergence or subgroup support".into()
                            );
                        }
                        wave
                    }
                };
                #[cfg(feature = "ssbo-dxil")]
                if let Ok(shader) = buffer {
                    let (layout, plan) =
                        roots::StoragePlan::build(signature, &shader.bindings, &slots)?;
                    storage = Some(Box::new(layout));
                    (shader, plan)
                } else {
                    d3d11::Program::diagnostic12(bytes, 5);
                    return Err(error);
                }
                #[cfg(not(feature = "ssbo-dxil"))]
                {
                    d3d11::Program::diagnostic12(bytes, 5);
                    return Err(error);
                }
            }
        };
        #[cfg(feature = "ssbo-dxil")]
        let special = storage.is_some();
        #[cfg(not(feature = "ssbo-dxil"))]
        let special = false;
        let general = !special
            && registers.heaps.is_empty()
            && !shader.partition
            && shader.sum_pitch.is_none()
            && shader.scatter.is_none()
            && shader.linear.is_none()
            && shader.window.is_none();
        let source_form = if general {
            legacy::module(5, &shader.words, &shader.bindings, &registers.slots)
                .ok()
                .map(Box::new)
        } else {
            None
        };
        Ok(Self {
            id: 0,
            native: None,
            general: Default::default(),
            source_form,
            general_plan: None,
            #[cfg(feature = "lab")]
            source: (storage.is_none()
                && !shader.partition
                && shader.sum_pitch.is_none()
                && shader.scatter.is_none()
                && shader.linear.is_none()
                && std::env::var_os("BLACK_LAB_DIR").is_some())
            .then(|| bytes.into()),
            signature: signature.clone(),
            plan,
            #[cfg(feature = "ssbo-dxil")]
            storage,
            shader,
        })
    }
}

impl Pipeline {
    pub(in crate::win::d3d12) fn dispatch(
        &self,
        roots: &mut roots::Roots,
        groups: [u32; 3],
    ) -> CallResult<Option<Dispatch>> {
        let Some(Pso::Compute(kernel)) = &self.state.program else {
            return Ok(None);
        };
        d3d11::validate_dispatch(kernel.shader.threads, groups).map_err(|cause| {
            if groups.iter().any(|&n| n > 65535) {
                CallError::from(cause)
            } else {
                CallError::Failure(cause)
            }
        })?;
        if groups.contains(&0) {
            return Ok(None);
        }
        if !roots.adopt(&kernel.signature, true) {
            return Err("missing or incompatible D3D12 compute root signature".into());
        }
        // An empty DXIL kernel has no instructions or resources after lowering.
        if kernel.native.is_none() && kernel.shader.bindings.is_empty() {
            return Ok(None);
        }
        let tables = roots
            .tables(&kernel.plan)?
            .ok_or("missing D3D12 compute bindings")?;
        let general = match &kernel.general_plan {
            Some(plan) => roots.tables(plan)?,
            None => None,
        };
        Ok(Some(Dispatch {
            kernel: Arc::clone(kernel),
            tables,
            general,
            groups,
        }))
    }
}

pub(in crate::win::d3d12) struct Dispatch {
    pub(super) kernel: Arc<Kernel>,
    pub(super) tables: Arc<roots::Tables>,
    pub(super) general: Option<Arc<roots::Tables>>,
    pub(super) groups: [u32; 3],
}

impl Kernel {
    pub(super) fn native(&self) -> Option<&spirv::Pipeline> {
        self.native.as_ref()
    }

    pub(super) fn native_mut(&mut self) -> Option<&mut spirv::Pipeline> {
        self.native.as_mut()
    }

    // Uniform heap offsets and register spaces need not appear in SPIR-V.
    pub(super) fn same(&self, other: &Self) -> bool {
        self.signature == other.signature
            && self.shader.words == other.shader.words
            && self.shader.bindings == other.shader.bindings
            && self.shader.threads == other.shader.threads
            && self.shader.partition == other.shader.partition
            && self.shader.sum_pitch == other.shader.sum_pitch
            && self.shader.scatter == other.shader.scatter
            && self.shader.linear == other.shader.linear
            && self.shader.window == other.shader.window
            && self.plan == other.plan
            && self.native == other.native
    }

    fn general(&self, raw: *mut c_void) -> std::result::Result<&spirv::Pipeline, &str> {
        self.general
            .get_or_init(|| {
                let module = self
                    .source_form
                    .as_deref()
                    .ok_or("the compute kernel lacks a general form")?;
                spirv::create(raw, Some(&self.signature), &[(5, module)], None)
            })
            .as_ref()
            .map_err(String::as_str)
    }
}

impl Dispatch {
    pub(in crate::win::d3d12) fn tables(&self) -> &Arc<roots::Tables> {
        &self.tables
    }

    pub(in crate::win::d3d12) fn salvage(self, roots: &mut roots::Roots) {
        (self.general.into_iter().chain([self.tables])).for_each(|tables| roots.salvage(tables));
    }

    #[cfg(feature = "lab")]
    pub(in crate::win::d3d12) fn storage(&self) -> bool {
        self.kernel.storage.is_some()
            || self.kernel.shader.linear.is_some()
            || self.kernel.shader.partition
            || self.kernel.shader.sum_pitch.is_some()
            || self.kernel.shader.scatter.is_some()
    }

    pub(in crate::win::d3d12) fn execute(
        &self,
        raw: *mut c_void,
        surfaces: &mut surfaces::Surfaces,
        #[cfg(feature = "lab")] remote: Option<&mut lab::Client>,
        samples: &mut Execution<'_>,
        memory: &mut memory::Memory,
    ) -> Result<()> {
        let native = self.kernel.native.as_ref().or_else(|| {
            let general = self.kernel.general.get()?;
            general.as_ref().ok()
        });
        if let Some(native) = native {
            return native.dispatch(
                raw,
                Some(self.general.as_ref().unwrap_or(&self.tables)),
                samples,
                surfaces,
                memory,
                self.groups,
            );
        }
        let cause = match self.specialized(
            raw,
            surfaces,
            #[cfg(feature = "lab")]
            remote,
            samples,
            memory,
        ) {
            Ok(()) => return Ok(()),
            Err(cause) => cause,
        };
        // A specialised kernel takes fewer kinds of views than Direct3D 12, and
        // it fails before it records anything. Its general form takes them all.
        self.kernel
            .general(raw)
            .map_err(str::to_owned)
            .and_then(|native| {
                native.dispatch(
                    raw,
                    Some(self.general.as_ref().unwrap_or(&self.tables)),
                    samples,
                    surfaces,
                    memory,
                    self.groups,
                )
            })
            .map_err(|error| format!("{cause}; {error}"))
    }

    fn specialized(
        &self,
        raw: *mut c_void,
        surfaces: &mut surfaces::Surfaces,
        #[cfg(feature = "lab")] remote: Option<&mut lab::Client>,
        samples: &mut Execution<'_>,
        #[cfg_attr(not(feature = "ssbo-dxil"), allow(unused_variables))]
        memory: &mut memory::Memory,
    ) -> Result<()> {
        let shader = &self.kernel.shader;
        #[cfg(feature = "ssbo-dxil")]
        if shader.partition {
            return self.partition_dispatch(raw, samples, memory);
        }
        #[cfg(feature = "ssbo-dxil")]
        if let Some(pitch) = shader.sum_pitch {
            return self.sum_dispatch(
                raw,
                surfaces,
                #[cfg(feature = "lab")]
                remote,
                samples,
                memory,
                pitch,
            );
        }
        #[cfg(feature = "ssbo-dxil")]
        if let Some(layout) = &self.kernel.storage {
            return self.storage_dispatch(raw, samples, memory, layout);
        }
        #[cfg(feature = "ssbo-dxil")]
        if shader.linear.is_some() || shader.scatter.is_some() {
            return self.linear_dispatch(
                raw,
                surfaces,
                #[cfg(feature = "lab")]
                remote,
                samples,
                memory,
            );
        }
        if shader.window.is_some() {
            self.check_window(samples.roots, samples.image, samples.uploads)?;
            samples.transition();
        }
        let items = samples.resolve(
            Some(&self.tables),
            &shader.bindings,
            surfaces,
            std::ptr::null_mut(),
        )?;
        issue(raw, self.kernel.id, shader, items, self.groups)
    }

    #[cfg(feature = "ssbo-dxil")]
    fn storage_dispatch(
        &self,
        raw: *mut c_void,
        samples: &mut Execution<'_>,
        memory: &mut memory::Memory,
        layout: &roots::StoragePlan,
    ) -> Result<()> {
        let limits = storage_limits(raw)?;
        let shader = &self.kernel.shader;
        samples.transition();
        let items = &mut *samples.items;
        items.clear();
        items.resize_with(shader.bindings.len(), || Bound12 {
            resource: std::ptr::null(),
            format: 0,
            sampler: [0; 13],
        });
        samples.pads.clear();
        layout.requests(
            &self.tables,
            samples.roots,
            samples.image,
            samples.uploads,
            samples.views,
            &mut samples.pads,
            |i, ptr, size| {
                items[i].resource = ptr;
                items[i].format = size;
            },
        )?;
        memory.resolve_into(samples.views, limits, samples.ranges)?;
        for range in samples.ranges.iter() {
            let item = &mut items[layout.index(range.binding)];
            item.resource = memory.storage_ptr(range)?;
            item.format = range.bytes as u32;
            item.sampler[0] = range.start as u32;
            item.sampler[1] = (range.start >> 32) as u32;
        }
        if items
            .iter()
            .any(|item| item.resource.is_null() || item.format == 0)
        {
            return Err("incomplete D3D12 storage descriptors".into());
        }
        submit(raw, self.kernel.id, shader, items, self.groups)
    }
}

#[cfg(feature = "ssbo-dxil")]
fn storage_limits(raw: *mut c_void) -> Result<memory::BufferLimits> {
    let mut alignment = 0;
    let mut bytes = 0;
    let mut slots = 0;
    vk(
        unsafe { black_gpu_storage_limits12(raw, &mut alignment, &mut bytes, &mut slots) },
        "compute storage limits",
    )?;
    let limits = memory::BufferLimits {
        alignment,
        bytes: bytes.min(u64::from(u32::MAX)),
        slots: slots as usize,
    };
    Ok(limits)
}

#[cfg(feature = "ssbo-dxil")]
mod linear;

pub(in crate::win::d3d12) fn clear_rects(
    raw: *mut c_void,
    dest: *mut c_void,
    color: &[f32; 4],
    rects: &[[u32; 4]],
) -> Result<()> {
    static CLEAR: std::sync::OnceLock<Result<d3d11::ComputeShader>> = std::sync::OnceLock::new();
    let shader = CLEAR
        .get_or_init(d3d11::ComputeShader::clear_rect)
        .as_ref()
        .map_err(Clone::clone)?;
    let mut params = [[0; 4], color.map(f32::to_bits)];
    for &[left, top, right, bottom] in rects {
        params[0] = [left, top, right, bottom];
        let items = [
            Bound12 {
                resource: params.as_ptr().cast(),
                format: std::mem::size_of_val(&params) as u32,
                sampler: [0; 13],
            },
            Bound12 {
                resource: dest,
                format: RGBA8,
                sampler: [0; 13],
            },
        ];
        let groups = [(right - left).div_ceil(8), (bottom - top).div_ceil(8), 1];
        issue(raw, u32::MAX, shader, &items, groups)?;
    }
    Ok(())
}

pub(super) fn check_uav_format(binding: &d3d11::Binding, format: u32) -> Result<()> {
    if !matches!(
        (binding.vectors, format),
        (0, RGBA8) | (1, R32_FLOAT) | (2, RG32_FLOAT)
    ) {
        return Err("D3D12 compute UAV format mismatch".into());
    }
    Ok(())
}

pub(super) fn issue(
    raw: *mut c_void,
    id: u32,
    shader: &d3d11::ComputeShader,
    items: &[Bound12],
    groups: [u32; 3],
) -> Result<()> {
    if items.len() != shader.bindings.len() {
        return Err("incomplete D3D12 compute bindings".into());
    }
    for (binding, item) in shader.bindings.iter().zip(items) {
        if binding.number >= d3d11::STAGE_SLOTS {
            check_uav_format(binding, item.format)?;
        }
    }
    submit(raw, id, shader, items, groups)
}

fn submit(
    raw: *mut c_void,
    id: u32,
    shader: &d3d11::ComputeShader,
    items: &[Bound12],
    [x, y, z]: [u32; 3],
) -> Result<()> {
    let bindings = if shader.partition {
        &partition::PHYSICAL[..]
    } else if shader.sum_pitch.is_some() {
        &shader.bindings[2..]
    } else {
        &shader.bindings
    };
    if items.len() != bindings.len() {
        return Err("D3D12 compute binding count mismatch".into());
    }
    vk(
        unsafe {
            black_gpu_compute12(
                raw,
                id,
                shader.words.as_ptr(),
                shader.words.len() * 4,
                bindings.as_ptr(),
                items.len() as u32,
                items.as_ptr(),
                x,
                y,
                z,
            )
        },
        "compute dispatch",
    )
}
