// Represent unsigned mask arithmetic as a pair of 32-bit words. The byte
// stride of structured u64 buffers stays eight. Refuse operations that would
// require emulating an atomic or changing a storage layout.
use std::collections::BTreeSet;

fn emit(out: &mut Vec<u32>, op: u32, operands: &[u32]) {
    out.push(op | ((operands.len() as u32 + 1) << 16));
    out.extend_from_slice(operands);
}

struct Builder {
    code: Vec<u32>,
    uint: u32,
    boolean: u32,
    pair: u32,
    zero: u32,
    mask: u32,
    width: u32,
}

impl Builder {
    fn id(&mut self) -> u32 {
        let id = self.code[3];
        self.code[3] += 1;
        id
    }
    fn expr(&mut self, op: u32, ty: u32, a: u32, b: u32) -> u32 {
        let id = self.id();
        emit(&mut self.code, op, &[ty, id, a, b]);
        id
    }
    fn split(&mut self, x: u32) -> [u32; 2] {
        [
            self.expr(81, self.uint, x, 0),
            self.expr(81, self.uint, x, 1),
        ]
    }
    fn select(&mut self, cond: u32, yes: u32, no: u32) -> u32 {
        let id = self.id();
        emit(&mut self.code, 169, &[self.uint, id, cond, yes, no]);
        id
    }
    fn shift(&mut self, op: u32, id: u32, value: u32, shift: u32) {
        let mut words = self.split(value);
        if op == 194 {
            words.reverse();
        }
        let count = self.expr(81, self.uint, shift, 0);
        let large = self.expr(174, self.boolean, count, self.width);
        let n = self.expr(199, self.uint, count, self.mask);
        let zero = self.expr(170, self.boolean, n, self.zero);
        // Mask both shift distances even when the final select ignores
        // one side. A shift by the scalar width is undefined in SPIR-V.
        let neg = self.expr(130, self.uint, self.zero, n);
        let inverse = self.expr(199, self.uint, neg, self.mask);
        let carry = self.expr(
            if op == 194 { 196 } else { 194 },
            self.uint,
            words[0],
            inverse,
        );
        let carry = self.select(zero, self.zero, carry);
        let low = self.expr(op, self.uint, words[0], n);
        let high = self.expr(op, self.uint, words[1], n);
        let high = self.expr(197, self.uint, high, carry);
        let high = self.select(large, low, high);
        let low = self.select(large, self.zero, low);
        let (x, y) = if op == 194 { (high, low) } else { (low, high) };
        emit(&mut self.code, 80, &[self.pair, id, x, y]);
    }
    fn compare(&mut self, op: u32, id: u32, x: u32, y: u32) {
        let [a, b] = self.split(x);
        let [c, d] = self.split(y);
        let lo = self.expr(op, self.boolean, a, c);
        let hi = self.expr(op, self.boolean, b, d);
        if op == 170 || op == 171 {
            emit(
                &mut self.code,
                if op == 170 { 167 } else { 166 },
                &[self.boolean, id, hi, lo],
            );
        } else {
            let same = self.expr(170, self.boolean, b, d);
            emit(&mut self.code, 169, &[self.boolean, id, same, lo, hi]);
        }
    }
}

