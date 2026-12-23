use super::*;
use std::sync::{Arc, Mutex, OnceLock, Weak};

mod publisher;
pub(super) use publisher::{Publisher, Source};

// Detached jobs can cross threads. Only the dispatcher updates the VM cache.
type Pending<T> = [Weak<Request<T>>; 32];
pub(super) struct Translator<T = arm::Batch>(Arc<Mutex<Pending<T>>>);

impl<T> Default for Translator<T> {
    fn default() -> Self {
        Self(Default::default())
    }
}

struct Request<T> {
    ip: u64,
    bytes: Vec<u8>,
    split: bool,
    result: OnceLock<Result<T>>,
}

impl<T: Send + Sync + 'static> Translator<T> {
    pub(super) fn job_with(
        &self,
        ip: u64,
        bytes: &[u8],
        split: bool,
        compile: fn(u64, &[u8], bool) -> Result<T>,
        install: fn(&mut Vm<'_>, u64, &T) -> Result<()>,
    ) -> HostJob {
        // Image::code caps the snapshot at 1024 bytes, including lookahead.
        let bytes = bytes.to_vec();
        let pending = self.0.clone();
        Box::new(move || {
            // Never take this mutex under the world lock. Collisions may cost
            // an extra compile, but unrelated requests never wait on emission.
            let request = {
                let mut pending = pending.lock().unwrap();
                let index = (ip ^ (ip >> 5) ^ (ip >> 12)) as usize % pending.len();
                let slot = &mut pending[index];
                slot.upgrade()
                    .filter(|r| r.ip == ip && r.split == split && r.bytes == bytes)
                    .unwrap_or_else(|| {
                        let r = Arc::new(Request {
                            ip,
                            bytes,
                            split,
                            result: OnceLock::new(),
                        });
                        *slot = Arc::downgrade(&r);
                        r
                    })
            };
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            let started = std::time::Instant::now();
            request
                .result
                .get_or_init(|| compile(ip, &request.bytes, split));
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            let elapsed = started.elapsed();
            Box::new(move |vm| {
                // A rewrite, unmap or remap can race even a failed decode.
                // Retry at dispatch and report only errors for current bytes.
                if !matches_source(vm, ip, split, &request.bytes) {
                    return Ok(());
                }
                let output = request
                    .result
                    .get()
                    .unwrap()
                    .as_ref()
                    .map_err(Clone::clone)?;
                #[cfg(any(target_os = "android", black_mac_vulkan))]
                if let Some(load) = &mut vm.sys.load {
                    load.frame12.translate(elapsed);
                    load.frame11.translate(elapsed);
                }
                install(vm, ip, output)
            })
        })
    }
}

fn matches_source(vm: &Vm<'_>, ip: u64, split: bool, bytes: &[u8]) -> bool {
    vm.ip == ip
        && vm.split_stores == split
        && vm.image.code(ip).is_ok_and(|current| {
            current.starts_with(bytes) || fetch::spans_match(&vm.image, ip, current, bytes)
        })
}

impl Translator {
    pub(super) fn job(&self, ip: u64, bytes: &[u8], split: bool) -> HostJob {
        self.job_with(
            ip,
            bytes,
            split,
            |ip, bytes, split| {
                crate::tso::with_mode(crate::tso::for_threads(true), || {
                    arm::compile(ip, bytes, split, None)
                })
            },
            Self::install,
        )
    }

    pub(super) fn job_shared(
        &self,
        ip: u64,
        bytes: &[u8],
        split: bool,
        generation: u64,
        destinations: &crate::native::Destinations,
    ) -> HostJob {
        let Some(entry) = destinations.claim(ip, generation, split, bytes) else {
            return self.job(ip, bytes, split);
        };
        Box::new(move || {
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            let started = std::time::Instant::now();
            let _ = entry.compile();
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            let elapsed = started.elapsed();
            Box::new(move |vm| {
                if vm
                    .image
                    .code_watch()
                    .changed_since(generation, 0..vm.image.jit_len() as u64)
                    || !matches_source(vm, ip, split, entry.bytes())
                {
                    return Ok(());
                }
                let batch = entry.compiled()?;
                #[cfg(any(target_os = "android", black_mac_vulkan))]
                if let Some(load) = &mut vm.sys.load {
                    load.frame12.translate(elapsed);
                    load.frame11.translate(elapsed);
                }
                Self::install(vm, ip, batch)
            })
        })
    }

