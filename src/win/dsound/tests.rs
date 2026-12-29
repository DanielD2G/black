use super::*;

struct Guest {
    sys: System,
    img: Image,
    p: u64,
}
impl Guest {
    fn new() -> Self {
        let img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        sys.audio.test_pcm(DirectSound, 48_000, 2);
        Self {
            sys,
            p: img.stack - 8192,
            img,
        }
    }
    fn call(&mut self, op: &str, args: &[u64]) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = self.img.stack - 256;
        for (i, &arg) in args.iter().enumerate() {
            if i < 4 {
                cpu.gpr[[1, 2, 8, 9][i]] = arg;
                cpu.ymm[i][0] = arg;
            } else {
                self.img
                    .put64(cpu.gpr[4] + 40 + (i - 4) as u64 * 8, arg)
                    .unwrap();
            }
        }
        self.sys
            .call(op, &mut cpu, &mut self.img, false, &[])
            .unwrap();
        cpu.gpr[0]
    }
    fn slot(&mut self, obj: u64, slot: u64, args: &[u64]) -> u64 {
        let addr = self.ptr(self.ptr(obj) + slot * 8);
        let name = self.sys.functions[&addr].clone();
        self.call(&name, &[&[obj][..], args].concat())
    }
    fn ptr(&self, p: u64) -> u64 {
        self.img.read64(p).unwrap()
    }
    fn value(&self, p: u64) -> u32 {
        word(read(&self.img, p, 4).unwrap(), 0)
    }
    fn guid(&mut self, p: u64, id: Guid) {
        output(&mut self.img, p, 16).unwrap().copy_from_slice(&id)
    }
    fn query(&mut self, obj: u64, id: Guid) -> u64 {
        self.guid(self.p + 16, id);
        assert_eq!(self.slot(obj, 0, &[self.p + 16, self.p]), 0);
        self.ptr(self.p)
    }
    fn device(&mut self) -> u64 {
        assert_eq!(self.call("dsound.dll!#11", &[0, self.p, 0]), 0);
        self.ptr(self.p)
    }
    fn desc(&mut self, flags: u32, len: u32, rate: u32, channels: u32, bits: u32) -> u64 {
        let p = self.p + 64;
        let raw = output(&mut self.img, p, 104).unwrap();
        raw.fill(0);
        put(raw, 0, 40);
        put(raw, 4, flags);
        put(raw, 8, len);
        if flags & PRIMARY == 0 {
            raw[16..24].copy_from_slice(&(p + 64).to_le_bytes());
        }
        let stride = bits / 8 * channels;
        put(raw, 64, 1 | (channels << 16));
        put(raw, 68, rate);
        put(raw, 72, rate * stride);
        put(raw, 76, stride | (bits << 16));
        p
    }
    fn buffer(&mut self, dev: u64, flags: u32, rate: u32, samples: &[i16]) -> u64 {
        let desc = self.desc(flags, samples.len() as u32 * 2, rate, 1, 16);
        assert_eq!(self.slot(dev, 3, &[desc, self.p, 0]), 0);
        let buf = self.ptr(self.p);
        if !samples.is_empty() {
            assert_eq!(self.slot(buf, 11, &[0, 0, self.p, self.p + 8, 0, 0, 2]), 0);
            let data = self.ptr(self.p);
            let bytes = self.value(self.p + 8);
            let dst = output(&mut self.img, data, bytes as usize).unwrap();
            for (dst, s) in dst.as_chunks_mut::<2>().0.iter_mut().zip(samples) {
                dst.copy_from_slice(&s.to_le_bytes());
            }
            assert_eq!(self.slot(buf, 19, &[data, bytes.into(), 0, 0]), 0);
        }
        buf
    }
    fn poll(&mut self) {
        self.sys.poll_wave(&mut self.img).unwrap();
    }
    fn take(&mut self, frames: usize) -> Vec<f32> {
        let data = self.sys.audio.take_pcm(DirectSound, frames);
        self.poll();
        data
    }
}

