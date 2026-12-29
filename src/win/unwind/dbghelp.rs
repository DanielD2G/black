use super::*;

#[derive(Default)]
struct Session {
    path: String,
    modules: BTreeSet<u64>,
}

pub(in crate::win) struct Symbols {
    sessions: BTreeMap<u64, Session>,
    options: u32,
}

impl Default for Symbols {
    fn default() -> Self {
        Self {
            sessions: BTreeMap::new(),
            options: 2,
        } // SYMOPT_UNDNAME
    }
}

fn fail(img: &mut Image, code: u32) -> Result<u64> {
    set_error(img, code)?;
    Ok(0)
}

fn quad(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes[..8].try_into().unwrap())
}

fn copy_name(out: &mut [u8], text: &[u8]) {
    let n = text.len().min(out.len() - 1);
    out[..n].copy_from_slice(&text[..n]);
    out[n] = 0;
}

// Look up the closest named PE export, excluding null and forwarded slots.
// No PDB, host symbol server, or host memory address enters the guest.
fn exported(image: &Image, base: u64, size: usize, pc: u64) -> Option<(u64, Vec<u8>)> {
    let p = image.offset(base, size).ok()?;
    let bytes = &image.mem[p..p + size];
    let read = |off: usize| Some(word(bytes.get(off..off + 4)?) as usize);
    let dir = read(60)? + 24 + 112;
    let start = read(dir)?;
    let end = start + read(dir + 4)?;
    if start == 0 || end > size || start + 40 > end {
        return None;
    }
    let entries = read(start + 20)?;
    let count = read(start + 24)?;
    let funcs = read(start + 28)?;
    let names = read(start + 32)?;
    let indices = read(start + 36)?;
    let mut nearest = None;
    for i in 0..count.min(65536) {
        let index = u16::from_le_bytes(
            bytes
                .get(indices + 2 * i..indices + 2 * i + 2)?
                .try_into()
                .ok()?,
        ) as usize;
        if index >= entries {
            continue;
        }
        let rva = read(funcs + 4 * index)?;
        if rva == 0 || (start..end).contains(&rva) || rva as u64 > pc - base {
            continue;
        }
        if nearest.is_none_or(|(best, _)| best < rva) {
            nearest = Some((rva, read(names + 4 * i)?));
        }
    }
    let (rva, name) = nearest?;
    let text =
        std::ffi::CStr::from_bytes_until_nul(bytes.get(name..size.min(name + 4096))?).ok()?;
    Some((base + rva as u64, text.to_bytes().to_vec()))
}

fn write_symbol(img: &mut Image, cpu: &Cpu, base: u64, size: usize, legacy: bool) -> Result<u64> {
    let [pc, delta, out] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
    let (len, offset) = if legacy { (32, 28) } else { (88, 84) };
    let Ok(p) = img.writable(out, len) else {
        return fail(img, 998);
    };
    let max = word(&img.mem[p + offset - 4..]) as usize;
    if word(&img.mem[p..]) as usize != len || max == 0 {
        return fail(img, 87);
    }
    let Some((addr, name)) = exported(img, base, size, pc) else {
        return fail(img, 487);
    };
    let n = name.len().min(max - 1);
    let Ok(p) = img.writable(out, offset + n + 1) else {
        return fail(img, 998);
    };
    if delta != 0 && img.put64(delta, pc - addr).is_err() {
        return fail(img, 998);
    }
    let info = &mut img.mem[p..p + offset + n + 1];
    info[4..offset - 4].fill(0);
    if legacy {
        info[8..16].copy_from_slice(&addr.to_le_bytes());
    } else {
        info[32..40].copy_from_slice(&base.to_le_bytes());
        info[40..44].copy_from_slice(&0x200u32.to_le_bytes()); // SYMFLAG_EXPORT
        info[56..64].copy_from_slice(&addr.to_le_bytes());
        info[72..76].copy_from_slice(&10u32.to_le_bytes()); // SymTagPublicSymbol
        info[76..80].copy_from_slice(&(n as u32).to_le_bytes());
    }
    copy_name(&mut info[offset..], &name);
    Ok(1)
}

