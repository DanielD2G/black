// A driver without vertex Layer can still render array attachments one
// slice at a time. Pass the provoking vertex's layer as a flat varying.
// Kill other fragments before user code, depth, stencil or UAV stores.
use super::{
    instructions::{emit, ops},
    *,
};

pub(super) fn location(stages: &[(u32, &Shader)]) -> Result<Option<u32>> {
    let mut used = 0u32;
    let mut layer = false;
    for &(stage, shader) in stages {
        for op in ops(&shader.words) {
            match (op[0] & 65535, &op[1..]) {
                (71, [_, 11, 9]) if stage == 1 => layer = true,
                (71, [_, 30, n]) if *n < 32 => used |= 1 << n,
                (54, _) => break,
                _ => (),
            }
        }
    }
    if !layer {
        return Ok(None);
    }
    if used == u32::MAX
        || stages.iter().any(|&(s, shader)| {
            s > 1 || s == 1 && shader.bindings.iter().any(|b| matches!(b.kind, 1 | 4))
        })
    {
        return Err("unsupported D3D12 layered vertex outputs".into());
    }
    Ok(Some(used.trailing_ones()))
}

// Depth-only pipelines still need a fragment stage to select the slice.
pub(super) fn depth() -> Shader {
    let mut words = vec![0x07230203, 0x10300, 0, 5, 0];
    emit(&mut words, 17, &[1]);
    emit(&mut words, 14, &[0, 1]);
    emit(&mut words, 15, &[4, 3, 0x6e69616d, 0]);
    emit(&mut words, 16, &[3, 7]);
    emit(&mut words, 19, &[1]);
    emit(&mut words, 33, &[2, 1]);
    emit(&mut words, 54, &[1, 3, 0, 2]);
    emit(&mut words, 248, &[4]);
    emit(&mut words, 253, &[]);
    emit(&mut words, 56, &[]);
    Shader {
        words,
        bindings: Vec::new(),
        uav_components: 0,
    }
}

pub(super) fn lower(words: &mut Vec<u32>, stage: u32, location: u32) -> Result<()> {
    let mut layer = None;
    let mut uint = None;
    let mut boolean = None;
    let mut entry = 0;
    let mut input = None;
    for op in ops(words) {
        match (op[0] & 65535, &op[1..]) {
            (15, [_, id, ..]) => entry = *id,
            (71, [id, 11, 9]) => layer = Some(*id),
            (71, [_, 11, 7 | 8 | 10]) | (16, [_, 9, ..]) => {
                return Err("unsupported D3D12 layered shader mode".into());
            }
            (20, [id]) => boolean = Some(*id),
            (21, [id, 32, 0]) => uint = Some(*id),
            (32, [id, 1, ty]) if Some(*ty) == uint => input = Some(*id),
            (54, _) => break,
            _ => (),
        }
    }
    let mut next = words[3];
    let mut fresh = || {
        let id = next;
        next += 1;
        id
    };
    let mut annotations = Vec::new();
    let mut declarations = Vec::new();
    let mut test = Vec::new();
    let varying = layer.unwrap_or_else(&mut fresh);
    emit(&mut annotations, 71, &[varying, 30, location]);
    emit(&mut annotations, 71, &[varying, 14]);
    if stage == 0 {
        let ty = uint.unwrap_or_else(|| {
            let ty = fresh();
            emit(&mut declarations, 21, &[ty, 32, 0]);
            ty
        });
        let flag = boolean.unwrap_or_else(|| {
            let id = fresh();
            emit(&mut declarations, 20, &[id]);
            id
        });
        if layer.is_none() {
            let ptr = input.unwrap_or_else(|| {
                let id = fresh();
                emit(&mut declarations, 32, &[id, 1, ty]);
                id
            });
            emit(&mut declarations, 59, &[ptr, varying, 1]);
        }
        let [
            block,
            ptr,
            push,
            field,
            zero,
            address,
            slice,
            actual,
            equal,
            keep,
            drop,
        ] = std::array::from_fn(|_| fresh());
        emit(&mut annotations, 71, &[block, 2]);
        emit(&mut annotations, 72, &[block, 0, 35, 0]);
        emit(&mut declarations, 30, &[block, ty]);
        emit(&mut declarations, 32, &[ptr, 9, block]);
        emit(&mut declarations, 59, &[ptr, push, 9]);
        emit(&mut declarations, 32, &[field, 9, ty]);
        emit(&mut declarations, 43, &[ty, zero, 0]);
        emit(&mut test, 65, &[field, address, push, zero]);
        emit(&mut test, 61, &[ty, slice, address]);
        emit(&mut test, 61, &[ty, actual, varying]);
        emit(&mut test, 170, &[flag, equal, slice, actual]);
        emit(&mut test, 247, &[keep, 0]);
        emit(&mut test, 250, &[equal, keep, drop]);
        emit(&mut test, 248, &[drop]);
        emit(&mut test, 252, &[]);
        emit(&mut test, 248, &[keep]);
    }
    let mut out = words[..5].to_vec();
    out[3] = next;
    let mut main = false;
    let mut first = false;
    for op in ops(words) {
        let code = op[0] & 65535;
        if first && !matches!(code, 59 | 8 | 317) {
            out.append(&mut test);
            first = false;
        }
        match (code, &op[1..]) {
            (17, [2 | 5254]) => continue,
            (71, [id, 11, 9] | [id, 14]) if *id == varying => continue,
            (15, args) if layer.is_none() => {
                let mut a = args.to_vec();
                a.push(varying);
                emit(&mut out, 15, &a);
                continue;
            }
            (19..=39, _) => out.append(&mut annotations),
            (54, [_, id, ..]) => {
                out.append(&mut declarations);
                main = *id == entry;
            }
            (248, _) if main => {
                main = false;
                first = true;
            }
            _ => (),
        }
        out.extend_from_slice(op);
    }
    if !test.is_empty() || !annotations.is_empty() {
        return Err("invalid D3D12 layered shader".into());
    }
    *words = out;
    Ok(())
}

#[cfg(test)]
#[test]
fn depth_only_layer_filter_runs_before_writes() -> std::result::Result<(), String> {
    let mut shader = depth();
    lower(&mut shader.words, 0, 3)?;
    let ops = ops(&shader.words).collect::<Vec<_>>();
    assert!(
        ops.iter()
            .any(|w| matches!(w[1..], [_, 30, 3]) && w[0] & 65535 == 71)
    );
    assert!(
        ops.iter()
            .any(|w| matches!(w[1..], [_, _, 9]) && w[0] & 65535 == 59)
    );
    let body: Vec<_> = ops
        .iter()
        .map(|w| w[0] & 65535)
        .skip_while(|&code| code != 248)
        .collect();
    assert_eq!(
        body,
        [248, 65, 61, 61, 170, 247, 250, 248, 252, 248, 253, 56]
    );
    Ok(())
}
