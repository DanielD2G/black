use super::*;
use crate::{dxil as compiler, dxil_spirv::Shader};

pub(super) struct Stages {
    modules: Vec<(u32, Shader)>,
    pub points: u32,
    pub layout: d3d11::Program,
}

impl Stages {
    pub(super) fn from_modules(modules: Vec<(u32, Shader)>, program: &d3d11::Program) -> Self {
        Self {
            modules,
            points: 0,
            layout: d3d11::Program {
                vertex: Vec::new(),
                pixel: Vec::new(),
                bindings: Vec::new(),
                writes_color: program.writes_color,
                color_masks: program.color_masks,
                attributes: program.attributes.clone(),
                vertex_id_streams: program.vertex_id_streams,
                instance_id: program.instance_id,
                flip_viewport: program.flip_viewport,
            },
        }
    }

    /// Whether there is a pixel shader.
    pub(super) fn shades(&self) -> bool {
        self.modules.iter().any(|&(stage, _)| stage == 0)
    }

    /// Whether the vertex stage is DXIL, which only the general converter takes.
    pub fn selected(img: &dyn Guest, ptr: u64) -> Result<bool> {
        #[cfg(feature = "lab")]
        if std::env::var_os("BLACK_LAB_DIR").is_some() {
            return Ok(false);
        }
        let len = img.read64(ptr + 16)?;
        if !(1..=1 << 20).contains(&len) {
            return Err("invalid D3D12 shader byte length".into());
        }
        let bytes = img.bytes(img.read64(ptr + 8)?, len as usize)?;
        Ok(compiler::selected(bytes))
    }

    /// Converts the stages of the descriptor. DXBC stages only come here with `tokens`,
    /// once Black's own compiler rejected them.
    pub fn read(
        img: &dyn Guest,
        ptr: u64,
        raw: *mut c_void,
        elements: u32,
        tokens: bool,
    ) -> Result<Option<Self>> {
        let read = |slot| {
            let len = img.read64(ptr + slot + 8)?;
            if !(1..=1 << 20).contains(&len) {
                return Err("invalid D3D12 shader byte length".to_string());
            }
            img.bytes(img.read64(ptr + slot)?, len as usize)
        };
        let vs = read(8)?;
        if !compiler::selected(vs) && !(tokens && compiler::convertible(vs)) {
            return Ok(None);
        }
        let (attributes, mut instance_id, swizzle) =
            d3d11::Program::dxil_layout(img, vs, img.read64(ptr + 552)?, elements, raw)?;
        let mut modules = Vec::with_capacity(5);
        let mut color_masks = [0; 8];
        let mut points = 0;
        for (stage, offset) in [(1, 8), (3, 56), (4, 40), (2, 72), (0, 24)] {
            if img.read64(ptr + offset + 8)? == 0 {
                continue;
            }
            let bytes = read(offset)?;
            let typed = spirv::typed_loads(raw);
            let mut shader = compiler::compile_for(bytes, stage, typed)
                .inspect_err(|_| d3d11::Program::diagnostic12(bytes, stage))?;
            shader = compiler::typed_loads(bytes, stage, shader, typed);
            #[cfg(feature = "lab")]
            if fixed_display(stage, &shader) && std::env::var_os("BLACK_LAB_DIR").is_some() {
                return Ok(None);
            }
            if stage == 1 && swizzle != 0 {
                spirv::bgra::lower(&mut shader.words, swizzle)?;
            }
            if stage == 1 && instance_id && spirv::instance_base(raw, &attributes) {
                instance_id = !spirv::instance_base::lower(&mut shader.words);
            }
            if stage == 0 {
                if modules.len() == 1 {
                    compiler::link(vs, bytes, &mut shader.words)?;
                }
                color_masks = compiler::targets(bytes)?;
            }
            if stage == 3 {
                points = compiler::patch_points(bytes).ok_or("invalid DXIL hull input count")?;
            }
            modules.push((stage, shader));
        }
        Ok(Some(Self {
            modules,
            points,
            layout: d3d11::Program {
                vertex: Vec::new(),
                pixel: Vec::new(),
                bindings: Vec::new(),
                writes_color: color_masks != [0; 8],
                color_masks,
                attributes,
                vertex_id_streams: None,
                instance_id,
                flip_viewport: true,
            },
        }))
    }

