use super::{
    commands::{Command, submit_command},
    *,
};

fn fixture() -> (Image, Cpu, u64) {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let base = img.stack - 4096;
    output(&mut img, base, 2048).unwrap().fill(0);
    let mut cpu = Cpu::default();
    cpu.gpr[4] = base + 1024;
    (img, cpu, base)
}

fn set(img: &mut Image, ptr: u64, v: u32) {
    put(output(img, ptr, 4).unwrap(), 0, v);
}

#[test]
fn lookup_returns_only_guest_trampolines_in_scope() {
    let (mut img, mut cpu, p) = fixture();
    let mut sys = System::new(&img);
    cpu.gpr[2] = p;
    for (symbol, found) in [
        ("vkCreateInstance", true),
        ("vkGetInstanceProcAddr", true),
        ("vkGetDeviceProcAddr", false),
        ("vkDestroyInstance", false),
        ("vkQueueSubmit", false),
        ("vkCreateWin32SurfaceKHR", false),
        ("vkCreateShaderModule", false),
        ("vkcreateinstance", false),
    ] {
        let slot = output(&mut img, p, symbol.len() + 1).unwrap();
        slot[..symbol.len()].copy_from_slice(symbol.as_bytes());
        slot[symbol.len()] = 0;
        let addr = sys.vkguest_call("vkGetInstanceProcAddr", &cpu, &mut img);
        assert_eq!(addr != 0, found, "{symbol}");
        if found {
            assert_eq!(
                sys.functions[&addr].as_ref(),
                format!("vulkan-1.dll!{symbol}")
            );
        }
        assert_eq!(sys.vkguest_call("vkGetDeviceProcAddr", &cpu, &mut img), 0);
    }
    output(&mut img, p, 256).unwrap().fill(b'X');
    assert!(name(&img, p).is_err());
    for invalid in [0, u64::MAX] {
        cpu.gpr[2] = invalid;
        assert_eq!(sys.vkguest_call("vkGetInstanceProcAddr", &cpu, &mut img), 0);
    }
    assert!(exports("vkCmdDraw"));
    assert!(exports("vkCreateSwapchainKHR"));
    assert!(!exports("vkUnknownKHR"));
}

#[test]
fn loader_validates_count_and_never_writes_past_it() {
    let (mut img, mut cpu, p) = fixture();
    let mut sys = System::new(&img);
    img.put64(p, u64::MAX).unwrap();
    cpu.gpr[1] = p;
    assert_eq!(
        sys.vkguest_call("vkEnumerateInstanceVersion", &cpu, &mut img),
        0
    );
    assert_eq!(img.read64(p).unwrap(), 0xffff_ffff_0040_0000);
    assert_eq!(
        sys.vkguest_call("vkEnumerateInstanceLayerProperties", &cpu, &mut img),
        0
    );
    assert_eq!(img.read64(p).unwrap(), 0xffff_ffff_0000_0000);
    let op = "vkEnumerateInstanceExtensionProperties";
    cpu.gpr[2] = u64::MAX;
    assert_eq!(sys.vkguest_call(op, &cpu, &mut img) as i32, LAYER);
    cpu.gpr[1] = 0;
    assert_eq!(sys.vkguest_call(op, &cpu, &mut img) as i32, INVALID);
    cpu.gpr[2] = p;
    assert_eq!(sys.vkguest_call(op, &cpu, &mut img), 0);
}

#[test]
fn unsupported_creation_inputs_never_reach_the_driver() {
    let (mut img, mut cpu, p) = fixture();
    let mut sys = System::new(&img);
    cpu.gpr[1] = p;
    cpu.gpr[8] = p + 512;
    img.put64(p + 512, 0xdeadbeef).unwrap();
    let call =
        |sys: &mut System, img: &mut Image| sys.vkguest_call("vkCreateInstance", &cpu, img) as i32;
    assert_eq!(call(&mut sys, &mut img), INVALID);
    set(&mut img, p, 1);
    for (off, err) in [(8, EXTENSION), (16, FEATURE), (32, LAYER), (48, EXTENSION)] {
        set(&mut img, p + off, 1);
        assert_eq!(call(&mut sys, &mut img), err);
        set(&mut img, p + off, 0);
    }
    img.put64(p + 24, p + 64).unwrap();
    img.put64(p + 80, u64::MAX).unwrap();
    assert_eq!(call(&mut sys, &mut img), INVALID);
    img.put64(p + 80, 0).unwrap();
    set(&mut img, p + 108, API_1_0 | (1 << 12));
    assert_eq!(call(&mut sys, &mut img), INCOMPATIBLE);
    set(&mut img, p + 108, API_1_0);
    assert_eq!(instance_info(&img, p, 1), Err(FEATURE));
    assert_eq!(instance_info(&img, p, 0), Ok(()));
    assert_eq!(img.read64(p + 512).unwrap(), 0xdeadbeef);
    cpu.gpr[8] = img.base + img.main_len as u64 - 4;
    assert_eq!(
        sys.vkguest_call("vkCreateInstance", &cpu, &mut img) as i32,
        INVALID
    );
}

