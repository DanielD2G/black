use super::*;

const FROM_STREAM: &str = "mfreadwrite.dll!MFCreateSourceReaderFromByteStream";
const FROM_SOURCE: &str = "mfreadwrite.dll!MFCreateSourceReaderFromMediaSource";

fn open(g: &mut Guest, url: u64) -> u64 {
    let p = g.p;
    assert_eq!(g.call("mfplat.dll!MFStartup", &[0x20070, 0]), 0);
    assert_eq!(g.call("mfplat.dll!MFCreateFile", &[1, 0, 0, url, p]), 0);
    g.qword(p)
}

fn position(g: &mut Guest, stream: u64) -> u64 {
    let p = g.p + 160;
    assert_eq!(g.method(stream, 6, &[p]), 0);
    g.qword(p)
}

fn seek(g: &mut Guest, reader: u64, ticks: u64) {
    let p = g.p + 192;
    g.bytes(p, &[0; 40]);
    g.img.put64(p + 16, 20).unwrap();
    g.img.put64(p + 24, ticks).unwrap();
    assert_eq!(g.method(reader, 8, &[p, p + 16]), 0);
}

fn packet(g: &mut Guest, reader: u64, ticks: u64, expected: &[u8]) {
    let p = g.p;
    assert_eq!(g.method(reader, 9, &[ALL, 0, p, p + 8, p + 16, p + 24]), 0);
    assert_eq!((g.dword(p), g.dword(p + 8), g.qword(p + 16)), (0, 0, ticks));
    let sample = g.qword(p + 24);
    assert_eq!(g.method(sample, 41, &[p + 32]), 0);
    let buffer = g.qword(p + 32);
    assert_eq!(g.method(buffer, 3, &[p + 40, 0, p + 48]), 0);
    let len = g.dword(p + 48) as usize;
    assert_eq!(len, expected.len());
    assert_eq!(read(&g.img, g.qword(p + 40), len).unwrap(), expected);
    assert_eq!(g.method(buffer, 4, &[]), 0);
    assert_eq!(g.method(buffer, 2, &[]), 1);
    assert_eq!(g.method(sample, 2, &[]), 0);
}

#[test]
fn embedded_wave_and_avi_share_cursor_but_not_origin_or_timeline() {
    let mut g = Guest::new();
    let p = g.p;
    let wav = wav(1, 8, 8000, b"abcdef");
    let avi = make_avi();
    let first = 5;
    let second = first + wav.len() as u64;
    let end = second + avi.len() as u64;
    let url = g.fixture([&b"pack!"[..], &wav, &avi, b"tail"].concat());
    let stream = open(&mut g, url);
    assert_eq!(g.method(stream, 15, &[0, first, 1, p]), 0);
    assert_eq!(g.call(FROM_STREAM, &[stream, 0, p]), 0);
    let audio = g.qword(p);
    assert_eq!(position(&mut g, stream), first);
    assert_eq!(g.method(stream, 7, &[second]), 0);
    let resolver = g.make("SourceResolver");
    assert_eq!(g.method(resolver, 4, &[stream, url, 1, 0, p, p + 8]), 0);
    assert_eq!(g.dword(p), 0);
    let source = g.qword(p + 8);
    assert_eq!(position(&mut g, stream), second);
    assert_eq!(g.method(stream, 7, &[u64::MAX]), 0);
    assert_eq!(g.call(FROM_SOURCE, &[source, 0, p]), 0);
    let video = g.qword(p);
    assert_eq!(g.method(source, 2, &[]), 1);
    assert_eq!(g.sys.mf.files.len(), 1);
    for (reader, base) in [(audio, first), (video, second)] {
        g.bytes(p, &source::FILE_SIZE);
        assert_eq!(g.method(reader, 12, &[MEDIA, p, p + 16]), 0);
        assert_eq!(g.qword(p + 24), end + 4 - base);
    }
    seek(&mut g, video, 417083);
    seek(&mut g, audio, 1250);
    seek(&mut g, audio, 3750);
    assert_eq!(g.method(audio, 10, &[ALL]), 0);
    assert_eq!(g.method(audio, 9, &[ALL, 1, p, p + 8, p + 16, p + 24]), 0);
    assert_eq!((g.dword(p + 8), g.qword(p + 24)), (0, 0));
    assert_eq!(position(&mut g, stream), u64::MAX);
    packet(&mut g, video, 417083, &(24u8..48).collect::<Vec<_>>());
    assert_eq!(position(&mut g, stream), end);
    packet(&mut g, audio, 3750, b"def");
    assert_eq!(position(&mut g, stream), second);
    for reader in [audio, video, audio, video] {
        assert_eq!(g.method(reader, 9, &[ALL, 0, p, p + 8, p + 16, p + 24]), 0);
        assert_eq!((g.dword(p + 8), g.qword(p + 24)), (2, 0));
    }
    assert_eq!(position(&mut g, stream), second);
    seek(&mut g, audio, 0);
    packet(&mut g, audio, 0, b"abcdef");
    for object in [audio, video, resolver, stream] {
        assert_eq!(g.method(object, 2, &[]), 0);
    }
    assert!(g.sys.mf.objects.is_empty());
    assert!(g.sys.mf.files.iter().all(|f| f.strong_count() == 0));
}

