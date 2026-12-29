use super::*;
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct Pipes(BTreeMap<u64, Pipe>);
struct Pipe {
    queues: [VecDeque<u8>; 2],
    path: Option<String>,
    access: u32,
    ends: [Option<u32>; 2],
}
pub(super) fn owns(h: u64) -> bool {
    (0x4000..0x4200).contains(&h)
}

fn write(img: &mut Image, p: u64, n: u32) -> Result<()> {
    if p != 0 {
        let i = img.writable(p, 4)?;
        img.mem[i..i + 4].copy_from_slice(&n.to_le_bytes());
    }
    Ok(())
}

fn fail(img: &mut Image, error: u32) -> Result<u64> {
    set_error(img, error)?;
    Ok(0)
}

impl Pipes {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub(super) fn call(&mut self, name: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if matches!(name, "WaitNamedPipeW" | "WaitNamedPipeA") {
            let path = string(img, a, name.ends_with('W'))?.to_ascii_lowercase();
            let mut code = 2;
            for pipe in self
                .0
                .values()
                .filter(|pipe| pipe.path.as_ref() == Some(&path))
            {
                if pipe.ends[0].is_some() && pipe.ends[1].is_none() {
                    return Ok(1);
                }
                code = 121;
            }
            return fail(img, code);
        }
        if matches!(name, "CreateNamedPipeW" | "CreateNamedPipeA") {
            let path = string(img, a, name.ends_with('W'))?.to_ascii_lowercase();
            if !path.starts_with(r"\\.\pipe\")
                || path.len() <= 9
                || b & 3 == 0
                || d as u32 == 0
                || d as u32 > 255
            {
                set_error(img, 87)?;
                return Ok(u64::MAX);
            }
            let count = self
                .0
                .values()
                .filter(|q| q.path.as_deref() == Some(&path))
                .count();
            if (count != 0 && b & 0x80000 != 0) || count >= d as u32 as usize {
                set_error(img, 5)?;
                return Ok(u64::MAX);
            }
            let Some(key) = (0x4000..0x4200)
                .step_by(2)
                .find(|h| !self.0.contains_key(h))
            else {
                set_error(img, 4)?;
                return Ok(u64::MAX);
            };
            let sa = img.read64(cpu.gpr[4] + 64)?;
            let inherit = if sa == 0 {
                0
            } else {
                let p = img.offset(sa, 24)?;
                u32::from(img.mem[p + 16..p + 20] != [0; 4])
            };
            self.0.insert(
                key,
                Pipe {
                    queues: Default::default(),
                    path: Some(path),
                    access: b as u32 & 3,
                    ends: [Some(inherit), None],
                },
            );
            return Ok(key);
        }
        if name == "CreateFileW" || name == "CreateFileA" {
            let path = string(img, a, name.ends_with('W'))?.to_ascii_lowercase();
            let mut error = 2;
            for (&key, pipe) in self.0.iter_mut() {
                if pipe.path.as_deref() != Some(&path) || pipe.ends[0].is_none() {
                    continue;
                }
                if pipe.ends[1].is_some() {
                    error = 231;
                    continue;
                }
                if (b & 0x80000000 != 0 && pipe.access & 2 == 0)
                    || (b & 0x40000000 != 0 && pipe.access & 1 == 0)
                {
                    error = 5;
                    break;
                }
                pipe.ends[1] = Some(0);
                return Ok(key + 1);
            }
            set_error(img, error)?;
            return Ok(u64::MAX);
        }
        if name == "CreatePipe" {
            let Some(key) = (0x4000..0x4200)
                .step_by(2)
                .find(|h| !self.0.contains_key(h))
            else {
                return fail(img, 4);
            };
            let inherit = if c == 0 {
                0
            } else {
                let p = img.offset(c, 24)?;
                u32::from(img.mem[p + 16..p + 20] != [0; 4])
            };
            img.put64(a, key)?;
            img.put64(b, key + 1)?;
            self.0.insert(
                key,
                Pipe {
                    queues: Default::default(),
                    path: None,
                    access: 1,
                    ends: [Some(inherit); 2],
                },
            );
            return Ok(1);
        }
        let key = a & !1;
        let end = (a & 1) as usize;
        let Some(q) = self.0.get_mut(&key) else {
            return fail(img, 6);
        };
        let Some(flags) = q.ends[end] else {
            return fail(img, 6);
        };
        match name {
            "GetFileType" => return Ok(3),
            "SetNamedPipeHandleState" => {
                if b != 0 {
                    let p = img.offset(b, 4)?;
                    let mode = u32::from_le_bytes(img.mem[p..p + 4].try_into().unwrap());
                    if mode != 0 {
                        return fail(img, 87);
                    }
                }
                if c != 0 || d != 0 {
                    return fail(img, 87);
                }
            }
            // These handles support byte streams only. A transaction requires
            // a message pipe in message read mode.
            "TransactNamedPipe" => return fail(img, 230),
            "GetHandleInformation" => write(img, b, flags)?,
            "SetHandleInformation" => {
                let mask = b as u32 & 3;
                q.ends[end] = Some((flags & !mask) | (c as u32 & mask));
            }
            "CloseHandle" => {
                if flags & 2 != 0 {
                    return fail(img, 5);
                }
                q.ends[end] = None;
                if q.ends[1 - end].is_none() {
                    self.0.remove(&key);
                }
            }
            "WriteFile" if q.access & (2 >> end) != 0 => {
                let queue = &mut q.queues[1 - end];
                write(img, d, 0)?;
                if q.ends[1 - end].is_none() {
                    return fail(img, 109);
                }
                let n = c as u32 as usize;
                if n + queue.len() > 1 << 20 {
                    return fail(img, 8);
                }
                if n > 0 {
                    let p = img.offset(b, n)?;
                    queue.extend(&img.mem[p..p + n]);
                }
                write(img, d, n as u32)?;
            }
            "ReadFile" | "PeekNamedPipe" if q.access & (1 << end) != 0 => {
                let queue = &mut q.queues[end];
                let peek = name == "PeekNamedPipe";
                write(img, d, 0)?;
                if queue.is_empty() && q.ends[1 - end].is_none() {
                    return fail(img, 109);
                }
                if peek {
                    let total = img.read64(cpu.gpr[4] + 40)?;
                    let left = img.read64(cpu.gpr[4] + 48)?;
                    write(img, total, queue.len() as u32)?;
                    write(img, left, 0)?;
                } else if c as u32 != 0 && queue.is_empty() {
                    return Err("blocking pipe read".into());
                }
                let n = (c as u32 as usize).min(queue.len());
                if n > 0 {
                    let p = img.writable(b, n)?;
                    let (first, last) = queue.as_slices();
                    let k = first.len().min(n);
                    img.mem[p..p + k].copy_from_slice(&first[..k]);
                    img.mem[p + k..p + n].copy_from_slice(&last[..n - k]);
                    if !peek {
                        queue.drain(..n);
                    }
                }
                write(img, d, n as u32)?;
            }
            _ => return fail(img, 5),
        }
        Ok(1)
    }
}

#[test]
fn pipe_preserves_order_and_signals_closed_peer() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut pipes = Pipes::default();
    let out = img.stack - 256;
    let mut cpu = Cpu::default();
    cpu.gpr[4] = img.stack;
    cpu.gpr[1] = out;
    cpu.gpr[2] = out + 8;
    assert_eq!(pipes.call("CreatePipe", &cpu, &mut img), Ok(1));
    let read = img.read64(out).unwrap();
    let write = img.read64(out + 8).unwrap();
    cpu.gpr[1] = write;
    cpu.gpr[2] = out + 16;
    cpu.gpr[8] = 4;
    cpu.gpr[9] = out + 32;
    img.put64(out + 16, 0x44332211).unwrap();
    assert_eq!(pipes.call("WriteFile", &cpu, &mut img), Ok(1));
    assert_eq!(pipes.call("CloseHandle", &cpu, &mut img), Ok(1));
    cpu.gpr[1] = read;
    cpu.gpr[2] = out + 48;
    cpu.gpr[8] = 2;
    img.put64(img.stack + 40, out + 56).unwrap();
    img.put64(img.stack + 48, 0).unwrap();
    assert_eq!(pipes.call("PeekNamedPipe", &cpu, &mut img), Ok(1));
    assert_eq!(img.read64(out + 56), Ok(4));
    for expected in [0x2211, 0x4433] {
        assert_eq!(pipes.call("ReadFile", &cpu, &mut img), Ok(1));
        assert_eq!(img.read64(out + 48), Ok(expected));
    }
    assert_eq!(pipes.call("ReadFile", &cpu, &mut img), Ok(0));
    assert_eq!(img.read64(img.teb + 0x68).unwrap() as u32, 109);
    assert_eq!(pipes.call("CloseHandle", &cpu, &mut img), Ok(1));
    assert!(pipes.0.is_empty());
}

