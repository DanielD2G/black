mod fast;
pub(crate) use fast::View;
mod hive;
mod import;
mod values;
mod zones;
use super::windows::layouts::KLIDS;
use super::*;

const USER: u32 = 0x8000_0001;
const MACHINE: &str = "\0machine";
const QUERY: u32 = 1;
const SET: u32 = 2;
const CREATE: u32 = 4;
const ENUMERATE: u32 = 8;
const MAXIMUM_ALLOWED: u32 = 0x02000000;
const MAX_BYTES: usize = 4 << 20;
const MAX_KEYS: usize = 1024;
const MAX_VALUES: usize = 8192;

#[derive(Default)]
pub(super) struct Registry {
    tree: Tree,
    opens: fast::Opens,
    /// The disk, if the settings of the guest outlive it.
    link: Option<std::sync::Arc<super::files::saves::Link>>,
}

#[derive(Default)]
struct Tree {
    keys: BTreeMap<String, Key>,
    user: Key,
    machine: Key,
    machine_keys: usize,
    keyboard_layouts_loaded: bool,
    current_zone: bool,
    zone_list: bool,
    bytes: usize,
    values: usize,
    /// When the guest made the first and the last change that is not on disk.
    changed: Option<(u64, u64)>,
}
fn timestamp() -> u64 {
    116444736000000000
        + (SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
            / 100) as u64
}

struct Key {
    name: String,
    class: String,
    modified: u64,
    /// Goes away with the guest, like everything below it.
    volatile: bool,
    values: BTreeMap<String, Value>,
}
impl Default for Key {
    fn default() -> Self {
        Self {
            name: String::new(),
            class: String::new(),
            modified: timestamp(),
            volatile: false,
            values: BTreeMap::new(),
        }
    }
}

struct Value {
    ty: u32,
    name: String,
    data: Vec<u8>,
}

impl Key {
    fn set_string(&mut self, name: &str, text: &str) {
        self.values.insert(
            name.to_ascii_lowercase(),
            Value {
                ty: 1,
                name: name.to_owned(),
                data: text
                    .encode_utf16()
                    .chain([0])
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            },
        );
    }
}

fn identifier(img: &Image, p: u64, wide: bool, fold: bool) -> Result<String> {
    if p == 0 {
        return Ok(String::new());
    }
    let mut name = if wide {
        let text = string(img, p, true)?;
        img.offset(p, (text.encode_utf16().count() + 1) * 2)?;
        text
    } else {
        let start = img.offset(p, 1)?;
        let bytes = &img.mem[start..];
        let n = bytes
            .iter()
            .take(4096)
            .position(|&v| v == 0)
            .ok_or("missing registry name terminator")?;
        img.offset(p, n + 1)?;
        let bytes = &bytes[..n];
        if bytes.is_ascii() {
            return Ok(String::from_utf8(if fold {
                bytes.to_ascii_lowercase()
            } else {
                bytes.to_vec()
            })
            .unwrap());
        }
        bytes
            .iter()
            .map(|&c| char::from_u32(cp1252_decode(c) as u32).unwrap())
            .collect()
    };
    if !fold {
        return Ok(name);
    }
    if !name.is_ascii() {
        return Ok(name.to_lowercase());
    }
    name.make_ascii_lowercase();
    Ok(name)
}

fn length(img: &Image, ptr: u64) -> Result<usize> {
    let p = img.offset(ptr, 4)?;
    Ok(u32::from_le_bytes(img.mem[p..p + 4].try_into().unwrap()) as usize)
}
fn number(img: &mut Image, ptr: u64, value: usize) -> Result<()> {
    if ptr != 0 {
        let p = img.writable(ptr, 4)?;
        img.mem[p..p + 4].copy_from_slice(&(value as u32).to_le_bytes());
    }
    Ok(())
}
fn write_string(img: &mut Image, ptr: u64, text: &str, len: usize, wide: bool) -> Result<()> {
    let size = (len + 1) * if wide { 2 } else { 1 };
    let at = img.writable(ptr, size)?;
    let buf = &mut img.mem[at..at + size];
    if wide {
        for (dst, c) in buf
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(text.encode_utf16().take(len).chain([0]))
        {
            dst.copy_from_slice(&c.to_le_bytes());
        }
    } else {
        for (dst, c) in buf.iter_mut().zip(text.encode_utf16().take(len).chain([0])) {
            *dst = cp1252_encode(c).unwrap_or(b'?');
        }
    }
    Ok(())
}

