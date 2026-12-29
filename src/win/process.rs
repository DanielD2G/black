pub(super) mod jobs;
mod shell;

use super::*;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};

const RUNNING: u64 = u64::MAX;
const STOP: u64 = 1 << 32;
const QUERY: u32 = 0x1000;
const SUSPENDED: u32 = 4;
const UNICODE: u32 = 0x400;
const ACCESS_DENIED: u32 = 5;
const INVALID: u32 = 87;
const UNSUPPORTED: u32 = 50;
const BAD_IMAGE: u32 = 193;
const MAX_CHILDREN: usize = 8;

type Win<T> = std::result::Result<T, u32>;
type Start<T> = std::result::Result<T, Refused>;
static NEXT: AtomicU32 = AtomicU32::new(0x4000_0000);
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

/// Why a program did not start: the error that its parent reads, and the cause if there is more to say.
struct Refused(u32, String);

impl From<u32> for Refused {
    fn from(code: u32) -> Self {
        Self(code, String::new())
    }
}

impl Refused {
    /// Most programs go on without their child and say nothing.
    #[cold]
    fn tell(&self, name: &str) {
        let name = name.replace(char::is_control, " ");
        let Self(code, cause) = self;
        let colon = if cause.is_empty() { "" } else { ": " };
        imports::note(&format!("child failed {name} code={code}{colon}{cause}"));
    }
}

struct Slot;
impl Slot {
    fn acquire() -> Win<Self> {
        ACTIVE
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |x| {
                (x < MAX_CHILDREN).then_some(x + 1)
            })
            .map(|_| Self)
            .map_err(|_| 164)
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::Relaxed);
    }
}

