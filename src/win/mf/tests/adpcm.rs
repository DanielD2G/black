use super::*;

const RATE: u32 = 44100;
const MONO: [u8; 30] = [
    0, 16, 0, 200, 0, 100, 0, 0x1f, 0x78, 0x9a, 3, 23, 0, 125, 255, 142, 255, 0x0a, 0x44, 0xee, 1,
    20, 0, 253, 127, 238, 127, 0x78, 0x81, 0xf0,
];
const STEREO: [u8; 36] = [
    0, 1, 16, 0, 24, 0, 200, 0, 166, 255, 100, 0, 156, 255, 0x1f, 0x78, 0x98, 0xa4, 5, 6, 48, 0,
    150, 0, 224, 252, 220, 5, 24, 252, 164, 6, 0x01, 0x99, 0xa0, 0x57,
];
// Independently decoded with ffmpeg -i input.wav -f s16le -.
const MONO_PCM: [i16; 24] = [
    100, 200, 216, 200, 312, 8, -790, -2428, -114, -131, -126, -247, -56, 85, -63, -126, 32750,
    32765, 32767, 32393, 30891, 29812, 28353, 26894,
];
const STEREO_PCM: [i16; 24] = [
    100, -100, 200, -90, 216, -104, 328, -286, 62, -972, -484, -902, -1000, 1700, -800, 1500, -625,
    906, -774, -911, -1500, -2216, -1036, -551,
];

fn encoded(channels: u16, block: u16, payload: &[u8], fact: Option<u32>) -> Vec<u8> {
    let samples = 2 * block / channels - 12;
    let mut bytes = b"RIFF\0\0\0\0WAVEfmt \x32\0\0\0".to_vec();
    bytes.extend(2u16.to_le_bytes());
    bytes.extend(channels.to_le_bytes());
    bytes.extend(RATE.to_le_bytes());
    bytes.extend((RATE * u32::from(block) / u32::from(samples)).to_le_bytes());
    bytes.extend(
        [block, 4, 32, samples, 7]
            .map(u16::to_le_bytes)
            .as_flattened(),
    );
    bytes.extend(
        [
            256i16, 0, 512, -256, 0, 0, 192, 64, 240, 0, 460, -208, 392, -232,
        ]
        .map(i16::to_le_bytes)
        .as_flattened(),
    );
    if let Some(frames) = fact {
        bytes.extend(b"fact\x04\0\0\0");
        bytes.extend(frames.to_le_bytes());
    }
    bytes.extend(b"data");
    bytes.extend((payload.len() as u32).to_le_bytes());
    bytes.extend(payload);
    if !payload.len().is_multiple_of(2) {
        bytes.push(0);
    }
    let len = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&len.to_le_bytes());
    bytes
}

fn open(bytes: Vec<u8>) -> Hr<Track> {
    Track::open(Rc::new(File::Temp(bytes)))
}

fn output(subtype: Guid) -> Store {
    Store(vec![
        (wave::MAJOR, Value::Id(wave::AUDIO)),
        (wave::SUBTYPE, Value::Id(subtype)),
    ])
}

fn packet(track: &Track, frame: u64, scratch: &mut Vec<u8>) -> Vec<u8> {
    let frame = track.packet_start(frame);
    let (count, bytes) = track.packet(frame);
    let mut out = vec![0xab; bytes as usize];
    track.read(frame, count, &mut out, scratch).unwrap();
    out
}

#[test]
fn ms_adpcm_mono_stereo_native_pcm_float_and_sample_accurate_seek() {
    let mut scratch = Vec::new();
    for (channels, block, encoded_data, pcm) in [
        (1, 10, &MONO[..], MONO_PCM),
        (2, 18, &STEREO[..], STEREO_PCM),
    ] {
        let mut track = open(encoded(channels, block, encoded_data, None)).unwrap();
        let native = track.attrs(true);
        assert_eq!(native.id(wave::SUBTYPE), Ok(wave::ADPCM));
        assert_eq!(native.u32(wave::BITS), Ok(4));
        assert_eq!(native.u32(wave::INDEPENDENT), Ok(0));
        assert_eq!(track.frames(), 24 / u64::from(channels));
        scratch.clear();
        assert_eq!(packet(&track, 0, &mut scratch), encoded_data);
        assert!(scratch.is_empty());
        for subtype in [wave::PCM, wave::FLOAT] {
            track.negotiate(&output(subtype)).unwrap();
            assert_eq!(track.attrs(false).u32(wave::INDEPENDENT), Ok(1));
            assert_eq!(track.attrs(true).id(wave::SUBTYPE), Ok(wave::ADPCM));
            for frame in 0..track.frames() {
                let time = frame * 10_000_000 / u64::from(RATE);
                let seek = track.seek(time);
                assert_eq!(seek, frame);
                let samples = &pcm[frame as usize * channels as usize..];
                let expected = if subtype == wave::PCM {
                    samples
                        .iter()
                        .flat_map(|s| s.to_le_bytes())
                        .collect::<Vec<_>>()
                } else {
                    samples
                        .iter()
                        .flat_map(|&s| (f32::from(s) / 32768.).to_le_bytes())
                        .collect()
                };
                assert_eq!(
                    packet(&track, seek, &mut scratch),
                    expected,
                    "frame {frame}"
                );
            }
        }
        track.negotiate(&native).unwrap();
        let frames = u64::from(2 * block / channels - 12);
        assert_eq!(track.packet_start(frames + 1), frames);
        assert_eq!(
            packet(&track, frames + 1, &mut scratch),
            &encoded_data[block as usize..]
        );
    }
}

