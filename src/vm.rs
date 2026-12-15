#[cfg(test)]
mod alias_tests;
mod apc;
#[cfg(all(target_os = "android", feature = "apk"))]
mod apk;
mod cpu_id;
mod crt;
mod dll;
mod events;
mod exception;
pub(crate) use exception::instruction_exception;
mod exit;
mod far;
mod fetch;
pub(crate) use far::far_transfer;
mod imports;
mod jump;
mod once;
mod profile;
mod recent;
pub(crate) mod strings;
mod threads;
mod wave;
mod windows;
use crate::win::load::Switch;
use crate::win::sync::LockOp;
pub use crate::win::xinput::{HidBus, HidMode, HidPad};
use crate::{
    arm::{self, Block},
    native::{Cpu, Dispatch},
    pe::{Image, RETURN, Result},
};
use iced_x86::{Decoder, DecoderOptions, Mnemonic};
use imports::Route;
use std::collections::{HashMap, VecDeque};

#[derive(Default)]
pub struct ClockTrace {
    pub values: Vec<(u64, u64)>,
    pub replay: bool,
    pub pos: usize,
}
impl ClockTrace {
    fn sample(&mut self, ip: u64, value: u64) -> Result<u64> {
        if !self.replay {
            if self.values.len() >= 1 << 20 {
                return Err("benchmark input limit".into());
            }
            self.values.push((ip, value))
        }
        let (site, value) = self
            .values
            .get(self.pos)
            .copied()
            .ok_or("unexpected clock call")?;
        if ip != site {
            return Err("clock call order diverged".into());
        }
        self.pos += 1;
        Ok(value)
    }
}
const CACHE_SLOTS: usize = 65536;
const CACHE_BYTES: usize = 64 << 20;

#[derive(Default)]
struct CachePressure {
    seen: std::collections::HashSet<u64>,
    samples: u8,
    repeated: u8,
    expanded: bool,
}
impl CachePressure {
    fn slots(&self) -> usize {
        // Small blocks can exhaust the FIFO before reaching the byte budget.
        if self.expanded {
            CACHE_SLOTS * 2
        } else {
            CACHE_SLOTS
        }
    }

    fn budget(&mut self, address: u64) -> usize {
        if self.expanded {
            return CACHE_BYTES;
        }
        // Sample one in sixteen translated addresses, including unaligned x86 branch targets.
        if address.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 60 == 0 {
            if self.seen.len() == 8192 {
                self.seen.clear();
            }
            self.samples += 1;
            self.repeated += u8::from(!self.seen.insert(address));
            if self.repeated >= 64 {
                self.expanded = true;
                self.seen = Default::default();
                return CACHE_BYTES;
            }
            if self.samples == 128 {
                self.samples = 0;
                self.repeated = 0;
            }
        }
        12 << 20
    }
}

#[derive(Clone, Copy)]
enum ConditionOp {
    Wake { all: bool, by_address: bool },
    SleepCs,
    SleepSrw,
    WaitAddress,
}

impl ConditionOp {
    fn parse(op: &str) -> Option<Self> {
        Some(match op {
            "WakeConditionVariable" | "WakeAllConditionVariable" => Self::Wake {
                all: op == "WakeAllConditionVariable",
                by_address: false,
            },
            "WakeByAddressSingle" | "WakeByAddressAll" => Self::Wake {
                all: op == "WakeByAddressAll",
                by_address: true,
            },
            "SleepConditionVariableCS" => Self::SleepCs,
            "SleepConditionVariableSRW" => Self::SleepSrw,
            "WaitOnAddress" => Self::WaitAddress,
            _ => return None,
        })
    }

    fn preserves_code(self, image: &Image, cpu: &Cpu) -> bool {
        let data = |addr, len| !image.touches_code(addr, len, cpu.watch_end);
        match self {
            Self::Wake { .. } => return true,
            Self::SleepCs if !data(cpu.gpr[2], 24) => return false,
            Self::SleepSrw if !data(cpu.gpr[2], 8) => return false,
            _ => (),
        }
        data(image.teb + 0x68, 4)
    }
}

fn interface_detail_preserves_code(image: &Image, cpu: &Cpu) -> bool {
    let data = |ptr, bytes| ptr == 0 || !image.touches_code(ptr, bytes, cpu.watch_end);
    let optional = |offset, bytes| {
        cpu.gpr[4]
            .checked_add(offset)
            .and_then(|slot| image.read64(slot).ok())
            .is_some_and(|ptr| data(ptr, bytes))
    };
    let out = cpu.gpr[8];
    let capacity = cpu.gpr[9] as u32;
    // The path may be shorter than the supplied buffer. Check its entire mapping before ruling out aliases.
    data(image.teb + 0x68, 4)
        && optional(40, 4)
        && optional(48, 32)
        && (out == 0
            || (image.offset(out, capacity as usize).is_ok() && data(out, u64::from(capacity))))
}

fn transfer_preserves_code(
    parts: Option<(&str, &str)>,
    cpu: &Cpu,
    writes_data: impl Fn(u64, u64) -> bool,
) -> bool {
    match parts {
        Some((
            "user32.dll" | "kernelbase.dll",
            "CharPrevA" | "CharPrevW" | "CharPrevExA" | "CharNextA" | "CharNextW" | "CharNextExA",
        ))
        | Some(("kernel32.dll" | "kernelbase.dll", "IsDBCSLeadByte" | "IsDBCSLeadByteEx"))
        | Some(("shlwapi.dll", "CharNextWrapW" | "CharPrevWrapW")) => true,
        // ID3D11BlendState::GetDesc writes the largest D3D11 descriptor.
        Some(("d3d11.dll", "GetDesc")) => writes_data(cpu.gpr[2], 66 * 4),
        // Resource descriptors are the largest of the three GetDesc outputs.
        Some(("d3d12.dll", "GetDesc")) => writes_data(cpu.gpr[2], 56),
        Some(("d3d12.dll", "CopyDescriptorsSimple")) => {
            let count = u64::from(cpu.gpr[2] as u32);
            writes_data(cpu.gpr[8], count * crate::win::DESCRIPTOR_BYTES12)
        }
        Some((
            "d3d12.dll",
            "GetCPUDescriptorHandleForHeapStart" | "GetGPUDescriptorHandleForHeapStart",
        )) => writes_data(cpu.gpr[2], 8),
        Some(("ole32.dll", "Audio::GetBufferSize" | "Audio::GetCurrentPadding")) => {
            writes_data(cpu.gpr[2], 4)
        }
        Some(("ole32.dll", "Audio::GetBuffer")) => writes_data(cpu.gpr[8], 8),
        Some(("ole32.dll", "Audio::ReleaseBuffer")) => true,
        Some(("ntdll.dll", "RtlCompareMemory" | "RtlCompareMemoryUlong" | "memchr")) => true,
        Some(("ntdll.dll", "RtlZeroMemory" | "RtlFillMemory" | "RtlFillMemoryUlong")) => {
            writes_data(cpu.gpr[1], cpu.gpr[2])
        }
        Some((
            "ntdll.dll",
            "RtlCopyMemory"
            | "RtlCopyMemoryNonTemporal"
            | "RtlMoveMemory"
            | "memcpy"
            | "memmove"
            | "memset",
        )) => writes_data(cpu.gpr[1], cpu.gpr[8]),
        Some(("dinput8.dll", "DI::Poll" | "DI::Acquire" | "DI::Unacquire")) => true,
        Some(("dinput8.dll", "DI::GetDeviceState")) => {
            writes_data(cpu.gpr[8], u64::from(cpu.gpr[2] as u32))
        }
        _ => false,
    }
}

fn graphics_preserves_code(parts: Option<(&str, &str)>) -> bool {
    // Both swap chains publish GPU state and input without writing the guest image.
    matches!(
        parts,
        Some(("dxgi.dll", "GetCurrentBackBufferIndex"))
            | Some(("dxgi.dll", "Present" | "Present1"))
            | Some((
                "d3d11.dll",
                "VSSetShaderResources"
                    | "PSSetShaderResources"
                    | "CSSetShaderResources"
                    | "CSSetUnorderedAccessViews"
                    | "VSSetConstantBuffers"
                    | "PSSetConstantBuffers"
                    | "CSSetConstantBuffers"
                    | "VSSetSamplers"
                    | "PSSetSamplers"
                    | "CSSetSamplers"
                    | "RSSetViewports"
                    | "OMSetRenderTargets"
                    | "OMSetBlendState"
                    | "IASetVertexBuffers"
                    | "IASetInputLayout"
                    | "IASetPrimitiveTopology"
                    | "IASetIndexBuffer"
                    | "VSSetShader"
                    | "PSSetShader"
                    | "CSSetShader"
                    | "OMSetDepthStencilState"
                    | "RSSetState"
                    | "RSSetScissorRects"
                    | "ClearDepthStencilView"
                    | "Draw"
                    | "DrawIndexed"
                    | "DrawInstanced"
                    | "DrawIndexedInstanced"
                    | "Dispatch"
                    | "ClearRenderTargetView"
            ))
            | Some((
                "d3d12.dll",
                "ResetAllocator"
                    | "ResetList"
                    | "ListType"
                    | "Close"
                    // Execution reads Image. Readback bytes reach guest memory only through Map.
                    | "ExecuteCommandLists"
                    | "QueueWait"
                    | "QueueSignal"
                    | "FenceSignal"
                    | "GetCompletedValue"
                    | "SetEventOnCompletion"
                    | "GetGPUVirtualAddress"
                    | "GetDescriptorHandleIncrementSize"
            ))
    )
}

