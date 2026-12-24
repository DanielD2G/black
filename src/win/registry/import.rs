//! Reads a user hive as Wine writes it into the registry that lives in memory.
//! It may belong to a Wine prefix, which is never written back, or be the one
//! that `hive` left when the guest last ran.
use super::{MAX_BYTES, MAX_KEYS, MAX_VALUES, Registry, Tree, Value};

/// Keys that describe the system that owns a prefix, not an application.
const SYSTEM: [&str; 4] = ["classes", "microsoft", "valve", "wine"];

/// Undoes the escapes of a quoted string and returns what follows its end.
fn unquote(text: &str) -> Option<(Vec<u16>, &str)> {
    let mut out = Vec::new();
    let mut rest = text.strip_prefix('"')?.chars();
    loop {
        let c = match rest.next()? {
            '"' => return Some((out, rest.as_str())),
            '\\' => match rest.next()? {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                '0' => '\0',
                'x' => {
                    let digits = rest
                        .as_str()
                        .bytes()
                        .take(4)
                        .take_while(u8::is_ascii_hexdigit)
                        .count();
                    let (hex, tail) = rest.as_str().split_at(digits);
                    out.push(u16::from_str_radix(hex, 16).ok()?);
                    rest = tail.chars();
                    continue;
                }
                c => c,
            },
            c => c,
        };
        out.extend_from_slice(c.encode_utf16(&mut [0; 2]));
    }
}

fn text(units: &[u16]) -> Vec<u8> {
    units
        .iter()
        .copied()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// The type and data after the equals sign of a value.
fn data(source: &str) -> Option<(u32, Vec<u8>)> {
    if source.starts_with('"') {
        return Some((1, text(&unquote(source)?.0)));
    }
    let (kind, body) = source.split_once(':')?;
    let (kind, ty) = match kind.split_once('(') {
        Some((kind, n)) => (kind, u32::from_str_radix(n.strip_suffix(')')?, 16).ok()?),
        None => (kind, 3),
    };
    match kind {
        "dword" => Some((
            4,
            u32::from_str_radix(body, 16).ok()?.to_le_bytes().to_vec(),
        )),
        "str" => Some((ty, text(&unquote(body)?.0))),
        "hex" => body
            .split(',')
            .map(str::trim)
            .filter(|b| !b.is_empty())
            .map(|b| u8::from_str_radix(b, 16).ok())
            .collect::<Option<Vec<_>>>()
            .map(|bytes| (ty, bytes)),
        _ => None,
    }
}

impl Registry {
    /// Of a hive that is not `ours`, only the settings of applications count.
    pub(super) fn import(&mut self, hive: &str, ours: bool) {
        self.opens.with(|table, _| {
            table.invalidate();
            self.tree.import(hive, ours);
        })
    }
}

impl Tree {
    fn import(&mut self, hive: &str, ours: bool) {
        let mut key: Option<String> = None;
        let mut lines = hive.lines();
        while let Some(line) = lines.next() {
            if let Some(name) = line.strip_prefix('[') {
                key = name.rsplit_once(']').and_then(|(name, _)| {
                    let quoted = format!("\"{name}\"");
                    self.import_key(&String::from_utf16_lossy(&unquote(&quoted)?.0), ours)
                });
                continue;
            }
            let Some(key) = &key else { continue };
            if let Some(class) = line.strip_prefix("#class=") {
                if let Some(node) = self.keys.get_mut(key)
                    && let Some((class, _)) = unquote(class)
                {
                    self.bytes += class.len() * 2;
                    node.class = String::from_utf16_lossy(&class);
                }
                continue;
            }
            let (name, rest) = if let Some(rest) = line.strip_prefix('@') {
                (String::new(), rest)
            } else if let Some((name, rest)) = unquote(line) {
                (String::from_utf16_lossy(&name), rest)
            } else {
                continue;
            };
            let Some(source) = rest.strip_prefix('=') else {
                continue;
            };
            let mut source = source.to_owned();
            while source.ends_with(",\\") {
                source.pop();
                source.push_str(lines.next().unwrap_or_default().trim_start());
            }
            let Some((ty, data)) = data(&source) else {
                continue;
            };
            if self.bytes + data.len() > MAX_BYTES || self.values == MAX_VALUES {
                return;
            }
            self.bytes += data.len();
            let value = Value {
                ty,
                name: name.clone(),
                data,
            };
            let node = match key.as_str() {
                "" => &mut self.user,
                key => self.keys.get_mut(key).unwrap(),
            };
            match node.values.insert(name.to_lowercase(), value) {
                Some(old) => self.bytes -= old.data.len(),
                None => self.values += 1,
            }
        }
    }

    fn import_key(&mut self, name: &str, ours: bool) -> Option<String> {
        let path = name.to_lowercase();
        if !ours {
            let vendor = path.strip_prefix(r"software\")?.split('\\').next()?;
            if SYSTEM.contains(&vendor) {
                return None;
            }
        } else if path.is_empty() {
            return Some(path);
        }
        let depth = path.matches('\\').count();
        if path
            .split('\\')
            .any(|part| part.is_empty() || part.contains('\0'))
            || depth > 32
            || self.keys.len() - self.machine_keys + depth + 1 > MAX_KEYS
        {
            return None;
        }
        self.insert_path("", &path, name, String::new());
        Some(path)
    }
}

#[test]
fn imports_application_settings_and_skips_the_system() {
    let mut registry = Registry::default();
    registry.import(
        "WINE REGISTRY Version 2\n;; comment\n\n\
         [Software\\\\Wine\\\\Drivers] 1\n\"Audio\"=\"none\"\n\n\
         [Software\\\\Studio\\\\Director's Cut\\\\Graphics] 1797222529\n#time=1dd\n\
         \"Quality\"=dword:0000010a\n@=\"a\\\\b\\\"\\x00e9\"\n\
         \"Blob\"=hex:01,02,\\\n  03\n\"Path\"=str(2):\"%USERPROFILE%\"\n\"bad\"=what\n",
        false,
    );
    let tree = &registry.tree;
    assert!(tree.node(r"software\wine").is_none());
    let node = tree
        .node(r"software\studio\director's cut\graphics")
        .unwrap();
    assert_eq!(node.name, "Graphics");
    let value = |name: &str| (node.values[name].ty, node.values[name].data.clone());
    assert_eq!(value("quality"), (4, vec![10, 1, 0, 0]));
    assert_eq!(value("blob"), (3, vec![1, 2, 3]));
    assert_eq!(value("path").0, 2);
    let expected: Vec<u8> = "a\\b\"é\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert_eq!(value(""), (1, expected));
    assert_eq!(tree.values, 4);
}
