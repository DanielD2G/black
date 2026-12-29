//! Keeps on disk the settings that a guest leaves in the registry of its user.
//! The folder of saves has them all in one file, written as Wine does.
use super::*;
use crate::win::files::saves::{Link, REST};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const FILE: &str = "user.reg";

/// Text between quotes, or between the brackets of a key.
fn escape(out: &mut String, units: impl Iterator<Item = u16>) {
    for unit in units {
        match char::from_u32(unit.into()) {
            Some('\n') => out.push_str("\\n"),
            Some('\r') => out.push_str("\\r"),
            Some('\t') => out.push_str("\\t"),
            Some(c @ ('\\' | '"' | '[' | ']')) => out.extend(['\\', c]),
            Some(c @ ' '..='~') => out.push(c),
            _ => write!(out, "\\x{unit:04x}").unwrap(),
        }
    }
}

fn quote(out: &mut String, units: impl Iterator<Item = u16>) {
    out.push('"');
    escape(out, units);
    out.push('"');
}

/// The units of a string that only has a null where it ends.
fn text(data: &[u8]) -> Option<impl Iterator<Item = u16>> {
    let (units, rest) = data.as_chunks::<2>();
    let (end, units) = units.split_last()?;
    (rest.is_empty() && *end == [0, 0] && !units.contains(&[0, 0]))
        .then(|| units.iter().map(|&unit| u16::from_le_bytes(unit)))
}

impl Value {
    fn write(&self, out: &mut String) {
        if self.name.is_empty() {
            out.push('@');
        } else {
            quote(out, self.name.encode_utf16());
        }
        out.push('=');
        match (self.ty, &self.data[..], text(&self.data)) {
            (1, _, Some(units)) => quote(out, units),
            (2, _, Some(units)) => {
                out.push_str("str(2):");
                quote(out, units);
            }
            (4, &[a, b, c, d], _) => {
                write!(out, "dword:{:08x}", u32::from_le_bytes([a, b, c, d])).unwrap()
            }
            (ty, data, _) => {
                match ty {
                    3 => out.push_str("hex:"),
                    ty => write!(out, "hex({ty:x}):").unwrap(),
                }
                for (i, byte) in data.iter().enumerate() {
                    let comma = if i == 0 { "" } else { "," };
                    write!(out, "{comma}{byte:02x}").unwrap();
                }
            }
        }
        out.push('\n');
    }
}

impl Tree {
    /// The path as the guest spelled it, unless the key is volatile.
    fn spelled(&self, path: &str) -> Option<String> {
        let ends = path.match_indices('\\').map(|(i, _)| i);
        let mut out = String::with_capacity(path.len());
        for end in ends.chain([path.len()]) {
            let node = self.keys.get(&path[..end])?;
            if node.volatile {
                return None;
            }
            if !out.is_empty() {
                out.push('\\');
            }
            out.push_str(&node.name);
        }
        Some(out)
    }

    fn export(&self) -> String {
        let mut out = String::from("WINE REGISTRY Version 2\n");
        let user = [(String::new(), &self.user)];
        let keys = self
            .keys
            .iter()
            .filter(|(path, _)| !path.starts_with(MACHINE))
            .filter_map(|(path, node)| Some((self.spelled(path)?, node)));
        for (path, node) in user.into_iter().chain(keys) {
            out.push_str("\n[");
            escape(&mut out, path.encode_utf16());
            out.push_str("]\n");
            if !node.class.is_empty() {
                out.push_str("#class=");
                quote(&mut out, node.class.encode_utf16());
                out.push('\n');
            }
            for value in node.values.values() {
                value.write(&mut out);
            }
        }
        out
    }
}

