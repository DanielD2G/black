use super::super::{BITS, INSTANCE_PTR, UINT};
use super::{BOOL, FLOAT, Function, Result, Value, emit};

const BASIC: u32 = 1;
const VOTE: u32 = 2;
const ARITHMETIC: u32 = 4;
const BALLOT: u32 = 8;
const SHUFFLE: u32 = 16;

impl Function<'_> {
    fn lane(&mut self, size: bool) -> u32 {
        let slot = 4 + usize::from(size);
        let mut id = self.b.inputs[slot];
        if id == 0 {
            id = self.b.id();
            self.b.inputs[slot] = id;
            emit(
                &mut self.b.annotations,
                71,
                &[id, 11, if size { 36 } else { 41 }],
            );
            emit(&mut self.b.variables, 59, &[INSTANCE_PTR, id, 1]);
        }
        self.b.op(61, UINT, &[id])
    }

    fn active_lane(&mut self, scope: u32, requested: u32) -> u32 {
        // DXIL leaves reads of inactive lanes undefined. Redirect them before the shuffle.
        let own = self.lane(false);
        let size = self.lane(true);
        let valid = self.b.op(176, BOOL, &[requested, size]);
        let bounded = self.b.op(169, UINT, &[valid, requested, own]);
        let yes = self.b.id();
        emit(&mut self.b.constants, 41, &[BOOL, yes]);
        let active = self.b.op(339, BITS, &[scope, yes]);
        let present = self.b.op(341, BOOL, &[scope, active, bounded]);
        self.b.op(169, UINT, &[present, bounded, own])
    }

    pub(super) fn wave(&mut self, op: u32, float: bool, args: &[u64]) -> Result<Value> {
        if !self.b.wave_requested || self.b.compute_group.is_none() {
            return Err("unexpected DXIL wave instruction".into());
        }
        self.b.wave_caps |= BASIC;
        self.b.math.condition = true;
        let scope = self.b.uint(3);
        Ok(match (op, args) {
            (110, []) => {
                self.b.wave_caps |= BALLOT;
                let lane = self.lane(false);
                let first = self.b.op(338, UINT, &[scope, lane]);
                Value::Condition(self.b.op(170, BOOL, &[lane, first]))
            }
            (111 | 112, []) => Value::Integer(self.lane(op == 112), false),
            (113 | 114, &[predicate]) => {
                self.b.wave_caps |= VOTE;
                let test = self.condition(predicate)?;
                Value::Condition(
                    self.b
                        .op(if op == 113 { 335 } else { 334 }, BOOL, &[scope, test]),
                )
            }
            (116 | 135 | 136, &[predicate]) => {
                self.b.wave_caps |= BALLOT;
                let test = self.condition(predicate)?;
                let ballot = self.b.op(339, BITS, &[scope, test]);
                if op == 116 {
                    Value::Ballot(ballot)
                } else {
                    let count =
                        self.b
                            .op(342, UINT, &[scope, if op == 135 { 0 } else { 2 }, ballot]);
                    Value::Integer(count, false)
                }
            }
            (117, &[input, _]) | (118, &[input]) => {
                self.b.wave_caps |= BALLOT;
                let (ty, id) = if float {
                    (FLOAT, self.scalar(self.index(input)?)?)
                } else {
                    (UINT, self.integer(input, false)?)
                };
                let result = if let [_, target] = args {
                    self.b.wave_caps |= SHUFFLE;
                    let requested = self.integer(*target, false)?;
                    let safe = self.active_lane(scope, requested);
                    self.b.op(345, ty, &[scope, id, safe])
                } else {
                    self.b.op(338, ty, &[scope, id])
                };
                if float {
                    Value::Float(result)
                } else {
                    Value::Integer(result, false)
                }
            }
            (119 | 121, &[value, kind, sign]) => {
                let (Value::Byte(kind), Value::Byte(sign @ 0..=1)) = (
                    self.values[self.index(kind)?],
                    self.values[self.index(sign)?],
                ) else {
                    return Err("invalid DXIL wave arithmetic operands".into());
                };
                let instruction = arithmetic(op, kind, sign, float)?;
                self.b.wave_caps |= ARITHMETIC;
                let signed = sign == 0;
                let (ty, input) = if float {
                    (FLOAT, self.scalar(self.index(value)?)?)
                } else {
                    let ty = if signed {
                        super::super::compute::SINT
                    } else {
                        UINT
                    };
                    (ty, self.integer(value, signed)?)
                };
                let output = self.b.op(
                    instruction,
                    ty,
                    &[scope, if op == 119 { 0 } else { 2 }, input],
                );
                if float {
                    Value::Float(output)
                } else {
                    Value::Integer(output, signed)
                }
            }
            _ => return Err("unsupported DXIL wave operands".into()),
        })
    }
}

fn arithmetic(op: u32, kind: u32, sign: u32, float: bool) -> Result<u32> {
    // DXIL reserves the unsigned selector for integer overloads.
    let codes = match (float, sign) {
        (true, 0) => [350, 352, 355, 358],
        (false, 0) => [349, 351, 353, 356],
        (false, 1) => [349, 351, 354, 357],
        _ => return Err("invalid DXIL wave signedness".into()),
    };
    if !matches!((op, kind), (119, 0..=3) | (121, 0..=1)) {
        return Err("unsupported DXIL wave arithmetic".into());
    }
    Ok(codes[kind as usize])
}

#[test]
fn wave_arithmetic_rejects_unknown_modes_and_unsigned_floats() -> Result<()> {
    for (float, sign, codes) in [
        (true, 0, [350, 352, 355, 358]),
        (false, 0, [349, 351, 353, 356]),
        (false, 1, [349, 351, 354, 357]),
    ] {
        for (kind, expected) in (0..).zip(codes) {
            assert_eq!(arithmetic(119, kind, sign, float)?, expected);
            assert_eq!(arithmetic(121, kind, sign, float).is_ok(), kind < 2);
        }
    }
    for (op, kind, sign, float) in [
        (119, 0, 1, true),
        (119, 1, 2, false),
        (119, 4, 0, true),
        (120, 1, 0, true),
        (121, 2, 0, true),
    ] {
        assert!(arithmetic(op, kind, sign, float).is_err());
    }
    Ok(())
}

#[test]
fn wave_masks_are_opt_in_for_compute_only() -> Result<()> {
    use super::super::{check_features, diagnostic_blob12, scan_chunks};
    for (stage, model, extra, supported) in [
        (5, 0x60, 0, true),
        (5, 0x66, 0, true),
        (5, 0x66, super::RESOURCE_HEAP, true),
        (5, 0x66, super::HEAP_FLAGS, true),
        (5, 0x60, super::RESOURCE_HEAP, false),
        (5, 0x66, super::SAMPLER_HEAP, false),
        (5, 0x66, 0x800, false),
        (5, 0x66, 0x8000, false),
        (5, 0x67, 0, false),
        (0, 0x66, 0, false),
        (1, 0x66, 0, false),
    ] {
        let mut bytes = diagnostic_blob12(stage, super::WAVE_OPS | extra);
        bytes[88] = model;
        let enabled = check_features(scan_chunks(&bytes)?, Some(5)).is_ok();
        assert_eq!(enabled, supported && cfg!(feature = "wave-dxil"));
        assert!(check_features(scan_chunks(&bytes)?, Some(0)).is_err());
    }
    Ok(())
}
