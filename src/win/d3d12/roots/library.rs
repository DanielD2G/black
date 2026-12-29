use super::*;
use sha2_aot::{Digest, Sha256};

const MAGIC: &[u8; 8] = b"BLKLIB01";
const HEADER: usize = 40;
const LIMIT: usize = 64 << 20;
pub(super) const MISMATCH: u64 = 0x887e0002;
pub(super) type Key = [u8; 32];

struct Entry {
    key: Key,
    live: Option<pipeline::Pso>,
}

#[derive(Default)]
pub(super) struct Archive {
    entries: BTreeMap<String, Entry>,
    bytes: usize,
}

impl Archive {
    // Only a cold hit needs shader work. Do not copy shader memory on a miss
    // or when the dispatcher can return the live pipeline directly.
    pub(super) fn pending(&self, name: &str) -> Option<Key> {
        let entry = self.entries.get(name)?;
        entry.live.is_none().then_some(entry.key)
    }

    fn store(&mut self, name: String, key: Key, live: Option<pipeline::Pso>) -> u64 {
        if self.entries.contains_key(&name) {
            return ARG;
        }
        let size = self.bytes + 36 + name.len();
        if size + HEADER > LIMIT || self.entries.len() >= 1_000_000 {
            return 0x8007000e;
        }
        self.entries.insert(name, Entry { key, live });
        self.bytes = size;
        0
    }

    // The guest keeps portable validation keys. The backend owns its shader and driver caches.
    fn serialize(&self, bytes: &mut [u8]) {
        let (header, body) = bytes.split_at_mut(HEADER);
        header[..8].copy_from_slice(MAGIC);
        let mut dst = &mut body[..];
        for (name, entry) in &self.entries {
            dst[..4].copy_from_slice(&(name.len() as u32).to_le_bytes());
            dst[4..36].copy_from_slice(&entry.key);
            dst[36..36 + name.len()].copy_from_slice(name.as_bytes());
            dst = &mut dst[36 + name.len()..];
        }
        header[8..].copy_from_slice(&Sha256::digest(body));
    }

    fn parse(data: &[u8]) -> Option<Self> {
        let mut lib = Self::default();
        if data.is_empty() {
            return Some(lib);
        }
        let (head, mut body) = data.split_at_checked(HEADER)?;
        if &head[..8] != MAGIC || head[8..] != Sha256::digest(body)[..] {
            return None;
        }
        while !body.is_empty() {
            let (header, rest) = body.split_at_checked(36)?;
            let size = u32::from_le_bytes(header[..4].try_into().ok()?) as usize;
            if size > 4096 * 4 {
                return None;
            }
            let (name, remaining) = rest.split_at_checked(size)?;
            let name = std::str::from_utf8(name).ok()?;
            if lib.store(name.into(), header[4..].try_into().ok()?, None) != 0 {
                return None;
            }
            body = remaining;
        }
        Some(lib)
    }
}

fn bytes(img: &Image, addr: u64, len: usize) -> Result<&[u8]> {
    let p = img.offset(addr, len)?;
    Ok(&img.mem[p..p + len])
}

pub(super) fn read32(data: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(data[off..off + 4].try_into().unwrap())
}

pub(super) fn read64(data: &[u8], off: usize) -> u64 {
    u64::from_le_bytes(data[off..off + 8].try_into().unwrap())
}

// A pipeline without a root signature takes the one inside its shaders. Several
// shaders can have it, but all of them have to agree.
pub(super) fn embedded(img: &dyn Guest, desc: &[u8], compute: bool) -> Result<Named> {
    let mut found: Option<Layout> = None;
    for offset in (8..if compute { 24 } else { 88 }).step_by(16) {
        let n = read64(desc, offset + 8);
        if n == 0 || n > 16 << 20 {
            continue;
        }
        match Layout::parse(img.bytes(read64(desc, offset), n as usize)?) {
            Ok(layout) if found.as_ref().is_some_and(|f| f.words != layout.words) => {
                return Err("shaders with different root signatures".into());
            }
            Ok(layout) => found = Some(layout),
            Err(error) if error == layout::NO_SIGNATURE => {}
            Err(error) => return Err(error),
        }
    }
    Ok(Named(found.map(Arc::new)))
}

