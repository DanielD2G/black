use super::*;
use std::collections::VecDeque;

pub(super) const ASYNC: &[&str] = &[
    "GetState",
    "GetStatus",
    "SetStatus",
    "GetObject",
    "GetStateNoAddRef",
];
pub(super) const DXGI: &[&str] = &[
    "CloseDeviceHandle",
    "GetVideoService",
    "LockDevice",
    "OpenDeviceHandle",
    "ResetDevice",
    "TestDevice",
    "UnlockDevice",
];
pub(super) const ALLOCATOR: &[&str] = &[
    "SetDirectXManager",
    "UninitializeSampleAllocator",
    "InitializeSampleAllocator",
    "AllocateSample",
    "InitializeSampleAllocatorEx",
];
pub(super) const SYNC: &[&str] = &[
    "Open",
    "Close",
    "SetRange",
    "SetRangeByFrame",
    "GetNextSample",
    "SetStreamsSelected",
    "GetStreamSelected",
    "SetReadStreamSamples",
    "GetReadStreamSamples",
    "GetOutputSetting",
    "SetOutputSetting",
    "GetOutputCount",
    "GetOutputProps",
    "SetOutputProps",
    "GetOutputFormatCount",
    "GetOutputFormat",
    "GetOutputNumberForStream",
    "GetStreamNumberForOutput",
    "GetMaxOutputSampleSize",
    "GetMaxStreamSampleSize",
    "OpenStream",
];
pub(super) const BASE_ALLOCATOR: Guid = guid(0x86cbc910_e533_4751_8e3b_f19b5b806a03);
pub(super) const EXT_ALLOCATOR: Guid = guid(0x545b3a48_3283_4f62_866f_a62d8f598f9f);
const NS_INVALID: u64 = 0xc00d002b;

pub(super) struct Async {
    pub object: u64,
    pub callback: u64,
    pub state: u64,
    status: u32,
}
#[derive(Default)]
pub(super) struct Queue {
    calls: VecDeque<(u64, u64, u64)>,
    active: BTreeMap<u32, u64>,
}

pub(super) fn frame_rate(time: u64) -> (u32, u32) {
    if time == 0 {
        return (0, 0);
    }
    for (num, den) in [
        (24000, 1001),
        (24, 1),
        (25, 1),
        (30000, 1001),
        (30, 1),
        (50, 1),
        (60000, 1001),
        (60, 1),
    ] {
        let ticks = (10_000_000u64 * u64::from(den) + u64::from(num) / 2) / u64::from(num);
        if time.abs_diff(ticks) <= 30 {
            return (num, den);
        }
    }
    let t = time.min(100_000_000) as u32;
    let (mut x, mut y) = (10_000_000, t);
    while y != 0 {
        (x, y) = (y, x % y);
    }
    (10_000_000 / x, t / x)
}

impl System {
    pub(in crate::win) fn mf_pending(&self) -> bool {
        !self.mf.queue.calls.is_empty()
    }

    pub(in crate::win) fn mf_next(&mut self, img: &Image) -> Option<[u64; 5]> {
        if let Some(p) = self.mf.queue.active.remove(&img.tid) {
            let _ = self.mf_release(p);
        }
        while let Some((receiver, slot, argument)) = self.mf.queue.calls.pop_front() {
            if let Ok(proc) = img
                .read64(receiver)
                .and_then(|v| img.read64(v.wrapping_add(8 * slot)))
                && img.callable(proc).is_ok()
            {
                if argument != 0 {
                    self.mf.queue.active.insert(img.tid, argument);
                }
                return Some([proc, receiver, argument, 0, 0]);
            }
            if argument != 0 {
                let _ = self.mf_release(argument);
            }
        }
        None
    }

    pub(super) fn async_ref(&mut self, p: u64, retain: bool) -> Hr {
        if p == 0 {
            return Ok(0);
        }
        if self.mf.objects.contains_key(&p) {
            return if retain {
                self.mf.retain(p)
            } else {
                self.mf_release(p)
            };
        }
        self.mf
            .queue
            .calls
            .push_back((p, if retain { 1 } else { 2 }, 0));
        Ok(0)
    }

