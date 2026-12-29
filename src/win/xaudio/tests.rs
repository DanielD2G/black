use super::*;

struct Guest {
    sys: System,
    img: Image,
    engine: u64,
    master: u64,
    p: u64,
}

impl Guest {
    fn new(dll: &str, channels: usize) -> Self {
        let mut code = [0xc3; 16];
        code[8..15].fill(0x90);
        let img = crate::tests::vm(&code).image;
        let mut sys = System::new(&img);
        sys.audio.test_pcm(XAudio, 48000, channels);
        let p = img.stack - 32768;
        let mut g = Self {
            sys,
            img,
            engine: 0,
            master: 0,
            p,
        };
        if dll == LEGACY {
            words(&mut g.img, p, &[0, 0, 0xc0, 0x46000000]).unwrap();
            assert_eq!(g.sys.xaudio_legacy_instance(&mut g.img, 1, p, p + 16), 0);
            g.engine = g.ptr(p + 16);
            g.ok(g.engine, 5, &[0, 0xffffffff]);
            g.ok(g.engine, 10, &[p, 0, 0, 0, 0, 0]);
        } else {
            assert_eq!(g.call(&format!("{dll}!#1"), &[p, 0, 0xffffffff]), 0);
            g.engine = g.ptr(p);
            g.ok(g.engine, 7, &[p, 0, 0, 0, 0, 0, 6]);
        }
        g.master = g.ptr(p);
        g
    }

    fn ptr(&self, p: u64) -> u64 {
        self.img.read64(p).unwrap()
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = self.img.stack;
        for (reg, &arg) in [1, 2, 8, 9].into_iter().zip(args) {
            cpu.gpr[reg] = arg;
        }
        cpu.ymm[1][0] = args.get(1).copied().unwrap_or_default();
        for (i, &arg) in args.iter().enumerate().skip(4) {
            self.img
                .put64(self.img.stack + 8 * (i + 1) as u64, arg)
                .unwrap();
        }
        self.sys
            .call(name, &mut cpu, &mut self.img, false, b"")
            .unwrap();
        cpu.gpr[0]
    }

    fn slot(&mut self, id: u64, index: u64, args: &[u64]) -> u64 {
        let name = self.sys.functions[&self.ptr(self.ptr(id) + index * 8)].clone();
        self.call(&name, &[&[id][..], args].concat())
    }
    fn ok(&mut self, id: u64, index: u64, args: &[u64]) {
        assert_eq!(self.slot(id, index, args), 0, "slot {index}");
    }

    fn source(&mut self, tag: u32, channels: u32, rate: u32, bits: u32, callback: u64) -> u64 {
        let stride = channels * bits / 8;
        words(
            &mut self.img,
            self.p + 32,
            &[
                tag | (channels << 16),
                rate,
                rate * stride,
                stride | (bits << 16),
                0,
            ],
        )
        .unwrap();
        self.ok(
            self.engine,
            5,
            &[self.p, self.p + 32, 0, f(2.), callback, 0, 0],
        );
        self.ptr(self.p)
    }

    fn buffer(&mut self, src: u64, data: &[u8], context: u64, region: [u32; 5], eos: bool) -> u64 {
        let p = self.p + 96;
        let address = self.sys.alloc(&mut self.img, data.len() as u64).unwrap();
        output(&mut self.img, address, data.len())
            .unwrap()
            .copy_from_slice(data);
        words(
            &mut self.img,
            p,
            &[if eos { 64 } else { 0 }, data.len() as u32],
        )
        .unwrap();
        self.img.put64(p + 8, address).unwrap();
        words(&mut self.img, p + 16, &region).unwrap();
        self.img.put64(p + 36, context).unwrap();
        self.slot(src, 21, &[p, 0])
    }

    fn submit(&mut self, src: u64, data: &[u8], context: u64) {
        assert_eq!(self.buffer(src, data, context, [0; 5], false), 0);
    }

    fn state(&mut self, src: u64) -> (u64, u32, u64) {
        self.ok(src, 25, &[self.p, 0]);
        (
            self.ptr(self.p),
            self.ptr(self.p + 8) as u32,
            self.ptr(self.p + 12),
        )
    }

    fn poll(&mut self) {
        self.sys.poll_wave(&mut self.img).unwrap();
    }
    fn take(&mut self, n: usize) -> Vec<f32> {
        self.sys.audio.take_pcm(XAudio, n)
    }

    /// A receiver whose methods return at once.
    fn callback(&mut self) -> u64 {
        self.receiver(256, 0)
    }

    /// A receiver whose methods do something.
    fn listener(&mut self) -> u64 {
        self.receiver(384, 8)
    }

    fn receiver(&mut self, at: u64, code: u64) -> u64 {
        let cb = self.p + at;
        self.img.put64(cb, cb + 8).unwrap();
        for i in 0..7 {
            self.img
                .put64(cb + 8 * (1 + i), self.img.entry + code + i)
                .unwrap();
        }
        cb
    }

