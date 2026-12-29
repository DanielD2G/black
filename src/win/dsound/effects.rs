use super::*;
use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, Mutex},
};

pub(super) const ALL: Guid = guid(0xaa114de5_c262_4169_a1c8_23d698cc73b5);
pub(super) const ECHO: Guid = guid(0xef3e932c_d40b_4f51_8ccf_3f98f1b29d5d);
pub(super) const EQ: Guid = guid(0x120ced89_3bf4_4173_a132_3cb406cf3231);
pub(super) const GARGLE: Guid = guid(0xdafd8210_5711_4b91_9fe3_f75b7ae279bf);
pub(super) const ECHO_IID: Guid = guid(0x8bd28edf_50db_4e92_a2bd_445488d1ed42);
pub(super) const EQ_IID: Guid = guid(0xc03ca9fe_fe90_4204_8078_82334cd177da);
pub(super) const GARGLE_IID: Guid = guid(0xd616f352_d622_11ce_aac5_0020af0b99a3);
const NOT_FOUND: u64 = 0x88781161;
const NOT_REGISTERED: u64 = 0x80040154;

pub(super) type Parameters = Rc<Cell<[u32; 5]>>;

pub(super) struct Filter {
    class: Guid,
    kind: Kind,
    params: Parameters,
    state: Arc<Mutex<Processor>>,
}

// Only the filter history crosses the dispatch boundary. COM parameter
// identities remain on the guest side and are sampled once per mix pass.
pub(super) struct Processor {
    params: [u32; 5],
    state: State,
}

enum State {
    Gargle {
        phase: u32,
    },
    Echo {
        delay: Vec<[f32; 2]>,
        cursor: usize,
        offsets: [usize; 2],
    },
    Eq {
        coefficients: [f32; 5],
        history: [[f32; 2]; 2],
    },
}

impl Filter {
    fn new(class: Guid, rate: u32) -> Self {
        let (kind, params, state) = match class {
            GARGLE => (Kind::Gargle, [20, 0, 0, 0, 0], State::Gargle { phase: 0 }),
            ECHO => (
                Kind::Echo,
                [50f32, 50., 500., 500., 0.].map(f32::to_bits),
                State::Echo {
                    delay: vec![[0.; 2]; rate as usize * 2],
                    cursor: 0,
                    offsets: [0; 2],
                },
            ),
            EQ => (
                Kind::Eq,
                [8000f32, 12., 0., 0., 0.].map(f32::to_bits),
                State::Eq {
                    coefficients: [0.; 5],
                    history: [[0.; 2]; 2],
                },
            ),
            _ => unreachable!(),
        };
        Self {
            kind,
            class,
            params: Rc::new(Cell::new(params)),
            state: Arc::new(Mutex::new(Processor { params, state })),
        }
    }

    pub(super) fn processor(&self) -> (Arc<Mutex<Processor>>, [u32; 5]) {
        (self.state.clone(), self.params.get())
    }
    pub fn reset(&mut self) {
        self.state.lock().unwrap().reset()
    }
}

impl Processor {
    pub fn reset(&mut self) {
        match &mut self.state {
            State::Gargle { phase } => *phase = 0,
            State::Echo { delay, cursor, .. } => {
                delay.fill([0.; 2]);
                *cursor = 0;
            }
            State::Eq { history, .. } => *history = [[0.; 2]; 2],
        }
    }

    pub fn prepare(&mut self, rate: u32, params: [u32; 5]) {
        self.params = params;
        let [a, b, c, d, _] = params.map(f32::from_bits);
        match &mut self.state {
            State::Gargle { .. } => (),
            State::Echo { offsets, .. } => {
                *offsets = [c, d].map(|ms| (ms * rate as f32 / 1000.).round() as usize)
            }
            State::Eq { coefficients, .. } => {
                let w = std::f32::consts::TAU * (a / rate as f32).min(0.49);
                let (sin, cos) = w.sin_cos();
                let gain = 10f32.powf(c / 40.);
                let alpha = sin * (std::f32::consts::LN_2 * b / 24.).sinh();
                let scale = 1. / (1. + alpha / gain);
                *coefficients = [
                    1. + alpha * gain,
                    -2. * cos,
                    1. - alpha * gain,
                    2. * cos,
                    alpha / gain - 1.,
                ]
                .map(|v| v * scale);
            }
        }
    }

