use super::*;

const VOID: u32 = 1;
pub(super) const FLOAT: u32 = 2;
pub(super) const VECTOR: u32 = 3;
const BOOL: u32 = 4;
const INT: u32 = 5;
const FUNCTION: u32 = 6;
const IN_PTR: u32 = 7;
const OUT_PTR: u32 = 8;
const MAIN: u32 = 9;
pub(super) const COLOR: u32 = 10;
pub(super) const INPUT: u32 = 11;
const OTHER_INPUT: u32 = 12;
pub(super) const HALF: u32 = 13;
pub(super) const ZERO: u32 = 14;
const FOUR: u32 = 15;
pub(super) const ONE: u32 = 16;

// A pixel shader with two inputs and one color around the given body.
fn shader(body: &[(u32, &[u32])]) -> Vec<u32> {
    let mut words = vec![0x07230203, 0x10000, 0, 200, 0];
    let mut add = |op: u32, args: &[u32]| {
        words.push((args.len() as u32 + 1) << 16 | op);
        words.extend_from_slice(args);
    };
    add(17, &[1]);
    add(14, &[0, 1]);
    add(15, &[4, MAIN, 0x6e69616d, 0, INPUT, OTHER_INPUT, COLOR]);
    add(16, &[MAIN, 7]);
    add(71, &[INPUT, 30, 0]);
    add(71, &[OTHER_INPUT, 30, 1]);
    add(71, &[COLOR, 30, 0]);
    add(19, &[VOID]);
    add(22, &[FLOAT, 32]);
    add(23, &[VECTOR, FLOAT, 4]);
    add(20, &[BOOL]);
    add(21, &[INT, 32, 0]);
    add(33, &[FUNCTION, VOID]);
    add(32, &[IN_PTR, 1, VECTOR]);
    add(32, &[OUT_PTR, 3, VECTOR]);
    add(43, &[FLOAT, HALF, 0x3f000000]);
    add(43, &[INT, ZERO, 0]);
    add(43, &[INT, ONE, 1]);
    add(43, &[INT, FOUR, 4]);
    add(59, &[IN_PTR, INPUT, 1]);
    add(59, &[IN_PTR, OTHER_INPUT, 1]);
    add(59, &[OUT_PTR, COLOR, 3]);
    add(54, &[VOID, MAIN, 0, FUNCTION]);
    for (op, args) in body {
        add(*op, args);
    }
    add(56, &[]);
    words
}

// A vertex shader that scales its position, and a pixel shader that discards
// by a product of what the vertex shader passes on.
pub(super) fn pair() -> (Vec<u32>, Vec<u32>) {
    let mut vertex = shader(&[
        (248, &[20]),
        (61, &[VECTOR, 21, INPUT]),
        (81, &[FLOAT, 22, 21, 0]),
        (133, &[FLOAT, 23, 22, HALF]),
        (80, &[VECTOR, 24, 23, 22, 22, 23]),
        (129, &[VECTOR, 25, 24, 21]),
        (62, &[COLOR, 25]),
        (62, &[90, 24]),
        (253, &[]),
    ]);
    // The color becomes the position, and another output goes to the pixel shader.
    let at = Module::parse(&vertex).map(|m| {
        let last = (0..m.body).rfind(|&i| m.insts[i].0 == 71 && m.args(i)[0] == COLOR);
        (m.insts[last.unwrap()].1, m.insts[m.body].1)
    });
    let (color, main) = at.unwrap();
    vertex.splice(main..main, [4 << 16 | 59, OUT_PTR, 90, 3]);
    vertex.splice(
        color..color + 4,
        [4 << 16 | 71, COLOR, 11, 0, 4 << 16 | 71, 90, 30, 0],
    );
    let pixel = shader(&[
        (248, &[20]),
        (61, &[VECTOR, 21, INPUT]),
        (81, &[FLOAT, 22, 21, 1]),
        (133, &[FLOAT, 23, 22, HALF]),
        (184, &[BOOL, 24, 23, HALF]),
        (247, &[26, 0]),
        (250, &[24, 25, 26]),
        (248, &[25]),
        (252, &[]),
        (248, &[26]),
        (62, &[COLOR, 21]),
        (253, &[]),
    ]);
    (vertex, pixel)
}

