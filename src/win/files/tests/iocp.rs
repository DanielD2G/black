use super::*;

const PENDING: u64 = 0x103;
const CANCELLED: u64 = 0xc0000120;

fn pending(g: &mut Guest, file: u64, ov: u64, start: u64) {
    g.image.put64(ov + 16, start).unwrap();
    assert_eq!(g.call("LockFileEx", &[file, 2, 0, 1, 0, ov]), 0);
    assert_eq!(g.call("GetLastError", &[]), 997);
    assert_eq!(g.image.read64(ov), Ok(PENDING));
}

fn packet(g: &mut Guest, port: u64, ov: u64, status: u64) {
    let n = g.image.base + 480;
    assert_eq!(
        g.call(GET, &[port, n, n + 8, n + 16, 0]),
        u64::from(status == 0)
    );
    if status == CANCELLED {
        assert_eq!(g.call("GetLastError", &[]), 995);
    }
    assert_eq!(get32(&g.image, n), Ok(0));
    assert_eq!(g.image.read64(n + 8), Ok(KEY));
    assert_eq!(g.image.read64(n + 16), Ok(ov));
    assert_eq!(g.image.read64(ov), Ok(status));
}

fn empty(g: &mut Guest, port: u64) {
    let n = g.image.base + 480;
    assert_eq!(g.call(GET, &[port, n, n + 8, n + 16, 0]), 0);
    assert_eq!(g.call("GetLastError", &[]), 258);
    assert_eq!(g.image.read64(n + 16), Ok(0));
}

#[test]
fn cancellation_and_grant_have_a_single_winner_in_both_orders() {
    let mut g = Guest::new();
    let (owner, file) = lock_handles(&mut g, true);
    let port = g.call(CREATE_PORT, &[file, 0, KEY, 1]);
    let ov = g.image.base + 256;
    let event = g.call("CreateEventW", &[0, 0, 1, 0]);
    g.image.put64(ov + 24, event).unwrap();
    assert_eq!(g.call("SetFileCompletionNotificationModes", &[file, 1]), 1);
    for cancel_first in [true, false] {
        assert_eq!(g.call("LockFile", &[owner, 1, 0, 2, 0]), 1);
        pending(&mut g, file, ov, 2);
        assert_eq!(g.call("WaitForSingleObject", &[event, 0]), 258);
        g.call("GetOverlappedResult", &[file, ov, ov + 80, 1]);
        let wait = g.sys.sync.pending.take().unwrap();
        if cancel_first {
            assert_eq!(g.call("CancelIoEx", &[file, ov]), 1);
        }
        assert_eq!(g.call("UnlockFile", &[owner, 1, 0, 2, 0]), 1);
        assert_eq!(g.call("CancelIoEx", &[file, ov]), 0);
        assert_eq!(g.call("GetLastError", &[]), 1168);
        assert_eq!(g.call("WaitForSingleObject", &[event, 0]), 0);
        let ok = u64::from(!cancel_first);
        assert_eq!(g.sys.poll_wait(&mut g.image, 1, &wait), Ok(Some(ok)));
        assert_eq!(g.call("GetOverlappedResult", &[file, ov, ov + 80, 0]), ok);
        if cancel_first {
            assert_eq!(g.call("GetLastError", &[]), 995);
        }
        packet(&mut g, port, ov, if cancel_first { CANCELLED } else { 0 });
        assert_eq!(g.call("UnlockFile", &[file, 2, 0, 1, 0]), ok);
        empty(&mut g, port);
    }
}

