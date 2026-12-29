//! Memory that both sides look at: structures, the method tables of COM
//! objects and the locks that Windows keeps in the memory of the program.
use super::bridge::{Bridge, Function, Output, Scratch};
use super::types::{Field, Structure};
use crate::hash::Numbers;
use crate::pe::Result;
use crate::vm::Vm;
use std::sync::atomic::{Ordering::Release, fence};

/// Tables that the program sees, by the 64-bit table behind them.
#[derive(Default)]
pub(super) struct Tables {
    known: Numbers<(u64, u32), u32>,
    /// The other way around: the 64-bit table, and the interface.
    sources: Numbers<u32, (u64, u32)>,
}

// The 64-bit copies of locks lie together, so that a call can tell with a mask
// whether the first word of a lock names one.
const TWIN: u64 = 64;
/// The offsets that a copy can have there.
pub(super) const TWINS: u64 = (4 << 20) - TWIN;
/// Behind the 40 bytes of a critical section, the address of the lock.
pub(super) const BACK: u64 = 40;

/// Whether a VARIANT holds a pointer, alone or behind a count. The other types
/// are numbers, and the last eight bytes of a DECIMAL.
fn points(kind: u32) -> bool {
    !matches!(kind as u16, 0..=7 | 10 | 11 | 14 | 16..=25 | 64)
}