    pub(super) fn mf_startup_api(&mut self, img: &mut Image, cpu: &Cpu, op: &str) -> Hr {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        match op {
            "MFAverageTimePerFrameToFrameRate" => {
                let (num, den) = frame_rate(a);
                out(img, c, 4)?;
                put32(img, b, num)?;
                put32(img, c, den)
            }
            "MFTEnumEx" => {
                // No registered MFTs. The reader's built-in codecs are private.
                let (list, count) = (arg(img, cpu, 5)?, arg(img, cpu, 6)?);
                if list == 0 || count == 0 {
                    return Err(INVALID);
                }
                put64(img, list, 0)?;
                put32(img, count, 0)
            }
            "MFGetService" => {
                put64(img, d, 0)?;
                if a == 0 || b == 0 || c == 0 {
                    return Err(POINTER);
                }
                // None of the in-process media objects implement IMFGetService.
                Err(NO_INTERFACE)
            }
            "MFCreateSinkWriterFromURL" => {
                if d == 0 {
                    return Err(INVALID);
                }
                put64(img, d, 0)?;
                if a == 0
                    || !crate::win::string(img, a, true)
                        .map_err(|_| POINTER)?
                        .contains('.')
                {
                    return Err(INVALID);
                }
                // The source reader is read-only. No encoder/sink is registered.
                Err(0xc00d36c4)
            }
            "MFCreateAsyncResult" => {
                put64(img, d, 0)?;
                for ptr in [a, b, c] {
                    if ptr != 0 && !self.mf.objects.contains_key(&ptr) {
                        let table = img.read64(ptr).map_err(|_| POINTER)?;
                        read(img, table, if ptr == b { 40 } else { 24 })?;
                    }
                }
                let result = self.mf_object(
                    img,
                    Kind::Async(Async {
                        object: a,
                        callback: b,
                        state: c,
                        status: 0,
                    }),
                    Store::default(),
                )?;
                for ptr in [a, b, c] {
                    self.async_ref(ptr, true)?;
                }
                put64(img, d, result)
            }
            "MFInvokeCallback" => {
                let Kind::Async(ref result) = self.mf.get(a)?.kind else {
                    return Err(INVALID);
                };
                let callback = result.callback;
                if callback == 0 {
                    return Err(INVALID);
                }
                let table = img.read64(callback).map_err(|_| POINTER)?;
                let proc = img.read64(table.wrapping_add(32)).map_err(|_| POINTER)?;
                img.callable(proc).map_err(|_| INVALID)?;
                self.mf.retain(a)?;
                self.mf.queue.calls.push_back((callback, 4, a));
                Ok(0)
            }
            "MFCreateDXGIDeviceManager" => {
                out(img, a, 4)?;
                self.mf.next_token = self.mf.next_token.wrapping_add(1).max(1);
                let token = self.mf.next_token;
                self.mf_create(img, b, Kind::Manager(token), Store::default())?;
                put32(img, a, token)
            }
            "MFCreateVideoSampleAllocatorEx" => {
                put64(img, b, 0)?;
                if !matches!(guid_at(img, a)?, UNKNOWN | BASE_ALLOCATOR | EXT_ALLOCATOR) {
                    return Err(NO_INTERFACE);
                }
                self.mf_create(img, b, Kind::Allocator(0), Store::default())
            }
            "WMCreateSyncReader" => {
                self.mf_create(img, c, Kind::Sync(Vec::new()), Store::default())
            }
            _ => Err(NOT_IMPL),
        }
    }