    /// Delivers what is pending as (slot, argument) pairs.
    fn events(&mut self) -> Vec<(u64, u64)> {
        let mut events = Vec::new();
        while let Some([proc, _, arg, _, _]) = self.sys.xaudio_next(&self.img) {
            events.push(((proc - self.img.entry) % 8, arg));
        }
        events
    }
}

fn f(x: f32) -> u64 {
    x.to_bits().into()
}

#[test]
fn packed_vtables_and_lifetime() {
    for dll in ["xaudio2_8.dll", "xaudio2_9.dll"] {
        let mut g = Guest::new(dll, 2);
        let p = g.p;
        let module = g.sys.module(dll).unwrap();
        for name in ["XAudio2Create", "#1", "XAudio2CreateWithVersionInfo", "#7"] {
            assert_ne!(g.sys.resolve(&g.img, module, name.into()).unwrap(), 0);
        }
        assert_eq!(g.sys.resolve(&g.img, module, "Unknown".into()).unwrap(), 0);
        assert_eq!(g.slot(g.engine, 7, &[p, 0, 0, 0, 0, 0, 6]), INVALID);
        assert_eq!(g.ptr(p), 0);
        words(&mut g.img, p, &[0, 0, 0xc0, 0x46000000]).unwrap();
        g.ok(g.engine, 0, &[p, p + 16]);
        assert_eq!(g.ptr(p + 16), g.engine);
        assert_eq!(g.slot(g.engine, 2, &[]), 1);
        g.ok(g.master, 19, &[p]);
        assert_eq!(g.ptr(p) as u32, 3);
        let src = g.source(1, 1, 44100, 16, 0);
        g.ok(src, 0, &[p]);
        assert_eq!(g.ptr(p + 8), (44100u64 << 32) | 1);
        g.ok(g.master, 18, &[]);
        assert!(g.sys.xaudio.voices.contains_key(&g.master));
        g.ok(g.engine, 2, &[]);
        assert!(
            g.sys.xaudio.engines.is_empty()
                && g.sys.xaudio.voices.is_empty()
                && g.sys.xaudio.sources.is_empty()
        );
    }
}

#[test]
fn mixes_integer_and_float_via_submix_with_deferred_gains_and_matrix() {
    let mut g = Guest::new("xaudio2_9.dll", 2);
    let p = g.p;
    g.ok(g.engine, 6, &[p, 2, 48000, 0, 0, 0, 0]);
    let bus = g.ptr(p);
    let a = g.source(1, 1, 48000, 16, 0);
    let b = g.source(3, 2, 48000, 32, 0);
    words(&mut g.img, p, &[1]).unwrap();
    g.img.put64(p + 4, p + 16).unwrap();
    words(&mut g.img, p + 16, &[0]).unwrap();
    g.img.put64(p + 20, bus).unwrap();
    g.ok(a, 1, &[p]);
    words(&mut g.img, p + 32, &[1f32.to_bits(), (-0.5f32).to_bits()]).unwrap();
    g.ok(a, 16, &[bus, 1, 2, p + 32, 0]);
    g.ok(a, 17, &[0, 1, 2, p + 40]);
    assert_eq!(g.ptr(p + 32), g.ptr(p + 40));
    g.ok(bus, 12, &[f(0.5), 0]);
    g.ok(g.master, 12, &[f(0.5), 0]);
    words(&mut g.img, p + 32, &[0.5f32.to_bits(), 1f32.to_bits()]).unwrap();
    g.ok(b, 14, &[2, p + 32, 7]);
    g.ok(a, 12, &[f(0.5), 7]);
    g.submit(a, &[0, 64, 0, 128], 1);
    let floats = [0.25f32, 0.5, -0.5, 0.25].map(f32::to_le_bytes);
    g.submit(b, floats.as_flattened(), 2);
    g.ok(a, 19, &[0, 7]);
    g.ok(b, 19, &[0, 7]);
    g.ok(g.engine, 10, &[8]);
    assert!(!g.sys.xaudio.active);
    g.ok(g.engine, 10, &[7]);
    g.poll();
    assert_eq!(g.take(2), [0.125, 0.21875, -0.25, 0.1875]);
    assert_eq!(g.state(a), (0, 0, 2));
    assert_eq!(g.state(b), (0, 0, 2));
    g.poll();
    assert_eq!(g.sys.audio.pcm_padding(XAudio), None);
    assert!(!g.sys.wave_playing());
}