impl Registry {
    pub(super) fn call(&mut self, img: &mut Image, cpu: &Cpu, op: &str) -> Result<u64> {
        self.opens.with(|table, shared| {
            self.tree
                .call(table, shared && op == "RegOpenKeyExA", img, cpu, op)
        })
    }

    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    pub(super) fn add_display(&mut self, driver: &str, name: &str, version: u32) {
        self.opens.with(|table, _| {
            table.invalidate();
            self.tree.add_display(driver, name, version);
        })
    }

    pub(super) fn class_id(&self, prog_id: &str) -> Option<&[u8]> {
        self.tree.class_id(prog_id)
    }
}

impl Tree {
    fn class_id(&self, prog_id: &str) -> Option<&[u8]> {
        let key = format!(r"software\classes\{}\clsid", prog_id.to_lowercase());
        let value = self.keys.get(&key)?.values.get("")?;
        (value.ty == 1 && matches!(value.data.len(), 76 | 78)).then_some(&value.data)
    }

    fn machine_key(&mut self, path: &str) -> &mut Key {
        let key = format!(r"{MACHINE}\{}", path.to_ascii_lowercase());
        let previous = self.keys.len();
        self.insert_path(MACHINE, &key, path, String::new());
        self.machine_keys += self.keys.len() - previous;
        self.keys.get_mut(&key).unwrap()
    }

    fn add_keyboard_layouts(&mut self) {
        let [us, international] = KLIDS;
        for (id, text, file) in [
            (us, "US", "KBDUS.DLL"),
            (international, "United States-International", "KBDUSX.DLL"),
        ] {
            let node = self.machine_key(&format!(
                r"System\CurrentControlSet\Control\Keyboard Layouts\{id}"
            ));
            node.set_string("Layout Text", text);
            node.set_string("Layout File", file);
            if id == international {
                node.set_string("Layout Id", "0001");
            }
        }
        self.keyboard_layouts_loaded = true;
    }

    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    pub(super) fn add_display(&mut self, driver: &str, name: &str, version: u32) {
        let node = self.machine_key(&format!(r"System\CurrentControlSet\Control\Class\{driver}"));
        node.modified = timestamp();
        // Vulkan driverVersion is vendor-defined. Preserve all 32 bits as two WORDs.
        let version = format!("0.0.{}.{}", version >> 16, version & 0xffff);
        node.set_string("DriverVersion", &version);
        node.set_string("DriverDesc", name);
    }

    fn node(&self, path: &str) -> Option<&Key> {
        match path {
            "" => Some(&self.user),
            MACHINE => Some(&self.machine),
            _ => self.keys.get(path),
        }
    }

    fn touch(&mut self) {
        let now = timestamp();
        self.changed = Some((self.changed.map_or(now, |(first, _)| first), now));
    }

    fn insert_path(&mut self, base: &str, path: &str, original: &str, class: String) {
        let now = timestamp();
        let start = base.len() + usize::from(!base.is_empty());
        let mut parent = base;
        let ends = path[start..]
            .match_indices('\\')
            .map(|(i, _)| start + i)
            .chain([path.len()]);
        for (end, name) in ends.zip(original.split('\\')) {
            let prefix = &path[..end];
            if !self.keys.contains_key(prefix) {
                let previous = match parent {
                    "" => &mut self.user,
                    MACHINE => &mut self.machine,
                    key => self.keys.get_mut(key).unwrap(),
                };
                previous.modified = now;
                self.keys.insert(
                    prefix.to_owned(),
                    Key {
                        name: name.to_owned(),
                        class: String::new(),
                        modified: now,
                        volatile: false,
                        values: BTreeMap::new(),
                    },
                );
            }
            parent = prefix;
        }
        self.keys.get_mut(path).unwrap().class = class;
    }

    fn children<'a>(&'a self, base: &'a str) -> impl Iterator<Item = &'a Key> {
        use std::ops::Bound;
        self.keys
            .range::<str, _>((Bound::Included(base), Bound::Unbounded))
            .take_while(move |(path, _)| path.starts_with(base))
            .filter_map(move |(path, node)| {
                let relative = if base.is_empty() {
                    if path.starts_with(MACHINE) {
                        return None;
                    }
                    path.as_str()
                } else {
                    path[base.len()..].strip_prefix('\\')?
                };
                (!relative.contains('\\')).then_some(node)
            })
    }

