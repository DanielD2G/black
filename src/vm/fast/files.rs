//! Synchronous disk imports. Validate guest pointers before committing any
//! change to the namespace, file contents or cursor.
use super::Handler;
use crate::{
    native::Cpu,
    pe::Image,
    win::{
        System, api_set_host,
        files::{Idle, NativeFiles},
    },
};
use std::cell::Cell;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct State {
    files: NativeFiles,
    publish: Cell<Option<bool>>,
    teb: u64,
    stats: bool,
    reads: Cell<usize>,
    bytes: Cell<usize>,
    idle: Option<(u64, Arc<Idle>)>,
}

pub(super) fn prepare(state: &mut State, sys: &mut System, image: &mut Image) {
    // Training the first parser must not republish the file namespace on
    // every unaccelerated FILE operation. Look at the initial imports once.
    // A later GetProcAddress or module load can request publication below.
    let publish = state.publish.get().unwrap_or_else(|| {
        let needed = !*super::options::PARSE
            || image.imports.is_empty()
            || image.imports.values().any(|name| resolve(name).is_some());
        state.publish.set(Some(needed));
        needed
    });
    if publish {
        sys.prepare_files(&mut state.files);
    }
    state.teb = image.teb;
    if let Some((id, idle)) = &sys.sync.idle_port
        && state
            .idle
            .as_ref()
            .is_none_or(|(old, held)| old != id || !Arc::ptr_eq(held, idle))
    {
        state.idle = Some((*id, idle.clone()));
    }
    state.stats = sys.load.is_some();
}

pub(super) fn finish(state: &mut State, sys: &mut System) {
    if state.stats
        && let Some(load) = &mut sys.load
    {
        load.reads(state.reads.take(), state.bytes.take());
    }
}

fn state(cpu: &Cpu) -> Option<&State> {
    // Threads::prepare pins this thread's state until drain_imports.
    unsafe { (cpu.fast.files as *const State).as_ref() }
}

fn arg(cpu: &Cpu, offset: u64) -> Option<u64> {
    let p = cpu.fast.read(cpu.gpr[4].checked_add(offset)?, 8)?;
    Some(unsafe { p.cast::<u64>().read_unaligned() })
}

fn result(cpu: &mut Cpu, f: impl FnOnce(&State, &Cpu) -> Option<u64>) -> u32 {
    let Some(state) = state(cpu) else {
        return 1;
    };
    if state.publish.get() == Some(false) {
        state.publish.set(Some(true));
        return 1;
    }
    let Some(value) = f(state, cpu) else {
        return 1;
    };
    cpu.gpr[0] = value;
    0
}

extern "C" fn close(cpu: &mut Cpu) -> u32 {
    if let Some(value) = super::wait::close(cpu) {
        cpu.gpr[0] = value;
        return 0;
    }
    result(cpu, |s, cpu| s.files.close(cpu.gpr[1]))
}

// Only the answer for an empty port that nobody waits for.
extern "C" fn idle_port(cpu: &mut Cpu) -> u32 {
    let poll = |cpu: &Cpu| {
        let s = state(cpu)?;
        let (id, idle) = s.idle.as_ref()?;
        if *id != cpu.gpr[1] || arg(cpu, 40)? as u32 != 0 || !idle.lasts() {
            return None;
        }
        cpu.fast.write(cpu.gpr[2], 4)?;
        cpu.fast.write(cpu.gpr[8], 8)?;
        let ov = cpu.fast.write(cpu.gpr[9], 8)?;
        let error = cpu.fast.write(s.teb.checked_add(0x68)?, 4)?;
        // Both spans were validated against the pinned mapping.
        unsafe {
            ov.cast::<u64>().write_unaligned(0);
            error.cast::<u32>().write_unaligned(258);
        }
        Some(())
    };
    if poll(cpu).is_none() {
        return 1;
    }
    cpu.gpr[0] = 0;
    0
}

