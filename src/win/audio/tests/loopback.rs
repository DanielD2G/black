use super::*;
use ring::Ring;
use std::{mem::MaybeUninit, sync::Arc};

const LOOPBACK: u64 = 0x20000;
const EVENT: u64 = 0x40000;
const EMPTY: u64 = 0x08890001;
const ORDER: u64 = 0x88890007;

fn endpoint() -> Endpoint {
    Endpoint::new(42, 48000, 2, "memory").unwrap()
}

impl Guest {
    fn client(&mut self) -> u64 {
        assert_eq!(
            self.sys
                .audio_object(&mut self.image, Kind::Client, Some(endpoint()), self.out),
            Ok(0)
        );
        self.ptr(self.out)
    }

    fn service(&mut self, client: u64, id: Guid) -> u64 {
        let iid = self.write(32, id);
        assert_eq!(self.slot(client, 14, &[iid, self.out]), 0);
        self.ptr(self.out)
    }

    fn loopback(&mut self, flags: u64) -> (u64, u64) {
        let client = self.client();
        assert_eq!(self.slot(client, 8, &[self.out]), 0);
        let mix = self.ptr(self.out);
        assert_eq!(
            self.slot(client, 3, &[0, LOOPBACK | flags, 0, 0, mix, 0]),
            0
        );
        self.call("CoTaskMemFree", &[mix]);
        (client, self.service(client, CAPTURE))
    }

    fn source(&mut self, client: u64, r: &Arc<Ring>) {
        self.sys
            .audio
            .captures
            .clients
            .get_mut(&client)
            .unwrap()
            .attach(endpoint(), r);
    }

    fn buffer(&mut self, capture: u64) -> u64 {
        let p = self.out;
        self.slot(capture, 3, &[p, p + 8, p + 16, p + 24, p + 32])
    }

    fn next(&mut self, capture: u64) -> usize {
        let p = self.out + 40;
        assert_eq!(self.slot(capture, 5, &[p]), 0);
        self.ptr(p) as u32 as usize
    }

    fn padding(&mut self, client: u64) -> usize {
        let p = self.out + 48;
        assert_eq!(self.slot(client, 6, &[p]), 0);
        self.ptr(p) as u32 as usize
    }
}

fn render(r: &Ring, frames: usize) -> Vec<u32> {
    let mut out = vec![MaybeUninit::new(0.0); frames * r.channels];
    r.fill(&mut out);
    out.into_iter()
        .map(|v| unsafe { v.assume_init() }.to_bits())
        .collect()
}

#[test]
fn services_validation_and_lifetime() {
    let mut g = Guest::new();
    let c = g.client();
    let out = g.out;
    let iid = g.write(32, CAPTURE);
    assert_eq!(g.slot(c, 14, &[iid, out]), NOT_INITIALIZED);
    assert_eq!(g.ptr(out), 0);
    assert_eq!(g.slot(c, 9, &[0, 0]), POINTER);
    assert_eq!(g.slot(c, 9, &[out, 0]), 0);
    assert_eq!(g.ptr(out), 100000);
    assert_eq!(g.slot(c, 8, &[out]), 0);
    let mix = g.ptr(out);
    assert_eq!(g.slot(c, 3, &[1, LOOPBACK, 0, 0, mix, 0]), 0x8889000e);
    assert_eq!(g.slot(c, 3, &[0, LOOPBACK | 1, 0, 0, mix, 0]), 0x88890021);
    assert_eq!(g.slot(c, 3, &[0, LOOPBACK, 0, 0, 0, 0]), POINTER);
    assert_eq!(g.slot(c, 3, &[0, LOOPBACK, 0, 0, mix, 0]), 0);
    assert_eq!(g.slot(c, 3, &[0, 0, 0, 0, mix, 0]), 0x88890002);
    assert_eq!(g.slot(c, 4, &[out]), 0);
    assert_eq!(g.ptr(out) as u32, 1440);
    g.call("CoTaskMemFree", &[mix]);
    let iid = g.write(32, RENDER);
    assert_eq!(g.slot(c, 14, &[iid, out]), 0x88890003);
    assert_eq!(g.ptr(out), 0);
    let iid = g.write(32, DEVICE);
    assert_eq!(g.slot(c, 14, &[iid, out]), NO_INTERFACE);
    let cap = g.service(c, CAPTURE);
    assert_eq!(g.service(c, CAPTURE), cap);
    let iid = g.write(32, UNKNOWN);
    assert_eq!(g.slot(cap, 0, &[iid, out]), 0);
    assert_eq!(g.ptr(out), cap);
    assert_eq!(g.slot(cap, 2, &[]), 2);
    assert_eq!(g.slot(cap, 2, &[]), 1);
    let clock = g.service(c, CLOCK);
    assert_eq!(g.slot(clock, 3, &[out]), 0);
    assert_eq!(g.ptr(out), 48000 * 8);
    assert_eq!(g.slot(clock, 5, &[out]), 0);
    assert_eq!(g.ptr(out) as u32, 1);
    assert_eq!(g.slot(c, 13, &[0]), 0x88890011);
    assert_eq!(g.slot(c, 10, &[]), 0);
    assert_eq!(g.slot(c, 10, &[]), 0x88890005);
    assert_eq!(g.slot(c, 2, &[]), 2);
    assert_eq!(g.next(cap), 0);
    assert_eq!(g.slot(clock, 2, &[]), 0);
    assert_eq!(g.slot(cap, 2, &[]), 0);
    assert!(g.sys.audio.objects.is_empty());
    assert!(g.sys.audio.captures.clients.is_empty());
    assert_eq!(g.sys.audio.captures.active, 0);
    assert_eq!(g.sys.audio.active, 0);
}