// link() already checked the instruction lengths and result bound.
pub(super) fn lower(words: &mut Vec<u32>) -> Result<(), String> {
    let mut ops = Vec::new();
    let mut tail = &words[5..];
    while !tail.is_empty() {
        let n = (tail[0] >> 16) as usize;
        let (inst, rest) = tail.split_at(n);
        ops.push((inst[0] & 65535, &inst[1..]));
        tail = rest;
    }
    let unsupported = || "unsupported D3D12 64-bit mask operation".to_owned();
    let find = |op, params: &[u32]| {
        ops.iter()
            .find_map(|&(code, a)| (code == op && a.get(1..) == Some(params)).then(|| a[0]))
    };
    let u64ty = find(21, &[64, 0]).ok_or_else(unsupported)?;
    let uint = find(21, &[32, 0]).ok_or_else(unsupported)?;
    let boolean = find(20, &[]).ok_or_else(unsupported)?;
    let pair = find(23, &[uint, 2]).unwrap_or(u64ty);
    let mut b = Builder {
        code: words[..5].to_vec(),
        uint,
        boolean,
        pair,
        zero: 0,
        mask: 0,
        width: 0,
    };
    let mut values = BTreeSet::new();
    let mut defined = false;
    let mut in_function = false;
    for (op, a) in ops {
        if !defined && (19..=39).contains(&op) {
            defined = true;
            emit(&mut b.code, 21, &[uint, 32, 0]);
            emit(&mut b.code, 23, &[pair, uint, 2]);
            b.zero = b.id();
            b.mask = b.id();
            b.width = b.id();
            for (id, value) in [(b.zero, 0), (b.mask, 31), (b.width, 32)] {
                emit(&mut b.code, 43, &[uint, id, value]);
            }
        }
        in_function |= op == 54;
        // A type id can appear as a literal in decorations and memory operands.
        // Inspect only operands which are known to be types or values.
        match (op, a) {
            (17, [11]) => (),
            (21, [t, _, _]) if *t == uint || *t == u64ty => (),
            (23, [t, _, 2]) if *t == pair => (),
            (29, [id, ty]) if *ty == u64ty => emit(&mut b.code, 29, &[*id, pair]),
            (32, [id, storage, ty]) if *ty == u64ty => {
                emit(&mut b.code, 32, &[*id, *storage, pair])
            }
            (21, [_, 64, _]) => return Err(unsupported()),
            (43, [ty, id, x, y]) if *ty == u64ty => {
                let (lo, hi) = (b.id(), b.id());
                emit(&mut b.code, 43, &[uint, lo, *x]);
                emit(&mut b.code, 43, &[uint, hi, *y]);
                emit(&mut b.code, 44, &[pair, *id, lo, hi]);
                values.insert(*id);
            }
            (46, [ty, id]) if *ty == u64ty => {
                emit(&mut b.code, 46, &[pair, *id]);
                values.insert(*id);
            }
            (113, [ty, id, x]) if *ty == uint && values.contains(x) => {
                emit(&mut b.code, 81, &[uint, *id, *x, 0])
            }
            (170..=179, [_, id, x, y]) if values.contains(x) && values.contains(y) => {
                if !matches!(op, 170 | 171 | 172 | 174 | 176 | 178) {
                    return Err(unsupported());
                }
                b.compare(op, *id, *x, *y);
            }
            (_, [ty, id, rest @ ..]) if in_function && *ty == u64ty => {
                values.insert(*id);
                match (op, rest) {
                    (113, [x]) => emit(&mut b.code, 80, &[pair, *id, *x, b.zero]),
                    (194 | 196, [x, shift]) if values.contains(shift) => {
                        b.shift(op, *id, *x, *shift)
                    }
                    (169, [cond, x, y]) => {
                        let [xl, xh] = b.split(*x);
                        let [yl, yh] = b.split(*y);
                        let lo = b.select(*cond, xl, yl);
                        let hi = b.select(*cond, xh, yh);
                        emit(&mut b.code, 80, &[pair, *id, lo, hi]);
                    }
                    (61 | 83 | 197..=200 | 245, _) => {
                        let mut operands = a.to_vec();
                        operands[0] = pair;
                        emit(&mut b.code, op, &operands);
                    }
                    _ => return Err(unsupported()),
                }
            }
            (_, _)
                if in_function
                    && a.get(2..)
                        .is_some_and(|r| r.iter().any(|id| values.contains(id)))
                    && !matches!(op, 79..=82 | 245 | 250 | 251) =>
            {
                return Err(unsupported());
            }
            _ => emit(&mut b.code, op, a),
        }
    }
    *words = b.code;
    Ok(())
}

// Evaluate the emitted scalar operations at the word boundary. Neither shift
// may receive 32, even when its result is discarded by OpSelect.
#[test]
fn mask_shifts_preserve_both_words() {
    for op in [194, 196] {
        for n in 0..64u32 {
            let mut b = Builder {
                code: vec![0, 0, 0, 10, 0],
                uint: 1,
                boolean: 2,
                pair: 3,
                zero: 4,
                mask: 5,
                width: 6,
            };
            b.shift(op, 9, 7, 8);
            let mut values = vec![[0u32; 2]; b.code[3] as usize];
            values[5][0] = 31;
            values[6][0] = 32;
            let input = 0x9ac35ed8_ebe74ac5u64;
            values[7] = [input as u32, (input >> 32) as u32];
            values[8][0] = n;
            let mut tail = &b.code[5..];
            while !tail.is_empty() {
                let (inst, next) = tail.split_at((tail[0] >> 16) as usize);
                tail = next;
                let a = values[inst[3] as usize];
                let c = values[inst[4] as usize][0];
                let result = match inst[0] & 65535 {
                    80 => [a[0], c],
                    81 => [a[inst[4] as usize], 0],
                    130 => [a[0].wrapping_sub(c), 0],
                    169 => [
                        if a[0] != 0 {
                            c
                        } else {
                            values[inst[5] as usize][0]
                        },
                        0,
                    ],
                    170 => [u32::from(a[0] == c), 0],
                    174 => [u32::from(a[0] >= c), 0],
                    194 => [a[0].checked_shr(c).unwrap(), 0],
                    196 => [a[0].checked_shl(c).unwrap(), 0],
                    197 => [a[0] | c, 0],
                    199 => [a[0] & c, 0],
                    other => panic!("unexpected SPIR-V opcode {other}"),
                };
                values[inst[2] as usize] = result;
            }
            let [lo, hi] = values[9];
            assert_eq!(
                (u64::from(hi) << 32) | u64::from(lo),
                if op == 194 { input >> n } else { input << n }
            );
        }
    }
}