#[test]
fn class_factory_activation_versions_and_independent_unknown_references() {
    let mut g = Guest::new();
    let p = g.p;
    g.guid(p + 32, CLASS8);
    g.guid(p + 16, SOUND8);
    assert_eq!(g.call("ole32.dll!CoInitializeEx", &[0, 0]), 0);
    assert_eq!(
        g.call("ole32.dll!CoCreateInstance", &[p + 32, 0, 1, p + 16, p]),
        0
    );
    let dev = g.ptr(p);
    assert_eq!(g.slot(dev, 4, &[0]), UNINITIALIZED);
    assert_eq!(g.slot(dev, 10, &[0]), 0);
    assert_eq!(g.slot(dev, 10, &[0]), ALREADY_INITIALIZED);
    assert_eq!(g.slot(dev, 1, &[]), 2);
    assert_eq!(g.query(dev, SOUND), dev);
    let unknown = g.query(dev, UNKNOWN);
    assert_ne!(dev, unknown);
    assert_eq!(g.slot(unknown, 1, &[]), 2);
    assert_eq!(g.slot(dev, 2, &[]), 2);
    assert_eq!(g.slot(unknown, 2, &[]), 1);
    assert_eq!(g.slot(dev, 2, &[]), 1);
    assert_eq!(g.slot(dev, 2, &[]), 0);
    assert_eq!(g.slot(unknown, 2, &[]), 0);
    g.guid(p + 32, CLASS);
    g.guid(p + 16, FACTORY);
    assert_eq!(
        g.call("dsound.dll!DllGetClassObject", &[p + 32, p + 16, p]),
        0
    );
    let factory = g.ptr(p);
    g.guid(p + 16, SOUND8);
    assert_eq!(g.slot(factory, 3, &[0, p + 16, p]), NO_INTERFACE);
    assert_eq!(g.ptr(p), 0);
    g.guid(p + 16, SOUND);
    assert_eq!(g.slot(factory, 3, &[0, p + 16, p]), 0);
    let legacy = g.ptr(p);
    assert_eq!(g.slot(legacy, 10, &[0]), 0);
    assert_eq!(g.slot(legacy, 2, &[]), 0);
    assert_eq!(g.slot(factory, 2, &[]), 0);
    assert_eq!(g.call("dsound.dll!DllCanUnloadNow", &[]), 0);
    assert!(!exports("DS::Unknown"));
}

#[test]
fn primary_singleton_priority_and_writeprimary_pcm() {
    let mut g = Guest::new();
    let dev = g.device();
    let p = g.p;
    let buf = g.buffer(dev, PRIMARY | 0x80, 0, &[]);
    assert_eq!(g.buffer(dev, PRIMARY | 4, 0, &[]), buf);
    assert_eq!(g.slot(buf, 2, &[]), 1);
    assert_eq!(g.slot(dev, 5, &[buf, p]), INVALID_CALL);
    g.guid(p + 16, BUFFER8);
    assert_eq!(g.slot(buf, 0, &[p + 16, p]), NO_INTERFACE);
    assert_eq!(g.slot(buf, 12, &[0, 0, 0]), INVALID);
    assert_eq!(g.slot(buf, 11, &[0, 4, p, p + 8, 0, 0, 0]), PRIORITY);
    let fmt = g.desc(0, 0, 48000, 1, 8) + 64;
    assert_eq!(g.slot(buf, 14, &[fmt]), PRIORITY);
    assert_eq!(g.slot(dev, 7, &[]), PRIORITY);
    assert_eq!(g.slot(dev, 6, &[0, 4]), 0);
    assert_eq!(g.slot(buf, 14, &[fmt]), 0);
    assert_eq!(g.slot(buf, 11, &[0, 4, p, p + 8, 0, 0, 0]), 0);
    let data = g.ptr(p);
    output(&mut g.img, data, 4)
        .unwrap()
        .copy_from_slice(&[0, 128, 192, 64]);
    assert_eq!(g.slot(buf, 19, &[data, 4, 0, 0]), 0);
    assert_eq!(g.slot(buf, 12, &[0, 0, 1]), 0);
    g.poll();
    assert_eq!(g.take(4), [-1., -1., 0., 0., 0.5, 0.5, -0.5, -0.5]);
    assert_eq!(g.slot(dev, 2, &[]), 0);
    g.poll();
    assert!(!g.sys.wave_playing());
    assert_eq!(g.sys.dsound.0.unwrap().storage, 0);
}