#[test]
fn ms_adpcm_fact_and_short_final_block_bound_duration_and_data() {
    for (size, fact, frames) in [
        (30, Some(23), 23),
        (30, Some(1), 1),
        (29, None, 22),
        (27, Some(17), 17),
        (27, None, 18),
    ] {
        let mut track = open(encoded(1, 10, &MONO[..size], fact)).unwrap();
        track.negotiate(&output(wave::PCM)).unwrap();
        assert_eq!(track.frames(), frames);
        assert_eq!(track.time(frames), frames * 10_000_000 / u64::from(RATE));
        assert_eq!(track.seek(track.time(frames)), frames);
        let want = MONO_PCM.map(i16::to_le_bytes);
        assert_eq!(
            packet(&track, 0, &mut vec![]),
            &want.as_flattened()[..2 * frames as usize]
        );
    }
}

#[test]
fn ms_adpcm_packets_end_on_block_boundaries_and_reuse_scratch() {
    for (block, frames) in [(256, 500), (1024, 2036)] {
        let mut data = MONO[..10].to_vec();
        data.resize(block as usize, 0);
        let mut track = open(encoded(1, block, &data.repeat(7), None)).unwrap();
        track.negotiate(&output(wave::PCM)).unwrap();
        let mut scratch = vec![];
        let mut frame = 0;
        let mut capacity = 0;
        while frame < track.frames() {
            let bytes = packet(&track, frame, &mut scratch);
            if capacity != 0 {
                assert_eq!(scratch.capacity(), capacity);
            }
            capacity = scratch.capacity();
            assert_eq!(scratch.len(), bytes.len() / 2 / frames * block as usize);
            for chunk in bytes.chunks_exact(frames * 2) {
                assert_eq!(
                    &chunk[..16],
                    &MONO_PCM.map(i16::to_le_bytes).as_flattened()[..16]
                );
            }
            frame += (bytes.len() / 2) as u64;
            assert!(frame.is_multiple_of(frames as u64));
        }
        assert_eq!(frame, track.frames());
    }
}

#[test]
fn ms_adpcm_rejects_broken_headers_and_out_of_range_fact() {
    for (offset, byte) in [
        (20, 17),
        (22, 3),
        (32, 6),
        (34, 3),
        (36, 0),
        (36, 31),
        (38, 7),
        (40, 0),
        (40, 8),
        (74, 3),
        (78, 25),
    ] {
        let mut bytes = encoded(1, 10, &MONO, Some(24));
        bytes[offset] = byte;
        assert!(open(bytes).is_err(), "offset {offset}");
    }
    for (channels, block, data) in [(1, 10, &MONO[..26]), (2, 18, &STEREO[..31])] {
        assert!(matches!(
            open(encoded(channels, block, data, None)),
            Err(riff::BAD_FILE)
        ));
    }
    let mut bytes = encoded(1, 10, &MONO, Some(24));
    bytes.extend(b"fact\x04\0\0\0\x18\0\0\0");
    let len = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&len.to_le_bytes());
    assert!(matches!(open(bytes), Err(riff::BAD_FILE)));
}