// Discards by one channel. When a constant is not zero it is another one, by a
// selection, by a branch, or never.
pub(super) fn choice(way: u32) -> Vec<u32> {
    let mut body: Vec<(u32, &[u32])> = vec![
        (248, &[20]),
        (61, &[VECTOR, 21, INPUT]),
        (81, &[FLOAT, 22, 21, 0]),
        (81, &[FLOAT, 23, 21, 1]),
        (65, &[114, 30, 113, ZERO, ONE]),
        (61, &[VECTOR, 31, 30]),
        (81, &[FLOAT, 32, 31, 2]),
        (183, &[BOOL, 33, 32, 115]),
    ];
    match way {
        0 => body.push((83, &[FLOAT, 40, 22])),
        1 => body.extend([
            (169, &[INT, 34, 33, 116, ZERO][..]),
            (171, &[BOOL, 35, 34, ZERO]),
            (169, &[FLOAT, 40, 35, 23, 22]),
        ]),
        _ => body.extend([
            (247, &[38, 0][..]),
            (250, &[33, 37, 38]),
            (248, &[37]),
            (249, &[38]),
            (248, &[38]),
            (245, &[FLOAT, 40, 23, 37, 22, 20]),
        ]),
    }
    body.extend([
        (184, &[BOOL, 41, 40, HALF][..]),
        (247, &[43, 0]),
        (250, &[41, 42, 43]),
        (248, &[42]),
        (252, &[]),
        (248, &[43]),
        (62, &[COLOR, 21]),
        (253, &[]),
    ]);
    with_constants(&body)
}

// The same as `shader`, with a constant buffer in 113 and rows of it through 114.
pub(super) fn with_constants(body: &[(u32, &[u32])]) -> Vec<u32> {
    let mut words = shader(body);
    let places = Module::parse(&words).map(|m| {
        let first = (0..m.body).find(|&i| m.insts[i].0 == 19).unwrap();
        (m.insts[first].1, m.insts[m.body].1)
    });
    let (types, main) = places.unwrap();
    let mut extra = Vec::new();
    put(&mut extra, 43, &[FLOAT, 115, 0]);
    put(&mut extra, 43, &[INT, 116, u32::MAX]);
    put(&mut extra, 28, &[110, VECTOR, FOUR]);
    put(&mut extra, 30, &[111, 110]);
    put(&mut extra, 32, &[112, 2, 111]);
    put(&mut extra, 32, &[114, 2, VECTOR]);
    put(&mut extra, 59, &[112, 113, 2]);
    words.splice(main..main, extra);
    let mut binding = Vec::new();
    put(&mut binding, 71, &[113, 33, 7]);
    words.splice(types..types, binding);
    words
}

// Discards by a number of a table that the shader carries.
pub(super) fn table() -> Vec<u32> {
    let mut words = shader(&[
        (248, &[20]),
        (61, &[VECTOR, 21, INPUT]),
        (81, &[FLOAT, 22, 21, 1]),
        (109, &[INT, 23, 22]),
        (65, &[106, 105, 104, 23]),
        (61, &[VECTOR, 24, 105]),
        (81, &[FLOAT, 25, 24, 0]),
        (184, &[BOOL, 26, 25, HALF]),
        (247, &[28, 0]),
        (250, &[26, 27, 28]),
        (248, &[27]),
        (252, &[]),
        (248, &[28]),
        (62, &[COLOR, 21]),
        (253, &[]),
    ]);
    let main = Module::parse(&words).map(|m| m.insts[m.body].1).unwrap();
    let mut extra = Vec::new();
    put(&mut extra, 43, &[FLOAT, 100, 0x3e80_0000]);
    put(&mut extra, 44, &[VECTOR, 101, 100, HALF, HALF, HALF]);
    put(&mut extra, 44, &[VECTOR, 102, HALF, HALF, 100, HALF]);
    put(&mut extra, 28, &[103, VECTOR, FOUR]);
    put(&mut extra, 32, &[107, 6, 103]);
    put(&mut extra, 32, &[106, 6, VECTOR]);
    put(&mut extra, 44, &[103, 108, 101, 102, 102, 101]);
    put(&mut extra, 59, &[107, 104, 6, 108]);
    words.splice(main..main, extra);
    words
}

