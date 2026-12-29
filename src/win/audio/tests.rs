use super::*;
mod loopback;

struct Guest {
    image: Image,
    sys: System,
    out: u64,
}

impl Guest {
    fn new() -> Self {
        let image = crate::tests::vm(&[0xc3]).image;
        let out = image.stack - 512;
        let sys = System::new(&image);
        Self { image, sys, out }
    }

    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        self.invoke("ole32.dll", name, args)
    }

    fn invoke(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = self.image.stack;
        for (reg, &arg) in [1, 2, 8, 9].into_iter().zip(args) {
            cpu.gpr[reg] = arg;
        }
        for (i, &v) in args.iter().skip(4).enumerate() {
            self.image
                .put64(self.image.stack + 40 + 8 * i as u64, v)
                .unwrap();
        }
        self.sys
            .call(
                &format!("{dll}!{name}"),
                &mut cpu,
                &mut self.image,
                false,
                b"",
            )
            .unwrap();
        cpu.gpr[0]
    }

    fn slot(&mut self, object: u64, index: u64, args: &[u64]) -> u64 {
        let vt = self.ptr(object);
        let method = self.ptr(vt + index * 8);
        let name = self.sys.functions[&method].clone();
        let args = [&[object][..], args].concat();
        self.call(name.split_once('!').unwrap().1, &args)
    }

    fn write(&mut self, offset: u64, id: Guid) -> u64 {
        let va = self.out + offset;
        let p = self.image.writable(va, 16).unwrap();
        self.image.mem[p..p + 16].copy_from_slice(&id);
        va
    }
    fn ptr(&self, p: u64) -> u64 {
        self.image.read64(p).unwrap()
    }
    fn create(&mut self, id: Guid) -> u64 {
        let cls = self.write(16, CLASS);
        let iid = self.write(32, id);
        self.call("CoCreateInstance", &[cls, 0, 23, iid, self.out])
    }
}

#[test]
fn class_apartment_and_identity() {
    let mut g = Guest::new();
    assert_eq!(g.create(ENUMERATOR), 0x800401f0);
    assert_eq!(g.call("CoInitializeEx", &[0, 2]), 0);
    assert_eq!(g.create(CLIENT), NO_INTERFACE);
    assert_eq!(g.ptr(g.out), 0);
    assert_eq!(g.create(UNKNOWN), 0);
    let enumerator = g.ptr(g.out);
    let iid = g.write(32, ENUMERATOR);
    assert_eq!(g.slot(enumerator, 0, &[iid, g.out]), 0);
    assert_eq!(g.ptr(g.out), enumerator);
    assert_eq!(g.slot(enumerator, 2, &[]), 1);
    assert_eq!(g.slot(enumerator, 4, &[1, 0, g.out]), NO_DEVICE);
    assert_eq!(g.ptr(g.out), 0);
    assert_eq!(g.slot(enumerator, 3, &[3, 1, g.out]), INVALID_ARG);
    assert_eq!(g.slot(enumerator, 3, &[1, 1, g.out]), 0);
    let capture = g.ptr(g.out);
    assert_eq!(g.slot(capture, 3, &[g.out]), 0);
    assert_eq!(g.ptr(g.out) as u32, 0);
    assert_eq!(g.slot(capture, 4, &[0, g.out]), INVALID_ARG);
    assert_eq!(g.slot(capture, 2, &[]), 0);
    assert_eq!(g.slot(enumerator, 6, &[0]), POINTER);
    let callback = g.out + 80;
    g.image.put64(callback, callback + 8).unwrap();
    assert_eq!(g.slot(enumerator, 6, &[callback]), 0);
    assert!(g.sys.audio.subscriptions.contains(&(enumerator, callback)));
    assert_eq!(g.slot(enumerator, 7, &[callback]), 0);
    assert_eq!(g.slot(enumerator, 7, &[callback]), NO_DEVICE);
    assert_eq!(g.slot(enumerator, 6, &[callback]), 0);
    assert_eq!(g.slot(enumerator, 2, &[]), 0);
    assert!(g.sys.audio.subscriptions.is_empty());
    assert!(g.sys.audio.objects.is_empty());
}

