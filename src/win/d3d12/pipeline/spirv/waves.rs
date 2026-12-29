// WaveGetLaneCount reads an input whose value the driver only knows at run
// time. On a device with a single wave size it is a constant, and shaders that
// divide by it in a loop no longer pay for each division.
use super::instructions::{emit, ops};

const LANES: u32 = 36;

pub(super) fn lower(words: &mut Vec<u32>, lanes: u32) {
    if lanes == 0 {
        return;
    }
    let (mut input, mut pointers, mut ty) = (0, Vec::new(), 0);
    for op in ops(words) {
        match (op[0] & 65535, &op[1..]) {
            (71, &[var, 11, LANES]) if input == 0 => input = var,
            (71, &[_, 11, LANES]) => return,
            (32, &[pointer, 1, value]) => pointers.push((pointer, value)),
            (59, &[pointer, var, 1]) if var == input && input != 0 => {
                ty = pointers.iter().find(|p| p.0 == pointer).map_or(0, |p| p.1);
            }
            (54, _) => break,
            _ => (),
        }
    }
    if ty == 0 {
        return;
    }
    let mut code = words[..5].to_vec();
    let constant = code[3];
    code[3] += 1;
    for op in ops(words) {
        match (op[0] & 65535, &op[1..]) {
            // The input stays declared, so that the entry point can still list it.
            (59, &[_, var, 1]) if var == input => {
                emit(&mut code, 43, &[ty, constant, lanes]);
                code.extend_from_slice(op);
            }
            (61, &[ty, id, var, ..]) if var == input => emit(&mut code, 83, &[ty, id, constant]),
            _ => code.extend_from_slice(op),
        }
    }
    *words = code;
}

#[test]
fn the_wave_size_becomes_a_constant_only_when_it_is_known() {
    let mut words = vec![0, 0, 0, 12, 0];
    for (op, operands) in [
        (17, &[61][..]),
        (71, &[4, 11, LANES]),
        (71, &[5, 11, 41]),
        (21, &[1, 32, 0]),
        (32, &[2, 1, 1]),
        (59, &[2, 4, 1]),
        (59, &[2, 5, 1]),
        (54, &[3, 6, 0, 7]),
        (61, &[1, 8, 4]),
        (61, &[1, 9, 5]),
        (61, &[1, 10, 4]),
    ] {
        emit(&mut words, op, operands);
    }
    let original = words.clone();
    lower(&mut words, 0);
    assert_eq!(words, original);
    lower(&mut words, 64);
    assert_eq!(words[3], 13);
    let code: Vec<_> = ops(&words).map(|op| (op[0] & 65535, &op[1..])).collect();
    let constant = code.iter().position(|op| *op == (43, &[1, 12, 64][..]));
    let variable = code.iter().position(|op| *op == (59, &[2, 4, 1][..]));
    assert!(constant.is_some() && constant < variable);
    assert!(code.contains(&(83, &[1, 8, 12])));
    assert!(code.contains(&(83, &[1, 10, 12])));
    assert!(code.contains(&(61, &[1, 9, 5])));
    // A shader that never asks for it stays the same.
    let mut other = vec![0, 0, 0, 12, 0];
    emit(&mut other, 71, &[5, 11, 41]);
    let original = other.clone();
    lower(&mut other, 64);
    assert_eq!(other, original);
}

#[cfg(black_mac_vulkan)]
#[test]
fn only_a_device_with_one_wave_size_has_a_constant_or_named_one() {
    use std::ffi::{CStr, c_char};
    unsafe extern "C" {
        fn black_test_wave12(flag: *const c_char, sizes: *const u32) -> u32;
        fn black_test_named_wave12(lanes: u32, groups: u32, words: *const u32, count: usize)
        -> i32;
    }
    let constant = |flag: Option<&CStr>, sizes: [u32; 3]| unsafe {
        let flag = flag.map_or(std::ptr::null(), CStr::as_ptr);
        black_test_wave12(flag, sizes.as_ptr())
    };
    assert_eq!(constant(None, [64, 64, 64]), 64);
    assert_eq!(constant(Some(c"1"), [64, 64, 64]), 64);
    assert_eq!(constant(Some(c"0"), [64, 64, 64]), 0);
    assert_eq!(constant(None, [64, 64, 128]), 0);
    assert_eq!(constant(None, [32, 4, 32]), 0);
    assert_eq!(constant(None, [0, 0, 0]), 0);

    let named = |capability, side, lanes, groups| {
        let mut words = vec![0; 5];
        emit(&mut words, 17, &[1]);
        emit(&mut words, 17, &[capability]);
        emit(&mut words, 16, &[4, 17, side, side, 1]);
        unsafe { black_test_named_wave12(lanes, groups, words.as_ptr(), words.len()) != 0 }
    };
    assert!(named(61, 16, 64, 16) && named(64, 32, 64, 16));
    // No wave operations, too many waves in a group, or not asked for.
    assert!(!named(22, 16, 64, 16));
    assert!(!named(61, 32, 64, 15));
    assert!(!named(61, 16, 64, 0));
}

#[cfg(black_mac_vulkan)]
#[test]
fn a_lane_without_neighbours_is_its_own_vote_reduction_and_inclusive_scan() {
    unsafe extern "C" {
        fn black_test_lone_lane12(words: *const u32, count: usize, code: *mut u32) -> usize;
    }
    let lower = |words: &[u32]| {
        let mut code = vec![0; words.len()];
        let used =
            unsafe { black_test_lone_lane12(words.as_ptr(), words.len(), code.as_mut_ptr()) };
        code.truncate(used);
        code
    };
    let module = |capabilities: &[u32], body: &[(u32, &[u32])]| {
        let mut words = vec![0x7230203, 0x10300, 0, 99, 0];
        for &c in capabilities {
            emit(&mut words, 17, &[c]);
        }
        for &(op, operands) in body {
            emit(&mut words, op, operands);
        }
        words
    };
    // All, Any, a reduction with UMin, one with BitwiseOr and an inclusive FAdd.
    let waves: &[(u32, &[u32])] = &[
        (334, &[1, 10, 3, 20]),
        (335, &[1, 11, 3, 21]),
        (354, &[2, 12, 3, 0, 22]),
        (360, &[2, 13, 3, 0, 23]),
        (350, &[4, 14, 3, 1, 24]),
        (128, &[2, 15, 12, 13]),
    ];
    let alone: &[(u32, &[u32])] = &[
        (83, &[1, 10, 20]),
        (83, &[1, 11, 21]),
        (83, &[2, 12, 22]),
        (83, &[2, 13, 23]),
        (83, &[4, 14, 24]),
        (128, &[2, 15, 12, 13]),
    ];
    assert_eq!(lower(&module(&[1, 62, 63], waves)), module(&[1], alone));
    // An exclusive scan has an identity that is not in the module, and a ballot
    // needs a constant.
    for other in [(349, &[2, 12, 3, 2, 22][..]), (339, &[2, 12, 3, 22][..])] {
        assert!(lower(&module(&[1, 63], &[other])).is_empty());
    }
    let plain = module(&[1], &[(128, &[2, 15, 12, 13])]);
    assert_eq!(lower(&plain).len(), plain.len());
}
