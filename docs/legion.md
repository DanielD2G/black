# First test on the Legion TB323FU

December 12, 2026. ARM64 console binary, run from a temporary directory. No application was installed or updated. The copies of the executables were read without altering the Steam library. The experimental AVX mode was active. The startup tests do not measure FPS.

| Program | x86 instructions executed in ARM64 blocks | Observed result |
| --- | ---: | --- |
| Windows test from the repository | 213,027 | Returned 0x6302f898, checked separately |
| Castlevania Belmont’s Curse | 146,980,881 | Steam does not find the client and asks to open a Steam URL |
| Hades II, Ship | 84,409,572 | The same Steam request |
| Ghost of Tsushima DIRECTOR’S CUT | 6,859,310 | Reached the first thread request through `_beginthreadex` |

Loop repetitions are counted. The column excludes special operations that the dispatcher resolves. The Steam result was also checked in the host call trace. Black stops before launching an external process. Ghost's startup depends on the clock, so the count can vary.

## Performance

Eight passes per case, in A B B A A B B A order. Each pass starts with an empty block cache. Execution is timed from TLS and the entry point, including compilation. File loading, initial mapping and the later comparison are outside the timed section. The first pass records the clock readings that the program receives and the other seven replay them. Registers, guest memory bytes, memory windows, final address, number of calls and stop cause are compared. The internal budget of remaining blocks is excluded.

| Program and measured change | Control in µs | Optimized in µs | Medians in ms |
| --- | --- | --- | --- |
| Castlevania, block linking | 521050, 480486, 479386, 480591 | 122581, 121099, 121985, 123152 | 480.5 → 122.3 |
| Hades II, block linking | 352759, 317103, 313796, 314073 | 99156, 101386, 99072, 99339 | 315.6 → 99.2 |
| Ghost, continue after writing data | 1455785, 1534442, 1380697, 1425877 | 344868, 367898, 367292, 358360 | 1440.8 → 362.8 |

The three cases matched in all eight passes. In Ghost, compiled blocks dropped from 253,750 to 57,018. Enlarging the cache from 4,096 to 16,384 entries before this optimization barely reduced compilations on the host. 4,096 entries are kept.

In the first two cases the comparison ends when Steam is requested. In Ghost it ends just before the first thread is created. Each comparison measures a change inside Black and only holds for the part that was executed. No performance comparison with DroidDeck was made.

## Second test on the same device

The compute executable still gave `0x6302f898`. Castlevania and Hades II stopped at the same Steam request with the same counts. Ghost started three secondary threads and performed six context switches. It read the version from the resources of its own PE. It stopped at `CreateDirectoryW` after 6,890,212 instructions and 3,736 calls to imported functions. The test still has no write access to the device file system from the game.

The synchronization program checked the thread identifier, TLS, the last error and the wait on an auto-reset event. There were four context switches and the result was `0x2a`. Threads are cooperative and these tests do not measure scaling across cores.

The x86-64 Windows graphics program used Direct3D 11 to apply two colors to a 127 × 65 texture on the Adreno 840. After each clear, it requested a read copy and checked all 8,255 pixels. It returned `0x407e` (16,510 checks). It uses Android's Vulkan driver. The result verifies that sequence of off-screen operations. No game got as far as generating a frame.

## Grouping blocks in the JIT pages

The `--compare-pages` mode keeps block linking and continuation after data writes enabled. The control reserves executable memory per block. The variant groups blocks aligned to 16 bytes until a system page is full. The same breakpoints and the A B B A A B B A order were kept. All 24 runs matched their respective controls.

| Program | Control in µs | Grouped in µs | Medians in ms | Memory reservations during the test |
| --- | --- | --- | --- | --- |
| Ghost | 384505, 382626, 395484, 340365 | 270497, 295245, 300453, 284459 | 383.6 → 289.9 | 57,018 → 14,651 |
| Castlevania | 138302, 121725, 122214, 120772 | 119438, 119382, 118323, 118967 | 122.0 → 119.2 | 1,836 → 271 |
| Hades II | 115287, 102109, 100904, 101709 | 98049, 97247, 97316, 97231 | 101.9 → 97.3 | 1,323 → 200 |

In Ghost the median of this section dropped by 24.4%. The other two differences are smaller and there are only four samples per variant. The accumulated `mmap` calls of the JIT are counted. Peak memory was not measured. The initial comparisons correspond to commit `4ec2903`, before grouping.

## Startup log

With Black's temporary folders and files, Ghost wrote its own startup log. In the isolated run it reached `SteamAPI_RestartAppIfNecessary` with 6,912,335 instructions, four threads and six context switches. The other games again requested that Steam be opened. These runs from ADB do not have access to the application's Steam session.

## Test launched by Steam on the Legion

We used the client of the existing DroidDeck installation in offline mode. Black's launcher queried the library and the client launched each title with its own Steam identifiers. Inside the ARM64 process, Valve's library opened a channel to the client, obtained the user of that connection, checked the game identifier and confirmed the subscription. The game ran with Black's translator. No APK was compiled or installed.

| Game | x86 instructions in ARM64 blocks | Last observed operation |
| --- | ---: | --- |
| Castlevania Belmont’s Curse | 146,981,330 | The Windows startup requested to open Steam with `ShellExecuteA` |
| Hades II, Ship | 84,410,021 | The same request to open Steam |
| Ghost of Tsushima DIRECTOR’S CUT | 6,913,046 | Requested `SteamAPI_RegisterCallback` after connecting four interfaces |

The recursive relaunch of Castlevania and Hades II was prevented. The client discovery that their Windows executables expect still has to be implemented. In Ghost, startup reached `SteamAPI_Init` and obtained the interfaces `STEAMAPPS_INTERFACE_VERSION008`, `SteamUser023`, `SteamUtils010` and `SteamFriends017`. Black translates a subset of their methods and stops execution when it finds a pending one. Four threads and six context switches were observed. The next step for Ghost is to register and dispatch Steamworks events to the game's x86-64 functions, with the Windows data layout and calling convention. Resource loading and the initialization of the game's graphics have not been reached yet.

At the end it was verified that all three launch options were empty, that the client was still in offline mode and that no test directories remained on the tablet. The counters show the program's path in that run. They cannot be used to estimate the compatibility percentage or the frame rate.

## Reading game files and Direct3D 12

The Legion passed 34 unit tests and the four test executables. The Direct3D 12 program checked 15,423 pixels in a 97 × 53 texture on the Adreno 840. It did two clears with different colors and one transfer with a pattern that the program writes after closing the command list. The texture received rows with a 768-byte pitch and returned rows of 512. The result was `0x3c3f`. The round-trip transfer uses one Vulkan submission and one wait. No frame was presented on the screen.

With the offline Steam session, Castlevania and Hades II found the client process and read its installed Windows library. Both reached the original limit of 50 million blocks. When that limit was raised, Hades II got as far as requesting a memory read at the base of the Steam module after 1,913,711,890 instructions in translated blocks. That address still has to be backed with the library image.

Ghost registered callbacks and queried the Remote Play, storage and statistics interfaces through the real client. It reached the `crs_start_handler` call of the `crs-client.dll` library installed with the game after 6,941,189 instructions and 4,554 calls to imported functions. It has not started rendering yet. The unit test of the callback receiver verified the delivery of an event and the removal of a single-call result. Both paths still have to be validated with events from the games.

## DLLs, memory permissions and synchronization

The two `tools/check-dll` executables returned 42 on the Legion. They check the relocation of a library whose preferred address matches that of the executable, symbol resolution by name and ordinal, loader notifications and thread-local storage. To repeat the run on the device, after compiling the examples the following can be used.

```sh
BLACK_TEST_DLL=target/library-probe/Check.dll tools/android-test "$SERIAL" target/library-probe/{static,dynamic}.exe
```

A test executable also loaded the UnityPlayer library from the local installation, completed DllMain and found UnityMain by name and by ordinal. The test returned 42 after 375,486 instructions and 2,950 system calls. It did not invoke UnityMain.

The JIT now distinguishes the code range of the executable from those of each DLL. To check the effect, the `tools/check-windows` example was compiled and run with the versions before and after the change in A B B A order. Each group consists of one warm-up pass and five measurements. The medians correspond to ten runs per version on the Legion, before adding the control of read-only pages of the main image.

| Variant with 35,000 iterations | Before in µs | New in µs | Returns to dispatcher | Result |
| --- | ---: | ---: | --- | --- |
| No DLL | 539 | 561.5 | 3 → 3 | `0x48c678d9` |
| With DLL at a high address | 31,362 | 1,583.5 | 70,012 → 13 | `0x48c678d9` |
| With the same DLL and code writes | 33,509 | 1,296 | 70,023 → 21 | `0x8987835f` |

The variant without a library was somewhat slower. The other two avoided having each stack write interrupt the execution of translated code. All three results and the instruction counts matched the controls. The times include DLL loading where applicable and do not represent game frames.

## DXGI and DroidDeck Black

The Legion passed all seven tests of `tools/android-probes`. The program that enumerates the adapter sees an Adreno 840 with Vulkan 1.4.295 and creates D3D11 and D3D12 devices on the same adapter. The catalog comes from Vulkan. The 1920 × 1080 screen that DXGI exposes is virtual.

DroidDeck Black was installed in a separate package. The x64 Direct3D 12 program executed 250,363 instructions and 60 API calls, presented a texture with the test pattern and returned `0x3c3f`. Android prevented the Steam process from connecting directly to the presenter of another package. The integrated graphics test runs in two Black processes and does not require access to Steam. The games' path still has to be connected to the Android screen and input.

In the authorized real Steam session, Castlevania reached `RoInitialize` and `CommandLineToArgvW` inside UnityPlayer. Hades II initialized semaphores after authenticating the startup. Black informs both programs of the limits of the guest environment. In particular, it does not yet support starting Windows helper processes.

## Startup and sparse memory

In the synthetic startup test, contiguous translations, call targets and the continuation of string operations were grouped. The cold median went from 46,843 to 10,516.5 µs with the same result `0x85c0605e`. With the code already translated, the medians were 2,852.5 and 2,861 µs. Four groups were alternated in ABBA order, discarding the first run of each group. Both programs are generated with `tools/check-startup`.

With an index by 64 KiB segments, eight pairs of runs of the sparse access program pinned to core 7 gave these medians. With no additional regions, 359.5 and 364.5 µs. With 64 regions, 4,504 and 2,907 µs. With 1,024 regions, 33,576.5 and 7,616 µs. Without core pinning the run with no regions varied more and there were regressions of 10 and 19.5%. The game tests let the system choose the core.

The virtual reservation of the Black process keeps the base of guest memory stable and avoids copying the whole image as it grows. Physical pages are assigned when they are used. Ghost got past a 548 MiB allocation and reached eight guest threads. The engine still uses a single ARM thread to run them.

## Continuous Direct3D 11 presentation

The x64 program drew 1,800 frames per run at 960 × 540 and returned `0x70708` in the four runs with touch input. In ABBA order 74.75, 81.88, 77.91 and 73.55 FPS were measured. Android changed the panel refresh rate during the test. The 95th percentile of the interval observed by the compositor was 17 ms in all four runs. In A, 1,800 distinct presentation times were recorded and in B, 1,799. Mode B lets the CPU prepare one frame in advance and can delay the gamepad reading by one frame. This test does not measure the FPS of the games. No physical gamepad was connected.

## Shader execution and windows

The ten x64 tests of `tools/android-probes` returned the expected codes. The D3D11 texture test validated 12,288 pixels across three passes, with constant and filter changes. The geometry test checked 18,432 pixels after 24 draws with 16-bit and 32-bit indices. A separate executable updated an index so that it pointed outside the buffer. Black rejected the draw. `target/user32.exe` and `target/display.exe` were also checked on Android, with x64 callbacks, cross-thread messages, timers and monitor queries.

The Hades II test with the authorized Steam session reached six threads and enumeration by GPU preference. The game asked for `IDXGIFactory6`, read `IDXGIAdapter4::GetDesc3` and requested the creation of a Direct3D 12 device with feature levels 12.1 and 12.0. When both calls were rejected, the game reported that it could not initialize the renderer. In Vulkan the Adreno 840 advertises eight color render targets, 2,048 image layers and up to 1,024 invocations per compute workgroup. Those properties on their own do not guarantee any Direct3D feature level.

In the static analysis with `tools/check-coverage`, the AArch64 emitter accepted 835,942 of 836,142 instructions of Hades II, 3,611,908 of 3,655,112 of Ghost and 5,768,361 of 5,773,101 of UnityPlayer. The new SIMD operations include horizontal adds, packed shifts by immediate, unsigned multiplication and VEX scalar operations. The UnityPlayer sample covers the engine. The Castlevania executable was excluded because only 13 function ranges were fully decoded.

## Startup from Steam and graphics execution on the Legion

The DroidDeck Steam client confirmed ownership and installation on each launch. Black ran the x64 files from that session. At the end, the launch options and the removal of the temporary directory were checked. No copies of the games or their libraries are included.

- Castlevania opened 22 threads and created a Direct3D 11 device from Unity. The test detected a pending call to `ClearState`. The state probe covers the context reset and the device release.
- Hades II reached 6,150,049,342 instructions in the experimental Direct3D 12 profile. It created a queue and several synchronization fences, recorded and closed a list and stopped when requesting a second allocator.
- Ghost of Tsushima used Steam's C++ runtime and the controller exposed by Vulkan. After SetupAPI and the registry were connected with DXGI, it identified the Adreno 840, queried the video memory and requested Shader Model 6.6. The query for that feature failed after 180,209,445 instructions, with 71,535 compiled blocks on eight threads.

The static sample grew by including Castlevania's GameAssembly. The ARM64 emitter accepted 835,942 of 836,142 decoded instructions in Hades II, 3,613,774 of 3,655,112 in Ghost, 5,770,265 of 5,773,101 in UnityPlayer and 11,564,435 of 11,565,779 in GameAssembly. The set adds up to 21,784,416 of 21,830,134 positions. That measurement excludes the functions that the analyzer could not walk. It also does not validate the semantics of the blocks or of the invoked APIs.

With `BLACK_PROFILE=1`, three Castlevania runs up to the same wait gave 2,461,522,566 instructions, 367,758,321 dispatches and 35,614 compiled blocks. By restricting invalidation to modified ranges, flushes per external call dropped from 57,145 to 26,462 and dispatcher entries from 3,838,903 to 3,132,967. A second position to resolve collisions reduced the latter from 222,024 to 49,110 and left 2,958,809 entries. The individual times with instrumentation were 3,059,733, 2,683,121 and 2,730,470 µs. A series without instrumentation is still needed to estimate the time difference.

In the lab variant, the Direct3D 11 triangle sent from the external process completed 1,800 frames with Vulkan. The connection, the A button and one XInput axis were checked through touch input. The program returned `0x70708`, with an average of 84.75 frames/s, a p50 of 16.25 ms and a p95 of 17.25 ms. The screen changed refresh rate during the test. These figures belong to the probe. None of the three games has presented a verifiable frame.

## Direct3D 12 presentation, DXIL and new startup points

The x64 local presentation program drew 1,800 frames in each mode on the Legion screen. In B 74.7 frames/s were measured and the return code was `0xd1200708`. Two brief taps were not registered. In A 76.5 frames/s were measured and the return value was `0xd1270708`. The sustained press changed the position and color of the triangle. The program observed connection, the A button and axis movement through XInput. Without enough repetitions to compare the modes. Input was by touch and no physical gamepad was used.

On the same device, the DXBC 5.0 and DXIL 6.6 variants of the draw program checked 36,864 pixels each. Both returned `0x9000` after 1,172,866 instructions and 121 calls. On the ARM64 Mac, with eleven samples of 2,000 pairs, the median translation and linking time of the shader pair was 18.09 µs for DXIL and 2.25 µs for DXBC. Current DXIL coverage is limited to basic arithmetic, vertex and pixel inputs and outputs with linear control flow.

The Direct3D 12 transfer test on the Legion returned `0x3c3f` both with a single list and when the write and the copy were split into two lists. The extended variant verifies two allocators, queues, events, fences, independent upload buffers and nested maps. The buffers are reserved in the x64 process memory and the Vulkan page is obtained when a transfer or a draw is included. Direct queues share the physical queue. Waiting on a future fence that has not been submitted yet is still not implemented.

- Hades II advanced from the second list to the memory layout queries and to the reservation of a first 8 MiB buffer. The next call asked for another buffer.
- Castlevania got past the format and GPU timing queries, buffer creation, private data and a conversion of two double-precision values to integers. After 2,466,565,938 instructions it asked for a 4 × 4 sRGB texture with three mip levels. An independent test already verified the whole chain, partial regions and BC1 on the Legion.
- Ghost of Tsushima passed the Shader Model queries in the experimental profile. Adapter enumeration by LUID and several command queues were checked. The game's log confirmed the initialization of Steam and DXGI. At 183,729,069 instructions, loading the launcher's background image failed and the process exited with code 1. The result of initializing DXGI does not prove that the game presented a frame.

## ARM64 code publication and external Direct3D 12 presentation

The x64 DLL startup test compiled 141,321 blocks. The 21 interleaved runs returned `0x2104efa7` after 1,695,768 instructions. With seven samples per variant, the medians were 680,258 µs and 70,657 mappings in the control, 551,066 µs and 411 mappings when grouping into 16 KiB chunks and 552,768 µs and 2,049 mappings with 4 KiB grouping. The 16 KiB variant was chosen. A later repetition with `tools/check-heavy` on the Legion gave 627,015 µs and 411 mappings. The test measures cold translation, with write and execute pages separated in time.

