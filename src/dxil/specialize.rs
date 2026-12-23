// Specialize uniform descriptor indices only when their complete provenance is known.
use std::collections::{BTreeMap as Map, BTreeSet as Set};
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Link {
    pub binding: u32,
    pub word: u32,
    pub offset: u32,
}
pub struct Fixed {
    pub words: Vec<u32>,
    pub links: Vec<Link>,
}

struct Module<'a> {
    ops: Vec<(u32, &'a [u32])>,
    ids: Map<u32, (u32, &'a [u32])>,
    meta: Map<(u32, u32), u32>,
}

impl<'a> Module<'a> {
    fn decode(words: &'a [u32]) -> Result<Self> {
        let [0x07230203, 0x10300, _, bound, 0, stream @ ..] = words else {
            return Err("expected SPIR-V 1.3");
        };
        let mut stream = stream;
        if *bound > 262144 || words.len() > 262144 {
            return Err("oversize module");
        }
        let mut ops = Vec::new();
        let mut ids = Map::new();
        let mut meta = Map::new();
        while let Some(&head) = stream.first() {
            let n = (head >> 16) as usize;
            if n == 0 || n > stream.len() {
                return Err("bad instruction length");
            }
            let data = &stream[1..n];
            let op = head & 65535;
            ops.push((op, data));
            let id = match op {
                19..=33 => data.first(),
                43 | 46 | 59 | 61 | 65 | 81 | 124 | 128 | 194 | 245 => data.get(1),
                _ => None,
            };
            if let Some(&id) = id
                && (id == 0 || id >= *bound || ids.insert(id, (op, data)).is_some())
            {
                return Err("bad result id");
            }
            if let (71, &[id, d @ (6 | 33 | 34), v]) = (op, data)
                && meta.insert((id, d), v).is_some()
            {
                return Err("duplicate decoration");
            }
            stream = &stream[n..];
        }
        if !matches!(ops.last(), Some((56, []))) {
            return Err("missing function end");
        }
        Ok(Self { ops, ids, meta })
    }

    fn expect(&self, id: u32, op: u32) -> Result<&'a [u32]> {
        self.ids
            .get(&id)
            .filter(|(kind, _)| *kind == op)
            .map(|(_, a)| *a)
            .ok_or("unexpected value producer")
    }
    fn set_slot(&self, id: u32) -> Result<(u32, u32)> {
        Ok((
            *self.meta.get(&(id, 34)).ok_or("missing set")?,
            *self.meta.get(&(id, 33)).ok_or("missing slot")?,
        ))
    }
    fn deco(&self, target: &[u32]) -> bool {
        self.ops.contains(&(71, target))
    }
    fn block(&self, target: u32) -> bool {
        self.deco(&[target, 2]) && self.ops.contains(&(72, &[target, 0, 35, 0]))
    }
    fn uint(&self, id: u32) -> Result<()> {
        if self.expect(id, 21)? != [id, 32, 0] {
            return Err("expected uint32");
        }
        Ok(())
    }
    fn constant(&self, id: u32) -> Result<u32> {
        let &[ty, _, value] = self.expect(id, 43)? else {
            return Err("not a constant word");
        };
        self.uint(ty)?;
        Ok(value)
    }
    fn ptr(&self, id: u32, class: u32) -> Result<u32> {
        let &[_, storage, element] = self.expect(id, 32)? else {
            return Err("pointer type");
        };
        if storage != class {
            return Err("pointer storage class");
        }
        Ok(element)
    }
    // Only fold the exact raw-buffer bounds guard. An arbitrary phi with
    // a zero arm can select a different descriptor even for an in-range index.
    fn index_load(&self, id: u32) -> Result<&'a [u32]> {
        let Ok(phi) = self.expect(id, 245) else {
            return self.expect(id, 61);
        };
        let &[ty, _, left, a, right, b] = phi else {
            return Err("invalid index phi");
        };
        let (value, label) = if self.expect(left, 46) == Ok(&[ty, left][..]) {
            (right, b)
        } else if self.expect(right, 46) == Ok(&[ty, right][..]) {
            (left, a)
        } else {
            return Err("nonzero heap index alternative");
        };
        let load = self.expect(value, 61)?;
        let &[t, _, pointer] = load else {
            return Err("invalid guarded load");
        };
        let &[_, _, raw, _, index] = self.expect(pointer, 65)? else {
            return Err("invalid guarded address");
        };
        let proof = self.ops.windows(9).any(|ops| {
            matches!(ops,
            [(68, [_, len, base, 0]), (176, [_, cond, pos, size]), (247, [merge,0]),
             (250,[check, yes, no]), (248,[entry]), (61, loaded), (249,[end]),
             (248,[exit]), (245, result)] if t == ty && *base == raw && *pos == index &&
             len == size && cond == check && *yes == label && yes == entry &&
             no == merge && end == merge && exit == merge && *loaded == load && *result == phi)
        });
        proof.then_some(load).ok_or("unknown heap index guard")
    }

    fn trace(&self, id: u32, raw: u32, cb: u32) -> Result<(u32, u32)> {
        let &[ty, _, addr] = self.index_load(id)? else {
            return Err("heap index load");
        };
        self.uint(ty)?;
        let &[_, _, base, zero, position] = self.expect(addr, 65)? else {
            return Err("raw index pointer");
        };
        if base != raw || self.constant(zero)? != 0 {
            return Err("index outside root SRV");
        }
        let &[_, _, byte, shift] = self.expect(position, 194)? else {
            return Err("unknown RAW word index");
        };
        if self.constant(shift)? != 2 {
            return Err("invalid RAW stride");
        }
        let (origin, delta) = if let Ok(&[_, _, lhs, rhs]) = self.expect(byte, 128) {
            if let Ok(d) = self.constant(rhs) {
                (lhs, d)
            } else {
                (rhs, self.constant(lhs)?)
            }
        } else {
            (byte, 0)
        };
        if delta % 4 != 0 {
            return Err("unaligned index offset");
        }
        let &[_, _, bits, lane @ 0..=3] = self.expect(origin, 81)? else {
            return Err("index base is not a CBV lane");
        };
        let &[v, _, value] = self.expect(bits, 124)? else {
            return Err("bitcast of cbuffer");
        };
        if self.expect(v, 23)? != [v, ty, 4] {
            return Err("cbuffer cast shape");
        }
        let &[_, _, path] = self.expect(value, 61)? else {
            return Err("cbuffer load");
        };
        let &[_, _, root, zero, row] = self.expect(path, 65)? else {
            return Err("cbuffer pointer");
        };
        if root != cb || self.constant(zero)? != 0 || self.constant(row)? != 0 {
            return Err("unknown CBV source");
        }
        Ok((lane, delta))
    }
}