struct Control {
    status: AtomicU64,
    paused: Mutex<u32>,
    wake: Condvar,
}
impl Control {
    fn stop(&self, code: u32) -> Win<()> {
        let _lock = self.paused.lock().unwrap();
        self.status
            .compare_exchange(
                RUNNING,
                STOP | u64::from(code),
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .map_err(|_| ACCESS_DENIED)?;
        self.wake.notify_all();
        Ok(())
    }

    fn check(&self) -> Option<u32> {
        let mut paused = self.paused.lock().unwrap();
        while *paused != 0 && self.status.load(Ordering::Acquire) == RUNNING {
            paused = self.wake.wait(paused).unwrap();
        }
        let value = self.status.load(Ordering::Acquire);
        (value != RUNNING).then_some(value as u32)
    }

    fn finish(&self, code: u32) {
        let _ = self
            .status
            .try_update(Ordering::Release, Ordering::Relaxed, |state| {
                Some(if state == RUNNING {
                    u64::from(code)
                } else {
                    state & u64::from(u32::MAX)
                })
            });
    }
}

pub(super) struct Identity {
    pid: u32,
    tid: u32,
    depth: u8,
    control: Arc<Control>,
}
pub(super) struct Child {
    pid: u32,
    pub(super) tid: u32,
    control: Arc<Control>,
}
impl Child {
    pub(super) fn code(&self) -> Option<u32> {
        u32::try_from(self.control.status.load(Ordering::Acquire)).ok()
    }
    fn suspend(&self, suspend: bool) -> Win<u64> {
        let mut count = self.control.paused.lock().unwrap();
        if self.control.status.load(Ordering::Acquire) != RUNNING {
            return Err(ACCESS_DENIED);
        }
        let old = *count;
        if suspend {
            if old >= 127 {
                return Err(156);
            }
            *count += 1;
        } else if old != 0 {
            *count -= 1;
            if *count == 0 {
                self.control.wake.notify_one();
            }
        }
        Ok(u64::from(old))
    }
}
impl Drop for Child {
    fn drop(&mut self) {
        if *self.control.paused.lock().unwrap() != 0 {
            let _ = self.control.stop(0xc000013a);
        }
    }
}

struct Launch {
    mount: content::Mount,
    saves: Option<Arc<files::saves::Link>>,
    file: content::Entry,
    cwd: String,
    command: String,
    environment: BTreeMap<String, environment::Value>,
    avx: bool,
    identity: Identity,
    handles: Vec<sync::Inherited>,
}

/// The program in a file, if it can run next to the one that starts it.
fn program(bytes: &[u8]) -> Result<Image> {
    let executable = bytes
        .get(60..64)
        .and_then(|p| bytes.get(u32::from_le_bytes(p.try_into().unwrap()) as usize..))
        .and_then(|h| h.get(22..24))
        .is_some_and(|w| u16::from_le_bytes(w.try_into().unwrap()) & 0x2002 == 2);
    if !executable {
        return Err("not a program".into());
    }
    // The mode belongs to the whole process, where another program is running.
    if crate::pe::Header::read(bytes)?.narrow != crate::wow::enabled() {
        return Err("its parent has another width".into());
    }
    if std::env::var_os("BLACK_CHILDREN").is_some_and(|s| s == "0") {
        return Err("BLACK_CHILDREN is 0".into());
    }
    Image::parse(bytes)
}

impl Launch {
    fn run(self, ready: mpsc::SyncSender<Start<()>>) -> u32 {
        let mut bytes = vec![0u8; self.file.size];
        if let Err(e) = self.file.read(0, &mut bytes) {
            let _ = ready.send(Err(Refused(30, e.to_string())));
            return 0xc0000006;
        }
        let image = match program(&bytes) {
            Ok(image) => image,
            Err(cause) => {
                let _ = ready.send(Err(Refused(BAD_IMAGE, cause)));
                return 0xc000007b;
            }
        };
        let name = self.mount.display.clone();
        let mut vm = crate::vm::Vm::new(image);
        vm.avx = self.avx;
        vm.source = Some(&bytes);
        let setup = vm.prepare_child(|sys, image| {
            image.put64(image.teb + 0x40, u64::from(self.identity.pid))?;
            image.put64(image.teb + 0x48, u64::from(self.identity.tid))?;
            sys.windows.child_ids = Some((self.identity.pid, self.identity.tid));
            sys.files.mount = Some(self.mount);
            if let Some(link) = self.saves {
                sys.index_saves(link).map_err(|e| format!("saves: {e}"))?;
            }
            sys.sync.import_handles(self.handles);
            sys.files.set_directory(self.cwd);
            sys.launch.command(self.command);
            sys.environment = self.environment;
            sys.child = Some(Box::new(self.identity));
            sys.init_process_params(image)
        });
        if let Err(cause) = setup {
            let _ = ready.send(Err(Refused(INVALID, cause)));
            return 0xc000000d;
        }
        if ready.send(Ok(())).is_err() {
            return 0xc000013a;
        }
        vm.run().map_or_else(
            |cause| {
                let code = if cause.starts_with("unsupported") {
                    0xc0000002
                } else {
                    0xc0000005
                };
                imports::note(&format!("child failed {name} exit={code:#x}: {cause}"));
                code
            },
            |code| code as u32,
        )
    }
}

pub(super) fn inherit_flag(img: &Image, ptr: u64) -> Win<bool> {
    if ptr == 0 {
        return Ok(false);
    }
    let p = img.offset(ptr, 24).map_err(|_| 998u32)?;
    if img.mem[p + 8..p + 16] != [0; 8] {
        return Err(UNSUPPORTED);
    }
    Ok(img.mem[p + 16..p + 20] != [0; 4])
}

fn read(img: &Image, ptr: u64, wide: bool) -> Win<String> {
    if ptr == 0 {
        Ok(String::new())
    } else {
        let value = string(img, ptr, wide).map_err(|_| 998u32)?;
        let bytes = (paths::units(&value, wide) + 1) * (1 + usize::from(wide));
        img.offset(ptr, bytes).map_err(|_| 998u32)?;
        Ok(value)
    }
}

fn first(line: &str) -> Win<&str> {
    let line = line.trim_start_matches([' ', '\t']);
    if let Some(s) = line.strip_prefix('"') {
        return s.split_once('"').map(|(name, _)| name).ok_or(2);
    }
    Ok(line.split([' ', '\t']).next().unwrap_or_default())
}

fn failed(img: &mut Image, code: u32, result: u64) -> Result<u64> {
    set_error(img, code)?;
    Ok(result)
}

impl System {
    pub(crate) fn process_id(&self) -> u32 {
        self.child.as_ref().map_or_else(std::process::id, |c| c.pid)
    }
    pub(crate) fn visible_thread_id(&self, tid: u32) -> u32 {
        if tid == 1
            && let Some(c) = &self.child
        {
            c.tid
        } else {
            tid
        }
    }
    pub(crate) fn is_child(&self) -> bool {
        self.child.is_some()
    }

    pub(crate) fn child_checkpoint(&mut self) -> Result<()> {
        if let Some(c) = &self.child
            && let Some(code) = c.control.check()
        {
            self.termination = Some(code);
            return Err("child process terminated".into());
        }
        Ok(())
    }

