//! The types of the Windows API in both modes, read from `signatures.txt`.
//! `tools/wow-signatures` describes the format and makes the file.
use crate::hash::Numbers;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::LazyLock;

const TEXT: &str = include_str!("signatures.txt");
/// Made by `tools/wow-steam`, with a few numbers that the other file leaves free.
pub(crate) static STEAM: &str = include_str!("steam.txt");
pub(super) const STEAM_RESULT: u32 = 9001;
pub(super) const STEAM_EVENT: u32 = 9002;
pub(super) const STEAM_SIZE: u32 = 9003;
pub(super) const STEAM_CONTEXT: u32 = 9004;

static FUNCTIONS: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
    TEXT.lines()
        .chain(STEAM.lines())
        .filter_map(|line| line.strip_prefix("F ")?.split_once(' '))
        .collect()
});

/// The names of all functions of the Windows API.
pub(crate) fn names() -> impl Iterator<Item = &'static str> {
    FUNCTIONS.keys().copied()
}

/// The types of a function, by its name.
pub(super) fn function(name: &str) -> Option<&'static str> {
    // psapi.h gives its own the names that they have in kernel32.
    let renamed = || FUNCTIONS.get(format!("K32{name}").as_str());
    FUNCTIONS.get(name).or_else(renamed).copied()
}