impl Vm<'_> {
    /// How much of a structure the program has. One that starts with its size
    /// can be of an older version, which is shorter.
    pub(super) fn extent(&self, structure: &Structure, narrow: u64) -> u32 {
        let small = structure.sizes[0];
        if !structure.sized() {
            return small;
        }
        match self.image.read32(narrow) {
            Ok(size) if (1..small).contains(&size) => size,
            _ => small,
        }
    }

    /// Make the 64-bit copy of a structure of the program.
    pub(super) fn grow(
        &mut self,
        bridge: &mut Bridge,
        scratch: &mut Scratch,
        id: u32,
        narrow: u64,
        wide: u64,
    ) -> Result<()> {
        let structure = bridge.types.structure(id).ok_or("unknown structure")?;
        let [small, large] = structure.sizes;
        let mut extent = self.extent(&structure, narrow);
        // Not every function looks at the size, so what comes behind it is read
        // too if it is there.
        if extent < small && self.image.offset(narrow, small as usize).is_ok() {
            extent = small;
        }
        let to = self.image.writable(wide, large as usize)?;
        self.image.mem[to..to + large as usize].fill(0);
        for (at, field) in structure.until(extent) {
            let (source, target) = (narrow + u64::from(at[0]), wide + u64::from(at[1]));
            match field {
                Field::Bytes(n) => self.copy_guest(source, target, n as usize)?,
                Field::Word => {
                    let value = self.image.read32(source)?;
                    self.image.put64(target, bridge.wide(value))?;
                }
                Field::Callback(signature) => {
                    let value = self.image.read32(source)?;
                    let value = bridge.callback(value, signature);
                    self.image.put64(target, value)?;
                }
                Field::Size => {
                    let mut value = self.image.read32(source)?;
                    if value == small {
                        value = large;
                    } else if value < small {
                        value = structure.older(value);
                    }
                    self.image.put32(target, value)?;
                }
                Field::Array(item, counter) => {
                    let first = u64::from(self.image.read32(source)?);
                    let count = self.image.read32(narrow + u64::from(counter))?;
                    let sizes = bridge
                        .types
                        .structure(item)
                        .ok_or("unknown structure")?
                        .sizes
                        .map(u64::from);
                    let whole = sizes[0] as usize * count as usize;
                    // The function sees by itself that an array is not there.
                    if first == 0
                        || count == 0
                        || count > 65536
                        || self.image.offset(first, whole).is_err()
                    {
                        self.image.put64(target, first)?;
                        continue;
                    }
                    let copy = scratch.take(sizes[1] * u64::from(count));
                    for i in 0..u64::from(count) {
                        self.grow(
                            bridge,
                            scratch,
                            item,
                            first + i * sizes[0],
                            copy + i * sizes[1],
                        )?;
                    }
                    self.image.put64(target, copy)?;
                }
                Field::Value if points(self.image.read32(narrow)?) => {
                    for i in 0..2 {
                        let value = self.image.read32(source + 4 * i)?;
                        self.image.put64(target + 8 * i, bridge.wide(value))?;
                    }
                }
                Field::Value => self.copy_guest(source, target, 8)?,
            }
        }
        Ok(())
    }

    /// Write a 64-bit structure over the one of the program.
    pub(super) fn copy_back(
        &mut self,
        bridge: &mut Bridge,
        id: u32,
        wide: u64,
        narrow: u64,
    ) -> Result<()> {
        let structure = bridge.types.structure(id).ok_or("unknown structure")?;
        let [small, large] = structure.sizes;
        let mut extent = self.extent(&structure, narrow);
        // A function that says what it wrote does not look at what was there.
        if extent < small && structure.older(extent) < large && self.image.read32(wide)? == large {
            extent = small;
        }
        for (at, field) in structure.until(extent) {
            let (target, source) = (narrow + u64::from(at[0]), wide + u64::from(at[1]));
            match field {
                Field::Bytes(n) => self.copy_guest(source, target, n as usize)?,
                Field::Word | Field::Callback(_) => {
                    let value = self.image.read64(source)?;
                    self.image.put32(target, bridge.narrow(value))?;
                }
                // The program still has the size of an older version.
                Field::Size if extent < small => {}
                Field::Size => {
                    let value = self.image.read32(source)?;
                    let value = if value == large { small } else { value };
                    self.image.put32(target, value)?;
                }
                // The program still has its own array.
                Field::Array(..) => {}
                Field::Value if points(self.image.read32(wide)?) => {
                    for i in 0..2 {
                        let value = self.image.read64(source + 8 * i)?;
                        self.image.put32(target + 4 * i, bridge.narrow(value))?;
                    }
                }
                Field::Value => self.copy_guest(source, target, 8)?,
            }
        }
        Ok(())
    }

    /// Give the program its copy of a structure that Windows passes to it.
    pub(super) fn shrink(
        &mut self,
        bridge: &mut Bridge,
        scratch: &mut Scratch,
        id: u32,
        wide: u64,
        writable: bool,
        outputs: &mut Vec<Output>,
    ) -> Result<u32> {
        let structure = bridge.types.structure(id).ok_or("unknown structure")?;
        if structure.fields.is_none()
            || self
                .image
                .offset(wide, structure.sizes[1] as usize)
                .is_err()
        {
            return Ok(bridge.narrow(wide));
        }
        let small = structure.sizes[0];
        let narrow = scratch.take(small.into());
        // It has no size yet that could name a version.
        self.image.put32(narrow, small)?;
        self.copy_back(bridge, id, wide, narrow)?;
        if writable {
            outputs.push(Output::Reverse { id, wide, narrow });
        }
        Ok(narrow as u32)
    }

    pub(super) fn copy_guest(&mut self, from: u64, to: u64, len: usize) -> Result<()> {
        let source = self.image.offset(from, len)?;
        let target = self.image.writable(to, len)?;
        // Neither range has to lie next to the other in the arena.
        for i in 0..len.div_ceil(4096) {
            let mut buffer = [0; 4096];
            let n = (len - i * 4096).min(4096);
            let at = i * 4096;
            buffer[..n].copy_from_slice(&self.image.mem[source + at..source + at + n]);
            self.image.mem[target + at..target + at + n].copy_from_slice(&buffer[..n]);
        }
        Ok(())
    }

    /// Give an object that reaches the program a table of 32-bit addresses.
    /// The interface is a guess without a GUID, corrected on a later output.
    pub(super) fn present(
        &mut self,
        bridge: &mut Bridge,
        object: u64,
        interface: Option<u32>,
    ) -> Result<()> {
        if object < 65536 || object >> 32 != 0 || !object.is_multiple_of(4) {
            return Ok(());
        }
        let Ok(table) = self.image.read64(object) else {
            return Ok(());
        };
        // Without its type, the three methods that every object has.
        let Some(interface) = interface.or_else(|| bridge.types.named("IUnknown")) else {
            return Ok(());
        };
        let current = bridge.tables.sources.get(&(table as u32)).copied();
        let source = match current {
            Some((_, known)) if known == interface => return Ok(()),
            Some((source, known)) => {
                // Another view of the same object. Keep the longest one.
                let length = |bridge: &mut Bridge, id| {
                    bridge.types.interface(id).map_or(0, |t| t.methods.len())
                };
                if length(bridge, known) >= length(bridge, interface) {
                    return Ok(());
                }
                source
            }
            None => table,
        };
        // An object of the program itself has its own table already.
        if source >> 32 != 0
            || !self
                .image
                .read64(source)
                .is_ok_and(|first| first >= crate::pe::IMPORTS)
        {
            return Ok(());
        }
        let table = if let Some(&known) = bridge.tables.known.get(&(source, interface)) {
            known
        } else {
            let types = bridge
                .types
                .interface(interface)
                .ok_or("unknown interface")?;
            let table = self
                .sys
                .guest_alloc(&mut self.image, 4 * types.methods.len() as u64)?;
            for (index, (name, signature)) in types.methods.iter().enumerate() {
                let at = index as u64;
                let target = self
                    .image
                    .read64(source + 8 * at)
                    .ok()
                    .filter(|&t| self.sys.import_name(&self.image, t).is_some())
                    .unwrap_or(0);
                let method = if target == 0 {
                    0
                } else {
                    bridge.method(
                        target,
                        Function {
                            name: format!("{}!{name}", types.name).into(),
                            signature: Some(signature.clone()),
                            steam: types.name.starts_with("SteamClient")
                                && name.contains("GetISteam"),
                            ..Function::default()
                        },
                    )
                };
                self.image.put32(table + 4 * at, method)?;
            }
            let table = table as u32;
            bridge.tables.known.insert((source, interface), table);
            bridge.tables.sources.insert(table, (source, interface));
            table
        };
        self.image.put64(object, table.into())
    }

    fn shadow(&mut self, bridge: &mut Bridge, narrow: u64) -> Result<u64> {
        if let Some(&wide) = bridge.shadows.get(&narrow) {
            return Ok(wide);
        }
        if bridge.gates.twins() == 0 {
            let start = self.sys.guest_alloc(&mut self.image, TWINS + 2 * TWIN)?;
            bridge.gates.set_twins(start.next_multiple_of(TWIN));
        }
        let at = bridge.shadows.len() as u64 * TWIN;
        let wide = if at <= TWINS {
            bridge.gates.twins() + at
        } else {
            self.sys.guest_alloc(&mut self.image, TWIN)?
        };
        self.image.put64(wide + BACK, narrow)?;
        bridge.shadows.insert(narrow, wide);
        Ok(wide)
    }

    /// The 64-bit critical section behind the one at an address. Its first
    /// word names it. Zero means that the program made it without a call.
    pub(super) fn section(&mut self, bridge: &mut Bridge, narrow: u64) -> Result<u64> {
        let wide = self.shadow(bridge, narrow)?;
        if self.image.read32(narrow)? != wide as u32 {
            // Other threads look at the copy once its name is there.
            fence(Release);
            for (at, value) in [(0, wide as u32), (4, u32::MAX), (8, 0), (12, 0), (16, 0)] {
                self.image.put32(narrow + at, value)?;
            }
        }
        Ok(wide)
    }

    pub(super) fn lock(&mut self, bridge: &mut Bridge, narrow: u64) -> Result<u64> {
        let wide = self.shadow(bridge, narrow)?;
        if self.image.read32(narrow)? != wide as u32 {
            self.image.put64(wide, 0)?;
            fence(Release);
            self.image.put32(narrow, wide as u32)?;
        }
        Ok(wide)
    }

    pub(super) fn push_real(&mut self, value: f64) {
        let state = &mut self.cpu.x87;
        let top = (state.status >> 11).wrapping_sub(1) & 7;
        state.status = state.status & !(7 << 11) | top << 11;
        state.used |= 1 << top;
        state.stack[usize::from(top)] = extended(value);
    }

    pub(super) fn pop_real(&mut self) -> f64 {
        let state = &mut self.cpu.x87;
        let top = state.status >> 11 & 7;
        state.used &= !(1 << top);
        state.status = state.status & !(7 << 11) | ((top + 1) & 7) << 11;
        double(state.stack[usize::from(top)])
    }
}