#[test]
fn device_format_is_available_before_activation_and_owned_by_the_caller() {
    let mut g = Guest::new();
    let ep = Endpoint::new(7, 48000, 2, "Test").unwrap();
    g.sys.audio.endpoint = Some(Some(ep));
    assert_eq!(g.call("CoInitializeEx", &[0, 0]), 0);
    assert_eq!(g.create(ENUMERATOR), 0);
    let enumerator = g.ptr(g.out);
    assert_eq!(g.slot(enumerator, 4, &[0, 0, g.out]), 0);
    let device = g.ptr(g.out);
    assert_eq!(g.slot(device, 4, &[0, g.out]), 0);
    let store = g.ptr(g.out);
    let prop = g.out + 96;
    let copy = g.out + 128;
    let keys = [
        (guid(0xf19f064d_082c_4e27_bc73_6882a1bb8e4c), 0u32),
        (guid(0xe4870e26_3cc5_4cd2_ba46_ca0a9a70ed04), 3u32),
    ];
    for (id, pid) in keys {
        let key = g.write(64, id);
        g.image.put64(key + 16, pid.into()).unwrap();
        assert_eq!(g.slot(store, 5, &[key, prop]), 0);
        assert_eq!(g.ptr(prop), 65);
        assert_eq!(g.ptr(prop + 8), 40);
        let blob = g.ptr(prop + 16);
        assert_eq!(g.call("PropVariantCopy", &[copy, prop]), 0);
        let owned = g.ptr(copy + 16);
        assert_ne!(blob, owned);
        assert_eq!(g.call("PropVariantClear", &[prop]), 0);
        assert!(!g.sys.allocations.contains_key(&blob));
        assert_eq!(g.ptr(prop), 0);
        assert_eq!(g.ptr(copy), 65);
        assert_eq!(g.ptr(copy + 8), 40);
        let at = g.image.offset(owned, 40).unwrap();
        assert_eq!(g.image.mem[at..at + 40], ep.format());
        assert_eq!(g.call("PropVariantClear", &[copy]), 0);
        assert!(!g.sys.allocations.contains_key(&owned));
        g.image.put64(key + 16, 0xffff).unwrap();
        assert_eq!(g.slot(store, 5, &[key, prop]), 0);
        assert_eq!(g.ptr(prop), 0);
    }
    assert_eq!(g.slot(store, 3, &[g.out]), 0);
    let count = g.ptr(g.out) as u32;
    let mut formats = 0;
    for i in 0..count {
        let key = g.out + 64;
        assert_eq!(g.slot(store, 4, &[i.into(), key]), 0);
        assert_eq!(g.slot(store, 5, &[key, prop]), 0);
        assert_ne!(g.ptr(prop), 0);
        formats += usize::from(g.ptr(prop) == 65);
        assert_eq!(g.call("PropVariantClear", &[prop]), 0);
    }
    assert_eq!(formats, 2);
    assert_eq!(g.slot(store, 4, &[count.into(), g.out]), INVALID_ARG);
}

#[test]
fn default_output_collection_properties_and_format() {
    let mut g = Guest::new();
    g.call("CoInitializeEx", &[0, 0]);
    assert_eq!(g.create(ENUMERATOR), 0);
    let enumerator = g.ptr(g.out);
    let found = g.sys.audio.objects[&enumerator].endpoint;
    assert_eq!(g.slot(enumerator, 3, &[0, 1, g.out]), 0);
    let list = g.ptr(g.out);
    assert_eq!(g.slot(list, 3, &[g.out]), 0);
    assert_eq!(g.ptr(g.out) as u32, u32::from(found.is_some()));
    let Some(ep) = found else {
        assert_eq!(g.slot(enumerator, 4, &[0, 0, g.out]), NO_DEVICE);
        return;
    };
    assert_eq!(g.slot(list, 4, &[0, g.out]), 0);
    let device = g.ptr(g.out);
    assert_eq!(g.slot(device, 5, &[g.out]), 0);
    let id = g.ptr(g.out);
    assert_eq!(string(&g.image, id, true).unwrap(), ep.key());
    assert_eq!(g.slot(enumerator, 5, &[id, g.out]), 0);
    let by_id = g.ptr(g.out);
    g.call("CoTaskMemFree", &[id]);
    let iid = g.write(32, ENDPOINT);
    assert_eq!(g.slot(device, 0, &[iid, g.out]), 0);
    let endpoint = g.ptr(g.out);
    assert_eq!(g.slot(endpoint, 3, &[g.out]), 0);
    assert_eq!(g.ptr(g.out) as u32, 0);
    let iid = g.write(32, UNKNOWN);
    assert_eq!(g.slot(endpoint, 0, &[iid, g.out]), 0);
    assert_eq!(g.ptr(g.out), device);
    assert_eq!(g.slot(endpoint, 2, &[]), 2);
    assert_eq!(g.slot(device, 2, &[]), 1);
    assert_eq!(g.slot(device, 4, &[0, g.out]), 0);
    let store = g.ptr(g.out);
    let key = g.out + 64;
    assert_eq!(g.slot(store, 4, &[0, key]), 0);
    let prop = g.out + 96;
    assert_eq!(g.slot(store, 5, &[key, prop]), 0);
    assert_eq!(g.ptr(prop), 31);
    let name = g.ptr(prop + 8);
    assert_eq!(string(&g.image, name, true).unwrap(), ep.name);
    assert_eq!(g.call("PropVariantClear", &[prop]), 0);
    assert_eq!(g.ptr(prop), 0);
    assert!(!g.sys.allocations.contains_key(&name));
    let iid = g.write(32, CLIENT);
    assert_eq!(g.slot(device, 3, &[iid, 23, 0, g.out]), 0);
    let client = g.ptr(g.out);
    assert_eq!(g.slot(client, 8, &[g.out]), 0);
    let mix = g.ptr(g.out);
    let at = g.image.offset(mix, 40).unwrap();
    let f = &g.image.mem[at..at + 40];
    assert_eq!(u16::from_le_bytes(f[..2].try_into().unwrap()), 0xfffe);
    assert_eq!(u32::from_le_bytes(f[4..8].try_into().unwrap()), ep.rate);
    assert_eq!(
        u16::from_le_bytes(f[12..14].try_into().unwrap()),
        4 * ep.channels
    );
    assert_eq!(u16::from_le_bytes(f[16..18].try_into().unwrap()), 22);
    assert_eq!(f[24], 3);
    g.call("CoTaskMemFree", &[mix]);
    assert_eq!(g.slot(client, 10, &[]), NOT_INITIALIZED);
    for obj in [client, store, device, by_id, list, enumerator] {
        assert_eq!(g.slot(obj, 2, &[]), 0);
    }
    assert!(g.sys.audio.objects.is_empty());
}