/// How a value crosses between the modes.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Type {
    Void,
    /// Four bytes, in a register of any size.
    Int,
    Long,
    Float,
    Double,
    /// A handle, a size or a pointer to something equal in both modes.
    Word,
    Key,
    /// A GUID, which often names the interface of the next output.
    Guid,
    /// A structure by value: equal in both, or not.
    Bytes(u32),
    Value(u32),
    /// Pointer to structures that differ.
    Struct {
        id: u32,
        writable: bool,
        count: Count,
    },
    /// Pointer to values of the size of a pointer.
    Words {
        kind: Element,
        writable: bool,
        count: Count,
    },
    Object(u32),
    Callback(u32),
    CriticalSection,
    /// A lock of one word that Windows initializes to zero.
    Lock,
    List,
    Overlapped,
    /// The size of a structure that differs.
    SizeOf(u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Element {
    Word,
    /// A void pointer, an object if a GUID said which one.
    Any,
    Object(u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Count {
    One,
    Parameter(u8),
    /// Behind a pointer.
    Indirect(u8),
    Bytes(u8),
    /// Subresources of the texture that parameter 1 describes.
    Texture(u8),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Convention {
    Standard,
    C,
    Fast,
    This,
}

#[derive(Debug)]
pub(super) struct Signature {
    pub convention: Convention,
    pub result: Type,
    pub parameters: Vec<Type>,
    pub variadic: bool,
}

#[derive(Clone, Debug)]
pub(super) enum Field {
    Bytes(u32),
    Word,
    Callback(u32),
    Size,
    /// Array of structures, with its length at an offset of the 32-bit one.
    Array(u32, u32),
    /// What a VARIANT holds, by the type in its first word.
    Value,
}

#[derive(Debug)]
pub(super) struct Structure {
    pub name: &'static str,
    /// Bytes in a 32-bit and in a 64-bit program.
    pub sizes: [u32; 2],
    /// Offsets in both. None if the headers have no fixed layout.
    pub fields: Option<Vec<([u32; 2], Field)>>,
}

impl Structure {
    /// Whether it starts with its size, which says its version.
    pub fn sized(&self) -> bool {
        matches!(self.fields.as_deref(), Some([(_, Field::Size), ..]))
    }

    /// The 64-bit size of an older version, which ends where a later field begins
    /// or inside a block of bytes.
    #[cold]
    pub fn older(&self, size: u32) -> u32 {
        let fields = self.fields.iter().flatten().map(|(at, _)| *at);
        let last = fields.filter(|at| at[0] <= size).max_by_key(|at| at[0]);
        // The compiler fills up a structure with pointers.
        last.map_or(size, |[narrow, wide]| {
            (wide + size - narrow).next_multiple_of(8)
        })
    }

    /// The fields that lie in its first `size` bytes of a 32-bit program. A
    /// block of bytes can end there.
    pub fn until(&self, size: u32) -> impl Iterator<Item = ([u32; 2], Field)> {
        self.fields.iter().flatten().filter_map(move |(at, field)| {
            let field = match (size.checked_sub(at[0])?, field) {
                (rest @ 1.., Field::Bytes(n)) => Field::Bytes(rest.min(*n)),
                (4.., field) => field.clone(),
                _ => return None,
            };
            Some((*at, field))
        })
    }
}

#[derive(Debug)]
pub(super) struct Interface {
    pub name: &'static str,
    /// Methods in the order of the table, the inherited ones first.
    pub methods: Vec<(&'static str, Rc<Signature>)>,
}

/// Lines are only taken apart on their first use. A program calls a few
/// hundred of the functions here.
pub(super) struct Types {
    structures: Vec<&'static str>,
    structure_names: HashMap<&'static str, u32>,
    parsed: Numbers<u32, Rc<Structure>>,
    callbacks: Numbers<u32, &'static str>,
    signatures: Numbers<u32, Rc<Signature>>,
    interfaces: Vec<Declaration>,
    names: HashMap<&'static str, u32>,
    guids: Numbers<u128, u32>,
    tables: Numbers<u32, Rc<Interface>>,
}

struct Declaration {
    name: &'static str,
    base: &'static str,
    methods: Vec<&'static str>,
}

impl Types {
    pub(super) fn new() -> Self {
        let mut types = Self {
            structures: Vec::new(),
            structure_names: HashMap::new(),
            parsed: Numbers::default(),
            callbacks: Numbers::default(),
            signatures: Numbers::default(),
            interfaces: Vec::new(),
            names: HashMap::new(),
            guids: Numbers::default(),
            tables: Numbers::default(),
        };
        for line in TEXT.lines().chain(STEAM.lines()) {
            let Some((kind, rest)) = line.split_once(' ') else {
                continue;
            };
            let (name, tail) = rest.split_once(' ').unwrap_or((rest, ""));
            match kind {
                "S" => {
                    let id = types.structures.len() as u32;
                    types.structure_names.insert(name, id);
                    types.structures.push(rest);
                }
                "T" => {
                    if let Ok(n) = name.parse() {
                        types.callbacks.insert(n, tail);
                    }
                }
                "I" => {
                    let id = types.interfaces.len() as u32;
                    let (guid, base) = tail.split_once(' ').unwrap_or((tail, "-"));
                    types.names.insert(name, id);
                    if let Ok(guid) = u128::from_str_radix(guid, 16) {
                        types.guids.insert(guid, id);
                    }
                    types.interfaces.push(Declaration {
                        name,
                        base,
                        methods: Vec::new(),
                    });
                }
                "M" => {
                    if let Some(last) = types.interfaces.last_mut() {
                        last.methods.push(rest);
                    }
                }
                _ => {}
            }
        }
        for (guid, name) in ALIASES {
            if let Some(&id) = types.names.get(name) {
                types.guids.insert(guid, id);
            }
        }
        types
    }

    pub(super) fn function(&self, name: &str) -> Option<Rc<Signature>> {
        function(name).map(|line| Rc::new(self.parse(line)))
    }

    pub(super) fn callback(&mut self, id: u32) -> Option<Rc<Signature>> {
        if let Some(found) = self.signatures.get(&id) {
            return Some(found.clone());
        }
        let signature = Rc::new(self.parse(self.callbacks.get(&id)?));
        self.signatures.insert(id, signature.clone());
        Some(signature)
    }

    pub(super) fn structure(&mut self, id: u32) -> Option<Rc<Structure>> {
        if let Some(found) = self.parsed.get(&id) {
            return Some(found.clone());
        }
        let structure = Rc::new(structure(self.structures.get(id as usize)?)?);
        self.parsed.insert(id, structure.clone());
        Some(structure)
    }

    pub(super) fn by_guid(&self, guid: u128) -> Option<u32> {
        self.guids.get(&guid).copied()
    }

    pub(super) fn named(&self, name: &str) -> Option<u32> {
        self.names.get(name).copied()
    }

    pub(super) fn interface(&mut self, id: u32) -> Option<Rc<Interface>> {
        if let Some(found) = self.tables.get(&id) {
            return Some(found.clone());
        }
        let declaration = self.interfaces.get(id as usize)?;
        // Headers for C repeat the methods of the base.
        let complete = declaration
            .methods
            .first()
            .is_some_and(|m| m.starts_with("QueryInterface "));
        let mut methods = if complete || declaration.base == declaration.name {
            Vec::new()
        } else if let Some(base) = self.named(declaration.base) {
            self.interface(base)?.methods.clone()
        } else {
            Vec::new()
        };
        let declaration = &self.interfaces[id as usize];
        for method in &declaration.methods {
            let (name, tail) = method.split_once(' ')?;
            methods.push((name, Rc::new(self.parse(tail))));
        }
        let table = Rc::new(Interface {
            name: declaration.name,
            methods,
        });
        self.tables.insert(id, table.clone());
        Some(table)
    }

    pub(super) fn structure_named(&self, name: &str) -> Option<u32> {
        self.structure_names.get(name).copied()
    }

    pub(super) fn parse(&self, line: &str) -> Signature {
        let mut words = line.split(' ');
        let head = words.next().unwrap_or("cv");
        let (convention, result) = head.split_at(1);
        let mut parameters = Vec::new();
        let mut variadic = false;
        for word in words {
            if word.starts_with('@') {
                // What the native client of Steam takes.
                break;
            } else if word == "." {
                variadic = true;
            } else {
                parameters.push(self.kind(word));
            }
        }
        Signature {
            convention: match convention {
                "s" => Convention::Standard,
                "x" => Convention::Fast,
                "t" => Convention::This,
                _ => Convention::C,
            },
            result: self.kind(result),
            parameters,
            variadic,
        }
    }

    fn kind(&self, word: &str) -> Type {
        let (word, count) = match word.split_once('#') {
            Some((word, count)) => (word, counter(count)),
            None => (word, Count::One),
        };
        let (letter, rest) = word.split_at(1);
        let id = || rest.parse().unwrap_or(u32::MAX);
        match letter {
            "v" => Type::Void,
            "i" => Type::Int,
            "l" => Type::Long,
            "f" => Type::Float,
            "d" => Type::Double,
            "r" => Type::Key,
            "g" => Type::Guid,
            "V" => Type::Bytes(id()),
            "W" => Type::Value(id()),
            // Objects of the runtime library and of the directory service,
            // which only they look into, and contexts and arrays, which are
            // known by their address and already have the layout of the program.
            "S" | "R"
                if [
                    "_iobuf",
                    "localeinfo_struct",
                    "ldap",
                    "ldapmsg",
                    "berelement",
                    "_CERT_CONTEXT",
                    "tagSAFEARRAY",
                ]
                .iter()
                .any(|name| self.structure_names.get(name) == Some(&id())) =>
            {
                Type::Word
            }
            "S" | "R" => Type::Struct {
                id: id(),
                writable: letter == "S",
                count,
            },
            "P" | "Q" => Type::Words {
                kind: match rest.split_at(1) {
                    ("v", _) => Element::Any,
                    ("c", name) => self.named(name).map_or(Element::Word, Element::Object),
                    _ => Element::Word,
                },
                writable: letter == "P",
                count,
            },
            "c" => self.named(rest).map_or(Type::Word, Type::Object),
            "K" => Type::Callback(id()),
            "X" => Type::CriticalSection,
            "Y" => Type::Lock,
            "Z" => Type::List,
            "O" => Type::Overlapped,
            "z" => Type::SizeOf(id()),
            _ => Type::Word,
        }
    }
}

fn counter(text: &str) -> Count {
    let number = |s: &str| s.parse().unwrap_or(0);
    match text.split_at(1) {
        ("*", k) => Count::Indirect(number(k)),
        ("b", k) => Count::Bytes(number(k)),
        ("T", k) => Count::Texture(number(k)),
        _ => Count::Parameter(number(text)),
    }
}

fn structure(line: &'static str) -> Option<Structure> {
    let mut words = line.split(' ');
    let name = words.next()?;
    let sizes = [words.next()?.parse().ok()?, words.next()?.parse().ok()?];
    let known = words.next()? == "ok";
    let fields = known.then(|| {
        words
            .filter_map(|word| {
                let mut parts = word.splitn(3, ',');
                let offsets = [parts.next()?.parse().ok()?, parts.next()?.parse().ok()?];
                let (letter, rest) = parts.next()?.split_at(1);
                let field = match letter {
                    "b" => Field::Bytes(rest.parse().ok()?),
                    "K" => Field::Callback(rest.parse().ok()?),
                    "z" => Field::Size,
                    "N" => {
                        let (id, at) = rest.split_once('@')?;
                        Field::Array(id.parse().ok()?, at.parse().ok()?)
                    }
                    "v" => Field::Value,
                    _ => Field::Word,
                };
                Some((offsets, field))
            })
            .collect()
    });
    Some(Structure {
        name,
        sizes,
        fields,
    })
}

// Versions with other GUIDs and the methods of the ones in the headers.
const ALIASES: [(u128, &str); 1] = [(0x60d8dac8_5aa1_4e8e_b597_2f5e2883d484, "IXAudio2")];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn functions_structures_and_tables_follow_the_headers() {
        let mut types = Types::new();
        let create = types.function("CreateFileW").unwrap();
        assert_eq!(create.convention, Convention::Standard);
        assert_eq!(create.parameters.len(), 7);
        let Type::Struct { id, .. } = create.parameters[3] else {
            panic!("{create:?}");
        };
        let security = types.structure(id).unwrap();
        assert_eq!(
            (security.name, security.sizes),
            ("_SECURITY_ATTRIBUTES", [12, 24])
        );
        assert!(types.function("printf").unwrap().variadic);

        let id = types
            .by_guid(0x310d36a0_d2e7_4c0a_aa04_6a9d23b8886a)
            .unwrap();
        let chain = types.interface(id).unwrap();
        assert_eq!(chain.name, "IDXGISwapChain");
        assert_eq!(chain.methods[8].0, "Present");
        assert_eq!(chain.methods[9].0, "GetBuffer");
        let id = types.named("IDirectInput8W").unwrap();
        assert_eq!(types.interface(id).unwrap().methods[3].0, "CreateDevice");
    }

    #[test]
    fn a_guid_gives_the_whole_table_of_older_interfaces() {
        let mut types = Types::new();
        // Each with its last method.
        let expected = "
            279afa85498111cea5210020af0be560 IDirectSoundBuffer 21 Restore
            6825a44975244d82920f50e36ab3ab1e IDirectSoundBuffer8 24 GetObjectInPath
            b021078389cd11d0af0800a0c925cd16 IDirectSoundNotify 4 SetNotificationPositions
            279afa84498111cea5210020af0be560 IDirectSound3DListener 18 CommitDeferredSettings
            279afa86498111cea5210020af0be560 IDirectSound3DBuffer 21 SetVelocity
            8bd28edf50db4e92a2bd445488d1ed42 IDirectSoundFXEcho 5 GetAllParameters
            c03ca9fefe904204807882334cd177da IDirectSoundFXParamEq 5 GetAllParameters
            d616f352d62211ceaac50020af0b99a3 IDirectSoundFXGargle 5 GetAllParameters
            15e65ec03b9c11d2b92f00609797ea5b IDirectDraw7 30 EvaluateMode
            06675a803b9b11d2b92f00609797ea5b IDirectDrawSurface7 49 GetLOD
            6c14db85a73311cea5210020af0be560 IDirectDrawClipper 9 SetHWnd
            56a868b20ad411ceb03a0020af0ba770 IMediaPosition 18 CanSeekBackward
            329bb360f6ea11d1903800a0c9697298 IBasicVideo2 40 GetPreferredAspectRatio
            bf798031483a4da2aa995d64ed369700 IDirectInput8W 11 ConfigureDevices
            8bcf1f589fe745838ac6e2adc465c8bb IXAudio2_7 16 SetDebugConfiguration
            60d8dac85aa14e8eb5972f5e2883d484 IXAudio2 13 SetDebugConfiguration
            2b02e3cf2e0b4ec3be451b2a3fe7210d IXAudio2 13 SetDebugConfiguration
        ";
        for line in expected.trim().lines() {
            let words: Vec<_> = line.split_whitespace().collect();
            let [guid, name, count, method] = words[..] else {
                panic!("{line}");
            };
            let guid = u128::from_str_radix(guid, 16).unwrap();
            let table = types.by_guid(guid).and_then(|id| types.interface(id));
            let table = table.unwrap_or_else(|| panic!("no table for {name}"));
            assert_eq!(table.name, name);
            assert_eq!(table.methods.len().to_string(), count, "{name}");
            assert_eq!(table.methods.last().unwrap().0, method);
        }
        // The voices and callbacks of XAudio2 are objects, not structures.
        let voice = types.named("IXAudio2SourceVoice").unwrap();
        let (name, matrix) = &types.interface(voice).unwrap().methods[16];
        assert_eq!(*name, "SetOutputMatrix");
        let voice = types.named("IXAudio2Voice").unwrap();
        assert_eq!(matrix.parameters[1], Type::Object(voice));
    }

    #[test]
    fn older_versions_of_a_structure_have_their_own_size() {
        let mut types = Types::new();
        for (name, small, large) in [
            ("_DSBUFFERDESC", 20, 24),
            ("DIEFFECT", 52, 72),
            ("tagOFNW", 76, 136),
            ("tagMENUITEMINFOW", 44, 72),
            ("_NOTIFYICONDATAW", 152, 168),
            ("_NOTIFYICONDATAW", 936, 952),
            ("_NOTIFYICONDATAW", 952, 968),
            // No version at all, and it does not become one.
            ("_DSBUFFERDESC", 16, 16),
            ("_DSBUFFERDESC", 0, 0),
        ] {
            let id = types.structure_named(name).unwrap();
            let found = types.structure(id).unwrap();
            assert_eq!(found.older(small), large, "{name} {small}");
        }
    }

    #[test]
    fn an_older_version_has_none_of_the_later_fields() {
        let mut types = Types::new();
        let id = types.structure_named("_DSBUFFERDESC").unwrap();
        let found = types.structure(id).unwrap();
        let until = |size| -> Vec<_> {
            let length = |field| match field {
                Field::Bytes(n) => n,
                _ => 4,
            };
            let fields = found.until(size);
            fields.map(|(at, field)| (at[0], length(field))).collect()
        };
        assert!(found.sized());
        assert_eq!(until(36), [(0, 4), (4, 12), (16, 4), (20, 16)]);
        assert_eq!(until(20), [(0, 4), (4, 12), (16, 4)]);
        // No version ends in a pointer, but a program can say so.
        assert_eq!(until(18), [(0, 4), (4, 12)]);
        assert_eq!(until(10), [(0, 4), (4, 6)]);
        assert_eq!(until(3), []);
    }

    #[test]
    fn a_structure_by_value_takes_its_padding_off_the_stack() {
        let mut types = Types::new();
        let id = types.named("SteamParties002").unwrap();
        let table = types.interface(id).unwrap();
        let mut methods = table.methods.iter();
        let (_, method) = methods.find(|m| m.0 == "GetBeaconLocationData").unwrap();
        // A number of 32 bits, then an aligned one of 64.
        assert_eq!(method.parameters[1], Type::Bytes(16));
    }

    #[test]
    fn every_line_has_a_known_form() {
        let mut types = Types::new();
        for id in 0..types.structures.len() as u32 {
            let s = types.structure(id).unwrap();
            for (at, field) in s.fields.iter().flatten() {
                let sizes = match field {
                    Field::Bytes(n) => [*n; 2],
                    Field::Size => [4; 2],
                    Field::Value => [8, 16],
                    _ => [4, 8],
                };
                for k in 0..2 {
                    assert!(at[k] + sizes[k] <= s.sizes[k], "{s:?}");
                }
            }
        }
        for name in FUNCTIONS.keys() {
            types.function(name).unwrap();
        }
        for id in 0..types.interfaces.len() as u32 {
            types.interface(id).unwrap();
        }
        let callbacks: Vec<_> = types.callbacks.keys().copied().collect();
        for id in callbacks {
            types.callback(id).unwrap();
        }
    }
}
