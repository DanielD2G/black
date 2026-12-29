use super::*;
use std::mem::MaybeUninit;

fn sample<const N: usize>(r: &Ring) -> [f32; N] {
    let mut out = [MaybeUninit::new(f32::NAN); N];
    r.fill(&mut out);
    out.map(|v| unsafe { v.assume_init() })
}

#[test]
fn pcm_and_float_boundaries_use_the_same_output_ring() {
    let r = Ring::new(8, 2, 48000);
    for (bytes, data) in [
        (1, &[0, 192][..]),
        (2, &[0, 128, 0, 64]),
        (3, &[0, 0, 128, 0, 0, 64]),
        (4, &[0, 0, 0, 128, 0, 0, 0, 64]),
    ] {
        let fmt = Format {
            channels: 1,
            bytes,
            float: false,
        };
        fmt.push(&r, data);
        assert_eq!(sample::<4>(&r), [-1., -1., 0.5, 0.5]);
        assert_eq!(r.padding(), 0);
    }
    let fmt = Format {
        channels: 2,
        bytes: 4,
        float: true,
    };
    let source = [-0.0f32, 0.25, 1.0, -0.5];
    let bytes = source.map(f32::to_le_bytes);
    fmt.push(&r, bytes.as_flattened());
    assert_eq!(sample::<4>(&r).map(f32::to_bits), source.map(f32::to_bits));
    let mono = Ring::new(4, 1, 48000);
    fmt.push(&mono, bytes.as_flattened());
    assert_eq!(sample::<2>(&mono), [0.125, 0.25]);
}

#[test]
fn multi_chunk_write_wraps_without_reordering_or_drift() {
    let ring = Ring::new(2048, 2, 44100);
    let fmt = Format {
        channels: 2,
        bytes: 2,
        float: false,
    };
    for n in [1001, 1024, 1333, 513, 1] {
        let input = (0..n * 2)
            .flat_map(|i| (i as i16 - 999).to_le_bytes())
            .collect::<Vec<_>>();
        fmt.push(&ring, &input);
        assert_eq!(ring.padding(), n);
        let mut out = vec![MaybeUninit::new(0.); n * 2];
        ring.fill(&mut out);
        for (i, x) in out.iter().enumerate() {
            assert_eq!(unsafe { x.assume_init() }, (i as f32 - 999.) / 32768.)
        }
        assert_eq!(ring.padding(), 0);
    }
    assert_eq!(ring.missing.load(Acquire), 0);
}

#[test]
fn format_and_device_caps_match_the_endpoint() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let p = img.stack - 192;
    let at = img.writable(p, 128).unwrap();
    let ep = Endpoint::new(1, 48000, 2, "Test").unwrap();
    img.mem[at..at + 40].copy_from_slice(&ep.format());
    assert!(Format::read(&img, p, ep).unwrap().float);
    for index in [2, 4, 8, 12, 14, 16, 18, 20, 24, 39] {
        img.mem[at + index] ^= 77;
        assert!(Format::read(&img, p, ep).is_none(), "offset {index}");
        img.mem[at + index] ^= 77;
    }
    img.mem[at + 24] = 1;
    assert!(!Format::read(&img, p, ep).unwrap().float);
    assert!(Format::read(&img, u64::MAX, ep).is_none());
    img.mem[at..at + 100].fill(0x77);
    assert_eq!(caps(ep, &mut img, p, 1, false), 0);
    assert_eq!(img.mem[at + 1], 0x77);
    assert_eq!(caps(ep, &mut img, p, u32::MAX, true), 0);
    assert_eq!(dword(&img.mem[at + 72..], 0), 0xf000);
    assert_eq!(word(&img.mem[at + 76..], 0), 2);
    assert_eq!(dword(&img.mem[at + 80..], 0), 12);
    assert_eq!(img.mem[at + 84], 0x77);
    assert_eq!(caps(ep, &mut img, u64::MAX, 84, true), BAD_PARAM);
}

#[test]
fn invalid_callbacks_and_handles_fail_before_any_device_is_accessed() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let mut cpu = Cpu::default();
    cpu.gpr[4] = img.stack - 160;
    cpu.gpr[1] = img.stack - 16;
    cpu.gpr[8] = img.stack - 224;
    cpu.gpr[9] = u64::MAX;
    for callback in [1, 2, 3, 5] {
        img.put64(cpu.gpr[4] + 48, callback << 16).unwrap();
        assert_eq!(sys.open_wave(&cpu, &mut img), Ok(BAD_PARAM));
    }
    for callback in [4, 6, 7] {
        img.put64(cpu.gpr[4] + 48, callback << 16).unwrap();
        assert_eq!(sys.open_wave(&cpu, &mut img), Ok(BAD_FLAGS));
    }
    assert_eq!(sys.wave_out("waveOutWrite", &cpu, &mut img), Ok(BAD_HANDLE));
    assert!(!sys.wave_playing());
    assert!(sys.audio.wave.devices.is_empty());
}

