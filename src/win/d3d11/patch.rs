//! Shader Model 5 control points. All four stages in a patch pipeline use
//! the same converter, preserving component decorations and unflipped clip Y.
use super::dxbc::Parameter;
use super::*;
use crate::dxil;
use std::cell::OnceCell;
use std::collections::HashMap;

#[repr(C)]
pub(super) struct Patch {
    hull: *const u32,
    domain: *const u32,
    hull_size: usize,
    domain_size: usize,
    points: u32,
}

pub(super) struct Source {
    code: Box<[u8]>,
    module: OnceCell<Module>,
}

pub(super) struct Module {
    pub words: Vec<u32>,
    pub bindings: Vec<Binding>,
}

impl Source {
    pub fn new(code: &[u8]) -> Self {
        Self {
            code: code.into(),
            module: OnceCell::new(),
        }
    }

    pub fn checked(code: &[u8], stage: u32) -> Result<Self> {
        let source = Self::new(code);
        if matches!(stage, 3 | 4) {
            dxil::patch_layout(code, stage)?;
            dxil::patch_signature(code)?;
        }
        source.module(stage)?;
        Ok(source)
    }

    // A VS or PS can be used with or without tessellation. Only compile
    // the patch variant once it actually participates in such a pipeline.
    pub fn module(&self, stage: u32) -> Result<&Module> {
        if let Some(module) = self.module.get() {
            return Ok(module);
        }
        if !dxil::convertible(&self.code) {
            return Err("expected D3D11 token shader".into());
        }
        let mut shader = dxil::compile(&self.code, stage)?;
        let bindings = remap(&mut shader, stage)?;
        Ok(self.module.get_or_init(|| Module {
            words: shader.words,
            bindings,
        }))
    }

    pub fn inputs(&self) -> Result<(Vec<Parameter>, bool)> {
        let id = dxil::signature(&self.code, true)?
            .iter()
            .any(|p| p.system == 6);
        Ok((dxbc::inputs(&self.code)?, id))
    }
}

pub(super) fn control_vertex(code: &[u8]) -> bool {
    dxbc::shader_stage11(code) == Some(1)
        && dxil::signature(code, false).is_ok_and(|outputs| outputs.iter().all(|p| p.system != 1))
}

// The converter uses each stage's own register space, starting at zero.
// Reflect actual image dimensions before assigning disjoint Vulkan bindings.
fn remap(shader: &mut crate::dxil_spirv::Shader, stage: u32) -> Result<Vec<Binding>> {
    let base = match stage {
        1 => 0,
        0 => 1,
        3 | 4 => stage,
        _ => return Err("invalid patch stage".into()),
    } * STAGE_SLOTS;
    let mut images = HashMap::new();
    let mut variables = HashMap::new();
    let mut floats = Vec::new();
    let mut words = shader.words.get_mut(5..).ok_or("short patch module")?;
    while let Some(&op) = words.first() {
        let size = (op >> 16) as usize;
        if size == 0 || size > words.len() {
            return Err("malformed patch module".into());
        }
        let (inst, rest) = words.split_at_mut(size);
        match (op & 65535, &inst[1..]) {
            (71, &[id, 33, local]) => {
                if local >= STAGE_SLOTS || variables.insert(local, id).is_some() {
                    return Err("invalid patch binding".into());
                }
                inst[3] += base;
            }
            (22, &[id, 32]) => floats.push(id),
            (25, &[id, ty, dim, 0, array, 0, 1, 0]) if floats.contains(&ty) => {
                let layers = match (dim, array) {
                    (1, 0) => 1,
                    (1, 1) => u32::MAX,
                    (2, 0) => u32::MAX - 1,
                    (3, 0) => 6,
                    _ => return Err("unsupported patch image dimension".into()),
                };
                images.insert(id, layers);
            }
            (32, &[id, 0, ty]) | (59, &[ty, id, 0]) => {
                if let Some(&layers) = images.get(&ty) {
                    images.insert(id, layers);
                }
            }
            (54, _) => break,
            _ => {}
        }
        words = rest;
    }
    let mut result = Vec::new();
    for b in &shader.bindings {
        if b.stage != stage || b.space != 0 || b.heap != 0 || b.count != 1 {
            return Err("unsupported patch descriptor range".into());
        }
        let Some(id) = variables.remove(&b.binding) else {
            return Err("missing patch descriptor".into());
        };
        let (slot, vectors, layers) = match (b.kind, b.descriptor) {
            (0, 2) if b.reg < 128 => (b.reg, 0, *images.get(&id).ok_or("unsupported patch image")?),
            (0, 7) if b.reg < 128 && b.stride <= 2048 && b.stride.is_multiple_of(4) => {
                (b.reg, b.stride / 4, Binding::RAW)
            }
            (2, 6) if b.reg < 14 && (1..=65536).contains(&b.stride) => {
                (BUFFER_BASE + b.reg, b.stride.div_ceil(16), 0)
            }
            (3, 0) if b.reg < 16 => (SAMPLER_BASE + b.reg, 0, 0),
            _ => return Err(format!("unsupported patch resource {b:?}")),
        };
        if slot != b.binding {
            return Err("patch register mismatch".into());
        }
        result.push(Binding {
            number: base + slot,
            vectors,
            layers,
        });
    }
    if !variables.is_empty() {
        return Err("unknown patch descriptor".into());
    }
    Ok(result)
}

