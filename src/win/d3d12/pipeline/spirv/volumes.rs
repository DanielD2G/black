// A portable Vulkan storage view addresses an entire mip. Translate Z in
// the shader so intersecting D3D12 views (including atomics) share texels.
// Each stage has a read-only SSBO. The linker assigns an offset to each
// image that can need a window. Single images keep (FirstWSlice, WSize) directly in their entry,
// avoiding a dependent buffer load. An array entry points at pairs indexed
// by the same compact descriptor index as the image. Multisampled SRVs
// use the second word for the logical count when two samples share storage.
use super::*;
use crate::hash::Numbers;

// Vulkan disallows component swizzles on storage views. A8 uses the
// otherwise empty high bit of FirstWSlice, including for 1D and 2D.
const ALPHA: u32 = 1 << 31;

#[derive(Clone, Copy, Default)]
struct Kind {
    volume: bool,
    floating: bool,
    multisampled: bool,
}

pub(super) fn window(item: &mut Bound12) -> [u32; 2] {
    let d = &mut item.sampler;
    let mut pair = [0; 2];
    if d[1] == 8 && d[7] != 0 {
        pair.copy_from_slice(&d[4..6]);
        d[4] = 0;
        d[5] = d[7];
    }
    if item.format == 65 {
        pair[0] |= ALPHA;
    }
    pair
}

// At most 256 bindings, and at most two words per binding. Reserve no
// space for buffers, samplers or reads in stages without multisampling.
// The one-based offset leaves zero for a binding with no window.
pub(super) fn plan(slots: &[Binding], info: &mut [SlotInfo], multisampled: u32) -> usize {
    let mut words = 0;
    for (binding, slot) in slots.iter().zip(info) {
        if binding.descriptor == 3
            || (binding.descriptor == 2 && multisampled & (1 << binding.stage) != 0)
        {
            slot.window = std::num::NonZeroU16::new(words + 1);
            words += if binding.count == 1 { 2 } else { 1 };
        }
    }
    usize::from(words)
}