#[test]
fn thread_and_pointer_cancellation_preserve_other_requests_and_batch_status() {
    let mut g = Guest::new();
    let (owner, file) = lock_handles(&mut g, true);
    let ov = g.image.base + 256;
    let second = ov + 32;
    let third = ov + 64;
    g.image.put64(third + 24, 0).unwrap();
    assert_eq!(g.call("LockFile", &[owner, 0, 0, 3, 0]), 1);
    pending(&mut g, file, ov, 0);
    g.image.tid += 1;
    pending(&mut g, file, second, 1);
    g.image.tid += 1;
    pending(&mut g, file, third, 2);
    let port = g.call(CREATE_PORT, &[file, 0, KEY, 1]);
    assert_eq!(g.call("CancelIo", &[file]), 1);
    assert_eq!(g.call("CancelIo", &[file]), 1);
    assert_eq!(g.image.read64(ov), Ok(PENDING));
    assert_eq!(g.image.read64(second), Ok(PENDING));
    assert_eq!(g.image.read64(third), Ok(CANCELLED));
    assert_eq!(g.call("CancelIoEx", &[owner, second]), 0);
    assert_eq!(g.call("GetLastError", &[]), 1168);
    assert_eq!(g.call("CancelIoEx", &[file, second]), 1);
    assert_eq!(g.call("CloseHandle", &[owner]), 1);
    let entries = ov + 112;
    let n = entries + 96;
    assert_eq!(g.call(GET_EX, &[port, entries, 4, n, 0, 0]), 1);
    assert_eq!(get32(&g.image, n), Ok(3));
    for (offset, ptr, status) in [(0, third, CANCELLED), (32, second, CANCELLED), (64, ov, 0)] {
        let entry = entries + offset;
        assert_eq!(g.image.read64(entry), Ok(KEY));
        assert_eq!(g.image.read64(entry + 8), Ok(ptr));
        assert_eq!(g.image.read64(entry + 16), Ok(status));
        assert_eq!(get32(&g.image, entry + 24), Ok(0));
    }
    assert_eq!(g.call("CancelIoEx", &[file, 0]), 0);
    assert_eq!(g.call("GetLastError", &[]), 1168);
    empty(&mut g, port);
}

#[test]
fn close_cancels_owned_waits_and_promotes_only_eligible_ranges() {
    let mut g = Guest::new();
    let (owner, file) = lock_handles(&mut g, true);
    let path = g.image.base;
    let next = g.call(
        "CreateFileA",
        &[path, READ, 3, 0, 3, FILE_FLAG_OVERLAPPED as u64],
    );
    let port = g.call(CREATE_PORT, &[file, 0, KEY, 1]);
    assert_eq!(g.call(CREATE_PORT, &[next, port, KEY, 0]), port);
    let ov = path + 256;
    assert_eq!(g.call("LockFile", &[owner, 0, 0, 2, 0]), 1);
    assert_eq!(g.call("LockFile", &[owner, 2, 0, 1, 0]), 1);
    pending(&mut g, file, ov, 0);
    pending(&mut g, next, ov + 32, 0);
    g.image.put64(ov + 64 + 24, 0).unwrap();
    pending(&mut g, file, ov + 64, 2);
    assert_eq!(g.call("UnlockFile", &[owner, 0, 0, 1, 0]), 0);
    empty(&mut g, port);
    assert_eq!(g.call("UnlockFile", &[owner, 0, 0, 2, 0]), 1);
    packet(&mut g, port, ov, 0);
    assert_eq!(g.image.read64(ov + 32), Ok(PENDING));
    assert_eq!(g.image.read64(ov + 64), Ok(PENDING));
    assert_eq!(g.call("CloseHandle", &[file]), 1);
    packet(&mut g, port, ov + 64, CANCELLED);
    packet(&mut g, port, ov + 32, 0);
    assert_eq!(g.call("CloseHandle", &[owner]), 1);
    assert_eq!(g.call("UnlockFile", &[next, 0, 0, 1, 0]), 1);
    empty(&mut g, port);
}

#[test]
fn closing_an_unrelated_handle_leaves_waiters_on_disjoint_ranges() {
    let mut g = Guest::new();
    let (owner, file) = lock_handles(&mut g, true);
    let path = g.image.base;
    let other = g.call("CreateFileA", &[path, READ, 3, 0, 3, 0]);
    let port = g.call(CREATE_PORT, &[file, 0, KEY, 1]);
    let ov = path + 256;
    for offset in [0, 12, 4] {
        assert_eq!(g.call("LockFile", &[owner, offset, 0, 1, 0]), 1);
    }
    pending(&mut g, file, ov, 12);
    pending(&mut g, file, ov + 32, 0);
    assert_eq!(g.call("CloseHandle", &[other]), 1);
    assert_eq!(g.call("UnlockFile", &[owner, 4, 0, 1, 0]), 1);
    empty(&mut g, port);
    assert_eq!(g.call("CloseHandle", &[owner]), 1);
    packet(&mut g, port, ov, 0);
    packet(&mut g, port, ov + 32, 0);
    empty(&mut g, port);
}

