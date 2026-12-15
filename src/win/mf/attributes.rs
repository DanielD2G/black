use super::*;

pub(super) const METHODS: &[&str] = &[
    "GetItem",
    "GetItemType",
    "CompareItem",
    "Compare",
    "GetUINT32",
    "GetUINT64",
    "GetDouble",
    "GetGUID",
    "GetStringLength",
    "GetString",
    "GetAllocatedString",
    "GetBlobSize",
    "GetBlob",
    "GetAllocatedBlob",
    "GetUnknown",
    "SetItem",
    "DeleteItem",
    "DeleteAllItems",
    "SetUINT32",
    "SetUINT64",
    "SetDouble",
    "SetGUID",
    "SetString",
    "SetBlob",
    "SetUnknown",
    "LockStore",
    "UnlockStore",
    "GetCount",
    "GetItemByIndex",
    "CopyAllItems",
];

const MAX_BYTES: usize = 16 << 20;
const INSUFFICIENT: u64 = 0x8007007a;

#[derive(Clone, Default)]
pub(super) struct Store(pub(super) Vec<(Guid, Value)>);

#[derive(Clone, PartialEq)]
pub(super) enum Value {
    U32(u32),
    U64(u64),
    Double(f64),
    Id(Guid),
    String(Rc<[u8]>),
    Blob(Rc<[u8]>),
    Unknown(u64),
}

impl Value {
    fn vt(&self) -> u16 {
        match self {
            Self::U32(_) => 19,
            Self::U64(_) => 21,
            Self::Double(_) => 5,
            Self::Id(_) => 72,
            Self::String(_) => 31,
            Self::Blob(_) => 0x1011,
            Self::Unknown(_) => 13,
        }
    }

    pub(super) fn bytes(&self) -> usize {
        match self {
            Self::String(v) | Self::Blob(v) => v.len(),
            _ => 0,
        }
    }

    fn string(img: &Image, p: u64) -> Hr<Self> {
        let text = super::super::string(img, p, true).map_err(|_| POINTER)?;
        let bytes: Vec<u8> = text
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        read(img, p, bytes.len())?;
        Ok(Self::String(bytes.into()))
    }

    fn blob(img: &Image, p: u64, len: u32) -> Hr<Self> {
        if len as usize > MAX_BYTES {
            return Err(OUT_OF_MEMORY);
        }
        Ok(Self::Blob(if len == 0 {
            Rc::from([])
        } else {
            read(img, p, len as usize)?.into()
        }))
    }

    fn from_variant(img: &Image, p: u64) -> Hr<Self> {
        let data = read(img, p, 24)?;
        let value = u64::from_le_bytes(data[8..16].try_into().unwrap());
        match u16::from_le_bytes(data[..2].try_into().unwrap()) {
            19 => Ok(Self::U32(value as u32)),
            21 => Ok(Self::U64(value)),
            5 => Ok(Self::Double(f64::from_bits(value))),
            72 => Ok(Self::Id(guid_at(img, value)?)),
            31 => Self::string(img, value),
            0x1011 => Self::blob(
                img,
                u64::from_le_bytes(data[16..].try_into().unwrap()),
                value as u32,
            ),
            13 => Ok(Self::Unknown(value)),
            _ => Err(INVALID_TYPE),
        }
    }
}

impl Store {
    pub(super) fn get(&self, id: Guid) -> Option<&Value> {
        self.0.iter().find(|(key, _)| *key == id).map(|(_, v)| v)
    }

    pub(super) fn id(&self, key: Guid) -> Hr<Guid> {
        match self.get(key).ok_or(MISSING)? {
            Value::Id(id) => Ok(*id),
            _ => Err(INVALID_TYPE),
        }
    }

    pub(super) fn u32(&self, key: Guid) -> Hr<u32> {
        match self.get(key).ok_or(MISSING)? {
            Value::U32(v) => Ok(*v),
            _ => Err(INVALID_TYPE),
        }
    }

    fn compare(&self, other: &Store, mode: u32) -> Hr<bool> {
        let (a, b) = match mode {
            1 => (other, self),
            2 if self.0.len() != other.0.len() => return Ok(false),
            4 if self.0.len() > other.0.len() => (other, self),
            0..=4 => (self, other),
            _ => return Err(INVALID),
        };
        Ok(a.0
            .iter()
            .all(|(k, v)| b.get(*k).map_or(mode == 3, |item| item == v)))
    }
}