pub(super) fn bind(
    writes: &mut Vec<Write>,
    data: &mut Vec<u32>,
    pipeline: &Pipeline,
    windows: [&[[u32; 2]]; 2],
) {
    if pipeline.volume_sets == 0 {
        return;
    }
    let first = pipeline.slots.len() + pipeline.indirect.len();
    fill(
        writes,
        data,
        &pipeline.slots,
        &pipeline.info,
        pipeline.window_words,
        windows,
    );
    for binding in first..first + pipeline.volume_sets {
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

fn fill(
    writes: &mut [Write],
    data: &mut Vec<u32>,
    slots: &[Binding],
    info: &[SlotInfo],
    words: usize,
    windows: [&[[u32; 2]]; 2],
) {
    data.clear();
    data.resize(words, 0);
    for w in writes.iter_mut() {
        let slot = w.binding as usize;
        let d = &w.item.sampler;
        let ms = matches!(d[1], 6 | 7) && d[6] == 4;
        let Some(word) = info.get(slot).and_then(|s| s.window) else {
            continue;
        };
        let binding = &slots[slot];
        if !ms && binding.descriptor != 3 {
            continue;
        }
        let entry = usize::from(word.get() - 1);
        let at = if binding.count == 1 {
            entry
        } else {
            if data[entry] == 0 {
                data[entry] = data.len() as u32;
            }
            let at = data[entry] as usize + 2 * w.element as usize;
            data.resize(data.len().max(at + 2), 0);
            at
        };
        let pair = if ms { [0, d[7]] } else { window(&mut w.item) };
        data[at..at + 2].copy_from_slice(&pair);
    }
    // Heap arrays share one list of windows, indexed like their images.
    for (descriptor, windows) in [3, 2].into_iter().zip(windows) {
        if windows.is_empty() {
            continue;
        }
        let base = data.len() as u32;
        for (i, _) in slots
            .iter()
            .enumerate()
            .filter(|(_, b)| b.count == u32::MAX && b.descriptor == descriptor)
        {
            if let Some(word) = info[i].window {
                if data.len() == base as usize {
                    data.extend_from_slice(windows.as_flattened());
                }
                data[usize::from(word.get() - 1)] = base;
            }
        }
    }
}

fn emit(code: &mut Vec<u32>, op: u32, args: &[u32]) {
    code.push(op | ((args.len() as u32 + 1) << 16));
    code.extend(args);
}

pub(super) fn lower(
    words: &mut Vec<u32>,
    binding: u32,
    paired: bool,
    layout: &[Binding],
    info: &[SlotInfo],
) -> Result<bool> {
    let mut uint = 0;
    let mut boolean = 0;
    let mut uint3 = 0;
    let mut types = 0;
    let mut pos = 5;
    let mut images = Numbers::default();
    let (mut float, mut float4, mut bool4) = (0, 0, 0);
    let mut variables = Numbers::default();
    let mut slots = Numbers::default();
    // For A8, only red changes, to the alpha of the original vector. A store
    // with equal red and alpha needs neither a shuffle nor the format lookup.
    let mut red_is_alpha = instructions::Ids::<bool>::of(words);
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
            (22, [_, id, 32]) => float = *id,
            (23, [_, id, t, 4]) if *t == float => float4 = *id,
            (23, [_, id, t, 4]) if *t == boolean => bool4 = *id,
            (25, [_, id, _, 1, _, _, 1, 1, ..]) if paired => {
                let kind = Kind {
                    multisampled: true,
                    ..Default::default()
                };
                images.insert(*id, kind);
            }
            (25, [_, id, t, dim @ 0..=2, _, _, _, 2, ..]) if *dim == 2 || *t == float => {
                let kind = Kind {
                    volume: *dim == 2,
                    floating: *t == float,
                    multisampled: false,
                };
                images.insert(*id, kind);
            }
            (28 | 29, [_, id, t, ..]) | (32, [_, id, 0, t]) if images.contains_key(t) => {
                images.insert(*id, images[t]);
            }
            (71, [_, id, 33, slot]) => {
                slots.insert(*id, *slot);
            }
            (59, [_, t, var, 0, ..]) if images.contains_key(t) => {
                let slot = *slots.get(var).ok_or("missing volume binding")?;
                variables.insert(*var, (slot, None, images[t]));
            }
            (46, [_, ty, id]) if *ty == float4 => red_is_alpha.set(*id, true),
            (44, [_, ty, id, red, _, _, alpha]) if *ty == float4 && red == alpha => {
                red_is_alpha.set(*id, true);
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
    let (flag, mask, black) = (id(), id(), id());
    emit(&mut decl, 43, &[uint, flag, ALPHA]);
    emit(&mut decl, 43, &[uint, mask, !ALPHA]);
    if float4 != 0 {
        if bool4 == 0 {
            bool4 = id();
            emit(&mut decl, 23, &[bool4, boolean, 4]);
        }
        emit(&mut decl, 46, &[float4, black]);
    }
    let mut body = Vec::new();
    let mut changed = false;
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
            (80, [_, ty, id, red, _, _, alpha]) if *ty == float4 && red == alpha => {
                red_is_alpha.set(*id, true);
            }
            (65 | 66, [_, _, out, base, index, ..]) if variables.contains_key(base) => {
                variables.insert(*out, (variables[base].0, Some(*index), variables[base].2));
            }
            (61 | 83, [_, _, out, base, ..]) if variables.contains_key(base) => {
                variables.insert(*out, variables[base]);
            }
            _ => {}
        }
        let image = match op {
            99 if len >= 4 => 1,
            60 | 98 if len >= 5 => 3,
            104 | 107 if len == 4 => 3,
            95 | 313 if len >= 7 && inst[5] & 64 != 0 => 3,
            _ => {
                body.extend(inst);
                continue;
            }
        };
        let Some(&(slot, element, kind)) = variables.get(&inst[image]) else {
            body.extend(inst);
            continue;
        };
        let volume = kind.volume;
        let swizzle =
            kind.floating && float4 != 0 && (op == 98 || (op == 99 && !red_is_alpha.get(inst[3])));
        let sample = kind.multisampled && matches!(op, 95 | 107 | 313);
        if !(volume && matches!(op, 60 | 98 | 99 | 104) || swizzle || sample) {
            body.extend(inst);
            continue;
        }
        changed = true;
        let word = info
            .get(slot as usize)
            .and_then(|s| s.window)
            .ok_or("missing image window slot")?;
        let key = id();
        emit(&mut decl, 43, &[uint, key, u32::from(word.get() - 1)]);
        let base = if layout[slot as usize].count == 1 {
            key
        } else {
            let (address, base) = (id(), id());
            emit(&mut body, 65, &[scalar, address, map, zero, key]);
            emit(&mut body, 61, &[uint, base, address]);
            base
        };
        let base = if let Some(index) = element {
            let (index32, bytes, at) = (id(), id(), id());
            emit(&mut body, 124, &[uint, index32, index]);
            emit(&mut body, 196, &[uint, bytes, index32, one]);
            emit(&mut body, 128, &[uint, at, base, bytes]);
            at
        } else {
            base
        };
        let depth = id();
        if volume || sample {
            let (next, size_ptr) = (id(), id());
            emit(&mut body, 128, &[uint, next, base, one]);
            emit(&mut body, 65, &[scalar, size_ptr, map, zero, next]);
            emit(&mut body, 61, &[uint, depth, size_ptr]);
        }
        if op == 107 {
            emit(&mut body, 124, &[inst[1], inst[2], depth]);
            continue;
        }
        if sample {
            // Sample follows any Bias, Lod, Grad (two operands) and offsets.
            let at = 6 + (inst[5] & 63).count_ones() as usize + usize::from(inst[5] & 4 != 0);
            let index = *inst.get(at).ok_or("missing multisample index")?;
            let (low, eight, logical, pair, physical, folded) =
                (id(), id(), id(), id(), id(), id());
            // Only bit 2 aliases. Keep out-of-bounds indices out of range.
            emit(&mut decl, 43, &[uint, low, !4]);
            emit(&mut decl, 43, &[uint, eight, 8]);
            emit(&mut body, 124, &[uint, logical, index]);
            emit(&mut body, 170, &[boolean, pair, depth, eight]);
            emit(&mut body, 199, &[uint, folded, logical, low]);
            emit(&mut body, 169, &[uint, physical, pair, folded, logical]);
            body.extend(&inst[..at]);
            body.push(physical);
            body.extend(&inst[at + 1..]);
            continue;
        }
        if op == 104 {
            // GetDimensions returns the view depth, even when the physical
            // image extends beyond it. Preserve the signedness of the result.
            let (physical, dims, adjusted) = (id(), id(), id());
            emit(&mut body, 104, &[inst[1], physical, inst[3]]);
            emit(&mut body, 124, &[uint3, dims, physical]);
            emit(&mut body, 82, &[uint3, adjusted, depth, dims, 2]);
            emit(&mut body, 124, &[inst[1], inst[2], adjusted]);
            continue;
        }
        let (origin_ptr, raw) = (id(), id());
        emit(&mut body, 65, &[scalar, origin_ptr, map, zero, base]);
        emit(&mut body, 61, &[uint, raw, origin_ptr]);
        let mut coord = inst[image + 1];
        if volume {
            let (origin, xyz, z, inside, sum, bounded) = (id(), id(), id(), id(), id(), id());
            emit(&mut body, 199, &[uint, origin, raw, mask]);
            emit(&mut body, 124, &[uint3, xyz, coord]);
            emit(&mut body, 81, &[uint, z, xyz, 2]);
            emit(&mut body, 176, &[boolean, inside, z, depth]);
            emit(&mut body, 128, &[uint, sum, origin, z]);
            emit(&mut body, 169, &[uint, bounded, inside, sum, invalid]);
            coord = id();
            emit(&mut body, 82, &[uint3, coord, bounded, xyz, 2]);
        }
        let mut alpha = 0;
        if swizzle {
            let test = id();
            alpha = id();
            emit(&mut body, 174, &[boolean, test, raw, flag]);
            emit(&mut body, 80, &[bool4, alpha, test, test, test, test]);
        }
        if swizzle && op == 99 {
            let (v, red, texel) = (inst[3], id(), id());
            emit(&mut body, 79, &[float4, red, v, v, 3, 1, 2, 3]);
            emit(&mut body, 169, &[float4, texel, alpha, red, v]);
            body.extend([inst[0], inst[1], coord, texel]);
            body.extend(&inst[4..]);
        } else if swizzle {
            let (v, rgba) = (id(), id());
            body.extend([inst[0], inst[1], v, inst[3], coord]);
            body.extend(&inst[5..]);
            emit(&mut body, 79, &[float4, rgba, black, v, 0, 0, 0, 4]);
            emit(&mut body, 169, &[float4, inst[2], alpha, rgba, v]);
        } else {
            body.extend(&inst[..=image]);
            body.push(coord);
            body.extend(&inst[image + 2..]);
        }
    }
    if !changed {
        return Ok(false);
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
    let slots = [2, 1].map(|count| Binding {
        descriptor: 3,
        count,
        ..Default::default()
    });
    let mut info = [SlotInfo::default(); 2];
    let words = plan(&slots, &mut info, 0);
    fill(&mut writes, &mut data, &slots, &info, words, [&[], &[]]);
    assert_eq!(data, [3, 0, 8, 1, 3, 2, 4]);
    for w in &writes[..3] {
        assert_eq!(w.item.sampler[4..6], [0, 8]);
    }
}

#[test]
fn storage_swizzle_follows_each_array_element_and_preserves_slice_offsets() {
    let mut item = Bound12 {
        resource: std::ptr::null(),
        format: 65,
        sampler: [65, 8, 0, 1, 2, 5, 8, 12, 0, 0, 0, 0, 0],
    };
    assert_eq!(window(&mut item), [ALPHA | 2, 5]);
    assert_eq!(item.sampler[4..6], [0, 12]);
    item.sampler = [0; 13];
    assert_eq!(window(&mut item), [ALPHA, 0]);
    item.format = 61;
    assert_eq!(window(&mut item), [0, 0]);
}

#[test]
fn fixed_images_and_resident_arrays_use_independent_windows() {
    let image = |stage, descriptor, count| Binding {
        stage,
        descriptor,
        count,
        ..Default::default()
    };
    let slots = [
        image(0, 2, u32::MAX),
        image(0, 6, 1),
        image(0, 3, 1),
        image(0, 3, u32::MAX),
        image(1, 2, 1),
        image(1, 3, u32::MAX),
    ];
    let mut info = [SlotInfo::default(); 6];
    let words = plan(&slots, &mut info, 1 << 1);
    assert_eq!(words, 6);
    let write = |binding, format, sampler| Write {
        binding,
        element: 0,
        item: Bound12 {
            resource: std::ptr::null(),
            format,
            sampler,
        },
    };
    let mut writes = [
        write(2, 65, [0; 13]),
        write(4, 41, [41, 6, 0, 0, 0, 0, 4, 8, 0, 0, 0, 0, 0]),
    ];
    let mut data = vec![u32::MAX; 32];
    fill(
        &mut writes,
        &mut data,
        &slots,
        &info,
        words,
        [&[[3, 8], [ALPHA, 0]], &[[9, 9]]],
    );
    assert_eq!(data, [ALPHA, 0, 6, 0, 8, 6, 3, 8, ALPHA, 0]);
}

#[test]
fn an_image_store_can_leave_equal_red_and_alpha_in_place() {
    let layout = [Binding {
        stage: 5,
        descriptor: 3,
        count: 1,
        ..Default::default()
    }];
    let mut info = [SlotInfo::default()];
    assert_eq!(plan(&layout, &mut info, 0), 2);
    for (kind, alpha, dim, swizzle, slice) in [
        (46, 0, 1, false, false),
        (44, 9, 1, false, false),
        (44, 10, 1, true, false),
        (80, 9, 0, false, false),
        (80, 9, 1, false, false),
        (80, 10, 1, true, false),
        (80, 9, 2, false, true),
        (80, 10, 2, true, true),
    ] {
        let mut w = vec![0x07230203, 0x10300, 0, 20, 0];
        emit(&mut w, 71, &[5, 33, 0]);
        emit(&mut w, 22, &[1, 32]);
        emit(&mut w, 23, &[2, 1, 4]);
        emit(&mut w, 25, &[3, 1, dim, 0, 0, 0, 2, 0]);
        emit(&mut w, 32, &[4, 0, 3]);
        emit(&mut w, 59, &[4, 5, 0]);
        emit(&mut w, 43, &[1, 9, 0]);
        emit(&mut w, 43, &[1, 10, 1.0f32.to_bits()]);
        let rgba = [2, 11, 9, 10, 10, alpha];
        if kind == 44 {
            emit(&mut w, kind, &rgba);
        } else if kind == 46 {
            emit(&mut w, kind, &[2, 11]);
        }
        emit(&mut w, 54, &[6, 7, 0, 8]);
        emit(&mut w, 61, &[3, 12, 5]);
        if kind == 80 {
            emit(&mut w, kind, &rgba);
        }
        emit(&mut w, 99, &[12, 13, 11]);
        let before = w.clone();
        assert_eq!(
            lower(&mut w, 1, false, &layout, &info).unwrap(),
            swizzle || slice
        );
        let store = instructions::ops(&w).find(|i| i[0] & 65535 == 99).unwrap();
        assert_eq!(store[2] != 13, slice);
        assert_eq!(store[3] != 11, swizzle);
        if !swizzle && !slice {
            assert_eq!(before, w);
        }
    }
}
