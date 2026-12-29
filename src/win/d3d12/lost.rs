//! A device that is gone. On Windows nothing runs from then on, every fence stands at UINT64_MAX, so nobody
//! sleeps for what will never come, and the device says why.
use super::*;

impl Graphics {
    /// What a call that only the device could carry out answers without it.
    pub(super) fn refuses(&self, method: &str, object: u64) -> Option<u64> {
        if !self.removed {
            return None;
        }
        match method {
            "ExecuteCommandLists" if self.is(Queue, object) => Some(0),
            "QueueSignal" | "QueueWait" if self.is(Queue, object) => Some(dxgi::DEVICE_REMOVED),
            // The processor cannot take it back from where it stands either.
            "FenceSignal" if self.fences.contains_key(&object) => Some(dxgi::DEVICE_REMOVED),
            _ => None,
        }
    }
}

impl System {
    /// The device behind the methods of a library is lost, and what it still had to do with it.
    pub(in crate::win) fn lose_device(&mut self, name: &str) {
        match name.split_once('!') {
            Some(("d3d12.dll", _)) => self.lose12(),
            Some(("dxgi.dll", _)) => {
                self.retake12();
                if self.gpu12.presenting12() {
                    self.lose12();
                } else {
                    self.gpu.removed = true;
                }
            }
            _ => {}
        }
    }

    fn retake12(&mut self) {
        if let Err(cause) = self.reclaim12() {
            self.gpu12.failure = Some(cause);
        }
    }

    pub(super) fn lose12(&mut self) {
        self.retake12();
        let g = &mut self.gpu12;
        if std::mem::replace(&mut g.removed, true) {
            return;
        }
        g.queue.clear();
        g.held = Default::default();
        g.groups = Default::default();
        g.retire_submission();
        for fence in g.fences.values_mut() {
            fence.publish(u64::MAX, &mut self.sync);
        }
        self.sync.wake |= g.arrive();
    }

    /// Hears of a failure that belongs to no call, because the queue runs on its own. A survey goes on without
    /// the device. After a panic nobody knows what is left of it.
    pub(super) fn hear12(&mut self) -> Result<()> {
        let Some(cause) = self.gpu12.failure.take() else {
            return Ok(());
        };
        if !imports::surveying() || cause.ends_with("panicked") {
            return Err(cause);
        }
        let code = dxgi::DEVICE_REMOVED;
        imports::note(&format!(
            "survey skipped D3D12 queue code={code:#x}: {cause}"
        ));
        self.lose12();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_device_ends_every_wait_and_says_so() -> Result<()> {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let stack = image.stack - 2048;
        let mut cpu = Cpu::default();
        cpu.gpr[4] = stack;
        let device = sys.object12(&mut image, Device)?;
        sys.gpu12.objects[Device as usize] = device;
        let fence = |completed, queued| Timeline {
            flags: 0,
            refs: 1,
            queued,
            progress: directory::Progress::at(completed),
            events: Vec::new(),
        };
        sys.gpu12.fences.insert(0x50, fence(3, Some(4)));
        sys.gpu12.fences.insert(0x60, fence(0, None));
        sys.gpu12.pending = true;
        assert!(
            sys.gpu12
                .fences
                .get_mut(&0x60)
                .unwrap()
                .notify(9, 0, &mut sys.sync)
        );
        // The failure of another kind changes nothing.
        let mut told = |cause: &str| {
            let code = sys.excuse(
                "d3d12.dll!QueueSignal",
                cause.into(),
                &cpu,
                &mut image,
                stack,
            )?;
            Ok::<_, String>((
                code,
                sys.gpu12.removed,
                sys.gpu12.fences[&0x50].progress.completed(),
            ))
        };
        assert_eq!(told("no room")?, (dxgi::INVALID_ARG, false, 3));
        for _ in 0..2 {
            let cause = "D3D12 Vulkan submit returned -4";
            assert_eq!(told(cause)?, (dxgi::DEVICE_REMOVED, true, u64::MAX));
        }
        assert!(sys.sync.wake && !sys.gpu12.busy());
        assert_eq!(sys.gpu12.fences[&0x60].progress.completed(), u64::MAX);
        cpu.gpr[1] = device.address;
        let reason = sys.d3d12("GetDeviceRemovedReason", &cpu, &mut image)?;
        assert_eq!(reason, dxgi::DEVICE_REMOVED);
        cpu.gpr[1] = 0x50;
        cpu.gpr[2] = 5;
        assert_eq!(
            sys.d3d12("FenceSignal", &cpu, &mut image)?,
            dxgi::DEVICE_REMOVED
        );
        assert_eq!(sys.gpu12.fences[&0x50].progress.completed(), u64::MAX);
        Ok(())
    }

    #[test]
    fn a_chain_of_direct3d_11_that_is_lost_takes_its_device_along() -> Result<()> {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let cpu = Cpu::default();
        let stack = image.stack - 2048;
        let cause = "D3D11 Vulkan present returned -4".to_string();
        let code = sys.excuse("dxgi.dll!Present", cause, &cpu, &mut image, stack)?;
        assert_eq!(code, dxgi::DEVICE_REMOVED);
        assert!(sys.gpu.removed && !sys.gpu12.removed);
        Ok(())
    }
}
