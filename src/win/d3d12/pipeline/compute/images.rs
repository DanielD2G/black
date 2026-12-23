use super::*;
use crate::dxil_spirv::Shader;
use d3d11::{Binding, ComputeShader, HeapBinding, Registers12};

use super::super::fixed;

// Materialize uniform heap indices as individual descriptors. This preserves
// the bounds checks and the compact image layout used by the display protocol.
pub(super) fn specialize(bytes: &[u8], module: &Shader) -> Option<(ComputeShader, Registers12)> {
    #[cfg(feature = "lab")]
    if module
        .bindings
        .iter()
        .any(|b| b.heap != 0 && b.descriptor == 5)
    {
        let proof = compile_mapped(bytes, &mut Registers12::default()).ok()?;
        let pitch = proof.linear?;
        let (mut shader, registers) = lower(module)?;
        shader.words = fixed::linear_ssbo(&shader.words).ok()?;
        shader.linear = Some(pitch);
        return Some((shader, registers));
    }
    if let Some(result) = lower(module) {
        return Some(result);
    }
    // Default Vulkan code assumes scalar typed reads. A proven homogeneous
    // RG32 heap can instead encode its concrete format on every image type.
    if module.uav_components == 2 && module.bindings.iter().any(|b| b.heap == 1 && b.kind == 1) {
        return lower(&crate::dxil_spirv::compile_typed_uav(bytes, 5).ok()?);
    }
    None
}

fn lower(module: &Shader) -> Option<(ComputeShader, Registers12)> {
    let linear = cfg!(feature = "lab")
        && module
            .bindings
            .iter()
            .any(|b| b.heap != 0 && b.descriptor == 5);
    let (format, vectors) = match module.uav_components {
        _ if linear => (R32_FLOAT, 1),
        1 => (R32_FLOAT, 1),
        2 => (RG32_FLOAT, 2),
        4 => (RGBA8, 0),
        _ => return None,
    };
    let mut registers = Registers12::default();
    let mut bindings = Vec::new();
    let mut slots = BTreeMap::new();
    let mut words = module.words.clone();
    let mut raw = None;
    let mut cb = None;
    for b in &module.bindings {
        let slot = match (b.heap, b.kind, b.descriptor, b.count) {
            (1, 0, 2, u32::MAX) => 0,
            (1, 1, 3, u32::MAX) if !linear => 160,
            (1, 1, 5, u32::MAX) if linear => 160,
            (1, 3, 0, u32::MAX) => 128,
            (0, 0, 7, 1) if b.reg < 128 && raw.is_none() => {
                raw = Some((b.reg, b.space));
                1
            }
            (0, 2, 6, 1) if b.reg < 16 && cb.is_none() => {
                cb = Some((144 + b.reg, b.space));
                144
            }
            _ => return None,
        };
        slots.insert(b.binding, slot);
    }
    registers.slots.extend([raw?, cb?]);
    dxil::remap(&mut words, |b| slots.get(&b).copied()).ok()?;
    let fixed = fixed::specialize(&words, format, true, false).ok()?;
    bindings.extend([
        Binding {
            number: 1,
            vectors: 0,
            layers: Binding::RAW,
        },
        Binding {
            number: 144,
            vectors: 1,
            layers: 0,
        },
    ]);
    for link in fixed.links {
        let number = link.binding;
        let (vectors, layers) = match number {
            0..128 => (0, 1),
            128..144 => (0, 0),
            160 if linear => (1, Binding::FLOAT_BUFFER),
            160..168 => (vectors, 1),
            _ => return None,
        };
        bindings.push(Binding {
            number,
            vectors,
            layers,
        });
        registers.slots.push((number, 0));
        registers.heaps.push(HeapBinding {
            number,
            raw: 1,
            constant: 144,
            word: link.word,
            offset: link.offset,
        });
    }
    validate_bindings(&bindings).ok()?;
    let threads = crate::dxil::threads(&words)?;
    Some((
        ComputeShader {
            words: fixed.words,
            threads,
            bindings,
            partition: false,
            sum_pitch: None,
            scatter: None,
            linear: None,
            window: None,
        },
        registers,
    ))
}

// Display packets have a fixed ABI and include validation for buffer strides,
// counter placement and indirect dispatch extents. Preserve that analysis while
// using the same dxil-spirv module on both peers.
#[cfg(feature = "lab")]
pub(super) fn display_slots(
    module: &Shader,
    shader: &mut ComputeShader,
    registers: &[(u32, u32)],
) -> Result<()> {
    let mut map = BTreeMap::new();
    for b in &module.bindings {
        let base: u32 = match b.kind {
            0 => 0,
            1 => 160,
            2 => 144,
            3 => 128,
            4 => 168,
            _ => return Err("invalid display descriptor".into()),
        };
        let number = base.checked_add(b.reg).ok_or("invalid register")?;
        let index = shader
            .bindings
            .iter()
            .enumerate()
            .position(|(i, entry)| {
                registers.get(i).copied().unwrap_or((entry.number, 0)) == (number, b.space)
            })
            .ok_or("missing display register")?;
        if b.count != 1 {
            return Err("display does not support descriptor arrays".into());
        }
        map.insert(b.binding, shader.bindings[index].number);
    }
    let mut words = module.words.clone();
    dxil::remap(&mut words, |b| map.get(&b).copied())?;
    if crate::dxil::threads(&words) != Some(shader.threads) {
        return Err("mismatched D3D12 display group size".into());
    }
    shader.words = words;
    Ok(())
}

#[cfg(feature = "lab")]
pub(super) fn display(bytes: &[u8], module: &Shader) -> Result<(ComputeShader, Registers12)> {
    if let Some((mut shader, registers)) = specialize(bytes, module) {
        // Keep the work budget for guarded loops in the display protocol.
        if let Ok(checked) = compile_mapped(bytes, &mut Registers12::default()) {
            shader.window = checked.window;
        }
        return Ok((shader, registers));
    }
    let mut registers = Registers12::default();
    let mut shader = compile_mapped(bytes, &mut registers)?;
    display_slots(module, &mut shader, &registers.slots)?;
    Ok((shader, registers))
}