fn link(outputs: &[dxil::Semantic<'_>], inputs: &[dxil::Semantic<'_>]) -> Result<()> {
    for input in inputs {
        if input.usage == 0 || matches!(input.system, 7 | 9) {
            continue;
        }
        if input.usage & !input.mask != 0
            || !outputs.iter().any(|output| {
                output.register == input.register
                    && output.system == input.system
                    && output.component == input.component
                    && input.usage & !(output.mask & !output.usage) == 0
            })
        {
            return Err(format!(
                "unmatched D3D11 patch varying r{}.{:x}",
                input.register, input.usage
            ));
        }
    }
    Ok(())
}

pub(super) fn pipeline(
    vertex: &Source,
    hull: &Source,
    domain: &Source,
    pixel: Option<&Source>,
    points: u32,
) -> Result<Patch> {
    let (input, output, kind) = dxil::patch_layout(&hull.code, 3)?;
    let (ds_input, _, ds_kind) = dxil::patch_layout(&domain.code, 4)?;
    if input != points || output != ds_input || kind != ds_kind {
        return Err("D3D11 patch size or domain mismatch".into());
    }
    for (a, b) in [(vertex, hull), (hull, domain)]
        .into_iter()
        .chain(pixel.map(|ps| (domain, ps)))
    {
        link(
            &dxil::signature(&a.code, false)?,
            &dxil::signature(&b.code, true)?,
        )?;
    }
    link(
        &dxil::patch_signature(&hull.code)?,
        &dxil::patch_signature(&domain.code)?,
    )?;
    if !dxil::signature(&domain.code, false)?
        .iter()
        .any(|p| p.system == 1 && p.mask == 15 && p.usage == 0)
    {
        return Err("missing domain shader position".into());
    }
    let hs = hull.module(3)?;
    let ds = domain.module(4)?;
    Ok(Patch {
        hull: hs.words.as_ptr(),
        domain: ds.words.as_ptr(),
        hull_size: hs.words.len() * 4,
        domain_size: ds.words.len() * 4,
        points,
    })
}

#[test]
fn patch_links_only_the_written_subset_of_a_single_register() {
    let field = |register, mask, usage| dxil::Semantic {
        name: b"CONTROL",
        index: 0,
        system: 0,
        component: 3,
        register,
        mask,
        usage,
    };
    let inputs = [field(3, 15, 14)];
    assert!(link(&[field(3, 15, 1)], &inputs).is_ok());
    assert!(link(&[field(3, 15, 2)], &inputs).is_err());
    assert!(link(&[field(3, 2, 0), field(3, 12, 0)], &inputs).is_err());
    assert!(link(&[field(2, 15, 0)], &inputs).is_err());
    assert!(link(&[], &[field(3, 1, 0)]).is_ok());
}