#[test]
fn closing_disjoint_ranges_keeps_a_waiting_lock_until_its_last_blocker_leaves() {
    let mut g = Guest::new();
    let (owner, file) = lock_handles(&mut g, true);
    let path = g.image.base;
    let other = g.call("CreateFileA", &[path, READ, 3, 0, 3, 0]);
    let port = g.call(CREATE_PORT, &[file, 0, KEY, 1]);
    let ov = path + 256;
    for offset in [0, 12] {
        assert_eq!(g.call("LockFile", &[owner, offset, 0, 1, 0]), 1);
    }
    assert_eq!(g.call("LockFile", &[other, 6, 0, 1, 0]), 1);
    pending(&mut g, file, ov, 6);
    g.image.put64(ov + 32 + 16, 0).unwrap();
    assert_eq!(g.call("LockFileEx", &[file, 2, 0, 13, 0, ov + 32]), 0);
    assert_eq!(g.call("GetLastError", &[]), 997);
    assert_eq!(g.call("CloseHandle", &[owner]), 1);
    empty(&mut g, port);
    assert_eq!(g.call("CloseHandle", &[other]), 1);
    packet(&mut g, port, ov, 0);
    empty(&mut g, port);
    assert_eq!(g.call("UnlockFile", &[file, 6, 0, 1, 0]), 1);
    packet(&mut g, port, ov + 32, 0);
    empty(&mut g, port);
}

#[test]
fn newest_waiter_gets_first_packet_even_if_polled_last_or_port_closed() {
    for close in [false, true] {
        let mut g = Guest::new();
        let port = g.call(CREATE_PORT, &[u64::MAX, 0, 0, 2]);
        let out = g.image.base + 256;
        let n = out + 96;
        g.call(GET, &[port, n, out, out + 8, 5000]);
        let first = g.sys.sync.pending.take().unwrap();
        g.call(GET_EX, &[port, out + 32, 2, n + 4, 5000, 0]);
        let second = g.sys.sync.pending.take().unwrap();
        assert_eq!(g.call(POST, &[port, 11, KEY, 42]), 1);
        assert_eq!(g.sys.poll_wait(&mut g.image, 1, &first), Ok(None));
        empty(&mut g, port);
        if close {
            assert_eq!(g.call("CloseHandle", &[port]), 1);
            assert_eq!(g.sys.poll_wait(&mut g.image, 1, &first), Ok(Some(0)));
            assert_eq!(g.call("GetLastError", &[]), 735);
        } else {
            assert_eq!(g.call(POST, &[port, 12, KEY + 1, 43]), 1);
            assert_eq!(g.sys.poll_wait(&mut g.image, 1, &first), Ok(Some(1)));
            assert_eq!(g.image.read64(out), Ok(KEY + 1));
            assert_eq!(g.image.read64(out + 8), Ok(43));
            assert_eq!(get32(&g.image, n), Ok(12));
            empty(&mut g, port);
        }
        assert_eq!(g.sys.poll_wait(&mut g.image, 2, &second), Ok(Some(1)));
        assert_eq!(get32(&g.image, n + 4), Ok(1));
        assert_eq!(g.image.read64(out + 32), Ok(KEY));
        assert_eq!(g.image.read64(out + 40), Ok(42));
        assert_eq!(get32(&g.image, out + 56), Ok(11));
    }
}

#[test]
fn timed_out_and_dropped_waiters_cannot_steal_or_lose_packets() {
    let mut g = Guest::new();
    let port = g.call(CREATE_PORT, &[u64::MAX, 0, 0, 2]);
    let out = g.image.base + 256;
    let get = [port, out, out + 8, out + 16, 5000];
    g.call(GET, &get);
    let first = g.sys.sync.pending.take().unwrap();
    g.call(GET, &get);
    let mut expired = g.sys.sync.pending.take().unwrap();
    expired.until = Some(Instant::now());
    assert_eq!(g.sys.poll_wait(&mut g.image, 2, &expired), Ok(Some(0)));
    assert_eq!(g.call("GetLastError", &[]), 258);
    g.call(GET, &get);
    drop(g.sys.sync.pending.take());
    assert_eq!(g.call(POST, &[port, 9, KEY, 17]), 1);
    assert_eq!(g.sys.poll_wait(&mut g.image, 1, &first), Ok(Some(1)));
    assert_eq!(g.image.read64(out + 16), Ok(17));
    g.call(GET, &get);
    assert_eq!(g.call(POST, &[port, 7, KEY, 19]), 1);
    drop(g.sys.sync.pending.take());
    assert_eq!(g.call(GET, &get), 1);
    assert_eq!(g.image.read64(out + 16), Ok(19));
    empty(&mut g, port);
}

