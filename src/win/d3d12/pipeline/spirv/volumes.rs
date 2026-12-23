// A portable Vulkan storage view addresses an entire mip. Translate Z in
// the shader so intersecting D3D12 views (including atomics) share texels.
// Each stage has a read-only SSBO. Its directory uses the linked binding
// numbers, and each entry points to (FirstWSlice, WSize) pairs, indexed by
// the same compact descriptor index as the image itself.
use super::*;
use crate::hash::{NumberSet, Numbers};

pub(super) fn bind(
    writes: &mut Vec<Write>,
    data: &mut Vec<u32>,
    first: usize,
    count: usize,
    slots: &[Binding],
    windows: &[[u32; 2]],
) {
    if count == 0 {
        return;
    }
    data.clear();
    data.resize(first, 0);
    for w in writes.iter_mut() {
        let d = &mut w.item.sampler;
        if d[1] != 8 || d[6] != 8 || d[7] == 0 {
            continue;
        }
        let slot = w.binding as usize;
        if data[slot] == 0 {
            data[slot] = data.len() as u32;
        }
        let at = data[slot] as usize + 2 * w.element as usize;
        data.resize(data.len().max(at + 2), 0);
        data[at..at + 2].copy_from_slice(&d[4..6]);
        d[4] = 0;
        d[5] = d[7];
    }
    // Heap arrays share one list of windows, indexed like their images.
    if !windows.is_empty() {
        let base = data.len() as u32;
        data.extend_from_slice(windows.as_flattened());
        for (i, _) in slots
            .iter()
            .enumerate()
            .filter(|(_, b)| b.count == u32::MAX && b.descriptor == 3)
        {
            data[i] = base;
        }
    }
    for binding in first..first + count {
        writes.push(Write {
            binding: binding as u32,
            element: 0,
            item: Bound12 {
                resource: data.as_ptr().cast(),
                format: (data.len() * 4) as u32,
                sampler: [0; 13],
            },
        });
    }
}

fn emit(code: &mut Vec<u32>, op: u32, args: &[u32]) {
    code.push(op | ((args.len() as u32 + 1) << 16));
    code.extend(args);
}