// Discards by what a loop adds up.
pub(super) fn walk() -> Vec<u32> {
    shader(&[
        (248, &[19]),
        (61, &[VECTOR, 30, INPUT]),
        (249, &[31]),
        (248, &[31]),
        (245, &[INT, 32, ZERO, 19, 33, 34]),
        (245, &[VECTOR, 20, 30, 19, 36, 34]),
        (176, &[BOOL, 37, 32, FOUR]),
        (246, &[38, 34, 0]),
        (250, &[37, 39, 38]),
        (248, &[39]),
        (129, &[VECTOR, 36, 20, 30]),
        (249, &[34]),
        (248, &[34]),
        (128, &[INT, 33, 32, ONE]),
        (249, &[31]),
        (248, &[38]),
        (81, &[FLOAT, 40, 20, 0]),
        (133, &[FLOAT, 41, 40, HALF]),
        (184, &[BOOL, 42, 41, HALF]),
        (247, &[44, 0]),
        (250, &[42, 43, 44]),
        (248, &[43]),
        (252, &[]),
        (248, &[44]),
        (62, &[COLOR, 20]),
        (253, &[]),
    ])
}

fn ops(words: &[u32]) -> Vec<u32> {
    let m = Module::parse(words).unwrap();
    m.insts[m.body..].iter().map(|i| i.0).collect()
}

fn mix(words: impl IntoIterator<Item = u64>) -> u64 {
    words.into_iter().fold(0x9e37_79b9_7f4a_7c15, |h, w| {
        let h = (h ^ w).wrapping_mul(0xff51_afd7_ed55_8ccd);
        h ^ h >> 32
    })
}

#[derive(Debug, PartialEq)]
enum End {
    Killed,
    Returned(std::collections::BTreeMap<u64, Vec<u64>>), // What it stored.
}

