// The initial fragment helper mask is a core Vulkan input. DXIL wave ops
// may query it even in a shader that never demotes an invocation. Only in
// that case is the input equal to the live value at every query.
use super::instructions::{emit, ops};

pub(super) fn lower(words: &mut Vec<u32>) {
    const DEMOTE: u32 = 5379;
    if !ops(words)
        .take_while(|op| op[0] & 65535 == 17)
        .any(|op| op[1..] == [DEMOTE])
    {
        return;
    }
    let (mut boolean, mut input, mut builtin) = (0, 0, 0);
    let mut query = false;
    for op in ops(words) {
        match (op[0] & 65535, &op[1..]) {
            (5380, _) => return,
            (5381, _) => query = true,
            (71, &[var, 11, 23]) => builtin = var,
            (20, &[ty]) => boolean = ty,
            (32, &[ty, 1, value]) if value == boolean => input = ty,
            _ => (),
        }
    }
    if !query || boolean == 0 {
        return;
    }
    let mut code = words[..5].to_vec();
    let new = builtin == 0;
    if new {
        builtin = code[3];
        code[3] += 1;
    }
    let mut decorate = new;
    let mut declare = new;
    for op in ops(words) {
        let opcode = op[0] & 65535;
        if decorate && (19..=39).contains(&opcode) {
            emit(&mut code, 71, &[builtin, 11, 23]);
            decorate = false;
        }
        if declare && opcode == 54 {
            if input == 0 {
                input = code[3];
                code[3] += 1;
                emit(&mut code, 32, &[input, 1, boolean]);
            }
            emit(&mut code, 59, &[input, builtin, 1]);
            declare = false;
        }
        match (opcode, &op[1..]) {
            (17, &[DEMOTE]) => (),
            (10, name)
                if name
                    .iter()
                    .flat_map(|w| w.to_le_bytes())
                    .take_while(|&b| b != 0)
                    .eq(b"SPV_EXT_demote_to_helper_invocation".iter().copied()) => {}
            (15, [4, ..]) if new => {
                code.push(op[0] + (1 << 16));
                code.extend_from_slice(&op[1..]);
                code.push(builtin);
            }
            (5381, &[ty, id]) => emit(&mut code, 61, &[ty, id, builtin]),
            _ => code.extend_from_slice(op),
        }
    }
    *words = code;
}

#[test]
fn only_replace_queries_of_a_constant_helper_mask() {
    let mut words = vec![0, 0, 0, 6, 0];
    for (op, operands) in [
        (17, &[5379][..]),
        (15, &[4, 1, 0]),
        (20, &[2]),
        (54, &[3, 1, 0, 4]),
        (5381, &[2, 5]),
    ] {
        emit(&mut words, op, operands);
    }
    let mut dynamic = words.clone();
    emit(&mut dynamic, 5380, &[]);
    let original = dynamic.clone();
    lower(&mut dynamic);
    assert_eq!(dynamic, original);
    lower(&mut words);
    assert_eq!(words[3], 8);
    assert!(ops(&words).any(|op| op[1..] == [4, 1, 0, 6]));
    assert!(ops(&words).any(|op| op[1..] == [6, 11, 23]));
    assert!(ops(&words).any(|op| op[1..] == [2, 5, 6]));
    assert!(ops(&words).all(|op| !matches!(op[0] & 65535, 17 | 5381)));
}