impl State {
    pub(super) fn check_store(&self, ptr: u64, tid: u32) -> Hr<()> {
        if self.get(ptr)?.owner.is_some_and(|(id, _)| id != tid) {
            return Err(INVALID_REQUEST);
        }
        Ok(())
    }

    pub(super) fn attrs(&self, ptr: u64) -> Hr<&Store> {
        let obj = self.get(ptr)?;
        if !obj.kind.interface().has_attributes() {
            return Err(NO_INTERFACE);
        }
        Ok(&obj.attrs)
    }
}

impl System {
    pub(super) fn mf_bytes(&mut self, img: &mut Image, bytes: &[u8]) -> Hr {
        let p = self
            .task_alloc_bytes(img, bytes.len().max(1) as u64)
            .map_err(|_| OUT_OF_MEMORY)?;
        out(img, p, bytes.len())?.copy_from_slice(bytes);
        Ok(p)
    }

    pub(super) fn mf_variant(&mut self, img: &mut Image, p: u64, value: &Value) -> Hr {
        let mut data = [0; 24];
        out(img, p, 24)?;
        data[..2].copy_from_slice(&value.vt().to_le_bytes());
        let scalar = match value {
            Value::U32(v) => u64::from(*v),
            Value::U64(v) => *v,
            Value::Double(v) => v.to_bits(),
            Value::Id(id) => self.mf_bytes(img, id)?,
            Value::String(v) => self.mf_bytes(img, v)?,
            Value::Blob(v) => {
                let ptr = self.mf_bytes(img, v)?;
                data[16..].copy_from_slice(&ptr.to_le_bytes());
                v.len() as u64
            }
            Value::Unknown(ptr) => {
                self.mf.retain(*ptr)?;
                *ptr
            }
        };
        data[8..16].copy_from_slice(&scalar.to_le_bytes());
        out(img, p, 24)?.copy_from_slice(&data);
        Ok(0)
    }

    fn mf_drop_value(&mut self, v: Value) -> Hr {
        self.mf.blob_bytes -= v.bytes();
        if let Value::Unknown(other) = v {
            self.mf_release(other)?;
        }
        Ok(0)
    }

    pub(super) fn mf_replace(&mut self, p: u64, items: Store) -> Hr {
        let old = self.mf.attrs(p)?;
        let occupied = |store: &Store| store.0.iter().map(|(_, v)| v.bytes()).sum::<usize>();
        let bytes = occupied(&items);
        if self.mf.blob_bytes - occupied(old) + bytes > MAX_BYTES {
            return Err(OUT_OF_MEMORY);
        }
        for (_, v) in &items.0 {
            if let Value::Unknown(other) = v {
                self.mf.retain(*other)?;
            }
        }
        let old = std::mem::replace(&mut self.mf.get_mut(p)?.attrs, items);
        self.mf.blob_bytes += bytes;
        for (_, v) in old.0 {
            self.mf_drop_value(v)?;
        }
        Ok(0)
    }

    fn mf_set(&mut self, p: u64, key: Guid, value: Value) -> Hr {
        let items = &self.mf.attrs(p)?.0;
        let index = items.iter().position(|(k, _)| *k == key);
        let previous = index.map_or(0, |i| items[i].1.bytes());
        if (index.is_none() && items.len() >= 256)
            || self.mf.blob_bytes - previous + value.bytes() > MAX_BYTES
        {
            return Err(OUT_OF_MEMORY);
        }
        if let Value::Unknown(other) = value {
            if other == 0 {
                return Err(POINTER);
            }
            self.mf.retain(other).map_err(|_| NO_INTERFACE)?;
        }
        self.mf.blob_bytes += value.bytes();
        let items = &mut self.mf.get_mut(p)?.attrs.0;
        if let Some(i) = index {
            let old = std::mem::replace(&mut items[i].1, value);
            self.mf_drop_value(old)
        } else {
            items.push((key, value));
            Ok(0)
        }
    }