// Runs a shader where every operation with floats is some fixed function of its
// operands. Two shaders that end alike do so for any arithmetic. Copies,
// selections and integers mean what they say, or no loop would end. None when
// it takes too long.
fn execute(words: &[u32], seed: u64, first: bool) -> Option<End> {
    let m = Module::parse(words).unwrap();
    let mut values: Vec<Vec<u64>> = vec![Vec::new(); m.defs.len()];
    let mut stored = std::collections::BTreeMap::new();
    let (mut i, mut last, mut here) = (0, 0, 0);
    for _ in 0..100_000 {
        let (op, args) = (m.insts[i].0, m.args(i));
        let get = |id: u32| values[id as usize].clone();
        let n = args.get(1).map_or(1, |&id| m.width(id).max(1));
        let mut jump = None;
        let result: Option<Vec<u64>> = match op {
            43 => Some(vec![args[2].into()]),
            1 | 42 | 46 => Some(vec![0; n]),
            41 => Some(vec![1]),
            59 if args[2] == 9 => Some(vec![9]),
            59 => Some(vec![args[1].into()]),
            44 | 80 => Some(args[2..].iter().flat_map(|&id| get(id)).collect()),
            79 => {
                let both = [get(args[2]), get(args[3])].concat();
                Some(args[4..].iter().map(|&c| both[c as usize]).collect())
            }
            81 if m.width(args[2]) != 0 => Some(vec![get(args[2])[args[3] as usize]]),
            83 => Some(get(args[2])),
            61 if get(args[2]) == [9] => Some(vec![first.into()]),
            65 if get(args[2]) == [9] => Some(vec![9]),
            61 => Some(
                (0..n as u64)
                    .map(|c| mix([seed, get(args[2])[0], c]) as u32 as u64)
                    .collect(),
            ),
            // The other pixels of the quad agree in half of the runs.
            210 | 211 => Some(vec![(seed & 1) << 23]),
            62 => {
                stored.insert(get(args[0])[0], get(args[1]));
                None
            }
            245 => {
                let pairs = args[2..].as_chunks::<2>().0;
                Some(get(pairs.iter().find(|p| p[1] == last)?[0]))
            }
            248 => {
                (last, here) = (here, args[0]);
                None
            }
            249 => {
                jump = Some(args[0]);
                None
            }
            250 => {
                jump = Some(args[if get(args[0])[0] == 1 { 1 } else { 2 }]);
                None
            }
            252 => return Some(End::Killed),
            253 => return Some(End::Returned(stored)),
            _ if i < m.body || matches!(op, 54 | 246 | 247) => None,
            _ => {
                let from = if op == 12 { 4 } else { 2 };
                let literal = match op {
                    81 => 3,
                    87 | 88 | 95 => 4,
                    89 | 90 => 5,
                    _ => NONE,
                };
                let operands: Vec<Vec<u64>> = (from..args.len())
                    .map(|at| {
                        if at == literal {
                            vec![args[at].into()]
                        } else {
                            get(args[at])
                        }
                    })
                    .collect();
                let across = matches!(op, 61 | 65 | 81 | 86..=107 | 148..=155)
                    || op == 12 && matches!(args[3], 54..=72)
                    || op == 124 && operands[0].len() != n;
                let kind = if op == 142 { 133 } else { op };
                Some(
                    (0..n)
                        .map(|c| {
                            let lane = |v: &Vec<u64>| v[if v.len() == 1 { 0 } else { c }];
                            let hash = if across {
                                mix([kind.into(), c as u64].into_iter().chain(operands.concat()))
                            } else {
                                let name = u64::from(if op == 12 { args[3] } else { 0 });
                                mix([kind.into(), name]
                                    .into_iter()
                                    .chain(operands.iter().map(lane)))
                            };
                            let int = |at: usize| lane(&operands[at]) as u32;
                            let holds = |test: bool| u64::from(test);
                            match op {
                                112 => (int(0) as f32).to_bits().into(),
                                124 if !across => lane(&operands[0]),
                                126 => int(0).wrapping_neg().into(),
                                128 => int(0).wrapping_add(int(1)).into(),
                                130 => int(0).wrapping_sub(int(1)).into(),
                                132 => int(0).wrapping_mul(int(1)).into(),
                                166 => lane(&operands[0]) | lane(&operands[1]),
                                167 => lane(&operands[0]) & lane(&operands[1]),
                                168 => 1 - lane(&operands[0]),
                                169 if lane(&operands[0]) == 1 => lane(&operands[1]),
                                169 => lane(&operands[2]),
                                170 => holds(int(0) == int(1)),
                                171 => holds(int(0) != int(1)),
                                172 => holds(int(0) > int(1)),
                                174 => holds(int(0) >= int(1)),
                                175 => holds(int(0) as i32 >= int(1) as i32),
                                176 => holds(int(0) < int(1)),
                                194 => int(0).wrapping_shr(int(1)).into(),
                                196 => int(0).wrapping_shl(int(1)).into(),
                                197 => (int(0) | int(1)).into(),
                                198 => (int(0) ^ int(1)).into(),
                                199 => (int(0) & int(1)).into(),
                                200 => (!int(0)).into(),
                                154..=157 | 164..=191 => hash >> 7 & 1,
                                _ => (hash as u32).into(),
                            }
                        })
                        .collect(),
                )
            }
        };
        if let Some(value) = result {
            values[args[1] as usize] = value;
        }
        i = match jump {
            Some(label) => m.defs[label as usize],
            None => i + 1,
        };
    }
    None
}

