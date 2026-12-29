// On a device without VK_EXT_image_view_min_lod a sampler may be shared
// between clamped and unclamped views. Give each clamped pair its own
// sampler. Keep the original mip numbers for Load and GetDimensions.
use super::instructions::{Ids, emit, ops};
use super::*;

unsafe extern "C" {
    fn black_lod_source12(p: *mut c_void, index: u32, words: *mut u32, stage: *mut u32) -> usize;
    fn black_lod_slots12(p: *mut c_void) -> u32;
    fn black_lod_variant12(
        p: *mut c_void,
        modules: *mut Module,
        samplers: *const u32,
        count: u32,
        key: *const u8,
        out: *mut *mut c_void,
    ) -> i32;
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Clamp {
    binding: u32,
    element: u32,
    min: f32,
    empty: bool,
    ones: u32,
}

impl Clamp {
    pub(super) fn new(binding: u32, element: u32, item: &Bound12) -> Self {
        let d = &item.sampler;
        let min = f32::from_bits(d[9]) - d[2] as f32;
        // An out-of-bounds read zeroes the stored channels before the view
        // supplies missing alpha and applies its component mapping.
        let alpha = matches!(d[0], 6..=8 | 16..=18 | 21..=22 | 26 | 34..=38 | 41..=43 |
            46..=47 | 49..=52 | 54..=64 | 67..=69 | 80..=81 | 83..=85 | 88 | 93 | 95..=96);
        let mapping = if d[8] == 0 { roots::IDENTITY } else { d[8] };
        let mut ones = 0;
        for i in 0..4 {
            let source = (mapping >> (3 * i)) & 7;
            if source == 5 || source == 3 && alpha {
                ones |= 1 << i;
            }
        }
        Self {
            ones,
            binding,
            element,
            min,
            empty: min > (d[3] - 1) as f32,
        }
    }
}

pub(super) const HEAP: u32 = 1 << 31;

#[derive(Default)]
pub(super) struct Cache {
    pub(super) active: bool,
    pub(super) heap: Vec<Clamp>,
    views: Vec<Clamp>,
    comparisons: Vec<(u32, u32, u32)>,
    variants: Vec<Variant>,
}

struct Variant {
    original: PipelineId,
    views: Vec<Clamp>,
    comparisons: Vec<(u32, u32, u32)>,
    handle: PipelineId,
    first: u32,
    samplers: Vec<(u32, u32, f32)>,
}

impl Cache {
    pub(super) fn select(&mut self, p: &Pipeline, writes: &mut Vec<Write>) -> Result<*mut c_void> {
        self.views.clear();
        self.comparisons.clear();
        self.views.extend_from_slice(&self.heap);
        for w in writes.iter() {
            let d = &w.item.sampler;
            if p.slots
                .get(w.binding as usize)
                .is_some_and(|s| s.descriptor == 0)
                && d[0] & 0x180 == 0x80
            {
                self.comparisons.push((w.binding, w.element, d[6]));
            }
            if d[9] != 0
                && p.slots
                    .get(w.binding as usize)
                    .is_some_and(|s| s.descriptor == 2)
            {
                self.views.push(Clamp::new(w.binding, w.element, &w.item));
            }
        }
        let variant = match self.variants.iter().position(|v| {
            v.original == p.handle && v.views == self.views && v.comparisons == self.comparisons
        }) {
            Some(i) => &self.variants[i],
            None => {
                self.variants.push(Variant::build(
                    p.handle,
                    self.views.clone(),
                    self.comparisons.clone(),
                )?);
                self.variants.last().unwrap()
            }
        };
        for (i, &(binding, element, min)) in variant.samplers.iter().enumerate() {
            let mut item = writes
                .iter()
                .find(|w| w.binding == binding && w.element == element)
                .ok_or("missing sampler for clamped D3D12 view")?
                .item;
            for n in [11, 12] {
                item.sampler[n] = f32::from_bits(item.sampler[n]).max(min).to_bits();
            }
            writes.push(Write {
                binding: variant.first + i as u32,
                element: 0,
                item,
            });
        }
        Ok(variant.handle.0)
    }
}

impl Variant {
    fn build(
        original: PipelineId,
        views: Vec<Clamp>,
        comparisons: Vec<(u32, u32, u32)>,
    ) -> Result<Self> {
        let first = unsafe { black_lod_slots12(original.0) };
        let mut v = Self {
            original,
            views,
            comparisons,
            handle: original,
            first,
            samplers: Vec::new(),
        };
        let mut code = Vec::new();
        for i in 0..5 {
            let mut stage = 0;
            let n = unsafe { black_lod_source12(original.0, i, std::ptr::null_mut(), &mut stage) };
            if n == 0 {
                break;
            }
            let mut words = vec![0; n];
            unsafe { black_lod_source12(original.0, i, words.as_mut_ptr(), &mut stage) };
            code.push((stage, v.lower(&words)?));
        }
        if !code.is_empty() {
            let mut key = Sha256::new();
            key.update(b"view-min-lod-gather");
            key.update(v.comparisons.len().to_le_bytes());
            for &(b, i, func) in &v.comparisons {
                for n in [b, i, func] {
                    key.update(n.to_le_bytes());
                }
            }
            for c in &v.views {
                for word in [
                    c.binding,
                    c.element,
                    c.min.to_bits(),
                    u32::from(c.empty),
                    c.ones,
                ] {
                    key.update(word.to_le_bytes());
                }
            }
            let mut modules: Vec<_> = code
                .iter()
                .map(|(stage, w)| Module {
                    words: w.as_ptr(),
                    bytes: w.len() * 4,
                    stage: *stage,
                    grid: Default::default(),
                    packed: std::ptr::null_mut(),
                    shader: 0,
                })
                .collect();
            let samplers: Vec<_> = v.samplers.iter().map(|s| s.0).collect();
            vk(
                unsafe {
                    black_lod_variant12(
                        original.0,
                        modules.as_mut_ptr(),
                        samplers.as_ptr(),
                        samplers.len() as u32,
                        key.finalize().as_ptr(),
                        &mut v.handle.0,
                    )
                },
                "clamp D3D12 image LOD",
            )?;
        }
        Ok(v)
    }

    fn lower(&mut self, words: &[u32]) -> Result<Vec<u32>> {
        let mut ids = Ids::<Option<(u32, u32)>>::of(words);
        let mut indices = Ids::<u32>::of(words);
        let mut sampled = Ids::<Option<(u32, u32, u32)>>::of(words);
        let mut heap = Ids::<bool>::of(words);
        if self.views.iter().any(|c| c.binding & HEAP != 0) {
            for op in ops(words) {
                if let [_, id, 34, 1] = *op
                    && op[0] & 65535 == 71
                {
                    heap.set(id, true);
                }
            }
        }
        let mut constants = Ids::<Option<u32>>::of(words);
        let mut types = Ids::<u32>::of(words);
        let mut vectors = Ids::<u32>::of(words);
        let mut integers = [0; 2];
        let mut float = 0;
        let mut bool_type = 0;
        let mut bool4 = 0;
        let mut sampler = 0;
        let mut pointer = 0;
        let mut next = words[3];
        let mut fresh = || {
            let id = next;
            next += 1;
            id
        };
        let (mut annotations, mut globals, mut body) = (vec![], vec![], vec![]);
        let mut pairs = Vec::new();
        let mut variables = Vec::new();
        let mut in_function = false;
        for op in ops(words) {
            let code = op[0] & 65535;
            match (code, &op[1..]) {
                (71, &[id, 33, b]) => {
                    ids.set(id, Some((if heap.get(id) { HEAP | b } else { b }, 0)))
                }
                (20, &[id]) => bool_type = id,
                (22, &[id, 32]) => float = id,
                (21, &[id, 32, signed @ 0..=1]) => integers[signed as usize] = id,
                (23, &[id, t, 4]) if t == bool_type => bool4 = id,
                (23, &[id, t, 4]) => vectors.set(id, t),
                (26, &[id]) => sampler = id,
                (32, &[id, 0, t]) if t == sampler => pointer = id,
                (43, &[_, id, n]) => constants.set(id, Some(n)),
                (65 | 66, &[_, id, base, index]) => {
                    if let Some((b, _)) = ids.get(base) {
                        ids.set(id, Some((b, constants.get(index).unwrap_or(0))));
                        if constants.get(index).is_none() {
                            indices.set(id, index);
                        }
                    }
                }
                (61 | 83 | 100, &[_, id, from, ..]) => {
                    ids.set(id, ids.get(from));
                    indices.set(id, indices.get(from));
                }
                (54, _) => in_function = true,
                _ => (),
            }
            if op.len() >= 3 && integers.contains(&op[1]) {
                types.set(op[2], op[1]);
            }
            if !in_function {
                continue;
            }
            if code == 86 {
                ids.set(op[2], ids.get(op[3]));
                indices.set(op[2], indices.get(op[3]));
                sampled.set(op[2], Some((op[1], op[3], op[4])));
            }
            let Some((binding, element)) = op.get(3).and_then(|&id| ids.get(id)) else {
                body.extend_from_slice(op);
                continue;
            };
            let index = indices.get(op[3]);
            let mut result = op[2];
            let at = body.len();
            body.extend_from_slice(op);
            for c in self
                .views
                .iter()
                .filter(|c| c.binding == binding && (index != 0 || c.element == element))
            {
                let fetch = code == 95 && op.len() >= 7 && op[5] & 2 != 0 && c.min >= 1.0;
                // Gather always uses the first level, even with a sampler.
                let empty =
                    c.empty && (87..=97).contains(&code) || matches!(code, 96 | 97) && c.min >= 1.;
                let sample = !c.empty
                    && (if index == 0 {
                        code == 86
                    } else {
                        (87..=94).contains(&code)
                    });
                if !fetch && !empty && !sample {
                    continue;
                }
                let value = fresh();
                if index == 0 && empty {
                    body.truncate(at);
                }
                let ones = if code == 96 {
                    if constants
                        .get(op[5])
                        .is_some_and(|i| i < 4 && c.ones & (1 << i) != 0)
                    {
                        15
                    } else {
                        0
                    }
                } else {
                    c.ones
                };
                if sample {
                    let (pair, image, source) = sampled
                        .get(if code == 86 { op[2] } else { op[3] })
                        .ok_or("missing sampled image for clamped D3D12 view")?;
                    if indices.get(source) != 0 && matches!(code, 88 | 90 | 92 | 94) {
                        // A heap sampler has no fixed binding to clone. Clamp
                        // SampleLevel's floating-point operand for this view.
                        let mask = if matches!(code, 90 | 94) { 6 } else { 5 };
                        if op.len() <= mask + 1 || op[mask] & 2 == 0 {
                            return Err("indirect sampler without explicit D3D12 level".into());
                        }
                        if bool_type == 0 {
                            bool_type = fresh();
                            emit(&mut globals, 20, &[bool_type]);
                        }
                        let (least, below, level) = (fresh(), fresh(), fresh());
                        let lod = op[mask + 1];
                        emit(&mut globals, 43, &[float, least, c.min.to_bits()]);
                        emit(&mut body, 184, &[bool_type, below, lod, least]);
                        emit(&mut body, 169, &[float, level, below, least, lod]);
                        let start = body.len();
                        body.extend_from_slice(op);
                        body[start + 2] = value;
                        body[start + mask + 1] = level;
                    } else {
                        let (b, i) = ids
                            .get(source)
                            .filter(|_| indices.get(source) == 0)
                            .ok_or("indirect sampler for clamped D3D12 view")?;
                        let key = (b, i, c.min);
                        let slot = match pairs.iter().position(|p| *p == key) {
                            Some(i) => i,
                            None => {
                                let var = fresh();
                                let binding = self.first + self.samplers.len() as u32;
                                self.samplers.push(key);
                                pairs.push(key);
                                variables.push(var);
                                emit(&mut annotations, 71, &[var, 34, 0]);
                                emit(&mut annotations, 71, &[var, 33, binding]);
                                emit(&mut globals, 59, &[pointer, var, 0]);
                                pairs.len() - 1
                            }
                        };
                        let loaded = fresh();
                        if code == 86 {
                            body.truncate(at);
                            emit(&mut body, 61, &[sampler, loaded, variables[slot]]);
                            emit(&mut body, 86, &[pair, op[2], image, loaded]);
                            break;
                        }
                        let combined = fresh();
                        emit(&mut body, 61, &[sampler, loaded, variables[slot]]);
                        emit(&mut body, 86, &[pair, combined, image, loaded]);
                        let start = body.len();
                        body.extend_from_slice(op);
                        body[start + 2] = value;
                        body[start + 3] = combined;
                    }
                } else if code == 97 {
                    // GatherCmp compares the reference to the out-of-bounds texel.
                    let (_, _, source) = sampled.get(op[3]).ok_or("missing gather sampler")?;
                    let (_, _, func) = self
                        .comparisons
                        .iter()
                        .find(|&&(b, i, _)| ids.get(source) == Some((b, i)))
                        .ok_or("missing D3D12 comparison function")?;
                    let scalar = vectors.get(op[1]);
                    let (zero, one) = (fresh(), fresh());
                    emit(&mut globals, 46, &[scalar, zero]);
                    emit(&mut globals, 43, &[scalar, one, 1f32.to_bits()]);
                    let answer = match *func {
                        1 => zero,
                        8 => one,
                        2..=7 => {
                            if bool_type == 0 {
                                bool_type = fresh();
                                emit(&mut globals, 20, &[bool_type]);
                            }
                            let compare = [184, 180, 188, 186, 183, 190][*func as usize - 2];
                            let (test, answer) = (fresh(), fresh());
                            emit(
                                &mut body,
                                compare,
                                &[
                                    bool_type,
                                    test,
                                    op[5],
                                    if ones & 1 == 0 { zero } else { one },
                                ],
                            );
                            emit(&mut body, 169, &[scalar, answer, test, one, zero]);
                            answer
                        }
                        _ => return Err("invalid gather comparison".into()),
                    };
                    emit(
                        &mut body,
                        80,
                        &[op[1], value, answer, answer, answer, answer],
                    );
                } else if ones != 0 && vectors.get(op[1]) != 0 {
                    let scalar = vectors.get(op[1]);
                    let (zero, one) = (fresh(), fresh());
                    emit(&mut globals, 46, &[scalar, zero]);
                    emit(
                        &mut globals,
                        43,
                        &[
                            scalar,
                            one,
                            if integers.contains(&scalar) {
                                1
                            } else {
                                1f32.to_bits()
                            },
                        ],
                    );
                    let parts = [0, 1, 2, 3].map(|i| if ones & (1 << i) != 0 { one } else { zero });
                    emit(
                        &mut globals,
                        44,
                        &[op[1], value, parts[0], parts[1], parts[2], parts[3]],
                    );
                } else {
                    emit(&mut globals, 46, &[op[1], value]);
                }
                if index == 0 && empty {
                    emit(&mut body, 83, &[op[1], op[2], value]);
                    break;
                }
                if bool_type == 0 {
                    bool_type = fresh();
                    emit(&mut globals, 20, &[bool_type]);
                }
                let mut condition = 0;
                for (operand, literal, comparison) in [
                    (index, c.element, 170),
                    (if fetch && !empty { op[6] } else { 0 }, c.min as u32, 176),
                ] {
                    if operand == 0 {
                        continue;
                    }
                    let ty = types.get(operand);
                    if ty == 0 {
                        return Err("invalid D3D12 texture index or level".into());
                    }
                    let (constant, test) = (fresh(), fresh());
                    emit(&mut globals, 43, &[ty, constant, literal]);
                    emit(&mut body, comparison, &[bool_type, test, operand, constant]);
                    if condition == 0 {
                        condition = test;
                    } else {
                        let both = fresh();
                        emit(&mut body, 167, &[bool_type, both, condition, test]);
                        condition = both;
                    }
                }
                // Before SPIR-V 1.4 a vector select requires a vector condition.
                if !matches!(code, 89 | 90 | 93 | 94) {
                    if bool4 == 0 {
                        bool4 = fresh();
                        emit(&mut globals, 23, &[bool4, bool_type, 4]);
                    }
                    let mask = fresh();
                    emit(
                        &mut body,
                        80,
                        &[bool4, mask, condition, condition, condition, condition],
                    );
                    condition = mask;
                }
                if result == op[2] {
                    result = fresh();
                    body[at + 2] = result;
                }
                let selected = fresh();
                emit(&mut body, 169, &[op[1], selected, condition, value, result]);
                result = selected;
            }
            if result != op[2] {
                emit(&mut body, 83, &[op[1], op[2], result]);
            }
        }
        let mut out = words[..5].to_vec();
        out[3] = next;
        for op in ops(words) {
            let code = op[0] & 65535;
            if code == 54 {
                break;
            }
            if (19..=39).contains(&code) {
                out.append(&mut annotations);
            }
            if code == 15 && words[1] >= 0x10400 {
                out.push(op[0] + ((variables.len() as u32) << 16));
                out.extend_from_slice(&op[1..]);
                out.extend_from_slice(&variables);
            } else {
                out.extend_from_slice(op);
            }
        }
        out.extend(globals);
        out.extend(body);
        Ok(out)
    }
}

#[test]
fn one_sampler_can_read_two_views_with_different_limits() -> Result<()> {
    let mut w = vec![0x07230203, 0x10300, 0, 20, 0];
    for (id, binding) in [(4, 0), (5, 1), (6, 2)] {
        emit(&mut w, 71, &[id, 33, binding]);
    }
    emit(&mut w, 26, &[1]);
    emit(&mut w, 32, &[2, 0, 1]);
    emit(&mut w, 54, &[3, 7, 0, 8]);
    for (id, var) in [(9, 4), (10, 5), (11, 6)] {
        emit(&mut w, 61, &[if var == 6 { 1 } else { 12 }, id, var]);
    }
    for (result, image) in [(14, 9), (15, 10), (16, 9)] {
        emit(&mut w, 86, &[13, result, image, 11]);
    }
    let mut variant = Variant {
        original: PipelineId(std::ptr::null_mut()),
        handle: PipelineId(std::ptr::null_mut()),
        views: vec![Clamp {
            binding: 0,
            element: 0,
            min: 1.25,
            empty: false,
            ones: 0,
        }],
        comparisons: vec![],
        first: 3,
        samplers: vec![],
    };
    let out = variant.lower(&w)?;
    assert_eq!(variant.samplers, [(2, 0, 1.25)]);
    let pairs: Vec<_> = ops(&out)
        .filter(|op| op[0] & 65535 == 86)
        .map(|op| op[4])
        .collect();
    assert_ne!(pairs[0], 11);
    assert_eq!(pairs[1], 11);
    assert_ne!(pairs[2], 11);
    Ok(())
}
