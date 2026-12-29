use super::*;

const INFO_SIZE: usize = 112;
const KEEP_PROCESS: u32 = 0x40;
const NO_ASYNC: u32 = 0x100;
const NO_UI: u32 = 0x400;
const UNICODE_INFO: u32 = 0x4000;
const NO_CONSOLE: u32 = 0x8000;
const NO_ASSOCIATION: u32 = 1155;

struct Request {
    info: Option<usize>,
    mask: u32,
    verb: u64,
    file: u64,
    parameters: u64,
    directory: u64,
}

impl Request {
    fn parse(img: &Image, cpu: &Cpu, extended: bool) -> Win<Self> {
        if !extended {
            return Ok(Self {
                info: None,
                mask: 0,
                verb: cpu.gpr[2],
                file: cpu.gpr[8],
                parameters: cpu.gpr[9],
                directory: img
                    .read64(cpu.gpr[4].checked_add(40).ok_or(998u32)?)
                    .map_err(|_| 998u32)?,
            });
        }
        let ptr = cpu.gpr[1];
        if ptr == 0 {
            return Err(INVALID);
        }
        let p = img.offset(ptr, 4).map_err(|_| 998u32)?;
        if img.mem[p..p + 4] != (INFO_SIZE as u32).to_le_bytes() {
            return Err(INVALID);
        }
        let offset = img.writable(ptr, INFO_SIZE).map_err(|_| 998u32)?;
        let field = |at: usize| {
            u64::from_le_bytes(img.mem[offset + at..offset + at + 8].try_into().unwrap())
        };
        Ok(Self {
            info: Some(offset),
            mask: u32::from_le_bytes(img.mem[offset + 4..offset + 8].try_into().unwrap()),
            verb: field(16),
            file: field(24),
            parameters: field(32),
            directory: field(40),
        })
    }
}

pub(super) fn shell_path(base: &str, name: &str) -> Win<String> {
    let sep = ['\\', '/'];
    let raw = name.strip_prefix("c:").or_else(|| name.strip_prefix("C:"));
    let tail = raw.unwrap_or(name);
    if raw.is_some() && !tail.starts_with(sep)
        || name.starts_with('/')
        || tail
            .strip_prefix(sep)
            .is_some_and(|rest| rest.starts_with(sep))
        || tail.contains([':', '"', '?', '*', '|', '<', '>'])
        || tail.chars().any(char::is_control)
    {
        return Err(ACCESS_DENIED);
    }
    let mut depth = if tail.starts_with(sep) {
        0
    } else {
        base[3..]
            .split('\\')
            .filter(|part| !part.is_empty())
            .count()
    };
    for part in tail.split(sep) {
        match part {
            "" | "." => (),
            ".." => depth = depth.checked_sub(1).ok_or(ACCESS_DENIED)?,
            _ if part.ends_with([' ', '.']) => return Err(ACCESS_DENIED),
            _ => depth += 1,
        }
    }
    let full = paths::full(base, name).map_err(|_| 123u32)?;
    // ProgramData may be backed by a different mount.
    if full[3..]
        .split('\\')
        .next()
        .is_some_and(|part| part.eq_ignore_ascii_case("ProgramData"))
    {
        return Err(ACCESS_DENIED);
    }
    Ok(full)
}

fn shell_error(code: u32) -> u64 {
    match code {
        2 | 3 | 5 | 8 => code.into(),
        267 => 3,
        NO_ASSOCIATION => 31,
        _ => 11,
    }
}

