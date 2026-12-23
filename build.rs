#[path = "build/imports.rs"]
mod imports;
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

fn main() {
    imports::generate();
    println!("cargo:rerun-if-changed=native/vulkan.c");
    println!("cargo:rerun-if-changed=native/record12.h");
    println!("cargo:rerun-if-changed=native/resident12.h");
    println!("cargo:rerun-if-changed=native/prime11.h");
    println!("cargo:rerun-if-changed=native/seed11.h");
    println!("cargo:rerun-if-changed=native/dump11.h");
    println!("cargo:rerun-if-changed=native/record11.h");
    println!("cargo:rerun-if-changed=native/prime_device11.h");
    println!("cargo:rerun-if-changed=native/hold11.h");
    println!("cargo:rerun-if-changed=native/robust.h");
    println!("cargo:rerun-if-changed=native/gpu_stats.h");
    println!("cargo:rerun-if-changed=native/gpu_time.h");
    println!("cargo:rerun-if-changed=native/tiles.h");
    println!("cargo:rerun-if-changed=native/upscale.h");
    println!("cargo:rerun-if-changed=native/upscale_spv.h");
    println!("cargo:rerun-if-changed=android/present_sync.h");
    println!("cargo:rerun-if-changed=native/sparse12.h");
    println!("cargo:rerun-if-changed=native/iosurface.h");
    println!("cargo:rerun-if-changed=native/presenter.c");
    println!("cargo:rerun-if-changed=native/presenter.h");
    println!("cargo:rerun-if-changed=native/frame_types.h");
    println!("cargo:rerun-if-changed=android/channel.h");
    println!("cargo:rerun-if-changed=android/frame_message.h");
    println!("cargo:rerun-if-changed=android/shared_input.h");
    println!("cargo:rerun-if-changed=android/texture.h");
    println!("cargo:rerun-if-changed=android/latency12.h");
    println!("cargo:rerun-if-changed=android/present_fences.h");
    println!("cargo:rerun-if-changed=android/swap.h");
    println!("cargo:rerun-if-changed=native/dxgi.h");
    println!("cargo:rerun-if-changed=native/adreno_profile.h");
    println!("cargo:rerun-if-changed=native/draw.h");
    println!("cargo:rerun-if-changed=native/query11.h");
    println!("cargo:rerun-if-changed=native/query12.h");
    println!("cargo:rerun-if-changed=native/indirect12.h");
    println!("cargo:rerun-if-changed=native/indirect12_spv.h");
    println!("cargo:rerun-if-changed=native/material.h");
    println!("cargo:rerun-if-changed=native/attachment11.h");
    println!("cargo:rerun-if-changed=native/depth.h");
    println!("cargo:rerun-if-changed=native/depth11.h");
    println!("cargo:rerun-if-changed=native/compute11.h");
    println!("cargo:rerun-if-changed=native/compute12.h");
    println!("cargo:rerun-if-changed=native/geometry.h");
    println!("cargo:rerun-if-changed=native/mirror11.h");
    println!("cargo:rerun-if-changed=native/trial11.h");
    println!("cargo:rerun-if-changed=native/bcdec.h");
    println!("cargo:rerun-if-changed=native/bc12.h");
    println!("cargo:rerun-if-changed=native/memory12.h");
    println!("cargo:rerun-if-changed=native/pool12.h");
    println!("cargo:rerun-if-changed=native/surfaces12.h");
    println!("cargo:rerun-if-changed=native/regions12.h");
    println!("cargo:rerun-if-changed=native/slices12.h");
    println!("cargo:rerun-if-changed=native/lab12.h");
    println!("cargo:rerun-if-changed=native/bind12.h");
    println!("cargo:rerun-if-changed=native/pipeline12.h");
    println!("cargo:rerun-if-changed=native/cache12.h");
    println!("cargo:rerun-if-changed=native/compiler12.h");
    println!("cargo:rerun-if-changed=native/library12.h");
    println!("cargo:rerun-if-changed=native/defer12.h");
    println!("cargo:rerun-if-changed=native/barriers.h");
    println!("cargo:rerun-if-changed=native/capture12.h");
    println!("cargo:rerun-if-changed=native/exchange12.h");
    println!("cargo:rerun-if-changed=native/image_heap12.h");
    println!("cargo:rerun-if-changed=native/placed12.h");
    println!("cargo:rerun-if-changed=native/placement.h");
    println!("cargo:rerun-if-changed=native/store12.h");
    println!("cargo:rerun-if-changed=native/descriptors12.h");
    println!("cargo:rustc-check-cfg=cfg(black_fixed_compute)");
    println!("cargo:rerun-if-env-changed=BLACK_FIXED_COMPUTE_DIR");
    if env::var_os("BLACK_FIXED_COMPUTE_DIR").is_some() {
        println!("cargo:rustc-cfg=black_fixed_compute");
        if env::var("TARGET").as_deref() == Ok("aarch64-linux-android") {
            println!("cargo:rustc-link-arg=-Wl,-z,max-page-size=16384");
        }
    }
    println!("cargo:rustc-check-cfg=cfg(black_mac_vulkan)");
    println!("cargo:rustc-check-cfg=cfg(black_inventory)");
    println!("cargo:rustc-check-cfg=cfg(black_tessellation)");
    println!("cargo:rerun-if-env-changed=BLACK_TESS_DIR");
    println!("cargo:rerun-if-env-changed=BLACK_MOLTENVK_DIR");
    println!("cargo:rerun-if-env-changed=BLACK_VULKAN_HEADERS");
    let target = env::var("TARGET").unwrap();
    match target.as_str() {
        "aarch64-apple-darwin" => link_dxil(false),
        "aarch64-linux-android" => link_dxil(true),
        _ => return,
    }
    let mut cc = match target.as_str() {
        "aarch64-linux-android" => {
            println!("cargo:rerun-if-env-changed=BLACK_VULKAN_SHIM");
            match env::var("BLACK_VULKAN_SHIM") {
                // For measurements, a build that opens the driver of its choice.
                Ok(dir) => {
                    println!("cargo:rustc-link-search=native={dir}");
                    println!("cargo:rustc-link-lib=static=vkshim");
                }
                Err(_) => println!("cargo:rustc-link-lib=vulkan"),
            }
            println!("cargo:rustc-link-lib=android");
            println!("cargo:rustc-link-lib=log");
            let linker = env::var_os("CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER")
                .expect("build with tools/android-build");
            compile_native(Command::new(&linker), "presenter");
            let mut cmd = Command::new(linker);
            cmd.args(["-DBLACK_DISPLAY", "-DBLACK_GAME_DISPLAY"]);
            cmd
        }
        "aarch64-apple-darwin" if env::var_os("BLACK_MOLTENVK_DIR").is_some() => {
            let dir = PathBuf::from(env::var_os("BLACK_MOLTENVK_DIR").unwrap())
                .canonicalize()
                .expect("MoltenVK directory");
            let headers = env::var_os("BLACK_VULKAN_HEADERS").expect("build with tools/mac-build");
            println!("cargo:rustc-cfg=black_mac_vulkan");
            println!("cargo:rustc-link-search=native={}", dir.display());
            println!("cargo:rustc-link-arg=-Wl,-rpath,{}", dir.display());
            println!("cargo:rustc-link-lib=dylib=MoltenVK");
            println!("cargo:rustc-link-lib=framework=IOSurface");
            let mut cmd = Command::new("clang");
            cmd.args(["-arch", "arm64", "-idirafter"]).arg(headers);
            cmd
        }
        _ => return,
    };
    if cfg!(feature = "ssbo-dxil") {
        cc.arg("-DBLACK_SSBO_DXIL");
    }
    cc.arg("-DBLACK_DISK_CACHE");
    compile_native(cc, "vulkan");
}