#[test]
fn only_consumed_pcm_is_visible_and_releases_are_transactional() {
    let mut g = Guest::new();
    let (c, cap) = g.loopback(0);
    let clock = g.service(c, CLOCK);
    let p = g.out;
    let r = Arc::new(Ring::new(8, 2, 48000));
    r.push(None, 6);
    render(&r, 6);
    assert_eq!(g.slot(c, 10, &[]), 0);
    g.source(c, &r);
    let samples = [
        0x80000000u32,
        0x7fc01234,
        0x3f000000,
        0x81000000,
        1,
        2,
        3,
        4,
    ];
    let bytes = samples.map(u32::to_le_bytes);
    r.push(Some(bytes.as_flattened()), 4);
    for offset in [0, 8, 16, 24, 32] {
        g.image.put64(p + offset, u64::MAX).unwrap();
    }
    assert_eq!(g.next(cap), 0);
    assert_eq!(g.slot(cap, 5, &[0]), POINTER);
    assert_eq!(g.slot(cap, 3, &[p, p + 8, 0, 0, 0]), POINTER);
    assert_eq!(g.ptr(p), 0);
    assert_eq!(g.ptr(p + 8), u64::MAX);
    assert_eq!(g.buffer(cap), EMPTY);
    assert_eq!(g.ptr(p + 8) as u32, 0);
    for offset in [16, 24, 32] {
        assert_eq!(g.ptr(p + offset), u64::MAX);
    }
    assert_eq!(render(&r, 3), samples[..6]);
    assert_eq!(g.next(cap), 3);
    assert_eq!(g.slot(cap, 4, &[3]), ORDER);
    assert_eq!(g.slot(cap, 3, &[p, p + 8, p + 16, u64::MAX, 0]), POINTER);
    assert_eq!(g.buffer(cap), 0);
    let data = g.ptr(p);
    let at = g.image.offset(data, 24).unwrap();
    assert_eq!(&g.image.mem[at..at + 24], &bytes.as_flattened()[..24]);
    let first = [8, 16, 24, 32].map(|offset| g.ptr(p + offset));
    assert_eq!(first[0] as u32, 3);
    assert_eq!(first[1] as u32, 1);
    assert_eq!(first[2], 0);
    assert!(first[3] <= g.sys.counter() / 100);
    assert_eq!(g.buffer(cap), ORDER);
    assert_eq!(g.ptr(p), 0);
    assert_eq!(g.next(cap), 3);
    assert_eq!(render(&r, 4), [3, 4, 0, 0, 0, 0, 0, 0]);
    assert_eq!(g.padding(c), 4);
    assert_eq!(g.slot(cap, 4, &[0]), 0);
    assert_eq!(g.slot(cap, 4, &[0]), 0);
    assert_eq!(g.slot(cap, 4, &[3]), ORDER);
    assert_eq!(g.buffer(cap), 0);
    assert_eq!(g.ptr(p), data);
    assert_eq!([8, 16, 24, 32].map(|offset| g.ptr(p + offset)), first);
    assert_eq!(g.slot(cap, 4, &[2]), 0x88890009);
    assert_eq!(g.slot(cap, 4, &[3]), 0);
    assert_eq!(g.slot(cap, 4, &[0]), 0);
    assert_eq!(g.next(cap), 1);
    assert_eq!(g.slot(c, 12, &[]), 0x88890005);
    assert_eq!(g.slot(c, 11, &[]), 0);
    assert_eq!(g.slot(c, 11, &[]), 1);
    assert_eq!(g.buffer(cap), 0);
    assert_eq!(g.ptr(p + 24), 3);
    assert_eq!(g.ptr(p + 16) as u32, 0);
    assert!(g.ptr(p + 32) >= first[3]);
    assert_eq!(g.slot(c, 12, &[]), 0x8889000b);
    assert_eq!(g.slot(cap, 4, &[1]), 0);
    assert_eq!(g.slot(clock, 4, &[p, p + 8]), 0);
    assert_eq!(g.ptr(p), 4 * 8);
    assert!(g.ptr(p + 8) <= g.sys.counter() / 100);
    assert_eq!(g.slot(c, 12, &[]), 0);
    assert_eq!(g.buffer(cap), EMPTY);
}