    fn install(vm: &mut Vm<'_>, ip: u64, batch: &arm::Batch) -> Result<()> {
        let bytes = vm.image.code(ip)?;
        if vm.cache.get(&ip).is_none_or(|b| {
            !bytes.starts_with(&b.bytes) && !fetch::spans_match(&vm.image, ip, bytes, &b.bytes)
        }) {
            let block = batch.publish_one(&mut vm.pages)?;
            vm.install_block(ip, block);
        }
        // Re-enter ordinary dispatch to arm watches and publish only
        // this thread's link, after the usual cache-hit validation.
        vm.table.unlink(ip);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::vm;

    #[test]
    fn duplicate_jobs_install_once_and_dispatch_normally() {
        let mut v = vm(&[0xb8, 42, 0, 0, 0, 0xc3]);
        let ip = v.image.entry;
        v.ip = ip;
        let job = || v.translator.job(ip, v.image.code(ip).unwrap(), false);
        let first = std::thread::spawn(job()).join().unwrap();
        let second = job()();
        first(&mut v).unwrap();
        second(&mut v).unwrap();
        assert_eq!(v.compiled, 1);
        assert_eq!(v.run(), Ok(42));
    }

    #[test]
    fn detached_memory_access_retains_the_faulting_guest_pc() {
        // nop; mov rax,[rsi]; ret. RSI points into the unmapped null page.
        let mut v = vm(&[0x90, 0x48, 0x8b, 0x06, 0xc3]);
        let ip = v.image.entry;
        v.ip = ip;
        v.translator.job(ip, v.image.code(ip).unwrap(), false)()(&mut v).unwrap();
        assert!(v.run().is_err());
        assert_eq!((v.ip, v.cpu.fault, v.cpu.completed), (ip + 1, 0, 1));
    }

    #[test]
    fn shared_jobs_reject_old_epochs_even_when_identical_bytes_are_rearmed() {
        let mut v = vm(&[0xb8, 42, 0, 0, 0, 0xc3]);
        let bank = crate::native::Destinations::enabled();
        let ip = v.image.entry;
        v.ip = ip;
        let job = |v: &super::Vm<'_>| {
            v.translator.job_shared(
                ip,
                v.image.code(ip).unwrap(),
                false,
                v.table.generation,
                &bank,
            )
        };
        assert!(v.table.track(&v.image, ip..ip + 6));
        let stale = job(&v);
        v.invalidate_code(ip..ip + 1);
        assert!(v.table.track(&v.image, ip..ip + 6));
        let fresh = job(&v);
        std::thread::spawn(stale).join().unwrap()(&mut v).unwrap();
        assert_eq!(v.compiled, 0);
        fresh()(&mut v).unwrap();
        job(&v)()(&mut v).unwrap();
        assert_eq!(v.compiled, 1);
        assert_eq!(v.run(), Ok(42));
    }

    #[test]
    fn shared_jobs_revalidate_unwatched_bytes_and_decode_errors() {
        for bytes in [[0xb0, 7, 0xc3], [0x0f, 0x0b, 0xc3]] {
            let mut v = vm(&bytes);
            let bank = crate::native::Destinations::enabled();
            let ip = v.image.entry;
            v.ip = ip;
            let stale = v.translator.job_shared(
                ip,
                v.image.code(ip).unwrap(),
                false,
                v.table.generation,
                &bank,
            )();
            v.image.put64(ip, 0xc30000002ab8).unwrap();
            stale(&mut v).unwrap();
            assert_eq!(v.compiled, 0);
            assert_eq!(v.run(), Ok(42));
        }
    }

    #[test]
    fn rewrite_discards_stale_code_and_stale_error() {
        for code in [[0xb0, 7, 0xc3], [0x0f, 0x0b, 0xc3]] {
            let mut v = vm(&code);
            let ip = v.image.entry;
            v.ip = ip;
            let finish = v.translator.job(ip, v.image.code(ip).unwrap(), false)();
            v.image.put64(ip, 0xc30000002ab8).unwrap();
            finish(&mut v).unwrap();
            assert_eq!(v.compiled, 0);
            assert_eq!(v.run(), Ok(42));
        }
    }
}
