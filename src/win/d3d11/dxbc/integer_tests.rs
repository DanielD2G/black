use super::*;

const X: u32 = 0x100012;
const Y: u32 = 0x100022;
const READ_X: u32 = 0x10000a;
const IMM: u32 = 0x4001;
const NULL: u32 = 0xd000;

fn program(instructions: &[&[u32]]) -> Vec<u32> {
    instructions.concat()
}

fn shader(program: &[u32]) -> Result<Builder> {
    shader_with_outputs(program, &[])
}

fn shader_with_outputs(program: &[u32], outputs: &[Parameter]) -> Result<Builder> {
    let mut b = Builder {
        bound: VOLUME_PTR + 1,
        ..Builder::default()
    };
    let mut code = vec![0; 8];
    code.extend(program.iter().flat_map(|v| v.to_le_bytes()));
    tokens(&mut b, Stage::Pixel, &code, &[], outputs)?;
    Ok(b)
}

fn instructions(mut words: &[u32], op: u32) -> Vec<&[u32]> {
    let mut matches = vec![];
    while let Some(&word) = words.first() {
        let (inst, rest) = words.split_at((word >> 16) as usize);
        if word & 65535 == op {
            matches.push(inst);
        }
        words = rest;
    }
    matches
}

#[test]
fn scalar_constants_share_exact_typed_bits_across_registers() {
    let mut b = Builder {
        bound: VOLUME_PTR + 1,
        ..Builder::default()
    };
    let a = 0x7fc0_0001;
    let z = (-0.0_f32).to_bits();
    let v = b.literal([a, 0, z, 0]);
    let w = b.literal([z, a, 0, a + 1]);
    assert_ne!(v, w);
    assert_eq!(v, b.literal([a, 0, z, 0]));
    let integer = b.uint(a);
    assert_eq!(integer, b.uint(a));
    assert_eq!(b.uint(0), ZERO);
    assert_eq!(instructions(&b.constants, 43).len(), 5);
    let pairs = instructions(&b.constants, 44);
    assert_eq!(pairs.len(), 2);
    assert_eq!(pairs[0][3], pairs[1][4]);
    assert_eq!(pairs[0][4], pairs[0][6]);
    assert_eq!(pairs[0][5], pairs[1][3]);
    assert_ne!(pairs[0][3], integer);
    assert_ne!(pairs[0][3], pairs[1][6]);
    assert_ne!(pairs[0][4], pairs[0][5]);
}

#[test]
fn fine_and_coarse_derivatives_require_fragment_derivative_control() {
    for (opcode, spv) in [(122, 213), (123, 210), (124, 214), (125, 211)] {
        let mut code = program(&[
            &[0x02000068, 1],
            &[0x05000000 | opcode, X, 0, IMM, 0],
            &[0x0100003e],
        ]);
        let b = shader(&code).unwrap();
        assert!(b.math.derivative_control);
        assert_eq!(instructions(&b.body, spv).len(), 1);
        let mut bytes = vec![0; 8];
        bytes.extend(code.iter().flat_map(|v| v.to_le_bytes()));
        assert!(tokens(&mut Builder::default(), Stage::Vertex, &bytes, &[], &[]).is_err());
        code[2] |= 1 << 11;
        assert!(shader(&code).is_err());
    }
}

#[test]
fn bit_insert_masks_width_and_offset_per_lane_and_checks_all_sources() {
    let mut code = program(&[
        &[0x02000068, 1],
        &[0x0b00008c, X, 0, IMM, 63, IMM, 63, IMM, 1, IMM, 0],
        &[0x0100003e],
    ]);
    let b = shader(&code).unwrap();
    assert_eq!(b.temps[0].written, 1);
    let shifts = instructions(&b.body, 196);
    let masks = instructions(&b.body, 199);
    assert_eq!(shifts.len(), 3);
    assert_eq!(shifts[0][4], masks[0][2]);
    assert_eq!(shifts[1][4], masks[1][2]);
    assert_eq!(shifts[2][4], masks[1][2]);
    for index in [5, 7, 9, 11] {
        let original = code[index];
        code[index] = READ_X;
        assert!(shader(&code).is_err());
        code[index] = original;
    }
    code[2] |= 4 << 11;
    assert!(shader(&code).is_err());
}

#[test]
fn integer_lanes_use_masks_and_low_products() {
    let b = shader(&program(&[
        &[0x02000068, 2],
        &[0x08000026, NULL, X, 0, IMM, (-11i32) as u32, IMM, 5],
        &[0x07000055, Y, 0, READ_X, 0, IMM, 39],
        &[0x07000020, X, 1, READ_X, 0, IMM, (-55i32) as u32],
        &[0x0500002b, Y, 1, READ_X, 0],
        &[0x0100003e],
    ]))
    .unwrap();
    assert_eq!(b.temps[0].written, 3);
    assert_eq!(b.temps[1].written, 3);
    assert!(instructions(&b.body, 152).is_empty());
    assert_eq!(instructions(&b.body, 132).len(), 1);
    let mask = instructions(&b.body, 199)[0];
    assert_eq!(instructions(&b.body, 194)[0][4], mask[2]);
    assert!(b.literals.contains_key(&[31; 4]));
    let eq = instructions(&b.body, 170)[0];
    assert_eq!(
        &instructions(&b.body, 169)[0][3..],
        &[eq[2], ALL_BITS, NO_BITS]
    );
    assert_eq!(instructions(&b.body, 111).len(), 1);
}

