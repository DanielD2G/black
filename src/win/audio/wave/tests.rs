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
    assert_eq!(dword(&img.mem, at + 72), 0xf000);
    assert_eq!(word(&img.mem, at + 76), 2);
    assert_eq!(dword(&img.mem, at + 80), 0);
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
