use super::*;
use nls::languages::{by_id, by_name};

#[derive(Default)]
pub(super) struct Startup {
    pub(super) process_handles: BTreeMap<u64, u32>,
    pub(super) affinity: Option<u64>,
    snapshots: BTreeMap<u64, Snapshot>,
    ui: BTreeMap<u32, Vec<String>>,
}

#[derive(Default)]
struct Snapshot {
    threads: Vec<u32>,
    thread: usize,
    modules: Vec<(u64, u32, String)>,
    module: usize,
}

fn put32(img: &mut Image, ptr: u64, val: u32) -> Result<()> {
    let off = img.writable(ptr, 4)?;
    img.mem[off..off + 4].copy_from_slice(&val.to_le_bytes());
    Ok(())
}
fn get32(img: &Image, ptr: u64) -> Result<u32> {
    let off = img.offset(ptr, 4)?;
    Ok(u32::from_le_bytes(
        img.mem[off..off + 4].try_into().unwrap(),
    ))
}
fn fail(img: &mut Image, code: u32) -> Result<u64> {
    set_error(img, code)?;
    Ok(0)
}

impl Startup {
    pub(super) fn process_handle(&self, h: u64) -> u64 {
        if self.process_handles.contains_key(&h) {
            u64::MAX
        } else {
            h
        }
    }
    pub(super) fn close_snapshot(&mut self, h: u64) -> bool {
        self.snapshots.remove(&h).is_some()
    }

    // Win32 represents an ordered language list as a double-NUL terminated
    // array. Store names per guest thread, including when called through LCIDs.
    pub(super) fn languages(&mut self, img: &mut Image, op: &str, cpu: &Cpu) -> Result<u64> {
        let [flags, b, c, d] = [cpu.gpr[1] as u32 as u64, cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let ids = flags & 4 != 0;
        if flags & 12 == 12 || flags & !0x3fc != 0 {
            return fail(img, 87);
        }
        if op.starts_with("Set") {
            let mut list = Vec::new();
            let mut ptr = b;
            while ptr != 0 {
                let value = string(img, ptr, true)?;
                if value.is_empty() {
                    break;
                }
                if value.len() > 85
                    || list.len() >= 128
                    || !value
                        .bytes()
                        .all(|ch| ch.is_ascii_alphanumeric() || ch == b'-')
                {
                    return fail(img, 87);
                }
                ptr += 2 * (value.len() as u64 + 1);
                let value = if ids {
                    match u16::from_str_radix(&value, 16) {
                        Ok(id) if let Some(l) = by_id(id.into()) => l.name.to_string(),
                        Ok(_) if value.len() == 4 => value,
                        _ => return fail(img, 87),
                    }
                } else {
                    value
                };
                if !list.contains(&value) {
                    list.push(value);
                }
            }
            if c != 0 {
                put32(img, c, list.len() as u32)?;
            }
            if list.is_empty() {
                self.ui.remove(&img.tid);
            } else {
                self.ui.insert(img.tid, list);
            }
        } else {
            if d == 0 {
                return fail(img, 87);
            }
            let cap = get32(img, d)?;
            if cap != 0 && c == 0 {
                return fail(img, 87);
            }
            let mut values = if op == "GetThreadPreferredUILanguages" {
                self.ui.get(&img.tid).cloned().unwrap_or_default()
            } else {
                Vec::new()
            };
            let user = nls::languages::user().name;
            if values.is_empty()
                || flags & 0x30 != 0 && !values.iter().any(|s| s.eq_ignore_ascii_case(user))
            {
                values.push(user.into());
            }
            let mut result = String::new();
            for name in &values {
                if ids && let Some((id, _)) = by_name(name) {
                    result.push_str(&format!("{id:04X}"));
                } else if ids && !(name.len() == 4 && name.bytes().all(|b| b.is_ascii_hexdigit())) {
                    return fail(img, 87);
                } else {
                    result.push_str(name);
                }
                result.push('\0');
            }
            let n = result.len() + 1;
            put32(img, d, n as u32)?;
            if b != 0 {
                put32(img, b, values.len() as u32)?;
            }
            if cap != 0 {
                if (cap as usize) < n {
                    return fail(img, 122);
                }
                paths::write(img, c, &result, true, n - 1)?;
            }
        }
        Ok(1)
    }
}

impl System {
    pub(super) fn snapshot_threads(
        &mut self,
        img: &mut Image,
        op: &str,
        a: u64,
        b: u64,
    ) -> Result<u64> {
        if op == "CreateToolhelp32Snapshot" {
            if a & (4 | 8 | 16) == 0 {
                set_error(img, 50)?;
                return Ok(u64::MAX);
            }
            let Some(h) = (0xf20000..0xf20400).find(|h| !self.startup.snapshots.contains_key(h))
            else {
                set_error(img, 4)?;
                return Ok(u64::MAX);
            };
            let mut snapshot = Snapshot::default();
            if a & 4 != 0 {
                snapshot.threads = self
                    .sync
                    .live_ids()
                    .map(|tid| self.visible_thread_id(tid))
                    .collect();
            }
            if a & 24 != 0 {
                if b as u32 != 0 && b as u32 != self.process_id() {
                    set_error(img, 87)?;
                    return Ok(u64::MAX);
                }
                snapshot.modules.push((
                    img.base,
                    img.main_len as u32,
                    self.files.executable().to_string(),
                ));
                for (name, addr) in self.imitated_modules(img) {
                    let size = self.imitated_size(addr).unwrap_or(0) as u32;
                    let path = format!(r"C:\Windows\System32\{name}");
                    snapshot.modules.push((addr, size, path));
                }
                for addr in self.libraries.mapped_bases() {
                    if let Some(lib) = self.libraries.by_base(addr) {
                        snapshot
                            .modules
                            .push((addr, lib.module.size as u32, lib.path.clone()));
                    } else if let Some(size) = self.libraries.projection_size(addr)
                        && let Some(path) = self.path_for_module(img, addr)
                    {
                        snapshot.modules.push((addr, size as u32, path.to_owned()));
                    }
                }
            }
            self.startup.snapshots.insert(h, snapshot);
            return Ok(h);
        }
        let pid = self.process_id();
        let Some(snapshot) = self.startup.snapshots.get_mut(&a) else {
            return fail(img, 6);
        };
        if op.starts_with("Module") {
            let wide = op.ends_with('W');
            let size = if wide { 1080 } else { 568 };
            if b == 0 || get32(img, b)? < size {
                return fail(img, 24);
            }
            if op.starts_with("Module32First") {
                snapshot.module = 0;
            }
            let Some((addr, bytes, path)) = snapshot.modules.get(snapshot.module) else {
                return fail(img, 18);
            };
            let name = path.rsplit('\\').next().unwrap_or_default();
            let p = img.writable(b, size as usize)?;
            img.mem[p..p + size as usize].fill(0);
            put32(img, b, size)?;
            put32(img, b + 4, 1)?;
            put32(img, b + 8, pid)?;
            put32(img, b + 12, 1)?;
            put32(img, b + 16, 1)?;
            img.put64(b + 24, *addr)?;
            put32(img, b + 32, *bytes)?;
            img.put64(b + 40, *addr)?;
            paths::write(img, b + 48, name, wide, paths::units(name, wide).min(255))?;
            paths::write(
                img,
                b + 48 + if wide { 512 } else { 256 },
                path,
                wide,
                paths::units(path, wide).min(259),
            )?;
            snapshot.module += 1;
            return Ok(1);
        }
        let list = &snapshot.threads;
        let next = &mut snapshot.thread;
        if b == 0 || get32(img, b)? < 28 {
            return fail(img, 24);
        }
        if op == "Thread32First" {
            *next = 0;
        }
        let Some(&tid) = list.get(*next) else {
            return fail(img, 18);
        };
        let p = img.writable(b, 28)?;
        for (dest, field) in img.mem[p..p + 28]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip([28, 0, tid, pid, 8, 0, 0])
        {
            dest.copy_from_slice(&field.to_le_bytes());
        }
        *next += 1;
        Ok(1)
    }