#[test]
fn signed_extended_result_extracts_high_first_and_rejects_aliasing() {
    let mut program = program(&[
        &[0x02000068, 2],
        &[0x09000026, X, 0, Y, 0, IMM, u32::MAX, IMM, 5],
        &[0x0100003e],
    ]);
    let b = shader(&program).unwrap();
    let product = instructions(&b.body, 152)[0];
    let parts = instructions(&b.body, 81);
    assert_eq!(&parts[0][3..], &[product[2], 1]);
    assert_eq!(&parts[1][3..], &[product[2], 0]);
    program[5] = X;
    assert!(shader(&program).is_err());
    assert!(shader(&[0x07000026, NULL, NULL, IMM, 0, IMM, 1, 0x0100003e]).is_err());
}

#[test]
fn nested_loops_preserve_signed_bounds_and_outer_counters() {
    let mut program = program(&[
        &[0x02000068, 5],
        &[0x05000036, X, 0, IMM, 0],
        &[0x01000030],
        &[0x07000021, X, 1, READ_X, 0, IMM, 4],
        &[0x03040003, READ_X, 1],
        &[0x05000036, X, 2, IMM, u32::MAX],
        &[0x01000030],
        &[0x07000022, X, 3, IMM, 2, READ_X, 2],
        &[0x03040003, READ_X, 3],
        &[0x08000026, NULL, X, 4, READ_X, 0, READ_X, 2],
        &[0x0700001e, X, 2, READ_X, 2, IMM, 1],
        &[0x01000016],
        &[0x0700001e, X, 0, READ_X, 0, IMM, 1],
        &[0x01000016],
        &[0x0100003e],
    ]);
    let b = shader(&program).unwrap();
    assert_eq!(instructions(&b.body, 246).len(), 2);
    assert_eq!(instructions(&b.body, 175).len(), 1);
    assert_eq!(instructions(&b.body, 173).len(), 1);
    assert!(instructions(&b.body, 245).iter().all(|phi| phi[5] != 0));
    let mul = program.iter().position(|&w| w == 0x08000026).unwrap();
    program[mul + 3] = 0;
    assert!(shader(&program).is_err());
    program[mul + 3] = 4;
    program[12] = u32::MAX;
    assert!(shader(&program).is_err());
}

const IF_NZ: &[u32] = &[0x0304001f, IMM, 0x80000000];
const IF_Z: &[u32] = &[0x0300001f, IMM, 0];
const ELSE: &[u32] = &[0x01000012];
const ENDIF: &[u32] = &[0x01000015];
const RET: &[u32] = &[0x0100003e];

#[test]
fn branch_tests_integer_bits_and_merges_only_defined_lanes() {
    let mut code = program(&[
        &[0x02000068, 1],
        &[0x05000036, X, 0, IMM, 0],
        IF_NZ,
        &[0x05000036, Y, 0, IMM, 1],
        ENDIF,
        RET,
    ]);
    let b = shader(&code).unwrap();
    let bits = instructions(&b.body, 124)[0];
    assert_eq!(bits[1], UINT);
    assert_eq!(instructions(&b.body, 171)[0][3], bits[2]);
    let branch = instructions(&b.body, 250)[0];
    let phi = instructions(&b.body, 245)[0];
    assert_eq!((phi[4], phi[6]), (LABEL, branch[2]));
    assert_eq!(b.temps[0].value, phi[2]);
    assert_eq!(b.temps[0].written, 1);
    code.pop();
    code.extend([0x05000036, X, 0, 0x10001a, 0, RET[0]]);
    assert!(shader(&code).is_err());
}

#[test]
fn branch_restores_entry_and_checks_both_output_masks() {
    let target = [Parameter {
        name: "SV_TARGET".into(),
        index: 0,
        register: 0,
        system: 64,
        component: 3,
        mask: 15,
        used: 15,
    }];
    let mut code = program(&[
        &[0x03000065, 0x1020f2, 0],
        &[0x02000068, 1],
        IF_Z,
        &[0x05000036, X, 0, IMM, 1],
        &[0x05000036, 0x1020f2, 0, READ_X, 0],
        ELSE,
        &[0x05000036, 0x1020f2, 0, IMM, 0],
        ENDIF,
        RET,
    ]);
    let b = shader_with_outputs(&code, &target).unwrap();
    let branches = instructions(&b.body, 250)[0];
    assert_eq!(instructions(&b.body, 170)[0][2], branches[1]);
    assert_eq!(b.temps[0].written, 0);
    let phi = instructions(&b.body, 245)[0];
    assert_eq!((phi[4], phi[6]), (branches[2], branches[3]));
    assert_eq!(b.outputs[0], phi[2]);
    let n = code.len();
    code[n - 4] = READ_X;
    assert!(shader_with_outputs(&code, &target).is_err());
    code[n - 4] = IMM;
    code[n - 6] = 0x102012;
    assert!(shader_with_outputs(&code, &target).is_err());
}