pub struct Vm<'a> {
    profile: Option<Box<profile::Profile>>,
    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    samples: profile::pc::Samples,
    events: events::Events,
    imports: imports::Cache,
    scheduler: threads::Scheduler,
    pub source: Option<&'a [u8]>,
    pub image: Image,
    pub cpu: Box<Cpu>,
    pub ip: u64,
    pub blocks: u64,
    pub steps: u64,
    pub avx: bool,
    pub chain: bool,
    pub returns: u64,
    table: Box<Dispatch>,
    pub calls: u64,
    pub compiled: u64,
    pub limit: u64,
    depth: u32,
    pub benchmark: Option<ClockTrace>,
    pub trace: bool,
    pub api_trace: bool,
    pub(crate) recent: Option<Box<recent::History>>,
    pub phase: String,
    sys: crate::win::System,
    pub pages: crate::native::Pages,
    pub split_stores: bool,
    order: VecDeque<u64>,
    pressure: CachePressure,
    cache_slots: usize,
    cache: HashMap<u64, Block>,
}
impl Vm<'_> {
    pub fn update_hid_pad(&mut self, index: u32, device: HidPad, report: &[u8]) -> Result<bool> {
        self.sys.update_hid_pad(index, device, report)
    }

    pub fn disconnect_hid_pad(&mut self, index: u32) -> bool {
        self.sys.disconnect_hid_pad(index)
    }

    #[cfg(test)]
    pub(crate) fn test_pad(&mut self, slot: u32, pad: crate::win::xinput::BlackPad) {
        self.sys.update_pad(slot, Some(pad));
    }

    pub fn new(image: Image) -> Self {
        let cpu = Cpu {
            mxcsr: 0x1f80,
            x87_control: 0x27f,
            watch_end: image.main_code_end(),
            gs: image.gs,
            teb: image.teb,
            nzcv: 1 << 29,
            parity: 1,
            ..Cpu::default()
        };
        Self {
            profile: None,
            #[cfg(any(target_os = "android", black_mac_vulkan, test))]
            samples: profile::pc::Samples::default(),
            events: Default::default(),
            imports: Default::default(),
            scheduler: threads::Scheduler::new(),
            source: None,
            sys: crate::win::System::new(&image),
            image,
            cpu: Box::new(cpu),
            ip: 0,
            avx: false,
            chain: true,
            returns: 0,
            table: Dispatch::new(),
            blocks: 0,
            steps: 0,
            calls: 0,
            compiled: 0,
            limit: 50000000,
            depth: 0,
            benchmark: None,
            trace: false,
            api_trace: false,
            recent: None,
            phase: String::new(),
            pages: crate::native::Pages::new(),
            split_stores: false,
            order: VecDeque::new(),
            pressure: Default::default(),
            cache_slots: 0,
            cache: HashMap::new(),
        }
    }
    pub fn run(&mut self) -> Result<u64> {
        let status = match self.run_guest() {
            Ok(status) => status,
            Err(error) => {
                // Non-returning process exits unwind every nested guest callback.
                let Some(code) = self.sys.termination.take() else {
                    return Err(error);
                };
                self.ip = RETURN;
                self.cpu.gpr[0] = u64::from(code);
                self.cpu.gpr[0]
            }
        };
        #[cfg(all(
            feature = "lab",
            any(black_mac_vulkan, all(target_os = "android", not(feature = "apk")))
        ))]
        if let Some(report) = self.sys.frame_report12()? {
            println!("display {report}");
        } else if let Some(report) = self.sys.frame_report()? {
            println!("display {report}");
        }
        Ok(status)
    }
    pub(crate) fn prepare_child(
        &mut self,
        setup: impl FnOnce(&mut crate::win::System, &mut Image) -> Result<()>,
    ) -> Result<()> {
        setup(&mut self.sys, &mut self.image)
    }

    fn run_guest(&mut self) -> Result<u64> {
        self.sys.process_avx = self.avx;
        if self.sys.is_child() {
            self.sys.child_checkpoint()?;
        } else {
            self.sys.mount_game()?;
            #[cfg(target_os = "android")]
            self.sys.attach_steam()?;
            self.sys.init_process_params(&mut self.image)?;
        }
        for (n, ip) in self.image.tls.clone().into_iter().enumerate() {
            self.phase = format!("tls[{n}]");
            self.cpu.gpr[1] = self.image.base;
            self.cpu.gpr[2] = 1;
            self.cpu.gpr[8] = 0;
            self.invoke(ip)?;
        }
        self.phase = "entry".into();
        self.cpu.gpr[1] = 0;
        self.cpu.gpr[2] = 0;
        let status = self.invoke(self.image.entry)?;
        self.crt_cleanup(false)?;
        self.cpu.gpr[0] = status;
        Ok(status)
    }
    fn invoke(&mut self, ip: u64) -> Result<u64> {
        self.cpu.watch_end = self.image.main_code_end();
        self.table.sync(&self.image);
        self.imports.clear();
        self.ip = ip;
        self.image.put64(self.image.stack, RETURN)?;
        self.cpu.gpr[4] = self.image.stack;
        self.dispatch()
    }
    fn search_guest(&mut self) -> Result<()> {
        let [key, base, count, size] = [
            self.cpu.gpr[1],
            self.cpu.gpr[2],
            self.cpu.gpr[8],
            self.cpu.gpr[9],
        ];
        let sp = self.cpu.gpr[4];
        let callback = self.image.read64(sp + 40)?;
        let frame = sp.checked_sub(48).ok_or("callback stack underflow")?;
        if self.depth >= 16
            || size == 0
            || count
                .checked_mul(size)
                .and_then(|n| base.checked_add(n))
                .is_none()
        {
            return Err("bsearch parameters".into());
        }
        let (mut low, mut high) = (0, count);
        let mut result = 0;
        while low < high {
            let mid = low + (high - low) / 2;
            let item = base + size * mid;
            self.cpu.gpr[1] = key;
            self.cpu.gpr[2] = item;
            self.cpu.gpr[4] = frame;
            self.image.put64(frame, RETURN)?;
            self.ip = callback;
            self.depth += 1;
            let value = self.dispatch();
            self.depth -= 1;
            match (value? as i32).cmp(&0) {
                std::cmp::Ordering::Less => high = mid,
                std::cmp::Ordering::Greater => low = mid + 1,
                std::cmp::Ordering::Equal => {
                    result = item;
                    break;
                }
            }
        }
        self.cpu.gpr[4] = sp + 8;
        self.cpu.gpr[0] = result;
        Ok(())
    }
    fn sort_guest(&mut self) -> Result<()> {
        let (base, count, size, callback) = (
            self.cpu.gpr[1],
            self.cpu.gpr[2] as usize,
            self.cpu.gpr[8] as usize,
            self.cpu.gpr[9],
        );
        let sp = self.cpu.gpr[4];
        let frame = sp.checked_sub(48).ok_or("callback stack underflow")?;
        if self.depth >= 16 || count > 1 << 20 || size == 0 {
            return Err("qsort budget".into());
        }
        let bytes = size
            .checked_mul(count)
            .filter(|n| *n <= 16 << 20)
            .ok_or("qsort byte count")?;
        let dest = self.image.writable(base, bytes)?;
        let mut offsets: Vec<_> = (0..count).map(|i| i * size).collect();
        self.depth += 1;
        let mut failure = None;
        offsets.sort_unstable_by(|&left, &right| {
            if failure.is_some() {
                return std::cmp::Ordering::Equal;
            }
            self.cpu.gpr[1] = base + left as u64;
            self.cpu.gpr[2] = base + right as u64;
            self.cpu.gpr[4] = frame;
            self.ip = callback;
            match self
                .image
                .put64(frame, RETURN)
                .and_then(|_| self.dispatch())
            {
                Ok(v) => (v as i32).cmp(&0),
                Err(e) => {
                    failure = Some(e);
                    std::cmp::Ordering::Equal
                }
            }
        });
        self.depth -= 1;
        if let Some(e) = failure {
            return Err(e);
        }
        let p = self.image.writable(base, bytes)?;
        if dest != p {
            return Err("qsort input moved".into());
        }
        let data = self.image.mem[p..p + bytes].to_vec();
        for (out, src) in self.image.mem[p..p + bytes]
            .chunks_exact_mut(size)
            .zip(offsets)
        {
            out.copy_from_slice(&data[src..src + size])
        }
        self.clear_links(profile::Flush::Sort);
        self.cpu.gpr[4] = sp + 8;
        Ok(())
    }
    fn initializers(&mut self, check: bool) -> Result<()> {
        if self.depth >= 16 {
            return Err("callback nesting limit".into());
        }
        let mut first = self.cpu.gpr[1];
        let end = self.cpu.gpr[2];
        if end < first || !(end - first).is_multiple_of(8) || end - first > 1024 * 1024 {
            return Err("invalid CRT initializer range".into());
        }
        let sp = self.cpu.gpr[4];
        let frame = sp.checked_sub(48).ok_or("callback stack underflow")?;
        self.cpu.gpr[0] = 0;
        while first < end {
            let callback = self.image.read64(first)?;
            first += 8;
            if callback == 0 {
                continue;
            }
            self.image.put64(frame, RETURN)?;
            self.cpu.gpr[4] = frame;
            self.ip = callback;
            self.depth += 1;
            let result = self.dispatch()?;
            self.depth -= 1;
            if check && result as u32 != 0 {
                break;
            }
            self.cpu.gpr[0] = 0;
        }
        self.cpu.gpr[4] = sp + 8;
        Ok(())
    }
    fn install_block(&mut self, address: u64, block: Block) {
        let bytes = self.pressure.budget(address);
        self.install_limited(address, block, self.pressure.slots(), bytes);
    }
    fn install_limited(&mut self, address: u64, block: Block, slots: usize, bytes: usize) {
        self.compiled += 1;
        self.cache_slots += block.slots;
        let changed = if let Some(old) = self.cache.insert(address, block) {
            self.cache_slots -= old.slots;
            true
        } else {
            self.order.push_back(address);
            false
        };
        let mut evicted = 0;
        while self.order.len() > 1
            && (self.cache_slots > slots || self.pages.active_bytes() > bytes)
        {
            let oldest = self.order.pop_front().unwrap();
            if oldest == address {
                // A rewritten block at the head may have grown since its first translation.
                self.order.push_back(address);
                continue;
            }
            self.table.unlink(oldest);
            self.cache_slots -= self.cache.remove(&oldest).unwrap().slots;
            evicted += 1;
        }
        if let Some(p) = self.profile.as_mut() {
            p.compiled(address, changed, evicted);
        }
    }

    #[inline(never)]
    fn condition_import(&mut self, op: ConditionOp) -> Result<bool> {
        self.blocks += 1;
        self.calls += 1;
        let ret = self.image.read64(self.cpu.gpr[4])?;
        self.cpu.gpr[0] = match op {
            ConditionOp::Wake { all, by_address } => {
                let addr = self.cpu.gpr[1];
                self.image.offset(addr, if by_address { 1 } else { 8 })?;
                if self.scheduler.blocked != 0 {
                    self.scheduler
                        .notify_condition(addr, all, by_address, self.blocks);
                }
                0
            }
            ConditionOp::SleepCs => {
                self.sys
                    .synchronize("SleepConditionVariableCS", &self.cpu, &mut self.image)?
            }
            ConditionOp::SleepSrw => {
                self.sys
                    .synchronize("SleepConditionVariableSRW", &self.cpu, &mut self.image)?
            }
            ConditionOp::WaitAddress => {
                self.sys
                    .synchronize("WaitOnAddress", &self.cpu, &mut self.image)?
            }
        };
        self.cpu.gpr[4] += 8;
        self.ip = ret;
        if let Some(wait) = self.sys.sync.pending.take() {
            self.rotate(Some(wait), Switch::Wait)?;
        } else {
            return Ok(self.chain);
        }
        Ok(false)
    }

    fn dispatch(&mut self) -> Result<u64> {
        #[cfg(any(target_os = "android", black_mac_vulkan, test))]
        let mut limit = self.limit.min(self.samples.next);
        #[cfg(not(any(target_os = "android", black_mac_vulkan, test)))]
        let mut limit = self.limit;
        let child = self.sys.is_child();
        if child {
            limit = limit.min(self.blocks.saturating_add(8192));
        }
        let mut resume = false;
        loop {
            let returning = std::mem::take(&mut resume);
            if self.ip == RETURN {
                if self.depth > 0 || self.image.tid == 1 {
                    break;
                }
                if self.rotate(None, Switch::Exit)? {
                    break;
                }
                continue;
            }
            if self.depth == 0 && self.blocks >= self.scheduler.until {
                self.parallel_slices(limit);
                self.rotate(None, Switch::Slice)?;
                continue;
            }
            if self.blocks >= limit {
                if child && self.blocks < self.limit {
                    self.sys.child_checkpoint()?;
                    limit = self.limit.min(self.blocks.saturating_add(8192));
                    continue;
                }
                #[cfg(any(target_os = "android", black_mac_vulkan, test))]
                if self.blocks < self.limit {
                    self.samples.hit(self.blocks, self.image.tid, self.ip);
                    limit = self.limit.min(self.samples.next);
                    continue;
                }
                return Err("dispatch limit".into());
            }
            self.returns += 1;
            if let Some(p) = self.profile.as_mut() {
                p.enter(self.ip);
            }
            if self.ip >= crate::pe::IMPORTS {
                if matches!(self.ip, apc::APC_RETURN | apc::IOCP_APC_RETURN) {
                    self.return_apc()?;
                    continue;
                }
                if self.ip == once::ONCE_RETURN {
                    self.return_once()?;
                    continue;
                }
                let index = ((self.ip - crate::pe::IMPORTS) / 16) as usize;
                if self.ip.is_multiple_of(16)
                    && let Some(&target) = self.sys.libraries.redirects.get(index)
                    && target != 0
                {
                    if let Some(p) = self.profile.as_mut() {
                        p.redirect();
                    }
                    self.ip = target;
                    continue;
                }
                let (name, route) = self.imports.resolve(self.ip, &self.image, &self.sys)?;
                #[cfg(black_inventory)]
                {
                    std::thread_local! {
                        static SEEN: std::cell::RefCell<std::collections::HashSet<std::rc::Rc<str>>> = std::cell::RefCell::default();
                    }
                    if SEEN.with(|s| s.borrow_mut().insert(name.clone())) {
                        eprintln!("black-inventory\t{name}");
                    }
                }
                if let Some(history) = self.recent.as_mut() {
                    history.record(self.calls, self.ip, self.image.tid);
                }
                if let Route::XInput(op) = route {
                    self.blocks += 1;
                    self.calls += 1;
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    if self.trace || self.api_trace {
                        eprintln!("call {name} from {ret:#x}");
                    }
                    if self.sys.xinput_call(&mut self.image, &mut self.cpu, op)? {
                        self.clear_links(profile::Flush::Pad);
                    }
                    self.ip = ret;
                    continue;
                }
                // Command recording reads the guest image through a shared reference.
                #[cfg(any(target_os = "android", black_mac_vulkan))]
                if matches!(route, Route::D3d12) && !self.trace && !self.api_trace {
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    let started = self.sys.load.as_ref().map(|_| std::time::Instant::now());
                    if self.sys.gpu12.record_command(
                        &name[imports::D3D12_PREFIX.len()..],
                        &self.cpu,
                        &self.image,
                    )? {
                        if let (Some(start), Some(load)) = (started, &mut self.sys.load) {
                            load.frame12.record(start.elapsed());
                        }
                        self.blocks += 1;
                        self.calls += 1;
                        self.cpu.gpr[0] = 0;
                        self.cpu.gpr[4] += 8;
                        self.ip = ret;
                        resume = self.chain;
                        continue;
                    }
                }
                if matches!(route, Route::Strlen) && !self.trace && !self.api_trace {
                    self.calls += 1;
                    self.blocks += 1;
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    self.cpu.gpr[0] =
                        crate::win::byte_string(&self.image, self.cpu.gpr[1], 1 << 20, None)?.len()
                            as u64;
                    self.cpu.gpr[4] += 8;
                    self.ip = ret;
                    resume = self.chain;
                    continue;
                }
                if let Route::Lock(op) = route
                    && !self.trace
                    && !self.api_trace
                    && !self
                        .image
                        .touches_code(self.cpu.gpr[1], op.bytes(), self.cpu.watch_end)
                {
                    self.blocks += 1;
                    self.calls += 1;
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    self.cpu.gpr[0] = self.sys.lock_call(op, self.cpu.gpr[1], &mut self.image)?;
                    self.cpu.gpr[4] += 8;
                    self.ip = ret;
                    if let Some(wait) = self.sys.sync.pending.take() {
                        self.rotate(Some(wait), Switch::Wait)?;
                    } else {
                        if std::mem::take(&mut self.sys.sync.wake) && self.scheduler.blocked > 0 {
                            self.scheduler.until = self.blocks;
                        }
                        resume = self.chain;
                    }
                    continue;
                }
                let ready = {
                    !self.trace
                        && !self.api_trace
                        && !self.sys.sync.wake
                        && !self.sys.sync.yielding
                        && !self.sys.sync.deliver_apcs
                        && !self.sys.sync.once_callback
                        && self.sys.sync.pending.is_none()
                        && self.sys.windows.pending.is_none()
                        && self.sys.libraries.pending.is_none()
                };
                if ready && matches!(route, Route::ThreadId | Route::KeyState(_)) {
                    self.blocks += 1;
                    self.calls += 1;
                    self.ip = self.image.read64(self.cpu.gpr[4])?;
                    self.cpu.gpr[0] = if let Route::KeyState(asynchronous) = route {
                        self.sys.windows.key_state(
                            self.image.tid,
                            self.cpu.gpr[1] as u32,
                            asynchronous,
                        )
                    } else {
                        u64::from(self.sys.visible_thread_id(self.image.tid))
                    };
                    self.cpu.gpr[4] += 8;
                    resume = self.chain;
                    continue;
                }
                if ready
                    && (matches!(route, Route::CreateSync | Route::PostCompletion)
                        || matches!(route, Route::Close) && self.sys.sync.owns(self.cpu.gpr[1]))
                    && !self
                        .image
                        .touches_code(self.image.teb + 0x68, 4, self.cpu.watch_end)
                {
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    let (_, op) = name.split_once('!').unwrap();
                    self.blocks += 1;
                    self.calls += 1;
                    self.cpu.gpr[0] = if matches!(route, Route::PostCompletion) {
                        let result = self.sys.completion_port(op, &self.cpu, &mut self.image)?;
                        if std::mem::take(&mut self.sys.sync.wake) && self.scheduler.blocked > 0 {
                            self.scheduler.until = self.blocks;
                        }
                        result
                    } else {
                        self.sys.synchronize(op, &self.cpu, &mut self.image)?
                    };
                    self.cpu.gpr[4] += 8;
                    self.ip = ret;
                    resume = self.chain;
                    continue;
                }
                let id = self.cpu.gpr[1] as u32;
                let tls = match route {
                    Route::GetTls
                        if !self.image.touches_code(
                            self.image.teb + 0x68,
                            4,
                            self.cpu.watch_end,
                        ) =>
                    {
                        Some(("TlsGetValue", self.sys.inline_slot(self.image.teb, id)))
                    }
                    Route::SetTls => self
                        .sys
                        .inline_slot(self.image.teb, id)
                        .filter(|&slot| !self.image.touches_code(slot, 8, self.cpu.watch_end))
                        .map(|slot| ("TlsSetValue", Some(slot))),
                    Route::GetTls2 => {
                        Some(("TlsGetValue2", self.sys.inline_slot(self.image.teb, id)))
                    }
                    _ => None,
                };
                if let Some((op, slot)) = tls
                    && ready
                {
                    self.blocks += 1;
                    self.calls += 1;
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    self.cpu.gpr[0] = if let Some(slot) = slot {
                        if matches!(route, Route::SetTls) {
                            self.image.put64(slot, self.cpu.gpr[2])?;
                            1
                        } else {
                            if matches!(route, Route::GetTls) {
                                crate::win::set_error(&mut self.image, 0)?;
                            }
                            self.image.read64(slot)?
                        }
                    } else {
                        self.sys
                            .tls_call(op, &mut self.image, id, self.cpu.gpr[2])?
                    };
                    if let Some(history) = self.recent.as_mut() {
                        history.storage(self.calls - 1, Some(op), ret, &self.cpu);
                    }
                    self.cpu.gpr[4] += 8;
                    self.ip = ret;
                    resume = self.chain && op != "TlsGetValue2";
                    continue;
                }
                if let Route::Condition(op) = route
                    && op.preserves_code(&self.image, &self.cpu)
                    && ready
                {
                    resume = self.condition_import(op)?;
                    continue;
                }
                if matches!(name.as_bytes().last(), Some(b'n' | b'k' | b'r'))
                    && !self.trace
                    && !self.api_trace
                    && let Some((
                        "msvcrt.dll"
                        | "ucrtbase.dll"
                        | "vcruntime140.dll"
                        | "api-ms-win-crt-string-l1-1-0.dll",
                        op @ ("strpbrk" | "strspn" | "strcspn" | "strchr" | "strrchr" | "strstr"),
                    )) = crate::win::byte_import(name)
                {
                    self.calls += 1;
                    self.blocks += 1;
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    self.cpu.gpr[0] =
                        crate::win::byte_query(&self.image, op, self.cpu.gpr[1], self.cpu.gpr[2])?;
                    self.cpu.gpr[4] += 8;
                    self.ip = ret;
                    resume = self.chain;
                    continue;
                }
                if matches!(name.as_bytes().last(), Some(b'p' | b'l'))
                    && !self.trace
                    && !self.api_trace
                    && let Some((
                        "msvcrt.dll"
                        | "ucrtbase.dll"
                        | "vcruntime140.dll"
                        | "api-ms-win-crt-string-l1-1-0.dll",
                        op @ ("strcoll" | "strcmp" | "strncmp" | "_stricmp" | "_strnicmp"),
                    )) = crate::win::byte_import(name)
                    && self.cpu.gpr[1] != 0
                    && self.cpu.gpr[2] != 0
                {
                    self.calls += 1;
                    self.blocks += 1;
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    self.cpu.gpr[0] = crate::win::byte_compare(
                        &self.image,
                        op,
                        self.cpu.gpr[1],
                        self.cpu.gpr[2],
                        self.cpu.gpr[8] as usize,
                    )?;
                    self.cpu.gpr[4] += 8;
                    self.ip = ret;
                    resume = self.chain;
                    continue;
                }
                let ctype = if matches!(name.as_bytes().first(), Some(b'a' | b'm' | b'u')) {
                    crate::win::byte_import(name).and_then(|(dll, op)| {
                        crate::win::byte_classify(dll, op, self.cpu.gpr[1], self.cpu.gpr[2])
                    })
                } else {
                    None
                };
                if let Some(value) = ctype
                    && !self.trace
                    && !self.api_trace
                {
                    self.blocks += 1;
                    self.calls += 1;
                    self.ip = self.image.read64(self.cpu.gpr[4])?;
                    self.cpu.gpr[0] = value;
                    self.cpu.gpr[4] += 8;
                    resume = self.chain;
                    continue;
                }
                if name.ends_with("tc")
                    && !self.trace
                    && !self.api_trace
                    && let Some((
                        "msvcrt.dll" | "ucrtbase.dll" | "api-ms-win-crt-stdio-l1-1-0.dll",
                        op,
                    )) = name.split_once('!')
                    && let Some(function) = match op {
                        "getc" | "fgetc" => Some("getc"),
                        "putc" | "fputc" => Some("putc"),
                        _ => None,
                    }
                {
                    self.blocks += 1;
                    self.calls += 1;
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    self.cpu.gpr[0] = self.sys.stdio(
                        function,
                        &self.cpu,
                        &mut self.image,
                        false,
                        self.source.unwrap_or_default(),
                    )?;
                    self.cpu.gpr[4] += 8;
                    self.ip = ret;
                    if self
                        .image
                        .touches_code(self.image.teb + 0x6050, 4, self.cpu.watch_end)
                    {
                        self.clear_links(profile::Flush::Stdio);
                    }
                    continue;
                }
                if matches!(
                    name.as_ref(),
                    "user32.dll!PeekMessageA" | "user32.dll!PeekMessageW"
                ) && !self.trace
                    && !self.api_trace
                    && self.sys.windows.peek_idle(self.image.tid, self.cpu.gpr[2])
                {
                    self.image.writable(self.cpu.gpr[1], 48)?;
                    self.ip = self.image.read64(self.cpu.gpr[4])?;
                    self.cpu.gpr[0] = 0;
                    self.cpu.gpr[4] += 8;
                    self.blocks += 1;
                    self.calls += 1;
                    continue;
                }
                let symbol = name.clone();
                let name = symbol.as_ref();
                if self.benchmark.is_some()
                    && (name.ends_with("!_beginthreadex") || name.ends_with("!CreateThread"))
                {
                    return Err("benchmark thread boundary".into());
                }
                self.blocks += 1;
                let parts = crate::win::byte_import(name)
                    .map(|(dll, op)| (crate::win::api_set_host(dll), op));
                let op = parts.map(|p| p.1);
                if matches!(
                    parts,
                    Some((
                        "kernel32.dll" | "kernelbase.dll" | "ntdll.dll",
                        "RtlUnwind" | "RtlUnwindEx"
                    ))
                ) {
                    self.calls += 1;
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    if op == Some("RtlUnwindEx") {
                        if self.depth != 0 {
                            return Err("unsupported RtlUnwindEx across callbacks".into());
                        }
                        self.ip = self.sys.unwind_ex(&mut self.cpu, &mut self.image, ret)?;
                        self.clear_links(profile::Flush::Import);
                    } else {
                        self.unwind_jump(ret)?;
                    }
                    continue;
                }
                let writes_data =
                    |addr, size| !self.image.touches_code(addr, size, self.cpu.watch_end);
                let kernel_preserves_code =
                    matches!(parts, Some(("kernel32.dll" | "kernelbase.dll", _)))
                        && match op {
                            Some(
                                "InitializeCriticalSection"
                                | "InitializeCriticalSectionEx"
                                | "InitializeCriticalSectionAndSpinCount",
                            ) => writes_data(self.cpu.gpr[1], 40),
                            Some(
                                "InitializeSRWLock"
                                | "QueryPerformanceCounter"
                                | "QueryPerformanceFrequency"
                                | "GetSystemTimeAsFileTime"
                                | "GetSystemTimePreciseAsFileTime",
                            ) => writes_data(self.cpu.gpr[1], 8),
                            Some("InitOnceExecuteOnce") => {
                                writes_data(self.cpu.gpr[1], 8)
                                    && (self.cpu.gpr[9] == 0 || writes_data(self.cpu.gpr[9], 8))
                                    && writes_data(self.image.teb + 0x68, 4)
                            }
                            Some("GetSystemTime" | "GetLocalTime") => {
                                writes_data(self.cpu.gpr[1], 16)
                            }
                            Some("GetCurrentProcessorNumberEx") => writes_data(self.cpu.gpr[1], 4),
                            Some("GetExitCodeThread") => {
                                writes_data(self.cpu.gpr[2], 4)
                                    && writes_data(self.image.teb + 0x68, 4)
                            }
                            Some("TlsSetValue") => self
                                .sys
                                .inline_slot(self.image.teb, self.cpu.gpr[1] as u32)
                                .is_some_and(|addr| writes_data(addr, 8)),
                            Some("ReadFile") => {
                                self.sys.read_file_preserves_code(&self.image, &self.cpu)
                            }
                            Some("CloseHandle") => {
                                self.sys.sync.owns(self.cpu.gpr[1])
                                    && writes_data(self.image.teb + 0x68, 4)
                            }
                            Some("ReleaseSemaphore") => {
                                writes_data(self.image.teb + 0x68, 4)
                                    && (self.cpu.gpr[8] == 0 || writes_data(self.cpu.gpr[8], 4))
                            }
                            Some(
                                "CreateSemaphoreA"
                                | "CreateSemaphoreW"
                                | "CreateSemaphoreExA"
                                | "CreateSemaphoreExW"
                                | "WaitForSingleObject"
                                | "WaitForSingleObjectEx"
                                | "WaitForMultipleObjects"
                                | "WaitForMultipleObjectsEx"
                                | "SetEvent"
                                | "QueueUserAPC"
                                | "SetWaitableTimer"
                                | "SetWaitableTimerEx"
                                | "CancelWaitableTimer"
                                | "ResetEvent"
                                | "ReleaseMutex"
                                | "OpenThread"
                                | "GetThreadId"
                                | "GetThreadPriority"
                                | "SetThreadPriority"
                                | "SetThreadAffinityMask"
                                | "FlsGetValue"
                                | "TlsGetValue"
                                | "SetLastError",
                            ) => writes_data(self.image.teb + 0x68, 4),
                            Some(
                                "OutputDebugStringA"
                                | "OutputDebugStringW"
                                | "Sleep"
                                | "SleepEx"
                                | "SwitchToThread"
                                | "SubmitThreadpoolWork"
                                | "WaitForThreadpoolWorkCallbacks"
                                | "SetThreadpoolWait"
                                | "SetThreadpoolWaitEx"
                                | "WaitForThreadpoolWaitCallbacks"
                                | "CloseThreadpoolWait"
                                | "CloseThreadpoolWork"
                                | "CloseThreadpool"
                                | "DeleteCriticalSection"
                                | "TlsAlloc"
                                | "FlsAlloc"
                                | "GetProcessHeap"
                                | "GetCurrentProcessorNumber"
                                | "EncodePointer"
                                | "DecodePointer",
                            ) => true,
                            _ => match route {
                                Route::Lock(op) => writes_data(self.cpu.gpr[1], op.bytes()),
                                Route::Condition(op) => op.preserves_code(&self.image, &self.cpu),
                                _ => false,
                            },
                        };
                let data_write = matches!(
                    parts,
                    Some((
                        "msvcrt.dll"
                            | "vcruntime140.dll"
                            | "ucrtbase.dll"
                            | "api-ms-win-crt-string-l1-1-0.dll",
                        "memcpy" | "memmove" | "memset" | "strncpy"
                    ))
                ) && !self.image.touches_code(
                    self.cpu.gpr[1],
                    self.cpu.gpr[8],
                    self.cpu.watch_end,
                );
                let stream_preserves_code = matches!(
                    parts,
                    Some((
                        "msvcrt.dll" | "ucrtbase.dll" | "api-ms-win-crt-stdio-l1-1-0.dll",
                        "fputs"
                            | "fflush"
                            | "ftell"
                            | "_ftelli64"
                            | "fseek"
                            | "_fseeki64"
                            | "rewind"
                            | "ferror"
                            | "feof"
                            | "clearerr"
                            | "_fileno"
                            | "fread"
                            | "fwrite"
                            | "__stdio_common_vfprintf"
                            | "__stdio_common_vfprintf_s"
                            | "fgets"
                    ))
                ) && !self.image.touches_code(
                    self.image.teb + 0x6050,
                    4,
                    self.cpu.watch_end,
                ) && match op {
                    Some("fgets") => !self.image.touches_code(
                        self.cpu.gpr[1],
                        self.cpu.gpr[2] as u32 as u64,
                        self.cpu.watch_end,
                    ),
                    Some("fread") => !self.image.touches_code(
                        self.cpu.gpr[1],
                        self.cpu.gpr[2].saturating_mul(self.cpu.gpr[8]),
                        self.cpu.watch_end,
                    ),
                    _ => true,
                };
                let math_preserves_code = name.starts_with("api-ms-win-crt-math-")
                    && match op {
                        Some("modf") => writes_data(self.cpu.gpr[2], 8),
                        Some("modff" | "frexp" | "frexpf") => writes_data(self.cpu.gpr[2], 4),
                        Some("ldexp" | "ldexpf" | "scalbn" | "scalbnf" | "_scalb") => {
                            writes_data(self.image.teb + 0x6050, 4)
                        }
                        _ => true,
                    };
                let shell_preserves_code = matches!(parts, Some(("shlwapi.dll", _)))
                    && match op {
                        Some("PathCombineA" | "PathAppendA" | "PathCanonicalizeA") => {
                            writes_data(self.cpu.gpr[1], 260)
                        }
                        Some("PathCombineW" | "PathAppendW" | "PathCanonicalizeW") => {
                            writes_data(self.cpu.gpr[1], 520)
                        }
                        Some("PathFileExistsA" | "PathFileExistsW") => true,
                        _ => false,
                    };
                let mut heap_write = 0;
                let mut aligned_write = false;
                if !data_write
                    && !stream_preserves_code
                    && !math_preserves_code
                    && !shell_preserves_code
                    && !kernel_preserves_code
                    && ctype.is_none()
                    && !graphics_preserves_code(parts)
                    && !transfer_preserves_code(parts, &self.cpu, writes_data)
                    && !(self.sys.sync.native_baselib && matches!(parts, Some(("baselib.dll", _))))
                    && !matches!(
                        op,
                        Some(
                            "GetLastError"
                                | "GetCurrentThread"
                                | "FlsGetValue2"
                                | "FlsSetValue"
                                | "TlsGetValue2"
                                | "FlsFree"
                                | "GetCurrentThreadId"
                                | "GetCurrentProcess"
                                | "GetCurrentProcessId"
                                | "towlower"
                                | "towupper"
                                | "timeGetTime"
                                | "GetTickCount"
                                | "GetTickCount64"
                                | "_crt_atexit"
                                | "_crt_at_quick_exit"
                                | "atexit"
                                | "at_quick_exit"
                                | "_onexit"
                                | "WakeByAddressSingle"
                                | "WakeByAddressAll"
                                | "WakeConditionVariable"
                                | "WakeAllConditionVariable"
                                | "strcmp"
                                | "strncmp"
                                | "memcmp"
                                | "strlen"
                                | "_stricmp"
                                | "_strnicmp"
                                | "GetProcAddress"
                                | "FreeLibrary"
                                | "IsBadReadPtr"
                        )
                    )
                {
                    match parts {
                        Some((
                            "setupapi.dll",
                            "SetupDiGetClassDevsW"
                            | "SetupDiGetClassDevsA"
                            | "SetupDiDestroyDeviceInfoList",
                        )) if writes_data(self.image.teb + 0x68, 4) => {}
                        Some((
                            "setupapi.dll",
                            "SetupDiGetDeviceInterfaceDetailW" | "SetupDiGetDeviceInterfaceDetailA",
                        )) if interface_detail_preserves_code(&self.image, &self.cpu) => {}
                        Some(("setupapi.dll", "SetupDiEnumDeviceInterfaces"))
                            if writes_data(self.image.teb + 0x68, 4)
                                && self.cpu.gpr[4]
                                    .checked_add(40)
                                    .and_then(|slot| self.image.read64(slot).ok())
                                    .is_some_and(|out| writes_data(out, 32)) => {}
                        Some((
                            "user32.dll",
                            "SetCursor" | "GetCursor" | "ShowCursor" | "IsWindowVisible"
                            | "IsWindowEnabled" | "IsIconic" | "IsZoomed",
                        )) => {}
                        Some(("advapi32.dll", "RegCloseKey")) => {}
                        Some(("advapi32.dll", "RegOpenKeyA" | "RegOpenKeyW"))
                            if writes_data(self.cpu.gpr[8], 8) => {}
                        Some(("advapi32.dll", "RegOpenKeyExA" | "RegOpenKeyExW"))
                            if self.cpu.gpr[4]
                                .checked_add(40)
                                .and_then(|slot| self.image.read64(slot).ok())
                                .is_some_and(|out| writes_data(out, 8)) => {}
                        Some((
                            "msvcrt.dll" | "ucrtbase.dll" | "api-ms-win-crt-runtime-l1-1-0.dll",
                            "_getpid" | "_errno",
                        )) => {}
                        Some((
                            "msvcrt.dll" | "ucrtbase.dll" | "api-ms-win-crt-runtime-l1-1-0.dll",
                            "_get_errno" | "_set_errno",
                        )) if writes_data(self.image.teb + 0x6050, 4)
                            && (op == Some("_set_errno")
                                || self.cpu.gpr[1] == 0
                                || writes_data(self.cpu.gpr[1], 4)) => {}
                        Some((
                            "msvcrt.dll" | "ucrtbase.dll" | "api-ms-win-crt-time-l1-1-0.dll",
                            "_gmtime64" | "_localtime64",
                        )) if writes_data(self.image.teb + 0x6050, 4)
                            && writes_data(self.image.teb + 0x6080, 36) => {}
                        Some((_, "strcoll")) if self.cpu.gpr[1] != 0 && self.cpu.gpr[2] != 0 => {}
                        Some((
                            "api-ms-win-crt-string-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                            op @ ("_wcsicmp" | "_wcsnicmp" | "wcsncmp" | "_wcsupr" | "wcsncpy"),
                        )) if crate::win::wide::preserves_code(&self.image, &self.cpu, op) => {}
                        Some((
                            "msvcrt.dll" | "ucrtbase.dll" | "api-ms-win-crt-convert-l1-1-0.dll",
                            f @ ("_ecvt" | "_fcvt" | "_ecvt_s" | "_fcvt_s"),
                        )) if writes_data(self.image.teb + 0x6050, 4)
                            && crate::win::digit_outputs(
                                &self.image,
                                &self.cpu,
                                f.ends_with("_s"),
                            )
                            .is_ok_and(|[dst, cap, dec, sign]| {
                                writes_data(dst, cap) && writes_data(dec, 4) && writes_data(sign, 4)
                            }) => {}
                        Some((
                            "msvcrt.dll" | "ucrtbase.dll" | "api-ms-win-crt-convert-l1-1-0.dll",
                            f @ ("strtod" | "wcstod" | "strtof" | "wcstof" | "atof" | "_wtof"
                            | "strtol" | "wcstol" | "strtoul" | "wcstoul" | "strtoll"
                            | "wcstoll" | "strtoull" | "wcstoull" | "_strtoi64" | "_wcstoi64"
                            | "_strtoui64" | "_wcstoui64"),
                        )) if writes_data(self.image.teb + 0x6050, 4)
                            && (matches!(f, "atof" | "_wtof")
                                || self.cpu.gpr[2] == 0
                                || writes_data(self.cpu.gpr[2], 8)) => {}
                        Some((
                            "ntdll.dll" | "kernel32.dll" | "kernelbase.dll",
                            "RtlCaptureStackBackTrace",
                        )) if writes_data(
                            self.cpu.gpr[8],
                            u64::from(self.cpu.gpr[2] as u32) * 8,
                        ) && (self.cpu.gpr[9] == 0 || writes_data(self.cpu.gpr[9], 4)) => {}
                        Some((
                            "ntdll.dll" | "kernel32.dll" | "kernelbase.dll",
                            op @ ("RtlCaptureContext"
                            | "RtlLookupFunctionEntry"
                            | "RtlVirtualUnwind"),
                        )) if crate::win::unwind_preserves_code(&self.image, &self.cpu, op) => {}
                        Some((
                            "api-ms-win-crt-stdio-l1-1-0.dll",
                            "__stdio_common_vsprintf"
                            | "__stdio_common_vsprintf_s"
                            | "__stdio_common_vsprintf_p",
                        )) if writes_data(self.cpu.gpr[2], self.cpu.gpr[8]) => {}
                        Some((
                            "api-ms-win-crt-stdio-l1-1-0.dll",
                            "__stdio_common_vswprintf"
                            | "__stdio_common_vswprintf_s"
                            | "__stdio_common_vswprintf_p",
                        )) if writes_data(self.cpu.gpr[2], self.cpu.gpr[8].saturating_mul(2)) => {}
                        Some(("kernel32.dll" | "kernelbase.dll", "HeapAlloc")) => {
                            heap_write = self.cpu.gpr[8]
                        }
                        Some(("kernel32.dll" | "kernelbase.dll", "HeapReAlloc")) => {
                            heap_write = self.cpu.gpr[9]
                        }
                        Some(("kernel32.dll" | "kernelbase.dll", "HeapFree" | "HeapSize")) => {}
                        Some((
                            "kernel32.dll" | "kernelbase.dll",
                            f @ ("VirtualAlloc" | "VirtualFree" | "VirtualProtect" | "VirtualQuery"
                            | "VirtualQueryEx"),
                        )) if self.sys.virtual_preserves_code(&self.image, &self.cpu, f) => {}
                        Some((
                            "msvcrt.dll" | "api-ms-win-crt-heap-l1-1-0.dll",
                            f @ ("malloc" | "_aligned_malloc"),
                        )) => {
                            heap_write = self.cpu.gpr[1];
                            aligned_write = f == "_aligned_malloc" && self.cpu.gpr[2] > 16;
                        }
                        Some(("msvcrt.dll" | "api-ms-win-crt-heap-l1-1-0.dll", "calloc")) => {
                            heap_write = self.cpu.gpr[1].saturating_mul(self.cpu.gpr[2])
                        }
                        Some((
                            "msvcrt.dll" | "api-ms-win-crt-heap-l1-1-0.dll",
                            f @ ("realloc" | "_aligned_realloc"),
                        )) => {
                            heap_write = self.cpu.gpr[2];
                            aligned_write = f == "_aligned_realloc" && self.cpu.gpr[8] > 16;
                        }
                        Some((
                            "msvcrt.dll" | "api-ms-win-crt-heap-l1-1-0.dll",
                            "free" | "_aligned_free" | "_aligned_msize",
                        )) => {}
                        _ => self.clear_links(profile::Flush::Import),
                    }
                }
                self.calls += 1;
                let ret = self.image.read64(self.cpu.gpr[4])?;
                if self.cpu.gpr[1] as u32 == 0xe06d7363
                    && self.cpu.gpr[8] as u32 == 4
                    && matches!(
                        parts,
                        Some(("kernel32.dll" | "kernelbase.dll", "RaiseException"))
                    )
                    && self.catch_cpp(ret)?
                {
                    continue;
                }
                #[cfg(target_os = "android")]
                if name == "steam_api64.dll!SteamInternal_ContextInit" && self.sys.steam_ready() {
                    if self.depth >= 16 {
                        return Err("Steam callback depth".into());
                    }
                    let data = self.cpu.gpr[1];
                    self.image.writable(data, 24)?;
                    let sp = self.cpu.gpr[4];
                    if self.image.read64(data + 8)? != 1 || self.image.read64(data + 16)? == 0 {
                        let frame = sp.checked_sub(48).ok_or("Steam stack")?;
                        self.image.put64(frame, RETURN)?;
                        self.cpu.gpr[4] = frame;
                        self.cpu.gpr[1] = data + 16;
                        self.ip = self.image.read64(data)?;
                        self.depth += 1;
                        self.dispatch()?;
                        self.depth -= 1;
                        self.image.put64(data + 8, 1)?;
                    }
                    self.cpu.gpr[4] = sp + 8;
                    self.cpu.gpr[0] = data + 16;
                    self.ip = ret;
                    continue;
                }
                if let Some((
                    "vcruntime140.dll" | "ucrtbase.dll" | "msvcrt.dll",
                    op @ ("__intrinsic_setjmp" | "_setjmp" | "longjmp"),
                )) = parts
                {
                    self.jump_context(ret, op == "longjmp")?;
                    continue;
                }
                if matches!(
                    name,
                    "steam_api64.dll!SteamAPI_RegisterCallback"
                        | "steam_api64.dll!SteamAPI_RegisterCallResult"
                        | "steam_api64.dll!SteamAPI_UnregisterCallback"
                        | "steam_api64.dll!SteamAPI_UnregisterCallResult"
                        | "steam_api64.dll!SteamAPI_RunCallbacks"
                ) {
                    self.steam_event_api(name)?
                } else if let Some((
                    "kernel32.dll" | "kernelbase.dll",
                    op @ ("CreateThreadpool"
                    | "SetThreadpoolThreadMinimum"
                    | "SetThreadpoolThreadMaximum"
                    | "CloseThreadpool"
                    | "CreateThreadpoolWork"
                    | "SubmitThreadpoolWork"
                    | "WaitForThreadpoolWorkCallbacks"
                    | "CloseThreadpoolWork"
                    | "CreateThreadpoolWait"
                    | "SetThreadpoolWait"
                    | "SetThreadpoolWaitEx"
                    | "WaitForThreadpoolWaitCallbacks"
                    | "CloseThreadpoolWait"
                    | "TrySubmitThreadpoolCallback"),
                )) = parts
                {
                    if let Some(wait) = self.threadpool(op)? {
                        self.ip = ret;
                        self.rotate(Some(wait), Switch::Wait)?;
                        continue;
                    }
                } else if matches!(
                    parts,
                    Some(
                        ("kernel32.dll" | "kernelbase.dll", "CreateThread")
                            | (
                                "api-ms-win-crt-runtime-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                                "_beginthread" | "_beginthreadex"
                            )
                    )
                ) {
                    self.spawn(op == Some("_beginthread"), ret)?
                } else if let Some(
                    (
                        "kernel32.dll" | "kernelbase.dll",
                        op @ ("ExitThread" | "FreeLibraryAndExitThread"),
                    )
                    | (
                        "api-ms-win-crt-runtime-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                        op @ ("_endthread" | "_endthreadex"),
                    ),
                ) = parts
                {
                    if self.exit_import(op)? {
                        break;
                    }
                    continue;
                } else if matches!(
                    parts,
                    Some((
                        "kernel32.dll" | "kernelbase.dll",
                        "SetThreadPriority" | "GetThreadPriority"
                    ))
                ) {
                    self.priority(name.ends_with("SetThreadPriority"))?
                } else if matches!(
                    parts,
                    Some((
                        "kernel32.dll" | "kernelbase.dll",
                        "ResumeThread" | "SuspendThread"
                    ))
                ) {
                    self.suspend_thread(name.ends_with("SuspendThread"))?
                } else if matches!(
                    parts,
                    Some((
                        "kernel32.dll" | "kernelbase.dll",
                        "GetThreadContext" | "TerminateThread" | "SetThreadContext"
                    ))
                ) {
                    self.thread_context(op.unwrap())?
                } else if matches!(
                    parts,
                    Some((
                        "kernel32.dll" | "kernelbase.dll",
                        "UnhandledExceptionFilter"
                    ))
                ) {
                    self.top_exception_filter()?
                } else if matches!(
                    parts,
                    Some((
                        "api-ms-win-crt-utility-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                        "bsearch"
                    ))
                ) {
                    self.search_guest()?
                } else if name == "api-ms-win-crt-utility-l1-1-0.dll!qsort"
                    || name == "msvcrt.dll!qsort"
                {
                    self.sort_guest()?
                } else if let Some(
                    (
                        "api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll",
                        f @ ("abort"
                        | "terminate"
                        | "__std_terminate"
                        | "_invalid_parameter_noinfo"
                        | "_invalid_parameter_noinfo_noreturn"),
                    )
                    | ("api-ms-win-crt-heap-l1-1-0.dll" | "ucrtbase.dll", f @ "_callnewh"),
                ) = parts
                {
                    self.crt_control(f)?;
                } else if let Some((
                    "api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                    op @ ("exit" | "_exit" | "_Exit" | "quick_exit" | "_cexit" | "_c_exit"),
                )) = parts
                {
                    if self.trace || self.api_trace {
                        eprintln!("call {name} from {ret:#x} {:#x}", self.cpu.gpr[1]);
                    }
                    self.crt_exit(op)?;
                } else if matches!(
                    parts,
                    Some((
                        "api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll",
                        "_execute_onexit_table"
                    ))
                ) {
                    if self.depth >= 16 {
                        return Err("callback nesting limit".into());
                    }
                    let table = self.cpu.gpr[1];
                    let sp = self.cpu.gpr[4];
                    let frame = sp.checked_sub(48).ok_or("callback stack underflow")?;
                    while let Some(callback) = self.sys.on_exit.get_mut(&table).and_then(Vec::pop) {
                        self.image.put64(frame, RETURN)?;
                        self.cpu.gpr[4] = frame;
                        self.ip = callback;
                        self.depth += 1;
                        self.dispatch()?;
                        self.depth -= 1;
                    }
                    self.cpu.gpr[4] = sp + 8;
                    self.cpu.gpr[0] = if self.sys.on_exit.remove(&table).is_some() {
                        0
                    } else {
                        u32::MAX as u64
                    };
                } else if let Some(f @ ("_initterm" | "_initterm_e")) =
                    name.strip_prefix("api-ms-win-crt-runtime-l1-1-0.dll!")
                {
                    self.initializers(f == "_initterm_e")?
                } else {
                    let math = if self.sys.math_handler != 0
                        && matches!(
                            parts,
                            Some(("api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll", _))
                        ) {
                        crt::Math::capture(op.unwrap(), &self.cpu, &self.image)?
                    } else {
                        None
                    };
                    let local_vk = matches!(route, Route::VulkanImport)
                        && self.sys.vulkan_import(
                            &mut self.image,
                            op.ok_or("invalid vulkan-1 import")?,
                            self.trace || self.api_trace,
                        )?;
                    if !local_vk {
                        self.sys.call(
                            name,
                            &mut self.cpu,
                            &mut self.image,
                            self.trace || self.api_trace,
                            self.source.unwrap_or_default(),
                        )?;
                    }
                    if let Some(math) = math {
                        self.crt_math(math)?;
                    }
                    if self.sys.wave_changed() {
                        self.drive_wave()?;
                    }
                    #[cfg(any(target_os = "android", black_mac_vulkan))]
                    if let Some(load) = &mut self.sys.load
                        && (load.frame11.pending || load.frame12.pending)
                    {
                        let counters = [
                            self.steps,
                            self.blocks,
                            self.returns,
                            self.calls,
                            self.compiled,
                        ];
                        let cached = self.cache.len();
                        let mappings = self.image.windows.len();
                        let (api, count) = if load.frame11.pending {
                            (11, load.frame11.finish(counters, cached, mappings))
                        } else {
                            (12, load.frame12.finish(counters, cached, mappings))
                        };
                        if count != 0 {
                            load.close_cpu(api, count, self.image.tid);
                            self.sample_window(api, count);
                            limit = self.limit.min(self.samples.next);
                        }
                    }
                    if let Some(history) = self.recent.as_mut() {
                        history.storage(self.calls - 1, op, ret, &self.cpu);
                    }
                    // The allocator can recycle memory the guest made executable after allocation.
                    let result = self.cpu.gpr[0];
                    if (heap_write != 0 || aligned_write) && result != 0 {
                        // Aligned allocations zero the entire backing, including padding on both sides.
                        let span = if aligned_write {
                            self.sys.aligned_backing(result)
                        } else {
                            Some((result, heap_write))
                        };
                        if span.is_none_or(|(addr, len)| {
                            self.image.touches_code(addr, len, self.cpu.watch_end)
                        }) {
                            self.clear_links(profile::Flush::Heap);
                        }
                    }
                    if self.scheduler.blocked != 0
                        && let Some(ConditionOp::Wake { all, by_address }) =
                            op.and_then(ConditionOp::parse)
                    {
                        self.scheduler.notify_condition(
                            self.cpu.gpr[1],
                            all,
                            by_address,
                            self.blocks,
                        );
                    }
                    if let Some(callback) = self.sys.windows.pending.take() {
                        self.deliver_window(callback)?;
                    }
                    if std::mem::take(&mut self.sys.sync.deliver_apcs) {
                        self.ip = ret;
                        let removed =
                            (op == Some("GetQueuedCompletionStatusEx")).then_some(self.cpu.gpr[9]);
                        self.start_apc(removed)?;
                        continue;
                    }
                    if self.sys.sync.once_callback {
                        self.sys.sync.once_callback = false;
                        self.call_once()?;
                        continue;
                    }
                    if let Some(wait) = self.sys.sync.pending.take() {
                        if wait.retry_import() {
                            self.cpu.gpr[4] -= 8;
                        } else {
                            self.ip = ret;
                        }
                        self.rotate(Some(wait), Switch::Wait)?;
                        continue;
                    }
                    if std::mem::take(&mut self.sys.sync.yielding) && self.depth == 0 {
                        self.ip = ret;
                        let before = self.scheduler.switches;
                        let switch = name.ends_with("!SwitchToThread");
                        self.cpu.gpr[0] = switch as u64;
                        self.rotate(None, Switch::Yield)?;
                        if before == self.scheduler.switches {
                            self.cpu.gpr[0] = 0;
                        }
                        continue;
                    }
                    if std::mem::take(&mut self.sys.sync.wake) && self.scheduler.blocked > 0 {
                        self.scheduler.until = self.blocks;
                    }
                    if let Some(request) = self.sys.libraries.pending.take()
                        && self.finish_library(request)?
                    {
                        continue;
                    }
                }
                if let Some(tape) = &mut self.benchmark {
                    match name.split_once('!').map(|p| p.1) {
                        Some(
                            "GetSystemTimeAsFileTime"
                            | "GetSystemTimePreciseAsFileTime"
                            | "QueryPerformanceCounter",
                        ) => {
                            let addr = self.cpu.gpr[1];
                            let value = tape.sample(ret, self.image.read64(addr)?)?;
                            self.image.put64(addr, value)?
                        }
                        Some("GetThreadTimes" | "GetProcessTimes") if self.cpu.gpr[0] != 0 => {
                            for p in [
                                self.cpu.gpr[2],
                                self.cpu.gpr[8],
                                self.cpu.gpr[9],
                                self.image.read64(self.cpu.gpr[4] + 32)?,
                            ] {
                                let value = tape.sample(ret, self.image.read64(p)?)?;
                                self.image.put64(p, value)?;
                            }
                        }
                        Some("GetSystemTime" | "GetLocalTime") => {
                            let addr = self.cpu.gpr[1];
                            for p in [addr, addr + 8] {
                                let value = tape.sample(ret, self.image.read64(p)?)?;
                                self.image.put64(p, value)?;
                            }
                        }
                        Some(
                            "GetTickCount"
                            | "GetTickCount64"
                            | "timeGetTime"
                            | "_Query_perf_counter",
                        ) => self.cpu.gpr[0] = tape.sample(ret, self.cpu.gpr[0])?,
                        _ => {}
                    }
                }
                self.table.sync(&self.image);
                self.ip = ret;
                // Only the immediately following dispatch may reuse an already validated link.
                resume = kernel_preserves_code && self.chain && !self.trace;
                continue;
            }
            let linked = returning && self.table.can_resume(self.ip, &self.image);
            let bytes = if linked {
                &[][..]
            } else {
                match self.image.code(self.ip) {
                    Ok(bytes) => bytes,
                    Err(_) => {
                        self.execute_fault(self.ip)?;
                        continue;
                    }
                }
            };
            let block = if linked {
                None
            } else if let Some(b) = self.cache.get(&self.ip).filter(|b| {
                bytes.starts_with(&b.bytes)
                    || fetch::spans_match(&self.image, self.ip, bytes, &b.bytes)
            }) {
                Some(b)
            } else {
                let mut decoder = Decoder::with_ip(64, bytes, self.ip, DecoderOptions::NONE);
                let mut i = decoder.decode();
                let joined;
                let bytes = if decoder.last_error() == iced_x86::DecoderError::NoMoreBytes {
                    (joined, i) = match fetch::complete(&self.image, self.ip, bytes) {
                        Ok(decoded) => decoded,
                        Err(address) => {
                            self.execute_fault(address)?;
                            continue;
                        }
                    };
                    &joined[..i.len()]
                } else {
                    bytes
                };
                if let Some((status, pc)) = instruction_exception(&i) {
                    self.blocks += 1;
                    if let Some(p) = self.profile.as_mut() {
                        p.interpreted(self.ip, i.mnemonic());
                    }
                    if status == 0xc0000409 {
                        self.sys.termination = Some(status);
                        return Err("guest fast fail".into());
                    }
                    if i.mnemonic() == Mnemonic::Int
                        && i.immediate8() == 0x2d
                        && matches!(self.cpu.gpr[0], 1 | 3..=5)
                    {
                        self.ip = pc;
                        continue;
                    }
                    if self.vectored_exception(status, pc)? {
                        continue;
                    }
                    return Err(format!("unhandled guest exception {status:#x}: {i}"));
                }
                if far_transfer(&i) {
                    self.blocks += 1;
                    if let Some(p) = self.profile.as_mut() {
                        p.interpreted(self.ip, i.mnemonic());
                    }
                    self.far_branch(&i)?;
                    continue;
                }
                if strings::compare(&i) {
                    self.blocks += 1;
                    if let Some(p) = self.profile.as_mut() {
                        p.interpreted(self.ip, i.mnemonic());
                    }
                    if strings::execute(&mut self.cpu, &self.image, &i)? {
                        self.ip = i.next_ip();
                    }
                    continue;
                }
                if arm::string_store(&i) {
                    let w = i.memory_size().size();
                    let repeated = i.has_rep_prefix() || i.has_repne_prefix();
                    let count = if repeated { self.cpu.gpr[1] } else { 1 };
                    if count > 0 {
                        let n = w
                            .checked_mul(count as usize)
                            .filter(|&n| n <= 64 << 20)
                            .ok_or("string instruction budget")?;
                        let reverse = self.cpu.user_flags & Cpu::DF != 0;
                        let back = if reverse { (n - w) as u64 } else { 0 };
                        let step = if reverse {
                            0u64.wrapping_sub(n as u64)
                        } else {
                            n as u64
                        };
                        let dest = self.cpu.gpr[7].wrapping_sub(back);
                        let pos = self.image.writable(dest, n)?;
                        if i.op1_kind() == iced_x86::OpKind::MemorySegRSI {
                            let source = self.cpu.gpr[6]
                                .wrapping_add(self.cpu.segment_base(i.segment_prefix()))
                                .wrapping_sub(back);
                            if let Ok(src) = self.image.offset(source, n) {
                                if reverse && pos < src && src < pos + n {
                                    for j in (0..n).step_by(w).rev() {
                                        self.image.mem.copy_within(src + j..src + j + w, pos + j)
                                    }
                                } else if !reverse && src < pos && pos < src + n {
                                    for j in (0..n).step_by(w) {
                                        self.image.mem.copy_within(src + j..src + j + w, pos + j)
                                    }
                                } else {
                                    self.image.mem.copy_within(src..src + n, pos)
                                }
                            } else {
                                self.sys.copy_mapped(
                                    &mut self.image,
                                    source,
                                    pos,
                                    n,
                                    self.source.unwrap_or_default(),
                                )?;
                            }
                            self.cpu.gpr[6] = self.cpu.gpr[6].wrapping_add(step);
                        } else {
                            let bytes = &self.cpu.gpr[0].to_le_bytes()[..w];
                            let dest = &mut self.image.mem[pos..pos + n];
                            if bytes.iter().all(|&b| b == bytes[0]) {
                                dest.fill(bytes[0])
                            } else {
                                for chunk in dest.chunks_exact_mut(w) {
                                    chunk.copy_from_slice(bytes)
                                }
                            }
                        }
                        if self.image.touches_code(dest, n as u64, self.cpu.watch_end) {
                            self.clear_links(profile::Flush::String);
                        }
                        self.cpu.gpr[7] = self.cpu.gpr[7].wrapping_add(step);
                        if repeated {
                            self.cpu.gpr[1] = 0
                        }
                    }
                    self.blocks += 1;
                    if let Some(p) = self.profile.as_mut() {
                        p.interpreted(self.ip, i.mnemonic());
                    }
                    self.ip = i.next_ip();
                    continue;
                }
                if i.mnemonic() == Mnemonic::Xgetbv && self.avx && self.cpu.gpr[1] as u32 == 0 {
                    self.blocks += 1;
                    self.cpu.gpr[0] = 7;
                    self.cpu.gpr[2] = 0;
                    if let Some(p) = self.profile.as_mut() {
                        p.interpreted(self.ip, i.mnemonic());
                    }
                    self.ip = i.next_ip();
                    continue;
                }
                if matches!(i.mnemonic(), Mnemonic::Rdtsc | Mnemonic::Rdtscp) {
                    let mut cycles = self.sys.counter().wrapping_mul(3);
                    if let Some(tape) = &mut self.benchmark {
                        cycles = tape.sample(self.ip, cycles)?;
                    }
                    self.cpu.gpr[0] = cycles as u32 as u64;
                    self.cpu.gpr[2] = cycles >> 32;
                    if i.mnemonic() == Mnemonic::Rdtscp {
                        self.cpu.gpr[1] = self.processor_id();
                    }
                    if let Some(p) = self.profile.as_mut() {
                        p.interpreted(self.ip, i.mnemonic());
                    }
                    self.ip = i.next_ip();
                    self.blocks += 1;
                    continue;
                }
                if matches!(
                    i.mnemonic(),
                    Mnemonic::Cpuid | Mnemonic::Rdpid | Mnemonic::Rdrand | Mnemonic::Rdseed
                ) {
                    self.blocks += 1;
                    match i.mnemonic() {
                        Mnemonic::Rdpid => {
                            self.cpu.gpr[i.op0_register().number()] = self.processor_id()
                        }
                        Mnemonic::Rdrand | Mnemonic::Rdseed => {
                            self.random_word(i.op0_register())?
                        }
                        _ => self.cpuid(),
                    }
                    if let Some(p) = self.profile.as_mut() {
                        p.interpreted(self.ip, i.mnemonic());
                    }
                    self.ip = i.next_ip();
                    continue;
                }
                #[cfg(any(target_os = "android", black_mac_vulkan))]
                let started = self.sys.load.as_ref().map(|_| std::time::Instant::now());
                let batch = arm::translate(
                    self.ip,
                    bytes,
                    self.split_stores,
                    &mut self.pages,
                    &mut self.table,
                    &self.cache,
                )?;
                // Install the requested block last so FIFO eviction cannot discard it.
                // Only the block verified at the current IP may be linked and executed.
                for (address, block) in batch.rev() {
                    self.install_block(address, block);
                }
                self.table.unlink(self.ip);
                #[cfg(any(target_os = "android", black_mac_vulkan))]
                if let (Some(start), Some(load)) = (started, &mut self.sys.load) {
                    let elapsed = start.elapsed();
                    load.frame12.translate(elapsed);
                    load.frame11.translate(elapsed);
                }
                Some(&self.cache[&self.ip])
            };
            let deadline = if self.depth != 0 {
                limit
            } else {
                limit.min(self.scheduler.until)
            };
            self.cpu.remaining = deadline - self.blocks;
            let ip = if let Some(b) = block {
                if self.trace && self.blocks <= 256 {
                    eprintln!("{:x} +{} {:x?}", self.ip, b.count, &self.cpu.gpr[..9]);
                }
                if self.chain && !self.trace {
                    self.table.publish(b.code.link(self.ip));
                    b.code.run(&mut self.cpu, &mut self.image, &self.table)
                } else {
                    // Local back edges can stay in native code even without a published link.
                    let reserve = self.cpu.remaining - 1;
                    self.cpu.remaining = 1;
                    let next = b.code.run(&mut self.cpu, &mut self.image, &self.table);
                    self.cpu.remaining += reserve;
                    next
                }
            } else {
                self.table.resume(self.ip, &mut self.cpu, &mut self.image)
            };
            #[cfg(any(target_os = "android", black_mac_vulkan, test))]
            if self.returns >= self.samples.next_exit {
                self.sample_exit(ip);
            }
            if let Some(p) = self.profile.as_mut() {
                p.exit(
                    ip,
                    &self.cpu,
                    self.chain && !self.trace,
                    &self.table,
                    &self.cache,
                    &self.image,
                );
            }
            self.blocks = deadline - self.cpu.remaining;
            self.steps = self.cpu.steps;
            if self.cpu.dirty != 0 {
                self.clear_links(profile::Flush::Store);
                self.cpu.dirty = 0
            }
            if self.cpu.trap == 4 {
                self.cpu.trap = 0;
                self.ip = ip;
                if self.depth == 0 && self.scheduler.until != u64::MAX {
                    self.rotate(None, Switch::Pause)?;
                }
                continue;
            }
            if self.cpu.trap != 0 {
                self.steps += self.cpu.completed;
                self.ip = ip;
                if self.cpu.trap & !31 == arm::division::WIDE_DIV {
                    let advance = self.cpu.wide_division();
                    self.cpu.fault = 0;
                    if let Some(len) = advance {
                        self.ip = ip.wrapping_add(len);
                        self.steps += 1;
                        self.cpu.steps = self.steps;
                        self.cpu.trap = 0;
                        self.cpu.completed = 0;
                        continue;
                    }
                    self.cpu.trap = 2;
                }
                if self.cpu.trap == 8 {
                    return Err("unmasked SIMD exception".into());
                }
                if self.cpu.trap == 9 {
                    return Err("invalid XRSTOR state".into());
                }
                if self.cpu.trap == 10 {
                    let value = self.cpu.fault;
                    self.cpu.trap = 0;
                    self.cpu.steps = self.steps;
                    self.cpu.completed = 0;
                    if self.vectored_exception(0xc0000005, ip)? {
                        continue;
                    }
                    return Err(format!("invalid segment value {value:#x}"));
                }
                if self.cpu.trap == 7 {
                    return Err("invalid MXCSR in FXRSTOR".into());
                }
                if self.cpu.trap == 6 {
                    return Err("unsupported x64 trap or alignment-check flag".into());
                }
                if self.cpu.trap == 5 {
                    return Err("unmasked x87 exception".into());
                }
                if self.cpu.trap == 2 {
                    if !self.sys.vectored.is_empty() {
                        self.cpu.trap = 0;
                        self.cpu.steps = self.steps;
                        self.cpu.completed = 0;
                        if self.vectored_exception(0xc0000094, ip)? {
                            continue;
                        }
                    }
                    return Err("division by zero or quotient overflow".into());
                }
                if self.cpu.trap == 1
                    && (self.sys.page_in(
                        &mut self.image,
                        self.cpu.fault,
                        self.source.unwrap_or_default(),
                    )? || self.sys.join_boundary(&mut self.image, self.cpu.fault))
                {
                    self.cpu.steps = self.steps;
                    self.cpu.trap = 0;
                    self.cpu.fault = 0;
                    self.cpu.completed = 0;
                    self.table.sync(&self.image);
                    continue;
                }
                if self.recent.is_some() {
                    let va = self.cpu.fault;
                    if let Some(site) = self.sys.fault_site(&self.image, ip) {
                        eprintln!(
                            "compat fault site={site} tid={} depth={}",
                            self.image.tid, self.depth
                        );
                    }
                    if let Ok(code) = self.image.code(ip) {
                        let op = Decoder::with_ip(64, code, ip, DecoderOptions::NONE).decode();
                        eprintln!(
                            "compat fault trap={} ip={ip:#x} op={op} address={va:#x}",
                            self.cpu.trap
                        );
                    }
                    for w in self
                        .image
                        .windows
                        .iter()
                        .filter(|w| {
                            w.start <= va.saturating_add(32)
                                && w.start + w.size >= va.saturating_sub(32)
                        })
                        .take(3)
                    {
                        eprintln!(
                            "compat mapping start={:#x} size={:#x} protection={:#x}",
                            w.start, w.size, w.protection
                        );
                    }
                }
                return Err(format!("memory access {:#x}", self.cpu.fault));
            }

            self.ip = ip;
        }
        Ok(self.cpu.gpr[0])
    }
}