#[test]
fn inline_completion_and_tagged_events_respect_notification_modes() {
    let mut g = Guest::new();
    let (owner, file) = lock_handles(&mut g, true);
    let port = g.call(CREATE_PORT, &[file, 0, KEY, 1]);
    let ov = g.image.base + 256;
    assert_eq!(g.call("LockFileEx", &[file, 3, 0, 1, 0, ov]), 1);
    packet(&mut g, port, ov, 0);
    assert_eq!(g.call("UnlockFileEx", &[file, 0, 1, 0, ov]), 1);
    assert_eq!(g.call("LockFile", &[owner, 0, 0, 4, 0]), 1);
    assert_eq!(g.call("LockFileEx", &[file, 3, 0, 1, 0, ov]), 0);
    assert_eq!(g.call("GetLastError", &[]), 33);
    empty(&mut g, port);
    let event = g.call("CreateEventW", &[0, 0, 1, 0]);
    g.image.put64(ov + 24, event | 1).unwrap();
    pending(&mut g, file, ov, 0);
    assert_eq!(g.call("WaitForSingleObject", &[event, 0]), 258);
    pending(&mut g, file, ov + 32, 1);
    assert_eq!(g.call("CancelIoEx", &[file, 0]), 1);
    assert_eq!(g.call("WaitForSingleObject", &[event, 0]), 0);
    assert_eq!(g.image.read64(ov), Ok(CANCELLED));
    packet(&mut g, port, ov + 32, CANCELLED);
    assert_eq!(g.call("CloseHandle", &[owner]), 1);
    assert_eq!(g.call("SetFileCompletionNotificationModes", &[file, 1]), 1);
    assert_eq!(g.call("LockFileEx", &[file, 3, 0, 1, 0, ov + 32]), 1);
    empty(&mut g, port);
}

#[test]
fn zero_byte_locks_are_distinct_and_offset_overflow_is_rejected() {
    let mut g = Guest::new();
    let (a, b) = lock_handles(&mut g, false);
    assert_eq!(g.call("LockFile", &[a, 100, 0, 0, 0]), 1);
    assert_eq!(g.call("LockFile", &[b, 98, 0, 4, 0]), 0);
    assert_eq!(g.call("LockFile", &[b, 90, 0, 10, 0]), 1);
    assert_eq!(g.call("LockFile", &[b, 100, 0, 10, 0]), 0);
    assert_eq!(g.call("UnlockFile", &[a, 100, 0, 1, 0]), 0);
    assert_eq!(g.call("UnlockFile", &[a, 100, 0, 0, 0]), 1);
    assert_eq!(g.call("LockFile", &[a, u64::MAX, u64::MAX, 2, 0]), 0);
    assert_eq!(g.call("GetLastError", &[]), 87);
    assert_eq!(g.call("LockFile", &[a, u64::MAX, u64::MAX, 1, 0]), 1);
    assert_eq!(g.call("UnlockFile", &[a, u64::MAX, u64::MAX, 1, 0]), 1);
}