#[test]
fn descriptor_format_alignment_and_controls() {
    let mut g = Guest::new();
    let dev = g.device();
    let p = g.p;
    for bits in [8, 16, 24, 32] {
        for channels in [1, 2] {
            for rate in [8000, 11025, 22050, 44100, 48000, 96000] {
                let d = g.desc(0, 37, rate, channels, bits);
                assert_eq!(g.slot(dev, 3, &[d, p, 0]), 0);
                let buf = g.ptr(p);
                put32(&mut g.img, p, 20).unwrap();
                assert_eq!(g.slot(buf, 3, &[p]), 0);
                let stride = channels * (bits / 8);
                assert_eq!(g.value(p + 8), 37u32.next_multiple_of(stride));
                assert_eq!(g.slot(buf, 5, &[0, 0, p]), 0);
                assert_eq!(g.value(p), 18);
                assert_eq!(g.slot(buf, 5, &[p, 14, p + 24]), INVALID);
                assert_eq!(g.value(p + 24), 14);
                assert_eq!(g.value(p + 4), rate);
                assert_eq!(g.slot(buf, 15, &[0]), NO_CONTROL);
                assert_eq!(g.slot(buf, 16, &[0]), NO_CONTROL);
                assert_eq!(g.slot(buf, 17, &[0]), NO_CONTROL);
                assert_eq!(g.slot(buf, 8, &[p]), 0);
                assert_eq!(g.value(p), rate);
                assert_eq!(g.slot(buf, 2, &[]), 0);
            }
        }
    }
    for (flags, size, rate, ch, bits, err) in [
        (0, 3, 48000, 1, 16, INVALID),
        (4, 32, 48000, 1, 16, UNSUPPORTED),
        (CTRL_3D, 16, 44100, 2, 16, INVALID),
        (CTRL_3D | 0x40, 16, 44100, 1, 16, INVALID),
        (0, 16, 48000, 1, 12, INVALID),
        (0, 16, 0, 1, 16, INVALID),
    ] {
        let d = g.desc(flags, size, rate, ch, bits);
        assert_eq!(g.slot(dev, 3, &[d, p, 0]), err);
        assert_eq!(g.ptr(p), 0);
    }
}

