use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=native/vulkan.c");
    println!("cargo:rerun-if-changed=native/presenter.c");
    println!("cargo:rerun-if-changed=native/presenter.h");
    println!("cargo:rerun-if-changed=native/frame_types.h");
    println!("cargo:rerun-if-changed=android/channel.h");
    println!("cargo:rerun-if-changed=android/frame_message.h");
    println!("cargo:rerun-if-changed=native/dxgi.h");
    println!("cargo:rerun-if-changed=native/draw.h");
    println!("cargo:rerun-if-changed=native/query11.h");
    println!("cargo:rerun-if-changed=native/query12.h");
    println!("cargo:rerun-if-changed=native/material.h");
    println!("cargo:rerun-if-changed=native/attachment11.h");
    println!("cargo:rerun-if-changed=native/depth.h");
    println!("cargo:rerun-if-changed=native/depth11.h");
    println!("cargo:rerun-if-changed=native/compute11.h");
    println!("cargo:rerun-if-changed=native/compute12.h");
    println!("cargo:rerun-if-changed=native/geometry.h");
    println!("cargo:rerun-if-changed=native/memory12.h");
    println!("cargo:rerun-if-changed=native/surfaces12.h");
    println!("cargo:rerun-if-changed=native/lab12.h");
    println!("cargo:rerun-if-changed=native/bind12.h");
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
    let mut cc = match target.as_str() {
        "aarch64-linux-android" => {
            println!("cargo:rustc-link-lib=vulkan");
            Command::new(
                env::var_os("CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER")
                    .expect("build with tools/android-build"),
            )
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
            let mut cmd = Command::new("clang");
            cmd.args(["-arch", "arm64", "-idirafter"]).arg(headers);
            cmd
        }
        _ => return,
    };
    if let Some(root) = env::var_os("BLACK_TESS_DIR") {
        let android = target == "aarch64-linux-android";
        let dir = PathBuf::from(root)
            .join(if android { "android" } else { "mac" })
            .canonicalize()
            .expect("build with tools/build-tessellation");
        let lib = dir.join("libblack_tess.a");
        assert!(lib.is_file(), "missing {}", lib.display());
        println!("cargo:rerun-if-changed={}", lib.display());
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
    let object = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("vulkan.o");
    if cfg!(feature = "ssbo-dxil") {
        cc.arg("-DBLACK_SSBO_DXIL");
    }
    let status = cc
        .args([
            "-std=c11",
            "-O3",
            "-fPIC",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-c",
            "native/vulkan.c",
            "-o",
        ])
        .arg(&object)
        .status()
        .expect("clang");
    assert!(status.success(), "could not compile Vulkan backend");
    println!("cargo:rustc-link-arg={}", object.display());
}
