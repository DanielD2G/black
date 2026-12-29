use super::*;

const INVALID_ARG: u64 = 0x80070057;
const POINTER: u64 = 0x80004003;
const NO_INTERFACE: u64 = 0x80004002;
const IID_IUNKNOWN: u128 = 0x46000000000000c00000000000000000;
const IID_IMALLOC: u128 = 0x46000000000000c00000000000000002;
const METHODS: [&str; 9] = [
    "IMalloc::QueryInterface",
    "IMalloc::AddRef",
    "IMalloc::Release",
    "IMalloc::Alloc",
    "IMalloc::Realloc",
    "IMalloc::Free",
    "IMalloc::GetSize",
    "IMalloc::DidAlloc",
    "IMalloc::HeapMinimize",
];

#[derive(Default)]
pub(super) struct Allocator {
    object: u64,
    refs: u32,
    live: BTreeSet<u64>,
}

impl Allocator {
    pub(super) fn forget(&mut self, addr: u64) {
        if addr == self.object {
            self.object = 0;
            self.refs = 0;
        }
        if !self.live.is_empty() {
            self.live.remove(&addr);
        }
    }

    fn add_ref(&mut self) -> u64 {
        self.refs = self.refs.saturating_add(1);
        self.refs.into()
    }
}

impl System {
    pub(super) fn task_alloc_bytes(&mut self, image: &mut Image, size: u64) -> Result<u64> {
        match self.task_resize(image, 0, size)? {
            0 => Err(NO_BLOCK.into()),
            p => Ok(p),
        }
    }

    fn task_resize(&mut self, image: &mut Image, old: u64, size: u64) -> Result<u64> {
        if old == 0 {
            let p = self.try_alloc(image, size)?;
            if p != 0 {
                self.task_alloc.live.insert(p);
            }
            return Ok(p);
        }
        if size == 0 {
            return self.task_release(image, old);
        }
        if !self.task_alloc.live.contains(&old) {
            return Err("invalid COM task reallocation".into());
        }
        let ptr = self.reallocate(image, old, size, 0)?;
        if ptr != 0 && ptr != old {
            self.task_alloc.live.insert(ptr);
        }
        Ok(ptr)
    }

    fn get_malloc(&mut self, image: &mut Image, context: u32, out: u64) -> Result<u64> {
        if out == 0 || image.put64(out, 0).is_err() || context != 1 {
            return Ok(INVALID_ARG);
        }
        if self.task_alloc.object == 0 {
            let module = self.module("ole32.dll").ok_or("OLE module missing")?;
            let obj = self.alloc(image, (METHODS.len() as u64 + 1) * 8)?;
            image.put64(obj, obj + 8)?;
            for (slot, method) in METHODS.iter().enumerate() {
                let addr = self.resolve(image, module, (*method).to_owned())?;
                image.put64(obj + 8 + slot as u64 * 8, addr)?;
            }
            self.task_alloc.object = obj;
        }
        image.put64(out, self.task_alloc.object)?;
        self.task_alloc.add_ref();
        Ok(0)
    }