#[test]
fn unsupported_streams_do_not_open_audio() {
    let mut g = Guest::new();
    let ep = Endpoint::new(123, 48000, 2, "test").unwrap();
    g.sys
        .audio_object(&mut g.image, Kind::Client, Some(ep), g.out)
        .unwrap();
    let client = g.ptr(g.out);
    assert_eq!(g.slot(client, 8, &[g.out]), 0);
    let mix = g.ptr(g.out);
    assert_eq!(g.slot(client, 7, &[0, mix, g.out]), 0);
    assert_eq!(g.ptr(g.out), 0);
    assert_eq!(g.slot(client, 3, &[1, 0, 0, 0, mix, 0]), 0x8889000e);
    assert_eq!(g.slot(client, 3, &[0, 1, 0, 0, mix, 0]), 0x88890021);
    assert_eq!(g.slot(client, 3, &[0, 0, 0, 0, 0, 0]), POINTER);
    assert_eq!(g.slot(client, 3, &[0, 0, 0, 1, mix, 0]), INVALID_ARG);
    assert_eq!(g.slot(client, 3, &[0, 0, u64::MAX, 0, mix, 0]), INVALID_ARG);
    let at = g.image.writable(mix, 40).unwrap();
    g.image.mem[at + 24] = 1;
    assert_eq!(g.slot(client, 3, &[0, 0, 0, 0, mix, 0]), 0x88890008);
    assert_eq!(g.slot(client, 7, &[0, mix, g.out]), 1);
    let closest = g.ptr(g.out);
    assert_ne!(mix, closest);
    let i = g.image.offset(closest, 40).unwrap();
    assert_eq!(g.image.mem[i..i + 40], ep.format());
    g.call("CoTaskMemFree", &[closest]);
    g.call("CoTaskMemFree", &[mix]);
    assert_eq!(g.slot(client, 2, &[]), 0);
    assert!(g.sys.audio.streams.is_empty());
    assert_eq!(g.sys.audio.active, 0);
}

#[test]
fn callback_wakes_the_native_event_wait_without_a_dispatcher_tick() {
    use std::sync::Arc;
    let mut guest = Guest::new();
    let handle = guest.invoke("kernel32.dll", "CreateEventA", &[0, 0, 0, 0]);
    let ring = Arc::new(ring::Ring::new(1024, 2, 48000));
    assert!(ring.listen(guest.sys.sync.output_signal(handle).unwrap()));
    let mut state = crate::win::sync::NativeWait::default();
    state.prepare(&guest.sys, guest.image.tid);
    let mut cpu = Cpu::default();
    cpu.gpr[1] = handle;
    cpu.gpr[2] = 2000;
    std::thread::scope(|s| {
        let output = ring.clone();
        s.spawn(move || output.fill(&mut [std::mem::MaybeUninit::uninit(); 960]));
        assert_eq!(state.single(&cpu, false), Some(0));
    });
    cpu.gpr[2] = 0;
    assert_eq!(state.single(&cpu, false), Some(258));
    ring.disconnect();
}
