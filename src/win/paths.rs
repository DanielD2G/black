use super::*;

pub(super) mod cch;

const ROOT: &str = r"C:\";
const MAX_PATH: usize = 4095;
const PARAMS_HEADER: usize = 0x448;
const DIRECTORY_BYTES: usize = 2 * (MAX_PATH + 2);
const PATH_BYTES: usize = 2 * (MAX_PATH + 1);
const IMAGE_OFFSET: usize = (PARAMS_HEADER + DIRECTORY_BYTES).next_multiple_of(8);
const COMMAND_OFFSET: usize = IMAGE_OFFSET + PATH_BYTES;
pub(super) const ENV_OFFSET: usize = COMMAND_OFFSET + PATH_BYTES;
const _: () = assert!(ENV_OFFSET < crate::pe::PARAMS_RESERVE);
pub(super) const VOLUME: &str = r"\\?\Volume{00000000-0000-4000-8000-000000000001}\";

fn is_guid_path(name: &str) -> bool {
    name.get(..VOLUME.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(VOLUME))
}

pub(super) fn full(cwd: &str, input: &str) -> Result<String> {
    let sep = ['\\', '/'];
    let input = match input.strip_prefix(r"\\?\") {
        Some(p) if p.starts_with(['C', 'c']) && p.get(1..3) == Some(":\\") => p,
        Some(_) if is_guid_path(input) => &input[VOLUME.len() - 1..],
        _ => input,
    };
    if input
        .as_bytes()
        .get(..2)
        .is_some_and(|s| s.iter().all(|b| matches!(b, b'/' | b'\\')))
    {
        return Err("UNC paths unsupported".into());
    }
    let input = input
        .strip_prefix("C:")
        .or_else(|| input.strip_prefix("c:"))
        .unwrap_or(input);
    let base = if input.starts_with(sep) { ROOT } else { cwd };
    let mut path = String::with_capacity(base.len() + input.len() + 1);
    path.push_str(base.trim_end_matches('\\'));
    for part in input.split(sep) {
        match part {
            "" | "." => (),
            ".." => {
                if let Some(i) = path.rfind('\\') {
                    path.truncate(i)
                }
            }
            _ if part.contains([':', '\0']) => {
                return Err("unsupported drive or file stream".into());
            }
            _ => {
                path.push('\\');
                path.push_str(part);
            }
        }
    }
    if path.len() == 2 {
        path.push('\\');
    }
    if path.len() > MAX_PATH {
        return Err("guest path length".into());
    }
    Ok(path)
}

pub(super) fn key(mut path: String) -> String {
    if path == ROOT {
        path.pop();
    }
    path.make_ascii_lowercase();
    path
}

pub(super) fn units(text: &str, wide: bool) -> usize {
    if text.is_ascii() {
        text.len()
    } else if wide {
        text.encode_utf16().count()
    } else {
        text.chars().count()
    }
}

pub(super) fn write(image: &mut Image, ptr: u64, text: &str, wide: bool, n: usize) -> Result<()> {
    let stride = 1 + wide as usize;
    let len = (n + 1) * stride;
    let start = image.writable(ptr, len)?;
    let dest = &mut image.mem[start..start + len];
    if wide {
        for (out, ch) in dest
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(text.encode_utf16())
            .take(n)
        {
            *out = ch.to_le_bytes();
        }
    } else if text.is_ascii() {
        dest[..n].copy_from_slice(&text.as_bytes()[..n]);
    } else {
        for (out, ch) in dest.iter_mut().zip(text.chars()).take(n) {
            *out = u8::try_from(ch as u32).unwrap_or(b'?');
        }
    }
    dest[len - stride..].fill(0);
    Ok(())
}

pub(super) fn split_legacy(img: &mut Image, cpu: &Cpu, wide: bool) -> Result<u64> {
    let output = |dest, cap| (dest, if dest == 0 { 0 } else { cap });
    let outputs = [
        output(cpu.gpr[2], 3),
        output(cpu.gpr[8], 256),
        output(cpu.gpr[9], 256),
        output(img.read64(cpu.gpr[4] + 40)?, 256),
    ];
    split_parts(img, cpu.gpr[1], wide, outputs)?;
    Ok(0)
}

pub(super) fn split_secure(img: &mut Image, cpu: &Cpu, wide: bool) -> Result<u64> {
    let sp = cpu.gpr[4];
    let ptr = cpu.gpr[1];
    let outputs = [
        (cpu.gpr[2], cpu.gpr[8]),
        (cpu.gpr[9], img.read64(sp + 40)?),
        (img.read64(sp + 48)?, img.read64(sp + 56)?),
        (img.read64(sp + 64)?, img.read64(sp + 72)?),
    ];
    split_parts(img, ptr, wide, outputs)
}

fn split_parts(img: &mut Image, ptr: u64, wide: bool, outputs: [(u64, u64); 4]) -> Result<u64> {
    if ptr == 0 || outputs.iter().any(|&(dest, cap)| (dest == 0) != (cap == 0)) {
        convert::errno(img, 22)?;
        return Ok(22);
    }
    let path = string(img, ptr, wide)?;
    let (drive, rest) = path.split_at(if path.as_bytes().get(1) == Some(&b':') {
        2
    } else {
        0
    });
    let (dir, file) = rest.split_at(rest.rfind(['\\', '/']).map_or(0, |i| i + 1));
    let (stem, ext) = file.split_at(file.rfind('.').unwrap_or(file.len()));
    for ((dest, cap), part) in outputs.into_iter().zip([drive, dir, stem, ext]) {
        if dest == 0 {
            continue;
        }
        let n = units(part, wide);
        if n as u64 >= cap {
            for (out, _) in outputs {
                if out != 0 {
                    write(img, out, "", wide, 0)?;
                }
            }
            convert::errno(img, 34)?;
            return Ok(34);
        }
        write(img, dest, part, wide, n)?;
    }
    Ok(0)
}