#[test]
fn resamples_across_queue_boundaries_and_clips_mono() {
    let mut g = Guest::new("xaudio2_8.dll", 1);
    let src = g.source(1, 1, 48000, 8, 0);
    g.ok(src, 26, &[f(0.5), 0]);
    g.ok(src, 12, &[f(2.), 0]);
    g.submit(src, &[128, 192], 2);
    g.submit(src, &[128, 0], 3);
    g.ok(src, 19, &[0, 0]);
    g.poll();
    assert_eq!(g.take(8), [0., 0.5, 1., 0.5, 0., -1., -1., -1.]);
    assert_eq!(g.state(src), (0, 0, 4));
    g.ok(src, 28, &[44100]);
    g.ok(src, 26, &[f(1.), 0]);
    g.submit(src, &[160; 882], 4);
    for n in [441, 882] {
        g.poll();
        assert_eq!(g.take(480), vec![0.5; 480]);
        assert_eq!(g.state(src).2, n + 4);
    }
}

#[test]
fn callbacks_see_their_buffer_context_and_stream_reset() {
    let mut g = Guest::new("xaudio2_9.dll", 1);
    let cb = g.callback();
    g.ok(g.engine, 3, &[cb]);
    let src = g.source(1, 1, 48000, 8, cb);
    let tag = 0x12345678abcdef00;
    assert_eq!(
        g.buffer(src, &[128, 160, 192, 224], tag, [1, 3, 0, 3, 1], false),
        0
    );
    assert_eq!(g.buffer(src, &[0], tag + 1, [0; 5], true), 0);
    g.ok(src, 19, &[0, 0]);
    g.poll();
    assert_eq!(g.take(7), [0.25, 0.5, 0., 0.25, 0.5, 0.75, -1.]);
    let mut events = Vec::new();
    while let Some([proc, receiver, arg, _, _]) = g.sys.xaudio_next(&g.img) {
        assert_eq!(receiver, cb);
        let slot = proc - g.img.entry;
        if slot == 3 {
            assert_eq!(g.state(src).0, arg);
        }
        if slot == 4 && arg == tag {
            assert_eq!(g.state(src), (tag + 1, 1, 6));
        }
        events.push((slot, arg));
    }
    assert_eq!(
        events,
        [
            (0, 0),
            (0, 0),
            (3, tag),
            (5, tag),
            (4, tag),
            (3, tag + 1),
            (4, tag + 1),
            (2, 0),
            (1, 0),
            (1, 0)
        ]
    );
    assert_eq!(g.state(src), (0, 0, 0));
    g.ok(g.engine, 4, &[cb]);
    g.ok(src, 20, &[0, 0]);
    g.submit(src, &[128], tag);
    g.ok(src, 22, &[]);
    assert!(g.sys.wave_changed());
    g.ok(src, 18, &[]);
    assert_eq!(g.sys.xaudio_next(&g.img), None);
}

#[test]
fn a_started_voice_asks_for_data_while_its_queue_is_empty() {
    let mut g = Guest::new("xaudio2_9.dll", 2);
    let cb = g.listener();
    let s = g.source(1, 1, 48000, 16, cb);
    g.ok(s, 19, &[0, 0]);
    assert!(g.sys.xaudio.active);
    // Two dry passes: each one asks for the 480 samples of the next.
    for _ in 0..2 {
        g.poll();
        assert_eq!(g.events(), [(0, 960), (1, 0)]);
        assert_eq!(g.take(480), vec![0.; 960]);
    }
    // Exactly what was asked for plays without a gap, and is asked for again.
    for i in 0..3 {
        g.submit(s, &[0, 64].repeat(480), i);
        g.poll();
        assert_eq!(g.events(), [(0, 960), (3, i), (4, i), (1, 0)]);
        assert_eq!(g.take(480), vec![0.5; 960]);
    }
    // Data for later passes leaves nothing to ask for.
    g.submit(s, &[0, 64].repeat(1200), 9);
    g.poll();
    assert_eq!(g.events(), [(0, 0), (3, 9), (1, 0)]);
    g.take(480);
    g.poll();
    assert_eq!(g.events(), [(0, 480), (1, 0)]);
    g.take(480);
    g.ok(s, 20, &[0, 0]);
    g.poll();
    assert!(!g.sys.xaudio.active && g.events().is_empty());
}

#[test]
fn a_resampled_voice_asks_for_input_samples() {
    let mut g = Guest::new("xaudio2_9.dll", 2);
    let cb = g.listener();
    let s = g.source(1, 2, 24000, 16, cb);
    g.ok(s, 19, &[0, 0]);
    g.poll();
    assert_eq!(g.events(), [(0, 960), (1, 0)]);
}

