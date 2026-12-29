use super::*;
mod adpcm;
mod interleaved;
mod stream;

#[test]
fn exports_are_scoped_to_their_dll() {
    assert!(exports(PLATFORM, "MFCreateSample"));
    assert!(!exports("mf.dll", "MFCreateSample"));
    assert!(exports(READWRITE, "MFCreateSourceReaderFromURL"));
    assert!(!exports(PLATFORM, "MFCreateSourceReaderFromURL"));
    assert!(exports("mf.dll", "MFCreateSourceResolver"));
    assert!(exports(PLATFORM, "MFCreateSourceResolver"));
    assert!(!exports(READWRITE, "MF::SetSampleTime"));
    assert!(!exports(PLATFORM, "MF::ReadSample"));
}

const URL: &str = "mfreadwrite.dll!MFCreateSourceReaderFromURL";
const MEDIA: u64 = 0xffffffff;
const ALL: u64 = 0xfffffffe;
const AUDIO: u64 = 0xfffffffd;

pub(in crate::win) struct Guest {
    pub(in crate::win) sys: System,
    pub(in crate::win) img: Image,
    pub(in crate::win) p: u64,
}

impl Guest {
    pub(in crate::win) fn new() -> Self {
        let img = crate::tests::vm(&[0xc3]).image;
        let sys = System::new(&img);
        let p = img.stack - 16384;
        Self { sys, img, p }
    }

    pub(in crate::win) fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = self.img.stack - 128;
        for (reg, &arg) in [1, 2, 8, 9].into_iter().zip(args) {
            cpu.gpr[reg] = arg;
        }
        for (slot, &value) in args.iter().enumerate().skip(4) {
            self.img
                .put64(cpu.gpr[4] + (slot + 1) as u64 * 8, value)
                .unwrap();
        }
        self.sys
            .call(name, &mut cpu, &mut self.img, false, &[])
            .unwrap();
        assert_eq!(cpu.gpr[4], self.img.stack - 120);
        cpu.gpr[0]
    }

    pub(in crate::win) fn method(&mut self, ptr: u64, slot: u64, args: &[u64]) -> u64 {
        let table = self.qword(ptr);
        let function = self.qword(table + slot * 8);
        let name = self.sys.functions[&function].clone();
        self.call(&name, &[&[ptr], args].concat())
    }

    pub(in crate::win) fn qword(&self, ptr: u64) -> u64 {
        self.img.read64(ptr).unwrap()
    }
    pub(in crate::win) fn dword(&self, ptr: u64) -> u32 {
        self.qword(ptr) as u32
    }

    pub(in crate::win) fn bytes(&mut self, ptr: u64, data: &[u8]) {
        out(&mut self.img, ptr, data.len())
            .unwrap()
            .copy_from_slice(data);
    }

    pub(in crate::win) fn text(&mut self, ptr: u64, text: &str) {
        self.bytes(
            ptr,
            &text
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        );
    }

    fn make(&mut self, name: &str) -> u64 {
        let dest = self.p + 1024;
        assert_eq!(
            self.call(&format!("mfplat.dll!MFCreate{name}"), &[dest, 0]),
            0
        );
        self.qword(dest)
    }

    fn buffer(&mut self, data: &[u8]) -> u64 {
        let dest = self.p + 1032;
        assert_eq!(
            self.call(
                "mfplat.dll!MFCreateAlignedMemoryBuffer",
                &[data.len() as u64, 63, dest]
            ),
            0
        );
        let buf = self.qword(dest);
        assert_eq!(self.method(buf, 3, &[dest, dest + 8, dest + 16]), 0);
        let storage = self.qword(dest);
        assert_eq!(storage % 64, 0);
        assert_eq!(self.dword(dest + 8) as usize, data.len());
        assert_eq!(self.dword(dest + 16), 0);
        self.bytes(storage, data);
        assert_eq!(self.method(buf, 4, &[]), 0);
        assert_eq!(self.method(buf, 6, &[data.len() as u64 + 1]), INVALID);
        assert_eq!(self.method(buf, 6, &[data.len() as u64]), 0);
        buf
    }

    fn fixture(&mut self, bytes: Vec<u8>) -> u64 {
        let url = self.p + 4096;
        self.text(url, "file:///C:/Samples/Clip.wav");
        self.sys
            .files
            .files
            .insert(r"c:\samples\clip.wav".into(), bytes.into());
        url
    }
}

