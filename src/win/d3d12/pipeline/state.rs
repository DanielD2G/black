// Only scalar state, never guest pointers, shader bytecode, padding or cache contents.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct State(pub [u32; 45]);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Stencil {
    pub ops: u32,
    pub masks: u32,
}

impl Stencil {
    pub fn valid(self) -> bool {
        self.ops >> 24 == 1 && self.masks <= 0xffff
    }

    pub fn writes(self) -> bool {
        self.ops & 0x1ff1ff != 0 && self.masks & 0xff00 != 0
    }

    pub fn dynamic(self, reference: u8) -> u32 {
        self.masks | (u32::from(reference) << 16)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Bias {
    pub constant: i32,
    pub slope: u32,
}

impl Bias {
    pub fn valid(self) -> bool {
        f32::from_bits(self.slope).is_finite()
    }
}

pub struct Fixed {
    pub bias: Bias,
    pub samples: u32,
    pub format: u32,
    pub cull: u32,
    pub lines: bool,
    pub patches: bool,
    pub depth_clamp: bool,
    pub ccw: u32,
    pub color: u32,
    pub depth: u32,
    pub stencil: Stencil,
}

fn encode_blend([src, dst, op, src_alpha, dst_alpha, alpha_op]: [u32; 6]) -> Option<u32> {
    if ![src, dst].iter().all(|x| matches!(x, 1..=11 | 14 | 15))
        || ![src_alpha, dst_alpha]
            .iter()
            .all(|x| matches!(x, 1 | 2 | 5..=8 | 11 | 14 | 15))
        || ![op, alpha_op].iter().all(|x| (1..=5).contains(x))
    {
        return None;
    }
    Some(src << 4 | dst << 8 | op << 12 | src_alpha << 16 | dst_alpha << 20 | alpha_op << 24)
}

#[cfg(any(test, all(feature = "lab", feature = "apk")))]
pub fn valid_color(color: u32) -> bool {
    color <= 15
        || encode_blend(std::array::from_fn(|i| (color >> (4 * (i + 1))) & 15)) == Some(color & !15)
}

pub type Color = (u32, [u32; 10]);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Colors {
    pub count: u32,
    pub formats: [u32; 8],
    pub writes: [u32; 8],
    pub depth: u32,
}

pub fn color_format(format: u32) -> bool {
    matches!(
        format,
        2 | 10 | 11 | 16 | 24 | 26 | 28 | 34 | 35 | 41 | 49 | 54 | 56 | 61 | 87
    )
}

impl State {
    pub fn no_color(&self) -> bool {
        self.0[34] == 0
    }

    pub fn depth_format(&self) -> u32 {
        self.0[36]
    }

    pub fn read(bytes: &[u8]) -> Self {
        let word = |p: usize| u32::from_le_bytes(bytes[p..p + 4].try_into().unwrap());
        let present = |p: usize| u32::from(word(p) | word(p + 4) != 0);
        let mut data = [0; 45];
        data[..6].copy_from_slice(&[
            present(48),
            present(64),
            present(80),
            word(96),
            word(112),
            present(640),
        ]);
        for (i, p) in [
            120, 124, 128, 132, 136, 140, 144, 148, 152, 156, 160, 164, 448, 452, 456, 460, 464,
            468, 472, 476, 480, 484, 488, 492, 496, 508, 568, 572, 576, 580, 612, 616, 620, 624,
        ]
        .into_iter()
        .enumerate()
        {
            data[6 + i] = word(p);
        }
        data[17] &= 0xff;
        data[40] = word(648);
        if data[30] != 0 {
            data[41] = word(500);
            data[42] = word(504);
        }
        if data[31] != 0 {
            data[43] = 1 << 24;
            data[44] = word(512) & 0xffff;
            for i in 0..8 {
                let op = word(516 + 4 * i);
                if !(1..=8).contains(&op) {
                    data[43] = u32::MAX;
                    break;
                }
                data[43] |= (op - 1) << (3 * i);
            }
        }
        if data[8] == 0 {
            data[10..16].fill(0);
        }
        if data[9] == 0 {
            data[16] = 0;
        }
        if data[34] == 0 {
            data[35] = 0;
        }
        Self(data)
    }

    pub fn validate(self) -> Result<Fixed, Vec<(&'static str, u32)>> {
        let [
            ds,
            hs,
            gs,
            so,
            strides,
            cached,
            coverage,
            independent,
            blend,
            logic,
            _,
            _,
            _,
            _,
            _,
            _,
            _,
            write_mask,
            samples,
            fill,
            cull,
            ccw,
            bias,
            clamp,
            slope,
            clip,
            ms,
            aa,
            forced,
            conservative,
            depth,
            stencil,
            strip,
            topology,
            targets,
            format,
            depth_format,
            count,
            quality,
            node,
            flags,
            depth_write,
            depth_func,
            ops,
            masks,
        ] = self.0;
        let mut errors = Vec::new();
        macro_rules! check {
            ($field:ident, $ok:expr) => {
                if !($ok) {
                    errors.push((stringify!($field), $field));
                }
            };
        }
        let patches = topology == 4 && hs == 1 && ds == 1;
        check!(hs, hs == 0 || patches);
        check!(ds, ds == 0 || patches);
        check!(gs, gs <= 1);
        check!(so, so == 0);
        check!(strides, strides == 0);
        check!(cached, cached == 0);
        check!(coverage, coverage == 0);
        check!(independent, independent <= 1);
        let factors = if blend == 0 {
            Some(0)
        } else {
            encode_blend(self.0[10..16].try_into().unwrap())
        };
        check!(blend, blend <= 1 && factors.is_some());
        check!(logic, logic == 0);
        check!(write_mask, write_mask <= 15);
        check!(
            samples,
            match count {
                4 => samples & 15 == 15,
                _ => samples & 1 != 0,
            }
        );
        check!(fill, fill == 3);
        check!(cull, (1..=3).contains(&cull));
        check!(ccw, ccw <= 1);
        let depth_only = self.no_color()
            && topology == 3
            && depth_format == 40
            && depth == 1
            && depth_write == 1
            && count == 1
            && write_mask == 0
            && blend == 0;
        let offset = Bias {
            constant: bias as i32,
            slope,
        };
        check!(bias, bias == 0 || depth_only);
        check!(clamp, clamp == 0);
        check!(slope, slope == 0 || (depth_only && offset.valid()));
        check!(clip, clip <= 1);
        // At feature level 11, MultisampleEnable only selects a line rasterization mode.
        let lines = topology == 2;
        check!(ms, ms == 0 || (!lines && ms == 1));
        check!(aa, aa == 0);
        check!(forced, forced == 0);
        check!(conservative, conservative == 0);
        let has_depth = matches!(depth_format, 20 | 40 | 45 | 55);
        check!(depth, depth == 0 || (depth == 1 && has_depth));
        if depth == 1 && has_depth {
            check!(depth_write, depth_write <= 1);
            check!(depth_func, (1..=8).contains(&depth_func));
        }
        let ds = Stencil { ops, masks };
        check!(
            stencil,
            (stencil == 0 && ds == Stencil::default())
                || (stencil == 1 && matches!(depth_format, 20 | 45) && count == 1 && ds.valid())
        );
        check!(strip, strip == 0);
        check!(topology, lines || topology == 3 || patches);
        // A pixel shader may write exclusively to UAVs. RTV0's write mask
        // is inactive in that case, including its default value of 0xf.
        let no_attachments = self.no_color() && depth_format == 0 && depth == 0 && stencil == 0;
        check!(targets, targets == 1 || depth_only || no_attachments);
        check!(
            format,
            if depth_only || no_attachments {
                format == 0
            } else {
                color_format(format)
            }
        );
        check!(depth_format, depth_format == 0 || has_depth);
        check!(count, count == 1 || (!lines && count == 4));
        check!(quality, quality == 0);
        check!(node, node <= 1);
        check!(flags, flags == 0);
        if errors.is_empty() {
            Ok(Fixed {
                samples: count,
                bias: offset,
                lines,
                patches,
                depth_clamp: clip == 0,
                format,
                cull,
                ccw,
                color: if self.no_color() {
                    0
                } else {
                    write_mask | factors.unwrap()
                },
                stencil: ds,
                depth: if depth != 0 {
                    1 + depth_func + 16 * depth_write
                } else {
                    u32::from(has_depth)
                },
            })
        } else {
            Err(errors)
        }
    }

    pub fn validate_colors(
        self,
        colors: &[Color],
    ) -> Result<(Fixed, Colors), Vec<(&'static str, u32)>> {
        if colors.is_empty() {
            return self.validate().map(|fixed| (fixed, Colors::default()));
        }
        let mut single = self;
        if !(2..=8).contains(&colors.len()) || colors.len() as u32 != self.0[34] {
            return Err(vec![("targets", self.0[34])]);
        }
        single.0[34] = 1;
        let fixed = single.validate()?;
        if fixed.samples != 1 {
            return Err(vec![("samples", fixed.samples)]);
        }
        let mut mrt = Colors {
            count: self.0[34],
            depth: self.depth_format(),
            ..Default::default()
        };
        for (i, &(format, blend)) in colors.iter().enumerate() {
            if !color_format(format) {
                return Err(vec![("format", format)]);
            }
            let factors = match blend[0] {
                0 => Some(0),
                1 => encode_blend(blend[2..8].try_into().unwrap()),
                _ => None,
            };
            if blend[1] != 0 || blend[9] > 15 || factors.is_none() {
                return Err(vec![("blend_target", i as u32)]);
            }
            mrt.formats[i] = format;
            mrt.writes[i] = if blend[9] == 0 {
                0
            } else {
                factors.unwrap() | blend[9]
            };
        }
        Ok((fixed, mrt))
    }

    pub fn colors(&self, desc: &[u8]) -> Vec<Color> {
        let count = self.0[34] as usize;
        if !(2..=8).contains(&count) {
            return Vec::new();
        }
        let word = |p: usize| u32::from_le_bytes(desc[p..p + 4].try_into().unwrap());
        let mut fields: [u32; 10] = self.0[8..18].try_into().unwrap();
        let mut colors = Vec::with_capacity(count);
        for i in 0..count {
            if i != 0 && self.0[7] == 1 {
                let base = 128 + 40 * i;
                fields = std::array::from_fn(|j| word(base + 4 * j));
                if fields[0] == 0 {
                    fields[2..8].fill(0);
                }
                if fields[1] == 0 {
                    fields[8] = 0;
                }
                fields[9] &= 0xff;
            }
            colors.push((word(580 + 4 * i), fields));
        }
        colors
    }

    #[cold]
    pub fn record(&self, desc: &[u8]) -> String {
        use std::fmt::Write;
        let count = self.0[34] as usize;
        let mrt = (2..=8).contains(&count);
        let mut text = String::from(if mrt { "pso12-v4" } else { "pso12-v3" });
        for word in self.0 {
            write!(&mut text, " {word:x}").unwrap();
        }
        if !mrt {
            return text;
        }
        // v4 appends each active DXGI format and, for independent blending, the same
        // ten scalar fields as RTV0. Unused factors and write-mask padding are undefined.
        for (format, fields) in self.colors(desc).into_iter().skip(1) {
            write!(&mut text, " {format:x}").unwrap();
            if self.0[7] == 1 {
                for field in fields {
                    write!(&mut text, " {field:x}").unwrap();
                }
            }
        }
        text
    }
}

#[test]
fn graphics_replay_ignores_addresses_and_reports_independent_failures() {
    let mut bytes = [0u8; 656];
    let set = |b: &mut [u8], p: usize, v: u32| b[p..p + 4].copy_from_slice(&v.to_le_bytes());
    for (p, v) in [
        (164, 15),
        (448, u32::MAX),
        (452, 3),
        (456, 1),
        (476, 1),
        (572, 3),
        (576, 1),
        (580, 28),
        (616, 1),
    ] {
        set(&mut bytes, p, v);
    }
    let baseline = State::read(&bytes);
    let fixed = baseline.validate().unwrap();
    assert_eq!(
        (fixed.color, fixed.cull, fixed.ccw, fixed.format),
        (15, 1, 0, 28)
    );
    set(&mut bytes, 480, 1);
    assert_eq!(State::read(&bytes).validate().unwrap().color, fixed.color);
    set(&mut bytes, 616, 4);
    assert_eq!(State::read(&bytes).validate().unwrap().samples, 4);
    for format in [10, 24, 26, 28, 34, 49, 54, 56, 61, 87] {
        for depth in [0, 20, 40] {
            set(&mut bytes, 580, format);
            set(&mut bytes, 612, depth);
            let state = State::read(&bytes);
            let fixed = state.validate().unwrap();
            assert_eq!(
                (fixed.format, fixed.samples, state.depth_format()),
                (format, 4, depth)
            );
        }
    }
    set(&mut bytes, 612, 0);
    set(&mut bytes, 580, 9);
    assert!(State::read(&bytes).validate().is_err());
    set(&mut bytes, 580, 28);
    set(&mut bytes, 448, 1);
    assert_eq!(
        State::read(&bytes).validate().err().unwrap(),
        vec![("samples", 1)]
    );
    set(&mut bytes, 448, u32::MAX);
    set(&mut bytes, 616, 3);
    assert_eq!(
        State::read(&bytes).validate().err().unwrap(),
        vec![("count", 3)]
    );
    set(&mut bytes, 616, 1);
    set(&mut bytes, 480, 2);
    assert_eq!(
        State::read(&bytes).validate().err().unwrap(),
        vec![("ms", 2)]
    );
    set(&mut bytes, 480, 0);
    for format in [10, 24, 26, 34, 49, 54, 56, 61] {
        set(&mut bytes, 580, format);
        assert_eq!(State::read(&bytes).validate().unwrap().format, format);
    }
    set(&mut bytes, 580, 9);
    assert!(State::read(&bytes).validate().is_err());
    set(&mut bytes, 580, 28);
    set(&mut bytes, 124, 1);
    assert_eq!(State::read(&bytes).validate().unwrap().color, fixed.color);
    set(&mut bytes, 576, 2);
    assert_eq!(
        State::read(&bytes).validate().err().unwrap(),
        vec![("targets", 2)]
    );
    set(&mut bytes, 576, 1);
    set(&mut bytes, 124, 2);
    assert_eq!(
        State::read(&bytes).validate().err().unwrap(),
        vec![("independent", 2)]
    );
    set(&mut bytes, 124, 0);
    for p in [0, 8, 24, 40, 56, 72, 88, 104, 136, 552, 584, 632] {
        set(&mut bytes, p, 0x11223344);
    }
    bytes[165..168].fill(0xff);
    assert_eq!(baseline, State::read(&bytes));
    set(&mut bytes, 452, 2);
    set(&mut bytes, 496, 1);
    set(&mut bytes, 616, 3);
    let state = State::read(&bytes);
    assert_eq!(
        state.validate().err().unwrap(),
        vec![("fill", 2), ("depth", 1), ("count", 3)]
    );
    assert!(!state.record(&bytes).contains("11223344"));
}

#[test]
fn mrt_record_ignores_inactive_slots_padding_and_disabled_blend_fields() {
    let mut desc = [0; 656];
    desc[576] = 2;
    desc[580] = 28;
    desc[584] = 49;
    let record = |bytes: &[u8]| State::read(bytes).record(bytes);
    let shared = record(&desc);
    assert!(shared.starts_with("pso12-v4 "));
    assert_eq!(shared.split_whitespace().count(), 47);
    assert!(shared.ends_with(" 31"));
    desc[168..448].fill(0xaa);
    desc[588..612].fill(0xbb);
    assert_eq!(record(&desc), shared);
    desc[124] = 1;
    desc[168..176].fill(0);
    desc[204] = 3;
    let independent = record(&desc);
    assert!(independent.ends_with(" 31 0 0 0 0 0 0 0 0 0 3"));
    desc[176..204].fill(0x33);
    desc[205..208].fill(0x44);
    assert_eq!(record(&desc), independent);
    desc[576] = 9;
    assert!(record(&desc).starts_with("pso12-v3 "));
}

#[test]
fn multiple_colors_require_complete_formats_and_supported_masks() {
    let mut desc = [0u8; 656];
    for (offset, value) in [
        (164, 7),
        (448, 1),
        (452, 3),
        (456, 1),
        (476, 1),
        (572, 3),
        (576, 4),
        (580, 24),
        (584, 11),
        (588, 28),
        (592, 49),
        (612, 20),
        (616, 1),
    ] {
        desc[offset] = value;
    }
    let parse = |desc: &[u8]| {
        let state = State::read(desc);
        state
            .validate_colors(&state.colors(desc))
            .map(|(_, colors)| colors)
    };
    desc[168..448].fill(0xff);
    let shared = parse(&desc).unwrap();
    assert_eq!(shared.writes, [7, 7, 7, 7, 0, 0, 0, 0]);
    assert_eq!(shared.formats, [24, 11, 28, 49, 0, 0, 0, 0]);
    desc[124] = 1;
    for i in 1..4 {
        desc[128 + 40 * i..136 + 40 * i].fill(0);
        desc[164 + 40 * i] = 1 << i;
    }
    assert_eq!(parse(&desc).unwrap().writes, [7, 2, 4, 8, 0, 0, 0, 0]);
    for (offset, value) in [
        (576, 9),
        (616, 4),
        (584, 36),
        (592, 0),
        (168, 1),
        (212, 1),
        (284, 16),
    ] {
        let mut invalid = desc;
        invalid[offset] = value;
        assert!(parse(&invalid).is_err());
    }
    let state = State::read(&desc);
    assert!(state.validate_colors(&[]).is_err());
    assert!(state.validate_colors(&state.colors(&desc)[..3]).is_err());
}

#[test]
fn validates_shared_and_independent_blend_operations() {
    let mut bytes = [0u8; 656];
    for (k, v) in [
        (128, 1),
        (136, 5),
        (140, 6),
        (144, 1),
        (148, 5),
        (152, 6),
        (156, 1),
        (164, 3),
        (448, 1),
        (452, 3),
        (456, 1),
        (476, 1),
        (572, 3),
        (576, 2),
        (580, 49),
        (584, 10),
        (616, 1),
    ] {
        bytes[k] = v;
    }
    let validate = |d: &[u8]| {
        let s = State::read(d);
        s.validate_colors(&s.colors(d)).map(|(_, c)| c.writes)
    };
    let first = 0x1651653;
    assert_eq!(validate(&bytes).unwrap()[..2], [first, first]);
    bytes[124] = 1;
    for (k, v) in [
        (168, 1),
        (176, 2),
        (180, 2),
        (184, 5),
        (188, 2),
        (192, 2),
        (196, 5),
        (204, 7),
    ] {
        bytes[k] = v;
    }
    assert_eq!(validate(&bytes).unwrap()[..2], [first, 0x5225227]);
    for (k, v) in [
        (168, 2),
        (172, 1),
        (176, 16),
        (180, 0),
        (184, 6),
        (188, 3),
        (192, 4),
        (196, 0),
    ] {
        let mut d = bytes;
        d[k] = v;
        assert!(validate(&d).is_err());
    }
    bytes[204] = 0;
    assert_eq!(validate(&bytes).unwrap()[1], 0);
}

#[test]
fn depth_only_needs_a_writable_d32_target_and_finite_bias() {
    let mut desc = [0u8; 656];
    for (p, value) in [
        (448, 1u32),
        (452, 3),
        (456, 1),
        (476, 1),
        (496, 1),
        (500, 1),
        (504, 8),
        (572, 3),
        (612, 40),
        (616, 1),
    ] {
        desc[p..p + 4].copy_from_slice(&value.to_le_bytes());
    }
    let mut draw = State::read(&desc);
    let fixed = draw.validate().unwrap();
    assert_eq!(
        (fixed.format, fixed.depth, fixed.bias),
        (0, 25, Bias::default())
    );
    assert!(!fixed.depth_clamp);
    draw.0[25] = 0;
    assert!(draw.validate().unwrap().depth_clamp);
    draw.0[22] = (-1000i32) as u32;
    draw.0[24] = (-6.25f32).to_bits();
    draw.0[42] = 7;
    let fixed = draw.validate().unwrap();
    assert_eq!(fixed.depth, 24);
    assert_eq!(fixed.bias.constant, -1000);
    assert_eq!(f32::from_bits(fixed.bias.slope), -6.25);
    for (slot, value) in [
        (17, 1),
        (23, 1),
        (24, f32::NAN.to_bits()),
        (24, f32::INFINITY.to_bits()),
        (25, 2),
        (30, 0),
        (33, 2),
        (34, 1),
        (35, 28),
        (36, 0),
        (36, 20),
        (37, 4),
        (41, 0),
    ] {
        let mut invalid = draw;
        invalid.0[slot] = value;
        assert!(invalid.validate().is_err());
    }
    draw.0[34] = 1;
    draw.0[35] = 28;
    assert!(draw.validate().is_err());
}

#[test]
fn lines_accept_only_single_sample_aliased_rasterization() {
    let mut desc = [0u8; 656];
    for (offset, value) in [
        (448, 15),
        (452, 3),
        (456, 3),
        (476, 1),
        (572, 2),
        (576, 1),
        (580, 28),
        (616, 1),
    ] {
        desc[offset] = value;
    }
    let lines = State::read(&desc);
    assert!(lines.validate().unwrap().lines);
    for (offset, value, reason) in [
        (480, 1, "ms"),
        (484, 1, "aa"),
        (616, 4, "count"),
        (572, 1, "topology"),
        (572, 4, "topology"),
    ] {
        let mut invalid = desc;
        invalid[offset] = value;
        assert_eq!(
            State::read(&invalid).validate().err().unwrap(),
            [(reason, u32::from(value))]
        );
    }
    desc[572] = 3;
    let triangles = State::read(&desc);
    assert!(!triangles.validate().unwrap().lines);
    assert_ne!(triangles, lines);
    desc[48] = 1;
    desc[64] = 1;
    assert!(State::read(&desc).validate().is_err());
    desc[572] = 4;
    let fixed = State::read(&desc).validate().unwrap();
    assert!(fixed.patches && !fixed.lines);
    for offset in [48, 64] {
        let mut missing = desc;
        missing[offset] = 0;
        assert!(State::read(&missing).validate().is_err());
    }
}

#[test]
fn blend_factors_fit_the_color_word_and_reject_malformed_packets() {
    let blend = encode_blend([5, 6, 1, 1, 2, 1]).unwrap();
    assert_eq!(blend, 0x1211650);
    for mask in 0..=15 {
        assert!(valid_color(mask));
        assert!(valid_color(blend | mask));
    }
    assert!(!valid_color(1 << 8));
    assert!(!valid_color(blend | 1 << 29));
    let dynamic = encode_blend([14, 15, 1, 1, 2, 1]).unwrap();
    assert_eq!(dynamic, 0x1211fe0);
    assert!(valid_color(dynamic | 15));
    assert!(encode_blend([12, 13, 1, 1, 2, 1]).is_none());
    assert!(encode_blend([1, 2, 1, 3, 4, 1]).is_none());
}

#[test]
fn depth_format_mask_and_comparison_are_part_of_the_pipeline_key() {
    let mut desc = [0u8; 656];
    for (offset, value) in [
        (448, 1u32),
        (452, 3),
        (456, 1),
        (476, 1),
        (572, 3),
        (576, 1),
        (580, 87),
        (612, 40),
        (616, 1),
    ] {
        desc[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    desc[500..508].fill(255);
    let off = State::read(&desc);
    assert_eq!(off.validate().unwrap().depth, 1);
    assert_eq!(&off.0[41..43], &[0, 0]);
    desc[496] = 1;
    assert!(State::read(&desc).validate().is_err());
    for write in [0u32, 1] {
        for compare in 1u32..=8 {
            desc[500..504].copy_from_slice(&write.to_le_bytes());
            desc[504..508].copy_from_slice(&compare.to_le_bytes());
            let state = State::read(&desc);
            assert_eq!(state.validate().unwrap().depth, 1 + compare + 16 * write);
            assert_eq!(state.record(&desc).split_whitespace().count(), 46);
        }
    }
    for format in [20u8, 45, 55] {
        desc[612] = format;
        let ds = State::read(&desc);
        assert_eq!(
            (ds.depth_format(), ds.validate().unwrap().depth),
            (u32::from(format), 25)
        );
    }
    for (field, value) in [(41, 2), (42, 0), (42, 9), (36, 19), (31, 1)] {
        let mut state = State::read(&desc);
        state.0[field] = value;
        assert!(state.validate().is_err());
    }
}

#[test]
fn stencil_uses_both_faces_but_ignores_padding_and_disabled_fields() {
    let mut desc = [0u8; 656];
    for (offset, value) in [
        (448, 1),
        (452, 3),
        (456, 1),
        (476, 1),
        (572, 3),
        (576, 1),
        (580, 28),
        (612, 20),
        (616, 1),
    ] {
        desc[offset] = value;
    }
    let off = State::read(&desc);
    desc[512..548].fill(255);
    assert_eq!(State::read(&desc), off);
    desc[508] = 1;
    assert!(State::read(&desc).validate().is_err());
    for (i, op) in [1u32, 1, 1, 8, 2, 3, 4, 5].into_iter().enumerate() {
        desc[516 + i * 4..520 + i * 4].copy_from_slice(&op.to_le_bytes());
    }
    desc[512] = 0x0f;
    desc[513] = 0xf0;
    let valid = State::read(&desc);
    let stencil = valid.validate().unwrap().stencil;
    assert_eq!(
        stencil.ops,
        1 << 24 | (1 | 2 << 3 | 3 << 6 | 4 << 9) << 12 | 7 << 9
    );
    assert_eq!(stencil.dynamic(0xab), 0xabf00f);
    assert!(stencil.writes());
    desc[514..516].fill(0);
    assert_eq!(State::read(&desc), valid);
    desc[513] = 0;
    assert!(!State::read(&desc).validate().unwrap().stencil.writes());
    for (index, value) in [(31, 2), (36, 40), (37, 4), (43, 0), (44, 65536)] {
        let mut state = valid;
        state.0[index] = value;
        assert!(state.validate().is_err());
    }
}

#[test]
fn attachmentless_pixel_pass_ignores_rtv_mask_without_enabling_depth() {
    let mut desc = [0; 656];
    for (offset, v) in [
        (164, 15),
        (448, 1),
        (452, 3),
        (456, 3),
        (476, 1),
        (572, 3),
        (616, 1),
    ] {
        desc[offset] = v;
    }
    let state = State::read(&desc).validate().unwrap();
    assert_eq!((state.color, state.format, state.depth), (0, 0, 0));
    desc[496] = 1;
    assert!(State::read(&desc).validate().is_err());
}