    pub fn process(&mut self, sample: &mut [f32; 2], rate: u32) {
        let params = self.params;
        match &mut self.state {
            State::Gargle { phase } => {
                let scale = if params[1] == 1 {
                    (*phase < rate / 2) as u8 as f32
                } else {
                    (2. * *phase as f32 / rate as f32 - 1.).abs()
                };
                *phase = (*phase + params[0]) % rate;
                *sample = sample.map(|s| s * scale);
            }
            State::Echo {
                delay,
                cursor,
                offsets,
            } => {
                let wet = f32::from_bits(params[0]) * 0.01;
                let feedback = f32::from_bits(params[1]) * 0.01;
                let mut next = [0.; 2];
                for i in 0..2 {
                    let index = (*cursor + delay.len() - offsets[i]) % delay.len();
                    let echo = delay[index][i ^ params[4] as usize];
                    next[i] = sample[i] + echo * feedback;
                    sample[i] += (echo - sample[i]) * wet;
                }
                delay[*cursor] = next;
                *cursor = (*cursor + 1) % delay.len();
            }
            State::Eq {
                coefficients,
                history,
            } => {
                let [b0, b1, b2, a1, a2] = *coefficients;
                for (x, z) in sample.iter_mut().zip(history) {
                    let out = *x * b0 + z[0];
                    z[0] = *x * b1 + out * a1 + z[1];
                    z[1] = *x * b2 + out * a2;
                    *x = out;
                }
            }
        }
    }
}

pub(super) fn control(
    params: &Parameters,
    kind: Kind,
    img: &mut Image,
    op: &str,
    ptr: u64,
) -> DsResult {
    let n = match kind {
        Kind::Gargle => 2,
        Kind::Echo => 5,
        Kind::Eq => 3,
        _ => return Err(NO_INTERFACE),
    };
    match op {
        "GetAllParameters" => {
            let dst = output(img, ptr, n * 4)?;
            for (i, &value) in params.get()[..n].iter().enumerate() {
                put(dst, i * 4, value)
            }
        }
        "SetAllParameters" => {
            let data = read(img, ptr, n * 4)?;
            let mut raw = [0u32; 5];
            for (i, v) in raw[..n].iter_mut().enumerate() {
                *v = word(data, i * 4)
            }
            let [a, b, c, d, _] = raw.map(f32::from_bits);
            let valid = match kind {
                Kind::Gargle => (1..=1000).contains(&raw[0]) && raw[1] <= 1,
                Kind::Echo => {
                    (0.0..=100.).contains(&a)
                        && (0.0..=100.).contains(&b)
                        && (1.0..=2000.).contains(&c)
                        && (1.0..=2000.).contains(&d)
                        && raw[4] <= 1
                }
                Kind::Eq => {
                    (80.0..=16000.).contains(&a)
                        && (1.0..=36.).contains(&b)
                        && (-15.0..=15.).contains(&c)
                }
                _ => false,
            };
            if !valid {
                return Err(INVALID);
            }
            params.set(raw);
        }
        _ => return Err(UNSUPPORTED),
    }
    Ok(0)
}

fn results(img: &mut Image, out: u64, codes: &[u32]) -> DsResult<()> {
    if out != 0 {
        let data = output(img, out, codes.len() * 4)?;
        for (i, &v) in codes.iter().enumerate() {
            put(data, i * 4, v)
        }
    }
    Ok(())
}