#[test]
fn early_returns_merge_only_paths_that_write_the_output() {
    let target = [Parameter {
        name: "SV_TARGET".into(),
        index: 0,
        register: 0,
        system: 64,
        component: 3,
        mask: 15,
        used: 15,
    }];
    let declare = &[0x03000065, 0x1020f2, 0];
    let a = &[0x05000036, 0x1020f2, 0, IMM, 1];
    let b = &[0x05000036, 0x1020f2, 0, IMM, 2];
    let c = &[0x05000036, 0x1020f2, 0, IMM, 3];
    let compile = |ops: &[&[u32]]| shader_with_outputs(&program(ops), &target);
    let early = compile(&[declare, IF_Z, a, RET, ENDIF, IF_NZ, b, RET, ENDIF, c, RET]).unwrap();
    let explicit =
        compile(&[declare, IF_Z, a, ELSE, IF_NZ, b, ELSE, c, ENDIF, ENDIF, RET]).unwrap();
    assert_eq!(early.body, explicit.body);
    assert_eq!(early.outputs, explicit.outputs);
    assert!(compile(&[declare, IF_Z, RET, ENDIF, a, RET]).is_err());
    assert!(compile(&[declare, IF_Z, a, RET, ENDIF, RET]).is_err());
}

#[test]
fn early_return_requires_an_immediate_endif_and_a_complete_tail() {
    for ops in [
        program(&[IF_Z, RET, ENDIF]),
        program(&[IF_Z, RET, ELSE, ENDIF, RET]),
        program(&[IF_Z, ELSE, RET, ENDIF, RET]),
        program(&[IF_Z, RET, ENDIF, ENDIF, RET]),
        program(&[IF_Z, RET, ENDIF, ELSE, RET]),
        program(&[IF_Z, RET, ENDIF, &[0x02000068, 1], RET]),
        program(&[IF_Z, RET, &[0x02000015, 0], RET]),
        program(&[IF_Z, &[0x0200003e, 0], ENDIF, RET]),
        program(&[IF_Z, IF_Z, RET, ENDIF, ENDIF, RET]),
        program(&[&program(&[IF_NZ, RET, ENDIF]).repeat(33), RET]),
    ] {
        assert!(shader(&ops).is_err());
    }
}

#[test]
fn depth_output_requires_a_scalar_declaration_and_a_write_on_each_exit() {
    let depth = [Parameter {
        name: "SV_DEPTH".into(),
        index: 0,
        register: u32::MAX,
        system: 65,
        component: 3,
        mask: 1,
        used: 15,
    }];
    let declare = &[0x02000065, 0xc001][..];
    let write = &[0x04000036, 0xc001, IMM, 0x3f000000][..];
    let ordinary = &[0x05000036, 0x102012, 16, IMM, 0][..];
    let valid = shader_with_outputs(&program(&[declare, write, RET]), &depth).unwrap();
    assert_eq!(valid.written[DEPTH_SLOT], 1);
    assert!(valid.written[..DEPTH_SLOT].iter().all(|&mask| mask == 0));
    for invalid in [
        program(&[declare, RET]),
        program(&[write, RET]),
        program(&[declare, declare, write, RET]),
        program(&[declare, IF_Z, write, ENDIF, RET]),
        program(&[declare, ordinary, RET]),
        program(&[&[0x03000065, 0x102012, 16], write, RET]),
        program(&[&[0x02000065, 0xc002], write, RET]),
    ] {
        assert!(shader_with_outputs(&invalid, &depth).is_err());
    }
}

#[test]
fn nested_branches_join_actual_exit_labels_after_discard() {
    let code = program(&[
        &[0x02000068, 1],
        &[0x05000036, X, 0, IMM, 0],
        IF_Z,
        IF_NZ,
        &[0x05000036, X, 0, IMM, 1],
        &[0x0304000d, IMM, 0],
        ENDIF,
        ELSE,
        &[0x05000036, X, 0, IMM, 2],
        ENDIF,
        RET,
    ]);
    let b = shader(&code).unwrap();
    let merges = instructions(&b.body, 247);
    let phis = instructions(&b.body, 245);
    assert_eq!(phis.len(), 2);
    assert_eq!(phis[0][6], merges[2][1]);
    assert_eq!(phis[1][4], merges[1][1]);
    assert_eq!(phis[1][3], phis[0][2]);
    assert_eq!(b.temps[0].value, phis[1][2]);
}

#[test]
fn branch_joins_counted_loop_exit_and_hides_unwritten_test_flag() {
    let code = program(&[
        &[0x02000068, 2],
        &[0x05000036, X, 0, IMM, 0],
        IF_NZ,
        &[0x01000030],
        &[0x07000021, X, 1, READ_X, 0, IMM, 4],
        &[0x03040003, READ_X, 1],
        &[0x0700001e, X, 0, READ_X, 0, IMM, 1],
        &[0x01000016],
        ENDIF,
        RET,
    ]);
    let b = shader(&code).unwrap();
    let phis = instructions(&b.body, 245);
    assert_eq!(phis.len(), 2);
    assert_eq!(phis[1][6], instructions(&b.body, 246)[0][1]);
    assert_eq!(phis[1][5], phis[0][2]);
    assert_eq!(b.temps[0].value, phis[1][2]);
    assert_eq!(b.temps[1].written, 0);
}