/// The 80-bit form of a number.
fn extended(value: f64) -> [u8; 10] {
    let bits = value.to_bits();
    let sign = (bits >> 48) as u16 & 0x8000;
    let exponent = (bits >> 52) as u16 & 0x7ff;
    let fraction = bits << 11 & !(1 << 63);
    let (mantissa, exponent) = match exponent {
        0 if fraction == 0 => (0, 0),
        0 => {
            let shift = fraction.leading_zeros() as u16;
            (fraction << shift, 16383 - 1022 - shift)
        }
        0x7ff => (fraction | 1 << 63, 0x7fff),
        _ => (fraction | 1 << 63, exponent + 16383 - 1023),
    };
    let mut out = [0; 10];
    out[..8].copy_from_slice(&mantissa.to_le_bytes());
    out[8..].copy_from_slice(&(sign | exponent).to_le_bytes());
    out
}

fn double(value: [u8; 10]) -> f64 {
    let mantissa = u64::from_le_bytes(value[..8].try_into().unwrap());
    let top = u16::from_le_bytes([value[8], value[9]]);
    let sign = u64::from(top & 0x8000) << 48;
    let exponent = i32::from(top & 0x7fff);
    let bits = if exponent == 0x7fff {
        let fraction = mantissa << 1 >> 12;
        let quiet = u64::from(mantissa << 1 != 0) << 51;
        0x7ff << 52 | fraction | quiet
    } else if mantissa == 0 {
        0
    } else {
        // A u128 keeps every bit that decides the rounding.
        let e = exponent - 16383;
        if e > 1023 {
            0x7ff << 52
        } else {
            let drop = if e >= -1022 {
                11
            } else {
                (11 - 1022 - e).min(66)
            };
            let wide = u128::from(mantissa);
            let kept = (wide >> drop) as u64;
            let rest = wide & ((1 << drop) - 1);
            let half = 1u128 << (drop - 1);
            let up = rest > half || rest == half && kept & 1 != 0;
            let rounded = kept + u64::from(up);
            if e >= -1022 {
                // The leading one of the mantissa adds one to the exponent.
                (((e + 1022) as u64) << 52) + rounded
            } else {
                rounded
            }
        }
    };
    f64::from_bits(sign | bits)
}

#[test]
fn numbers_survive_the_register_stack() {
    for value in [
        0.0,
        -0.0,
        1.0,
        -2.5,
        0.1,
        f64::MAX,
        f64::MIN_POSITIVE,
        f64::MIN_POSITIVE / 8.0,
        f64::from_bits(1),
        f64::INFINITY,
        f64::NEG_INFINITY,
        std::f64::consts::PI,
    ] {
        assert_eq!(double(extended(value)).to_bits(), value.to_bits());
    }
    assert!(double(extended(f64::NAN)).is_nan());
    // 1 + 2^-53 lies halfway and goes to the even neighbour.
    let mut half = extended(1.0);
    half[1] = 4;
    assert_eq!(double(half), 1.0);
    half[0] = 1;
    assert_eq!(double(half), 1.0 + f64::EPSILON);
}
