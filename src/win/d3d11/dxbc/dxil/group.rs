use super::super::UINT;
use super::{BOOL, Builder, FLOAT, Function, Result, ScalarTypes, Value, emit};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Shared {
    pub(super) ty: u32,
    elem: u32,
    id: u32,
    pointer: u32,
    count: u32,
}

const QUAD_PLANES: u32 = 4;

pub(super) struct QuadBatch {
    limit: u32,
    end: usize,
    barrier: usize,
    direction: u32,
    used: u32,
    lane: u32,
    partner: u32,
}

impl QuadBatch {
    fn accepts(&self, end: usize, direction: u32, input: u32) -> bool {
        // IDs increase monotonically. A value created by this batch cannot move before its barrier.
        self.end == end
            && self.direction == direction
            && self.used < QUAD_PLANES
            && input < self.limit
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Address {
    elem: u32,
    id: u32,
    pointer: u32,
    index: u32,
    valid: u32,
}

#[derive(Default)]
pub(super) struct Allocation {
    words: u32,
    pointer: u32,
    arrays: u32,
}

impl Allocation {
    pub(super) fn declare(
        &mut self,
        b: &mut Builder,
        types: &ScalarTypes,
        ty: u64,
    ) -> Result<Shared> {
        let (_, n, elem) = if types.integer == Some(ty) || types.float == Some(ty) {
            (ty, 1, ty)
        } else {
            *types
                .arrays
                .iter()
                .find(|e| e.0 == ty)
                .ok_or("DXIL shared array type")?
        };
        if !(1..=4096).contains(&n)
            || self.words + n as u32 > 4096
            || self.arrays == 16
            || !(types.integer == Some(elem) || types.float == Some(elem))
        {
            return Err("DXIL shared array size or scalar".into());
        }
        self.words += n as u32;
        self.arrays += 1;
        Ok(self.allocate(b, n as u32, ty as u32, elem as u32))
    }

    fn allocate(&mut self, b: &mut Builder, n: u32, ty: u32, elem: u32) -> Shared {
        b.math.uint = true;
        if self.pointer == 0 {
            self.pointer = b.id();
            emit(&mut b.constants, 32, &[self.pointer, 4, UINT]);
        }
        let len = b.uint(n);
        let array = b.id();
        let ptr = b.id();
        let id = b.id();
        emit(&mut b.constants, 28, &[array, UINT, len]);
        emit(&mut b.constants, 32, &[ptr, 4, array]);
        emit(&mut b.variables, 59, &[ptr, id, 4]);
        Shared {
            ty,
            elem,
            id,
            pointer: self.pointer,
            count: n,
        }
    }
}

impl Shared {
    fn address(self, b: &mut Builder, index: u32, dynamic: bool) -> Address {
        let valid = if dynamic {
            b.math.condition = true;
            let n = b.uint(self.count);
            b.op(176, BOOL, &[index, n])
        } else {
            0
        };
        Address {
            elem: self.elem,
            id: self.id,
            pointer: self.pointer,
            index,
            valid,
        }
    }

    pub(super) fn constant(self, b: &mut Builder, elem: u64, index: u32) -> Result<Value> {
        if u64::from(self.elem) != elem || index >= self.count {
            return Err("DXIL constant shared array index or type".into());
        }
        let index = b.uint(index);
        Ok(Value::GroupAddress(self.address(b, index, false)))
    }
}

fn barrier(b: &mut Builder, sync: bool) {
    let scope = b.uint(2);
    let semantics = b.uint(0x108); // AcquireRelease | WorkgroupMemory
    if sync {
        emit(&mut b.body, 224, &[scope, scope, semantics]);
    } else {
        emit(&mut b.body, 225, &[scope, semantics]);
    }
}

impl Function<'_> {
    pub(super) fn quad(&mut self, float: bool, x: u64, dir: u64) -> Result<Value> {
        let [width, height, depth] = self.b.compute_group.ok_or("DXIL quad outside compute")?;
        let linear = height == 1 && depth == 1 && width.is_multiple_of(4);
        if !(linear || width.is_multiple_of(2) && height.is_multiple_of(2))
            || self.flow.as_ref().is_some_and(|f| !f.writes_output())
                && (!float || !self.join_exchange()?)
        {
            return Err("unsupported or divergent DXIL quad".into());
        }
        let Value::Byte(direction @ 0..=2) = self.values[self.index(dir)?] else {
            return Err("DXIL quad direction".into());
        };
        let input = if float {
            self.scalar(self.index(x)?)?
        } else {
            self.integer(x, false)?
        };
        let count = width * height * depth;
        let pack =
            self.b.quad_writer && count <= 4096 / (2 * QUAD_PLANES) && self.types.groups.is_empty();
        let batch = self
            .types
            .quad_batch
            .take()
            .filter(|q| pack && float && q.accepts(self.b.body.len(), direction, input));
        let start = self.b.body.len();
        let limit = self.b.bound;
        // Every admitted exchange dominates the unique return. Alternating arrays
        // let the following exchange's barrier finish all reads before reuse.
        let scratch = if let Some(pair) = &mut self.types.quad {
            if batch.is_none() {
                pair.swap(0, 1);
            }
            pair[0]
        } else {
            let count = if pack { count * QUAD_PLANES } else { count };
            if self.types.groups.iter().map(|s| s.count).sum::<u32>() + 2 * count > 4096 {
                return Err("DXIL quad shared memory budget".into());
            }
            let mut allocation = Allocation::default();
            let pair = std::array::from_fn(|_| allocation.allocate(self.b, count, 0, 0));
            self.types.quad = Some(pair);
            self.b.quad_emitted = true;
            pair[0]
        };
        let bits = if float {
            self.b.op(124, UINT, &[input])
        } else {
            input
        };
        let (lane, partner) = if let Some(q) = &batch {
            let delta = self.b.uint(count * q.used);
            (
                self.b.op(128, UINT, &[q.lane, delta]),
                self.b.op(128, UINT, &[q.partner, delta]),
            )
        } else {
            let lane = self.b.dxil_thread_id(96, 0)?;
            // In 2D a vertical swap toggles Y parity, not bit 1 of the local index.
            let partner = if linear || width.is_power_of_two() || direction == 0 {
                let row = if linear { 2 } else { width };
                let mask = self.b.uint([1, row, row | 1][direction as usize]);
                self.b.op(198, UINT, &[lane, mask])
            } else {
                let row = self.b.uint(width);
                let one = self.b.uint(1);
                let y = self.b.op(134, UINT, &[lane, row]);
                let bit = self.b.op(199, UINT, &[y, one]);
                self.b.math.condition = true;
                let odd = self.b.op(170, BOOL, &[bit, one]);
                let neg = self.b.uint(width.wrapping_neg());
                let delta = self.b.op(169, UINT, &[odd, neg, row]);
                let v = self.b.op(128, UINT, &[lane, delta]);
                if direction == 1 {
                    v
                } else {
                    self.b.op(198, UINT, &[v, one])
                }
            };

            (lane, partner)
        };
        let local = scratch.address(self.b, lane, false);
        self.shared_word(local, Some(bits));
        let mut group = if let Some(mut q) = batch {
            // Move only the new independent store before the common barrier.
            let len = self.b.body.len() - start;
            self.b.body[q.barrier..].rotate_right(len);
            q.barrier += len;
            q.used += 1;
            q
        } else {
            let at = self.b.body.len();
            barrier(self.b, true);
            QuadBatch {
                limit,
                end: 0,
                barrier: at,
                direction,
                used: 1,
                lane,
                partner,
            }
        };
        let address = scratch.address(self.b, partner, false);
        let result = self.shared_word(address, None);
        Ok(if float {
            let output = self.b.op(124, FLOAT, &[result]);
            if pack {
                group.end = self.b.body.len();
                self.types.quad_batch = Some(group);
            }
            self.types.exchange.swap(direction, input, output);
            Value::Float(output)
        } else {
            Value::Integer(result, false)
        })
    }

    pub(super) fn initialize_shared(&mut self) -> Result<()> {
        let group = self
            .b
            .compute_group
            .ok_or("DXIL shared memory outside compute")?;
        let threads = group.iter().product::<u32>();
        if !(1..=1024).contains(&threads) {
            return Err("invalid DXIL shared thread count".into());
        }
        let lane = self.b.dxil_thread_id(96, 0)?;
        let zero = self.b.uint(0);
        // Workgroup memory has no defined initial value. Clear disjoint words before any guest access.
        for i in 0..self.types.groups.len() {
            let array = self.types.groups[i];
            for start in (0..array.count).step_by(threads as usize) {
                let index = if start == 0 {
                    lane
                } else {
                    let offset = self.b.uint(start);
                    self.b.op(128, UINT, &[lane, offset])
                };
                let address = array.address(self.b, index, start + threads > array.count);
                self.shared_word(address, Some(zero));
            }
        }
        barrier(self.b, true);
        Ok(())
    }

    pub(super) fn group_barrier(&mut self, opcode: u64, mask: u64) -> Result<()> {
        if self.values[self.index(opcode)?] != Value::Int(80) {
            return Err("DXIL barrier opcode".into());
        }
        let sync = match self.values[self.index(mask)?] {
            Value::Int(8) => false,
            // Compute graphs are acyclic and have exactly one exit.
            Value::Int(9) if self.flow.as_ref().is_none_or(|f| f.writes_output()) => true,
            _ => return Err("unsupported or divergent DXIL group barrier".into()),
        };
        barrier(self.b, sync);
        Ok(())
    }

    pub(super) fn shared_cast(&self, mut address: Address, target: u64) -> Result<Value> {
        let &(_, elem) = self
            .types
            .group_pointers
            .iter()
            .find(|t| t.0 == target)
            .ok_or("DXIL shared pointer cast")?;
        if self.types.float != Some(elem) && self.types.integer != Some(elem) {
            return Err("DXIL shared scalar cast".into());
        }
        address.elem = elem as u32;
        Ok(Value::GroupAddress(address))
    }

    pub(super) fn shared_index(
        &mut self,
        s: Shared,
        ty: u64,
        zero: u64,
        index: u64,
    ) -> Result<Value> {
        if u64::from(s.ty) != ty || self.values[self.index(zero)?] != Value::Int(0) {
            return Err("DXIL shared array base".into());
        }
        match self.values[self.index(index)?] {
            Value::Int(i) => s.constant(self.b, u64::from(s.elem), i),
            Value::Integer(..) => {
                let i = self.integer(index, false)?;
                Ok(Value::GroupAddress(s.address(self.b, i, true)))
            }
            _ => Err("DXIL shared array index".into()),
        }
    }

    pub(super) fn shared_load(&mut self, a: Address, ty: u64) -> Result<Value> {
        if u64::from(a.elem) != ty {
            return Err("DXIL shared load type".into());
        }
        let bits = self.shared_word(a, None);
        Ok(if self.types.float == Some(ty) {
            Value::Float(self.b.op(124, FLOAT, &[bits]))
        } else {
            Value::Integer(bits, false)
        })
    }

    pub(super) fn shared_store(&mut self, a: Address, data: u64) -> Result<()> {
        let bits = if self.types.float == Some(u64::from(a.elem)) {
            let f = self.scalar(self.index(data)?)?;
            self.b.op(124, UINT, &[f])
        } else {
            self.integer(data, false)?
        };
        self.shared_word(a, Some(bits));
        Ok(())
    }

    fn shared_word(&mut self, a: Address, store: Option<u32>) -> u32 {
        let b = &mut self.b;
        let mut labels = [0; 3];
        if a.valid != 0 {
            labels = [b.id(), b.id(), b.id()];
            let [active, skip, merge] = labels;
            emit(&mut b.body, 247, &[merge, 0]);
            emit(&mut b.body, 250, &[a.valid, active, skip]);
            emit(&mut b.body, 248, &[active]);
        }
        let ptr = b.op(65, a.pointer, &[a.id, a.index]);
        let value = if let Some(bits) = store {
            emit(&mut b.body, 62, &[ptr, bits]);
            0
        } else {
            b.op(61, UINT, &[ptr])
        };
        if a.valid == 0 {
            return value;
        }
        let [active, skip, merge] = labels;
        emit(&mut b.body, 249, &[merge]);
        emit(&mut b.body, 248, &[skip]);
        emit(&mut b.body, 249, &[merge]);
        emit(&mut b.body, 248, &[merge]);
        if let Some(flow) = &mut self.flow {
            flow.set_tail(merge);
        }
        if store.is_some() {
            0
        } else {
            let zero = b.uint(0);
            b.op(245, UINT, &[value, active, zero, skip])
        }
    }
}

#[test]
fn only_adjacent_independent_quad_inputs_share_a_barrier() {
    let mut q = QuadBatch {
        limit: 50,
        end: 150,
        barrier: 130,
        direction: 1,
        used: 3,
        lane: 51,
        partner: 52,
    };
    assert!(q.accepts(150, 1, 49));
    assert!(!q.accepts(150, 1, 50));
    assert!(!q.accepts(150, 1, 52));
    assert!(!q.accepts(151, 1, 49));
    assert!(!q.accepts(150, 0, 49));
    q.used += 1;
    assert!(!q.accepts(150, 1, 49));
}

#[test]
fn shared_allocations_and_addresses() -> Result<()> {
    let mut b = Builder::default();
    let t = ScalarTypes {
        integer: Some(0),
        float: Some(1),
        arrays: vec![(2, 4095, 1), (3, 0, 0), (4, 1, 2), (5, u64::MAX, 1)],
        ..Default::default()
    };
    let mut a = Allocation::default();
    for ty in [3, 4, 5, 6] {
        assert!(a.declare(&mut b, &t, ty).is_err());
    }
    let shared = a.declare(&mut b, &t, 2)?;
    assert!(shared.constant(&mut b, 1, 4094).is_ok());
    assert!(shared.constant(&mut b, 1, 4095).is_err());
    assert!(shared.constant(&mut b, 0, 0).is_err());
    a.declare(&mut b, &t, 0)?;
    assert!(a.declare(&mut b, &t, 0).is_err());
    let mut scalars = Allocation::default();
    for _ in 0..16 {
        scalars.declare(&mut b, &t, 1)?;
    }
    assert!(scalars.declare(&mut b, &t, 0).is_err());
    Ok(())
}
