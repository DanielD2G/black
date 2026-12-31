// Pixel unpack buffers are snapshots, never guest pointers retained by GL.
// Share names across contexts, but retain a deleted object until its last
// binding disappears. Keep all host buffer targets unbound so client vertex
// and pixel pointers cannot be interpreted as offsets by the native driver.
use super::*;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};

const TARGET: u32 = 0x88ec;
const BUDGET: usize = 256 << 20;

#[derive(Default)]
struct Object {
    data: Vec<u8>,
    used: Rc<Cell<usize>>,
    usage: u32,
}

impl Drop for Object {
    fn drop(&mut self) {
        self.used.set(self.used.get() - self.data.len());
    }
}

type Buffer = Rc<RefCell<Object>>;

#[derive(Default)]
struct Names {
    next: u32,
    buffers: BTreeMap<u32, Option<Buffer>>,
    used: Rc<Cell<usize>>,
}

#[derive(Clone, Default)]
pub(in crate::win::wgl) struct Pool(Rc<RefCell<Names>>);

#[derive(Default)]
pub(in crate::win::wgl) struct Unpack {
    pub(in crate::win::wgl) pool: Pool,
    pub(in crate::win::wgl) row: usize,
    bound: Option<(u32, Buffer)>,
}

pub(super) fn extension(op: &str) -> bool {
    matches!(
        op,
        "glGenBuffers"
            | "glDeleteBuffers"
            | "glBindBuffer"
            | "glBufferData"
            | "glBufferSubData"
            | "glGetBufferParameteriv"
            | "glIsBuffer"
            | "glUnmapBuffer"
    )
}

impl Unpack {
    pub(in crate::win::wgl) fn id(&self) -> u32 {
        self.bound.as_ref().map_or(0, |v| v.0)
    }
    pub(in crate::win::wgl) fn set_row(&mut self, value: i32) -> Gl {
        self.row = usize::try_from(value).map_err(|_| INVALID_VALUE)?;
        Ok(())
    }

    pub(in crate::win::wgl) fn pixels<T>(
        &self,
        img: &Image,
        ptr: u64,
        len: usize,
        send: impl FnOnce(&[u8]) -> T,
    ) -> Gl<T> {
        if let Some((_, buffer)) = &self.bound {
            let data = buffer.borrow();
            let from = ptr as usize;
            let end = from.checked_add(len).ok_or(INVALID_OPERATION)?;
            Ok(send(data.data.get(from..end).ok_or(INVALID_OPERATION)?))
        } else {
            let p = img.offset(ptr, len).map_err(|_| INVALID_OPERATION)?;
            Ok(send(&img.mem[p..p + len]))
        }
    }

    pub(super) fn call(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Gl<u64> {
        let (a, b, c, d) = (cpu.gpr[1] as u32, cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]);
        let mut pool = self.pool.0.borrow_mut();
        match op {
            "glGenBuffers" | "glDeleteBuffers" => {
                if a > 65536 {
                    return Err(INVALID_VALUE);
                }
                if a == 0 {
                    return Ok(0);
                }
                let size = a as usize * 4;
                if op == "glGenBuffers" {
                    let p = img.writable(b, size).map_err(|_| INVALID_OPERATION)?;
                    if pool.buffers.len() + a as usize > 65536 {
                        return Err(OUT_OF_MEMORY);
                    }
                    for dst in img.mem[p..p + size].as_chunks_mut::<4>().0 {
                        pool.next = pool.next.wrapping_add(1).max(1);
                        while pool.buffers.contains_key(&pool.next) {
                            pool.next = pool.next.wrapping_add(1).max(1);
                        }
                        let name = pool.next;
                        pool.buffers.insert(name, None);
                        *dst = name.to_le_bytes();
                    }
                } else {
                    let p = img.offset(b, size).map_err(|_| INVALID_OPERATION)?;
                    for word in img.mem[p..p + size].as_chunks::<4>().0 {
                        let id = u32::from_le_bytes(*word);
                        if let Some(Some(obj)) = pool.buffers.remove(&id)
                            && self
                                .bound
                                .as_ref()
                                .is_some_and(|(_, v)| Rc::ptr_eq(v, &obj))
                        {
                            self.bound = None;
                        }
                    }
                }
            }
            "glIsBuffer" => return Ok(matches!(pool.buffers.get(&a), Some(Some(_))) as u64),
            _ if a != TARGET => return Err(INVALID_ENUM),
            "glBindBuffer" => {
                let id = b as u32;
                self.bound = if id == 0 {
                    None
                } else {
                    if pool.buffers.len() >= 65536 && !pool.buffers.contains_key(&id) {
                        return Err(OUT_OF_MEMORY);
                    }
                    let used = pool.used.clone();
                    let buf = pool.buffers.entry(id).or_default().get_or_insert_with(|| {
                        Rc::new(RefCell::new(Object {
                            used,
                            usage: 0x88e4,
                            data: Vec::new(),
                        }))
                    });
                    Some((id, buf.clone()))
                };
            }
            _ => {
                let mut buffer = self.bound.as_ref().ok_or(INVALID_OPERATION)?.1.borrow_mut();
                match op {
                    "glBufferData" => {
                        if (b as i64) < 0 {
                            return Err(INVALID_VALUE);
                        }
                        let usage = d as u32;
                        if !matches!(usage,0x88e0..=0x88e2 | 0x88e4..=0x88e6 | 0x88e8..=0x88ea) {
                            return Err(INVALID_ENUM);
                        }
                        let used = pool.used.get() - buffer.data.len();
                        let n = b as usize;
                        if n > MAX_READ || n > BUDGET - used {
                            return Err(OUT_OF_MEMORY);
                        }
                        let data = if c == 0 || n == 0 {
                            vec![0; n]
                        } else {
                            let p = img.offset(c, n).map_err(|_| INVALID_OPERATION)?;
                            img.mem[p..p + n].to_vec()
                        };
                        buffer.data = data;
                        buffer.usage = usage;
                        pool.used.set(used + n);
                    }
                    "glBufferSubData" => {
                        let end = b.checked_add(c).ok_or(INVALID_VALUE)? as usize;
                        let out = buffer.data.get_mut(b as usize..end).ok_or(INVALID_VALUE)?;
                        if c != 0 {
                            let p = img.offset(d, c as usize).map_err(|_| INVALID_OPERATION)?;
                            out.copy_from_slice(&img.mem[p..p + c as usize]);
                        }
                    }
                    "glGetBufferParameteriv" => {
                        let value = match b as u32 {
                            0x8764 => buffer.data.len() as u32,
                            0x8765 => buffer.usage,
                            0x88bc => 0,
                            _ => return Err(INVALID_ENUM),
                        };
                        img.put32(c, value).map_err(|_| INVALID_OPERATION)?;
                    }
                    // No mapping API is exposed. Unmapping an unmapped object
                    // reports INVALID_OPERATION and leaves its store intact.
                    _ => return Err(INVALID_OPERATION),
                }
            }
        }
        Ok(0)
    }
}