extern "C" fn transfer<const WRITE: bool>(cpu: &mut Cpu) -> u32 {
    result(cpu, |s, cpu| {
        let out = match cpu.gpr[9] {
            0 => None,
            addr => Some(cpu.fast.write(addr, 4)?.cast::<u32>()),
        };
        // Internal, InternalHigh, Offset and hEvent. Signaling an event is
        // left to the dispatcher, with everything that can fail.
        let block = match arg(cpu, 40)? {
            0 => None,
            addr => Some(cpu.fast.write(addr, 32)?.cast::<u64>()),
        };
        let at = match block {
            Some(block) if unsafe { block.add(3).read_unaligned() } != 0 => return None,
            Some(block) => Some(unsafe { block.add(2).read_unaligned() } as usize),
            None => {
                out?;
                None
            }
        };
        let span = |n| {
            if WRITE {
                cpu.fast.read(cpu.gpr[2], n).map(|p| p.cast_mut())
            } else {
                cpu.fast.write(cpu.gpr[2], n)
            }
        };
        // The guest mapping and permission tables stay pinned for this call.
        let done = unsafe {
            s.files
                .transfer(cpu.gpr[1], WRITE, cpu.gpr[8] as u32 as usize, at, span)?
        };
        if done.disk && done.count != 0 && s.stats {
            s.reads.set(s.reads.get() + 1);
            s.bytes.set(s.bytes.get() + done.count);
        }
        if let Some(out) = out {
            unsafe { out.write_unaligned(done.count as u32) };
        }
        if let Some(block) = block {
            unsafe {
                block
                    .cast::<[u64; 2]>()
                    .write_unaligned([0, done.count as u64]);
                if let Some(pos) = done.pos {
                    block.add(2).write_unaligned(pos as u64);
                }
            }
        }
        Some(1)
    })
}