pub(super) fn lower(words: &mut Vec<u32>, binding: u32) -> Result<bool> {
    let mut uint = 0;
    let mut boolean = 0;
    let mut uint3 = 0;
    let mut types = 0;
    let mut pos = 5;
    let mut images = NumberSet::default();
    let mut variables = Numbers::default();
    let mut slots = Numbers::default();
    while pos < words.len() {
        let len = (words[pos] >> 16) as usize;
        if len == 0 || pos + len > words.len() {
            return Err("invalid SPIR-V volume declaration".into());
        }
        let inst = &words[pos..pos + len];
        if types == 0 && matches!(inst[0] & 65535, 19..=39) {
            types = pos;
        }
        match (inst[0] & 65535, inst) {
            (20, [_, id]) => boolean = *id,
            (21, [_, id, 32, 0]) => uint = *id,
            (23, [_, id, t, 3]) if *t == uint => uint3 = *id,
            (25, [_, id, _, 2, _, _, _, 2, ..]) => {
                images.insert(*id);
            }
            (28 | 29, [_, id, t, ..]) | (32, [_, id, 0, t]) if images.contains(t) => {
                images.insert(*id);
            }
            (71, [_, id, 33, slot]) => {
                slots.insert(*id, *slot);
            }
            (59, [_, t, var, 0, ..]) if images.contains(t) => {
                let slot = *slots.get(var).ok_or("missing volume binding")?;
                variables.insert(*var, (slot, None));
            }
            (54, _) => break,
            _ => {}
        }
        pos += len;
    }
    if variables.is_empty() {
        return Ok(false);
    }
    if types == 0 || words[1] > 0x10300 || pos == words.len() {
        return Err("unsupported SPIR-V volume module layout".into());
    }
    let mut bound = words[3];
    let mut id = || {
        bound += 1;
        bound - 1
    };
    let mut decl = Vec::new();
    let mut decor = Vec::new();
    if uint == 0 {
        uint = id();
        emit(&mut decl, 21, &[uint, 32, 0]);
    }
    if uint3 == 0 {
        uint3 = id();
        emit(&mut decl, 23, &[uint3, uint, 3]);
    }
    if boolean == 0 {
        boolean = id();
        emit(&mut decl, 20, &[boolean]);
    }
    let (array, block, ptr, scalar, map) = (id(), id(), id(), id(), id());
    emit(&mut decor, 71, &[array, 6, 4]);
    emit(&mut decor, 71, &[block, 2]);
    emit(&mut decor, 72, &[block, 0, 35, 0]);
    emit(&mut decor, 72, &[block, 0, 24]);
    emit(&mut decor, 71, &[map, 34, 0]);
    emit(&mut decor, 71, &[map, 33, binding]);
    emit(&mut decl, 29, &[array, uint]);
    emit(&mut decl, 30, &[block, array]);
    emit(&mut decl, 32, &[ptr, 12, block]);
    emit(&mut decl, 32, &[scalar, 12, uint]);
    emit(&mut decl, 59, &[ptr, map, 12]);
    let (zero, one, invalid) = (id(), id(), id());
    for (key, v) in [(zero, 0), (one, 1), (invalid, u32::MAX)] {
        emit(&mut decl, 43, &[uint, key, v]);
    }
    let mut body = Vec::new();
    let start = pos;
    while pos < words.len() {
        let len = (words[pos] >> 16) as usize;
        if len == 0 || pos + len > words.len() {
            return Err("invalid SPIR-V volume operation".into());
        }
        let inst = &words[pos..pos + len];
        pos += len;
        let op = inst[0] & 65535;
        match (op, inst) {
            (65 | 66, [_, _, out, base, index, ..]) if variables.contains_key(base) => {
                variables.insert(*out, (variables[base].0, Some(*index)));
            }
            (61 | 83, [_, _, out, base, ..]) if variables.contains_key(base) => {
                variables.insert(*out, variables[base]);
            }
            _ => {}
        }
        let image = match op {
            99 if len >= 4 => 1,
            60 | 98 if len >= 5 => 3,
            104 if len == 4 => 3,
            _ => {
                body.extend(inst);
                continue;
            }
        };
        let Some(&(slot, element)) = variables.get(&inst[image]) else {
            body.extend(inst);
            continue;
        };
        let (key, address, base) = (id(), id(), id());
        emit(&mut decl, 43, &[uint, key, slot]);
        emit(&mut body, 65, &[scalar, address, map, zero, key]);
        emit(&mut body, 61, &[uint, base, address]);
        let base = if let Some(index) = element {
            let (index32, bytes, at) = (id(), id(), id());
            emit(&mut body, 124, &[uint, index32, index]);
            emit(&mut body, 196, &[uint, bytes, index32, one]);
            emit(&mut body, 128, &[uint, at, base, bytes]);
            at
        } else {
            base
        };
        let (next, size_ptr, depth) = (id(), id(), id());
        emit(&mut body, 128, &[uint, next, base, one]);
        emit(&mut body, 65, &[scalar, size_ptr, map, zero, next]);
        emit(&mut body, 61, &[uint, depth, size_ptr]);
        if op == 104 {
            // GetDimensions returns the view depth, even when the physical
            // image extends beyond it. Preserve the signedness of the result.
            let (physical, dims, adjusted) = (id(), id(), id());
            emit(&mut body, 104, &[inst[1], physical, inst[3]]);
            emit(&mut body, 124, &[uint3, dims, physical]);
            emit(&mut body, 82, &[uint3, adjusted, depth, dims, 2]);
            emit(&mut body, 124, &[inst[1], inst[2], adjusted]);
        } else {
            let (origin_ptr, origin, xyz, z, inside, sum, bounded, coord) =
                (id(), id(), id(), id(), id(), id(), id(), id());
            emit(&mut body, 65, &[scalar, origin_ptr, map, zero, base]);
            emit(&mut body, 61, &[uint, origin, origin_ptr]);
            emit(&mut body, 124, &[uint3, xyz, inst[image + 1]]);
            emit(&mut body, 81, &[uint, z, xyz, 2]);
            emit(&mut body, 176, &[boolean, inside, z, depth]);
            emit(&mut body, 128, &[uint, sum, origin, z]);
            emit(&mut body, 169, &[uint, bounded, inside, sum, invalid]);
            emit(&mut body, 82, &[uint3, coord, bounded, xyz, 2]);
            body.extend(&inst[..=image]);
            body.push(coord);
            body.extend(&inst[image + 2..]);
        }
    }
    words.truncate(start);
    words[3] = bound;
    words.splice(types..types, decor);
    words.extend(decl);
    words.extend(body);
    Ok(true)
}

#[test]
fn overlapping_descriptors_share_the_parent_and_keep_relative_bounds() {
    let window = |binding, element, first, depth| Write {
        binding,
        element,
        item: Bound12 {
            resource: std::ptr::null(),
            format: 41,
            sampler: [41, 8, 1, 1, first, depth, 8, 8, 0, 0, 0, 0, 0],
        },
    };
    let mut writes = vec![window(0, 0, 1, 3), window(0, 1, 2, 4), window(1, 0, 0, 8)];
    let mut data = Vec::new();
    bind(&mut writes, &mut data, 2, 1, &[], &[]);
    assert_eq!(data, [2, 6, 1, 3, 2, 4, 0, 8]);
    for w in &writes[..3] {
        assert_eq!(w.item.sampler[4..6], [0, 8]);
    }
    assert_eq!(writes[3].item.format, 32);
}
