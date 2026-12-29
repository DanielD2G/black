// The fixed-register path only binds the few views that DXBC shaders usually
// need. When a descriptor asks for more, the same modules use the general one.
use super::*;
use crate::dxil_spirv::{Binding, Shader};

const VOLUME: u32 = u32::MAX - 1;

/// Describes a translated DXBC module like a DXIL one. `registers` keeps the
/// original register and space of each binding when the compiler moved them.
pub(super) fn module(
    stage: u32,
    words: &[u32],
    bindings: &[d3d11::Binding],
    registers: &[(u32, u32)],
) -> Result<Shader> {
    use d3d11::{BUFFER_BASE, SAMPLER_BASE, STAGE_SLOTS};
    let mut out = Vec::with_capacity(bindings.len());
    for (i, b) in bindings.iter().enumerate() {
        let (number, space) = match registers.get(i) {
            Some(&register) => register,
            None => (b.number, 0),
        };
        let slot = if stage == 0 {
            number.checked_sub(STAGE_SLOTS)
        } else {
            Some(number)
        }
        .ok_or("invalid DXBC pixel binding")?;
        let raw = b.layers == d3d11::Binding::RAW;
        // A one-dimensional texture is a 2D image with a single row.
        let image = matches!(b.layers, 1 | VOLUME | d3d11::Binding::TEXTURE1D);
        let (kind, reg, descriptor) = match slot {
            0..SAMPLER_BASE if raw => (0, slot, 7),
            0..SAMPLER_BASE if image => (0, slot, 2),
            SAMPLER_BASE..BUFFER_BASE => (3, slot - SAMPLER_BASE, 0),
            BUFFER_BASE..STAGE_SLOTS => (2, slot - BUFFER_BASE, 6),
            _ if stage == 5 && raw => (1, slot - STAGE_SLOTS, 7),
            _ if stage == 5 && image => (1, slot - STAGE_SLOTS, 3),
            _ => return Err(format!("DXBC binding {number} lacks a general form")),
        };
        out.push(Binding {
            stage,
            kind,
            space,
            reg,
            binding: b.number,
            count: 1,
            heap: 0,
            descriptor,
            stride: if raw { b.vectors * 4 } else { 0 },
        });
    }
    let mut words = words.to_vec();
    if stage == 5 {
        any_format(&mut words)?;
    }
    Ok(Shader {
        words,
        bindings: out,
        uav_components: 0,
    })
}

// A store converts to the format of the bound view. Only a load needs the format
// in the shader.
pub(in crate::win) fn any_format(words: &mut Vec<u32>) -> Result<()> {
    let mut found = Vec::new();
    let mut at = 5;
    while at < words.len() {
        let (op, n) = (words[at] & 65535, (words[at] >> 16) as usize);
        if n == 0 || n > words.len() - at {
            return Err("truncated DXBC SPIR-V instruction".into());
        }
        match op {
            25 if n == 9 && words[at + 7] == 2 && words[at + 8] == 4 => found.push(at + 8),
            98 => return Ok(()),
            _ => {}
        }
        at += n;
    }
    for &format in &found {
        words[format] = 0;
    }
    if !found.is_empty() {
        words.splice(5..5, [2 << 16 | 17, 56]); // StorageImageWriteWithoutFormat
    }
    Ok(())
}

impl Program {
    pub(super) fn general(&self, raw: *mut c_void) -> std::result::Result<&dxil::Native, &str> {
        self.general
            .get_or_init(|| self.generalize(raw))
            .as_ref()
            .map_err(String::as_str)
    }

    fn generalize(&self, raw: *mut c_void) -> Result<dxil::Native> {
        let registers = self
            .registers
            .as_deref()
            .ok_or("DXBC heap indices lack a general form")?;
        if self.tessellation.is_some() {
            return Err("DXBC tessellation lacks a general form".into());
        }
        let split = self
            .shaders
            .bindings
            .iter()
            .take_while(|b| b.number < d3d11::STAGE_SLOTS)
            .count();
        let (vertex, pixel) = self.shaders.bindings.split_at(split);
        let (first, second) = registers.split_at(split.min(registers.len()));
        let mut modules = vec![(1, module(1, &self.shaders.vertex, vertex, first)?)];
        if !self.shaders.pixel.is_empty() {
            modules.push((0, module(0, &self.shaders.pixel, pixel, second)?));
        }
        let stages = dxil::Stages::from_modules(modules, &self.shaders);
        let (_, mut native, mut blueprint) = stages.draft(
            raw,
            &self.signature,
            self.raster,
            (self.format, self.depth_format, self.samples),
            self.stencil,
            Default::default(),
        )?;
        native.pipeline.build(raw, &mut blueprint)?;
        Ok(native)
    }
}

#[test]
fn dxbc_bindings_keep_their_registers_and_views() -> Result<()> {
    use d3d11::{BUFFER_BASE, SAMPLER_BASE, STAGE_SLOTS};
    let binding = |number, layers, vectors| d3d11::Binding {
        number,
        layers,
        vectors,
    };
    let raw = d3d11::Binding::RAW;
    let pixel = [
        binding(STAGE_SLOTS + 3, 1, 0),
        binding(STAGE_SLOTS + 4, raw, 5),
        binding(STAGE_SLOTS + SAMPLER_BASE + 1, 0, 0),
        binding(STAGE_SLOTS + BUFFER_BASE + 2, 0, 16),
    ];
    let shader = module(0, &[7], &pixel, &[])?;
    let found: Vec<_> = shader
        .bindings
        .iter()
        .map(|b| (b.kind, b.space, b.reg, b.descriptor, b.stride))
        .collect();
    assert_eq!(
        found,
        [
            (0, 0, 3, 2, 0),
            (0, 0, 4, 7, 20),
            (3, 0, 1, 0, 0),
            (2, 0, 2, 6, 0)
        ]
    );
    assert_eq!(shader.bindings[1].binding, STAGE_SLOTS + 4);
    let line = module(0, &[7], &[binding(STAGE_SLOTS, d3d11::Binding::TEXTURE1D, 0)], &[])?;
    assert_eq!((line.bindings[0].kind, line.bindings[0].descriptor), (0, 2));
    // A moved register keeps the number that the root signature knows.
    let moved = module(1, &[7], &pixel[..1], &[(9, 2)])?;
    assert_eq!((moved.bindings[0].reg, moved.bindings[0].space), (9, 2));
    assert_eq!(moved.bindings[0].binding, STAGE_SLOTS + 3);
    assert!(module(0, &[7], &[binding(3, 1, 0)], &[]).is_err());
    assert!(module(1, &[7], &[binding(STAGE_SLOTS, 1, 0)], &[]).is_err());
    let mut code = vec![0; 5];
    code.extend([9 << 16 | 25, 1, 2, 1, 0, 0, 0, 2, 4]);
    let kernel = module(5, &code, &[binding(STAGE_SLOTS, 1, 0)], &[])?;
    assert_eq!(
        (kernel.bindings[0].kind, kernel.bindings[0].descriptor),
        (1, 3)
    );
    assert_eq!(kernel.words[5..7], [2 << 16 | 17, 56]);
    assert_eq!(kernel.words[15], 0);
    let cut = [&code[..], &[4 << 16 | 1]].concat();
    assert!(module(5, &cut, &[], &[]).is_err());
    // A load converts from the format that the shader names.
    code.extend([5 << 16 | 98, 1, 2, 3, 4]);
    assert_eq!(module(5, &code, &[], &[])?.words, code);
    Ok(())
}
