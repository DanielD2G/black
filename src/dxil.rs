//! D3D12 stage metadata that lives outside the DXIL bitcode.
use crate::dxil_spirv::{self, Shader};

fn word(data: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(off..off + 4)?.try_into().ok()?))
}

fn chunk<'a>(bytes: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    if bytes.get(..4)? != b"DXBC" || word(bytes, 24)? as usize != bytes.len() {
        return None;
    }
    let count = word(bytes, 28)? as usize;
    if count > 64 {
        return None;
    }
    for i in 0..count {
        let off = word(bytes, 32 + i * 4)? as usize;
        if bytes.get(off..off + 4)? == tag {
            return bytes.get(off + 8..off + 8 + word(bytes, off + 4)? as usize);
        }
    }
    None
}

pub fn stage(bytes: &[u8]) -> Option<u32> {
    Some(word(chunk(bytes, b"DXIL")?, 0)? >> 16)
}

/// The stage of a Shader Model 4 or 5 container.
fn tokens(bytes: &[u8]) -> Option<(u32, &[u8])> {
    let code = chunk(bytes, b"SHEX").or_else(|| chunk(bytes, b"SHDR"))?;
    Some((word(code, 0)? >> 16, code))
}

/// Whether the general converter reads this container. Black's own DXBC compiler
/// goes first, because it knows the shapes that games use most.
pub fn convertible(bytes: &[u8]) -> bool {
    tokens(bytes).is_some()
}

pub fn selected(bytes: &[u8]) -> bool {
    stage(bytes).is_some() && std::env::var("BLACK_DXIL").as_deref() != Ok("black")
}

pub fn compile(bytes: &[u8], stage: u32) -> Result<Shader, String> {
    dxil_spirv::compile(bytes, stage).map_err(|rc| format!("dxil-spirv stage={stage} rc={rc}"))
}

/// The converter has no format to declare for a storage image of 16-bit numbers
/// that is read, also with min16float. Then it needs a device that takes none.
pub fn compile_for(bytes: &[u8], stage: u32, typed: bool) -> Result<Shader, String> {
    compile(bytes, stage).or_else(|error| match typed {
        true => dxil_spirv::compile_typed_uav(bytes, stage).map_err(|_| error),
        false => Err(error),
    })
}

/// Typed UAV loads without a declared format keep every channel of the view.
/// Only modules that read a storage image pay for the second translation.
pub fn typed_loads(bytes: &[u8], stage: u32, module: Shader, supported: bool) -> Shader {
    if supported
        && reads_storage_image(&module.words)
        && let Ok(typed) = dxil_spirv::compile_typed_uav(bytes, stage)
        && typed.bindings == module.bindings
    {
        return typed;
    }
    module
}

fn reads_storage_image(words: &[u32]) -> bool {
    const IMAGE_READ: u32 = 98;
    let mut code = words.get(5..).unwrap_or_default();
    while let Some(&inst) = code.first() {
        let n = (inst >> 16) as usize;
        if n == 0 || n > code.len() {
            return false;
        }
        if inst & 65535 == IMAGE_READ {
            return true;
        }
        code = &code[n..];
    }
    false
}

pub fn patch_points(hull: &[u8]) -> Option<u32> {
    match tokens(hull) {
        Some((_, code)) => input_points(code),
        None => word(chunk(hull, b"PSV0")?, 4),
    }
    .filter(|n| (1..=32).contains(n))
}

// dcl_input_control_point_count keeps the count in the opcode token.
fn input_points(code: &[u8]) -> Option<u32> {
    let mut at = 8;
    loop {
        let token = word(code, at)?;
        let len = match token & 0x7ff {
            0x93 => return Some(token >> 11 & 0x3f),
            0x35 => word(code, at + 4)?, // Custom data keeps its length apart.
            _ => token >> 24 & 0x7f,
        };
        at += (len as usize).max(1) * 4;
    }
}

#[test]
fn reads_the_patch_size_of_a_token_hull() {
    let code = |body: &[u32]| {
        [0x30050, 2 + body.len() as u32]
            .iter()
            .chain(body)
            .flat_map(|w| w.to_le_bytes())
            .collect::<Vec<_>>()
    };
    let control = 0x93 | 1 << 24 | 16 << 11;
    assert_eq!(input_points(&code(&[0x71 | 1 << 24, control])), Some(16));
    // An immediate constant buffer can hold anything that looks like the opcode.
    assert_eq!(
        input_points(&code(&[0x35, 3, 0x93 | 1 << 24 | 3 << 11, control])),
        Some(16)
    );
    assert_eq!(input_points(&code(&[0x71 | 1 << 24])), None);
}