fn compile_native(mut cc: Command, name: &str) {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let object = out.join(format!("{name}.o"));
    let deps = out.join(format!("{name}.d"));
    let stamp = out.join(format!("{name}.key"));
    println!("cargo:rustc-link-arg={}", object.display());
    cc.args([
        "-std=c11", "-O3", "-fPIC", "-Wall", "-Wextra", "-Werror", "-MD", "-c",
    ])
    .arg(format!("native/{name}.c"));
    // Editing a Rust dispatcher also runs this script. Clang takes about as long
    // as the rest of an incremental build, so keep an object whose inputs match.
    // The key leaves out the output paths: tools/android-fast clones this directory.
    let command = format!("{cc:?}");
    cc.arg("-MF").arg(&deps).arg("-o").arg(&object);
    if object.is_file()
        && native_key(&command, &deps)
            .is_some_and(|key| std::fs::read_to_string(&stamp).is_ok_and(|old| old == key))
    {
        return;
    }
    let _ = std::fs::remove_file(&stamp);
    let start = std::time::SystemTime::now();
    let status = cc.status().expect("clang");
    assert!(status.success(), "could not compile Vulkan backend");
    // A source saved while clang was reading must be compiled again.
    let settled = inputs(&deps).is_some_and(|files| {
        files.iter().all(|file| {
            std::fs::metadata(file)
                .and_then(|m| m.modified())
                .is_ok_and(|time| time < start)
        })
    });
    if settled && let Some(key) = native_key(&command, &deps) {
        std::fs::write(stamp, key).unwrap();
    }
}