impl Registry {
    /// Reads what the guest left when it last ran, and keeps on disk what it
    /// changes from now on. The settings of a prefix go below those, or above
    /// if another program wrote them since.
    pub(in crate::win) fn restore(&mut self, prefix: Option<PathBuf>, link: Option<Arc<Link>>) {
        let read = |path: &Path| {
            let hive = std::fs::read(path).ok()?;
            let time = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
            Some((time, String::from_utf8_lossy(&hive).into_owned()))
        };
        let ours = link.as_ref().and_then(|link| read(&link.noted(FILE)));
        let theirs = prefix
            .and_then(|path| read(&path))
            .filter(|(time, _)| ours.as_ref().is_none_or(|(ours, _)| time > ours));
        for (hive, mine) in [(ours, true), (theirs, false)] {
            if let Some((_, hive)) = hive {
                self.import(&hive, mine);
            }
        }
        self.link = link;
    }

    /// Queue the settings once the guest stops changing them.
    pub(in crate::win) fn sweep(&mut self) {
        let now = timestamp();
        if self.tree.changed.is_some_and(|(first, last)| {
            now.saturating_sub(last) >= REST[0] || now.saturating_sub(first) >= REST[2]
        }) {
            self.save();
        }
    }

    fn save(&mut self) -> bool {
        let Some(link) = &self.link else { return false };
        let changed = self.tree.changed.take().is_some();
        if changed {
            link.note(FILE, self.tree.export());
        }
        changed
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        if !std::thread::panicking()
            && self.save()
            && self.link.as_ref().is_some_and(|link| !link.flush())
        {
            eprintln!("compat settings incomplete at exit");
        }
    }
}

#[test]
fn a_hive_reads_back_as_it_was() {
    let mut registry = Registry::default();
    let tree = &mut registry.tree;
    let utf16 =
        |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    let values = [
        ("", 1, utf16("C:\\a \"b\"\n\r\té\u{1f600}\0")),
        ("Expand [1]", 2, utf16("%PATH%\0")),
        ("Many", 7, utf16("a\0b\0\0")),
        ("Unended", 1, utf16("abc")),
        ("Inner", 1, utf16("a\0b\0")),
        ("Odd", 1, vec![65, 0, 0]),
        ("Empty", 1, vec![]),
        ("None", 0, vec![1]),
        ("Blob", 3, vec![0, 255]),
        ("No blob", 3, vec![]),
        ("Number", 4, 0x10a_u32.to_le_bytes().to_vec()),
        ("Short", 4, vec![1]),
        ("Long", 11, vec![1, 2, 3, 4, 5, 6, 7, 8]),
        ("Ünï,\\", 1, utf16("x,\\\0")),
    ];
    let fill = |node: &mut Key| {
        for (name, ty, data) in &values {
            let value = Value {
                ty: *ty,
                name: name.to_string(),
                data: data.clone(),
            };
            node.values.insert(name.to_lowercase(), value);
        }
    };
    let game = r"software\studio [x]\director's cut";
    tree.insert_path(
        "",
        game,
        r"Software\Studio [x]\Director's Cut",
        "K\"".into(),
    );
    // What the guest itself keeps in the keys of the system is its own.
    let system = r"software\microsoft\game";
    tree.insert_path("", system, r"Software\Microsoft\Game", String::new());
    tree.insert_path(
        "",
        r"software\now\below",
        r"Software\Now\Below",
        String::new(),
    );
    tree.keys.get_mut(r"software\now").unwrap().volatile = true;
    tree.machine_key(r"System\Machine");
    fill(tree.keys.get_mut(game).unwrap());
    fill(&mut tree.user);
    let hive = tree.export();

    let mut again = Registry::default();
    again.import(&hive, true);
    let tree = &again.tree;
    for path in ["", game] {
        let node = tree.node(path).unwrap();
        assert_eq!(node.values.len(), values.len());
        for (name, ty, data) in &values {
            let value = &node.values[&name.to_lowercase()];
            assert_eq!((&*value.name, value.ty, &value.data), (*name, *ty, data));
        }
    }
    assert_eq!(tree.node(game).unwrap().class, "K\"");
    assert_eq!(tree.node(game).unwrap().name, "Director's Cut");
    assert!(tree.node(system).is_some());
    assert!(tree.node(r"software\now").is_none());
    assert_eq!(tree.machine_keys, 0);
    assert_eq!(tree.keys.len(), 5);
    assert_eq!(tree.values, values.len() * 2);
    assert!(tree.changed.is_none());
    assert_eq!(tree.export(), hive);
}