pub fn threads(words: &[u32]) -> Option<[u32; 3]> {
    let mut code = words.get(5..)?;
    while let Some(&inst) = code.first() {
        let n = (inst >> 16) as usize;
        if n == 0 || n > code.len() {
            return None;
        }
        // OpExecutionMode LocalSize
        if inst & 65535 == 16 && n == 6 && code[2] == 17 {
            return Some([code[3], code[4], code[5]]);
        }
        code = &code[n..];
    }
    None
}

pub fn targets(bytes: &[u8]) -> Result<[u32; 8], String> {
    let mut masks = [0; 8];
    // Older signatures name system outputs without a system value.
    let tokens = convertible(bytes);
    for output in signature(bytes, false)? {
        if if tokens {
            output.name.eq_ignore_ascii_case(b"SV_Target")
        } else {
            matches!(output.system, 0 | 64)
        } {
            *masks
                .get_mut(output.register as usize)
                .ok_or("DXIL output location")? |= u32::from(output.mask);
        }
    }
    Ok(masks)
}

#[test]
fn finds_storage_image_reads() {
    assert!(!reads_storage_image(&[]));
    assert!(!reads_storage_image(&[0, 0, 0, 0, 0, 0x40063, 1, 2, 3]));
    assert!(!reads_storage_image(&[0, 0, 0, 0, 0, 98]));
    assert!(reads_storage_image(&[
        0, 0, 0, 0, 0, 0x40063, 1, 2, 3, 0x50062, 1, 2, 3, 4
    ]));
}

// Metal converts a half that is stored in a float without a word, and takes
// constants of 16 bits. A driver that trusts the module writes other bits, and
// Adreno has halves in storage buffers alone. Metal also gives the remainder of
// negative numbers, which Vulkan does not define.
#[cfg(black_tessellation)]
#[test]
fn halves_are_loaded_and_stored_with_the_type_of_the_pointer() {
    use std::collections::{BTreeMap, BTreeSet};
    let header = include_str!("../probes/dxil/half.h");
    for text in header.split("static const unsigned char ").skip(1) {
        let (name, data) = text.split_once("[] = {").unwrap();
        let bytes: Vec<u8> = data
            .split([',', '\n', '}'])
            .map_while(|n| match n.trim() {
                ";" => None,
                n => Some(n.parse().ok()),
            })
            .flatten()
            .collect();
        let shader = compile_for(&bytes, stage(&bytes).unwrap(), true).unwrap();
        let (mut kinds, mut pointees, mut types) =
            (BTreeSet::new(), BTreeMap::new(), BTreeMap::new());
        let mut code = &shader.words[5..];
        while let Some(&head) = code.first() {
            let (inst, rest) = code.split_at((head >> 16) as usize);
            match (head & 65535, &inst[1..]) {
                (17, [capability]) => {
                    assert!(
                        !(4434..=4436).contains(capability),
                        "{capability} for {name}"
                    );
                }
                (138 | 139, _) => panic!("signed remainder of {name}"),
                (op @ 19..=39, [kind, args @ ..]) => {
                    kinds.insert(*kind);
                    if op == 32 {
                        pointees.insert(*kind, args[1]);
                    }
                }
                (op, [kind, id, args @ ..]) => {
                    if op == 61 {
                        assert_eq!(pointees[&types[&args[0]]], *kind, "load {id} of {name}");
                    } else if op == 62 {
                        assert_eq!(pointees[&types[kind]], types[id], "store {kind} of {name}");
                    }
                    if kinds.contains(kind) {
                        types.insert(*id, *kind);
                    }
                }
                _ => (),
            }
            code = rest;
        }
    }
}

#[test]
fn rejects_truncated_or_zero_length_records() {
    assert_eq!(threads(&[0; 6]), None);
    assert_eq!(threads(&[0, 0, 0, 0, 0, 0x60010, 1, 17, 8, 8]), None);
    assert_eq!(
        threads(&[0, 0, 0, 0, 0, 0x60010, 1, 17, 8, 4, 2]),
        Some([8, 4, 2])
    );
    assert!(stage(&[0xff; 128]).is_none());
}