    pub(super) fn task_allocator(&mut self, op: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let [a, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        match op {
            "CoGetMalloc" => self.get_malloc(image, a as u32, b),
            "CoTaskMemAlloc" => self.task_resize(image, 0, a),
            "CoTaskMemRealloc" => self.task_resize(image, a, b),
            "CoTaskMemFree" => self.task_release(image, a),
            _ if a == 0 || a != self.task_alloc.object || self.task_alloc.refs == 0 => Ok(POINTER),
            "IMalloc::QueryInterface" => {
                if c == 0 || image.put64(c, 0).is_err() || b == 0 {
                    return Ok(POINTER);
                }
                let Ok(index) = image.offset(b, 16) else {
                    return Ok(POINTER);
                };
                let iid = u128::from_le_bytes(image.mem[index..index + 16].try_into().unwrap());
                if !matches!(iid, IID_IUNKNOWN | IID_IMALLOC) {
                    return Ok(NO_INTERFACE);
                }
                image.put64(c, a)?;
                self.task_alloc.add_ref();
                Ok(0)
            }
            "IMalloc::AddRef" => Ok(self.task_alloc.add_ref()),
            "IMalloc::Release" => {
                self.task_alloc.refs -= 1;
                Ok(self.task_alloc.refs.into())
            }
            "IMalloc::Alloc" => self.task_resize(image, 0, b),
            "IMalloc::Realloc" => self.task_resize(image, b, c),
            "IMalloc::Free" => self.task_release(image, b),
            "IMalloc::GetSize" => Ok(if self.task_alloc.live.contains(&b) {
                self.allocations[&b] as u64
            } else {
                u64::MAX
            }),
            "IMalloc::DidAlloc" => Ok(if b == 0 {
                u32::MAX as u64
            } else {
                u64::from(self.task_alloc.live.contains(&b))
            }),
            "IMalloc::HeapMinimize" => {
                self.recycled.retain(|&size, bin| {
                    while size < 1 << 20 && bin.last().is_some_and(|&p| p + size == self.heap) {
                        self.heap -= size;
                        bin.pop();
                    }
                    bin.shrink_to_fit();
                    !bin.is_empty()
                });
                Ok(0)
            }
            _ => Err(format!("unsupported task allocator operation {op}")),
        }
    }

    fn task_release(&mut self, image: &mut Image, ptr: u64) -> Result<u64> {
        if self.task_alloc.live.contains(&ptr) && self.give_back(image, ptr)? {
            return Ok(0);
        }
        self.task_free(ptr)
    }

    pub(super) fn task_free(&mut self, ptr: u64) -> Result<u64> {
        if ptr != 0 {
            if !self.task_alloc.live.contains(&ptr) {
                return Err("invalid COM task allocation".into());
            }
            self.free(ptr).ok_or("missing COM task block")?;
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Guest {
        sys: System,
        img: Image,
        object: u64,
    }

    impl Guest {
        fn new() -> Self {
            let img = crate::tests::vm(&[0xc3]).image;
            let sys = System::new(&img);
            let mut guest = Self {
                sys,
                img,
                object: 0,
            };
            let out = guest.img.stack - 64;
            assert_eq!(guest.call("ole32.dll!CoGetMalloc", &[1, out]), 0);
            guest.object = guest.img.read64(out).unwrap();
            assert_ne!(guest.object, 0);
            guest
        }

        fn call(&mut self, name: &str, args: &[u64]) -> u64 {
            let mut cpu = Cpu::default();
            cpu.gpr[4] = self.img.stack;
            for (reg, &arg) in [1, 2, 8, 9].into_iter().zip(args) {
                cpu.gpr[reg] = arg;
            }
            self.sys
                .call(name, &mut cpu, &mut self.img, false, b"")
                .unwrap();
            cpu.gpr[0]
        }

        fn slot(&mut self, i: u64, b: u64, c: u64) -> u64 {
            let table = self.img.read64(self.object).unwrap();
            let ptr = self.img.read64(table + i * 8).unwrap();
            let name = self
                .sys
                .functions
                .get(&ptr)
                .or_else(|| self.img.imports.get(&ptr))
                .unwrap()
                .clone();
            self.call(&name, &[self.object, b, c])
        }
    }

    #[test]
    fn com_identity_and_reference_counts() {
        let mut g = Guest::new();
        let out = g.img.stack - 64;
        let iid = out - 16;
        assert_eq!(g.call("combase.dll!CoGetMalloc", &[0, out]), INVALID_ARG);
        assert_eq!(g.img.read64(out), Ok(0));
        assert_eq!(g.call("ole32.dll!CoGetMalloc", &[1, 0]), INVALID_ARG);
        assert_eq!(g.slot(0, 0, out), POINTER);
        g.img.put64(iid + 8, 0x46000000000000c0).unwrap();
        for first in [0, 2] {
            g.img.put64(iid, first).unwrap();
            assert_eq!(g.slot(0, iid, out), 0);
            assert_eq!(g.img.read64(out), Ok(g.object));
            assert_eq!(g.slot(2, 0, 0), 1);
        }
        g.img.put64(iid, 1).unwrap();
        assert_eq!(g.slot(0, iid, out), NO_INTERFACE);
        assert_eq!(g.img.read64(out), Ok(0));
        assert_eq!(g.slot(1, 0, 0), 2);
        assert_eq!(g.slot(2, 0, 0), 1);
        assert_eq!(g.slot(2, 0, 0), 0);
        assert_eq!(g.call("combase.dll!CoGetMalloc", &[1, out]), 0);
        assert_eq!(g.img.read64(out), Ok(g.object));
    }

    #[test]
    fn task_functions_and_imalloc_accept_each_others_blocks() {
        let mut g = Guest::new();
        let p = g.call("ole32.dll!CoTaskMemAlloc", &[8]);
        assert_ne!(p, 0);
        g.img.put64(p, 0x123456789ab).unwrap();
        assert_eq!(g.slot(6, p, 0), 8);
        assert_eq!(g.slot(7, p, 0), 1);
        let guard = g.sys.alloc(&mut g.img, 16).unwrap();
        assert_eq!(g.slot(7, guard, 0), 0);
        let q = g.slot(4, p, 400);
        assert_ne!(q, 0);
        assert_ne!(q, p);
        assert_eq!(g.img.read64(q), Ok(0x123456789ab));
        assert_eq!(g.slot(7, p, 0), 0);
        assert_eq!(g.slot(6, q, 0), 400);
        assert_eq!(g.slot(4, q, u64::MAX), 0);
        assert_eq!(g.slot(7, q, 0), 1);
        assert_eq!(g.img.read64(q), Ok(0x123456789ab));
        let r = g.call("combase.dll!CoTaskMemRealloc", &[q, 8]);
        assert_eq!(g.img.read64(r), Ok(0x123456789ab));
        assert_eq!(g.slot(5, r, 0), 0);
        assert_eq!(g.slot(7, r, 0), 0);
        let zero = g.slot(3, 0, 0);
        assert_ne!(zero, 0);
        assert_eq!(g.slot(6, zero, 0), 0);
        assert_eq!(g.call("combase.dll!CoTaskMemFree", &[zero]), 0);
        assert_eq!(g.slot(6, 0, 0), u64::MAX);
        assert_eq!(g.slot(7, 0, 0), u32::MAX as u64);
        assert_eq!(g.slot(5, 0, 0), 0);
        let p = g.slot(4, 0, 100);
        assert_ne!(p, 0);
        assert_eq!(g.slot(4, p, 0), 0);
        assert!(g.sys.task_alloc.live.is_empty());
    }

    #[test]
    fn recycled_guest_blocks_do_not_keep_com_ownership() {
        let mut g = Guest::new();
        let p = g.slot(3, 32, 0);
        assert_eq!(g.sys.free(p), Some(32));
        let other = g.sys.alloc(&mut g.img, 32).unwrap();
        assert_eq!(other, p);
        assert_eq!(g.slot(7, p, 0), 0);
        assert!(g.sys.task_free(other).is_err());
        assert_eq!(g.sys.allocations.get(&other), Some(&32));
        let q = g.slot(3, 64, 0);
        assert_eq!(g.slot(5, q, 0), 0);
        assert_eq!(g.slot(8, 0, 0), 0);
        assert_eq!(g.sys.heap, q);
        assert!(!g.sys.recycled.contains_key(&64));
    }

    #[test]
    fn known_folder_results_use_task_memory() {
        let mut g = Guest::new();
        let out = g.img.stack - 64;
        let id = out - 16;
        g.img.put64(id, 0x46af238ffdd39ad0).unwrap();
        g.img.put64(id + 8, 0xc7690348856cb4ad).unwrap();
        assert_eq!(
            g.call("shell32.dll!SHGetKnownFolderPath", &[id, 0, 0, out]),
            0
        );
        let p = g.img.read64(out).unwrap();
        assert_eq!(
            string(&g.img, p, true).unwrap(),
            r"C:\Users\Player\Documents"
        );
        assert_eq!(g.slot(7, p, 0), 1);
        assert_eq!(g.slot(5, p, 0), 0);
    }
}