#[test]
fn an_engine_callback_follows_the_passes_without_voices() {
    let mut g = Guest::new("xaudio2_9.dll", 2);
    let cb = g.listener();
    g.ok(g.engine, 3, &[cb]);
    assert!(g.sys.xaudio.active);
    g.poll();
    assert_eq!(g.events(), [(0, 0), (1, 0)]);
    assert_eq!(g.take(480), vec![0.; 960]);
    g.ok(g.engine, 9, &[]);
    g.poll();
    assert!(!g.sys.xaudio.active && g.events().is_empty());
    g.sys.audio.test_pcm(XAudio, 48000, 2);
    g.ok(g.engine, 8, &[]);
    assert!(g.sys.xaudio.active);
    g.ok(g.engine, 4, &[cb]);
    g.poll();
    assert!(!g.sys.xaudio.active);
}

#[test]
fn only_the_thread_of_a_callback_sees_its_event() {
    let mut g = Guest::new("xaudio2_9.dll", 2);
    let cb = g.listener();
    let s = g.source(1, 1, 48000, 16, cb);
    g.submit(s, &[0; 20], 1);
    g.ok(s, 19, &[0, 0]);
    g.poll();
    assert!(g.sys.xaudio_called() && !g.sys.xaudio_called());
    let own = std::mem::replace(&mut g.img.tid, 9);
    g.sys.xaudio_next(&g.img).unwrap();
    assert_eq!(g.state(s), (1, 1, 0));
    g.img.tid = own;
    assert_eq!(g.state(s), (0, 0, 10));
    // Freeing the voice waits for the callback, but never for itself.
    let drains = |g: &Guest, op: &str, id: u64, receiver: u64, tid: u32| {
        let mut cpu = Cpu::default();
        (cpu.gpr[1], cpu.gpr[2]) = (id, receiver);
        g.sys
            .xaudio_drains(&format!("xaudio2_9.dll!XA::{op}"), &cpu, tid)
    };
    let engine = g.engine;
    for (op, id) in [
        ("DestroyVoice", s),
        ("Release", engine),
        ("StopEngine", engine),
    ] {
        assert!(drains(&g, op, id, 0, own));
        assert!(!drains(&g, op, id, 0, 9));
        assert!(!drains(&g, op, id + 8, 0, own));
    }
    assert!(!drains(&g, "UnregisterForCallbacks", engine, cb, own));
    assert!(!drains(&g, "Stop", s, 0, own));
    g.img.tid = 9;
    while g.sys.xaudio_next(&g.img).is_some() {}
    assert!(!drains(&g, "DestroyVoice", s, 0, own));
}

#[test]
fn final_release_only_cancels_events_of_its_engine() {
    for inside in [true, false] {
        let mut g = Guest::new("xaudio2_9.dll", 2);
        let cb = g.callback();
        let first = g.engine;
        let a = g.source(1, 1, 48000, 16, cb);
        let b = g.source(1, 1, 48000, 16, cb);
        assert_eq!(g.call("xaudio2_9.dll!#1", &[g.p, 0, 0xffffffff]), 0);
        g.engine = g.ptr(g.p);
        g.ok(g.engine, 7, &[g.p, 0, 0, 0, 0, 0, 6]);
        let keep = g.source(1, 1, 48000, 16, cb);
        let remove = g.source(1, 1, 48000, 16, cb);
        let current = if inside { a } else { keep };
        let state = &mut g.sys.xaudio;
        for id in [a, b, keep, remove] {
            state.change(id, 1, Change::Volume(0.5)).unwrap();
        }
        // Both engines and all voices use the same receiver.
        let q = &mut state.callbacks;
        q.voice(current, cb, 3, 0, callback::Snapshot::default());
        q.engine(first, &[cb], 0, 1);
        q.voice(keep, cb, 3, 2, callback::Snapshot::default());
        q.voice(a, cb, 4, 3, callback::Snapshot::default());
        q.engine(g.engine, &[cb], 1, 4);
        q.voice(b, cb, 4, 5, callback::Snapshot::default());
        q.voice(remove, cb, 4, 6, callback::Snapshot::default());
        q.voice(keep, cb, 4, 7, callback::Snapshot::default());
        assert!(g.sys.xaudio_called());
        g.sys.xaudio_next(&g.img).unwrap();
        g.ok(remove, 18, &[]);
        assert_eq!(g.slot(first, 1, &[]), 2);
        assert_eq!(g.slot(first, 2, &[]), 1);
        assert_eq!(g.sys.xaudio.callbacks.len(), 6);
        g.ok(first, 2, &[]);
        let state = &g.sys.xaudio;
        assert_eq!(
            state.callbacks.snapshot(current, g.img.tid).is_some(),
            !inside
        );
        assert_eq!(state.voices.len(), 2);
        assert_eq!(state.sources.len(), 1);
        assert!(state.sources.contains_key(&keep));
        assert!(!state.engines.contains_key(&first));
        assert_eq!(state.engines[&g.engine].changes.len(), 1);
        assert_eq!(g.events(), [(3, 2), (1, 4), (4, 7)]);
    }
}