fn combine_shell(dir: &str, file: &str, append: bool) -> String {
    let sep = ['\\', '/'];
    let unc = |s: &str| s.starts_with(r"\\") || s.starts_with("//");
    let drive = |s: &str| s.as_bytes().get(1) == Some(&b':');
    let file = if append && !unc(file) {
        file.trim_start_matches(sep)
    } else {
        file
    };
    let mut path = String::with_capacity(dir.len() + file.len() + 2);
    let mut floor = 0;
    let rooted = file.starts_with(sep);
    let base = if drive(file) || unc(file) {
        ""
    } else if rooted && drive(dir) {
        &dir[..2]
    } else if rooted && !unc(dir) {
        ""
    } else {
        dir
    };
    let mut input = [base, file];
    for part in &mut input {
        if unc(part) {
            path.push_str(r"\\");
            let mut pieces = part[2..].splitn(3, sep);
            path.push_str(pieces.next().unwrap_or_default());
            if let Some(share) = pieces.next() {
                path.push('\\');
                path.push_str(share);
            }
            floor = path.len();
            *part = pieces.next().unwrap_or_default();
            if rooted && !unc(file) {
                *part = "";
            }
        } else if drive(part) && part.is_char_boundary(2) {
            path.push_str(&part[..2]);
            path.push('\\');
            floor = path.len();
            *part = &part[2..];
        } else if path.is_empty() && part.starts_with(sep) {
            path.push('\\');
            floor = 1;
        }
        for component in part.split(sep) {
            match component {
                "" | "." => (),
                ".." => path.truncate(path.rfind('\\').unwrap_or(0).max(floor)),
                _ => {
                    if !path.is_empty() && !path.ends_with('\\') {
                        path.push('\\');
                    }
                    path.push_str(component);
                }
            }
        }
    }
    if path.is_empty() && dir.is_empty() && file.is_empty()
        || !path.is_empty()
            && !path.ends_with('\\')
            && (file.ends_with(sep) || file.is_empty() && dir.ends_with(sep))
    {
        path.push('\\');
    }
    path
}

fn path_result(
    image: &mut Image,
    ptr: u64,
    cap: u64,
    text: &str,
    wide: bool,
    module: bool,
) -> Result<u64> {
    let n = units(text, wide);
    let cap = cap as u32 as usize;
    if cap <= n {
        if !module {
            return Ok(n as u64 + 1);
        }
        set_error(image, 122)?;
        if cap != 0 {
            write(image, ptr, text, wide, cap - 1)?;
        }
        return Ok(cap as u64);
    }
    write(image, ptr, text, wide, n)?;
    Ok(n as u64)
}

fn arguments(text: &str) -> Result<Vec<String>> {
    let mut words = vec![];
    let mut chars = text.chars().peekable();
    while chars.peek().is_some() {
        while chars.next_if(|c| matches!(c, ' ' | '\t')).is_some() {}
        if chars.peek().is_none() {
            break;
        }
        if words.len() >= 1024 {
            return Err("guest argument count".into());
        }
        let mut word = String::new();
        let mut quoted = false;
        loop {
            let mut slashes = 0;
            while chars.next_if_eq(&'\\').is_some() {
                slashes += 1
            }
            if chars.next_if_eq(&'"').is_some() {
                word.extend(std::iter::repeat_n('\\', slashes / 2));
                if slashes % 2 != 0 || quoted && chars.next_if_eq(&'"').is_some() {
                    word.push('"')
                } else {
                    quoted = !quoted;
                }
            } else {
                word.extend(std::iter::repeat_n('\\', slashes));
                match chars.next() {
                    None => break,
                    Some(' ' | '\t') if !quoted => break,
                    Some(c) => word.push(c),
                }
            }
        }
        words.push(word);
    }
    Ok(words)
}

#[derive(Default)]
pub(super) struct Launch {
    tail: String,
    exact: Option<String>,
    command: [u64; 2],
    winmain: [u64; 2],
    program_ready: [bool; 2],
    args_ready: [bool; 2],
    pub(super) env: environment::Block,
}

impl Launch {
    pub(super) fn command(&mut self, line: String) {
        self.set_tail(tail(&line).to_owned());
        self.exact = Some(line);
    }

    pub(super) fn set_tail(&mut self, tail: String) {
        self.tail = tail.trim_start_matches([' ', '\t']).to_owned();
    }
}
fn tail(line: &str) -> &str {
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        if c == '"' {
            quoted = !quoted;
        }
        if !quoted && matches!(c, ' ' | '\t') {
            return line[i..].trim_start_matches([' ', '\t']);
        }
    }
    ""
}
fn param_string(
    image: &mut Image,
    field: u64,
    offset: usize,
    value: &str,
    limit: usize,
) -> Result<()> {
    let len = units(value, true);
    if (len + 1) * 2 > limit {
        return Err("process parameter length".into());
    }
    let dst = image.process_params() + field;
    let buffer = image.process_params() + offset as u64;
    write(image, buffer, value, true, len)?;
    image.put64(dst, (len * 2) as u64 | ((limit as u64) << 16))?;
    image.put64(dst + 8, buffer)
}

fn param_directory(image: &mut Image, path: &str) -> Result<()> {
    let mut dir = path.to_owned();
    if !dir.ends_with('\\') {
        dir.push('\\');
    }
    param_string(image, 0x38, PARAMS_HEADER, &dir, DIRECTORY_BYTES)
}

pub(super) const CLIENT: &str = r"C:\Program Files (x86)\Steam\steamclient64.dll";
pub(super) const NARROW_CLIENT: &str = r"C:\Program Files (x86)\Steam\steamclient.dll";

/// The library of the client that a program of this width loads.
pub(super) fn client() -> &'static str {
    if crate::wow::enabled() {
        NARROW_CLIENT
    } else {
        CLIENT
    }
}

impl System {
    pub(crate) fn init_process_params(&mut self, image: &mut Image) -> Result<()> {
        let params = image.process_params();
        // Normalized x64 RTL_USER_PROCESS_PARAMETERS stores absolute guest pointers.
        image.put64(params, (ENV_OFFSET as u64) * 0x1_0000_0001)?;
        image.put64(params + 8, 1)?;
        for (i, handle) in self.standard_handles.into_iter().enumerate() {
            image.put64(params + 0x20 + 8 * i as u64, handle)?;
        }
        param_directory(image, self.files.directory())?;
        param_string(
            image,
            0x60,
            IMAGE_OFFSET,
            self.files.executable(),
            PATH_BYTES,
        )?;
        self.prepare_command(image, true)?;
        self.init_environment(image)
    }