#[cfg(not(any(target_os = "android", black_mac_vulkan)))]
#[test]
fn no_driver_never_fabricates_an_instance() {
    let (mut img, mut cpu, p) = fixture();
    let mut sys = System::new(&img);
    set(&mut img, p, 1);
    cpu.gpr[1] = p;
    cpu.gpr[8] = p + 64;
    assert_eq!(
        sys.vkguest_call("vkCreateInstance", &cpu, &mut img) as i32,
        INCOMPATIBLE
    );
    assert_eq!(img.read64(p + 64).unwrap(), 0);
    assert!(!exports("vkEnumeratePhysicalDevices"));
    assert!(!exports("vkGetDeviceProcAddr"));
}

#[test]
fn device_checks_nested_structs_priorities_and_all_feature_bits() {
    let (mut img, _, p) = fixture();
    set(&mut img, p, 3);
    set(&mut img, p + 20, 1);
    img.put64(p + 24, p + 80).unwrap();
    img.put64(p + 64, p + 160).unwrap();
    set(&mut img, p + 80, 2);
    set(&mut img, p + 104, 1);
    img.put64(p + 112, p + 128).unwrap();
    for value in [f32::NAN, f32::INFINITY, -0.1, 1.001] {
        set(&mut img, p + 128, value.to_bits());
        assert_eq!(device_info(&img, p, 0), Err(INVALID));
    }
    set(&mut img, p + 128, 0.5f32.to_bits());
    assert_eq!(device_info(&img, p, 0), Ok(0.5));
    set(&mut img, p + 160 + 216, 1);
    assert_eq!(device_info(&img, p, 0), Err(FEATURE));
    img.put64(p + 64, 0).unwrap();
    img.put64(p + 112, u64::MAX).unwrap();
    assert_eq!(device_info(&img, p, 0), Err(INVALID));
}

#[test]
fn command_snapshots_regions_checks_ranges_and_expires_once() {
    let (mut img, mut cpu, p) = fixture();
    let mut cmd = Command::new(12);
    assert_eq!(cmd.pool, 12);
    set(&mut img, p, 42);
    set(&mut img, p + 16, 1);
    cpu.gpr[2] = 1;
    cpu.gpr[8] = 2;
    cpu.gpr[9] = 1;
    img.put64(cpu.gpr[4] + 40, p + 64).unwrap();
    img.put64(p + 80, 64).unwrap();
    cmd.begin(&img, p, false).unwrap();
    cmd.record(&img, &cpu, Ok((64, 64))).unwrap();
    img.put64(p + 80, u64::MAX).unwrap();
    cmd.end().unwrap();
    let copy = cmd.executable().unwrap()[0];
    assert_eq!((copy.src, copy.dst, copy.region), (1, 2, [0, 0, 64]));
    cmd.submitted();
    assert!(cmd.executable().is_err());
    assert_eq!(cmd.begin(&img, p, false), Err(INVALID));
    for (offset, len) in [(1, u64::MAX), (0, 0), (63, 2), (u64::MAX, 4)] {
        cmd.begin(&img, p, true).unwrap();
        img.put64(p + 64, offset).unwrap();
        img.put64(p + 80, len).unwrap();
        assert_eq!(cmd.record(&img, &cpu, Ok((64, 64))), Err(INVALID));
        assert_eq!(cmd.end(), Err(INVALID));
    }
    cmd.reset();
    cmd.begin(&img, p, false).unwrap();
    cpu.gpr[4] = u64::MAX;
    assert_eq!(cmd.record(&img, &cpu, Ok((64, 64))), Err(INVALID));
    assert!(cmd.executable().is_err());
}