impl Engine {
    pub(super) fn set_fx(
        &mut self,
        img: &mut Image,
        base: u64,
        count: u32,
        ptr: u64,
        out: u64,
    ) -> DsResult {
        if count > 16 || (count == 0) != (ptr == 0) || count == 0 && out != 0 {
            return Err(INVALID);
        }
        if count == 0 {
            self.buffers.get_mut(&base).unwrap().effects.clear();
            return Ok(0);
        }
        let mut classes = Vec::with_capacity(count as usize);
        let mut codes = Vec::with_capacity(count as usize);
        let mut error = None;
        for desc in read(img, ptr, 40 * count as usize)?.as_chunks::<40>().0 {
            let flags = word(desc, 4);
            if word(desc, 0) != 40 || flags > 2 {
                return Err(INVALID);
            }
            let class: Guid = desc[8..24].try_into().unwrap();
            if !matches!(class, ECHO | GARGLE | EQ) {
                error = Some(NOT_REGISTERED);
                codes.push(5);
            } else if flags == 1 {
                error = Some(UNSUPPORTED);
                codes.push(4);
            } else {
                codes.push(2);
            }
            classes.push(class);
        }
        if let Some(err) = error {
            for code in &mut codes {
                if *code == 2 {
                    *code = 0
                }
            }
            results(img, out, &codes)?;
            return Err(err);
        }
        let echoes = self
            .buffers
            .iter()
            .filter(|(p, _)| **p != base)
            .flat_map(|(_, b)| &b.effects)
            .filter(|fx| fx.class == ECHO)
            .count();
        if echoes + classes.iter().filter(|c| **c == ECHO).count() > 8 {
            return Err(NO_MEMORY);
        }
        results(img, out, &codes)?;
        let rate = self.endpoint.unwrap().rate;
        self.buffers.get_mut(&base).unwrap().effects = classes
            .into_iter()
            .map(|id| Filter::new(id, rate))
            .collect();
        Ok(0)
    }

    pub(super) fn get_fx(
        &mut self,
        sys: &mut System,
        img: &mut Image,
        base: u64,
        cpu: &Cpu,
    ) -> DsResult {
        let out = stack(cpu, img, 0)?;
        output(img, out, 8)?;
        let class = iid(img, cpu.gpr[2])?;
        let requested = iid(img, cpu.gpr[9])?;
        let effect = self.buffers[&base]
            .effects
            .iter()
            .filter(|fx| class == ALL || class == fx.class)
            .nth(cpu.gpr[8] as u32 as usize)
            .ok_or(NOT_FOUND)?;
        put64(img, out, 0)?;
        let obj = Identity {
            kind: effect.kind,
            extra: [None; 2],
            refs: [0; 3],
            version8: false,
        };
        obj.interface(requested)?;
        let params = effect.params.clone();
        if let Some((&addr, _)) = self
            .controllers
            .iter()
            .find(|(_, p)| Rc::ptr_eq(p, &params))
        {
            self.objects.get_mut(&addr).unwrap().add(0);
            put64(img, out, addr)?;
        } else {
            let addr = self.object(sys, img, obj, requested, out)?;
            self.controllers.insert(addr, params);
        }
        Ok(0)
    }
}

pub(super) fn acquire(img: &mut Image, count: u32, out: u64, effects: &[Filter]) -> DsResult {
    if count != 0 {
        if count as usize != effects.len() {
            return Err(INVALID);
        }
        results(img, out, &[2; 16][..count as usize])?;
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parametric_eq_gain_at_center_and_square_gargle_period() {
        let eq = Filter::new(EQ, 48000);
        eq.params
            .set([1000f32, 12., 20. * 2f32.log10(), 0., 0.].map(f32::to_bits));
        let (eq, params) = eq.processor();
        let mut eq = eq.lock().unwrap();
        eq.prepare(48000, params);
        let gargle = Filter::new(GARGLE, 48000);
        gargle.params.set([1000, 1, 0, 0, 0]);
        let (gargle, params) = gargle.processor();
        let mut gargle = gargle.lock().unwrap();
        gargle.prepare(48000, params);
        for i in 0..2400 {
            let x = (std::f32::consts::TAU * (i % 48) as f32 / 48.).sin() * 0.25;
            let mut stereo = [x, -x];
            eq.process(&mut stereo, 48000);
            if i >= 2000 {
                assert!((stereo[0] - 2. * x).abs() < 0.0001);
                assert!((stereo[1] + 2. * x).abs() < 0.0001);
            }
            let mut constant = [0.5, -0.5];
            gargle.process(&mut constant, 48000);
            assert_eq!(constant, if i % 48 < 24 { [0.5, -0.5] } else { [0.; 2] });
        }
    }
}
