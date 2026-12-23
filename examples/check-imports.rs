use black::{Inspector, pe::Image};
use std::collections::{BTreeSet, HashMap};
use std::io::{self, BufRead};

use iced_x86::{
    Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess,
    OpKind, Register,
};

// A name alone is only a hint. Follow a RIP-relative LEA to the x64 ABI
// argument register, allowing register copies but no intervening branches,
// calls or overwrites. Accept indirect IAT calls and linker jump thunks.
fn loader_call<'a>(image: &'a Image, call: &Instruction) -> Option<&'a str> {
    let mut i = *call;
    for _ in 0..4 {
        if i.is_ip_rel_memory_operand() {
            let import = image.read64(i.ip_rel_memory_address()).ok()?;
            let (dll, op) = image.imports.get(&import)?.split_once('!')?;
            return (matches!(dll, "kernel32.dll" | "kernelbase.dll")
                || dll.starts_with("api-ms-win-core-libraryloader-"))
            .then_some(op);
        }
        if i.op0_kind() != OpKind::NearBranch64 {
            break;
        }
        let ip = i.near_branch_target();
        i = Decoder::with_ip(64, image.code(ip).ok()?, ip, DecoderOptions::NONE).decode();
        if i.mnemonic() != Mnemonic::Jmp {
            break;
        }
    }
    None
}

#[derive(Default)]
struct Calls {
    symbols: HashMap<u64, u64>,
    modules: BTreeSet<u64>,
    loads: Vec<(String, String, u64)>,
}

// LoadLibrary accepts paths and extensionless names too. Decode the literal
// at the referenced address using the actual loader entry point's ABI.
fn library_literal(data: &[u8], wide: bool) -> Option<String> {
    let mut name = String::new();
    for unit in data.chunks_exact(if wide { 2 } else { 1 }).take(512) {
        if wide && unit[1] != 0 {
            return None;
        }
        match unit[0] {
            0 => return (!name.is_empty()).then_some(name),
            c @ 0x20..=0x7e => name.push(c.into()),
            _ => return None,
        }
    }
    None
}

fn calls(image: &Image, candidates: &BTreeSet<u64>, load: bool) -> Calls {
    let mut calls = Calls::default();
    let mut info = InstructionInfoFactory::new();
    let data = &image.mem[..(image.gs - image.base) as usize];
    for range in image.exec.iter() {
        let start = (range.start - image.base) as usize;
        let code = &image.mem[start..start + (range.end - range.start) as usize];
        for (offset, window) in code.windows(7).enumerate() {
            if window[0] & 0xf8 != 0x48 || window[1] != 0x8d || window[2] & 0xc7 != 5 {
                continue;
            }
            let ip = range.start + offset as u64;
            let target = (ip + 7)
                .wrapping_add_signed(i32::from_le_bytes(window[3..].try_into().unwrap()) as i64);
            let literal = data
                .get(target.wrapping_sub(image.base) as usize..)
                .unwrap_or_default();
            if !candidates.contains(&target)
                && !(load && matches!(literal.first().copied(), Some(0x20..=0x7e)))
            {
                continue;
            }
            let mut decoder = Decoder::with_ip(64, &code[offset..], ip, DecoderOptions::NONE);
            let lea = decoder.decode();
            let mut live = 1u16 << lea.op0_register().number();
            for i in decoder.into_iter().take(12) {
                if matches!(i.mnemonic(), Mnemonic::Call | Mnemonic::Jmp) {
                    match loader_call(image, &i) {
                        Some("GetProcAddress") if live & (1 << Register::RDX.number()) != 0 => {
                            calls.symbols.insert(target, i.ip() - image.base);
                        }
                        Some(
                            api @ ("LoadLibraryA" | "LoadLibraryW" | "LoadLibraryExA"
                            | "LoadLibraryExW" | "GetModuleHandleA" | "GetModuleHandleW"),
                        ) if live & (1 << Register::RCX.number()) != 0 => {
                            calls.modules.insert(target);
                            if api.starts_with("LoadLibrary")
                                && let Some(name) = library_literal(literal, api.ends_with('W'))
                            {
                                calls.loads.push((api.into(), name, i.ip() - image.base));
                            }
                        }
                        _ => (),
                    }
                    break;
                }
                if i.flow_control() != FlowControl::Next {
                    break;
                }
                let copied = i.mnemonic() == Mnemonic::Mov
                    && i.op0_register().is_gpr64()
                    && i.op1_register().is_gpr64()
                    && live & (1 << i.op1_register().number()) != 0;
                for r in info.info(&i).used_registers() {
                    if r.register().is_gpr()
                        && matches!(
                            r.access(),
                            OpAccess::Write
                                | OpAccess::CondWrite
                                | OpAccess::ReadWrite
                                | OpAccess::ReadCondWrite
                        )
                    {
                        live &= !(1 << r.register().full_register().number());
                    }
                }
                if copied {
                    live |= 1 << i.op0_register().number();
                }
                if live == 0 {
                    break;
                }
            }
        }
    }
    calls
}

