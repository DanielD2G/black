use super::*;
use crate::pe::Image;

pub(super) fn reachable<const LIMIT: usize>(
    bytes: &[u8],
    base: u64,
    sites: &[u64],
    out: &mut Vec<Instruction>,
) -> (Vec<u64>, bool) {
    use iced_x86::FlowControl;
    let range = base..base + bytes.len() as u64;
    let mut pending = std::collections::VecDeque::from_iter(
        sites.iter().copied().filter(|site| range.contains(site)),
    );
    let mut visited = std::collections::HashSet::new();
    let mut invalid = Vec::new();
    while let Some(ip) = pending.pop_front() {
        if !range.contains(&ip) || !visited.insert(ip) {
            continue;
        }
        if visited.len() > LIMIT {
            return (invalid, true);
        }
        let tail = &bytes[(ip - base) as usize..];
        let i = Decoder::with_ip(64, tail, ip, DecoderOptions::NONE).decode();
        if i.is_invalid() {
            invalid.push(ip);
            continue;
        }
        match i.flow_control() {
            FlowControl::ConditionalBranch => {
                pending.push_back(i.next_ip());
                pending.push_back(i.near_branch_target());
            }
            FlowControl::UnconditionalBranch => pending.push_back(i.near_branch_target()),
            FlowControl::Call | FlowControl::IndirectCall | FlowControl::Next => {
                pending.push_back(i.next_ip());
            }
            _ => {}
        }
        if !matches!(i.mnemonic(), M::Nop | M::Int3) {
            out.push(i);
        }
    }
    (invalid, false)
}

fn slot(image: &Image, instruction: &Instruction) -> Option<u64> {
    if !matches!(instruction.mnemonic(), M::Call | M::Jmp) {
        return None;
    }
    if instruction.is_ip_rel_memory_operand() {
        return image.read64(instruction.ip_rel_memory_address()).ok();
    }
    if instruction.op0_kind() == Op::NearBranch64 {
        let target = instruction.near_branch_target();
        let stub =
            Decoder::with_ip(64, image.code(target).ok()?, target, DecoderOptions::NONE).decode();
        if stub.mnemonic() == M::Jmp && stub.is_ip_rel_memory_operand() {
            return image.read64(stub.ip_rel_memory_address()).ok();
        }
    }
    None
}

type Functions = std::collections::BTreeMap<u64, std::rc::Rc<str>>;

pub(super) fn import_name<'a>(
    image: &'a Image,
    instruction: &Instruction,
    dynamic: Option<&'a Functions>,
) -> Option<&'a str> {
    let address = slot(image, instruction)?;
    let name = image
        .imports
        .get(&address)
        .or_else(|| dynamic?.get(&address))?;
    (!name.is_empty()
        && name.len() <= 150
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._!@#$?-".contains(&b)))
    .then_some(name.as_ref())
}

#[derive(Default)]
pub(crate) struct Imports<'a> {
    pub reachable: Vec<&'a str>,
    pub callees: Vec<&'a str>,
}

pub(crate) fn following_imports<'a>(
    image: &'a Image,
    dynamic: &'a Functions,
    ip: u64,
) -> Imports<'a> {
    let mut names = Imports::default();
    let Ok(bytes) = image.code(ip) else {
        return names;
    };
    let mut instructions = Vec::new();
    let mut targets = Vec::new();
    reachable::<256>(bytes, ip, &[ip], &mut instructions);
    for i in &instructions {
        if let Some(name) = import_name(image, i, Some(dynamic)) {
            if !names.reachable.contains(&name) {
                names.reachable.push(name);
                if names.reachable.len() == 16 {
                    return names;
                }
            }
        } else if targets.len() < 8 && i.mnemonic() == M::Call && i.op0_kind() == Op::NearBranch64 {
            let target = i.near_branch_target();
            if !targets.contains(&target) {
                targets.push(target);
            }
        }
    }
    for target in targets {
        let Ok(code) = image.code(target) else {
            continue;
        };
        instructions.clear();
        reachable::<64>(code, target, &[target], &mut instructions);
        for i in &instructions {
            if let Some(name) = import_name(image, i, Some(dynamic))
                && !names.reachable.contains(&name)
                && !names.callees.contains(&name)
            {
                names.callees.push(name);
                if names.reachable.len() + names.callees.len() == 16 {
                    return names;
                }
            }
        }
    }
    names
}