    pub fn draft(
        mut self,
        raw: *mut c_void,
        signature: &roots::InputSignature,
        raster: Raster,
        (format, depth_format, samples): (u32, u32, u32),
        stencil: Stencil,
        (points, extra): (bool, state::Extra),
    ) -> Result<(d3d11::Program, Native, spirv::Blueprint)> {
        let mut graphics = spirv::Graphics {
            formats: raster.mrt.formats,
            count: raster.mrt.count,
            depth_format,
            samples,
            topology: if self.points != 0 {
                4
            } else if raster.lines != 0 {
                2
            } else if points {
                1
            } else {
                3
            },
            patch_points: self.points,
            attributes: &self.layout.attributes,
            writes: raster.mrt.writes,
            depth: raster.depth,
            stencil: stencil.ops,
            cull: raster.cull,
            ccw: raster.ccw,
            depth_clamp: raster.depth_clamp,
            bias: raster.bias,
            extra,
        };
        if graphics.count == 0 && format != 0 {
            graphics.count = 1;
            graphics.formats[0] = format;
            graphics.writes[0] = raster.color;
        }
        let stages = self
            .modules
            .iter()
            .map(|(stage, module)| (*stage, module))
            .collect::<Vec<_>>();
        let (pipeline, blueprint) =
            spirv::draft(raw, Some(signature), &stages, Some(&graphics))?;
        if let Some(bindings) = instances::fixed_views(&self.modules) {
            self.layout.bindings = bindings;
        }
        let topology = graphics.topology;
        let copy = copy::Copy::new(&self.modules).filter(|_| {
            graphics.count == 1
                && graphics.writes[0] == 15
                && samples <= 1
                && stencil.ops == 0
                && extra == state::Extra::default()
        });
        let mut others = Vec::new();
        for (stage, _) in self.modules {
            let identity = blueprint.identity();
            match stage {
                0 => self.layout.pixel = identity,
                1 => self.layout.vertex = identity,
                _ => others.push((stage, identity)),
            }
        }
        Ok((
            self.layout,
            Native {
                pipeline,
                points: self.points,
                topology,
                extra: others,
                copy,
            },
            blueprint,
        ))
    }
}

#[derive(PartialEq)]
pub(super) struct Native {
    pub pipeline: spirv::Pipeline,
    pub points: u32,
    pub topology: u32,
    pub extra: Vec<(u32, Vec<u32>)>,
    pub copy: Option<copy::Copy>,
}

// Black's fixed-register compiler derives cbuffer sizes, texture dimensions and
// physical slots across register spaces from DXIL. Select it for the whole pair
// on both peers, before linking. The heap specializer below expects a resource-
// free vertex stage and a pixel stage indexed by a raw buffer and a constant.
#[cfg(feature = "lab")]
fn fixed_display(stage: u32, shader: &Shader) -> bool {
    !shader.bindings.is_empty()
        && (stage == 1 || stage == 0 && shader.bindings.iter().all(|b| b.heap == 0))
}