    fn enumerate(&self, img: &mut Image, cpu: &Cpu, path: &str, op: &str) -> Result<u64> {
        let sp = cpu.gpr[4];
        let wide = op.ends_with('W');
        let ex = op.contains("Ex");
        if ex && sp.checked_add(64).is_none() {
            return Ok(998);
        }
        if ex && img.read64(sp + 40)? != 0 {
            return Ok(87);
        }
        let Some(node) = self.children(path).nth(cpu.gpr[2] as u32 as usize) else {
            return Ok(259);
        };
        let (out, n) = (cpu.gpr[8], cpu.gpr[9]);
        if out == 0 || ex && n == 0 {
            return Ok(87);
        }
        let (capacity, class, cn, ft) = if ex {
            (
                length(img, n)?,
                img.read64(sp + 48)?,
                img.read64(sp + 56)?,
                img.read64(sp + 64)?,
            )
        } else {
            (n as u32 as usize, 0, 0, 0)
        };
        let len = node.name.encode_utf16().count();
        let class_len = node.class.encode_utf16().count();
        if ft != 0 {
            img.put64(ft, node.modified)?
        }
        if len >= capacity || class != 0 && cn != 0 && class_len >= length(img, cn)? {
            return Ok(234);
        }
        if ex {
            number(img, n, len)?;
        }
        write_string(img, out, &node.name, len, wide)?;
        if cn != 0 {
            number(img, cn, class_len)?;
            if class != 0 {
                write_string(img, class, &node.class, class_len, wide)?;
            }
        }
        Ok(0)
    }