#[test]
fn interface_detail_checks_the_path_size_device_and_last_error_before_reusing_links() {
    let mut v = crate::tests::vm(&[0xc3]);
    let code = v.image.entry;
    let sp = v.image.teb + 0x200;
    v.cpu.gpr[4] = sp;
    let check = |v: &Vm<'_>| interface_detail_preserves_code(&v.image, &v.cpu);
    v.image.put64(sp + 40, 0).unwrap();
    v.image.put64(sp + 48, 0).unwrap();
    assert!(check(&v));
    v.cpu.gpr[8] = code - 128;
    v.cpu.gpr[9] = (1 << 32) | 128;
    v.image.put64(sp + 40, code - 4).unwrap();
    v.image.put64(sp + 48, code - 32).unwrap();
    assert!(check(&v));
    v.cpu.gpr[9] += 1;
    assert!(!check(&v));
    v.cpu.gpr[8] = 0;
    v.cpu.gpr[9] = 0;
    for (offset, size) in [(40, 4), (48, 32)] {
        v.image.put64(sp + offset, code - size + 1).unwrap();
        assert!(!check(&v));
        v.image.put64(sp + offset, 0).unwrap();
        assert!(check(&v));
    }
    let teb = v.image.teb;
    v.image.teb = code - 0x68;
    assert!(!check(&v));
    v.image.teb = teb;
    v.cpu.gpr[4] = u64::MAX - 39;
    assert!(!check(&v));
}

