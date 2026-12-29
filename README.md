<h1 align="center">
  <img src="docs/black.svg" width="100%" alt="Black RC3 — Windows games on Android">
</h1>

<p align="center">
  <strong>Run Windows x86 and x86-64 programs on ARM64 Android devices.</strong><br>
  Dynamic translation to AArch64 · Direct3D to Vulkan · Experimental
</p>

<p align="center">
  <a href="#game-compatibility">Games</a> &nbsp;·&nbsp;
  <a href="#quick-start">Quick start</a> &nbsp;·&nbsp;
  <a href="#steamroid">Steamroid</a> &nbsp;·&nbsp;
  <a href="#how-black-works">Architecture</a> &nbsp;·&nbsp;
  <a href="#developer-tools">Developer tools</a> &nbsp;·&nbsp;
  <a href="LICENSE">MIT</a>
</p>

Black loads Windows executables, translates their instructions into native ARM64 code and implements the Windows APIs they call. Its own graphics layer translates Direct3D 11 and 12 commands to Vulkan. Black runs directly on Android without Wine, Proton, FEX, DXVK or VKD3D.

**Black** runs the program. **Steamroid** provides the game library, Steam session, display, controls and save management. You supply your own games.

## Game compatibility

All results below come from the same [Lenovo Legion Tab Gen 5](https://psref.lenovo.com/Product/Lenovo_Tablets/Legion_Tab_8_8_5) (TB323FU) running Android 17.

| Processor | GPU | Panel |
| :--- | :--- | :--- |
| Qualcomm Snapdragon 8 Elite Gen 5 (SM8850P) | Adreno 840 · Vulkan 1.4 | 3040 × 1904 · up to 165 Hz |

| Game | Status | Output | Observed performance |
| :--- | :--- | :--- | :--- |
| **Hades II** | 🟢 Playable | 3040 × 1904 | **165 FPS** at the Crossroads, near the panel limit. |
| **Dead Cells** | 🟢 Playable | 3040 × 1904 | **80 FPS** in the flask room with an 80 FPS cap. |
| **Castlevania: Belmont's Curse** | 🟢 Playable | 1920 × 1080 | **62–63 FPS** at the dock and **129–130 FPS** by the blue mirror. |
| **Ghost of Tsushima Director's Cut** | 🟢 Playable | 1920 × 1080 | **30 FPS** with FSR enabled. |
| **Cyberpunk 2077** | 🟠 Playable with stutter | 1920 × 1080 | **29.8 FPS** in the built-in benchmark with a 30 FPS cap. Noticeable pauses in busy scenes. |

**Playable** means we reached gameplay and could play the tested scenes. Other levels, updates and devices may behave differently. Output is the requested display resolution. The game may render internally at a lower resolution.

<details>
<summary><strong>How we collected the results</strong></summary>

The benchmark captures come from RC3 development builds tested in December 2026. We did not rerun every game on the final snapshot.

- **Hades II, Dead Cells and Castlevania** each had two 60-second captures per scene. We counted frames presented on the display at 165 Hz. The table rounds the two averages for each scene. No Steamroid game patches were active.
- **Cyberpunk 2077** used the Low preset, FSR 2 Performance, a 120 Hz display, the Steamroid `fewer-threads` patch and external cooling. Frame generation was off. The benchmark averaged 29.79 FPS. The slowest five seconds averaged 27.8 FPS on screen, with 17 frame intervals above 45 ms across the run. The longest lasted 100 ms.
- **Ghost of Tsushima** ran at 30 FPS during play at 1080p with FSR enabled, according to a player report.

</details>

## Quick start

> [!WARNING]
> Only run executables and libraries you trust. Black executes generated native code inside its own process. It does not sandbox the guest.

Use an ARM64 host with stable Rust and Cargo, Python 3, CMake 3.24 or newer, and Ninja. The Windows probes also need MinGW-w64.

### Build for Android

Set `ANDROID_HOME` to your Android SDK and install NDK `27.3.13750724`. To use another NDK location, set `ANDROID_NDK_HOME`.

```sh
rustup target add aarch64-linux-android
BLACK_TEST_DISPLAY=1 tools/android-build
```

The release executable is written to `target/lab/aarch64-linux-android/release/black`. This is the translator. A separate Android app receives its frames and supplies input.

### Run a Windows program on Apple Silicon

For a first test, use the [frame probe](probes/frame.c). It calls the Windows performance counter, allocates a pixel buffer, fills it and returns a checksum. You can run it without a game or a tablet.

Install the Android SDK Emulator package for MoltenVK and the NDK above for Vulkan headers. For a custom installation, set `BLACK_MOLTENVK_DIR` and `BLACK_VULKAN_HEADERS`.

```sh
tools/mac-probes frame
```

A successful run prints `PASS frame` with **`0x6302f898`**. Run `tools/mac-probes --list` to explore the [probe suite](tools/probe-suite.py).

## Steamroid

For Steam games, use a signed-in Steamroid installation with the game already installed. Steamroid maintains the session through Valve's Android library. Black ships neither that library nor any games.

With the Steamroid checkout next to Black, run these commands from the Black repository. Set `STEAMROID` if the checkout lives elsewhere. Use the package ID of your installed app.

```sh
export STEAMROID="${STEAMROID:-$PWD/../Steamroid}"
export DROIDDECK_PACKAGE=com.danielg.steamroid
"$STEAMROID/tools/droiddeckctl" devices
```

Set `SERIAL` to the device serial shown above. The following example requires Bash and `jq`. It reserves the device, runs Dead Cells for 30 seconds and releases the reservation on exit.

```bash
(
  set -e
  ctl="$STEAMROID/tools/droiddeckctl"
  claim=$("$ctl" --serial "${SERIAL:?Set SERIAL first}" reserve \
    --purpose "Black game test" --agent local --session "black-$$" --wait 60)
  ADB_SERIAL=$(jq -er .deviceSerial <<<"$claim")
  DD_LEASE=$(jq -er .lease <<<"$claim")
  export ADB_SERIAL DD_LEASE
  trap '"$ctl" release' EXIT
  tools/steam-test "$ADB_SERIAL" 588650 --seconds 30
)
```

The test uses a temporary copy of your saves by default. `BLACK_TEST_SAVES=shared` uses your real saves and can sync changes to Steam Cloud. Keep the default for regression tests.

<details>
<summary><strong>Run a standalone Windows executable</strong></summary>

For programs that do not need Steam, run the following in an Android shell with the Black executable and your own files available. Replace the sample paths with locations the process can access.

```sh
export BLACK_GAME_ROOT=/path/to/game BLACK_GAME_EXE=Game.exe
export BLACK_USER_FILES=/path/to/user BLACK_SAVE_DIR=/path/to/saves
export BLACK_EXPERIMENTAL_AVX=1 BLACK_EXPERIMENTAL_D3D12=1 BLACK_LOCAL_GPU=1
./black "$BLACK_GAME_ROOT/$BLACK_GAME_EXE"
```

A graphical program still needs a compatible display receiver. The [Android test app](android/) demonstrates the protocol. Building it with `android/build` also requires Android SDK 36, Build Tools 36.0.0 and JDK 17.

</details>

## How Black works

| Layer | What happens |
| :--- | :--- |
| **Loader** | Maps PE32 and PE32+ images, applies relocations, resolves DLL imports and initializes thread-local storage. |
| **CPU** | [iced-x86](https://github.com/icedland/iced) decodes guest instructions. Black emits AArch64 blocks and recompiles hot paths into optimized regions. |
| **Windows** | Native implementations handle memory, files, threads, timers, synchronization and callbacks. The 32-bit path converts guest pointers and structures at API boundaries. |
| **Graphics** | Direct3D commands become Vulkan work. Black translates supported DXBC and DXIL shaders to SPIR-V and uses selected dxil-spirv code for tessellation. |
| **Display and input** | The Android receiver presents frames from shared hardware buffers and sends input back to the game. |

Compatibility depends on the exact instructions, APIs and shaders a program uses. AVX, F16C, 32-bit support and both Direct3D paths are experimental. The DLL loader allows 256 loads per process, including unloaded libraries.

## Developer tools

<details>
<summary><strong>Build, test and validate</strong></summary>

| Command | Purpose |
| :--- | :--- |
| `tools/mac-build --test` | Run the Rust tests with the Apple Silicon graphics configuration. |
| `tools/mac-probes blend11 blend12` | Check Direct3D output against expected results. |
| `tools/android-build --tests --no-run` | Cross-compile test binaries without using the tablet. |
| `tools/android-fast` | Build an Android binary for quick iteration. Use a release build for performance numbers. |
| `tools/check-imports --static-only .local/app/Game.exe` | Inspect known imports without running the executable. |
| `tools/check-coverage .local/app/Game.exe` | Check instruction translation for functions with exception metadata. |
| `tools/check-pipeline12 LOG` | Reproduce Direct3D 12 fixed-state validation from a captured log. |

The [offline compatibility inventory](docs/inventory/black-inventory.zip) contains searchable tables for the FEX, Wine and Proton comparisons. Static coverage measures what Black recognizes. It cannot establish playability.

</details>

<details>
<summary><strong>Profile a game or report a problem</strong></summary>

Use these options with `tools/steam-test` during a reserved session. The [switch list](tools/black-switches.txt) tracks names recognized by Black. Steamroid controls some paths and launch settings.

| Option | Result |
| :--- | :--- |
| `BLACK_PROFILER=1` | Record CPU, graphics and presentation events. |
| `BLACK_PROFILER=flight` | Keep a rolling capture around a stall. |
| `BLACK_PERF=1` | Collect CPU samples in `.local/perf`. |
| `BLACK_TEST_FRAME12=NAME` | Capture a Direct3D 12 frame for replay. |
| `BLACK_TEST_TRACE=1` | Include recent calls in the log. |

Start with `summary.md` in the capture directory. Use `tools/prof view` for the offline viewer and `tools/prof diff` to compare runs.

For a useful report, include the device, SoC, GPU driver, game version, scene, graphics settings and steps to reproduce. Separate launch time, frame time and displayed FPS. Include the expected and actual result. Keep game files, saves, credentials and private traces in `.local/` and review logs before sharing.

</details>

## License

Black is distributed under the [MIT License](LICENSE). Third-party components retain their own terms, including [dxil-spirv](native/tessellation/licenses/), [the BC decoder](native/tessellation/licenses/bcdec.MIT) and [Qualcomm GSR 2 shaders](native/gsr2_license.txt).