    fn info(&self, img: &mut Image, cpu: &Cpu, path: &str, wide: bool) -> Result<u64> {
        let [class, cn] = [cpu.gpr[2], cpu.gpr[8]];
        if class != 0 && cn == 0 || cpu.gpr[9] != 0 {
            return Ok(87);
        }
        let Some(node) = self.node(path) else {
            return Ok(6);
        };
        if cpu.gpr[4].checked_add(96).is_none() {
            return Ok(998);
        }
        let mut out = [0; 8];
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = img.read64(cpu.gpr[4] + 40 + i as u64 * 8)?;
        }
        let mut status = 0;
        let mut len = node.class.encode_utf16().count();
        if class != 0 {
            let cap = length(img, cn)?;
            if cap > len {
                write_string(img, class, &node.class, len, wide)?;
            } else if cap != 0 {
                if wide {
                    status = 122;
                } else {
                    status = 234;
                    len = cap - 1;
                    write_string(img, class, &node.class, len, false)?;
                }
            }
        }
        number(img, cn, len)?;
        let mut meta = [0; 7];
        if out[..3].iter().any(|p| *p != 0) {
            for child in self.children(path) {
                meta[0] += 1;
                if out[1] != 0 {
                    meta[1] = meta[1].max(child.name.encode_utf16().count());
                }
                if out[2] != 0 {
                    meta[2] = meta[2].max(child.class.encode_utf16().count());
                }
            }
        }
        meta[3] = node.values.len();
        if out[4] != 0 || out[5] != 0 {
            for value in node.values.values() {
                meta[4] = meta[4].max(value.name.encode_utf16().count());
                meta[5] = meta[5].max(value.data.len());
            }
        }
        for (ptr, value) in out.into_iter().zip(meta) {
            number(img, ptr, value)?;
        }
        if out[7] != 0 {
            img.put64(out[7], node.modified)?;
        }
        Ok(status)
    }

    fn call(
        &mut self,
        table: &mut fast::Table,
        cache: bool,
        img: &mut Image,
        cpu: &Cpu,
        op: &str,
    ) -> Result<u64> {
        if op.starts_with("RegGet") && cpu.gpr[9] & 0x20000000 != 0 {
            let sp = cpu.gpr[4];
            let out = img.read64(sp + 48)?;
            let size = img.read64(sp + 56)?;
            if out != 0 && size != 0 {
                let p = img.offset(size, 4)?;
                let n = u32::from_le_bytes(img.mem[p..p + 4].try_into().unwrap()) as usize;
                if n > MAX_BYTES {
                    return Ok(87);
                }
                let status = self.access(table, cache, img, cpu, op)?;
                if status != 0 && n != 0 {
                    let p = img.writable(out, n)?;
                    img.mem[p..p + n].fill(0);
                }
                return Ok(status);
            }
        }
        self.access(table, cache, img, cpu, op)
    }

    fn access(
        &mut self,
        table: &mut fast::Table,
        cache: bool,
        img: &mut Image,
        cpu: &Cpu,
        op: &str,
    ) -> Result<u64> {
        let [h, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4];
        let wide = op.ends_with('W');
        let predefined =
            matches!(h >> 32, 0 | 0xffffffff) && matches!(h as u32, 0x80000000..=0x80000006);
        if op == "RegCloseKey" {
            return Ok(if table.handles.remove(&h).is_some() || predefined {
                0
            } else {
                6
            });
        }
        let create = op.starts_with("RegCreate");
        let open = op.starts_with("RegOpen");
        let get = op.starts_with("RegGet");
        let (base, rights) = if predefined && h as u32 == USER {
            ("", QUERY | SET | CREATE | ENUMERATE)
        } else if predefined && h as u32 == 0x80000002 && !create {
            if !self.keyboard_layouts_loaded {
                table.invalidate();
                self.add_keyboard_layouts();
            }
            (MACHINE, QUERY | ENUMERATE)
        } else if let Some((key, w)) = table.handles.get(&h) {
            (key.as_str(), *w)
        } else if predefined {
            if open || create {
                let out = if op.contains("Ex") {
                    img.read64(sp + if create { 64 } else { 40 })?
                } else {
                    c
                };
                if out != 0 {
                    img.put64(out, 0)?;
                }
            }
            return Ok(
                if create || op.starts_with("RegSet") || op.starts_with("RegDelete") {
                    5
                } else {
                    2
                },
            );
        } else {
            return Ok(6);
        };
        if op.starts_with("RegEnumValue") {
            return if rights & QUERY == 0 {
                Ok(5)
            } else {
                self.enumerate_value(img, cpu, base, wide).or(Ok(998))
            };
        }
        if op.starts_with("RegEnumKey") {
            return if rights & ENUMERATE == 0 {
                Ok(5)
            } else {
                self.enumerate(img, cpu, base, op).or(Ok(998))
            };
        }
        if op.starts_with("RegQueryInfoKey") {
            return if rights & QUERY == 0 {
                Ok(5)
            } else {
                self.info(img, cpu, base, wide).or(Ok(998))
            };
        }
        if matches!(op, "SHDeleteKeyW" | "SHDeleteKeyA") {
            if rights & CREATE == 0 {
                return Ok(5);
            }
            let Ok(name) = identifier(img, b, wide, true) else {
                return Ok(87);
            };
            let name = name.trim_matches('\\');
            if name.is_empty() {
                return Ok(87);
            }
            let key = if base.is_empty() {
                name.to_owned()
            } else {
                format!(r"{base}\{name}")
            };
            if !self.keys.contains_key(&key) {
                return Ok(2);
            }
            let prefix = format!("{key}\\");
            table.invalidate();
            self.keys.retain(|path, node| {
                if path != &key && !path.starts_with(&prefix) {
                    return true;
                }
                self.values -= node.values.len();
                self.bytes -= node.class.encode_utf16().count() * 2
                    + node.values.values().map(|v| v.data.len()).sum::<usize>();
                false
            });
            table
                .handles
                .retain(|_, (path, _)| path != &key && !path.starts_with(&prefix));
            self.touch();
            return Ok(0);
        }
        let mut key = std::borrow::Cow::Borrowed(base);
        let mut original = String::new();
        if create || open || get {
            let sub = identifier(img, b, wide, !create)?;
            let sub = if create {
                original = sub;
                original.to_lowercase()
            } else {
                sub
            };
            let sub = sub.trim_matches('\\');
            if !sub.is_empty() {
                if create && sub.contains(r"\\") {
                    return Ok(87);
                }
                if !key.is_empty() {
                    key.to_mut().push('\\');
                }
                key.to_mut().push_str(sub);
            }
        }
        if (open || get) && key.starts_with(MACHINE) {
            self.zone_keys(&key);
        }
        if key.len() > 4096 {
            return Ok(87);
        }
        if create || open {
            let key = key.into_owned();
            let extended = op.contains("Ex");
            let (out, disp, access) = match (create, extended) {
                (true, true) => (
                    img.read64(sp + 64)?,
                    img.read64(sp + 72)?,
                    img.read64(sp + 48)? as u32,
                ),
                (false, true) => (img.read64(sp + 40)?, 0, d as u32),
                _ => (c, 0, 0x2001f),
            };
            if out == 0
                || extended && (c as u32 != 0 || create && img.read64(sp + 40)? as u32 > 1)
                || access & 0x300 == 0x300
            {
                return Ok(87);
            }
            img.put64(out, 0)?;
            let exists = self.node(&key).is_some();
            if key.starts_with(MACHINE)
                && (create || exists && extended && access & 0x400d_0026 != 0)
            {
                return Ok(5);
            }
            if !exists && !create {
                if cache && predefined {
                    table.remember(h as u32, access, &key, None);
                }
                return Ok(2);
            }
            if !exists && rights & CREATE == 0 {
                return Ok(5);
            }
            let user_keys = self.keys.len() - self.machine_keys;
            if table.handles.len() >= 1024 || user_keys >= MAX_KEYS && !exists {
                return Ok(8);
            }
            if !exists {
                if key.matches('\\').count() > 32 {
                    return Ok(87);
                }
                let prefixes = key.match_indices('\\').map(|(i, _)| &key[..i]);
                if user_keys + 1 + prefixes.filter(|k| self.node(k).is_none()).count() > MAX_KEYS {
                    return Ok(8);
                }
                let class = if extended {
                    identifier(img, d, wide, false)?
                } else {
                    String::new()
                };
                let class_bytes = class.encode_utf16().count() * 2;
                if self.bytes + class_bytes > MAX_BYTES {
                    return Ok(8);
                }
                self.bytes += class_bytes;
                let base_len = base.len();
                table.invalidate();
                self.insert_path(&key[..base_len], &key, original.trim_matches('\\'), class);
                let volatile = extended && img.read64(sp + 40)? as u32 & 1 != 0;
                self.keys.get_mut(&key).unwrap().volatile = volatile;
                self.touch();
            }
            let granted = if access & MAXIMUM_ALLOWED != 0 {
                rights
            } else {
                rights & access
            };
            if cache && predefined {
                table.remember(h as u32, access, &key, Some(granted));
            }
            let id = table.insert((key, granted));
            img.put64(out, id)?;
            if disp != 0 {
                let p = img.writable(disp, 4)?;
                img.mem[p..p + 4].copy_from_slice(&(if exists { 2u32 } else { 1 }).to_le_bytes());
            }
            return Ok(0);
        }
        let writing = op.starts_with("RegSet") || op.starts_with("RegDelete");
        let required = if writing { SET } else { QUERY };
        if rights & required == 0 {
            return Ok(5);
        }
        if op.starts_with("RegQuery") && c != 0 || get && d & 0x30000 == 0x30000 {
            return Ok(87);
        }
        let setting = op.starts_with("RegSet");
        let mut name = identifier(img, if get { c } else { b }, wide, !setting)?;
        let original = if setting {
            let folded = name.to_lowercase();
            std::mem::replace(&mut name, folded)
        } else {
            String::new()
        };
        let node = match key.as_ref() {
            "" => &mut self.user,
            MACHINE => &mut self.machine,
            path => match self.keys.get_mut(path) {
                Some(node) => node,
                None => return Ok(2),
            },
        };
        let values = &mut node.values;
        if op.starts_with("RegDelete") {
            if let Some(old) = values.remove(&name) {
                node.modified = timestamp();
                self.bytes -= old.data.len();
                self.values -= 1;
                self.touch();
                return Ok(0);
            }
            return Ok(2);
        }
        if setting {
            let ty = d as u32;
            let n = img.read64(sp + 48)? as u32 as usize;
            let input = img.read64(sp + 40)?;
            let text = matches!(ty, 1 | 2 | 7);
            if c as u32 != 0
                || n > MAX_BYTES
                || input == 0 && n != 0
                || wide && text && !n.is_multiple_of(2)
            {
                return Ok(87);
            }
            let old = values.get(&name);
            let size = if text && !wide { n * 2 } else { n };
            let next = self.bytes - old.map_or(0, |v| v.data.len()) + size;
            if next > MAX_BYTES || self.values >= MAX_VALUES && old.is_none() {
                return Ok(8);
            }
            let bytes = if n == 0 {
                &[][..]
            } else {
                let p = img.offset(input, n)?;
                &img.mem[p..p + n]
            };
            let data = if text && !wide {
                bytes
                    .iter()
                    .flat_map(|&c| cp1252_decode(c).to_le_bytes())
                    .collect()
            } else {
                bytes.to_vec()
            };
            self.bytes = next;
            self.values += usize::from(old.is_none());
            let same = old.is_some_and(|v| v.ty == ty && v.data == data);
            let original = old.map_or(original, |v| v.name.clone());
            values.insert(
                name,
                Value {
                    ty,
                    name: original,
                    data,
                },
            );
            node.modified = timestamp();
            if !same {
                self.touch();
            }
            return Ok(0);
        }
        let Some(value) = values.get(&name) else {
            return Ok(2);
        };
        let (ty, out, len) = if get {
            (
                img.read64(sp + 40)?,
                img.read64(sp + 48)?,
                img.read64(sp + 56)?,
            )
        } else {
            (d, img.read64(sp + 40)?, img.read64(sp + 48)?)
        };
        if len == 0 && out != 0 {
            return Ok(87);
        }
        let kind = if get && value.ty == 2 && d & 0x10000000 == 0 {
            1
        } else {
            value.ty
        };
        if get {
            let mask = d as u16;
            let flag = match kind {
                0..=4 => 1 << kind,
                7 => 32,
                11 => 64,
                _ => 0,
            };
            if mask != 0 && mask != 0xffff && mask & flag == 0 {
                return Ok(1630);
            }
            if kind == 3
                && (mask == 0x18 && value.data.len() != 4 || mask == 0x48 && value.data.len() != 8)
            {
                return Ok(1629);
            }
        }
        if ty != 0 {
            let p = img.writable(ty, 4)?;
            img.mem[p..p + 4].copy_from_slice(&kind.to_le_bytes());
        }
        if len == 0 {
            return Ok(0);
        }
        let p = img.writable(len, 4)?;
        let cap = u32::from_le_bytes(img.mem[p..p + 4].try_into().unwrap()) as usize;
        let text = matches!(kind, 1 | 2 | 7);
        let narrow = text && !wide;
        let size = if narrow {
            value.data.len() / 2
        } else {
            value.data.len()
        };
        let mut n = size;
        if get && text {
            let required = if kind == 7 { 2 } else { 1 };
            let zeros = value
                .data
                .as_chunks::<2>()
                .0
                .iter()
                .rev()
                .take(required)
                .take_while(|&&c| c == [0, 0])
                .count();
            n += (required - zeros) * if wide { 2 } else { 1 };
        }
        img.mem[p..p + 4].copy_from_slice(&(n as u32).to_le_bytes());
        if out != 0 && n > 0 {
            if n > cap {
                return Ok(234);
            }
            let q = img.writable(out, n)?;
            if narrow {
                for (dst, unit) in img.mem[q..q + size]
                    .iter_mut()
                    .zip(value.data.as_chunks::<2>().0)
                {
                    *dst = cp1252_encode(u16::from_le_bytes(*unit)).unwrap_or(b'?');
                }
            } else {
                img.mem[q..q + size].copy_from_slice(&value.data);
            }
            img.mem[q + size..q + n].fill(0);
        }
        Ok(0)
    }
}