// The split shader does what the original did, and its first part discards the
// same pixels without giving any color.
fn check(words: &[u32], study: &Study) -> [usize; 2] {
    let split = &study.split;
    let mut ends = [0; 2];
    for seed in 0..64 {
        let Some(end) = execute(words, seed, false) else {
            continue;
        };
        let first = execute(split, seed, true).unwrap();
        assert_eq!(execute(&study.alone, seed, false).as_ref(), Some(&first));
        if end == End::Killed {
            assert_eq!(first, End::Killed);
        } else {
            assert_eq!(first, End::Returned(Default::default()));
        }
        ends[usize::from(end == End::Killed)] += 1;
        assert_eq!(execute(split, seed, false), Some(end));
    }
    ends
}

const KILL: [(u32, &[u32]); 6] = [
    (81, &[FLOAT, 21, 20, 3]),
    (184, &[BOOL, 22, 21, HALF]),
    (247, &[24, 0]),
    (250, &[22, 23, 24]),
    (248, &[23]),
    (252, &[]),
];

fn split(words: &[u32]) -> Study {
    let study = study(words);
    assert_eq!(study.flags, DISCARD);
    let ends = check(words, &study);
    assert!(ends[0] > 8 && ends[1] > 8, "{ends:?}");
    study
}

// What a shader runs to know whether it discards: the operations up to the
// question about the pass.
fn first_ops(study: &Study) -> Vec<u32> {
    let all = ops(&study.split);
    let end = all.windows(4).position(|w| w == [65, 61, 171, 247]);
    all[..end.unwrap()].to_vec()
}

#[test]
fn moves_only_what_a_discard_needs() {
    let mut body: Vec<(u32, &[u32])> = vec![(248, &[19]), (61, &[VECTOR, 20, INPUT])];
    body.extend(KILL);
    // An expensive loop that only shapes the color.
    body.extend([
        (248, &[24][..]),
        (61, &[VECTOR, 30, OTHER_INPUT]),
        (249, &[31]),
        (248, &[31]),
        (245, &[INT, 32, ZERO, 24, 33, 34]),
        (245, &[VECTOR, 35, 30, 24, 36, 34]),
        (176, &[BOOL, 37, 32, FOUR]),
        (246, &[38, 34, 0]),
        (250, &[37, 39, 38]),
        (248, &[39]),
        (133, &[VECTOR, 36, 35, 35]),
        (249, &[34]),
        (248, &[34]),
        (128, &[INT, 33, 32, ONE]),
        (249, &[31]),
        (248, &[38]),
        (62, &[COLOR, 35]),
        (253, &[]),
    ]);
    let study = split(&shader(&body));
    assert_eq!(first_ops(&study), [54, 248, 61, 81, 184]);
    assert!(study.first_cost < study.cost);
    let alone = [54, 248, 61, 81, 184, 247, 250, 248, 252, 248, 253, 56];
    assert_eq!(ops(&study.alone), alone);
}

#[test]
fn drops_the_decorations_of_what_is_gone() {
    let mut body: Vec<(u32, &[u32])> = vec![(248, &[19]), (61, &[VECTOR, 20, INPUT])];
    body.extend(KILL);
    body.extend([
        (248, &[24][..]),
        (133, &[VECTOR, 30, 20, 20]),
        (62, &[COLOR, 30]),
        (253, &[]),
    ]);
    let mut words = shader(&body);
    let types = words.iter().position(|&w| w == (2 << 16 | 19)).unwrap();
    words.splice(types..types, [3 << 16 | 71, 30, 42, 3 << 16 | 71, 21, 42]);
    let study = split(&words);
    let targets = |words: &[u32]| {
        let m = Module::parse(words).unwrap();
        let named = (0..m.insts.len()).filter(|&i| m.insts[i].0 == 71 && m.args(i)[1] == 42);
        assert!(
            (0..m.insts.len()).all(|i| m.insts[i].0 != 71 || m.defs[m.args(i)[0] as usize] != NONE)
        );
        named.map(|i| m.args(i)[0]).collect::<Vec<_>>()
    };
    assert_eq!(targets(&study.split), [30, 21]);
    assert!(!targets(&study.alone).contains(&30));
}