    pub(super) fn process_startup(&mut self, img: &mut Image, op: &str, cpu: &Cpu) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        match op {
            "GetSystemTimeAdjustment" => {
                if a == 0 || b == 0 || c == 0 {
                    return fail(img, 87);
                }
                put32(img, a, 156250)?;
                put32(img, b, 156250)?;
                put32(img, c, 1)?;
            }
            "SetProcessAffinityMask" => {
                if !matches!(self.startup.process_handle(a), u64::MAX | 0xffff_ffff) {
                    return fail(img, 6);
                }
                if b == 0 || b & !processor::mask() != 0 {
                    return fail(img, 87);
                }
                self.startup.affinity = Some(b);
            }
            "SetProcessWorkingSetSize" => {
                if !matches!(self.startup.process_handle(a), u64::MAX | 0xffff_ffff) {
                    return fail(img, 6);
                }
                if b > c {
                    return fail(img, 87);
                }
                if (b, c) != (u64::MAX, u64::MAX) {
                    return fail(img, 50);
                }
            }
            "ReadProcessMemory" => {
                if self
                    .startup
                    .process_handles
                    .get(&a)
                    .is_some_and(|rights| rights & 0x90000010 == 0)
                {
                    return fail(img, 5);
                }
                let written = img.read64(cpu.gpr[4] + 40)?;
                if written != 0 {
                    img.put64(written, 0)?;
                }
                if !matches!(self.startup.process_handle(a), u64::MAX | 0xffff_ffff) {
                    return fail(img, 6);
                }
                if d != 0 {
                    self.reveal(img, b)?;
                    let Ok(src) = img.offset(b, d as usize) else {
                        return fail(img, 299);
                    };
                    let Ok(dst) = img.writable(c, d as usize) else {
                        return fail(img, 998);
                    };
                    img.mem.copy_within(src..src + d as usize, dst);
                }
                if written != 0 {
                    img.put64(written, d)?;
                }
            }
            _ => unreachable!(),
        }
        Ok(1)
    }
}