#[test]
fn cp1252_round_trip_and_atomic_key_budget() {
    for c in 0..=u8::MAX {
        assert_eq!(cp1252_encode(cp1252_decode(c)), Some(c));
    }
    let mut vm = crate::tests::vm(&[0xc3]);
    let mut registry = Registry::default();
    let id = vm.image.stack - 1024;
    let key = id + 32;
    vm.image
        .put64(key, u64::from_le_bytes(*b"A\\B\\C\0\0\0"))
        .unwrap();
    for i in 0..MAX_KEYS - 2 {
        registry.tree.keys.insert(i.to_string(), Key::default());
    }
    vm.cpu.gpr[1] = USER as u64;
    vm.cpu.gpr[2] = key;
    vm.cpu.gpr[8] = id;
    assert_eq!(
        registry.call(&mut vm.image, &vm.cpu, "RegCreateKeyA"),
        Ok(8)
    );
    assert!(!registry.tree.keys.contains_key("a"));
    registry.tree.keys.remove("0");
    assert_eq!(
        registry.call(&mut vm.image, &vm.cpu, "RegCreateKeyA"),
        Ok(0)
    );
    assert!(registry.tree.keys.contains_key(r"a\b\c"));
    assert_eq!(registry.tree.keys.len(), MAX_KEYS);
    vm.cpu.gpr[1] = 0x123480000001;
    assert_eq!(registry.call(&mut vm.image, &vm.cpu, "RegOpenKeyA"), Ok(6));
}

