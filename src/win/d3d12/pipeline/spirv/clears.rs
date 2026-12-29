// A compute shader can clear a texture by writing one or more rectangles per
// group. Prove coverage from the coordinates, then check the actual dispatch
// and the view on the recorder. All other programs keep their dispatch.
use super::instructions::{Ids, ops};

/// One component of a coordinate: local * LocalInvocationId + step * WorkgroupId + offset.
#[derive(Default, Clone, Copy)]
struct Axis {
    local: u32,
    step: u32,
    offset: u32,
}

/// A bit marks a channel written as exactly +1.0. The others are +0.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) struct Grid {
    pub extent: [u32; 3],
    pub ones: u32,
}

struct Program<'a> {
    size: [u32; 3],
    builtin: Ids<u32>,
    defs: Ids<&'a [u32]>,
}

impl Program<'_> {
    fn get(&self, id: u32) -> (u32, &[u32]) {
        match self.defs.get(id).split_first() {
            Some((&op, args)) => (op & 65535, args),
            None => (0, &[]),
        }
    }

    fn literal(&self, id: u32) -> Option<u32> {
        match self.get(id) {
            (43, &[_, _, n]) => Some(n),
            (46, _) => Some(0),
            _ => None,
        }
    }

    fn input(&self, var: u32, axis: usize) -> Option<Axis> {
        Some(match self.builtin.get(var) {
            26 => Axis {
                step: 1,
                ..Axis::default()
            },
            27 => Axis {
                local: 1,
                ..Axis::default()
            },
            28 => Axis {
                local: 1,
                step: self.size[axis],
                offset: 0,
            },
            _ => return None,
        })
    }

    fn coord(&self, id: u32, axis: usize, depth: u8) -> Option<Axis> {
        let depth = depth.checked_sub(1)?;
        match self.get(id) {
            (43 | 46, _) => Some(Axis {
                offset: self.literal(id)?,
                ..Axis::default()
            }),
            (61, &[_, _, ptr]) => {
                let (65, &[_, _, var, k]) = self.get(ptr) else {
                    return None;
                };
                (self.literal(k)? as usize == axis).then(|| self.input(var, axis))?
            }
            (81, &[_, _, vector, k]) if k as usize == axis => {
                let (61, &[_, _, var]) = self.get(vector) else {
                    return None;
                };
                self.input(var, axis)
            }
            (124, &[_, _, n]) => self.coord(n, axis, depth),
            (128, &[_, _, a, b]) => {
                let a = self.coord(a, axis, depth)?;
                let b = self.coord(b, axis, depth)?;
                Some(Axis {
                    local: a.local.checked_add(b.local)?,
                    step: a.step.checked_add(b.step)?,
                    offset: a.offset.checked_add(b.offset)?,
                })
            }
            (op @ (132 | 196), &[_, _, base, by]) => {
                let n = self.literal(by)?;
                let n = if op == 196 { 1u32.checked_shl(n)? } else { n };
                let a = self.coord(base, axis, depth)?;
                Some(Axis {
                    local: a.local.checked_mul(n)?,
                    step: a.step.checked_mul(n)?,
                    offset: a.offset.checked_mul(n)?,
                })
            }
            _ => None,
        }
    }

    fn color(&self, id: u32) -> Option<u32> {
        let (ty, parts) = match self.get(id) {
            (46, _) => return Some(0),
            (44 | 80, &[ty, _, ref parts @ ..]) => (ty, parts),
            _ => return None,
        };
        let mut ones = 0;
        for (i, &value) in parts.iter().enumerate() {
            match self.literal(value)? {
                0 => (),
                n if n == 1f32.to_bits() && i < 4 => ones |= 1 << i,
                _ => return None,
            }
        }
        if ones != 0 {
            let (23, &[_, component, 4]) = self.get(ty) else {
                return None;
            };
            if !matches!(self.get(component), (22, &[_, 32])) || parts.len() != 4 {
                return None;
            }
        }
        Some(ones)
    }
}

