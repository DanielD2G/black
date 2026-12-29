use super::*;
use crate::hash::Numbers;
use std::collections::HashMap;

const DEPTH: usize = 0;
const RASTER: usize = 1;
const IIDS: [u128; 2] = [
    0xf1fdcbb24bf6a29a4e1c8d8f03823efb,
    0xe76e0b2004fc06b54d8fab1a9bb4ab81,
];
const MAX_RECTS: usize = 16;
type Setting<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
enum Desc {
    Depth([u32; 13]),
    Raster([u32; 10]),
}

impl Desc {
    fn depth(mut d: [u32; 13]) -> Option<Self> {
        d[0] = u32::from(d[0] != 0);
        d[3] = u32::from(d[3] != 0);
        if d[0] == 0 {
            d[1] = 1;
            d[2] = 2;
        } else if d[1] > 1 || !(1..=8).contains(&d[2]) {
            return None;
        }
        if d[3] == 0 {
            d[4..].copy_from_slice(&[0xffff, 1, 1, 1, 8, 1, 1, 1, 8]);
        } else {
            // Two byte masks precede the padding before FrontFace.
            d[4] &= 0xffff;
            if d[5..].iter().any(|v| !(1..=8).contains(v)) {
                return None;
            }
        }
        Some(Self::Depth(d))
    }

    fn raster(mut d: [u32; 10]) -> Option<Self> {
        if !matches!(d[0], 2 | 3) || !(1..=3).contains(&d[1]) {
            return None;
        }
        for bits in &mut d[4..6] {
            let value = f32::from_bits(*bits);
            if !value.is_finite() {
                return None;
            }
            if value == 0.0 {
                *bits = 0;
            }
        }
        for i in [2, 6, 7, 8, 9] {
            d[i] = u32::from(d[i] != 0);
        }
        Some(Self::Raster(d))
    }

    fn kind(&self) -> usize {
        match self {
            Self::Depth(_) => DEPTH,
            Self::Raster(_) => RASTER,
        }
    }

    fn words(&self) -> &[u32] {
        match self {
            Self::Depth(d) => d,
            Self::Raster(d) => d,
        }
    }
}

struct Object {
    desc: Desc,
    refs: u32,
}

/// Cull mode, winding and depth test, then the constant depth bias, its slope
/// factor and its clamp, 1 when depth is clamped instead of clipped, and the class of the primitives.
pub(super) type Raster = [u32; 8];
pub(super) const DEFAULT_RASTER: Raster = [2, 0, 19, 0, 0, 0, 0, 0];

#[derive(Default)]
pub(super) struct States {
    pub(super) table: u64,
    objects: Numbers<u64, Object>,
    cache: HashMap<Desc, u64>,
    counts: [usize; 2],
    bound: [u64; 2],
    reference: u32,
    depth: Option<u32>,
    stencil: [u32; 2],
    raster: Option<Setting<Raster>>,
    rects: Vec<u8>,
    scissor_enabled: bool,
    first_rect: [u32; 4],
}

impl States {
    pub(super) fn live(&self) -> bool {
        !self.objects.is_empty()
    }

    pub(super) fn contains(&self, ptr: u64) -> bool {
        self.objects.contains_key(&ptr)
    }

    #[inline]
    pub(super) fn render(&self) -> Result<Raster> {
        let mut state = self.raster.unwrap_or(Ok(DEFAULT_RASTER))?;
        state[2] = self.depth.unwrap_or(19);
        Ok(state)
    }

    #[inline]
    pub(super) fn stencil(&self) -> [u32; 2] {
        let [ops, masks] = self.stencil;
        if ops == 0 {
            [0; 2]
        } else {
            [ops, masks | ((self.reference & 255) << 16)]
        }
    }

    pub(super) fn scissor(&self) -> Option<[u32; 4]> {
        self.scissor_enabled.then_some(self.first_rect)
    }