#[test]
fn an_empty_callback_never_keeps_the_device_awake() {
    let mut g = Guest::new("xaudio2_9.dll", 2);
    let cb = g.callback();
    g.ok(g.engine, 3, &[cb]);
    let s = g.source(1, 1, 48000, 16, cb);
    g.ok(s, 19, &[0, 0]);
    assert!(!g.sys.xaudio.active);
}

#[test]
fn exit_loop_flush_and_pause_respect_padding() {
    let mut g = Guest::new("xaudio2_8.dll", 1);
    let s = g.source(1, 1, 48000, 8, 0);
    g.ok(g.engine, 9, &[]);
    assert_eq!(g.buffer(s, &[128, 192, 0], 1, [0, 3, 0, 2, 255], false), 0);
    g.submit(s, &[224], 2);
    g.ok(s, 19, &[0, 0]);
    assert!(!g.sys.xaudio.active);
    g.ok(g.engine, 8, &[]);
    g.poll();
    g.poll();
    assert_eq!(g.state(s), (1, 2, 480));
    g.ok(s, 22, &[]);
    assert_eq!(g.state(s), (1, 1, 480));
    g.ok(s, 24, &[0]);
    assert_eq!(g.take(480), [0., 0.5].repeat(240));
    g.poll();
    assert_eq!(g.take(3), [0., 0.5, -1.]);
    assert_eq!(g.state(s), (0, 0, 483));
    g.submit(s, &[192; 700], 3);
    g.poll();
    g.ok(s, 20, &[0, 0]);
    g.ok(s, 22, &[]);
    assert_eq!(g.state(s), (0, 0, 963));
    assert_eq!(g.take(480), vec![0.5; 480]);
    g.poll();
    assert_eq!(g.sys.audio.pcm_padding(XAudio), None);
}

#[test]
fn malformed_inputs_and_queue_overflow_do_not_mutate_playback() {
    let mut g = Guest::new("xaudio2_9.dll", 2);
    let p = g.p;
    let s = g.source(1, 1, 48000, 16, 0);
    assert_eq!(g.slot(s, 21, &[u64::MAX, 0]), POINTER);
    assert_eq!(g.slot(s, 12, &[f(f32::NAN), 0]), INVALID);
    assert_eq!(g.slot(s, 14, &[2, p, 0]), INVALID);
    assert_eq!(g.slot(s, 16, &[0, 1, 1, p, 0]), INVALID);
    assert_eq!(g.slot(s, 16, &[0, 1, 2, u64::MAX, 0]), POINTER);
    assert_eq!(g.slot(s, 26, &[f(0.), 0]), INVALID);
    for reg in [
        [1, 4, 0, 0, 0],
        [1, 2, 0, 1, 1],
        [1, 2, 0, 4, 1],
        [0, 0, 0, 0, 256],
        [0, 0, 4, 0, 1],
    ] {
        assert_eq!(g.buffer(s, &[0; 8], 0, reg, false), INVALID);
    }
    for i in 0..64 {
        g.submit(s, &[0, 0], i + 1);
    }
    assert_eq!(g.buffer(s, &[0, 0], 65, [0; 5], false), INVALID);
    assert_eq!(g.slot(s, 28, &[96000]), INVALID);
    assert_eq!(g.state(s), (1, 64, 0));
    g.ok(s, 22, &[]);
    assert_eq!(g.state(s), (0, 0, 0));
}

#[test]
#[ignore = "Build target/xaudio-render.exe with -DBLACK_XAUDIO_RENDER using probes/xaudio.c"]
fn translated_pe_calls_voice_callbacks_with_memory_output() {
    let file = std::fs::read("target/xaudio-render.exe").unwrap();
    let mut vm = crate::vm::Vm::new(Image::parse(&file).unwrap());
    vm.sys.xaudio.callbacks.test_played = Some(0);
    vm.limit = 100_000;
    assert_eq!(vm.run(), Ok(0x58413252));
    assert!(vm.sys.xaudio.callbacks.test_played.unwrap() >= 20 * 480);
}

#[test]
#[ignore = "ARM64 mixer benchmark, pass --release -- --ignored --nocapture"]
fn mixer_cost() {
    use std::{hint::black_box, time::Instant};
    for rate in [48_000, 44_100] {
        let mut g = Guest::new("xaudio2_9.dll", 2);
        let pcm = [0, 1, 0, 254].repeat(480);
        for _ in 0..32 {
            let src = g.source(1, 2, rate, 16, 0);
            assert_eq!(g.buffer(src, &pcm, 0, [0, 0, 0, 0, 255], false), 0);
            g.ok(src, 19, &[0, 0]);
        }
        const BLOCKS: usize = 250;
        let mut timings = [0.; 5];
        for ns in &mut timings {
            let start = Instant::now();
            for _ in 0..BLOCKS {
                let data = g.sys.xaudio.render(black_box(&g.img), 48000, 2);
                black_box(data);
            }
            *ns = start.elapsed().as_nanos() as f64 / BLOCKS as f64;
            g.poll();
            assert_eq!(g.take(480), [0.25, -0.5].repeat(480));
        }
        timings.sort_by(f64::total_cmp);
        eprintln!(
            "XAudio2 32 stereo i16 voices {rate} -> 48000 Hz, median {:.2} us / 10 ms, {:.2} ns / source frame",
            timings[2] / 1000.,
            timings[2] / (32. * 480.)
        );
    }
}

