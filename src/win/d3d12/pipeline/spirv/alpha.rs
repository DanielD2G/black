// A8 is stored as R8. Keep alpha itself too, for blending and alpha to coverage.
use super::{
    Result,
    instructions::{Ids, emit, ops},
};

pub(in crate::win::d3d12::pipeline) fn outputs(
    words: &mut Vec<u32>,
    formats: &[u32; 8],
) -> Result<()> {
    if words.is_empty() {
        return Ok(());
    }
    let mut colors = Ids::<bool>::of(words);
    let mut vectors = Ids::<u32>::of(words);
    let mut outputs = Vec::new();
    let mut entry = 0;
    for op in ops(words) {
        match (op[0] & 65535, &op[1..]) {
            (15, [4, main, ..]) => entry = *main,
            (71, &[var, 30, n]) if formats.get(n as usize) == Some(&65) => colors.set(var, true),
            (23, &[ty, _, 4]) => vectors.set(ty, ty),
            (32, &[ptr, 3, ty]) => vectors.set(ptr, vectors.get(ty)),
            (59, &[ptr, var, 3, ..]) if colors.get(var) && vectors.get(ptr) != 0 => {
                outputs.push((var, vectors.get(ptr)));
            }
            (54, _) => break,
            _ => (),
        }
    }
    if entry == 0 {
        return Err("missing A8 fragment entry point".into());
    }
    if outputs.is_empty() {
        return Ok(());
    }
    // Read the finished output so component stores and early returns agree.
    let mut code = words[..5].to_vec();
    let mut main = false;
    let mut next = words[3];
    for op in ops(words) {
        match (op[0] & 65535, &op[1..]) {
            (54, [_, id, ..]) => main = *id == entry,
            (253, _) if main => {
                for &(var, ty) in &outputs {
                    emit(&mut code, 61, &[ty, next, var]);
                    emit(&mut code, 79, &[ty, next + 1, next, next, 3, 1, 2, 3]);
                    emit(&mut code, 62, &[var, next + 1]);
                    next += 2;
                }
            }
            _ => (),
        }
        code.extend(op);
    }
    code[3] = next;
    *words = code;
    Ok(())
}