// Bindings 1 and 144 are the physical RAW SRV and CBV. The root map
// resolves t1,space1 and b14,space0. Heap slots retain their own type.
pub fn specialize(words: &[u32], dxgi: u32, physical: bool, views: bool) -> Result<Fixed> {
    specialize_stage(words, dxgi, physical, views, false)
}

pub fn specialize_stage(
    words: &[u32],
    dxgi: u32,
    physical: bool,
    views: bool,
    pixel: bool,
) -> Result<Fixed> {
    let m = Module::decode(words)?;
    let image_format = match dxgi {
        0 if views || pixel => 0,
        16 => 6,
        28 => 4,
        41 => 3,
        _ => return Err("expected checked RGBA8, R32_FLOAT or RG32_FLOAT UAV view"),
    };
    let mut descriptors = Map::new();
    let mut heap = Map::new();
    let mut drop = Set::new();
    let mut slots = Map::new();
    let mut writable = 0;
    let typed = physical && dxgi == 16 && m.ops.contains(&(17, &[55][..]));
    let mut readable = false;
    let mut group = false;
    let mut start = false;
    let mut entry = 0;
    for &(op, args) in &m.ops {
        match (op, args) {
            (71, [_, 5300, ..]) => return Err("nonuniform descriptor"),
            (17, [1 | 50 | 56 | 5302]) => (),
            (17, [55]) if typed => (),
            (17, [47]) if physical && dxgi == 41 => (),
            (17, [61..=68]) if physical => (),
            (17, [25 | 5288 | 5350]) if physical => (),
            (17, _) => return Err("unsupported capability"),
            (14, [0, 1]) => (),
            (14, _) => return Err("unexpected memory model"),
            (15, [5, id, ..]) if entry == 0 && !pixel => entry = *id,
            (15, [4, id, ..]) if entry == 0 && pixel => entry = *id,
            (16, [id, 7]) if pixel && *id == entry => group = true,
            (15, _) => return Err("expected one compute entry"),
            (16, [id, 17, x @ 1..=1024, y @ 1..=1024, z @ 1..=64])
                if *id == entry && x * y * z <= 1024 =>
            {
                group = true
            }
            (16, [id, 5289 | 5290]) if physical && *id == entry => (),
            (16, _) => return Err("unsupported execution mode"),
            (59, &[ptr, id, class @ (0 | 2 | 12)]) => {
                let slot = match (physical, m.set_slot(id)?) {
                    (true, (0, slot)) => slot,
                    (false, (8, 1)) => 1,
                    (false, (7, 14)) => 144,
                    (false, (0, 2)) => 0,
                    (false, (2, 14)) => 128,
                    (false, (1, 2)) => 160,
                    _ => return Err("unexpected descriptor location"),
                };
                let inner = m.ptr(ptr, class)?;
                match (class, slot) {
                    (12, 1) => {
                        let &[_, array] = m.expect(inner, 30)? else {
                            return Err("expected RAW block");
                        };
                        let &[_, element] = m.expect(array, 29)? else {
                            return Err("expected RAW array");
                        };
                        m.uint(element)?;
                        if !m.block(inner)
                            || !m.deco(&[id, 24])
                            || m.meta.get(&(array, 6)) != Some(&4)
                        {
                            return Err("expected readonly RAW uint[]");
                        }
                    }
                    (2, 144) => {
                        let &[_, array] = m.expect(inner, 30)? else {
                            return Err("expected constant block");
                        };
                        let &[_, vector, count] = m.expect(array, 28)? else {
                            return Err("cbuffer array");
                        };
                        let &[_, scalar, 4] = m.expect(vector, 23)? else {
                            return Err("cbuffer shape");
                        };
                        if !m.block(inner)
                            || m.constant(count)? != 1
                            || m.expect(scalar, 22)? != [scalar, 32]
                            || m.meta.get(&(array, 6)) != Some(&16)
                        {
                            return Err("cbuffer layout");
                        }
                    }
                    (0, 0 | 128 | 160) => {
                        let &[_, element] = m.expect(inner, 29)? else {
                            return Err("expected descriptor array");
                        };
                        if slot == 128 {
                            m.expect(element, 26)?;
                        } else {
                            let &[_, scalar, dim, 0, 0, 0, usage, 0] = m.expect(element, 25)?
                            else {
                                return Err("expected ordinary 2D image");
                            };
                            if usage != 1 + u32::from(slot == 160)
                                || !(dim == 1
                                    || views && slot == 160 && dim == 2
                                    || physical && dxgi == 41 && slot == 160 && dim == 5)
                            {
                                return Err("unexpected image shape");
                            }
                            if views && slot == 0 && m.expect(scalar, 21).is_ok() {
                                m.uint(scalar)?;
                            } else if m.expect(scalar, 22)? != [scalar, 32] {
                                return Err("expected float image");
                            }
                            if slot == 160 {
                                if !m.deco(&[id, 25]) {
                                    if !typed || m.deco(&[id, 24]) {
                                        return Err("unsupported readable UAV");
                                    }
                                    readable = true;
                                }
                                if !views && writable != 0 && writable != element {
                                    return Err("conflicting UAV type");
                                }
                                writable = element;
                            }
                        };
                        heap.insert(id, (ptr, inner, element));
                        drop.extend([ptr, inner, id]);
                    }
                    _ => return Err("unsupported resource mapping"),
                };
                if descriptors.insert(slot, id).is_some()
                    && !(typed && slot == 160 || views && matches!(slot, 0 | 160))
                {
                    return Err("aliased descriptor classes");
                }
                slots.insert(id, slot);
            }
            (59, [_, _, 1 | 7]) => (),
            (59, [_, _, 3]) if pixel => (),
            (59, &[ptr, _, 4]) if views => {
                let array = m.ptr(ptr, 4)?;
                let &[_, scalar, count] = m.expect(array, 28)? else {
                    return Err("unknown workgroup storage");
                };
                m.uint(scalar)?;
                if !(1..=1024).contains(&m.constant(count)?) {
                    return Err("unexpected workgroup storage size");
                }
            }
            (59, _) => return Err("unsupported storage class"),
            (54, [_, id, ..]) if !start && *id == entry => start = true,
            (54, _) => return Err("multiple functions"),
            _ => (),
        }
    }
    if !start
        || !group
        || (!pixel && (writable == 0 || !descriptors.contains_key(&0)))
        || (pixel && writable != 0)
        || typed != readable
    {
        return Err("incomplete compute entry");
    }
    let raw = *descriptors.get(&1).ok_or("missing root SRV")?;
    let cb = *descriptors.get(&144).ok_or("missing CBV")?;
    let mut sources = Map::new();
    let mut redirected = Map::new();
    let mut uses = Set::new();
    for &(op, args) in &m.ops {
        if let (65, &[ptr, chain, var, idx]) = (op, args)
            && let Some(&(_, _, element)) = heap.get(&var)
        {
            if m.ptr(ptr, 0)? != element {
                return Err("wrong array element type");
            }
            let (word, offset) = m.trace(idx, raw, cb)?;
            let link = Link {
                binding: slots[&var],
                word,
                offset,
            };
            // dxil-spirv may split readable and write-only heaps for the same UAV.
            let canonical = if views {
                var
            } else {
                descriptors[&link.binding]
            };
            if let Some(previous) = sources.insert(link, (canonical, ptr))
                && previous != (canonical, ptr)
            {
                return Err("inconsistent descriptor type");
            }
            uses.insert(var);
            redirected.insert(chain, link);
        }
    }
    if typed && sources.keys().filter(|s| s.binding == 160).count() != 1 {
        return Err("multiple readable UAV bindings");
    }
    if uses.len() != heap.len() || sources.len() > 30 {
        return Err("heap use not proven or too many links");
    }
    let mut output = words[..5].to_vec();
    let mut fixed = Map::new();
    let mut extra = Map::<u32, Vec<u32>>::new();
    let mut targets = Map::new();
    let mut links = Vec::new();
    // Sort the proven sources by class, CBV lane and RAW offset. Binding 1 is t1,space1.
    let mut next = [0, 128, 160];
    for (source, (var, ptr)) in sources {
        let (class, end) = match source.binding {
            0 => (0, 128),
            128 => (1, 144),
            160 => (2, 168),
            _ => return Err("invalid descriptor class"),
        };
        let binding = next[class];
        if binding >= end {
            return Err("too many bindings in class");
        }
        next[class] += if binding == 0 { 2 } else { 1 };
        let id = if !fixed.contains_key(&var) {
            slots.insert(var, binding);
            var
        } else if physical {
            let id = output[3];
            output[3] += 1;
            extra.entry(var).or_default().push(id);
            slots.insert(id, binding);
            id
        } else {
            return Err("multiple distinct indices of one descriptor class");
        };
        fixed.insert(id, ptr);
        targets.insert(source, id);
        links.push(Link { binding, ..source });
    }
    if dxgi == 16 {
        output.extend_from_slice(&[(2 << 16) | 17, 49]); // StorageImageExtendedFormats
    }
    let mut loads = Set::new();
    let mut emit = |op: u32, fields: &[u32]| {
        output.push(((fields.len() + 1) as u32) << 16 | op);
        output.extend_from_slice(fields);
    };
    for &(op, args) in &m.ops {
        match (op, args) {
            (10, _) => {
                let mut text = Vec::new();
                for word in args {
                    text.extend_from_slice(&word.to_le_bytes())
                }
                let name = text.split(|&b| b == 0).next();
                if physical && name == Some(&b"SPV_NV_compute_shader_derivatives"[..]) {
                    emit(op, args);
                } else if name != Some(&b"SPV_EXT_descriptor_indexing"[..]) {
                    return Err("unexpected extension");
                }
            }
            (17, [56]) if views => emit(op, args),
            (17, [5302 | 55 | 56]) => (),
            (71, [var, 25 | 33 | 34, ..])
                if typed && slots.get(var) == Some(&160) && *var != descriptors[&160] => {}
            (71, [var, 25]) if typed && slots.get(var) == Some(&160) => (),
            (71, [var, deco, ..]) if slots.contains_key(var) => {
                for id in std::iter::once(var).chain(extra.get(var).into_iter().flatten()) {
                    match deco {
                        34 => emit(71, &[*id, 34, 0]),
                        33 => emit(71, &[*id, 33, slots[id]]),
                        25 => emit(71, &[*id, 25]),
                        _ if extra.contains_key(var) => return Err("unexpected heap decoration"),
                        _ => emit(op, args),
                    }
                }
            }
            (25, [id, ..]) if *id == writable => {
                let mut fields = args.to_vec();
                fields[7] = image_format;
                emit(25, &fields);
            }
            (29 | 32, [id, ..]) if drop.contains(id) => (),
            (59, [_, id, ..]) if heap.contains_key(id) => (),
            (54, _) => {
                for (&var, &ptr) in &fixed {
                    emit(59, &[ptr, var, 0]);
                }
                emit(op, args);
            }
            (65, [_, id, ..]) if redirected.contains_key(id) => (),
            (61, &[ty, id, source]) if redirected.contains_key(&source) => {
                loads.insert(source);
                emit(61, &[ty, id, targets[&redirected[&source]]]);
            }
            _ => emit(op, args),
        }
    }
    if loads.len() != redirected.len() {
        return Err("unconsumed image chain");
    }
    Ok(Fixed {
        words: output,
        links,
    })
}