#[test]
fn overflow_keeps_the_held_packet_and_marks_the_next_gap() {
    let mut g = Guest::new();
    let (c, cap) = g.loopback(0);
    let p = g.out;
    let r = Arc::new(Ring::new(2048, 2, 48000));
    assert_eq!(g.slot(c, 10, &[]), 0);
    g.source(c, &r);
    let pcm = (1..=4096u32).map(u32::to_le_bytes).collect::<Vec<_>>();
    r.push(Some(pcm.as_flattened()), 2048);
    render(&r, 480);
    assert_eq!(g.buffer(cap), 0);
    let data = g.ptr(p);
    render(&r, 1568);
    g.sys.audio.captures.before_write();
    r.push(None, 2048);
    assert_eq!(g.padding(c), 1440);
    assert_eq!(g.ptr(data), 1 | (2 << 32));
    assert_eq!(g.slot(cap, 4, &[480]), 0);
    for (i, pos) in [1088, 1568].into_iter().enumerate() {
        assert_eq!(g.buffer(cap), 0);
        assert_eq!(g.ptr(p + 24), pos);
        assert_eq!(g.ptr(p + 16) as u32, u32::from(i == 0));
        assert_eq!(g.ptr(data) as u32, (pos * 2 + 1) as u32);
        assert_eq!(g.slot(cap, 4, &[480]), 0);
    }
    assert_eq!(g.buffer(cap), EMPTY);
    render(&r, 63);
    assert_eq!(g.slot(cap, 3, &[p, p + 8, p + 16, 0, 0]), 0);
    assert_eq!(g.ptr(p + 16) as u32, 2);
    assert_eq!(g.ptr(data), 0);
    assert_eq!(g.slot(cap, 4, &[63]), 0);
    g.sys.audio.captures.detach(&r);
    r.reset();
    assert_eq!(g.buffer(cap), EMPTY);
}

#[test]
fn event_tracks_rendered_mix_and_ignores_unrelated_endpoints() {
    let mut g = Guest::new();
    let (c, cap) = g.loopback(EVENT);
    let event = g.invoke("kernel32.dll", "CreateEventA", &[0, 0, 0, 0]);
    assert_eq!(g.slot(c, 10, &[]), 0x88890014);
    assert_eq!(g.slot(c, 13, &[event]), 0);
    assert_eq!(g.slot(c, 10, &[]), 0);
    let a = Arc::new(Ring::new(8, 2, 48000));
    let b = Arc::new(Ring::new(8, 2, 48000));
    let other = Arc::new(Ring::new(8, 2, 48000));
    g.source(c, &a);
    g.source(c, &b);
    g.sys.audio.captures.clients.get_mut(&c).unwrap().attach(
        Endpoint {
            id: 9,
            ..endpoint()
        },
        &other,
    );
    other.push(None, 8);
    render(&other, 8);
    render(&a, 8);
    render(&b, 8);
    assert_eq!(
        g.invoke("kernel32.dll", "WaitForSingleObject", &[event, 0]),
        258
    );
    let x = [0.5f32, -0.25, 0.75, -0.5].map(f32::to_le_bytes);
    let y = [-0.25f32, 0.0].map(f32::to_le_bytes);
    a.push(Some(x.as_flattened()), 2);
    b.push(Some(y.as_flattened()), 1);
    render(&a, 2);
    assert_eq!(g.next(cap), 0);
    render(&b, 1);
    assert_eq!(
        g.invoke("kernel32.dll", "WaitForSingleObject", &[event, 0]),
        0
    );
    assert_eq!(
        g.invoke("kernel32.dll", "WaitForSingleObject", &[event, 0]),
        258
    );
    assert_eq!(g.next(cap), 2);
    assert_eq!(g.buffer(cap), 0);
    let at = g.image.offset(g.ptr(g.out), 16).unwrap();
    let mixed = [0.25f32, -0.25, 0.75, -0.5].map(f32::to_le_bytes);
    assert_eq!(&g.image.mem[at..at + 16], mixed.as_flattened());
    assert_eq!(g.slot(cap, 4, &[2]), 0);
    assert_eq!(g.slot(c, 11, &[]), 0);
    assert_eq!(Arc::strong_count(&a), 1);
}

