use super::material::objects::{RESOURCE, TEXTURE, VIEW, describe};
use super::*;

pub(super) const RENDER_TARGET_VIEW: u128 = 0x64c16c51b4d75b8748650b8ddfdba067;

pub(in crate::win) fn target_interface(iid: u128) -> bool {
    matches!(iid, dxgi::IUNKNOWN | DEVICE_CHILD | TEXTURE | RESOURCE)
}

#[derive(Default)]
pub(super) struct TargetRefs {
    counts: [u32; 2],
    priority: u32,
}

impl TargetRefs {
    pub(super) fn retain(&mut self, view: bool) -> Result<u64> {
        let count = &mut self.counts[usize::from(view)];
        *count = count
            .checked_add(1)
            .ok_or("D3D11 target reference overflow")?;
        Ok(u64::from(*count))
    }
}

impl Graphics {
    pub(super) fn release_target11(&mut self, view: bool) -> Result<u64> {
        let count = &mut self.target_refs.counts[usize::from(view)];
        *count = count
            .checked_sub(1)
            .ok_or("D3D11 target reference underflow")?;
        if *count != 0 {
            return Ok(u64::from(*count));
        }
        let ptr = std::mem::take(if view {
            &mut self.view
        } else {
            &mut self.target
        });
        self.metadata.retain(|&(p, _), _| p != ptr);
        self.trash.push(ptr);
        if view {
            self.release_target11(false)?;
        }
        Ok(0)
    }
}

impl System {
    pub(super) fn init_target11(&mut self, image: &mut Image) -> Result<()> {
        self.gpu.target = self.resource_object11(image, 0)?;
        self.gpu.target_refs = TargetRefs {
            counts: [1, 0],
            priority: 0x78000000,
        };
        Ok(())
    }

    pub(super) fn create_target_view11(
        &mut self,
        image: &mut Image,
        desc: u64,
        out: u64,
    ) -> Result<u64> {
        if out != 0 {
            image.put64(out, 0)?;
        }
        if desc != 0 {
            let [format, dim, level] = words(image, desc)?;
            if (format != 0 && format != self.gpu.format) || dim != 4 || level != 0 {
                if std::env::var_os("BLACK_LOG").is_some() {
                    eprintln!(
                        "compat D3D11 unsupported render target view format={format} dim={dim} level={level} base={}",
                        self.gpu.format
                    );
                }
                return Ok(dxgi::INVALID_ARG);
            }
        }
        if out == 0 {
            return Ok(1);
        }
        if self.gpu.view == 0 {
            self.gpu.view = self.resource_object11(image, 1)?;
            self.gpu.target_refs.retain(false)?;
        }
        self.gpu.target_refs.retain(true)?;
        image.put64(out, self.gpu.view)?;
        Ok(0)
    }

    pub(super) fn target_object11(
        &mut self,
        method: &str,
        cpu: &Cpu,
        image: &mut Image,
    ) -> Result<u64> {
        let [this, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let g = &mut self.gpu;
        let view = this == g.view;
        match method {
            "QueryInterface" => {
                if b == 0 || c == 0 {
                    return Ok(0x80004003);
                }
                let iid = dxgi::guid(image, b)?;
                let supported = if view {
                    matches!(
                        iid,
                        dxgi::IUNKNOWN | DEVICE_CHILD | VIEW | RENDER_TARGET_VIEW
                    )
                } else {
                    target_interface(iid)
                };
                if !supported {
                    image.put64(c, 0)?;
                    return Ok(0x80004002);
                }
                image.put64(c, this)?;
                g.target_refs.retain(view)?;
            }
            "GetResource" if view => {
                image.put64(b, g.target)?;
                g.target_refs.retain(false)?;
            }
            "GetType" if !view => describe(image, b, &[3])?,
            "SetEvictionPriority" if !view => g.target_refs.priority = b as u32,
            "GetEvictionPriority" if !view => return Ok(g.target_refs.priority.into()),
            "GetDesc" if view => describe(image, b, &[g.format, 4, 0, 0, 0])?,
            "GetDesc" => {
                let bind = if g.chain.info[6] & 0x10 != 0 {
                    0x28
                } else {
                    0x20
                };
                describe(
                    image,
                    b,
                    &[g.width, g.height, 1, 1, g.format, 1, 0, 0, bind, 0, 0],
                )?;
            }
            "AddRef" => return g.target_refs.retain(view),
            "Release" => return self.gpu.release_target11(view),
            _ => return Err("D3D11 target interface".into()),
        }
        Ok(0)
    }
}
