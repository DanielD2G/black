use super::super::{LABEL, UINT};
use super::{BOOL, Builder, FLOAT, FUNCTION, Function, Records, Result, Value, emit};

#[derive(Default)]
struct Block {
    predecessors: u64,
    successors: u64,
    dominators: u64,
    postdominators: u64,
    first: usize,
    label: u32,
    tail: u32,
    merge: u32,
    guard: Option<Guard>,
    nested: Vec<Join>,
    deferred: Vec<u32>,
}

#[derive(Clone, Copy)]
struct Guard {
    first: usize,
    last: usize,
    close: u64,
}

impl Guard {
    // Each condition evaluates the next one or skips a complete subexpression.
    // Close a group before its first skip target and reject crossing intervals.
    fn recognize(
        blocks: &[Block],
        last: usize,
        join: usize,
        phi_blocks: u64,
    ) -> Option<(usize, [u64; 64])> {
        let arm = last + 1;
        let parents = blocks[join].dominators & !(1 << join);
        let first = parents.checked_ilog2()? as usize;
        if first >= last
            || arm >= join
            || blocks[arm].successors != 1 << join
            || phi_blocks & (u64::MAX << (first + 1)) & ((1 << (arm + 1)) - 1) != 0
            || (phi_blocks & (1 << join) != 0
                && blocks[join].predecessors != (1 << arm) | (1 << last))
        {
            return None;
        }

        let mut incoming = [0u64; 64];
        let mut pending = 0u64;
        let mut close = [0; 64];
        for test in first..=last {
            let next = test + 1;
            let edges = blocks[test].successors;
            if edges.count_ones() != 2 || edges & (1 << next) == 0 || blocks[test].merge != 0 {
                return None;
            }
            for to in members(edges) {
                if to > arm && to != join {
                    return None;
                }
                incoming[to] |= 1 << test;
            }
            if incoming[next] != blocks[next].predecessors {
                return None;
            }
            let due = if test == last {
                pending
            } else {
                incoming[next] & pending
            };
            if due != 0 {
                close[test] = pending & (u64::MAX << due.trailing_zeros());
                if members(close[test]).any(|parent| blocks[parent].successors & edges == 0) {
                    return None;
                }
                pending &= !close[test];
            }
            pending |= 1 << test;
        }
        (blocks[join].predecessors == incoming[join] | (1 << arm)).then_some((first, close))
    }

    fn close(
        self,
        b: &mut Builder,
        blocks: &mut [Block],
        current: usize,
        mut test: u32,
        on_true: usize,
    ) -> u32 {
        let mut pending = self.close;
        let mut constants = [0; 2];
        let mut tail = blocks[current].tail;
        while let Some(at) = pending.checked_ilog2() {
            let parent = &blocks[at as usize];
            pending &= !(1 << at);
            let skip = parent.successors & (1 << on_true) != 0;
            let enter = &mut constants[usize::from(skip)];
            if *enter == 0 {
                *enter = b.id();
                emit(
                    &mut b.constants,
                    if skip { 41 } else { 42 },
                    &[BOOL, *enter],
                );
            }
            emit(&mut b.body, 249, &[parent.merge]);
            emit(&mut b.body, 248, &[parent.merge]);
            test = b.op(245, BOOL, &[test, tail, *enter, parent.tail]);
            tail = parent.merge;
        }
        blocks[current].tail = tail;
        test
    }
}

struct Join {
    parents: u64,
    label: u32,
    phis: Vec<u32>,
}

