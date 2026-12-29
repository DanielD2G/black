use super::*;

const ENGINE: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "RegisterForCallbacks",
    "UnregisterForCallbacks",
    "CreateSourceVoice",
    "CreateSubmixVoice",
    "CreateMasteringVoice",
    "StartEngine",
    "StopEngine",
    "CommitChanges",
    "GetPerformanceData",
    "SetDebugConfiguration",
];
const LEGACY_ENGINE: &[&str] = &[
    "QueryInterface",
    "AddRef",
    "Release",
    "GetDeviceCount",
    "GetDeviceDetails",
    "Initialize",
    "RegisterForCallbacks",
    "UnregisterForCallbacks",
    "CreateSourceVoice",
    "CreateSubmixVoice",
    "CreateMasteringVoice",
    "StartEngine",
    "StopEngine",
    "CommitChanges",
    "GetPerformanceData",
    "SetDebugConfiguration",
];
const VOICE: &[&str] = &[
    "GetVoiceDetails",
    "SetOutputVoices",
    "SetEffectChain",
    "EnableEffect",
    "DisableEffect",
    "GetEffectState",
    "SetEffectParameters",
    "GetEffectParameters",
    "SetFilterParameters",
    "GetFilterParameters",
    "SetOutputFilterParameters",
    "GetOutputFilterParameters",
    "SetVolume",
    "GetVolume",
    "SetChannelVolumes",
    "GetChannelVolumes",
    "SetOutputMatrix",
    "GetOutputMatrix",
    "DestroyVoice",
];
const SOURCE: &[&str] = &[
    "Start",
    "Stop",
    "SubmitSourceBuffer",
    "FlushSourceBuffers",
    "Discontinuity",
    "ExitLoop",
    "GetState",
    "SetFrequencyRatio",
    "GetFrequencyRatio",
    "SetSourceSampleRate",
];
const MASTER: &[&str] = &["GetChannelMask"];

pub(super) fn factory(op: &str) -> bool {
    matches!(
        op,
        "XAudio2Create" | "#1" | "XAudio2CreateWithVersionInfo" | "#7"
    )
}

pub(super) fn method(op: &str) -> bool {
    op.strip_prefix("XA::").is_some_and(|op| {
        [ENGINE, VOICE, SOURCE, MASTER]
            .iter()
            .any(|t| t.contains(&op))
    })
}

pub(super) fn dword(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

pub(super) fn qword(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

pub(super) fn read(img: &Image, ptr: u64, size: usize) -> Result<&[u8]> {
    let at = img.offset(ptr, size).map_err(|_| POINTER)?;
    Ok(&img.mem[at..at + size])
}

pub(super) fn output(img: &mut Image, ptr: u64, size: usize) -> Result<&mut [u8]> {
    let at = img.writable(ptr, size).map_err(|_| POINTER)?;
    Ok(&mut img.mem[at..at + size])
}

pub(super) fn words(img: &mut Image, ptr: u64, values: &[u32]) -> Result<()> {
    let dst = output(img, ptr, 4 * values.len())?;
    for (word, value) in dst.as_chunks_mut::<4>().0.iter_mut().zip(values) {
        word.copy_from_slice(&value.to_le_bytes());
    }
    Ok(())
}

/// The methods that a callback object of the program has to have.
pub(super) fn table(img: &Image, object: u64, methods: usize) -> Result<()> {
    let table = img.read_word(object).map_err(|_| POINTER)?;
    read(img, table, methods * crate::wow::word() as usize).map(|_| ())
}

pub(super) fn stack(img: &Image, cpu: &Cpu, arg: u64) -> Result<u64> {
    img.read64(cpu.gpr[4].checked_add(arg * 8).ok_or(POINTER)?)
        .map_err(|_| POINTER)
}

pub(super) fn identity(img: &Image, ptr: u64, version: u8) -> Result<()> {
    let iid = if version == 7 {
        0x8bcf1f58_9fe7_4583_8ac6_e2adc465c8bb
    } else if version == 9 {
        0x2b02e3cf_2e0b_4ec3_be45_1b2a3fe7210du128
    } else {
        0x60d8dac8_5aa1_4e8e_b597_2f5e2883d484
    };
    let [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p] = iid.to_be_bytes();
    let actual = read(img, ptr, 16)?;
    if actual == [d, c, b, a, f, e, h, g, i, j, k, l, m, n, o, p]
        || actual == [0, 0, 0, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46]
    {
        Ok(())
    } else {
        Err(0x80004002)
    }
}

impl System {
    pub(super) fn xaudio_object(
        &mut self,
        img: &mut Image,
        dll: &str,
        kind: Option<Kind>,
        out: u64,
    ) -> Result<u64> {
        let (index, base, tail): (_, _, &[&str]) = match kind {
            None if dll == LEGACY => (0, LEGACY_ENGINE, &[]),
            None => (0, ENGINE, &[]),
            Some(Kind::Source) => (1, VOICE, SOURCE),
            Some(Kind::Submix(_)) => (2, VOICE, &[]),
            Some(Kind::Master) if dll == LEGACY => (3, VOICE, &[]),
            Some(Kind::Master) => (3, VOICE, MASTER),
        };
        let index = index
            + match dll {
                LEGACY => 8,
                "xaudio2_9.dll" => 4,
                _ => 0,
            };
        let mut table = self.xaudio.tables[index];
        if table == 0 {
            let module = self.module(dll).ok_or(UNSUPPORTED)?;
            table = self
                .alloc(img, 8 * (base.len() + tail.len()) as u64)
                .map_err(|_| OOM)?;
            for (slot, name) in base.iter().chain(tail).enumerate() {
                let method = self
                    .resolve(img, module, format!("XA::{name}"))
                    .map_err(|_| OOM)?;
                if method == 0 {
                    return Err(UNSUPPORTED);
                }
                img.put64(table + slot as u64 * 8, method)
                    .map_err(|_| POINTER)?;
            }
            self.xaudio.tables[index] = table;
        }
        let this = self.alloc(img, 8).map_err(|_| OOM)?;
        img.put64(this, table).map_err(|_| POINTER)?;
        img.put64(out, this).map_err(|_| POINTER)?;
        Ok(this)
    }
}