pub struct Semantic<'a> {
    pub name: &'a [u8],
    pub index: u32,
    pub system: u32,
    pub component: u32,
    pub register: u32,
    pub mask: u8,
    pub usage: u8,
}

pub fn signature(code: &[u8], input: bool) -> Result<Vec<Semantic<'_>>, String> {
    let (data, stride) = [
        (if input { b"ISG1" } else { b"OSG1" }, 32),
        (if input { b"ISGN" } else { b"OSGN" }, 24),
        (if input { b"ISGN" } else { b"OSG5" }, 28),
    ]
    .into_iter()
    .find_map(|(tag, stride)| Some((chunk(code, tag)?, stride)))
    .ok_or("missing DXIL signature")?;
    signature_records(data, stride)
}

pub fn patch_signature(code: &[u8]) -> Result<Vec<Semantic<'_>>, String> {
    if let Some(data) = chunk(code, b"PSG1") {
        return signature_records(data, 32);
    }
    signature_records(
        chunk(code, b"PCSG").ok_or("missing DXBC patch signature")?,
        24,
    )
}

fn signature_records(data: &[u8], stride: usize) -> Result<Vec<Semantic<'_>>, String> {
    // Every layout but ISGN and OSGN starts each record with its stream.
    let skip = if stride == 24 { 0 } else { 4 };
    let count = word(data, 0).ok_or("short DXIL signature")? as usize;
    let offset = word(data, 4).ok_or("short DXIL signature header")? as usize;
    let records = count
        .checked_mul(stride)
        .and_then(|len| data.get(offset..offset.checked_add(len)?))
        .ok_or("short DXIL signature records")?;
    records
        .chunks_exact(stride)
        .map(|record| {
            let record = &record[skip..];
            let name = data
                .get(word(record, 0).unwrap() as usize..)
                .ok_or("invalid DXIL semantic")?;
            let end = name
                .iter()
                .position(|&ch| ch == 0)
                .ok_or("unterminated DXIL semantic")?;
            Ok(Semantic {
                name: &name[..end],
                index: word(record, 4).unwrap(),
                system: word(record, 8).unwrap(),
                component: word(record, 12).unwrap(),
                register: word(record, 16).unwrap(),
                mask: record[20] & 15,
                usage: record[21] & 15,
            })
        })
        .collect()
}

// DXC assigns registers independently when the pixel entry omits SV_Position
// or earlier varyings. Match semantics and edit only the consumer's Input variables.
pub fn link(vs: &[u8], ps: &[u8], words: &mut [u32]) -> Result<(), String> {
    // Shader Model 5 linkage already matches registers.
    if convertible(ps) {
        return Ok(());
    }
    let outputs = signature(vs, false)?;
    let mut locations = std::collections::BTreeMap::new();
    for input in signature(ps, true)? {
        if input.system != 0 {
            continue;
        }
        let output = outputs
            .iter()
            .find(|o| {
                o.system == 0
                    && input.name.eq_ignore_ascii_case(o.name)
                    && o.index == input.index
                    && o.component == input.component
                    && input.mask & !o.mask == 0
            })
            .ok_or_else(|| {
                format!(
                    "unmatched DXIL input {}{}",
                    String::from_utf8_lossy(input.name),
                    input.index
                )
            })?;
        if locations
            .insert(input.register, output.register)
            .is_some_and(|old| old != output.register)
        {
            return Err("incompatible packed DXIL varying".into());
        }
    }
    if locations.iter().all(|(a, b)| a == b) {
        return Ok(());
    }
    let mut inputs = std::collections::BTreeSet::new();
    let mut decorations = Vec::new();
    let mut start = 5;
    while let Some(&head) = words.get(start) {
        let n = (head >> 16) as usize;
        if n == 0 || n > words.len() - start {
            return Err("invalid SPIR-V interface".into());
        }
        match (head & 65535, &words[start + 1..start + n]) {
            (71, [variable, 30, _]) => decorations.push((*variable, start + 3)),
            (59, [_, id, 1, ..]) => {
                inputs.insert(*id);
            }
            (54, _) => break,
            _ => (),
        }
        start += n;
    }
    for (id, pos) in decorations {
        if inputs.contains(&id)
            && let Some(&location) = locations.get(&words[pos])
        {
            words[pos] = location;
        }
    }
    Ok(())
}

