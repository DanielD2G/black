//! Only the dispatcher reads the key tree. Workers share bounded name
//! lookups and the live handle table under one lock, never guest pointers.
use super::*;
use std::sync::{Arc, Mutex};

const ENTRIES: usize = 16;
const NAME_LIMIT: usize = 256;
type Handle = (String, u32);

struct Entry {
    root: u32,
    access: u32,
    name: Box<str>,
    handle: Option<Handle>,
}

#[derive(Default)]
pub(super) struct Table {
    pub(super) handles: BTreeMap<u64, Handle>,
    entries: Vec<Entry>,
}

pub(crate) struct View(Arc<Mutex<Table>>);

#[derive(Default)]
pub(super) struct Opens {
    local: Table,
    shared: Option<Arc<Mutex<Table>>>,
}

impl Opens {
    pub(super) fn with<T>(&mut self, f: impl FnOnce(&mut Table, bool) -> T) -> T {
        match &self.shared {
            Some(shared) => f(&mut shared.lock().unwrap(), true),
            None => f(&mut self.local, false),
        }
    }
}

impl System {
    pub(crate) fn registry_view(&mut self) -> View {
        let opens = &mut self.registry.opens;
        let table = opens
            .shared
            .get_or_insert_with(|| Arc::new(Mutex::new(std::mem::take(&mut opens.local))));
        View(table.clone())
    }
}

impl Table {
    pub(super) fn invalidate(&mut self) {
        self.entries.clear();
    }

    pub(super) fn insert(&mut self, handle: Handle) -> u64 {
        // The caller checks capacity under the same lock.
        let id = (0x9000..0x9400)
            .find(|id| !self.handles.contains_key(id))
            .unwrap();
        self.handles.insert(id, handle);
        id
    }

    pub(super) fn remember(&mut self, root: u32, access: u32, key: &str, granted: Option<u32>) {
        let name = key.strip_prefix("\0machine\\").unwrap_or(key);
        if name.is_empty() || name == MACHINE || name.len() > NAME_LIMIT || !name.is_ascii() {
            return;
        }
        // KernelBase can populate the table without going through discovery.
        #[cfg(target_os = "android")]
        if discovery::Discovery::virtual_root(root, name) {
            return;
        }
        if self
            .entries
            .iter()
            .any(|e| e.root == root && e.access == access && &*e.name == name)
        {
            return;
        }
        if self.entries.len() == ENTRIES {
            self.entries.remove(0);
        }
        self.entries.push(Entry {
            root,
            access,
            name: name.into(),
            handle: granted.map(|rights| (key.to_owned(), rights)),
        });
    }
}

impl View {
    pub(crate) fn open(&self, cpu: &Cpu) -> Option<u64> {
        let root = cpu.gpr[1];
        if !matches!(root >> 32, 0 | 0xffff_ffff) || cpu.gpr[8] as u32 != 0 || cpu.gpr[2] == 0 {
            return None;
        }
        let slot = cpu.fast.read(cpu.gpr[4].checked_add(40)?, 8)?;
        let result = unsafe { slot.cast::<u64>().read_unaligned() };
        if result == 0 {
            return None;
        }
        let out = cpu.fast.write(result, 8)?;
        let mut table = self.0.try_lock().ok()?;
        let entry = table.entries.iter().rev().find(|entry| {
            if entry.root != root as u32 || entry.access != cpu.gpr[9] as u32 {
                return false;
            }
            let n = entry.name.len();
            let Some(p) = cpu.fast.read(cpu.gpr[2], n + 1) else {
                return false;
            };
            // Compare current contents including the terminator, even if the
            // guest reused the address. A short mapping simply misses.
            unsafe {
                *p.add(n) == 0
                    && entry
                        .name
                        .bytes()
                        .enumerate()
                        .all(|(i, c)| c.eq_ignore_ascii_case(&*p.add(i)))
            }
        })?;
        let (status, id) = match &entry.handle {
            None => (2, 0),
            Some(_) if table.handles.len() >= 1024 => (8, 0),
            Some(handle) => {
                let handle = handle.clone();
                (0, table.insert(handle))
            }
        };
        unsafe { out.cast::<u64>().write_unaligned(id) };
        Some(status)
    }
}