impl System {
    fn shell_child(&mut self, img: &Image, request: &Request, wide: bool) -> Start<u64> {
        if request.mask & !(KEEP_PROCESS | NO_ASYNC | NO_UI | UNICODE_INFO | NO_CONSOLE) != 0 {
            return Err(UNSUPPORTED.into());
        }
        let verb = read(img, request.verb, wide)?;
        if !verb.is_empty() && !verb.eq_ignore_ascii_case("open") {
            return Err(NO_ASSOCIATION.into());
        }
        let file = read(img, request.file, wide)?;
        let file = file
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(&file);
        if file.is_empty() {
            return Err(2.into());
        }
        let leaf = file.rsplit(['\\', '/']).next().unwrap_or_default();
        if !leaf
            .rsplit_once('.')
            .is_some_and(|(stem, ext)| !stem.is_empty() && ext.eq_ignore_ascii_case("exe"))
        {
            return Err(NO_ASSOCIATION.into());
        }
        let parameters = read(img, request.parameters, wide)?;
        let dir = read(img, request.directory, wide)?;
        let cwd = shell_path(self.files.directory(), &dir)?;
        let display = shell_path(&cwd, file)?;
        if cwd != r"C:\" && !dir.is_empty() {
            let mount = self.files.mount.as_mut().ok_or(2u32)?;
            if !mount
                .open(&paths::key(cwd.clone()))
                .is_ok_and(|entry| entry.directory)
            {
                return Err(267.into());
            }
        }
        let mut line = format!("\"{display}\"");
        if !parameters.is_empty() {
            line.push(' ');
            line.push_str(&parameters);
        }
        if line.len() > 4095 {
            return Err(206.into());
        }
        let (mount, entry) = self.child_exe(&display, false)?;
        let environment = self.child_environment(img, 0, true).map_err(|_| INVALID)?;
        let (handles, _, _) = self.launch_child(
            mount,
            entry,
            cwd,
            line,
            environment,
            false,
            [false; 2],
            false,
        )?;
        Ok(self.shell_handles(handles, request.mask))
    }

    fn shell_handles(&mut self, [process, thread]: [u64; 2], mask: u32) -> u64 {
        self.sync.close(thread);
        if mask & KEEP_PROCESS == 0 {
            self.sync.close(process);
            return 0;
        }
        process
    }

    pub(in crate::win) fn shell_execute(
        &mut self,
        img: &mut Image,
        cpu: &Cpu,
        op: &str,
    ) -> Result<u64> {
        let extended = op.starts_with("ShellExecuteEx");
        let request = match Request::parse(img, cpu, extended) {
            Ok(request) => request,
            Err(code) => return failed(img, code, if extended { 0 } else { shell_error(code) }),
        };
        let result = self.shell_child(img, &request, op.ends_with('W'));
        let (instance, process) = match result {
            Ok(process) => (33u64, process),
            Err(ref refused) => {
                refused.tell(&read(img, request.file, op.ends_with('W')).unwrap_or_default());
                set_error(img, refused.0)?;
                (shell_error(refused.0), 0)
            }
        };
        if let Some(offset) = request.info {
            let info = &mut img.mem[offset..offset + INFO_SIZE];
            info[56..64].copy_from_slice(&instance.to_le_bytes());
            info[104..112].copy_from_slice(&process.to_le_bytes());
            Ok(u64::from(result.is_ok()))
        } else {
            Ok(instance)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_files_resolve_once_from_the_requested_directory() {
        let cwd = shell_path(r"C:\Ship", r"..\Content").unwrap();
        assert_eq!(
            shell_path(&cwd, "Other app.exe").unwrap(),
            r"C:\Content\Other app.exe"
        );
        assert_eq!(
            shell_path(&cwd, r"../Ship/Child app.exe").unwrap(),
            r"C:\Ship\Child app.exe"
        );
        assert_eq!(shell_path(&cwd, r"c:\Main.exe").unwrap(), r"C:\Main.exe");
        assert_eq!(shell_path(&cwd, r"\Main.exe").unwrap(), r"C:\Main.exe");
    }

    #[test]
    fn rejects_non_local_ambiguous_and_alternate_mount_paths() {
        for name in [
            "https://example.invalid/file.exe",
            r"\\server\dir\file.exe",
            r"\\?\C:\file.exe",
            r"\\.\C:\file.exe",
            r"C:file.exe",
            r"D:\file.exe",
            r"file.exe:stream.exe",
            r"../../Ship/Child app.exe",
            r"c:/../file.exe",
            r"/tmp/file.exe",
            r"folder./file.exe",
            r"folder /file.exe",
            r#"file.exe" "other.exe"#,
            "file\tname.exe",
            r"C:\ProgramData\app.exe",
            r"..\pROGRAMdATA\app.exe",
            r"C:\dir\..\programdata\app.exe",
        ] {
            assert_eq!(shell_path(r"C:\Ship", name), Err(ACCESS_DENIED), "{name}");
        }
    }

    #[test]
    fn validates_guest_info_before_writing_or_reading_strings() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let mut cpu = Cpu::default();
        let ptr = img.stack - 256;
        cpu.gpr[1] = ptr;
        img.put64(ptr, 111).unwrap();
        img.put64(ptr + 24, u64::MAX).unwrap();
        img.put64(ptr + 104, 17).unwrap();
        assert_eq!(
            sys.shell_execute(&mut img, &cpu, "ShellExecuteExA")
                .unwrap(),
            0
        );
        assert_eq!(img.read64(img.teb + 0x68).unwrap() as u32, INVALID);
        assert_eq!(img.read64(ptr + 104).unwrap(), 17);
        img.put64(ptr, 112 | ((KEEP_PROCESS as u64) << 32)).unwrap();
        assert_eq!(
            sys.shell_execute(&mut img, &cpu, "ShellExecuteExW")
                .unwrap(),
            0
        );
        assert_eq!(img.read64(img.teb + 0x68).unwrap() as u32, 998);
        assert_eq!(img.read64(ptr + 104).unwrap(), 0);
        assert!(img.read64(ptr + 56).unwrap() <= 32);
        cpu.gpr[1] = u64::MAX;
        assert_eq!(
            sys.shell_execute(&mut img, &cpu, "ShellExecuteExW")
                .unwrap(),
            0
        );
        cpu.gpr[4] = u64::MAX;
        assert!(sys.shell_execute(&mut img, &cpu, "ShellExecuteA").unwrap() <= 32);
    }

    #[test]
    fn always_closes_the_thread_and_transfers_only_requested_process_handles() {
        let img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        for keep in [true, false] {
            let child = Rc::new(Child {
                pid: 501,
                tid: 502,
                control: Arc::new(Control {
                    status: AtomicU64::new(RUNNING),
                    paused: Mutex::new(0),
                    wake: Condvar::new(),
                }),
            });
            let handles = sys.sync.child_handles(child.clone(), [false; 2]).unwrap();
            let out = sys.shell_handles(handles, if keep { KEEP_PROCESS } else { 0 });
            assert_eq!(out, if keep { handles[0] } else { 0 });
            assert!(!sys.sync.child_thread(handles[1]));
            assert_eq!(sys.sync.child(handles[0], false, QUERY).is_ok(), keep);
            if keep {
                sys.sync.close(out);
            }
            assert_eq!(Rc::strong_count(&child), 1);
            assert_eq!(child.code(), None);
        }
    }
}