#[test]
fn pending_lock_keeps_its_slot_under_port_pressure() {
    let mut g = Guest::new();
    let (owner, file) = lock_handles(&mut g, true);
    let port = g.call(CREATE_PORT, &[file, 0, KEY, 1]);
    let ov = g.image.base + 256;
    assert_eq!(g.call("LockFile", &[owner, 0, 0, 2, 0]), 1);
    pending(&mut g, file, ov, 0);
    let p = &g.sys.files.ports[&port];
    for i in 0..65535 {
        assert!(p.reserve());
        assert!(!p.post(i, 0, 0));
    }
    assert_eq!(g.call(POST, &[port, 1, 2, 3]), 0);
    assert_eq!(g.call("GetLastError", &[]), 8);
    assert_eq!(g.call("LockFileEx", &[file, 2, 0, 1, 0, ov + 32]), 0);
    assert_eq!(g.call("GetLastError", &[]), 8);
    assert_eq!(g.call("CancelIoEx", &[file, 0]), 1);
    let batch = g.image.stack - 2048;
    let n = ov + 64;
    for i in 0..1024 {
        let take = if i == 1023 { 63 } else { 64 };
        assert_eq!(g.call(GET_EX, &[port, batch, take, n, 0, 0]), 1);
        assert_eq!(get32(&g.image, n), Ok(take as u32));
        assert_eq!(get32(&g.image, batch + 24), Ok(i * 64));
    }
    packet(&mut g, port, ov, CANCELLED);
    empty(&mut g, port);
}

#[test]
fn closing_a_port_settles_copied_reads_and_never_retargets_pending_locks() {
    let mut g = Guest::new();
    let (file, port, ov) = mounted_port(&mut g);
    let n = ov + 80;
    assert_eq!(g.call("ReadFile", &[file, ov + 64, 3, n, ov]), 0);
    assert_eq!(g.image.read64(ov), Ok(PENDING));
    assert_eq!(g.call("CancelIoEx", &[file, ov]), 0);
    assert_eq!(g.call("GetLastError", &[]), 1168);
    assert_eq!(g.call("CloseHandle", &[port]), 1);
    assert_eq!(g.call("GetOverlappedResult", &[file, ov, n, 0]), 1);
    assert_eq!(get32(&g.image, n), Ok(3));
    assert_eq!(&g.image.mem[320..323], b"012");
    g.image.put64(n + 16, u64::MAX).unwrap();
    assert_eq!(g.call(GET, &[port, n, n + 8, n + 16, 0]), 0);
    assert_eq!(g.call("GetLastError", &[]), 6);
    assert_eq!(g.image.read64(n + 16), Ok(0));
    let (owner, file) = lock_handles(&mut g, true);
    let old = g.call(CREATE_PORT, &[file, 0, KEY, 1]);
    assert_eq!(g.call("LockFile", &[owner, 0, 0, 1, 0]), 1);
    pending(&mut g, file, ov, 0);
    g.call(GET, &[old, n, n + 8, n + 16, 5000]);
    let wait = g.sys.sync.pending.take().unwrap();
    assert_eq!(g.call("CloseHandle", &[old]), 1);
    let new = g.call(CREATE_PORT, &[u64::MAX, 0, 0, 1]);
    assert_eq!(new, old);
    assert_eq!(g.call("CloseHandle", &[owner]), 1);
    assert_eq!(g.image.read64(ov), Ok(0));
    assert_eq!(g.sys.poll_wait(&mut g.image, 1, &wait), Ok(Some(0)));
    assert_eq!(g.call("GetLastError", &[]), 735);
    empty(&mut g, new);
}

#[test]
fn parked_cancellation_sets_only_the_receivers_last_error() {
    let mut g = Guest::new();
    let (owner, file) = lock_handles(&mut g, true);
    let port = g.call(CREATE_PORT, &[file, 0, KEY, 1]);
    let ov = g.image.base + 256;
    let out = ov + 64;
    assert_eq!(g.call("LockFile", &[owner, 0, 0, 1, 0]), 1);
    pending(&mut g, file, ov, 0);
    g.call(GET, &[port, out, out + 8, out + 16, 5000]);
    let receiver = g.sys.sync.pending.take().unwrap();
    let teb = g.image.teb;
    g.image.teb = g.image.stack - 512;
    g.image.tid += 1;
    g.call("SetLastError", &[123]);
    assert_eq!(g.call("CancelIoEx", &[file, ov]), 1);
    assert!(g.sys.sync.wake);
    assert_eq!(g.sys.poll_wait(&mut g.image, 1, &receiver), Ok(Some(0)));
    assert_eq!(get32(&g.image, teb + 0x68), Ok(995));
    assert_eq!(g.call("GetLastError", &[]), 123);
    assert_eq!(g.image.read64(out + 8), Ok(KEY));
    assert_eq!(g.image.read64(out + 16), Ok(ov));
    assert_eq!(get32(&g.image, out), Ok(0));
    g.image.teb = teb;
}