#[test]
fn duplicates_share_split_locks_with_independent_cursors_pan_and_notifications() {
    let mut g = Guest::new();
    let dev = g.device();
    let p = g.p;
    let a = g.buffer(dev, 0x1e0, 48000, &[0; 4]);
    assert_eq!(g.slot(dev, 5, &[a, p]), 0);
    let b = g.ptr(p);
    assert_eq!(g.slot(a, 11, &[6, 0, p, p + 8, p + 16, p + 24, 2]), 0);
    let base = g.ptr(p + 16);
    assert_eq!(g.ptr(p), base + 6);
    assert_eq!((g.value(p + 8), g.value(p + 24)), (2, 6));
    output(&mut g.img, base, 8)
        .unwrap()
        .copy_from_slice(&[0, 64, 0, 32, 0, 0, 0, 128]);
    assert_eq!(g.slot(a, 19, &[base + 6, 2, base, 6]), 0);
    assert_eq!(g.slot(a, 19, &[base + 8, 2, 0, 0]), INVALID);
    assert_eq!(g.slot(a, 11, &[8, 1, p, p + 8, p + 16, p + 24, 0]), INVALID);
    assert_eq!(
        (g.ptr(p), g.ptr(p + 16), g.value(p + 8), g.value(p + 24)),
        (0, 0, 0, 0)
    );
    assert_eq!(g.slot(a, 16, &[(-10000i32) as u64]), 0);
    assert_eq!(g.slot(b, 16, &[10000]), 0);
    assert_eq!(g.slot(b, 13, &[3]), 0);
    assert_eq!(g.slot(b, 4, &[p, p + 4]), 0);
    assert_eq!(g.value(p), 2);
    let notify = g.query(b, NOTIFY);
    let event = g.call("kernel32.dll!CreateEventW", &[0, 0, 0, 0]);
    let stop = g.call("kernel32.dll!CreateEventW", &[0, 0, 0, 0]);
    put32(&mut g.img, p, 4).unwrap();
    put64(&mut g.img, p + 8, event).unwrap();
    put32(&mut g.img, p + 16, u32::MAX).unwrap();
    put64(&mut g.img, p + 24, stop).unwrap();
    assert_eq!(g.slot(notify, 3, &[2, p]), 0);
    assert_eq!(g.slot(notify, 2, &[]), 0);
    assert_eq!(g.slot(a, 12, &[0, 0, 1]), 0);
    assert_eq!(g.slot(b, 12, &[0, 0, 0]), 0);
    g.poll();
    let mixer = std::sync::Arc::<crate::win::sync::Parker>::default();
    let arm = |g: &Guest| {
        assert_eq!(g.sys.wave_due(None).as_millis(), 1);
        assert_eq!(g.sys.wave_due(Some(&mixer)).as_millis(), 100);
    };
    let wait = "kernel32.dll!WaitForSingleObject";
    assert_eq!(g.call(wait, &[event, 0]), 258);
    arm(&g);
    assert_eq!(g.take(1), [0.5, 0.25]);
    assert!(mixer.poll(std::time::Duration::ZERO));
    assert_eq!(g.call(wait, &[event, 0]), 258);
    arm(&g);
    assert_eq!(g.take(1), [0.25, 0.]);
    assert!(mixer.poll(std::time::Duration::ZERO));
    assert_eq!(g.call(wait, &[event, 0]), 0);
    assert_eq!(g.call(wait, &[stop, 0]), 258);
    arm(&g);
    assert_eq!(g.take(3), [0., -1., -1., 0., 0.5, 0.]);
    assert!(mixer.poll(std::time::Duration::ZERO));
    assert_eq!(g.call(wait, &[stop, 0]), 0);
    assert_eq!(g.slot(a, 9, &[p]), 0);
    assert_eq!(g.value(p), 5);
    assert_eq!(g.slot(b, 9, &[p]), 0);
    assert_eq!(g.value(p), 0);
    assert_eq!(g.slot(a, 2, &[]), 0);
    assert!(g.sys.allocations.contains_key(&base));
    assert_eq!(g.slot(b, 2, &[]), 0);
    assert!(!g.sys.allocations.contains_key(&base));
}

#[test]
fn looping_sound_without_notifications_wakes_only_below_two_passes() {
    use crate::win::sync::Parker;
    use std::time::Duration;

    let mut g = Guest::new();
    let dev = g.device();
    let buf = g.buffer(dev, 0, 48_000, &[2048; 64]);
    assert_eq!(g.slot(buf, 12, &[0, 0, 1]), 0);
    g.poll();
    let mixer = std::sync::Arc::<Parker>::default();
    for _ in 0..3 {
        assert_eq!(g.sys.audio.pcm_padding(DirectSound), Some(1440));
        assert_eq!(g.sys.wave_due(Some(&mixer)), Duration::from_millis(100));
        g.sys.audio.take_pcm(DirectSound, 480);
        assert!(!mixer.poll(Duration::ZERO));
        g.sys.audio.take_pcm(DirectSound, 1);
        assert!(mixer.poll(Duration::ZERO));
        g.poll();
    }
}

