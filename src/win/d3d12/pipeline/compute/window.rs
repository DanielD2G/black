use super::*;

impl Dispatch {
    pub(in crate::win::d3d12::pipeline) fn check_window(
        &self,
        roots: &roots::Roots,
        image: &dyn Guest,
        uploads: &Uploads,
    ) -> Result<()> {
        let shader = &self.kernel.shader;
        let Some(offsets) = shader.window else {
            return Ok(());
        };
        let mut bytes = None;
        let mut base = None;
        self.tables.resolve_uploads(roots, image, uploads, |i, s| {
            match (i, s) {
                (0, roots::Sample::Raw(view)) => {
                    bytes = Some(sampling::raw_data(
                        image,
                        uploads,
                        view,
                        &shader.bindings[0],
                    )?)
                }
                (1, roots::Sample::Constants(values)) => base = values.first().copied(),
                (1, roots::Sample::Buffer { address, size }) => {
                    let data = sampling::constant_data(image, uploads, address, size, 16)?;
                    base = Some(u32::from_le_bytes(data[..4].try_into().unwrap()));
                }
                _ => (),
            }
            Ok(())
        })?;
        check_window(
            offsets,
            shader.threads,
            self.groups,
            bytes.ok_or("missing window upload")?,
            base.ok_or("missing window constant")?,
        )
    }
}

pub(in crate::win::d3d12::pipeline) fn check_window(
    offsets: [u32; 2],
    threads: [u32; 3],
    groups: [u32; 3],
    raw: &[u8],
    base: u32,
) -> Result<()> {
    if !base.is_multiple_of(4) || threads[2] != 1 || groups[2] != 1 {
        return Err("invalid D3D12 window base or depth".into());
    }
    let read = |delta| -> Result<[f32; 2]> {
        let pos = base
            .checked_add(delta)
            .filter(|p| p.is_multiple_of(4) && *p <= u32::MAX - 7)
            .ok_or("invalid D3D12 window offset")? as usize;
        let data = raw.get(pos..pos + 8).ok_or("short D3D12 window upload")?;
        Ok(std::array::from_fn(|i| {
            f32::from_le_bytes(data[i * 4..i * 4 + 4].try_into().unwrap())
        }))
    };
    let extent = read(offsets[0])?;
    let step = read(offsets[1])?;
    let mut samples = 1u64;
    for axis in 0..2 {
        let n = extent[axis];
        let scale = step[axis];
        if !n.is_finite()
            || !scale.is_finite()
            || !(1.0..=16384.0).contains(&n)
            || !scale.is_normal()
            || !(0.0..=1.0).contains(&scale)
            || f64::from(n) * f64::from(scale) > 12.0
        {
            return Err("unsupported D3D12 window extent or step".into());
        }
        // Saturation is nonexpansive. Two rounded products in [0,16384] add
        // less than one texel of error. Floor, ceil and inclusion add at most three.
        let width = (f64::from(n) * f64::from(scale)).ceil() as u64 + 4;
        for factor in [u64::from(threads[axis]), u64::from(groups[axis]), width] {
            samples = samples
                .checked_mul(factor)
                .filter(|&v| v <= 1 << 26)
                .ok_or("D3D12 window exceeds dispatch budget")?;
        }
    }
    Ok(())
}

#[test]
fn window_guards_resolved_bytes_and_work_before_dispatch() {
    let check = |n: f32, s: f32, g: [u32; 3], off: u32, len: usize| {
        let mut raw = [0; 32];
        for (i, v) in [n, 1024., s, 1. / 1024.].into_iter().enumerate() {
            raw[12 + 4 * i..16 + 4 * i].copy_from_slice(&v.to_le_bytes());
        }
        check_window([4, 12], [8, 8, 1], g, &raw[..len], off)
    };
    let g = [30, 17, 1];
    for (n, s) in [(12., 1.), (16384., 1. / 16384.), (1920., 1. / 240.)] {
        assert!(check(n, s, g, 8, 28).is_ok());
    }
    for (n, s) in [
        (0., 1.),
        (-1., 1.),
        (16385., 0.0001),
        (12.01, 1.),
        (1., 0.),
        (1., -1.),
        (1., f32::NAN),
        (f32::INFINITY, 1.),
        (1., f32::from_bits(1)),
    ] {
        assert!(check(n, s, g, 8, 28).is_err());
    }
    for (groups, off, len) in [
        (g, 8, 27),
        (g, 9, 32),
        (g, u32::MAX - 3, 32),
        ([1, 1, 2], 8, 28),
        ([1024, 1024, 1], 8, 28),
    ] {
        assert!(check(12., 1., groups, off, len).is_err());
    }
}
