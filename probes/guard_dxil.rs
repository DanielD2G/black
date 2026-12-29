// Input is the fixed compute profile, with one nonempty read-only uint[].
// The caller validates the result before considering execution.
use super::*;

struct Writer {
    output: Vec<u32>,
    next: u32,
}

impl Writer {
    fn fresh(&mut self) -> u32 {
        let id = self.next;
        self.next += 1;
        id
    }

    fn emit(&mut self, op: u32, args: &[u32]) {
        self.output.push((args.len() as u32 + 1) << 16 | op);
        self.output.extend_from_slice(args);
    }

    fn declare(&mut self, m: &Module, op: u32, args: &[u32]) -> u32 {
        for &(code, fields) in &m.ops {
            if code == op && fields.get(1..) == Some(args) {
                return fields[0];
            }
        }
        let id = self.fresh();
        let mut fields = vec![id];
        fields.extend_from_slice(args);
        self.emit(op, &fields);
        id
    }
}

pub(super) fn guard(words: &[u32]) -> Result<Vec<u32>> {
    let m = Module::decode(words)?;
    if m.ops.iter().any(|&(op, _)| op == 246) {
        return Err("unbounded loop");
    }
    let mut out = Writer {
        output: words[..5].to_vec(),
        next: words[3],
    };
    if !m.ops.contains(&(17, &[50])) {
        out.emit(17, &[50]); // ImageQuery
    }
    let mut ops = m.ops.iter().copied().peekable();
    while let Some(&(op, args)) = ops.peek() {
        if op == 54 {
            break;
        }
        out.emit(op, args);
        ops.next();
    }
    let uint = out.declare(&m, 21, &[32, 0]);
    let float = out.declare(&m, 22, &[32]);
    let boolean = out.declare(&m, 20, &[]);
    let pair = out.declare(&m, 23, &[uint, 2]);
    let rgba = out.declare(&m, 23, &[float, 4]);
    let mask2 = out.declare(&m, 23, &[boolean, 2]);
    let mask4 = out.declare(&m, 23, &[boolean, 4]);
    let zero = out.fresh();
    out.emit(43, &[uint, zero, 0]);
    let origin = out.fresh();
    out.emit(46, &[pair, origin]);
    let black = out.fresh();
    out.emit(46, &[rgba, black]);
    let mut valid = Map::new();
    let mut phi_sources = Map::new();
    let mut block = 0;
    let raw = m
        .ops
        .iter()
        .find_map(|&(op, args)| match (op, args) {
            (59, &[_, id, 12]) => Some(id),
            _ => None,
        })
        .ok_or("missing RAW")?;
    let count = out.fresh();
    let mut stores = 0;
    for (op, args) in ops {
        match (op, args) {
            (248, &[label]) if block == 0 => {
                out.emit(248, &[label]);
                out.emit(68, &[uint, count, raw, 0]);
                block = label;
                continue;
            }
            (248, &[label]) => block = label,
            (65, &[ptr, id, base, member, position]) => {
                let &[_, _, class] = m.expect(base, 59)? else {
                    return Err("unexpected access chain base");
                };
                if m.constant(member)? != 0 {
                    return Err("unexpected block member");
                }
                match class {
                    2 if m.constant(position)? == 0 => (),
                    12 if base == raw && m.ptr(ptr, 12)? == uint => {
                        // raw12 only accepts nonempty views. Redirect before forming the pointer.
                        let ok = out.fresh();
                        let safe = out.fresh();
                        out.emit(176, &[boolean, ok, position, count]);
                        out.emit(169, &[uint, safe, ok, position, zero]);
                        out.emit(65, &[ptr, id, base, member, safe]);
                        valid.insert(id, ok);
                        continue;
                    }
                    _ => return Err("unsupported buffer access"),
                }
            }
            (65, &[_, _, base, index]) => {
                let &[ptr, _, 1] = m.expect(base, 59)? else {
                    return Err("expected input component");
                };
                let vector = m.ptr(ptr, 1)?;
                if m.expect(vector, 23)? != [vector, uint, 3] || m.constant(index)? >= 3 {
                    return Err("invalid compute input lane");
                }
            }
            (61, &[ty, id, ptr]) => {
                if let Some(&ok) = valid.get(&ptr) {
                    if ty != uint {
                        return Err("expected raw uint load");
                    }
                    let value = out.fresh();
                    out.emit(61, &[uint, value, ptr]);
                    out.emit(169, &[uint, id, ok, value, zero]);
                    continue;
                }
                match m.ids.get(&ptr) {
                    Some((59, [_, _, 0 | 1])) | Some((65, [_, _, _, _, _] | [_, _, _, _])) => (),
                    _ => return Err("unverified load"),
                }
            }
            (95, &[ty, id, image, xy, 2, lod]) if ty == rgba && m.constant(lod)? == 0 => {
                let size = out.fresh();
                let inside = out.fresh();
                let safe = out.fresh();
                let all = out.fresh();
                let mask = out.fresh();
                let value = out.fresh();
                out.emit(103, &[pair, size, image, lod]);
                out.emit(176, &[mask2, inside, xy, size]);
                out.emit(169, &[pair, safe, inside, xy, origin]);
                out.emit(95, &[ty, value, image, safe, 2, lod]);
                out.emit(155, &[boolean, all, inside]);
                out.emit(80, &[mask4, mask, all, all, all, all]);
                out.emit(169, &[ty, id, mask, value, black]);
                continue;
            }
            (99, &[image, xy, _]) => {
                let size = out.fresh();
                let inside = out.fresh();
                let all = out.fresh();
                let write = out.fresh();
                let next = out.fresh();
                out.emit(104, &[pair, size, image]);
                out.emit(176, &[mask2, inside, xy, size]);
                out.emit(155, &[boolean, all, inside]);
                out.emit(247, &[next, 0]);
                out.emit(250, &[all, write, next]);
                out.emit(248, &[write]);
                out.emit(99, args);
                out.emit(249, &[next]);
                out.emit(248, &[next]);
                phi_sources.insert(block, next);
                stores += 1;
                continue;
            }
            (245, _) => {
                // A guarded write moves the predecessor's outgoing edges into its merge block.
                let mut fields = args.to_vec();
                for parent in fields.iter_mut().skip(3).step_by(2) {
                    if let Some(&label) = phi_sources.get(parent) {
                        *parent = label;
                    }
                }
                out.emit(245, &fields);
                continue;
            }
            (95, _) => return Err("unsupported fetch level or operands"),
            (88, [_, _, _, _, 2, _]) | (104, [_, _, _]) => (),
            (
                54
                | 56
                | 80
                | 81
                | 86
                | 109..=112
                | 124
                | 128..=133
                | 136
                | 166..=167
                | 169..=179
                | 194..=199
                | 247
                | 249
                | 250
                | 253,
                _,
            ) => (),
            _ => return Err("outside guarded instruction profile"),
        }
        out.emit(op, args);
    }
    if stores == 0 || out.output.len() > 262144 || out.next > 262144 {
        return Err("invalid guarded module size or stores");
    }
    out.output[3] = out.next;
    Ok(out.output)
}