#[test]
fn cached_open_rechecks_arguments_mapping_contention_and_handle_quota() {
    let mut vm = crate::tests::vm(&[0xc3]);
    vm.test_tier2_imports();
    let mut sys = System::new(&vm.image);
    let sp = vm.image.stack - 1024;
    let path = sp + 100;
    let out = sp + 128;
    vm.image.put64(sp + 40, out).unwrap();
    vm.image
        .put64(path, u64::from_le_bytes(*b"Test\0\0\0\0"))
        .unwrap();
    vm.cpu.gpr[1] = USER.into();
    vm.cpu.gpr[2] = path;
    vm.cpu.gpr[4] = sp;
    vm.cpu.gpr[8] = out;
    vm.cpu.gpr[9] = QUERY.into();
    let reg = &mut sys.registry;
    assert_eq!(reg.call(&mut vm.image, &vm.cpu, "RegCreateKeyA"), Ok(0));
    let first = vm.image.read64(out).unwrap();
    let view = sys.registry_view();
    vm.cpu.gpr[8] = 0;
    assert_eq!(view.open(&vm.cpu), None);
    assert_eq!(
        sys.registry.call(&mut vm.image, &vm.cpu, "RegOpenKeyExA"),
        Ok(0)
    );
    assert_ne!(vm.image.read64(out).unwrap(), first);
    vm.image.put64(out, u64::MAX).unwrap();
    for (reg, value) in [
        (1, 0x80000002),
        (2, u64::MAX),
        (4, u64::MAX),
        (8, 1),
        (9, SET.into()),
    ] {
        let old = std::mem::replace(&mut vm.cpu.gpr[reg], value);
        assert_eq!(view.open(&vm.cpu), None);
        vm.cpu.gpr[reg] = old;
    }
    vm.image
        .put64(path, u64::from_le_bytes(*b"TestX\0\0\0"))
        .unwrap();
    assert_eq!(view.open(&vm.cpu), None);
    vm.image
        .put64(path, u64::from_le_bytes(*b"TEST\0\0\0\0"))
        .unwrap();
    vm.image.put64(sp + 40, u64::MAX).unwrap();
    assert_eq!(view.open(&vm.cpu), None);
    vm.image.put64(sp + 40, out).unwrap();
    {
        let table = view.0.lock().unwrap();
        assert_eq!(view.open(&vm.cpu), None);
        assert_eq!(table.handles.len(), 2);
    }
    assert_eq!(vm.image.read64(out), Ok(u64::MAX));
    assert_eq!(view.open(&vm.cpu), Some(0));
    let third = vm.image.read64(out).unwrap();
    assert_eq!(view.0.lock().unwrap().handles[&third].1, QUERY);
    {
        let mut table = view.0.lock().unwrap();
        for id in 0x9000..0x9400 {
            table.handles.entry(id).or_default();
        }
    }
    assert_eq!(view.open(&vm.cpu), Some(8));
    assert_eq!(vm.image.read64(out), Ok(0));
}

#[test]
fn device_publication_invalidates_negative_machine_lookups() {
    let mut vm = crate::tests::vm(&[0xc3]);
    vm.test_tier2_imports();
    let mut sys = System::new(&vm.image);
    let view = sys.registry_view();
    let sp = vm.image.stack - 1024;
    let key = r"System\CurrentControlSet\Control\Class\{test}";
    write_string(&mut vm.image, sp + 128, key, key.len(), false).unwrap();
    vm.image.put64(sp + 40, sp + 80).unwrap();
    vm.cpu.gpr[1] = 0xffff_ffff_8000_0002;
    vm.cpu.gpr[2] = sp + 128;
    vm.cpu.gpr[4] = sp;
    vm.cpu.gpr[9] = QUERY.into();
    assert_eq!(
        sys.registry.call(&mut vm.image, &vm.cpu, "RegOpenKeyExA"),
        Ok(2)
    );
    assert_eq!(view.open(&vm.cpu), Some(2));
    sys.registry.add_display(r"{test}\0000", "virtual", 1);
    assert_eq!(view.open(&vm.cpu), None);
    assert_eq!(
        sys.registry.call(&mut vm.image, &vm.cpu, "RegOpenKeyExA"),
        Ok(0)
    );
    assert_eq!(view.open(&vm.cpu), Some(0));
}
