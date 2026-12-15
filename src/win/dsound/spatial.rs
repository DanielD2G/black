use super::*;

pub(super) const LISTENER_METHODS: &[&str] = &[
    "GetAllParameters",
    "GetDistanceFactor",
    "GetDopplerFactor",
    "GetOrientation",
    "GetPosition",
    "GetRolloffFactor",
    "GetVelocity",
    "SetAllParameters",
    "SetDistanceFactor",
    "SetDopplerFactor",
    "SetOrientation",
    "SetPosition",
    "SetRolloffFactor",
    "SetVelocity",
    "CommitDeferredSettings",
];
pub(super) const SOURCE_METHODS: &[&str] = &[
    "GetAllParameters",
    "GetConeAngles",
    "GetConeOrientation",
    "GetConeOutsideVolume",
    "GetMaxDistance",
    "GetMinDistance",
    "GetMode",
    "GetPosition",
    "GetVelocity",
    "SetAllParameters",
    "SetConeAngles",
    "SetConeOrientation",
    "SetConeOutsideVolume",
    "SetMaxDistance",
    "SetMinDistance",
    "SetMode",
    "SetPosition",
    "SetVelocity",
];

type Vec3 = [f32; 3];
fn vec3(v: &[u32], i: usize) -> Vec3 {
    std::array::from_fn(|j| f32::from_bits(v[i + j]))
}
fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn length(a: Vec3) -> f32 {
    dot(a, a).sqrt()
}
fn unit(v: Vec3) -> Vec3 {
    let len = length(v);
    if len > 0. && len.is_finite() {
        v.map(|x| x / len)
    } else {
        [0.; 3]
    }
}

// Both 3D structures have sixteen little-endian words, including dwSize.
#[derive(Clone)]
pub(super) struct Spatial {
    current: [u32; 16],
    requested: [u32; 16],
}

impl Spatial {
    pub fn source() -> Self {
        let mut current = [0; 16];
        current[0] = 64;
        current[7] = 360;
        current[8] = 360;
        current[13] = 1f32.to_bits();
        current[14] = 1e9f32.to_bits();
        Self {
            current,
            requested: current,
        }
    }
    pub fn listener() -> Self {
        let mut current = [0; 16];
        current[0] = 64;
        for i in [9, 11, 13, 14, 15] {
            current[i] = 1f32.to_bits()
        }
        Self {
            current,
            requested: current,
        }
    }

    fn commit(&mut self) {
        self.current = self.requested
    }

    fn valid(raw: &[u32; 16], listener: bool) -> bool {
        let f = |i: usize| f32::from_bits(raw[i]);
        let vector = |i: usize| vec3(raw, i).into_iter().all(f32::is_finite);
        if raw[0] != 64
            || !vector(1)
            || !vector(4)
            || !f(13).is_finite()
            || f(13) <= 0.
            || !f(14).is_finite()
        {
            return false;
        }
        if listener {
            vector(7)
                && vector(10)
                && length(cross(vec3(raw, 7), vec3(raw, 10))) > 0.
                && (0.0..=10.).contains(&f(14))
                && (0.0..=10.).contains(&f(15))
        } else {
            raw[7] <= 360
                && raw[8] <= 360
                && vector(9)
                && (-10000..=0).contains(&(raw[12] as i32))
                && f(14) > 0.
                && raw[15] <= 2
        }
    }

