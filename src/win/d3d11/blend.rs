use super::*;
use crate::hash::Numbers;
use std::{collections::HashMap, sync::Arc};

const BLEND_STATE: u128 = 0x9acd010f64a0458f4159347d75b68faa;
pub(crate) const DEFAULT_RT: [u32; 8] = [0, 2, 1, 1, 2, 1, 1, 15];
pub(crate) const DEFAULT_FACTORS: [u32; 4] = [1f32.to_bits(); 4];
pub(crate) type Targets = [[u32; 8]; 4];
type Desc = [u32; 66];

pub(super) fn valid_target(rt: [u32; 8]) -> bool {
    let [enable, src, dst, op, src_alpha, dst_alpha, op_alpha, mask] = rt;
    if enable == 0 {
        return mask <= 15 && rt[..7] == DEFAULT_RT[..7];
    }
    enable == 1
        && mask <= 15
        && [src, dst].iter().all(|v| matches!(v, 1..=11 | 14 | 15))
        && [src_alpha, dst_alpha]
            .iter()
            .all(|v| matches!(v, 1 | 2 | 5..=8 | 11 | 14 | 15))
        && [op, op_alpha].iter().all(|v| (1..=5).contains(v))
}

fn normalize(mut desc: Desc) -> std::result::Result<Desc, u64> {
    desc[0] = u32::from(desc[0] != 0);
    desc[1] = u32::from(desc[1] != 0);
    let independent = desc[1] != 0;
    for (i, rt) in desc[2..].as_chunks_mut::<8>().0.iter_mut().enumerate() {
        if i != 0 && !independent {
            *rt = DEFAULT_RT;
            continue;
        }
        // RenderTargetWriteMask is a byte followed by three padding bytes.
        rt[7] &= 255;
        if rt[0] == 0 {
            rt[..7].copy_from_slice(&DEFAULT_RT[..7]);
        } else {
            rt[0] = 1;
        }
        if !valid_target(*rt) {
            if [rt[1], rt[2], rt[4], rt[5]]
                .iter()
                .any(|v| (16..=19).contains(v))
            {
                return Err(0x887a0004);
            }
            return Err(dxgi::INVALID_ARG);
        }
    }
    Ok(desc)
}

fn write_words(img: &mut Image, ptr: u64, data: &[u32]) -> Result<()> {
    let size = std::mem::size_of_val(data);
    let p = img.writable(ptr, size)?;
    for (dst, value) in img.mem[p..p + size]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(data)
    {
        *dst = value.to_le_bytes();
    }
    Ok(())
}

struct State {
    desc: Arc<Desc>,
    refs: u32,
}

pub(super) struct Blend {
    pub(super) table: u64,
    objects: Numbers<u64, State>,
    cache: HashMap<Arc<Desc>, u64>,
    bound: u64,
    targets: Targets,
    factors: [u32; 4],
    mask: u32,
}

impl Default for Blend {
    fn default() -> Self {
        Self {
            table: 0,
            objects: Numbers::default(),
            cache: HashMap::new(),
            bound: 0,
            targets: [DEFAULT_RT; 4],
            factors: DEFAULT_FACTORS,
            mask: u32::MAX,
        }
    }
}

impl Blend {
    pub(super) fn live(&self) -> bool {
        !self.objects.is_empty()
    }

    pub(super) fn contains(&self, ptr: u64) -> bool {
        self.objects.contains_key(&ptr)
    }

    /// Restricts every slot to the channels its shader output declares. A
    /// shader leaves the other slots unmodified.
    pub(super) fn masked(mut targets: Targets, shader: &[u32; 8]) -> Targets {
        for (target, mask) in targets.iter_mut().zip(shader) {
            target[7] &= mask;
        }
        targets
    }

    #[inline]
    pub(super) fn render(&self) -> (Targets, [u32; 4]) {
        let mut targets = self.targets;
        if self.mask & 1 == 0 {
            for target in &mut targets {
                target[7] = 0;
            }
        }
        (targets, self.factors)
    }

    fn retain(&mut self, ptr: u64) -> Result<&State> {
        let state = self
            .objects
            .get_mut(&ptr)
            .ok_or("unknown D3D11 blend state")?;
        state.refs = state
            .refs
            .checked_add(1)
            .ok_or("D3D11 blend reference overflow")?;
        Ok(state)
    }
}

impl Graphics {
    pub(super) fn set_blend_state11(
        &mut self,
        ptr: u64,
        factors: u64,
        mask: u32,
        img: &dyn d3d12::Guest,
    ) -> Result<()> {
        let factors = if factors == 0 {
            DEFAULT_FACTORS
        } else {
            d3d12::words(img, factors)?
        };
        self.set_blend11(ptr, factors, mask)
    }

    fn release_blend11(&mut self, ptr: u64) -> Result<u64> {
        let blend = &mut self.blend;
        let state = blend
            .objects
            .get_mut(&ptr)
            .ok_or("unknown D3D11 blend state")?;
        if state.refs <= u32::from(ptr == blend.bound) {
            return Err("D3D11 blend reference underflow".into());
        }
        state.refs -= 1;
        if state.refs != 0 {
            return Ok(u64::from(state.refs));
        }
        blend.cache.remove(&state.desc);
        blend.objects.remove(&ptr);
        self.metadata.retain(|&(key, _), _| key != ptr);
        self.trash.push(ptr);
        Ok(0)
    }

