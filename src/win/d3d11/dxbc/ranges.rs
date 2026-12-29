// The highest unsigned value each lane can hold, kept as its distance from u32::MAX so that the
// default says nothing. A bound that is proven here saves the check of a dynamic index, and the
// driver cannot remove that check by itself because the zero it returns is visible.
#[derive(Clone, Copy, Default)]
struct Ceiling([u32; 4]);

/// Above this a value is negative to the signed opcodes.
const SIGNED: u32 = i32::MAX as u32;

impl Ceiling {
    fn exact(value: [u32; 4]) -> Self {
        Self(value.map(|v| !v))
    }

    fn lane(self, lane: u32) -> u32 {
        !self.0[lane as usize]
    }

    fn set(&mut self, lane: u32, highest: u32) {
        self.0[lane as usize] = !highest;
    }

    fn pick(self, lane: impl Fn(u32) -> u32) -> Self {
        Self([0, 1, 2, 3].map(|i| self.0[lane(i) as usize]))
    }

    fn zip(self, other: Self, highest: impl Fn(u32, u32) -> u32) -> Self {
        Self([0, 1, 2, 3].map(|i| !highest(self.lane(i), other.lane(i))))
    }

    /// Takes the lanes of a write and keeps the rest.
    fn write(&mut self, lanes: u8, other: Self) {
        for (i, lane) in self.0.iter_mut().enumerate() {
            if lanes & (1 << i) != 0 {
                *lane = other.0[i];
            }
        }
    }

    /// The result of a DXBC integer opcode with two sources.
    fn binary(opcode: u32, a: Self, b: Self) -> Self {
        let known = |value: Option<u32>| value.unwrap_or(u32::MAX);
        a.zip(b, |a, b| match opcode {
            1 | 84 => a.min(b),                         // and, umin
            83 => a.max(b),                             // umax
            60 | 87 => smear(a) | smear(b),             // or, xor
            30 => known(a.checked_add(b)),              // iadd
            85 => a,                                    // ushr
            41 => known(a.checked_mul(1 << b.min(31))), // ishl
            // The signed forms only follow when no lane that counts can be negative.
            37 if a.max(b) <= SIGNED => a.min(b), // imin
            36 if a.max(b) <= SIGNED => a.max(b), // imax
            36 if a.min(b) <= SIGNED => SIGNED,
            _ => u32::MAX,
        })
    }

    /// An unsigned field is no wider than its width, and no higher than what it comes from.
    fn extract(width: Self, value: Self) -> Self {
        width.zip(value, |width, value| value.min((1 << width.min(31)) - 1))
    }

    /// Bits of the base stay, and the field never reaches past width + offset.
    fn insert(width: Self, offset: Self, base: Self) -> Self {
        let end = width.zip(offset, |w, o| w.min(31) + o.min(31));
        end.zip(base, |end, base| {
            smear(base) | 1u32.checked_shl(end).map_or(u32::MAX, |top| top - 1)
        })
    }
}

/// Whether an index is proven to stay below the length once the offset is added.
fn within(highest: u32, offset: u32, length: u32) -> bool {
    highest
        .checked_add(offset)
        .is_some_and(|last| last < length)
}

/// Every bit up to the highest one that is set.
fn smear(value: u32) -> u32 {
    u32::MAX.checked_shr(value.leading_zeros()).unwrap_or(0)
}
