#[path = "build/imports.rs"]
mod imports;
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
};

/// The native side is one C file that includes the rest, so any of them counts.
fn watch(folder: &str) {
    for entry in std::fs::read_dir(folder).expect(folder) {
        let path = entry.expect(folder).path();
        if path
            .extension()
            .is_some_and(|kind| kind == "h" || kind == "c")
        {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
}

fn main() {
    imports::generate();
    watch("native");
    watch("android");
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
    println!("cargo:rustc-check-cfg=cfg(black_steam)");
    println!("cargo:rerun-if-env-changed=BLACK_FAKE_STEAM");
    // Valve's client only runs on Android. tools/check-steam-stats connects a simulated one.
    if target == "aarch64-linux-android" || env::var("BLACK_FAKE_STEAM").as_deref() == Ok("1") {
        println!("cargo:rustc-cfg=black_steam");
    }
    match target.as_str() {
        "aarch64-apple-darwin" => link_dxil(false),
        "aarch64-linux-android" => link_dxil(true),
        _ => return,
    }
    let compiler = if target == "aarch64-linux-android" {
        env::var_os("CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER")
            .expect("build with tools/android-build")
    } else {
        "clang".into()
    };
    compile_native(Command::new(compiler), "allocations");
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
            println!("cargo:rustc-link-lib=mediandk");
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
    cc.args(["-DBLACK_DISK_CACHE", "-DBLACK_RUST_PROFILER"]);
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
    .arg("-fno-omit-frame-pointer")
    .arg(format!("native/{name}.c"));
    if name != "allocations" {
        cc.arg("-DBLACK_SAMPLE_MALLOC");
    }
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