// Like a compiled shader: the light and the alpha share a register to the end.
#[test]
fn follows_one_lane_through_a_shared_register() {
    let mut body: Vec<(u32, &[u32])> = vec![
        (248, &[19]),
        (61, &[VECTOR, 40, INPUT]),
        (61, &[VECTOR, 30, OTHER_INPUT]),
        (79, &[VECTOR, 41, 30, 40, 0, 1, 2, 7]),
        (249, &[31]),
        (248, &[31]),
        (245, &[INT, 32, ZERO, 19, 33, 34]),
        (245, &[VECTOR, 35, 41, 19, 36, 34]),
        (176, &[BOOL, 37, 32, FOUR]),
        (246, &[38, 34, 0]),
        (250, &[37, 39, 38]),
        (248, &[39]),
        (133, &[VECTOR, 42, 35, 35]),
        (79, &[VECTOR, 36, 42, 35, 0, 1, 2, 7]),
        (249, &[34]),
        (248, &[34]),
        (128, &[INT, 33, 32, ONE]),
        (249, &[31]),
        (248, &[38]),
        (79, &[VECTOR, 43, 35, 35, 3, 3, 3, 3]),
        (142, &[VECTOR, 44, 43, HALF]),
        (79, &[VECTOR, 20, 35, 44, 0, 1, 2, 4]),
    ];
    body.extend(KILL);
    body.extend([(248, &[24][..]), (62, &[COLOR, 20]), (253, &[])]);
    let study = split(&shader(&body));
    // One product of the lane, and neither the loop nor the other input.
    assert_eq!(first_ops(&study), [54, 248, 61, 81, 133, 184]);
}

#[test]
fn keeps_the_loop_that_decides_a_discard() {
    let mut body: Vec<(u32, &[u32])> = vec![
        (248, &[19]),
        (61, &[VECTOR, 30, INPUT]),
        (249, &[31]),
        (248, &[31]),
        (245, &[INT, 32, ZERO, 19, 33, 34]),
        (245, &[VECTOR, 20, 30, 19, 36, 34]),
        (176, &[BOOL, 37, 32, FOUR]),
        (246, &[38, 34, 0]),
        (250, &[37, 39, 38]),
        (248, &[39]),
        (129, &[VECTOR, 36, 20, 30]),
        (249, &[34]),
        (248, &[34]),
        (128, &[INT, 33, 32, ONE]),
        (249, &[31]),
        (248, &[38]),
    ];
    body.extend(KILL);
    body.extend([(248, &[24][..]), (62, &[COLOR, 20]), (253, &[])]);
    let first = first_ops(&split(&shader(&body)));
    assert!(first.contains(&246) && first.contains(&129));
}

#[test]
fn keeps_a_loop_exit_inside_a_selection() {
    let mut body: Vec<(u32, &[u32])> = vec![
        (248, &[19]),
        (61, &[VECTOR, 30, INPUT]),
        (249, &[31]),
        (248, &[31]),
        (245, &[VECTOR, 20, 30, 19, 36, 34]),
        (246, &[38, 34, 0]),
        (249, &[39]),
        (248, &[39]),
        (129, &[VECTOR, 36, 20, 30]),
        (81, &[FLOAT, 40, 36, 0]),
        (184, &[BOOL, 41, 40, HALF]),
        (247, &[42, 0]),
        (250, &[41, 38, 42]),
        (248, &[42]),
        (249, &[34]),
        (248, &[34]),
        (249, &[31]),
        (248, &[38]),
    ];
    body.extend(KILL);
    body.extend([(248, &[24][..]), (62, &[COLOR, 20]), (253, &[])]);
    let first = first_ops(&split(&shader(&body)));
    assert_eq!(first.iter().filter(|&&op| op == 250).count(), 1);
}