#[test]
fn reports_reachable_imports_and_one_hop_thunks_only() {
    let code = [
        0xff, 0x15, 26, 0, 0, 0, 0xe8, 8, 0, 0, 0, 0xff, 0x15, 15, 0, 0, 0, 0xc3, 0x90, 0xff, 0x25,
        15, 0, 0, 0, 0xff, 0x15, 17, 0, 0, 0, 0xc3,
    ];
    let mut img = crate::tests::vm(&code).image;
    for (index, label) in ["api.dll!First", "api.dll!Second", "api.dll!Dead"]
        .into_iter()
        .enumerate()
    {
        let addr = crate::pe::IMPORTS + index as u64 * 16;
        img.put64(img.entry + 32 + index as u64 * 8, addr).unwrap();
        img.imports.insert(addr, label.into());
    }
    assert_eq!(
        following_imports(&img, &Functions::new(), img.entry).reachable,
        ["api.dll!First", "api.dll!Second"]
    );
    img.imports
        .insert(crate::pe::IMPORTS, "api.dll!bad\nlabel".into());
    assert_eq!(
        following_imports(&img, &Functions::new(), img.entry).reachable,
        ["api.dll!Second"]
    );
    assert!(
        following_imports(&img, &Functions::new(), 0)
            .reachable
            .is_empty()
    );
}

#[test]
fn separates_dynamic_imports_in_direct_callees_from_the_callers_branches() {
    let mut code = [0xcc; 128];
    code[..2].copy_from_slice(&[0x74, 6]);
    for (at, data) in [(2, 80), (8, 88), (24, 88), (30, 96), (36, 104), (48, 112)] {
        code[at..at + 6].copy_from_slice(&[0xff, 0x15, (data - at - 6) as u8, 0, 0, 0]);
    }
    for (at, target) in [(14, 24), (42, 48)] {
        code[at..at + 6].copy_from_slice(&[0xe8, (target - at - 5) as u8, 0, 0, 0, 0xc3]);
    }
    code[54] = 0xc3;
    let mut img = crate::tests::vm(&code).image;
    let mut dynamic = Functions::new();
    for (index, name) in ["A", "B", "C", "bad\nname", "nested"]
        .into_iter()
        .enumerate()
    {
        let addr = crate::pe::IMPORTS + index as u64 * 16;
        img.put64(img.entry + 80 + index as u64 * 8, addr).unwrap();
        dynamic.insert(addr, name.into());
    }
    let mut names = following_imports(&img, &dynamic, img.entry);
    names.reachable.sort_unstable();
    assert_eq!(names.reachable, ["A", "B"]);
    assert_eq!(names.callees, ["C"]);
}

#[test]
fn caps_imports_per_stop_and_filters_dynamic_names() {
    let mut img = crate::tests::vm(&[0xc3; 128]).image;
    let mut dynamic = Functions::new();
    for n in 0..20 {
        let addr = crate::pe::IMPORTS + n * 16;
        let site = img.entry + n * 6;
        let data = img.entry + 128 + n * 8;
        img.put64(site, 0xc3c30000000015ff | ((data - site - 6) << 16))
            .unwrap();
        img.put64(data, addr).unwrap();
        let name = match n {
            0 => String::new(),
            1 => "A".repeat(151),
            _ => format!("api.dll!F{n}"),
        };
        dynamic.insert(addr, name.into());
    }
    let names = following_imports(&img, &dynamic, img.entry);
    assert_eq!(names.reachable.len(), 16);
    assert_eq!(names.reachable[0], "api.dll!F2");
    assert_eq!(names.reachable[15], "api.dll!F17");
}
