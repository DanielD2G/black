// Direct3D always rasterizes points of one pixel. Vulkan takes the size from
// the last vertex stage, so write it there.
use super::instructions::{emit, ops};

const POINT_SIZE: u32 = 1;

pub(super) fn lower(words: &mut Vec<u32>) -> Result<(), String> {
    let mut float = None;
    let mut entry = 0;
    for op in ops(words) {
        match (op[0] & 65535, &op[1..]) {
            (15, [_, id, ..]) => entry = *id,
            (71, [_, 11, POINT_SIZE]) | (72, [_, _, 11, POINT_SIZE]) => return Ok(()),
            (22, [id, 32]) => float = Some(*id),
            _ => (),
        }
    }
    if entry == 0 {
        return Err("missing D3D12 vertex entry point".into());
    }
    let first = words[3];
    let [size, pointer, one, fresh] = std::array::from_fn(|i| first + i as u32);
    let mut code = words[..5].to_vec();
    code[3] = first + 4;
    let (mut annotated, mut declared) = (false, false);
    // Zero outside the entry point, one before its first label, two inside
    // the block that declares its variables.
    let mut place = 0;
    for op in ops(words) {
        let opcode = op[0] & 65535;
        if opcode == 15 {
            emit(&mut code, 15, &[&op[1..], &[size]].concat());
            continue;
        }
        // Types follow the last annotation.
        if !annotated && matches!(opcode, 19..=39) {
            annotated = true;
            emit(&mut code, 71, &[size, 11, POINT_SIZE]);
        }
        if opcode == 54 {
            if !declared {
                declared = true;
                let float = float.unwrap_or_else(|| {
                    emit(&mut code, 22, &[fresh, 32]);
                    fresh
                });
                emit(&mut code, 32, &[pointer, 3, float]);
                emit(&mut code, 43, &[float, one, 1f32.to_bits()]);
                emit(&mut code, 59, &[pointer, size, 3]);
            }
            place = u32::from(op[2] == entry);
        } else if opcode == 248 && place == 1 {
            place = 2;
        } else if place == 2 && !matches!(opcode, 8 | 59 | 317) {
            place = 0;
            emit(&mut code, 62, &[size, one]);
        }
        code.extend_from_slice(op);
    }
    *words = code;
    Ok(())
}

#[test]
fn the_entry_point_writes_a_size_of_one_after_its_variables() {
    let mut w = vec![0x07230203, 0x10300, 0, 30, 0];
    emit(&mut w, 17, &[1]);
    emit(&mut w, 15, &[0, 9, 0x6e69616d, 0, 7]);
    emit(&mut w, 71, &[7, 11, 0]);
    emit(&mut w, 19, &[1]);
    emit(&mut w, 22, &[2, 32]);
    for function in [8, 9] {
        emit(&mut w, 54, &[1, function, 0, 3]);
        emit(&mut w, 248, &[function + 10]);
        emit(&mut w, 59, &[4, function + 12, 7]);
        emit(&mut w, 253, &[]);
        emit(&mut w, 56, &[]);
    }
    lower(&mut w).unwrap();
    let list: Vec<_> = ops(&w)
        .map(|op| (op[0] & 65535, op[1..].to_vec()))
        .collect();
    let find = |code, args: &[u32]| list.iter().position(|(c, a)| *c == code && a == args);
    assert_eq!(w[3], 34);
    assert!(find(15, &[0, 9, 0x6e69616d, 0, 7, 30]).is_some());
    assert!(find(71, &[30, 11, 1]).unwrap() < find(19, &[1]).unwrap());
    assert!(find(43, &[2, 32, 1f32.to_bits()]).unwrap() < find(54, &[1, 8, 0, 3]).unwrap());
    assert_eq!(
        find(62, &[30, 32]).unwrap(),
        find(59, &[4, 21, 7]).unwrap() + 1
    );
    assert_eq!(list.iter().filter(|(code, _)| *code == 62).count(), 1);
    // A shader that already has a size keeps it.
    let before = w.clone();
    lower(&mut w).unwrap();
    assert_eq!(w, before);
}