#[test]
fn interpolation_and_frequency_changes_follow_rendered_frames() {
    let mut g = Guest::new();
    let dev = g.device();
    let p = g.p;
    let mut samples = [0; 4000];
    samples[1] = 16384;
    let buf = g.buffer(dev, 0xe0, 24000, &samples);
    assert_eq!(g.slot(buf, 17, &[99]), INVALID);
    assert_eq!(g.slot(buf, 12, &[0, 0, 1]), 0);
    g.poll();
    assert_eq!(g.take(4), [0., 0., 0.25, 0.25, 0.5, 0.5, 0.25, 0.25]);
    assert_eq!(g.slot(buf, 17, &[48000]), 0);
    g.take(1436);
    assert_eq!(g.slot(buf, 4, &[p, p + 4]), 0);
    assert_eq!((g.value(p), g.value(p + 4)), (1440, 5280));
    g.take(500);
    assert_eq!(g.slot(buf, 4, &[p, p + 4]), 0);
    assert_eq!(g.value(p), 2440);
    assert_eq!(g.slot(buf, 18, &[]), 0);
    assert_eq!(g.slot(buf, 4, &[p, p + 4]), 0);
    assert_eq!(g.value(p), g.value(p + 4));
}

#[test]
fn deferred_3d_changes_affect_distance_pan_and_doppler_at_commit() {
    let mut g = Guest::new();
    let dev = g.device();
    let primary = g.buffer(dev, PRIMARY | CTRL_3D, 0, &[]);
    let buf = g.buffer(dev, CTRL_3D, 22050, &[16384; 16]);
    let listener = g.query(primary, LISTENER);
    let source = g.query(buf, SOURCE);
    let f = |n: f32| n.to_bits() as u64;
    assert_eq!(g.slot(listener, 13, &[0, 0, 0, 0, 0, 0, 1]), INVALID);
    assert_eq!(g.slot(listener, 13, &[0, 0, f(1.), 0, f(1.), 0, 1]), 0);
    assert_eq!(g.slot(source, 19, &[f(2.), 0, 0, 1]), 0);
    assert_eq!(g.slot(source, 20, &[f(-90.), 0, 0, 1]), 0);
    let params = |g: &Guest| {
        let engine = g.sys.dsound.0.as_ref().unwrap();
        engine.buffers[&buf].spatial.as_ref().unwrap().parameters(
            &engine.devices[&dev].listener,
            22050,
            0,
        )
    };
    assert_eq!(params(&g).1, 22050);
    assert_eq!(g.slot(listener, 17, &[]), 0);
    assert_eq!(params(&g), ([0., 0.5], 29400));
    assert_eq!(g.slot(buf, 12, &[0, 0, 0]), 0);
    g.poll();
    assert_eq!(g.take(1), [0., 0.25]);
}

#[test]
fn extensible_float_surround_and_malformed_descriptors() {
    let mut g = Guest::new();
    let d = g.desc(0, 24, 48000, 6, 32);
    let ptr = d + 64;
    let fmt = output(&mut g.img, ptr, 40).unwrap();
    put(fmt, 0, 0x6fffe);
    put(fmt, 16, 22 | (32 << 16));
    put(fmt, 20, 63);
    fmt[24..].copy_from_slice(&guid(0x00000003_0000_0010_8000_00aa00389b71));
    let f = Format::parse(&g.img, ptr).unwrap();
    let frame = [f32::NAN, -0.25, 0., 0.5, 0., 0.].map(f32::to_le_bytes);
    assert_eq!(f.frame(frame.as_flattened(), 0), [0.25, 0.]);
    for (at, value, hr) in [
        (16, 23, NO_CONTROL),
        (16, 22 | (64 << 16), INVALID),
        (20, 3, INVALID),
        (24, 4, INVALID),
    ] {
        let before = g.value(ptr + at);
        put32(&mut g.img, ptr + at, value).unwrap();
        assert_eq!(Format::parse(&g.img, ptr).err(), Some(hr));
        put32(&mut g.img, ptr + at, before).unwrap();
    }
    let dev = g.device();
    let caps = g.p;
    put32(&mut g.img, caps, 96).unwrap();
    assert_eq!(g.slot(dev, 4, &[caps]), 0);
    assert_eq!(g.value(caps + 16), 1);
    assert_eq!(g.slot(dev, 3, &[u64::MAX, g.p, 0]), INVALID);
    let huge = g.desc(0, 129 << 20, 48000, 1, 16);
    assert_eq!(g.slot(dev, 3, &[huge, g.p, 0]), NO_MEMORY);
}