impl Block {
    fn destination(&self, source: usize) -> u32 {
        self.nested
            .iter()
            .find(|j| j.parents & (1 << source) != 0)
            .map_or(self.label, |j| j.label)
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Origin {
    #[default]
    Unknown,
    Zero,
    Extent,
    False,
    True,
}

pub(super) struct Flow {
    origin: Vec<Origin>,
    reachable: usize,
    blocks: Vec<Block>,
    current: usize,
    counted: Option<CountedLoop>,
}

struct Carried {
    phi: usize,
    source: usize,
    initial: Option<u32>,
    ty: u32,
    word: usize,
}

struct CountedLoop {
    head: usize,
    latch: usize,
    check: usize,
    exit: usize,
    next: u32,
    carried: Vec<Carried>,
    step: Option<(usize, u32)>,
    test: Option<(usize, bool)>,
}

impl CountedLoop {
    // The back edge is absent from the forward graph used for dominance.
    fn recognize(blocks: &mut [Block], head: usize, latch: usize, next: u32) -> Result<Self> {
        let after = latch + 1;
        let count = blocks.len();
        let invalid = || format!("unsupported DXIL loop shape blocks={count}");
        if after >= blocks.len() || blocks[head].predecessors.count_ones() != 1 {
            return Err(invalid());
        }
        let (check, exit) = if latch == head && blocks[head].successors == 1 << after {
            (head, after)
        } else if latch == head + 2
            && after + 1 < blocks.len()
            && blocks[head].successors == (1 << (head + 1)) | (1 << latch)
            && blocks[head + 1].successors == 1 << (after + 1)
            && blocks[latch].successors == 1 << after
            && blocks[after].successors == 1 << (after + 1)
        {
            // An early break exits through its own arm before the induction test.
            blocks[head].merge = blocks[latch].label;
            (latch, after + 1)
        } else if latch > head
            && blocks[latch].successors == 0
            && blocks[latch].predecessors == 1 << (latch - 1)
            && blocks[latch - 1].successors == (1 << latch) | (1 << after)
        {
            (latch - 1, after)
        } else {
            return Err(invalid());
        };
        if (head + 1..=exit).any(|i| blocks[i].predecessors.trailing_zeros() < head as u32)
            || (head..exit).any(|i| {
                members(blocks[i].successors)
                    .any(|s| s > exit || i < check && s > check && exit == after)
            })
        {
            return Err(invalid());
        }
        Ok(Self {
            head,
            latch,
            check,
            exit,
            next,
            carried: vec![],
            step: None,
            test: None,
        })
    }

    // Prove that the very value fed back to the induction phi steps by one
    // and that the exit condition tests that increment, not an unrelated add.
    fn observe(&mut self, values: &[Value], record: (u32, &[u64])) {
        let index = values.len();
        let source = |delta: u64| index.wrapping_sub(delta as usize);
        match record {
            (2, [a, b, 0, ..]) if values.get(source(*b)) == Some(&Value::Int(1)) => {
                if let Some(counter) = self
                    .carried
                    .iter()
                    .find(|v| v.phi == source(*a) && v.source == index)
                    && let Some(start) = counter.initial
                {
                    self.step = Some((index, start));
                }
            }
            (3, [a, _, 6]) => {
                if let Some((i, start)) = self.step
                    && i == source(*a)
                    && start < 1 << 23
                {
                    self.step = Some((index, start));
                }
            }
            (28, [a, b, op, ..]) => {
                let Some((i, start)) = self.step else { return };
                if i != source(*a) {
                    return;
                }
                let (end, repeat) = match (op, values.get(source(*b))) {
                    (32, Some(Value::Int(n))) => (*n, false),
                    (4, Some(Value::Literal(bits))) => {
                        let n = f32::from_bits(*bits);
                        if !n.is_finite() || n.fract() != 0.0 {
                            return;
                        }
                        (n as u32, true)
                    }
                    _ => return,
                };
                if (1..=256).contains(&end.saturating_sub(start)) {
                    self.test = Some((index, repeat));
                }
            }
            _ => (),
        }
    }
}

fn members(mut mask: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        if mask == 0 {
            return None;
        }
        let i = mask.trailing_zeros() as usize;
        mask &= mask - 1;
        Some(i)
    })
}