#[test]
fn independent_readers_stop_restart_reset_and_device_loss() {
    let mut g = Guest::new();
    let (a, first) = g.loopback(0);
    let (b, second) = g.loopback(EVENT);
    let clock = g.service(b, CLOCK);
    let event = g.invoke("kernel32.dll", "CreateEventA", &[0, 0, 0, 0]);
    assert_eq!(g.slot(b, 13, &[event]), 0);
    let r = Arc::new(Ring::new(8, 2, 48000));
    for c in [a, b] {
        assert_eq!(g.slot(c, 10, &[]), 0);
        g.source(c, &r);
    }
    r.push(None, 8);
    render(&r, 3);
    assert_eq!(g.slot(a, 11, &[]), 0);
    render(&r, 2);
    assert_eq!(g.next(first), 3);
    assert_eq!(g.next(second), 5);
    assert_eq!(g.slot(a, 12, &[]), 0);
    assert_eq!(g.next(first), 0);
    assert_eq!(g.slot(a, 10, &[]), 0);
    g.source(a, &r);
    render(&r, 3);
    assert_eq!(g.next(first), 3);
    assert_eq!(g.next(second), 5);
    assert_eq!(g.padding(b), 8);
    assert_eq!(g.buffer(second), 0);
    assert_eq!(g.slot(second, 4, &[5]), 0);
    assert_eq!(g.next(second), 3);
    r.lost.store(true, std::sync::atomic::Ordering::Release);
    assert_eq!(
        g.invoke("kernel32.dll", "WaitForSingleObject", &[event, 0]),
        0
    );
    assert_eq!(g.slot(clock, 4, &[g.out, 0]), stream::LOST);
    assert_eq!(g.buffer(first), stream::LOST);
    assert_eq!(g.ptr(g.out), 0);
    assert_eq!(g.slot(second, 5, &[g.out]), stream::LOST);
    assert_eq!(g.slot(b, 6, &[g.out]), stream::LOST);
    for id in [first, second, clock, a, b] {
        g.slot(id, 2, &[]);
    }
    assert_eq!(Arc::strong_count(&r), 1);
    assert_eq!(g.sys.audio.active, 0);
}

#[test]
fn mono_clock_and_packet_boundaries_follow_mix_format() {
    let mut g = Guest::new();
    let ep = Endpoint::new(99, 44100, 1, "mono").unwrap();
    let p = g.out;
    assert_eq!(
        g.sys.audio_object(&mut g.image, Kind::Client, Some(ep), p),
        Ok(0)
    );
    let c = g.ptr(p);
    assert_eq!(g.slot(c, 8, &[p]), 0);
    let mix = g.ptr(p);
    assert_eq!(g.slot(c, 3, &[0, LOOPBACK, 0, 0, mix, 0]), 0);
    g.call("CoTaskMemFree", &[mix]);
    let cap = g.service(c, CAPTURE);
    let clock = g.service(c, CLOCK);
    assert_eq!(g.slot(clock, 3, &[p]), 0);
    assert_eq!(g.ptr(p), 44100 * 4);
    let r = Arc::new(Ring::new(1024, 1, ep.rate));
    assert_eq!(g.slot(c, 10, &[]), 0);
    g.sys
        .audio
        .captures
        .clients
        .get_mut(&c)
        .unwrap()
        .attach(ep, &r);
    let pcm = (1..=900u32).map(u32::to_le_bytes).collect::<Vec<_>>();
    r.push(Some(pcm.as_flattened()), 900);
    render(&r, 900);
    assert_eq!(g.slot(clock, 4, &[p, 0]), 0);
    assert_eq!(g.ptr(p), 3600);
    for (index, count) in [(0, 441), (441, 441), (882, 18)] {
        assert_eq!(g.next(cap), count);
        assert_eq!(g.buffer(cap), 0);
        assert_eq!(g.ptr(p + 24), index as u64);
        let at = g.image.offset(g.ptr(p), count * 4).unwrap();
        assert_eq!(
            &g.image.mem[at..at + 4 * count],
            pcm[index..index + count].as_flattened()
        );
        assert_eq!(g.slot(cap, 4, &[count as u64]), 0);
    }
    assert_eq!(g.next(cap), 0);
}
