use super::mixer::Source;
use super::{INVALID, Image, Result, State, dword, qword, read};

#[derive(PartialEq, Copy, Clone)]
pub(super) enum Kind {
    Source,
    Submix(u32),
    Master,
}

pub(super) type Levels = [f32; 8];
pub(super) type Matrix = [[f32; 2]; 8];

pub(super) struct Voice {
    pub owner: u64,
    pub kind: Kind,
    pub channels: usize,
    pub rate: u32,
    pub flags: u32,
    pub volume: f32,
    pub levels: Levels,
    pub dest: u64,
    pub matrix: Matrix,
}

pub(super) enum Change {
    Running(bool),
    ExitLoop,
    Ratio(f32),
    Volume(f32),
    Channels(Levels),
    Matrix(u64, Matrix),
}

impl Change {
    pub fn apply(self, voice: &mut Voice, source: Option<&mut Source>) {
        match self {
            Self::Volume(v) => voice.volume = v,
            Self::Channels(v) => voice.levels = v,
            Self::Matrix(dst, v) => {
                if voice.dest == dst {
                    voice.matrix = v;
                }
            }
            Self::Running(on) => source.unwrap().started = on,
            Self::ExitLoop => source.unwrap().exit_loop(),
            Self::Ratio(v) => source.unwrap().ratio = v,
        }
    }
}

fn default_matrix(src: usize, dst: usize) -> Matrix {
    let mut m = [[0.; 2]; 8];
    if src == 1 {
        m[0] = [1., 1.];
    } else {
        m[0][0] = 1.;
        m[1][1] = 1.;
        let surround = std::f32::consts::FRAC_1_SQRT_2;
        if src != 4 {
            m[2] = [surround; 2];
        }
        let first = match src {
            4 => 2,
            5 => 3,
            _ => 4,
        };
        for (i, row) in m.iter_mut().enumerate().skip(first) {
            row[(i - first) % 2] = surround;
        }
    }
    if dst == 1 {
        for row in &mut m[..src] {
            *row = [(row[0] + row[1]) * 0.5, 0.];
        }
    }
    m
}

impl Voice {
    pub fn new(owner: u64, kind: Kind, channels: usize, rate: u32, flags: u32) -> Self {
        Self {
            owner,
            kind,
            channels,
            rate,
            flags,
            volume: 1.,
            levels: [1.; 8],
            dest: 0,
            matrix: [[0.; 2]; 8],
        }
    }

    pub fn route(&self, state: &State, img: &Image, sends: u64) -> Result<(u64, Matrix)> {
        if self.kind == Kind::Master {
            return Err(INVALID);
        }
        let dest = if sends == 0 {
            state.engines[&self.owner].master
        } else {
            let list = read(img, sends, 12)?;
            match dword(list, 0) {
                0 if qword(list, 4) == 0 => {
                    return Ok((0, [[0.; 2]; 8]));
                }
                1 => {
                    let send = read(img, qword(list, 4), 12)?;
                    if dword(send, 0) != 0 {
                        return Err(INVALID);
                    }
                    qword(send, 4)
                }
                _ => return Err(INVALID),
            }
        };
        let bus = state.voices.get(&dest).ok_or(INVALID)?;
        if bus.owner != self.owner
            || bus.kind == Kind::Source
            || matches!((self.kind,bus.kind), (Kind::Submix(a),Kind::Submix(b)) if a>=b)
            || self.flags & 4 != 0 && self.rate != bus.rate
        {
            return Err(INVALID);
        }
        Ok((dest, default_matrix(self.channels, bus.channels)))
    }

    // A single linear send per voice lets us fold the entire path into two gains per input.
    pub fn gains(&self, voices: &std::collections::BTreeMap<u64, Voice>) -> Matrix {
        let mut m = self.matrix;
        for (row, level) in m[..self.channels].iter_mut().zip(self.levels) {
            row[0] *= self.volume * level;
            row[1] *= self.volume * level;
        }
        let mut dest = self.dest;
        while let Some(bus) = voices.get(&dest) {
            let gain = [bus.volume * bus.levels[0], bus.volume * bus.levels[1]];
            for row in &mut m[..self.channels] {
                let l = row[0] * gain[0];
                let r = row[1] * gain[1];
                *row = if bus.kind == Kind::Master {
                    if bus.channels == 1 { [l, l] } else { [l, r] }
                } else {
                    [
                        l * bus.matrix[0][0] + r * bus.matrix[1][0],
                        l * bus.matrix[0][1] + r * bus.matrix[1][1],
                    ]
                };
            }
            if bus.kind == Kind::Master {
                return m;
            }
            dest = bus.dest;
        }
        [[0.; 2]; 8]
    }
}