#[test]
fn transfer_links_require_the_whole_output_range_to_be_data() {
    let mut v = crate::tests::vm(&[0xc3]);
    let code = v.image.entry;
    let safe = |ptr, n| !v.image.touches_code(ptr, n, v.cpu.watch_end);
    let pad = Some(("dinput8.dll", "DI::GetDeviceState"));
    v.cpu.gpr[2] = (1 << 32) | 80;
    v.cpu.gpr[8] = code - 80;
    assert!(transfer_preserves_code(pad, &v.cpu, safe));
    v.cpu.gpr[8] += 1;
    assert!(!transfer_preserves_code(pad, &v.cpu, safe));
    assert!(!transfer_preserves_code(
        Some(("unknown.dll", "DI::Poll")),
        &v.cpu,
        safe
    ));
    let large = Some(("d3d11.dll", "GetDesc"));
    v.cpu.gpr[2] = code - 264;
    assert!(transfer_preserves_code(large, &v.cpu, safe));
    v.cpu.gpr[2] += 1;
    assert!(!transfer_preserves_code(large, &v.cpu, safe));
    let desc = Some(("d3d12.dll", "GetDesc"));
    v.cpu.gpr[2] = code - 56;
    assert!(transfer_preserves_code(desc, &v.cpu, safe));
    v.cpu.gpr[2] += 1;
    assert!(!transfer_preserves_code(desc, &v.cpu, safe));
    assert!(!transfer_preserves_code(
        Some(("dxgi.dll", "GetDesc")),
        &v.cpu,
        safe
    ));
    let copy = Some(("d3d12.dll", "CopyDescriptorsSimple"));
    let length = crate::win::DESCRIPTOR_BYTES12;
    v.cpu.gpr[2] = (1 << 32) | 2;
    v.cpu.gpr[8] = code - 2 * length;
    assert!(transfer_preserves_code(copy, &v.cpu, safe));
    v.cpu.gpr[8] += 1;
    assert!(!transfer_preserves_code(copy, &v.cpu, safe));
    v.cpu.gpr[2] = 0;
    assert!(transfer_preserves_code(copy, &v.cpu, safe));
    v.cpu.gpr[2] = u64::MAX;
    assert!(!transfer_preserves_code(copy, &v.cpu, safe));
    for (op, slot, bytes) in [
        ("Audio::GetBufferSize", 2, 4),
        ("Audio::GetCurrentPadding", 2, 4),
        ("Audio::GetBuffer", 8, 8),
    ] {
        let audio = Some(("ole32.dll", op));
        v.cpu.gpr[slot] = code - bytes;
        assert!(transfer_preserves_code(audio, &v.cpu, safe));
        v.cpu.gpr[slot] += 1;
        assert!(!transfer_preserves_code(audio, &v.cpu, safe));
    }
    for method in [
        ("ole32.dll", "Audio::GetService"),
        ("d3d12.dll", "CopyDescriptors"),
        ("other.dll", "CopyDescriptorsSimple"),
    ] {
        assert!(!transfer_preserves_code(Some(method), &v.cpu, |_, _| true));
    }
}

