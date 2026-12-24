# DroidDeck Black

Run `android/build` at the root of Black. It uses SDK 36, Build Tools 36.0.0, NDK 27.3.13750724, JDK 17, Rust with the `aarch64-linux-android` target and the `x86_64-w64-mingw32-gcc` compiler. The development APK ends up in `target/display/Black.apk` and uses a local test key in `.local/black-display.keystore`. The package `com.danielg.droiddeck.black` requires Android 12 or later and ARM64. It requests no permissions.

## Standalone test

Install only that APK, open DroidDeck Black and choose **Test screen and controller** with A, Enter or touch. The private `:pattern` service draws four color bands and a moving white square. The vertical axis of the left stick moves the square and a button turns it black.

The expected result is 900 frames and 899 releases. The number of sync descriptors may vary if the compositor already finished reading a frame. The diagnostics show the pattern's FPS and the controller state. It is also under the `BlackPattern` and `BlackScreen` tags. This measurement does not represent the FPS of a game.

On the Legion with Adreno 840, the visible pattern on screen, 900 frames at 165 FPS and 899 releases with a signal were verified. The test included three 960 × 540 buffers and one submission per frame with a wait for confirmation. The FPS exclude the setup of EGL and the buffers. There was no controller connected, so physical input remains to be validated. The application keeps the screen on during a presentation session and respects the Android timeout while waiting.

The build also generates `target/display/black-pattern`, an executable for another test process. It reads `BLACK_PRESENT_UID` and takes the number of frames as an argument. Android may prevent connections between different UIDs. The Legion denied `connectto` to the shell process and to the Steam process in DroidDeck. The integrated test uses two processes of the package itself.

## Interactive Direct3D 11 triangle

**Move x64 triangle, Direct3D 11** runs the PE from `probes/triangle.c` with `BLACK_INTERACTIVE`. The program creates a DXGI swap chain of three 960 × 540 RGBA8 buffers, draws with DXBC shaders translated to SPIR-V by Black and calls `Present(1, 0)` 1,800 times. Vulkan writes directly into the Android buffers. Presentation does not read pixels on the CPU.

- **Hold for A.** Each presentation waits for the confirmation of that same frame.
- **Tap for B.** The application can run one frame ahead. It waits for the confirmation of the previous one, imports the release signal before reusing each buffer and collects the last confirmation at the end. Input may arrive one frame later.

When the triangle appears, drag a finger from the center toward a corner. The position controls the left stick and the contact holds A pressed, which swaps red and blue. On release, the state of the physical controller is restored. Both routes reach the PE through `XInputGetState(0)`. The test supports a single logical controller. The return value must be `0x70708` if connection, A and movement were detected. The low 16 bits indicate the frames (`0x708`). `0x10000` is added for connection, `0x20000` for A and `0x40000` if any left axis exceeded 4,096 in absolute value.

To compare, alternate A and B under the same conditions of temperature, frequency and overlay windows. The chosen mode only applies to that run. The test queries the Android frequency without modifying it.

- `BlackJIT` shows the x64 result, the instructions and the calls. FPS are measured between the first and the last confirmation, not counting startup.
- `BlackSwap` breaks down the average microseconds per frame of guest execution and recording (`record_us`), submission to Vulkan and signal export (`submit_us`), sending to the presenter (`send_us`), waiting for confirmation (`feedback_us`) and remaining GPU wait (`gpu_wait_us`). These waits measure time on the CPU.
- `BlackScreen` records the frequency announced by Android and the timestamps of frame acceptance by SurfaceFlinger. Its p50 and p95 percentiles round the intervals up in steps of 0.25 ms. The last group (`last_bucket`) collects intervals greater than 31.75 ms. Acceptance of a frame does not measure the latency until the panel lights up.

On the Legion with Adreno 840, before adding the A/B selection, two runs of the sequential mode returned `0x70708` with touch input, 84,001 instructions and 10,825 calls. The first gave 75.0 FPS and the second, with Steam's floating window closed, 104.2 FPS. These passes had different conditions. A physical controller and the load of a full game have yet to be verified.