    fn prepare_command(&mut self, image: &mut Image, wide: bool) -> Result<()> {
        let i = wide as usize;
        let path = self.files.executable();
        let mut line = if path.contains([' ', '\t']) {
            format!("\"{path}\"")
        } else {
            path.to_owned()
        };
        let mut pos = units(&line, wide);
        if let Some(exact) = &self.launch.exact {
            line.clone_from(exact);
            pos = units(&line[..line.len() - tail(&line).len()], wide);
        } else if !self.launch.tail.is_empty() {
            line.push(' ');
            pos += 1;
            line.push_str(&self.launch.tail);
        }
        if line.len() > MAX_PATH {
            return Err("guest command line length".into());
        }
        let ptr = if wide {
            param_string(image, 0x70, COMMAND_OFFSET, &line, PATH_BYTES)?;
            image.process_params() + COMMAND_OFFSET as u64
        } else {
            let size = units(&line, false);
            let ptr = self.alloc(image, (size + 1) as u64)?;
            write(image, ptr, &line, false, size)?;
            ptr
        };
        image.put64(image.gs + 0x6070 + i as u64 * 8, ptr)?;
        self.launch.command[i] = ptr;
        self.launch.winmain[i] = ptr + (pos * (i + 1)) as u64;
        Ok(())
    }

    pub(super) fn process_modules(&self, op: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let [process, module, buffer, len] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if process != u64::MAX {
            set_error(image, 6)?;
            return Ok(0);
        }
        if matches!(op, "EnumProcessModules" | "EnumProcessModulesEx") {
            // Windows ignores the filter of a 32-bit program.
            let filter = if op == "EnumProcessModulesEx" && crate::wow::word() == 8 {
                image.read64(cpu.gpr[4] + 40)? as u32
            } else {
                0
            };
            let word = crate::wow::word() as usize;
            if filter > 3 || len == 0 || (buffer as u32 as usize >= word && module == 0) {
                set_error(image, 87)?;
                return Ok(0);
            }
            let mut needed = 0usize;
            if filter != 1 {
                let cap = buffer as u32 as usize / word;
                let imitated = self.imitated_modules(image);
                for h in std::iter::once(image.base)
                    .chain(imitated.iter().map(|m| m.1))
                    .chain(self.libraries.mapped_bases())
                {
                    if needed < cap {
                        let at = module
                            .checked_add((needed * word) as u64)
                            .ok_or("module list overflow")?;
                        let p = image.writable(at, word)?;
                        image.mem[p..p + word].copy_from_slice(&h.to_le_bytes()[..word]);
                    }
                    needed += 1;
                }
            }
            let ptr = image.writable(len, 4)?;
            image.mem[ptr..ptr + 4].copy_from_slice(&((needed * word) as u32).to_le_bytes());
            return Ok(1);
        }
        if op == "GetModuleInformation" {
            let word = crate::wow::word() as usize;
            let bytes = 3 * word;
            if (len as u32 as usize) < bytes {
                set_error(image, 122)?;
                return Ok(0);
            }
            let (base, size, entry) = if module == 0 || module == image.base {
                (image.base, image.gs - image.base, image.entry)
            } else if let Some(lib) = self.libraries.by_base(module) {
                (
                    module,
                    lib.module.size as u64,
                    lib.module.entry.unwrap_or(0),
                )
            } else if let Some(size) = self
                .libraries
                .projection_size(module)
                .or_else(|| self.imitated_size(module))
            {
                (module, size, 0)
            } else {
                set_error(image, 126)?;
                return Ok(0);
            };
            let ptr = image.writable(buffer, bytes)?;
            for (chunk, value) in image.mem[ptr..ptr + bytes]
                .chunks_exact_mut(word)
                .zip([base, size, entry])
            {
                chunk.copy_from_slice(&value.to_le_bytes()[..word]);
            }
            return Ok(1);
        }
        let wide = op.ends_with('W');
        let short = op.starts_with("GetModuleBaseName");
        if let Some(path) = self.path_for_module(image, module) {
            let text = if short {
                path.rsplit('\\').next().unwrap()
            } else {
                path
            };
            return path_result(image, buffer, len, text, wide, true);
        }
        if let Some((name, _)) = self.modules.iter().find(|&(_, h)| *h == module) {
            if short {
                return path_result(image, buffer, len, name, wide, true);
            }
            return path_result(
                image,
                buffer,
                len,
                &format!(r"C:\Windows\System32\{name}"),
                wide,
                true,
            );
        }
        set_error(image, 126)?;
        Ok(0)
    }

    pub(super) fn path_for_module(&self, image: &Image, handle: u64) -> Option<&str> {
        if handle == 0 || handle == image.base {
            return Some(self.files.executable());
        }
        if let Some(lib) = self.libraries.by_base(handle) {
            return Some(&lib.path);
        }
        if self.module("steamclient64.dll") == Some(handle) {
            return Some(client());
        }
        None
    }

    pub(super) fn module_by_name(&self, image: &Image, name: &str) -> Option<u64> {
        let filename = self.files.executable().rsplit('\\').next()?;
        if name.eq_ignore_ascii_case(filename)
            || name.eq_ignore_ascii_case("game.exe")
            || self.files.path(name).is_ok_and(|p| self.files.is_exe(&p))
        {
            return Some(image.base);
        }
        self.module(name)
    }

