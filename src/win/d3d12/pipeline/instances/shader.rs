// Extend Black's read-only fixed-register programs with a flat per-instance table selector.
// Sample and load values before selecting them. Implicit derivatives therefore
// stay in the same control flow, without requiring nonuniform descriptor indexing.
use super::*;
use std::collections::BTreeMap;

fn op(out: &mut Vec<u32>, code: u32, args: &[u32]) {
    out.push(((args.len() as u32 + 1) << 16) | code);
    out.extend_from_slice(args);
}

struct Module {
    next: u32,
    types: BTreeMap<(u32, Vec<u32>), u32>,
    declarations: Vec<u32>,
    annotations: Vec<u32>,
    body: Vec<u32>,
}

impl Module {
    fn id(&mut self) -> u32 {
        let n = self.next;
        self.next += 1;
        n
    }

    fn ty(&mut self, code: u32, operands: &[u32]) -> u32 {
        let key = (code, operands.to_vec());
        if let Some(&id) = self.types.get(&key) {
            return id;
        }
        let id = self.id();
        self.types.insert(key, id);
        let mut a = vec![id];
        a.extend_from_slice(operands);
        op(&mut self.declarations, code, &a);
        id
    }

    fn variable(&mut self, ty: u32, storage: u32) -> u32 {
        let ptr = self.ty(32, &[storage, ty]);
        let id = self.id();
        op(&mut self.declarations, 59, &[ptr, id, storage]);
        id
    }

    fn constant(&mut self, ty: u32, n: u32) -> u32 {
        let id = self.id();
        op(&mut self.declarations, 43, &[ty, id, n]);
        id
    }

    fn vertex(&mut self, uint: u32, varying: u32, entry: &mut Vec<u32>) {
        let input = self.variable(uint, 1);
        entry.push(input);
        op(&mut self.annotations, 71, &[input, 11, 43]); // InstanceIndex
        let len = self.constant(uint, (BATCH / 16) as u32);
        let vector = self.ty(23, &[uint, 4]);
        let array = self.ty(28, &[vector, len]);
        let block = self.ty(30, &[array]);
        op(&mut self.annotations, 71, &[array, 6, 16]);
        op(&mut self.annotations, 71, &[block, 2]);
        op(&mut self.annotations, 72, &[block, 0, 35, 0]);
        let data = self.variable(block, 2);
        op(&mut self.annotations, 71, &[data, 34, 0]);
        op(&mut self.annotations, 71, &[data, 33, 144]);
        let ptr = self.ty(32, &[2, uint]);
        let zero = self.constant(uint, 0);
        let two = self.constant(uint, 2);
        let three = self.constant(uint, 3);
        let four = self.constant(uint, 4);
        let byte_mask = self.constant(uint, 255);
        let [
            idx,
            row,
            word,
            lane,
            at,
            packed,
            byte,
            shift,
            shifted,
            value,
        ] = std::array::from_fn(|_| self.id());
        op(&mut self.body, 61, &[uint, idx, input]);
        op(&mut self.body, 194, &[uint, row, idx, four]);
        op(&mut self.body, 194, &[uint, word, idx, two]);
        op(&mut self.body, 199, &[uint, lane, word, three]);
        op(&mut self.body, 65, &[ptr, at, data, zero, row, lane]);
        op(&mut self.body, 61, &[uint, packed, at]);
        op(&mut self.body, 199, &[uint, byte, idx, three]);
        op(&mut self.body, 196, &[uint, shift, byte, three]);
        op(&mut self.body, 194, &[uint, shifted, packed, shift]);
        op(&mut self.body, 199, &[uint, value, shifted, byte_mask]);
        op(&mut self.body, 62, &[varying, value]);
    }

    fn select(
        &mut self,
        ty: u32,
        value: u32,
        choices: [u32; TABLES],
        masks: &[u32; TABLES],
    ) -> Option<()> {
        if !self
            .types
            .iter()
            .any(|((code, a), &id)| id == ty && *code == 23 && a[1] == 4)
        {
            return None;
        }
        let mut last = choices[0];
        for i in 1..TABLES {
            let id = if i + 1 == TABLES { value } else { self.id() };
            op(&mut self.body, 169, &[ty, id, masks[i], choices[i], last]);
            last = id;
        }
        Some(())
    }
}