    fn set_blend11(&mut self, ptr: u64, factors: [u32; 4], mask: u32) -> Result<()> {
        let blend = &mut self.blend;
        let old = blend.bound;
        if ptr != old {
            blend.targets = if ptr == 0 {
                [DEFAULT_RT; 4]
            } else {
                let desc = &blend.retain(ptr)?.desc;
                // Without independent blending the first slot describes all of them.
                std::array::from_fn(|i| {
                    let first = if desc[1] != 0 { 2 + i * 8 } else { 2 };
                    desc[first..first + 8].try_into().unwrap()
                })
            };
            blend.bound = ptr;
        }
        blend.factors = factors;
        blend.mask = mask;
        if old != 0 && old != ptr {
            self.release_blend11(old)?;
        }
        Ok(())
    }

    pub(super) fn clear_blend11(&mut self) -> Result<()> {
        self.set_blend11(0, DEFAULT_FACTORS, u32::MAX)
    }
}

impl System {
    fn create_blend11(&mut self, img: &mut Image, desc: u64, out: u64) -> Result<u64> {
        if out != 0 {
            img.put64(out, 0)?;
        }
        if desc == 0 {
            return Ok(dxgi::INVALID_ARG);
        }
        let desc = match normalize(words(img, desc)?) {
            Ok(value) => value,
            Err(code) => return Ok(code),
        };
        if out == 0 {
            return Ok(1);
        }
        let blend = &mut self.gpu.blend;
        if let Some(&ptr) = blend.cache.get(&desc) {
            blend.retain(ptr)?;
            img.put64(out, ptr)?;
            return Ok(0);
        }
        if blend.objects.len() >= 4096 {
            return Ok(0x887c0001);
        }
        if blend.table == 0 {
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
            self.gpu.blend.table = img.read64(obj)?;
        }
        let ptr = self.alloc(img, 8)?;
        let blend = &mut self.gpu.blend;
        img.put64(ptr, blend.table)?;
        img.put64(out, ptr)?;
        let desc = Arc::new(desc);
        blend.cache.insert(Arc::clone(&desc), ptr);
        blend.objects.insert(ptr, State { desc, refs: 1 });
        self.gpu.used = true;
        Ok(0)
    }