fn wav(tag: u16, bits: u16, rate: u32, pcm: &[u8]) -> Vec<u8> {
    let stride = bits / 8;
    let mut bytes = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0".to_vec();
    bytes.extend(tag.to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
    bytes.extend(rate.to_le_bytes());
    bytes.extend((rate * u32::from(stride)).to_le_bytes());
    bytes.extend(stride.to_le_bytes());
    bytes.extend(bits.to_le_bytes());
    bytes.extend(b"JUNK\x03\0\0\0xyz\0data");
    bytes.extend((pcm.len() as u32).to_le_bytes());
    bytes.extend(pcm);
    if !pcm.len().is_multiple_of(2) {
        bytes.push(0);
    }
    let len = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&len.to_le_bytes());
    bytes
}

#[test]
fn startup_lifetime_and_invalid_pointer_handling() {
    let mut g = Guest::new();
    let p = g.p;
    let url = g.fixture(wav(1, 8, 8000, b"abcd"));
    assert_eq!(g.call("mfplat.dll!MFStartup", &[0x30070, 0]), 0xc00d36e3);
    assert_eq!(g.call(URL, &[url, 0, p]), 0xc00d36b0);
    assert_eq!(g.qword(p), 0);
    assert_eq!(g.call("mfplat.dll!MFStartup", &[0x10070, 0]), 0);
    assert_eq!(g.call("mfplat.dll!MFStartup", &[0x20070, 1]), 0);
    assert_eq!(g.call("mfplat.dll!MFShutdown", &[]), 0);
    assert_eq!(g.call(URL, &[url, 0, u64::MAX]), POINTER);
    assert_eq!(g.call(URL, &[url, 0, p]), 0);
    let reader = g.qword(p);
    assert_eq!(g.method(reader, 2, &[]), 0);
    assert!(g.sys.mf.objects.is_empty());
    assert_eq!(g.call("mfplat.dll!MFShutdown", &[]), 0);
    assert_eq!(g.call(URL, &[url, 0, p]), 0xc00d36b0);
    // The largest ones, until there is no memory for another.
    let refused = (0..16)
        .map(|_| g.call("mfplat.dll!MFCreateMemoryBuffer", &[0xffffffff, p]))
        .find(|&result| result != 0);
    assert_eq!(refused, Some(OUT_OF_MEMORY));
    assert_eq!(g.qword(p), 0);
    assert_eq!(
        g.call("mfplat.dll!MFCreateAlignedMemoryBuffer", &[4, 5, p]),
        INVALID
    );
}

#[test]
fn attributes_roundtrip_preserve_order_sizes_and_variant_ownership() {
    let mut g = Guest::new();
    let p = g.p;
    let a = g.make("Attributes");
    let b = g.make("MediaType");
    g.bytes(p, &wave::RATE);
    g.bytes(p + 16, &wave::CHANNELS);
    g.bytes(p + 32, &wave::MAJOR);
    g.bytes(p + 48, &wave::AUDIO);
    assert_eq!(g.method(a, 7, &[p, p + 100]), MISSING);
    assert_eq!(g.method(a, 21, &[p, 48000]), 0);
    assert_eq!(g.method(a, 8, &[p, p + 100]), INVALID_TYPE);
    assert_eq!(g.method(a, 22, &[p + 16, u64::MAX]), 0);
    assert_eq!(g.method(a, 24, &[p + 32, p + 48]), 0);
    assert_eq!(g.method(a, 21, &[p, 44100]), 0);
    assert_eq!(g.method(a, 3, &[p, 0]), 0);
    assert_eq!(g.method(a, 31, &[0, p + 80, p + 96]), 0);
    assert_eq!(guid_at(&g.img, p + 80), Ok(wave::RATE));
    assert_eq!(g.qword(p + 96), 19);
    assert_eq!(g.qword(p + 104), 44100);
    assert_eq!(g.method(a, 31, &[3, p + 80, 0]), INVALID);
    assert_eq!(g.method(a, 32, &[b]), 0);
    assert_eq!(g.method(b, 33, &[p + 64]), 0);
    assert_eq!(guid_at(&g.img, p + 64), Ok(wave::AUDIO));
    assert_eq!(g.method(b, 8, &[p + 16, p + 64]), 0);
    assert_eq!(g.qword(p + 64), u64::MAX);
    for mode in 0..=4 {
        assert_eq!(g.method(a, 6, &[b, mode, p + 64]), 0);
        assert_eq!(g.dword(p + 64), 1);
    }
    assert_eq!(g.method(a, 19, &[p + 16]), 0);
    assert_eq!(g.method(a, 6, &[b, 2, p + 64]), 0);
    assert_eq!(g.dword(p + 64), 0);
    assert_eq!(g.method(a, 6, &[b, 0, p + 64]), 0);
    assert_eq!(g.dword(p + 64), 1);
    g.text(p + 128, "Ñ🎵");
    assert_eq!(g.method(a, 25, &[p, p + 128]), 0);
    assert_eq!(g.method(a, 12, &[p, p + 160, 3, p + 80]), 0x8007007a);
    assert_eq!(g.dword(p + 80), 3);
    assert_eq!(g.method(a, 12, &[p, p + 160, 4, p + 80]), 0);
    assert_eq!(g.qword(p + 128), g.qword(p + 160));
    assert_eq!(g.method(a, 26, &[p + 16, p + 128, 7]), 0);
    assert_eq!(g.method(a, 15, &[p + 16, p + 192, 3, p + 80]), 0x8007007a);
    assert_eq!(g.dword(p + 80), 7);
    assert_eq!(g.method(a, 15, &[p + 16, p + 192, 7, 0]), 0);
    assert_eq!(read(&g.img, p + 192, 7), read(&g.img, p + 128, 7));
    for (key, vt, offset) in [(p, 31, 8), (p + 16, 0x1011, 16), (p + 32, 72, 8)] {
        assert_eq!(g.method(a, 3, &[key, p + 96]), 0);
        assert_eq!(g.qword(p + 96), vt);
        let allocated = g.qword(p + 96 + offset);
        assert!(g.sys.allocations.contains_key(&allocated));
        assert_eq!(g.method(b, 18, &[key, p + 96]), 0);
        assert_eq!(g.method(b, 5, &[key, p + 96, p + 80]), 0);
        assert_eq!(g.dword(p + 80), 1);
        assert_eq!(g.call("ole32.dll!PropVariantClear", &[p + 96]), 0);
        assert_eq!(read(&g.img, p + 96, 24).unwrap(), &[0; 24]);
        assert!(!g.sys.allocations.contains_key(&allocated));
    }
    assert_eq!(g.method(a, 2, &[]), 0);
    assert_eq!(g.method(b, 2, &[]), 0);
    assert_eq!(g.sys.mf.blob_bytes, 0);
}