impl Flow {
    pub(super) fn new(count: u64, records: &Records, builder: &mut Builder) -> Result<Self> {
        if !(2..=64).contains(&count) {
            return Err(format!("unsupported DXIL block count {count}"));
        }
        let n = count as usize;
        let mut blocks: Vec<_> = (0..n)
            .map(|i| {
                let label = if i == 0 { LABEL } else { builder.id() };
                Block {
                    label,
                    tail: label,
                    ..Default::default()
                }
            })
            .collect();
        let mut current = 0;
        let mut back = None;
        let mut phis = false;
        let mut phi_blocks = 0;
        for (kind, fields) in records.iter(FUNCTION).skip(1) {
            if current >= n {
                return Err("DXIL instruction after final block".into());
            }
            match (kind, fields) {
                (10, []) if current + 1 == n => current += 1,
                (10, _) => return Err(format!("unsupported DXIL early return blocks={n}")),
                (11, [target] | [target, _, _]) => {
                    let mut edge = |to: u64| -> Result<()> {
                        if to == 0 || to >= count {
                            return Err(format!("unsupported DXIL back edge or target blocks={n}"));
                        }
                        let to = to as usize;
                        if to <= current {
                            if builder.compute_group.is_some() {
                                return Err("unsupported DXIL compute back edge".into());
                            }
                            if back.replace((to, current)).is_some() {
                                return Err(format!(
                                    "unsupported DXIL multiple back edges blocks={n}"
                                ));
                            }
                            return Ok(());
                        }
                        blocks[current].successors |= 1 << to;
                        blocks[to].predecessors |= 1 << current;
                        Ok(())
                    };
                    edge(*target)?;
                    if fields.len() == 3 {
                        if fields[1] == *target {
                            return Err("duplicate DXIL branch target".into());
                        }
                        edge(fields[1])?;
                    }
                    current += 1;
                    phis = true;
                }
                (11 | 12, _) => {
                    return Err(format!("unsupported DXIL terminator {kind} blocks={n}"));
                }
                (16, _) if !phis => return Err("misplaced DXIL phi".into()),
                (16, _) => phi_blocks |= 1u64 << current,
                _ => phis = false,
            }
        }
        if current != n || blocks[n - 1].successors != 0 {
            return Err("DXIL block terminator count".into());
        }
        let counted = back
            .map(|(head, latch)| CountedLoop::recognize(&mut blocks, head, latch, builder.id()))
            .transpose()?;
        blocks[0].dominators = 1;
        for i in 1..n {
            if blocks[i].predecessors == 0 {
                return Err("unreachable DXIL block".into());
            }
            let dom =
                members(blocks[i].predecessors).fold(u64::MAX, |set, p| set & blocks[p].dominators);
            blocks[i].dominators = dom | (1 << i);
        }
        blocks[n - 1].postdominators = 1 << (n - 1);
        // A -> {B,C}, B -> {C,D} can use one Boolean phi before the C/D selection.
        // B's values must stay private to B, since the new merge also has an edge from A.
        let mut pairs = 0u64;
        if builder.typed_read && phi_blocks == 0 {
            for first in 0..n.saturating_sub(2) {
                let last = first + 1;
                let common = last + 1;
                if pairs & (1 << first) == 0
                    && blocks[first].successors == (1 << last) | (1 << common)
                    && blocks[last].predecessors == 1 << first
                    && blocks[last].successors.count_ones() == 2
                    && blocks[last].successors & (1 << common) != 0
                    && blocks[common].predecessors == (1 << first) | (1 << last)
                {
                    pairs |= 1 << last;
                }
            }
        }
        let mut merges = 0u64;
        for i in (0..n - 1).rev() {
            let successors = if blocks[i].successors == 0 {
                1 << (i + 1)
            } else {
                blocks[i].successors
            };
            let post = members(successors).fold(u64::MAX, |set, s| set & blocks[s].postdominators);
            blocks[i].postdominators = post | (1 << i);
            if pairs & (1 << i) != 0 || counted.as_ref().is_some_and(|plan| plan.check == i) {
                continue;
            }
            if blocks[i].successors.count_ones() == 2 && blocks[i].merge == 0 {
                // In a forward graph the nearest common postdominator is the first bit.
                let join = post.trailing_zeros() as usize;
                if join >= n || merges & (1 << join) != 0 {
                    return Err(format!(
                        "unsupported DXIL unstructured selection blocks={n}"
                    ));
                }
                if blocks[join].dominators & (1 << i) != 0 {
                    merges |= 1 << join;
                    blocks[i].merge = blocks[join].label;
                    continue;
                }
                if pairs == 0
                    && let Some((first, close)) = Guard::recognize(&blocks, i, join, phi_blocks)
                {
                    let mut hidden = 0u64;
                    for test in first..=i {
                        blocks[test].dominators &= !hidden;
                        if close[test] != 0 {
                            // A previous operand can be skipped on the new phi edge.
                            hidden |= (u64::MAX << (close[test].trailing_zeros() + 1))
                                & ((1 << (test + 1)) - 1);
                        }
                        blocks[test].guard = Some(Guard {
                            first,
                            last: i,
                            close: close[test],
                        });
                        blocks[test].merge = if test == i {
                            blocks[join].label
                        } else {
                            builder.id()
                        };
                    }
                    blocks[i + 1].dominators &= !hidden;
                    merges |= 1 << join;
                    continue;
                }
                // SPIR-V requires a separate merge for every nested selection.
                let mut parents = 0;
                for p in members(blocks[join].predecessors) {
                    if blocks[p].dominators & (1 << i) != 0 {
                        parents |= 1u64 << p;
                    }
                }
                if parents.count_ones() < 2
                    || blocks[join].nested.iter().any(|s| {
                        let overlap = s.parents & parents;
                        overlap != 0 && (overlap != s.parents || overlap == parents)
                    })
                    || (i..join).any(|b| {
                        blocks[b].dominators & (1 << i) != 0
                            && members(blocks[b].successors)
                                .any(|s| s != join && blocks[s].dominators & (1 << i) == 0)
                    })
                {
                    return Err("unsupported DXIL intersecting selection".into());
                }
                let label = builder.id();
                blocks[join].nested.push(Join {
                    parents,
                    label,
                    phis: Vec::new(),
                });
                blocks[i].merge = label;
            }
        }
        for last in members(pairs) {
            let first = last - 1;
            let inner = builder.id();
            blocks[last].merge = std::mem::replace(&mut blocks[first].merge, inner);
            blocks[first].guard = Some(Guard {
                first,
                last,
                close: 0,
            });
            blocks[last].guard = Some(Guard {
                first,
                last,
                close: 1 << first,
            });
            for block in &mut blocks[last + 1..] {
                block.dominators &= !(1 << last);
            }
        }
        if let Some(plan) = &counted {
            blocks[plan.head].predecessors |= 1 << plan.latch;
        }
        Ok(Self {
            blocks,
            current: 0,
            origin: Vec::new(),
            reachable: 0,
            counted,
        })
    }

