use super::*;

#[test]
fn classes_and_exports_match_supported_quartz_objects() {
    assert!(class(&CLASS_GRAPH));
    assert!(class(&CLASS_CLOCK));
    assert!(!class(&IID_GRAPH));
    assert!(exports("DllGetClassObject"));
    assert!(exports("DShow::GetCurrentImage"));
    assert!(!exports("GetCurrentImage"));
}

use crate::win::mf::tests::{Guest, make_avi};

fn graph() -> (Guest, u64) {
    let mut g = Guest::new();
    let p = g.p;
    g.bytes(p, &CLASS_GRAPH);
    g.bytes(p + 16, &IID_GRAPH2);
    assert_eq!(g.call("ole32.dll!CoInitializeEx", &[0, 0]), 0);
    assert_eq!(
        g.call("ole32.dll!CoCreateInstance", &[p, 0, 1, p + 16, p + 32]),
        0
    );
    let graph = g.qword(p + 32);
    (g, graph)
}

fn query(g: &mut Guest, object: u64, iid: Guid) -> u64 {
    let p = g.p + 512;
    g.bytes(p, &iid);
    assert_eq!(g.method(object, 0, &[p, p + 16]), 0);
    g.qword(p + 16)
}

fn open(g: &mut Guest, graph: u64) {
    let p = g.p + 1024;
    g.text(p, r"C:\clip.AVI");
    g.sys
        .files
        .files
        .insert(r"c:\clip.avi".into(), make_avi().into());
    assert_eq!(g.method(graph, 13, &[p, 0]), 0);
}

#[test]
fn graph_uses_one_identity_and_lifetime_for_all_its_interfaces() {
    let (mut g, graph) = graph();
    let p = g.p;
    let mut interfaces = Vec::new();
    for iid in [
        IID_FILTER_GRAPH,
        IID_GRAPH,
        IID_CONTROL,
        IID_SEEKING,
        IID_VIDEO,
        IID_VIDEO2,
        IID_POSITION,
        IID_FILTER,
        IID_PERSIST,
    ] {
        let ptr = query(&mut g, graph, iid);
        let identity = query(&mut g, ptr, UNKNOWN);
        assert_eq!(graph, identity);
        assert!(g.method(identity, 2, &[]) > 0);
        interfaces.push(ptr);
    }
    g.bytes(p, &IID_CLOCK);
    assert_eq!(g.method(graph, 0, &[p, p + 16]), NO_INTERFACE);
    assert_eq!(g.qword(p + 16), 0);
    assert_eq!(g.method(graph, 2, &[]), interfaces.len() as u64);
    for (remaining, object) in interfaces.into_iter().rev().enumerate() {
        assert_eq!(g.method(object, 2, &[]), 8 - remaining as u64);
    }
    assert!(g.sys.dshow.objects.is_empty());
    assert_eq!(g.call("quartz.dll!DShow::Release", &[graph]), POINTER);
}

#[test]
fn class_factory_and_graph_hold_clock_references_independently() {
    let (mut g, graph) = graph();
    let p = g.p;
    let filter = query(&mut g, graph, IID_FILTER);
    g.bytes(p, &CLASS_CLOCK);
    g.bytes(p + 16, &CLASS_FACTORY);
    assert_eq!(
        g.call("quartz.dll!DllGetClassObject", &[p, p + 16, p + 32]),
        0
    );
    let factory = g.qword(p + 32);
    g.bytes(p + 16, &IID_CLOCK);
    assert_eq!(g.method(factory, 3, &[1, p + 16, p + 32]), 0x80040110);
    assert_eq!(g.qword(p + 32), 0);
    assert_eq!(g.method(factory, 3, &[0, p + 16, p + 32]), 0);
    let clock = g.qword(p + 32);
    assert_eq!(g.method(factory, 2, &[]), 0);
    assert_eq!(g.method(filter, 8, &[graph]), NO_INTERFACE);
    assert_eq!(g.method(filter, 8, &[clock]), 0);
    assert_eq!(g.method(clock, 2, &[]), 1);
    assert_eq!(g.method(filter, 9, &[p + 40]), 0);
    assert_eq!(g.qword(p + 40), clock);
    assert_eq!(g.method(graph, 10, &[]), 0);
    assert_eq!(g.method(filter, 9, &[p + 40]), 0);
    let replacement = g.qword(p + 40);
    assert_ne!(replacement, clock);
    assert_eq!(g.method(filter, 2, &[]), 1);
    assert_eq!(g.method(graph, 2, &[]), 0);
    assert_eq!(g.method(clock, 3, &[0]), POINTER);
    let mut previous = 0;
    for _ in 0..64 {
        let hr = g.method(clock, 3, &[p]);
        let current = g.qword(p);
        assert!(hr <= 1 && current >= previous);
        if previous != 0 {
            assert_eq!(hr, u64::from(previous == current));
        }
        previous = current;
    }
    assert_eq!(g.method(clock, 4, &[1, 2, 3, 4]), NOT_IMPL);
    assert_eq!(g.method(clock, 2, &[]), 0);
    assert_eq!(g.method(replacement, 2, &[]), 0);
    assert!(g.sys.dshow.objects.is_empty());
}