#[test]
fn unknown_variants_and_inherited_interfaces_hold_independent_references() {
    let mut g = Guest::new();
    let p = g.p;
    let sample = g.make("Sample");
    let a = g.make("Attributes");
    g.bytes(p, &ATTRIBUTES);
    g.bytes(p + 16, &Interface::Buffer.iid());
    assert_eq!(g.method(sample, 0, &[p + 16, p + 32]), NO_INTERFACE);
    assert_eq!(g.qword(p + 32), 0);
    assert_eq!(g.method(sample, 0, &[p, p + 32]), 0);
    assert_eq!(g.qword(p + 32), sample);
    assert_eq!(g.method(sample, 2, &[]), 1);
    assert_eq!(g.method(a, 27, &[p, sample]), 0);
    assert_eq!(g.method(sample, 2, &[]), 1);
    assert_eq!(g.method(a, 3, &[p, p + 64]), 0);
    assert_eq!(g.qword(p + 64), 13);
    assert_eq!(g.qword(p + 72), sample);
    assert_eq!(g.method(a, 17, &[p, p, p + 32]), 0);
    assert_eq!(g.method(sample, 2, &[]), 2);
    assert_eq!(g.method(a, 2, &[]), 0);
    assert_eq!(g.call("ole32.dll!PropVariantClear", &[p + 64]), 0);
    assert!(g.sys.mf.objects.is_empty());
}

#[test]
fn sample_coalesces_only_valid_bytes_and_releases_all_backing_storage() {
    let mut g = Guest::new();
    let p = g.p;
    let s = g.make("Sample");
    assert_eq!(g.method(s, 35, &[p]), 0xc00d36c8);
    assert_eq!(g.method(s, 37, &[p]), 0xc00d36c9);
    assert_eq!(g.method(s, 41, &[p]), 0x8000ffff);
    assert_eq!(g.method(s, 36, &[u64::MAX]), 0);
    assert_eq!(g.method(s, 35, &[p]), 0);
    assert_eq!(g.qword(p), u64::MAX);
    let a = g.buffer(b"one!");
    let b = g.buffer(b"two");
    assert_eq!(g.method(a, 6, &[3]), 0);
    for ptr in [a, b] {
        assert_eq!(g.method(s, 42, &[ptr]), 0);
        assert_eq!(g.method(ptr, 2, &[]), 1);
    }
    let tiny = g.buffer(b"123");
    assert_eq!(g.method(s, 46, &[tiny]), 0xc00d36b1);
    assert_eq!(g.method(tiny, 5, &[p]), 0);
    assert_eq!(g.dword(p), 0);
    assert_eq!(g.method(tiny, 2, &[]), 0);
    assert_eq!(g.method(s, 45, &[p]), 0);
    assert_eq!(g.dword(p), 6);
    assert_eq!(g.method(s, 41, &[u64::MAX]), POINTER);
    assert_eq!(g.method(s, 39, &[p]), 0);
    assert_eq!(g.dword(p), 2);
    assert_eq!(g.method(s, 41, &[p]), 0);
    let single = g.qword(p);
    assert!(!g.sys.mf.objects.contains_key(&a));
    assert!(!g.sys.mf.objects.contains_key(&b));
    assert_eq!(g.method(s, 41, &[p]), 0);
    assert_eq!(g.qword(p), single);
    assert_eq!(g.method(single, 2, &[]), 2);
    assert_eq!(g.method(s, 43, &[1]), INVALID);
    assert_eq!(g.method(s, 43, &[0]), 0);
    assert_eq!(g.method(s, 2, &[]), 0);
    assert_eq!(g.method(single, 3, &[p, 0, p + 8]), 0);
    assert_eq!(g.dword(p + 8), 6);
    assert_eq!(read(&g.img, g.qword(p), 6).unwrap(), b"onetwo");
    assert_eq!(g.method(single, 4, &[]), 0);
    assert_eq!(g.method(single, 2, &[]), 0);
    assert!(g.sys.aligned.is_empty());
    assert!(g.sys.mf.objects.is_empty());
}