/// The files in a Make rule written by clang.
fn inputs(deps: &Path) -> Option<Vec<String>> {
    let rule = std::fs::read_to_string(deps).ok()?;
    let (_, files) = rule.split_once(".o: ")?;
    let files = files.replace("\\\n", " ").replace("\\ ", "\0");
    Some(
        files
            .split_whitespace()
            .map(|file| file.replace('\0', " "))
            .collect(),
    )
}

/// Identifies a compilation by its command and the contents of its inputs.
fn native_key(command: &str, deps: &Path) -> Option<String> {
    use std::hash::{Hash, Hasher};
    let mut hash = std::hash::DefaultHasher::new();
    command.hash(&mut hash);
    for file in inputs(deps)? {
        std::fs::read(&file).ok()?.hash(&mut hash);
        file.hash(&mut hash);
    }
    Some(format!("{:016x}", hash.finish()))
}

fn link_dxil(android: bool) {
    let platform = if android { "android" } else { "mac" };
    let root = env::var_os("BLACK_TESS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            println!("cargo:rerun-if-changed=native/tessellation");
            println!("cargo:rerun-if-changed=tools/build-tessellation");
            println!("cargo:rerun-if-env-changed=ANDROID_HOME");
            println!("cargo:rerun-if-env-changed=ANDROID_NDK_HOME");
            let status = Command::new("tools/build-tessellation")
                .arg(platform)
                .status()
                .expect("tools/build-tessellation");
            assert!(status.success(), "could not compile dxil-spirv");
            PathBuf::from("target/tessellation")
        });
    let dir = root
        .join(platform)
        .canonicalize()
        .expect("build with tools/build-tessellation");
    let lib = dir.join("libblack_tess.a");
    assert!(lib.is_file(), "missing {}", lib.display());
    println!("cargo:rerun-if-changed={}", lib.display());
    // Includes the bindings adapter, target-specific lowering and compiler options.
    let mut dxbc = vec![PathBuf::from("src/win/d3d11/dxbc.rs")];
    println!("cargo:rerun-if-changed=src/win/d3d11/dxbc.rs");
    println!("cargo:rerun-if-changed=src/win/d3d11/dxbc");
    for subdir in ["dxbc", "dxbc/compute"] {
        let dir = PathBuf::from("src/win/d3d11").join(subdir);
        dxbc.extend(
            std::fs::read_dir(dir)
                .unwrap()
                .map(|file| file.unwrap().path())
                .filter(|path| path.extension().is_some_and(|ext| ext == "rs")),
        );
    }
    dxbc.sort();
    let digest = Command::new("cmake")
        .args(["-E", "sha256sum"])
        .arg(&lib)
        .args(&dxbc)
        .output()
        .expect("hash DXIL compiler");
    assert!(digest.status.success(), "cannot hash DXIL compiler");
    let mut hashes = std::str::from_utf8(&digest.stdout)
        .unwrap()
        .lines()
        .map(|line| &line[..64]);
    let compiler = hashes.next().unwrap();
    let sources = hashes.collect::<String>();
    assert_eq!(sources.len(), dxbc.len() * 64);
    println!("cargo:rustc-env=BLACK_DXBC_BUILD={sources}");
    println!("cargo:rustc-env=BLACK_DXIL_BUILD={compiler}");
    println!("cargo:rustc-cfg=black_tessellation");
    println!("cargo:rustc-link-search=native={}", dir.display());
    println!("cargo:rustc-link-lib=static=black_tess");
    if android {
        println!("cargo:rustc-link-arg=-lc++_static");
        println!("cargo:rustc-link-arg=-lc++abi");
    } else {
        println!("cargo:rustc-link-lib=c++");
    }
}
