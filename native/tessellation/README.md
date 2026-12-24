# DXIL and DXBC compilation in Black

Black statically links dxil-spirv on Mac and Android ARM64. The `black_dxil_compile` interface receives trusted DXC containers for pixel, vertex, geometry, hull, domain and compute. It returns SPIR-V with a `main` entry point and the bindings of set 0. The `count` field is `UINT32_MAX` for unbounded ranges. The `heap` field distinguishes the direct accesses of Shader Model 6.6. The earlier `black_tess_compile` interface keeps the tessellation restrictions of the original tests.

## Sources and licenses

The 91 files in `upstream.sha256` come from [dxil-spirv at 34f0ff8](https://github.com/HansKristian-Work/dxil-spirv/tree/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c) and from its submodule [SPIRV-Headers at c63848e](https://github.com/KhronosGroup/SPIRV-Headers/tree/c63848ecf2200425511319fd8bf2c17b751e501e). The 97 files in `dxbc-spirv.sha256` come from [dxbc-spirv at d82d9ea](https://github.com/doitsujin/dxbc-spirv/tree/d82d9eaa6cab5c7277a6839f328e1b4d2f146894), the revision that same dxil-spirv uses as a submodule. Shader Model 1 to 3, the direct output to SPIR-V and the text dumps are missing there. The authorship headers are preserved, and spaces and line endings are normalized. `select_sources.py` verifies both lists and generates the selection of operations in the build directory. The APK includes the notices in `licenses/`.

## DXBC

Direct3D 12 first tries Black's own DXBC compiler. This converter receives only the shaders that the former rejects, for example Shader Model 5.1, register spaces and unbounded ranges. `BLACK_LAB_DIR` disables the fallback in the lab build. `select_sources.py` changes two things in the generated copies:

- `converter.cpp` keeps SPIR-V 1.3 and the GLSL450 memory model, the only ones that Black's passes accept.
- `tokens.cpp` reads constant buffers in 16-byte rows, because the device does not enable `scalarBlockLayout`, and treats the `min16` types as 32-bit.

The December 22, 2026 measurement on an M3 Pro Mac compared `52445f76` with `753fe18a`.

| Measure | Before | After |
| --- | --- | --- |
| `Black.apk` | 13,243,255 bytes | 15,012,727 bytes (+13.4%) |
| `libblack.so` | 12,937,272 bytes | 14,690,328 bytes (+13.6%) |
| vkd3d-proton tests that pass | 78 | 120 |

`tools/bench-dxil` translated the 714 DXBC shaders of those tests. In the 570 that only the converter accepts, the median was 71 µs and the worst case 0.71 ms. None exceeds 7 KB, so a game may have slower cases. The result goes into the shader cache, whose key includes the hash of `libblack_tess.a`. A second pass wrote no new entries. The 165 modules of our own compiler and the 154 DXIL ones that were already accepted came out identical, compared with the two binaries and an empty cache for each.

## Tests

Cargo uses CMake 3.24 or later, Ninja and Python 3. To build each target separately and validate the input, stage and bindings of your own shaders on the Mac, you can run the following from the root.

```sh
tools/build-tessellation mac
tools/build-tessellation android
DXC=/path/to/dxc SPIRV_VAL=/path/to/spirv-val python3 native/tessellation/tests/stages.py
```

Module validation does not check the features available on the GPU or the pixels. `tools/check-dxil-tessellation --black PATH` additionally checks 4,096 pixels of an x64 probe.