#[test]
fn descriptor_handles_check_all_eight_output_bytes() {
    let mut v = crate::tests::vm(&[0xc3]);
    let code = v.image.entry;
    let safe = |ptr, n| !v.image.touches_code(ptr, n, v.cpu.watch_end);
    for op in [
        "GetCPUDescriptorHandleForHeapStart",
        "GetGPUDescriptorHandleForHeapStart",
    ] {
        let method = Some(("d3d12.dll", op));
        v.cpu.gpr[2] = code - 8;
        assert!(transfer_preserves_code(method, &v.cpu, safe));
        assert!(!transfer_preserves_code(
            Some(("other.dll", op)),
            &v.cpu,
            safe
        ));
        v.cpu.gpr[2] += 1;
        assert!(!transfer_preserves_code(method, &v.cpu, safe));
        assert!(!graphics_preserves_code(method));
    }
}

#[test]
fn graphics_link_reuse_excludes_guest_writes() {
    for op in [
        "Close",
        "ResetList",
        "QueueSignal",
        "ExecuteCommandLists",
        "GetCompletedValue",
        "GetGPUVirtualAddress",
    ] {
        assert!(graphics_preserves_code(Some(("d3d12.dll", op))));
        assert!(!graphics_preserves_code(Some(("other.dll", op))));
    }
    for op in [
        "Map",
        "GetDesc",
        "Unmap",
        "CreateRenderTargetView",
        "QueryInterface",
    ] {
        assert!(!graphics_preserves_code(Some(("d3d12.dll", op))));
    }
    for op in [
        "PSSetShaderResources",
        "CSSetUnorderedAccessViews",
        "RSSetViewports",
        "OMSetRenderTargets",
        "OMSetBlendState",
        "IASetVertexBuffers",
        "IASetInputLayout",
        "IASetPrimitiveTopology",
        "IASetIndexBuffer",
        "VSSetShader",
        "PSSetShader",
        "CSSetShader",
        "OMSetDepthStencilState",
        "RSSetState",
        "RSSetScissorRects",
        "ClearDepthStencilView",
        "Draw",
        "DrawIndexed",
        "DrawInstanced",
        "DrawIndexedInstanced",
        "Dispatch",
        "ClearRenderTargetView",
    ] {
        assert!(graphics_preserves_code(Some(("d3d11.dll", op))));
        assert!(!graphics_preserves_code(Some(("other.dll", op))));
    }
    for op in [
        "Map",
        "GetDevice",
        "UpdateSubresource",
        "CopySubresourceRegion",
        "CopyResource",
        "RSGetScissorRects",
        "RSGetState",
        "IAGetPrimitiveTopology",
        "OMGetDepthStencilState",
        "OMGetBlendState",
        "CreateBlendState",
        "CreateBuffer",
        "CreateRenderTargetView",
        "GetData",
    ] {
        assert!(!graphics_preserves_code(Some(("d3d11.dll", op))));
    }
    for op in ["Present", "Present1", "GetCurrentBackBufferIndex"] {
        assert!(graphics_preserves_code(Some(("dxgi.dll", op))));
        assert!(!graphics_preserves_code(Some(("other.dll", op))));
    }
    for op in [
        "GetBuffer",
        "GetLastPresentCount",
        "GetDesc",
        "ResizeBuffers",
    ] {
        assert!(!graphics_preserves_code(Some(("dxgi.dll", op))));
    }
}