extern "C" fn position<const SEEK: bool, const EX: bool>(cpu: &mut Cpu) -> u32 {
    result(cpu, |s, cpu| {
        let [id, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let addr = if SEEK { c } else { b };
        let out = if addr == 0 {
            if EX && !SEEK {
                return None;
            }
            None
        } else {
            Some(cpu.fast.write(addr, if EX { 8 } else { 4 })?)
        };
        let seek = if SEEK {
            let delta = if EX {
                b as i64
            } else if let Some(p) = out {
                let high = unsafe { p.cast::<u32>().read_unaligned() };
                (high as i64) << 32 | b as u32 as i64
            } else {
                b as i32 as i64
            };
            Some((delta, d as u32, EX || c != 0))
        } else {
            None
        };
        let error = if EX {
            None
        } else {
            Some(cpu.fast.write(s.teb.checked_add(0x68)?, 4)?)
        };
        let n = s.files.position(id, seek)? as u64;
        if let Some(p) = out {
            if EX {
                unsafe { p.cast::<u64>().write_unaligned(n) };
            } else {
                unsafe { p.cast::<u32>().write_unaligned((n >> 32) as u32) };
            }
        }
        if n as u32 == u32::MAX
            && let Some(p) = error
        {
            unsafe { p.cast::<u32>().write_unaligned(0) };
        }
        Some(if EX { 1 } else { n as u32 as u64 })
    })
}

extern "C" fn open<const WIDE: bool>(cpu: &mut Cpu) -> u32 {
    result(cpu, |s, cpu| {
        if cpu.gpr[9] != 0 {
            return None;
        }
        let disposition = arg(cpu, 40)? as u32;
        let flags = arg(cpu, 48)? as u32;
        let error = if matches!(disposition, 2 | 4) {
            Some(cpu.fast.write(s.teb.checked_add(0x68)?, 4)?)
        } else {
            None
        };
        let (name, _) = text::<WIDE>(cpu, cpu.gpr[1])?;
        let [access, share] = [cpu.gpr[2] as u32, cpu.gpr[8] as u32];
        let (id, exists) = s.files.open(&name, access, share, disposition, flags)?;
        if let Some(p) = error {
            unsafe {
                p.cast::<u32>()
                    .write_unaligned(if exists { 183 } else { 0 })
            };
        }
        Some(id)
    })
}

/// A name as the dispatcher reads it, and its length.
fn text<const WIDE: bool>(cpu: &Cpu, addr: u64) -> Option<(String, usize)> {
    let mut data = Vec::new();
    let stride = if WIDE { 2 } else { 1 };
    for i in 0..4096 {
        let p = cpu
            .fast
            .read(addr.checked_add((i * stride) as u64)?, stride)?;
        let c = if WIDE {
            unsafe { p.cast::<u16>().read_unaligned() }
        } else {
            unsafe { *p as u16 }
        };
        if c == 0 {
            return Some((String::from_utf16(&data).ok()?, data.len()));
        }
        data.push(c);
    }
    None
}

const PLAIN: u8 = 0;
const EXTENDED: u8 = 1;
const EXISTS: u8 = 2;

extern "C" fn attributes<const KIND: u8, const WIDE: bool>(cpu: &mut Cpu) -> u32 {
    result(cpu, |s, cpu| {
        if KIND == EXTENDED && cpu.gpr[2] as u32 != 0 {
            return None;
        }
        let (name, len) = text::<WIDE>(cpu, cpu.gpr[1])?;
        if KIND == EXISTS && !(1..260).contains(&len) {
            return None;
        }
        let out = if KIND == EXTENDED {
            Some(cpu.fast.write(cpu.gpr[8], 36)?.cast::<[u8; 36]>())
        } else {
            None
        };
        let error = cpu.fast.write(s.teb.checked_add(0x68)?, 4)?.cast::<u32>();
        match s.files.attributes(&name)? {
            Ok(data) => {
                if let Some(out) = out {
                    unsafe { out.write_unaligned(data) };
                }
                // Only a folder or a normal file gets here.
                Some(if KIND == PLAIN { data[0].into() } else { 1 })
            }
            Err(code) => {
                unsafe { error.write_unaligned(code) };
                Some(if KIND == PLAIN { u32::MAX.into() } else { 0 })
            }
        }
    })
}

pub(super) fn resolve(name: &str) -> Option<Handler> {
    if *crate::win::files::FAST_STDIO
        && let Some(("api-ms-win-crt-stdio-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll", op)) =
            name.split_once('!')
    {
        return Some(match op {
            "fread" | "_fread_nolock" => read_stream::<false>,
            "fgets" => read_stream::<true>,
            "feof" => stream_status::<false>,
            "ferror" => stream_status::<true>,
            "ftell" | "_ftell_nolock" => seek_stream::<false, false>,
            "_ftelli64" | "_ftelli64_nolock" => seek_stream::<false, true>,
            "fseek" | "_fseek_nolock" => seek_stream::<true, false>,
            "_fseeki64" | "_fseeki64_nolock" => seek_stream::<true, true>,
            _ => return None,
        });
    }
    let (dll, op) = name.split_once('!')?;
    let dll = api_set_host(dll);
    let ask = *super::options::ATTRIBUTES;
    if dll == "shlwapi.dll" && ask {
        return Some(match op {
            "PathFileExistsA" => attributes::<EXISTS, false>,
            "PathFileExistsW" => attributes::<EXISTS, true>,
            _ => return None,
        });
    }
    if !matches!(dll, "kernel32.dll" | "kernelbase.dll") {
        return None;
    }
    Some(match op {
        "GetFileAttributesA" if ask => attributes::<PLAIN, false>,
        "GetFileAttributesW" if ask => attributes::<PLAIN, true>,
        "GetFileAttributesExA" if ask => attributes::<EXTENDED, false>,
        "GetFileAttributesExW" if ask => attributes::<EXTENDED, true>,
        "CreateFileA" => open::<false>,
        "CreateFileW" => open::<true>,
        "CloseHandle" => close,
        "GetQueuedCompletionStatus" => idle_port,
        "ReadFile" => transfer::<false>,
        "WriteFile" => transfer::<true>,
        "SetFilePointer" => position::<true, false>,
        "SetFilePointerEx" => position::<true, true>,
        "GetFileSize" => position::<false, false>,
        "GetFileSizeEx" => position::<false, true>,
        _ => return None,
    })
}

extern "C" fn stream_status<const ERROR: bool>(cpu: &mut Cpu) -> u32 {
    result(cpu, |s, cpu| s.files.stream_status(cpu.gpr[1], ERROR))
}

extern "C" fn read_stream<const LINE: bool>(cpu: &mut Cpu) -> u32 {
    result(cpu, |s, cpu| {
        let [addr, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let (id, n) = if LINE {
            if b as i32 <= 0 {
                return None;
            }
            (c, b as u32 as usize - 1)
        } else {
            let n = b.checked_mul(c)?;
            if n == 0 {
                return Some(0);
            }
            (d, n as usize)
        };
        if addr == 0 {
            return None;
        }
        let out = cpu.fast.write(addr, n.checked_add(usize::from(LINE))?)?;
        let errno = cpu.fast.write(s.teb.checked_add(0x6050)?, 4)?;
        let Ok(count) = unsafe { s.files.read_stream(id, out, n, LINE, errno) }? else {
            return Some(0);
        };
        if count != 0 && s.stats {
            s.reads.set(s.reads.get() + 1);
            s.bytes.set(s.bytes.get() + count);
        }
        if LINE {
            Some(if count == 0 && n != 0 { 0 } else { addr })
        } else {
            Some(count as u64 / b)
        }
    })
}
extern "C" fn seek_stream<const SEEK: bool, const WIDE: bool>(cpu: &mut Cpu) -> u32 {
    result(cpu, |s, cpu| {
        let delta = if WIDE {
            cpu.gpr[2] as i64
        } else {
            cpu.gpr[2] as i32 as i64
        };
        s.files
            .stream_position(cpu.gpr[1], SEEK.then_some((delta, cpu.gpr[8] as u32)), WIDE)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::fast::Threads;

    fn invoke(cpu: &mut Cpu, op: &str, args: [u64; 4]) -> Option<u64> {
        for (reg, value) in [1, 2, 8, 9].into_iter().zip(args) {
            cpu.gpr[reg] = value;
        }
        let before = cpu.clone();
        let handler = resolve(&format!("kernelbase.dll!{op}")).unwrap();
        if handler(cpu) == 0 {
            assert_eq!(cpu.gpr[4], before.gpr[4]);
            Some(cpu.gpr[0])
        } else {
            assert_eq!(cpu, &before);
            None
        }
    }

    #[test]
    fn late_file_import_requests_a_snapshot_before_committing() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let mut threads = Threads::default();
        let mut cpu = Cpu::default();
        let path = image.stack - 256;
        cpu.gpr[4] = image.stack;
        image
            .put64(path, u64::from_le_bytes(*b"tmp.bin\0"))
            .unwrap();
        image.put64(image.stack + 40, 2).unwrap();
        image.put64(image.stack + 48, 0).unwrap();
        image
            .imports
            .insert(crate::pe::IMPORTS, "ucrtbase.dll!strtod".into());
        threads.prepare(&mut cpu, &mut sys, &mut image);
        let args = [path, 0xc0000000, 3, 0];
        if *super::super::options::PARSE {
            assert_eq!(invoke(&mut cpu, "CreateFileA", args), None);
            assert_eq!(state(&cpu).unwrap().publish.get(), Some(true));
            threads.prepare(&mut cpu, &mut sys, &mut image);
        }
        let h = invoke(&mut cpu, "CreateFileA", args).unwrap();
        assert_eq!(invoke(&mut cpu, "CloseHandle", [h, 0, 0, 0]), Some(1));
    }

    #[test]
    fn disk_calls_validate_outputs_and_preserve_the_frame_on_fallback() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let mut threads = Threads::default();
        let mut cpu = Cpu::default();
        let stack = image.stack;
        let path = stack - 256;
        let data = stack - 128;
        let n = data + 32;
        cpu.gpr[4] = stack;
        image
            .put64(path, u64::from_le_bytes(*b"tmp.bin\0"))
            .unwrap();
        image.put64(stack + 40, 2).unwrap();
        image.put64(stack + 48, 0).unwrap();
        image.put64(data, 0x123456789abcdef0).unwrap();
        threads.prepare(&mut cpu, &mut sys, &mut image);
        let h = invoke(&mut cpu, "CreateFileA", [path, 0xc0000000, 3, 0]).unwrap();
        image.put64(stack + 40, 0).unwrap();
        assert_eq!(invoke(&mut cpu, "WriteFile", [h, data, 8, n]), Some(1));
        assert_eq!(invoke(&mut cpu, "GetFileSize", [h, n, 0, 0]), Some(8));
        assert_eq!(invoke(&mut cpu, "GetFileSizeEx", [h, n, 0, 0]), Some(1));
        assert_eq!(image.read64(n), Ok(8));
        assert_eq!(
            invoke(&mut cpu, "SetFilePointerEx", [h, 0, u64::MAX, 0]),
            None
        );
        assert_eq!(invoke(&mut cpu, "SetFilePointer", [h, 0, 0, 1]), Some(8));
        assert_eq!(invoke(&mut cpu, "SetFilePointerEx", [h, 0, n, 0]), Some(1));
        assert_eq!(image.read64(n), Ok(0));
        assert_eq!(invoke(&mut cpu, "ReadFile", [h, u64::MAX, 8, n]), None);
        assert_eq!(invoke(&mut cpu, "ReadFile", [h, data + 8, 8, n]), Some(1));
        assert_eq!(image.read64(data + 8), image.read64(data));
        assert_eq!(invoke(&mut cpu, "ReadFile", [h, 0, 8, n]), Some(1));
        assert_eq!(image.read64(n), Ok(0));
        assert_eq!(invoke(&mut cpu, "CloseHandle", [h, 0, 0, 0]), Some(1));
        assert_eq!(invoke(&mut cpu, "CloseHandle", [h, 0, 0, 0]), None);
        assert!(resolve("user32.dll!ReadFile").is_none());
    }

    #[test]
    fn attributes_leave_the_same_error_and_decline_what_is_not_on_disk() {
        if !*super::super::options::ATTRIBUTES {
            return;
        }
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let mut threads = Threads::default();
        let mut cpu = Cpu::default();
        let stack = image.stack;
        cpu.gpr[4] = stack;
        let [folder, missing, memory, long, wide] = [1, 2, 3, 40, 80].map(|i| stack - 1024 + 8 * i);
        let mut put = |at: u64, text: &[u8]| {
            for (i, part) in text.chunks(8).enumerate() {
                let mut word = [0; 8];
                word[..part.len()].copy_from_slice(part);
                image
                    .put64(at + 8 * i as u64, u64::from_le_bytes(word))
                    .unwrap();
            }
        };
        put(folder, b"C:/uSers");
        put(folder + 8, b"");
        let missing = missing + 8;
        put(missing, b"gone.bn");
        let memory = memory + 8;
        put(memory, b"tmp.bin");
        put(long, &[b'a'; 260]);
        put(long + 260, b"");
        let units = "C:/uSers\0".encode_utf16();
        put(wide, &units.flat_map(u16::to_le_bytes).collect::<Vec<_>>());
        let out = stack - 64;
        let error = image.teb + 0x68;
        image.put64(stack + 40, 2).unwrap();
        image.put64(stack + 48, 0).unwrap();
        threads.prepare(&mut cpu, &mut sys, &mut image);
        invoke(&mut cpu, "CreateFileA", [memory, 0xc0000000, 3, 0]).unwrap();
        image.put64(error, 77).unwrap();
        let mut ask = |op: &str, args: [u64; 4]| invoke(&mut cpu, op, args);
        assert_eq!(ask("GetFileAttributesA", [folder, 0, 0, 0]), Some(0x10));
        assert_eq!(ask("GetFileAttributesW", [wide, 0, 0, 0]), Some(0x10));
        assert_eq!(ask("GetFileAttributesExA", [folder, 0, out, 0]), Some(1));
        assert_eq!(ask("GetFileAttributesA", [memory, 0, 0, 0]), None);
        assert_eq!(ask("GetFileAttributesA", [0, 0, 0, 0]), None);
        assert_eq!(ask("GetFileAttributesExA", [folder, 1, out, 0]), None);
        assert_eq!(ask("GetFileAttributesExA", [folder, 0, 8, 0]), None);
        assert_eq!(image.read64(error).unwrap() as u32, 77);
        assert_eq!(image.read64(out), Ok(0x10));
        assert_eq!(ask("GetFileAttributesExA", [missing, 0, out, 0]), Some(0));
        assert_eq!(image.read64(error).unwrap() as u32, 2);
        image.put64(error, 77).unwrap();
        let absent = u64::from(u32::MAX);
        assert_eq!(ask("GetFileAttributesA", [missing, 0, 0, 0]), Some(absent));
        assert_eq!(image.read64(error).unwrap() as u32, 2);
        let mut exists = |name: u64| {
            cpu.gpr[1] = name;
            let handler = resolve("shlwapi.dll!PathFileExistsA").unwrap();
            (handler(&mut cpu) == 0).then_some(cpu.gpr[0])
        };
        assert_eq!(exists(folder), Some(1));
        assert_eq!(exists(missing), Some(0));
        assert_eq!(exists(long + 260), None);
        assert_eq!(exists(long), None);
        assert_eq!(exists(long + 1), Some(0));
    }

    struct Machine {
        image: Image,
        sys: System,
        threads: Threads,
        cpu: Cpu,
        native: usize,
        declined: usize,
    }

    impl Machine {
        fn new() -> Self {
            let mut image = crate::tests::vm(&[0xc3]).image;
            let sys = System::new(&image);
            for (i, name) in [*b"plain.b\0", *b"gone.bn\0", *b"both.bn\0", *b"over.bn\0"]
                .into_iter()
                .enumerate()
            {
                let at = image.stack - 1024 + 8 * i as u64;
                image.put64(at, u64::from_le_bytes(name)).unwrap();
            }
            let mut cpu = Cpu::default();
            cpu.gpr[4] = image.stack - 512;
            Self {
                image,
                sys,
                threads: Threads::default(),
                cpu,
                native: 0,
                declined: 0,
            }
        }

        fn call(&mut self, name: &str, args: &[u64], fast: bool) -> u64 {
            let sp = self.image.stack - 512;
            for i in 0..8 {
                let value = args.get(i).copied().unwrap_or(0);
                match [1, 2, 8, 9].get(i) {
                    Some(&reg) => self.cpu.gpr[reg] = value,
                    None => self.image.put64(sp + 8 + 8 * i as u64, value).unwrap(),
                }
            }
            if fast {
                self.threads
                    .prepare(&mut self.cpu, &mut self.sys, &mut self.image);
                if resolve(name).unwrap()(&mut self.cpu) == 0 {
                    self.native += 1;
                    return self.cpu.gpr[0];
                }
                self.declined += 1;
            }
            let (sys, image) = (&mut self.sys, &mut self.image);
            sys.call(name, &mut self.cpu, image, false, &[]).unwrap();
            self.cpu.gpr[4] = sp;
            self.cpu.gpr[0]
        }

        // A plain file, one deleted when closed, one with two handles, an
        // overlapped one, one that appends, and the standard output twice.
        fn open(&mut self) -> Vec<u64> {
            let name = |i: u64| self.image.stack - 1024 + 8 * i;
            let names = [name(0), name(1), name(2), name(3), name(0)];
            let mut out = vec![];
            for (path, access, flags) in [
                (names[0], 0xc000_0000, 0),
                (names[1], 0xc001_0000, 0x0400_0000),
                (names[2], 0xc000_0000, 0),
                (names[3], 0xc000_0000, 0x4000_0000),
                (names[4], 4, 0),
            ] {
                let args = [path, access, 7, 0, 4, flags, 0];
                let h = self.call("kernel32.dll!CreateFileA", &args, false);
                assert!(h < 0x2000, "{h:x}");
                out.push(h);
            }
            let crt = |op| format!("api-ms-win-crt-stdio-l1-1-0.dll!{op}");
            let file = self.call(&crt("__acrt_iob_func"), &[1], false);
            let fd = self.call(&crt("_fileno"), &[file], false);
            // The third file also has a descriptor, and so a CRT stream.
            let both = self.call(&crt("_open_osfhandle"), &[out[2], 0x8000], false);
            for fd in [fd, both] {
                let twin = self.call(&crt("_dup"), &[fd], false);
                for fd in [fd, twin] {
                    let h = self.call(&crt("_get_osfhandle"), &[fd], false);
                    assert!(h < 0x2000, "{h:x}");
                    if !out.contains(&h) {
                        out.push(h);
                    }
                }
            }
            assert_eq!(out.len(), 8);
            out
        }

        fn memory(&self) -> Vec<u8> {
            let from = self.image.offset(self.image.stack - 480, 416).unwrap();
            self.image.mem[from..from + 416].to_vec()
        }
    }

    #[test]
    fn borrowed_handles_behave_as_in_the_dispatcher() {
        let mut machines = [Machine::new(), Machine::new()];
        let handles = machines.each_mut().map(Machine::open);
        assert_eq!(handles[0], handles[1]);
        let handles = &handles[0];
        let stack = machines[0].image.stack;
        let [data, count, block] = [stack - 352, stack - 224, stack - 208];
        let mut seed = 0x1357_9bdf_2468_ace1u64;
        let mut below = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) % n
        };
        let mut wrote = [0; 8];
        let (mut appended, mut last) = (0, 0);
        for step in 0..6000 {
            let i = below(8) as usize;
            let h = handles[i];
            let explicit = below(4) == 0 || i == 3 && below(8) != 0;
            for m in &mut machines {
                m.image
                    .put64(data + 8 * (step % 8), step * 0x0101_0101)
                    .unwrap();
                m.image.put64(count, 0x5555_5555_5555).unwrap();
                m.image.put64(m.image.teb + 0x68, 0).unwrap();
            }
            if explicit {
                // Writing at all ones appends.
                let offset = if below(4) == 0 { u64::MAX } else { below(300) };
                last = offset;
                let fields = [7, 7, offset, 0];
                for m in &mut machines {
                    for (at, value) in (block..).step_by(8).zip(fields) {
                        m.image.put64(at, value).unwrap();
                    }
                }
            }
            let size = if below(10) == 0 { 0 } else { below(64) };
            let ov = if explicit { block } else { 0 };
            let out = if explicit && below(2) == 0 { 0 } else { count };
            let (name, args) = match below(8) {
                0..4 => ("WriteFile", [h, data, size, out, ov]),
                4 | 5 => ("ReadFile", [h, data, size, out, ov]),
                6 => ("SetFilePointer", [h, below(300), 0, below(3), 0]),
                _ => ("GetFileSizeEx", [h, count, 0, 0, 0]),
            };
            let name = format!("kernel32.dll!{name}");
            let before = machines[0].native;
            let results = [(0, true), (1, false)]
                .map(|(m, fast): (usize, bool)| machines[m].call(&name, &args, fast));
            assert_eq!(results[0], results[1], "{step} {name} {i} {args:x?}");
            let end = explicit && size != 0 && machines[0].native != before;
            appended += usize::from(end && last == u64::MAX && name.ends_with("WriteFile"));
            wrote[i] += usize::from(name.ends_with("WriteFile") && results[0] == 1);
            assert_eq!(
                machines[0].memory(),
                machines[1].memory(),
                "{step} {name} {i}"
            );
            let error = |m: &Machine| m.image.read64(m.image.teb + 0x68).unwrap() as u32;
            assert_eq!(
                error(&machines[0]),
                error(&machines[1]),
                "{step} {name} {i}"
            );
        }
        assert!(appended > 50, "{appended}");
        assert!(wrote.iter().all(|&n| n > 50), "{wrote:?}");
        let [fast, _] = &machines;
        assert!(
            fast.native > 2 * fast.declined,
            "{} {}",
            fast.native,
            fast.declined
        );
        // The last handle of a file deleted on close still removes it.
        for m in &mut machines {
            let name = m.image.stack - 1024 + 8;
            assert_eq!(m.call("kernel32.dll!CloseHandle", &[handles[1]], true), 1);
            let found = m.call("kernel32.dll!GetFileAttributesA", &[name], false);
            assert_eq!(found as u32, u32::MAX);
        }
    }
}
