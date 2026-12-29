use super::{
    Cpu, Image, System,
    audio::pcm::{self, Channel::XAudio},
};
use std::collections::BTreeMap;

mod abi;
mod callback;
mod format;
mod mixer;
mod voice;

use abi::*;
use callback::{Callbacks, hears};
use format::Sample;
use mixer::{Pass, Source};
use voice::{Change, Kind, Voice};

type Result<T> = std::result::Result<T, u64>;
const INVALID: u64 = 0x88960001;
pub(super) const DEVICE_LOST: u64 = 0x88960004;
const UNSUPPORTED: u64 = 0x80004001;
const POINTER: u64 = 0x80004003;
const OOM: u64 = 0x8007000e;
const MAX_LEVEL: f32 = 16777216.;

pub(super) const LEGACY: &str = "xaudio2_7.dll";
pub(super) const CLASS: [u8; 16] = super::mf::guid(0x5a508685_a254_4fba_9b82_9a24b00306af);

struct Engine {
    refs: u32,
    version: u8,
    initialized: bool,
    master: u64,
    started: bool,
    lost: bool,
    callbacks: Vec<u64>,
    /// One of the callbacks follows the passes, with or without voices.
    hears: bool,
    changes: Vec<(u32, u64, Change)>,
}

#[derive(Default)]
pub(super) struct State {
    tables: [u64; 12],
    engines: BTreeMap<u64, Engine>,
    voices: BTreeMap<u64, Voice>,
    sources: BTreeMap<u64, Source>,
    callbacks: Callbacks,
    format: Option<(u32, usize)>,
    active: bool,
    scratch: Vec<[f32; 2]>,
}

pub(super) fn exports(dll: &str, op: &str) -> bool {
    matches!(dll, "xaudio2_8.dll" | "xaudio2_9.dll") && (factory(op) || method(op))
}

impl Engine {
    fn runs(&self) -> bool {
        self.started && !self.lost
    }

    fn follows(&self) -> bool {
        self.runs() && self.hears && self.master != 0
    }
}

impl State {
    fn busy(&self) -> bool {
        self.engines.values().any(Engine::follows)
            || self
                .sources
                .iter()
                .any(|(id, src)| src.live() && self.engines[&self.voices[id].owner].runs())
    }

    fn change(&mut self, id: u64, set: u32, change: Change) -> Result<()> {
        let voice = self.voices.get_mut(&id).ok_or(POINTER)?;
        let engine = self.engines.get_mut(&voice.owner).unwrap();
        if set == 0 {
            change.apply(voice, self.sources.get_mut(&id));
        } else {
            if set == u32::MAX {
                return Err(INVALID);
            }
            if engine.changes.len() >= 4096 {
                return Err(OOM);
            }
            engine.changes.push((set, id, change));
        }
        Ok(())
    }

    fn commit(&mut self, owner: u64, set: u32) -> Result<()> {
        if set == u32::MAX {
            return Err(INVALID);
        }
        let engine = self.engines.get_mut(&owner).unwrap();
        for (_, id, change) in engine
            .changes
            .extract_if(.., |(s, _, _)| set == 0 || set == *s)
        {
            if let Some(v) = self.voices.get_mut(&id) {
                change.apply(v, self.sources.get_mut(&id));
            }
        }
        Ok(())
    }

    fn render(&mut self, img: &Image, rate: u32, channels: usize) -> &[f32] {
        let frames = (rate as usize).div_ceil(100);
        self.scratch.resize(frames, [0.; 2]);
        self.scratch.fill([0.; 2]);
        let mut pass = Pass {
            img,
            last: None,
            callbacks: &mut self.callbacks,
            rate,
            out: &mut self.scratch,
        };
        let mut written = 0;
        for (&id, engine) in &self.engines {
            if engine.runs() {
                pass.callbacks.engine(id, &engine.callbacks, 0, 0);
            }
            if engine.follows() {
                written = frames;
            }
        }
        for (&id, src) in &mut self.sources {
            if !src.live() {
                continue;
            }
            let voice = &self.voices[&id];
            if !self.engines[&voice.owner].runs() {
                continue;
            }
            let gains = voice.gains(&self.voices);
            written = written.max(src.mix(id, voice, &gains, &mut pass));
        }
        for (&id, engine) in &self.engines {
            if engine.runs() {
                pass.callbacks.engine(id, &engine.callbacks, 1, 0);
            }
        }
        let data = self.scratch[..written].as_flattened_mut();
        if super::audio::work::recording() {
            return &data[..written * channels];
        }
        if channels == 1 {
            for i in 0..written {
                data[i] = 0.5 * data[2 * i] + 0.5 * data[2 * i + 1];
            }
        }
        let out = &mut data[..written * channels];
        for s in &mut *out {
            *s = if s.is_finite() { s.clamp(-1., 1.) } else { 0. };
        }
        out
    }
}