#[test]
fn link_moves_only_the_signatures_input_variable() {
    // VS emits COLOR at register 1, PS consumes COLOR at register 0.
    // The output attachment also has location zero and must not move.
    fn container(tag: &[u8; 4], register: u32) -> Vec<u8> {
        let mut bytes = Vec::from(&b"DXBC"[..]);
        bytes.resize(24, 0);
        for n in [90u32, 1, 36] {
            bytes.extend(n.to_le_bytes());
        }
        bytes.extend(tag);
        for n in [46u32, 1, 8, 0, 40, 0, 0, 3, register, 15, 0] {
            bytes.extend(n.to_le_bytes());
        }
        bytes.extend(b"COLOR\0");
        bytes
    }
    let mut words = [
        0x07230203, 0x10300, 0, 16, 0, 0x40047, 3, 30, 0, 0x40047, 4, 30, 0, 0x4003b, 8, 3, 1,
        0x4003b, 9, 4, 3,
    ];
    let ps = container(b"ISG1", 0);
    let mut vs = container(b"OSG1", 1);
    link(&vs, &ps, &mut words).unwrap();
    assert_eq!(words[8], 1);
    assert_eq!(words[12], 0);
    vs[84] = b'X';
    assert!(link(&vs, &ps, &mut words).is_err());
}

/// Input and output control point counts and the tessellator domain of
/// a D3D11 token program. Custom data may contain arbitrary opcode bits.
pub fn patch_layout(bytes: &[u8], stage: u32) -> Result<(u32, u32, u32), String> {
    let (actual, code) = tokens(bytes).ok_or("missing patch tokens")?;
    if !matches!(stage, 3 | 4)
        || actual != stage
        || word(code, 0) != Some((stage << 16) | 0x50)
        || word(code, 4).map(|n| n as usize * 4) != Some(code.len())
    {
        return Err("invalid D3D11 patch program".into());
    }
    let mut at = 8;
    let mut values = [0; 3];
    while at < code.len() {
        let op = word(code, at).ok_or("short patch instruction")?;
        let kind = op & 0x7ff;
        let len = if kind == 0x35 {
            word(code, at + 4).ok_or("short patch data")?
        } else {
            op >> 24 & 127
        };
        if len == 0 || len as usize > (code.len() - at) / 4 {
            return Err("invalid patch instruction length".into());
        }
        if (147..=149).contains(&kind) {
            let value = op >> 11 & 63;
            let field = &mut values[(kind - 147) as usize];
            if len != 1 || *field != 0 || !(1..=if kind == 149 { 3 } else { 32 }).contains(&value) {
                return Err("invalid patch declaration".into());
            }
            *field = value;
        }
        at += len as usize * 4;
    }
    let [input, output, domain] = values;
    if input == 0 || domain == 0 || (output != 0) != (stage == 3) {
        return Err("missing or unexpected patch declaration".into());
    }
    Ok((input, output, domain))
}

#[test]
fn patch_control_counts_and_domain_are_explicit() {
    let code = |stage: u32, declarations: &[u32]| {
        let mut words = vec![
            u32::from_le_bytes(*b"DXBC"),
            0,
            0,
            0,
            0,
            1,
            52 + declarations.len() as u32 * 4,
            1,
            36,
            u32::from_le_bytes(*b"SHEX"),
            8 + declarations.len() as u32 * 4,
            stage << 16 | 0x50,
            2 + declarations.len() as u32,
        ];
        words.extend_from_slice(declarations);
        words
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>()
    };
    let input = 0x01000093 | 32 << 11;
    let output = 0x01000094 | 3 << 11;
    let tri = 0x01000095 | 2 << 11;
    let hs = code(3, &[input, output, tri]);
    assert_eq!(patch_layout(&hs, 3), Ok((32, 3, 2)));
    assert!(patch_layout(&hs, 4).is_err());
    assert_eq!(patch_layout(&code(4, &[input, tri]), 4), Ok((32, 0, 2)));
    for bad in [input, 0x01000094, output | 32 << 11, 0x02000094, 0] {
        assert!(patch_layout(&code(3, &[input, bad, tri]), 3).is_err());
    }
    assert!(patch_layout(&code(4, &[input, output, tri]), 4).is_err());
}