    pub(super) fn finish_phis(&mut self, b: &mut Builder, values: &[Value], record: (u32, &[u64])) {
        if let Some(plan) = &mut self.counted
            && self.current == plan.check
        {
            plan.observe(values, record);
        }
        if let Some(plan) = &self.counted
            && plan.head == self.current
            && self.blocks[plan.head].tail == self.blocks[plan.head].label
        {
            let body = b.id();
            emit(
                &mut b.body,
                246,
                &[self.blocks[plan.exit].label, plan.next, 0],
            );
            emit(&mut b.body, 249, &[body]);
            emit(&mut b.body, 248, &[body]);
            self.blocks[plan.head].tail = body;
        }
        let block = &mut self.blocks[self.current];
        if block.nested.is_empty() {
            return;
        }
        let mut nested = std::mem::take(&mut block.nested);
        for i in 0..nested.len() {
            let target = nested[i + 1..]
                .iter()
                .find(|j| j.parents & nested[i].parents != 0)
                .map_or(block.label, |j| j.label);
            emit(&mut b.body, 248, &[nested[i].label]);
            b.body.append(&mut nested[i].phis);
            emit(&mut b.body, 249, &[target]);
        }
        emit(&mut b.body, 248, &[block.label]);
        b.body.append(&mut block.deferred);
    }

    fn dominates(&self, index: usize, use_block: usize) -> bool {
        let owner = self.blocks[..=self.current].partition_point(|block| block.first <= index) - 1;
        self.blocks[use_block].dominators & (1 << owner) != 0
    }
    pub(super) fn visible(&self, index: usize) -> bool {
        self.dominates(index, self.current)
    }
    pub(super) fn in_entry_block(&self) -> bool {
        self.current == 0 && self.blocks[0].predecessors == 0
    }
    pub(super) fn resolves_descriptor(&self) -> bool {
        self.writes_output() || self.current == self.reachable
    }

    // Every nonempty dispatch executes thread (0,0,0). A bound 2D image has
    // positive extents, also after conversion through float.
    pub(super) fn observe_origin(&mut self, values: &[Value], record: (u32, &[u64])) {
        use Origin::*;
        if self.current != 0 {
            return;
        }
        let out = values.len() - 1;
        let index = |arg: u64| out.wrapping_sub(arg as usize);
        let fact = |arg| self.origin.get(index(arg)).copied().unwrap_or_default();
        let value = match record {
            (34, [_, _, _, function, _, ..])
                if matches!(
                    values.get(index(*function)),
                    Some(Value::ResourceOp(_, 93..=96))
                ) =>
            {
                Zero
            }
            (26, [source, 0 | 1])
                if matches!(values.get(index(*source)), Some(Value::Dimensions(_))) =>
            {
                Extent
            }
            (3, [source, _, 3..=6]) if fact(*source) == Extent => Extent,
            (28, [a, b, 35]) if fact(*a) == Zero && fact(*b) == Extent => False,
            (28, [a, b, 36]) if fact(*a) == Zero && fact(*b) == Extent => True,
            (2, [a, b, 10]) if fact(*a) == True && fact(*b) == True => True,
            (2, [a, b, 11]) if fact(*a) == False && fact(*b) == False => False,
            _ => return,
        };
        self.origin.resize(out + 1, Unknown);
        self.origin[out] = value;
    }

    pub(super) fn writes_output(&self) -> bool {
        self.blocks[self.blocks.len() - 1].dominators & (1 << self.current) != 0
    }
    pub(super) fn set_tail(&mut self, id: u32) {
        self.blocks[self.current].tail = id;
    }
}

#[derive(Default)]
pub(super) struct Exchange {
    swap: (u32, u32, u32),
    pair: u32,
    total: u32,
    predicate: u32,
    guard: Option<Predicate>,
    open: bool,
    closed: bool,
}

#[derive(Clone, Copy)]
struct Predicate {
    word: usize,
    test: u32,
    exit: u32,
    arm: usize,
}

impl Exchange {
    pub(super) fn swap(&mut self, direction: u32, input: u32, output: u32) {
        self.swap = (direction, input, output);
    }

    // A sum with the horizontal neighbour is shared by a pair. Adding the
    // vertical neighbour of that same sum gives one predicate per 2x2 quad.
    pub(super) fn add(&mut self, a: u32, b: u32, sum: u32) {
        let (axis, x, y) = self.swap;
        if (a, b) == (x, y) || (a, b) == (y, x) {
            if axis == 0 {
                self.pair = sum;
            }
            if axis == 1 && x == self.pair {
                self.total = sum;
            }
        }
    }

    pub(super) fn positive(&mut self, source: u32, test: u32) {
        if source == self.total {
            self.predicate = test;
        }
    }

    fn accepts(&self, test: u32) -> bool {
        test != 0 && test == self.predicate
    }