#[test]
fn rejects_incomplete_or_excessive_branching() {
    for code in [
        program(&[ELSE, RET]),
        program(&[ENDIF, RET]),
        program(&[IF_Z, ELSE, ELSE, ENDIF, RET]),
        program(&[IF_Z, RET]),
        program(&[
            &[0x02000068, 1],
            IF_Z,
            &[0x05000036, X, 1, IMM, 0],
            ENDIF,
            RET,
        ]),
        program(&[
            &[0x02000068, 1],
            IF_Z,
            &[0x05000036, 0x100002, 0, IMM, 0],
            ENDIF,
            RET,
        ]),
        program(&[IF_Z, &[0x02000068, 1], ENDIF, RET]),
        program(&[&IF_Z.repeat(33), &ENDIF.repeat(33), RET]),
        program(&[
            &[0x02000068, 4096],
            &program(&[IF_Z, ENDIF]).repeat(65),
            RET,
        ]),
    ] {
        assert!(shader(&code).is_err());
    }
}

#[test]
fn vertex_signature_skips_only_inactive_varyings_and_keeps_register_numbers() {
    let mut bytes: Vec<u8> = [
        3u32, 8, 80, 0, 0, 3, 1, 0xc03, 80, 1, 0, 3, 2, 0xf0f, 80, 2, 0, 3, 3, 15,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect();
    bytes.extend_from_slice(b"TEXCOORD\0");
    let outputs = signature(&bytes, false, Interface::VertexOutput).unwrap();
    assert_eq!(outputs.len(), 2);
    assert_eq!((outputs[0].register, outputs[0].mask), (1, 3));
    assert_eq!((outputs[1].register, outputs[1].index), (3, 2));
    let code = program(&[
        &[0x03000065, 0x102032, 1],
        &[0x03000065, 0x1020f2, 3],
        &[0x05000036, 0x102032, 1, IMM, 1],
        &[0x05000036, 0x1020f2, 3, IMM, 2],
        RET,
    ]);
    let check = |bytes: &[u8]| -> Result<()> {
        let mut b = Builder::default();
        let mut stream = vec![0; 8];
        stream.extend(code.iter().flat_map(|v| v.to_le_bytes()));
        let parameters = signature(bytes, false, Interface::VertexOutput)?;
        tokens(&mut b, Stage::Vertex, &stream, &[], &parameters)
    };
    check(&bytes).unwrap();
    bytes[53] = 0xe;
    assert!(check(&bytes).is_err());
    bytes[53] = 0xf;
    bytes[40] = 1;
    assert!(check(&bytes).is_err());
}

#[test]
fn front_face_requires_a_pixel_input_uint_even_when_unused() {
    let mut bytes = [1u32, 8, 32, 0, 9, 1, 6, 1]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    bytes.extend_from_slice(b"SV_IsFrontFace\0");
    assert!(
        signature(&bytes, false, Interface::PixelInput)
            .unwrap()
            .is_empty()
    );
    assert!(signature(&bytes, false, Interface::VertexInput11).is_err());
    assert!(signature(&bytes, false, Interface::PixelOutput).is_err());
    for (offset, value) in [(12, 1), (20, 3), (24, 32), (28, 3), (29, 2), (32, b'X')] {
        let mut bad = bytes.clone();
        bad[offset] = value;
        assert!(signature(&bad, false, Interface::PixelInput).is_err());
    }
    bytes[29] = 1;
    let active = signature(&bytes, false, Interface::PixelInput).unwrap();
    assert_eq!((active[0].system, active[0].register), (9, 6));
    let declaration = &[0x04000863, 0x101012, 6, 9];
    let check = |decls: &[&[u32]]| {
        let mut code = vec![0; 8];
        code.extend(
            program(decls)
                .iter()
                .chain(RET)
                .flat_map(|w| w.to_le_bytes()),
        );
        tokens(&mut Builder::default(), Stage::Pixel, &code, &active, &[])
    };
    assert!(check(&[declaration]).is_ok());
    assert_eq!(check(&[]).unwrap_err(), "missing DXBC face declaration");
    assert_eq!(
        check(&[declaration, declaration]).unwrap_err(),
        "duplicate DXBC declaration"
    );
}

#[test]
fn vertex_id_requires_an_unsigned_scalar_in_the_vertex_input_signature() {
    let mut bytes = [1u32, 8, 32, 0, 6, 1, 0, 0x101]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    bytes.extend_from_slice(b"SV_VertexID\0");
    let input = signature(&bytes, false, Interface::VertexInput11).unwrap();
    assert_eq!(input[0].system, 6);
    assert!(signature(&bytes, false, Interface::PixelInput).is_err());
    for (offset, value) in [(12, 1), (16, 8), (20, 3), (28, 3), (32, b'X')] {
        let mut bad = bytes.clone();
        bad[offset] = value;
        assert!(signature(&bad, false, Interface::VertexInput11).is_err());
    }
}

const INLINE: &[u32] = &[0x1835, 10, 1, 2, 3, 4, 5, 6, 7, 8];

#[test]
fn immediate_constants_fold_static_indices_and_guard_each_dynamic_load() {
    let mut b = shader(&program(&[
        INLINE,
        &[0x02000068, 3],
        &[0x05000036, 0x1000f2, 0, 0x109e46, 1],
        &[0x05000036, 0x1000f2, 1, 0x109e46, u32::MAX],
        RET,
    ]))
    .unwrap();
    assert_eq!(b.temps[0].value, b.literals[&[5, 6, 7, 8]]);
    assert_eq!(b.temps[1].value, b.literals[&[0; 4]]);
    assert!(b.variables.is_empty());
    assert!(b.bindings.is_empty());
    b.operand(&mut &[0x909e46, READ_X, 1][..]).unwrap();
    b.operand(&mut &[0xd09e46, 1, READ_X, 1][..]).unwrap();
    assert_eq!(instructions(&b.variables, 59).len(), 1);
    assert_eq!(instructions(&b.body, 128).len(), 1);
    let (array, _, count, written) = b.indexed[0].table.unwrap();
    assert_eq!(written, 15);
    let select = instructions(&b.body, 169);
    let tests = instructions(&b.body, 176);
    let loads = instructions(&b.body, 65);
    assert_eq!(loads.len(), 2);
    for i in 0..2 {
        assert_eq!(tests[i][4], count);
        assert_eq!(&select[i][3..], &[tests[i][2], tests[i][3], count]);
        assert_eq!(&loads[i][3..], &[array, select[i][2]]);
    }
    let init = instructions(&b.variables, 59)[0][4];
    let arrays = instructions(&b.constants, 44);
    let table = arrays.iter().find(|a| a[2] == init).unwrap();
    assert_eq!(
        &table[3..],
        &[
            b.literals[&[1, 2, 3, 4]],
            b.temps[0].value,
            b.temps[1].value
        ]
    );
}

#[test]
fn malformed_custom_data_and_aliases_of_immediate_constants_are_rejected() {
    for length in [0, 1, 2, 3, 7, 9, 14, 16390, u32::MAX] {
        let mut code = program(&[INLINE, RET]);
        code[1] = length;
        assert!(shader(&code).is_err());
    }
    for code in [
        vec![0x1835],
        program(&[&[0x1035, 6, 0, 0, 0, 0], RET]),
        program(&[INLINE, INLINE, RET]),
        program(&[INLINE, &[0x06000036, 0x2030f2, 0, 0, IMM, 0], RET]),
        program(&[&[0x02000068, 1], &[0x05000036, X, 0, 0x109e46, 0], RET]),
        program(&[
            INLINE,
            &[0x02000068, 1],
            &[0x06000036, X, 0, 0x909e46, READ_X, 0],
            RET,
        ]),
    ] {
        assert!(shader(&code).is_err());
    }
    let mut table = vec![0x1835, 16386];
    table.resize(16386, 0);
    assert!(shader(&program(&[&table, RET])).is_ok());
    table.resize(16390, 0);
    table[1] = 16390;
    assert!(shader(&program(&[&table, RET])).is_err());
}

#[test]
fn loop_limits_are_invariant_and_increment_is_unconditional() {
    let start = program(&[
        INLINE,
        &[0x02000068, 4],
        &[0x05000036, X, 0, IMM, 0],
        &[0x05000036, Y, 0, IMM, 2],
        &[0x01000030],
        &[0x07000050, X, 1, READ_X, 0, 0x10001a, 0],
        &[0x03040003, READ_X, 1],
    ]);
    let increment = &[0x0700001e, X, 0, READ_X, 0, IMM, 1][..];
    let end = &[0x01000016][..];
    let load = &[0x06000036, X, 2, 0x909e46, READ_X, 0][..];
    let body = program(&[IF_Z, load, ELSE, &[0x05000036, X, 2, IMM, 1], ENDIF]);
    let b = shader(&program(&[&start, &body, increment, end, RET])).unwrap();
    assert_eq!(instructions(&b.body, 174).len(), 1);
    assert_eq!(instructions(&b.body, 246).len(), 1);
    assert_eq!(instructions(&b.body, 247).len(), 1);
    assert_eq!(instructions(&b.body, 65).len(), 1);
    assert_eq!(b.temps[2].written, 0);
    let mut signed = start.clone();
    let cmp = signed.len() - 10;
    signed[cmp] = 0x07000021;
    let b = shader(&program(&[&signed, increment, end, RET])).unwrap();
    assert_eq!(instructions(&b.body, 175).len(), 1);
    signed[cmp + 5] = READ_X;
    assert!(shader(&program(&[&signed, increment, end, RET])).is_err());
    for bad in [
        program(&[IF_Z, increment, ENDIF]),
        program(&[IF_Z, increment]),
        program(&[ELSE, increment]),
        program(&[ENDIF, increment]),
        program(&[IF_Z, ELSE, ELSE, ENDIF, increment]),
        program(&[IF_Z, &[0x05000036, Y, 0, IMM, 1], ENDIF, increment]),
        program(&[&IF_Z.repeat(33), &ENDIF.repeat(33), increment]),
    ] {
        assert!(shader(&program(&[&start, &bad, end, RET])).is_err());
    }
}

#[test]
fn loop_counters_advance_beside_other_lanes_and_through_a_register() {
    let start = program(&[
        &[0x02000068, 4],
        &[0x05000036, X, 0, IMM, 0],
        &[0x01000030],
        &[0x07000021, Y, 1, READ_X, 0, IMM, 9],
        &[0x03040003, 0x10001a, 1],
    ]);
    let end = &[0x01000016][..];
    // Both lanes of a register receive the counter plus two literals.
    let sum = |reg, first, second| {
        [
            0x0a00001e, 0x100032, reg, 0x100006, 0, 0x4002, first, second, 0, 0,
        ]
    };
    let copy = &[0x05000036, X, 0, 0x10001a, 2][..];
    let keep = &[0x05000036, 0x100032, 0, 0x100046, 0][..];
    let check = |body: &[&[u32]]| shader(&program(&[&start, &program(body), end, RET])).is_ok();
    assert!(check(&[&sum(0, 1, 5)]));
    assert!(check(&[&sum(2, 5, 1), copy]));
    assert!(check(&[&sum(0, 1, 5), keep]));
    assert!(!check(&[&sum(0, 5, 1)]));
    assert!(!check(&[&sum(2, 1, 5), copy]));
    assert!(!check(&[keep]));
    assert!(!check(&[&sum(2, 5, 1), copy, copy]));
    assert!(!check(&[&sum(2, 5, 1), &[0x05000036, Y, 2, IMM, 0], copy]));
    assert!(!check(&[&sum(0, 1, 5), &sum(2, 5, 1), copy]));
    assert!(!check(&[&sum(2, 5, 1), IF_Z, copy, ENDIF]));
}

#[test]
fn integer_comparisons_minimum_and_low_multiply_add_keep_signedness() {
    for (opcode, op) in [(32, 170), (33, 175), (39, 171), (79, 176), (80, 174)] {
        let b = shader(&program(&[
            &[0x02000068, 1],
            &[0x07000000 | opcode, X, 0, IMM, u32::MAX, IMM, 1],
            RET,
        ]))
        .unwrap();
        let cmp = instructions(&b.body, op)[0];
        let input = instructions(&b.body, 124)[0];
        assert_eq!(cmp[3], input[2]);
        assert_eq!(input[1] == BITS, opcode != 33);
        assert_eq!(
            &instructions(&b.body, 169)[0][3..],
            &[cmp[2], ALL_BITS, NO_BITS]
        );
    }
    let b = shader(&program(&[
        &[0x02000068, 1],
        &[0x07000054, X, 0, IMM, u32::MAX, IMM, 7],
        &[0x09000023, Y, 0, READ_X, 0, IMM, u32::MAX, IMM, 2],
        RET,
    ]))
    .unwrap();
    let min = instructions(&b.body, 12)[0];
    assert_eq!((min[1], min[3], min[4]), (BITS, GLSL, 38));
    assert_eq!(
        instructions(&b.body, 128)[0][3],
        instructions(&b.body, 132)[0][2]
    );
    assert_eq!(b.temps[0].written, 3);
}

#[test]
fn integer_extrema_preserve_ordering_with_negative_operands() {
    for (op, ext, unsigned) in [
        (36, 42, false),
        (37, 39, false),
        (83, 41, true),
        (84, 38, true),
    ] {
        let b = shader(&program(&[
            &[0x02000068, 1],
            &[0x07000000 | op, X, 0, IMM, u32::MAX, IMM, 1],
            RET,
        ]))
        .unwrap();
        let inst = instructions(&b.body, 12)[0];
        assert_eq!((inst[1] == BITS, inst[3], inst[4]), (unsigned, GLSL, ext));
    }
}

#[test]
fn derivatives_in_counted_loops_need_uniform_bounds_and_control() {
    let compile = |d3d12, uniform, depth, enclosing, may_discard, conditional| {
        let mut b = Builder {
            bound: VOLUME_PTR + 1,
            pixel: true,
            d3d12,
            may_discard,
            temps: vec![Register::default(); 3],
            ..Builder::default()
        };
        b.temps[0] = Register {
            value: b.literal([0, 2, 0, 0]),
            written: 3,
            uniform,
            local_index: 0,
            ceiling: Ceiling::default(),
        };
        let code = program(&[
            &[0x07000050, X, 1, READ_X, 0, 0x10001a, 0],
            &[0x03040003, READ_X, 1],
            if conditional { IF_Z } else { &[] },
            &[0x0500000b, X, 2, READ_X, 0],
            if conditional { ENDIF } else { &[] },
            &[0x0700001e, X, 0, READ_X, 0, IMM, 1],
            &[0x01000016],
        ]);
        b.counted_loop(&mut code.as_slice(), depth, enclosing, &mut 1024)
    };
    assert!(compile(true, 3, 0, 0, false, false).is_ok());
    for (mask, depth, enclosing, killed, branch) in [
        (1, 0, 0, false, false),
        (2, 0, 0, false, false),
        (3, 1, 0, false, false),
        (3, 0, 1, false, false),
        (3, 0, 0, true, false),
        (3, 0, 0, false, true),
    ] {
        assert_eq!(
            compile(true, mask, depth, enclosing, killed, branch).unwrap_err(),
            "unsupported DXBC loop opcode 11"
        );
        // Direct3D 11 leaves that check to the compiler of the shader.
        assert!(compile(false, mask, depth, enclosing, killed, branch).is_ok());
    }
}

#[test]
fn ceilings_hold_for_every_integer_operation() {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 16) as u32 >> (seed % 32)
    };
    for _ in 0..20_000 {
        let highest = [next(), next(), next()];
        let [a, b, c] = highest.map(|top| next() % top.max(1));
        let [x, y, z] = highest.map(|top| Ceiling::exact([top; 4]));
        for (opcode, value) in [
            (1, a & b),
            (30, a.wrapping_add(b)),
            (36, (a as i32).max(b as i32) as u32),
            (37, (a as i32).min(b as i32) as u32),
            (41, a << (b & 31)),
            (60, a | b),
            (83, a.max(b)),
            (84, a.min(b)),
            (85, a >> (b & 31)),
            (87, a ^ b),
        ] {
            let top = Ceiling::binary(opcode, x, y).lane(0);
            assert!(value <= top, "{opcode}: {a:#x} {b:#x} in {highest:x?}");
        }
        let (width, offset) = (a & 31, b & 31);
        let mask = ((1 << width) - 1) << offset;
        let value = c & !mask | (next() << offset) & mask;
        assert!(value <= Ceiling::insert(x, y, z).lane(0));
        let field = c >> offset & ((1 << width) - 1);
        assert!(field <= Ceiling::extract(x, z).lane(0));
    }
    assert_eq!(Ceiling::default().lane(2), u32::MAX);
    let fields = [2, 2, 3].map(|top| Ceiling::exact([top; 4]));
    assert_eq!(Ceiling::insert(fields[0], fields[1], fields[2]).lane(0), 15);
}