#[test]
fn extensible_pcm_24_and_32_and_float_are_finite() {
    let mut g = Guest::new("xaudio2_9.dll", 2);
    let p = g.p;
    let fmt = p + 32;
    words(
        &mut g.img,
        fmt,
        &[
            0x1fffe, 48000, 144000, 0x180003, 0x180016, 4, 1, 0x00100000, 0xaa000080, 0x719b3800,
        ],
    )
    .unwrap();
    g.ok(g.engine, 5, &[p, fmt, 0, f(2.), 0, 0, 0]);
    let a = g.ptr(p);
    g.submit(a, &[0, 0, 64, 0, 0, 192], 1);
    let b = g.source(1, 1, 48000, 32, 0);
    g.submit(b, &[0, 0, 0, 32, 0, 0, 0, 224], 2);
    let c = g.source(3, 2, 48000, 32, 0);
    let data = [f32::NAN, -0.25, f32::INFINITY, 0.25].map(f32::to_le_bytes);
    g.submit(c, data.as_flattened(), 3);
    for s in [a, b, c] {
        g.ok(s, 19, &[0, 0]);
    }
    g.poll();
    assert_eq!(g.take(2), [0.75, 0.5, -0.75, -0.5]);
}

#[test]
fn failed_deferred_open_invalidates_xaudio_before_the_next_mixer_pass() {
    for dll in [LEGACY, "xaudio2_8.dll", "xaudio2_9.dll"] {
        for peer_first in [true, false] {
            let mut g = Guest::new(dll, 2);
            let mut cpu = Cpu::default();
            cpu.gpr[1] = g.engine;
            cpu.gpr[2] = g.listener();
            g.sys.audio.test_fail_open(XAudio);
            let open = g
                .sys
                .prepare_audio(dll, "XA::RegisterForCallbacks", &cpu, &mut g.img)
                .unwrap()
                .unwrap();
            assert!(g.sys.xaudio.active);
            let peer = g
                .sys
                .prepare_audio(dll, "XA::StartEngine", &cpu, &mut g.img)
                .unwrap()
                .unwrap();
            let done = open();
            if peer_first {
                assert_eq!(peer()(&mut g.sys, &mut g.img), Ok(None));
                assert_eq!(
                    g.slot(g.engine, if dll == LEGACY { 11 } else { 8 }, &[]),
                    DEVICE_LOST
                );
                assert_eq!(done(&mut g.sys, &mut g.img), Ok(Some(DEVICE_LOST)));
            } else {
                assert_eq!(done(&mut g.sys, &mut g.img), Ok(Some(DEVICE_LOST)));
                assert_eq!(peer()(&mut g.sys, &mut g.img), Ok(None));
                assert_eq!(
                    g.slot(g.engine, if dll == LEGACY { 11 } else { 8 }, &[]),
                    DEVICE_LOST
                );
            }
            assert!(!g.sys.xaudio.active);
            assert_eq!(g.events(), [(2, DEVICE_LOST)]);
            g.sys.xaudio_poll(&g.img);
            assert!(g.events().is_empty());
        }
    }
}

#[test]
fn endpoint_loss_invalidates_the_engine_and_notifies_once() {
    let mut g = Guest::new("xaudio2_9.dll", 2);
    let cb = g.callback();
    g.ok(g.engine, 3, &[cb]);
    let s = g.source(1, 2, 48000, 16, 0);
    g.ok(s, 19, &[0, 0]);
    g.submit(s, &[0; 16], 1);
    g.sys.audio.close_pcm(XAudio);
    g.sys.xaudio_poll(&g.img);
    g.sys.xaudio_poll(&g.img);
    assert_eq!(
        g.sys.xaudio_next(&g.img),
        Some([g.img.entry + 2, cb, DEVICE_LOST, 0, 0])
    );
    assert_eq!(g.sys.xaudio_next(&g.img), None);
    assert_eq!(g.slot(g.engine, 8, &[]), DEVICE_LOST);
    assert_eq!(g.state(s), (1, 1, 0));
}

