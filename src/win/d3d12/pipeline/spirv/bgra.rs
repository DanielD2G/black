// When Vulkan can fetch RGBA8 but not BGRA8, keep the guest vertex bytes
// and change only the selected VS input loads. Fetch four lanes even for
// a scalar or float2 signature, since the red component lives in lane 2.
use super::{
    Result,
    instructions::{emit, ops},
};
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::win::d3d12::pipeline) fn lower(words: &mut Vec<u32>, locations: u32) -> Result<()> {
    let mut next = words[3];
    let mut id = || {
        let n = next;
        next += 1;
        n
    };
    let mut targets = BTreeSet::new();
    let mut inputs = BTreeSet::new();
    let mut widths = BTreeMap::new();
    let mut constants = BTreeMap::new();
    let mut float = 0;
    let mut vector = 0;
    let mut pointer = 0;
    let mut code = words[..5].to_vec();
    let mut functions = Vec::new();
    let mut body = false;
    for op in ops(words) {
        match (op[0] & 65535, &op[1..]) {
            (71, &[var, 30, n]) if n < 32 && locations & (1 << n) != 0 => {
                targets.insert(var);
            }
            (22, &[ty, 32]) => {
                float = ty;
                widths.insert(ty, 1);
            }
            (23, &[ty, base, n]) if base == float => {
                if n == 4 {
                    vector = ty;
                }
                widths.insert(ty, n);
            }
            (32, &[ty, 1, base]) if base == vector => pointer = ty,
            (43, &[ty, key, value]) => {
                constants.insert(key, (ty, value));
            }
            (59, &[_, var, 1]) if targets.contains(&var) => {
                inputs.insert(var);
                continue;
            }
            (54, _) if !body => {
                body = true;
                if float == 0 {
                    return Err("missing BGRA vertex input type".into());
                }
                if vector == 0 {
                    vector = id();
                    emit(&mut code, 23, &[vector, float, 4]);
                }
                if pointer == 0 {
                    pointer = id();
                    emit(&mut code, 32, &[pointer, 1, vector]);
                }
                for &var in &inputs {
                    emit(&mut code, 59, &[pointer, var, 1]);
                }
            }
            (65 | 66, &[_, _, var, index]) if inputs.contains(&var) => {
                let &(ty, lane) = constants.get(&index).ok_or("variable BGRA vertex lane")?;
                let channel = *[2, 1, 0, 3]
                    .get(lane as usize)
                    .ok_or("invalid BGRA vertex lane")?;
                let key = id();
                emit(&mut code, 43, &[ty, key, channel]);
                functions.extend_from_slice(&op[..4]);
                functions.push(key);
                continue;
            }
            (61, &[ty, dest, var, ..]) if inputs.contains(&var) => {
                let n = *widths.get(&ty).ok_or("invalid BGRA vertex vector")?;
                let tmp = id();
                functions.extend_from_slice(&[op[0], vector, tmp]);
                functions.extend_from_slice(&op[3..]);
                if n == 1 {
                    emit(&mut functions, 81, &[ty, dest, tmp, 2]);
                } else {
                    emit(
                        &mut functions,
                        79,
                        &[ty, dest, tmp, tmp, 2, 1, 0, 3][..4 + n as usize],
                    );
                }
                continue;
            }
            _ => (),
        }
        if body {
            functions.extend_from_slice(op);
        } else {
            code.extend_from_slice(op);
        }
    }
    code.extend(functions);
    code[3] = next;
    *words = code;
    Ok(())
}

#[test]
fn swaps_red_and_blue_for_both_scalar_and_vector_reads() -> Result<()> {
    let mut w = vec![0x07230203, 0x10300, 0, 16, 0];
    emit(&mut w, 71, &[7, 30, 1]);
    emit(&mut w, 71, &[8, 30, 1]);
    emit(&mut w, 22, &[1, 32]);
    emit(&mut w, 23, &[2, 1, 2]);
    emit(&mut w, 32, &[3, 1, 2]);
    emit(&mut w, 32, &[4, 3, 2]);
    emit(&mut w, 21, &[5, 32, 0]);
    emit(&mut w, 43, &[5, 6, 0]);
    emit(&mut w, 59, &[3, 7, 1]);
    emit(&mut w, 59, &[4, 8, 3]);
    emit(&mut w, 32, &[9, 1, 1]);
    emit(&mut w, 54, &[10, 11, 0, 12]);
    emit(&mut w, 248, &[13]);
    emit(&mut w, 65, &[9, 14, 7, 6]);
    emit(&mut w, 61, &[2, 15, 7]);
    lower(&mut w, 1 << 1)?;
    assert!(ops(&w).any(|op| op[0] & 65535 == 59 && op[1..] == [4, 8, 3]));
    assert!(ops(&w).any(|op| op[0] & 65535 == 43 && op[1..] == [5, 18, 2]));
    assert!(ops(&w).any(|op| op[0] & 65535 == 65 && op[1..] == [9, 14, 7, 18]));
    assert!(ops(&w).any(|op| op[0] & 65535 == 79 && op[1..] == [2, 15, 19, 19, 2, 1]));
    Ok(())
}