    pub(crate) fn suspend_child(&self, img: &mut Image, thread: u64, suspend: bool) -> Result<u64> {
        match self
            .sync
            .child(thread, true, sync::SUSPEND)
            .and_then(|c| c.suspend(suspend))
        {
            Ok(v) => Ok(v),
            Err(code) => failed(img, code, u32::MAX.into()),
        }
    }

    pub(super) fn process_query(&self, img: &mut Image, op: &str, h: u64, arg: u64) -> Result<u64> {
        let thread = op == "GetProcessIdOfThread";
        if (h == u64::MAX && !thread) || (h == u64::MAX - 1 && thread) {
            if op == "GetExitCodeProcess" {
                return exit_code(img, arg, 259);
            }
            return Ok(self.process_id().into());
        }
        let child = match self.sync.child(
            h,
            thread,
            if thread {
                sync::QUERY_INFO
            } else if op == "TerminateProcess" {
                1
            } else {
                QUERY
            },
        ) {
            Ok(child) => child,
            Err(code) => return failed(img, code, 0),
        };
        match op {
            "GetExitCodeProcess" => exit_code(img, arg, child.code().unwrap_or(259)),
            "TerminateProcess" => match child.control.stop(arg as u32) {
                Ok(()) => Ok(1),
                Err(code) => failed(img, code, 0),
            },
            _ => Ok(child.pid.into()),
        }
    }

    fn child_exe(&mut self, name: &str, search: bool) -> Win<(content::Mount, content::Entry)> {
        if name.is_empty() || name.contains(['"', '\t', '\n', '\r']) {
            return Err(2);
        }
        let mut file = name.to_string();
        if search
            && !name
                .rsplit(['\\', '/'])
                .next()
                .unwrap_or_default()
                .contains('.')
        {
            file.push_str(".exe");
        }
        let cwd = self.files.directory().to_string();
        let mount = self.files.mount.as_mut().ok_or(2u32)?;
        let app = &mount.display[..mount.display.rfind('\\').unwrap_or(3).max(3)];
        let mut dirs = Vec::with_capacity(2);
        if search && !file.contains(['\\', '/', ':']) && !app.eq_ignore_ascii_case(&cwd) {
            dirs.push(app.to_string());
        }
        dirs.push(cwd);
        for dir in dirs {
            let display = shell::shell_path(&dir, &file)?;
            let entry = match mount.open(&paths::key(display.clone())) {
                Ok(entry) => entry,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return Err(ACCESS_DENIED),
            };
            if entry.directory {
                return Err(ACCESS_DENIED);
            }
            if !(64..=128 << 20).contains(&entry.size) {
                return Err(BAD_IMAGE);
            }
            let child = mount.child(display).map_err(|_| 4u32)?;
            return Ok((child, entry));
        }
        Err(2)
    }

