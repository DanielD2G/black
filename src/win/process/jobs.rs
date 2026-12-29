use super::*;

const JOB_BASE: u64 = 0x5c00_0000_0000;
const ACTIVE_LIMIT: u32 = 8;
const KILL_ON_CLOSE: u32 = 0x2000;

#[derive(Default)]
pub(in crate::win) struct Jobs {
    next: u64,
    objects: BTreeMap<u64, Job>,
    handles: BTreeMap<u64, (u64, u32)>,
}

#[derive(Default)]
struct Job {
    name: String,
    members: BTreeMap<u32, Option<Arc<Control>>>,
    flags: u32,
    limit: u32,
    total: u32,
    terminated: u32,
    completion: Option<files::completion::Association>,
}

impl Job {
    fn refresh(&mut self) {
        self.members.retain(|_, control| {
            control
                .as_ref()
                .is_none_or(|c| c.status.load(Ordering::Acquire) == RUNNING)
        });
    }

    fn stop(&mut self, code: u32) -> bool {
        let mut current = false;
        for control in self.members.values() {
            if let Some(control) = control {
                if control.stop(code).is_ok() {
                    self.terminated += 1;
                }
            } else {
                current = true;
            }
        }
        self.members.clear();
        current
    }
}

impl Jobs {
    pub(in crate::win) fn owns(&self, h: u64) -> bool {
        self.handles.contains_key(&h)
    }

    fn open(&mut self, name: String, access: u32, create: bool, img: &mut Image) -> Result<u64> {
        if self.handles.len() >= 4096 {
            return failed(img, 4, 0);
        }
        let found = self
            .objects
            .iter()
            .find_map(|(&id, j)| (!name.is_empty() && j.name == name).then_some(id));
        self.next += 4;
        let h = JOB_BASE + self.next;
        let id = if let Some(id) = found {
            if create {
                set_error(img, 183)?;
            }
            id
        } else if create {
            set_error(img, 0)?;
            self.objects.insert(
                h,
                Job {
                    name,
                    ..Default::default()
                },
            );
            h
        } else {
            return failed(img, 2, 0);
        };
        self.handles.insert(h, (id, access));
        Ok(h)
    }
}

fn dword(bytes: &mut [u8], offset: usize, n: u32) {
    bytes[offset..offset + 4].copy_from_slice(&n.to_le_bytes());
}