    pub(super) fn mf_startup_method(&mut self, img: &mut Image, cpu: &Cpu, op: &str) -> Hr {
        let [a, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        match &mut self.mf.get_mut(a)?.kind {
            Kind::Async(result) => match op {
                "GetStateNoAddRef" => Ok(result.state),
                "GetState" | "GetObject" => {
                    let p = if op == "GetState" {
                        result.state
                    } else {
                        result.object
                    };
                    if p == 0 {
                        return Err(POINTER);
                    }
                    put64(img, b, p)?;
                    self.async_ref(p, true)?;
                    Ok(0)
                }
                "GetStatus" => Ok(result.status.into()),
                "SetStatus" => {
                    result.status = b as u32;
                    Ok(0)
                }
                _ => Err(NOT_IMPL),
            },
            Kind::Manager(token) => match op {
                "OpenDeviceHandle" => {
                    put64(img, b, 0)?;
                    Err(0x80041000)
                }
                "ResetDevice" if b == 0 || c as u32 != *token => Err(INVALID),
                "ResetDevice" => Err(NO_INTERFACE),
                _ => Err(0x80041000),
            },
            Kind::Allocator(size) => match op {
                "SetDirectXManager" if b == 0 => Ok(0),
                "SetDirectXManager" => Err(NO_INTERFACE),
                "UninitializeSampleAllocator" => {
                    *size = 0;
                    Ok(0)
                }
                "InitializeSampleAllocator" | "InitializeSampleAllocatorEx" => {
                    let ty = if op == "InitializeSampleAllocatorEx" {
                        arg(img, cpu, 5)?
                    } else {
                        c
                    };
                    let store = self.mf.media_type(ty)?;
                    if store.id(wave::MAJOR)? != avi::VIDEO {
                        return Err(INVALID_MEDIA);
                    }
                    let Some(Value::U64(dim)) = store.get(avi::SIZE) else {
                        return Err(INVALID_MEDIA);
                    };
                    let (w, h) = ((dim >> 32) as u32, *dim as u32);
                    let bpp = match store.id(wave::SUBTYPE)? {
                        avi::RGB32 => 4,
                        avi::RGB24 => 3,
                        _ => return Err(INVALID_MEDIA),
                    };
                    let Some(bytes) = w
                        .checked_mul(bpp)
                        .and_then(|row| row.checked_add(3))
                        .and_then(|row| (row & !3).checked_mul(h))
                        .filter(|&bytes| bytes > 0 && bytes <= 256 << 20)
                    else {
                        return Err(INVALID_MEDIA);
                    };
                    self.mf.get_mut(a)?.kind = Kind::Allocator(bytes);
                    Ok(0)
                }
                "AllocateSample" => {
                    put64(img, b, 0)?;
                    let bytes = *size;
                    if bytes == 0 {
                        return Err(0xc00d36b6);
                    }
                    let buf = self.mf_buffer(img, bytes, 0)?;
                    let sample = Sample {
                        buffers: vec![buf],
                        ..Sample::default()
                    };
                    let result = self.mf_create(img, b, Kind::Sample(sample), Store::default());
                    if result.is_err() {
                        self.mf_release(buf)?;
                    }
                    result
                }
                _ => Err(NOT_IMPL),
            },
            Kind::Sync(tracks) => match op {
                "Open" => {
                    if !tracks.is_empty() {
                        return Err(NS_INVALID);
                    }
                    if b == 0 {
                        return Err(INVALID);
                    }
                    let file = self.mf_open(img, b)?;
                    let tracks = Track::open_all(file)?;
                    self.mf.get_mut(a)?.kind = Kind::Sync(tracks);
                    Ok(0)
                }
                "Close" if tracks.is_empty() => Err(NS_INVALID),
                "Close" => {
                    tracks.clear();
                    Ok(0)
                }
                "GetOutputCount" => put32(img, b, tracks.len() as u32),
                "GetOutputNumberForStream" | "GetMaxStreamSampleSize" => {
                    let n = (b as u16).wrapping_sub(1) as usize;
                    let track = tracks.get(n).ok_or(0xc00d0033u64)?;
                    put32(
                        img,
                        c,
                        if op == "GetOutputNumberForStream" {
                            n as u32
                        } else {
                            track.packet(0).1
                        },
                    )
                }
                "GetStreamNumberForOutput" | "GetMaxOutputSampleSize" | "GetOutputFormatCount" => {
                    let n = b as u32 as usize;
                    let track = tracks.get(n).ok_or(INVALID)?;
                    if op == "GetStreamNumberForOutput" {
                        out(img, c, 2)?.copy_from_slice(&((n + 1) as u16).to_le_bytes());
                        return Ok(0);
                    }
                    put32(
                        img,
                        c,
                        if op == "GetMaxOutputSampleSize" {
                            track.packet(0).1
                        } else {
                            1
                        },
                    )
                }
                "GetNextSample" if tracks.is_empty() => {
                    put64(img, c, 0)?;
                    Err(NS_INVALID)
                }
                _ => Err(NOT_IMPL),
            },
            _ => Err(NOT_IMPL),
        }
    }
}