#[test]
fn no_samples_flag_discontinuity_and_restart_after_drain() {
    let mut g = Guest::new("xaudio2_9.dll", 1);
    let s = g.source(1, 1, 48000, 8, 0);
    g.ok(s, 19, &[0, 0]);
    g.submit(s, &[192], 1);
    g.poll();
    assert_eq!(g.take(1), [0.5]);
    g.poll();
    assert!(!g.sys.xaudio.active);
    let p = g.p;
    g.img.put64(p + 12, 0xdeadbeef).unwrap();
    g.ok(s, 25, &[p, 0x100]);
    assert_eq!(g.ptr(p + 12), 0xdeadbeef);
    g.submit(s, &[96], 2);
    g.ok(s, 23, &[]);
    assert!(g.sys.wave_changed());
    g.poll();
    assert_eq!(g.take(1), [-0.25]);
    assert_eq!(g.state(s), (0, 0, 0));
}

#[test]
fn linear_stereo_matches_rational_reference_at_loop_and_quantum_edges() {
    for rate in [44100, 96000] {
        let mut g = Guest::new("xaudio2_9.dll", 2);
        let src = g.source(1, 2, rate, 16, 0);
        let frames = [
            [0i16, 4096],
            [-8192, 0],
            [2048, -4096],
            [16384, 0],
            [0, -24576],
        ];
        let pcm = frames
            .as_flattened()
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect::<Vec<_>>();
        assert_eq!(g.buffer(src, &pcm, 0, [0, 0, 0, 0, 255], false), 0);
        g.ok(src, 19, &[0, 0]);
        for block in 0..3 {
            g.poll();
            let actual = g.take(480);
            for (i, &y) in actual.iter().enumerate() {
                let numerator = (block * 480 + i / 2) * rate as usize;
                let j = (numerator / 48000) % frames.len();
                let t = (numerator % 48000) as f64 / 48000.;
                let a = frames[j][i % 2] as f64;
                let b = frames[(j + 1) % frames.len()][i % 2] as f64;
                let expected = (a + (b - a) * t) / 32768.;
                assert!((y as f64 - expected).abs() < 1e-6, "{i} {y} != {expected}");
            }
            assert_eq!(g.state(src).2, (block as u64 + 1) * u64::from(rate) / 100);
        }
    }
}

#[test]
fn detached_mixer_preserves_resampling_queue_and_order() {
    fn render(rate: u32, parallel: bool) -> (Vec<f32>, (u64, u32, u64)) {
        let mut g = Guest::new("xaudio2_9.dll", 2);
        let src = g.source(1, 2, rate, 16, 0);
        let pcm = (0..226)
            .flat_map(|v| ((v * 193 - 20000) as i16).to_le_bytes())
            .collect::<Vec<_>>();
        assert_eq!(g.buffer(src, &pcm, 7, [0, 0, 0, 0, 255], false), 0);
        g.ok(src, 19, &[0, 0]);
        let mut data = Vec::new();
        for _ in 0..3 {
            if parallel {
                let job = g.sys.prepare_mixer(&g.img).unwrap();
                assert!(g.sys.prepare_mixer(&g.img).is_none());
                let run = std::thread::spawn(job);
                let wait = g
                    .sys
                    .prepare_audio(
                        "xaudio2_9.dll",
                        "XA::DestroyVoice",
                        &Cpu::default(),
                        &mut g.img,
                    )
                    .unwrap()
                    .unwrap();
                let waiter = std::thread::spawn(wait);
                let done = run.join().unwrap();
                assert_eq!(done(&mut g.sys, &mut g.img), Ok(None));
                assert_eq!(waiter.join().unwrap()(&mut g.sys, &mut g.img), Ok(None));
                assert!(g.sys.prepare_mixer(&g.img).is_none());
            } else {
                g.poll();
            }
            data.extend(g.take(480));
        }
        (data, g.state(src))
    }
    for rate in [48000, 44100, 96000] {
        assert_eq!(render(rate, true), render(rate, false));
    }
}

#[test]
#[ignore = "ARM64 timing of detached 10 ms PCM batches"]
fn detached_mixer_cost() {
    use std::time::Instant;
    for rate in [48000, 44100] {
        let mut g = Guest::new("xaudio2_9.dll", 2);
        let pcm = [0, 1, 0, 254].repeat(480);
        for _ in 0..32 {
            let src = g.source(1, 2, rate, 16, 0);
            assert_eq!(g.buffer(src, &pcm, 0, [0, 0, 0, 0, 255], false), 0);
            g.ok(src, 19, &[0, 0]);
        }
        let mut timings = [[0; 3]; 250];
        let expected = [0.25, -0.5].repeat(480);
        for sample in &mut timings {
            let start = Instant::now();
            let job = g.sys.prepare_mixer(&g.img).unwrap();
            let prepared = Instant::now();
            let done = job();
            let mixed = Instant::now();
            assert_eq!(done(&mut g.sys, &mut g.img), Ok(None));
            let published = Instant::now();
            sample[0] = (prepared - start).as_nanos();
            sample[1] = (mixed - prepared).as_nanos();
            sample[2] = (published - mixed).as_nanos();
            assert_eq!(g.take(480), expected);
        }
        let [prepare, host, complete] = [0, 1, 2].map(|stage| {
            let mut values = timings.map(|sample| sample[stage]);
            values.sort_unstable();
            values[125]
        });
        eprintln!(
            "XAudio2 32 stereo i16 voices {rate} -> 48000 Hz ns/10ms prepare={prepare} host={host} complete={complete}"
        );
    }
}

