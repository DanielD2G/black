use super::*;

impl Vm<'_> {
    pub(super) fn media_job(&mut self, name: &str) -> Result<Option<HostJob>> {
        let Some((dll, op)) = name.split_once('!') else {
            return Ok(None);
        };
        let dll = crate::win::api_set_host(dll);
        if matches!(dll, "kernel32.dll" | "kernelbase.dll") {
            if self.sys.pending_file_io() {
                self.sys.poll_file_io(&mut self.image)?;
            }
            let queued = if op == "ReadFile" {
                self.sys.submit_read(&mut self.image, &self.cpu)?
            } else {
                None
            };
            let job = match queued {
                Some(job) => Some(job),
                None => self.sys.file_job(op, &self.image, &self.cpu)?,
            };
            let Some(job) = job else {
                return Ok(None);
            };
            return Ok(Some(Box::new(move || {
                let done = job();
                Box::new(move |vm| {
                    if let Some(value) = done(&mut vm.sys, &mut vm.image, &vm.cpu)? {
                        vm.finish_host_call(value)?;
                    }
                    Ok(())
                })
            })));
        }
        let Some(job) = self
            .sys
            .prepare_audio(dll, op, &self.cpu, &mut self.image)?
        else {
            return Ok(None);
        };
        Ok(Some(Box::new(move || {
            let done = job();
            Box::new(move |vm| {
                if let Some(value) = done(&mut vm.sys, &mut vm.image)? {
                    vm.finish_host_call(value)?;
                    if vm.sys.wave_changed() {
                        vm.drive_wave()?;
                    }
                }
                Ok(())
            })
        })))
    }

    pub(super) fn mixer_job(&mut self) -> Option<HostJob> {
        let job = self.sys.prepare_mixer(&self.image)?;
        Some(Box::new(move || {
            let done = job();
            Box::new(move |vm| {
                done(&mut vm.sys, &mut vm.image)?;
                vm.drive_wave()
            })
        }))
    }
}