#[test]
fn corrupt_chunks_and_partial_pcm_frames_are_rejected_before_reading() {
    let valid = wav(1, 16, 44100, &[0, 1, 2, 3]);
    let parse = |b| Wave::open(Rc::new(File::Temp(b)));
    for n in 0..valid.len() {
        assert!(parse(valid[..n].to_vec()).is_err(), "truncated at {n}");
    }
    for (offset, byte) in [
        (0, 0),
        (8, 0),
        (16, 255),
        (20, 2),
        (22, 0),
        (24, 0),
        (28, 1),
        (32, 8),
        (34, 9),
        (40, 255),
        (52, 255),
    ] {
        let mut bytes = valid.clone();
        bytes[offset] = byte;
        assert!(parse(bytes).is_err(), "offset {offset}");
    }
    assert!(parse(wav(1, 24, 44100, &[1, 2])).is_err());
    assert!(parse(wav(3, 16, 48000, &[0, 1])).is_err());
    assert!(parse(wav(1, 8, 0, &[])).is_err());
    let mut duplicate = valid.clone();
    duplicate.extend(b"data\0\0\0\0");
    let len = duplicate.len() as u32 - 8;
    duplicate[4..8].copy_from_slice(&len.to_le_bytes());
    assert!(parse(duplicate).is_err());
    let parsed = parse(valid).unwrap();
    assert_eq!(parsed.frames, 2);
    assert_eq!(parsed.time(parsed.frames), 453);
    let odd = parse(wav(1, 8, 22050, &[1, 2, 3])).unwrap();
    assert_eq!(odd.frames, 3);
}

#[test]
fn time_seek_inverts_truncated_timestamps_without_cumulative_drift() {
    for rate in [1, 8000, 11025, 44100, 48000, 96000, 192000, 768000] {
        let wave = Wave::open(Rc::new(File::Temp(wav(1, 8, rate, &vec![0; 65539])))).unwrap();
        let mut time = 0;
        for frame in 0..wave.frames {
            assert_eq!(wave.seek(time), frame);
            assert_eq!(wave.seek(wave.time(frame + 1) - 1), frame);
            time = wave.time(frame + 1);
        }
        assert_eq!(wave.seek(time), wave.frames);
        assert_eq!(wave.seek(i64::MAX as u64), wave.frames);
    }
}