// Only accept fixed-register programs without cross-invocation operations,
// side effects or instruction shapes with unhandled resource uses.
fn rewrite(
    words: &[u32],
    location: u32,
    slots: &BTreeMap<u32, [u32; TABLES]>,
    vertex: bool,
) -> Option<Vec<u32>> {
    if !matches!(words.get(1), Some(0x10000 | 0x10300)) {
        return None;
    }
    let mut m = Module {
        next: words[3],
        types: BTreeMap::new(),
        declarations: Vec::new(),
        annotations: Vec::new(),
        body: Vec::new(),
    };
    let mut variables = BTreeMap::new();
    let mut function = false;
    let mut ops = Vec::new();
    let mut tail = &words[5..];
    while let Some(&word) = tail.first() {
        let n = (word >> 16) as usize;
        let code = word & 65535;
        let a = tail.get(1..n)?;
        match (code, a) {
            (71, [_, 11, 43 | 7 | 9 | 10 | 4425 | 4426]) | (71, [_, 30, 15]) => return None,
            (71, [id, 33, number]) => {
                variables.insert(*id, *slots.get(number)?);
            }
            (20..=23 | 32, [id, operands @ ..]) => {
                m.types.insert((code, operands.to_vec()), *id);
            }
            (54, _) if function => return None,
            (54, _) => function = true,
            (57 | 99 | 224..=242 | 252 | 333..=366 | 5380, _) => return None,
            _ => (),
        }
        ops.push((code, a));
        tail = &tail[n..];
    }
    let uint = m.ty(21, &[32, 0]);
    let varying = m.variable(uint, if vertex { 3 } else { 1 });
    op(&mut m.annotations, 71, &[varying, 30, location]);
    op(&mut m.annotations, 71, &[varying, 14]);
    let mut entry = vec![varying];
    let mut masks = [0; TABLES];
    if vertex {
        m.vertex(uint, varying, &mut entry);
    } else {
        let boolean = m.ty(20, &[]);
        let bool4 = m.ty(23, &[boolean, 4]);
        let index = m.id();
        op(&mut m.body, 61, &[uint, index, varying]);
        for (i, mask) in masks.iter_mut().enumerate().skip(1) {
            let val = m.constant(uint, i as u32);
            let test = m.id();
            *mask = m.id();
            op(&mut m.body, 170, &[boolean, test, index, val]);
            op(&mut m.body, 80, &[bool4, *mask, test, test, test, test]);
        }
    }
    let mut output = words[..5].to_vec();
    let mut defs = Vec::new();
    let mut copies = BTreeMap::<u32, [u32; TABLES]>::new();
    let mut body = false;
    let mut uniforms = std::collections::BTreeSet::new();
    for (code, a) in ops {
        if code == 15 {
            let mut args = a.to_vec();
            args.extend_from_slice(&entry);
            op(&mut output, code, &args);
        } else if matches!(code, 5 | 6) {
            if !variables.contains_key(&a[0]) {
                op(&mut output, code, a);
            }
        } else if matches!(code, 71 | 72 | 16) {
            if code != 71 || !variables.contains_key(&a[0]) {
                op(&mut output, code, a);
            } else if !matches!(a[1], 33 | 34) {
                return None;
            }
        } else if code == 59 && variables.contains_key(&a[1]) {
            let ids = std::array::from_fn(|_| m.id());
            for (&id, &number) in ids.iter().zip(&variables[&a[1]]) {
                op(&mut defs, 59, &[a[0], id, a[2]]);
                op(&mut m.annotations, 71, &[id, 33, number]);
                op(&mut m.annotations, 71, &[id, 34, 0]);
            }
            if a[2] == 2 {
                uniforms.insert(a[1]);
            }
            copies.insert(a[1], ids);
        } else if code == 248 && !body {
            body = true;
            op(&mut defs, code, a);
        } else if body && code == 59 {
            // Function variables must precede the selector's instructions.
            op(&mut defs, code, a);
        } else if !body {
            if matches!(code, 10 | 11 | 14 | 17) {
                op(&mut output, code, a);
            } else {
                if code == 54 {
                    defs.append(&mut m.declarations);
                }
                op(&mut defs, code, a);
            }
        } else if !vertex
            && a.len() >= 3
            && matches!(code, 61 | 65 | 86 | 87 | 88)
            && copies.contains_key(&a[2])
        {
            let values = std::array::from_fn(|_| m.id());
            for i in 0..TABLES {
                let mut variant = a.to_vec();
                variant[1] = values[i];
                variant[2] = copies[&a[2]][i];
                if code == 86 {
                    variant[3] = copies.get(&a[3])?[i];
                }
                op(&mut m.body, code, &variant);
            }
            if code == 65 && uniforms.contains(&a[2]) {
                uniforms.insert(a[1]);
            }
            if code == 61 && uniforms.contains(&a[2]) || matches!(code, 87 | 88) {
                m.select(a[0], a[1], values, &masks)?;
            } else {
                copies.insert(a[1], values);
            }
        } else {
            if a.iter().any(|id| copies.contains_key(id)) {
                return None;
            }
            op(&mut m.body, code, a);
        }
    }
    output[3] = m.next;
    output.extend(m.annotations);
    output.extend(defs);
    output.extend(m.body);
    Some(output)
}

pub(super) fn expand(s: &d3d11::Program, native: bool) -> Option<d3d11::Program> {
    if s.bindings.is_empty()
        || s.bindings.len() > 8
        || s.flip_viewport != native
        || s.attributes.iter().any(|a| a.rate != 0)
    {
        return None;
    }
    let base = if native { d3d11::STAGE_SLOTS } else { 0 };
    let mut slots = BTreeMap::new();
    let mut numbers = [160, 288, 304];
    let limits = [288, 304, 318];
    for b in &s.bindings {
        if b.number < 160 || b.number >= 318 || b.layers == d3d11::Binding::RAW {
            return None;
        }
        let k = if b.number < 288 {
            0
        } else if b.number < 304 {
            1
        } else {
            2
        };
        if numbers[k] + TABLES as u32 > limits[k] {
            return None;
        }
        slots.insert(
            b.number - base,
            std::array::from_fn(|_| {
                numbers[k] += 1;
                numbers[k] - 1
            }),
        );
    }
    if numbers[2] > 308 || numbers[0] > 176 {
        return None;
    }
    let mut bindings = vec![d3d11::Binding {
        number: 144,
        vectors: (BATCH / 16) as u32,
        layers: 0,
    }];
    bindings.extend((0..TABLES).flat_map(|i| {
        let slots = &slots;
        s.bindings.iter().map(move |b| d3d11::Binding {
            number: slots[&(b.number - base)][i],
            ..*b
        })
    }));
    Some(d3d11::Program {
        vertex: rewrite(&s.vertex, 15, &slots, true)?,
        pixel: rewrite(&s.pixel, 15, &slots, false)?,
        bindings,
        attributes: s.attributes.clone(),
        vertex_id_streams: s.vertex_id_streams,
        instance_id: s.instance_id,
        writes_color: s.writes_color,
        color_masks: s.color_masks,
        flip_viewport: s.flip_viewport,
    })
}
