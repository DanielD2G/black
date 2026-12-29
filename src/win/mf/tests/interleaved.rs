use super::*;

const VIDEO: u64 = 0xfffffffc;

fn chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut bytes = id.to_vec();
    bytes.extend((data.len() as u32).to_le_bytes());
    bytes.extend(data);
    if !data.len().is_multiple_of(2) {
        bytes.push(0);
    }
    bytes
}

fn interleaved() -> Vec<u8> {
    let mut main = [0u32; 14];
    main[4] = 4;
    main[6] = 2;
    main[8] = 1;
    main[9] = 1;
    let mut headers = b"hdrl".to_vec();
    headers.extend(chunk(b"avih", main.map(u32::to_le_bytes).as_flattened()));
    let dib = [40u32, 1, 1, (32 << 16) | 1, 0, 4, 0, 0, 0, 0].map(u32::to_le_bytes);
    let fmt = wav(1, 16, 8000, &[]);
    for (kind, scale, rate, length, stride, format) in [
        (b"vids", 1, 25, 4, 0, dib.as_flattened()),
        (b"auds", 2, 16000, 960, 2, &fmt[20..36]),
    ] {
        let mut header = [0u32; 14];
        header[0] = u32::from_le_bytes(*kind);
        header[5] = scale;
        header[6] = rate;
        header[8] = length;
        header[11] = stride;
        let mut stream = b"strl".to_vec();
        stream.extend(chunk(b"strh", header.map(u32::to_le_bytes).as_flattened()));
        stream.extend(chunk(b"strf", format));
        headers.extend(chunk(b"LIST", &stream));
    }
    let mut movie = b"movi".to_vec();
    for i in 0..6u16 {
        let mut record = b"rec ".to_vec();
        if i % 2 == 0 {
            record.extend(chunk(b"00db", &[i as u8 / 2, 8, 9, 255]));
        }
        let start = 160 * i;
        let data: Vec<u8> = (start..start + 160).flat_map(u16::to_le_bytes).collect();
        record.extend(chunk(b"01wb", &data));
        movie.extend(chunk(b"LIST", &record));
    }
    movie.extend(chunk(b"00db", &[3, 8, 9, 255]));
    let mut body = b"AVI ".to_vec();
    body.extend(chunk(b"LIST", &headers));
    body.extend(chunk(b"LIST", &movie));
    chunk(b"RIFF", &body)
}

fn expect(g: &mut Guest, reader: u64, request: u64, index: u32, start: Option<u64>) {
    let p = g.p;
    assert_eq!(
        g.method(reader, 9, &[request, 0, p, p + 8, p + 16, p + 24]),
        0
    );
    assert_eq!(g.dword(p), index);
    let sample = g.qword(p + 24);
    let Some(ticks) = start else {
        assert_eq!((g.dword(p + 8), sample), (2, 0));
        return;
    };
    assert_eq!((g.dword(p + 8), g.qword(p + 16)), (0, ticks));
    assert_eq!(g.method(sample, 41, &[p + 32]), 0);
    let buffer = g.qword(p + 32);
    assert_eq!(g.method(buffer, 3, &[p + 40, 0, p + 48]), 0);
    let len = g.dword(p + 48) as usize;
    let data = read(&g.img, g.qword(p + 40), len).unwrap();
    let duration = if index == 0 {
        assert_eq!(data, &[u8::try_from(ticks / 400_000).unwrap(), 8, 9, 255]);
        400_000
    } else {
        let first = (ticks / 1250) as u16;
        let end = (first / 160 + 1) * 160;
        assert_eq!(
            data,
            (first..end).flat_map(u16::to_le_bytes).collect::<Vec<_>>()
        );
        u64::from(end - first) * 1250
    };
    assert_eq!(g.method(buffer, 4, &[]), 0);
    assert_eq!(g.method(buffer, 2, &[]), 1);
    assert_eq!(g.method(sample, 37, &[p + 56]), 0);
    assert_eq!(g.qword(p + 56), duration);
    assert_eq!(g.method(sample, 2, &[]), 0);
}