impl System {
    pub(in crate::win) fn job_api(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let create = op.starts_with("CreateJob");
        if create || op.starts_with("OpenJob") {
            if create && let Err(e) = inherit_flag(img, a) {
                return failed(img, e, 0);
            }
            let name = match read(img, if create { b } else { c }, op.ends_with('W')) {
                Ok(name) if name.len() <= 32767 => name,
                Ok(_) => return failed(img, 206, 0),
                Err(e) => return failed(img, e, 0),
            };
            return self
                .jobs
                .open(name, if create { u32::MAX } else { a as u32 }, create, img);
        }
        let self_pid = self.process_id();
        let testing = op == "IsProcessInJob";
        let handle = if testing { b } else { a };
        let process = if testing { a } else { b };
        if (testing || op == "AssignProcessToJobObject")
            && self
                .startup
                .process_handles
                .get(&process)
                .is_some_and(|rights| {
                    if testing {
                        rights & 0x1400 == 0
                    } else {
                        rights & 0x101 != 0x101
                    }
                })
        {
            return failed(img, 5, 0);
        }
        let process = self.startup.process_handle(process);
        let lookup = op == "QueryInformationJobObject";
        let (id, access) = if handle == 0 && (testing || lookup) {
            let pid = if testing && process != u64::MAX {
                match self.sync.child(process, false, QUERY) {
                    Ok(ch) => ch.pid,
                    Err(e) => return failed(img, e, 0),
                }
            } else {
                self_pid
            };
            let found = self.jobs.objects.iter_mut().find_map(|(&id, j)| {
                j.refresh();
                j.members.contains_key(&pid).then_some(id)
            });
            if testing {
                let Ok(p) = img.writable(c, 4) else {
                    return failed(img, 998, 0);
                };
                dword(&mut img.mem[p..p + 4], 0, found.is_some().into());
                return Ok(1);
            }
            let Some(id) = found else {
                return failed(img, 5, 0);
            };
            (id, u32::MAX)
        } else {
            let Some(&entry) = self.jobs.handles.get(&handle) else {
                return failed(img, 6, 0);
            };
            entry
        };
        let needed = match op {
            "CloseHandle" => 0,
            "AssignProcessToJobObject" => 1,
            "SetInformationJobObject" => 2,
            "TerminateJobObject" => 8,
            _ => 4,
        };
        if access & needed != needed {
            return failed(img, 5, 0);
        }
        let job = self.jobs.objects.get_mut(&id).unwrap();
        job.refresh();
        match op {
            "CloseHandle" | "TerminateJobObject" => {
                let close = op == "CloseHandle";
                if close {
                    self.jobs.handles.remove(&handle);
                    if self.jobs.handles.values().any(|&(key, _)| key == id) {
                        return Ok(1);
                    }
                }
                if !close || job.flags & KILL_ON_CLOSE != 0 {
                    let status = if close { 0 } else { b as u32 };
                    if job.stop(status) {
                        self.termination = Some(status);
                        return Err("guest job terminated".into());
                    }
                }
                if close && job.members.is_empty() {
                    self.jobs.objects.remove(&id);
                }
                Ok(1)
            }
            "AssignProcessToJobObject" | "IsProcessInJob" => {
                let (pid, control) = if process == u64::MAX {
                    (self_pid, None)
                } else {
                    let ch =
                        match self
                            .sync
                            .child(process, false, if testing { QUERY } else { 0x101 })
                        {
                            Ok(ch) => ch,
                            Err(e) => return failed(img, e, 0),
                        };
                    if !testing && ch.code().is_some() {
                        return failed(img, 5, 0);
                    }
                    (ch.pid, Some(ch.control.clone()))
                };
                if testing {
                    let Ok(p) = img.writable(c, 4) else {
                        return failed(img, 998, 0);
                    };
                    dword(
                        &mut img.mem[p..p + 4],
                        0,
                        job.members.contains_key(&pid).into(),
                    );
                } else {
                    if job.members.contains_key(&pid)
                        || (job.flags & ACTIVE_LIMIT != 0
                            && job.members.len() >= job.limit as usize)
                    {
                        return failed(img, 5, 0);
                    }
                    if let Some(port) = &job.completion {
                        self.sync.wake |= port.job_started(pid);
                    }
                    job.members.insert(pid, control);
                    job.total = job.total.saturating_add(1);
                }
                Ok(1)
            }
            "SetInformationJobObject" | "QueryInformationJobObject" => {
                let class = b as u32;
                let capacity = d as u32 as usize;
                let word = crate::wow::word() as usize;
                // Behind the flags and the two sizes of the working set.
                let active = 16 + 3 * word;
                let size = match class {
                    1 if lookup => 48,
                    2 => 32 + 4 * word,
                    7 if !lookup => 2 * word,
                    3 if lookup => 8 + word * job.members.len(),
                    9 => 80 + 8 * word,
                    _ => return failed(img, 87, 0),
                };
                if !lookup {
                    if capacity != size {
                        return failed(img, 24, 0);
                    }
                    let Ok(p) = img.offset(c, size) else {
                        return failed(img, 998, 0);
                    };
                    if class == 7 {
                        if job.completion.is_some() {
                            return failed(img, 87, 0);
                        }
                        let field = |i: usize| {
                            let mut value = [0; 8];
                            value[..word].copy_from_slice(&img.mem[p + i * word..][..word]);
                            u64::from_le_bytes(value)
                        };
                        let Some(port) = self.files.job_port(field(1), field(0)) else {
                            return failed(img, 6, 0);
                        };
                        for &pid in job.members.keys() {
                            self.sync.wake |= port.job_started(pid);
                        }
                        job.completion = Some(port);
                        return Ok(1);
                    }
                    let flags = u32::from_le_bytes(img.mem[p + 16..p + 20].try_into().unwrap());
                    let at = p + active;
                    let limit = u32::from_le_bytes(img.mem[at..at + 4].try_into().unwrap());
                    if flags & !(KILL_ON_CLOSE | ACTIVE_LIMIT) != 0 {
                        return failed(img, 50, 0);
                    }
                    if flags & ACTIVE_LIMIT != 0 && limit == 0 {
                        return failed(img, 87, 0);
                    }
                    job.flags = flags;
                    job.limit = limit;
                    return Ok(1);
                }
                let out = img.read64(cpu.gpr[4] + 40)?;
                if out != 0 {
                    let Ok(p) = img.writable(out, 4) else {
                        return failed(img, 998, 0);
                    };
                    dword(&mut img.mem[p..p + 4], 0, size as u32);
                }
                if capacity < size && (class != 3 || capacity < 8) {
                    return failed(img, 24, 0);
                }
                let Ok(p) = img.writable(c, size.min(capacity)) else {
                    return failed(img, 998, 0);
                };
                let data = &mut img.mem[p..p + size.min(capacity)];
                data.fill(0);
                match class {
                    1 => {
                        dword(data, 36, job.total);
                        dword(data, 40, job.members.len() as u32);
                        dword(data, 44, job.terminated);
                    }
                    3 => {
                        let count = ((capacity - 8) / word).min(job.members.len());
                        dword(data, 0, job.members.len() as u32);
                        dword(data, 4, count as u32);
                        for (i, &pid) in job.members.keys().take(count).enumerate() {
                            dword(data, 8 + word * i, pid);
                        }
                        if capacity < size {
                            return failed(img, 234, 0);
                        }
                    }
                    _ => {
                        dword(data, 16, job.flags);
                        dword(data, active, job.limit);
                    }
                }
                Ok(1)
            }
            _ => unreachable!(),
        }
    }
}
