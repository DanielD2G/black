# Black

Experimental translator for running Windows x86-64 programs directly on Android ARM64. The PE loader, the AArch64 instruction generator, the dispatcher and the Windows functions are in this repository. [iced-x86](https://github.com/icedland/iced) decodes instructions and prints diagnostics. Black generates and runs the ARM64 code. It uses libc for native pages and the clock. On Android there is initial support for translating Direct3D 11 and 12 to Vulkan. Black works without running Wine, Proton, FEX, DXVK or VKD3D. For [DXIL tessellation](native/tessellation/README.md) it statically links a selection of dxil-spirv. Building it requires CMake 3.24 or later, Ninja and Python 3.

[Tests on Apple Silicon](docs/mac.md) · [Building for Android](android/README.md) · [Saved games](docs/saves.md) · [Switches](docs/switches.md) · [Compatibility inventory](docs/inventory/README.md) · [MIT License](LICENSE)

## General compatibility

The unit of work is a Windows function, an instruction family or a graphics operation that different PE32+ programs can use. The performance goal is measured per workload and checked against the program's result.

| Component | Execution path | Verification |
| --- | --- | --- |
| CPU | Black's generator emits ARM64 blocks from x86-64 instructions. | Comparison of registers, memory, exceptions and FEX test data. |
| Windows | The loader binds imports to Black code compiled for ARM64. | Small x64 programs verify pointers, results, errors and callbacks into the guest. |
| Graphics | Black converts Direct3D to Vulkan and the supported shaders to SPIR-V. | SPIR-V validation, pixel readback and comparison of compute results. |

Black spreads x64 loops of independent computation across several ARM64 cores. It supports single-block loops that operate on registers or read shared memory. If a thread exits early or raises an exception, Black discards the register copies and runs that stretch again in turns. Writes and Windows calls stay on the cooperative scheduler. To verify the result and measure simultaneous CPU use with one, two and four workers, run `tools/check-thread-scaling --require-parallel` on an ARM64 Mac with at least four cores. The [Mac testing guide](docs/mac.md) records the results and the scope of each operation. The [historical tests on the Legion](docs/legion.md) are kept to detect regressions.

In the lab build with `tools/check-staged --legion-apk`, [check-android-runtime](tools/check-android-runtime) checks the architecture and the direct ELF dependencies. The sample programs inside the APK resources are x64 inputs for the translator. ELF inspection does not detect later dynamic loads and does not identify the origin of statically linked code.

## Usage

Use only your own or trusted programs. The JIT runs native code in the test process. The bounds checks are experimental and provide no security isolation.

The host needs ARM64 with stable Rust and Cargo. The examples are built with MinGW-w64. Android needs an ARM64 device connected over ADB, the `ANDROID_HOME` variable with NDK 27.3.13750724, or `ANDROID_NDK_HOME` to choose another NDK.

```sh
cargo test --locked --release
tools/build-probe
tools/check-dll
tools/check-windows
tools/check-paths
tools/check-stdio
tools/check-mapping
tools/check-startup
tools/check-shaders
tools/check-user32
tools/check-display
tools/check-memory
tools/check-registry
tools/check-winrt
tools/check-lab
cargo run --locked --release -- target/frame.exe
rustup target add aarch64-linux-android
tools/android-unit "$SERIAL"
tools/android-probes "$SERIAL"
tools/android-probes "$SERIAL" --reuse-pe wait11 blend11 blend12 registry
tools/check-heavy "$SERIAL"
```

The [test manifest](tools/probe-suite.py) collects the x64 programs, their expected results and the errors that invalid inputs must produce. Both systems check the exact values. `tools/mac-probes --list` shows the cases. The Android runner creates its own temporary directory and removes it on exit. It does not install an APK or touch DroidDeck's data.

The Direct3D 12 presentation test with `BLACK_OFFSCREEN=1` uses local Vulkan images without sending frames to Android. It includes two or three buffers, the SDR color queries of IDXGISwapChain4, and 2D and single-element array views. Each variant must return `0xd1200708` after 1,800 presentations with no input. For BGRA8 presentation targets, the logical color channels of the Android RGBA surface are preserved, and byte copies of those targets are rejected.

`tools/check-heavy` runs a test DLL seven times at a high virtual address. It verifies the executed instructions and the hash before reporting the median times and mappings of the translator. Without a serial number it uses the ARM64 host.

To study startups, keep local copies of the executables in `.local/`. The repository excludes those files.

```sh
BLACK_EXPERIMENTAL_AVX=1 tools/android-test "$SERIAL" .local/castle.exe .local/hades.exe .local/ghost.exe
BLACK_EXPERIMENTAL_AVX=1 tools/android-test "$SERIAL" --compare .local/castle.exe .local/hades.exe
BLACK_EXPERIMENTAL_AVX=1 tools/android-test "$SERIAL" --compare-stores .local/ghost.exe
BLACK_EXPERIMENTAL_AVX=1 tools/android-test "$SERIAL" --compare-pages .local/ghost.exe .local/castle.exe .local/hades.exe
```

A normal run has a limit of 500 million blocks. It can be changed with `BLACK_MAX_BLOCKS`. The program returns 0 when the guest program returns, 1 when it finds a pending operation and 2 on input errors. In comparison mode, 0 means the variants match, even when both stop at the same point. The comparison is cut off when the first secondary thread is created. `BLACK_LOG=1` on the host logs system calls. `BLACK_LOG=recent` only keeps the identifiers of the last 32 calls for diagnostics on exit. `BLACK_TRACE=1` also shows the first blocks and disables linking between them. The logs may contain private data.

## Static coverage

`tools/check-imports` separately checks the import table and the delay loads with the default CRT and with `BLACK_NATIVE_CRT=0`. Pass it the executable first, then all of the application's local DLLs. To check names built in memory, use a private `BLACK_LOG=1` trace or the failed imports log, and mark the required exports with `--require`.

```sh
tools/check-imports --static-only --trace .local/cycles/startup.log \
    --require 'msvcrt.dll!vsprintf' .local/app/program.exe .local/app/*.dll
```

Queries observed in `GetProcAddress` may be optional. They are reported in `lookup` and are only mandatory if listed with `--require`. Without `--static-only`, literal references are also searched for with the Wine files in `.local/ref/wine`. A `possible` reference may be just a string. `session` rows require a connected session, and `sdk-fallback` identifies Black's response when the provider is missing. The audit does not run guest code.

`tools/check-coverage file.exe engine.dll` measures AArch64 emission for individual instructions of x64 functions that have exception tables. It uses the modules on disk without running them. It discards ranges that are non-executable, overlapping or have decoding errors, and skips NOP and INT3. The gaps include instructions that the dispatcher runs outside the emitter. The analysis leaves out code generated during startup, functions without metadata and dependencies it is not given.

The API name count searches for literal strings in the sources to guide the work. It may include a symbol with another DLL or with arguments that are not yet supported. The percentage of accepted instructions does not let you infer the proportion of remaining work or validate the correctness of the emitted code.

On [Apple Silicon](docs/mac.md) you can also check DXBC programs embedded in local files and draw a reference pattern with the compatible shader pairs. With `tools/check-engine .local` you can load Unity's Windows libraries from your own installation and test the IL2CPP memory allocator.

## Scope

- Loads the PE32+ image at its preferred address, initializes TLS and identifies the imports. Import addresses are resolved in Black when each function is invoked. With a mounted directory, module paths, the initial directory and the arguments reflect the relative location of the installation in `C:\`. Without a mount, `C:\game.exe` is used. Local DLLs with static and dynamic imports, 64-bit relocations, TLS and initialization callbacks are supported. The user directories and the registry of the game exist in memory and are discarded on exit, unless [`BLACK_SAVE_DIR`](docs/saves.md) keeps them. If Steam starts the process, the virtual registry allows discovering the active client.
- Translates a subset of integer, jump, atomic and SIMD instructions. JIT pages contain several blocks and alternate between writable and executable while the thread is in the dispatcher. The last reference frees the page. The targets of linked jumps are verified against the full guest address. A write that could affect code forces an exit and revalidation of the bytes.
- The experimental AVX mode enables a virtual CPU with partial AVX and F16C and saving of x87, SSE and YMM in the standard XSAVE format. Instructions, rounding cases and exceptions are still pending. The [tests on Apple Silicon](docs/mac.md#cpu-windows-and-graphics-rounds) detail the precision limits of x87 and 3DNow!.
- The loader resolves export forwards by name and ordinal. The Windows services include timers with APC and delivery of some exceptions to x64 vectored handlers. There are limits on memory, synchronization and DLL loading. The virtual screen is 1920 × 1080 at 96 DPI. The virtual version is Windows 10, build 19045, with the en-US region. The optional integration with DroidDeck's Steam client is described below.
- DirectInput 8, XInput and HID share the controller state. WASAPI loopback capture reads Black's output mix, including WinMM streams, with no access to the microphone. Audio samples and injected controllers were verified on the Mac. Physical output on Android remains to be validated.
- Black runs secondary PE processes from the guest mount and allows sharing events and semaphores through inheritance. Program resolution does not invoke a host command interpreter.
- XAudio2 2.8 and 2.9 mixes PCM voices, and DirectSound supports 3D buffers. Media Foundation reads WAV audio and uncompressed AVI video. DirectShow allows pausing and seeking frames in that format.
- The [Win64 tests on ARM64](docs/mac.md#validating-the-inventory-on-arm64) cover Vulkan copies, basic WGL drawing through CGL on Mac, DirectDraw surfaces and Direct3D 9 triangles on the CPU. The [Proton patch map](docs/inventory/proton-review.tsv) specifies the coverage and the pending checks.
- The partial translation from DXIL to SPIR-V includes integer texture reads and descriptor access from the vertex stage. The [inventory](docs/inventory/README.md) distinguishes the modules supported in the normal profile and in the experimental one.
- Each guest thread has its own stack, registers, TEB, TLS and last error. Black supports up to eight simultaneous workers in compatible loops. Waits with a timeout, active timers, traces and profiling keep cooperative ordering. Use `BLACK_PARALLEL=0` with the CLI to repeat a test serially. The requested priority is recorded without changing the host system.
- Direct3D 11 supports buffers, indexed drawing, instanced drawing, constants, queries, sampled textures with mip levels, 2D texture arrays and six-face cubes, GPU image-to-image copies and CPU access with Map and Unmap. Black translates a subset of DXBC to SPIR-V. Shader Model 5.0 compute supports two- and three-dimensional RGBA8 textures, constants, explicit sampling and groupshared memory. The [compute test](docs/mac.md#direct3d-11-compute) checks the output from an x64 executable. BC formats depend on the Vulkan device.
- Direct3D 12 supports part of command lists, barriers, descriptors and synchronization with fences. There are transfers between DEFAULT, UPLOAD and READBACK buffers. Drawing supports per-instance attributes with a step rate of one and can read R16/R32 vertices and indices from GPU local memory when the range of uploaded indices is known. Auxiliary color images are tested with RTV, SRV and UAV views, drawing to one RGBA8 or BGRA8 UNORM target at a time, clears and copies. [2D texture sampling and constants](docs/mac.md#sampling-and-constants-in-direct3d-12) are checked in the local process with x64 programs. [Direct3D 12 compute](docs/mac.md#direct3d-12-compute) allows writing RGBA8 images from DXBC 5.0 programs and using them afterwards as drawing input. It also supports [full and partial clears of those images](docs/mac.md#direct3d-12-uav-clears) and global UAV barriers. The [external Direct3D 12 receiver](docs/mac.md#intermediate-surfaces-across-processes) keeps on its GPU the textures generated by drawing or compute across lists and frames. It also supports CPU-loaded textures, constants and samplers. The game can [read the GPU results](docs/mac.md#texture-readback-from-the-game) in READBACK buffers.
- DXGI enumerates Vulkan adapters. The [standalone application](android/README.md) presents the texture of an x64 program through an AHardwareBuffer. The lab variant processes Direct3D 11 and 12 commands from another process and returns XInput input. On [Apple Silicon](docs/mac.md#direct3d-11-across-processes) you can check, in two processes, geometry, [compute with 2D and 3D textures](docs/mac.md#direct3d-11-compute-across-processes), sampling, [GPU queries](docs/mac.md#direct3d-11-gpu-queries) and the readbacks requested by the x64 code. That path has yet to be verified with a game.

## Running a game without Linux or Steam

On Android, Black is a single program that needs no Linux environment, no Wine prefix and no Steam client. Set the folder of the game, its executable and somewhere to keep what it saves, and pass the executable to Black:

```sh
export BLACK_GAME_ROOT=/path/to/game BLACK_GAME_EXE=Game.exe
export BLACK_USER_FILES=/path/to/user BLACK_SAVE_DIR=/path/to/saves
export BLACK_EXPERIMENTAL_AVX=1 BLACK_EXPERIMENTAL_D3D12=1 BLACK_LOCAL_GPU=1
export BLACK_MAX_BLOCKS=18446744073709551615
./black "$BLACK_GAME_ROOT/$BLACK_GAME_EXE"
```

To see the image, an Android application has to receive the frames, as [the one in this repository](android/README.md) does. Games that ask Steam who is playing need `BLACK_STEAM_ROOT`, a folder with Valve's own `libsteamclient.so` for Android and a signed-in session. Black does not include that library.

## Test with DroidDeck's Steam client

This optional test requires enabling developer control in DroidDeck and your own Steam installation with the game available. It must be run with DroidDeck's Steam session in the `READY` state, with no games active. Its offline mode can be used. The tool looks for `tools/droiddeckctl` in the sibling DroidDeck repository. Another path can be selected with `DROIDDECKCTL`, and the package of the existing installation with `DROIDDECK_PACKAGE`.

```sh
"${DROIDDECKCTL:-../DroidDeck/tools/droiddeckctl}" --serial "$SERIAL" start steam --wait --reuse
tools/steam-test "$SERIAL" 2215430 GhostOfTsushima.exe
tools/steam-test "$SERIAL" 1145350 Ship/Hades2.exe
tools/steam-test "$SERIAL" 4231820 "Castlevania Belmont's Curse.exe"
```

The last argument is the path of the executable inside the folder that Steam reports. The runner queries the client library and checks the installation and the subscription. If there are custom launch options, it stops before modifying them. In an installation without options, it creates a private temporary directory, configures a single launch of Black through `%command%`, requests the launch from Steam and restores the options when it detects the start. It removes the temporary files when it finishes. A dropped connection or a forced close of the client during that window could leave a test option active. Check the game's options if the process is interrupted. As with any launch from the library, Steam may record game activity.

Black runs directly as an Android ARM64 binary and checks that the requested identifier matches that of the process started by Steam. It uses the ARM64 library that Valve installs with the client to query the subscription through [ISteamClient](https://partner.steamgames.com/doc/api/ISteamClient) and [ISteamApps](https://partner.steamgames.com/doc/api/ISteamApps). The mount allows reading the game resources and the installed `steamclient64.dll` file. The file writes that Black supports stay in memory. It does not extract credentials or install another copy of Steam. The integration depends on the interface versions listed in `src/win/steam.rs`. Some Steamworks functions are still missing. The test stops on unknown calls.

The `BLACK_GAME_ARGS` variable passes arguments to the Windows process during that test. For example, `BLACK_GAME_ARGS=-nolauncher` requests direct startup in games that offer that option.

To see where the CPU, the frames and the GPU go in a run, use `tools/prof` (see [docs/prof.md](docs/prof.md)). To repeat the same Direct3D 12 frame without the game, use `tools/frame12` (see [docs/frame12.md](docs/frame12.md)). `BLACK_PERF=1` costs less than 1% and the summary reports its own cost. To measure the exits from translated code, you can prefix the test with `BLACK_PROFILE=1`. The profile adds work in the dispatcher. Disable it to measure startup times. `BLACK_TEST_LOOP=1` allows recompiling with Enter and finishing with q. The loop closes after 90 seconds without interaction.

`BLACK_TEST_CRT` accepts a local folder with x64 DLLs of the Visual C++ redistributable from your own installation. The tool transfers the known DLLs to the temporary directory of the test. The loader gives priority to the game files and translates the libraries as guest code. Commercial binaries are kept out of the repository.

`BLACK_EXPERIMENTAL_D3D12=1` allows testing 12.0 requests if Vulkan meets Black's minimum physical requirements. On that path the basic resource and descriptor options are negotiated. The level query keeps 11.0 as the maximum. The experimental profile also accepts Shader Model requests up to 6.6 to test the DXIL path. Compatibility is partial. Only vertex and pixel programs with operations, signatures and control flow supported by the [DXIL reader](probes/dxil/README.md) are translated. Unknown operations stop the test. The ordinary profile still rejects that query.

## Parallel iteration

On Apple Silicon, `tools/mac-probes blend11 blend12 volume11-srgb cube11 threads modules` builds Windows programs and verifies their results in the translator. For the two-process graphics path, `tools/check-display11` and `tools/check-display12` are used. The [Unity test](docs/mac.md#unity-project-for-windows) allows investigating the engine with your own project. The controls in these tests are simulated.

To run the games installed on the Legion with a single Black build, select the DroidDeck package and, if needed, the redistributable DLLs as in the individual test.

```sh
BLACK_MAX_BLOCKS=1200000000 tools/legion-cycle "$SERIAL" ghost hades castle
tools/check-pipeline12 .local/cycles/LOG_NAME.log
```

The first command accepts any subset of the three names. It runs serially, without installing an APK and with offscreen rendering. It starts Steam if DroidDeck is idle, uses `-nolauncher` on Ghost and checks that the options are restored after each startup. Coordinate exclusive use before starting. The temporary lock directory is created after building. Another session that wants to use the tablet must respect the same lock. Exit code 1 indicates a stop of the guest program and 2 a failure of the cycle. The local log separates launch time from time inside Black. With `BLACK_GUEST_DEBUG=1`, up to twelve recent messages from the program are included, which may contain private data.

Each individual run has a default budget of 500 million blocks. The example raises it to 1,200 million to cover Unity's startup. The independent time limit is 40 seconds for Black. The log measures the build once, and the time until Steam is available again before each test. Per game, `total_ms` includes launch, execution and cleanup. `black_ms` comes from the translator and `launcher_ms` is the difference. `cycle_ms` also includes the waits for Steam between games. If a graphics build fails, the summary keeps the last rejection in addition to the stop reason. Compare execution times only for equivalent workloads and stopping points.

The second command reproduces on the Mac the validation of the Direct3D 12 fixed states rejected during a test. It uses the same Rust code as the translator, groups identical states and lists the pending fields. It requires a log with `compat pso12-v1` lines. An accepted result covers the fixed state. Shader compilation, execution on the GPU and input are verified separately. With diagnostics enabled, a rejection in the vertex shader also allows detecting the first pixel shader error in the same launch. On read or write faults, the summary keeps the module and the offset if they are known. The private log identifies the thread of each recent call.

### Building to test a change

`tools/android-fast` does the fast build for Android and writes on the last line of standard output the path of the stripped binary, `target/lab/aarch64-linux-android/iterate/black-stripped`. It includes the same as `BLACK_TEST_DISPLAY=1 tools/android-build`, with the `iterate` profile: incremental and without cross-unit optimization. Use it to check fixes. To measure FPS and to publish, use the usual build, which leaves its binary in `release`.

The first use in a worktree takes the already compiled dependencies from another one, without using extra disk space. `BLACK_BUILD_SEED=0` prevents it. `tools/build-tessellation` stores the Android shader compiler in `~/.cache/black`, keyed by the content of its sources, and shares it across worktrees. `BLACK_CACHE_DIR` changes the location, and an empty value disables it.

While the tablet is busy, `tools/android-build --lint` runs Clippy with the project's NDK and `tools/android-build --tests --no-run` prepares the test binaries without accessing the device. Run `tools/android-unit "$SERIAL"` once it is reserved. To test the coordinator without a device, run `python3 -m unittest discover -s tools/tests`.

## Compatibility inventory

The [FEX, Wine and Proton inventory](docs/inventory/README.md) collects priorities, results and reproduction steps. The [offline package](docs/inventory/black-inventory.zip) includes a search tool and the complete tables.

## License and contributions

Black's own code is distributed under the [MIT license](LICENSE). Third-party dependencies and materials keep their licenses. The [dxil-spirv selection](native/tessellation/README.md) includes the [original notices](native/tessellation/licenses/). The [BC decoder](native/bcdec.h) keeps its [MIT license](native/tessellation/licenses/bcdec.MIT). The inventory identifies the FEX, Wine and Proton revisions used to compare behavior.

To propose an improvement, include with the change a reproducible test and the expected result. If it affects performance, include the workload, the platform and a baseline measurement. Keep credentials, traces, commercial executables and game files out of Git. Your own tests can use `.local/` for private data.

The short commit references in the measurements made before publication identify historical builds. The public history begins with the first open source version.