#[test]
fn ms_adpcm_reader_rejects_invalid_predictors_without_advancing_or_leaking() {
    for (index, value) in [(0, 7), (1, 255), (3, 255), (5, 255)] {
        let mut data = STEREO;
        data[index] = value;
        let mut g = Guest::new();
        let p = g.p;
        let url = g.fixture(encoded(2, 18, &data, Some(11)));
        assert_eq!(g.call("mfplat.dll!MFStartup", &[0x20070, 0]), 0);
        assert_eq!(g.call(URL, &[url, 0, p]), 0);
        let r = g.qword(p);
        let typ = g.make("MediaType");
        assert_eq!(g.sys.mf_replace(typ, output(wave::PCM)), Ok(0));
        assert_eq!(g.method(r, 7, &[AUDIO, 0, typ]), 0);
        assert_eq!(g.method(typ, 2, &[]), 0);
        let args = [AUDIO, 0, p, p + 8, p + 16, p + 24];
        for _ in 0..2 {
            assert_eq!(g.method(r, 9, &args), riff::BAD_FILE);
            assert_eq!(
                (g.dword(p + 8), g.qword(p + 16), g.qword(p + 24)),
                (1, 0, 0)
            );
            assert_eq!(g.sys.mf.objects.len(), 1);
        }
        g.bytes(p + 80, &[0; 40]);
        g.img.put64(p + 96, 20).unwrap();
        let time = |frame: u64| frame * 10_000_000 / u64::from(RATE);
        g.img.put64(p + 104, time(8)).unwrap();
        assert_eq!(g.method(r, 8, &[p + 80, p + 96]), 0);
        assert_eq!(g.method(r, 9, &args), 0);
        assert_eq!((g.dword(p + 8), g.qword(p + 16)), (0, time(8)));
        let sample = g.qword(p + 24);
        assert_eq!(g.method(sample, 37, &[p + 32]), 0);
        assert_eq!(g.qword(p + 32), time(11) - time(8));
        assert_eq!(g.method(sample, 41, &[p + 40]), 0);
        let buffer = g.qword(p + 40);
        assert_eq!(g.method(buffer, 3, &[p + 48, 0, p + 56]), 0);
        assert_eq!(g.dword(p + 56), 12);
        assert_eq!(
            read(&g.img, g.qword(p + 48), 12).unwrap(),
            &STEREO_PCM.map(i16::to_le_bytes).as_flattened()[32..44]
        );
        assert_eq!(g.method(buffer, 4, &[]), 0);
        assert_eq!(g.method(buffer, 2, &[]), 1);
        assert_eq!(g.method(sample, 2, &[]), 0);
        assert_eq!(g.method(r, 9, &args), 0);
        assert_eq!((g.dword(p + 8), g.qword(p + 24)), (2, 0));
        assert_eq!(g.method(r, 2, &[]), 0);
        assert!(g.sys.mf.objects.is_empty());
    }
}

#[test]
fn ms_adpcm_media_type_roundtrips_coefficients_and_releases_blob() {
    let mut g = Guest::new();
    let p = g.p;
    let bytes = encoded(1, 10, &MONO, None);
    let expected = &bytes[20..70];
    let url = g.fixture(bytes.clone());
    assert_eq!(g.call("mfplat.dll!MFStartup", &[0x20070, 0]), 0);
    assert_eq!(g.call(URL, &[url, 0, p]), 0);
    let r = g.qword(p);
    assert_eq!(g.method(r, 5, &[AUDIO, 0, p]), 0);
    let mt = g.qword(p);
    assert_eq!(g.sys.mf.blob_bytes, 32);
    assert_eq!(g.method(mt, 34, &[p]), 0);
    assert_eq!(g.dword(p), 1);
    let init = "mfplat.dll!MFInitMediaTypeFromWaveFormatEx";
    let convert = "mfplat.dll!MFCreateWaveFormatExFromMFMediaType";
    for flags in [0, 1] {
        assert_eq!(g.call(convert, &[mt, p, p + 8, flags]), 0);
        let ptr = g.qword(p);
        let size = g.dword(p + 8);
        assert_eq!(size, if flags == 0 { 50 } else { 72 });
        let format = read(&g.img, ptr, size as usize).unwrap();
        if flags == 0 {
            assert_eq!(format, expected);
        } else {
            assert_eq!(format[24..40], wave::ADPCM);
            assert_eq!(&format[40..], &expected[18..]);
        }
        let other = g.make("MediaType");
        assert_eq!(g.call(init, &[other, ptr, u64::from(size) - 1]), INVALID);
        assert_eq!(g.call(init, &[other, ptr, u64::from(size)]), 0);
        assert_eq!(g.sys.mf.blob_bytes, 64);
        assert_eq!(g.call("ole32.dll!CoTaskMemFree", &[ptr]), 0);
        assert_eq!(g.method(r, 7, &[AUDIO, 0, other]), 0);
        assert_eq!(g.method(other, 2, &[]), 0);
    }
    assert_eq!(g.method(mt, 2, &[]), 0);
    assert_eq!(g.method(r, 2, &[]), 0);
    assert_eq!(g.sys.mf.blob_bytes, 0);
}

#[test]
fn ms_adpcm_uses_declared_coefficients_and_bounds_extreme_delta_growth() {
    let mut bytes = encoded(1, 10, &MONO[..10], Some(4));
    bytes[42..46].copy_from_slice(&[0, 0, 0, 1]);
    let mut track = open(bytes).unwrap();
    track.negotiate(&output(wave::PCM)).unwrap();
    assert_eq!(
        packet(&track, 0, &mut vec![]),
        [100i16, 200, 116, 184].map(i16::to_le_bytes).as_flattened()
    );

    let mut block = vec![2, 255, 127, 0, 0, 0, 0];
    block.resize(256, 0x88);
    block[255] = 0x71;
    let mut track = open(encoded(1, 256, &block, None)).unwrap();
    track.negotiate(&output(wave::PCM)).unwrap();
    let samples = packet(&track, 0, &mut vec![]);
    assert_eq!(samples.len(), 1000);
    assert!(
        samples[4..996]
            .as_chunks::<2>()
            .0
            .iter()
            .all(|b| *b == i16::MIN.to_le_bytes())
    );
    assert_eq!(
        samples[996..],
        [i16::MAX; 2].map(i16::to_le_bytes).as_flattened()[..]
    );
}
