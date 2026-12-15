use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Draw,
    DrawIndexed,
    Dispatch,
}

pub(super) struct Signature {
    pub(super) action: Action,
    pub(super) stride: u32,
    refs: u32,
}

impl Signature {
    pub(super) fn unsupported(&self) -> String {
        format!(
            "unsupported D3D12 ExecuteIndirect action={:?} stride={}",
            self.action, self.stride
        )
    }
}

impl System {
    pub(super) fn create_signature12(&mut self, img: &mut Image, cpu: &Cpu) -> Result<u64> {
        let [desc, root, iid] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let out = img.read64(cpu.gpr[4] + 40)?;
        if out != 0 {
            img.put64(out, 0)?;
        }
        if desc == 0 || iid == 0 {
            return Ok(dxgi::INVALID_ARG);
        }
        let [stride, count, lo, hi, node, _] = words(img, desc)?;
        let args = u64::from(lo) | u64::from(hi) << 32;
        if count == 0 || args == 0 || node > 1 || !stride.is_multiple_of(4) {
            return Ok(dxgi::INVALID_ARG);
        }
        img.offset(args, count as usize * 16)?;
        let (action, min_size) = match words::<1>(img, args)?[0] {
            0 => (Action::Draw, 16),
            1 => (Action::DrawIndexed, 20),
            2 => (Action::Dispatch, 12),
            3..=8 if count > 1 => return Ok(0x80004001),
            _ => return Ok(dxgi::INVALID_ARG),
        };
        // The draw/dispatch must be last, and a single action changes no root arguments.
        if count != 1 || stride < min_size || root != 0 {
            return Ok(dxgi::INVALID_ARG);
        }
        let p = img.offset(iid, 16)?;
        if !Indirect.interface(u128::from_le_bytes(img.mem[p..p + 16].try_into().unwrap())) {
            return Ok(0x80004002);
        }
        if out == 0 {
            return Ok(1);
        }
        if self.gpu12.signatures.len() >= 4096 {
            return Ok(0x8007000e);
        }
        let refs = self.gpu12.objects[Device as usize]
            .refs
            .checked_add(1)
            .ok_or("D3D12 device reference overflow")?;
        let ptr = self.child12(img, Indirect, iid, out)?;
        self.gpu12.signatures.insert(
            ptr,
            Signature {
                action,
                stride,
                refs: 1,
            },
        );
        self.gpu12.objects[Device as usize].refs = refs;
        Ok(0)
    }

    pub(super) fn signature_ref12(&mut self, ptr: u64, add: bool) -> Result<u64> {
        let g = &mut self.gpu12;
        let sig = g
            .signatures
            .get_mut(&ptr)
            .ok_or("invalid D3D12 command signature")?;
        sig.refs = if add {
            sig.refs
                .checked_add(1)
                .ok_or("D3D12 signature reference overflow")?
        } else {
            sig.refs - 1
        };
        let refs = sig.refs;
        if refs == 0 {
            g.signatures.remove(&ptr);
            g.names.remove(&ptr);
            let device = &mut g.objects[Device as usize];
            device.refs = device
                .refs
                .checked_sub(1)
                .ok_or("D3D12 device reference underflow")?;
            if device.refs == 0 {
                g.names.remove(&device.address);
            }
            self.free(ptr);
        }
        Ok(u64::from(refs))
    }
}

#[test]
fn device_methods_cover_every_device5_slot_and_identify_failures() {
    let mut slots = [false; 65];
    for &(slot, name) in Device.methods().iter().chain(OBJECT_METHODS) {
        assert_eq!(device_slot(name), Some(slot));
        assert!(!std::mem::replace(&mut slots[slot as usize], true));
    }
    assert!(slots.into_iter().all(|present| present));
    assert_eq!(device_slot("CreateCommandSignature"), Some(41));
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let mut cpu = Cpu::default();
    cpu.gpr[1] = image.gs + 0x800;
    sys.gpu12.objects[Device as usize] = Object {
        address: cpu.gpr[1],
        refs: 1,
    };
    assert!(
        sys.d3d12("SetStablePowerState", &cpu, &mut image)
            .unwrap_err()
            .contains("Device slot=40 method=SetStablePowerState")
    );
}