#[test]
fn alertable_batch_prefers_packets_only_on_the_same_port() {
    let mut g = Guest::new();
    let port = g.call(CREATE_PORT, &[u64::MAX, 0, 0, 1]);
    let out = g.image.base + 256;
    let n = out + 32;
    let tid = g.image.tid;
    let apc = [g.image.entry, u64::MAX - 1, 17];
    let get = [port, out, 1, n, 0, 1];
    assert_eq!(g.call("QueueUserAPC", &apc), 1);
    assert_eq!(g.call(POST, &[port, 33, KEY, 19]), 1);
    assert_eq!(g.call(GET_EX, &[port, out, 0, n, 0, 1]), 0);
    assert_eq!(g.call("GetLastError", &[]), 87);
    assert_eq!(g.call(GET_EX, &[port, out, 1, 0, 0, 1]), 0);
    assert_eq!(g.call("GetLastError", &[]), 998);
    assert!(!g.sys.sync.deliver_apcs);
    assert_eq!(g.call(GET_EX, &get), 0);
    assert!(std::mem::take(&mut g.sys.sync.deliver_apcs));
    assert_eq!(g.sys.pop_apc(tid), Some((apc[0], 17, None)));
    assert_eq!(g.call(GET_EX, &get), 1);
    assert_eq!(g.image.read64(out + 8), Ok(19));

    assert_eq!(g.call("QueueUserAPC", &apc), 1);
    assert_eq!(g.call(POST, &[port, 44, KEY, 20]), 1);
    assert_eq!(g.call(GET_EX, &get), 1);
    assert_eq!(g.image.read64(out + 8), Ok(20));
    assert!(!g.sys.sync.deliver_apcs);
    assert_eq!(g.call("CloseHandle", &[port]), 1);
    assert_eq!(g.call(CREATE_PORT, &[u64::MAX, 0, 0, 1]), port);
    assert_eq!(g.call(POST, &[port, 55, KEY, 21]), 1);
    assert_eq!(g.call(GET_EX, &get), 0);
    assert!(std::mem::take(&mut g.sys.sync.deliver_apcs));
    assert_eq!(g.sys.pop_apc(tid), Some((apc[0], 17, None)));
    assert_eq!(g.call(GET_EX, &get), 1);
    assert_eq!(g.image.read64(out + 8), Ok(21));
}

#[test]
fn alertable_batch_releases_its_waiter_without_stealing_an_assigned_packet() {
    let mut g = Guest::new();
    let port = g.call(CREATE_PORT, &[u64::MAX, 0, 0, 1]);
    let out = g.image.base + 256;
    let n = out + 32;
    let tid = g.image.tid;
    let apc = [g.image.entry, u64::MAX - 1, 18];
    for assigned in [false, true] {
        g.call(GET_EX, &[port, out, 1, n, u32::MAX as u64, 1]);
        let wait = g.sys.sync.pending.take().unwrap();
        assert!(wait.alertable);
        assert_eq!(wait.completion_removed(), Some(n));
        assert_eq!(g.sys.poll_wait(&mut g.image, tid, &wait), Ok(None));
        if assigned {
            assert_eq!(g.call(POST, &[port, 47, KEY, 88]), 1);
        }
        assert_eq!(g.call("QueueUserAPC", &apc), 1);
        let result = if assigned {
            1
        } else {
            sync::WAIT_IO_COMPLETION
        };
        assert_eq!(g.sys.poll_wait(&mut g.image, tid, &wait), Ok(Some(result)));
        drop(wait);
        assert_eq!(g.sys.pop_apc(tid), Some((apc[0], 18, None)));
        if !assigned {
            assert_eq!(g.call(POST, &[port, 47, KEY, 88]), 1);
            assert_eq!(g.call(GET_EX, &[port, out, 1, n, 0, 1]), 1);
        }
        assert_eq!(get32(&g.image, n), Ok(1));
        assert_eq!(g.image.read64(out + 8), Ok(88));
        empty(&mut g, port);
    }
}