The console variant, without `BLACK_INTERACTIVE`, checks 24,576 pixels in two draws and returns `0x6000`. On the Legion the full run took 28,978 µs, including initialization and the readback of both images. `tools/check-shaders` checks the generated SPIR-V code. The translator covers a subset of DXBC.

## Direct3D 12 x64 test

**Run x64 Direct3D 12 test** loads the Windows PE that is built from `probes/clear12.c`. The private service loads Black's JNI library and runs the same engine as the CLI. The diagnostics expect `0x3c3f` after verifying 15,423 pixels in three passes over a 97 × 53 RGBA8 texture.

The Vulkan device imports an `AHardwareBuffer` as the texture's memory. The readbacks that the PE requests verify the pixels. To show the last pass, Black hands that same buffer to the compositor through an ownership transfer barrier and a Vulkan semaphore exported as a `sync_fd`. The image is not read back again on the CPU. The dark pattern stays on screen for six seconds before showing the result, which is also logged with the `BlackJIT` tag. This path delivers one final image per run. It does not implement a continuous swap chain.

On the Legion with Adreno 840 the 97 × 53 texture was observed on screen. The PE returned `0x3c3f` after executing 250,363 translated instructions and making 60 API calls.

## Producer

Build `native/presenter.c` with the NDK and link `libandroid`. Use the UID of the Black installation obtained by the trusted launcher. The local channel checks UIDs with `SO_PEERCRED`. The allowed list includes its own UID, the shell user and the UIDs of `com.danielg.droiddeck` and `com.droiddeck.launcher`. Authentication identifies the UID; it does not distinguish between processes of the same UID.

1. Open `black_present_open(uid)`. Register once two or three RGBA8 `AHardwareBuffer` of the same size, with one layer and `GPU_SAMPLED_IMAGE | COMPOSER_OVERLAY` usage in addition to render usage. Use a different buffer per index.
2. After recording the frame, `black_present_submit` sends the index and an Android sync descriptor. The producer keeps ownership of the descriptor. Pass `-1` only if the write has finished.
3. `black_present_wait` returns the presented index, the previous index and the connection state, and a snapshot of the controller with XInput bits. Before writing to the previous index again, wait on its `release_fd` and close it or import it as a GPU semaphore. The value `-1` indicates that the read finished.
4. To change the size, wait for every submitted frame, call `black_present_resize`, destroy the old buffers and register new ones of the new size. `black_present_resizable` tells whether the application at the other end supports it. With one that does not, `ResizeBuffers` returns `DXGI_ERROR_UNSUPPORTED` to the game.
5. Close with `black_present_close`. If the surface is lost, discard the session and its buffers. Open a session with new buffers when the screen is available again.

The screen and controller test writes directly into the buffers with OpenGL ES. The producer API and the presenter do not depend on OpenGL ES. The compositor receives the same buffer without any pixel reads by the CPU.

## Test between processes of different applications

The optional variant `android/build --lab` generates `target/display-lab/Black.apk`. It uses the same DroidDeck Black identifier. This variant adds the INTERNET permission for local TCP and a provider that accepts requests from the UID of the Android console. The ordinary APK omits both.

Install the variant, keep it in the foreground and run `tools/lab-test "$SERIAL"` with developer control available in DroidDeck. The test verifies the hash of the installed APK, authorizes one local connection per run and agrees on ephemeral keys with Noise KK. The authorization expires after 15 seconds. The producer runs an x64 test PE and sends Direct3D 11 drawing batches. The receiver translates the DXBC shaders, draws with Vulkan and returns the XInput state. Swiping a finger on the left half and pressing the right one allows checking the axis and A. Without that interaction the corresponding bits remain at zero.

The Direct3D 11 path transmits programs and resources when they are created. It allows switching programs, updating geometry, indices and constants, sampling 2D textures with mip levels, arrays and cubes, and executing texture copies. Compute supports two- and three-dimensional RGBA8 textures. Drawing can sample the results on the GPU. The receiver returns to the guest the data of intermediate textures when the guest requests their readback. The session keeps the game installation and the Steam credentials outside the APK.