#[test]
fn any_stream_uses_last_delivered_time_and_surfaces_each_pending_end_first() {
    let mut g = Guest::new();
    let p = g.p;
    let url = g.fixture([&b"abc"[..], &interleaved()].concat());
    assert_eq!(g.call("mfplat.dll!MFStartup", &[0x20070, 0]), 0);
    assert_eq!(g.call("mfplat.dll!MFCreateFile", &[1, 0, 0, url, p]), 0);
    let stream = g.qword(p);
    assert_eq!(g.method(stream, 7, &[3]), 0);
    assert_eq!(
        g.call(
            "mfreadwrite.dll!MFCreateSourceReaderFromByteStream",
            &[stream, 0, p]
        ),
        0
    );
    let r = g.qword(p);
    assert_eq!(g.method(stream, 2, &[]), 0);
    g.bytes(p, &source::DURATION);
    assert_eq!(g.method(r, 12, &[MEDIA, p, p + 16]), 0);
    assert_eq!(g.qword(p + 24), 1_600_000);
    for (index, start) in [
        (0, Some(0)),
        (0, Some(400_000)),
        (1, Some(0)),
        (1, Some(200_000)),
        (1, Some(400_000)),
        (0, Some(800_000)),
        (1, Some(600_000)),
        (1, Some(800_000)),
        (0, Some(1_200_000)),
        (0, None),
        (1, Some(1_000_000)),
        (1, None),
    ] {
        expect(&mut g, r, ALL, index, start);
    }
    assert_eq!(g.method(r, 10, &[AUDIO]), 0);
    expect(&mut g, r, ALL, 1, None);
    g.bytes(p + 128, &[0; 40]);
    g.img.put64(p + 144, 20).unwrap();
    g.img.put64(p + 152, 1_300_000).unwrap();
    assert_eq!(g.method(r, 8, &[p + 128, p + 144]), 0);
    expect(&mut g, r, ALL, 1, None);
    expect(&mut g, r, ALL, 0, Some(1_200_000));
    g.img.put64(p + 152, 601_250).unwrap();
    assert_eq!(g.method(r, 8, &[p + 128, p + 144]), 0);
    expect(&mut g, r, AUDIO, 1, Some(601_250));
    expect(&mut g, r, VIDEO, 0, Some(400_000));
    assert_eq!(g.method(r, 4, &[VIDEO, 0]), 0);
    assert_eq!(g.method(r, 3, &[0, p]), 0);
    assert_eq!(g.dword(p), 0);
    assert_eq!(g.method(r, 3, &[1, p]), 0);
    assert_eq!(g.dword(p), 1);
    expect(&mut g, r, ALL, 1, Some(800_000));
    assert_eq!(g.method(r, 4, &[ALL, 0]), 0);
    assert_eq!(
        g.method(r, 9, &[ALL, 0, p, p + 8, p + 16, p + 24]),
        INVALID_REQUEST
    );
    assert_eq!(g.method(r, 4, &[0, 1]), 0);
    assert_eq!(g.method(r, 4, &[2, 1]), 0xc00d36b3);
    expect(&mut g, r, ALL, 0, Some(800_000));
    assert_eq!(g.method(r, 2, &[]), 0);
    assert!(g.sys.mf.objects.is_empty());
}

#[test]
fn interleaved_rejects_inconsistent_audio_timing_stride_and_packet_sizes() {
    let bytes = interleaved();
    for (id, field, number) in [
        (b"auds", 20, 0u32),
        (b"auds", 24, 1),
        (b"auds", 28, 1),
        (b"auds", 32, 961),
        (b"auds", 44, 1),
        (b"01wb", 4, 319),
    ] {
        let mut bad = bytes.clone();
        let at = bad.windows(4).position(|s| s == id).unwrap() + field;
        bad[at..at + 4].copy_from_slice(&number.to_le_bytes());
        assert!(Track::open_all(Rc::new(File::Temp(bad))).is_err());
    }
}