// Hash contents instead of process-specific addresses or unused x64 padding.
pub(super) fn key(layout: &Named, img: &dyn Guest, desc: &[u8], compute: bool) -> Result<Key> {
    let mut h = Sha256::new();
    h.update(b"BLKPSO01");
    h.update([compute as u8]);
    let Some(layout) = &layout.0 else {
        return Err("missing PSO root signature".into());
    };
    h.update((layout.words.len() as u64).to_le_bytes());
    for word in &layout.words {
        h.update(word.to_le_bytes());
    }
    for offset in (8..if compute { 24 } else { 88 }).step_by(16) {
        let n = read64(desc, offset + 8);
        if n > 16 << 20 {
            return Err("oversized shader".into());
        }
        h.update(n.to_le_bytes());
        if n != 0 {
            h.update(img.bytes(read64(desc, offset), n as usize)?);
        }
    }
    if compute {
        h.update(&desc[24..28]);
        h.update(&desc[48..52]);
    } else {
        for range in [
            96..100,
            112..128,
            448..512,
            512..514,
            516..548,
            560..564,
            568..580,
            612..628,
            648..652,
        ] {
            h.update(&desc[range]);
        }
        let targets = read32(desc, 576).min(8) as usize;
        h.update(&desc[580..580 + targets * 4]);
        for i in 0..if read32(desc, 124) == 0 {
            targets.min(1)
        } else {
            targets
        } {
            let p = 128 + i * 40;
            h.update(&desc[p..p + 37]);
        }
        let count = read32(desc, 560) as usize;
        if count > 32 {
            return Err("too many input elements".into());
        }
        if count != 0 {
            for element in img
                .bytes(read64(desc, 552), count * 32)?
                .as_chunks::<32>()
                .0
            {
                let name = img.string(read64(element, 0))?;
                h.update((name.len() as u32).to_le_bytes());
                h.update(name.as_bytes());
                h.update(&element[8..]);
            }
        }
    }
    Ok(h.finalize().into())
}