#[test]
fn texel_loads_query_the_levels_only_when_the_mip_can_differ_from_zero() {
    let load = |mip: u32, between: &[u32]| {
        let b = shader(&program(&[
            &[0x04001858, 0x107000, 0, 0x5555],
            &[0x02000068, 2],
            &[0x08000036, 0x1000f2, 0, 0x4002, 1, 2, 0, mip],
            between,
            &[0x0700002d, 0x1000f2, 1, 0x100e46, 0, 0x107e46, 0],
            RET,
        ]))
        .unwrap();
        let fetch = instructions(&b.body, 95)[0].to_vec();
        (instructions(&b.body, 106).len(), fetch[6] == ZERO)
    };
    assert_eq!(load(0, &[]), (0, true));
    assert_eq!(load(1, &[]), (1, false));
    // Reading the lane back through a conversion loses what was known about it.
    assert_eq!(load(0, &[0x05000056, 0x100082, 0, 0x100e46, 0]), (1, false));
    assert_eq!(load(0, &[0x05000036, 0x100012, 0, 0x100e46, 0]), (0, true));
}

#[test]
fn an_index_is_checked_unless_its_loop_or_mask_keeps_it_inside() {
    // The table holds two vectors.
    const TABLE: u32 = 0xd09e46;
    let checks = |before: &[u32], index: &[u32], after: &[u32]| {
        let b = shader(&program(&[
            INLINE,
            &[0x02000068, 4],
            before,
            index,
            after,
            RET,
        ]))
        .unwrap();
        assert_eq!(instructions(&b.body, 65).len(), 1);
        instructions(&b.body, 176).len()
    };
    let load = |offset| [0x07000036, 0x1000f2, 2, TABLE, offset, READ_X, 0];
    let run = |start: u32, op: u32, limit: u32, offset: u32, late: bool| {
        let test = if op == 34 {
            [0x07000000 | op, X, 1, IMM, limit, READ_X, 0]
        } else {
            [0x07000000 | op, X, 1, READ_X, 0, IMM, limit]
        };
        let before = program(&[
            &[0x05000036, X, 0, IMM, start],
            &[0x01000030],
            &test,
            &[0x03040003, READ_X, 1],
        ]);
        let step = [0x0700001e, X, 0, READ_X, 0, IMM, 1];
        let end = [0x01000016];
        if late {
            checks(&before, &load(offset), &program(&[&step, &end]))
        } else {
            checks(&before, &step, &program(&[&load(offset), &end]))
        }
    };
    for op in [33, 80] {
        assert_eq!(run(0, op, 2, 0, true), 0);
        assert_eq!(run(0, op, 3, 0, true), 1);
        assert_eq!(run(0, op, 1, 1, true), 0);
        assert_eq!(run(0, op, 2, 1, true), 1);
        // The load after the increment sees the next value.
        assert_eq!(run(0, op, 1, 0, false), 0);
        assert_eq!(run(0, op, 2, 0, false), 1);
    }
    assert_eq!(run(0, 34, 1, 0, true), 0);
    assert_eq!(run(0, 34, 2, 0, true), 1);
    // A signed loop may start below zero or never meet its limit.
    assert_eq!(run(u32::MAX, 80, 2, 0, true), 0);
    assert_eq!(run(u32::MAX, 33, 2, 0, true), 1);
    assert_eq!(run(0, 33, u32::MAX, 0, true), 1);
    assert_eq!(run(0, 34, i32::MAX as u32, 0, true), 1);
    // The counter keeps no bound once the loop has ended.
    let end = program(&[
        &[0x05000036, X, 0, IMM, 0],
        &[0x01000030],
        &[0x07000050, X, 1, READ_X, 0, IMM, 2],
        &[0x03040003, READ_X, 1],
        &[0x0700001e, X, 0, READ_X, 0, IMM, 1],
        &[0x01000016],
    ]);
    assert_eq!(checks(&end, &load(0), &[]), 1);

    let and = |mask| [0x07000001, X, 0, READ_X, 0, IMM, mask];
    let arm = |mask| {
        program(&[
            &[0x05000036, X, 0, 0x10900a, 0],
            &and(mask),
            IF_Z,
            &[0x05000036, X, 0, IMM, 1],
            ENDIF,
        ])
    };
    assert_eq!(checks(&arm(1), &load(0), &[]), 0);
    assert_eq!(checks(&arm(1), &load(u32::MAX), &[]), 1);
    assert_eq!(checks(&arm(3), &load(0), &[]), 1);
}