    fn set_rects(&mut self, bytes: &[u8]) {
        self.rects.clear();
        self.rects.extend_from_slice(bytes);
        // The single active viewport selects rectangle zero. Get still returns the full array.
        self.first_rect = if bytes.is_empty() {
            [0; 4]
        } else {
            std::array::from_fn(|i| {
                let v = i32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap());
                v.clamp(0, 4096) as u32
            })
        };
    }

    fn bind(&mut self, desc: Desc) {
        match desc {
            Desc::Depth(d) => {
                self.depth = Some(if d[0] == 0 {
                    1
                } else {
                    (d[2] + 1) | (d[1] << 4)
                });
                self.stencil = if d[3] == 0 {
                    [0; 2]
                } else {
                    // D3D11 fail/depth-fail/pass/compare enums are Vulkan's values plus one.
                    let mut ops = 1 << 24;
                    for (i, &op) in d[5..].iter().enumerate() {
                        ops |= (op - 1) << (3 * i);
                    }
                    [ops, d[4]]
                };
            }
            Desc::Raster(d) => {
                self.scissor_enabled = d[7] != 0;
                self.raster = Some(if d[0] == 2 {
                    Err("unsupported D3D11 wireframe fill")
                } else {
                    Ok([d[1] - 1, d[2], 0, d[3], d[5], d[4], u32::from(d[6] == 0), 0])
                });
            }
        }
    }

    fn retain(&mut self, ptr: u64) -> Result<u64> {
        let obj = self.objects.get_mut(&ptr).ok_or("unknown D3D11 state")?;
        obj.refs = obj
            .refs
            .checked_add(1)
            .ok_or("D3D11 state reference overflow")?;
        Ok(u64::from(obj.refs))
    }
}

fn write(img: &mut Image, ptr: u64, data: &[u32]) -> Result<()> {
    let size = std::mem::size_of_val(data);
    let start = img.writable(ptr, size)?;
    for (dst, value) in img.mem[start..start + size]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(data)
    {
        *dst = value.to_le_bytes();
    }
    Ok(())
}

impl Graphics {
    pub(super) fn set_depth_state11(&mut self, ptr: u64, reference: u32) -> Result<()> {
        self.set_state11(DEPTH, ptr)?;
        self.state.reference = reference;
        Ok(())
    }

    pub(super) fn set_raster_state11(&mut self, ptr: u64) -> Result<()> {
        self.set_state11(RASTER, ptr)
    }

    pub(super) fn set_scissors11(
        &mut self,
        count: u32,
        rects: u64,
        img: &dyn d3d12::Guest,
    ) -> Result<()> {
        let count = count as usize;
        if count > MAX_RECTS || (count != 0 && rects == 0) {
            return Err("invalid D3D11 scissor rectangle array".into());
        }
        let bytes = if count == 0 {
            &[]
        } else {
            img.bytes(rects, count * 16)?
        };
        self.state.set_rects(bytes);
        Ok(())
    }

    fn release_state11(&mut self, ptr: u64) -> Result<u64> {
        let states = &mut self.state;
        let obj = states.objects.get_mut(&ptr).ok_or("unknown D3D11 state")?;
        let kind = obj.desc.kind();
        if obj.refs <= u32::from(states.bound[kind] == ptr) {
            return Err("D3D11 state reference underflow".into());
        }
        obj.refs -= 1;
        if obj.refs != 0 {
            return Ok(u64::from(obj.refs));
        }
        states.cache.remove(&obj.desc);
        states.objects.remove(&ptr);
        states.counts[kind] -= 1;
        self.forget_metadata(ptr);
        self.trash.push(ptr);
        Ok(0)
    }

    fn set_state11(&mut self, kind: usize, ptr: u64) -> Result<()> {
        let states = &mut self.state;
        let old = states.bound[kind];
        if ptr == old {
            return Ok(());
        }
        if ptr == 0 {
            if kind == DEPTH {
                states.depth = None;
                states.stencil = [0; 2];
            } else {
                states.raster = None;
                states.scissor_enabled = false;
            }
        } else {
            let obj = states
                .objects
                .get_mut(&ptr)
                .filter(|o| o.desc.kind() == kind)
                .ok_or("invalid D3D11 state binding")?;
            obj.refs = obj
                .refs
                .checked_add(1)
                .ok_or("D3D11 state reference overflow")?;
            let desc = obj.desc;
            states.bind(desc);
        }
        states.bound[kind] = ptr;
        if old != 0 {
            self.release_state11(old)?;
        }
        Ok(())
    }

    pub(super) fn clear_states11(&mut self) -> Result<()> {
        self.set_state11(DEPTH, 0)?;
        self.set_state11(RASTER, 0)?;
        self.state.reference = 0;
        self.state.set_rects(&[]);
        Ok(())
    }
}