fn inspect(
    file: &[u8],
    known: &HashMap<String, Vec<String>>,
    requests: &[(String, String)],
) -> Result<(), String> {
    let image = Image::parse_for_imports(file)?;
    let delay = image.delay_imports()?;
    let imports: Vec<_> = image.imports.values().cloned().collect();
    let mut probes = Vec::new();
    let mut libraries = Vec::new();
    let mut linked = BTreeSet::new();
    let mut modules = BTreeSet::new();
    let mut lookup = false;
    let mut load = false;
    for name in imports
        .iter()
        .map(|s| s.as_ref())
        .chain(delay.iter().map(String::as_str))
    {
        let (dll, op) = name.split_once('!').ok_or("bad symbol")?;
        linked.insert(op);
        modules.insert(dll.to_owned());
        if matches!(dll, "kernel32.dll" | "kernelbase.dll")
            || dll.starts_with("api-ms-win-core-libraryloader-")
        {
            lookup |= op == "GetProcAddress";
            load |= matches!(
                op,
                "LoadLibraryA" | "LoadLibraryW" | "LoadLibraryExA" | "LoadLibraryExW"
            );
        }
    }
    if (lookup || load) && !known.is_empty() {
        let mut candidates = BTreeSet::new();
        let mut module_refs = Vec::new();
        let mut refs = Vec::new();
        let data = &image.mem[..(image.gs - image.base) as usize];
        strings(data, |offset, text, wide| {
            if image.exports.as_ref().is_some_and(|r| r.contains(&offset)) {
                return;
            }
            let addr = image.base + offset as u64;
            if text
                .as_bytes()
                .last()
                .is_some_and(|b| b.eq_ignore_ascii_case(&b'l'))
                && text.to_ascii_lowercase().ends_with(".dll")
            {
                let dll = text
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap()
                    .to_ascii_lowercase();
                modules.insert(dll.clone());
                module_refs.push((addr, dll));
                candidates.insert(addr);
            }
            if let Some((name, _)) = known.get_key_value(text) {
                refs.push((addr, name, wide));
                candidates.insert(addr);
            }
        });
        let calls = calls(&image, &candidates, load);
        libraries = calls.loads;
        let loaded: BTreeSet<_> = module_refs
            .into_iter()
            .filter_map(|(addr, dll)| calls.modules.contains(&addr).then_some(dll))
            .collect();
        let mut seen = std::collections::BTreeMap::new();
        for (addr, op, wide) in refs {
            let site = calls.symbols.get(&addr).copied();
            if linked.contains(op.as_str()) && site.is_none() {
                continue;
            }
            let entry = seen.entry((op, wide)).or_insert(site);
            if site.is_some() {
                *entry = site;
            }
        }
        for ((op, wide), site) in seen {
            let owners = &known[op];
            let mut matches: Vec<_> = owners.iter().filter(|dll| loaded.contains(*dll)).collect();
            if matches.is_empty() {
                matches.extend(owners.iter().filter(|dll| modules.contains(*dll)));
            }
            if matches.is_empty() {
                matches.extend(owners);
            }
            // Wine-private probes do not imply an import from Windows.
            let high = site.is_some() && !wide && matches.len() == 1 && !op.starts_with("wine_");
            let confidence = if high { "high" } else { "possible" };
            let encoding = if wide { "utf16" } else { "ascii" };
            for dll in matches {
                probes.push((
                    format!("{confidence}-{encoding}"),
                    format!("{dll}!{op}"),
                    site,
                ));
            }
        }
    }
    let mut inspector = Inspector::new(image)?;
    for name in &imports {
        let (status, host) = inspector.lookup(name, false)?;
        println!("static\t{status}\t{host}\t{name}\t-");
    }
    for name in &delay {
        let (status, host) = inspector.lookup(name, true)?;
        println!("delay\t{status}\t{host}\t{name}\t-");
    }
    for (mode, name) in requests {
        let (status, host) = inspector.lookup(name, mode != "iat")?;
        println!("{mode}\t{status}\t{host}\t{name}\t-");
    }
    for (mode, name, site) in probes {
        let (status, host) = inspector.lookup(&name, true)?;
        let site = site.map_or_else(|| "-".into(), |rva| format!("{rva:#x}"));
        println!("{mode}\t{status}\t{host}\t{name}\t{site}");
    }
    for (api, request, site) in libraries {
        let status = inspector.library(&request)?;
        println!("library\t{status}\t{api}\t{request}\t{site:#x}");
    }
    Ok(())
}

fn strings(data: &[u8], mut emit: impl FnMut(usize, &str, bool)) {
    for stride in [1, 2] {
        for offset in 0..stride {
            let mut buf = [0u8; 512];
            let mut len = 0;
            for (i, unit) in data[offset..].chunks_exact(stride).enumerate() {
                let b = unit[0];
                if stride == 2 && unit[1] != 0 {
                    len = 0;
                } else if (0x20..=0x7e).contains(&b) {
                    if len < buf.len() {
                        buf[len] = b;
                    }
                    len += 1;
                } else {
                    if b == 0 && (3..=buf.len()).contains(&len) {
                        emit(
                            offset + (i - len) * stride,
                            std::str::from_utf8(&buf[..len]).unwrap(),
                            stride == 2,
                        );
                    }
                    len = 0;
                }
            }
        }
    }
}

fn main() -> Result<(), String> {
    // Reject older --binary builds that silently treat replay requests as
    // Wine exports and never inspect the delay directory.
    println!("audit\t2");
    let mut known = HashMap::<String, Vec<String>>::new();
    let mut requests = Vec::new();
    for line in io::stdin().lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if let Some((mode @ ("required" | "lookup" | "iat"), name)) = line.split_once('\t') {
            requests.push((mode.to_owned(), name.to_owned()));
            continue;
        }
        let (dll, op) = line.split_once('!').ok_or("invalid Wine export")?;
        known.entry(op.to_owned()).or_default().push(dll.to_owned());
    }
    for (index, path) in std::env::args_os().skip(1).enumerate() {
        println!("file\t{index}");
        let file = std::fs::read(&path).map_err(|e| e.to_string())?;
        inspect(&file, &known, &requests).map_err(|e| format!("{path:?}: {e}"))?;
        requests.clear();
    }
    Ok(())
}
