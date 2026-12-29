// D3D writes the second blend source as color 1. Vulkan names it index 1 of
// color 0.
use super::{
    Result,
    instructions::{emit, ops},
};

pub(super) fn lower(words: &mut Vec<u32>) -> Result<()> {
    let outputs: Vec<_> = ops(words)
        .filter(|op| op[0] & 65535 == 59 && op.get(3) == Some(&3))
        .map(|op| op[2])
        .collect();
    let mut code = words[..5].to_vec();
    let mut found = false;
    for op in ops(words) {
        match *op {
            [head, var, 30, 1] if head & 65535 == 71 && outputs.contains(&var) => {
                emit(&mut code, 71, &[var, 30, 0]);
                emit(&mut code, 71, &[var, 32, 1]);
                found = true;
            }
            _ => code.extend_from_slice(op),
        }
    }
    if !found {
        return Err("dual source blending without a second color".into());
    }
    *words = code;
    Ok(())
}

#[test]
fn only_the_second_color_changes_its_index() -> Result<()> {
    let mut w = vec![0x07230203, 0x10300, 0, 16, 0];
    emit(&mut w, 71, &[7, 30, 0]);
    emit(&mut w, 71, &[8, 30, 1]);
    emit(&mut w, 71, &[9, 30, 1]);
    emit(&mut w, 59, &[3, 7, 3]);
    emit(&mut w, 59, &[3, 8, 3]);
    emit(&mut w, 59, &[4, 9, 1]);
    lower(&mut w)?;
    let found: Vec<_> = ops(&w).filter(|op| op[0] & 65535 == 71).collect();
    let at = |var, key, value| [4 << 16 | 71, var, key, value];
    assert_eq!(
        found,
        [at(7, 30, 0), at(8, 30, 0), at(8, 32, 1), at(9, 30, 1)]
    );
    assert!(lower(&mut w).is_err());
    Ok(())
}