#[test]
#[ignore = "ARM64 PCM throughput measurement"]
fn mix_16_looping_sources() {
    use std::time::Instant;
    let mut g = Guest::new();
    let dev = g.device();
    let master = g.buffer(dev, 0, 48000, &[128; 480]);
    for _ in 0..15 {
        assert_eq!(g.slot(dev, 5, &[master, g.p]), 0);
        assert_eq!(g.slot(g.ptr(g.p), 12, &[0, 0, 1]), 0);
    }
    assert_eq!(g.slot(master, 12, &[0, 0, 1]), 0);
    g.poll();
    let mut timings = Vec::new();
    for _ in 0..7 {
        let start = Instant::now();
        for _ in 0..200 {
            let samples = g.take(480);
            assert!(samples.iter().all(|&v| v == 0.0625));
        }
        timings.push(start.elapsed().as_nanos() / 200);
    }
    timings.sort_unstable();
    eprintln!(
        "480 frames x 16 sources with readback ns={timings:?}, disabled={} bytes",
        size_of::<State>()
    );
}

#[test]
fn effect_chain_roundtrips_parameters_and_survives_failed_replacement() {
    let mut g = Guest::new();
    let dev = g.device();
    let mut impulse = [0; 160];
    impulse[0] = 16384;
    let b = g.buffer(dev, CTRL_FX, 48000, &impulse);
    let p = g.p;
    let classes = [effects::GARGLE, effects::EQ, effects::ECHO];
    for (i, id) in classes.iter().enumerate() {
        let desc = p + 256 + 40 * i as u64;
        put32(&mut g.img, desc, 40).unwrap();
        g.guid(desc + 8, *id);
    }
    assert_eq!(g.slot(b, 21, &[3, p + 256, p + 128]), 0);
    for i in 0..3 {
        assert_eq!(g.value(p + 128 + 4 * i), 2)
    }
    g.guid(p + 16, effects::ALL);
    for (i, id) in [effects::GARGLE_IID, effects::EQ_IID, effects::ECHO_IID]
        .iter()
        .enumerate()
    {
        g.guid(p + 32, *id);
        assert_eq!(g.slot(b, 23, &[p + 16, i as u64, p + 32, p]), 0);
        let control = g.ptr(p);
        assert_eq!(g.slot(control, 4, &[p + 64]), 0);
        if i == 2 {
            for (j, v) in [100f32, 50., 1., 2., 0.].into_iter().enumerate() {
                put32(&mut g.img, p + 64 + j as u64 * 4, v.to_bits()).unwrap();
            }
        } else if i == 0 {
            put32(&mut g.img, p + 68, 1).unwrap();
        }
        assert_eq!(g.slot(control, 3, &[p + 64]), 0);
        assert_eq!(g.slot(control, 2, &[]), 0);
    }
    g.guid(p + 264, [0; 16]);
    assert_eq!(g.slot(b, 21, &[1, p + 256, p + 128]), 0x80040154);
    assert_eq!(g.value(p + 128), 5);
    assert_eq!(g.slot(b, 12, &[0, 0, 0]), 0);
    assert_eq!(g.slot(b, 21, &[0, 0, 0]), INVALID_CALL);
    g.poll();
    let samples = g.take(160);
    assert_eq!(&samples[..96], &[0.; 96]);
    assert_eq!(&samples[96..98], &[0.5, 0.]);
    assert_eq!(&samples[192..194], &[0.25, 0.5]);
    assert_eq!(g.slot(b, 21, &[0, 0, 0]), 0);
    assert_eq!(g.slot(b, 23, &[p + 16, 0, p + 32, p]), 0x88781161);
}