#[test]
fn child_ranges_are_direct_and_partition_virtual_roots() {
    let mut registry = Registry::default();
    registry.add_display(r"{test}\0000", "virtual", 1);
    registry
        .tree
        .insert_path("", r"ab\c\d", r"Ab\C\D", String::new());
    registry
        .tree
        .insert_path("", r"ab-1\sub", r"Ab-1\sub", String::new());
    registry
        .tree
        .insert_path("ab", r"ab\ef", "Ef", String::from("leaf"));
    registry
        .tree
        .insert_path("", r"ab1\extra", r"AB1\extra", String::new());
    let names = |key: &str| {
        registry
            .tree
            .children(key)
            .map(|v| v.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(""), ["Ab", "Ab-1", "AB1"]);
    assert_eq!(names("ab"), ["C", "Ef"]);
    assert_eq!(names(MACHINE), ["System"]);
    assert_eq!(
        names("\0machine\\system\\currentcontrolset\\control\\class\\{test}"),
        ["0000"]
    );
    assert_eq!(registry.tree.node(r"ab\ef").unwrap().class, "leaf");
}

#[test]
fn metadata_aliases_require_the_right_dll_and_validate_guest_pointers() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let sp = img.stack - 1024;
    let mut cpu = Cpu::default();
    let mut call = |dll: &str, op: &str, index: u64, name: u64, len: u64| {
        cpu.gpr[4] = sp;
        cpu.gpr[1] = 0xffff_ffff_8000_0001;
        cpu.gpr[2] = index;
        cpu.gpr[8] = name;
        cpu.gpr[9] = len;
        sys.call(&format!("{dll}!{op}"), &mut cpu, &mut img, false, &[])
            .map(|_| cpu.gpr[0])
    };
    for dll in [
        "kernelbase.dll",
        "advapi32.dll",
        "api-ms-win-core-registry-l1-1-0.dll",
    ] {
        for op in ["RegQueryInfoKeyW", "RegQueryInfoKeyA"] {
            assert_eq!(call(dll, op, 0, 0, 0), Ok(0));
            assert_eq!(call(dll, op, 0, u64::MAX, 0), Ok(998));
            assert_eq!(call(dll, op, 0, 0, 1), Ok(87));
        }
        for op in ["RegEnumKeyExA", "RegEnumKeyExW"] {
            assert_eq!(call(dll, op, u32::MAX.into(), 0, 0), Ok(259));
        }
    }
    assert_eq!(call("kernelbase.dll", "RegEnumKeyA", 0, 0, 0), Ok(0));
    assert_eq!(call("unrelated.dll", "RegQueryInfoKeyA", 0, 0, 0), Ok(0));
    assert_eq!(img.read64(img.teb + 0x68).unwrap() as u32, 127);
}