#[test]
fn joins_every_discard_of_a_shader() {
    let mut body: Vec<(u32, &[u32])> = vec![(248, &[19]), (61, &[VECTOR, 20, INPUT])];
    body.extend(KILL);
    body.extend([
        (248, &[24][..]),
        (61, &[VECTOR, 50, OTHER_INPUT]),
        (81, &[FLOAT, 51, 50, 1]),
        (184, &[BOOL, 52, 51, HALF]),
        (247, &[54, 0]),
        (250, &[52, 54, 53]), // This one discards when its condition fails.
        (248, &[53]),
        (252, &[]),
        (248, &[54]),
        (62, &[COLOR, 50]),
        (253, &[]),
    ]);
    split(&shader(&body));
}

#[test]
fn refuses_what_it_cannot_repeat() {
    // A gradient taken after a discard may not see the same neighbors before it.
    let mut body: Vec<(u32, &[u32])> = vec![(248, &[19]), (61, &[VECTOR, 20, INPUT])];
    body.extend(KILL);
    body.extend([
        (248, &[24][..]),
        (207, &[VECTOR, 50, 20]),
        (81, &[FLOAT, 51, 50, 1]),
        (184, &[BOOL, 52, 51, HALF]),
        (247, &[54, 0]),
        (250, &[52, 53, 54]),
        (248, &[53]),
        (252, &[]),
        (248, &[54]),
        (62, &[COLOR, 20]),
        (253, &[]),
    ]);
    let after = study(&shader(&body));
    assert_eq!((after.flags, after.split.len()), (DISCARD | GRADIENT, 0));
    // A discard inside another branch.
    let nested: Vec<(u32, &[u32])> = vec![
        (248, &[19]),
        (61, &[VECTOR, 20, INPUT]),
        (81, &[FLOAT, 40, 20, 0]),
        (184, &[BOOL, 41, 40, HALF]),
        (247, &[43, 0]),
        (250, &[41, 42, 43]),
        (248, &[42]),
        (81, &[FLOAT, 21, 20, 3]),
        (184, &[BOOL, 22, 21, HALF]),
        (247, &[24, 0]),
        (250, &[22, 23, 24]),
        (248, &[23]),
        (252, &[]),
        (248, &[24]),
        (249, &[43]),
        (248, &[43]),
        (62, &[COLOR, 20]),
        (253, &[]),
    ];
    let nested = study(&shader(&nested));
    assert_eq!((nested.flags, nested.split.len()), (DISCARD | OTHER, 0));
}

#[test]
fn a_shader_without_discards_stops_at_once() {
    let body: &[(u32, &[u32])] = &[
        (248, &[19]),
        (61, &[VECTOR, 20, INPUT]),
        (62, &[COLOR, 20]),
        (253, &[]),
    ];
    let words = shader(body);
    let study = study(&words);
    assert_eq!((study.flags, study.first_cost), (0, 0));
    assert_eq!(first_ops(&study), [54, 248]);
    assert_eq!(check(&words, &study), [64, 0]);
    assert_eq!(ops(&study.alone), [54, 248, 253, 56]);
    // Offsets into the decorations of the original are still good.
    let end = words.iter().position(|&w| w == (2 << 16 | 19)).unwrap();
    assert_eq!(words[5..end], study.split[5..end]);
}

// One pixel and what a draw does there. The stencil is a third channel.
#[derive(Clone, Copy, Debug)]
struct Fragment {
    z: u32,
    less: bool,
    equal: bool,
    greater: bool,
    write: bool,
    blend: bool,
    primed: bool,
    mask: usize,
    color: u64,
    test: Option<(u64, u64)>, // Bits that the stencil must have.
    bits: u64,                // Bits that passing replaces.
    set: u64,
    misses: bool, // A failed depth test adds one to those bits.
}

const PLAIN: Fragment = Fragment {
    z: 1,
    less: true,
    equal: true,
    greater: false,
    write: true,
    blend: false,
    primed: true,
    mask: 3,
    color: 1,
    test: None,
    bits: 0,
    set: 0,
    misses: false,
};

type Pixel = ([u64; 2], u32, u64);