// The display transport binds the single linear R32_FLOAT output as an SSBO.
// Reuse the raw input's uint[] block after the caller proves the pitch and
// dispatch bounds. A texel-buffer OpImageWrite cannot use that descriptor.
#[cfg(feature = "lab")]
pub fn linear_ssbo(words: &[u32]) -> Result<Vec<u32>> {
    let m = Module::decode(words)?;
    let binding = |slot| {
        m.ops
            .iter()
            .find_map(|&(op, args)| match (op, args) {
                (59, &[ptr, id, _]) if m.set_slot(id) == Ok((0, slot)) => Some((ptr, id)),
                _ => None,
            })
            .ok_or("missing linear binding")
    };
    let (raw, _) = binding(1)?;
    let (ptr, dest) = binding(160)?;
    let image = m.ptr(ptr, 0)?;
    let &[_, float, 5, 0, 0, 0, 2, 3] = m.expect(image, 25)? else {
        return Err("expected R32f texel buffer");
    };
    let find = |op, rest: &[u32]| {
        m.ops
            .iter()
            .find_map(|&(code, args)| (code == op && args.get(1..) == Some(rest)).then(|| args[0]))
            .ok_or("missing linear buffer type")
    };
    let uint = find(21, &[32, 0])?;
    let pointer = find(32, &[12, uint])?;
    let zero = m
        .ops
        .iter()
        .find_map(|&(op, args)| match (op, args) {
            (43, &[ty, id, 0]) if ty == uint => Some(id),
            _ => None,
        })
        .ok_or("missing zero index")?;
    let mut out = words[..5].to_vec();
    let mut next = out[3];
    let mut emit = |op: u32, args: &[u32]| {
        out.push(((args.len() + 1) as u32) << 16 | op);
        out.extend_from_slice(args);
    };
    let mut writes = 0;
    for &(op, args) in &m.ops {
        match (op, args) {
            (17, [47]) => (), // ImageBuffer
            (25, [id, ..]) if *id == image => (),
            (32, [id, ..]) if *id == ptr => (),
            (59, [_, id, ..]) if *id == dest => emit(59, &[raw, dest, 12]),
            (61, [_, _, id]) if *id == dest => (),
            (99, &[source, index, value]) if m.expect(source, 61)? == [image, source, dest] => {
                emit(81, &[float, next, value, 0]);
                emit(124, &[uint, next + 1, next]);
                emit(65, &[pointer, next + 2, dest, zero, index]);
                emit(62, &[next + 2, next + 1]);
                next += 3;
                writes += 1;
            }
            (99, _) => return Err("unexpected linear store"),
            _ => emit(op, args),
        }
    }
    if writes != 1 {
        return Err("expected one linear store");
    }
    out[3] = next;
    Ok(out)
}