    fn volume_api(&self, op: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let [input, output, cap, serial] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let cap = cap as u32 as usize;
        let wide = op.ends_with('W');
        let path = op.starts_with("GetVolumePathName");
        let info = op.starts_with("GetVolumeInformation");
        let fail = |image: &mut Image, error| {
            set_error(image, error)?;
            Ok(0)
        };
        if !info && (input == 0 || output == 0) {
            return fail(image, 87);
        }
        let input = if input == 0 {
            None
        } else {
            let Ok(text) = string(image, input, wide) else {
                return fail(image, 998);
            };
            Some(text)
        };
        let name = input.as_deref().unwrap_or(ROOT);
        if name.is_empty() {
            return fail(image, if path { 0 } else { 123 });
        }
        let drive = name.strip_prefix(r"\\?\").unwrap_or(name);
        if drive.as_bytes().get(1) == Some(&b':') && !drive.starts_with(['C', 'c']) {
            return fail(image, 15);
        }
        let Ok(location) = full(self.files.directory(), name) else {
            return fail(image, 123);
        };
        if !path && (location != ROOT || !name.ends_with(['\\', '/'])) {
            return fail(image, 144);
        }
        if !info {
            let value = if !path || is_guid_path(name) {
                VOLUME
            } else if name.starts_with(r"\\?\") {
                r"\\?\C:\"
            } else {
                ROOT
            };
            // GetVolumePathName may omit the final separator if only the NUL fits.
            let len = value.len() - usize::from(path && cap == value.len());
            if cap <= len {
                return fail(image, 122);
            }
            if write(image, output, value, wide, len).is_err() {
                return fail(image, 998);
            }
            return Ok(1);
        }
        let arg = |n| image.read64(cpu.gpr[4] + n);
        let strings = [
            (output, cap, "Black"),
            (arg(56)?, arg(64)? as u32 as usize, "NTFS"),
        ];
        let numbers = [(serial, 1u32), (arg(40)?, 255), (arg(48)?, 0x2 | 0x4)];
        for (ptr, cap, text) in strings {
            if ptr != 0 && cap <= text.len() {
                return fail(image, 234);
            }
        }
        for (ptr, _, text) in strings {
            if ptr != 0 && write(image, ptr, text, wide, text.len()).is_err() {
                return fail(image, 998);
            }
        }
        for (ptr, value) in numbers {
            if ptr != 0 {
                let Ok(i) = image.writable(ptr, 4) else {
                    return fail(image, 998);
                };
                image.mem[i..i + 4].copy_from_slice(&value.to_le_bytes());
            }
        }
        Ok(1)
    }

    fn long_path(&mut self, image: &mut Image, cpu: &Cpu, wide: bool) -> Result<u64> {
        let [input, output, capacity] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let fail = |image: &mut Image, code| {
            set_error(image, code)?;
            Ok(0)
        };
        if input == 0 || (output == 0 && capacity as u32 != 0) {
            return fail(image, 87);
        }
        let Ok(name) = string(image, input, wide) else {
            return fail(image, 998);
        };
        let n = units(&name, wide);
        let bytes = (n + 1) << wide as usize;
        let Ok(src) = image.offset(input, bytes) else {
            return fail(image, 998);
        };
        if name.is_empty() {
            return fail(image, 2);
        }
        let drive = name.strip_prefix(r"\\?\").unwrap_or(&name);
        if drive.as_bytes().get(1) == Some(&b':') && !drive.starts_with(['C', 'c']) {
            return fail(image, 15);
        }
        let Ok(path) = self.files.path(&name) else {
            return fail(image, 123);
        };
        if path.contains(['*', '?', '"', '<', '>', '|']) {
            return fail(image, 123);
        }
        if name.ends_with(['\\', '/']) {
            if !self.has_directory(&path) {
                return fail(image, 3);
            }
        } else if !self.has_path(&path) {
            let parent = path
                .rsplit_once('\\')
                .is_some_and(|(dir, _)| self.has_directory(dir));
            return fail(image, if parent { 2 } else { 3 });
        }
        // Without a distinct long-name mapping Win32 returns the input spelling verbatim.
        if capacity as u32 as usize <= n {
            return Ok(n as u64 + 1);
        }
        let Ok(dst) = image.writable(output, bytes) else {
            return fail(image, 998);
        };
        image.mem.copy_within(src..src + bytes, dst);
        Ok(n as u64)
    }

    pub(super) fn path_api(&mut self, op: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let wide = op.ends_with('W');
        match op {
            "PathSkipRootA" | "PathSkipRootW" => {
                if a == 0 {
                    return Ok(0);
                }
                let path = string(image, a, wide)?;
                let root = if let Some(unc) = path.strip_prefix(r"\\") {
                    let Some((server, tail)) = unc.split_once('\\') else {
                        return Ok(0);
                    };
                    let Some((share, rest)) = tail.split_once('\\') else {
                        return Ok(0);
                    };
                    if server.is_empty() || share.is_empty() {
                        return Ok(0);
                    }
                    &path[..path.len() - rest.len()]
                } else if path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                    && path.as_bytes().get(1..3) == Some(b":\\")
                {
                    &path[..3]
                } else {
                    return Ok(0);
                };
                Ok(a + (units(root, wide) * (1 + wide as usize)) as u64)
            }
            "GetDriveTypeA" | "GetDriveTypeW" => {
                if a == 0 {
                    return Ok(3);
                }
                let path = string(image, a, wide)?;
                if path.is_empty() {
                    return Ok(1);
                }
                let Ok(path) = full(self.files.directory(), &path) else {
                    return Ok(1);
                };
                Ok(if path == ROOT || self.has_directory(&key(path)) {
                    3
                } else {
                    1
                })
            }
            "GetVolumePathNameA"
            | "GetVolumePathNameW"
            | "GetVolumeNameForVolumeMountPointA"
            | "GetVolumeNameForVolumeMountPointW"
            | "GetVolumeInformationA"
            | "GetVolumeInformationW" => self.volume_api(op, cpu, image),
            "GetWindowsDirectoryA"
            | "GetWindowsDirectoryW"
            | "GetSystemWindowsDirectoryA"
            | "GetSystemWindowsDirectoryW" => path_result(image, a, b, r"C:\Windows", wide, false),
            "GetTempPathA" | "GetTempPathW" | "GetTempPath2W" | "GetTempPath2A" => path_result(
                image,
                b,
                a,
                r"C:\Users\Player\AppData\Local\Temp\",
                wide,
                false,
            ),
            "GetSystemDirectoryA" | "GetSystemDirectoryW" => {
                path_result(image, a, b, r"C:\Windows\System32", wide, false)
            }
            "GetFileTitleA" | "GetFileTitleW" => {
                if a == 0 {
                    return Ok(u32::MAX as u64);
                }
                let path = string(image, a, wide)?;
                let leaf = path.rsplit(['\\', '/', ':']).next().unwrap_or_default();
                if leaf.is_empty() || leaf.contains(['*', '?', '"', '<', '>', '|']) {
                    return Ok(u32::MAX as u64);
                }
                let n = units(leaf, wide);
                if usize::from(c as u16) <= n {
                    return Ok(n as u64 + 1);
                }
                if b == 0 {
                    return Ok(u32::MAX as u64);
                }
                write(image, b, leaf, wide, n)?;
                Ok(0)
            }
            "PathCombineA" | "PathCombineW" | "PathAppendA" | "PathAppendW" => {
                let append = op.starts_with("PathAppend");
                let (dir, file) = if append { (a, b) } else { (b, c) };
                if a == 0 || (dir == 0 && file == 0) || (append && file == 0) {
                    return Ok(0);
                }
                let read = |p| {
                    if p == 0 {
                        Ok(String::new())
                    } else {
                        string(image, p, wide)
                    }
                };
                let dir = read(dir)?;
                let file = read(file)?;
                let path = combine_shell(&dir, &file, append);
                let n = units(&path, wide);
                if n >= 260 || units(&dir, wide) >= 260 || units(&file, wide) >= 260 {
                    write(image, a, "", wide, 0)?;
                    return Ok(0);
                }
                write(image, a, &path, wide, n)?;
                Ok(if append { 1 } else { a })
            }
            "PathCanonicalizeW" | "PathCanonicalizeA" => {
                let src = string(image, b, wide)?;
                let rooted = src.starts_with(['\\', '/']);
                let drive = src.as_bytes().get(1) == Some(&b':');
                let Ok(path) = full(ROOT, &src) else {
                    return Ok(0);
                };
                let value = if drive {
                    &path[..]
                } else if rooted || src.is_empty() {
                    &path[2..]
                } else {
                    &path[3..]
                };
                let n = units(value, wide);
                if n >= 260 {
                    return Ok(0);
                }
                write(image, a, value, wide, n)?;
                Ok(1)
            }
            "PathRemoveFileSpecA"
            | "PathRemoveFileSpecW"
            | "PathRenameExtensionA"
            | "PathRenameExtensionW" => {
                let mut path = string(image, a, wide)?;
                let slash = path.rfind(['\\', '/']);
                if op.starts_with("PathRename") {
                    if let Some(dot) = path.rfind('.')
                        && Some(dot) > slash
                    {
                        path.truncate(dot);
                    }
                    path.push_str(&string(image, b, wide)?);
                } else {
                    let root = if path.starts_with('\\') {
                        1
                    } else if path.as_bytes().get(1) == Some(&b':') {
                        if path[2..].starts_with('\\') { 3 } else { 2 }
                    } else {
                        0
                    };
                    let n = slash.unwrap_or(0).max(root);
                    if n >= path.len() {
                        return Ok(0);
                    }
                    path.truncate(n);
                }
                let n = units(&path, wide);
                if n >= 260 {
                    return Ok(0);
                }
                write(image, a, &path, wide, n)?;
                Ok(1)
            }
            "GetModuleFileNameA" | "GetModuleFileNameW" => {
                if let Some(path) = self.path_for_module(image, a) {
                    return path_result(image, b, c, path, wide, true);
                }
                if let Some((name, _)) = self.modules.iter().find(|&(_, handle)| *handle == a) {
                    return path_result(
                        image,
                        b,
                        c,
                        &format!(r"C:\Windows\System32\{name}"),
                        wide,
                        true,
                    );
                }
                set_error(image, 126)?;
                Ok(0)
            }
            "GetDllDirectoryA" | "GetDllDirectoryW" => {
                let path = self.files.dll_dir.as_deref().unwrap_or_default();
                if path.is_empty() {
                    if a as u32 != 0 && b != 0 {
                        write(image, b, "", wide, 0)?
                    }
                    set_error(image, 0)?;
                    return Ok(0);
                }
                path_result(image, b, a, path, wide, false)
            }
            "SetDllDirectoryA" | "SetDllDirectoryW" => {
                self.files.dll_dir = if a == 0 {
                    None
                } else {
                    let path = string(image, a, wide)?;
                    if path.is_empty() {
                        Some(path)
                    } else {
                        let Ok(dir) = full(self.files.directory(), &path) else {
                            set_error(image, 87)?;
                            return Ok(0);
                        };
                        Some(dir)
                    }
                };
                Ok(1)
            }
            "GetCurrentDirectoryA" | "GetCurrentDirectoryW" => {
                path_result(image, b, a, self.files.directory(), wide, false)
            }
            "SetCurrentDirectoryA" | "SetCurrentDirectoryW" => {
                let name = string(image, a, wide)?;
                if !name.is_empty()
                    && let Ok(path) = full(self.files.directory(), &name)
                {
                    let key = key(path.clone());
                    if self.has_directory(&key) {
                        param_directory(image, &path)?;
                        self.files.set_directory(path);
                        return Ok(1);
                    }
                }
                set_error(image, 3)?;
                Ok(0)
            }
            "GetLongPathNameA" | "GetLongPathNameW" => self.long_path(image, cpu, wide),
            "GetFullPathNameA" | "GetFullPathNameW" => {
                let name = string(image, a, wide)?;
                let Ok(path) = full(self.files.directory(), &name) else {
                    set_error(image, 123)?;
                    return Ok(0);
                };
                let result = path_result(image, c, b, &path, wide, false)?;
                if d != 0 && result < (b as u32 as u64) {
                    let file = if path == ROOT || name.ends_with(['\\', '/']) {
                        0
                    } else {
                        let prefix = &path[..path.rfind('\\').unwrap() + 1];
                        c + (units(prefix, wide) * (1 + wide as usize)) as u64
                    };
                    image.put64(d, file)?;
                }
                Ok(result)
            }
            _ => Err(format!("unsupported path operation {op}")),
        }
    }

    pub(super) fn string_list(
        &mut self,
        image: &mut Image,
        args: &[String],
        wide: bool,
    ) -> Result<u64> {
        let stride = 1 + wide as usize;
        let word = crate::wow::word() as usize;
        let table = (args.len() + 1) * word;
        let bytes = table
            + args
                .iter()
                .map(|arg| (units(arg, wide) + 1) * stride)
                .sum::<usize>();
        let list = self.alloc(image, bytes as u64)?;
        let mut pos = list + table as u64;
        for (index, arg) in args.iter().enumerate() {
            let size = units(arg, wide);
            image.put_word(list + (index * word) as u64, pos)?;
            write(image, pos, arg, wide, size)?;
            pos += ((size + 1) * stride) as u64;
        }
        image.put_word(list + (args.len() * word) as u64, 0)?;
        Ok(list)
    }

    pub(super) fn command_api(&mut self, op: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        if op == "CommandLineToArgvW" {
            let line = string(image, cpu.gpr[1], true)?;
            let args = if line.is_empty() {
                vec![self.files.executable().to_owned()]
            } else {
                arguments(&line)?
            };
            let ptr = image.writable(cpu.gpr[2], 4)?;
            image.mem[ptr..ptr + 4].copy_from_slice(&(args.len() as u32).to_le_bytes());
            return self.string_list(image, &args, true);
        }
        let wide = op.ends_with('W') || op.contains("_wide_") || op.contains("__w");
        let i = wide as usize;
        let offset = i as u64 * 8;
        let argv = image.gs + 0x6010 + offset;
        let argc = image.gs + 0x6020;
        if matches!(op, "__p__pgmptr" | "__p__wpgmptr") {
            let slot = image.gs + 0x6060 + offset;
            if !self.launch.program_ready[i] {
                // The CRT owns this buffer independently of the caller-supplied argv[0].
                let len = units(self.files.executable(), wide);
                let ptr = self.alloc(image, ((len + 1) * (1 + i)) as u64)?;
                write(image, ptr, self.files.executable(), wide, len)?;
                image.put64(slot, ptr)?;
                self.launch.program_ready[i] = true;
            }
            return Ok(slot);
        }
        let command = image.gs + 0x6070 + offset;
        if self.launch.command[i] == 0 {
            self.prepare_command(image, wide)?;
        }
        if !self.launch.args_ready[i] {
            let args = if let Some(exact) = &self.launch.exact {
                arguments(exact)?
            } else {
                let mut args = vec![self.files.executable().to_owned()];
                if !self.launch.tail.is_empty() {
                    args.extend(arguments(&self.launch.tail)?);
                }
                args
            };
            let list = self.string_list(image, &args, wide)?;
            image.put64(argv, list)?;
            image.put64(argc, args.len() as u64)?;
            self.launch.args_ready[i] = true;
        }
        Ok(match op {
            "GetCommandLineW" | "GetCommandLineA" => self.launch.command[i],
            "__p___argc" => argc,
            "__p___argv" | "__p___wargv" => argv,
            "__p__acmdln" | "__p__wcmdln" => command,
            "_get_narrow_winmain_command_line" | "_get_wide_winmain_command_line" => {
                self.launch.winmain[i]
            }
            "_configure_narrow_argv" | "_configure_wide_argv"
                if matches!(cpu.gpr[1] as u32, 1 | 2) =>
            {
                0
            }
            "_configure_narrow_argv" | "_configure_wide_argv" => 22,
            _ => return Err(format!("unsupported command operation {op}")),
        })
    }
}

#[test]
fn secure_path_split_uses_character_capacities_and_clears_all_parts_on_error() {
    let mut v = crate::tests::vm(&[0xc3]);
    let img = &mut v.image;
    let cpu = &mut v.cpu;
    let sp = img.stack - 2048;
    let input = sp + 128;
    cpu.gpr[4] = sp;
    cpu.gpr[1] = input;
    cpu.gpr[2] = sp + 512;
    cpu.gpr[8] = 3;
    cpu.gpr[9] = sp + 640;
    for (off, val) in [(40, 64), (48, sp + 768), (56, 64), (64, sp + 896), (72, 5)] {
        img.put64(sp + off, val).unwrap();
    }
    for (wide, path, stem) in [
        (false, r"D:\Black/bin\win.dll", "win"),
        (true, r"D:\Black/bin\ñ.中.dll", "ñ.中"),
    ] {
        write(img, input, path, wide, units(path, wide)).unwrap();
        img.put64(sp + 72, 5).unwrap();
        assert_eq!(split_secure(img, cpu, wide), Ok(0));
        for (off, want) in [
            (512, "D:"),
            (640, r"\Black/bin\"),
            (768, stem),
            (896, ".dll"),
        ] {
            assert_eq!(string(img, sp + off, wide).unwrap(), want);
        }
        img.put64(sp + 72, 4).unwrap();
        assert_eq!(split_secure(img, cpu, wide), Ok(34));
        for off in [512, 640, 768, 896] {
            assert_eq!(string(img, sp + off, wide).unwrap(), "");
        }
        img.put64(sp + 72, 0).unwrap();
        assert_eq!(split_secure(img, cpu, wide), Ok(22));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invoke(sys: &mut System, img: &mut Image, op: &str, args: &[u64]) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack;
        for (i, &arg) in args.iter().enumerate() {
            if i < 4 {
                cpu.gpr[[1, 2, 8, 9][i]] = arg;
            } else {
                img.put64(img.stack + (i as u64 + 1) * 8, arg).unwrap();
            }
        }
        sys.call(&format!("kernel32.dll!{op}"), &mut cpu, img, false, b"")
            .unwrap();
        cpu.gpr[0]
    }

    #[test]
    fn child_argv_alias_stays_separate_from_image_path() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let line = r#""alias name.exe" -custom"#;
        let path = r"C:\game.exe";
        sys.launch.command(line.to_owned());
        sys.init_process_params(&mut img).unwrap();
        let peb = img.read64(img.gs + 0x60).unwrap();
        let params = img.read64(peb + 0x20).unwrap();
        for (field, expected) in [(0x68, path), (0x78, line)] {
            let ptr = img.read64(params + field).unwrap();
            assert_eq!(string(&img, ptr, true).unwrap(), expected);
        }
        let out = img.stack - 512;
        assert_eq!(
            invoke(&mut sys, &mut img, "GetModuleFileNameW", &[0, out, 128]),
            path.len() as u64
        );
        assert_eq!(string(&img, out, true).unwrap(), path);
        for (wide, argv, program) in [
            (false, "__p___argv", "__p__pgmptr"),
            (true, "__p___wargv", "__p__wpgmptr"),
        ] {
            let cpu = Cpu::default();
            let slot = sys.command_api(program, &cpu, &mut img).unwrap();
            let target = img.read64(slot).unwrap();
            assert_eq!(string(&img, target, wide).unwrap(), path);
            let args = sys.command_api(argv, &cpu, &mut img).unwrap();
            let list = img.read64(args).unwrap();
            let alias = img.read64(list).unwrap();
            assert_eq!(string(&img, alias, wide).unwrap(), "alias name.exe");
            assert_eq!(
                string(&img, img.read64(list + 8).unwrap(), wide).unwrap(),
                "-custom"
            );
            assert_eq!(img.read64(list + 16), Ok(0));
            assert_eq!(img.read64(slot), Ok(target));
            img.put64(slot, 0).unwrap();
            assert_eq!(sys.command_api(program, &cpu, &mut img), Ok(slot));
            assert_eq!(img.read64(slot), Ok(0));
            assert_eq!(img.read64(list), Ok(alias));
        }
    }

    #[test]
    fn process_parameters_match_guest_apis_and_keep_heap_and_locks_disjoint() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let peb = img.read64(img.gs + 0x60).unwrap();
        let params = img.read64(peb + 0x20).unwrap();
        let heap = invoke(&mut sys, &mut img, "GetProcessHeap", &[]);
        assert_eq!(img.read64(peb + 0x30), Ok(heap));
        assert_eq!(params, img.gs + 0x8000 + (2 << 20));
        assert_eq!(params + crate::pe::PARAMS_RESERVE as u64, heap);
        img.put64(params - 8, 11).unwrap();
        img.put64(heap, 22).unwrap();
        sys.launch.set_tail(r#"-mode "測試 🐾""#.into());
        sys.init_process_params(&mut img).unwrap();
        assert_eq!(img.read64(params - 8), Ok(11));
        assert_eq!(img.read64(heap), Ok(22));
        let cmd = invoke(&mut sys, &mut img, "GetCommandLineW", &[]);
        assert_eq!(img.read64(params + 0x78), Ok(cmd));
        let path = img.stack - 2048;
        write(&mut img, path, r"C:\Windows", true, 10).unwrap();
        assert_eq!(
            invoke(&mut sys, &mut img, "SetCurrentDirectoryW", &[path]),
            1
        );
        for (field, text) in [
            (0x38, r"C:\Windows\"),
            (0x60, r"C:\game.exe"),
            (0x70, r#"C:\game.exe -mode "測試 🐾""#),
        ] {
            let length = img.read64(params + field).unwrap();
            assert_eq!(length as u16 as usize, units(text, true) * 2);
            assert!(length >> 16 > length & 0xffff);
            let ptr = img.read64(params + field + 8).unwrap();
            assert_eq!(string(&img, ptr, true).unwrap(), text);
        }
        let output = (-11i32) as u64;
        assert_eq!(
            invoke(&mut sys, &mut img, "SetStdHandle", &[output, 1234]),
            1
        );
        assert_eq!(
            img.read64(params + 0x28),
            Ok(invoke(&mut sys, &mut img, "GetStdHandle", &[output]))
        );
        let lock = img.read64(peb + 0x38).unwrap();
        assert_ne!(lock, img.read64(peb + 0x110).unwrap());
        assert_eq!(img.read64(lock + 8), Ok(u32::MAX as u64));
        assert_eq!(
            invoke(&mut sys, &mut img, "EnterCriticalSection", &[lock]),
            1
        );
        assert_eq!(
            invoke(&mut sys, &mut img, "TryEnterCriticalSection", &[lock]),
            1
        );
        img.tid = 2;
        assert_eq!(
            invoke(&mut sys, &mut img, "TryEnterCriticalSection", &[lock]),
            0
        );
        img.tid = 1;
        for _ in 0..2 {
            assert_eq!(
                invoke(&mut sys, &mut img, "LeaveCriticalSection", &[lock]),
                1
            );
        }
        assert_eq!(img.read64(lock + 8), Ok(u32::MAX as u64));
    }

    #[test]
    fn process_environment_tracks_inserts_growth_replacements_and_removals() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        sys.init_process_params(&mut img).unwrap();
        let params = img.process_params();
        let key = img.stack - 128;
        let value = img.stack - 16384;
        let large = "x".repeat(4095);
        for (name, text) in [
            ("Z", Some("z")),
            ("A", Some("☀")),
            ("a", Some(large.as_str())),
            ("B", Some(large.as_str())),
            ("B", Some("b")),
            ("Z", None),
            ("a", None),
            ("B", None),
            ("NUMBER_OF_PROCESSORS", None),
        ] {
            write(&mut img, key, name, true, units(name, true)).unwrap();
            if let Some(s) = text {
                write(&mut img, value, s, true, units(s, true)).unwrap();
            }
            let data = if text.is_some() { value } else { 0 };
            assert_eq!(
                invoke(&mut sys, &mut img, "SetEnvironmentVariableW", &[key, data]),
                1
            );
            let env = img.read64(params + 0x80).unwrap();
            let bytes = img.read64(params + 0x3f0).unwrap() as usize;
            let snapshot = invoke(&mut sys, &mut img, "GetEnvironmentStringsW", &[]);
            assert_eq!(sys.allocations.get(&snapshot), Some(&bytes));
            assert!(!sys.allocations.contains_key(&env));
            let a = img.offset(env, bytes).unwrap();
            let b = img.offset(snapshot, bytes).unwrap();
            assert_eq!(img.mem[a..a + bytes], img.mem[b..b + bytes]);
        }
    }

    #[test]
    fn long_paths_use_real_mount_entries_preserve_prefixes_and_count_tchars() {
        use std::fs;
        struct Fixture(std::path::PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let dir = std::env::temp_dir().join(format!("black-long-path-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let root = Fixture(dir);
        fs::create_dir(root.0.join("Ship")).unwrap();
        fs::create_dir(root.0.join("Long Folder")).unwrap();
        let nested = "long-component/".repeat(20);
        fs::create_dir_all(root.0.join(&nested)).unwrap();
        fs::write(root.0.join(&nested).join("data.bin"), b"").unwrap();
        let extended = format!(r"\\?\C:\{}data.bin", nested.replace('/', "\\"));
        std::os::unix::fs::symlink("Title.exe", root.0.join("Ship/link")).unwrap();
        for file in [
            "Ship/Title.exe",
            "Long Folder/Read Me.txt",
            "Long Folder/FILE~1.BIN",
            "Ship/🧭.bin",
        ] {
            fs::write(root.0.join(file), b"").unwrap();
        }
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        sys.files.mount = Some(content::Mount::new(&root.0, "Ship/Title.exe").unwrap());
        let input = img.stack - 4096;
        let out = input + 2048;
        let guid = format!(r"{VOLUME}Long Folder\Read Me.txt");
        let canary = 0x123456789abcdef0;
        for (wide, op) in [(false, "GetLongPathNameA"), (true, "GetLongPathNameW")] {
            for text in [
                ROOT,
                "Title.exe",
                r"..\Long Folder\",
                r"../Long Folder/FILE~1.BIN",
                r"\\?\C:\Long Folder\Read Me.txt",
                &guid,
                &extended,
                if wide { "🧭.bin" } else { r".\Title.exe" },
            ] {
                let n = units(text, wide) as u64;
                write(&mut img, input, text, wide, n as usize).unwrap();
                assert_eq!(invoke(&mut sys, &mut img, op, &[input, 0, 0]), n + 1);
                img.put64(out, canary).unwrap();
                assert_eq!(invoke(&mut sys, &mut img, op, &[input, out, n]), n + 1);
                assert_eq!(img.read64(out), Ok(canary));
                let end = out + ((n + 1) << wide as u32);
                img.put64(end, canary).unwrap();
                assert_eq!(invoke(&mut sys, &mut img, op, &[input, out, n + 1]), n);
                assert_eq!(string(&img, out, wide).unwrap(), text);
                assert_eq!(img.read64(end), Ok(canary));
                assert_eq!(invoke(&mut sys, &mut img, op, &[input, input, n + 1]), n);
                assert_eq!(string(&img, input, wide).unwrap(), text);
            }
            for (text, code) in [
                (r"..\Long Folder\README~1.TXT", 2),
                (r"C:\LONGFO~1\Read Me.txt", 3),
                (r"Title.exe\", 3),
                ("link", 2),
                (r"D:\Title.exe", 15),
                (r"\\?\UNC\host\file", 123),
                ("*.txt", 123),
            ] {
                write(&mut img, input, text, wide, units(text, wide)).unwrap();
                img.put64(out, canary).unwrap();
                assert_eq!(invoke(&mut sys, &mut img, op, &[input, out, 512]), 0);
                assert_eq!(invoke(&mut sys, &mut img, "GetLastError", &[]), code);
                assert_eq!(img.read64(out), Ok(canary));
            }
        }
    }

    #[test]
    fn long_paths_handle_virtual_files_and_reject_invalid_buffers() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let name = r"C:\Users\Player\Notas ñ.txt";
        let input = img.stack - 512;
        let out = input + 256;
        let n = units(name, false);
        write(&mut img, input, name, false, n).unwrap();
        let handle = invoke(
            &mut sys,
            &mut img,
            "CreateFileA",
            &[input, 0x40000000, 0, 0, 2, 0, 0],
        );
        assert_ne!(handle, u64::MAX);
        assert_eq!(
            invoke(&mut sys, &mut img, "GetLongPathNameA", &[input, out, 256]),
            n as u64
        );
        assert_eq!(string(&img, out, false).unwrap(), name);
        for (ptr, dst, error) in [
            (0, out, 87),
            (1, out, 998),
            (input, 0, 87),
            (input, img.base, 998),
        ] {
            assert_eq!(
                invoke(&mut sys, &mut img, "GetLongPathNameA", &[ptr, dst, 256]),
                0
            );
            assert_eq!(invoke(&mut sys, &mut img, "GetLastError", &[]), error);
        }
    }

    #[test]
    fn guest_volume_paths_preserve_prefix_and_buffer_boundaries() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let input = img.stack - 1024;
        let out = input + 512;
        for (wide, op, mount) in [
            (
                false,
                "GetVolumePathNameA",
                "GetVolumeNameForVolumeMountPointA",
            ),
            (
                true,
                "GetVolumePathNameW",
                "GetVolumeNameForVolumeMountPointW",
            ),
        ] {
            for (path, cap, want) in [
                ("..", 4, ROOT),
                (r"c:\missing\ñ", 3, "C:"),
                (r"\\?\C:\Windows", 8, r"\\?\C:\"),
                (VOLUME, 50, VOLUME),
            ] {
                write(&mut img, input, path, wide, units(path, wide)).unwrap();
                assert_eq!(invoke(&mut sys, &mut img, op, &[input, out, cap]), 1);
                assert_eq!(string(&img, out, wide).unwrap(), want);
            }
            for (path, cap, code) in [
                ("C:", 2, 122),
                ("", 4, 0),
                (r"D:\", 4, 15),
                (r"\\server\share", 64, 123),
            ] {
                write(&mut img, input, path, wide, units(path, wide)).unwrap();
                img.put64(out, 12345).unwrap();
                assert_eq!(invoke(&mut sys, &mut img, op, &[input, out, cap]), 0);
                assert_eq!(img.read64(out), Ok(12345));
                assert_eq!(invoke(&mut sys, &mut img, "GetLastError", &[]), code);
            }
            write(&mut img, input, ROOT, wide, 3).unwrap();
            assert_eq!(invoke(&mut sys, &mut img, mount, &[input, out, 49]), 0);
            assert_eq!(invoke(&mut sys, &mut img, mount, &[input, out, 50]), 1);
            assert_eq!(string(&img, out, wide).unwrap(), VOLUME);
        }
        assert_eq!(
            full(r"C:\Game", &format!("{VOLUME}Data/file")).unwrap(),
            r"C:\Data\file"
        );
        assert!(full(ROOT, r"\\?\Volume{fake}\file").is_err());
    }

    #[test]
    fn volume_information_matches_virtual_handles_only() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let root = img.stack - 1024;
        let name = root + 256;
        let fs = name + 32;
        let values = fs + 32;
        for (wide, op) in [
            (true, "GetVolumeInformationW"),
            (false, "GetVolumeInformationA"),
        ] {
            write(&mut img, root, VOLUME, wide, VOLUME.len()).unwrap();
            assert_eq!(invoke(&mut sys, &mut img, op, &[0; 8]), 1);
            let mut args = [root, name, 6, values, values + 4, values + 8, fs, 5];
            assert_eq!(invoke(&mut sys, &mut img, op, &args), 1);
            assert_eq!(string(&img, name, wide).unwrap(), "Black");
            assert_eq!(string(&img, fs, wide).unwrap(), "NTFS");
            assert_eq!(img.read64(values), Ok((255 << 32) | 1));
            assert_eq!(img.read64(values + 8).unwrap() as u32, 6);
            args[7] = 4;
            assert_eq!(invoke(&mut sys, &mut img, op, &args), 0);
            assert_eq!(invoke(&mut sys, &mut img, "GetLastError", &[]), 234);
            write(&mut img, root, r"C:\Users\", wide, 9).unwrap();
            assert_eq!(invoke(&mut sys, &mut img, op, &args), 0);
            assert_eq!(invoke(&mut sys, &mut img, "GetLastError", &[]), 144);
        }
    }
}

#[test]
fn skip_root_points_inside_the_original_drive_or_share_path() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let ptr = img.stack - 1024;
    for wide in [true, false] {
        let op = if wide {
            "shlwapi.dll!PathSkipRootW"
        } else {
            "shlwapi.dll!PathSkipRootA"
        };
        for (root, tail) in [
            (r"C:\", ""),
            (r"d:\", r"foo\bar"),
            (r"\\hôte\share\", "file"),
        ] {
            let path = format!("{root}{tail}");
            write(&mut img, ptr, &path, wide, units(&path, wide)).unwrap();
            let p = nls::invoke(&mut img, op, &[ptr]).0;
            assert_eq!(p, ptr + (units(root, wide) * (1 + wide as usize)) as u64);
            assert_eq!(string(&img, p, wide).unwrap(), tail);
        }
        for path in ["", r"\\host", r"\relative", "C:file", "leaf"] {
            write(&mut img, ptr, path, wide, path.len()).unwrap();
            assert_eq!(nls::invoke(&mut img, op, &[ptr]).0, 0);
        }
    }
}