    fn call(&mut self, img: &mut Image, listener: bool, op: &str, cpu: &Cpu) -> DsResult {
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let (first, count) = match op.get(3..) {
            Some("AllParameters") => (0, 16),
            Some("Position") => (1, 3),
            Some("Velocity") => (4, 3),
            Some("Orientation") if listener => (7, 6),
            Some("DistanceFactor") if listener => (13, 1),
            Some("RolloffFactor") if listener => (14, 1),
            Some("DopplerFactor") if listener => (15, 1),
            Some("ConeAngles") if !listener => (7, 2),
            Some("ConeOrientation") if !listener => (9, 3),
            Some("ConeOutsideVolume") if !listener => (12, 1),
            Some("MinDistance") if !listener => (13, 1),
            Some("MaxDistance") if !listener => (14, 1),
            Some("Mode") if !listener => (15, 1),
            _ => return Err(UNSUPPORTED),
        };
        let fields = first..first + count;
        if op.starts_with("Get") {
            if count == 16 && word(read(img, b, 4)?, 0) < 64 {
                return Err(INVALID);
            }
            let split = if matches!(count, 2 | 6) {
                count / 2
            } else {
                count
            };
            for (fields, ptr) in self.requested[fields].chunks_exact(split).zip([b, c]) {
                let data = output(img, ptr, split * 4)?;
                for (i, &v) in fields.iter().enumerate() {
                    put(data, i * 4, v)
                }
            }
            return Ok(0);
        }
        let mut next = self.requested;
        let apply = match count {
            16 => {
                let raw = read(img, b, 64)?;
                for (i, v) in next.iter_mut().enumerate() {
                    *v = word(raw, i * 4)
                }
                c
            }
            1 => {
                next[first] = if matches!(first, 12 | 15) && !listener {
                    b as u32
                } else {
                    cpu.ymm[1][0] as u32
                };
                c
            }
            2 => {
                next[7] = b as u32;
                next[8] = c as u32;
                d
            }
            _ => {
                for i in 0..3 {
                    next[first + i] = cpu.ymm[i + 1][0] as u32
                }
                for i in 3..count {
                    next[first + i] = stack(cpu, img, (i - 3) as u64)? as u32
                }
                stack(cpu, img, (count - 3) as u64)?
            }
        };
        if apply as u32 > 1 || !Self::valid(&next, listener) {
            return Err(INVALID);
        }
        self.requested = next;
        if apply as u32 == 0 {
            self.current[fields.clone()].copy_from_slice(&next[fields])
        }
        Ok(0)
    }

    pub fn parameters(&self, listener: &Self, frequency: u32, flags: u32) -> ([f32; 2], u32) {
        let s = &self.current;
        let l = &listener.current;
        if s[15] == 2 {
            return ([1.; 2], frequency);
        }
        let relative = |i| {
            let a = vec3(s, i);
            let b = vec3(l, i);
            if s[15] == 1 {
                a
            } else {
                std::array::from_fn(|j| a[j] - b[j])
            }
        };
        let pos = relative(1);
        let distance = length(pos);
        let direction = unit(pos);
        let velocity = dot(relative(4), direction) * f32::from_bits(l[13]) * f32::from_bits(l[15]);
        let step = (frequency as f32 / (1. + velocity.clamp(-180., 180.) / 360.)).round() as u32;
        let step = step.clamp(1, MAX_FREQUENCY);
        let min = f32::from_bits(s[13]);
        let max = f32::from_bits(s[14]).max(min);
        if flags & 0x20000 != 0 && distance >= max {
            return ([0.; 2], step);
        }
        let mut gain = min / (min + (distance.clamp(min, max) - min) * f32::from_bits(l[14]));
        let cone = vec3(s, 9);
        if s[12] != 0 && length(cone) > 0. && distance > 0. {
            let angle = (-dot(unit(cone), direction))
                .clamp(-1., 1.)
                .acos()
                .to_degrees()
                * 2.;
            let spread = s[8].saturating_sub(s[7]).max(1) as f32;
            let factor = ((angle - s[7] as f32) / spread).clamp(0., 1.);
            gain *= mixer::gain((s[12] as i32 as f32 * factor) as i32);
        }
        if !gain.is_finite() {
            return ([0.; 2], step);
        }
        let right = if s[15] == 1 {
            [1., 0., 0.]
        } else {
            unit(cross(vec3(l, 10), vec3(l, 7)))
        };
        let pan = dot(direction, right).clamp(-1., 1.);
        (
            [
                gain * ((1. - pan) * 0.5).sqrt(),
                gain * ((1. + pan) * 0.5).sqrt(),
            ],
            step,
        )
    }
}

impl Engine {
    pub(super) fn spatial(&mut self, img: &mut Image, base: u64, op: &str, cpu: &Cpu) -> DsResult {
        let buf = self.buffers.get_mut(&base).ok_or(INVALID)?;
        let owner = buf.owner;
        if !buf.primary() {
            return buf
                .spatial
                .as_mut()
                .ok_or(NO_INTERFACE)?
                .call(img, false, op, cpu);
        }
        let listener = &mut self.devices.get_mut(&owner).unwrap().listener;
        if op != "CommitDeferredSettings" {
            return listener.call(img, true, op, cpu);
        }
        listener.commit();
        for source in self
            .buffers
            .values_mut()
            .filter(|b| b.owner == owner)
            .filter_map(|b| b.spatial.as_mut())
        {
            source.commit();
        }
        Ok(0)
    }
}