The format of the Direct3D 11 messages changed. Use the producer and the lab APK from the same build. The battery of [Mac tests](../docs/mac.md#direct3d-11-across-processes) covers these operations. Repeating them on the Legion is still pending. The [GPU event and timing queries](../docs/mac.md#direct3d-11-gpu-queries) can return to the producer along with the controller state. Timestamps require support from the Vulkan adapter.

## Local presentation with Direct3D 12

`BLACK_PROBE_D3D12=1 android/build` generates `target/display-d3d12/Black.apk`. It changes the third button to run `probes/present12.c` with the same surface and the same input channel. This test supports one direct queue, DXGI with two or three RGBA8 buffers and fixed-size presentation. After finishing 1,800 frames it returns `0xd1200708` without a controller or `0xd1270708` after detecting the connection, the A button and an axis.

## Presentation from another process with Direct3D 12

`BLACK_PROBE_D3D12=1 android/build --lab` generates `target/display-lab-d3d12/Black.apk`. After installing that DroidDeck Black APK and opening it, run `BLACK_PROBE_D3D12=1 tools/lab-test "$SERIAL"`. The test starts a trial PE from the external process. Touch the surface during drawing to verify the axis and the A button through XInput.

The receiver verifies the DXBC programs with Black's translator and reuses the geometry and the drawing states. List execution and presentation go separately so that the application can wait for a signal before presenting the first frame. Commands and input events are sent. The output pixels only come back when the program requests a readback copy. The presentation session does not include Steam credentials.

With that same Direct3D 12 lab APK, `BLACK_TEST_TEXTURED12=1 tools/lab-test "$SERIAL"` prepares the 1,800-frame texture program. Three image uploads are expected, 199,680 bytes of texels and a return value between `0xd1300708` and `0xd1370708` depending on the recorded input. This path has been checked [in two processes on the Mac](../docs/mac.md#direct3d-12-presentation-across-processes). It remains to be validated on Android.

With `BLACK_TEST_FILTER12=1 tools/lab-test "$SERIAL"`, the program draws into a BGRA8 texture and uses a compute shader to swap red and blue while writing into another RGBA8 texture. It then draws the result on screen. The 1,800 frames must require two image uploads totaling 32 bytes of texels. The expected return value is `0xd1400708` without input or `0xd1470708` with connection, A button and movement of an axis. The [cross-process tests](../docs/mac.md#intermediate-surfaces-across-processes) were run on the Mac. This path has yet to be tested on the Legion.

The receiver supports one vertex stream with up to 16 attributes, one instance per draw, geometry buffers of up to 64 MiB and batches of up to 32,768 commands and 8 MiB. CPU uploads can share the list with drawing or compute. Readback operations on surfaces and on the RGBA8 presentation buffer return up to 128 MiB of texels per list, in order and after the GPU completion signal. The [readback test](../docs/mac.md#texture-readback-from-the-game) runs on the Mac. RGBA8 and BGRA8 drawing targets and RGBA8 compute targets support one mip level. The receiver cache holds 256 entries and up to 256 MiB of texels. Surfaces that only exist in the receiver are kept between submissions while they have references. The protocol changed along with the receiver. Use the APK and the producer from the same revision.

With the matching lab APK installed, `tools/legion-cycle SERIAL hades --display --wait-idle --game-args hades=/MSAA=false` starts a test with Steam. It checks the `com.danielg.droiddeck.black` package and the APK hash before requesting the session. The foreground is requested when the engine's offer is received, and the connection requires the usual single-use authorization. Without `--display`, the cycle tests remain offscreen. Use the same revision for the engine and the receiver.

The D3D12 receiver accepts BC block uploads, R8 and RG8 channels, floating-point RGBA16 color and D32 depth views. Linear and sRGB views of a compatible image share the content. Transmitted geometry is limited to the formats and streams supported by the lab.