#[test]
fn constant_buffer_indices_are_checked_by_the_shader_or_by_the_device() {
    let checks = |device, mask, offset| {
        let mut b = shader(&program(&[
            &[0x04000859, 0x208e46, 0, 4],
            &[0x02000068, 1],
            &[0x06000036, X, 0, 0x20800a, 0, 0],
            &[0x07000001, X, 0, READ_X, 0, IMM, mask],
            RET,
        ]))
        .unwrap();
        let start = b.body.len();
        b.uniform_zero = device;
        b.operand(&mut &[0x6208e46, 0, offset, READ_X, 0][..])
            .unwrap();
        assert_eq!(instructions(&b.body[start..], 65).len(), 1);
        let tests = instructions(&b.body[start..], 176).len();
        assert_eq!(instructions(&b.body[start..], 169).len(), 2 * tests);
        tests
    };
    assert_eq!(checks(false, 3, 0), 0);
    assert_eq!(checks(false, 3, 1), 1);
    assert_eq!(checks(false, 1, 2), 0);
    assert_eq!(checks(false, u32::MAX, 0), 1);
    assert_eq!(checks(true, u32::MAX, 0), 0);
}

#[test]
fn only_the_shortest_loops_ask_to_be_unrolled() {
    let control = |unroll, limit| {
        let mut b = Builder {
            bound: VOLUME_PTR + 1,
            unroll,
            temps: vec![Register::default(); 2],
            ..Builder::default()
        };
        b.temps[0] = Register {
            written: 1,
            ..Register::all(b.literal([0; 4]))
        };
        let code = program(&[
            &[0x07000050, X, 1, READ_X, 0, IMM, limit],
            &[0x03040003, READ_X, 1],
            &[0x0700001e, X, 0, READ_X, 0, IMM, 1],
            &[0x01000016],
        ]);
        b.counted_loop(&mut code.as_slice(), 0, 0, &mut 1024)
            .unwrap();
        instructions(&b.body, 246)[0][3]
    };
    assert_eq!(control(true, 8), 1);
    assert_eq!(control(true, 9), 0);
    assert_eq!(control(false, 8), 0);
}