#[test]
fn detached_wave_write_keeps_owned_pcm_and_header_state() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let header = img.stack - 256;
    let data = header + 64;
    let ring = Arc::new(Ring::new(8, 2, 48000));
    let handle = 0x77000000;
    sys.audio.wave.devices.insert(
        handle,
        Device {
            endpoint: Endpoint::new(1, 48000, 2, "Test").unwrap(),
            format: Format {
                channels: 1,
                bytes: 2,
                float: false,
            },
            callback: Callback {
                kind: 0,
                target: 0,
                instance: 0,
            },
            output: Output::test(ring.clone()),
            paused: true,
            running: false,
            submitted: 0,
            prepared: BTreeMap::new(),
            queue: VecDeque::new(),
        },
    );
    img.put64(header, data).unwrap();
    img.put64(header + 8, 4).unwrap();
    img.put64(data, 0x40008000).unwrap();
    let mut cpu = Cpu::default();
    cpu.gpr[1] = handle;
    cpu.gpr[2] = header;
    cpu.gpr[8] = 48;
    assert_eq!(sys.wave_out("waveOutPrepareHeader", &cpu, &mut img), Ok(0));
    let job = sys
        .prepare_audio("winmm.dll", "waveOutWrite", &cpu, &mut img)
        .unwrap()
        .unwrap();
    assert_eq!(ring.padding(), 0);
    img.put64(data, 0).unwrap();
    let done = std::thread::spawn(job).join().unwrap();
    assert_eq!(done(&mut sys, &mut img), Ok(Some(0)));
    assert_eq!(sample::<4>(&ring), [-1., -1., 0.5, 0.5]);
    sys.poll_wave(&mut img).unwrap();
    assert_eq!(
        img.read64(header + 24).unwrap() as u32 & (DONE | IN_QUEUE),
        DONE
    );
}

#[test]
fn volume_applies_to_already_queued_stereo_and_mono_samples() {
    let ring = Ring::new(4, 2, 48000);
    ring.push_pcm(&[1., -1., 0.5, 0.75]);
    ring.volume
        .store(0x5555_ffff, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(sample::<2>(&ring), [1., -1. / 3.]);
    ring.volume
        .store(0xffff_0000, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(sample::<2>(&ring), [0., 0.75]);
    let mono = Ring::new(4, 1, 48000);
    mono.push_pcm(&[1., 1.]);
    mono.volume
        .store(0x0000_ffff, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(sample::<2>(&mono), [1., 1.]);
}

#[test]
fn alarms_follow_running_headers_and_collect_all_crossed_by_a_burst() {
    use crate::win::sync::Parker;
    use std::time::Duration;

    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let mixer = Arc::<Parker>::default();
    let ring = Arc::new(Ring::new(2048, 1, 48_000));
    let handle = 0x77000000;
    let headers = [img.stack - 384, img.stack - 256, img.stack - 128];
    for h in headers {
        img.put64(h + 24, u64::from(IN_QUEUE)).unwrap();
    }
    ring.push(None, 1600);
    sys.audio.wave.devices.insert(
        handle,
        Device {
            endpoint: Endpoint::new(1, 48_000, 1, "Test").unwrap(),
            format: Format {
                channels: 1,
                bytes: 2,
                float: false,
            },
            callback: Callback {
                kind: 3,
                target: 123,
                instance: 42,
            },
            output: Output::test(ring.clone()),
            paused: false,
            running: false,
            submitted: 1600,
            prepared: BTreeMap::new(),
            queue: headers.into_iter().zip([1000, 1050, 1600]).collect(),
        },
    );
    let mut cpu = Cpu::default();
    cpu.gpr[1] = handle;
    assert_eq!(sys.wave_out("waveOutPause", &cpu, &mut img), Ok(0));
    sys.poll_wave(&mut img).unwrap();
    assert!(!sys.wave_playing());
    assert_eq!(sys.wave_due(None), Duration::from_millis(100));

    // Stand in for a successful native restart on the test output.
    let dev = sys.audio.wave.devices.get_mut(&handle).unwrap();
    dev.paused = false;
    dev.running = true;
    sys.poll_wave(&mut img).unwrap();
    assert!(sys.wave_playing());
    assert_eq!(sys.wave_due(None), Duration::from_millis(1));
    assert_eq!(sys.wave_due(Some(&mixer)), Duration::from_millis(100));
    sample::<999>(&ring);
    assert!(!mixer.poll(Duration::ZERO));
    sample::<60>(&ring);
    assert!(mixer.poll(Duration::ZERO));
    assert_eq!(sys.wave_due(Some(&mixer)), Duration::from_millis(1));
    sys.poll_wave(&mut img).unwrap();
    for h in &headers[..2] {
        assert_eq!(img.read64(*h + 24).unwrap(), u64::from(DONE));
        assert_eq!(
            sys.next_wave(&mut img).unwrap(),
            Some([123, handle, WOM_DONE, 42, *h, 0])
        );
    }
    assert_eq!(img.read64(headers[2] + 24).unwrap(), u64::from(IN_QUEUE));
    assert_eq!(sys.wave_due(Some(&mixer)), Duration::from_millis(100));
    sample::<540>(&ring);
    assert!(!mixer.poll(Duration::ZERO));
    sample::<1>(&ring);
    assert!(mixer.poll(Duration::ZERO));
    sys.poll_wave(&mut img).unwrap();
    assert!(!sys.wave_playing());
    assert_eq!(
        sys.next_wave(&mut img).unwrap(),
        Some([123, handle, WOM_DONE, 42, headers[2], 0])
    );
    sample::<8>(&ring);
    assert!(!mixer.poll(Duration::ZERO));
}