/// Each store must cover a different block the size of the local group. All
/// blocks together must cover the step in X and Y exactly. Layers are local Z
/// only, so this always requires just one group in Z.
pub(super) fn grid(words: &[u32]) -> Option<Grid> {
    // Bound the cost of looking at unrelated compute kernels.
    if !(5..=1024).contains(&words.len()) || words[3] > 1024 {
        return None;
    }
    let mut p = Program {
        size: [0; 3],
        builtin: Ids::of(words),
        defs: Ids::of(words),
    };
    let mut image = None;
    let mut binding = None;
    let mut set = None;
    let mut array = None;
    let mut entry = None;
    let mut function = None;
    let mut label = None;
    let mut returned = false;
    let mut tiles = Vec::new();
    let mut channels = None;
    let mut step = None;
    for op in ops(words) {
        match (op[0] & 65535, &op[1..]) {
            (15, &[5, id, ..]) if entry.is_none() => entry = Some(id),
            (16, &[id, 17, x, y, z]) if Some(id) == entry && x != 0 && y != 0 && z != 0 => {
                p.size = [x, y, z]
            }
            // In particular, a WorkgroupSize constant can override LocalSize.
            (71, &[v, 11, which @ 26..=28]) => p.builtin.set(v, which),
            (71, &[v, 33, 0]) if binding.is_none() => binding = Some(v),
            (71, &[v, 34, 0]) if set.is_none() => set = Some(v),
            (71, &[_, 25]) => (),
            (25, &[_, _, 1, 0, a @ 0..=1, 0, 2, _]) if array.is_none() => array = Some(a),
            (59, &[_, id, 0]) if image.is_none() => image = Some(id),
            (59, &[_, _, 1]) => (),
            (21, &[_, 32, _]) => (),
            (22, &[id, 32]) | (23, &[id, _, _]) if function.is_none() => p.defs.set(id, op),
            (5 | 14 | 17 | 19 | 32 | 33, _) if function.is_none() => (),
            (43 | 44 | 46 | 61 | 65 | 80 | 81 | 124 | 128 | 132 | 196, &[_, id, ..]) => {
                p.defs.set(id, op)
            }
            (54, &[_, id, _, _]) if function.is_none() && Some(id) == entry => function = Some(id),
            (248, &[id]) if label.is_none() || label == Some(id) => label = Some(0),
            (249, &[next]) if label == Some(0) => label = Some(next),
            (99, &[target, coord, color]) if label == Some(0) && !returned => {
                let mask = p.color(color)?;
                if *channels.get_or_insert(mask) != mask {
                    return None;
                }
                let (61, &[_, _, var]) = p.get(target) else {
                    return None;
                };
                if Some(var) != image || image != binding || image != set {
                    return None;
                }
                let (80, &[_, _, ref coords @ ..]) = p.get(coord) else {
                    return None;
                };
                let [w, h, layers] = p.size;
                if w == 0 || coords.len() != 2 + array? as usize {
                    return None;
                }
                if let Some(&id) = coords.get(2) {
                    let z = p.coord(id, 2, 10)?;
                    if (z.local, z.step, z.offset) != (1, 0, 0) {
                        return None;
                    }
                } else if layers != 1 {
                    return None;
                }
                let x = p.coord(coords[0], 0, 10)?;
                let y = p.coord(coords[1], 1, 10)?;
                if x.local != 1
                    || y.local != 1
                    || x.offset >= x.step
                    || y.offset >= y.step
                    || x.offset % w != 0
                    || y.offset % h != 0
                    || x.step % w != 0
                    || y.step % h != 0
                {
                    return None;
                }
                if *step.get_or_insert((x.step, y.step)) != (x.step, y.step) {
                    return None;
                }
                tiles.push((x.offset, y.offset));
            }
            (253, &[]) if label == Some(0) && !returned => returned = true,
            (56, &[]) if returned => (),
            _ => return None,
        }
    }
    let (x, y) = step?;
    let [w, h, layers] = p.size;
    tiles.sort_unstable();
    if function.is_none()
        || !returned
        || tiles.windows(2).any(|a| a[0] == a[1])
        || (x / w).checked_mul(y / h)? as usize != tiles.len()
    {
        return None;
    }
    Some(Grid {
        extent: [x, y, layers],
        ones: channels?,
    })
}