#[test]
fn a_wait_on_a_port_lasts_until_a_packet_and_takes_none() {
    let mut g = Guest::new();
    let port = g.call(CREATE_PORT, &[u64::MAX, 0, 0, 1]);
    let event = g.call("CreateEventW", &[0, 1, 0, 0]);
    let list = g.image.base + 256;
    g.image.put64(list, event).unwrap();
    g.image.put64(list + 8, port).unwrap();
    let group = [2, list, 0, 0];
    assert_eq!(g.call("WaitForMultipleObjects", &group), 258);
    assert_eq!(g.call("WaitForSingleObject", &[port, 0]), 258);
    g.call("WaitForMultipleObjects", &[2, list, 0, 5000]);
    let wait = g.sys.sync.pending.take().unwrap();
    assert_eq!(g.sys.poll_wait(&mut g.image, 1, &wait), Ok(None));
    g.sys.sync.wake = false;
    assert_eq!(g.call(POST, &[port, 1, 2, 3]), 1);
    assert!(std::mem::take(&mut g.sys.sync.wake));
    assert_eq!(g.sys.poll_wait(&mut g.image, 1, &wait), Ok(Some(1)));
    drop(wait);
    // Nothing waits any more, and the packet stays queued.
    assert_eq!(g.call(POST, &[port, 4, 5, 6]), 1);
    assert!(!g.sys.sync.wake);
    assert_eq!(g.call("WaitForMultipleObjects", &group), 1);
    let n = g.image.base + 480;
    for left in [1, 258] {
        assert_eq!(g.call(GET, &[port, n, n + 8, n + 16, 0]), 1);
        assert_eq!(g.call("WaitForMultipleObjects", &group), left);
    }
    // A port is no event, and closing it ends its life as a waitable handle.
    assert_eq!(g.call("SetEvent", &[port]), 0);
    assert_eq!(g.call("GetLastError", &[]), 6);
    assert_eq!(g.call("CloseHandle", &[port]), 1);
    assert_eq!(g.call("WaitForSingleObject", &[port, 0]), u32::MAX.into());
    assert_eq!(g.call("GetLastError", &[]), 6);
    let next = g.call(CREATE_PORT, &[u64::MAX, 0, 0, 1]);
    assert_eq!((next, g.call("WaitForSingleObject", &[next, 0])), (port, 258));
}

#[test]
fn narrow_overlapped_keeps_its_address_and_the_neighboring_word() {
    let mut g = Guest::new();
    let (owner, file) = lock_handles(&mut g, true);
    let port = g.call(CREATE_PORT, &[file, 0, KEY, 1]);
    let event = g.call("CreateEventW", &[0, 0, 1, 0]);
    let ov = g.image.base + 256;
    let out = ov + 64;
    g.image.put64(ov + 8, (1 << 32) + 2).unwrap();
    g.image.put32(ov + 16, event as u32).unwrap();
    g.image.put32(ov + 20, 0x12345678).unwrap();
    crate::wow::narrow(|| {
        assert_eq!(g.call("LockFile", &[owner, 2, 1, 1, 0]), 1);
        for cancel in [true, false] {
            assert_eq!(g.call("LockFileEx", &[file, 2, 0, 1, 0, ov]), 0);
            assert_eq!(g.image.read32(ov), Ok(PENDING as u32));
            assert_eq!(g.call("WaitForSingleObject", &[event, 0]), 258);
            if cancel {
                assert_eq!(g.call("CancelIoEx", &[file, ov]), 1);
            } else {
                assert_eq!(g.call("UnlockFile", &[owner, 2, 1, 1, 0]), 1);
            }
            let ok = u64::from(!cancel);
            assert_eq!(g.call("WaitForSingleObject", &[event, 0]), 0);
            assert_eq!(g.call(GET, &[port, out, out + 8, out + 16, 0]), ok);
            assert_eq!(g.image.read64(out + 16), Ok(ov));
            assert_eq!(g.call("GetOverlappedResult", &[file, ov, out, 0]), ok);
            assert_eq!(
                g.image.read32(ov),
                Ok(if cancel { CANCELLED as u32 } else { 0 })
            );
            assert_eq!(g.image.read32(ov + 4), Ok(0));
            assert_eq!(g.image.read64(ov + 8), Ok((1 << 32) + 2));
            assert_eq!(g.image.read32(ov + 16), Ok(event as u32));
            assert_eq!(g.image.read32(ov + 20), Ok(0x12345678));
        }
        assert_eq!(g.call("UnlockFileEx", &[file, 0, 1, 0, ov]), 1);
    });
}