// Decode pointer-aligned Win64 subobjects into the legacy PSO descriptors used by both backends.
pub(super) fn stream(mut src: &[u8], dst: &mut [u8; 656]) -> Option<bool> {
    let mut seen = 0u32;
    for (offset, value) in [
        (448, u32::MAX),
        (452, 3),
        (456, 3),
        (476, 1),
        (500, 1),
        (504, 2),
        (572, 3),
        (616, 1),
    ] {
        dst[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    for i in 0..8 {
        dst[164 + 40 * i] = 15;
    }
    while !src.is_empty() {
        if src.len() < 8 {
            return None;
        }
        let kind = read32(src, 0);
        let (off, size, align) = match kind {
            0 => (0, 8, 8),
            1..=5 => (8 + (kind as usize - 1) * 16, 16, 8),
            6 => (8, 16, 8),
            7 => (88, 32, 8),
            8 => (120, 328, 4),
            9 => (448, 4, 4),
            10 => (452, 44, 4),
            11 => (496, 52, 4),
            12 => (552, 16, 8),
            13 => (568, 4, 4),
            14 => (572, 4, 4),
            15 => (580, 36, 4),
            16 => (612, 4, 4),
            17 => (616, 8, 4),
            18 => (624, 4, 4),
            19 => (632, 16, 8),
            20 => (648, 4, 4),
            21 => (496, 56, 4),
            22 => (0, 24, 8),
            _ => return None,
        };
        let bit = 1 << if kind == 21 { 11 } else { kind };
        if seen & bit != 0 {
            return None;
        }
        seen |= bit;
        let (part, rest) = src.split_at_checked((align + size + 7) & !7)?;
        let data = &part[align..align + size];
        match kind {
            15 => {
                dst[576..580].copy_from_slice(&data[32..36]);
                dst[580..612].copy_from_slice(&data[..32]);
            }
            21 if read32(data, 52) != 0 => return None,
            22 if read32(data, 0) != 0 || read32(data, 16) != 0 => return None,
            22 => {}
            _ => dst[off..off + size].copy_from_slice(data),
        }
        src = rest;
    }
    let compute = seen & (1 << 6) != 0;
    if compute {
        if seen & 0x3e != 0 {
            return None;
        }
        dst.copy_within(624..652, 24);
    } else if seen & 2 == 0 {
        return None;
    }
    Some(compute)
}

impl System {
    pub(super) fn library_call12(
        &mut self,
        method: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<u64> {
        let [this, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if method == "CreatePipelineLibrary" {
            let out = img.read64(cpu.gpr[4] + 40)?;
            if out != 0 {
                img.put64(out, 0)?;
            }
            if out != 0 && d == 0 || c != 0 && b == 0 {
                return Ok(ARG);
            }
            if out != 0 && !matches!(iid(img, d)?, LIBRARY | LIBRARY1 | OBJECT | CHILD | UNKNOWN) {
                return Ok(NO_INTERFACE);
            }
            if c > LIMIT as u64 {
                return Ok(MISMATCH);
            }
            let Some(lib) = Archive::parse(if c == 0 {
                &[]
            } else {
                bytes(img, b, c as usize)?
            }) else {
                return Ok(MISMATCH);
            };
            if out == 0 {
                return Ok(1);
            }
            self.root_object(img, Library(lib), out)?;
            return Ok(0);
        }
        let objects = &mut self.gpu12.roots.objects;
        if method == "StorePipeline" {
            let Some(Pipeline((pso, key))) = objects.get(&c).map(|o| &o.contents) else {
                return Ok(ARG);
            };
            let (pso, key) = (pso.clone(), *key);
            let Some(Library(lib)) = objects.get_mut(&this).map(|o| &mut o.contents) else {
                return Ok(ARG);
            };
            if b == 0 {
                return Ok(ARG);
            }
            return Ok(lib.store(string(img, b, true)?, key, Some(pso)));
        }
        let Some(Library(lib)) = objects.get(&this).map(|o| &o.contents) else {
            return Ok(ARG);
        };
        let size = lib.bytes + HEADER;
        if method == "GetSerializedSize" {
            return Ok(size as u64);
        }
        if method == "Serialize" {
            if b == 0 || c < size as u64 {
                return Ok(ARG);
            }
            let p = img.writable(b, size)?;
            lib.serialize(&mut img.mem[p..p + size]);
            return Ok(0);
        }
        let out = img.read64(cpu.gpr[4] + 40)?;
        if out != 0 {
            img.put64(out, 0)?;
        }
        if b == 0 {
            return Ok(ARG);
        }
        let name = string(img, b, true)?;
        let Some(entry) = lib.entries.get(&name) else {
            return Ok(ARG);
        };
        let expected = entry.key;
        let live = entry.live.clone();
        let result = self.create_pso12(img, method, c, d, out, Some((expected, live)))?;
        if result == 0 {
            let ptr = img.read64(out)?;
            let pso = self.gpu12.roots.pipeline(ptr)?;
            if let Library(lib) = &mut self.gpu12.roots.objects.get_mut(&this).unwrap().contents {
                lib.entries.get_mut(&name).unwrap().live = Some(pso);
            }
        }
        Ok(result)
    }
}

#[test]
fn archive_roundtrip_rejects_truncation_duplicates_and_damage() {
    let mut lib = Archive::default();
    assert_eq!(lib.store("test 🚀".into(), [1; 32], None), 0);
    assert_eq!(lib.store("test 🚀".into(), [2; 32], None), ARG);
    let mut blob = vec![0; HEADER + lib.bytes];
    lib.serialize(&mut blob);
    assert_eq!(
        Archive::parse(&blob).unwrap().entries["test 🚀"].key,
        [1; 32]
    );
    for n in 1..blob.len() {
        assert!(Archive::parse(&blob[..n]).is_none());
    }
    blob[HEADER + 7] ^= 1;
    assert!(Archive::parse(&blob).is_none());
}

#[test]
fn stream_preserves_alignment_and_rejects_conflicting_stages() {
    let mut dst = [0; 656];
    let mut src = [0u8; 40];
    src[8] = 45;
    src[16] = 6;
    src[24] = 68;
    src[32] = 32;
    assert_eq!(stream(&src, &mut dst), Some(true));
    assert_eq!(read64(&dst, 0), 45);
    assert_eq!(read64(&dst, 8), 68);
    assert_eq!(read64(&dst, 16), 32);
    assert!(stream(&src[..39], &mut dst).is_none());
    src[16] = 0;
    assert!(stream(&src, &mut dst).is_none());
}