    pub(super) fn open(&self) -> bool {
        self.open
    }
}

impl Function<'_> {
    pub(super) fn join_exchange(&mut self) -> Result<bool> {
        let Some(guard) = self.types.exchange.guard else {
            return Ok(false);
        };
        let flow = self.flow.as_mut().ok_or("DXIL missing exchange graph")?;
        if flow.current != guard.arm {
            return Ok(false);
        }
        if self.types.exchange.open {
            return Ok(true);
        }
        let head = &flow.blocks[guard.arm - 1];
        let arm = &flow.blocks[guard.arm];
        let first = arm.first;
        let b = &mut self.b;
        let join = b.id();
        // Replace the original merge with an earlier join immediately before
        // the exchange run. The original merge is reused after that run.
        let header = b
            .body
            .get_mut(guard.word..guard.word + 7)
            .ok_or("invalid DXIL exchange header")?;
        if header
            != [
                (3 << 16) | 247,
                guard.exit,
                0,
                (4 << 16) | 250,
                guard.test,
                arm.label,
                guard.exit,
            ]
        {
            return Err("invalid DXIL exchange merge".into());
        }
        header[1] = join;
        header[6] = join;
        emit(&mut b.body, 249, &[join]);
        emit(&mut b.body, 248, &[join]);
        // Only the exchanges run on skipped lanes. Both paths must reach every barrier.
        let fetch = b.math.fetch;
        let mut defaults = [0; 5];
        let mut merge = |slot: usize, id: &mut u32| {
            let ty = [FLOAT, UINT, BOOL, super::super::VECTOR, fetch][slot];
            let zero = &mut defaults[slot];
            if *zero == 0 {
                *zero = b.id();
                emit(&mut b.constants, 46, &[ty, *zero]);
            }
            *id = b.op(245, ty, &[*id, arm.tail, *zero, head.tail]);
        };
        for value in &mut self.values[first..] {
            match value {
                Value::Float(id) => merge(0, id),
                Value::Integer(id, false) => merge(1, id),
                Value::Condition(id) => merge(2, id),
                Value::Row(id, _) => merge(3, id),
                Value::Dimensions(id) => merge(4, id),
                Value::HeapConstantRow(..)
                | Value::HeapRawRow(_)
                | Value::HeapHandle(..)
                | Value::HeapIndex(_)
                | Value::Handle(_)
                | Value::HeapAddress(..) => (),
                _ => return Err("unsupported DXIL exchange carry".into()),
            }
        }
        self.last_raw_base = None;
        self.types.exchange.open = true;
        Ok(true)
    }

    pub(super) fn resume_predicate(&mut self) -> Result<()> {
        let guard = self
            .types
            .exchange
            .guard
            .take()
            .ok_or("DXIL missing exchange predicate")?;
        let body = self.b.id();
        emit(&mut self.b.body, 247, &[guard.exit, 0]);
        emit(&mut self.b.body, 250, &[guard.test, body, guard.exit]);
        emit(&mut self.b.body, 248, &[body]);
        self.flow
            .as_mut()
            .ok_or("DXIL missing exchange graph")?
            .set_tail(body);
        self.types.exchange.open = false;
        self.types.exchange.closed = true;
        Ok(())
    }
}