#[test]
fn terminate_process_only_stops_the_current_guest_and_preserves_status() {
    use crate::pe::IMPORTS;
    for handle in [0, 1234, u64::MAX - 1, u64::MAX] {
        let mut code = vec![0x48, 0xb9];
        code.extend(handle.to_le_bytes());
        code.extend([0x48, 0xba]);
        code.extend(0x12345678fedcba98_u64.to_le_bytes());
        code.extend([0x48, 0xb8]);
        code.extend(IMPORTS.to_le_bytes());
        code.extend([0xff, 0xd0, 0xc3]);
        let mut vm = crate::tests::vm(&code);
        vm.image
            .imports
            .insert(IMPORTS, "kernel32.dll!TerminateProcess".into());
        if handle == u64::MAX {
            vm.sys.tls_atexit = Some(1);
            assert_eq!(vm.run(), Ok(0xfedcba98));
            assert_eq!(vm.cpu.gpr[0], 0xfedcba98);
            assert_eq!(vm.ip, RETURN);
        } else {
            assert_eq!(vm.run(), Ok(0));
            assert_eq!(vm.image.read64(vm.image.teb + 0x68).unwrap() as u32, 6);
        }
    }
}

#[test]
fn tls_callback_reads_normalized_process_parameters_before_entry() {
    let mut vm = crate::tests::vm(&[
        0x8b, 0x05, 0x3a, 0, 0, 0, 0xc3, // entry returns the flag saved at +64
        0x65, 0x48, 0x8b, 4, 0x25, 0x30, 0, 0, 0, // TEB
        0x48, 0x8b, 0x40, 0x60, 0x48, 0x8b, 0x40, 0x20, // PEB -> ProcessParameters
        0x8b, 0x40, 8, 0x89, 5, 0x1f, 0, 0, 0, 0xc3,
    ]);
    vm.image.tls.push(vm.image.entry + 7);
    assert_eq!(vm.run(), Ok(1));
}