#[test]
fn rejected_origins_and_invalid_seeks_never_rewind_or_publish_an_object() {
    let mut g = Guest::new();
    let p = g.p;
    let mut data = wav(1, 8, 8000, b"abc");
    let end = data.len() as u64;
    data.extend(b"RIFF\x40\0\0\0WAVE");
    let url = g.fixture(data);
    let stream = open(&mut g, url);
    let resolver = g.make("SourceResolver");
    for base in [end, end + 1, end + 12, u64::MAX] {
        assert_eq!(g.method(stream, 7, &[base]), 0);
        assert_eq!(g.call(FROM_STREAM, &[stream, 0, p]), riff::BAD_FILE);
        assert_eq!(g.qword(p), 0);
        assert_eq!(
            g.method(resolver, 4, &[stream, 0, 1, 0, p, p + 8]),
            riff::BAD_FILE
        );
        assert_eq!((g.dword(p), g.qword(p + 8)), (2, 0));
        assert_eq!(position(&mut g, stream), base);
    }
    assert_eq!(g.method(stream, 15, &[1, 1, 1, p]), INVALID);
    assert_eq!(g.method(stream, 15, &[0, 0, 2, p]), INVALID);
    assert_eq!(g.method(stream, 15, &[0, 0, 1, u64::MAX]), POINTER);
    assert_eq!(position(&mut g, stream), u64::MAX);
    assert_eq!(g.method(stream, 15, &[0, 3, 1, p]), 0);
    assert_eq!(g.method(resolver, 4, &[stream, 0, 2, 0, p, p + 8]), 0);
    assert_eq!((g.dword(p), g.qword(p + 8)), (1, stream));
    assert_eq!(g.method(stream, 2, &[]), 1);
    assert_eq!(position(&mut g, stream), 3);
    assert_eq!(g.method(resolver, 2, &[]), 0);
    assert_eq!(g.method(stream, 2, &[]), 0);
    assert!(g.sys.mf.objects.is_empty());
}

#[test]
fn source_shutdown_cancels_deferred_seek_without_revoking_delivered_sample() {
    let mut g = Guest::new();
    let p = g.p;
    let url = g.fixture(wav(1, 8, 8000, b"abcdef"));
    let stream = open(&mut g, url);
    let resolver = g.make("SourceResolver");
    assert_eq!(g.method(resolver, 4, &[stream, 0, 1, 0, p, p + 8]), 0);
    let source = g.qword(p + 8);
    assert_eq!(g.call(FROM_SOURCE, &[source, 0, p]), 0);
    let reader = g.qword(p);
    let request = [AUDIO, 0, p, p + 8, p + 16, p + 24];
    assert_eq!(g.method(reader, 9, &request), 0);
    let old = g.qword(p + 24);
    let last = position(&mut g, stream);
    seek(&mut g, reader, 1250);
    assert_eq!(g.method(source, 12, &[]), 0);
    assert_eq!(g.method(source, 12, &[]), SHUTDOWN);
    assert_eq!(g.method(reader, 9, &request), SHUTDOWN);
    assert_eq!((g.dword(p + 8), g.qword(p + 24)), (1, 0));
    assert_eq!(g.method(reader, 10, &[ALL]), SHUTDOWN);
    assert_eq!(position(&mut g, stream), last);
    assert_eq!(g.method(old, 45, &[p]), 0);
    assert_eq!(g.dword(p), 6);
    for object in [old, reader, source, resolver, stream] {
        assert_eq!(g.method(object, 2, &[]), 0);
    }
    assert!(g.sys.mf.objects.is_empty());
}

#[test]
fn mounted_prefix_reads_packet_data_from_disk_only_when_requested() {
    use std::fs;
    use std::os::unix::fs::FileExt;
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let root = std::env::temp_dir().join(format!("black-mf-stream-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let _cleanup = Cleanup(root.clone());
    fs::write(root.join("Probe.exe"), b"fixture").unwrap();
    let file = fs::File::create(root.join("clips.bin")).unwrap();
    let origin = (1 << 20) + 17;
    let wave = wav(1, 8, 8000, b"old!");
    file.write_all_at(&wave, origin).unwrap();
    let mut g = Guest::new();
    let url = g.p + 4096;
    let p = g.p;
    g.sys.files.mount = Some(crate::win::content::Mount::new(&root, "Probe.exe").unwrap());
    g.text(url, r"C:\clips.bin");
    let stream = open(&mut g, url);
    assert_eq!(g.method(stream, 7, &[origin]), 0);
    assert_eq!(g.call(FROM_STREAM, &[stream, 0, p]), 0);
    let reader = g.qword(p);
    let end = origin + wave.len() as u64;
    file.write_all_at(b"new!", end - 4).unwrap();
    packet(&mut g, reader, 0, b"new!");
    assert_eq!(position(&mut g, stream), end);
    seek(&mut g, reader, 0);
    file.set_len(end - 1).unwrap();
    assert_eq!(
        g.method(reader, 9, &[AUDIO, 0, 0, p, 0, p + 8]),
        riff::BAD_FILE
    );
    assert_eq!((g.dword(p), g.qword(p + 8)), (1, 0));
    file.write_all_at(b"?", end - 1).unwrap();
    packet(&mut g, reader, 0, b"new?");
    assert_eq!(g.method(reader, 2, &[]), 0);
    assert_eq!(g.method(stream, 2, &[]), 0);
    assert!(g.sys.mf.objects.is_empty());
}