    pub(super) fn mf_attribute(&mut self, img: &mut Image, cpu: &Cpu, op: &str) -> Hr {
        let [p, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        self.mf.check_store(p, img.tid)?;
        if matches!(op, "CopyAllItems" | "Compare") {
            self.mf.check_store(b, img.tid)?;
        }
        let store = self.mf.attrs(p)?;
        match op {
            "LockStore" => {
                let (_, depth) = self.mf.get_mut(p)?.owner.get_or_insert((img.tid, 0));
                *depth = depth.checked_add(1).ok_or(INVALID_REQUEST)?;
                return Ok(0);
            }
            "UnlockStore" => {
                let owner = &mut self.mf.get_mut(p)?.owner;
                let (_, depth) = owner.as_mut().ok_or(INVALID_REQUEST)?;
                *depth -= 1;
                if *depth == 0 {
                    *owner = None;
                }
                return Ok(0);
            }
            "GetCount" => return put32(img, b, store.0.len() as u32),
            "GetItemByIndex" => {
                let (key, v) = store.0.get(b as u32 as usize).ok_or(INVALID)?;
                out(img, c, 16)?.copy_from_slice(key);
                return if d == 0 {
                    Ok(0)
                } else {
                    self.mf_variant(img, d, &v.clone())
                };
            }
            "DeleteAllItems" => return self.mf_replace(p, Store::default()),
            "CopyAllItems" => return self.mf_replace(b, store.clone()),
            "Compare" => return put32(img, d, store.compare(self.mf.attrs(b)?, c as u32)? as u32),
            _ => {}
        }
        let key = guid_at(img, b)?;
        if op == "DeleteItem" {
            if let Some(index) = store.0.iter().position(|(k, _)| *k == key) {
                let (_, old) = self.mf.get_mut(p)?.attrs.0.remove(index);
                self.mf_drop_value(old)?;
            }
            return Ok(0);
        }
        if op.starts_with("Set") {
            let value = match op {
                "SetUINT32" => Value::U32(c as u32),
                "SetUINT64" => Value::U64(c),
                "SetDouble" => Value::Double(f64::from_bits(cpu.ymm[2][0])),
                "SetGUID" => Value::Id(guid_at(img, c)?),
                "SetBlob" => Value::blob(img, c, d as u32)?,
                "SetString" => Value::string(img, c)?,
                "SetUnknown" => Value::Unknown(c),
                "SetItem" => Value::from_variant(img, c)?,
                _ => return Err(NOT_IMPL),
            };
            return self.mf_set(p, key, value);
        }
        let v = store.get(key);
        if op == "CompareItem" {
            let same = match v {
                Some(v) => match Value::from_variant(img, c) {
                    Ok(other) => *v == other,
                    Err(INVALID_TYPE) => false,
                    Err(hr) => return Err(hr),
                },
                None => false,
            };
            return put32(img, d, same as u32);
        }
        let v = v.ok_or(MISSING)?;
        match (op, v) {
            ("GetItem", _) if c == 0 => Ok(0),
            ("GetItem", _) => self.mf_variant(img, c, &v.clone()),
            ("GetItemType", _) => put32(img, c, u32::from(v.vt())),
            ("GetUINT32", Value::U32(x)) => put32(img, c, *x),
            ("GetUINT64", Value::U64(x)) => put64(img, c, *x),
            ("GetDouble", Value::Double(x)) => put64(img, c, x.to_bits()),
            ("GetGUID", Value::Id(id)) => {
                out(img, c, 16)?.copy_from_slice(id);
                Ok(0)
            }
            ("GetUnknown", Value::Unknown(other)) => {
                self.mf.query(img, *other, guid_at(img, c)?, d)
            }
            ("GetStringLength" | "GetAllocatedString" | "GetString", Value::String(data))
            | ("GetBlobSize" | "GetAllocatedBlob" | "GetBlob", Value::Blob(data)) => {
                let string = matches!(v, Value::String(_));
                let len = if string {
                    data.len() / 2 - 1
                } else {
                    data.len()
                } as u32;
                if matches!(op, "GetStringLength" | "GetBlobSize") {
                    return put32(img, c, len);
                }
                if op.starts_with("GetAllocated") {
                    let data = data.clone();
                    put64(img, c, 0)?;
                    if d != 0 {
                        put32(img, d, len)?;
                    }
                    let ptr = self.mf_bytes(img, &data)?;
                    return put64(img, c, ptr);
                }
                let size_out = arg(img, cpu, 5)?;
                if size_out != 0 {
                    put32(img, size_out, len)?;
                }
                if (d as u32) < len + u32::from(string) {
                    return Err(INSUFFICIENT);
                }
                if !data.is_empty() {
                    out(img, c, data.len())?.copy_from_slice(data);
                }
                Ok(0)
            }
            _ => Err(INVALID_TYPE),
        }
    }
}