#[test]
fn shared_pcm_is_checked_again_on_size_change_and_on_the_next_pass() {
    let mut g = Guest::new("xaudio2_9.dll", 2);
    let a = g.sys.virtual_alloc(&mut g.img, 0, 8192, 0x3000, 4).unwrap();
    output(&mut g.img, a, 4)
        .unwrap()
        .copy_from_slice(&[0, 32, 0, 224]);
    let p = g.p + 96;
    let short = g.source(1, 2, 48000, 16, 0);
    let cb = g.callback();
    let long = g.source(1, 2, 48000, 16, cb);
    assert!(short < long);
    for (src, bytes) in [(short, 4096), (long, 8192)] {
        words(&mut g.img, p, &[0, bytes]).unwrap();
        g.img.put64(p + 8, a).unwrap();
        words(&mut g.img, p + 16, &[0, 1, 0, 1, 255]).unwrap();
        g.img.put64(p + 36, 77).unwrap();
        g.ok(src, 21, &[p, 0]);
        g.ok(src, 19, &[0, 0]);
    }
    // Both submissions were valid. Only the second is now too long.
    assert_eq!(g.sys.protect(&mut g.img, a + 4096, 4096, 1, g.p), Ok(1));
    g.poll();
    assert_eq!(g.take(480), [0.25, -0.25].repeat(480));
    assert!(g.events().contains(&(6, 77)));
    assert!(g.sys.xaudio.sources[&short].started);
    assert!(!g.sys.xaudio.sources[&long].started);
    assert_eq!(g.sys.protect(&mut g.img, a, 4096, 1, g.p), Ok(1));
    g.poll();
    assert!(!g.sys.xaudio.sources[&short].started);
}

#[test]
fn resampling_needs_lookahead_at_the_last_input_frame_of_a_pass() {
    let mut g = Guest::new("xaudio2_9.dll", 1);
    let src = g.source(1, 1, 48000, 8, 0);
    g.ok(src, 26, &[f(0.5), 0]);
    g.submit(src, &[128; 480], 1);
    g.submit(src, &[192; 2], 2);
    g.ok(src, 19, &[0, 0]);
    g.poll();
    assert_eq!(g.take(480), vec![0.; 480]);
    assert_eq!(g.state(src), (1, 2, 240));
    g.poll();
    let mut expected = vec![0.; 480];
    expected[479] = 0.25;
    assert_eq!(g.take(480), expected);
    assert_eq!(g.state(src), (2, 1, 480));
    g.poll();
    assert_eq!(g.take(4), [0.5; 4]);
}

#[test]
fn interpolation_can_touch_a_whole_buffer_skipped_by_the_next_step() {
    let mut g = Guest::new("xaudio2_9.dll", 1);
    let src = g.source(1, 1, 48000, 8, 0);
    g.ok(src, 26, &[f(1.5), 0]);
    g.submit(src, &[128, 128], 1);
    g.submit(src, &[192], 2);
    g.ok(src, 19, &[0, 0]);
    g.poll();
    assert_eq!(g.take(2), [0., 0.25]);
    assert_eq!(g.state(src), (0, 0, 3));
}

#[test]
fn missing_lookahead_repeats_the_last_sample_until_the_bad_buffer_starts() {
    let mut g = Guest::new("xaudio2_9.dll", 1);
    let cb = g.callback();
    let src = g.source(1, 1, 48000, 8, cb);
    g.ok(src, 26, &[f(0.5), 0]);
    g.submit(src, &[160; 480], 1);
    let addr = g.sys.virtual_alloc(&mut g.img, 0, 4096, 0x3000, 4).unwrap();
    let p = g.p + 96;
    words(&mut g.img, p, &[0, 4096]).unwrap();
    g.img.put64(p + 8, addr).unwrap();
    words(&mut g.img, p + 16, &[0; 5]).unwrap();
    g.img.put64(p + 36, 2).unwrap();
    g.ok(src, 21, &[p, 0]);
    g.ok(src, 19, &[0, 0]);
    assert_eq!(g.sys.protect(&mut g.img, addr, 4096, 1, g.p), Ok(1));
    for _ in 0..2 {
        g.poll();
        assert_eq!(g.take(480), vec![0.25; 480]);
        assert!(!g.events().contains(&(6, 2)));
    }
    g.poll();
    assert!(g.events().contains(&(6, 2)));
}