// The two-process display protocol transports resolved descriptors. Rebuild
// identical fixed bindings on both peers without trusting guest SPIR-V.
#[cfg(feature = "lab")]
impl Stages {
    pub(super) fn display(mut self, registers: &mut d3d11::Registers12) -> Result<d3d11::Program> {
        use d3d11::{Binding, HeapBinding, STAGE_SLOTS};
        for (stage, mut shader) in self.modules {
            if shader.words.len() > 32768 || stage > 1 {
                return Err("unsupported D3D12 display shader".into());
            }
            if stage == 1 {
                if !shader.bindings.is_empty() {
                    return Err("unsupported D3D12 display vertex descriptors".into());
                }
                self.layout.vertex = shader.words;
                continue;
            }
            if !shader.bindings.is_empty() {
                let mut raw = None;
                let mut stride = 0;
                let mut constant = None;
                let mut slots = BTreeMap::new();
                for b in shader.bindings {
                    let slot = match (b.heap, b.kind, b.descriptor, b.count) {
                        (1, 0, 2, u32::MAX) => 0,
                        (1, 3, 0, u32::MAX) => 128,
                        (0, 0, 7, 1) if b.reg < 128 && raw.is_none() => {
                            stride = b.stride;
                            raw = Some((STAGE_SLOTS + b.reg, b.space));
                            1
                        }
                        (0, 2, 6, 1) if b.reg < 15 && constant.is_none() => {
                            constant = Some((STAGE_SLOTS + 144 + b.reg, b.space));
                            144
                        }
                        _ => return Err("unsupported D3D12 display descriptor".into()),
                    };
                    slots.insert(b.binding, slot);
                }
                registers.slots.extend([
                    raw.ok_or("missing display raw buffer")?,
                    constant.ok_or("missing display constant")?,
                ]);
                remap(&mut shader.words, |b| slots.get(&b).copied())?;
                let links = if slots.values().any(|n| matches!(n, 0 | 128)) {
                    let mapped = fixed::specialize_stage(&shader.words, 0, true, false, true)?;
                    shader.words = mapped.words;
                    mapped.links
                } else {
                    Vec::new()
                };
                if stride > 2048 || !stride.is_multiple_of(4) {
                    return Err("invalid D3D12 display SRV stride".into());
                }
                remap(&mut shader.words, |b| Some(b + STAGE_SLOTS))?;
                self.layout.bindings.extend([
                    Binding {
                        number: STAGE_SLOTS + 1,
                        vectors: stride / 4,
                        layers: Binding::RAW,
                    },
                    Binding {
                        number: STAGE_SLOTS + 144,
                        vectors: 1,
                        layers: 0,
                    },
                ]);
                for link in links {
                    let number = STAGE_SLOTS + link.binding;
                    self.layout.bindings.push(Binding {
                        number,
                        vectors: 0,
                        layers: u32::from(link.binding < 128),
                    });
                    registers.slots.push((number, 0));
                    registers.heaps.push(HeapBinding {
                        number,
                        raw: STAGE_SLOTS + 1,
                        constant: STAGE_SLOTS + 144,
                        word: link.word,
                        offset: link.offset,
                    });
                }
            }
            self.layout.pixel = shader.words;
        }
        Ok(self.layout)
    }

    #[cfg(feature = "apk")]
    pub(super) fn receive(
        raw: *mut c_void,
        vs: &[u8],
        ps: &[u8],
        layout: &[u8],
    ) -> Result<d3d11::Program> {
        let vertex = compiler::compile(vs, 1)?;
        if fixed_display(1, &vertex) {
            return d3d11::Program::lab_compile12(raw, vs, ps, layout);
        }
        let mut modules = vec![(1, vertex)];
        let mut color_masks = [0; 8];
        if !ps.is_empty() {
            let mut pixel = compiler::compile(ps, 0)?;
            if fixed_display(0, &pixel) {
                return d3d11::Program::lab_compile12(raw, vs, ps, layout);
            }
            compiler::link(vs, ps, &mut pixel.words)?;
            modules.push((0, pixel));
            color_masks = compiler::targets(ps)?;
        }
        Self {
            modules,
            points: 0,
            layout: d3d11::Program {
                attributes: d3d11::Program::display_dxil_layout(vs, layout)?,
                vertex: Vec::new(),
                pixel: Vec::new(),
                bindings: Vec::new(),
                color_masks,
                writes_color: color_masks != [0; 8],
                vertex_id_streams: None,
                instance_id: false,
                flip_viewport: true,
            },
        }
        .display(&mut d3d11::Registers12::default())
    }
}

pub(super) fn remap(words: &mut [u32], slot: impl Fn(u32) -> Option<u32>) -> Result<()> {
    let mut tail = words.get_mut(5..).ok_or("short DXIL module")?;
    while let Some(&head) = tail.first() {
        let n = (head >> 16) as usize;
        if n == 0 || n > tail.len() {
            return Err("invalid SPIR-V instruction length".into());
        }
        if head & 65535 == 71 && n == 4 && tail[2] == 33 {
            tail[3] = slot(tail[3]).ok_or("unmapped DXIL descriptor")?;
        }
        tail = &mut tail[n..];
    }
    Ok(())
}