#[test]
fn conversion_handles_unsigned_8_signed_24_32_and_clipped_ieee_float() {
    for (bits, src) in [
        (8, vec![0, 128, 192]),
        (16, vec![0, 128, 0, 0, 0, 64]),
        (24, vec![0, 0, 128, 0, 0, 0, 0, 0, 64]),
        (32, vec![0, 0, 0, 128, 0, 0, 0, 0, 0, 0, 0, 64]),
    ] {
        let w = Wave::open(Rc::new(File::Temp(wav(1, bits, 8000, &src)))).unwrap();
        let attrs = Store(vec![
            (wave::MAJOR, Value::Id(wave::AUDIO)),
            (wave::SUBTYPE, Value::Id(wave::FLOAT)),
        ]);
        let format = w.native.negotiate(&attrs).unwrap();
        let mut converted = [0; 12];
        w.read(0, 3, format, &mut converted, &mut Vec::new())
            .unwrap();
        assert_eq!(
            converted,
            [-1f32, 0., 0.5].map(f32::to_le_bytes).as_flattened()
        );
    }
    let pcm = [-2f32, -1., -0.5, 0., 0.5, 1., 2., f32::NAN].map(f32::to_le_bytes);
    let w = Wave::open(Rc::new(File::Temp(wav(3, 32, 48000, pcm.as_flattened())))).unwrap();
    let attrs = Store(vec![
        (wave::MAJOR, Value::Id(wave::AUDIO)),
        (wave::SUBTYPE, Value::Id(wave::PCM)),
    ]);
    let mut converted = [0; 16];
    w.read(
        0,
        8,
        w.native.negotiate(&attrs).unwrap(),
        &mut converted,
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(
        converted,
        [-32768i16, -32768, -16384, 0, 16384, 32767, 32767, 0]
            .map(i16::to_le_bytes)
            .as_flattened()
    );
}

#[test]
fn reader_validates_indices_selection_and_outputs_before_advancing() {
    let mut g = Guest::new();
    let p = g.p;
    let pcm: Vec<_> = (0..2127i16).flat_map(i16::to_le_bytes).collect();
    let url = g.fixture(wav(1, 16, 44100, &pcm));
    assert_eq!(g.call("mfplat.dll!MFStartup", &[0x20070, 0]), 0);
    assert_eq!(g.call(URL, &[url, 0, p]), 0);
    let r = g.qword(p);
    g.bytes(p, &source::DURATION);
    assert_eq!(g.method(r, 12, &[MEDIA, p, p + 16]), 0);
    assert_eq!(g.qword(p + 16), 21);
    assert_eq!(g.qword(p + 24), 2127 * 10000000 / 44100);
    assert_eq!(g.method(r, 5, &[AUDIO, 1, p + 40]), 0xc00d36b9);
    assert_eq!(g.qword(p + 40), 0);
    assert_eq!(g.method(r, 5, &[AUDIO, MEDIA, p + 40]), 0);
    let mt = g.qword(p + 40);
    g.bytes(p, &wave::RATE);
    assert_eq!(g.method(mt, 21, &[p, 22050]), 0);
    assert_eq!(g.method(r, 7, &[AUDIO, 0, mt]), INVALID_MEDIA);
    assert_eq!(g.method(mt, 2, &[]), 0);
    assert_eq!(g.method(r, 6, &[AUDIO, p + 40]), 0);
    let current = g.qword(p + 40);
    assert_eq!(g.method(current, 7, &[p, p + 40]), 0);
    assert_eq!(g.dword(p + 40), 44100);
    assert_eq!(g.method(current, 2, &[]), 0);
    let args = [AUDIO, 0, p, p + 8, p + 16, p + 24];
    assert_eq!(g.method(r, 9, &[AUDIO, 0, p, 0, p + 16, p + 24]), POINTER);
    assert_eq!(
        g.method(r, 9, &[AUDIO, 0, p, p + 8, u64::MAX, p + 24]),
        POINTER
    );
    assert_eq!(
        g.method(r, 9, &[1, 0, p, p + 8, p + 16, p + 24]),
        0xc00d36b3
    );
    assert_eq!(g.dword(p + 8), 1);
    assert_eq!(g.method(r, 4, &[ALL, 0]), 0);
    assert_eq!(g.method(r, 9, &args), INVALID_REQUEST);
    assert_eq!(g.method(r, 4, &[0, 1]), 0);
    assert_eq!(g.method(r, 9, &[ALL, 1, p, p + 8, p + 16, p + 24]), 0);
    assert_eq!((g.qword(p + 24), g.dword(p + 8)), (0, 0));
    for i in [0, 1024, 2048] {
        assert_eq!(g.method(r, 9, &args), 0);
        let sample = g.qword(p + 24);
        assert_eq!(
            (g.dword(p), g.dword(p + 8), g.qword(p + 16)),
            (0, 0, i * 10000000 / 44100)
        );
        let stop = (i + 1024).min(2127);
        assert_eq!(g.method(sample, 37, &[p + 40]), 0);
        assert_eq!(g.qword(p + 16) + g.qword(p + 40), stop * 10000000 / 44100);
        assert_eq!(g.method(sample, 41, &[p + 48]), 0);
        let buf = g.qword(p + 48);
        assert_eq!(g.method(sample, 2, &[]), 0);
        assert_eq!(g.method(buf, 3, &[p + 56, 0, p + 64]), 0);
        let len = g.dword(p + 64) as usize;
        assert_eq!(len, (stop - i) as usize * 2);
        assert_eq!(
            read(&g.img, g.qword(p + 56), len).unwrap(),
            &pcm[i as usize * 2..stop as usize * 2]
        );
        assert_eq!(g.method(buf, 4, &[]), 0);
        assert_eq!(g.method(buf, 2, &[]), 0);
    }
    for _ in 0..2 {
        assert_eq!(g.method(r, 9, &args), 0);
        assert_eq!((g.dword(p + 8), g.qword(p + 24)), (2, 0));
    }
    g.bytes(p + 80, &[0; 40]);
    assert_eq!(g.method(r, 8, &[p + 80, p + 96]), INVALID_TYPE);
    g.img.put64(p + 96, 20).unwrap();
    g.img.put64(p + 104, u64::MAX).unwrap();
    assert_eq!(g.method(r, 8, &[p + 80, p + 96]), 0xc00d36e5);
    g.img.put64(p + 104, 17 * 10000000 / 44100).unwrap();
    assert_eq!(g.method(r, 8, &[p + 80, p + 96]), 0);
    assert_eq!(g.method(r, 9, &args), 0);
    assert_eq!(g.qword(p + 16), 17 * 10000000 / 44100);
    let sample = g.qword(p + 24);
    assert_eq!(g.method(sample, 2, &[]), 0);
    assert_eq!(g.method(r, 2, &[]), 0);
    assert!(g.sys.mf.objects.is_empty());
}

#[test]
fn byte_stream_seek_short_read_and_close_preserve_reader_snapshot() {
    let mut g = Guest::new();
    let p = g.p;
    let bytes = wav(1, 8, 22050, b"abcd");
    let len = bytes.len() as u64;
    let url = g.fixture(bytes);
    assert_eq!(g.call("mfplat.dll!MFStartup", &[0x20070, 0]), 0);
    assert_eq!(
        g.call("mfplat.dll!MFCreateFile", &[2, 0, 0, url, p]),
        0x80070005
    );
    assert_eq!(g.call("mfplat.dll!MFCreateFile", &[1, 0, 0, url, p]), 0);
    let stream = g.qword(p);
    assert_eq!(g.method(stream, 4, &[p]), 0);
    assert_eq!(g.qword(p), len);
    assert_eq!(g.method(stream, 9, &[p, 4, p + 32]), 0);
    assert_eq!(read(&g.img, p, 4).unwrap(), b"RIFF");
    assert_eq!(
        g.method(stream, 15, &[1, (-5i64) as u64, 0, p + 8]),
        INVALID
    );
    assert_eq!(g.method(stream, 6, &[p + 8]), 0);
    assert_eq!(g.qword(p + 8), 4);
    assert_eq!(g.method(stream, 15, &[0, len - 2, 0, p + 8]), 0);
    assert_eq!(g.method(stream, 9, &[p, 12, p + 32]), 0);
    assert_eq!(g.dword(p + 32), 2);
    assert_eq!(read(&g.img, p, 2).unwrap(), b"cd");
    assert_eq!(g.method(stream, 8, &[p]), 0);
    assert_eq!(g.dword(p), 1);
    assert_eq!(
        g.call(
            "mfreadwrite.dll!MFCreateSourceReaderFromByteStream",
            &[stream, 0, p]
        ),
        riff::BAD_FILE
    );
    assert_eq!(g.qword(p), 0);
    assert_eq!(g.method(stream, 7, &[0]), 0);
    assert_eq!(
        g.call(
            "mfreadwrite.dll!MFCreateSourceReaderFromByteStream",
            &[stream, 0, p]
        ),
        0
    );
    let reader = g.qword(p);
    g.sys.files.files.clear();
    assert_eq!(g.method(stream, 17, &[]), 0);
    assert_eq!(g.method(stream, 9, &[p, 1, p + 32]), SHUTDOWN);
    assert_eq!(g.method(stream, 2, &[]), 0);
    assert_eq!(g.method(reader, 9, &[0, 0, 0, p + 8, 0, p + 16]), 0);
    let sample = g.qword(p + 16);
    assert_eq!(g.method(sample, 45, &[p + 8]), 0);
    assert_eq!(g.dword(p + 8), 4);
    assert_eq!(g.method(sample, 2, &[]), 0);
    assert_eq!(g.method(reader, 2, &[]), 0);
    assert!(g.sys.mf.files.iter().all(|f| f.strong_count() == 0));
}

#[test]
fn reads_mounted_pcm_lazily_and_rejects_external_links() {
    use std::fs;
    let root = std::env::temp_dir().join(format!("black-mf-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    fs::write(root.join("Probe.exe"), b"fixture").unwrap();
    fs::write(root.join("Montaña.wav"), wav(1, 16, 48000, &vec![1; 32768])).unwrap();
    std::os::unix::fs::symlink(root.join("Montaña.wav"), root.join("alias.wav")).unwrap();
    let mut g = Guest::new();
    let p = g.p;
    g.sys.files.mount = Some(crate::win::content::Mount::new(&root, "Probe.exe").unwrap());
    assert_eq!(g.call("mfplat.dll!MFStartup", &[0x20070, 0]), 0);
    for path in [
        "https://example.invalid/x.wav",
        r"C:\alias.wav",
        r"D:\song.wav",
        r"\\host\share\clip.wav",
    ] {
        g.text(p, path);
        assert_ne!(g.call(URL, &[p, 0, p + 512]), 0);
        assert_eq!(g.qword(p + 512), 0);
    }
    g.text(p, r"C:\Montaña.wav");
    assert_eq!(g.call(URL, &[p, 0, p + 512]), 0);
    let reader = g.qword(p + 512);
    assert_eq!(g.method(reader, 9, &[AUDIO, 0, 0, p, 0, p + 8]), 0);
    let sample = g.qword(p + 8);
    assert_eq!(g.method(sample, 2, &[]), 0);
    fs::write(root.join("Montaña.wav"), b"short").unwrap();
    let expected = g.sys.mf.objects.len();
    assert_eq!(g.method(reader, 9, &[AUDIO, 0, 0, p, 0, p + 8]), 0xc00d36be);
    assert_eq!(g.qword(p + 8), 0);
    assert_eq!(g.sys.mf.objects.len(), expected);
    assert_eq!(g.method(reader, 2, &[]), 0);
}

pub(in crate::win) fn make_avi() -> Vec<u8> {
    fn chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut bytes = id.to_vec();
        bytes.extend((data.len() as u32).to_le_bytes());
        bytes.extend(data);
        if !data.len().is_multiple_of(2) {
            bytes.push(0);
        }
        bytes
    }
    let mut main = [0u32; 14];
    main[4] = 2;
    main[6] = 1;
    main[8] = 3;
    main[9] = 2;
    let mut stream = [0u32; 14];
    stream[0] = u32::from_le_bytes(*b"vids");
    stream[1] = u32::from_le_bytes(*b"DIB ");
    stream[5] = 1001;
    stream[6] = 24000;
    stream[8] = 2;
    let dib = [40u32, 3, (-2i32) as u32, (32 << 16) | 1, 0, 24, 0, 0, 0, 0];
    let mut strl = b"strl".to_vec();
    strl.extend(chunk(b"strh", stream.map(u32::to_le_bytes).as_flattened()));
    strl.extend(chunk(b"strf", dib.map(u32::to_le_bytes).as_flattened()));
    let mut header = b"hdrl".to_vec();
    header.extend(chunk(b"avih", main.map(u32::to_le_bytes).as_flattened()));
    header.extend(chunk(b"LIST", &strl));
    let mut rec = b"rec ".to_vec();
    rec.extend(chunk(b"00db", &(0u8..24).collect::<Vec<_>>()));
    rec.extend(chunk(b"JUNK", b"odd"));
    rec.extend(chunk(b"00db", &(24u8..48).collect::<Vec<_>>()));
    let mut movie = b"movi".to_vec();
    movie.extend(chunk(b"LIST", &rec));
    let mut avi = b"AVI ".to_vec();
    avi.extend(chunk(b"LIST", &header));
    avi.extend(chunk(b"LIST", &movie));
    chunk(b"RIFF", &avi)
}

#[test]
fn top_down_avi_records_convert_to_bottom_up_rgb24_with_row_padding() {
    let mut track = Track::open(Rc::new(File::Temp(make_avi()))).unwrap();
    assert!(track.accepts(0xfffffffc));
    assert!(!track.accepts(0xfffffffd));
    assert_eq!(track.frames(), 2);
    assert_eq!(track.time(1), 417083);
    assert_eq!(track.time(2), 834166);
    assert_eq!(track.seek(417082), 0);
    assert_eq!(track.seek(417083), 1);
    assert_eq!(track.seek(u64::MAX), 2);
    let native = track.attrs(true);
    assert_eq!(native.id(wave::MAJOR), Ok(avi::VIDEO));
    assert_eq!(native.id(wave::SUBTYPE), Ok(avi::RGB32));
    assert_eq!(native.u32(avi::STRIDE), Ok(12));
    let mut output = Store(vec![
        (wave::MAJOR, Value::Id(avi::VIDEO)),
        (wave::SUBTYPE, Value::Id(avi::RGB24)),
        (avi::STRIDE, Value::U32((-12i32) as u32)),
    ]);
    output.0.push((avi::SIZE, Value::U64(3 << 32 | 3)));
    assert_eq!(track.negotiate(&output), Err(INVALID_MEDIA));
    output.0.pop();
    track.negotiate(&output).unwrap();
    assert_eq!(track.packet(1), (1, 24));
    let mut dst = [0xcc; 24];
    track.read(1, 1, &mut dst, &mut Vec::new()).unwrap();
    assert_eq!(
        dst,
        [
            36, 37, 38, 40, 41, 42, 44, 45, 46, 0, 0, 0, 24, 25, 26, 28, 29, 30, 32, 33, 34, 0, 0,
            0
        ]
    );
    assert_eq!(track.attrs(true).id(wave::SUBTYPE), Ok(avi::RGB32));
}

#[test]
fn avi_rejects_inconsistent_dimensions_timing_compression_and_truncation() {
    let bytes = make_avi();
    for (tag, offset, n) in [
        (b"avih", 24, 2u32),
        (b"avih", 16, 9),
        (b"strh", 20, 0),
        (b"strh", 24, 0),
        (b"strf", 4, u32::MAX),
        (b"strf", 8, i32::MIN as u32),
        (b"strf", 16, 1),
        (b"strf", 20, 12),
    ] {
        let mut corrupt = bytes.clone();
        let at = corrupt.windows(4).position(|s| s == tag).unwrap() + 8 + offset;
        corrupt[at..at + 4].copy_from_slice(&n.to_le_bytes());
        assert!(Track::open(Rc::new(File::Temp(corrupt))).is_err());
    }
    for tag in [b"LIST", b"avih", b"strf", b"00db"] {
        let mut corrupt = bytes.clone();
        let at = corrupt.windows(4).position(|s| s == tag).unwrap() + 4;
        corrupt[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Track::open(Rc::new(File::Temp(corrupt))).is_err());
    }
}

#[test]
fn signed_stride_image_copy_checks_the_whole_range_first() {
    let mut g = Guest::new();
    let p = g.p;
    g.bytes(p, b"abc!def!ghi!");
    g.bytes(p + 16, &[0xcc; 12]);
    let op = "mfplat.dll!MFCopyImage";
    assert_eq!(
        g.call(op, &[p + 24, (-4i64) as u64, 1, (-4i64) as u64, 3, 3]),
        POINTER
    );
    assert_eq!(read(&g.img, p + 16, 12).unwrap(), &[0xcc; 12]);
    assert_eq!(g.call(op, &[p + 24, (-4i64) as u64, p, 4, 3, 3]), 0);
    assert_eq!(read(&g.img, p + 16, 12).unwrap(), b"ghi\xccdef\xccabc\xcc");
    assert_eq!(
        g.call(
            "mfplat.dll!MFGetStrideForBitmapInfoHeader",
            &[20, u32::MAX as u64, p]
        ),
        INVALID_MEDIA
    );
    assert_eq!(g.dword(p), 0);
    g.bytes(p, &avi::RGB32);
    assert_eq!(
        g.call(
            "mfplat.dll!MFCalculateImageSize",
            &[p, 4096, u32::MAX as u64, p + 16]
        ),
        INVALID
    );
    assert_eq!(g.dword(p + 16), 0);
}

#[test]
fn nested_attribute_locks_resist_conflicting_access_from_other_threads() {
    let mut g = Guest::new();
    let a = g.make("Attributes");
    let b = g.make("Attributes");
    let tid = g.img.tid;
    assert_eq!(g.method(a, 28, &[]), 0);
    assert_eq!(g.method(a, 28, &[]), 0);
    assert_eq!(g.method(a, 29, &[]), 0);
    g.img.tid = tid + 1;
    assert_eq!(g.method(a, 20, &[]), INVALID_REQUEST);
    assert_eq!(g.method(a, 29, &[]), INVALID_REQUEST);
    assert_eq!(g.method(b, 32, &[a]), INVALID_REQUEST);
    g.img.tid = tid;
    assert_eq!(g.method(a, 29, &[]), 0);
    g.img.tid = tid + 1;
    assert_eq!(g.method(a, 20, &[]), 0);
    assert_eq!(g.method(a, 2, &[]), 0);
    assert_eq!(g.method(b, 2, &[]), 0);
}

#[test]
fn extensible_pcm_type_roundtrips_valid_bits_channel_mask_and_task_memory() {
    let mut g = Guest::new();
    let p = g.p;
    let typ = g.make("MediaType");
    let mut format = vec![];
    format.extend(0xfffeu16.to_le_bytes());
    format.extend(6u16.to_le_bytes());
    format.extend(48000u32.to_le_bytes());
    format.extend((48000u32 * 18).to_le_bytes());
    format.extend([18u16, 24, 22, 20].map(u16::to_le_bytes).as_flattened());
    format.extend(63u32.to_le_bytes());
    format.extend(wave::PCM);
    g.bytes(p, &format);
    let init = "mfplat.dll!MFInitMediaTypeFromWaveFormatEx";
    assert_eq!(g.call(init, &[typ, p, 39]), INVALID);
    assert_eq!(g.call(init, &[typ, p, 40]), 0);
    assert_eq!(
        g.call(
            "mfplat.dll!MFCreateWaveFormatExFromMFMediaType",
            &[typ, p + 48, p + 56, 1]
        ),
        0
    );
    let allocation = g.qword(p + 48);
    assert_eq!(g.dword(p + 56), 40);
    assert_eq!(read(&g.img, allocation, 40).unwrap(), format.as_slice());
    assert_eq!(g.call("ole32.dll!CoTaskMemFree", &[allocation]), 0);
    assert!(!g.sys.allocations.contains_key(&allocation));
    assert_eq!(g.method(typ, 2, &[]), 0);
}