fn shade(run: &[Fragment], start: Pixel, primed: bool) -> Pixel {
    let (mut color, mut depth, mut stencil) = start;
    let seen =
        |f: &Fragment, stencil: u64| f.test.is_none_or(|(mask, value)| stencil & mask == value);
    if primed {
        for f in run.iter().filter(|f| f.primed) {
            if f.z <= depth && seen(f, stencil) {
                depth = f.z;
                // The first pass may leave any color behind.
                for (_, c) in color
                    .iter_mut()
                    .enumerate()
                    .filter(|(i, _)| f.mask >> i & 1 != 0)
                {
                    *c = 0xbad;
                }
            }
        }
    }
    for f in run {
        if !seen(f, stencil) {
            continue;
        }
        let replayed = primed && f.primed;
        let pass = f.z == depth && (f.equal || replayed)
            || !replayed && (f.z < depth && f.less || f.z > depth && f.greater);
        if !pass {
            if f.misses {
                stencil = stencil & !f.bits | (stencil + 1) & f.bits;
            }
            continue;
        }
        stencil = stencil & !f.bits | f.set & f.bits;
        if f.write && !replayed {
            depth = f.z;
        }
        for (i, c) in color.iter_mut().enumerate() {
            if f.mask >> i & 1 != 0 {
                *c = f.color + if f.blend { c.wrapping_mul(31) } else { 0 };
            }
        }
    }
    (color, depth, stencil)
}

// The rule of native/prime11.h, without a GPU: every run it accepts gives the
// color, the depth and the stencil of the original order.
#[test]
fn priming_gives_the_original_pixel() {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 20) % n
    };
    let mut hidden = 0;
    for _ in 0..200_000 {
        let mask = 1 + next(3) as usize;
        let bits = [0, 3, 12][next(3) as usize];
        let count = 1 + next(8);
        let run: Vec<Fragment> = (0..count)
            .map(|i| {
                let mut f = Fragment {
                    z: next(4) as u32,
                    mask,
                    color: i + 1,
                    bits,
                    set: next(16),
                    misses: next(3) == 0,
                    ..PLAIN
                };
                if next(2) == 0 {
                    let other = 15 & !bits & next(16);
                    f.test = Some((other, next(16) & other));
                }
                match next(4) {
                    0 => (f.primed, f.equal) = (false, next(2) == 0),
                    1 => {
                        (f.primed, f.write, f.blend) = (false, false, next(2) == 0);
                        (f.less, f.equal, f.greater) = (next(2) == 0, next(2) == 0, next(2) == 0);
                        f.mask = mask & next(4) as usize;
                        f.bits = bits & next(16);
                        let test = next(16);
                        f.test = Some((test, next(16) & test));
                    }
                    _ => {}
                }
                f
            })
            .collect();
        let start = ([100, 200], next(5) as u32, next(16));
        assert_eq!(
            shade(&run, start, true),
            shade(&run, start, false),
            "{run:?}"
        );
        hidden += usize::from(run.iter().filter(|f| f.primed).count() > 1);
    }
    assert!(hidden > 100_000);
    // Breaking any part of the rule shows.
    let start = ([0, 0], 3, 0);
    let differs = |run: &[Fragment]| shade(run, start, true) != shade(run, start, false);
    // The first of two equal depths wins a strict test, so it cannot be primed.
    let strict = Fragment {
        equal: false,
        ..PLAIN
    };
    assert!(differs(&[strict, Fragment { color: 2, ..strict }]));
    // A primed draw does not hide a channel that it leaves alone.
    let far = Fragment {
        z: 2,
        primed: false,
        ..PLAIN
    };
    assert!(differs(&[far, Fragment { mask: 1, ..PLAIN }]));
    // Nor stencil bits that only one of the draws writes.
    let marks = Fragment {
        z: 2,
        bits: 3,
        set: 1,
        ..PLAIN
    };
    assert!(differs(&[marks, PLAIN]));
    // And no draw may test what the run writes.
    let looks = Fragment {
        test: Some((3, 1)),
        ..marks
    };
    assert!(differs(&[marks, Fragment { z: 1, ..looks }]));
}