impl System {
    fn create_state11(&mut self, img: &mut Image, src: u64, out: u64, kind: usize) -> Result<u64> {
        if out != 0 {
            img.put64(out, 0)?;
        }
        if src == 0 {
            return Ok(dxgi::INVALID_ARG);
        }
        let desc = if kind == DEPTH {
            Desc::depth(words(img, src)?)
        } else {
            Desc::raster(words(img, src)?)
        };
        let Some(desc) = desc else {
            return Ok(dxgi::INVALID_ARG);
        };
        if out == 0 {
            return Ok(1);
        }
        let states = &mut self.gpu.state;
        if let Some(&ptr) = states.cache.get(&desc) {
            states.retain(ptr)?;
            img.put64(out, ptr)?;
            return Ok(0);
        }
        if states.counts[kind] >= 4096 {
            return Ok(0x887c0001);
        }
        if states.table == 0 {
            let obj = self.interface11(
                img,
                &[
                    (3, "GetDevice"),
                    (4, "GetPrivateData"),
                    (5, "SetPrivateData"),
                    (6, "SetPrivateDataInterface"),
                    (7, "GetDesc"),
                ],
            )?;
            self.gpu.state.table = img.read64(obj)?;
        }
        let ptr = self.alloc(img, 8)?;
        let states = &mut self.gpu.state;
        img.put64(ptr, states.table)?;
        img.put64(out, ptr)?;
        states.objects.insert(ptr, Object { desc, refs: 1 });
        states.cache.insert(desc, ptr);
        states.counts[kind] += 1;
        self.gpu.used = true;
        Ok(0)
    }