    pub(super) fn blend_call(&mut self, method: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [this, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let blend = &mut self.gpu.blend;
        match method {
            "CreateBlendState" if this == self.gpu.device => return self.create_blend11(img, b, c),
            "OMSetBlendState" if this == self.gpu.context => {
                self.gpu.set_blend_state11(b, c, d as u32, img)?;
            }
            "OMGetBlendState" if this == self.gpu.context => {
                if c != 0 {
                    write_words(img, c, &blend.factors)?;
                }
                if d != 0 {
                    write_words(img, d, &[blend.mask])?;
                }
                if b != 0 {
                    img.put64(b, blend.bound)?;
                    if blend.bound != 0 {
                        blend.retain(blend.bound)?;
                    }
                }
            }
            "GetDesc" => {
                let state = blend
                    .objects
                    .get(&this)
                    .ok_or("unknown D3D11 blend state")?;
                write_words(img, b, state.desc.as_ref())?;
            }
            "Release" => return self.gpu.release_blend11(this),
            "AddRef" => return Ok(u64::from(blend.retain(this)?.refs)),
            "QueryInterface" => {
                if b == 0 || c == 0 {
                    return Ok(0x80004003);
                }
                let p = img.offset(b, 16)?;
                let iid = u128::from_le_bytes(img.mem[p..p + 16].try_into().unwrap());
                if !matches!(iid, dxgi::IUNKNOWN | DEVICE_CHILD | BLEND_STATE) {
                    img.put64(c, 0)?;
                    return Ok(0x80004002);
                }
                img.put64(c, this)?;
                blend.retain(this)?;
            }
            _ => return Err(format!("invalid D3D11 blend method {method}")),
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALPHA: [u32; 8] = [1, 5, 6, 1, 2, 6, 1, 7];

    fn call(sys: &mut System, img: &mut Image, method: &str, args: [u64; 4]) -> Result<u64> {
        let mut cpu = Cpu::default();
        [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]] = args;
        sys.blend_call(method, &cpu, img)
    }

    #[test]
    fn validates_active_targets_and_ignores_padding() {
        assert!(valid_target(DEFAULT_RT));
        assert!(valid_target(ALPHA));
        assert!(!valid_target([0; 8]));
        assert!(!valid_target([0, 5, 6, 1, 2, 6, 1, 7]));
        assert!(!valid_target([2, 5, 6, 1, 2, 6, 1, 7]));
        assert!(!valid_target([1, 5, 6, 1, 2, 6, 1, 0xff07]));
        let mut desc = [0; 66];
        desc[2..10].copy_from_slice(&ALPHA);
        desc[9] |= 0xabcdef00;
        desc[10] = 1;
        assert_eq!(normalize(desc).unwrap()[2..10], ALPHA);
        desc[1] = 1;
        assert_eq!(normalize(desc), Err(dxgi::INVALID_ARG));
        desc[10..18].copy_from_slice(&[1, 14, 15, 3, 7, 8, 5, 15]);
        assert_eq!(normalize(desc).unwrap()[10..18], desc[10..18]);
        for (index, value) in [
            (3, 0),
            (4, 12),
            (5, 6),
            (6, 3),
            (7, 10),
            (8, 0),
            (9, 16),
            (11, 13),
        ] {
            let mut bad = desc;
            bad[index] = value;
            assert_eq!(normalize(bad), Err(dxgi::INVALID_ARG));
        }
        desc[3] = 16;
        assert_eq!(normalize(desc), Err(0x887a0004));
        desc[2] = 0;
        assert_eq!(normalize(desc).unwrap()[2..10], [0, 2, 1, 1, 2, 1, 1, 7]);
    }

    #[test]
    fn blend_objects_share_state_and_hold_references_until_clear() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        sys.gpu.device = 1;
        sys.gpu.context = 2;
        let addr = img.stack - 512;
        let out = addr + 272;
        let factors = out + 8;
        let mask = factors + 16;
        let mut desc = [0; 66];
        desc[2..10].copy_from_slice(&ALPHA);
        write_words(&mut img, addr, &desc)?;
        assert_eq!(
            call(&mut sys, &mut img, "CreateBlendState", [1, addr, 0, 0])?,
            1
        );
        assert!(!sys.gpu.blend.live());
        call(&mut sys, &mut img, "CreateBlendState", [1, addr, out, 0])?;
        let ptr = img.read64(out)?;
        assert!(sys.gpu.blend.contains(ptr));
        desc[9] |= 0xffff0000;
        desc[11] = 19;
        write_words(&mut img, addr, &desc)?;
        call(&mut sys, &mut img, "CreateBlendState", [1, addr, out, 0])?;
        assert_eq!(img.read64(out)?, ptr);
        let obj = [ptr, 0, 0, 0];
        assert_eq!(call(&mut sys, &mut img, "Release", obj)?, 1);
        call(&mut sys, &mut img, "GetDesc", [ptr, addr, 0, 0])?;
        assert_eq!(words::<66>(&img, addr)?, normalize(desc).unwrap());
        for iid in [dxgi::IUNKNOWN, DEVICE_CHILD, BLEND_STATE, DEVICE] {
            img.put64(addr, iid as u64)?;
            img.put64(addr + 8, (iid >> 64) as u64)?;
            let result = call(&mut sys, &mut img, "QueryInterface", [ptr, addr, out, 0])?;
            if iid == DEVICE {
                assert_eq!(result, 0x80004002);
                assert_eq!(img.read64(out)?, 0);
            } else {
                assert_eq!(result, 0);
                assert_eq!(img.read64(out)?, ptr);
                assert_eq!(call(&mut sys, &mut img, "Release", obj)?, 1);
            }
        }

        let color = [0., 0.25, 0.5, 1.].map(f32::to_bits);
        write_words(&mut img, factors, &color)?;
        call(
            &mut sys,
            &mut img,
            "OMSetBlendState",
            [2, ptr, factors, 0xfffe],
        )?;
        assert_eq!(call(&mut sys, &mut img, "Release", obj)?, 1);
        assert_eq!(sys.gpu.blend.render().0[0][7], 0);
        assert_eq!(sys.gpu.blend.render().1, color);
        write_words(&mut img, factors, &DEFAULT_FACTORS)?;
        call(
            &mut sys,
            &mut img,
            "OMGetBlendState",
            [2, out, factors, mask],
        )?;
        assert_eq!(img.read64(out)?, ptr);
        assert_eq!(words::<4>(&img, factors)?, color);
        assert_eq!(words::<1>(&img, mask)?, [0xfffe]);
        call(&mut sys, &mut img, "OMSetBlendState", [2, ptr, 0, 1])?;
        assert_eq!(sys.gpu.blend.render(), ([ALPHA; 4], DEFAULT_FACTORS));
        assert_eq!(call(&mut sys, &mut img, "Release", obj)?, 1);
        call(&mut sys, &mut img, "OMGetBlendState", [2, 0, 0, 0])?;
        sys.gpu.metadata.insert((ptr, 1), vec![1]);
        sys.gpu.clear_blend11()?;
        assert!(sys.gpu.blend.cache.is_empty());
        assert!(!sys.gpu.blend.live());
        assert!(!sys.gpu.metadata.contains_key(&(ptr, 1)));
        assert_eq!(sys.gpu.blend.render(), ([DEFAULT_RT; 4], DEFAULT_FACTORS));
        call(&mut sys, &mut img, "OMGetBlendState", [2, out, 0, mask])?;
        assert_eq!(img.read64(out)?, 0);
        assert_eq!(words::<1>(&img, mask)?, [u32::MAX]);
        Ok(())
    }
}