#[test]
fn pause_captures_the_actual_top_down_dib_and_rejects_small_outputs() {
    let (mut g, graph) = graph();
    let p = g.p;
    let video = query(&mut g, graph, IID_VIDEO);
    let control = query(&mut g, graph, IID_CONTROL);
    assert_eq!(g.method(control, 8, &[]), NOT_CONNECTED);
    assert_eq!(g.method(video, 36, &[p, 0]), NOT_CONNECTED);
    open(&mut g, graph);
    assert_eq!(g.method(video, 36, &[p, 0]), 0);
    assert_eq!(g.dword(p), 64);
    assert_eq!(g.method(video, 36, &[p, p + 8]), NOT_PAUSED);
    assert_eq!(g.method(control, 8, &[]), 0);
    assert_eq!(g.method(control, 7, &[]), NOT_IMPL);
    assert_eq!(g.method(control, 10, &[0, p + 72]), 0);
    assert_eq!(g.dword(p + 72), 1);
    g.bytes(p + 8, &[0xab; 64]);
    g.bytes(p, &63u32.to_le_bytes());
    assert_eq!(g.method(video, 36, &[p, p + 8]), OUT_OF_MEMORY);
    assert_eq!(read(&g.img, p + 8, 64).unwrap(), [0xab; 64]);
    g.bytes(p, &64u32.to_le_bytes());
    assert_eq!(g.method(video, 36, &[p, u64::MAX]), POINTER);
    assert_eq!(g.method(video, 36, &[p, p + 8]), 0);
    assert_eq!(g.dword(p + 8), 40);
    assert_eq!(g.dword(p + 12), 3);
    assert_eq!(g.dword(p + 16) as i32, -2);
    assert_eq!(g.dword(p + 20), (32 << 16) | 1);
    assert_eq!(g.dword(p + 28), 24);
    assert_eq!(
        read(&g.img, p + 48, 24).unwrap(),
        (0u8..24).collect::<Vec<_>>()
    );
    assert_eq!(g.method(control, 9, &[]), 0);
    assert_eq!(g.method(video, 36, &[p, p + 8]), NOT_PAUSED);
    assert_eq!(g.method(video, 2, &[]), 2);
    assert_eq!(g.method(control, 2, &[]), 1);
    assert_eq!(g.method(graph, 2, &[]), 0);
}

#[test]
fn seeking_rolls_back_invalid_ranges_and_uses_exact_frame_boundaries() {
    let (mut g, graph) = graph();
    let p = g.p;
    let seeking = query(&mut g, graph, IID_SEEKING);
    let control = query(&mut g, graph, IID_CONTROL);
    let video = query(&mut g, graph, IID_VIDEO);
    open(&mut g, graph);
    assert_eq!(g.method(control, 8, &[]), 0);
    assert_eq!(g.method(seeking, 10, &[p]), 0);
    assert_eq!(g.qword(p), 834166);
    g.bytes(p + 16, &guid(0x7b785570_8c82_11cf_bc0c_00aa00ac74f6));
    assert_eq!(g.method(seeking, 13, &[p, 0, 1, p + 16]), 0);
    assert_eq!(g.qword(p), 417083);
    assert_eq!(g.method(seeking, 13, &[p, p + 16, 417082, 0]), 0);
    assert_eq!(g.qword(p), 0);
    g.img.put64(p, 417095).unwrap();
    g.img.put64(p + 8, 1).unwrap();
    assert_eq!(g.method(seeking, 14, &[p, 1, p + 8, 1]), INVALID);
    assert_eq!(g.method(seeking, 14, &[p, 1, u64::MAX, 1]), POINTER);
    assert_eq!(g.method(seeking, 14, &[p, 0x11, 0, 0]), NOT_IMPL);
    assert_eq!(g.method(seeking, 12, &[p + 8]), 0);
    assert_eq!(g.qword(p + 8), 0);
    assert_eq!(g.method(seeking, 14, &[p, 1 | 4 | 8, 0, 0]), 0);
    assert_eq!(g.qword(p), 417083);
    assert_eq!(g.method(video, 36, &[p + 40, 0]), 0);
    assert_eq!(g.method(video, 36, &[p + 40, p + 48]), 0);
    assert_eq!(
        read(&g.img, p + 88, 24).unwrap(),
        (24u8..48).collect::<Vec<_>>()
    );
    g.img.put64(p, i64::MAX as u64).unwrap();
    assert_eq!(g.method(seeking, 14, &[p, 9, 0, 0]), 0);
    assert_eq!(g.qword(p), 834166);
    assert_eq!(g.method(video, 36, &[p + 40, p + 48]), 0x8000ffff);
    g.img.put64(p, 0).unwrap();
    assert_eq!(g.method(seeking, 14, &[p, 1, 0, 0]), 0);
    assert_eq!(g.method(video, 36, &[p + 40, p + 48]), 0);
    assert_eq!(
        read(&g.img, p + 88, 24).unwrap(),
        (0u8..24).collect::<Vec<_>>()
    );
}

#[test]
fn invalid_files_and_network_paths_do_not_commit_a_graph() {
    let (mut g, graph) = graph();
    let p = g.p + 1024;
    g.text(p, r"C:\bad.avi");
    g.sys
        .files
        .files
        .insert(r"c:\bad.avi".into(), b"RIFF".to_vec().into());
    assert_eq!(g.method(graph, 13, &[p, p]), INVALID);
    assert_eq!(g.method(graph, 13, &[p, 0]), BAD_FILE);
    g.text(p, "http://example.invalid/m.avi");
    assert_eq!(g.method(graph, 13, &[p, 0]), UNSUPPORTED_STREAM);
    g.text(p, "missing.avi");
    assert_eq!(g.method(graph, 13, &[p, 0]), 0x80070002);
    open(&mut g, graph);
    assert_eq!(g.method(graph, 13, &[p, 0]), NOT_IMPL);
    assert_eq!(g.method(graph, 2, &[]), 0);
}