impl System {
    pub(super) fn xaudio_lost(&mut self) {
        self.audio.close_pcm(XAudio);
        self.audio.forget_endpoint();
        self.xaudio.active = false;
        for (&id, engine) in &mut self.xaudio.engines {
            if engine.master != 0 && !engine.lost {
                engine.lost = true;
                self.xaudio
                    .callbacks
                    .engine(id, &engine.callbacks, 2, DEVICE_LOST);
            }
        }
    }

    fn xaudio_wake(&mut self) -> Result<()> {
        let state = &self.xaudio;
        if !state.active && state.busy() {
            let (rate, channels) = state.format.ok_or(DEVICE_LOST)?;
            #[cfg(test)]
            if self.audio.pcm_padding(XAudio).is_none() {
                self.audio.test_pcm(XAudio, rate, channels);
            }
            if !self.audio.open_pcm(XAudio, rate, channels) {
                self.xaudio_lost();
                return Err(DEVICE_LOST);
            }
            self.xaudio.active = true;
        }
        Ok(())
    }

    pub(super) fn xaudio_poll(&mut self, img: &Image) {
        if !self.xaudio.active {
            return;
        }
        let Some(padding) = self.audio.pcm_padding(XAudio) else {
            self.xaudio_lost();
            return;
        };
        let (rate, channels) = self.xaudio.format.unwrap();
        if padding >= (rate as usize).div_ceil(100) {
            return;
        }
        if !self.xaudio.busy() {
            if padding == 0 {
                self.audio.close_pcm(XAudio);
                self.xaudio.active = false;
            }
            return;
        }
        if self.load.is_some() {
            self.audio.report_pcm(XAudio);
        }
        let data = self.xaudio.render(img, rate, channels);
        if !self.audio.write_pcm(XAudio, data) {
            self.xaudio_lost();
        }
    }

    fn xaudio_destroy(&mut self, id: u64) {
        let state = &mut self.xaudio;
        let Some(v) = state.voices.remove(&id) else {
            return;
        };
        let engine = state.engines.get_mut(&v.owner).unwrap();
        if v.kind == Kind::Master {
            engine.master = 0;
        }
        state.sources.remove(&id);
        state.callbacks.cancel(id, None);
        engine.changes.retain(|&(_, target, _)| target != id);
        self.free(id);
    }

    fn xaudio_release(&mut self, id: u64) -> u64 {
        let engine = self.xaudio.engines.get_mut(&id).unwrap();
        engine.refs -= 1;
        if engine.refs != 0 {
            return engine.refs.into();
        }
        // Cancel the whole engine while every voice still identifies its owner.
        // Its deferred changes go away with the engine.
        let state = &mut self.xaudio;
        state.callbacks.cancel_engine(id, &state.voices);
        let voices: Vec<_> = state
            .voices
            .iter()
            .filter_map(|(&p, v)| (v.owner == id).then_some(p))
            .collect();
        for voice in voices {
            self.xaudio.voices.remove(&voice);
            self.xaudio.sources.remove(&voice);
            self.free(voice);
        }
        self.xaudio.engines.remove(&id);
        self.free(id);
        0
    }