impl System {
    pub(in crate::win) fn dbghelp(&mut self, img: &mut Image, cpu: &Cpu, op: &str) -> Result<u64> {
        let [h, pc, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let state = &mut self.symbols;
        match op {
            "SymSetOptions" => {
                state.options = h as u32;
                return Ok(state.options.into());
            }
            "SymGetOptions" => return Ok(state.options.into()),
            "SymInitialize" | "SymInitializeW" => {
                if state.sessions.contains_key(&h) {
                    return Ok(1);
                }
                if h == 0 || c as u32 != 0 && h != u64::MAX {
                    return fail(img, 6);
                }
                if state.sessions.len() >= 128 {
                    return fail(img, 8);
                }
                let mut session = Session::default();
                if pc != 0 {
                    let Ok(path) = string(img, pc, op.ends_with('W')) else {
                        return fail(img, 87);
                    };
                    session.path = path;
                } else {
                    session.path = self
                        .files
                        .executable()
                        .rsplit_once('\\')
                        .map_or(".", |(dir, _)| dir)
                        .to_owned();
                }
                if c as u32 != 0 {
                    session.modules.insert(img.base);
                    let imitated = self.imitated_modules(img);
                    session.modules.extend(imitated.iter().map(|m| m.1));
                    session.modules.extend(self.libraries.mapped_bases());
                }
                self.symbols.sessions.insert(h, session);
                return Ok(1);
            }
            "SymCleanup" => {
                return if state.sessions.remove(&h).is_some() {
                    Ok(1)
                } else {
                    fail(img, 6)
                };
            }
            "StackWalk64" => return self.stack_walk(img, cpu),
            "MiniDumpWriteDump" => {
                return fail(
                    img,
                    0x80070000
                        | if h != u64::MAX || c == 0 || c == u64::MAX {
                            6
                        } else {
                            120
                        },
                );
            }
            "UnDecorateSymbolName" => {
                let Ok(s) = byte_string(img, h, 4096, None) else {
                    return fail(img, 87);
                };
                let raw = s
                    .strip_prefix(b"?")
                    .and_then(|s| s.split(|b| *b == b'@').next())
                    .filter(|_| d & 0x1000 != 0)
                    .unwrap_or(s);
                let name = raw.to_vec();
                if c as u32 as usize <= name.len() {
                    return fail(img, 122);
                }
                let Ok(p) = img.writable(pc, name.len() + 1) else {
                    return fail(img, 998);
                };
                copy_name(&mut img.mem[p..p + name.len() + 1], &name);
                return Ok(name.len() as u64);
            }
            _ => {}
        }
        let Some(session) = state.sessions.get_mut(&h) else {
            return fail(img, 6);
        };
        if op == "SymGetSearchPath" {
            let len = paths::units(&session.path, false);
            if c as u32 as usize <= len {
                return fail(img, 122);
            }
            if paths::write(img, pc, &session.path, false, len).is_err() {
                return fail(img, 998);
            }
            return Ok(1);
        }
        if op == "SymLoadModule64" {
            let base = img.read64(cpu.gpr[4] + 40)?;
            if base != img.base && self.libraries.by_base(base).is_none() {
                return fail(img, 126);
            }
            if !session.modules.insert(base) {
                return fail(img, 0);
            }
            return Ok(base);
        }
        let system;
        let (base, size, path) = if pc.wrapping_sub(img.base) < img.gs - img.base {
            (
                img.base,
                (img.gs - img.base) as usize,
                self.files.executable(),
            )
        } else if let Some(lib) = self.libraries.at(pc) {
            (lib.module.base, lib.module.size, lib.path.as_str())
        } else if let Some((base, size)) = self.libraries.images.at(pc)
            && let Some((name, _)) = self.modules.iter().find(|m| *m.1 == base)
        {
            system = format!(r"C:\Windows\System32\{name}");
            (base, size as usize, system.as_str())
        } else {
            return fail(img, 126);
        };
        if !session.modules.contains(&base) {
            return fail(img, 126);
        }
        match op {
            "SymGetModuleBase64" => Ok(base),
            "SymFunctionTableAccess64" => {
                Ok(self.lookup_function(img, pc).map_or(0, |(_, entry)| entry))
            }
            "SymGetModuleInfo64" => {
                let Ok(p) = img.offset(c, 4) else {
                    return fail(img, 998);
                };
                let len = word(&img.mem[p..]) as usize;
                if !(580..=1680).contains(&len) {
                    return fail(img, 87);
                }
                let Ok(p) = img.writable(c, len) else {
                    return fail(img, 998);
                };
                let info = &mut img.mem[p..p + len];
                info[4..].fill(0);
                info[8..16].copy_from_slice(&base.to_le_bytes());
                info[16..20].copy_from_slice(&(size as u32).to_le_bytes());
                let leaf = path.rsplit('\\').next().unwrap_or(path);
                copy_name(
                    &mut info[36..68],
                    leaf.rsplit_once('.')
                        .map_or(leaf, |(stem, _)| stem)
                        .as_bytes(),
                );
                copy_name(&mut info[68..324], path.as_bytes());
                copy_name(&mut info[324..580], path.as_bytes());
                if len >= 1676 {
                    info[1672..1676].copy_from_slice(&0x8664u32.to_le_bytes());
                }
                Ok(1)
            }
            "SymFromAddr" | "SymGetSymFromAddr64" => {
                write_symbol(img, cpu, base, size, op == "SymGetSymFromAddr64")
            }
            _ => fail(img, 487), // no source line data
        }
    }

    fn stack_walk(&self, img: &mut Image, cpu: &Cpu) -> Result<u64> {
        if cpu.gpr[1] as u32 != 0x8664 {
            return fail(img, 87);
        }
        if cpu.gpr[2] != u64::MAX || cpu.gpr[8] != u64::MAX - 1 {
            return fail(img, 6);
        }
        let frame = cpu.gpr[9];
        let ctx = img.read64(cpu.gpr[4] + 40)?;
        let (Ok(f), Ok(p)) = (img.writable(frame, 264), img.writable(ctx, CONTEXT_SIZE)) else {
            return fail(img, 998);
        };
        let mode = quad(&img.mem[f + 128..]);
        let count = quad(&img.mem[f + 136..]);
        if mode > 1 || count > 65535 || mode == 1 && quad(&img.mem[f + 16..]) == 0 {
            return fail(img, 259);
        }
        let mut pc = quad(&img.mem[p + 248..]);
        let regs = std::array::from_fn(|i| quad(&img.mem[p + 120 + 8 * i..]));
        let top = img.read64(img.teb + 8)?;
        let low = img.read64(img.teb + 16)?;
        let mut stack = Stack {
            sp: regs[4],
            top,
            regs,
        };
        let step = |stack: &mut Stack, ip: u64, adjust: bool| {
            let addr = ip.checked_sub(u64::from(adjust))?;
            if !(low..top).contains(&stack.sp)
                || !stack.sp.is_multiple_of(8)
                || img.code(addr).is_err()
            {
                return None;
            }
            let function = self.lookup_function(img, addr);
            let ret = stack.caller(img, addr, function, None)?;
            stack.regs[4] = stack.sp;
            Some((ret, function.map_or(0, |(_, entry)| entry)))
        };
        let mut entry = 0;
        if mode != 0 {
            let Some(next) = step(&mut stack, pc, count > 1) else {
                return fail(img, 487);
            };
            (pc, entry) = next;
        }
        let regs = stack.regs;
        let Some((ret, _)) = step(&mut stack, pc, mode != 0) else {
            return fail(img, 487);
        };
        write_registers(&mut img.mem[p..p + CONTEXT_SIZE], &regs, pc);
        let out = &mut img.mem[f..f + 264];
        for (i, addr) in [pc, ret, regs[5], regs[4]].into_iter().enumerate() {
            out[16 * i..16 * i + 8].copy_from_slice(&addr.to_le_bytes());
            out[16 * i + 12..16 * i + 16].copy_from_slice(&3u32.to_le_bytes());
        }
        out[64..128].fill(0);
        out[80..88].copy_from_slice(&entry.to_le_bytes());
        out[120] = 1;
        out[124] = 1;
        out[128..136].copy_from_slice(&1u64.to_le_bytes());
        out[136..144].copy_from_slice(&(count + 1).to_le_bytes());
        Ok(1)
    }
}