#[test]
fn fxsave_across_fragmented_private_pages_checks_entire_area() {
    for protection in [1, 2, 4] {
        let mut vm = crate::tests::vm(&[0x0f, 0xae, 0x03, 0xc3]);
        let img = &mut vm.image;
        let base = vm.sys.virtual_alloc(img, 0, 1 << 34, 0x2000, 4).unwrap();
        let edge = base + (1 << 20);
        assert_eq!(
            vm.sys.virtual_alloc(img, base, 1 << 20, 0x1000, 4),
            Ok(base)
        );
        let neighbor = vm.sys.virtual_alloc(img, 0, 4096, 0x3000, 4).unwrap();
        img.put64(neighbor, 0x1234).unwrap();
        assert_eq!(
            vm.sys.virtual_alloc(img, edge, 4096, 0x1000, protection),
            Ok(edge)
        );
        img.put64(edge - 256, 0xaaaa).unwrap();
        assert!(img.writable(edge - 256, 512).is_err());
        vm.cpu.gpr[3] = edge - 256;
        vm.cpu.ymm[15] = [37, 42, 0, 0];
        let result = vm.run();
        assert_eq!(result.is_ok(), protection == 4, "{result:?}");
        if protection == 4 {
            assert_eq!(vm.image.read64(edge - 256), Ok(0x27f));
            assert_eq!(vm.image.read64(edge + 144), Ok(37));
            assert_eq!(vm.image.read64(edge + 152), Ok(42));
        } else {
            assert_eq!(vm.image.read64(edge - 256), Ok(0xaaaa));
        }
        assert_eq!(vm.image.read64(neighbor), Ok(0x1234));
    }
}