#[test]
fn branch_writes_indexable_temps_in_private_memory_at_the_point_of_use() {
    let compile = |slot: u32, index: u32, mask: u32| -> Result<Builder> {
        let mut b = Builder {
            general: true,
            bound: VOLUME_PTR + 1,
            ..Builder::default()
        };
        let mut bytes = vec![0; 8];
        let code = program(&[
            &[0x02000068, 2],
            &[0x04000069, 0, 2, 4],
            &[0x05000036, X, 0, IMM, 1],
            IF_NZ,
            &[0x06000036, 0x203002 | mask, slot, index, READ_X, 0],
            ELSE,
            &[0x06000036, 0x2030f2, 0, 1, IMM, 5],
            ENDIF,
            &[0x06000036, 0x1000f2, 1, 0x203e46, 0, 1],
            RET,
        ]);
        bytes.extend(code.iter().flat_map(|v| v.to_le_bytes()));
        tokens(&mut b, Stage::Vertex, &bytes, &[], &[])?;
        Ok(b)
    };
    let b = compile(0, 1, 0x20).unwrap();
    assert_eq!(instructions(&b.variables, 59).len(), 1);
    assert_eq!(instructions(&b.body, 62).len(), 2);
    let accesses = instructions(&b.body, 65);
    assert_eq!(accesses.len(), 3);
    assert!(
        accesses
            .iter()
            .all(|a| a[3] == b.indexed[0].table.unwrap().0)
    );
    assert!(
        instructions(&b.body, 79)
            .iter()
            .any(|op| op[5..] == [0, 5, 2, 3])
    );
    assert_eq!(instructions(&b.body, 61).last().unwrap()[3], accesses[2][2]);
    assert!(compile(1, 1, 0xf0).is_err());
    assert!(compile(0, 2, 0xf0).is_err());
    assert!(compile(0, 1, 0).is_err());
}