#[test]
fn streaming_locks_begin_after_already_mixed_frames() {
    let mut g = Guest::new();
    let dev = g.device();
    let p = g.p;
    let buf = g.buffer(dev, 0, 48000, &[0; 4096]);
    assert_eq!(g.slot(buf, 12, &[0, 0, 1]), 0);
    g.poll();
    assert_eq!(g.slot(buf, 4, &[p, p + 4]), 0);
    let cursor = g.value(p + 4);
    assert_eq!(cursor, 3840);
    assert_eq!(g.slot(buf, 11, &[0, 2, p, p + 8, 0, 0, 1]), 0);
    let ptr = g.ptr(p);
    output(&mut g.img, ptr, 2)
        .unwrap()
        .copy_from_slice(&16384_i16.to_le_bytes());
    assert_eq!(g.slot(buf, 19, &[ptr, 2, 0, 0]), 0);
    assert!(g.take(1440).iter().all(|&x| x == 0.));
    let out = g.take(481);
    assert_eq!(&out[960..], &[0.5, 0.5]);
}

#[test]
fn stereo_pcm16_wraps_at_nonzero_start_and_clips_after_summing() {
    let mut g = Guest::new();
    let dev = g.device();
    let p = g.p;
    let d = g.desc(0, 12, 48000, 2, 16);
    assert_eq!(g.slot(dev, 3, &[d, p, 0]), 0);
    let a = g.ptr(p);
    assert_eq!(g.slot(a, 11, &[0, 0, p, p + 8, 0, 0, 2]), 0);
    let ptr = g.ptr(p);
    let data = [0i16, 8192, -16384, 32767, 16384, -8192].map(i16::to_le_bytes);
    output(&mut g.img, ptr, 12)
        .unwrap()
        .copy_from_slice(data.as_flattened());
    assert_eq!(g.slot(a, 19, &[ptr, 12, 0, 0]), 0);
    assert_eq!(g.slot(dev, 5, &[a, p]), 0);
    let b = g.ptr(p);
    for buf in [a, b] {
        assert_eq!(g.slot(buf, 13, &[9]), 0);
        assert_eq!(g.slot(buf, 12, &[0, 0, 1]), 0);
    }
    g.poll();
    assert_eq!(g.take(5), [1., -0.5, 0., 0.5, -1., 1., 1., -0.5, 0., 0.5]);
}

#[test]
fn repeated_play_enables_looping_without_restarting_or_signaling_stop() {
    let mut g = Guest::new();
    let dev = g.device();
    let p = g.p;
    let b = g.buffer(dev, 0, 48000, &[8192, 16384, 24576, -32768]);
    assert_eq!(g.slot(b, 12, &[0, 0, 0]), 0);
    g.poll();
    assert_eq!(g.take(1), [0.25, 0.25]);
    assert_eq!(g.slot(b, 12, &[0, 0, 1]), 0);
    g.poll();
    assert_eq!(g.take(4), [0.5, 0.5, 0.75, 0.75, -1., -1., 0.25, 0.25]);
    assert_eq!(g.slot(b, 9, &[p]), 0);
    assert_eq!(g.value(p), 5);
    assert_eq!(g.slot(b, 4, &[p, 0]), 0);
    assert_eq!(g.value(p), 2);
}

#[test]
fn detached_mixer_matches_looping_directsound() {
    fn render(rate: u32, parallel: bool) -> Vec<f32> {
        let mut g = Guest::new();
        let dev = g.device();
        let pcm = (0..317)
            .map(|i| (i * 100 - 16384) as i16)
            .collect::<Vec<_>>();
        let buf = g.buffer(dev, 0, rate, &pcm);
        assert_eq!(g.slot(buf, 12, &[0, 0, 1]), 0);
        let mut data = Vec::new();
        for _ in 0..3 {
            if parallel {
                let job = g.sys.prepare_mixer(&g.img).unwrap();
                let done = std::thread::spawn(job).join().unwrap();
                assert_eq!(done(&mut g.sys, &mut g.img), Ok(None));
                assert!(g.sys.prepare_mixer(&g.img).is_none());
            } else {
                g.poll();
            }
            data.extend(g.sys.audio.take_pcm(DirectSound, 1440));
        }
        data
    }
    for rate in [48000, 44100, 96000] {
        assert_eq!(render(rate, true), render(rate, false));
    }
}