pub(super) fn classify(img: &mut Image, op: &str, cpu: &Cpu) -> Result<u64> {
    let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
    let (kind, src, len, out) = if op == "GetStringTypeW" {
        (a, b, c, d)
    } else {
        (b, c, d, img.read64(cpu.gpr[4] + 40)?)
    };
    if kind as u32 != 1 || src == 0 || len as i32 == 0 || (len as i32) < -1 || out == 0 {
        return fail(img, 87);
    }
    let wide = op.ends_with('W');
    let step = 1 + wide as usize;
    let n = if len as i32 == -1 {
        crt_startup::bounded_length(img, src, 1 << 20, wide)? as usize + 1
    } else {
        len as u32 as usize
    };
    if n > 1 << 20 {
        return fail(img, 87);
    }
    let from = img.offset(src, n * step)?;
    let to = img.writable(out, n * 2)?;
    for i in 0..n {
        let p = from + i * step;
        let v = if wide {
            u16::from_le_bytes([img.mem[p], img.mem[p + 1]])
        } else {
            u16::from(img.mem[p])
        };
        let flags = ctype::wide_flags(v);
        img.mem[to + 2 * i..to + 2 * i + 2].copy_from_slice(&flags.to_le_bytes());
    }
    Ok(1)
}

pub(super) fn map_ansi(img: &mut Image, cpu: &Cpu) -> Result<u64> {
    let (flags, src, len) = (
        cpu.gpr[2] as u32 & !0x01000000,
        cpu.gpr[8],
        cpu.gpr[9] as i32,
    );
    let out = img.read64(cpu.gpr[4] + 40)?;
    let cap = img.read64(cpu.gpr[4] + 48)? as i32;
    if !matches!(flags, 0x100 | 0x200) {
        return fail(img, 1004);
    }
    if src == 0 || len == 0 || cap < 0 || (out == 0 && cap != 0) {
        return fail(img, 87);
    }
    let n = if len < 0 {
        byte_string(img, src, 1 << 20, None)?.len() + 1
    } else {
        len as usize
    };
    let start = img.offset(src, n)?;
    if cap > 0 {
        if n > cap as usize {
            return fail(img, 122);
        }
        let dst = img.writable(out, n)?;
        img.mem.copy_within(start..start + n, dst);
        if flags == 0x100 {
            img.mem[dst..dst + n].make_ascii_lowercase();
        } else {
            img.mem[dst..dst + n].make_ascii_uppercase();
        }
    }
    Ok(n as u64)
}

impl System {
    pub(super) fn open_guest_process(&mut self, img: &mut Image, cpu: &Cpu) -> Result<u64> {
        let pid = cpu.gpr[8] as u32;
        if pid != self.process_id() {
            return fail(img, if pid == 4 { 5 } else { 87 });
        }
        let Some(handle) =
            (0xf30000..0xf30400).find(|h| !self.startup.process_handles.contains_key(h))
        else {
            return fail(img, 4);
        };
        self.startup
            .process_handles
            .insert(handle, cpu.gpr[1] as u32);
        Ok(handle)
    }
}

// Common statuses returned by the guest file, heap, wait and loader paths.
// As in Wine ntdll/error.c, pass through customer codes and Win32 facilities.
pub(super) fn dos_error(status: u32) -> u32 {
    if status & 0x20000000 != 0 {
        return status;
    }
    if matches!(status >> 16, 0xc001 | 0xc007 | 0x8007) {
        return status & 0xffff;
    }
    match status {
        0 => 0,
        0x102 => 1460,
        0x103 => 997,
        0x80000005 => 234,
        0x80000006 => 18,
        0xc0000001 => 31,
        0xc0000002 => 1,
        0xc0000005 => 998,
        0xc0000008 => 6,
        0xc000000d => 87,
        0xc000000f | 0xc0000034 => 2,
        0xc0000011 => 38,
        0xc0000017 => 8,
        0xc0000022 => 5,
        0xc0000023 => 122,
        0xc0000033 => 123,
        0xc0000035 => 183,
        0xc000003a => 3,
        0xc0000043 => 32,
        0xc000007b => 193,
        0xc000009a => 1450,
        0xc00000bb => 50,
        0xc0000120 => 995,
        0xc0000135 => 126,
        0xc0000139 => 127,
        _ => 317,
    }
}