    fn xaudio_create_voice(
        &mut self,
        dll: &str,
        op: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<()> {
        let [owner, out, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        img.put64(out, 0).map_err(|_| POINTER)?;
        let engine = &self.xaudio.engines[&owner];
        if engine.lost {
            return Err(DEVICE_LOST);
        }
        if self.xaudio.voices.len() >= 512 {
            return Err(OOM);
        }
        let mut source = None;
        let mut voice = match op {
            "CreateMasteringVoice" => {
                if engine.master != 0 {
                    return Err(INVALID);
                }
                if stack(img, cpu, 5)? as u32 & !0x10000 != 0
                    || stack(img, cpu, 6)? != 0
                    || stack(img, cpu, 7)? != 0
                {
                    return Err(UNSUPPORTED);
                }
                let (rate, channels) = if cfg!(test) && self.audio.pcm_padding(XAudio).is_none() {
                    (48_000, 2)
                } else {
                    self.audio.xaudio_format().ok_or(DEVICE_LOST)?
                };
                let count = if c as u32 == 0 {
                    channels
                } else {
                    c as u32 as usize
                };
                let input = if d as u32 == 0 { rate } else { d as u32 };
                if !(1..=2).contains(&count) || !(1000..=200000).contains(&input) {
                    return Err(INVALID);
                }
                self.xaudio.format = Some((rate, channels));
                Voice::new(owner, Kind::Master, count, input, 0)
            }
            "CreateSubmixVoice" => {
                if stack(img, cpu, 5)? as u32 != 0 || stack(img, cpu, 8)? != 0 {
                    return Err(UNSUPPORTED);
                }
                if !(1..=2).contains(&(c as u32)) || !(1000..=200000).contains(&(d as u32)) {
                    return Err(INVALID);
                }
                Voice::new(
                    owner,
                    Kind::Submix(stack(img, cpu, 6)? as u32),
                    c as u32 as usize,
                    d as u32,
                    0,
                )
            }
            _ => {
                let (sample, channels, rate) = Sample::format(img, c)?;
                let max_ratio = f32::from_bits(stack(img, cpu, 5)? as u32);
                let callback = stack(img, cpu, 6)?;
                if !(1. / 1024. ..=1024.).contains(&max_ratio) {
                    return Err(INVALID);
                }
                if callback != 0 {
                    table(img, callback, 7)?;
                }
                if d as u32 & !0x16 != 0 || stack(img, cpu, 8)? != 0 {
                    return Err(UNSUPPORTED);
                }
                let hears = hears(img, callback);
                source = Some(Source::new(sample, channels, max_ratio, callback, hears));
                Voice::new(owner, Kind::Source, channels, rate, d as u32)
            }
        };
        if voice.kind != Kind::Master {
            (voice.dest, voice.matrix) = voice.route(&self.xaudio, img, stack(img, cpu, 7)?)?;
        }
        let id = self.xaudio_object(img, dll, Some(voice.kind), out)?;
        if voice.kind == Kind::Master {
            self.xaudio.engines.get_mut(&owner).unwrap().master = id;
        }
        if let Some(src) = source {
            self.xaudio.sources.insert(id, src);
        }
        self.xaudio.voices.insert(id, voice);
        Ok(())
    }
    pub(super) fn xaudio_call(&mut self, dll: &str, op: &str, cpu: &Cpu, img: &mut Image) -> u64 {
        self.xaudio_dispatch(dll, op, cpu, img)
            .unwrap_or_else(|hr| hr)
    }

    pub(super) fn xaudio_legacy_live(&self) -> bool {
        self.xaudio.engines.values().any(|e| e.version == 7)
    }

    pub(super) fn xaudio_legacy_instance(
        &mut self,
        img: &mut Image,
        context: u32,
        iid: u64,
        out: u64,
    ) -> u64 {
        if context & 1 == 0 {
            return 0x80040154;
        }
        identity(img, iid, 7)
            .and_then(|()| self.xaudio_engine(img, LEGACY, out))
            .unwrap_or_else(|hr| hr)
    }

    fn xaudio_engine(&mut self, img: &mut Image, dll: &str, id: u64) -> Result<u64> {
        if self.xaudio.engines.len() >= 32 {
            return Err(OOM);
        }
        let ptr = self.xaudio_object(img, dll, None, id)?;
        self.xaudio.engines.insert(
            ptr,
            Engine {
                refs: 1,
                version: match dll {
                    LEGACY => 7,
                    "xaudio2_9.dll" => 9,
                    _ => 8,
                },
                initialized: dll != LEGACY,
                master: 0,
                started: dll != LEGACY,
                lost: false,
                callbacks: Vec::new(),
                hears: false,
                changes: Vec::new(),
            },
        );
        Ok(0)
    }
    fn xaudio_dispatch(&mut self, dll: &str, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [id, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if factory(op) {
            img.put64(id, 0).map_err(|_| POINTER)?;
            if b as u32 & !1 != 0 {
                return Err(INVALID);
            }
            return self.xaudio_engine(img, dll, id);
        }
        let op = op.strip_prefix("XA::").ok_or(UNSUPPORTED)?;
        if let Some(engine) = self.xaudio.engines.get_mut(&id) {
            match op {
                "QueryInterface" => {
                    img.put64(c, 0).map_err(|_| POINTER)?;
                    identity(img, b, engine.version)?;
                    img.put64(c, id).map_err(|_| POINTER)?;
                    engine.refs = engine.refs.saturating_add(1);
                }
                "AddRef" => {
                    engine.refs = engine.refs.saturating_add(1);
                    return Ok(engine.refs.into());
                }
                "Release" => return Ok(self.xaudio_release(id)),
                "GetDeviceCount" if engine.version == 7 => words(
                    img,
                    b,
                    &[u32::from(self.audio.xaudio_format().is_some())],
                )?,
                "GetDeviceDetails" if engine.version == 7 => {
                    if b as u32 != 0 {
                        return Err(INVALID);
                    }
                    self.audio
                        .device_details(output(img, c, 1068)?)
                        .ok_or(INVALID)?;
                }
                "Initialize" if engine.version == 7 => {
                    if engine.initialized || b as u32 & !1 != 0 {
                        return Err(INVALID);
                    }
                    engine.initialized = true;
                    engine.started = true;
                }
                _ if !engine.initialized => return Err(INVALID),
                "RegisterForCallbacks" => {
                    table(img, b, 3)?;
                    if engine.callbacks.contains(&b) {
                        return Err(INVALID);
                    }
                    if engine.callbacks.len() >= 64 {
                        return Err(OOM);
                    }
                    engine.callbacks.push(b);
                    engine.hears = engine.callbacks.iter().any(|&r| hears(img, r));
                    self.xaudio_wake()?;
                }
                "UnregisterForCallbacks" => {
                    engine.callbacks.retain(|&r| r != b);
                    engine.hears = engine.callbacks.iter().any(|&r| hears(img, r));
                    self.xaudio.callbacks.cancel(id, Some(b));
                }
                "CreateSourceVoice" | "CreateSubmixVoice" | "CreateMasteringVoice" => {
                    self.xaudio_create_voice(dll, op, cpu, img)?;
                    self.xaudio_wake()?;
                }
                "StartEngine" => {
                    if engine.lost {
                        return Err(DEVICE_LOST);
                    }
                    engine.started = true;
                    self.xaudio_wake()?;
                }
                "StopEngine" => engine.started = false,
                "CommitChanges" => {
                    self.xaudio.commit(id, b as u32)?;
                    self.xaudio_wake()?;
                }
                "GetPerformanceData" => {
                    let mut data = [0u32; 16];
                    data[7] = self.audio.pcm_padding(XAudio).unwrap_or_default() as u32;
                    for (&p, v) in self.xaudio.voices.iter().filter(|(_, v)| v.owner == id) {
                        match v.kind {
                            Kind::Source => {
                                let src = &self.xaudio.sources[&p];
                                data[10] += 1;
                                if src.started {
                                    data[9] += 1;
                                    data[12] += u32::from(
                                        src.ratio != 1.
                                            || self.xaudio.format.is_some_and(|(r, _)| r != v.rate),
                                    );
                                    data[13] += u32::from(v.dest != 0);
                                }
                            }
                            Kind::Submix(_) => data[11] += 1,
                            Kind::Master => {}
                        }
                    }
                    words(img, b, &data)?;
                }
                "SetDebugConfiguration" => {}
                _ => return Err(UNSUPPORTED),
            }
            return Ok(0);
        }
        let v = self.xaudio.voices.get(&id).ok_or(POINTER)?;
        match op {
            "DestroyVoice" => {
                if !self.xaudio.voices.values().any(|v| v.dest == id) {
                    self.xaudio_destroy(id);
                }
            }
            "GetVoiceDetails" if dll == LEGACY => {
                words(img, b, &[v.flags, v.channels as u32, v.rate])?
            }
            "GetVoiceDetails" => words(img, b, &[v.flags, 0, v.channels as u32, v.rate])?,
            "GetChannelMask" if v.kind == Kind::Master => {
                words(img, b, &[if v.channels == 1 { 4 } else { 3 }])?
            }
            "SetOutputVoices" => {
                let route = v.route(&self.xaudio, img, b)?;
                let v = self.xaudio.voices.get_mut(&id).unwrap();
                (v.dest, v.matrix) = route;
            }
            "SetEffectChain" if b == 0 => {}
            "GetEffectState" => words(img, c, &[0])?,
            "SetVolume" => {
                let volume = level(f32::from_bits(cpu.ymm[1][0] as u32))?;
                self.xaudio.change(id, c as u32, Change::Volume(volume))?;
            }
            "GetVolume" => words(img, b, &[v.volume.to_bits()])?,
            "SetChannelVolumes" | "GetChannelVolumes" => {
                if b as u32 as usize != v.channels || c == 0 {
                    return Err(INVALID);
                }
                if op == "GetChannelVolumes" {
                    words(img, c, &v.levels.map(f32::to_bits)[..v.channels])?;
                } else {
                    let values = read(img, c, v.channels * 4)?;
                    let mut levels = [1.; 8];
                    for (i, x) in levels[..v.channels].iter_mut().enumerate() {
                        *x = level(f32::from_bits(dword(values, 4 * i)))?;
                    }
                    self.xaudio.change(id, d as u32, Change::Channels(levels))?;
                }
            }
            "SetOutputMatrix" | "GetOutputMatrix" => {
                let dest = self.xaudio.voices.get(&v.dest).ok_or(INVALID)?;
                if b != 0 && b != v.dest
                    || c as u32 as usize != v.channels
                    || d as u32 as usize != dest.channels
                {
                    return Err(INVALID);
                }
                let ptr = stack(img, cpu, 5)?;
                let size = 4 * v.channels * dest.channels;
                if op == "GetOutputMatrix" {
                    let data = output(img, ptr, size)?;
                    for (i, s) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                        s.copy_from_slice(&v.matrix[i % v.channels][i / v.channels].to_le_bytes());
                    }
                } else {
                    let data = read(img, ptr, size)?;
                    let mut matrix = [[0.; 2]; 8];
                    for i in 0..size / 4 {
                        matrix[i % v.channels][i / v.channels] =
                            level(f32::from_bits(dword(data, 4 * i)))?;
                    }
                    self.xaudio.change(
                        id,
                        stack(img, cpu, 6)? as u32,
                        Change::Matrix(v.dest, matrix),
                    )?;
                }
            }
            _ => {
                let src = self.xaudio.sources.get_mut(&id).ok_or(UNSUPPORTED)?;
                match op {
                    "Start" | "Stop" => {
                        if b as u32 != 0 && !(op == "Stop" && b as u32 == 0x20) {
                            return Err(INVALID);
                        }
                        if self.xaudio.engines[&v.owner].lost {
                            return Err(DEVICE_LOST);
                        }
                        self.xaudio
                            .change(id, c as u32, Change::Running(op == "Start"))?;
                        if op == "Start" && c as u32 == 0 {
                            self.xaudio_wake()?;
                        }
                    }
                    "SubmitSourceBuffer" => {
                        if c != 0 {
                            return Err(UNSUPPORTED);
                        }
                        if self.xaudio.engines[&v.owner].lost {
                            return Err(DEVICE_LOST);
                        }
                        src.submit(img, b)?;
                        let started = src.started;
                        self.xaudio.callbacks.submitted(id);
                        if started {
                            self.xaudio_wake()?;
                        }
                    }
                    "FlushSourceBuffers" => src.flush(id, &mut self.xaudio.callbacks),
                    "Discontinuity" => src.discontinuity(),
                    "ExitLoop" => self.xaudio.change(id, b as u32, Change::ExitLoop)?,
                    "GetState" => {
                        let s = self
                            .xaudio
                            .callbacks
                            .snapshot(id, img.tid)
                            .unwrap_or_else(|| src.snapshot());
                        let data = output(img, b, 20)?;
                        data[..8].copy_from_slice(&s.context.to_le_bytes());
                        data[8..12].copy_from_slice(&s.queued.to_le_bytes());
                        if dll == LEGACY || c & 0x100 == 0 {
                            data[12..].copy_from_slice(&s.played.to_le_bytes());
                        }
                    }
                    "SetFrequencyRatio" => {
                        let ratio = f32::from_bits(cpu.ymm[1][0] as u32);
                        if !ratio.is_finite() || ratio <= 0. || v.flags & 6 != 0 {
                            return Err(INVALID);
                        }
                        let ratio = ratio.clamp(1. / 1024., src.max_ratio);
                        self.xaudio.change(id, c as u32, Change::Ratio(ratio))?;
                    }
                    "GetFrequencyRatio" => words(img, b, &[src.ratio.to_bits()])?,
                    "SetSourceSampleRate" => {
                        let rate = b as u32;
                        if !(1000..=200000).contains(&rate)
                            || src.snapshot().queued != 0
                            || v.flags & 4 != 0
                        {
                            return Err(INVALID);
                        }
                        self.xaudio.voices.get_mut(&id).unwrap().rate = rate;
                    }
                    _ => return Err(UNSUPPORTED),
                }
            }
        }
        Ok(0)
    }
}

fn level(v: f32) -> Result<f32> {
    if v.is_finite() {
        Ok(v.clamp(-MAX_LEVEL, MAX_LEVEL))
    } else {
        Err(INVALID)
    }
}

#[cfg(test)]
mod tests;