#[test]
fn class_budget_failure_does_not_publish_ancestor_keys() {
    let mut vm = crate::tests::vm(&[0xc3]);
    let mut registry = Registry::default();
    registry.tree.bytes = MAX_BYTES - 1;
    let sp = vm.image.stack - 1024;
    vm.cpu.gpr[4] = sp;
    vm.cpu.gpr[1] = USER.into();
    vm.cpu.gpr[2] = sp + 128;
    vm.cpu.gpr[9] = sp + 144;
    vm.image
        .put64(sp + 128, u64::from_le_bytes(*b"A\\B\0\0\0\0\0"))
        .unwrap();
    vm.image.put64(sp + 144, u64::from(b'K')).unwrap();
    vm.image.put64(sp + 48, MAXIMUM_ALLOWED.into()).unwrap();
    vm.image.put64(sp + 64, sp + 160).unwrap();
    vm.image.put64(sp + 160, u64::MAX).unwrap();
    assert_eq!(
        registry.call(&mut vm.image, &vm.cpu, "RegCreateKeyExA"),
        Ok(8)
    );
    assert_eq!(vm.image.read64(sp + 160), Ok(0));
    assert!(registry.tree.keys.is_empty());
    assert!(registry.opens.with(|table, _| table.handles.is_empty()));
    registry.tree.bytes -= 1;
    assert_eq!(
        registry.call(&mut vm.image, &vm.cpu, "RegCreateKeyExA"),
        Ok(0)
    );
    assert_eq!(registry.tree.bytes, MAX_BYTES);
    assert_eq!(registry.tree.node(r"a\b").unwrap().class, "K");
    assert_eq!(registry.tree.node("a").unwrap().class, "");
}