    pub(super) fn state_call11(&mut self, method: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [this, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let ctx = this == self.gpu.context;
        let states = &mut self.gpu.state;
        match method {
            "CreateDepthStencilState" if this == self.gpu.device => {
                return self.create_state11(img, b, c, DEPTH);
            }
            "CreateRasterizerState" if this == self.gpu.device => {
                return self.create_state11(img, b, c, RASTER);
            }
            "OMSetDepthStencilState" if ctx => {
                self.gpu.set_depth_state11(b, c as u32)?;
            }
            "RSSetState" if ctx => self.gpu.set_raster_state11(b)?,
            "OMGetDepthStencilState" | "RSGetState" if ctx => {
                let depth = method == "OMGetDepthStencilState";
                if depth && c != 0 {
                    write(img, c, &[states.reference])?;
                }
                if b != 0 {
                    let ptr = states.bound[if depth { DEPTH } else { RASTER }];
                    img.put64(b, ptr)?;
                    if ptr != 0 {
                        states.retain(ptr)?;
                    }
                }
            }
            "RSSetScissorRects" if ctx => {
                self.gpu.set_scissors11(b as u32, c, img)?;
            }
            "RSGetScissorRects" if ctx => {
                if c != 0 {
                    let [capacity] = words::<1>(img, b)?;
                    let size = (capacity as usize).min(MAX_RECTS) * 16;
                    let n = size.min(states.rects.len());
                    if size != 0 {
                        let start = img.writable(c, size)?;
                        img.mem[start..start + n].copy_from_slice(&states.rects[..n]);
                        img.mem[start + n..start + size].fill(0);
                    }
                }
                write(img, b, &[(states.rects.len() / 16) as u32])?;
            }
            "GetDesc" => {
                let obj = states.objects.get(&this).ok_or("unknown D3D11 state")?;
                write(img, b, obj.desc.words())?;
            }
            "QueryInterface" => {
                if b == 0 || c == 0 {
                    return Ok(0x80004003);
                }
                let obj = states.objects.get(&this).ok_or("unknown D3D11 state")?;
                let start = img.offset(b, 16)?;
                let iid = u128::from_le_bytes(img.mem[start..start + 16].try_into().unwrap());
                if !matches!(iid, dxgi::IUNKNOWN | DEVICE_CHILD) && iid != IIDS[obj.desc.kind()] {
                    img.put64(c, 0)?;
                    return Ok(0x80004002);
                }
                img.put64(c, this)?;
                states.retain(this)?;
            }
            "AddRef" => return states.retain(this),
            "Release" => return self.gpu.release_state11(this),
            _ => return Err(format!("invalid D3D11 state method {method}")),
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RASTER_DESC: [u32; 10] = [3, 3, 0, 0, 0, 0, 1, 0, 0, 0];

    #[test]
    fn draw_values_use_comparison_write_mask_and_front_winding() -> Result<()> {
        let mut states = States::default();
        assert_eq!(states.render()?, DEFAULT_RASTER);
        for comparison in 1..=8 {
            for write in [0, 1] {
                let mut depth = [0; 13];
                depth[..3].copy_from_slice(&[1, write, comparison]);
                states.bind(Desc::depth(depth).unwrap());
                assert_eq!(
                    states.render()?,
                    [2, 0, comparison + 1 + write * 16, 0, 0, 0, 0, 0]
                );
            }
        }
        states.bind(Desc::depth([0; 13]).unwrap());
        for cull in 1..=3 {
            for ccw in [0, 1] {
                let mut raster = RASTER_DESC;
                raster[1] = cull;
                raster[2] = ccw;
                states.bind(Desc::raster(raster).unwrap());
                assert_eq!(states.render()?, [cull - 1, ccw, 1, 0, 0, 0, 0, 0]);
            }
        }
        Ok(())
    }

    #[test]
    fn scissor_is_dynamic_and_only_uses_viewport_zero() -> Result<()> {
        let mut states = States::default();
        let mut raster = RASTER_DESC;
        let disabled = Desc::raster(raster).unwrap();
        raster[7] = 1;
        let enabled = Desc::raster(raster).unwrap();
        states.bind(enabled);
        assert_eq!(states.scissor(), Some([0; 4]));
        let bytes = [i32::MIN, 12, 47, i32::MAX, 0, 0, 2, 2].map(i32::to_le_bytes);
        states.set_rects(bytes.as_flattened());
        assert_eq!(states.scissor(), Some([0, 12, 47, 4096]));
        assert_eq!(states.rects, bytes.as_flattened());
        let key = states.render()?;
        states.bind(disabled);
        assert_eq!(states.scissor(), None);
        assert_eq!(states.render()?, key);
        states.bind(enabled);
        assert_eq!(states.scissor(), Some([0, 12, 47, 4096]));
        states.set_rects(&[]);
        assert_eq!(states.scissor(), Some([0; 4]));
        Ok(())
    }

    #[test]
    fn valid_unsupported_options_only_fail_at_draw() -> Result<()> {
        let mut states = States::default();
        let stencil = [1, 1, 2, 1, 0x00ff, 1, 1, 1, 8, 1, 1, 1, 8];
        states.bind(Desc::depth(stencil).unwrap());
        assert_eq!(states.render()?, DEFAULT_RASTER);
        assert_eq!(states.stencil(), [0x1e00e00, 0xff]);
        states.bind(Desc::depth([0; 13]).unwrap());
        assert_eq!(states.stencil(), [0; 2]);
        let mut d = RASTER_DESC;
        d[0] = 2;
        states.bind(Desc::raster(d).unwrap());
        assert!(states.render().unwrap_err().contains("wireframe"));
        let [slope, clamp] = [0.5f32, 0.25].map(f32::to_bits);
        d = RASTER_DESC;
        d[3..7].copy_from_slice(&[u32::MAX, clamp, slope, 0]);
        states.bind(Desc::raster(d).unwrap());
        assert_eq!(states.render()?, [2, 0, 1, u32::MAX, slope, clamp, 1, 0]);
        states.bind(Desc::raster(RASTER_DESC).unwrap());
        assert_eq!(states.render()?, [2, 0, 1, 0, 0, 0, 0, 0]);
        for (field, value) in [(0, 1), (1, 2), (2, 9), (3, 0), (5, 9), (11, 0)] {
            let mut d = stencil;
            d[field] = value;
            assert_eq!(Desc::depth(d).is_none(), !matches!(field, 0 | 3));
        }
        for (field, value) in [
            (0, 1),
            (1, 0),
            (4, f32::INFINITY.to_bits()),
            (5, f32::NAN.to_bits()),
        ] {
            let mut d = RASTER_DESC;
            d[field] = value;
            assert!(Desc::raster(d).is_none());
        }
        Ok(())
    }

    #[test]
    fn stencil_faces_keep_distinct_operations_with_dynamic_masks_and_reference() {
        let mut states = States::default();
        let d = [0, 0, 0, 1, 0xfeadc035, 1, 2, 3, 4, 5, 6, 7, 8];
        states.bind(Desc::depth(d).unwrap());
        let [ops, masks] = states.stencil();
        assert_eq!(ops >> 24, 1);
        for n in 0..8 {
            assert_eq!((ops >> (n * 3)) & 7, n);
        }
        assert_eq!(masks, 0xc035);
        states.reference = 0xabcdef;
        assert_eq!(states.stencil(), [ops, 0xefc035]);
        let mut d = d;
        d[4] = 0;
        d[5..].fill(1);
        states.bind(Desc::depth(d).unwrap());
        assert_eq!(states.stencil(), [1 << 24, 0xef0000]);
    }
}
