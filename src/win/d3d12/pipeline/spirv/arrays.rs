use super::{
    Binding,
    instructions::{Ids, emit, ops},
};

// Two 128-image arrays fill the ordinary sampled-image budget on MoltenVK.
// Leave room for the other bindings and avoid resolving whole banks at a draw.
const LARGE: u32 = 64;
fn large(b: &Binding) -> bool {
    b.count > LARGE && b.count != u32::MAX
}

/// Turn the outer descriptor array into a runtime array. The sampling plan has
/// already checked and saved the size that the shader declared.
pub(super) fn lower(words: &mut Vec<u32>, slots: &mut [Binding]) {
    if !slots.iter().any(large) {
        return;
    }
    let name = b"SPV_EXT_descriptor_indexing\0";
    let extension: [u32; 7] =
        std::array::from_fn(|i| u32::from_le_bytes(name.as_chunks::<4>().0[i]));
    let (mut capability, mut declared) = (false, false);
    let mut bindings = Ids::<Option<u32>>::of(words);
    let mut arrays = Ids::<bool>::of(words);
    let mut pointers = Ids::<u32>::of(words);
    let mut uses = Vec::new();
    let mut keep = Vec::new();
    for op in ops(words) {
        match (op[0] & 65535, op) {
            (17, [_, 5302]) => capability = true,
            (10, [_, name @ ..]) if name == extension => declared = true,
            (71, [_, var, 33, b]) => bindings.set(*var, Some(*b)),
            (28, [_, id, element, _]) => {
                arrays.set(*id, true);
                keep.push(*element);
            }
            (29, [_, _, element]) => keep.push(*element),
            (30 | 33, [_, _, members @ ..]) => keep.extend_from_slice(members),
            (32, [_, id, 0 | 2 | 12, element]) => pointers.set(*id, *element),
            (32, [_, _, _, element]) => keep.push(*element),
            (59, [_, ptr, var, ..]) if arrays.get(pointers.get(*ptr)) => {
                let array = pointers.get(*ptr);
                if let Some(binding) = bindings.get(*var)
                    && slots.iter().any(|s| s.binding == binding && large(s))
                {
                    uses.push((binding, array));
                } else {
                    keep.push(array);
                }
            }
            (54, _) => break,
            _ => {}
        }
    }
    // One binding can have variables for several element widths, and two
    // bindings can share an array type. Keep or convert the whole group.
    while let Some(&(binding, _)) = uses.iter().find(|(_, array)| keep.contains(array)) {
        uses.retain(|&(b, array)| {
            if b == binding {
                keep.push(array);
            }
            b != binding
        });
    }
    if uses.is_empty() {
        return;
    }
    for slot in slots {
        if uses.iter().any(|&(b, _)| b == slot.binding) {
            slot.count = u32::MAX;
        }
    }
    let mut out = words[..5].to_vec();
    out.reserve(words.len());
    if !capability {
        emit(&mut out, 17, &[5302]);
    }
    for op in ops(words) {
        let code = op[0] & 65535;
        if code != 17 && !declared {
            emit(&mut out, 10, &extension);
            declared = true;
        }
        if code == 28 && op.len() == 4 && uses.iter().any(|&(_, id)| id == op[1]) {
            emit(&mut out, 29, &op[1..3]);
        } else {
            out.extend_from_slice(op);
        }
    }
    *words = out;
}

#[test]
fn shared_descriptor_types_change_once_and_members_keep_their_size() {
    let mut words = vec![0x07230203, 0x10300, 0, 20, 0];
    emit(&mut words, 17, &[1]);
    emit(&mut words, 14, &[0, 1]);
    emit(&mut words, 71, &[6, 33, 2]);
    emit(&mut words, 71, &[7, 33, 3]);
    emit(&mut words, 71, &[8, 33, 2]);
    emit(&mut words, 28, &[4, 1, 3]);
    emit(&mut words, 32, &[5, 0, 4]);
    emit(&mut words, 59, &[5, 6, 0]);
    emit(&mut words, 59, &[5, 7, 0]);
    emit(&mut words, 28, &[9, 2, 3]);
    emit(&mut words, 32, &[10, 0, 9]);
    emit(&mut words, 59, &[10, 8, 0]);
    let slots = [2, 3].map(|binding| Binding {
        binding,
        count: 32768,
        ..Default::default()
    });
    let mut small = slots.map(|s| Binding { count: LARGE, ..s });
    let mut fixed = words.clone();
    lower(&mut fixed, &mut small);
    assert_eq!(fixed, words);
    assert!(small.iter().all(|s| s.count == LARGE));
    let mut changed = slots;
    let mut module = words.clone();
    lower(&mut module, &mut changed);
    assert!(changed.iter().all(|s| s.count == u32::MAX));
    let count = |code| ops(&module).filter(|op| op[0] & 65535 == code).count();
    assert_eq!((count(17), count(10), count(28), count(29)), (2, 1, 0, 2));
    emit(&mut words, 30, &[11, 4]);
    let mut mixed = words.clone();
    let mut keep = slots;
    lower(&mut mixed, &mut keep);
    assert_eq!(mixed, words);
    assert_eq!(keep, slots);
}