#[test]
fn keyboard_layouts_match_supported_klids_and_return_typed_metadata() {
    let mut vm = crate::tests::vm(&[0xc3]);
    let mut sys = System::new(&vm.image);
    let sp = vm.image.stack - 1024;
    let (path, name, data, ty, len) = (sp + 128, sp + 320, sp + 384, sp + 512, sp + 528);
    vm.cpu.gpr[4] = sp;
    vm.cpu.gpr[1] = 0xffff_ffff_8000_0002;
    vm.cpu.gpr[2] = path;
    vm.cpu.gpr[8] = name;
    vm.cpu.gpr[9] = 2;
    vm.image.put64(sp + 40, ty).unwrap();
    vm.image.put64(sp + 48, data).unwrap();
    vm.image.put64(sp + 56, len).unwrap();
    let mut get = |id: &str, field: &str, cap: usize| {
        let sub = format!(r"SYSTEM\CurrentControlSet\Control\Keyboard Layouts\{id}");
        write_string(&mut vm.image, path, &sub, sub.len(), true).unwrap();
        write_string(&mut vm.image, name, field, field.len(), true).unwrap();
        number(&mut vm.image, len, cap).unwrap();
        let status = sys
            .registry
            .call(&mut vm.image, &vm.cpu, "RegGetValueW")
            .unwrap();
        if status == 2 {
            return (status, 0, String::new());
        }
        assert_eq!(length(&vm.image, ty), Ok(1));
        let n = length(&vm.image, len).unwrap();
        let value = if status == 0 {
            identifier(&vm.image, data, true, false).unwrap()
        } else {
            String::new()
        };
        (status, n, value)
    };
    for (id, text, file) in [
        ("00000409", "US", "KBDUS.DLL"),
        ("00020409", "United States-International", "KBDUSX.DLL"),
    ] {
        assert_eq!(
            get(id, "Layout Text", 64),
            (0, (text.len() + 1) * 2, text.to_owned())
        );
        assert_eq!(
            get(id, "LAYOUT file", 64),
            (0, (file.len() + 1) * 2, file.to_owned())
        );
    }
    assert_eq!(get("00000409", "Layout Id", 10).0, 2);
    assert_eq!(get("00020409", "Layout Id", 8), (234, 10, String::new()));
    assert_eq!(get("00020409", "layout id", 10), (0, 10, "0001".to_owned()));
    assert_eq!(get("0000040C", "Layout Text", 64).0, 2);
    let layouts = format!(r"{MACHINE}\system\currentcontrolset\control\keyboard layouts");
    assert_eq!(
        sys.registry
            .tree
            .children(&layouts)
            .map(|k| k.name.as_str())
            .collect::<Vec<_>>(),
        KLIDS
    );
    assert!(sys.registry.tree.children("").next().is_none());
    assert!(sys.module("kbdus.dll").is_none());
    assert!(sys.module("kbdusx.dll").is_none());
}

#[test]
fn keyboard_layouts_are_read_only_and_preserve_user_key_quota() {
    let mut vm = crate::tests::vm(&[0xc3]);
    let mut registry = Registry::default();
    registry.add_display(r"{test}\0000", "virtual", 1);
    let sp = vm.image.stack - 1024;
    let (path, handle) = (sp + 128, sp + 256);
    let key = r"System\CurrentControlSet\Control\Keyboard Layouts\00020409";
    write_string(&mut vm.image, path, key, key.len(), false).unwrap();
    vm.cpu.gpr[4] = sp;
    vm.cpu.gpr[1] = 0x80000002;
    vm.cpu.gpr[2] = path;
    vm.cpu.gpr[9] = SET.into();
    vm.image.put64(sp + 40, handle).unwrap();
    assert_eq!(
        registry.call(&mut vm.image, &vm.cpu, "RegOpenKeyExA"),
        Ok(5)
    );
    assert_eq!(vm.image.read64(handle), Ok(0));
    vm.cpu.gpr[9] = MAXIMUM_ALLOWED.into();
    assert_eq!(
        registry.call(&mut vm.image, &vm.cpu, "RegOpenKeyExA"),
        Ok(0)
    );
    vm.cpu.gpr[1] = vm.image.read64(handle).unwrap();
    write_string(&mut vm.image, path, "Layout Id", 9, false).unwrap();
    assert_eq!(
        registry.call(&mut vm.image, &vm.cpu, "RegDeleteValueA"),
        Ok(5)
    );
    assert_eq!(registry.call(&mut vm.image, &vm.cpu, "RegCloseKey"), Ok(0));
    assert_eq!(registry.tree.keys.len(), registry.tree.machine_keys);
    for i in 0..MAX_KEYS - 1 {
        registry.tree.keys.insert(i.to_string(), Key::default());
    }
    vm.cpu.gpr[1] = USER.into();
    vm.cpu.gpr[8] = handle;
    assert_eq!(
        registry.call(&mut vm.image, &vm.cpu, "RegCreateKeyA"),
        Ok(0)
    );
    write_string(&mut vm.image, path, "extra", 5, false).unwrap();
    assert_eq!(
        registry.call(&mut vm.image, &vm.cpu, "RegCreateKeyA"),
        Ok(8)
    );
}
