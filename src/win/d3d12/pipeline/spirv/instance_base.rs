// D3D excludes the start instance of a draw from SV_InstanceID, but Vulkan
// adds it to InstanceIndex. Subtract it in the shader, so an indirect draw can
// use the guest's own arguments. Draws with emulated instance rates give each
// run its own first instance instead, and must keep the original shader.
use super::instructions::{emit, ops};

const INSTANCE_INDEX: u32 = 43;
const DRAW_PARAMETERS: u32 = 4427;
const BASE_INSTANCE: u32 = 4425;

/// Returns false, with the shader unchanged, if its input has another shape.
pub(in crate::win::d3d12::pipeline) fn lower(words: &mut Vec<u32>) -> bool {
    let mut index = None;
    let mut pointer = None;
    let mut capable = false;
    for op in ops(words) {
        match (op[0] & 65535, &op[1..]) {
            (17, &[DRAW_PARAMETERS]) => capable = true,
            (71, &[_, 11, BASE_INSTANCE]) => return false,
            (71, &[var, 11, INSTANCE_INDEX]) if index.replace(var).is_some() => return false,
            (59, &[ty, var, 1]) if index == Some(var) => pointer = Some(ty),
            // The index is only ever read as a whole.
            (62 | 65 | 66 | 57, args) if index.is_some_and(|v| args.contains(&v)) => return false,
            _ => (),
        }
    }
    let (Some(index), Some(pointer)) = (index, pointer) else {
        return false;
    };
    let base = words[3];
    let mut next = base + 1;
    let mut code = words[..5].to_vec();
    if !capable {
        emit(&mut code, 17, &[DRAW_PARAMETERS]);
    }
    for op in ops(words) {
        match (op[0] & 65535, &op[1..]) {
            (15, args) => {
                emit(&mut code, 15, &[args, &[base]].concat());
                continue;
            }
            (71, &[var, 11, INSTANCE_INDEX]) if var == index => {
                emit(&mut code, 71, &[base, 11, BASE_INSTANCE]);
            }
            (59, &[_, var, 1]) if var == index => emit(&mut code, 59, &[pointer, base, 1]),
            (61, &[ty, id, var, ..]) if var == index => {
                emit(&mut code, 61, &[ty, next, index]);
                emit(&mut code, 61, &[ty, next + 1, base]);
                emit(&mut code, 130, &[ty, id, next, next + 1]);
                next += 2;
                continue;
            }
            _ => (),
        }
        code.extend_from_slice(op);
    }
    code[3] = next;
    *words = code;
    true
}

#[test]
fn every_read_of_the_instance_index_loses_the_start_instance() {
    let shader = |extra: &[u32]| {
        let mut w = vec![0x07230203, 0x10600, 0, 30, 0];
        emit(&mut w, 17, &[1]);
        emit(&mut w, 15, &[0, 9, 0x6e69616d, 0, 7]);
        emit(&mut w, 71, &[7, 11, 43]);
        emit(&mut w, 21, &[1, 32, 0]);
        emit(&mut w, 32, &[2, 1, 1]);
        emit(&mut w, 59, &[2, 7, 1]);
        emit(&mut w, 54, &[10, 9, 0, 12]);
        emit(&mut w, 61, &[1, 15, 7]);
        emit(&mut w, 61, &[1, 16, 7]);
        w.extend_from_slice(extra);
        w
    };
    let mut w = shader(&[]);
    assert!(lower(&mut w));
    let has = |code: u32, args: &[u32]| ops(&w).any(|o| o[0] & 65535 == code && o[1..] == *args);
    assert_eq!(w[3], 35);
    assert!(has(17, &[4427]) && has(15, &[0, 9, 0x6e69616d, 0, 7, 30]));
    assert!(has(71, &[30, 11, 4425]) && has(59, &[2, 30, 1]));
    assert!(has(130, &[1, 15, 31, 32]) && has(130, &[1, 16, 33, 34]));
    // Lowering twice, or reading through an unknown path, changes nothing.
    let mut again = w.clone();
    assert!(!lower(&mut again));
    assert_eq!(again, w);
    let mut chain = Vec::new();
    emit(&mut chain, 65, &[2, 20, 7, 3]);
    let mut odd = shader(&chain);
    let before = odd.clone();
    assert!(!lower(&mut odd));
    assert_eq!(odd, before);
}