#[test]
fn connects_in_process_and_exchanges_data_in_both_directions() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut pipes = Pipes::default();
    let path = img.stack - 512;
    let data = img.stack - 64;
    let p = img.writable(path, 128).unwrap();
    for (dst, c) in img.mem[p..p + 128]
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(r"\\.\pipe\Test".encode_utf16().chain([0]))
    {
        *dst = c.to_le_bytes();
    }
    let mut cpu = Cpu::default();
    cpu.gpr[4] = img.stack;
    cpu.gpr[1] = path;
    cpu.gpr[2] = 3;
    cpu.gpr[9] = 1;
    let server = pipes.call("CreateNamedPipeW", &cpu, &mut img).unwrap();
    assert!(owns(server));
    cpu.gpr[2] = 0xc0000000;
    let client = pipes.call("CreateFileW", &cpu, &mut img).unwrap();
    assert_eq!(client, server + 1);
    for (from, to) in [(server, client), (client, server)] {
        cpu.gpr[1] = from;
        cpu.gpr[2] = data;
        cpu.gpr[8] = 8;
        cpu.gpr[9] = data + 8;
        img.put64(data, from).unwrap();
        assert_eq!(pipes.call("WriteFile", &cpu, &mut img), Ok(1));
        img.put64(data, 0).unwrap();
        cpu.gpr[1] = to;
        assert_eq!(pipes.call("ReadFile", &cpu, &mut img), Ok(1));
        assert_eq!(img.read64(data).unwrap(), from);
    }
}
