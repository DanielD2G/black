use super::*;

unsafe extern "C" {
    fn black_gpu_compute11(
        gpu: *mut c_void,
        program: u32,
        words: *const u32,
        size_bytes: usize,
        bindings: *const dxbc::Binding,
        count: u32,
        ids: *const u32,
        x: u32,
        y: u32,
        z: u32,
        repeats: u32,
    ) -> i32;
    pub(super) fn black_gpu_retire_compute11(gpu: *mut c_void, program: u32);
}

pub(in crate::win) fn validate_dispatch(threads: [u32; 3], groups: [u32; 3]) -> Result<()> {
    if threads.iter().any(|&n| !(1..=1024).contains(&n))
        || threads[2] > 64
        || threads.iter().product::<u32>() > 1024
        || groups.iter().any(|&n| n > 65535)
        || groups.iter().copied().map(u64::from).product::<u64>()
            * u64::from(threads.iter().product::<u32>())
            > 1 << 26
    {
        return Err("Direct3D compute dispatch exceeds limits".into());
    }
    Ok(())
}

impl dxbc::ComputeShader {
    pub(super) fn dispatch(
        &self,
        raw: *mut c_void,
        img: &dyn d3d12::Guest,
        program: u32,
        material: &mut material::Material,
        groups: [u32; 3],
        #[cfg(feature = "lab")] mut remote: Option<&mut lab::Client>,
    ) -> Result<()> {
        validate_dispatch(self.threads, groups)?;
        let mut ids = [0; 64];
        material.compute_ids(
            raw,
            img,
            &self.bindings,
            &mut ids,
            #[cfg(feature = "lab")]
            remote.as_deref_mut(),
        )?;
        let ids = &ids[..self.bindings.len()];
        #[cfg(feature = "lab")]
        if let Some(client) = remote {
            return client.dispatch(program, self.threads, groups, ids);
        }
        let result = self.dispatch_ids(raw, program, ids, groups, 1);
        if result.is_err() && material.fill_sources11(raw, &self.bindings, ids)? {
            return self.dispatch_ids(raw, program, ids, groups, 1);
        }
        result
    }
    pub(super) fn dispatch_ids(
        &self,
        raw: *mut c_void,
        program: u32,
        ids: &[u32],
        groups: [u32; 3],
        repeats: u32,
    ) -> Result<()> {
        if ids.len() != self.bindings.len() || ids.is_empty() {
            return Err("D3D11 compute binding count".into());
        }
        check(
            unsafe {
                black_gpu_compute11(
                    raw,
                    program,
                    self.words.as_ptr(),
                    self.words.len() * 4,
                    self.bindings.as_ptr(),
                    self.bindings.len() as u32,
                    ids.as_ptr(),
                    groups[0],
                    groups[1],
                    groups[2],
                    repeats,
                )
            },
            "compute dispatch",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_limits() {
        assert!(validate_dispatch([8, 8, 1], [512, 512, 1]).is_ok());
        assert!(validate_dispatch([8, 8, 8], [32, 32, 32]).is_ok());
        assert!(validate_dispatch([8, 8, 8], [65535; 3]).is_err());
        assert!(validate_dispatch([1; 3], [65536, 1, 1]).is_err());
        for threads in [[8, 8, 17], [1, 1, 65], [0, 1, 1], [u32::MAX; 3]] {
            assert!(validate_dispatch(threads, [1; 3]).is_err());
        }
    }
}