impl Function<'_> {
    pub(super) fn branch(&mut self, args: &[u64]) -> Result<()> {
        let condition = if let [_, _, pred] = args {
            Some(self.condition(*pred)?)
        } else {
            None
        };
        let flow = self.flow.as_mut().ok_or("unexpected DXIL branch")?;
        if let &[yes, no, test] = args
            && flow.current == 0
        {
            flow.reachable = match flow
                .origin
                .get(self.values.len().wrapping_sub(test as usize))
            {
                Some(Origin::True) => yes as usize,
                Some(Origin::False) => no as usize,
                _ => 0,
            };
        }
        let plan = flow.counted.as_ref();
        let check = plan.filter(|p| p.check == flow.current);
        let latch = plan.filter(|p| p.latch == flow.current);
        if let Some(plan) = check {
            let repeat_on_true = args[0] as usize
                == if plan.latch == plan.check {
                    plan.head
                } else {
                    plan.latch
                };
            if plan.test
                != Some((
                    self.values.len().wrapping_sub(args[2] as usize),
                    repeat_on_true,
                ))
            {
                return Err(format!(
                    "unsupported DXIL loop bound blocks={}",
                    flow.blocks.len()
                ));
            }
        }
        let destination = |to: u64| {
            if let Some(p) = latch
                && p.head == to as usize
            {
                p.next
            } else {
                flow.blocks[to as usize].destination(flow.current)
            }
        };
        let mut dest = destination(args[0]);
        if let Some(mut test) = condition {
            let mut other = destination(args[1]);
            let merge = flow.blocks[flow.current].merge;
            if let Some(guard) = flow.blocks[flow.current].guard {
                if guard.close != 0 {
                    test = guard.close(
                        self.b,
                        &mut flow.blocks,
                        flow.current,
                        test,
                        args[0] as usize,
                    );
                }
                if flow.current != guard.last {
                    if args[0] as usize != flow.current + 1 {
                        dest = merge;
                    } else {
                        other = merge;
                    }
                }
            }
            if self.types.exchange.accepts(test)
                && flow.current + 3 == flow.blocks.len()
                && flow.writes_output()
                && self.types.groups.is_empty()
            {
                let i = flow.current;
                let [arm, exit] = [&flow.blocks[i + 1], &flow.blocks[i + 2]];
                if dest == arm.label
                    && other == exit.label
                    && merge == exit.label
                    && flow.blocks[i].guard.is_none()
                    && arm.predecessors == 1 << i
                    && arm.successors == 1 << (i + 2)
                    && exit.predecessors == 3 << i
                    && arm.nested.is_empty()
                    && exit.nested.is_empty()
                {
                    self.types.exchange.guard = Some(Predicate {
                        word: self.b.body.len(),
                        test,
                        exit: merge,
                        arm: i + 1,
                    });
                }
            }
            if check.is_none() {
                emit(&mut self.b.body, 247, &[merge, 0]);
            }
            emit(&mut self.b.body, 250, &[test, dest, other]);
        } else {
            emit(&mut self.b.body, 249, &[dest]);
        }
        if let Some(plan) = latch {
            for back in &plan.carried {
                if back.source >= self.values.len() || !flow.visible(back.source) {
                    return Err("DXIL loop phi value outside latch".into());
                }
                self.b.body[back.word] = match (back.ty, self.values[back.source]) {
                    (FLOAT, Value::Float(id))
                    | (UINT, Value::Integer(id, false))
                    | (BOOL, Value::Condition(id)) => id,
                    _ => return Err("DXIL loop phi operand type".into()),
                };
            }
            emit(&mut self.b.body, 248, &[plan.next]);
            emit(&mut self.b.body, 249, &[flow.blocks[plan.head].label]);
        }
        flow.current += 1;
        let next = &mut flow.blocks[flow.current];
        next.first = self.values.len();
        if next.nested.is_empty() {
            emit(&mut self.b.body, 248, &[next.label]);
        }
        Ok(())
    }

    pub(super) fn phi(&mut self, target: u64, args: &[u64]) -> Result<Value> {
        if self.types.exchange.closed {
            return Err("unsupported DXIL phi after masked exchange".into());
        }
        let flow = self.flow.as_ref().ok_or("unexpected DXIL phi")?;
        let mut remaining = flow.blocks[flow.current].predecessors;
        if args.len() != remaining.count_ones() as usize * 2 {
            return Err("DXIL phi arity".into());
        }
        let ty = if Some(target) == self.types.float {
            FLOAT
        } else if Some(target) == self.types.integer {
            UINT
        } else if Some(target) == self.types.boolean {
            BOOL
        } else {
            return Err("unsupported DXIL phi type".into());
        };
        let mut operands = Vec::with_capacity(args.len());
        let mut carried = None;
        let mut initial = None;
        for &[delta, parent] in args.as_chunks::<2>().0 {
            let flow = self.flow.as_ref().unwrap();
            if parent >= flow.blocks.len() as u64 || remaining & (1 << parent) == 0 {
                return Err("DXIL phi predecessor".into());
            }
            remaining &= !(1 << parent);
            if let Some(plan) = &flow.counted
                && flow.current == plan.head
                && parent as usize == plan.latch
            {
                if delta & 1 == 0 || delta == 1 {
                    return Err("unsupported DXIL loop phi update".into());
                }
                carried = Some(Carried {
                    phi: self.values.len(),
                    source: self
                        .values
                        .len()
                        .checked_add((delta >> 1) as usize)
                        .ok_or("DXIL loop phi overflow")?,
                    initial: None,
                    ty,
                    word: self.b.body.len() + 3 + operands.len(),
                });
                operands.extend_from_slice(&[0, plan.next]);
                continue;
            }
            if parent >= flow.current as u64 || delta & 1 != 0 {
                return Err("DXIL phi forward value".into());
            }
            let index = self.values.len().wrapping_sub((delta >> 1) as usize);
            if index >= self.values.len() || !flow.dominates(index, parent as usize) {
                return Err("DXIL phi value outside predecessor".into());
            }
            let source = &flow.blocks[parent as usize];
            if let Some(guard) = source.guard
                && parent == guard.last as u64
                && !flow.dominates(index, guard.first)
            {
                return Err("DXIL short-circuit phi operand unavailable at merge".into());
            }
            let label = source.tail;
            // Phi operands must already be available on their incoming edges.
            let id = match (ty, self.values[index]) {
                (FLOAT, Value::Float(id))
                | (UINT, Value::Integer(id, false))
                | (BOOL, Value::Condition(id)) => id,
                (FLOAT, Value::Literal(_)) => self.scalar(index)?,
                (UINT, Value::Int(n)) => {
                    initial = Some(n);
                    self.b.math.uint = true;
                    let id = self.b.id();
                    emit(&mut self.b.constants, 43, &[UINT, id, n]);
                    id
                }
                (BOOL, Value::Bool(_)) => self.condition(delta >> 1)?,
                _ => return Err("DXIL phi operand type".into()),
            };
            operands.extend_from_slice(&[id, label]);
        }
        let flow = self.flow.as_mut().unwrap();
        let block = &mut flow.blocks[flow.current];
        if let Some(mut back) = carried {
            back.initial = initial;
            flow.counted.as_mut().unwrap().carried.push(back);
        }
        let id = if block.nested.is_empty() {
            self.b.op(245, ty, &operands)
        } else {
            let mut sources = [(0u32, 0u32); 64];
            for (input, pair) in args
                .as_chunks::<2>()
                .0
                .iter()
                .zip(operands.as_chunks::<2>().0)
            {
                sources[input[1] as usize] = (pair[0], pair[1]);
            }
            let collect = |values: &[(u32, u32)], parents, dst: &mut Vec<u32>| {
                dst.clear();
                for p in members(parents) {
                    let (value, label) = values[p];
                    if value != 0 {
                        dst.extend_from_slice(&[value, label]);
                    }
                }
            };
            for j in &mut block.nested {
                collect(&sources, j.parents, &mut operands);
                std::mem::swap(&mut self.b.body, &mut j.phis);
                let joined = self.b.op(245, ty, &operands);
                std::mem::swap(&mut self.b.body, &mut j.phis);
                for p in members(j.parents) {
                    sources[p] = (0, 0);
                }
                sources[j.parents.trailing_zeros() as usize] = (joined, j.label);
            }
            collect(&sources, block.predecessors, &mut operands);
            std::mem::swap(&mut self.b.body, &mut block.deferred);
            let id = self.b.op(245, ty, &operands);
            std::mem::swap(&mut self.b.body, &mut block.deferred);
            id
        };
        Ok(match ty {
            FLOAT => Value::Float(id),
            UINT => Value::Integer(id, false),
            _ => Value::Condition(id),
        })
    }

    pub(super) fn materialize(&mut self, index: usize) -> Result<()> {
        match self.values[index] {
            Value::Input(..) => {
                self.scalar(index)?;
            }
            Value::Integer(id, true) => {
                self.b.math.uint = true;
                self.values[index] = Value::Integer(self.b.op(124, UINT, &[id]), false);
            }
            _ => (),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quad_condition_requires_matching_row_and_column_sums() {
        for (row, column, accepted) in [(0, 1, true), (1, 0, false), (2, 1, false), (0, 0, false)] {
            let mut e = Exchange::default();
            e.swap(row, 1, 2);
            e.add(2, 1, 3);
            e.swap(column, 3, 4);
            e.add(3, 4, 5);
            e.positive(5, 6);
            assert_eq!(e.accepts(6), accepted);
            assert!(!e.accepts(7));
        }
        let mut e = Exchange::default();
        e.swap(0, 1, 2);
        e.add(1, 2, 3);
        e.swap(1, 1, 4);
        e.add(3, 4, 5);
        e.positive(5, 6);
        assert!(!e.accepts(6));
    }

    fn graph(edges: &[u64]) -> Vec<Block> {
        let mut blocks = vec![];
        for (i, &successors) in edges.iter().enumerate() {
            blocks.push(Block {
                successors,
                tail: 10 + i as u32,
                dominators: 1 | (1 << i),
                ..Default::default()
            });
        }
        for i in 0..blocks.len() {
            for next in members(blocks[i].successors) {
                blocks[next].predecessors |= 1 << i;
            }
        }
        blocks
    }

    fn tests_with_shared_arm() -> Vec<Block> {
        graph(&[0b01010, 0b01100, 0b11000, 0b10000, 0])
    }

    #[test]
    fn short_circuit_closes_complete_subexpressions_before_the_next_operand() {
        // A && ((B && C) || (D && E)).
        let blocks = graph(&[
            0b1000010, 0b0001100, 0b0101000, 0b1010000, 0b1100000, 0b1000000, 0,
        ]);
        let (first, close) = Guard::recognize(&blocks, 4, 6, 0).unwrap();
        assert_eq!(first, 0);
        assert_eq!(&close[..5], &[0, 0, 0b10, 0, 0b1101]);
        assert!(Guard::recognize(&blocks, 4, 6, 1 << 3).is_none());
        assert!(Guard::recognize(&blocks, 4, 6, 1 << 6).is_none());
        let crossing = graph(&[
            0b0001010, 0b1000100, 0b0101000, 0b1010000, 0b1100000, 0b1000000, 0,
        ]);
        assert!(Guard::recognize(&crossing, 4, 6, 0).is_none());
    }

    #[test]
    fn short_circuit_rejects_shared_phis_and_extra_edges() {
        let mut blocks = tests_with_shared_arm();
        assert!(Guard::recognize(&blocks, 2, 4, 1 << 4).is_some());
        assert!(Guard::recognize(&blocks, 2, 4, 1 << 3).is_none());
        blocks[4].predecessors |= 1;
        assert!(Guard::recognize(&blocks, 2, 4, 0).is_none());
        blocks[4].predecessors &= !1;
        blocks[2].predecessors |= 1;
        assert!(Guard::recognize(&blocks, 2, 4, 0).is_none());
    }

    fn counter(start: u32) -> CountedLoop {
        let mut blocks = [Block::default(), Block::default(), Block::default()];
        blocks[1].predecessors = 1;
        blocks[1].successors = 4;
        blocks[2].predecessors = 2;
        let mut plan = CountedLoop::recognize(&mut blocks, 1, 1, 99).unwrap();
        plan.carried.push(Carried {
            phi: 2,
            source: 3,
            initial: Some(start),
            ty: UINT,
            word: 0,
        });
        plan
    }

    #[test]
    fn counted_loop_requires_exact_feedback_and_a_bounded_trip_count() {
        let mut values = [
            Value::Int(1),
            Value::Int(257),
            Value::Integer(8, false),
            Value::Integer(9, false),
        ];
        let test = |mut plan: CountedLoop, values: &[Value]| {
            plan.observe(&values[..3], (2, &[1, 3, 0, 3]));
            plan.observe(values, (28, &[1, 3, 32]));
            plan.test
        };
        assert_eq!(test(counter(1), &values), Some((4, false)));
        assert_eq!(test(counter(0), &values), None);
        assert_eq!(test(counter(257), &values), None);
        let mut unrelated = counter(1);
        unrelated.carried[0].source = 4;
        assert_eq!(test(unrelated, &values), None);
        values[0] = Value::Int(2);
        assert_eq!(test(counter(1), &values), None);
    }

    #[test]
    fn counted_loop_verifies_float_cast_and_ordered_exit_test() {
        let mut values = [
            Value::Int(1),
            Value::Literal(256.0f32.to_bits()),
            Value::Integer(8, false),
            Value::Integer(9, false),
            Value::Float(10),
        ];
        let mut plan = counter(0);
        plan.observe(&values[..3], (2, &[1, 3, 0]));
        plan.observe(&values, (28, &[1, 4, 4]));
        assert_eq!(plan.test, None);
        plan.observe(&values[..4], (3, &[1, 2, 6]));
        plan.observe(&values, (28, &[1, 4, 4]));
        assert_eq!(plan.test, Some((5, true)));
        for limit in [f32::INFINITY, f32::NAN, 1.5, 257.0] {
            plan.test = None;
            values[1] = Value::Literal(limit.to_bits());
            plan.observe(&values, (28, &[1, 4, 4]));
            assert_eq!(plan.test, None);
        }
    }

    #[test]
    fn short_circuit_merges_in_reverse_order_with_the_final_polarity() {
        for shared_on_true in [false, true] {
            let mut blocks = tests_with_shared_arm();
            let (first, close) = Guard::recognize(&blocks, 2, 4, 0).unwrap();
            let guard = Guard {
                first,
                last: 2,
                close: close[2],
            };
            blocks[0].merge = 20;
            blocks[1].merge = 21;
            let mut b = Builder {
                bound: 100,
                ..Default::default()
            };
            let test = guard.close(
                &mut b,
                &mut blocks,
                2,
                42,
                if shared_on_true { 3 } else { 4 },
            );
            assert_eq!(b.constants[0] & 65535, if shared_on_true { 41 } else { 42 });
            assert_eq!(b.body.len(), 22);
            assert_eq!(&b.body[5..11], &[BOOL, 101, 42, 12, 100, 11]);
            assert_eq!(&b.body[16..22], &[BOOL, test, 101, 21, 100, 10]);
            assert_eq!(blocks[2].tail, 20);
        }
    }

    #[test]
    fn merge_rejects_values_defined_only_in_a_sibling_arm() {
        let mut flow = Flow {
            blocks: [1, 3, 5, 9]
                .into_iter()
                .enumerate()
                .map(|(i, dominators)| Block {
                    first: i * 2,
                    dominators,
                    ..Default::default()
                })
                .collect(),
            current: 2,
            origin: Vec::new(),
            reachable: 0,
            counted: None,
        };
        assert!(!flow.writes_output());
        assert!(flow.visible(0) && flow.visible(4));
        assert!(!flow.visible(2));
        flow.current = 3;
        assert!(flow.writes_output());
        assert!(flow.visible(1) && flow.visible(6));
        assert!(!flow.visible(2) && !flow.visible(4));
        assert!(flow.dominates(3, 1) && flow.dominates(5, 2));
        assert!(!flow.dominates(3, 2) && !flow.dominates(5, 1));
    }
}
