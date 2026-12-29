use super::*;

impl Vm<'_> {
    // A sequence of command-recording methods does not run guest callbacks,
    // remap memory, or change the set of import tokens. Stay on the serial
    // dispatcher and reuse translated continuations while these facts hold.
    // A different token, expired code watch or exceptional exit returns to
    // ordinary dispatch before the next guest instruction.
    #[inline(never)]
    pub(super) fn continue_commands(&mut self, limit: u64) -> Result<bool> {
        if limit != u64::MAX
            || self.scheduler.until != u64::MAX
            || self.scheduler.concurrent
            || self.depth != 0
            || !self.chain
            || self.split_stores
            || self.profile.is_some()
            || self.recent.is_some()
            || self.cancel.is_some()
            || self.samples.next_exit != u64::MAX
            || !self.tier2_imports_enabled()
            || self.cpu.dirty != 0
            || self.cpu.trap != 0
        {
            return Ok(self.chain);
        }
        let Some(flow) = &mut self.tier2 else {
            return Ok(self.chain);
        };
        self.cpu.fast.kernel = 0;
        self.cpu.avx = self.avx;
        self.cpu.pause_switch = false;
        let mut returning = true;
        for _ in 0..128 {
            let Some(flight) =
                flow.continuation(&mut self.image, &mut self.cpu, self.ip, &mut self.table)
            else {
                break;
            };
            self.returns += 1;
            self.cpu.remaining = u64::MAX - self.blocks;
            let budget = self.cpu.remaining;
            // The serial VM owns the pinned state and all mappings until
            // the invocation returns. The command handlers run afterwards.
            let next = unsafe { flight.run() };
            transitions::resume();
            transitions::flight(2, self.ip, next, self.cpu.jit.calls);
            flow.complete(self.image.tid, &mut self.cpu, next);
            self.blocks += budget - self.cpu.remaining;
            self.steps = self.cpu.steps;
            self.ip = next;
            returning = false;
            if self.cpu.trap & 255 == crate::jit2::service::TAG {
                self.service()?;
                return Ok(false);
            }
            if self.cpu.trap == 4 {
                self.cpu.trap = 0;
                break;
            }
            if next < crate::pe::IMPORTS {
                // On mixed executable pages a store ends the fragment.
                // The next iteration rechecks bytes before resuming.
                if flow.isolated_continuation() && next != RETURN {
                    continue;
                }
                break;
            }
            if next == RETURN {
                break;
            }
            let Some((name, route)) = self.imports.cached(next) else {
                break;
            };
            let result = match route {
                Route::D3d11(op) => {
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    let value = self.sys.context_call11(op, &self.cpu, &self.image)?;
                    (ret, value)
                }
                Route::D3d12(op) => {
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    if !self.sys.gpu12.record_command(op, &self.cpu, &self.image)? {
                        break;
                    }
                    (ret, 0)
                }
                _ => break,
            };
            transitions::import(name);
            self.returns += 1;
            self.blocks += 1;
            self.calls += 1;
            self.cpu.gpr[0] = result.1;
            self.cpu.gpr[4] += 8;
            self.ip = result.0;
            returning = true;
        }
        Ok(returning)
    }

    pub(super) fn graphics_job(&mut self, name: &str) -> Result<Option<HostJob>> {
        let job = match self.sys.prepare_graphics(name, &self.cpu, &self.image) {
            Ok(Some(job)) => job,
            Ok(None) => return Ok(None),
            Err(cause) => {
                let value = self.excuse_graphics(cause, false)?.unwrap_or_default();
                return Ok(Some(Box::new(move || {
                    Box::new(move |vm| vm.finish_host_call(value))
                })));
            }
        };
        Ok(Some(Box::new(move || {
            let done = job.run();
            Box::new(move |vm| {
                let waiting = !done.advances();
                match done.finish(&mut vm.sys) {
                    Ok(true) => vm.finish_host_call(0)?,
                    Ok(false) => {}
                    Err(cause) => {
                        if let Some(value) = vm.excuse_graphics(cause, waiting)? {
                            vm.finish_host_call(value)?;
                        }
                    }
                }
                vm.finish_graphics_frame()?;
                Ok(())
            })
        })))
    }

    /// What the program gets from the graphics call that is running, which failed outside the dispatcher.
    #[cold]
    fn excuse_graphics(&mut self, cause: String, waiting: bool) -> Result<Option<u64>> {
        let (name, ..) = self.imports.resolve(self.ip, &self.image, &self.sys)?;
        self.sys
            .survey_job(name, cause, waiting, &self.cpu, &mut self.image)
    }

    pub(super) fn finish_graphics_frame(&mut self) -> Result<bool> {
        let Some(load) = &mut self.sys.load else {
            return Ok(false);
        };
        if !load.frame11.pending && !load.frame12.pending {
            return Ok(false);
        }
        let counters = [
            self.steps,
            self.blocks,
            self.returns,
            load.calls.entered,
            self.compiled,
        ];
        let cached = self.cache.len();
        let mappings = self.image.windows.len();
        let mut done = false;
        let (api, frame) = if load.frame11.pending {
            (11, load.frame11.next_count())
        } else {
            (12, load.frame12.next_count())
        };
        let mut boundary = false;
        if let Some(replay) = &mut load.replay {
            let count = frame;
            let (cut, end) = replay.advance(std::time::Instant::now(), load.started, count);
            if cut {
                let [executed, fallback, cached] = crate::jit2::stats::replay_snapshot();
                let acquisitions = load.world.replay_acquisitions();
                eprintln!(
                    "compat bench counters count={count} acquisitions={acquisitions} executed={executed} fallback={fallback} cached={cached}"
                );
            }
            if load.frame11.pending {
                load.frame11.force_close = cut;
            } else {
                load.frame12.force_close = cut;
            }
            done = end;
            boundary = cut;
        }
        // BLACK_WORLD_SITES=1 reports who takes the dispatcher during live play.
        static SITES: std::sync::LazyLock<bool> =
            std::sync::LazyLock::new(|| std::env::var("BLACK_WORLD_SITES").as_deref() == Ok("1"));
        boundary |= *SITES && frame.is_multiple_of(600);
        load.world.boundary(api, frame, boundary);
        let replay = load.replay.is_some();
        let (api, count) = if load.frame11.pending {
            (11, load.frame11.finish(counters, cached, mappings))
        } else {
            (12, load.frame12.finish(counters, cached, mappings))
        };
        if count != 0 {
            load.close_cpu(api, count, self.image.tid);
            if api == 12 {
                self.fast.report_recording(self.image.tid, count);
            }
            self.sample_window(api, count);
        }
        if replay {
            self.sys.update_pad(0, None);
            if done {
                eprintln!("compat bench complete=1 count={count}");
                self.sys.termination = Some(0);
                return Err("benchmark complete".into());
            }
        }
        Ok(count != 0)
    }
}