#[test]
fn submit_rejects_semaphores_fences_and_invalid_command_arrays() {
    let (mut img, _, p) = fixture();
    set(&mut img, p, 4);
    set(&mut img, p + 40, 1);
    img.put64(p + 48, u64::MAX).unwrap();
    assert_eq!(submit_command(&img, 1, p, 0), Err(INVALID));
    img.put64(p + 48, p + 128).unwrap();
    img.put64(p + 128, 11).unwrap();
    assert_eq!(submit_command(&img, 1, p, 0), Ok(11));
    assert_eq!(submit_command(&img, u32::MAX, p, 0), Err(FEATURE));
    assert_eq!(submit_command(&img, 1, p, 1), Err(FEATURE));
    set(&mut img, p + 56, 1);
    assert_eq!(submit_command(&img, 1, p, 0), Err(FEATURE));
}

#[cfg(black_mac_vulkan)]
#[test]
fn native_devices_isolate_bindings_and_retire_descendants() {
    let (mut img, mut cpu, p) = fixture();
    let mut sys = System::new(&img);
    let out = p + 384;
    let mut call = |img: &mut Image, op: &str, args: [u64; 4]| {
        [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]] = args;
        sys.vkguest_call(op, &cpu, img) as i32
    };
    set(&mut img, p, 1);
    assert_eq!(call(&mut img, "vkCreateInstance", [p, 0, out, 0]), 0);
    let instance = img.read64(out).unwrap();
    set(&mut img, p + 512, 1);
    let rc = call(
        &mut img,
        "vkEnumeratePhysicalDevices",
        [instance, p + 512, out, 0],
    );
    assert!(matches!(rc, 0 | 5));
    assert_eq!(word(read(&img, p + 512, 4).unwrap(), 0), 1);
    let adapter = img.read64(out).unwrap();
    set(&mut img, p, 3);
    set(&mut img, p + 20, 1);
    img.put64(p + 24, p + 80).unwrap();
    set(&mut img, p + 80, 2);
    set(&mut img, p + 104, 1);
    img.put64(p + 112, p + 128).unwrap();
    let mut devices = [0; 2];
    for id in &mut devices {
        assert_eq!(call(&mut img, "vkCreateDevice", [adapter, p, 0, out]), 0);
        *id = img.read64(out).unwrap();
    }
    let [a, b] = devices;
    assert_ne!(a, b);
    set(&mut img, p + 160, 12);
    img.put64(p + 184, 4096).unwrap();
    set(&mut img, p + 192, 3);
    assert_eq!(call(&mut img, "vkCreateBuffer", [a, p + 160, 0, out]), 0);
    let buffer = img.read64(out).unwrap();
    assert_eq!(
        call(
            &mut img,
            "vkGetBufferMemoryRequirements",
            [b, buffer, out, 0]
        ),
        INVALID
    );
    assert_eq!(
        call(
            &mut img,
            "vkGetBufferMemoryRequirements",
            [a, buffer, out, 0]
        ),
        0
    );
    let size = img.read64(out).unwrap();
    set(&mut img, p + 256, 5);
    img.put64(p + 272, size).unwrap();
    assert_eq!(call(&mut img, "vkAllocateMemory", [b, p + 256, 0, out]), 0);
    let memory = img.read64(out).unwrap();
    assert_eq!(
        call(&mut img, "vkBindBufferMemory", [a, buffer, memory, 0]),
        INVALID
    );
    assert_eq!(call(&mut img, "vkDestroyInstance", [instance, 0, 0, 0]), 0);
    for device in [a, b] {
        assert_eq!(
            call(&mut img, "vkDeviceWaitIdle", [device, 0, 0, 0]),
            INVALID
        );
    }
    assert_eq!(
        call(&mut img, "vkCreateDevice", [adapter, p, 0, out]),
        INVALID
    );
}

#[cfg(all(test, black_mac_vulkan))]
#[test]
fn concurrent_first_instances_keep_guest_extensions() {
    use std::sync::Barrier;
    let start = Barrier::new(4);
    std::thread::scope(|scope| {
        for _ in 0..3 {
            scope.spawn(|| {
                start.wait();
                super::super::dxgi::Catalog::default()
                    .adapter_index(0)
                    .unwrap();
            });
        }
        start.wait();
        super::backend::Instance::open().unwrap();
    });
}