#[test]
fn cursor_calls_retire_the_last_voice_outside_the_dispatcher() {
    for (op, argument, expected) in [
        ("DS::GetStatus", None, 0),
        ("DS::GetCurrentPosition", None, 0),
        ("DS::SetCurrentPosition", Some(999), INVALID),
        ("DS::Lock", Some(999), INVALID),
    ] {
        let mut g = Guest::new();
        let dev = g.device();
        let p = g.p;
        let buf = g.buffer(dev, CTRL_NOTIFY, 48000, &[1, 2, 3, 4]);
        let notify = g.query(buf, NOTIFY);
        let stop = g.call("kernel32.dll!CreateEventW", &[0, 0, 0, 0]);
        put32(&mut g.img, p, u32::MAX).unwrap();
        put64(&mut g.img, p + 8, stop).unwrap();
        assert_eq!(g.slot(notify, 3, &[1, p]), 0);
        assert_eq!(g.slot(buf, 12, &[0, 0, 0]), 0);
        g.poll();
        let mut cpu = Cpu::default();
        cpu.gpr[1] = buf;
        cpu.gpr[2] = argument.unwrap_or(p);
        cpu.gpr[4] = g.img.stack - 256;
        if op == "DS::Lock" {
            cpu.gpr[9] = p;
            for (i, value) in [p + 8, 0, 0, 0].into_iter().enumerate() {
                g.img.put64(cpu.gpr[4] + 40 + i as u64 * 8, value).unwrap();
            }
        }
        let wait = "kernel32.dll!WaitForSingleObject";
        g.sys.audio.take_pcm(DirectSound, 3);
        assert_eq!(g.slot(buf, 9, &[p]), 0);
        assert_eq!(g.value(p), 1);
        assert_eq!(g.call(wait, &[stop, 0]), 258);
        g.sys.audio.take_pcm(DirectSound, 1);
        let stopped = g.sys.audio.test_pcm_stop(DirectSound);
        let job = g
            .sys
            .prepare_audio("dsound.dll", op, &cpu, &mut g.img)
            .unwrap()
            .unwrap();
        assert!(!stopped());
        assert_eq!(g.sys.audio.pcm_padding(DirectSound), None);
        let done = std::thread::spawn(job).join().unwrap();
        assert!(stopped());
        assert_eq!(done(&mut g.sys, &mut g.img), Ok(Some(expected)));
        if argument.is_none() {
            assert_eq!(g.value(p), 0);
        }
        assert_eq!(g.call(wait, &[stop, 0]), 0);
        assert_eq!(g.call(wait, &[stop, 0]), 258);
    }
}

#[test]
fn duplicate_voices_keep_their_cursors_and_read_changes_on_the_next_pass() {
    let mut g = Guest::new();
    let dev = g.device();
    let p = g.p;
    let original = g.buffer(dev, 0, 48000, &[8192, 16384, -8192]);
    assert_eq!(g.slot(dev, 5, &[original, p]), 0);
    let a = g.ptr(p);
    assert_eq!(g.slot(dev, 5, &[a, p]), 0);
    let b = g.ptr(p);
    assert_eq!(g.slot(original, 2, &[]), 0);
    assert_eq!(g.slot(b, 13, &[2]), 0);
    for voice in [a, b] {
        assert_eq!(g.slot(voice, 12, &[0, 0, 1]), 0);
    }
    let pass = |g: &mut Guest| {
        let job = g.sys.prepare_mixer(&g.img).unwrap();
        let done = std::thread::spawn(job).join().unwrap();
        assert_eq!(done(&mut g.sys, &mut g.img), Ok(None));
        g.sys.audio.take_pcm(DirectSound, 1440)
    };
    assert_eq!(&pass(&mut g)[..6], &[0.75, 0.75, 0.25, 0.25, 0., 0.]);
    assert_eq!(g.slot(a, 11, &[0, 2, p, p + 8, 0, 0, 0]), 0);
    let ptr = g.ptr(p);
    output(&mut g.img, ptr, 2)
        .unwrap()
        .copy_from_slice(&0i16.to_le_bytes());
    assert_eq!(g.slot(a, 19, &[ptr, 2, 0, 0]), 0);
    assert_eq!(&pass(&mut g)[..6], &[0.5, 0.5, 0.25, 0.25, -0.25, -0.25]);
}