The Direct3D 12 PE was run from the external lab process with the standalone APK in the foreground. The receiver presented 1,800 frames at 960 × 540 on the Legion. The client measured 95.89 frames/s. The program returned `0xd1270708`, with XInput connected, the A button and movement of one axis through the touch screen. The test uses synthetic geometry. A physical gamepad still has to be tried. The three off-screen variants with two and three buffers, including the two at 1920 × 1080, returned `0xd1200708`.

With the authorized session, the game runs advanced to these points before presenting images.

- Ghost of Tsushima obtained two RGBA8 buffers, configured SDR through IDXGISwapChain4 and created the two render target views. It requested a third texture with shader write access at 183,893,543 instructions. The 144,248 code blocks used 1,964 mappings.
- Hades II initialized three BGRA8 buffers and the window association with DXGI. The quality request for the typeless BGRA format returned one level for one sample. At 6,150,037,958 instructions it requested another texture of that format to draw into.
- Castlevania created a texture with three levels and the shader resource view. At 2,466,830,926 instructions it asked for a 64 × 64 RGBA8 CPU-write staging texture.

26 x64 programs were checked on Android and three invalid inputs were rejected. 122 unit tests passed on Android and 130 on the host, with one skipped in each case. After each launch the empty Steam options and the cleanup of the temporary directories were checked.

## Unity transfers and texture creation

On December 12, 2026, before moving to local development on the Mac, 135 unit tests passed on the Legion and one was skipped. The x64 program `stage11` checked writing and reading with staging textures and returned `0x53544731`. `present11` completed 1,800 off-screen presentations and returned `0x708`. In Direct3D 12, `memory12` returned `0x4d454d31`. The rejections of an out-of-range copy, a released resource and an incorrect state transition were also checked.

Castlevania got past the 64 × 64 staging texture. After 2,466,991,198 instructions, 52,415 compiled blocks and 22 guest threads, Unity tried to create a 1 × 1 sRGB cube with six faces and initial data. Cube support and the auxiliary surfaces requested by Hades II and Ghost of Tsushima were later tested on the [Mac](mac.md). Those startups still have to be repeated on the Legion. The launch options were left empty and the temporary test files were removed.

## Tests of December 13, 2026

The Legion TB323FU ran 177 initial unit tests, with two skipped. The x64 PEs for modules, TLS, Direct3D 11 color blending, adapter, sRGB volumes and cube arrays returned the expected results on the Adreno 840. The authorized Steam session was reused with off-screen rendering, without replacing any application.

- Hades II created three BGRA buffers and their auxiliary image. DXGI reported 15,349 MiB shared against 11,238 MiB physical. When the shared part was limited to half of the guest's physical memory, the reading went to 5,619 MiB, but the insufficient memory warning remained. Exposing the available processors got past the initial check. The game logged the startup of graphics at 1920 × 1080 and the start of shader loading. It got past `CoGetMalloc` and asked for `InitOnceExecuteOnce` after 6,151,203,800 instructions.
- Ghost started with `-nolauncher`. The local reproduction of the five Direct3D 12 rejections identified an alpha blend configuration. After the fix the startup was repeated and those rejections disappeared. `CoCreateGuid` was reached through a Windows contract DLL.
- Castlevania got past the cube and volume textures, the SIMD string comparison and `CompareStringEx`. It stopped when writing 16 bytes with an instruction that has no alignment requirement. The address started six bytes before the boundary between two allocations with write permission. The problem was reproduced with 35 guest threads.

In the first test of `tools/legion-cycle`, DroidDeck closed Steam while preparing the second game. It was verified that the Hades II launch option was left empty. The coordinator now reads `returnAfterGame` and waits for the idle state when appropriate. The second cycle ran Castlevania and Ghost back to back, with restoration confirmed for both. These runs do not yet verify image presentation or the games' controls.

### Consecutive startups and preparation time

Castlevania's SIMD write was also reproduced with a minimal program that crosses two pages of a sparse reservation. Black merges compatible regions when the access fault occurs. Cases with the neighboring page protected keep the error. After getting past the initial limit of 500 million blocks, Unity requested the Direct3D 11 swap chain. Its first request for two buffers with frame waiting was rejected. The request was reproduced in `wait11`.

Hades II got past `InitOnceExecuteOnce` and `log2`, finished adding its shaders and requested its first blend configuration. The captured state was reproduced on the Mac. After independent blending with a single target was accepted, the rejection on the Legion moved on to DXIL block 16. Ghost got past the system version calls and asked for NTDLL's ANSI to Unicode text conversion.

The executable check and the creation of the temporary directory were combined, as were the transfer of the binary and that of the launcher. The tablet control process checks the start and finish markers every 30 ms. An independent check of the Steam restoration is kept. In two consecutive cycles with the three games, the times inside `steam-test` were as follows.

| Game | Before | After | Inside Black after |
| --- | ---: | ---: | ---: |
| Castlevania | 22.69 s | 18.11 s | 6.45 s |
| Hades II | 23.93 s | 19.51 s | 7.86 s |
| Ghost | 21.17 s | 16.38 s | 0.85 s |

One run per game and version was recorded with at most 1,200 million blocks. The stopping points also changed. These times exclude compilation and the Steam restarts between games. The observed difference of 13.79 seconds across the three launches needs more samples to estimate the usual saving.

### Check on the device on December 13

The Android test passed 215 unit cases and skipped two optional runs. With `tools/android-probes "$SERIAL" --reuse-pe wait11 blend12 blend11 threads modules registry gdi volume11-srgb cube11 copycube triangle66` the eleven PEs already tested on the Mac passed. The Mac set passed 113 cases. The cycle of the three titles took 134.84 s, including 16.14 s of compilation. The controller confirmed the three restorations of Steam options.