#[test]
fn movups_across_fragmented_private_pages_respects_both_protections() {
    for protection in [1, 2, 4] {
        let mut vm = crate::tests::vm(&[0x0f, 0x11, 0x48, 0xf0, 0xc3]);
        let img = &mut vm.image;
        let base = vm.sys.virtual_alloc(img, 0, 1 << 34, 0x2000, 4).unwrap();
        let edge = base + (1 << 20);
        assert_eq!(
            vm.sys.virtual_alloc(img, base, 1 << 20, 0x1000, 4),
            Ok(base)
        );
        let neighbor = vm.sys.virtual_alloc(img, 0, 4096, 0x3000, 4).unwrap();
        img.put64(neighbor, 0x1234).unwrap();
        assert_eq!(
            vm.sys.virtual_alloc(img, edge, 4096, 0x1000, protection),
            Ok(edge)
        );
        img.put64(edge - 8, 0xaaaa).unwrap();
        assert!(img.writable(edge - 6, 16).is_err());
        vm.cpu.gpr[0] = edge + 10;
        vm.cpu.ymm[1] = [0x1000, 0x5678, 0, 0];
        let result = vm.run();
        assert_eq!(result.is_ok(), protection == 4, "{result:?}");
        if protection == 4 {
            assert_eq!(vm.image.read64(edge - 6), Ok(0x1000));
            assert_eq!(vm.image.read64(edge + 2), Ok(0x5678));
        } else {
            assert_eq!(vm.image.read64(edge - 8), Ok(0xaaaa));
        }
        assert_eq!(vm.image.read64(neighbor), Ok(0x1234));
    }
}

#[cfg(test)]
#[test]
fn import_return_loop_matches_unlinked_execution() {
    let run = |chain, permission| {
        let mut bytes = vec![0xbb, 80, 0, 0, 0, 0x48, 0xbe];
        bytes.extend(crate::pe::IMPORTS.to_le_bytes());
        bytes.extend([0xff, 0xd6, 0xff, 0xcb, 0x75, 0xfa, 0xc3]);
        let mut v = crate::tests::vm(&bytes);
        v.image.imports.insert(
            crate::pe::IMPORTS,
            "kernel32.dll!GetCurrentProcessorNumber".into(),
        );
        v.image.permissions[1] = permission;
        v.chain = chain;
        let result = v.run().unwrap();
        assert_eq!(v.calls, 80);
        assert_eq!(
            v.table.can_resume(v.image.entry + 17, &v.image),
            chain && permission == 0x20
        );
        (result, v.cpu, v.steps, v.blocks, v.image.mem.to_vec())
    };
    for permission in [0x20, 0x40] {
        let linked = run(true, permission);
        let unlinked = run(false, permission);
        assert_eq!(
            (&linked.0, &linked.1, linked.2, linked.3),
            (&unlinked.0, &unlinked.1, unlinked.2, unlinked.3)
        );
        assert!(linked.4 == unlinked.4);
    }
}

#[test]
fn wake_imports_check_address_width_and_preserve_thread_state() {
    use crate::pe::IMPORTS;
    for dll in [
        "kernel32.dll",
        "kernelbase.dll",
        "api-ms-win-core-synch-l1-2-0.dll",
    ] {
        for op in [
            "WakeConditionVariable",
            "WakeAllConditionVariable",
            "WakeByAddressSingle",
            "WakeByAddressAll",
        ] {
            let run = |traced| {
                let mut v = crate::tests::vm(&[0xb8, 77, 0, 0, 0, 0xc3]);
                v.api_trace = traced;
                v.image
                    .imports
                    .insert(IMPORTS, format!("{dll}!{op}").into());
                let err = v.image.teb + 0x68;
                v.image.put64(err, 0x1234).unwrap();
                let page = v
                    .sys
                    .virtual_alloc(&mut v.image, 0, 4096, 0x3000, 2)
                    .unwrap();
                v.cpu.gpr[1] = page + 4096
                    - if op.starts_with("WakeByAddress") {
                        1
                    } else {
                        8
                    };
                assert_eq!(v.invoke(IMPORTS), Ok(0));
                assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
                v.sys.sync.wake = true;
                assert_eq!(v.invoke(IMPORTS), Ok(0));
                assert!(!v.sys.sync.wake);
                assert_eq!(v.image.read64(err), Ok(0x1234));
                v.cpu.gpr[1] += 1;
                assert!(v.invoke(IMPORTS).is_err());
                v.sys.libraries.redirects = vec![v.image.entry];
                assert_eq!(v.invoke(IMPORTS), Ok(77));
                (v.blocks, v.calls, v.returns)
            };
            assert_eq!(run(false), run(true));
        }
    }
    let mut v = crate::tests::vm(&[0xc3]);
    v.cpu.gpr[1] = v.image.stack - 64;
    for name in [
        "other.dll!WakeByAddressSingle",
        "kernel32.dll!WakeAllConditionVariables",
    ] {
        v.image.imports.insert(IMPORTS, name.into());
        assert!(v.invoke(IMPORTS).is_err());
    }
}

#[test]
fn condition_imports_match_traced_errors_and_cover_lock_and_last_error_writes() {
    use crate::pe::IMPORTS;
    for dll in [
        "kernel32.dll",
        "kernelbase.dll",
        "api-ms-win-core-synch-l1-2-0.dll",
    ] {
        let run = |traced| {
            let mut v = crate::tests::vm(&[0xc3]);
            v.api_trace = traced;
            let err = v.image.teb + 0x68;
            let addr = v.image.stack - 320;
            let lock = addr + 64;
            v.image.put64(addr, 0).unwrap();
            v.image.put64(lock, 1).unwrap();
            v.image.put64(err, 0x1234).unwrap();
            v.image
                .imports
                .insert(IMPORTS, format!("{dll}!WaitOnAddress").into());
            v.cpu.gpr[1] = addr;
            v.cpu.gpr[2] = lock;
            v.cpu.gpr[8] = 4;
            v.cpu.gpr[9] = 0;
            assert_eq!(v.invoke(IMPORTS), Ok(1));
            assert_eq!(v.image.read64(err), Ok(0x1234));
            v.cpu.gpr[8] = 3;
            assert_eq!(v.invoke(IMPORTS), Ok(0));
            assert_eq!(v.image.read64(err), Ok(87));
            v.cpu.gpr[8] = 4;
            v.cpu.gpr[2] = addr;
            assert_eq!(v.invoke(IMPORTS), Ok(0));
            assert_eq!(v.image.read64(err), Ok(1460));
            for (op, prepare, acquire, release, shared) in [
                (
                    "SleepConditionVariableCS",
                    "InitializeCriticalSection",
                    "EnterCriticalSection",
                    "LeaveCriticalSection",
                    0,
                ),
                (
                    "SleepConditionVariableSRW",
                    "InitializeSRWLock",
                    "AcquireSRWLockExclusive",
                    "ReleaseSRWLockExclusive",
                    0,
                ),
                (
                    "SleepConditionVariableSRW",
                    "InitializeSRWLock",
                    "AcquireSRWLockShared",
                    "ReleaseSRWLockShared",
                    1,
                ),
            ] {
                for f in [prepare, acquire, op, release] {
                    v.image.imports.insert(IMPORTS, format!("{dll}!{f}").into());
                    v.cpu.gpr[1] = if f == op { addr } else { lock };
                    v.cpu.gpr[2] = lock;
                    v.cpu.gpr[8] = 0;
                    v.cpu.gpr[9] = shared;
                    v.image.put64(err, 0).unwrap();
                    let value = v.invoke(IMPORTS).unwrap();
                    if f == op {
                        assert_eq!(value, 0);
                        assert_eq!(v.image.read64(err), Ok(1460));
                    }
                }
            }
            (v.blocks, v.calls, v.returns)
        };
        assert_eq!(run(false), run(true));
    }
    let mut v = crate::tests::vm(&[0xc3]);
    let edge = v.image.entry;
    v.cpu.watch_end = edge + 512;
    for (op, bytes) in [(ConditionOp::SleepCs, 24), (ConditionOp::SleepSrw, 8)] {
        v.cpu.gpr[2] = edge - bytes;
        assert!(op.preserves_code(&v.image, &v.cpu));
        v.cpu.gpr[2] += 1;
        assert!(!op.preserves_code(&v.image, &v.cpu));
    }
    v.image.teb = edge - 0x68 - 3;
    v.cpu.gpr[2] = v.image.stack - 256;
    for op in [
        ConditionOp::SleepCs,
        ConditionOp::SleepSrw,
        ConditionOp::WaitAddress,
    ] {
        assert!(!op.preserves_code(&v.image, &v.cpu));
    }
}

#[test]
fn tls_imports_match_traced_slots_errors_and_pending_work() {
    use crate::pe::IMPORTS;
    for dll in [
        "kernel32.dll",
        "kernelbase.dll",
        "api-ms-win-core-processthreads-l1-1-0.dll",
    ] {
        let run = |traced| {
            let mut v = crate::tests::vm(&[0xb8, 77, 0, 0, 0, 0xc3]);
            v.api_trace = traced;
            v.recent = Some(Box::default());
            for (i, op) in [
                "TlsAlloc",
                "TlsSetValue",
                "TlsGetValue",
                "TlsGetValue2",
                "TlsFree",
            ]
            .iter()
            .enumerate()
            {
                v.image
                    .imports
                    .insert(IMPORTS + i as u64 * 16, format!("{dll}!{op}").into());
            }
            let err = v.image.teb + 0x68;
            for id in 1..=64 {
                assert_eq!(v.invoke(IMPORTS), Ok(id));
            }
            for id in [1, 63, 64] {
                v.cpu.gpr[1] = id | (0xcafe << 32);
                let value = 0xfeed_f00d_aabb_0000 | id;
                v.cpu.gpr[2] = value;
                v.image.put64(err, u64::MAX).unwrap();
                assert_eq!(v.invoke(IMPORTS + 32), Ok(0));
                assert_eq!(v.image.read64(err), Ok(0xffff_ffff_0000_0000));
                v.image.put64(err, 1234).unwrap();
                assert_eq!(v.invoke(IMPORTS + 16), Ok(1));
                assert_eq!(v.invoke(IMPORTS + 48), Ok(value));
                assert_eq!(v.image.read64(err), Ok(1234));
                v.sys.sync.wake = true;
                assert_eq!(v.invoke(IMPORTS + 32), Ok(value));
                assert!(!v.sys.sync.wake);
                assert_eq!(v.image.read64(err), Ok(0));
                assert_eq!(v.invoke(IMPORTS + 32), Ok(value));
                assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
                assert_eq!(v.invoke(IMPORTS + 64), Ok(1));
                v.image.put64(err, 1234).unwrap();
                assert_eq!(v.invoke(IMPORTS + 48), Ok(0));
                assert_eq!(v.image.read64(err), Ok(1234));
                assert_eq!(v.invoke(IMPORTS + 32), Ok(0));
                assert_eq!(v.image.read64(err), Ok(87));
                assert_eq!(v.invoke(IMPORTS + 16), Ok(0));
            }
            v.cpu.gpr[1] = u64::MAX;
            v.image.put64(err, 1234).unwrap();
            assert_eq!(v.invoke(IMPORTS + 32), Ok(0));
            assert_eq!(v.image.read64(err), Ok(87));
            v.sys.libraries.redirects = vec![0, 0, v.image.entry];
            assert_eq!(v.invoke(IMPORTS + 32), Ok(77));
            (v.blocks, v.calls, v.returns)
        };
        assert_eq!(run(false), run(true));
    }
    let mut v = crate::tests::vm(&[0xc3]);
    for name in ["other.dll!TlsGetValue", "kernel32.dll!TlsGetValue22"] {
        v.image.imports.insert(IMPORTS, name.into());
        assert!(v.invoke(IMPORTS).is_err());
    }
}

#[test]
fn tls_imports_check_last_byte_of_each_write_before_reusing_links() {
    use crate::pe::IMPORTS;
    for (op, offset, bytes) in [
        ("TlsGetValue", 0x68, 4),
        ("TlsGetValue2", 0x68, 0),
        ("TlsSetValue", 0x1488, 8),
    ] {
        for overlaps in [false, true] {
            let mut v = crate::tests::vm(&[0xb8, 77, 0, 0, 0, 0xc3]);
            v.image
                .imports
                .insert(IMPORTS, "kernel32.dll!TlsAlloc".into());
            assert_eq!(v.invoke(IMPORTS), Ok(1));
            let code = v.image.teb + offset + bytes - u64::from(overlaps);
            v.image.exec.push(code..code + 4);
            v.cpu.watch_end = code + 4;
            v.table.sync(&v.image);
            let ip = v.image.entry;
            let slot = Dispatch::index(ip);
            assert_eq!(v.invoke(ip), Ok(77));
            assert_eq!(v.table.links[slot].target(), Some(ip));
            v.image
                .imports
                .insert(IMPORTS, format!("kernel32.dll!{op}").into());
            v.cpu.gpr[1] = 1;
            v.cpu.gpr[2] = 0xdeadbeef;
            assert_eq!(v.invoke(IMPORTS), Ok(u64::from(op == "TlsSetValue")));
            if overlaps && bytes != 0 {
                assert_eq!(v.table.links[slot].target(), None);
                assert!(!v.table.secondary_hit(ip));
            } else {
                assert_eq!(v.table.links[slot].target(), Some(ip));
            }
        }
    }
}