    fn start_process(
        &mut self,
        img: &Image,
        cpu: &Cpu,
        wide: bool,
        args: [u64; 6],
    ) -> Start<([u64; 2], u32, u32)> {
        let [inherit, flags, env, cwd, startup, _] = args;
        let flags = flags as u32;
        if flags & !(SUSPENDED | UNICODE | 0x0800_0000 | 0x10 | 0x200 | 8 | 0x20 | 0x4000000) != 0
            || flags & 0x18 == 0x18
        {
            return Err(UNSUPPORTED.into());
        }
        if startup == 0 {
            return Err(INVALID.into());
        }
        let si = img.offset(startup, 104).map_err(|_| 998u32)?;
        let startup_flags = u32::from_le_bytes(img.mem[si + 60..si + 64].try_into().unwrap());
        if startup_flags & 0x100 != 0 {
            return Err(UNSUPPORTED.into());
        }
        let attributes = [
            inherit_flag(img, cpu.gpr[8])?,
            inherit_flag(img, cpu.gpr[9])?,
        ];
        let app = read(img, cpu.gpr[1], wide)?;
        let mut line = read(img, cpu.gpr[2], wide)?;
        if app.is_empty() && line.is_empty() {
            return Err(INVALID.into());
        }
        let name = if cpu.gpr[1] == 0 { first(&line)? } else { &app };
        let (mount, file) = self.child_exe(name, cpu.gpr[1] == 0)?;
        if line.is_empty() {
            line = format!("\"{app}\"");
        }
        if line.len() > 4095 {
            return Err(206.into());
        }
        let cwd = if cwd == 0 {
            self.files.directory().to_string()
        } else {
            let dir =
                paths::full(self.files.directory(), &read(img, cwd, wide)?).map_err(|_| 267u32)?;
            if dir != r"C:\" && !self.has_directory(&paths::key(dir.clone())) {
                return Err(267.into());
            }
            dir
        };
        let environment = self
            .child_environment(img, env, flags & UNICODE != 0)
            .map_err(|_| INVALID)?;
        self.launch_child(
            mount,
            file,
            cwd,
            line,
            environment,
            flags & SUSPENDED != 0,
            attributes,
            inherit as u32 != 0,
        )
    }
    #[allow(clippy::too_many_arguments)]
    fn launch_child(
        &mut self,
        mount: content::Mount,
        file: content::Entry,
        cwd: String,
        command: String,
        environment: BTreeMap<String, environment::Value>,
        suspended: bool,
        attributes: [bool; 2],
        inherit: bool,
    ) -> Start<([u64; 2], u32, u32)> {
        let depth = self.child.as_ref().map_or(1, |x| x.depth + 1);
        if depth > 4 {
            return Err(164.into());
        }
        let slot = Slot::acquire()?;
        let pid = NEXT.fetch_add(8, Ordering::Relaxed);
        let tid = pid + 4;
        let control = Arc::new(Control {
            status: AtomicU64::new(RUNNING),
            paused: Mutex::new(u32::from(suspended)),
            wake: Condvar::new(),
        });
        let child = Rc::new(Child {
            pid,
            tid,
            control: control.clone(),
        });
        let input = if inherit {
            self.sync.inherit()?
        } else {
            Vec::new()
        };
        let handles = self.sync.child_handles(child, attributes).ok_or(4u32)?;
        let identity = Identity {
            pid,
            tid,
            depth,
            control: control.clone(),
        };
        let launch = Launch {
            mount,
            file,
            cwd,
            command,
            environment,
            avx: self.process_avx,
            saves: self.files.save_link(),
            identity,
            handles: input,
        };
        let (tx, rx) = mpsc::sync_channel(0);
        let thread = std::thread::Builder::new()
            .name("black-pe".into())
            .stack_size(4 << 20)
            .spawn(move || {
                let _slot = slot;
                let code = std::panic::catch_unwind(move || launch.run(tx)).unwrap_or(0xc0000005);
                control.finish(code);
            });
        let result = match thread {
            Ok(_) => rx
                .recv()
                .unwrap_or_else(|_| Err(Refused(BAD_IMAGE, "Black panicked".into()))),
            Err(e) => Err(Refused(8, e.to_string())),
        };
        if let Err(refused) = result {
            for h in handles {
                self.sync.close(h);
            }
            return Err(refused);
        }
        Ok((handles, pid, tid))
    }

    pub(super) fn create_process(&mut self, img: &mut Image, cpu: &Cpu, wide: bool) -> Result<u64> {
        let mut args = [0u64; 6];
        for (i, arg) in args.iter_mut().enumerate() {
            *arg = img.read64(cpu.gpr[4].wrapping_add(40 + i as u64 * 8))?;
        }
        let Ok(p) = img.writable(args[5], 24) else {
            return failed(img, 998, 0);
        };
        match self.start_process(img, cpu, wide, args) {
            Ok(([process, thread], pid, tid)) => {
                let out = &mut img.mem[p..p + 24];
                out[..8].copy_from_slice(&process.to_le_bytes());
                out[8..16].copy_from_slice(&thread.to_le_bytes());
                out[16..20].copy_from_slice(&pid.to_le_bytes());
                out[20..24].copy_from_slice(&tid.to_le_bytes());
                Ok(1)
            }
            Err(refused) => {
                let [app, line] = [1, 2].map(|r| read(img, cpu.gpr[r], wide).unwrap_or_default());
                let name = if app.is_empty() {
                    first(&line).unwrap_or(&line)
                } else {
                    &app
                };
                refused.tell(name);
                img.mem[p..p + 24].fill(0);
                failed(img, refused.0, 0)
            }
        }
    }
}
fn exit_code(img: &mut Image, ptr: u64, code: u32) -> Result<u64> {
    let Ok(p) = img.writable(ptr, 4) else {
        return failed(img, 998, 0);
    };
    img.mem[p..p + 4].copy_from_slice(&code.to_le_bytes());
    Ok(1)
}