- Ghost got past the string conversion and the [native contract query](https://ntdoc.m417z.com/apisetqueryapisetpresenceex) of the implemented subset. It requested `CreateIoCompletionPort`.
- Castlevania obtained the presentation buffers and the frame wait. It requested an sRGB view over the RGBA8 target and a shader resource view. The first returned a format error and the second stopped execution.
- Hades II got past the metadata reading and the DXIL named type table. A Mac HLSL program of our own, `tinted`, reproduces the same rejection of `dx.op.cbufferLoadLegacy.f32`. In the game it appears in the vertex shader.

These results are from startup, without yet validating images of gameplay or interaction inside the titles.

### Constants, shader resource views and I/O events

218 unit tests were verified on the Legion with two optional runs skipped. The fourteen PEs selected with `tools/android-probes "$SERIAL" --reuse-pe iocp cbv66 wait11 sampleback11 blend12 blend11 threads modules registry gdi volume11-srgb cube11 copycube triangle66` passed. On the Mac all 116 PEs passed and 36 SPIR-V modules were validated. The `cbv66` and `sampleback11` runs verify pixel values computed with our own shaders.

The cycle of the three titles took 122.39 s. The repetition of Hades II and Ghost after the multiply-add and thread creation changes took 71.55 s. The five option restorations and DroidDeck's final IDLE state were checked.

- Castlevania created the shader resource view of the presentation buffer. Unity asked for another 1920 × 1080 texture, format 27 (typeless RGBA8) with combined use as render target and shader resource. The sRGB write view is also still pending.
- Hades II got past constant loading and the rejection of `dx.op.tertiary.f32`. The next stop was a DXIL constant in the vertex stage. The translator recorded 6,216,239,909 instructions in 8.16 s.
- Ghost passed the creation of the completion port and got as far as creating threads through the process contract. Black recorded 16 threads and the creation of the 1920 × 1080 off-screen swap chain. Thread 15 stopped when trying to read address 8.

No playable frame or title controls have been verified.

### Two-stage diagnosis

The Legion passed 219 unit tests, with two skipped, and the 15 PEs selected when `screen66` was added. The latter checked 36,864 pixels. In Ghost the relative address of the fault corresponded to `dstoragecore.dll`. The recent calls to fiber-local storage came from the same thread 15. The cause of the null pointer is still open.

In Hades II a single startup diagnosed two independent rejections. Both were reproduced with `project` and `screen` on the Mac. After the `AllResourcesBound` flag and the `SV_Position` input were implemented, the next startup advanced to the description of the constant buffer of the vertex shader and the `dx.op.discard` instruction of the pixel shader. The Black run took 7.835 s and the full launch 18.766 s. The controller confirmed the restoration of the Steam options in all three launches and the final IDLE state.

### Fragment discard in Hades II

The Android test passed 219 cases, with two skipped. The 16 PEs of `tools/android-probes "$SERIAL" --reuse-pe iocp screen66 cutout66 cbv66 wait11 sampleback11 blend12 blend11 threads modules registry gdi volume11-srgb cube11 copycube triangle66` passed on the Legion GPU and on the Mac. `cutout66` checks the discarded and visible regions in 36,864 pixels across three passes.

In the real Hades II startup the rejection of `dx.op.discard` was passed and `dx.op.sample.f32` was reached. The vertex shader trace clarified that the game's buffer occupies 128 bytes in `b0, space1`. The incomplete rows test solved another case of the same category. The correct space still has to be linked with the root signature, and registers with the same number in different spaces have to be told apart. 7.872 s inside Black, 19.418 s with the launcher and 31.442 s for the full cycle were measured. The option restoration and the return to IDLE were verified. There was no verifiable game frame.

### Color render targets in Unity and DXIL conditionals

The Legion with Adreno 840 passed 222 unit tests, two skipped, and the 20 selected PEs. Among them, `sample66` distinguished register spaces, `select66` covered conditionals in both stages and `attachment11` and `attachment11-swap` checked the linear and sRGB pixel values with off-screen Vulkan.

- With `9a3997e`, Hades II got past sampling and the access to row 7 of `b0, space1`. The next failure was reproduced in a local test with a DXIL select and a boolean constant. After both were implemented, the executable advanced to instruction 3 in vertex and a multi-block function in pixel. It took 7.951 s in Black and 19.996 s with the launcher. The first creation of a graphics pipeline is still pending.
- In Castlevania, Unity created the color texture, the render target and the shader resource view. Then it requested a 1920 × 1080 depth and stencil texture, DXGI format 19 and bind `0x40`. 6.477 s in Black and 18.232 s with the launcher were measured.
- In Ghost, thread 15 received a valid argument and read a non-null value in FLS slot 8. The access to address 8 happened afterwards, inside DirectStorage. The origin of the pointer still has to be identified.

Steam confirmed the option restoration in all four launches. No test reached gameplay.

### Depth, branches and loading diagnosis

The 229 active tests passed, two skipped, as did the 22 selected PEs on the Legion. `depth11` verified 8192 pixels, and `cast66` returned `0x9000` after verifying 36,864 pixels across three passes. On the Mac the 124 PEs, the 229 core tests and the 274 lab tests passed, with two skipped in each build. 50 SPIR-V modules and 19 Python tests were validated.

In the real run, `BLACK_TEST_SHADER_PAIR=1 BLACK_MAX_BLOCKS=1200000000 tools/legion-cycle "$SERIAL" hades ghost castle` used the usual test environment with the local CRT, Steam and off-screen Vulkan. Incremental compilation took 81 ms and the full cycle 115.013 s, including the Steam shutdown and startup intervals.

| Game | Launcher | Black | Last result |
| --- | ---: | ---: | --- |
| Hades II | 12.758 s | 8.152 s | Got past the two previous stages. The translation of `dx.op.isSpecialFloat.f32` in vertex failed. On the Mac the failure was reproduced with the recovered pair and the pixel stage was validated. |
| Ghost of Tsushima | 15.316 s | 0.989 s | The null pointer comes from an indirect read in the same block of DirectStorage thread 15. Its cause still has to be determined. |
| Castlevania | 11.505 s | 6.814 s | Created two depth views and called `OMSetRenderTargets`. Unity stopped when requesting `DwmGetWindowAttribute`. |

The restoration of the options of the three games was confirmed, with no pending recovery records. DroidDeck returned to IDLE. No playable frames or real controls have been verified yet.

### Second startup with the fixed Hades II pair

The Adreno 840 passed the 23 selected PEs, including `indexed66`. 231 unit tests passed and two were skipped. The previously rejected Hades II pair was translated, linked and validated on the Mac before using the tablet again.

- Hades II advanced to a pipeline state with depth enabled and DXGI format 40 (`D32_FLOAT`). `tools/check-pipeline12` reproduced that rejection on the Mac. 7.922 s in Black and 20.614 s with the launcher were measured.
- Castlevania passed the window bounds query and called the input registration and notification APIs. The pending import is `RegisterTouchWindow`. 6.621 s in Black and 18.191 s with the launcher were measured.

The full cycle took 73.948 s with 81 ms of incremental compilation. The options of both games were restored and IDLE was confirmed. Gameplay graphics and controls have not been verified yet.

### D32 test in Direct3D 12 and input registration

235 core tests passed, with two skipped, and 25 PEs on the Adreno, including both D32 depth tests. The cycle of the three games took 118.449 s.

| Game | Launcher | Black | Last observed point |
| --- | ---: | ---: | --- |
| Hades II | 12.463 s | 8.104 s | Got past the depth state validation. The next pair contains a `SV_Depth` pixel output that the translator rejects on the Mac too. |
| Castlevania | 11.469 s | 6.947 s | Got past the touch registration and stopped at `MapVirtualKeyExA`. The registration does not yet imply delivery of Android contacts. |
| Ghost of Tsushima | 15.314 s | 0.960 s | The diagnosis of the thread 15 exception places the origin in a read from the PEB in DirectStorage. It is still unknown which field it needs. |

The three launch options were restored. IDLE and a battery temperature of 39.3 °C were checked. Verification of game frames and controls is still pending.

### Depth written by the shader

The Adreno passed 26 PEs and 235 core tests, with two skipped. The `depth12-output` test checked 4096 pixels with depth written by the shader instead of the interpolated one.

Hades II advanced to the request for a 1284 × 724 texture of format 97 (BC7_TYPELESS) and sample count zero. It executed 6,225,233,427 translated instructions in 7.990 s of Black plus 12.903 s of launcher. The options were restored and IDLE was checked. The chip reports BC support. The views and the transfer of the texture still have to be validated.

### BC7, process parameters and keyboard test

On Ghost's first exit, Steam reported READY and the CDP control failed before confirming the temporary option. The recovery verified that the option was empty and the controller closed the session. CDP availability is now checked again after loading. If a response to a write is lost, the program queries the result before continuing and never duplicates the write or the launch.

In the `47e0513` cycle, 243 core tests (two skipped) and 32 PEs passed on the Legion. The three launches restored their options and IDLE was verified at the end. The full cycle took 125.879 s with 63 ms of incremental compilation.

| Game | Launcher | Black | Last observed point |
| --- | ---: | ---: | --- |
| Hades II | 12.552 s | 8.237 s | Passed the BC7 block. The next texture was a 1024 × 508 R8_TYPELESS with sample count zero. |
| Castlevania | 12.766 s | 7.279 s | After the keyboard, Unity requested `GetLongPathNameW`. |
| Ghost of Tsushima | 16.311 s | 0.997 s | The DirectStorage thread got past the null read and requested `AppPolicyGetThreadInitializationType`. |

The game runs are done off-screen. The pixel and gamepad tests are our own programs and are counted separately.

### Progress after checking the thread policy

The DirectStorage thread got past the initialization query. Ghost reached `CreateThreadpool` on the main thread after querying the CPU topology. 0.912 s in Black and 15.844 s in the launcher were measured. The exit left Steam on the menu and the wait for shutdown between games was interrupted. With the option already restored and only the menu active, the session was closed and IDLE was checked. Now, if the automatic shutdown wait reaches 22 seconds, the tool allows continuing only when the same Steam session and its menu with no other active application are confirmed again.

The other two titles were launched again separately. Hades II got past R8, requested small alignment and then reached `strpbrk`. Castlevania passed the long path query, detected a nonexistent symbol that Black was offering in bcrypt and then asked for the thread error mode. In the last joint test, 246 core tests passed with two skipped, along with the 38 selected PEs, including the search and thread isolation tests.

- Hades II advanced to the `strtod` decimal conversion on thread 3. The game executed 6,233,512,316 translated instructions in 8.014 s plus 13.367 s of launcher.
- Castlevania got past the error mode query and hit the limit of 1,200 million dispatches in 10.430 s of Black plus 12.510 s of launcher. The last recorded import was `HeapAlloc`.

Both restorations and IDLE were verified.

When Castlevania was repeated with `BLACK_MAX_BLOCKS=2400000000`, Unity advanced to `GlobalAlloc` after 1,638,781,347 dispatches and 7,611,654,758 translated instructions. It measured 12.133 s in Black and 12.260 s of launcher. The options were restored and IDLE was confirmed. Upcoming tests of this game need to exceed the previous limit of 1,200 million. No game frame has been confirmed yet.

### Thread pool waits and depth reads

With `13f1be4`, 255 tests passed on Android, with two skipped, and 42 test executables. In `threadpool`, a main thread and a worker completed 34 tasks with 12 context switches. The following three startup tests used the same limit of 2,400 million dispatches. The three restorations and the IDLE state were verified.

| Game | Launcher | Black | Last observed point |
| --- | ---: | ---: | --- |
| Ghost of Tsushima | 16.065 s | 0.952 s | Created the pool, set the maximum and asked for a wait with `CreateThreadpoolWait`. |
| Hades II | 12.680 s | 8.435 s | Passed the decimal conversion and asked for a texture view to read depth. |
| Castlevania | 12.525 s | 7.978 s | When querying the context of another thread, Black required an explicit suspension. This run stopped before the `GlobalAlloc` call. |

With `de5fcb4`, 43 PEs passed on the Legion, including `poolwait`. Ghost advanced to a C++ exception after a Direct3D 12 interface query. The cause is still open. Castlevania passed the context read and the previous memory point. It reached `RtlCaptureStackBackTrace` with 7,613,755,275 translated instructions, 12.363 s inside Black and 12.504 s in the launcher. A repetition of Ghost reproduced the same exception.

The `depth12-sample` test verified 4,096 pixels of a D32 texture read from a shader on the Legion, also with the read-only depth view active. The 44 selected PEs passed. Hades II got past the rejection of the depth view and reached a 960 × 540 color surface with format R16G16B16A16_TYPELESS. The launcher took 12.644 s and Black executed 6,236,169,579 instructions in 8.368 s. The restorations and the return to IDLE were confirmed.

### Stack and Direct3D diagnostics

With `8491dff` the isolated tree was verified in 73.32 s and its 143 PEs passed on the Mac. The incremental launch check on the same copy took 58 ms. On the Legion 261 native tests passed with two skipped, and 46 PEs. `hdr12` executed 75,444 instructions on Adreno and checked 3,072 pixel values. In this round the launcher and Black times were again separated.

| Game | Launcher | Black | Last observed point |
| --- | ---: | ---: | --- |
| Ghost of Tsushima | 16.574 s | 0.979 s | Rejection of ID3D12Device5 followed by a WIL exception. |
| Hades II | 13.147 s | 17.112 s | Got past the 16-bit color surface. It reached 9,085,689,497 instructions and exhausted the virtual file quota by repeating sampling warnings. |
| Castlevania | 13.114 s | 12.613 s | Passed the stack capture and threw an IL2CPP exception. |

In the later Ghost test 12 PEs passed, including the device version query. ID3D12Device5 returned success in the game, which created a list and received a rejection when requesting ID3D12GraphicsCommandList4. The four restorations and the return to IDLE were verified.

### First run with the extended command lists

With `511e398`, 266 Android tests passed, with two skipped, and the 50 selected PEs. The options of the three games were restored and IDLE was checked. The background cycle took 140.148 s including Steam startups and returns to the menu.

| Game | Launcher | Black | Last observed point |
| --- | ---: | ---: | --- |
| Ghost of Tsushima | 16.199 s | 0.966 s | The queries for ID3D12Device5 and ID3D12GraphicsCommandList4 returned success. It reached DeviceIoControl from DirectStorage. |
| Hades II | 13.064 s | 18.317 s | Got past the console limit and reached 9,503,740,500 instructions. The %g format was missing in __stdio_common_vsprintf. |
| Castlevania | 13.194 s | 12.609 s | The Il2CppExceptionWrapper exception was identified, and the stack confirmed the presence of two frames with the same C++ handler before returning to UnityPlayer. |

With a copy validated by `tools/check-staged --keep`, `tools/legion-cycle "$SERIAL" ghost hades castle --preflight iocp,printf,exception4,exception4-bad --wait-idle` uses a single reservation for the Android tests, the already compiled PEs and the games. A failed test cuts the cycle before starting Steam. `--wait-idle` waits for the automatic shutdown without changing the return setting. `--profile` enables the translation counters and must be measured separately. The log is kept in the physical path of `.local/cycles` even when the copy is discarded.

### Run with C++ exceptions and file control

With `000a2cd`, 278 tests passed on the Legion, with two skipped. The 53 selected PEs passed in 3.635 s using one transfer and one console session per group. The previous group of 50 PEs took 9.904 s with individual transfers. The two lists are different. The three Steam restorations and the automatic shutdown were checked before releasing the reservation.

| Game | Launcher | Black | Last observed point |
| --- | ---: | ---: | --- |
| Ghost of Tsushima | 17.004 s | 0.880 s | Got past DeviceIoControl and found the POPCNT instruction with source and destination RDX. |
| Castlevania | 12.797 s | 12.163 s | Executed two cleanups, two catches and their continuations in GameAssembly. The third exception reached a function record that refers to another record. |
| Hades II | 13.007 s | 19.959 s | Got past %g and reached 10,222,845,046 instructions. After a failed write it requested strerror. |

In the Hades II run the sample selection divides the initial value again when the first reduced attempt is also rejected. To check isolated startup options, `tools/legion-cycle` accepts `--game-args 'hades=/MSAA=false'`. The text is delivered on the guest command line only for that run. The next test has to verify its effect on the quality queries and on the game's progress.

### First creation of LaunchScreen in Hades II

At `134f61a`, 283 Android tests passed with two skipped, and 55 PEs in 3.847 s. The three restorations of the launch options and the IDLE state were confirmed. None of these startup points yet confirms a correct image or gameplay.

| Game | Launcher | Black | Last observed point |
| --- | ---: | ---: | --- |
| Hades II | 12.929 s | 16.366 s | With `--game-args 'hades=/MSAA=false'` it queried one sample, read game data, set the window to 1920 × 1080 and created LaunchScreen. A delay load failed. |
| Ghost of Tsushima | 16.099 s | 0.973 s | Executed POPCNT and created the off-screen Vulkan swap chain. A buffer creation failed before its GPU address was queried. |
| Castlevania | 12.755 s | 18.440 s | Completed the three C++ catches and their continuations. It executed 9,913,167,070 instructions before finding ROUNDSS. |

A repetition of Hades II with `--profile` identified the late request for steam_api64.dll after the session was confirmed. Two calls to strpbrk explained 177,476 of the 386,508 invalidations per import. 503,700 recompilations were recorded among 550,339 compiled blocks. The return to IDLE was confirmed.

### Startup with Steam delay load

With `3aeec6e` the 58 PEs on the Legion passed in 3.503 s. The 154.017 s cycle included the three launches, the restorations and the return to IDLE. No game reached its first presentation.

| Game | Launcher | Black | Last observed point |
| --- | ---: | ---: | --- |
| Hades II | 12.835 s | 14.251 s | With `/MSAA=false` it got past the Steam delay load and requested the v004 timeline interface. |
| Ghost of Tsushima | 16.053 s | 1.007 s | Created and mapped the 8 MiB upload buffers. The creation of a shader resource view failed. |
| Castlevania | 12.962 s | 12.327 s | Regressed at startup when GetProcAddress offered UnityPluginLoad in steam_api64.dll. It has to be checked that Unity ignores the DLL as a plugin and continues with IL2CPP. |

### Cache pressure and Steam requests

On the Legion `f9756d4` and `08bc63f` were alternated with the same `jitset.exe`. Nine pairs after two warm-up ones returned `0x12000`, 221,211 instructions and zero imports. The median of Black's internal time went from 334.831 to 51.455 ms. Compilations dropped from 73,741 to 6,147 and returns to the dispatcher from 73,741 to 66,010. Both temporary copies were removed. This CPU run does not measure frames per second.

With `08bc63f`, 292 native Android tests passed with two skipped, and the 61 selected PEs in 3.919 s. `--profile` was used on the three games with off-screen presentation. Each row includes the size of the active translation pages at exit. The recompilation counters discarded no samples. The three Steam restorations and the IDLE state were confirmed.

| Game | Launcher | Black | Compilations | Recompilations | Active pages | Last observed point |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Castlevania | 12.914 s | 17.796 s | 143,430 | 22,260 | 41,893,888 B | Unity ignored the missing entry. It completed the three catches in IL2CPP and created the D3D11 swap chain at 1920 × 1080. MUL was rejected in a DXBC shader. |
| Ghost of Tsushima | 16.486 s | 1.024 s | 124,709 | 5,819 | 12,582,912 B | Got past the RAW view and reached the creation of constant buffer views. |
| Hades II | 12.722 s | 13.625 s | 49,309 | 2,378 | 12,582,912 B | With `/MSAA=false` it connected Steam Timeline v004 and requested SteamUtils011. |

The previous profiled run of Hades II recorded 503,700 recompilations and 386,508 invalidations when calling imports. Here 2,378 and 208,350 respectively were observed. The cache, the string searches, the Steam handling and the stopping point changed. The isolated cache comparison uses the synthetic PE. None of the three games recorded a presentation.

### Run without profiling with SteamUtils011

With `7b31c51`, 293 Android tests passed with two skipped. The 13 selected PEs passed in 1.722 s. The full cycle took 155.706 s and the three restorations and the return to IDLE were confirmed. None of the three games got to present a frame.

| Game | Launcher | Black | Last observed point |
| --- | ---: | ---: | --- |
| Castlevania | 13.091 s | 17.056 s | Got past the MUL rejection. A DXBC signature requested a system value not yet identified. |
| Hades II | 13.226 s | 13.288 s | With `/MSAA=false` it connected SteamUtils011 and entered the preparation of a Direct3D 12 draw. The Vulkan resource binding failed with code −3. |
| Ghost of Tsushima | 16.148 s | 0.960 s | Got past the constant buffer views. The next caller asked for device slot 41, CreateCommandSignature, with a DRAW operation. |

### First off-screen presentations in Hades II

At `7265cee` a limit of 2,400 million dispatches was used without profiling. 295 native tests passed with two skipped, and 74 PEs on the Legion. The cycle took 183.422 s. Steam confirmed the three restorations and DroidDeck returned to IDLE.

| Game | Launcher | Black | Last observed point |
| --- | ---: | ---: | --- |
| Hades II | 13.321 s | 33.305 s | With `/MSAA=false` it reached 2,048 Present calls confirmed in Vulkan at 1920 × 1080 with three buffers. It hit the dispatch limit after 17,378,917,839 translated instructions. |
| Castlevania | 14.706 s | 17.513 s | The pixel shader that failed on the declaration of an indexable temporary, DXBC code 105, was recovered. |
| Ghost of Tsushima | 16.528 s | 1.153 s | Passed the creation of the command signature and ended up reading a null pointer when querying the description of a resource. |

Presentations are logged at powers of two. This figure does not establish how many distinct frames were drawn or the game speed. In a separate test with the same revision, the DroidDeck Black APK authorized the screen for Hades II. The remote path rejected a texture with DXGI format 97 before presenting. The launch options were restored and IDLE was confirmed.

To inspect the off-screen content, run `BLACK_TEST_FRAMES=1 tools/legion-cycle "$SERIAL" hades --game-args hades=/MSAA=false --wait-idle` with the same Steam environment. The capture is optional. The powers of two from 1 to 64 and frames 512, 2048, 4096, 6144, 7168 and 8192 are sampled when the GPU confirms completion. If the program is cut off before the notice, the last image may be missing. Only the available samples are saved in a new private directory under `.local/frames/`, as 320 × 180 RGB PPM. Do not use a run with captures to measure performance.

### Graphics memory diagnosis

With `8198d22` the 22 PE tests passed, including `indexed_ps` and `fetch_ps`. Hades II received E_INVALIDARG when creating 4 MiB texture heaps, 4 MiB alignment and flags 0x44. It continued until it hit the limit of 2,400 million dispatches with at least 2,048 presentations. Sending the samples to the host failed. In Ghost the rejection of the 0x84 heap of 0x7f0000 bytes was reproduced. Placing a 1920 × 1080 RGBA8 surface in the null heap returned E_INVALIDARG before the failure when querying the resource. The restoration of both options and the shutdown to IDLE were confirmed.

With `BLACK_GUEST_DEBUG=1`, the `compat XInput read` lines correspond to calls from the guest program. Disconnection, packet change and buttons read are distinguished, with a limit of eight changes per gamepad. The read on its own does not demonstrate a visible reaction.

To use the screen, build with `BLACK_PROBE_D3D12=1 android/build --lab` and install the DroidDeck Black lab APK in its separate package. `tools/legion-cycle SERIAL hades --display --wait-idle --game-args hades=/MSAA=false` checks the APK before opening Steam and brings DroidDeck Black to the front when it receives a screen offer. Authorization is still per run. The command does not install APKs or save screen images.

### Hades II loading screen on the Legion

With `5c5b35f`, 298 native tests passed with two skipped, along with the 80 selected PE programs on the Legion. The full cycle took 187.226 s. The options of the three titles were restored and IDLE was confirmed.

| Game | Launcher | Black | Last observed point |
| --- | ---: | ---: | --- |
| Castlevania | 13.980 s | 17.596 s | Got past the previous pixel shader. The second recovered shader uses integer outputs of the vertex shader and relative constant indices. XInput queried the four gamepads and received disconnected on this off-screen path. |
| Ghost of Tsushima | 16.683 s | 0.989 s | Got past CreateHeap, CreatePlacedResource and GetDesc. It reached SetResidencyPriority. |
| Hades II | 13.916 s | 34.051 s | With `/MSAA=false` and 2,400 million dispatches, four samples of the Vulkan image at 1920 × 1080 were recovered. |

Samples 1 and 64 were black. Samples 512 and 2,048 showed the Supergiant Games logo with differences in the loading bar. Five draw commands on intermediate surfaces and one on the final target were observed in each of these two samples. They are images generated off-screen by the Adreno. The menu was not reached and no gameplay was measured. In the separate screen run the BC7 rejection was passed and the receiver disconnected during loading after about five seconds without receiving commands.

### First real Hades II image on the Legion panel

Build `d5406ea` keeps the limits for establishing the connection and receiving partial messages. The authenticated receiver allows a pause of up to 30 s before the first byte of a new command. In the previous run the connection was lost during the initial load.

In the separate DroidDeck Black package, with `/MSAA=false`, the panel showed the Supergiant Games screen and the progress of the loading bar. The Steam floating window covered part of the image. The full captures and the log were kept only on the Mac, outside Git. Android's presentation component recorded 1,959 frames at 1920 × 1080. The median interval between frames was 12.25 ms and the 95th percentile was 18.25 ms. It is a measurement of the loading screen. Menu, controls and in-game performance are still missing.

The 40 s limit imposed by the run was reached, with exit code 124 and disconnection when the process ended. The restoration of the Steam option and the return to IDLE were confirmed. For long runs you can use `tools/legion-cycle SERIAL hades --seconds 120 --game-args hades=/MSAA=false --wait-idle` and also raise `BLACK_MAX_BLOCKS`. The limit of the individual run uses `BLACK_TEST_SECONDS`. The valid range is 1 to 1,800 s, with 40 s by default. The wait is split into queries of up to 600 s and the guest application is started only once. The incremental loop keeps its own limit of 25 s. A timeout exit interrupts the sequence of games. With `--wait-idle` and confirmed restoration, the return to IDLE is awaited before releasing the lock.

The optional off-screen captures now include frames 4,096 and 8,192, in addition to the previous four.

### Long load and GPU resources

On the Legion with `4c17713` and `/MSAA=false`, sample 4,096 of Hades II showed the loading bar near the middle. At 46.49 s of Black, with 3,087,403,589 dispatches, the creation of a 32 × 32 × 32 BGRA 3D texture failed. Ghost requested depth and stencil at 1920 × 1080 after getting past residency priority. The third shader recovered from Castlevania used `sample_b`.

The specific tests are `volume12` for creation, views and round-trip copy of 32,768 texels with aligned rows, `depth12-s8` and `depth12-s8-read` for depth, and `samplemodes11` for mip bias and gradients. Copying single-mip volumes stays on the local Vulkan device. The 3D sampling of the D3D12 shader, stencil comparisons and sending those formats to the screen receiver are still pending.

With `BLACK_LOAD_STATS=1`, the private log includes dispatches per thread, context switches and reads of installed files through ReadFile and fread. It excludes mapped pages. A sample is taken on thread switch or at exit, with an initial report at 2²⁸ dispatches and then every 2³⁰. Group 0 gathers the identifiers greater than 64. To compare the cost of the workers, the number of processors that the guest sees can be limited with `BLACK_PROCESSORS` from 1 to 64.

### Capturing several Direct3D 11 shaders

To investigate Castlevania off-screen, `BLACK_TEST_SHADER_BATCH=1 tools/legion-cycle "$SERIAL" castle --wait-idle` asks Black to return `E_NOTIMPL` and a null output when rejecting an identifiable DXBC shader. This allows recovering more than one example if the engine continues after the error. The report marked `diagnostic_shader11` is only for investigating the compiler. The normal run keeps stopping at the first rejection.

Each startup allows 32 attempts, 16 distinct shaders and 128 KiB. The files are validated before being written to `.local/shaders11`. To reproduce the set on the Mac, `tools/check-embedded-shaders --shader11` is used. On-screen tests, the interactive loop and the other games of the cycle are outside this mode.

### Loading profiles on the Legion

At `4ecfeb5` the three games got past their previous failures. Castlevania reached a shader with packed semantics. Ghost requested `CreateQueryHeap`. Hades II got past the 32³ volume and requested a 512 × 512 BC7 2D texture with six mip levels.

In Hades II the time up to that first BC7 rejection was measured, with the same Black executable, `/MSAA=false`, off-screen captures and load statistics. With the default count it was 45.96 s and 1,189,098 thread switches. With `BLACK_PROCESSORS=2` it was 36.00 s and 599,744 switches. The second reached the request with less data read and a different progress of the bar at frame 4,096. One sample per configuration does not allow attributing that difference to the full load. The default value is kept. The temporary option `--processors hades=2` of `tools/legion-cycle` applies the limit only to that game.

The first diagnostic capture of Castlevania at `a38c300` gathered the fourth and fifth shaders in a single startup. Ten rejections of the first and one of the second were received. When `CreateInputLayout` was called with a standalone input signature, the output signature was wrongly requested.

The `mips12` test compares 87,360 words across six BC7 levels, with upload in reverse order and reading in ascending order. `bc7_12-mip` selects the third level in linear and sRGB views and checks 4,096 pixels. `samplevolume12` verifies 3D sampling of two planes. Sending these resources to another process is still pending. The reservations for occlusion and timestamp queries are made in local Vulkan. Executing and resolving the queries is still pending.

### Textures in the DroidDeck Black receiver

On the Legion 31 tests passed with `7d806c4`. Ghost created a Vulkan pool of four timestamp queries and stopped at `pushfq`. Castlevania got past the five recovered shaders and reached the input element count. Hades II got past the six BC7 levels and asked for a one-dimensional BGRA texture of 512 texels as a render target. It had read 6,650,948,410 bytes in 48.82 s of Black execution off-screen. The three launch options were restored and the IDLE state was checked.

The `EXTENDED_TEXTURE` screen command sends an RGBA/BGRA volume or a complete 2D chain per resource and version. Each level starts at a multiple of four bytes, with no padding at the end of the last one. The receiver validates dimension, format, size, budget and order before making the data available to the shader. Direct download of those textures is still disabled. On the Mac, `tools/check-display12` checks two paths by reading back and capturing the final image. `samplevolume12-lab` uses a single upload of 1,024 bytes and `bc7_12-mip-lab` one of 2,688. Each image has 4,096 pixels.

### Input and CPU state tests

`layout11-extra` interleaves a color that the shader does not consume between the position and the texture coordinate. It also declares a normal in another stream with no buffer. The final image is checked with automatic offsets. `layout11-missing` requires a rejection that identifies the missing texture coordinate. The D3D12 input check still requires the same number of elements.

`line12` verifies 1,536 texels of two one-dimensional resources, with committed and heap allocation, render target views and copies in both directions. `line12-rtv` and `line12-srv` reject two-dimensional views over these resources.

The translator stores the result byte and the XOR of the operands in the same state slot to recover parity and auxiliary carry without rebuilding all the flags on every operation. The `pushfq` and `popfq` tests walk through the 512 combinations of the nine supported flags, arithmetic with and without carry and overlapping copies in both directions. Enabling single-stepping or alignment checking is explicitly rejected.

### 1D sampling in Direct3D 12

In local rendering, DXBC graphics shaders can read a 1D texture at the center of a Vulkan row, with a zero vertical derivative. `sampleline12` and `sampleline12-grad` check 4,096 pixels per test with linear and sRGB views. The second selects the second mip of three. Two other tests reject swaps between 1D textures and single-row 2D textures. Sending 1D to the receiver, array views, multi-mip render targets, indexed access, DXIL and compute are still pending.

### 16-bit attributes and timestamps

`layout11-half` and `layout11-normalized` use 12-byte vertices with a four-component position and two-component texture coordinates. Vulkan interprets the data as 16-bit floating point, or as signed normalized for the position and unsigned normalized for the texture. The vertex read capability of each format is verified when creating the first pipeline that uses it.

`query12-ticks` records three GPU timestamps and reuses the last slot. It compares the results in a readback resource and in a local memory one across three submissions. The last pool is released before the completion fence. Android uses the Vulkan result copy in the same batch. On the Mac, MoltenVK returned the previous timestamp when the index was reused, so the write batch is ended before resolving. The error tests include unwritten gaps, misalignment, limits and stale references. Occlusion queries, copy lists and remote presentation do not execute these operations.

### 1D sampling in DroidDeck Black

The sender and the receiver distinguish RGBA8 and BGRA8 1D textures from a single-row 2D texture by a bit of the opcode. Both must be updated. On the Mac, `tools/check-display12` checks the upload of 128 bytes, another of 448 with mipmaps, both invalid dimension crossovers and the use of a 512 × 1 render target. The latter is cleared, drawn with scissoring and sampled onto a 512 × 16 surface. 8,192 pixels of the receiver are checked and it is required that the guest neither upload textures nor read the pixels back.

### Startups on the Legion with d9b1860

311 Android unit tests passed with two skipped, and 49 PEs, including the timestamps, the 16-bit vertex reads and the 1D textures. Preparing the PEs on the tablet took 21.40 s. The launch options of the three games were restored and IDLE was verified.

| Game | Launcher | Black off-screen | First stop |
| --- | ---: | ---: | --- |
| Ghost | 16.24 s | 1.11 s | Got past `pushfq`. The shift of EDX by CL is decoded as `Sal_rm32_CL`. |
| Castlevania | 12.59 s | 17.71 s | Got past `CreateInputLayout`. Unity called method 21 of ID3D11Device, `CreateDepthStencilState`. |
| Hades II with `/MSAA=false` | 14.60 s | 53.45 s | Got past the 1D texture. It read 6,674,237,455 bytes before calling `ldexp`. |

The on-screen measurement used `29d6b1f` with the CRT binary scaling change and the same temporary Hades II argument. DroidDeck Black recorded 6,323 loading frames at 1920 × 1080, with a median of 12.25 ms and a 95th percentile of 18.25 ms. The bar was still advancing in the last capture. The Steam floating window was overlaid. The 94-second limit interrupted the channel (exit code 124), with no new diagnostic from the translator. The last guest sample was at 86.41 s. The menu, input and gameplay were not validated. The option restoration and the return to IDLE were checked.

`flags-math` uses the alternative shift encoding, checks the carry and calls `ldexp` from the CRT math library. `depth11-state` checks three 64 × 64 images with changes of depth test, depth write and face orientation. `rasterdraw11` compares two 128 × 96 images with face culling and a change of winding direction, also in the Mac receiver. D3D11 depth is still limited to the local path. Active stencil, active rectangular scissor, wireframe drawing, depth bias and disabling depth clipping are rejected.

### Direct3D 11 scissor and depth across processes

`scissor11` verifies 24,576 pixels with rectangle changes and restoration. The first rectangle is used for the only active viewport. The pipeline selection is preserved when the scissor changes. The screen path now allows binding a D32S8 depth target with one layer, level and sample. `depth11` and `depth11-state` check 20,480 pixels in total. Auxiliary color surfaces in the receiver and the stencil test when drawing are still pending.

The x64 `flags-math` test also checks the pointer outputs of `frexp` and `modf` together with the result in XMM0. Writes to memory watched by the translator are taken into account when validating cached translations.

### From depth state to the stencil test

At `8d6c15b`, 323 Rust tests and 57 x64 executables passed on the Legion. In the screenless cycle the Steam options of the three games were restored and IDLE was confirmed.

| Game | Launcher | Black | Last observed operation |
| --- | ---: | ---: | --- |
| Ghost | 16.64 s | 1.11 s | Got past the shift and called `PathCombineA`. |
| Castlevania | 13.46 s | 17.85 s | Configured depth and requested an indexed draw with stencil. |
| Hades II with `/MSAA=false` | 14.29 s | 52.46 s | Got past `ldexp` and called `HeapCreate` when opening the video with Bink. Frame 4096 showed the Supergiant loading screen. |

Hades II read 6,674,249,295 bytes with 1,545,465 thread switches. When `BLACK_LOAD_STATS=1` is enabled, the `compat load_schedule` line separates the effective switches by time slice expiry or wake-up notice, PAUSE, explicit yield, wait and exit. `lt64` counts slices of fewer than 64 blocks. `publish_us` measures the accumulated time inside the D3D12 presentation, including the receiver's acknowledgment if there is one. The rest of the graphics work and the later physical presentation are excluded.

`stencil11` reproduces the rejection of that Unity draw. On the Mac 36,864 pixels per path were validated, with changes of reference, masks and operation by face. The Vulkan key includes the operations and comparisons. The masks and the reference are dynamic. Auxiliary color targets in the receiver and visual verification of gameplay are still pending.

### First Castlevania presentation

With `15805c2` the Legion completed 329 Rust tests and 20 x64 executables. `rotate` produced the expected result in 26,995 µs with 240,002 thread switches. It is one pass with no reference comparison on the tablet.

| Game | Launcher | Black | Last observed operation |
| --- | ---: | ---: | --- |
| Ghost | 16.71 s | 1.08 s | Got past `PathCombineA` and stopped at `LAHF`. |
| Castlevania | 13.13 s | 20.34 s | Got past the stencil and executed one off-screen D3D11 `Present`. The second stage stopped at a geometry `Map`. |

Both options were restored and IDLE was verified. In that version the captures only included D3D12. The content of the first present and the response to the controller still need to be verified. The optional D3D11 capture uses the same RGB format and the same frame numbers as the D3D12 one. The copies happen before the swap chain image is rotated and are read when the Vulkan submission completes.

The `Map` rejection was reproduced on the Mac. The Legion log did not include the mode of that call. The mode diagnostic and partial writes of vertices and indices were added. The receiver also accepts an additional RGBA8 color target with format 27, 28 or 29, one layer, one level and one sample.

### Three launches with `2e9589a`

338 core tests and 25 x64 programs passed on the Legion. The Steam options of the three games were recovered and it was left IDLE.

| Game | Launcher | Black | Off-screen observation |
| --- | ---: | ---: | --- |
| Ghost | 16.97 s | 1.10 s | Passed `LAHF` and stopped at `GetFileTitleA`. The `paths` test now includes both variants of the API. |
| Castlevania | 14.58 s | 137.66 s | Got past `Map` with `WRITE_NO_OVERWRITE`. At least eight presents. The first frame had 32 of 57,600 pixels different from black. It reached the limit of 11,000 million blocks with a recurring exception in the creation of the Unity renderer. |
| Hades II with `/MSAA=false` | 14.69 s | 52.84 s | 6788 presents. The Supergiant loading screen was visible at frame 4096. A typeless R8 texture of 1472 × 960 failed, with simultaneous access and copy destination initial state. |

With `BLACK_LOAD_STATS=1`, the windows include the total of D3D11 presents and publish time. The first 16 and the powers of two include the timestamp. With `BLACK_GUEST_DEBUG=1` the first six handled C++ exceptions include the stack at the throw and, if the IL2CPP metadata is recognizable, the managed class. This diagnostic does not save the exception message.

The comparator `tools/compare-probes --serial "$SERIAL" --baseline PATH_A --current PATH_B --samples 21 target/rotate.exe` uses the tablet lock and requires IDLE. It alternates the binaries, discards two warm-up pairs and requires the same result, number of instructions and imports in all rounds. For 240,002 guest thread switches from `bd67f01` to `15805c2`, two series of 21 pairs gave medians from 51,320 to 30,930 µs and from 69,037 to 32,182 µs. The cost of this test varies with frequency and temperature. The effect in gameplay still needs to be measured.

### Diagnostics at `fa7d9a8`

On the Legion 342 core tests and 25 x64 executables passed. In 21 interleaved pairs against the same tree without the import or timer optimization, the medians of the 120,000 calls of `import-section` dropped from 58,771 to 49,668 µs. In `import-static` they went from 50,117 to 42,782 µs and in `import-dynamic` from 50,388 to 43,465 µs. The results, instructions and dispatches were preserved.

Ghost showed that the PlayStation runtime was missing, after 16.48 s of launcher and 1.15 s of Black. A private directory of redistributable libraries installed by the game can be provided through `BLACK_TEST_PROGRAM_DATA` for a Steam run or `BLACK_PROGRAM_DATA` on the Mac. The first requires an absolute path and only transfers DLLs to an ephemeral folder under the test directory. The hierarchy relative to ProgramData is preserved. The user profile is not read. On Mac a private PE checked the enumeration of the SDK directory, the loading of the original DLL, two exports and the unload after implementing `rand_s`.

Castlevania made seven presents in 39.45 s of Black. Captures 1, 2 and 4 were still almost black. The fourth exception originated in the validation of the Unity reflection atlas texture. The following revision supports RGBA16_FLOAT in D3D11 with a Vulkan support check. `hdr11` checks 4608 pixels on the Mac, locally and across processes. `shaderbuffer11` covers the storage of RAW, structured and indirect buffers and their views. Access from shaders, compute and GPU copy of those buffers remain pending.

Hades II showed the Supergiant loading screen on DroidDeck Black at 1920 × 1080 with `/MSAA=false`. It stopped when importing `strftime` with 3908 frames and 144.17 s of Black execution. Median of 30.25 ms and 95th percentile of 32.00 ms during loading. Publishing accumulated 23.80 s. The cause of the difference from the 12.25 ms of an earlier test has not yet been isolated. The options of the three games were restored and IDLE was verified.

### Detection of libraries in ProgramData

At `9253895` the core tests and 12 x64 executables passed on the Legion, including the HDR reads and the creation of buffer views. With the original libraries of the installer included with the game mounted read-only, Ghost advanced from the missing runtime warning to `FindFirstFileW` and `__stdio_common_vswscanf`. The launcher took 16.59 s and Black 0.91 s. SDK initialization has not been confirmed. The options were restored and IDLE was verified.

To repeat it, use `BLACK_TEST_PROGRAM_DATA` with the absolute path to the private copy of the DLLs, organized as in ProgramData. Run that game separately to limit the mount to its guest. The temporary directory is removed at the end and the Steam files remain intact.

### Three launches at `fb86a56`

354 Rust tests and 11 x64 programs passed on the Lenovo. The launch options were restored and IDLE was confirmed in each cycle. These are launch measurements with off-screen output.

| Game | Launcher | Black | Result |
| --- | ---: | ---: | --- |
| Ghost | 16.37 s | 1.11 s | Passed version parsing. Stopped at `mov ecx,fs`. |
| Hades II with `/MSAA=false` | 15.05 s | 50.56 s | 6,723 presents. Got past `strftime`. Frame 6,144 still showed the loading screen. Translation of a new pair of DXIL shaders failed. |
| Castlevania | 14.50 s | 81.72 s | 15,863 presents in 3,550 million blocks. The fourth exception stopped repeating. The frames sampled up to 8,192 still show only an indicator on black. |

With `tools/compare-probes --serial "$SERIAL"`, the median of `import-flush` went from 156.60 to 48.83 ms in 21 pairs and from 146.59 to 48.78 ms in 35 pairs against `9253895`. `import-static` varied +1.79% and −6.41% in those two series. The program results and the counts of instructions, calls and exits to the host matched. The duration of an off-screen present does not predict the frame rate of gameplay.

### Validation at `8eb0d69`

356 Rust tests and 9 PEs passed on the Lenovo, including `segments` and `math66`. Ghost got past the read of the FS selector and reached `version.dll!VerQueryValueA` after 1.06 s of Black. Hades II got past the previous shader pair, presented the loading screen and stopped on requesting the saturate operation in another pixel shader at 50.36 s of Black. Both cycles restored the options and ended in IDLE.

### Loading with `ffddf6c`

On the Legion the ARM64 tests and the eight control PEs passed. In Castlevania Steam initialization completed and there was one exception caught by IL2CPP on the way to manual event delivery. In 90.73 s of execution 19,661 off-screen presents were counted. The captures were still almost black. Hades II got past the saturate operation. At the last statistics cutoff, at 79.32 s of execution, there were 6,958 off-screen presents and 6,698,369,743 bytes read. At capture 6,144 it was still loading and the 98 s limit ran out. In both cases the Steam options were restored and IDLE was verified.

The optional capture adds samples at 6,912, 10,240, 12,288 and 16,384 to distinguish loading progress from static screens in long sessions. The total time of each cycle includes preparation and shutdown. The counts above do not measure the FPS of gameplay.

### Ghost at `327adaa`

On the Lenovo 366 Rust tests (two skipped) and seven PEs completed, including `loops66` and `half66`. Ghost got past the version query. 18.01 s of preparation and 1.01 s in Black up to a one-operand 8-bit multiplication were measured. The stretch reached went from 181 to 182 instructions emitted out of 182 on the Mac after covering that form. The coverage measurement ends at an indirect transfer.

The emission of one-operand [MUL](https://www.felixcloutier.com/x86/mul) and [IMUL](https://www.felixcloutier.com/x86/imul) was extended. The product of two bytes goes in AX and that of two words in DX and AX, preserving the rest of the registers. For 32 bits the ARM64 long multiply is used. The comparison with built-in extension checks overflow and carry. The `flags-math` PE verified on the Mac the extended register R9B, AH, the 16-bit memory operand and the two flags.

### Castlevania at `dbcba64`

373 Rust tests passed on the Legion (two skipped) and four PEs, with Steam client initialization confirmed. The next symbol requested was `SteamAPI_SteamApps_v008`. The resolution failed before the IL2CPP exception. 19,554 off-screen presents were observed in 94.87 s of the guest. Sample 16,384 had 31 non-black pixels in the 320 × 180 downscale. Steam returned to IDLE with the options restored.

Explicit accessors for available interfaces and queries of the [Steam C API](https://github.com/rlabrecque/SteamworksSDK/blob/master/public/steam/steam_api_flat.h) were added, reusing the active user. The C form returns the 64-bit identifier directly. The call through the C++ virtual table requires writing it to the buffer indicated by the caller. The ABI test verifies both paths and an invalid destination.

### Real Hades II menu at `dbcba64`

DroidDeck Black showed the Supergiant logo, the loading screen, the title at 10:50:30 ART and the animated menu with Play, Options and Quit at 10:50:38. `/MSAA=false` was used, with a 1920 × 1080 present on Adreno. The first frame recorded by the surface was at 10:48:23. The receiver counted 4,609 presents and 19.50 average FPS up to the cutoff at 260 s. It includes loading. The median was 30.50 ms and there were 1,834 samples in the last histogram bucket, so the 95th percentile is saturated.

The game reports audio disabled and there is a Steam window over part of the menu. D-pad presses injected from the Android controller and a touch on Black did not produce a visible change of option. No XInput queries were recorded. The PE imports the SDL2 controller API. The launch was restored and IDLE was confirmed. No gameplay was verified.

### Two launches with `bb9f955`

Ghost got past the byte multiplication and reached `ImageEnumerateCertificates` after 1.09 s of Black. The reader of [PE certificates](https://learn.microsoft.com/en-us/windows/win32/debug/pe-format#the-attribute-certificate-table-image-only) works on the original file without changing the read position. The operations support [filters and indices](https://learn.microsoft.com/en-us/windows/win32/api/imagehlp/nf-imagehlp-imageenumeratecertificates), [headers](https://learn.microsoft.com/en-us/windows/win32/api/imagehlp/nf-imagehlp-imagegetcertificateheader) and [data with verified size](https://learn.microsoft.com/en-us/windows/win32/api/imagehlp/nf-imagehlp-imagegetcertificatedata). Reading the table does not verify the signature.

Castlevania connected SteamApps008, SteamFriends017 and SteamInput006. The next pending symbol was SteamInventory003. In 92.13 s of execution 19,615 off-screen presents were recorded, still almost black. Accessors were added for the [SDK 1.61](https://github.com/rlabrecque/SteamworksSDK/blob/1b9765621f/public/steam/steam_api.json) versions that are requested from the Steam client. Each method needs its own translation. No inventory modification operations were implemented. Both cycles restored the launch options and finished in IDLE.

### Controller reading

The receiver returns a single additional sample when the screen is connected for Direct3D 11 and 12. The guest receives connection changes through WM_DEVICECHANGE, in addition to the state in XInput and the HID reports. The HID read supplies the current state even with OVERLAPPED, with no queue of changes and no HID rumble. `SDL_DIRECTINPUT_ENABLED` can be overridden in the guest environment. The default value 0 lets [SDL2 for Windows](https://github.com/libsdl-org/SDL/blob/SDL2/src/joystick/windows/SDL_windowsjoystick.c) get to XInput when DirectInput is not available. The optional test on Mac is `tools/check-sdl2 /ruta/privada/SDL2.dll`.

During an external session the Black touch screen acts as a controller. The left half moves the stick, centered at the midpoint of that half. The lower right area presses A and the upper one presses B. Two contacts can be combined. The physical controller remains available.

### Launch with a controller connected

Hades II with MSAA disabled got a first correct reading of the controller through XInput on the Legion. After 35 presents it stopped when interpreting a parenthesis after a percent sign in the CRT text output. The failure was reproduced on the Mac. The regression test verifies that punctuation in the standard format does not advance the arguments. Navigation still needs to be checked.

Ghost reached CryptVerifyMessageSignature after 1.05 s of execution and 17.15 s of launch. Castlevania requested SteamNetworkingSockets012 after resolving inventory. It recorded 19,552 off-screen presents in 90.04 s and 14.19 s of launch. Capture 16,384 still showed only an indicator on a dark background.

The BlackScreen telemetry records present intervals in windows of at least five seconds, with the maximum of each window. The summary keeps a resolution of 0.25 ms up to 1,024 ms. A percentile of −1 signals histogram overflow. Earlier measurements grouped everything above 31.75 ms in the last 32 ms bucket.

### Hades II with real navigation and AAudio test

At 087d84f the Legion showed the animated menu with MSAA disabled at 1920×1080. The Android test controller produced one down press and two A presses. XInput recorded 0x2 and 0x1000 with their releases. Play was highlighted, the saved games were opened and the first empty slot of the temporary storage was chosen. When loading the first scene, thread 3 was interrupted at RDSSPQ R10. There was no character control. It was reproduced with the fxsave PE, which now also verifies that RDSSPD and RDSSPQ with CET inactive preserve the whole register and the flags.

BlackScreen recorded 4,982 presents over 147.24 s. In the menu there were windows of 5.96 to 6.44 FPS. Slot selection dropped to 3.38–5.54 FPS and the transition reached 6,145 ms without a new image. The overall median of 12.25 ms and the overall 33.83 FPS are dominated by the logo. The 95th percentile was 163.75 ms.

At f757021 the standalone WASAPI test opened AAudio at 48 kHz in stereo. There were 39 callbacks, 7,840 frames sent and zero losses. When submissions were intentionally suspended for 300 ms, 10,880 frames were lost and the stream recovered. Both tests completed 32 events with result 0xaa000020. The samples were silent.

### Steam interface, game audio and certificates

Castlevania at f757021 connected SteamNetworkingSockets012 and SteamNetworkingUtils004. The next IL2CPP exception coincided with the query SteamAPI_ISteamUser_GetVoiceOptimalSampleRate. Frame 16,384 was still dark. At ce34ecd Hades II initialized the 48 kHz stereo AAudio output. The last diagnostic sample indicated 520,192 audio frames supplied, 5,381 callbacks and 128 missing frames. The run reached 1,052 presents before the scanf character set conversion on a loading thread. The trace alone does not prove audible sound or correct mixing.

The crypt32 verifier checks the encapsulated content, the signed attributes and the RSA signature of the message with SHA-256, SHA-384 or SHA-512. The synthetic test rejects mutations of content or signature. The certificate and its collection are kept separately. Validating the chain of trust and checking the PE hash against the signed content are independent operations that are still pending.

### Direct3D 12 profile

With `BLACK_LOAD_STATS=1`, the `compat frame12` lines separate the time to record commands, execute lists, publish the image and translate new blocks. They include totals of blocks, returns to the dispatcher and calls for the same window. The CPU measured is that of the translator thread. A window ends when 120 presents accumulate or at least two seconds pass until the next present.

The `compat pc12` samples count which blocks each thread executes between presents. The interval varies between 1 and 32,768 blocks to reduce periodic coincidences with the scheduler. Functions are grouped by the unwind information of the executable when it is available. The count indicates execution frequency. To estimate the cost of a change you have to compare the same scenes and measure again with sampling disabled.

### SDK loading and random number providers

Ghost at 6b0f6bb reached the SDK message verification with a length of 10,472 bytes, encoding 0x10001 and a parameter header of 32 bytes. The return 0x8009310b preceded the message E-001. On the Mac, both official modules contain a record of 10,472 bytes with an eight-byte header. The regression test accepts the record size when the pointer points to the message and the header matches. It rejects wrong headers, altered content and modified signatures.

Castlevania at d9faa90 connected the stats, video, remote play and timeline interfaces. The next untranslated call was CryptAcquireContextW after 11.12 s of execution and 12.76 s of launch. Its library first requests the Intel provider and then the default RSA provider. Black supports ephemeral contexts to generate system random bytes. It does not open private key containers.

With the same version, Hades II reached 5,925 presents on the loading screen with AAudio. It stopped at a masked vector load in FMOD. The coverage test on the Mac located four pending VMASKMOVPS instructions in the four ranges of the stack.

### Hades II with AAudio, Ghost signatures and Castlevania loading

On the Lenovo, Hades II with 743994f, 1920×1080 and MSAA disabled got past the FMOD instruction, animated the menu and recognized the three presses through XInput. The selection of Play, an empty slot and the loading transition were visually confirmed. There were audio dropouts. At 5f7bbcb, with the same presses 15 and 12 seconds apart, the execution of the Microsoft library reached the stack walk of a function with a termination handler. It still stopped before gameplay.

| Version | Play selected | Save selection | List execution CPU per frame in the selection |
|---|---:|---:|---:|
| 743994f | 5.69 FPS | 4.93 FPS | 37.66 ms |
| 5f7bbcb | 5.55 FPS | 4.84 FPS | 37.60 ms |

One pass per version does not demonstrate an improvement in menu performance. Sampling identified three functions of bink2w64.dll among those with the most activity. `tools/frame-stats LOG [LOG...]` calculates FPS using the sum of frames and of times between presses. It omits the windows crossed by a press and shows the discarded samples. The execution CPU time is included in the frame CPU time.

Ghost at 1b699df verified the primary signature of an SDK file, obtained its provider data and reached SteamNetworkingSockets012, index 24. A signer query returned no data and a request for an additional policy was rejected. It was not confirmed that the SDK finished initializing.

Castlevania at 1b699df completed 23,078 presents in 150.11 s of execution, with another 15.85 s of the launcher. The last sampled frame still showed the indicator on black. After loading advanced, two DXBC programs were collected and it stopped at the creation of a depth attachment with Vulkan code −2. Android denied reading global CPU statistics, but resource reads and presents continued.

Version 1b699df sped up the authenticated submission of graphics data. On the Lenovo, Hades II took 18.90 ms of CPU per frame executing lists during the Play selection and 21.64 ms in the save selection, against 33.37 and 37.60 ms at 5f7bbcb. The latter screen went from 193.44 to 175.74 ms of total CPU per frame, with 4.84 and 5.29 FPS in windows of 41 and 66 frames. The presses were further apart in the second test. The comparison still needs to be repeated to isolate the effect on FPS. Sampling attributed 7,822 of 16,844 samples during save selection to three functions of the video library. Loading ended in the same RtlUnwind failure.

### Execution of termination handlers, DirectStorage and Unity options

With e5372ca the Legion passed 434 native tests and the x64 programs `longjump`, `bits` and `exception4`. In Hades II, Play and an empty slot were selected with the controller on the DroidDeck Black screen. The complete windows recorded 5.91 FPS on Play and 5.39 FPS when selecting the slot. There were audio dropouts. The Microsoft runtime made two stack walks with one termination handler each. The next pending call during loading was `_ecvt`. A controllable scene was not reached.

Ghost at the same revision got past the creation of a Steam poll group and stopped at `GetProcessWindowStation` from dstoragecore.dll. The launcher took 16.06 s and Black ran for 1.05 s. The SDK query to the signature provider requested the first countersignature. Its timestamp had not yet been verified or returned. The independent request for an additional signature policy was rejected.

With a12190e 438 native tests and the three x64 programs above passed. The same bits executable returned `0x9c9018ce` in 33,866 µs against 49,543 µs at e5372ca. It is one sample per version. Castlevania got past the Vulkan memory error when preparing a depth attachment. The batch diagnostic run completed 26,229 off-screen presents in 204.64 s of execution, plus 19.39 s of the launcher. Frame 20,480 showed only the indicator. At 24,576 a selector and several golden options could be made out with 8,725 non-black pixels in the 320×180 thumbnail. Eight vertex programs with a conditional branch were rejected. The run ended on reaching the limit of 10,500 million blocks. Legibility checks at native resolution and controller navigation are still missing.

With optional capture enabled, six additional samples are taken between frames 20,480 and 65,536. `tools/frame-stats` also supports Direct3D 11 windows. In them it measures the CPU time spent in Present, which includes input processing on receiving the acknowledgment. The duration markers since launch are not used to calculate FPS.

### Start of gameplay and read deliveries

With 2b1b6b1 455 native Android tests and the x64 programs `decimal`, `longjump`, `bits` and `exception4` passed. In Ghost the certificate of the countersignature was found. The additional signature policy was still rejected. After 16.68 s of launcher and 1.08 s of Black, execution ended at `GetLastActivePopup` from dstoragecore.dll+0x268df. The stack return addresses agree with an assertion on completing a read twice in DirectStorage 1.2.2. The isolated reproduction on the Mac got two packets for one request when a manual notification was added to the immediate return of ReadFile.

In Hades II, with MSAA disabled for the test, the controller selected Play and an empty slot. The complete windows recorded 5.82 FPS on Play and 5.05 on the selection. Audio dropouts and a 5.84 s stall were observed. After the slot animation the screen stayed black. The game got past `_ecvt` and stopped at `strcoll` from exe+0x3224f0. The launch options were restored and IDLE was confirmed.

At a6dc8ae 468 native tests passed on the Lenovo and the PEs `collate`, `rmw-stack`, `rmw-sparse`, `bits` and `exception4`. Ghost got past the DirectStorage assertion, read 110,963,536 bytes and reached CreatePlacedResource at exe+0x41406c. The requested texture was 32×32 R16G16_UNORM with one level and 4096-byte alignment. The launcher took 16.41 s and Black 1.14 s. There was still no present.

### First Castlevania selector and Hades II loading

With a6dc8ae Castlevania presented 18,525 frames at 1920×1080. The on-screen intervals gave a p50 of 24.25 ms and a p95 of 36.50 ms, with a maximum stall of 17.42 s. The first legible selector appeared about 415 s after connection. Down moved the focus from the text language to the voice language. A long press of A allowed continuing with the initial values. The choice of the confirm button was seen. Pressing A ended the process. The log was cut off at 262,144 bytes before the exit reason, so it remains to be repeated with the complete report.

With 0fe7c91 476 native tests and the PEs `rg16_12`, `rg16_12-typed`, `bits`, `rmw-stack` and `collate` passed. Ghost got past the creation of the R16G16_UNORM texture. After seven copy commands it stopped when checking the texture state at exe+0x5007fd, without presenting images. 16.09 s of launcher and 1.14 s of Black were measured.

Hades II with 0fe7c91, MSAA disabled and without CPU sampling accepted Down and A in the menu and A on an empty slot. The menu was around 6 FPS. It got past `strcoll`. After the slot animation and a black screen, the animated introduction with subtitles and the game title was seen. It then stopped in ExecuteCommandLists from exe+0x2cbff because of the present texture limit. There were 7562 frames, a 5.93 s stall and audio dropouts. The speed at the end was from 4.31 to 5.25 FPS. No controllable gameplay. The restored launch options and the IDLE state were verified.

### Seven-level copies in Ghost

At e4b410c 480 native tests were run on the Lenovo and four PEs, among them `rg16_mips12`. Ghost passed the copy state check. The next failure occurred when creating with CreatePlacedResource a 64×64×64 R8_UNORM texture with one level from exe+0x4c991e. 110,963,536 bytes were read. The launcher took 16.98 s and Black 1.16 s. IDLE and the restoration of the options were confirmed. Still no game image.

With e4b410c and `BLACK_LAB_BUFFERED11=1`, without CPU sampling, the Castlevania selector appeared in the capture at 203.92 s. In the a6dc8ae test with sampling the first equivalent capture was the one at 414.75 s. Several conditions changed at once. With the selector visible, a stable 32–33 FPS were measured. A long press of A advanced to the selection of the confirm button and a short press of A led to CreateVertexShader from unityplayer.dll+0x90aaec. The signature kept a user output with no writes. The complete log made it possible to recover the shader. There were 21,861 frames on screen and a 13.27 s stall during loading, with no missing audio in the last recorded window. Options restored, IDLE confirmed.

### First Hades II scene

The 2642317 tree passed the 246 executable tests on the Mac. It was tested on the Lenovo before completing the translation of a new Ghost pair. In an alternated comparison against e4b410c, with two initial pairs discarded and twelve measured per program, the median of the per-pair change was −10.75% in `gpr-tables`, −12.08% in `bits` and −4.94% in `rmw-stack`. Every result was checked.

Hades II with MSAA disabled and CPU sampling recorded 8.01 FPS on Play and 6.56 on the selector. From frame 6386 to 6402, 390,130 bytes of geometry out of 285,235,034 bytes of combined views were selected and sent. In batch 7418 the cache had 61 entries and raised its budget to 512 MiB on needing 271,006,720 bytes. After the introduction the first scenario was observed. Before shutdown, windows of 4 to 6 FPS and more than 850 draws per frame were measured. Movement was not verified. The C++ exception at exe+0x2bfe3 came after rejecting a triangle state with MultisampleEnable active and a single sample. The 302,179-byte report arrived complete.

In Ghost 484 native tests and the five PEs passed, including the R8 volume and 3D sampling. It got past the read-only texture and requested one of the same size with ALLOW_UNORDERED_ACCESS at exe+0x413d15. No present. 17.20 s of the launcher and 1.13 s of Black were measured. In both games the launch options were restored and IDLE was verified.

### Validation of volumes and views

With ff4a649 493 native tests of the Lenovo and five PEs passed. The UAV views of the R8 volume, the copy of the 262,144 values, 3D sampling and the two draws with RAW buffers were checked. Ghost got past the creation of the writable volume. The next CreatePlacedResource at exe+0x413d15 requested 768×768 R11G11B10_FLOAT with render and write permissions. The launcher took 16.68 s and Black 1.10 s. 73 distinct graphics states were recorded, with no present. Launch options restored and IDLE confirmed.

With the same tree and `/MSAA=false`, Hades II received Down and A to enter Play and A on an empty slot. 7.79 FPS were measured in the menu and 5.31 in the slots. The forest scene was seen 221 s after connection. The last three windows of ten frames gave 4.68, 4.91 and 4.62 FPS. 7830 frames were reached with a maximum stall of 5.81 s. It got past the one-sample state and then requested a BGRA8 state with D32 depth and four samples, which caused a C++ exception at the same site. The application closed during the stick test, with no movement confirmed. The options were restored and IDLE was verified.

With ff4a649 in Castlevania the controller confirmed the language and the A button. The shader that prevented showing the brightness screen was got past. The first capture of the language screen came at 210 s and that of brightness at 231 s. 30–33 FPS were measured in the first two selectors, with an earlier stall of 16.86 s. After accepting the default brightness it closed in CreateVertexShader from unityplayer.dll+0x90aaec, with an SV_VertexID input in DXBC. 22,778 frames were presented. The launch options and IDLE were verified.

At fbece0c 499 native tests of the Lenovo and five PEs passed, including `placed12`, `hdr12-packed`, `depth12-variant` and `mix-sse`. Ghost got past the previous HDR surface. The next request for a 384×384 R8_UNORM texture, render and write permissions and a 196,608-byte heap returned E_INVALIDARG. The executable then read a null pointer at exe+0x414c9a. No images. 17.29 s of launcher and 1.18 s of Black were measured.

In Hades II with the same tree, BLACK_PROFILE and BLACK_LOAD_STATS were enabled with MSAA disabled at launch. The forest appeared at 244 s. The four-sample BGRA8 variant was accepted and another of four-sample RGBA16_FLOAT without depth was rejected. There were 7657 frames, without confirming movement. Of 437,491,893 returns to the host, 353,170,107 were recorded for empty links and 36,738,545 for conflicts. Of the 3,514,964 invalidations due to imports, 1,896,756 corresponded to the twelve most frequent sites, with aligned reservations and releases and condition variable waits. The times with this profiler include its overhead. IDLE and the restoration of options in both games were confirmed.

On the Lenovo, with twelve pairs measured after two warm-up pairs per executable, from ff4a649 to fbece0c the median of `mix-sse` went from 12,553.5 to 7388.5 µs (−41.14%). `lanes` varied −1.53% and `bits` +0.18%. Returns, instructions and imports were checked. When several PEs are passed to `tools/compare-probes --serial`, the two Black versions are transferred only once within the same reservation. Each program is transferred separately and keeps its own baseline.

### Four-sample and geometry check

On the Lenovo with d77afee the six preparation PEs passed, including `vertexid11`, `depth12-msaa4` and `hdr12-msaa4`. Ghost got past the 384×384 R8 surface and stopped at the creation of a 512×512 R16_FLOAT target. The captured shader pair needed a one-channel output. There was no present. The launch took 17.53 s and Black 1.15 s.

In Hades II with `/MSAA=false` the controller opened Play and selected an empty slot. The menu gave 8.41 FPS between those presses. The forest appeared in the capture at 193 s from connection. The four-sample states were got past and 7828 frames were recorded. The run ended when sending a draw of 38,169 elements to the screen receiver, which accepted 16,384. The last two complete windows gave 5.91 and 5.05 FPS. Movement still needs to be confirmed. After both games finished, the launch options were restored and IDLE was checked.

From fbece0c to d77afee, in twelve pairs after two warm-up pairs, `import-aligned` went from 19,756 to 16,624 µs and from 307,506 to 110,021 returns to the host. The times of `gated-sse`, `mix-sse`, `bits` and `rmw-stack` varied −9.64%, −1.65%, −0.69% and −11.57%. These are measurements of each executable separately.

In off-screen tests, `BLACK_TEST_SHADER_BATCH=1 tools/legion-cycle "$SERIAL" ghost` collects up to 16 rejected combinations of DXIL stage and capability mask, with a total limit of 256 KiB. The samples are verified by SHA-256 and are left in `.local/diagnostics12`, outside the regression pairs.

### Large draw test on the Lenovo

With f0aa02e the six preparation PEs passed, including `textured12-large`, `hdr12-rgb10`, `hdr12-r16` and `import-ctype`. In twelve pairs against d77afee, the median of `import-ctype` went from 59,863.5 to 13,529.5 µs (−77.40%). The 525,322 exits to the host stayed the same. The controls `import-aligned`, `gated-sse` and `bits` varied +1.30%, −0.60% and +0.16%.

Ghost got past the R16_FLOAT surface and rejected a 2048×2048 R8G8_UNORM with render permission. The game then accessed a null reference. The diagnostic capture gathered 15 distinct combinations of DXIL stage and mask in 95,972 bytes. Recovery on the Mac failed with ValueError and no shader was added to the regression set. The restoration of options and the IDLE state were checked.

### First gameplay with movement in Hades II

With 4dea4be on the Lenovo, at 1920×1080 and `/MSAA=false`, the controller opened Play and an empty slot. After the Erebus title the character was observed in the initial circle. The positive X axis was applied for 3.30 s and the negative one for 3.15 s. The character moved in both directions relative to the ground and the camera followed. The interface, the health and magic indicators, pause and returning to the menu without saving were checked. The Steam box remained visible. On choosing Quit in the main menu, Black stopped at the CRT import exit. The launch options were recovered and IDLE was verified.

The complete windows of frames 7693–7893 gave 201 frames in 37.64 s, equivalent to 5.34 FPS. Each frame consumed on average 176.96 ms of guest CPU, including 7.08 ms executing graphics lists. The average was 762 draws and 189,870 returns to the host per frame. FMOD concentrated the four functions with the most samples in that interval. The whole session accumulated 13,805 audio data misses. Smoothness, continuous audio and validation of sustained gameplay are still missing.

Castlevania with f0aa02e accepted the default language, confirm button and brightness. The last two windows gave 35.96 and 34.24 FPS. After getting past the creation of the vertex shader without attributes it stopped in CreatePixelShader, at UnityPlayer+0x90ace3, on finding SV_Depth as the only output. The options were restored and IDLE was verified.

### Multi-layer textures in Ghost and Erebus profile

With 2b12b24 516 tests passed on the Lenovo, with four skipped, and the seven control PEs, including the two depth passes and the two two-channel formats. Ghost got past the previous RG8 resource and requested a 2048 × 2048 RG8 texture in 12 layers with one level and render permission. It stopped when creating it from exe+0x413d15. 15 SM 6.6 DXIL samples were recovered, nine compute, four pixel and two vertex. All of them access the resource heap through dynamic indices. Seven also index the sampler one. These accesses are still pending.

In Erebus, between frames 7693 and 7893 of the session with 4dea4be, threads 15 and 14 added up to 70.98% of 64,278 block samples with no discards. The FMOD routine at +0x9e265 concentrated 18,619. The times of the isolated SSE executables varied when the order of versions f0aa02e and 4dea4be was changed. In twelve pairs of `filter-sse` the median went from 20,017 to 16,343 µs. In the reverse comparison of 31 pairs it gave 18,633 and 17,197 µs respectively, now with 4dea4be first. The sustained effect during gameplay still needs to be measured.

### CPU counters and texture copy

On the Lenovo, from 2b12b24 to 060da62, 21 pairs after two warm-up pairs gave −19.09% in `filter-sse`, −16.37% in `gated-sse`, −0.32% in `mix-sse`, +0.08% in `bits`, −7.97% in `gpr-tables`, −1.18% in `rmw-stack` and −1.53% in `jitset`. The medians of returns to the host stayed the same in the seven cases.

Ghost with 060da62 got past the twelve-layer reservation. The next call from exe+0x413d15 requested 1024 × 1024 R16_UNORM with UAV write permission. No present. 521 native tests passed, with four skipped, and seven PEs including `array12` and `crt-exit`.

Castlevania with 2b12b24 reached the language screen at 432.37 s from the start of the screen connection. The wait was longer than in the previous test. Controller response confirmed on language, confirm button and brightness. After getting past the depth shader, the receiver stopped at a copy of a texture with uninitialized levels. Unity detected the later closing of the channel during GetData. The restoration of the options and the IDLE state were verified.

### In-game measurements and save selection at 7dc3369

With `/MSAA=false`, Hades II allowed moving the character right and left in Erebus. The camera followed the character. Pause, returning to the main menu and the normal exit were verified. Between frames 7,724 and 7,936, `tools/frame-stats --frames 7724:7936 --threads` recorded 213 frames at 5.34 FPS, with 176.67 ms of CPU per frame, of which 7.43 ms corresponded to command execution. The previous reference also gave 5.34 FPS. Threads 14 and 15 added up to 69.95% of the 67,933 block samples. This fraction measures block execution frequency and does not by itself determine CPU time.

Castlevania got past the texture copy of the initial configuration. The controller allowed accepting the language, choosing the button, accepting the brightness, opening the main menu and selecting a new game. 13.38 FPS were recorded between frames 23,973 and 24,080 and 13.30 between 24,094 and 24,201. After several intervals without reading files, the interval ending at 553.83 s recorded 1,015 reads for 76,272,874 bytes. The 590 s limit ended the run on the loading screen with exit 124. The receiver reported end of channel. In both games the restored Steam options and the IDLE state were verified.

Ghost got past the creation of the R16_UNORM surface. The next unsupported request was a 1920 × 1080 R8_UINT 2D texture, one level and UAV permission.

### Ghost descriptors and CPU time per thread

At ce71491, the Legion passed 527 native tests with four skipped and the six executables `raw12-heap`, `raw12-root`, `placed12`, `array12`, `blankmips11` and `blankmips11-bc1`. Ghost got past the creation of R8_UINT. The next request from exe+0x41406c was a 256 × 256 BC6H_UF16 texture with 102 layers, six levels and 4 KiB alignment. The shader diagnostic run stopped before the first frame. In the reproduction of the rejected states 99 occurrences of 44 distinct combinations were recorded. Among the pending cases are several simultaneous color targets, depth passes and tessellation.

With `BLACK_LOAD_STATS=1 BLACK_LOAD_THREADS=1`, the translator takes the CPU clock of the host thread on switching guest threads. Each interval is attributed to the outgoing thread, including the scheduler's work. The total is cut at the same instant as the frame window. Waits without executing are left out of the CPU time. This measurement is optional because it adds a clock query on every switch. `tools/frame-stats --threads` reports `cpu_share` for complete windows and distinguishes it from the percentage of block samples. Each window reports the eight largest consumptions among the first 64 threads. The rest is accumulated in `other`.

Castlevania with ce71491 and a limit of 1100 s advanced from language selection to New Game. 35,036 presents on screen and seven intervals longer than 1024 ms were recorded. During loading Unity requested a shader with `resinfo_uint` of Texture2D. The translator stopped at that instruction. A local copy was kept to verify the translation without loading the game again. The result in the scene still needs to be checked.

At edac259 536 tests completed on the Legion with four skipped and eight PEs. The results of `miparray12`, `resinfo11` and `linelist12` were verified. Ghost got past the 102-layer BC6H_UF16 texture. The next unsupported request in CreatePlacedResource was a 256 × 256 RGBA16_FLOAT surface with six layers, eight levels and UAV permission. The extended log separated 73 distinct rejected states in 97 requests. The additional outputs now distinguish states that were previously grouped, so the number of distinct states is not comparable with the previous one. The launch options were restored and IDLE was confirmed.

The CLIs of 02a5306 and edac259 were compared on the Legion alternating the order, with two warm-up rounds. In 17 pairs the median times of `cmp-bytes-sparse` dropped from 5528 to 4207 µs and of `decode-bytes-sparse` from 6636 to 5675 µs. In the reverse direction with 23 pairs, the baseline gave 5465 and 6665 µs against the candidate's 4189 and 5717 µs. `walk-bytes` got worse from 6451 to 6838 µs and from 6484 to 6831 µs. `gated-sse` got worse from 5589 to 5896 µs and from 5605 to 5757 µs. The dispatches and results matched. The medians correspond to synthetic workloads.

### Erebus with 50e16bc and Ghost surfaces with 0993278

At 50e16bc the start from an empty slot, movement right and left with camera scrolling, pause and exit to the menu without saving were verified. The Steam floating window is still present over part of the scene. The restoration of options and the IDLE state were confirmed. In frames 7759 to 7989, with MSAA disabled and per-thread measurement, there were 231 frames at 5.24 FPS. The p50, p95 and p99 intervals were 189.09, 240.89 and 270.55 ms. The longest was 294.74 ms. Each frame consumed 179.86 ms of CPU, of which 6.72 ms were command execution. Threads 15 and 14 associated with FMOD received 48.81% and 15.79% of the CPU. There were 193,096 host dispatches per frame. Of the 44,990 complete link flushes, at least 39,013 were attributed to two CopyDescriptorsSimple sites.

Ghost with 0993278 got past six-layer RGBA16_FLOAT. The next request was 64 × 64 RGBA32_UINT with 102 layers, six levels and UAV permission. 540 native tests with four skipped and seven PEs, including `miparray12-rgba16`, were verified. No present, with Steam options restored and return to IDLE.

The comparison of `descriptor-copy12` between 0993278 and 0936d47 with 13 pairs and two warm-up pairs preserved the result, the instructions and the number of imports. Host dispatches dropped from 150,058 to 100,060 and the median went from 20,566 to 19,601 µs. It is an isolated test with 50,000 additional copies.

### Translator cost in Erebus

`tools/frame-stats --threads --pacing --jit --frames 8373:8612 LOG` shows host dispatches, imported calls, compiled blocks and compile time per frame in complete windows. The selection requires the four counters in each window. It can be used with D3D11 and D3D12.

With 0936d47 the empty slot selection, the movement right and left, pause and exit without saving were repeated. The two measurements lasted about 44 seconds, with MSAA disabled and per-thread measurement. Presses and temperature can vary between playthroughs.

| Measurement in Erebus | 50e16bc | 0936d47 |
| --- | ---: | ---: |
| Frames | 231 | 240 |
| FPS | 5.24 | 5.45 |
| p50 interval in ms | 189.09 | 181.94 |
| p95 interval in ms | 240.89 | 223.94 |
| p99 interval in ms | 270.55 | 265.27 |
| CPU per frame in ms | 179.86 | 173.05 |
| Compilation per frame in ms | 0.044 | 0.037 |
| Host dispatches per frame | 193,096 | 141,120 |
| Complete link flushes per frame | 194.76 | 11.02 |
| CPU percentage of threads 14 and 15 | 64.60 | 64.51 |

In both windows all frames exceeded 100 ms. With 0936d47 the audio dropouts and the Steam floating window persisted. The restored options and the IDLE state were verified.

On opening Black with `FLAG_ACTIVITY_NO_USER_ACTION`, the Legion hid the floating window but suspended the DroidDeck session. On resuming, the first video submission gave `Broken pipe`. The experimental option was removed. The usual launch kept the session in READY with the floating window active.

At 113fdfa the Legion verified 542 native tests with four skipped and eight x64 executables. Ghost got past the 102-layer RGBA32_UINT texture. The next CreatePlacedResource request from exe+0x413d15 was a 512 × 512 RGBA16_FLOAT texture, one layer, five levels and UAV permission. The diagnostic also recorded a compute shader with the DXIL feature bit 0x02000000 pending. There was no present. The restored options and the IDLE state were verified.

At 77976c9, without the experimental foreground option, Castlevania got past the texture query instruction when loading New Game. After 35,098 presents, the next rejection was CreatePixelShader with DXBC instruction 11. The shader was captured for testing on the Mac. There were six intervals longer than 1,024 ms, with a maximum of 12.82 s. A controllable scene was not reached. The restoration of the Steam options and the return to IDLE were verified.

### Erebus measurement with 4f95405

We measured the complete windows of frames 7616 to 7900 with MSAA disabled, audio at 48 kHz and per-thread time capture. The DXGI output was 1920 × 1080, the Android screen 3040 × 1904. Movement in both directions, camera movement, pause, returning to the menu without saving and the normal exit were verified. Steam was left inactive and its launch options were restored. The Steam floating window still hides part of the right side.

| In-game measurement | 0936d47 | 4f95405 |
| --- | ---: | ---: |
| Frames | 240 | 285 |
| FPS | 5.45 | 6.87 |
| p50 interval in ms | 181.94 | 145.16 |
| p95 interval in ms | 223.94 | 199.77 |
| p99 interval in ms | 265.27 | 234.46 |
| CPU per frame in ms | 173.05 | 134.23 |
| CPU executing lists in ms | 7.19 | 7.06 |
| CPU percentage of threads 14 and 15 | 64.51 | 53.77 |

Loading and the cinematic are excluded from the intervals. The 7.06 ms are CPU for list submission. GPU time was not measured separately. Audio dropouts were observed in the whole session. Two independent gameplay runs do not isolate the contribution of each change.

In 17 pairs between 77976c9 and e34eb6d, the median times of `pcm-filter`, `pcm-filter-sparse` and `pcm-filter-split` varied −4.79%, −37.08% and −25.93%. +2.69% was observed in `gated-sse`, −0.38% in `cmp-bytes-sparse` and +3.65% in `walk-bytes`. In 19 pairs between e6cfaad and c7cae3f, `semaphores` went from 13,449 to 10,608 µs and the variant with 256 regions from 24,358 to 21,608 µs. In another 21 pairs from c7cae3f to 4f95405, the variant with regions went from 21,471 to 10,937 µs and the basic one from 10,565 to 10,605 µs.

With 4f95405, Ghost got past the five-level RGBA16_FLOAT reservation. 551 Rust tests with four skipped and nine control executables were verified on the Legion. The creation of depth states without color outputs includes a pixel stage of 1124 bytes. The game stopped in CopyTextureRegion before the first present.

The additional Ghost capture 86780d6b is still pending. Both 4f95405 and the variant with the display mode rejected the vertex input signature and the pixel system value. The pair is kept in the local D3D12 diagnostics directory for its implementation and the previous 43 pairs are kept as regressions.

On the Legion, 21 pairs between 4f95405 and d5fd44b, after two warm-up rounds, went from 10,661 to 9,117 µs in `semaphores` and from 10,950 to 9,444 µs in `semaphores-sparse`. Both comparisons preserved the result and the number of dispatches.

Hades II with d5fd44b, MSAA disabled and DXGI at 3040 × 1904 with three buffers. In Erebus both directions of the controller and pause responded. Between frames 8272 and 8538, 267 frames at 6.08 FPS were recorded. The median was 157.60 ms, p95 230.16 ms and p99 279.44 ms. The virtual machine CPU used 150.37 ms per frame. T15 and T14 added up to 59.75% of that time. The missing sample counter stayed at 245,824 during the segment and ended at 733,728 for the whole session. The Steam floating window covered part of the right side. It exited without saving from an empty slot, exit=0 was obtained and the restoration of Steam options and the IDLE state were verified.

With 5784137 on the Legion 580 core tests (four skipped) and 16 x64 control executables passed, including subresource copies, structured buffer reads, pixel with no outputs, circular indices and locks in sparse memory. The first launch attempt found incomplete Steam metadata before changing options or starting the game. After confirming in the same session ownership, installation and subscription, install folder, empty options and game stopped, Ghost was launched. The game got past the texture copy and stopped when creating a 1920 × 1080 color surface in format 11 with flags 5. Steam restored the options and returned to IDLE. The pair 86780d6b moved to the set of 44 regressions. The new pair eb031c7a is still pending translation of both DXIL signatures.

To compare D3D12 intervals of two sessions under the same mode, use `tools/compare-frames --baseline LOG1 START:END --candidate LOG2 START:END --hz 120`. Choose the same route and the same settings and use only complete Present windows. The Steam identifier, the mode, the buffers, the resolution and the continuity of the windows are checked. Audio corresponds to the last accumulated counters observed before the two limits. It is omitted if baseline samples are missing. The CPU times correspond to the virtual machine thread.

With 5784137, Hades II reached the native menu and received three inputs in the receiver without SDL reading XInput. The connection changed from active to inactive and back to active when presentation started with three buffers. The screen was closed from Home, without choosing a save. Steam recovered its options and was left in IDLE. On the Mac, interleaving that disconnection during the first scan and reconnecting before the notification registration reproduced the failure in three of three tests with the local DLL. Taking the current state when responding to each present kept the controller in three of three. That fix still needs to be checked on Android.

## Hades II in Erebus at native resolution

At e9ef3d0 the controller was detected in the first packet without the temporary disconnect. The choice of a temporary empty slot, movement in both directions with camera movement, pause and exit without saving were verified on screen. The game and the receiver returned 0. IDLE and restoration of the launch options were checked. The Steam floating window still covers part of the right side.

Both tests were done on the Legion at 3040 × 1904, three buffers and MSAA disabled. They are runs of similar duration with controllers, without loading screen, cinematic or pause. They do not isolate the effect of each change and the simulation covered different distances.

| Measurement | d5fd44b | e9ef3d0 |
| --- | ---: | ---: |
| Frame range | 8272–8538 | 11540–12022 |
| Frames | 267 | 483 |
| Seconds | 43.904 | 43.169 |
| FPS | 6.081 | 11.189 |
| p50 interval in ms | 157.597 | 84.666 |
| p95 interval in ms | 230.165 | 130.401 |
| p99 interval in ms | 279.440 | 145.679 |
| VM CPU per frame in ms | 150.373 | 75.652 |
| Returns to the host per frame | 148,001 | 118,790 |
| Complete link flushes per frame | 10.022 | 3.215 |

At e9ef3d0 none of the 483 frames fit in the 8.33 ms needed for 120 FPS. The audio counter added no losses in that interval, but it reached 75,456 missing frames in the whole session. Threads 14 and 15 consumed 39.58% of the VM CPU time. Of the 48,266 native exit samples, 75.71% corresponded to link collisions and 7.24% to empty entries. The proportions describe event frequencies and not CPU time.

### Hades II in Erebus with e94dbd5

With the same mode of 3040×1904 at 165 Hz, three buffers and MSAA disabled, the first XInput response carried packet 1. The game was started in an empty temporary slot, both directions of the horizontal axis, camera movement and pause were checked. It returned to the menu without saving and exited with code 0. The Steam floating window still covered part of the right side. Restored launch options and IDLE were verified.

| Measurement | e9ef3d0 | e94dbd5 |
| --- | ---: | ---: |
| Frame range | 11540–12022 | 11546–12063 |
| Frames | 483 | 518 |
| Seconds | 43.169 | 42.888 |
| FPS | 11.189 | 12.078 |
| p50 interval in ms | 84.666 | 79.115 |
| p95 interval in ms | 130.401 | 128.892 |
| p99 interval in ms | 145.679 | 141.417 |
| VM CPU per frame in ms | 75.652 | 68.892 |
| Returns to the host per frame | 118,790 | 68,559 |
| Complete link flushes per frame | 3.215 | 2.075 |

Each column corresponds to one run. In the new interval there were 68 frames of more than 100 ms and none within the 8.33 ms budget. There were no audio losses during the interval. The counter accumulated 54,464 missing samples in the session. Of the 26,753 sampled exits, 56.92% corresponded to collisions. Of the complete flushes, 518 came from frame presentation and 335 from restoring the longjump context.

### Ghost at e94dbd5

The Legion passed the 26 prior probes. After Steam initialization five rejected fixed states were recorded. The creation of RGBA16_UNORM was got past and a 1920×1080 RGBA16_FLOAT texture with render target and unordered access was rejected. The call returned 0x80070057 and the game stopped on reading a null address. The log confirms the restoration of the options and the return to IDLE.

### Castlevania at a7fb27f and Ghost at 0fb43ce

On the Legion, Castlevania responded to five confirm presses during launch, language and start with a temporary profile. It got past the earlier interruption at DXBC opcode 11. 35,724 presents were recorded before the screen geometry identifier limit in CreateBuffer, still during loading. Movement in gameplay remains to be checked.

Before Ghost the 42 Android probes passed. The creation of the 1920×1080 RGBA16_FLOAT texture was got past. Ghost showed the video memory warning and was interrupted in MessageBoxW. That warning by itself does not identify which reservation failed. The return to IDLE and the restitution of launch options were checked in both sessions.

### Hades II in Erebus with 6cf6523

The Legion kept the mode of 3040×1904 at 165 Hz with three buffers, MSAA disabled and the Steam floating window over the lower right corner. The XInput input returned packet 1. Horizontal movement in both directions with camera follow was checked from an empty temporary slot. Pause and exit without saving returned the game to the menu, from where it was closed normally. Steam recovered its options and IDLE.

| Measurement | e94dbd5 | 6cf6523 |
| --- | ---: | ---: |
| Frames | 11546–12063 | 11635–12193 |
| Duration in s | 42.888 | 42.684 |
| FPS | 12.078 | 13.096 |
| p50 in ms | 79.115 | 71.610 |
| p95 in ms | 128.892 | 117.589 |
| p99 in ms | 141.417 | 131.316 |
| VM CPU in ms per frame | 68.892 | 62.649 |
| Complete link flushes per frame | 2.075 | 0.453 |
| Frames of more than 100 ms | 68 of 518 | 48 of 559 |

One pass per version. No frame of the interval met 8.33 ms. In both windows there were zero audio losses. In the whole 6cf6523 session 65,568 missing audio frames were recorded. The complete flushes due to Present disappeared. Of the 253 remaining complete flushes, 86 coincided with the request for device lists from the game. The next run covers the list, its query and its destruction without reusing links if the last error or the output structure can overwrite code.

### Ghost at 9c9c049

47 Android probes and 613 Rust tests with 4 skipped passed. The video memory warning did not reappear. After the 0x887a0004 rejection of a 960×540 R32_FLOAT placed texture with ALLOW_RENDER_TARGET and ALLOW_UNORDERED_ACCESS a null access occurred. The log also kept rejections of DXIL shaders. The restitution of the Steam options and the return to IDLE were checked.

### Measurements at 790ea93, 55c686f and 98bc81f

Castlevania at 790ea93 got past the geometry stop of the previous round. The receiver ended after 31,014 presents with Vulkan error −2 when creating a D3D11 resource. The submission failed after the receiver closed. It did not reach controllable gameplay. During loading, automatic CPU selection produced intervals of 18 to 20 presents per second. Restricting Black's main thread to core 7 produced intervals close to 30. Loading changed phase and that value should not be extrapolated to the game.

In Hades II new games in Erebus were compared at 3,040 × 1,904, 165 Hz, without MSAA, with the Steam panel covering part of the lower right quadrant. The controller moved the character and the camera in both directions, opened pause and allowed exiting without saving. Automatic CPU selection was kept during both runs.

| Window | 6cf6523 | 55c686f |
|---|---:|---:|
| Frames | 11635–12193 | 12182–12677 |
| Duration in seconds | 42.684 | 42.923 |
| FPS | 13.096 | 11.555 |
| Median in ms | 71.61 | 79.25 |
| 95th percentile in ms | 117.59 | 140.39 |
| CPU in ms per frame | 62.65 | 72.51 |
| Returns to the VM per frame | 60,707 | 34,636 |
| Frames under 8.33 ms | 0 | 0 |

The second pass was 11.8% slower and had more calls per frame. A single pass per version does not allow attributing the cause. The new reservation resolves part of the exits without returning to the VM. The flush threshold also changed. Both windows recorded zero lost audio samples. The whole 55c686f session lost 58,240. After the movement, four windows were alternated without moving the character. With automatic selection 14.53 and 14.02 FPS were obtained. With the main thread pinned to core 7, 12.82 and 14.10 were obtained. The original affinity was restored and automatic selection was kept.

Ghost at 98bc81f passed 58 Android probes and 624 Rust tests with 4 skipped. The game advanced beyond the rejection of 960 × 540 R32_FLOAT. The next failure was 240 × 135 RG32_FLOAT (DXGI 16), with RTV and UAV usage. The new pixel capture also contains the still-rejected DXIL operation 83. The sessions were closed with Steam options restored and DroidDeck in IDLE.

### DXIL compilation on the Adreno 840

The standalone test uses the dxil-spirv revision of [the Mac comparison](mac.md#comparison-with-the-proton-compiler). Define `src` with the absolute path of that trusted copy and `DXC` with the HLSL compiler. It requires CMake, Ninja and the NDK.

```sh
build="$PWD/.local/dxil-reference-android"
ndk=${ANDROID_NDK_HOME:-"$ANDROID_HOME/ndk/27.3.13750724"}
cmake -S "$src" -B "$build" -G Ninja -DCMAKE_POLICY_VERSION_MINIMUM=3.5 \
  -DCMAKE_TOOLCHAIN_FILE="$ndk/build/cmake/android.toolchain.cmake" \
  -DANDROID_ABI=arm64-v8a -DANDROID_PLATFORM=android-31 -DANDROID_STL=c++_static \
  -DCMAKE_SHARED_LINKER_FLAGS=-llog -DCMAKE_BUILD_TYPE=Release -DDXIL_SPIRV_CLI=OFF
cmake --build "$build" --target dxil-spirv-c-shared -j4
DXC="$DXC" tools/build-reference-compute "$src" "$build" .local/reference-device
```

`black-reference-compute` was run next to `libdxil-spirv-c-shared.so` in a private test directory on the Lenovo. The ARM64 library translated the DXIL of `probes/dxil/reference.hlsl` into 1,016 bytes of SPIR-V. Eight by eight groups of eight by eight threads wrote into a storage buffer. The four components of the 4,096 pixels matched the CPU calculation. IDLE was verified before and after the run and the two binaries were removed. The probe does not start Steam or run captured third-party shaders on the GPU. The library remains outside the APK and the game execution path. Resource binding still needs to be implemented and the results of each real stage validated.

### Tests of 4350a00 on the Legion

The standalone compute probe gave 4,096 correct pixels. The Adreno 840 exposed non-uniform indices of sampled and storage images, runtime descriptor arrays, partial binding, format-less storage images for read and write and up to seven sets. The driver enumerated three heaps and did not advertise VK_EXT_memory_budget. In the absence of the extension, the zeros of usage and budget are not interpreted as available memory.

In 21 pairs per test against 0b29aec, the median CPU time in `scalar-chain-staggered` changed −0.24% on Android. The range of the six tests was from −0.63% to +0.39%. The benefit measured on the Mac did not repeat on the Legion.

The 649 active Android tests passed, with four skipped, and the 70 control executables. In the Ghost diagnostic launch the Steam session was validated and the RG32_FLOAT block was got past. The next stop in CreatePlacedResource was a 2,048 × 2,048 D32_FLOAT texture with eight depth layers. Rejections of compute and pixel shaders remain. The diagnostic capture rose from 29 to 31 individual shaders. Steam recovered the previous options and DroidDeck returned to IDLE.

### CPU compatibility and timing of the audio tests

`tools/check-android-lanes --serial SERIAL --fex FEX_PATH --black ARM64_BINARY` generates the PEs on the Mac, requires DroidDeck in IDLE, acquires the tablet lock and checks each result with the same reader as on Mac. The test fails if a response is missing, if the order of the cases changes or if a single output differs. It runs without starting Steam.

On the Legion, 4350a00 passed 219 of 231 SSELanePreservation cases and rejected the 12 of AES, SHA and PCLMUL. At 1aff806 all 231 passed, with 3,396 64-bit words verified. The same version passed all 231 on the M3 Pro. This figure corresponds to register preservation of that family, not to the total coverage of the x86 translator.

In 23 alternated pairs per variant, the median of `scalar-feedback` went from 9,548 to 7,519 µs and that of `scalar-feedback-indexed` from 9,549 to 7,509 µs. Both probes use 1.1 million iterations and alternate scalar operations with full register copies. The three controls stayed between −0.58% and +0.19%. The executable times were measured, without converting them into FPS estimates.

### Erebus at 1aff806

Same mode of 3,040 × 1,904 at 165 Hz with three buffers and MSAA disabled, menu, empty in-memory slot and new game. Movement and camera with the stick in both directions, pause, return to the title without saving and normal exit with code 0 were verified. The Steam floating window still covered part of the right side. The options were restored and IDLE was confirmed.

| Measurement | 55c686f | 1aff806 |
| --- | ---: | ---: |
| Frame range | 12182–12677 | 11497–12054 |
| Seconds | 42.923 | 42.968 |
| FPS | 11.555 | 12.987 |
| Median in ms | 79.251 | 60.911 |
| p95 in ms | 140.393 | 162.099 |
| p99 in ms | 181.114 | 192.311 |
| CPU in ms per frame | 72.511 | 58.673 |
| Frames in 8.33 ms or less | 0 | 0 |
| Missing audio samples | 0 | 8,160 of 2,067,840 |

A single comparison per version does not allow attributing the variation to the SIMD change. In the complete log of 1aff806, 428,416 audio frames were missing, including the loading periods. The gameplay average is still close to the 13.096 FPS of the version before 55c686f.

### Compute with fixed bindings on the Adreno

The ARM64 test executable compared Black's path and the specialized dxil-spirv path, keeping the same index resolver and the same Vulkan backend. The 71,680 pixels of seven synthetic programs per path were checked and the five rejections matched. The test build was not used in any gameplay. On the Mac the 31 individual Ghost diagnostic shaders were validated with the library and five with Black. The fixed bindings prototype accepted four of the 19 compute ones. Those game shaders were not sent to the device in this test.

### Resource control and launch with 90d18df

On the Adreno 840, the 25 checks of the fixed bindings test binary passed. The additional one ran 10,240 pixel checks with partial RAW loads, coordinates outside the image and compute groups beyond the destination. The protected profile accepts three of the nineteen compute captures in static analysis. The capture with data-dependent loops was excluded from the physical run.

658 Android unit tests passed, with four skipped, and 81 PE probes. Ghost, in shader diagnostic mode, got past the 128 MiB D32 depth array. It stopped on requesting a 256 × 256 RGBA32_FLOAT array with 13 layers, one sample and the render target and UAV flags. The launcher took 32.58 s and Black executed 329,115,714 instructions in 2.04 s. There were also rejections of compute and of graphics states with tessellation. The restoration of the Steam options and the return to IDLE were verified.

### Camera loading in Erebus, a37cca8

Hades II was run at 3040 × 1904, 165 Hz, without MSAA and with cooperative waiting. It was started from an empty in-memory slot. Movement right and left with the stick, camera, pause, exit without saving, return to the menu and normal shutdown were verified. The Steam overlay still covers the lower right corner. The session left the previous options and ended in IDLE.

| Indicator | 1aff806, frames 11497–12054 | a37cca8, frames 5558–6070 |
| --- | ---: | ---: |
| Wall time in s | 42.968 | 42.955 |
| FPS | 12.987 | 11.943 |
| Median in ms | 60.911 | 75.162 |
| p95 / p99 in ms | 162.099 / 192.311 | 143.035 / 201.577 |
| MiB of repeated texture per frame | 0.368 | 10.737 |
| Texture CPU in ms per frame | 0.392 | 10.448 |
| Lost audio samples | 8160 | 480 |

In both runs, zero frames met 8.33 ms. Several paths were modified and the route varied. The combination made FPS worse and reduced the observed audio dropouts. Growing to the exact size of a texture again evicted other images that were needed in the next batch. The same geometric growth of the simultaneous reservations is being tried, with the previous cap of 768 MiB. The deferred present metric measures submission. The GPU response time overlaps with the work of other threads.

### Floating point comparisons, 11cc621

On the Legion 23 pairs per probe were alternated after four warm-up pairs against a37cca8. The median execution times dropped 23.85% in COMISS, 10.11% in double precision, 26.88% with a memory operand and 20.65% in VEX. The two feedback controls changed +0.05% and +0.22%. The return, the translated instructions and the imported calls were checked in each pass.

The lab variant with protected native translation of DXIL passed 34 synthetic cases on the Adreno, nine positive and eight rejections per path. It is kept optional until signatures, formats and resources of the real dispatches are validated.

### Erebus textures and Ghost volumes, e4a612d

Hades II again entered Erebus from an empty in-memory slot, at 3040 × 1904, 165 Hz, without MSAA and with cooperative waiting. Both directions of the stick, camera movement, pause, exit without saving and shutdown from the menu were verified. The Steam floating window is still visible. The cache grew to 512 MiB in batch 4298 and to 768 MiB in 4307.

| Indicator | a37cca8, frames 5558–6070 | e4a612d, frames 6620–7421 |
| --- | ---: | ---: |
| Duration in s | 42.955 | 42.694 |
| FPS | 11.943 | 18.785 |
| Median in ms | 75.162 | 46.880 |
| p95 / p99 in ms | 143.035 / 201.577 | 92.860 / 130.525 |
| CPU in ms per frame | 79.015 | 51.105 |
| MiB of repeated texture per frame | 10.737 | 0.100 |
| Texture CPU in ms per frame | 10.448 | 0.117 |
| Lost audio samples | 480 | 0 |

The range of complete windows closest in duration was chosen, with `tools/compare-frames` and `6620:auto`. No frame reached the 8.33 ms limit. The initial waiting time, the route and the translator code vary. A single pass per version does not isolate the effect of the cache. The audio measurement excludes launch.

In the same build 664 Android tests passed with four skipped and 93 PE probes. Ghost got past the reservation of the 13 RGBA32_FLOAT layers and stopped at a 256 × 144 × 64 R11G11B10_FLOAT 3D texture with UAV access. The diagnostic took 2.282 s after 31.414 s of launcher. Rejected compute and tessellation states remained, with no playable image. Both sessions returned to IDLE with the launch options restored.

### Ghost and compute on Adreno, a6b0ea1

The Legion completed 666 Android tests with four skipped and 100 PE probes. Ghost got past the R11G11B10_FLOAT volume and requested an R16G16_FLOAT one of the same dimensions. It stopped after 330,555,352 instructions in 2.140 s, after 19.645 s of launcher. The diagnostic kept five rejected graphics states and two private compute captures with mask 0x4000. Both programs require atomics and buffer writes. The Steam options were restored and IDLE was checked.

In another test 40 synthetic compute cases were run, including the controls for subgroups, read and write of RG32_FLOAT, incompatible format and out-of-range indices. The experimental binary with the protection, subgroup and typed load options was used. The captured shaders were not dispatched.

### Float volumes

The full-size volume test reserves 9 MiB for R16G16_FLOAT. The 17 × 9 × 5 variant checks each component after clearing a complete UAV view and copying rows of pitch 256 or 512. It covers float R16, RG16, RGBA16, R32, RG32 and RGBA32 in addition to R11G11B10_FLOAT. The RG16 sampling case verifies the two depth slices. The path limits use to one level and one sample and keeps rejecting writes from 3D shaders and partial clears.

### Pressure on the Castlevania graphics receiver at a6b0ea1

XInput inputs and 35,739 presents were verified during the menus and loading at 1920 × 1080. At 549.647 s, Black's receiver recorded 883 live resources and rejected a texture of 5,592,432 bytes. Usage reached 1,069,785,168 of 1,073,741,824 bytes. No cached or retired textures were left and there were 4 MiB of transfers in flight. The request did not reach the driver. Steam returned to IDLE with its options restored.

The receiver first tries to recover the reusable allocations. If a wait can cover the lack of memory, it waits for the GPU. Only if the internal budget fails does it allow a retry with an increase rounded to 128 MiB. It keeps at least 1 GiB of margin according to the reported available memory and limits the budget to the smallest of 2 GiB, one sixth of the physical memory considered by Black and one quarter of the dedicated memory or one eighth of the shared memory. The maximum of 256 MiB per resource is kept. `tools/check-memory11` reproduces the counters of the request and verifies the rejections for limit, pressure and driver error.

### Ghost at 1a7bad2 and isolated compute tests

674 Android tests passed with four skipped and 113 PE probes. Ghost got past the R16G16_FLOAT volume and stopped at a 960 × 576 RG32_FLOAT texture with seven levels and UAV permission. There were 330,584,593 instructions in 2.275 s after 21.332 s of launcher. Five rejections of graphics states persist. It returned to IDLE with the original options.

On the Adreno 840 the 37 subgroup tests with floating point reductions were checked. The standalone buffer run executed 256 threads with 190 records and checked 163,840 bytes. Another run with maximal reconvergence and subgroups of 64 produced four reservations, 151 selected elements and 262,144 correct bytes. They are synthetic programs. The game backend does not yet support all of Ghost's buffer bindings.

### Scalar reads on the Legion between a6b0ea1 and 1a7bad2

Two series of 23 pairs with four warm-ups, reversing the order of the binaries and expressing both changes relative to a6b0ea1. The median time of `scalar-pointer` dropped 22.2% and 22.1%, the long variant 36.5% and 36.0% and the filter 54.6% and 54.8%. The triple variant took 0.4% and 1.2% longer. The reverse traversal varied between +0.4% and −9.7%, and the split PCM filter between −0.05% and +2.8%. The dispatch counters stayed the same. These measurements isolate CPU fragments and do not allow inferring the FPS of gameplay.

### Castlevania at 14b109d

The controller opened a new in-memory game after the brightness screen. The receiver counted 35,799 presents across launch, menu and loading at 1920 × 1080. The internal budget rejection seen at a6b0ea1 was got past. After 567.735 s and 21,989,615,877 blocks, CreatePixelShader rejected a parameter during loading. IDLE and the restoration of options on shutdown were verified. Gameplay was not yet visible.

At about 12,885 million blocks, the batch of 114 frames recorded 4,781 invalidations and 1,106 complete ones against 10,102 and 1,250 in 119 frames of a6b0ea1. Per frame they dropped from 84.9 to 41.9 and from 10.5 to 9.7 respectively. That point was reached at 305.644 s against 296.697 s in the previous pass. The measurements do not demonstrate that loading time went down.

The rejection was reproduced on Mac with a DXBC pixel signature that declares a scalar uint SV_IsFrontFace input with no reads. Black validates the index, type, mask and name before excluding the unused input. The shader generated 487 valid SPIR-V words and the 21 captures passed. Active reading of that value is still pending.

### Ghost and Hades II at 9ab63d2

682 Android tests and the 122 x64 probes of the selection passed, with four unit tests skipped. Ghost got past the 960 × 576 RG32_FLOAT texture with seven levels. It stopped when creating a 480 × 270 R32_TYPELESS with nine levels and UAV permission after 330,652,305 instructions. The launcher took 48.548 s and Black 2.174 s. Five graphics states were still rejected. The return to IDLE and the restoration of options were checked.

In Hades II, Erebus was entered from an empty in-memory slot at 3040 × 1904, 165 Hz and without MSAA. The controller moved the character and the camera in both directions. After the measurement window X was held, an effect appeared on both sides of the character and magic dropped from 50 to 30. It was paused and exited without saving, closed from the menu and IDLE and restored options were checked. The Steam PiP was still visible.

| Run | Frames | Duration | FPS | Median | p95 | p99 | CPU per frame | Queries per frame | Mean acknowledgment | Lost audio |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| e4a612d | 6620–7421 | 42.694 s | 18.785 | 46.880 ms | 92.860 ms | 130.525 ms | 51.105 ms | 507.66 | 11.705 ms | 0 |
| 9ab63d2 | 6770–7496 | 42.665 s | 17.040 | 52.517 ms | 97.780 ms | 139.778 ms | 55.594 ms | 1891.31 | 32.244 ms | 2080 of 2048544 |

The interval starts before the first movement and is matched by duration using `tools/compare-frames`. No frame reached 8.333 ms. 100% of presents were deferred. The acknowledgment time overlaps with guest work and is not added to the CPU time. The manual passes differ in inputs and do not isolate a cause of the regression. The second binary did not yet include the paired SSE loads of 5114317.

### Hades II in Erebus with 4007255

The ARM64 lab executable was built with the code of `4007255` and the installed DroidDeck Black receiver corresponds to `c43f261`. The receiver by itself does not start gameplay. The authorized Steam launch, Black's D3D12 path and the cooperative waiting mode were used. The first attempt with the `c43f261` executable ended before presenting an image. It was missing exposing the already existing `NtSetInformationThread` response in dynamic resolution. The `nt-memory` probe went from returning `0x24` to `0x4e544d45` on the Mac and on Android after restoring it. The method still returns `STATUS_NOT_IMPLEMENTED`.

The second attempt entered Erebus from an empty in-memory slot, at 3040 × 1904 with a requested mode of 165 Hz and MSAA disabled. Controller buttons were sent from Android and virtual stick movements from the touch screen. The character and the camera moved in both directions. On holding X twice, magic dropped from 50 to 30 and then to 10. The Steam floating window covered part of the lower right corner. It was paused, exited without saving and closed from the menu. The process returned zero after 392.278 s of VM, including menus and loading. The restored options, IDLE and Home were verified. The battery went from 38.9 to 42.9 °C and the thermal status at shutdown was 0.

| In-game interval | Frames | Duration | FPS | Median | p95 | p99 | CPU per frame | Lost audio |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Spaced movement, 9ab63d2 | 6770–7496 | 42.665 s | 17.040 | 52.517 ms | 97.780 ms | 139.778 ms | 55.594 ms | 0.102% |
| Spaced movement, 4007255 | 6381–7042 | 42.876 s | 15.440 | 58.285 ms | 115.495 ms | 249.704 ms | 63.162 ms | 0% |
| Repeated direction changes, 4007255 | 5585–5921 | 41.130 s | 8.194 | 114.940 ms | 174.683 ms | 417.257 ms | 119.896 ms | 0.200% |
| Magic effects, 4007255 | 7211–7365 | 14.344 s | 10.806 | 68.811 ms | 208.380 ms | 298.842 ms | 89.998 ms | 0.357% |

Black's present intervals were measured. The screen may show fewer distinct images. No interval met the 8.333 ms budget. The observed 9.39% reduction between the two spaced movement passes includes differences in route, inputs and temperature. The other two windows only have a measurement in the new version.

The CPU time executing graphics commands dropped from 2.551 to 1.250 ms per frame and geometry submission from 1.482 to 0.628 MiB. The CPU fraction of guest thread 15 rose from 29.56% to 36.83% and reached 44.63% with continuous movement. JIT compilation averaged 0.001 ms per frame in the new comparable pass. Link conflicts represented 16.56% of the sampled exits against 6.04% in the previous one. In thread 12, 85 complete invalidations coincided with the return of `SetupDiGetDeviceInterfaceDetailW`. Its cost in gameplay remains to be isolated.

To repeat with the lab receiver, an authorized session and the device free, use the cycle with mutual exclusion. The two directions of the spaced route were held about three seconds each and were separated by about 21 seconds. For the continuous stretch 16 movements were alternated. The interval selection must be adjusted to each log.

```sh
BLACK_TEST_CRT="$PWD/.local/vcredist" BLACK_DISPLAY_MODE=3040x1904@165 \
  BLACK_LAB_COOPERATIVE12=1 BLACK_LOAD_STATS=1 BLACK_LOAD_THREADS=1 \
  BLACK_TEST_TRACE=1 BLACK_GUEST_DEBUG=1 BLACK_MAX_BLOCKS=90000000000 \
  BLACK_PROBE_D3D12=1 BLACK_EXPERIMENTAL_D3D12=1 BLACK_OFFSCREEN=0 \
  tools/legion-cycle "$SERIAL" hades --display --wait-idle --game-args hades=/MSAA=false --seconds 900
tools/compare-frames --baseline "$PREVIOUS" 6770:7496 --candidate "$CURRENT" 6381:auto
for frames in 6381:7042 5585:5921 7211:7365; do
  tools/frame-stats --pacing --threads --jit --frames "$frames" "$CURRENT"
done
```

## Hades II GPU time and target compression

December 17, 2026. Hades II in Erebus, at the start of a new game, at 3040 × 1904 and 165 Hz, without MSAA. The scene was checked with captures in each pass. Each value summarizes 2,400 frames.

With `BLACK_GPU_STATS=1`, each pass also emits `compat gpu_gap`. That line gives the GPU time before the pass and what was recorded in that interval: barriers, stage joins, image transitions, copies, dispatches and clears. The line with `pass=0` covers the rest of the batch. The gaps and the passes add up to `gpu_ns`, and `tools/check-gpu-time` checks it. Each color or depth target of at least 65,536 pixels emits `compat gpu_image` with the DXGI format, the Vulkan format, the usage and the creation flags.

In Hades II the 24 passes take up all the GPU time: the gaps add up to 0.013 ms per frame. The barriers were not the limit. The game's color targets are `B8G8R8A8_TYPELESS` and `R16G16B16A16_TYPELESS`, and they were created with `VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT` without a format list. Now `create_image12` adds `VkImageFormatListCreateInfo` with the members of the DXGI family that `compatible_view12` accepts. With Vulkan 1.2 or higher the list is active. `BLACK_FORMAT_LIST12=0` disables it.

| Pass | FPS | ms per frame | Mean GPU per frame |
| --- | --- | --- | --- |
| Without list (four passes) | 108.5–110.3 | 9.07–9.21 | 8.85 ms |
| With list | 120.3 | 8.31 | 7.58 ms |
| With list, repetition | 123.3 | 8.11 | 7.63 ms |

The improvement is concentrated in the full-resolution passes. Pass 1 went from 1.57 to 1.30 ms and pass 12, from 0.72 to 0.49 ms. This is compatible with the Adreno driver keeping UBWC compression when it knows all the view formats, although that compression was not measured directly. A list on the shared present image was also tried. It did not change the last pass, which stayed at about 0.65 ms, and it was discarded.

### Pass contents and discarded approaches

With `BLACK_GPU_STATS=1`, each `compat gpu_pass` line also reports the draws of the pass and how many of them test or write depth or stencil. It also includes how many draws still use the unoptimized library pipeline and the vertices emitted. In Hades II, at 3040 × 1904 and with the format list, the GPU takes about 7.6 ms per frame, split like this:

- six sprite passes, of 36 to 317 draws: 3.8 ms;
- six passes of a single full-screen draw (post-processing and final composition): about 2.6 ms, between 0.27 and 0.68 ms each;
- the rest, small passes.

Only the first four passes write depth. No draw uses the unoptimized pipeline.

Another three options were measured, with no improvement:

| Test | FPS | Mean GPU per frame |
| --- | --- | --- |
| `BLACK_TILE_READ12`, `COPY12`, `DEPTH12` and `SCOPE12` together | 114.9 | 8.2 ms (40 passes) |
| `VK_ATTACHMENT_STORE_OP_NONE` store of depth in passes without writes, with a pass break before a draw that writes | 120.6 | 7.57 ms |
| Format list on the present image | 123.3 | 7.63 ms |

The `NONE` store was applied in all the test-only passes, but it did not reduce GPU time, so it was removed. The three passes were checked with captures in gameplay.

Each `compat gpu_pass` line also includes the first four bytes of the PSO of the first and last draw (`pso_first`, `pso_last`) and the number of PSO changes (`psos`). With `BLACK_SHADER_DUMP12=1`, `tools/steam-test` saves the SPIR-V of each new PSO in `shaders/` inside the cycle directory. In Hades II, the full-screen copies (one sample and one write) take up five passes, which add up to about 1.6 ms, and the sprite shader, about 2.5 ms. Pass 1 is a depth prepass with alpha discard. The translation adds no appreciable computation: the cost is fill and bandwidth at 3040 × 1904.

The Adreno driver decides per pass between tiled rendering (GMEM) and direct rendering to memory (FlexRender). Two tests show that this choice is already good:

| Test | FPS | Median GPU per frame | Final pass |
| --- | --- | --- | --- |
| Baseline (counters active) | 122.9 | 8.03 ms | 0.59 ms |
| Clear the `FLIP_DISCARD` back buffer instead of loading it | 112.5 | 8.58 ms | 1.05 ms |
| `VK_QCOM_tile_shading` in all dynamic passes (forced TBDR) | 104.1 | 9.19 ms | 1.04 ms |

That the clear costs more than the load indicates that the final pass is rendered directly to memory. With forced tiling, the copies gain about 0.02 ms each, but the small passes go from 0.01–0.06 ms to 0.04–0.23 ms. Both changes were removed.

## Historical compatibility tests on the Legion

| Game | Last documented physical test | Next check |
| --- | --- | --- |
| Hades II | In Erebus movement, camera, magic, pause and exit with a controller were verified. Version `4007255` gave 15.44 FPS with spaced movement and 8.19 FPS with continuous changes at 3040 × 1904, without MSAA. | Isolate the link invalidations and the CPU cost with the same input sequence. |
| Castlevania Belmont’s Curse | The controller allowed choosing the language, adjusting the brightness and starting a game. Loading was interrupted when creating a pixel shader. | The `SV_IsFrontFace` case passed on Mac. Still missing: reaching the first level and checking movement and controls. |
| Ghost of Tsushima | The launch was interrupted at `WinHttpOpen` before producing an image of the game. | Black already supports opening the HTTP session locally. Sending requests returns a connection error. Still missing: checking the next step of the launch, the image and the controls. |
