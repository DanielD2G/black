use super::*;

const DISCARD: u32 = 0;
const PRESERVE: u32 = 1;
const CLEAR: u32 = 2;
const NONE: u32 = 3;

impl Graphics {
    pub(in crate::win::d3d12) fn in_pass(&self) -> bool {
        self.pipeline.state.pass
    }

    pub(in crate::win::d3d12) fn begin_render_pass(
        &mut self,
        img: &Image,
        cpu: &Cpu,
    ) -> Result<()> {
        let count = cpu.gpr[2] as u32;
        let rtv = cpu.gpr[8];
        let dsv = cpu.gpr[9];
        let flags = img.read64(cpu.gpr[4] + 40)? as u32;
        if self.in_pass() || count > 1 || self.lists[&self.current].kind != 0 || flags & !9 != 0 {
            return Err(format!(
                "unsupported D3D12 render pass colors={count} flags={flags:#x}"
            ));
        }
        if count == 1 {
            img.offset(rtv, 88)?;
        }
        if dsv != 0 {
            img.offset(dsv, 168)?;
        }
        let (target, depth) = self.outputs(img, count, rtv, dsv)?;
        let color_clear = if let Some(view) = target {
            let [begin, format] = words(img, rtv + 8)?;
            let [end] = words(img, rtv + 32)?;
            if !matches!(begin, DISCARD | PRESERVE | CLEAR) || !matches!(end, DISCARD | PRESERVE) {
                return Err(format!("unsupported D3D12 color pass access {begin}/{end}"));
            }
            if begin == CLEAR {
                let color = words::<4>(img, rtv + 16)?.map(f32::from_bits);
                Some(match view {
                    Output::Surface(key, fmt, _) if fmt == format => {
                        self.surfaces[&key.handle].operation(surfaces::Action::Clear(fmt, color))
                    }
                    Output::Primary(_) if format == RGBA8 => Command::Clear(color),
                    _ => return Err("D3D12 render pass clear format mismatch".into()),
                })
            } else {
                None
            }
        } else {
            None
        };
        let depth_clear = if let Some(view) = depth {
            let [begin, format, value] = words(img, dsv + 8)?;
            let [stencil] = words(img, dsv + 32)?;
            let [end] = words(img, dsv + 56)?;
            let [stencil_end] = words(img, dsv + 112)?;
            if !matches!(begin, DISCARD | PRESERVE | CLEAR)
                || !matches!(end, DISCARD | PRESERVE)
                || stencil != NONE
                || stencil_end != NONE
                || (flags & 8 != 0 && !view.read_only)
                || (view.read_only && (begin != PRESERVE || end != PRESERVE))
            {
                return Err("unsupported D3D12 depth pass access".into());
            }
            if begin == CLEAR {
                let value = f32::from_bits(value);
                if format != view.format || !(0.0..=1.0).contains(&value) {
                    return Err("invalid D3D12 render pass depth clear".into());
                }
                Some(self.surfaces[&view.key.handle].operation(view.clear(1, value, 0)?))
            } else {
                None
            }
        } else {
            None
        };
        if let Some(clear) = color_clear {
            self.record(clear)?;
        }
        if let Some(clear) = depth_clear {
            self.record(clear)?;
        }
        let state = Rc::make_mut(&mut self.pipeline.state);
        state.pass = true;
        state.target = target;
        state.extras.clear();
        state.depth = depth;
        Ok(())
    }

    pub(in crate::win::d3d12) fn end_render_pass(&mut self) -> Result<()> {
        if !self.in_pass() {
            return Err("D3D12 EndRenderPass without BeginRenderPass".into());
        }
        let state = Rc::make_mut(&mut self.pipeline.state);
        state.pass = false;
        state.target = None;
        state.depth = None;
        Ok(())
    }
}
