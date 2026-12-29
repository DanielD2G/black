use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Draw,
    DrawIndexed,
    Dispatch,
}

#[derive(Clone)]
pub(super) struct Signature {
    arguments: std::sync::Arc<[[u32; 4]]>,
    root: Option<roots::InputSignature>,
    size: u32,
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
        if !(1..=128).contains(&count) || args == 0 || node > 1 || !stride.is_multiple_of(4) {
            return Ok(dxgi::INVALID_ARG);
        }
        img.offset(args, count as usize * 16)?;
        let mut arguments = Vec::with_capacity(count as usize - 1);
        let last = args + u64::from(count - 1) * 16;
        let (action, mut size) = match words::<1>(img, last)?[0] {
            0 => (Action::Draw, 16),
            1 => (Action::DrawIndexed, 20),
            2 => (Action::Dispatch, 12),
            9 | 10 => return Ok(0x80004001),
            _ => return Ok(dxgi::INVALID_ARG),
        };
        let layout = if root == 0 {
            None
        } else {
            let Ok(signature) = self.gpu12.roots.compute_signature(root) else {
                return Ok(dxgi::INVALID_ARG);
            };
            Some(signature)
        };
        let mut needs_root = false;
        for ptr in (args..last).step_by(16) {
            let arg @ [kind, slot, offset, n] = words(img, ptr)?;
            // Records are tightly packed, including GPU addresses following a single DWORD.
            size += match kind {
                3 if action != Action::Dispatch && (slot as usize) < d3d11::STREAMS => 16,
                4 if action == Action::DrawIndexed => 16,
                5..=8 | 11 => {
                    let len = if kind == 11 { 1 } else { n };
                    if !layout
                        .as_ref()
                        .is_some_and(|l| l.accepts_argument(slot as usize, kind, offset, len))
                    {
                        return Ok(dxgi::INVALID_ARG);
                    }
                    needs_root = true;
                    match kind {
                        5 => 4 * n,
                        11 => 0,
                        _ => 8,
                    }
                }
                _ => return Ok(dxgi::INVALID_ARG),
            };
            arguments.push(arg);
        }
        if stride < size || needs_root != layout.is_some() {
            return Ok(dxgi::INVALID_ARG);
        }
        let p = img.offset(iid, 16)?;
        if !Indirect.supports(u128::from_le_bytes(img.mem[p..p + 16].try_into().unwrap())) {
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
        let signature = Signature {
            arguments: arguments.into(),
            root: layout,
            size,
            action,
            stride,
            refs: 1,
        };
        (self.gpu12.converter.index).know_signature(ptr, Some(signature.clone()));
        self.gpu12.signatures.insert(ptr, signature);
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
            g.converter.index.know_signature(ptr, None);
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
fn device_methods_cover_every_device10_slot_and_identify_failures() {
    let mut slots = [false; 79];
    for &(slot, name, _) in Device.methods().iter().chain(OBJECT_METHODS) {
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
    assert_eq!(device_slot("SetStablePowerState"), Some(40));
    assert_eq!(
        sys.d3d12("SetStablePowerState", &cpu, &mut image).unwrap(),
        0x80004001
    );
}

#[repr(C)]
#[derive(Default)]
pub(super) struct View {
    pub(super) heap: *mut c_void,
    pub(super) offset: u64,
    pub(super) upload: *const u8,
}

unsafe extern "C" {
    fn black_indirect_prepare12(
        raw: *mut c_void,
        args: View,
        count: View,
        rows: u32,
        stride: u32,
        bytes: u32,
        bound: u32,
        layout: u32,
    ) -> i32;
    fn black_indirect_finish12(raw: *mut c_void);
}

pub(super) struct GpuBatch {
    pub(super) command: Command,
    pub(super) layout: u32,
    pub(super) bound: u32,
    pub(super) primary: bool,
}

enum Plan {
    Device(GpuBatch),
    Expand {
        state: pipeline::Recording,
        bindings: roots::Bindings,
        local: bool,
    },
}

pub(super) struct Batch {
    signature: Signature,
    args: memory::UploadSlice,
    count: Option<memory::UploadSlice>,
    max: u32,
    plan: Plan,
    pub(super) primary: bool,
}

/// The arguments of ExecuteIndirect. The buffers hold the commands.
#[derive(Clone, Copy)]
pub(crate) struct Call {
    pub(super) signature: u64,
    pub(super) max: u32,
    pub(super) args: (u64, u64),
    pub(super) count: (u64, u64),
}

impl Call {
    fn new(cpu: &Cpu, [offset, counter, start]: [u64; 3]) -> Self {
        Self {
            signature: cpu.gpr[2],
            max: cpu.gpr[8] as u32,
            args: (cpu.gpr[9], offset),
            count: (counter, start),
        }
    }

    pub(super) fn load(image: &Image, cpu: &Cpu) -> Result<Self> {
        let sp = cpu.gpr[4];
        let word = |i: u64| image.read64(sp + 40 + 8 * i);
        Ok(Self::new(cpu, [word(0)?, word(1)?, word(2)?]))
    }

    pub(crate) fn capture(cpu: &Cpu) -> Option<Self> {
        let words: [u32; 6] = batch_args::read(&cpu.fast, cpu.gpr[4].checked_add(40)?)?;
        let word = |i: usize| u64::from(words[2 * i]) | u64::from(words[2 * i + 1]) << 32;
        Some(Self::new(cpu, [word(0), word(1), word(2)]))
    }
}

impl Graphics {
    pub(super) fn record_indirect(&mut self, call: Call) -> CallResult<()> {
        let max = call.max;
        if max == 0 {
            return Ok(());
        }
        let sig = self
            .signatures
            .get(&call.signature)
            .cloned()
            .ok_or("invalid D3D12 command signature")?;
        let compute = sig.action == Action::Dispatch;
        let kind = self.lists[&self.current].kind;
        if kind == 3 || (kind == 2 && !compute) {
            return Err("D3D12 ExecuteIndirect on incompatible list".into());
        }
        if !compute {
            self.check_attachments()?;
        }
        let list = &self.lists[&self.current];
        if sig
            .root
            .as_ref()
            .is_some_and(|layout| !self.roots.matches(layout, compute))
        {
            return Err("incompatible D3D12 indirect root signature".into());
        }
        let size = u64::from(sig.stride) * u64::from(max - 1) + u64::from(sig.size);
        let args = self.memory.argument_slice(call.args.0, call.args.1, size)?;
        let count = if call.count.0 != 0 {
            Some(self.memory.argument_slice(call.count.0, call.count.1, 4)?)
        } else {
            None
        };
        let local =
            args.local(&self.memory) || count.as_ref().is_some_and(|v| v.local(&self.memory));
        if !compute && !local && sig.arguments.is_empty() {
            return self.uploaded_draws(&call);
        }
        // The native scratch buffer holds 65536 rows. Larger ranges use
        // expansion, which reads the actual count before the arguments.
        if local
            && max <= 65536
            && sig.arguments.is_empty()
            && let Some(gpu) = self.pipeline.gpu_indirect_plan(
                self.raw,
                &mut self.roots,
                &mut self.memory,
                sig.action,
            )?
        {
            let primary = gpu.primary;
            return self.record(Command::Indirect(Box::new(Batch {
                signature: sig.clone(),
                args,
                count,
                max,
                plan: Plan::Device(gpu),
                primary,
            })));
        }
        // Expanding a compound DEFAULT signature may submit the command buffer
        // for readback. Split any active query before that submission.
        if local && let Some(scope) = &list.occlusion {
            scope.split();
        }
        let (state, primary) = self.pipeline.snapshot();
        let batch = Box::new(Batch {
            signature: sig.clone(),
            args,
            count,
            max,
            plan: Plan::Expand {
                state,
                bindings: self.roots.snapshot(),
                local,
            },
            primary: !compute && primary,
        });
        self.after_indirect(&batch.signature)?;
        self.record(Command::Indirect(batch))
    }

    /// Only bindings named by the signature become null or zero for what follows.
    pub(super) fn after_indirect(&mut self, sig: &Signature) -> Result<()> {
        self.apply_arguments(sig, None, 0).map(drop)
    }

    fn apply_arguments<'a>(
        &mut self,
        sig: &Signature,
        row: Option<&'a [u8]>,
        index: u32,
    ) -> Result<&'a [u8]> {
        let mut bytes = row.unwrap_or_default();
        let compute = sig.action == Action::Dispatch;
        let mut values = [0u32; 64];
        for &[kind, slot, offset, n] in sig.arguments.iter() {
            let words = match kind {
                3 | 4 => 4,
                5 => n as usize,
                11 => 0,
                _ => 2,
            };
            if row.is_some() {
                let (data, rest) = bytes.split_at(words * 4);
                for (dst, src) in values.iter_mut().zip(data.as_chunks::<4>().0) {
                    *dst = u32::from_le_bytes(*src);
                }
                bytes = rest;
            }
            let va = u64::from(values[0]) | (u64::from(values[1]) << 32);
            match kind {
                3 => self.vertex_view(slot as usize, va, values[2], values[3])?,
                4 => self.index_view(va, values[2], values[3])?,
                11 => self
                    .roots
                    .set_argument(compute, slot as usize, offset as usize, &[index]),
                _ => {
                    if kind != 5
                        && va != 0
                        && !self.gpu_address(
                            va,
                            if kind == 6 { 1 } else { 4 },
                            if kind == 6 { 256 } else { 4 },
                        )
                    {
                        return Err("invalid D3D12 indirect root address".into());
                    }
                    self.roots.set_argument(
                        compute,
                        slot as usize,
                        offset as usize,
                        &values[..words],
                    );
                }
            }
        }
        Ok(bytes)
    }

    pub(super) fn execute_indirect(&mut self, batch: &Batch, image: &dyn Guest) -> Result<bool> {
        let Plan::Expand {
            state,
            bindings,
            local,
        } = &batch.plan
        else {
            return Err("unprepared D3D12 indirect device batch".into());
        };
        let local = *local;
        if local {
            self.queries.pause()?;
        }
        let joined = batch
            .count
            .as_ref()
            .filter(|_| local)
            .and_then(|counter| batch.args.with_counter(counter));
        let (data, start, n) = if let Some((span, start, index)) = joined {
            let data = span.arguments(self.raw, &mut self.memory, image)?;
            let count = u32::from_le_bytes(data[index..index + 4].try_into().unwrap());
            if count == 0 {
                return Ok(true);
            }
            (data, start, batch.max.min(count))
        } else {
            let n = match &batch.count {
                Some(view) => batch.max.min(u32::from_le_bytes(
                    view.arguments(self.raw, &mut self.memory, image)?
                        .as_ref()
                        .try_into()
                        .unwrap(),
                )),
                None => batch.max,
            };
            if n == 0 {
                return Ok(batch.count.as_ref().is_some_and(|v| v.local(&self.memory)));
            }
            let size = u64::from(batch.signature.stride) * u64::from(n - 1)
                + u64::from(batch.signature.size);
            let data = batch
                .args
                .prefix(size)
                .arguments(self.raw, &mut self.memory, image)?;
            (data, 0, n)
        };
        let mut state = state.replay();
        let mut bindings = bindings.replay();
        self.pipeline.swap_state(&mut state);
        self.roots.swap_bindings(&mut bindings);
        let result = self.expand_indirect(&batch.signature, &data[start..], n, image);
        self.pipeline.swap_state(&mut state);
        self.roots.swap_bindings(&mut bindings);
        Ok(result?
            || matches!(data, std::borrow::Cow::Owned(_))
            || batch.count.as_ref().is_some_and(|v| v.local(&self.memory)))
    }

    fn expand_indirect(
        &mut self,
        sig: &Signature,
        data: &[u8],
        n: u32,
        image: &dyn Guest,
    ) -> Result<bool> {
        let mut commands = Vec::with_capacity(n.min(256) as usize);
        let mut work = 0u64;
        for (i, row) in data
            .chunks(sig.stride as usize)
            .take(n as usize)
            .enumerate()
        {
            let bytes = self.apply_arguments(sig, Some(row), i as u32)?;
            let mut fields = [0u32; 5];
            for (dst, src) in fields.iter_mut().zip(bytes.as_chunks::<4>().0) {
                *dst = u32::from_le_bytes(*src);
            }
            if sig.action == Action::Dispatch {
                let groups = [fields[0], fields[1], fields[2]];
                if let Some(dispatch) = self.pipeline.dispatch(&mut self.roots, groups)? {
                    commands.push(Command::Dispatch(dispatch));
                }
            } else {
                work = work.saturating_add(u64::from(fields[0]) * u64::from(fields[1]));
                if work > 1 << 26 {
                    return Err("D3D12 indirect draw batch exceeds execution limits".into());
                }
                if let Some(cmd) = self.pipeline.indirect_draw(
                    &mut self.roots,
                    &mut self.memory,
                    sig.action == Action::DrawIndexed,
                    &fields,
                )? {
                    commands.push(cmd);
                }
            }
        }
        self.execute_batch(image, &commands)
    }
}

// Drop on every exit, including a failed descriptor or render-target check.
// The GPU command runs in the enclosing list, with no extra upload or tile sync.
pub(super) struct Prepared<'a> {
    raw: *mut c_void,
    pub(super) command: &'a Command,
}

impl Drop for Prepared<'_> {
    fn drop(&mut self) {
        unsafe { black_indirect_finish12(self.raw) };
    }
}

impl Batch {
    pub(super) fn device_draw(&self) -> bool {
        matches!(self.plan, Plan::Device(_)) && self.signature.action != Action::Dispatch
    }

    pub(super) fn prepare(
        &self,
        raw: *mut c_void,
        memory: &mut memory::Memory,
        image: &dyn Guest,
    ) -> Result<Option<Prepared<'_>>> {
        let Plan::Device(gpu) = &self.plan else {
            return Ok(None);
        };
        let args = self.args.device_view(memory, image)?;
        let count = self
            .count
            .as_ref()
            .map(|v| v.device_view(memory, image))
            .transpose()?
            .unwrap_or_default();
        vk(
            unsafe {
                black_indirect_prepare12(
                    raw,
                    args,
                    count,
                    self.max,
                    self.signature.stride,
                    self.signature.size,
                    gpu.bound,
                    gpu.layout,
                )
            },
            "prepare indirect commands",
        )?;
        Ok(Some(Prepared {
            raw,
            command: &gpu.command,
        }))
    }
}
