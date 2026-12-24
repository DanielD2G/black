# Testing on Apple Silicon

The macOS executable uses the same PE loader, ARM64 code generator, Windows functions and Direct3D translators as the Android console build. To test the Vulkan output on Apple Silicon, MoltenVK is linked locally. A normal Cargo build on Mac still works without Vulkan. The Android build uses the device's Vulkan driver.

You need stable Rust, MinGW-w64, Python 3.9 or later and the Vulkan development files. By default, `libMoltenVK.dylib` is looked up in the Android SDK emulator and `vulkan/vulkan.h` in NDK 27.3.13750724. For other installations, set the directories that contain those files in `BLACK_MOLTENVK_DIR` and `BLACK_VULKAN_HEADERS`.

```sh
tools/check-all
tools/mac-probes
tools/mac-probes --list
tools/mac-probes cube11 samplecube stage11
tools/mac-probes --reuse-pe -v present11modern surfaces12swap
tools/mac-build --test
tools/mac-build --lint
```

`tools/check-all` runs all the checks that do not need the tablet: Mac and Android lints, builds for both, tool tests, unit tests in release, probes and saved games. It splits the work and takes about eight minutes if a rebuild is needed. Each one leaves its log in `target/check/`. With names (`tools/check-all unit probes`) it runs only those. Before a change is merged into the common base, all eight have to pass.

`tools/mac-probes` builds Black and the test PEs. After changing Rust or the native code, the PEs can be reused with `--reuse-pe`, which only builds the new ones and those whose sources changed. To run a test directly you can use `BLACK_OFFSCREEN=1 target/mac/release/black target/present11.exe`. The JIT executes code in the process itself. Use only trusted programs.

## Results from December 12, 2026

On an M3 Pro, 30 normal cases, six offscreen cases and 11 that had to return a specific error passed. Sampling all six faces of a cube checked 24,576 pixels. The two Direct3D 11 presentation variants completed 1,800 frames each. Copies, views and clears on auxiliary Direct3D 12 surfaces alongside the swap chain were checked. These tests measure translator functions with synthetic programs.

A UnityPlayer load test returned `0x2a`. The Castlevania executable reached the Steam open request after 146,985,332 x64 instructions in this local copy. The macOS test has no Steam integration, interactive window or physical controller input. Presentation, control and performance results on Android are recorded [separately](legion.md).

## Build cycle for Android

`tools/android-build --iterate` builds locally for Android. The incremental profile keeps the release optimization level, uses 64 code units and disables LTO. Over four rebuilds after editing Direct3D 11 drawing and state, the median on the Mac was 1.85 s with this profile and 9.36 s with release. This is build time. To measure the running code, release is used. The Steam test loop only enables the incremental profile with `BLACK_TEST_LOOP=1 BLACK_TEST_INCREMENTAL=1` and without `BLACK_PROFILE=1`.

## Shaders from local files

```sh
tools/check-embedded-shaders .local/UnityPlayer.dll .local/ghost.exe
tools/check-embedded-shaders --blit .local/UnityPlayer.dll .local/ghost.exe
tools/check-copies
```

The first command searches the files for DXBC containers, compiles the vertex and pixel programs and validates the SPIR-V with the NDK utility. It reports translation failures, the combinations that can be linked and the number of programs from other stages. The result only covers the containers detectable in those files. Compressed data and external packages are left out.

With `--blit` the files must be in `.local/`. Compatible pairs are selected with two attributes POSITION and TEXCOORD, a 2D texture or a 2D texture array in t0 and a sampler in s0. The test assumes that they copy a texture without altering the colors. An x64 test program reads the shaders directly from the file through the Windows functions and draws two textured triangles in 64 × 64 pixels through Direct3D 11. The program compares each pixel with the expected color. A color or coordinate effect may fail that expectation even though the GPU program is valid. The temporary directory contains only the test executable and the positions of the shaders in the original files.

In the first check on December 12, 2026, four of the six graphics shaders built into UnityPlayer and all six of Ghost of Tsushima were validated. Unity's two compute programs were counted separately. Four Unity combinations and one Ghost combination reproduced the 20,480 expected pixels in total. Hades II did not contain any recognizable container in the inspected executable. These tests use their own pattern and do not represent a frame of the games.

The full suite reached 60 Windows tests and 18 validated SPIR-V modules, including mask, rounding and sampling operations with extended metadata. `render12-draw` checked 72,704 pixels across two auxiliary surfaces and the presentation image. Reading surfaces from shaders and multiple simultaneous output targets are still pending.

`tools/check-copies` measures 64 RGBA8 copies of 256 × 256 between three images and a final synchronized read. It uses the high-resolution counter inside the x64 program. It alternates the routes for ten batches after a warm-up, with verification of all pixels outside the interval. On the M3 Pro the median of the last round was 2.055 ms on the GPU and 13.888 ms with an intermediate CPU texture. In an earlier round they were 2.235 ms and 18.804 ms. The figures include synchronization and depend on the machine's load.

## Program changes and layered textures

The second round on December 12, 2026 passed all 64 Windows tests and validated 21 SPIR-V modules. Black keeps the references to the shaders and the input layout while they are bound. The Vulkan cache distinguishes draw variants and their descriptors, with a limit of 4,096 variants. Freeing the objects used by the GPU waits for the work in progress to finish.

- `switch11` alternated programs and formats over 384 draws and verified 4,096 pixels.
- `churn11` added 256 cycles of pixel program creation and release with eight intermediate reads. It verified the 4,096 final pixels.
- `array11` and `array11implicit` checked 98,304 pixels between the two. Explicit and implicit views of 2D arrays are supported, up to 2,048 layers depending on the device. Sampling can choose a layer other than zero. The draw target is still limited to one layer.

With `--blit` the six graphics shaders detected in UnityPlayer and the six of Ghost were validated. Seven Unity combinations and one Ghost combination reproduced the 32,768 expected pixels. The other four Ghost pixel shaders were only validated in SPIR-V. Unity's two compute programs are missing. The commercial files stay out of Git.

## Translation of short copies and fills

Black recognizes `MOV ECX, inmediato` followed by `REP MOVS` or `REP STOS` of 1 to 64 bytes in the same block. It generates the ARM64 body once per size and operation. The cache keeps the weight of the original blocks when merging them. Executable destinations, overlaps that change the result of a forward copy and possible permission conflicts go through the general handling. The `--compare-stores` reference keeps the writes separate.

12 runs per version were alternated on an M3 Pro after a warm-up, with `BLACK_EXPERIMENTAL_AVX=1`, `BLACK_OFFSCREEN=1`, `BLACK_GAME_ROOT` and `BLACK_GAME_EXE` pointing to the local copies. The median of `elapsed_us` up to the Steam request was measured. The reference uses the translator from before the merge. In this batch each pair reached the same request with the same number of x64 instructions and imports.

| Executable | Before | After | Returns to host before and after | JIT mappings before and after |
|---|---:|---:|---:|---:|
| Castlevania | 118.44 ms | 118.94 ms | 3,581 → 3,579 | 71 → 71 |
| Ghost of Tsushima | 90.14 ms | 82.43 ms | 116,149 → 62,505 | 553 → 708 |
| Hades II | 83.81 ms | 84.11 ms | 2,733 → 2,731 | 52 → 52 |

Ghost's startup improved by 8.5% at the cost of more mappings. The first variant without cache and grouping tuning took 104 ms and made 1,114 mappings. In Castlevania and Hades II the intervals overlap. The times only cover the local startup stretch and depend on the Mac's load.

With `--compare-stores`, eight runs per game matched with the clock replayed. Castlevania and Hades II reached the Steam request. In Ghost the comparison ends earlier, at the thread limit of the test bench. Normal startup did reach `SteamAPI_RestartAppIfNecessary`. With a real clock the number of iterations may vary. To repeat the synthetic test without installing games, use `tools/check-startup` and run the following from the repository root.

```sh
(cd target/startup && BLACK_GAME_ROOT="$PWD" BLACK_GAME_EXE=startup.exe ../release/black --compare-stores startup.exe)
(cd target/startup && BLACK_GAME_ROOT="$PWD" BLACK_GAME_EXE=steady.exe ../release/black --compare-stores steady.exe)
```

## Instanced drawing

Direct3D 11 and 12 share the selection of per-vertex and per-instance attributes in Vulkan. One record per instance is supported. According to the [Direct3D specification, section 8.4.2](https://microsoft.github.io/DirectX-Specs/d3d/archive/D3D11_3_FunctionalSpec.htm), the identifier of the first instance is zero. The start offset is applied when reading each instance buffer. A `DrawInstanced` or `DrawIndexedInstanced` call generates a single draw command. The game's independent calls are kept separate. The test runs in the local process with Vulkan. The external Direct3D 12 receiver is still limited to one instance per draw.

`instance11` verifies 4,096 pixels with two views, a negative base index and nonzero instance offsets. `instance12` verifies 36,864 pixels in three frames with program and offset changes. Three additional cases check the rejection of out-of-range reads and overflows. The suite passed 69 of 69 Windows tests and validated 24 SPIR-V modules.

```sh
tools/mac-probes instance11 instance11-oob instance11-overflow instance12 instance12-oob
tools/check-instances
```

`tools/check-instances` draws a 64 × 64 grid on the M3 Pro. Each square has its own position and color. The graphics program is warmed up and timing runs from the first call to the synchronized read. Then every pixel is verified. The medians of 12 measurements per configuration in rotating order were 4.352 ms with 4,096 calls of one instance, 0.633 ms with 64 calls of 64 instances and 0.579 ms with one call of 4,096 instances. The three variants use the same translator. This measurement compares ways of submitting the same geometry from Windows.

## Vector instructions

The emitter uses NEON to replicate an element or half of a register and to widen signed or unsigned integers. The tests cover reads in the last bytes of a region, destination identical to source and preservation or clearing of the upper half according to the SSE or VEX encoding. The static count of instructions that can be emitted added 205 in Ghost, 21 in UnityPlayer, 14 in GameAssembly and four in Hades II. This count walks the functions of the PE. It does not measure execution frequency.

`tools/mac-probes lanes` runs an x64 loop of one million iterations over eight elements, with result `0x449addc0`. The eight runs of `target/mac/release/black --compare-stores target/lanes.exe` matched after 9,000,011 instructions. The median of 12 normal runs after one warm-up was 4.738 ms on the Mac. The suite reached 70 of 70 Windows tests.

## Isolated Unity and IL2CPP test

```sh
tools/mac-probes baselib
tools/check-engine .local
```

The first command builds our own semaphore test and needs MinGW's `x86_64-w64-mingw32-dlltool` utility. Two guest threads exchange 512 round-trip signals. The test includes unbounded wait, wait with timeout, immediate poll, release of several permits and yielding the turn. With it, 71 of 71 Windows tests passed.

The second command needs x64 `UnityPlayer.dll` and `GameAssembly.dll` in the given directory. It must only be used with trusted local libraries. It prepares a temporary folder, includes `baselib.dll` if available and deletes it when done. Black gives priority to the Windows library that ships with the program. When it is missing, it implements the semaphore operations and thread identification and yield with Black's scheduler. The test does not need a Steam session.

In Castlevania's local libraries, the x64 program completed both DLL initializations, located `UnityMain` and the IL2CPP exports, called `il2cpp_alloc` for three blocks of 13, 4,097 and 65,536 bytes, verified their contents and used `il2cpp_free`. The calls to `FreeLibrary` also finished correctly. The result was `0x424c4143`. The eight control runs matched over 1,268,721 translated instructions with 14 replayed clock reads. The test does not invoke `UnityMain` or `il2cpp_init`. Scene startup, game assets, graphics and controllers require additional testing.

## Direct3D 11 compute

```sh
tools/check-shaders
tools/mac-probes compute11
tools/check-embedded-shaders --blit .local/UnityPlayer.dll .local/ghost.exe
tools/check-embedded-compute --scan .local/UnityPlayer.dll
for n in 1 2 3 4; do
    tools/check-embedded-compute --levels "$n" .local/UnityPlayer.dll
done
tools/check-embedded-compute --batch 64 .local/UnityPlayer.dll
```

Black translates DXBC 5.0 compute programs to SPIR-V. It implements thread groups, conditionals and switch-case selection, shared memory of 32-bit elements and group synchronization. Direct accesses through the linear local index avoid the per-thread check if the array covers the whole group. The compiler keeps the check for other indices and rejects barriers that come after a potentially divergent exit.

Writes use unordered access views (UAV) of one RGBA8 UNORM level on 2D or 3D textures. Volumes require the entire level and contiguous slices. Read views can use other levels of the same texture. The implementation controls overlaps and keeps the objects alive while Vulkan uses them. The current code requires all declared resources to be bound and the GPU to support the group size. Left out, among others, are write buffers, atomic operations and DXIL compute programs.

Our own `compute11` test makes 12 dispatches over two levels of 2D and 3D textures and compares exactly 19,712 texels, including the area that is left unwritten. It works without game files. On the Mac all 72 Windows tests and the 28 SPIR-V programs for Vulkan 1.0 passed. The drawing check with programs built into Unity and Ghost kept the 32,768 expected pixels.

The optional test searches a local file for mipmap generation programs. It checks the resource declarations and extracts the initial sampling positions for each parity combination. An x64 program reads the two programs found in Castlevania's copy of UnityPlayer. It runs groups of 8 × 8 × 1 and 8 × 8 × 8 over our own RGBA8 patterns. The CPU reference computes the per-axis filters without quantizing the intermediate results. In the four 2D parities and eight 3D parities, 40,160 texels per configuration were verified, with a maximum difference of one level per channel. The outputs not requested had to remain exactly at zero. All 48 combinations of parity and number of levels passed on the M3 Pro. The test does not load a scene of the game.

With `--batch 64` the GPU is warmed up once before counting starts. The interval per parity includes 64 dispatches, the copies of the four levels and their synchronized read. The comparison on CPU is left out. Three variants were alternated for 38 rounds after an initial one. The figures are medians per complete run on the Mac.

| Variant | 2D, 256 dispatches | 3D, 512 dispatches |
|---|---:|---:|
| Check on every access | 10.082 ms | 19.523 ms |
| Bounded local index | 10.081 ms | 19.341 ms |
| Bounded index and deferred image transitions | 9.968 ms | 20.336 ms |

The second variant was kept. It reduces the program from 6,068 to 5,744 words in 2D and from 11,651 to 11,327 in 3D. The time differences from the first variant are small compared with the spread. Deferring transitions was discarded because of the cost in 3D. These measurements correspond to an isolated compute load on the Mac. The validation still has to be repeated on Android.

## x87 remainder and stack

The static sweep of the Ghost of Tsushima executable found 446 occurrences of `FPREM`. Black keeps the ten bytes of each x87 stack register per thread. It emits the position changes and register releases directly in AArch64. For loads, stores and the remainder computation, the generated block calls our own ARM64 routine without going through the dispatcher. The routine computes the remainder and the quotient bits with integers of up to 128 bits. It also allows repeating the [partial reduction of FPREM](https://www.felixcloutier.com/x86/fprem) when flag C2 is still set.

```sh
cargo test --release --locked --all-features --lib x87
BLACK_COVERAGE=.local/ghost.exe cargo test --release --locked --all-features --lib arm::coverage::measure -- --ignored --nocapture
tools/mac-probes x87
target/mac/release/black --compare-stores target/x87.exe
```

In the same local copy, the emitter accepted 3,623,745 of 3,655,112 examined instructions (99.14%), against 3,621,069. The code ranges accepted completely went from 58,120 to 58,564 of 58,888. The sweep uses the exception table entries and excludes the ranges whose decoding turns out invalid. It also does not add the string instructions that are resolved through other routes. It is a code generation test. It does not indicate which instructions are reached, whether their result is correct in the game or how much is left before it can be played.

Our own x64 program `x87` computes one million remainders of the form `(2^63 + i) % 2^63` for values of `i` from one million down to one. It combines the bits of the results into a checksum that must equal `0xf3bcb34f7129e6a8`. On the M3 Pro three variants were alternated over 48 measured rounds after a warm-up. The median `elapsed_us` went down from 21.965 to 20.180 ms when emitting the stack operations directly, an 8.1% reduction in that load. Emitting the 80-bit transfers directly as well gave 20.357 ms and was discarded. It still has to be measured on the Legion.

x87 support is still partial. The supported data transfers are `FLD` and `FSTP` of memory in extended precision. Unmasked exceptions stop the program in Black. The test also covers signed zeros, subnormals, infinities, stack errors, invalid memory access and context restoration.

## Sampling and constants in Direct3D 12

Black maps the shader registers to the root signature when creating the pipeline. When recording a draw it stores the address of each table and a copy of the root constants it uses. When executing the list it checks the heap again and reads the views. That way it sees the corrections the program has made between `Close` and `ExecuteCommandLists`. Transitions invalidate the stored reads. Constant data that changes during a batch uses dynamic offsets in 1 MiB Vulkan pages.

```sh
tools/mac-probes sample12-static sample12-heap sample12-cbv sample12-root-cbv sample12-root-values sample12-mixed sample12-state sample12-stale sample12-expired-heap
tools/check-shaders
tools/check-embedded-shaders --blit12 .local/ghost.exe .local/UnityPlayer.dll
tools/check-embedded-shaders --passes12 .local/ghost.exe .local/UnityPlayer.dll
tools/mac-probes sample12-passes
target/mac/release/black --compare-stores target/sample12-passes.exe
tools/check-sampling12 --draws 512
tools/check-sampling12 --draws 2048
```

The commercial files named in the shader tests are read only from the local directory. The Windows test program loads the original shaders and uses its own geometry, constants and textures. The selection of the reference depends on the signature and the operations of the shader. Each combination is checked over 64 × 64 pixels with a GPU read. Gamma correction allows a difference of one unit in each eight-bit RGB channel and requires exact alpha.

On the M3 Pro the five compatible combinations found in the local Ghost of Tsushima executable passed. Constant color, outline, copy and two gamma correction variants were checked, with 20,480 pixels in total. In UnityPlayer six 2D combinations were checked with 24,576 pixels. The seventh uses a texture array and is still covered only by Direct3D 11. These tests do not run the game loop or measure its performance.

With `--passes12` the eleven combinations were repeated on a typeless BGRA8 intermediate image with UNORM read and draw views. After the barrier the descriptor heap is changed and the shader of the second pass reads that image to compose the RGBA8 target. Only the final result is copied to CPU memory. All eleven comparisons passed. The synthetic program `sample12-passes` reuses both targets for eight frames and swaps the halves of the image on each frame to detect stale data. It checked 32,768 pixels and returned `0xe0008000` in the eight comparison runs.

Command recording for the active list uses a read-only reference to guest memory. This allows keeping the links between blocks of translated code. With 512 draws alternating two tables, `BLACK_PROFILE=1` recorded 73 invalidations from external calls against the 2,154 of the initial route. The detailed API trace still goes through the general dispatcher.

Medians in ms over 24 alternated rounds per variant after a warm-up on the M3 Pro. Both versions use the same compact tables and the same x64 programs. Each sample checks the 4,096 pixels. The total is measured from recording the first draw to the return of `Map` after the submit, the copy and the wait. The pixel check is left outside the interval.

| Draws | Sampler | Initial recording | Direct recording | Initial total | Direct total |
| ---: | --- | ---: | ---: | ---: | ---: |
| 512 | Static | 0.885 | 0.153 | 1.700 | 0.974 |
| 512 | Table | 1.301 | 0.194 | 2.447 | 1.097 |
| 2,048 | Static | 3.592 | 0.565 | 5.830 | 2.951 |
| 2,048 | Table | 5.134 | 0.722 | 7.574 | 3.158 |

The current scope is one 2D texture per view, with one level in RGBA8 or BGRA8, a static or table sampler and constant buffers in upload memory or root constants. The dynamic uniform limit depends on the device. [Presentation across processes](#direct3d-12-presentation-across-processes) supports textures loaded from guest memory. It remains to measure on the Legion and verify presentation and controls in each game.

## Direct3D 12 compute

`CreateComputePipelineState` uses Black's DXBC 5.0 translator. Compute registers are resolved against the signature of `SetComputeRootSignature`, independently of the graphics signature of the same list. `Dispatch` keeps the root values and the table addresses. Views are read when the list is executed. Dimensions, view type, format, state and resource validity are checked. The implementation accepts DIRECT and COMPUTE lists, with a single Vulkan queue per device.

```sh
tools/mac-probes compute12 compute12-queue compute12-state compute12-stale sample12-filter features12
target/mac/release/black --compare-stores target/sample12-filter.exe
tools/check-embedded-compute --d3d12 --batch 64 .local/UnityPlayer.dll
tools/check-embedded-shaders --filter12 .local/ghost.exe .local/UnityPlayer.dll
tools/check-sampling12 --dispatches 512
```

On the M3 Pro the following results were checked offscreen.

- The synthetic shader with shared memory wrote 4,096 pixels in both list types. A texture in copy state and a view of a released resource caused the expected errors.
- Unity's 2D compute program generated up to four RGBA8 images per dispatch. For each value of `--levels` between 1 and 4, 2,720 texels were compared in four combinations of even and odd sizes. A difference of one unit per channel is allowed in the requested levels. The other levels must remain at zero. The program only uses the user's local copies.
- In `--filter12` drawing is done on a typeless BGRA8 target. A test shader reads the BGRA8 UNORM view and swaps red and blue into a second RGBA8 texture. The final draw reads that texture without a prior copy to CPU. It is checked that the change of compute signature preserves the draw table. 5 combinations from the Ghost of Tsushima executable and 6 from UnityPlayer passed, with 45,056 final pixels in total. The synthetic variant `sample12-filter` alters the image for eight frames and returned `0xe0008000` in eight compared runs.

Write barriers on a texture are applied at the next access to that image. Successive writes that keep the GENERAL layout share one memory barrier per dispatch. Already validated descriptor sets are reused while the identity of the resources remains valid.

72 samples per variant and list type were interleaved in pseudorandom order after a warm-up. Each x64 program measured 512 dispatches of 64 × 64 with barriers, copy, submit, wait and mapping of the output. Validation of the 4,096 pixels and creation of the programs were left outside the clock.

| List | Initial median | Barriers on access | Grouped barriers | Final recording |
| --- | ---: | ---: | ---: | ---: |
| DIRECT | 13.320 ms | 13.087 ms | 12.780 ms | 0.096 ms |
| COMPUTE | 13.198 ms | 13.082 ms | 13.074 ms | 0.100 ms |

The differences in total time are small relative to the variation between runs. The usual measurement program alternates 12 samples of each list type with the current build. It remains to measure on the Legion.

Write scope is limited to one-level Texture2D RGBA8 UNORM per resource, with up to eight UAV views depending on the adapter. Format queries separate sampling, draw target and write. Typed UAV load, DXIL kernels and Direct3D 12 volumes are still pending. The [readback test](#texture-readback-from-the-game) verifies the submission of compute programs to the external receiver. The three games need full tests with Steam on the Legion.

## Direct3D 12 UAV clears

```sh
tools/mac-probes compute12-clear compute12-partial compute12-mismatch compute12-invalid
tools/check-shaders
tools/check-sampling12 --clears 512
```

`ClearUnorderedAccessViewFloat` supports one-level RGBA8 UNORM 2D textures. A full clear uses `vkCmdClearColorImage`. For partial regions, Black generates a compute shader with 8 × 8 groups just once. The right and bottom bounds are exclusive. Coordinates are clipped to the image size, empty regions are skipped and inverted ones are rejected. There is a limit of 4,096 rectangles per call.

The CPU descriptor is read at record time. The GPU descriptor, the resource generation and its state are checked at execution. A global UAV barrier covers compute and transfer writes. A later clear can replace the earlier one when both use the same view and the same region or when the last one covers the whole texture. Only a UAV barrier on the same resource is allowed between them. Global barriers and intermediate accesses are preserved.

The two positive test programs checked every pixel of two 64 × 64 images. The guest program overwrote the upper left quadrant after the clear. Overlapping, empty and clipped rectangles were tested. Both programs returned `0xc0002000` in eight runs with `--compare-stores`. The two negative tests detected a GPU descriptor replaced after recording and an inverted rectangle.

### Cost of 512 clears and reading the image

On the M3 Pro 24 measurements per case and version were alternated in pseudorandom order after a warm-up. Recording, submit, copy, wait and mapping were measured. Shader preparation and the check of the 4,096 pixels were left outside the clock. The figures are medians of the whole batch in milliseconds.

| Region | All writes | Skipping the replaced ones | Final recording |
| --- | ---: | ---: | ---: |
| Full 64 × 64 image | 21.310 | 0.598 | 0.099 |
| Same 59 × 56 rectangle | 13.824 | 0.574 | 0.135 |
| Two distinct rectangles alternating | 13.660 | 13.588 | 0.157 |

Only the first two cases allow removing consecutive redundant writes. The third row keeps all 512 operations. The usual measurement command takes 12 samples per case with the current build. The times correspond to a synthetic offscreen test. Measurement on Android and per-frame times during gameplay are still pending.

## Direct3D 12 presentation across processes

```sh
tools/mac-lab --pad
tools/check-display12 --samples 9
tools/check-embedded-shaders --lab12 .local/ghost.exe .local/UnityPlayer.dll
tools/mac-build --lab-test
tools/mac-build --lab-lint
```

`tools/mac-lab` opens two ARM64 processes. The first runs the Windows PE. The second uses the DroidDeck Black receiver with an offscreen Vulkan surface. Both exchange ephemeral keys in a private directory on the Mac and use the same authenticated local transport as the Android lab variant. The `--pad` option simulates the A button and horizontal movement of the controller in the receiver. To see the RGBA bytes of each Direct3D 11 or 12 presentation, an empty directory can be given in `BLACK_LAB_CAPTURE`. Captures require reading the GPU and are disabled during timing measurements.

The receiver compiles the vertex and pixel programs and determines the number and type of descriptors from the shaders. The guest keeps a compact copy of the texels written by the CPU. A local draw, clear or compute write invalidates that copy. If there is no valid version, reading in another process is rejected. The receiver's cache distinguishes the resource generation, the view format and the updates. When it fills up, it first frees the least recently used entries that no draw in the batch is using. Each encrypted record holds up to 65,519 bytes of data. Large programs and batches are reassembled in a reusable area and the texture chunks are copied directly to Vulkan upload memory.

### Checks on the M3 Pro

- `textured12` alternated two 130 × 128 textures, changed the constants and updated one texture on the fifth frame. The test verified the 532,480 pixels of eight frames at 260 × 256 with and without a simulated controller. The x64 codes were `0xd1370008` and `0xd1300008`, respectively.
- `textured12-grid` alternated two views over 832 draws per frame with 10 × 8 scissors. The geometry starts at byte 66,048 of an 8 MiB reservation. Both the vertex upload and the commands of each frame took several messages. The 532,480 pixels matched. In each session three image uploads were sent, adding up to 199,680 bytes not counting headers. The rows in guest memory have a 768-byte pitch, of which only 520 are texels.
- `--lab12` ran five combinations of shaders extracted from the local copy of Ghost of Tsushima and six from UnityPlayer. 45,056 pixels of the receiver captures over test inputs were checked. For gamma corrections a difference of one unit in RGB was allowed. The other channels were compared exactly. The Unity pair with a texture array is still pending in Direct3D 12.
- The programs with two RGBA8 buffers and three BGRA8 buffers at 1920 × 1080 returned `0xd1270708` with simulated input. The Direct3D 11 test returned `0x70708`. The three runs completed 1,800 presentations each.

Nine runs per program were interleaved after a warm-up batch. Each run presented 1,800 frames with simulated input. The per-run mean uses the interval between the first and the last presentation response. It excludes startup, the initial upload and the captures.

| Program | Resolution | Median of means | Minimum | Maximum |
| --- | --- | ---: | ---: | ---: |
| `present12` triangle | 960 × 540 | 0.3908 ms | 0.3764 ms | 0.4005 ms |
| `textured12-live` | 260 × 256 | 0.3913 ms | 0.3800 ms | 0.3990 ms |

The textured program transferred the same three images during each long batch. The times describe different synthetic loads, without the Android compositor or synchronization with the panel. Measurements on the Legion, the physical controller and presentation of frames produced by the three games are missing.

## Intermediate surfaces across processes

```sh
tools/check-display12 --samples 9
tools/check-embedded-shaders --lab-passes12 --no-build .local/ghost.exe .local/UnityPlayer.dll
tools/check-embedded-shaders --lab-filter12 --no-build .local/ghost.exe .local/UnityPlayer.dll
```

The game can draw into a texture, apply a compute filter and use the result when composing the frame. The receiver gets each DXBC compute program once and Black translates it to SPIR-V. Only the identifiers of the intermediate surfaces and the commands needed to use them are sent. The GPU keeps the texels between command lists and between frames. The test capture reads the final frame in the receiver itself.

Each auxiliary submission has its own completion signal. Only `Present` advances the frame counter and returns XInput input. The cache protects the images whose only copy is on the GPU until the guest releases them or replaces their contents. Surfaces with draw or compute access created with the receiver connected can do without the sender's native image reservation. For CPU uploads a compact copy is kept in the sender and the Vulkan image is created only in the receiver.

The output was checked on the Mac with an Apple M3 Pro on December 13, 2026.

- `passes12-lab` drew into a typeless BGRA8 surface through a UNORM view and then read it as a texture. `filter12-lab` added a filter that writes an RGBA8 image with the red and blue channels swapped.
- `filter12-split` separated drawing, compute and composition into three submissions. `filter12-regions` combined full and partial clears, global barriers and compute writes that preserve 16 columns between frames. Both tests received simulated input.
- The four programs matched the references on 131,072 pixels in total, eight 64 × 64 frames per program, with a tolerance of one unit in RGB and exact alpha match. Each program received two texel uploads adding up to 32 bytes. The eight local runs of each one with `--compare-stores` matched.
- In each extracted-shader mode five pairs from Ghost of Tsushima and six from UnityPlayer were run. The initial pass uses those shaders with artificial data. The filter and the composition belong to the test program. 90,112 pixels were verified across both modes. The Unity pair that uses a texture array is still pending.

Nine runs of 1,800 frames per program were alternated after a warm-up batch, with simulated XInput and without captures. Each sample measures the mean time between presentation responses starting from the first frame.

| Program | Resolution | Median of means | Minimum | Maximum |
| --- | --- | ---: | ---: | ---: |
| `present12` | 960 × 540 | 0.3836 ms | 0.3795 ms | 0.3949 ms |
| `textured12-live` | 260 × 256 | 0.3840 ms | 0.3740 ms | 0.3946 ms |
| `filter12-live` | 64 × 64 | 0.5702 ms | 0.5643 ms | 0.5889 ms |

The filter returned `0xd1470708` with the A button and the simulated controller's axis. The two image uploads added up to 32 bytes of texels in each 1,800-frame run. This figure excludes geometry, shaders, commands, encryption and responses. In this test the initial CPU uploads are recorded in a prior list. The return of images to the game process is checked in the readback test.

The times correspond to synthetic offscreen programs. The local copies of Castlevania and Hades II reached the request to open Steam. Ghost of Tsushima reached `SteamAPI_RestartAppIfNecessary`. Real presentation and the controller of the three games are still pending on the Legion.

## Texture readback from the game

```sh
tools/check-display12 --samples 9
tools/check-embedded-compute --lab12 --no-build --batch 64 --levels 4 .local/UnityPlayer.dll
tools/check-embedded-compute --d3d12 --batch 64 --levels 4 .local/UnityPlayer.dll
```

`CopyTextureRegion` can bring an intermediate image or the RGBA8 presentation buffer to the game process. The receiver copies the texels at the requested point of the list and keeps the result even if there are more writes to the same image. When the GPU work finishes, it returns up to 128 MiB per list in authenticated messages. The images of one list share the transfer buffer and are returned in order.

The producer validates the destination resource, the offset and the size of the copy. On receiving the texels it rebuilds the row pitch of the READBACK buffer. A partial message can stay pending between two `GetCompletedValue` queries. The signal reaches the guest when it has all the rows. If the CPU copy is still current and there are no earlier pending reads in the same list, Black can serve the request in the game process.

The two-process tests on the M3 Pro used 259 × 68 images with 1,036 active bytes per row, a 1,280-byte pitch and a 512-byte initial offset. Each positive program checked 105,672 pixels from the x64 PE, including the areas that had to preserve earlier writes.

| Program | Case checked | Images received | Texel bytes received |
| --- | --- | ---: | ---: |
| `readback12` | RGBA and BGRA copies, presentation before waiting | 4 | 281,792 |
| `readback12-back` | Includes the presentation buffer and signal polling | 5 | 352,240 |
| `readback12-cpu` | First read resolved with the CPU data | 3 | 211,344 |

The three programs returned `0xd1500001`. Writing to a READBACK buffer that was still mapped was rejected. The drawing, filter and controller tests of `tools/check-display12` require that the guest receive no images unless it asks to read them.

The 2D shader extracted from the local copy of UnityPlayer was run with test data of four combinations of even and odd dimensions. `--levels` from 1 to 4 and `--batch` of 1, 64 and 256 were tried. In the twelve combinations, the PE checked 2,720 texels spread over 16 images, including zeros in the unused levels. The transport recorded 33,540 bytes of input texels and 10,880 of output per run. With one dispatch per dimension combination, input upload, compute and reads were tested in a single list.

With four levels and 64 dispatches per dimension combination the two routes were alternated over nine rounds after one warm-up round. The x64 program's counter adds up the time from recording the dispatches to `Map`, including synchronization, over the four combinations. Startup, warm-up, result comparison and presentation are left out.

| 256 dispatches and 16 reads | Median | Minimum | Maximum |
| --- | ---: | ---: | ---: |
| One process | 7.100 ms | 6.780 ms | 8.558 ms |
| Two processes | 7.909 ms | 7.185 ms | 11.145 ms |

In the repetition of nine batches of 1,800 frames without requesting reads, the medians of the mean times per frame were 0.3943 ms in `present12`, 0.3885 ms in `textured12-live` and 0.5876 ms in `filter12-live`. The three tests kept the simulated XInput result and returned zero bytes of images to the guest. These are synthetic measurements on the Mac, pending repetition on the Legion.

## Direct3D 11 across processes

```sh
tools/check-display11 --samples 12
tools/check-embedded-shaders --lab11 --no-build .local/ghost.exe .local/UnityPlayer.dll
tools/check-embedded-shaders --lab-switch11 --no-build .local/ghost.exe .local/UnityPlayer.dll
tools/mac-lab --readback-only --no-build --expect 0x53544731 target/stage11.exe
```

The first command builds the translator, the receiver and the synthetic x64 programs. Only the two extracted-shader commands require game files. The producer queries the capabilities of the Vulkan adapter. The receiver creates the logical device and keeps the GPU resources between frames. The session groups small commands and splits transfers that exceed a 65,519-byte message. Reads of intermediate textures return to the x64 code when the data is requested, including the non-waiting query. Reference captures are stored in the receiver separately.

Results from December 13, 2026 on the M3 Pro with MoltenVK, without using the Legion.

- The 22 readback programs returned their expected values after 321 reads and 1,549,508 bytes. Four invalid inputs were rejected. The `stage11` test wrote a 64 × 64 RGBA8 texture, copied regions and checked seven resolution levels. The ten reads added up to 55,636 bytes.
- `tools/check-display-geometry11 --readback` checked eight 256 × 64 frames in each of three routes. 131,072 pixels per route were verified. The program used two vertex streams, 16-bit and 32-bit indices, a 65,568-byte instance buffer and partial updates. The receiver returned zero image bytes to the program when it only presented. With an explicit read it returned 524,288 bytes.
- Each of the two shader tests ran five pairs from Ghost of Tsushima and seven from UnityPlayer with synthetic data. Between both, 98,304 pixels were checked. A difference of one unit in RGB was allowed in gamma correction. The second alternated programs and constants within the same frame. The texture array case is covered in Direct3D 11 and is still pending in Direct3D 12.
- The 102 general PE tests and the 199 automated tests of the receiver and the translator passed. The two optional tests also passed separately. The local copies of the games reached the Steam request during startup. None managed to present a game frame on the Mac.

### Direct3D 11 presentation cost

The test used the same 1,800-frame `present11.exe` with simulated XInput and captures disabled. The test process alternated the order of the two versions for twelve batches per version, after a warm-up. To repeat the comparison, pass `tools/check-display11 --samples 12 --baseline` the path to a copy of the reference revision with `tools/mac-build --lab` already run.

| Version | Median frames/s | Time per frame |
| --- | ---: | ---: |
| Previous receiver, `8a9b39c` | 2,579.53 | 0.3877 ms |
| Receiver with resources and reads | 2,601.60 | 0.3844 ms |

The median from the start of local authorization to the confirmation of the first frame was 27.724 ms in the new version. The reference lacked that measurement. Time per frame was computed from the rate after the first frame. The change between medians was less than 1%. The values measure the synthetic offscreen program and exclude the Android compositor and panel.

## Direct3D 11 compute across processes

The translated x64 process sends the compute shader once when creating it. Black's receiver executes the commands and keeps the RGBA8 textures on the GPU. Up to 256 consecutive `Dispatch` calls with the same program, dimensions and resources share one transport record. Vulkan executes all the calls and keeps the memory dependencies between them. A different operation closes the group. The `--single-dispatch` option disables grouping.

```sh
tools/mac-probes volume11 volume11-short
tools/check-display11 --samples 9
tools/check-embedded-compute --lab11 --no-build --batch 64 --levels 4 --compare-dispatches 16 .local/UnityPlayer.dll
tools/check-embedded-compute --lab-present11 --no-build --batch 64 --levels 4 .local/UnityPlayer.dll
```

The last two tests read two DXBC shaders from a local copy of UnityPlayer and use synthetic inputs. The presentation test uses only the 2D shader. On December 13, 2026 the following results were obtained on an M3 Pro with MoltenVK.

- Generating four levels, 2,720 texels were checked in four combinations of even and odd dimensions in 2D and 37,440 in eight combinations in 3D. The tolerance was one unit per written channel. Unwritten levels had to remain at zero.
- The draw sampled the four levels of the 2D texture in 32 × 16 quadrants. The receiver verified through captures the 8,192 pixels of four frames. The x64 program presented without reading images back.
- `volume11` checked 234,132 bytes in 15 reads, with five levels of a 33 × 21 × 25 texture, separation between rows and between planes, copies and updates. A plane one byte shorter than required was rejected.
- The receiver's readback battery reached 24 programs, 340 reads and 1,862,488 bytes. Five invalid inputs were rejected. The 104 general PE tests and the 209 tests of the translator with the receiver passed. The two optional tests were run separately and both passed.

The table shows the median of 16 runs per mode after a warm-up, alternating their order. The x64 program's clock covers the `Dispatch` calls, synchronization, the copies and the return of data up to `Map`. Startup, shader compilation and the warm-up read are excluded. The records in the table correspond only to the measured calls.

| Texture | Calls | Individual records | Grouped records | Individual time | Grouped time |
| --- | ---: | ---: | ---: | ---: | ---: |
| 2D | 256 | 256 | 4 | 9.602 ms | 9.021 ms |
| 3D | 512 | 512 | 8 | 19.739 ms | 19.805 ms |

The reduction in command traffic was reproducible. The median went down 6% in 2D and up 0.3% in 3D in this batch. There is variation between runs. In the separate 1,800-frame presentation test with a simulated controller, the median of nine samples was 27.596 ms to the first frame and 0.3875 ms per later frame offscreen. These figures describe the test programs on the Mac. The games still have to be measured on the Legion.

## Direct3D 11 GPU queries

Black supports `EVENT`, `TIMESTAMP` and `TIMESTAMP_DISJOINT` in the receiver when the adapter offers the corresponding capabilities. The x64 code can check whether the GPU finished the work and compute times with the Vulkan clock. A `GetData` on an unfinished query returns `S_FALSE`. With `D3D11_ASYNC_GETDATA_DONOTFLUSH` the check does not force pending work to be submitted to the GPU.

Each frame's confirmation can include up to 64 results along with the controller state. The rest are read separately when requested. A new mark invalidates the previous result of that query. In frames without queries the 24-byte response is kept.

```sh
tools/check-display11 --query-samples 11 --samples 11
tools/mac-lab --no-build --queries-only --expect 0x51313154 target/query11.exe
tools/mac-lab --no-build --pad --expect 0x70708 target/presentquery11.exe
tools/mac-lab --no-build --single-query --pad --expect 0x70708 target/presentquery11.exe
```

- `query11` checked explicit submission with `Flush`, querying without submitting, releasing objects with pending marks, reusing the clock and creating a second device on the same connection.
- `queryburst11` repeated the marks of 66 events per frame and released one before presenting. With three time queries and another event, 69 results per frame were obtained. In four frames 256 results were received along with the controller state and 20 separately. The 960 × 540 captures matched byte for byte the four of `presentshort11` without queries, both when grouping and when requesting the 276 results individually.
- `presentquery11` read four results per frame and repeated the read of the final mark. In 1,800 frames 7,200 results and 1,800 repeated reads were checked. Grouping them eliminated the 7,200 independent requests to the receiver. The x64 program did not request pixels back.

### Cost of queries

Medians from December 13, 2026 on an M3 Pro with offscreen MoltenVK and simulated XInput. Each comparison alternated the order for 11 runs per mode after warm-up, with captures disabled. The first time includes channel authorization. The next is computed from the first confirmed presentation to the last. To compare the route without queries, add `--baseline` with the path of a copy of `895152a` built with `tools/mac-build --lab`.

| Program and mode | First frame | Time per later frame |
| --- | ---: | ---: |
| `presentquery11`, separate queries | 28.580 ms | 0.7969 ms |
| `presentquery11`, results along with the controller | 28.802 ms | 0.4625 ms |
| `present11` without queries in `895152a` | 27.899 ms | 0.3904 ms |
| `present11` without queries in the new version | 38.038 ms | 0.3945 ms |

In the case with four results per frame, grouping reduced the time per frame after the first by 42%. The comparison without queries gave a difference of 0.0041 ms per frame and an increase of 10.139 ms to the first frame.

In a second comparison without queries, after another warm-up run and 20 batches per version, the medians were 28.251 ms to the first frame and 0.3901 ms per later frame in the reference, against 27.753 ms and 0.3905 ms in the new version. The initial delay of the first batch did not reproduce. These measurements include the communication between the two processes on the Mac. Verifying times and controls with the games on Android is still pending.

The 107 x64 test programs, the 211 translator and receiver tests, and the two optional tests with local files passed. The three commercial executables reached the Steam request on the Mac. Running the games with the Legion's Steam session is left for the next test on the device.

## Unity project for Windows

On December 13, 2026 our own scene was built in Unity 6000.3.30f1, with the Windows x64 Mono player and Direct3D 11. The Mac editor needs the Windows Build Support module for Mono. The script prepares the project under `target/unity-probe`. It does not distribute the editor or the player.

```sh
tools/build-unity-probe "$UNITY_EDITOR"
tools/mac-lab --unity-probe
tools/mac-lab --no-build --unity-probe --pad
```

The camera starts red. The update code picks blue while it has not seen the first controller button and green after the press. It requests exit after 120 updates with code 41 or 42. The trial still ends with an error before presenting a frame. In the first run module enumeration was missing. After adding the shared TEB, function tables, temporary files, time conversions, rotates with carry and color blending, the engine created textures and buffers and got to audio startup. FMOD reported a device error before an invalid access. This project makes it possible to reproduce Windows and Unity problems without Steam. Castlevania uses another Unity version with IL2CPP.

## Graphics state and pixels

The x64 programs `blend11` and `blend12` verify 4,096 and 36,864 pixels respectively. The Direct3D 11 test includes dynamic constant factors, write masks and state restoration. The Direct3D 12 one checks blending with one and two instances and the destination alpha channel. The translator generates Vulkan variants for the static factors and operations. In Direct3D 11 a change of constants only is emitted into the command buffer without recompiling the variant. In Direct3D 12 only static factors are accepted.

The Direct3D 12 fixed-state validator is shared with `tools/check-pipeline12`. Five rejections captured during Ghost's startup corresponded to a single alpha blend combination. The record was reproduced on the Mac before and after the change. The pixel test uses our own shaders and runs separately.

In nine interleaved passes of 1,800 frames of `present11`, the median on the M3 Pro Mac was 0.3906 ms per frame, against 0.3897 ms in `db5665c`. The times to the first frame were 28.566 and 29.275 ms respectively. With `tools/check-display12 --no-build --samples 5`, the medians of mean time per frame were 0.3867 ms in `present12`, 0.3900 ms in `textured12-live` and 0.5819 ms in `filter12-live`. These are synthetic offscreen tests. 111 local x64 programs and 26 two-process readback trials for Direct3D 11 passed, with 356 reads and 2,113,004 bytes.

## Frame waiting and shader precision

The x64 PE `wait11` uses a 1920 × 1080 window and two buffers with the DXGI parameters that Unity requested on the Legion. It checks the descriptors of the swap chain, the texture and the view, the lifetime of the resource when the view is kept and the latency limits of `IDXGISwapChain2`. It presents eight frames and requires the wait of each one to consume a signal. The signal is restored when Black finishes presenting. Offscreen mode completes the Vulkan work before returning control. The shader input flag is reflected in the buffer descriptor. Sampling that buffer from a shader is still pending.

The `blend12` trial enables independent blend with a single color target, as in the first configuration recorded from Hades II. The pixel checks and the rejection of multiple targets are kept. The `precise_color` case of `tools/check-shaders` uses DXIL from our own program compiled with DXC. The reader accepts the `dx.precise` instruction metadata, validates the node and marks arithmetic without fast optimization permissions with `NoContraction` in SPIR-V. The test checks the decorations and runs `spirv-val`. Other kinds of instruction metadata still give an error.

With the receiver rebuilt and latency control implemented, `wait11` also presented eight frames when separating the Vulkan process from the translator. In nine interleaved passes of 1,800 frames of `present11`, the median time was 0.4101 ms per frame against 0.4073 ms in `db5665c`. To the first frame, 29.395 and 28.924 ms were measured respectively. These figures do not allow claiming a speed gain. All 112 x64 executable tests on the Mac passed.

## Reproducible startup cases on Windows x64

`tools/mac-probes iocp cbv66 sampleback11` rebuilds only the three programs of this batch. To check the same binaries on the Legion after reserving the device, run `tools/android-probes "$SERIAL" --reuse-pe iocp cbv66 sampleback11`.

- `iocp` verifies the order of the packets, a notification from another thread, reading and writing with `OVERLAPPED` on a temporary file and batched removal. The wait yields to the cooperative scheduler. Access to host storage remains synchronous. There is no APC execution.
- `cbv66` checks 4,096 pixels with the in-house `solid` shader for Shader Model 6.6. Each half of the image uses a different color constant. The program computes `mad(tint, 0.5, 0.25)` with DXIL operation 46 and compares the resulting colors. `tools/check-shaders` separately validates accesses from the vertex and pixel stages with `shifted` and `tinted`.
- `sampleback11` creates linear and sRGB views over the window's RGBA8 buffer, reads the color in a compute shader and verifies 256 pixels after changing it. The auxiliary texture is reserved at the first dispatch that needs to read the buffer. Vulkan copies the image inside the GPU and each view reuses that copy until it is written again, bound as a target or the frame is presented. With the separate receiver, eight dispatches, four records and four readbacks of the 8 × 8 result were verified, 1,024 bytes in total. The sRGB target for writing is still pending.

The static measurement `arm::coverage::measure` counts the instructions of function ranges that could be decoded completely. It omits `NOP` and `INT3` and separates the string operations handled by the dispatcher. It does not measure frequency of use, translation correctness or compatibility with Windows services or the GPU.

| Local file | Instructions emitted directly | Instructions analyzed | Ranges discarded by decoding |
| --- | ---: | ---: | ---: |
| Ghost | 3,623,759 | 3,655,112 | 797 |
| Hades II | 836,048 | 836,142 | 130 |
| Castlevania, UnityPlayer | 5,772,262 | 5,773,101 | 394 |
| Castlevania, GameAssembly | 11,565,356 | 11,565,779 | 1,104 |

Castlevania's startup executable contributed only 147 instructions to this analysis and 306 ranges could not be decoded. The two libraries are measured separately.

In another interleaved batch of nine passes of 1,800 synthetic `present11` frames, with buffer readback available and before the changes to `FMad` and the thread aliases, 0.3974 ms per frame were measured against 0.3909 ms on `db5665c`. The first frame took 29.466 ms against 29.442 ms. 7,200 queries and 1,800 repeated reads were checked in both modes. The +1.66 % difference in time per frame deserves follow-up. The measurement does not estimate the games' FPS.

### Shader diagnostics and pixel coordinates

When translation of the Direct3D 12 vertex shader fails with `BLACK_LOG` active, the pixel shader is analyzed too. An in-house PE with a wrong vertex stage and the `trig` function recorded both rejections in the same request. The success path still compiles each stage only once. In memory errors, the `BLACK_LOG=recent` history distinguishes the threads and the module-relative address. The function lookup in the Windows tables only runs after the fault.

`project` and `screen` reproduced, respectively, the integer constant and system input errors. The 38 modules of `tools/check-shaders` passed Vulkan validation and the 117 Mac PEs passed their checks, including `screen66`. The lab battery passed 264 tests and skipped two optional ones.

It was compared with `382ef93` on Apple Silicon, alternating the order of the two `tools/check-shaders` binaries for nine rounds with no simultaneous builds. Each figure is the median of nine `BLACK_BENCHMARK_SHADERS=1` results, each with eleven samples of 2,000 shader pairs. The unit is nanoseconds per translation and link of a vertex and pixel pair. The differences are within the spread of the samples.

| Input | Baseline | Current |
| --- | ---: | ---: |
| DXBC | 1,462 | 1,461 |
| DXBC arithmetic | 2,583 | 2,587 |
| DXBC masks | 2,203 | 2,203 |
| DXIL | 16,739 | 16,762 |

With the float comparison, fragment discard and the last partial row of the constant buffer, the 40 modules and the 118 PEs passed. The same interleaved test against `7257c81` gave 16,681 ns against 16,835 ns for DXIL, 1,442 against 1,459 for DXBC, 2,580 against 2,583 for arithmetic and 2,190 against 2,175 for masks. This variation does not demonstrate a performance improvement. `tools/mac-probes cutout66 screen66 cbv66` lets you check clipping, coordinates and constant colors separately.

### Register spaces and DXIL sampling

`tools/mac-probes sample66` creates two contiguous draw targets inside one texture. The vertex shader uses an offset from `b0, space0` and the last row of a 128-byte buffer at `b0, space1`. Both values change between halves. The pixels read `t0` and `s0` from space 1. 4,096 pixels and the result `0xe0001000` were verified on local Vulkan. The PE opens neither a window nor the separate receiver. The same HLSL compiled for 6.0 and 6.6 produced identical SPIR-V after linking. 44 modules, 119 PEs, 222 Mac unit tests and 267 lab tests were validated, with two optional ones skipped in each unit battery.

The root signature resolves the spaces when the pipeline is created. Draw calls keep the Vulkan descriptor layout and the table cache. In the nine interleaved rounds against `e3c1e65`, the median translation and link of the reference DXIL pair went from 16,562 to 16,525 ns. The three DXBC variants changed between −0.99 % and +1.32 %. The reference pair does not include the new sampling.

### Color textures and conditions

On the local GPU, `tools/mac-probes --reuse-pe attachment11 attachment11-swap select66` validates the linear and sRGB views over the same storage, the sRGB view of the swap chain and the selection of boolean and float values in DXIL shaders. 32,768, 4,096 and 36,864 pixels are compared, respectively. The new color target path runs in the local process. The remote viewer protocol does not carry those operations yet.

The full battery passed 122 of 122 PEs on the Mac. The unit tests passed 222 local cases and 267 in the lab, with two skipped in each configuration. `tools/check-shaders` validated all 46 SPIR-V modules.

### Depth and shader branches

`tools/mac-probes --reuse-pe depth11 cast66` reproduces two requests received on the Legion. The first PE checks 8192 pixels in two readbacks after combining color and depth with stencil. The second checks 36,864 pixels using type conversions, branches and convergence values in DXIL. The depth state for now accepts the D3D11 default value with one color target. DXGI 19 or 20 textures and format 20 views without multisampling are used. A resource with undefined initial contents starts with depth 1 and stencil 0.

When the view changes, the shader binding is kept and the pipeline is chosen again if the effective format or the presence of depth changes. With `tools/check-display11 --no-build --samples 9 --baseline PATH`, 26 readback programs and 7200 query results were also checked. For each binary, nine batches of 1800 synthetic presentation frames were alternated on an M3 Pro. The median frame time was 0.4177 ms with `7e19727` and 0.4137 ms with the new targets. The median time to the first frame went from 28.720 to 29.314 ms. These measurements belong to the lab presentation trial.

With `BLACK_BENCHMARK_SHADERS=1 ./check` from `target/shader-probe`, the translation and linking of a pair of single-block shaders was measured. The first trial with branches gave 17,658 ns against 16,637 ns on `7e19727`. After separating the end of the bit stream from the frequent read, reusing abbreviation storage and simplifying short integers, nine alternated rounds gave 12,152 ns against 16,756 ns. The three DXBC trials changed by less than 1.4 %.

#### Reproducing a DXIL error

In a cycle with a single run per title, `BLACK_TEST_SHADER_PAIR=1` keeps the first pair of shader containers whose translation fails. When it is recovered, the cycle prints the command `tools/check-embedded-shaders --pair12 .local/shader-pairs/HASH.pair`. The command translates both stages independently, validates the generated SPIR-V with Vulkan 1.0 and checks the link between them. It can be repeated after editing the translator without opening Steam. The pipeline state, resources, drawing and input still need to be tested on the Legion.

The capture is optional and is limited to two valid DXBC containers of up to 1 MiB each. The file is checked by SHA-256 and saved with 0600 permissions inside `.local/`. The tablet's copy is deleted along with the trial's temporary directory. Game pairs are private and must stay out of Git.

To repeat the comparison, use `tools/compare-shaders --baseline PATH` with a separate copy of Black. It checks that the input files are identical, alternates both processes and reports the medians. A second run against `7e19727` measured 12,234 ns against 16,897 ns for DXIL, a 27.6 % reduction.

### Dynamic reads and window query

The first pair captured from Hades II made it possible to reproduce on the Mac the classification of special values, the integer limits, two branches with a common exit and the dynamic index of a constant buffer. The application's pair now translates and links, and passes Vulkan 1.0 SPIR-V validation. Its contents are kept only in the private test directory. The independent `indexed66` test checks that the three branches are told apart and that out-of-buffer accesses are avoided even for negative indices.

125 x64 PEs, 231 core tests and 276 lab tests passed, with two skipped per configuration. 51 shader modules were validated. After adding nested branches, nine rounds of `tools/compare-shaders` against `7e19727` gave 12,284 ns against 16,486 ns per single-block DXIL pair. The three DXBC cases changed between −0.41 % and +0.54 %.

The Win32 query `DwmGetWindowAttribute` for `DWMWA_EXTENDED_FRAME_BOUNDS` returns the rectangle of the surface that Black manages. Negative coordinates, movement, maximizing, destruction and message windows are checked. Support for other attributes is limited to values 1, 5 and 14.

### Direct3D 12 depth

Black supports a D32_FLOAT view of a single-sample D32_FLOAT or R32_TYPELESS texture together with one color target. The `depth12` and `depth12-read` tests check 4096 pixels each with depth writes and reads. The eight comparisons with two masks and three depths were also tested on Vulkan. Copies, sampling from shaders, drawing without color and sending the view to the remote viewer are still pending. The `pso12-v2` record allows the comparison and the mask to be reproduced on the Mac. A v1 capture that enables depth lacks those two fields and is reported as incomplete.

127 PEs, 235 core tests and 280 lab tests passed, with two skipped in each Rust suite. In five rounds of 1800 offscreen frames, the medians of mean time stayed at 0.3966 ms for `present12`, 0.4004 ms for `textured12-live` and 0.5985 ms for `filter12-live`. In nine rounds of Direct3D 11, 0.4242 ms were measured against 0.4104 ms on `7e19727`. The comparison should be repeated to isolate that 3.4 % difference.

### DXIL depth output

Pixel signatures can include one color and one scalar `SV_Depth` output in any order. The compiler checks the indices, masks and types of both signatures, emits `FragDepth` with `DepthReplacing` and keeps the scalar value until the store. 52 SPIR-V modules, 128 PEs, 235 core tests and 280 lab tests passed, with two skipped in each Rust suite.

`tools/check-embedded-shaders --pair12` with no paths validates all local pairs and makes it possible to identify several translation failures in the same pass. With two pairs, the median time to compile the checker and validate them dropped from 1.055 s to 0.395 s in three rounds per version by avoiding optimization of the diagnostic executable. The overflow checks are kept. The game's translator keeps its optimized profile.

The two Hades II pairs were linked and validated. In nine rounds of the quick synthetic test, DXIL translation and linking measured 12,090 ns against 16,316 ns for `7e19727`. In 13 additional rounds of Direct3D 11 presentation, 0.4258 ms against 0.4207 ms per offscreen frame were measured, a 1.2 % difference.

### Isolated verification for parallel work

Stage the files to be tested with `git add` and run `tools/check-staged` from Black. The checker prints the identifier of the index tree and extracts only that content into a private temporary directory. It rebuilds the PEs, checks shaders, tools, core and lab on the Mac and builds the Android ARM64 version and tests. Each group prints its time. At the end the temporary copy is deleted and it checks whether the index changed. You can compare the validated identity with `git rev-parse 'HEAD^{tree}'` after the commit. Neither the local game files nor the device take part. The incremental commands are still available for individual iterations.

### BC7 textures, keyboard and process parameters

The `bc7_12` test uses BC7 blocks generated in the PE, with a 512-byte offset and a row pitch of 256. It checked the 4096 pixels of two views, linear and sRGB, of a typeless texture. The upload uses the native blocks in Vulkan. 2D textures with one layer, one level and one sample are supported, with no use as a color target or storage. The remote viewer does not accept BC7 yet. With seven rounds of 1800 frames, the offscreen medians were 0.3887 ms for `present12`, 0.3942 ms for `textured12-live` and 0.5993 ms for `filter12-live`. An alternated repetition of Direct3D 11 over 15 rounds gave 0.3957 ms per frame against 0.3982 ms for `7e19727`. The earlier difference was not reproduced consistently.

The keyboard supports `MapVirtualKey`, `MapVirtualKeyEx`, `GetKeyNameText` and `ToUnicode` for the US layout. IME and Alt combinations with the numeric keypad are missing. The PEB provides normalized process parameters before the TLS callbacks, heap and critical section. The UTF-16 environment is updated per entry. Startup, paths and User32 were verified with independent PEs.

### R8, RG8 and BC blocks in Direct3D 12

The texture read path uses each device's capabilities for R8, RG8 and the seven BC families. Typeless creation is distinguished from sampling with a concrete view. The Vulkan queries are stored on the device and the copy length depends on the block dimensions and the row pitch. The `r8_12`, `rg8_12`, `bc1_12`, `bc4_12` and `bc7_12` tests compared 20,480 pixels. BC1 transparency and the handling of padding between rows were also tested.

The desktop process does not initialize WinRT when querying a thread's policy. It was checked with the current process token, a token opened for query and the same token after it was closed. The long path query on Black's volume keeps the spelling of existing names when there are no aliases. The tests include Unicode, extended prefixes and writing over the input.

246 core tests and 291 lab tests passed, with two skipped in each suite, and 134 PEs. In the startup comparison of the process parameters with `8354745`, 31 alternated rounds after two warmup rounds gave 4200 against 4212 µs in `startup.exe` and 421 against 414 µs in `steady.exe`, with the same results and instructions.

### Optional functions, thread errors and C strings

The `modules` test distinguishes a valid symbol from a missing one in Black's bcrypt implementations, also by case and ordinal. `threads` checks that [each thread's error mode](https://learn.microsoft.com/en-us/windows/win32/api/errhandlingapi/nf-errhandlingapi-setthreaderrormode) survives a wait, that it does not alter the process mode and that invalid flags are rejected. The R8 tests request 4 KiB alignment on a small texture and check the rejection for one that does not fit in the limit.

`byte-sets` exercises searches by byte set, empty strings and characters with the high bit set. `byte-length` makes 10,000 calls to `strlen` with offsets from 0 to 31 over 1023 bytes. To compare, build with `tools/build-probe byte-length` and run the same `target/byte-length.exe` with both Black binaries, alternating the order. Check 102,297 instructions, 10,000 imports and the result 0x99bbf8. Against the graphics version of `8354745`, the medians of 21 rounds after two warmup rounds went from 23,030 to 2,064 µs in the initial trial and from 32,160 to 3,649 µs in the repetition with the suite's PE. The terminator search no longer needs to build a UTF-16 buffer and convert it to String.

### Asynchronous work, Windows memory and numbers

The cooperative scheduler reuses each worker's context, stack and local storage. The `threadpool` test keeps the only worker busy, cancels eight pending tasks of another object, checks that the work in progress continues and uses the same thread again for the rest of the 34 executions. Cleanup groups and custom finalization routines are not supported yet. The `global` test covers 16 calls for fixed and movable memory, including preserving data when growing and freeing after discarding a block.

The `decimal` test checks 32- and 64-bit conversions with narrow and wide text, C numeric format, underflow and pointers to the end of the number. To isolate the preservation of translator links, it was compiled with `-DITERATIONS=4096` and the same implementation was compared with and without the check of write destinations in `vm.rs`. In 21 alternated rounds after two warmup rounds, the median went from 19,280 to 5,346 µs and host dispatches from 118,802 to 49,187. Both versions returned 0x44454331 with 196,678 instructions and 24,580 imports. As a control against `cdec97d`, `byte-length` went from 2,201 to 2,248 µs with 20,006 dispatches in both cases. These measurements apply only to the test programs on the ARM64 Mac.

### Waits and repeatable comparisons

`poolwait` verifies disarming, the signal before and after registration, rearming and the expiration of a 30 ms relative interval. The wait only occupies a worker after receiving the signal or reaching the timeout. The scheduler updates the addresses of the new stacks before transferring control. `threads` checks reading the context of a queued thread also when the suspend count is zero. In the cooperative scheduler, its registers stay stable during the read.

To measure deterministic programs, save a copy of Black before changing it and run, for example, `tools/compare-probes --baseline .local/black-base --samples 21 target/decimal.exe target/byte-length.exe`. By default it compares with `target/mac/release/black` and alternates the order. It rejects the samples if the return value, the instructions or the number of imports vary, even in the two warmup rounds. When comparing changes to the PE itself, use the same executable with both translators.

### Reusing a verified build on the Legion

`tools/check-staged --keep` keeps the working directory with the test binaries when all suites pass and the index is unchanged. The output reports `verified_workspace` and the `.verified-tree` file identifies the version. In that directory you can run `tools/android-unit`, `tools/android-probes --reuse-pe` and `tools/legion-cycle`. Use an absolute path to `DROIDDECKCTL` and to the local CRT directory. The Legion locking protocol is kept. The `.local` link shares the logs and the Steam recovery path with the project. Use the test directory without editing it and discard it after verifying shutdown and restore.

The `backtrace` test checks the frames and the hash of a Win64 stack with MinGW metadata. When investigating C++ exceptions, `BLACK_GUEST_DEBUG=1` can log the type name from the [Visual C++ exception metadata](https://devblogs.microsoft.com/oldnewthing/20100730-00/?p=13273/). It is used only for diagnostics. The thrown object is not logged and the execution flow is not changed.

`hdr12` checks 1,536 pixels in RGBA16F and their RGBA8 equivalents after sampling the texture. It also checks that a request for zero samples receives an argument error and that a one-sample request honors the row pitch. The remote lab path still excludes RGBA16F surfaces.

### Cost of capturing the stack

To repeat the measurement on ARM64, build `backtrace` with the parameters of `tools/build-probe` and `-DITERATIONS=2048`. The executable invokes the capture 16,384 times with different combinations of limit, skip and hash. With `tools/compare-probes --samples 21` against `8491dff`, the median dropped from 22,137 to 5,274 µs and host dispatches from 399,362 to 32,800. Both results were 0x42545243 with 2,605,068 translated instructions. The profile recorded zero invalidations due to imports against 16,384. Invalidations are kept when the frame buffer or the hash can overwrite code. As a control, the `threadpool` median went from 593 to 576 µs, with the same 292 dispatches.

### Command lists and console output

`device5` walks device interfaces up to ID3D12Device5 and list interfaces up to ID3D12GraphicsCommandList4. It checks identity and references, closed lists, unprotected resources and notification of one or all signals. `renderpass12` verifies 4,096 pixels after two passes over the same target. `immediate12` checks writes to GPU memory, markers and readback after the queue completes. Support for these interfaces is partial. Ray tracing, resolving samples in the pass and writing over read buffers that stay mapped during execution are left out.

Console outputs with no reader only keep their position and length. The tests check both with more than 16 MiB and after redirecting the output to a file. The quota still applies to files.

### C++ exceptions, file requests and number formatting

The earlier diagnostic option is still independent from walking [MSVC's compressed C++ tables](https://devblogs.microsoft.com/cppblog/making-cpp-exception-handling-smaller-x64/). Black looks for a catch before running the first cleanup. `exception4` checks a different type before the correct one, catch by reference, the destructors before and after the catch and the restoration of RBX and XMM6. `exception4-bad` requires the translator to reject a nonexistent continuation index. Support covers single types with no inheritance adjustment. Catches by copy, rethrows and nested handlers are still pending. For static functions, the structure of the maps is checked. The function table on its own lacks the handler's name.

`iocp` checks the rejection of the BypassIO request, the compression query and an asynchronous write and read through the conventional path. The controls are resolved inside the virtual file system. The implementation does not send operations to physical devices.

`printf` reproduces the C library call that stopped in Hades II. It checks narrow and wide output, significant precision, signs, rounding and two- and three-digit exponents. On Apple Silicon, with `-DITERATIONS=8192` and 21 alternated samples, the program's median dropped from 13,348 to 9,168 µs by keeping links for data outputs. It went from 65,545 to 16,400 host dispatches, without changing the return value 0x43525447. The unit test checks that links are invalidated when the output touches executable code. The stack capture control went from 5,053 to 5,051 µs and the task one from 526 to 518 µs.

### Bit counting, chained functions and text

The `popcnt` test reproduces Ghost's instruction with 4,096 64-bit values and result 0x1ffa6. The translation uses NEON CNT and ADDV. The native tests also verify 16 and 32 bits, unaligned memory, flags and the CPUID bit. When looking for exception handlers, chained function records are followed up to the primary one, with a limit of 32. To recover the caller's registers, it starts from the original fragment.

`printf-text` checks the composition of text in guest memory. In the 41-sample ARM64 test with `-DITERATIONS=8192`, reading the string bytes directly reduced the median from 6,619 to 3,509 µs. `printf` dropped from 9,168 to 6,991 µs. In a first version `byte-length` got 3.9 % worse. By avoiding the copy of the name and the general import walk in strlen, the median of this test went from 1,971 to 1,077 µs relative to the starting point. The variants kept the return values and the instruction, dispatch and import counts. The `threadpool` control went from 537 to 528 µs.

### String queries and buffer reads

With `-DITERATIONS=1024` in `byte_sets.c` and 31 samples against `134f61a`, keeping the links for queries without writes lowered the median from 23,025 to 2,395 µs. Host dispatches went from 156,674 to 69,654 with 34,816 imports and the same result 0x42595445. The specialized strlen path was kept. The `byte-length` control went from 1,089 to 1,067 µs.

`memory12` creates an 8 MiB upload buffer and checks the copies at the end of the buffer when creating resources with state COMMON. The restrictions on the access states of upload and readback memory are kept. In the SSE and AVX rounding tests, registers, memory, immediate modes and MXCSR are checked. Updating the precision and invalid exceptions in MXCSR is still pending.

### Translation cache budget

The translator's active pages are counted only once even if they have several published entries. The initial limit is 12 MiB and it is raised to 64 MiB when 64 addresses are compiled again within a window of 128 samples. Approximately one address in every 16 is sampled and up to 8,192 distinct samples are kept. The second limit of 65,536 entries includes the weight of the merged blocks. The direct jump table keeps its size. Reserve pages, metadata, the game's buffers and video memory are accounted separately.

Interleaved comparison with `f9756d4` on the M3 Pro, two warmup rounds per executable and median of `elapsed_us`. Use `tools/build-probe jitset` and `tools/compare-probes --baseline PATH --samples 13 target/jitset.exe`. For the second case, build the same assembly with `-DBLOCKS=46000 -DROUNDS=4`. Equality of the result, the translated instructions and the import calls was checked in each pair.

| PE | Samples | Before | After | Compilations before and after |
| --- | ---: | ---: | ---: | ---: |
| jitset | 13 | 224.281 ms | 22.374 ms | 73,741 and 6,147 |
| 46,000 blocks, four passes | 9 | 617.215 ms | 172.152 ms | 184,005 and 46,003 |

Up to the first Steam request of the local executables, over 13 pairs, Castlevania went from 120.012 to 119.793 ms, Hades II from 85.134 to 84.924 ms and Ghost from 91.798 to 93.484 ms. All three kept the instructions, the imports and the stopping point. In Ghost the variant with a fixed 64 MiB limit reached 66,715,648 active bytes and was discarded. The adaptive version used 12,582,912 at the same point. These measurements only cover local startup without a Steam session.

`buffersrv12` verifies the creation of RAW, structured and typed buffer views and the copy of descriptor ranges to a shader-visible heap. `buffersrv12-oob` checks the rejection of a RAW view that exceeds the buffer by 16 bytes. Reading from a shader needs additional support.

### Reproducing a D3D11 shader and indirect drawing

With `BLACK_TEST_SHADER_PAIR=1` a single run can also recover the first D3D11 vertex, pixel or compute shader that could not be translated. The tool verifies the SHA-256 hash and the length of the container before saving it with private permissions in `.local/shaders11`. The output includes the reproduction command. To validate all the files again, run `tools/check-embedded-shaders --shader11`. The SPIR-V of each stage is checked separately. The `--pair12` path also checks the link between stages.

The rejection of an unused input was reproduced on the Mac with `unused11`. With `position11` an SV_Position rejection was saved, the error was reproduced with the private file and the corrected translation was checked. The x64 program validates 24,576 pixels with coordinates and interpolated color. The second trial is a hypothesis for Castlevania's system value. The `sample12-empty` and `bc1_12-empty` texture tests reproduced Vulkan error −3 and checked the first read in two formats without copying all the texels beforehand.

Independent signatures can be created for DRAW, DRAW_INDEXED and DISPATCH. `indirect12-draw` and `indirect12-indexed` each checked 36,864 pixels. ExecuteIndirect reads the arguments and the optional counter from upload buffers when the list is submitted, accepts padding between records and keeps the graphics resources bound within the batch. The negative cases check limits and replacement of the buffer after closing the list. GPU-written arguments, indirect compute dispatch and root signature changes within the batch are missing.

With `tools/compare-probes` and 15 pairs against `7b31c51`, the median times on the M3 Pro changed by +0.86 % in `triangle12`, −0.74 % in `sample12-heap`, +0.18 % in `triangle` and −0.46 % in `instance12`. The results, instructions, import calls and returns to the dispatcher were preserved.

### Indexable temporaries and Direct3D 12 captures

The pixel shader recovered from Castlevania passed translation and SPIR-V validation on the Mac. The synthetic tests `indexed_ps` and `fetch_ps` exercise relative access to a table of literals and explicit reads of 2D textures. They check 24,576 and 4,096 pixels on Vulkan, respectively.

When `BLACK_FRAME_DIR` is enabled with an existing private folder in the offscreen path, Black copies only the selected presentations. CPU sampling uses the normal GPU acknowledgment. `present12.exe` returned `0xd1200708` with 367,379 translated instructions with and without captures. A variant with 2,050 presentations saved the four samples of 172,800 bytes each. The RGBA and BGRA variants gave the same RGB values.

### Concurrent PE builds and placed resource tests

Since `8b8319f`, `tools/check-staged` builds the PEs from the index at the same time as it compiles the translator. It only runs `tools/mac-probes --reuse-pe` when both tasks confirm success. Each tree is extracted into a new private directory. In a run with `8198d22` the cycle took 150.60 s. With the change it took 71.03 s, including 46.92 s of PE compilation and 12.35 s to check the 166 results. The load on the shared Mac varied. The times of those two runs do not isolate the saving from the change.

`placed12` tests exclusive DEFAULT heaps for normal textures and for color or depth targets. It checks the creation of a 1920 × 1080 surface with render target and unordered access, the query of its description, the limits, use after releasing the heap reference and the readback of 8,192 pixels. Virtual ranges are validated and each image has its own Vulkan memory. A second placement over a range that is still occupied returns E_NOTIMPL. The test passed with `0x12002000`.

On the M3 Pro, 17 pairs against `8b8319f` were interleaved without captures. The changes in the median internal execution were −0.04 % in `triangle12`, +0.08 % in `sample12-heap`, +1.16 % in `depth12` and +0.10 % in `memory12`. Results, instructions, imports and returns to the dispatcher were preserved. With captures enabled, `present4` and `presentbgra` at 1920 × 1080 delivered identical RGB samples in frames 1, 64 and 512. Each frame recorded one clear, one draw command and several colors.

### Cross-process video and controls

`tools/check-staged --display` uses the verified builds to also run `tools/check-display11 --no-build` and `tools/check-display12 --no-build`. It validates pixels, queries, readbacks and responses to simulated gamepads in two processes on the Mac. `BLACK_GUEST_DEBUG=1 tools/mac-lab --no-build --pad` logs when the XInput packet is read. The physical tests with the game are kept separate.

In the receiver's color and depth tests, the reading of BC1, BC4, BC7, R8, RG8, floating-point RGBA16 and D32 was checked. The `bc7_12-lab` PE checks a typeless texture with two views, linear and sRGB. The session must make a single 128-byte upload, read 16,384 bytes, validate 4,096 pixels and return `0xbc701000`. By keeping the image and creating the other view when it is used, the second 128-byte upload was eliminated.

### Integer interpolation, priorities and load pauses

On `d5406ea` both Castlevania shaders passed when reproduced on the Mac. `varying11` validated 12,288 pixels with integers without interpolation between the vertex and pixel stages and relative access to constant buffers. The extension of `placed12` checks the SetResidencyPriority call and the live references. Black records the requested priorities per allocation and validates the batch before updating it. The backend keeps the allocations until they are released and does not yet use these priorities to decide which memory to evict.

The local connection trial verifies that the authenticated receiver can wait through several read intervals without extending the sender's response wait. 168 PE programs, 298 Mac Rust tests, 347 lab tests and the two presentation checks passed. Each Rust variant had two tests skipped. The isolated verification with `--display` took 73.63 s.

### Flags on ARM64 and unused inputs

On `f2c48bd` the flag translation was compared with the executable of `7d806c4` using 15 pairs per program on the Mac. The `elapsed_us` medians changed by −1.95 % in `decimal`, −0.84 % in `byte-length`, −1.26 % in `byte-sets`, −0.77 % in `jitset`, −1.42 % in `popcnt`, −3.75 % in `frame` and +0.06 % in `x87`. Results, calls, instructions and dispatches were preserved. These are measurements of the test PEs.

One of the vertex shaders recovered from Castlevania keeps a tangent with a zero read mask. `omitted11` tests drawing with a similar attribute omitted from the input declaration, while `unused11` keeps it. In both cases the pixels are validated and the SPIR-V is checked to load only the two attributes that are read. An instruction that tries to read the omitted register fails during translation. The change to the vertex signature is limited to D3D11.

### Repeating the check of a Legion address

If translation stops at an instruction of the main executable and the private copy has the corresponding image range, `tools/legion-cycle` prints a command such as `tools/check-coverage .local/ghost.exe --at 0x140d2b670`. Up to 32 virtual addresses of the same PE can be given with repeated `--at` options. The addresses must correspond to the local copy.

The analysis uses the ARM64 generator without running the PE. It walks both branches of conditional jumps, follows direct jumps and continues after calls without entering other functions. It stops when leaving the exception table range, at indirect transfers with no return or after visiting 8,192 instructions per range. A range with incomplete decoding or limited by the budget is identified in the output and is not counted as complete. An address with no match makes the command fail. Without `--at` the previous linear sweep is kept.

On the Ghost copy the emitter accepts `Pushfq` and `Sal_rm32_CL` from the same range. A later path leaves an incomplete instruction at the end of the range. On the Hades II copy, 242 instructions were emitted from the observed return of `ldexp`. The analysis does not check call targets, execution results or game progress.

### Windows paths and library memory

`tools/check-staged` includes `tools/check-paths --reuse-mac`. The PE tests the ANSI and UTF-16 variants of `PathCombine`, `PathAppend` and `PathFileExists` on the guest mount. Computing a UNC path is only lexical. It does not enable network mounts.

`tools/mac-probes private-heap global stencil11` checks the independence of private reservations, memory reuse and stencil. Fixed heaps reserve their maximum and commit pages as they grow. Dynamic ones add regions of 64 KiB or multiples of that size. The smallest sufficient gap is chosen and adjacent gaps of the same reservation are merged. The test validates in-place growth with and without available memory, preservation of contents when moving and the zeroing requested by the guest. Creation accepts the default options and `HEAP_NO_SERIALIZE`. It implements neither raising exceptions on exhaustion nor executable heaps.

In 15 interleaved pairs against `8d6c15b` with the first candidate and without statistics enabled, the median internal execution changed by −2.50 % in `global`, +0.74 % in `threadpool`, +0.85 % in `depth11-state`, −2.06 % in `rasterdraw11`, −0.77 % in `triangle12` and −1.47 % in `sampleline12`. Result, instructions, imports and host dispatches were preserved. These are short tests on the Mac.

### Thread switches and calls after a fault

`rotate` interleaves 240,000 PAUSE instructions in two threads, with different values in XMM2 and an identity check. Each thread keeps its CPU state in a stable allocation and the scheduler moves the pointer. On the Mac, 21 pairs against `bd67f01` reduced the median from 32.525 ms to 10.881 ms with 240,030 host dispatches in both cases. This test concentrates the thread switches. In the initial stretches that can be repeated locally up to the Steam call, 13 pairs gave +0.66 % in Castlevania, +0.57 % in Hades II and +0.91 % in Ghost, with the same stopping points and instruction and import counts. Measurements on the Legion during loading are required.

`tools/check-coverage --at` shows the imports referenced by RIP-relative calls and jumps and by indirect jumps from a thunk. For example, at the Hades II return from the video library, `SetCurrentDirectoryW` and `_aligned_free` were detected. With the recent call diagnostics, a stop at an import also produces `compat caller` and up to 16 `compat reachable_import` names starting from the return. This walk on the device is limited to 256 instructions in the first available executable KiB. It points out possible destinations without predicting which branch will be taken.

### Video startup and Direct3D 11 paths

When testing the local Hades II video DLL without starting Steam, three successive interruptions were reproduced in `HeapSetInformation`, `SetHandleCount` and `REPNE SCASB`. The private PE that loads it, calls the opening of a missing file and frees it returns the expected result. Video decoding was not tested with this PE. The manager allows enabling the [low-fragmentation policy](https://learn.microsoft.com/en-us/windows/win32/api/heapapi/nf-heapapi-heapsetinformation) on serialized dynamic heaps. It reuses by size class up to 256 KiB per heap. The [legacy behavior of SetHandleCount](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-sethandlecount) is respected.

The static measurement of the library went from 61,695 to 61,770 direct emissions out of 61,780 decoded instructions. There are 75 occurrences of rounded averages, component duplication and alternating add or subtract now covered by NEON. The static count separates the instructions executed by the dispatcher, such as `SCAS`, from those emitted in the block. Three ranges were discarded due to incomplete decoding. The Ghost function that used `LAHF` went from 50/51 to 51/51. The flags test includes `SAHF`.

`tools/check-display11` also verifies color target changes, later sampling and partial update of a dynamic buffer. The geometry control checks eight frames and 131,072 pixels per path. To test capture of the swap chain, `attachment11-swap`, `wait11` and `present12` were used with `BLACK_OFFSCREEN=1` and a different private directory in `BLACK_FRAME_DIR` for each case.

### Simultaneous access of D3D12 textures

`placed12-simultaneous` reproduces a 32 MiB reservation with the resource at 0x1d50000. Revision `2e9589a` returned 0x80070057. By handling the simultaneous access option, the descriptor is kept and the test returns 0x12002000. Initial support covers single-layer, single-level, single-sample 2D textures used in transfers or shader reads. Black serializes the commands in one Vulkan queue. The textures used return to the common state when the whole batch of lists finishes, according to the [D3D12 promotion and decay rules](https://learn.microsoft.com/en-us/windows/win32/direct3d12/using-resource-barriers-to-synchronize-resource-states-in-direct3d-12).

In `tools/mac-probes placed12-simultaneous r8_12-simultaneous rg8_12-simultaneous` the upload and the sampling are split into two submissions with no intermediate barrier. The last two tests check 4096 pixels per format. `tools/check-display12` also verifies them across processes, with a 128-byte upload for R8 and 256 for RG8.

### Timers, callbacks and dispatch cost

The local Unity project with `tools/mac-lab --no-build --unity-probe --pad` went from asking for `CreateWaitableTimerExW` to requesting `QueueUserAPC` and then a four-byte buffer for shader reads and unordered access with RAW views. The color of the scene still needs to be checked.

`timers` tests relative and absolute timeouts, multiple wait, cancellation and repetition. The timeouts share the cooperative scheduler and avoid creating host threads per timer. [Timer completion routines](https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-setwaitabletimer) are not supported and physical resolution is not guaranteed. `alertable` checks the [guest thread's callback queue](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-queueuserapc), FIFO order, a suspension inside the callback and resumption of an alertable wait. All targets belong to the same virtual machine.

Dispatch keeps references to the imported names to avoid allocating and copying a string per call. The `import-static`, `import-dynamic` and `import-section` tests run 120,000 calls from x64. Against `2e9589a`, reductions of 16 to 21 % were measured for querying the thread identifier and of 12 to 18 % for entering and leaving critical sections in two series of 21 pairs with the change isolated. To repeat the comparison with an integrated version, use `tools/compare-probes --baseline PATH --samples 21 target/import-*.exe target/rotate.exe`.

### Input formats, files and code cache

In the Unity scene, a one-byte attribute and a stream with zero stride prevented the initial geometry setup from finishing. `constant11` checks the 24,576 pixels of two draws with a normalized R8 attribute at an odd position, with a different binding offset and zero stride. Vulkan verifies vertex support once per format and device. The stream size is checked against the largest end of a used attribute even if all vertices read the same element. The test scene then reached `SetFileAttributesW` and, with virtual attributes, `TrackMouseEvent`. The mounted libraries remain in read-only mode.

`strftime` checks the C library's date formats, limits and UTF-16 text. `scan` tests parsing the decimal numbers of a version and hexadecimal identifiers, both with explicit limits and with a terminator. A private executable checked the whole path of searching ProgramData, interpreting the version, loading the original PlayStation library and resolving two functions. It returned 42 without initializing the SDK.

Link invalidation records up to 128 used slots, including secondary ones. When it saturates, it falls back to a full clear. On the M3 Pro Mac, isolating the change against `9253895`, the median of 21 pairs of `import-flush` dropped from 51.14 to 14.16 ms per 120,000 calls. The change in `rotate` was below 0.1 %. To compare, use `tools/compare-probes --baseline PATH --samples 21 target/import-*.exe target/rotate.exe`. With `BLACK_LOAD_STATS=1`, each `compat load_runtime` window separates elapsed time, translation thread CPU and scheduler wait. It also counts exits to host code, imports and full and total clears.

### x64 selectors and DXIL math

`tools/mac-probes segments` reproduces `mov ecx,fs` and checks the six guest selectors, the destination widths and the preservation of flags. The rules of [Intel's MOV](https://cdrdv2-public.intel.com/858447/253667-088-sdm-vol-2b.pdf#page=36) and the layout of the [Windows x64 selectors](https://doxygen.hyperdbg.org/build_2bin_2debug_2_s_d_k_2headers_2_constants_8h_source.html) are followed. Reading the selector is independent of accessing memory through the GS base.

`tools/check-embedded-shaders --pair12` linked and validated the three pairs captured so far. The last one from Hades II needed sine, absolute value, fractional part, minimum, maximum and three-component dot product. `math66` and `tools/check-display12` check the six operations with in-house HLSL and two color references for 36,864 pixels. The game's material stays in the private copy.

In the local Unity scene, `TrackMouseEvent` now allows registering, querying and canceling the cursor leaving the client area. The test reached a depth texture with views for sampling.

### Private validation together with the index

`tools/check-staged --keep --display --replay` verifies the shaders before publishing the tree. The additional option reads the DXBC files in `.local/shaders11/` and the pairs in `.local/shader-pairs/`. It confirms that each name matches the SHA-256 of its content and passes the paths as separate arguments to the index translator. It runs alongside the builds. It does not include the captures in Git and does not need the tablet. The option is voluntary and fails if used without captures or if any of them does not validate.

The saturate operation in `math66` is checked with values below zero, inside the range and above one. In D3D11, `depth11-sample` checks reading depth after it stops being used as a target. The path test checks that [version queries](https://learn.microsoft.com/en-us/windows/win32/api/winver/nf-winver-verqueryvaluea) return addresses inside the same buffer and that ANSI text, UTF-16 text and binary fields coexist without overwriting each other.

### Batch test of Direct3D 12 graphics programs

On the same private collection of 41 Hades II shader pairs, version `ffddf6c` passed 22. With indexed input rows, packed channels, texture types, logical expressions and bounded loops, 40 were validated. The last failure is a pixel selection with several conditions that share a destination. The count requires validating both modules with `spirv-val`, linking the interfaces and validating the linked module. The accepted pairs stay in `.local/shader-pairs` identified by SHA-256 for `tools/check-staged --replay`. The games' programs stay out of Git.

`tools/check-shaders` verifies 83 in-house modules. `tools/check-display12` checks on the Mac three 128 × 96 frames per executable against the bytes the guest read and an independent computation of each channel. 36,864 pixels passed in `half66` and another 36,864 in `loops66`. The first exercises two integer vertex formats, a local array with a variable index, half-precision conversion, dot product, square root and trigonometry. The second compares a 64-iteration loop with another that exits depending on the color and is limited to 256. The rejection of a dynamic limit with no provable bound is kept. The references are the [DXC bitcode reader](https://github.com/microsoft/DirectXShaderCompiler/blob/main/lib/Bitcode/Reader/BitcodeReader.cpp) and the [SPIR-V GLSL operations](https://github.com/KhronosGroup/SPIRV-Headers/blob/main/include/spirv/unified1/GLSL.std.450.h).

The Unity test gets past unloading a library from the terminating thread and stops at `OpenThread`. The library PE verifies the TLS and DllMain callbacks, the last reference and the thread exit code. Exiting a thread from a nested synchronous call is still not covered.

### Compound conditions and event reception

Reduction by subexpressions preserves the short circuit before `discard`. The verification of the earlier private collection now passes on all 41 input pairs. After removing duplicates, the local regression set contains 40 distinct pairs. This test covers translation and linking. Creating each graphics state with its real resources, presentation on Adreno and controlling the playthrough still need to be checked.

In the IL2CPP startup, the request for `SteamAPI_ManualDispatch_Init` and then for `SteamAPI_GetHSteamPipe` was identified. Black exposes the initialized client's pipe and keeps a copy of the event in guest memory until it is freed. The pipe, in-order delivery, the empty query, the data limits and release on shutdown are checked. With `BLACK_GUEST_DEBUG` up to twelve names of unresolved Steam functions can be logged per process.

`OpenThread` creates independent references for guest threads, with permissions and exit code. The Unity reproduction on the Mac went from opening the thread to requesting termination of its own process.

Termination of the current guest process is now implemented without invoking termination of the host process. In the Unity test without a gamepad, 2,397 presentations, 53 threads and the expected exit 41 were completed. This result applies to the in-house Unity test project. Castlevania still needs separate verification.

### WASAPI output and floating-point context

On the Mac, `tools/build-wasapi` generates two optional PE tests that require a real audio output and send silence. After `tools/mac-build`, run `BLACK_GUEST_DEBUG=1 target/mac/release/black target/wasapi.exe` and repeat with `target/wasapi-starved.exe`. Both return `0xaa000020` after 32 events. The second stops supplying samples for 300 ms to check that the output recovers. On Android, `tools/android-test` is used under the tablet lock. Verify callbacks, supplied frames, buffer drains and recovery.

The private test with FMOD Studio and the thread pool, with no banks or sounds, completed 120 updates in 2.217 s with 101,376 audio frames, 191 callbacks and no buffer drains on the Mac. The direct Core path without a pool recorded three drains in a short test. This verifies initialization and shutdown with the default device. The games' real mixing and audio continuity remain to be measured.

The x64 `fxsave` test verifies the FXSR capability and the restoration of guest state. Invalid MXCSR errors stop translation with a diagnostic. SEH dispatch of that case is still pending.

### Optional app check for the Legion

With an existing local keystore, `tools/check-staged --keep --display --replay --cache-deps --legion-apk` also builds the lab's ARM64 executable and links, signs and verifies the Direct3D 12 APK without connecting to the tablet. A link or signing error prevents publishing the working folder. Signing requires `.local/black-display.keystore` and the installed identity of DroidDeck Black is preserved. The option does not generate a new identity.

On the Mac, `--cache-deps` allows reusing the iced-x86 decoder with its dependencies lazy_static and spin from a successful verification. It includes the Android lab executable when building with `--legion-apk`. The private cache is separated by manifest and lockfile. The files are cloned and checked by SHA-256. If they cannot be cloned or do not match, it builds from scratch. The translator is rebuilt with the current index.

The independent option `--cache-pe` saves the x64 test executables after a successful verification on the Mac. The key includes the contents of `probes/`, the build script, the generators' interpreter and Homebrew's MinGW installation. If they change or the SHA-256 verification of the set fails, it is rebuilt. Each run tests those programs again with the freshly built translator, even when the executables are reused.

### Code signatures in the PE format

Black's policy for [WinVerifyTrust](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/nf-wintrust-winverifytrust) accepts the generic V2 action on a PE file with a PKCS#7 signature. It checks the signed message, the identifier and algorithm of the indirect content and the [Authenticode hash of the file](https://learn.microsoft.com/en-us/windows/win32/debug/pe-format). WebPKI and RustCrypto validate the RSA chain, its current validity and the code signing purpose. Black also checks the signing permissions of the leaf and of the intermediate authorities.

The only root accepted in this version is DigiCert Trusted Root G4. The public PEM was obtained from the macOS root keychain. Its SHA-256 is `552f7bdcf1a7af9e6ce672017f4f12abf77240c78e761ac203d1d9d20ac89988`, checked against [DigiCert's fingerprints](https://knowledge.digicert.com/general-information/digicert-trusted-root-authority-certificates). The selection is Black's own, only for code signing and independent of the files provided by the Windows program. It does not install certificates on the device. It requires reviewing trust and exclusions when the policy is updated. Requests that demand revocation checking, unsupported actions and expired certificates are rejected, even with a timestamp. There are no network queries.

To reproduce the private check, set `BLACK_SIGNED_PE` to a colon-separated local list and run `cargo test --locked --release --lib verify_local_pe_and_reject_changes -- --ignored --nocapture`. With the two official PlayStation SDK libraries and Ghost, the Windows call returned success for each original and rejected single-bit changes in memory and chains evaluated outside their validity period.

The x64 `maskmov` test covers masked vector loads and stores. On the Mac, the four FMOD ranges went from 48 to 52 translatable instructions out of 52. When stopping inside a library, the recent trace now records the relative address of the fault and the function entry when unwind information exists.

### Return to a saved context

The x64 `longjump` executable builds a `STATUS_LONGJUMP` exception and calls [RtlUnwind](https://learn.microsoft.com/en-us/windows/win32/api/winnt/nf-winnt-rtlunwind) from a function with stack information. It checks the 64-bit return value, the destination, an integer register and XMM6. Black walks the guest stack and keeps the C++ objects that were alive at the destination when it understands their EH4 metadata. It restores the [nonvolatile state of the jump buffer](https://learn.microsoft.com/en-us/windows/win32/api/winnt/nf-winnt-rtlrestorecontext). Other exception types or frames it cannot interpret stop execution.

In [WINTRUST_SIGNATURE_SETTINGS](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/ns-wintrust-wintrust_signature_settings) Black can select the primary signature and query the number of secondary signatures in files with a single signature. If it finds another signature, an unknown cryptography policy or an index other than the supported one, it rejects the operation.

### Integer operations and CPU sampling

`tools/build-probe bits` creates a loop of variable-count shifts and jumps with 35,196,458 guest instructions. It must return `0x9c9018ce`. On the Mac, `tools/compare-probes --baseline PATH --samples 31 --warmup 4 target/bits.exe` measured a median of 55,575 µs with the 743994f baseline and 51,828 µs after removing redundant state writes and reusing NZCV in immediate conditions. Both made six entries into the host dispatcher. Blocks with a potentially faulting memory access keep the previous flags. The result measures the synthetic loop.

`BLACK_LOAD_STATS=1` enables per-thread block sampling. In Direct3D 11 and 12, up to 120 presentations are grouped. The window is also closed on completing a frame if two seconds have already passed. If more than 32,768 samples arrive in one window, a random selection across the whole interval is kept. The `dropped` counter shows how many were left out of that selection. Replacement sampling uses an independent generator to keep the same dispatcher timeouts. The `compat pc11` and `compat pc12` lines identify the module and relative address of each routine. The sample frequency estimates the proportion of blocks of each function.

When an import stops execution, the caller diagnostics accept static symbols and symbols resolved at run time. `reachable_import` corresponds to a branch reachable from the return. `callee_import` identifies a function that could be invoked by one of the first eight subroutines with a direct call. Up to 16 distinct names are reported. The actual execution may take another branch.

### Texture submission and trust data

The local Direct3D 11 and 12 link uses Noise KK with ring. The two processes on the same machine choose AESGCM if ARM64 offers AES and PMULL. Otherwise they choose ChaChaPoly. The executable and the lab APK must be updated together. If the protocol or the peer key differ, the link is closed.

To compare both ciphers, run `CARGO_TARGET_DIR=target/mac-lab cargo test --release --locked --features lab --lib measure_frame_transfers -- --ignored --nocapture`. The test reproduces the approximate sizes of a window of 764 Hades II frames with in-house data. It sends 31 geometry packets and five command packets, with or without an additional 4 MiB payload. It checks every byte and the acknowledgment. After four warmup pairs it alternates the order for 32 pairs. Each connection discards the first frame and times eight. In two series on the M3 Pro, the time per frame without the extra payload went from 1.36–1.38 to 0.57–0.58 ms. With the payload it went from 4.36–4.40 to 1.80 ms. These are local channel times. They measure neither game execution nor Android performance.

The historical comparison with ChaChaPoly used `measure_renderer_link` instead of `measure_frame_transfers`. The full contents of 128 packets of 65,519 bytes are verified and a receipt acknowledgment is awaited. In 31 interleaved pairs on the Mac, after four warmups, the medians were 11,263 µs with the previous backend and 6,029 µs with ring enabled. The measurement includes local transport and data checking. It excludes the initial handshake and Vulkan execution.

The queries [WTHelperProvDataFromStateData](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/nf-wintrust-wthelperprovdatafromstatedata), [WTHelperGetProvSignerFromChain](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/nf-wintrust-wthelpergetprovsignerfromchain) and [WTHelperGetProvCertFromChain](https://learn.microsoft.com/en-us/windows/win32/api/wintrust/nf-wintrust-wthelpergetprovcertfromchain) expose the data of the primary signature and the certificate path accepted during verification. Closing the state removes the provider records. Countersignature queries are not supported.

### ARM64 addresses and registers

The emitter directly adds or subtracts offsets of up to 4,095 bytes when the address has a base. The next instruction can reuse an integer result if the guest register has already been written on all paths and the first read is adjacent. The tests include 32- and 64-bit addresses, jumps, shifts by zero, partial registers and memory faults.

On the Mac, with five warmups and 31 pairs against e5372ca, the median of the synthetic bits program went from 49,760 to 31,563 µs. The address test went from 12,896 to 9,640 µs. The results and the number of x64 instructions matched. The frame, decimal, code generation, vector and byte set controls changed between −2.22 % and +1.29 %. These isolated measurements do not predict a game's FPS.

With the previous dependency cache, Cargo rebuilt spin, lazy_static and iced-x86 after restoring the files. In a test of `cargo build --release --locked -p iced-x86` with a new target folder, the time reported by Cargo went from 2.30 to 0.12 s and it marked all three libraries as reused.

### Number conversion, countersignatures and measurement windows

The x64 `decimal` program checks the decimal position, the sign, tie rounding and the carry in calls to [`_ecvt`](https://learn.microsoft.com/en-us/cpp/c-runtime-library/reference/ecvt?view=msvc-170) and [`_fcvt_s`](https://learn.microsoft.com/en-us/cpp/c-runtime-library/reference/fcvt-s?view=msvc-170). The storage of the version without an explicit buffer belongs to the guest thread. Destinations that can reach executable code invalidate the links. In an isolated test of 20,000 iterations with both calls, the result and the 800,020 x64 instructions were preserved. By avoiding invalidations for data destinations, the median of 31 pairs went from 15,935 to 11,288 µs and returns to the dispatcher from 360,002 to 80,017.

The countersignature query checks the binding of the RFC 3161 timestamp to the primary signature, the identity of the timestamping authority and its chain. The subset with SHA-256 and simple ESSCertIDv2 is supported. The requirement of current validity of the primary signature is kept. Unknown trust policies are still not supported.

The DXBC translator's branches combine the components defined on both paths. One counted loop inside a branch is supported. Branches inside a loop, early returns and conditional indexed writes are still not covered.

### Text comparison and arithmetic operations on memory

`tools/build-probe collate rmw-stack rmw-sparse` generates three x64 executables. The `collate` test verifies [strcoll](https://learn.microsoft.com/en-us/cpp/c-runtime-library/reference/strcoll-wcscoll-mbscoll-strcoll-l-wcscoll-l) in the C locale, the only one Black supports. It includes high bytes, embedded zeros and 256 positions of the first difference. A build with `-DITERATIONS=100` made 153,607 calls and returned `0x434f4c4c`. In 31 alternated pairs after five warmups, the median execution went from 61,525 µs with the general path and scalar comparison to 9,616 µs with direct dispatch and groups of eight bytes. The check uses the same number of guest instructions in both versions.

The two `rmw` tests group five OR operations per iteration. They return `0xc6c3104235cd3c00` both on the stack and on VirtualAlloc memory. Against 2b1b6b1, in 25 alternated pairs on the Mac, the median stack time went from 28,217 to 21,623 µs and the mapped memory time from 38,489 to 29,294 µs. Reusing the computed address makes it possible to verify the permission before modifying the flags. The additional index of restricted views takes 14 KiB per VM. A variant with an immediate reread of a different width gave 34.92 and 34.91 ms. These are synthetic tests.

On [completion ports](https://learn.microsoft.com/en-us/windows/win32/fileio/i-o-completion-ports), reads with data from an installed file opened with FILE_FLAG_OVERLAPPED, associated with a port and without an event, can return ERROR_IO_PENDING. The destination buffer receives a single copy. The operation's status and bytes are published when the notification is removed. PostQueuedCompletionStatus packets keep their opaque value.

### Small Direct3D 12 R16G16 textures

`rg16_12-typed` creates a 32×32 R16G16_UNORM texture with 4096-byte alignment starting at the second block of a 64 KiB reservation. `rg16_12` uses the same size and checks two views of R16G16_TYPELESS, FLOAT and UNORM. Vulkan support is queried for both formats and for the mutable image. The tests write 128-byte rows with a pitch of 256 and check 4096 pixels. The `tools/check-display12` versions also verify the cross-process submission. The first test with two views sent 8192 bytes in two uploads. By identifying the original resource and selecting the view in the receiver, 4096 bytes are sent only once.

Two changes to ARM64 code generation were tried and left out of this revision. A MOVN variant lowered the time of a loop with independent integers by 13.6 % and raised that of another one with dependencies by 13.6 %. Sharing a constant between the two destinations of a conditional jump reduced the number of emitted instructions but increased the time of the bits test on the Mac.

### Verification of queued copies and presentation

The `rg16_mips12` PE reproduces on 0fe7c91 a rejection of COPY_DEST from COMMON. After applying the [promotion and decay rules](https://learn.microsoft.com/en-us/windows/win32/direct3d12/using-resource-barriers-to-synchronize-resource-states-in-direct3d-12#common-state-promotion), 5461 texels of seven R16G16_UNORM levels are verified in two submissions. The `rg16_mips12-state` variant requires rejecting a read without a barrier after a write on the direct queue. When the submission finishes, only the surfaces used are reviewed. The state is still per whole resource. Independent changes for each level are not supported.

The D3D12 presentation cache keeps the initial budget of 256 entries and 256 MiB. If the current batch or the images that exist only on the GPU prevent eviction, the limit that was reached is raised up to a maximum of 1024 entries and 768 MiB. The growth log includes usage and batch. The budget is not reserved in advance.

`BLACK_LAB_BUFFERED11=1` allows testing a third presentation image on the D3D11 lab connection. The game still sees the number of buffers it requested. In `tools/check-display11` the eight frames of `wait11` at 1920×1080 matched byte for byte between both modes and the same gamepad sequence was verified.

`tools/steam-test` compresses reports of 192 KiB and larger to avoid truncating the end in transport. If the compressed result does not fit in standard output, it is read in fragments from the test's private directory. Above 8 MiB, intermediate lines are omitted and the report says so.

### R8 volumes and 32-bit operations

The `volume_r8_12` descriptor reproduced Ghost's error with e4b410c. It checks the 64 layers of a 64×64 R8_UNORM volume with a 256-byte row pitch, from a resource placed in COMMON to a readback of 65,536 words, that is, 262,144 texels. `samplevolume_r8_12` verifies the 4096 pixels of a shader read with coordinates (u, v, u) and channels G and B at zero, A at one.

On the Mac, `gpr-tables` went from 28,554 to 25,970 µs median over 25 pairs by omitting redundant truncations in 32-bit operations. The verified result is 0x95cf8f0f. In the same batch the time of the bits test dropped by 4.33 % and that of the jumps test by 11.28 %. A constants control took 1.36 % longer. Partial loads from positions with 64-bit writes were discarded due to their effect on the address control.

On Apple M3 Pro ARM64, A1's direct memory against `feebac9` gave 402.92→301.10, 26.76→26.53, 35.88→33.27, 23.67→23.79 ms of user CPU in `tools/check-heavy`, `gpr-tables`, `bits` and `rmw-stack`, respectively (medians of nine alternated pairs, same results and steps). The ARM instructions emitted per translated x86 instruction went from 29.56 to 8.40, from 10.83 to 9.19, from 8.90 to 8.59 and from 26.81 to 10.21. In `tools/bench-core`, `imports` gave 18.61× the native cost. By replacing tree lookups with indices of permissions and of pages with code, the cost per call with the same PE dropped from 88.91 to 77.40 ns (15 pairs of 210,042 calls, including the guest loop).

Direct addressing does not isolate the host from guest addresses outside the reservation.

### Unity outputs and geometry traffic

In the vertex shader found when confirming the button, the OSGN signature keeps three TEXCOORD but only declares registers 1 and 3. The second one has all the [ReadWriteMask](https://learn.microsoft.com/en-us/windows/win32/api/d3d11shader/ns-d3d11shader-d3d11_signature_parameter_desc) bits set. That user output is omitted without renumbering the next one. The check of system outputs and of the components that the code must write is kept. The capture generated a 1049-word module that passed SPIR-V validation.

In the D3D12 lab, the vertex range of each draw is selected when the batch is submitted. The mapped indices are then queried and the full view is kept if the last vertex only occupies part of the stride. `BLACK_LOAD_STATS=1` emits `compat geometry12` to compare the size of the combined views with the bytes selected and those actually sent. The synthetic test with 37 draws went from 1,048,448 bytes and 17 packets to 7104 bytes and one packet. Game measurements must also take into account the cost of reading the indices.

`tools/check-staged --display --legion-apk` runs the graphics tests when the Mac and PE builds finish. The lab APK shares the Cargo dependencies with the lab console build in target/lab while the Android tests run in the usual directory.

### Validation of the first scene and of Ghost's shaders

The Hades II graphics state was reproduced with `tools/check-pipeline12`. With the rasterization change it accepts the single-sample triangle with MultisampleEnable, while keeping the rejection of four samples. The Ghost pair that failed because of SV_VertexID and rawBufferLoad.f32 was linked and validated. `probes/dxil/README.md` describes the in-house test with ReadOnly ByteAddressBuffer.

`volume_r8_12-uav` checks the creation and three descriptors of a 3D write view, with explicit size, to the end and with the default view. The round-trip test uses copies. The Vulkan capability of creating a storage image is distinguished from the capability of running a shader that writes to it. The write dispatch and the clear of that volume are still rejected.

With `--replay` the capture validation is done before the long builds. In case of error, the local name of the failed capture and the diagnostic of the corresponding stage are kept in the summary.

### HDR surfaces and scalar mixing

On ff4a649 the test executable with a 768×768 R11G11B10_FLOAT texture and target and write permissions reproduced Ghost's CreatePlacedResource failure. With support for that format, `placed12` and `placed12-simultaneous` check the 36 pages of 64 KiB, the allocation and the returned fields. `hdr12-packed` clears and draws two clipped triangles at 48×32, samples the texture in a second pass and checks both the 1536 packed values and the 1536 RGBA8 pixels. The test includes negative values that are clamped to zero, colors greater than one and implicit alpha of one. The UAV view can be created. Compute operations are not advertised for this format.

`mix-sse` walks one million samples with 14,000,051 x64 instructions. By keeping XMM scalars in ARM registers within each block and writing the changes to the state at each instruction, a comparison of 31 pairs after five warmup pairs on the M3 Pro went from a median of 12,713 µs to 5445 µs, with return value 0x69c61c10 in both cases. The `lanes` and `bits` controls changed by +1.07 % and +0.20 %. These are times of the test executable.

`tools/frame-stats --windows LOG` separates the windows of each stretch between button presses. When the geometry counters match the timings in number and last frame, it shows how many frames have data and computes the bytes per frame of views, selection, submission and textures over that subset.

The four-sample, zero-quality state of the first Hades II scene is reproduced with `tools/check-pipeline12`. The sample count is kept in the state cache. `depth12-variant` prepares the four-sample variant and then checks 4096 pixels with the one-sample one. `depth12-mismatch` verifies that a draw with a single-sample target and a four-sample state is rejected. Execution on multisample targets is still missing.

### Procedural drawing, four samples and link reuse

`vertexid11` checks a shader model 4 DXBC shader with no attributes and no vertex buffer. It draws two halves of a 64×64 image, one with Draw and the other with DrawIndexed. Both the guest and the receiver compare 4096 pixels. The offset of the first position or the index base is applied to the views that read vertex data. A negative base with vertex attributes is rejected.

`depth12-msaa4` draws with D32 depth at four samples and resolves to a single-sample surface. Its on-screen variant also sends a resolve to the presentation buffer. 4096 pixels per target are checked. `hdr12-msaa4` uses RGBA16_FLOAT, resolves before sampling and checks both representations. The three states captured in Hades II pass validation. Compatibility of four-sample surfaces depends on the driver. Multisample textures as shader input are not supported. For Ghost, `placed12` also checks the R8 format with three pages of 64 KiB. Creating the write view and rendering are supported. Compute writes to R8 are not supported.

On the M3 Pro, 31 pairs after four warmup pairs gave −6.30 % in `gated-sse`, −5.54 % in `bits`, −2.47 % in `rmw-stack` and +2.1 % in `frame` by simplifying nearby comparisons and jumps. Separately, `import-aligned` went from 13,478 to 10,078 µs and from 307,506 to 110,021 returns to the host by keeping links when the call only modifies data. The import controls kept the number of returns and changed between +0.05 % and +1.71 % in time. It is also checked that recycling aligned reservations invalidates the links if code in the prefix or the suffix was rewritten.

### Large draws, color formats and CRT queries

`textured12-large` takes a draw of 38,169 16-bit indices to the on-screen path. It starts at index 3, applies base −1 and places the two visible triangles at the end. The verification with a simulated gamepad compares the 532,480 pixels of eight frames. Each draw accepts up to 2²⁰ elements and the sum is limited to 2²⁹ per batch. The range checks remain active for 16- and 32-bit indices and for non-indexed draws.

`hdr12-rgb10` and `hdr12-r16` verify the result of clearing, drawing with clipping, sampling and reading 1536 pixels per representation in R10G10B10A2_UNORM and R16_FLOAT. R16_TYPELESS requires an explicit R16_FLOAT view. The capability catalog uses 64 bits. The availability of storage for those formats does not imply support for shader writes. The DXIL translator emits color outputs of one to four channels, rounding toward negative infinity and reciprocal square root. 42 D3D12 pairs and 17 captured D3D11 shaders passed.

Pure CRT queries about character classes can return the result without walking the memory table. On the M3 Pro, 31 pairs were compared after four warmup pairs. `import-ctype` went from 74,934 to 10,919 µs with 256 regions, and from 18,641 to 9739 µs in the compact variant. The static, aligned and invalidation import controls changed by less than 0.5 %.

### Stencil in D3D12

`depth12-stencil` uses a single-sample D32S8 surface, faces with different operations and a dynamic reference through OMSetStencilRef. The PSO masks and the per-draw reference are applied without creating another Vulkan pipeline. Eleven draws produced the 4096 expected pixels, both in the local executable and with the screen receiver. The pso12-v3 record keeps the operations and masks. When an older record requests stencil, `tools/check-pipeline12` reports that those data are missing.

On the M3 Pro, the median of `filter-sse` over 101 pairs dropped from 7327 to 7144 µs (−2.50 %) by adjusting the width of scalar SSE loads and omitting intermediate writes between register operations. The test keeps a fixed result computed without floating-point contraction.

### Depth passes and two-channel textures

`depth11-only` and `depth11-sv` check that a pass with only the depth buffer does not alter the color target and that it is possible to go back to the swap chain buffer. Each test compares four readbacks and the presented 4096-pixel frame. Two DXBC shaders that write SV_Depth are validated, with and without color output. The colorless selection is only valid for drawing if depth is bound.

`placed12` reproduces the exact reservation of 128 pages of 64 KiB for 2048×2048 RG8 with rendering permission. `hdr12-rg8` and `hdr12-rg16` check the representation of the pixels and their sampling after two clipped draws. R16G16_TYPELESS and R16G16_UNORM keep the previous read capabilities.

Recovery of DXIL samples supports the private path shared by the verification builds. It was checked with 15 synthetic samples of 95,972 bytes in total. The diagnostic directory must be private and links are not accepted.

### Per-interval profiles, exit and layered resources

`tools/frame-stats --threads --frames 7693:7893 LOG` selects only complete windows within the inclusive range. The divisions by button press are kept. Each thread's share counts guest block samples, not time. The sampler reports at most four threads per window. The rest are grouped as `other`, and the share of a thread omitted from some window represents a minimum.

`crt-exit` checks the order of the TLS destructor and of the exit functions, the registration of a callback during cleanup and the quick exit with the 32-bit code chosen by the last callback. `array12` reserves 96 MiB of RG8 in twelve layers of 2048 × 2048. In a second 64 × 64 resource it checks the 8192 samples of layers 2 and 11 after two independent clears and transitions. Each layer has a separate image, with a single logical reservation and shared lifetime. Binding a full array for reading in a shader and drawing to several layers at once are still pending.

The new D3D12 pair requires `dx.op.dot4.f32`. After translating it, 43 of 43 pairs were validated, with SPIR-V validation of the stages and the link.

The JIT keeps the block budget in x20 and the instruction total in x21 across chained jumps. On returning to the host both counters are published, including exits due to PAUSE, modified memory, limit and partial fault. On the M3 Pro, 31 pairs of `filter-sse`, `gated-sse`, `mix-sse` and `bits` changed by −7.15 %, −10.50 %, −29.19 % and +3.11 % in the median.

### D3D11 texture copies and R16_UNORM

`blankmips11` and `blankmips11-bc1` check a copy of five levels with one written, a prefilled destination and a partial update from another texture without data. The receiver rejected the source and local Vulkan returned −3. Now only the missing levels and layers are filled before the read. For BC, zero blocks are reused within the batch. A fully initialized source keeps one copy and two barriers. The screen test verified 422 readbacks of 39 programs, 3,178,152 bytes and five expected rejections.

`placed12` checks the exact reservation of 32 pages of 64 KiB for 1024 × 1024 R16_UNORM with write permission and no rendering. `hdr12-unorm16` verifies saturation, rounding, clipping, sampling and readback. R16_UNORM has its own Vulkan capabilities. Executing UAV writes of this format in shaders is still pending.

### Descriptor indices and integer textures

`raw12-heap` and `raw12-heap-lab` check uniform 2D texture and sampler indices in DXIL. The register space is preserved when building the signature. The list captures the identifiers and generations of the heaps. At execution time the indices are read from a RAW upload buffer with an address derived from constants. Misaligned addresses, stale views and out-of-bounds selections are rejected. The on-screen case verifies two eight-byte texture uploads and the 4,096 output pixels.

`placed12` includes the 32 pages of 64 KiB required by the 1920 × 1080 R8_UINT texture. Only the reservation and 2D transfers are enabled, if Vulkan supports storage and copy usage. Its use as a color target, floating-point sampling and writes from shaders are still not enabled.

`tools/check-staged --cache-pe-incremental` allows reusing individual tests after a partial change in the x64 programs. The build commands, the compiler, the generators and the dependencies are verified. Recipes without a verifiable list of dependencies are rebuilt. The first cycle creates the cache after validating the tests and checking the identity of the index.

### Layered textures and BC levels

`miparray12` requests a region of 0x880000 bytes, aligned to 4096, for a 256 × 256 BC6H_UF16 texture with 102 layers and six levels. The transfers use a single VkImage and keep the state of each of the 612 subresources separately. The array view and the 17-cube view, the copies in reverse order of eight written levels and the read of an uninitialized ninth one were checked. 38,304 32-bit words were compared. Consuming those views from a shader is still pending.

In the `present11` and `present12` presentation tests, the per-thread CPU counter attributed 100 % to the only guest thread in complete windows. The run used `BLACK_OFFSCREEN=1 BLACK_LOAD_STATS=1 BLACK_LOAD_THREADS=1`.

`resinfo11` queries dimensions and levels from three different views of a 2D texture. It compares the 256 pixels of each of nine images, including three out-of-range queries. The translator supports integer and float results and omits the range check for immediate level zero. The local reproduction of the 19 Direct3D 11 shaders includes the one that requested this query while loading Castlevania.

`linelist12` alternates triangle lists and line lists with the same shaders. The topology is part of the program key and of the Vulkan cache key. In `linelist12-lab` the 4096 recovered pixels and the presented image were verified, allowing both valid coverages at the four endpoints. Replaying the Ghost log from 15:32 accepted both line states among the 44 distinct states that had been rejected. 42 are still rejected. Checking fixed state does not imply that all their shaders can be translated.

`tools/frame-stats --pacing --threads LOG` reports p50, p95, p99 and maximum in ms per presentation interval, along with the counts above 1/30 s and above 100 ms. It requires logs from this version with `BLACK_LOAD_STATS=1`. To attribute CPU per thread, add `BLACK_LOAD_THREADS=1`. Both the number of intervals and their sum are checked before computing percentiles. The measurement reflects the moment when Black finishes each presentation. The compositor may show those frames at a different pace.

In one-byte integer reads, the JIT reuses the address translation during a single entry into the ARM code. Two ranges are kept, one for addresses with an index and another without it. Each range is limited to 64 KiB and to the common alignment of all the starts and sizes of views consulted up to the first match. The full address is checked and the byte is read again. Each entry starts with both ranges empty. The `cmp-bytes`, `decode-bytes` PEs and their sparse variants exercise those accesses. `walk-bytes` forces a block change every time.

`tools/check-staged --cache-pe-incremental` separates the recipes that have no generated include paths. To reuse them it still checks the compiler, arguments, source and shared headers. If the compiler reports that one of those recipes used some header from `target/`, it is not saved. The selection of tests to run does not change. RC resource files and DEF export files are checked for the full suite. Recipes that consume objects or libraries are rebuilt when those files change. A simple C or assembly recipe without those dependencies keeps its own cache. In a test with 584 executables, editing a resource reused 563 and compiled 21 in 3.92 seconds including the selection. All the files were compared and only gdi.exe changed.

`tools/check-pipeline12` still reads the first three versions of the record. For rejected states with two to eight outputs, `pso12-v4` keeps the formats of the other color views and the blend and mask of each one when they are independent. Inactive slots, padding and addresses are excluded. Simultaneous drawing to several surfaces is not enabled.

With `BLACK_LOAD_STATS=1 BLACK_LOAD_THREADS=1`, `tools/frame-stats --threads` includes invalidations per frame and those that saturated the link record. The four sites with the most full clears of each window in the original log are shown. The per-site totals added up in the summary are observed minimums because a site can fall outside the first four. No sites are recorded before the first presentation.

In `present12` without a screen, 1681 intervals were verified. By keeping JIT links in state queries, fence synchronization and list reset and close, invalidations went from 8.99 to 2.00 per frame. List execution, calls with outputs in guest memory and Present still invalidate. The reduction of invalidations in this PE does not quantify an FPS improvement in a game.

`miparray12-rgba16` reproduces Ghost's reservation with six layers, eight levels and 256 × 256 RGBA16_FLOAT format. The PE reserves 4 MiB with an effective alignment of 64 KiB and checks the array and cube descriptors, a default UAV view and another one over three layers of the last level. It transitions to the unordered access state and checks in reverse order 305,872 32-bit words, including one unwritten level. The adapter must support storage, sampling and transfers for the same Vulkan image. The capability remains separate from typed UAV reads or writes from a shader.

`descriptor-copy12` alternates one to four descriptors in 50,000 additional calls to CopyDescriptorsSimple. The link is kept when the whole copy goes to data. The size of each entry is shared with the write path. The WASAPI size and padding queries check four output bytes and GetBuffer checks eight. ReleaseBuffer consumes the sample without writing to the guest. The limits test also verifies a one-byte overlap and a count with the upper bits of the register different from zero.

The `miparray12-rgba32f`, `miparray12-rgba32u` and `miparray12-rgba32i` PEs separately check the four-channel 32-bit formats in floating point, unsigned integer and signed integer. Each one reserves 0x880000 bytes aligned to 64 KiB for 102 layers of 64 × 64 with six levels. 38,304 words are checked per PE, including the initial read of an unwritten level. Per-format capability validation and the restriction on using the views from shaders are kept.

### Four-byte reads on ARM64 and UAV levels

The four-byte integer and SSE load instructions and the one-byte ones share two read ranges on ARM64. They are invalidated when leaving the linked code. The entry is kept only if all four positions belong to the same view range. The `pcm-filter`, `pcm-filter-sparse` and `pcm-filter-split` tests walk two sample rings in main memory, one reservation and two reservations, respectively. All three must return `0xaaa0cf3a`. To measure the cost of cache misses, it is worth including `walk-bytes` and `cmp-bytes-sparse` too.

`mip12-rgba16` checks a texture with UAV permission with one 512 × 512 RGBA16_FLOAT layer and five levels, including the texture views and the read of an unwritten level. The expected result is `0x120aa800`. This test verifies the transfers and view creation. Running the access from a shader is still missing.

### D32 passes without color targets

`depth12-only` and `depth12-only-lab` verify depth writes without a pixel shader, with a single single-sample D32_FLOAT DSV. The second pass compares depth and produces eight stripes of eight pixels. Constant bias and slope bias are tested, including the separation of cache states. Passes without clipping, with stencil or with a pixel shader and no color target are still left out. The `depth_pass12` diagnostic log includes the presence and length of the pixel shader to tell those cases apart without collecting pointers.

### DXIL 6.6 compute and DXBC pixel derivatives

`csheap12` and `csheap12-lab` run five dispatches with a constant in b14 and a byte view in t1 of space 1. The uniform heap indices are resolved from two words of that view. Differences in space, register, offset and view type are preserved in the plan used by the cache. The tests check 10,240 pixels read from two alternated targets. The `alignment`, `offset`, `index` and `view` cases must reject the operation. This path supports input 2D textures with reads at the first level without offsets, and four-channel writes to an RGBA8 UAV of the first level. Non-uniform indices, sampler heaps and other compute capability bits are left out.

In a local test with a private Ghost sample, SPIR-V 1.0 was validated for an 8 × 8 group. On the Mac's GPU, five dispatches over 64 × 32 test textures produced the 10,240 expected results, including the area where the read falls outside the texture. The repository contains the in-house test shader and its controls. The game sample is only used locally.

The DXBC fragment instructions 11 and 12 are emitted as OpDPdx and OpDPdy. `derivative11` checks 4,096 pixels with two geometry scales, partial masks and swizzled components. The translation of the Castlevania sample that uses both instructions was also verified. The validation without Vulkan on the Mac once again shares the vertices-per-primitive check with the screen receiver.

`tools/build-probe semaphores` reproduces 1,024 rounds of 36 semaphore creations and closes. It returns `0x9000` and executes 73,728 Windows calls. On the M3 Pro, `tools/compare-probes --samples 31 --warmup 3` measured a median of 15,876 to 12,574 µs and of 297,986 to 147,466 dispatches by keeping ARM links. It is checked that the thread's error field does not overlap executable code. Close only gets this treatment if the object belongs to the synchronization subsystem. Closing a file can complete pending I/O and write to another guest address.

The D3D11 calls that bind textures, constants, samplers, compute views and draw targets or set the viewport read the guest's parameters and update the host state. They can keep links. The semaphores test measures the CPU change in isolation. To evaluate both changes together in a Unity workload, compare `tools/frame-stats --jit --threads --pacing --frames START:END LOG` over the same stretch and review the invalidation sites with `compat linksite11`.

`semaphores-sparse` repeats the same test after reserving 256 independent regions. After an imported call, Black checks the identity of the last published revision of the regions and the executable ranges and the length of the backing memory. When one of the two sets is edited, its revision is separated from the one the translator keeps. This avoids comparing every region when nothing changed. Switching between distinct images, overlapping views and changes of permissions, order and code limits are also tested.

In 21 pairs after two warmup rounds, with c7cae3f as the baseline, the median on the M3 Pro went from 29,052 to 13,753 µs with the 256 regions and from 12,967 to 12,998 µs without them. The results and dispatches did not change. The figures apply to the semaphore tests and do not predict the FPS of a playthrough.

### Synchronization objects and display mode

We consulted [Wine's synchronization index](https://github.com/wine-mirror/wine/blob/master/dlls/ntdll/unix/sync.c#L519-L615) and its [reading of desktop modes](https://github.com/wine-mirror/wine/blob/master/dlls/win32u/sysparams.c#L2445-L2468). Black uses its own implementations in Rust. The index makes use of the 4,096 slots spaced four apart that Black already assigned. The original thread identifiers have a different numbering and are kept separate. Each wait keeps its reference to the object even when the slot is reused. The tests cover exhaustion, identifiers that differ only in high or low bits, reuse and object lifetime. In 25 pairs on the M3 Pro against 4f95405, the `semaphores` median went from 12,421 to 10,327 µs and that of `semaphores-sparse` from 13,467 to 11,240 µs.

`BLACK_DISPLAY_MODE=3040x1904@165` advertises a single mode to the guest in Win32, GDI and DXGI. Without this variable, 1920 × 1080 at 60 Hz is kept. The mode is local to the Black process and does not configure the panel. To check the actual size the game asked for, review the DXGI swap chain log. The `adapter` test compares the dimensions and frequency returned by the different interfaces. The launcher requires a width of 320 to 4096, a height of 200 to 4096 and 24 to 360 Hz.

`BLACK_RENDER_SCALE` multiplies both axes of the virtual mode and rounds to the nearest pixel, without changing the Hz. For example, `BLACK_DISPLAY_MODE=2560x1440@165 BLACK_RENDER_SCALE=0.75` advertises 1920 × 1080 at 165 Hz. The resulting size must respect the same limits. Games that choose an explicit resolution keep that resolution.

### Batch patch integration

`tools/check-staged --patch A.patch --patch B.patch --keep --display --replay --cache-deps --cache-pe-incremental --legion-apk` starts from the staged index and applies the patches in order in a temporary index. Use only reviewed code, since the tests run tools from that tree. The SHA-256 of each patch, the numbers of the previous patches that touched the same files and the tree of each step are recorded. A conflict stops the batch before compiling. The original index and the local files remain intact. The regression test combines two dependent changes on the same file with a local edit and forces a conflict in the second position.

Once the result is approved, bring the differences from the initial tree to the candidate in with `git diff --binary BASE CANDIDATO | git apply --index`, replacing both identifiers with the printed ones. Verify that `git write-tree` matches `.verified-tree` before using the binary. If the original index changed, validate the combination again.

The graphics batch adds copies of whole subresources between distinct color textures and explicit full boxes to CopyTextureRegion. The `miparray12-copy` test verifies layers and levels. The behavior reference is [VKD3D-Proton](https://github.com/HansKristian-Work/vkd3d-proton/blob/cae8353ed7959c448ac976342052de1ec2b81715/libs/vkd3d/command.c#L10264-L10396). For immediate constants, DXBC loops and D32S8 comparison filters, [DXVK's decoder](https://github.com/doitsujin/dxvk/blob/v2.6.2/src/dxbc/dxbc_decoder.cpp) and [D3D11 filters](https://github.com/doitsujin/dxvk/blob/v2.7.1/src/d3d11/d3d11_sampler.cpp) were consulted. Black emits SPIR-V and Vulkan commands directly. The `raw12-lod` test uses four levels requested through SampleLevel and verifies the ends of the mipmap range.

## Comparing captures during development

To try a shader patch before building everything, run `tools/check-staged --patch CAMBIO --compare-captures DIRECTORIO --captures-only`. The patch and directory options can be repeated. Each private directory must contain `.dxbc` or `.pair` captures identified by their SHA-256. The test compares the set accepted by HEAD with that of the index plus the patches. It rejects every individual loss even if the total goes up. A partial result keeps the pending cases. The fast mode finishes without publishing artifacts. In full validation, omit `--captures-only` and keep `--replay` to require success across the whole regression set.

The first batch, a141acb, validated 563 of 697 additional Castlevania shaders versus 480 in d5fd44b. The previous 480 still passed. The pending Ghost pair failed in both versions. The 20 D3D11 shaders and 43 D3D12 regression pairs passed. These figures describe translation and SPIR-V validation. Pixel output and controls require separate tests.

## CPU and audio

The reference for the fast reads was [FEX's MemoryOps.cpp](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/JIT/MemoryOps.cpp). Black's ARM64 emitter keeps two ranges free of overlaps. If the access starts in the last fifteen bytes, the actual width is validated. The `packed-load` and `packed-load-sparse` tests run MOVUPS, MOVAPS and MULPS and check the result before comparing times.

[Wine's shared audio period](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/mmdevapi/client.c#L141-L163) and [FEX's address waits](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/Source/Windows/Common/WinAPI/Sync.cpp#L16-L95) were consulted. Black's consumer still serves every native audio request. Notifications to the producer follow a 10 ms period, with an early notification when a large packet fits or little audio is left in the queue.

On Mac, seven alternated pairs with eight voices and synthetic PCM lowered the virtual machine's median CPU from 62.03 to 55.78 ms per second. All fourteen runs kept continuous audio. This trial isolated the synchronization and audio changes.

## Memory views and frequent operations

Black shares an index sorted by start address between the host CPU and the ARM64 emitter. The reference was [Wine's view lookup](https://github.com/wine-mirror/wine/blob/master/dlls/ntdll/unix/virtual.c#L1049-L1062). A region edit discards the index. For overlapping views and zero-length queries, the priority of the original list is kept. The test checks the results against a linear search after inserting, modifying, reordering and removing views.

The `lock-views` microbenchmark creates 300 regions, places the locks in the last one and verifies 180,000 increments. In 19 alternated pairs on M3 Pro with the same compiler and 3aef191 as the base, the index in isolation lowered the median from 274,547 to 62,690 µs. The two semaphore controls took 0.78% and 1.39% longer. The one-region PCM filter took 2.31% longer and the separate-regions one 0.49% less. These are execution times of synthetic x64 programs.

The `ring-update`, `ring-update-main` and `ring-update-split` tests check the masked update of an index and return 0x5ad69f0. The emitter recognizes the whole sequence and keeps the per-instruction translation when it must check permissions or faults. [FEX's opcode dispatcher](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/OpcodeDispatcher.h) and the ARM64 code of the same revision were reviewed.

The D3D12 transfer log separates first texture uploads, updates and re-sends of the same version. `tools/frame-stats` reports CPU times per frame and volume per category when the presentation and geometry intervals match. If the CPU clock is missing, it keeps the volumes. Submission durations do not represent GPU time.

## Shader linking

The `raw12-struct` and `raw12-void` tests exercise reads of structured buffers, out-of-range indices and pixel stages with no outputs. A stage with no color output requires disabling the write mask. Linking a captured shader pair does not check all pipeline states or the game's presentation.

In the comparisons of 5784137 against 3aef191 on M3 Pro, 17 pairs per case after two warmup rounds, the three ring-index variants lowered the median by 38.56% to 55.09%. The PCM filter with separate data took 3.27% less and the main-memory one 16.39% less. The 300-view lock test went from 280,258 to 66,020 µs. Results and dispatches were preserved in all ten comparisons. In the isolated verification all 311 test executables passed.

For D3D11, `mrt11` validates several simultaneous outputs with views outside the swap chain. The color views must be contiguous and share the blend options and write mask. The `stereo-write` trial checks two adjacent scalar writes from the audio path. For both families the same result is required with main memory and separate views where applicable.

In a7793fd the comparison with 5784137 covered 21 pairs per microbenchmark on M3 Pro. The `stereo-write` median dropped from 4,286 to 3,915 µs and that of `stereo-write-sparse` from 4,466 to 3,956 µs. The seven control tests ranged between −0.50% and +1.05%. Translation of the D3D11 captures advanced from 586 to 654 of 697, with no losses. The new D3D12 pair with constant interpolation linked and joined the private suite. These are translation tests and CPU microbenchmarks.

The shader probes call `write` in `probes/validate_shaders.rs`. When running `tools/check-shaders`, each emission goes straight through the NDK's Vulkan 1.0 validator. The validator receives exactly the names written in that run, with no second list shared between patches and no searches for leftover files. The time comparison still runs `check` with no arguments.

With thread measurement enabled, `tools/frame-stats --jit` summarizes exit reasons of native blocks over complete windows. Sampling uses random distances between 1 and 2,048 host dispatches. Dispatches that do not run native blocks consume their position without producing samples. Each window keeps all the per-reason counters and up to four top sites. The aggregate count per site is a minimum. Exit samples, block samples and per-thread time have different denominators.

## Reusing builds on the Mac

`tools/check-staged --cache-registry` is an option for APFS machines with a private local cache and trusted code. It includes registry libraries, procedural macros and already verified build scripts. The identity uses the manifest and Cargo.lock. Permissions and SHA-256 are verified and it is cloned into a new directory. Cargo re-evaluates the fingerprints. Black, Black's native products and ring, which emits an absolute path, are excluded. If the file system or the verification fail, it builds from scratch. `--cache-deps` is still available to reuse only the decoder and its minimal chain.

If the checksum of a private cache does not match, the verifier rebuilds from source. Only after the tests pass and the index is confirmed does it set the damaged cache aside in `.local/.stale-cargo-*` and publish the rebuilt one. A concurrent publication with a different identity is kept.

In a sequential comparison over the same tree and 347 already built PEs, the full cycle with display, replays, APK and CLI went from 153.54 to 132.38 seconds. Both runs passed the 317 probes, 133 tool tests, 586 core tests, 673 lab tests and the two display tests. The time depends on the machine's shared load.

The `ring-interleaved`, `ring-preload` and `ring-stream` tests combine ring indices with SSE instructions. The `-main` variant uses the main image, the normal one uses a view and `-split` separates the mask. In 19 pairs of the first two patterns, 1938226 against a7793fd, the median dropped by between 25.02% and 56.22%. The mixed test detected a regression when alternating views. It is measured separately because the indexed loads can evict the second view's mask.

The comparison of e9ef3d0 with 1938226 on M3 Pro, 19 pairs per case, lowered the median of `ring-stream-split` by 47.86% and that of `pcm-filter-split` by 5.72%. The other twelve tests ranged between −2.25% and +0.62%. The results correspond to synthetic instructions and do not measure game speed.

In the Hades II test on the Legion, 75.71% of the sampled native exits in Erebus were collisions. As a dispatch reference, [BranchOps.cpp](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/JIT/BranchOps.cpp) and FEX's lookup table were consulted. Black reserves a second bank of 4,096 entries for displaced targets. The key keeps the full address and each bank separately records the positions it must invalidate. The additional cost is approximately 64 KiB per VM.

### Comparing D3D12 states

Use `tools/check-staged --patch CAMBIO --compare-pso REGISTRO --captures-only` with one or more local `compat pso12-v1` to `v4` traces. It can be combined with `--compare-captures`, and `--captures-only` can be omitted to continue with the full build. Only the state rows are extracted into a temporary copy. The same reader groups the rows in both versions of the validator. Each group returns the record numbers that form it, starting at 1 in the order of the specified files. An individual loss, a partial report or an unknown version prevent publishing the batch.

In the Ghost trace with 115 requests and 75 distinct states, 7c4e9a4 accepts 110 requests corresponding to 70 states. Lowering the limit to five outputs in a test patch produced eight losses identified by record number. This check is limited to the fixed state. Creating the complete pipeline also requires the shaders and their resources to be compatible.

With 7c4e9a4, the medians of 17 pairs of vector write tests on the Mac dropped by between 15.25% and 33.67% versus e9ef3d0. The `lock-views` lock probe took 3.82% longer, and when repeated with 43 pairs it took 3.68% longer. It stays in the translator comparisons.

### CPU and geometry samples in 6cf6523

On the M3 Pro, the median time of `longjump-repeat` dropped 31.73% from e94dbd5 to a7fb27f with 74.99% fewer returns to the host. Between 1100594 and 0fb43ce the three PCM filter probes improved by 5.28% to 6.98% over 25 pairs. These are component tests. The `indexed` comparison between 0fb43ce and 6cf6523 went from 20,250 to 20,298 µs over 43 pairs, a change of 0.24%.

`geometry11` alternates indices and vertices, overwrites data after recording the draws and recycles three quarters of the identifiers. It used to stop when requesting identifier 513. With 2,048, and in a second build with `-DBLACK_GEOMETRY_BUFFERS=8192`, it returned 0x2000 on direct Vulkan and through the display. The four readbacks added up to 32,768 bytes per remote run. The 256 MiB budget and a maximum of 768 allocations are kept. Portions in use are retained until the batch completes. Design references for grouping resources in shared memory at [Khronos](https://docs.vulkan.org/guide/latest/memory_allocation.html) and [DXVK](https://github.com/doitsujin/dxvk/blob/master/src/dxvk/dxvk_memory.cpp).

After adding structured vertex reads, 692 of 697 D3D11 captures were accepted versus 689 in 0fb43ce. The three diagnostic DXIL pairs validated with the new support for absent signatures and empty parameters. The 115 fixed-state requests from the Ghost trace kept the 110 accepted ones. The result measures the translation of each input separately.

### Links and GPU tests in b19ab29

On the M3 Pro, the `device-poll` median dropped 14.88% when keeping links for device enumerations and file reads in 790ea93. In that revision a regression appeared in `lock-views`. With the synchronization path of 07d1af2 it went down from 72,635 to 34,635 µs over 37 pairs. The median relative to 9c9c049 was 45.83% lower over 25 pairs. The executable memory, contention and thread switch tests are kept. See [device enumeration in Wine](https://github.com/wine-mirror/wine/blob/master/dlls/setupapi/devinst.c) and [synchronization in NTDLL](https://github.com/wine-mirror/wine/blob/master/dlls/ntdll/sync.c).

The b19ab29 link reserve is allocated under pressure and consumes 1 MiB when activated. The `host` metric counts returns to the VM loop. A collision resolved in Rust inside the native dispatcher does not increment that counter. In 21 pairs versus 07d1af2, the three short mixed-block probes with 4,616, 7,952 and 12,008 targets reduced returns by between 37.47% and 58.66%, with time changes between −3.18% and +1.01%. Performance comparisons must include CPU and wall time. Cache coverage by itself does not measure execution cost.

The probe build uses independent headers for D3D11, D3D12 and DXIL. Changing a D3D11-only shader no longer forces rebuilding all the D3D12 tests. The incremental cache still runs the probes even when the PE is reused.

In b19ab29, 371 Mac probes passed. The D3D11 set reached 695 of 697 captures. All 45 D3D12 pairs and the four diagnostic pairs validated, including the one that uses DXIL module tables. The `table66` test compares the draw through the display and the `csheap12-scalar` test checks R32_FLOAT writes with a compatible view. The `-mismatch` variant checks that an incompatible view is rejected. These are translation and pixel checks, independent of running Ghost.

### Adaptation by families in 2618dca

The first round combines the lookups for groups, thread indices, branches without back edges, sampling, static resource tables and bodiless DXIL kernels, with the improvements in byte classification, text queries and imports. 381 PE probes passed on Mac. The two static RGBA variants and the R32_FLOAT one with register spaces verify 10,240 pixels per run and five readbacks in the receiver. The real D3D12 diagnostic captures went from 3 to 4 accepted out of 29, the diagnostic pairs kept 4 of 5 and the 45 replay pairs still passed.

The CRT references are [Wine's locale.c in Proton](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/msvcrt/locale.c) and [the UCRT exports](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/ucrtbase/ucrtbase.spec). Black derives the C locale masks for 256 bytes and EOF. The boolean results of Black's classifiers are kept, as is bit 0x100 for letters in the `__pctype_func` table. The `ctype-masks` probe verifies 131,584 combinations of argument and mask of `_isctype`, in addition to the case changes. Calls to `GetCurrentThreadId` and to synchronization operations keep the tracing, redirection and wakeup paths.

The `full` link counter counts flushes of at least one complete bank. In 55c686f the sparse write log was enlarged from 128 to 1,024 per bank. In 2618dca a run of 2,048 secondary collisions can also enable the reserve, even with few distinct targets. To compare revisions, use the time distributions in addition to the number of flushes.

`tools/check-fex-lanes --fex FEX_PATH --black target/mac/release/black --min-passed 212` uses the declarative vectors of [SSELanePreservation](https://github.com/FEX-Emu/FEX/tree/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/unittests/ASM/SSELanePreservation). It builds its own probes with supported operand templates. It does not start FEX. With 2618dca, 176 of 231 cases were validated, with 30 unsupported instructions, 25 skips and no discrepancy in the compared results. Horizontal operations, partial loads and register mixes raised the result to 206 cases and 3,036 verified 64-bit words. Extending the reader allows testing all 231 cases. In the first full run, 212 matched with 3,224 words verified and 19 stopped on pending operations. Use `--strict` to require the complete corpus.

### Comparison with the Proton compiler

The [dxil-spirv](https://github.com/HansKristian-Work/dxil-spirv/tree/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c) compiler is tested as a standalone library through its C API. It is among the [submodules of vkd3d-proton](https://github.com/HansKristian-Work/vkd3d-proton/blob/master/.gitmodules). Use a trusted local copy at that revision with its submodules initialized.

```sh
src=/path/to/dxil-spirv
build="$PWD/.local/dxil-reference-mac"
cmake -S "$src" -B "$build" -G Ninja -DCMAKE_POLICY_VERSION_MINIMUM=3.5 -DCMAKE_BUILD_TYPE=Release
cmake --build "$build" --target dxil-spirv-c-shared -j4
tools/compare-dxil "$src" "$build"
```

With the 29 Ghost DXIL diagnostic samples available after 98bc81f, 29 reference modules and 4 Black modules were validated in 2618dca. Both go through `spirv-val` for Vulkan 1.3 and Black keeps its Vulkan 1.0 validation. The reference uses synthetic sets per descriptor class, accounts for UAV counters and assumes four-byte alignment for SSBO. A valid module may need features or resources absent on a GPU. This test does not check the game's root signatures, stage linking or visual equivalence.

`tools/check-staged --compare-captures .local/diagnostics12 --captures-only` compares the individual identities of the DXIL files and the pairs between HEAD and the index. Inputs still rejected can stay in the directory. The check fails if a supported case is lost, even with a net increase in the total. To get more than one compute shader per resource type, `BLACK_TEST_CS_ONLY=1 BLACK_TEST_SHADER_BATCH=1` limits the DXIL samples to compute. Cases with mask zero and 0x06000000 keep up to four distinct programs per mask. The batch limit stays at 16 programs and 256 KiB.

When there are DXIL files, `--compare-captures` also compares the experimental profile of HEAD with the same profile of the index. This profile enables `guarded-dxil`, `wave-dxil`, `typed-dxil` and `ssbo-dxil`. A loss in either of the two profiles stops the batch. The log identifies each gained module by hash and distinguishes diagnostic changes in modules that are still rejected.

To check the two profiles against the external reference, add `--compare-dxil "$src" "$build" .local/diagnostics12` to `tools/check-staged`. It uses the trusted local library and the private inputs. The `dxil.log` report in the verified directory separates results by module identity. It groups Black's rejections where the reference produced valid SPIR-V. Losing a case accepted by the default build stops the batch even if the total goes up. The trial only compiles and validates modules.

```sh
tools/compare-dxil "$src" "$build" --experimental
tools/check-embedded-shaders --experimental12
```

To separate presentation and GPU wait on the Lenovo, use `tools/compare-frames --swap --baseline PATH/lab.log START:END`. It requires an adjacent `display.log` from a finished D3D12 session with the `BlackLab` and `BlackScreen` records. The guest frame count must match the submissions and the display acknowledgments. The breakdown uses only the whole batches inside the interval, indicated by `swap_frames`. The geometry, CPU and cadence metrics keep the original window.

`swap_feedback_ms_frame` measures the wait for the presenter's response, which may correspond to the previous frame. `swap_complete_ms_frame` includes the remaining fence wait and the release of resources. Both can overlap with work on other threads, so they must not be added to the frame time.

### Local loops and SIMD regression control

As a reference for avoiding repeated target lookups, [FEX's BranchOps.cpp](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/JIT/BranchOps.cpp#L96-L100) was reviewed. Black emits a direct ARM64 branch when the target matches the start of the same block. The budget is checked on every iteration. Writes to executable code keep the exit for invalidation. Tracing and execution without links keep one iteration per entry.

On M3 Pro with 31 alternated pairs against 0b29aec, the `scalar-chain-staggered` median dropped from 6,909 to 5,405 µs. In the other eight trials the change was between −0.99% and +1.02%. The test measures CPU in isolation.

`tools/check-staged --compare-lanes FEX_PATH OLD_BLACK` requires the 231 register preservation tests, the 14 permutation ones and the 96 sparse load ones. For the first group, if the candidate rejects an operation, the same PE is tried with a previous trusted build to identify regressions. A failure, a skip or a discrepancy prevents keeping the build as verified.

`tools/check-staged --wine-paths PATH_C ENVIRON_C` adds 235 cases of paths and variable expansion. The two arguments point to [kernelbase/tests/path.c](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/kernelbase/tests/path.c) and [kernel32/tests/environ.c](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/kernel32/tests/environ.c). The readers check the hashes of the Wine, permutation and sparse load tables before generating their temporary PEs. Both options can be combined.

`tools/check-staged --dxil-probes --display` also runs `check-dxil-grid`, `check-dxil-quad` and `check-dxil-scatter` in parallel once the lab executable is built. `DXC` and `SPIRV_VAL` can be set to absolute paths. The display option adds presentation in a second process to the indirect write test. These checks work without a tablet.

### Pixel derivatives in DXIL

The translation of operations 83 to 86 follows the [dxil-spirv mapping](https://github.com/HansKristian-Work/dxil-spirv/blob/34f0ff845eb7f1ca76ca8df5d1593d6913f19e9c/opcodes/opcodes_dxil_builtins.cpp#L227-L230). Black keeps the distinction between fine and coarse derivatives, enables DerivativeControl and accepts them only in the entry block of the pixel shader before any discard. The five Ghost diagnostic pairs pass SPIR-V validation after linking the stages on Mac. Their image still has to be verified on the device.

### D3D12 depth arrays

For depth views, the [resource](https://github.com/HansKristian-Work/vkd3d-proton/blob/cae8353e/libs/vkd3d/resource.c#L8229) and [command](https://github.com/HansKristian-Work/vkd3d-proton/blob/cae8353e/libs/vkd3d/command.c#L4468) paths were reviewed. Black checks Vulkan's D32_FLOAT support before creating an array with one level and one sample. Ranges can be cleared, a layer can be drawn into and whole subresources can be copied. Simultaneous draws over several layers and partial copies are left out.

`deptharray12-place` reproduces the 128 MiB reservation. The `deptharray12` and `deptharray12-transfer` tests check 32,768 values each with eight layers. The negative variants check the view range, the level, the source layer and the copy format.

`deptharray12-rewrite` writes two versions of each source layer in the same batch. Independent spaces are reserved until their copies run. The separate display receives eight uploads and returns eight readbacks with 131,072 bytes in each direction. The 32,768 values and the 4,096 presentation pixels are verified.

### Cooperative Present wait in Direct3D 12

The [vkd3d-proton](https://github.com/HansKristian-Work/vkd3d-proton/blob/cae8353e/libs/vkd3d/swapchain.c#L1054-L1119) reference separates the presentation request from latency control. With `BLACK_LAB_COOPERATIVE12=1` in `tools/mac-lab` or in a `tools/steam-test` display test, Black keeps one presentation in flight and suspends the guest thread that requested it. The other threads can run work and serve audio. If they are all waiting, the scheduler waits for data from the viewer or the next timer. The presentation counter, the buffer index and the input change together when the authenticated acknowledgment is received. GPU readbacks or earlier waits on a fence keep the synchronous path. The option is disabled by default.

`tools/check-display12` checks 1,799 deferred presentations in 1,800 requests from `present12`. The first frame already waited on its fence. It also compares the pixels with and without a gamepad, in split batches and after reading depth layers. With statistics enabled, `publish_us` in a deferred frame measures the submission. `compat cooperative12` reports the number of deferred submissions, queries and the sum `ack_us` of time until the response is received. That sum can include guest execution. To compare smoothness, equivalent wall-time windows and the missing audio counter are used.

To compare a bounded interval of gameplay with a repetition, indicate the first frame of the same action and use `tools/compare-frames --baseline previous.log 11497:12054 --candidate new.log 11712:auto`. The end closest to the reference duration between complete consecutive windows is chosen. The repetition must cover that whole duration without pressing another button. Geometry and traffic statistics are grouped when the deferred frame is sent. The acknowledgment time corresponds to the responses received up to that submission. Transfers are compared only if all the interval limits match. The savings by rows is the part of the content that was already in the receiver, measured before encryption.

### Targeted diagnostics

During batch capture, `BLACK_TEST_CS_MASK12=0x4000` selects the compute DXIL containers whose SFI0 mask matches exactly. It requires `BLACK_TEST_SHADER_BATCH=1` without a display. The receiver checks the stage, the mask and the checksum of each container again before saving it. The total limit is still 16 samples and 256 KiB. Without a filter, sampling by families is kept. The files stay in `.local/diagnostics12/`.

On an ARM64 Mac with MoltenVK and a single memory heap, `tools/check-memory11` injects D3D11 image allocation failures during recording and after submission. It checks that the retry preserves 16,384 pixels and the pending resources. The additional test with three simulated heaps verifies the identity of the four images that belong to the other two. A denial due to budget, a binding error or a failure with no recoverable cache must not trigger the retry.

### PE probe dependencies

In tree 9ab63d2, the appearance of a local header triggered 500 builds and the PE phase took 261.59 s. The incremental cache now also follows the transitive includes of `probes/`, including conditional branches and paths with the same file name. Names generated under `target/` still count for commands with `-I` because they can hide system headers. A real dependency not foreseen by the analysis prevents saving the executable. All probes are still run.

### ARM64 constants

The FEX reference is [LoadConstant in Arm64Emitter.cpp](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/ArchHelpers/Arm64Emitter.cpp#L421-L515). Black's emitter skips null 16-bit fragments, uses MOVN for ones-extension patterns and recognizes circular masks with a single run of set bits. The `compact_constants_execute_with_full_register_width` test checks code length and the 64-bit value by running each case on ARM64.

### CPU and display integration

When two patches touch the same Rust file, `tools/check-staged` moves the three Clippy checks forward, in parallel, before starting the build of executables and the APK. Each one is run only once. The case that motivated the change was a UAV test that kept the old signature after merging two patches. The failed batch took 192 s, including 181.55 s of PE building.

In D3D12's cooperative path, after querying a presentation acknowledgment without success, the scheduler waits up to 64 µs before querying again while there are still other ready threads. The blocking wait, the descriptor wakeup, an already completed fence and the next presentation avoid this restriction. No suspension is added to the emulator thread. `tools/compare-frames` compares queries per frame, deferred percentage and acknowledgment delay per deferred presentation only if all the windows match.

The `relative-lookup` probe walks offset tables with dynamic reads and range control. The median of 54 pairs on the Mac improved 13.22% with mixed indices, 7.50% on sparse memory and 4.47% with a fixed target. The ARM64 sequences of the six controls were preserved and 62 executables were checked in three modes, with eight runs per mode. CPU probes do not predict the gain in gameplay.

### Offline WinHTTP

The `winhttp.exe` probe creates a synchronous session, a connection and a request. It checks handle closing, options, timeouts and the error path when sending. The expected result is `0x48545450`. Sends fail with `ERROR_WINHTTP_CANNOT_CONNECT` (12029) without opening a network connection. Current support excludes explicit proxies, asynchronous sessions and active WebSocket connections.

The behavior of handles and requests was checked against [Microsoft's WinHTTP](https://learn.microsoft.com/en-us/windows/win32/winhttp/hinternet-handles-in-winhttp) and against Wine's [session.c](https://github.com/ValveSoftware/wine/blob/proton_10.0/dlls/winhttp/session.c) and [request.c](https://github.com/ValveSoftware/wine/blob/proton_10.0/dlls/winhttp/request.c) in Proton. Black's code and the probe run without loading Wine.

## Direct3D 11 graphics constants

`uniform-extent11` compares 55 images of 64 × 64 in the same process and in the receiver of `tools/check-display11`. The x64 probe also switches shaders after updating the same buffer without waiting for the GPU. The red of the first draw, the blue of the second and the four zero components of the third must coexist in the same target.

The [shader-visible range](https://learn.microsoft.com/en-us/windows/win32/api/d3d11_1/nf-d3d11_1-id3d11devicecontext1-pssetconstantbuffers1) can exceed the resource's memory. Black keeps the logical size and enlarges the Vulkan storage only if necessary. Absent initial data is treated as zeros by local decision, following [DXVK's initializer](https://github.com/doitsujin/dxvk/blob/f90f1bf180f41356695ddf3df6af62119fb64a3e/src/d3d11/d3d11_initializer.cpp#L106-L143). The trial also checks that [reading constants with no buffer](https://microsoft.github.io/DirectX-Specs/d3d/archive/D3D11_3_FunctionalSpec.htm) returns zeros. The graphics stages share a single 64 KiB internal buffer, created on the first use of an empty slot. The compute conditions are kept.

## Paired comparisons and audio dropouts

`tools/compare-probes --paired` compares the times of each pair, alternating which one runs first. It keeps the result, instruction and import checks and discards the warmup rounds. `paired_median` measures the median of the percentage time changes. `paired_mad_pp` is its median absolute deviation in percentage points. `faster` and `tied` count the candidate's wins and ties.

On the M3 Pro, with release binaries of `02ef1b9` and `da6b014`, two warmups and 15 pairs per PE, the eight cases that exercise the optimizations improved in all pairs. The values are execution times of the x64 probes, with no conversion to gameplay FPS.

| Probe | Paired change | Median absolute deviation in points |
| --- | ---: | ---: |
| signed-index-main | −24.75% | 3.02 |
| signed-index-extend | −32.09% | 2.32 |
| signed-index-random | −19.33% | 1.24 |
| signed-index-control | −0.29% | 4.42 |
| step-compare-index | −32.97% | 2.41 |
| step-compare-direct | −36.70% | 1.93 |
| step-compare-body | −19.90% | 0.80 |
| step-compare-sparse | −29.23% | 5.48 |
| step-compare-control | +1.81% | 3.70 |
| constant11 | +0.07% | 0.84 |
| structured11 | +0.33% | 1.08 |

`tools/compare-frames` indicates how many dropouts started in the interval and separates the frames replaced by silence according to the state of the notification and the buffer reserve. `neither` indicates that none was pending, `request` only the notification, `held` only the reserve and `both` both. These states are callback observations. If the counters were read in the middle of an update and the sums differ, `audio_detail_valid=0` keeps the total and omits the breakdown. The maximum duration accumulated since the start of the session does not allow determining the maximum of an interval.

## Edge searches with interpolated limits

`edge-walk11` tests on the Mac a Direct3D 11 pixel shader that walks four directions. Each channel returns the final position of a search. 12,288 pixels are compared with an independent integer computation. The second image includes walks of more than 128 steps and the third uses a zero offset.

The translator recognizes an interpolated limit, two tests on the sample and an update of one axis with a constant step during the search. It preserves the [Shader Model 4 loop](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/loop--sm4---asm-) with the original condition. If the rounded advance leaves the coordinate unchanged, sampling again with an explicit level would repeat the same result. The translator detects that case at the next header. It does not assume a number of steps per pixel. Cases with implicit derivatives, changes in both axes or incompatible registers are still rejected.

On the M3 Pro, three captured vertex variants and two pixel ones were also linked. With uniform synthetic inputs without edges and with each orientation separately, the six combinations gave the expected values in 18 readbacks of 64 × 64 per mode. The full scene images require a game test.

## CPU performance and graphics checks in 2a6c1ee

On the M3 Pro Mac, the full check of 2a6c1ee passed 499 x64 executables, the two presentation tests and the 231 comparison cases with FEX. The executable and the Android APK were built without installing them. To compare the macOS binaries of da6b014 and 2a6c1ee, use the PE folder of the second build and two absolute paths in `BASE` and `CURRENT`.

```sh
tools/compare-probes --baseline "$BASE" --current "$CURRENT" --paired --samples 31 --warmup 4 \
  target/scalar-zeros-*.exe target/step-chain-*.exe target/pcm-filter-split.exe \
  target/import-static.exe target/import-section.exe target/import-dynamic.exe
```

The change is the median of the time variations within each pair. The execution order alternates. The same return value and the same instruction and import counters are required.

| Workload | Time change |
| --- | ---: |
| Scalar SSE operations between registers, four cases | −14.73% to −8.74% |
| Consecutive INC and DEC, three cases | −37.14% to −32.60% |
| Static import, critical section and dynamic resolution | −2.77%, −5.20% and −11.70% |
| Controls for memory, full vectors, separate steps and PCM filter | −0.06% to +0.31% |

In a private FMOD 2.02.33 test, our own signals were processed at 48 kHz with reverb and no output to the device. The comparisons of da6b014 with ef74f44 used 24 pairs of 512 updates per load. With two voices −0.45% was measured and with 32 filtered voices +1.06%. Both intervals included zero. The eight checks of the mix output matched. The results of the short probes do not allow estimating the game's FPS or audio dropouts.

In 15 pairs per local executable, up to the first request to Steam, the median change was +0.03% in Castlevania, +0.22% in Hades II and +0.14% in Ghost. The instruction and import counts matched between the two versions in every case. The three internal comparison modes also matched in their eight repetitions. In Ghost those modes end earlier, at the first thread boundary of the test.

With the private captures, 697 of 697 D3D11 modules and 6 of 63 DXIL were validated. The experimental profile accepted 9 of the same 63 DXIL. Two modules that used to fail were run with synthetic data on the Mac's GPU.

- The pixel shader used our own vertex program, two textures and two RGBA8 targets. 8,192 pixels were compared with a CPU reference, with a tolerance of one unit per RGB channel and exact alpha. The direct readback and the separate receiver gave the expected result.
- The compute shader of the experimental profile used 8 × 8 groups, three inputs and one output. In six passes of 64 × 8, 12,288 RGBA8 components were checked to be identical to the CPU reference. When expected byte number 19 was modified on purpose, the verifier pointed at that same offset.

These tests cover the isolated modules. To measure the whole scene, the real resources, presentation synchronization and the checks on the Legion are still pending.

### Writes in DLLs and branches with a prior comparison

The memory table distinguishes 64 KiB spans in the read and write views of DLLs with separate code sections. As in [FEX's per-page tracking](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/LookupCache.h#L128-L157), writes only require invalidation if they can reach code. Black includes the margin of the reusable 4 KiB page. It keeps the full view limit when there is shared memory or possible collisions within the view. In five test DLLs, all 20,000 invalidations due to interleaved data were avoided. The control that changed instructions kept all 20,000.

For a branch on equality or inequality after CMP or TEST, the translator can query the Z bit saved in x9 if the intermediate operations preserve it. The tests compare direct and return branches, reads from two views, faults and execution limits.

The direct path for the first 64 thread-local storage indices keeps the checked slot address between the import validation and the memory access. Paths with redirection, pending thread switches, code protection, unreserved indices or extended storage still go through their previous checks. TlsGetValue clears the last error when it succeeds. TlsGetValue2 keeps it.

When three 64-bit POP instructions end in RET, the emitter checks the 32 bytes of the stack and uses two pair loads. If there is an overlap or only part of the stack can be read, it runs the individual steps to preserve the fault address and the already updated registers. The `pop-return`, `pop-return-repeat` and `pop-return-sparse` probes cover a body with a branch, repeated targets and a stack allocated by VirtualAlloc.

### PE module resources

FindResource and FindResourceEx share the resource directory walk with LoadBitmap. Numeric type and name, strings with a # prefix and Unicode names are supported. The language search takes into account the primary language, neutral resources and Black's English locale. The variant without a language can fall back to the first available entry. The resource identifier corresponds to the data entry. LoadResource and LockResource allow reading the bytes of the loaded image directly. When a DLL is removed, its identifiers are deleted.

The `gdi` probe exercises both A and W variants, two languages, stable addresses and lookup errors. The Rust test `resources_are_scoped_to_their_loaded_module` includes truncated entries, references to another module and unloading. To check the calls, [Wine's loader in Proton](https://github.com/ValveSoftware/wine/blob/proton_10.0/dlls/kernelbase/loader.c#L990-L1073), the [language selection](https://github.com/ValveSoftware/wine/blob/proton_10.0/dlls/ntdll/resource.c#L180-L229) and the [FindResourceW documentation](https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-findresourcew) were consulted.

### Cost of frequent calls

The import cache identifies calls from d3d12.dll when resolving the name. The command recording and locking calls keep their own checks before querying whether there is pending work for the thread functions. The thread-local storage path keeps the checks for resumption and for writes to executable memory.

On the Mac, 31 alternated pairs were compared with 3a3f513, after three warmup pairs. The median paired time dropped 4.66% when combining topology and stencil reference, 6.75% in the critical section and 4.11% when querying and modifying local storage. The change in the frame test was −0.09% and in the audio filtering one +0.53%. The tests checked the result, instructions, dispatches and calls of each run.

### Max filter and audio mixing

On the M3 Pro, the experimental DXIL profile went from 13 to 14 of the 63 Ghost captures. The default profile kept 6. The new case computes the maximum of a region per pixel. In six dispatches of the captured shader with test data, 12,288 R32_FLOAT values were checked against an independent CPU computation. Mutating one bit of the expected result produced a failure at index 2065. A descriptor of the wrong type and a step that exceeded the limit were also rejected. To reproduce the synthetic case, [the grid test](dxil-bindings.md) can be used.

The first version generated one division and one remainder per sample to reconstruct the coordinates. By incrementing the coordinates directly, the batch of 384 dispatches with 512 × 256 outputs took 7.83% less in the median of 29 alternated pairs. With 64 × 32 outputs it dropped 3.93% over 25 pairs. Both versions were built with the same test configuration. The times include running the test program, the transfers and the verification. The batches of six dispatches showed no clear advantage.

In the Hades II Erebus trace, the mixing thread consumed 30.20% of the CPU time measured between frames 7653 and 7961. The independent trial used the game's local FMOD library with generated audio, silent output, 512 updates of 1024 stereo frames at 48 kHz and two loads of 2 and 32 voices. The samples were verified before measuring. The branch and memory cache variants that did not show a repeatable improvement with both loads were discarded.

### SSE audio loops with a constant stride

In `920598e`, Black checks in advance the accesses of 32 iterations of a single or double precision scalar loop. It keeps the samples in ARM64 registers for 31 iterations and uses the ordinary block for the last one to update the flags and the branch. Loads and stores keep x86 order, even with overlapping buffers. If a view does not cover the whole interval, the write can modify code or little execution budget is left, Black continues instruction by instruction. The tests compare registers, memory, flags, instruction counter and fault address.

The [test of two filters in series](../probes/scalar-cascade.c) processes 1,048,576 samples. The independent computation in C and the Windows PE return `0x5e3ec4e9`. Six alterations were detected that affect the upper components of the vector registers, the signs, the writes, the counter or the buffer margins.

```sh
tools/build-probe scalar-cascade
cc -std=c11 -DORACLE -ffp-contract=off -O2 probes/scalar-cascade.c -o target/scalar-oracle
target/scalar-oracle
tools/compare-probes --baseline "$before" --current "$after" --paired --warmup 3 --samples 51 target/scalar-cascade.exe
```

On the M3 Pro, the release lab builds of `c1eece2` and `920598e` were compared. The process CPU time for the PE was recorded, with three warmup pairs and 51 pairs measured in alternating order. The median went from 8.632 to 6.186 ms. The median reduction per pair was 28.41%. All 51 pairs improved, with the same result and 25,330,734 translated instructions. In the controls `pcm-filter-split`, `mix-sse`, `gated-sse` and `filter-sse` the median paired differences stayed between −0.30% and +0.58%.

With the Hades II FMOD library, generated audio and silent output, two sample-checking pairs and 31 measurement pairs per load were done. The 512 updates after 16 warmup ones were timed. The checks and the measurements used separate passes to exclude the sample hash computation from the interval.

| Voices with reverb | Sample hash in both versions | Previous time | New time | Median change per pair | Faster pairs |
| --- | --- | ---: | ---: | ---: | ---: |
| 32 with low-pass filter | `3b3e4a2a` | 495.53 ms | 450.37 ms | −8.47% | 31/31 |
| 2 without low-pass filter | `53d46f73` | 194.31 ms | 193.96 ms | +0.16% | 14/31 |

The times in the two columns are independent medians. The change per pair is computed before taking the median. With two voices there was no repeatable advantage. The trial does not include Android sound output and does not allow estimating gameplay FPS.

### Texture to buffer in Ghost of Tsushima

The [local dispatch with an R32_FLOAT target](dxil-bindings.md#sampling-into-a-linear-buffer) raised experimental coverage from 14 to 15 of Ghost's 63 DXIL captures. The six of the default profile still pass. Eight dispatches of the real shader with test data were compared against a CPU computation and an independent dxil-spirv translation on Vulkan. Black reproduced the 34,816 expected words in each of three local variants, including the positions that had to remain untouched. Four intentional alterations were detected and twelve invalid configurations were rejected. In `920598e` two additional checks confirmed that the separate display receiver still rejected this resource combination.

### Translation of Windows instructions and calls

On ARM64, Black supports the 128 and 256-bit VEX permutations of the VPERM2F128, VPERM2I128, VPERMD, VPERMPS, VPERMILPS, VPERMILPD, VPERMQ and VPERMPD families in their applicable forms. The selectors were checked against [FEX for 128-bit NEON](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/OpcodeDispatcher/AVX_128.cpp#L1848-L1873) and its [index computation](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/OpcodeDispatcher/Vector.cpp#L5027-L5107). For PSHUFD, immediate VPERMILPS and SHUFPS with the same source, the NEON operation that already places the most elements is chosen and only the differences are fixed up. The emitter distinguishes SSE's preserved upper half from VEX's zeroing. SSE4.2 CRC32 uses CRC32C when the host CPU has the extension. The 8 and 16-bit divisions check the divisor and the quotient range before writing the remainder and the quotient.

Versus `ac36c92`, the linear sweep of function ranges found 141 additional translatable sites. Following the flow from the entry of each function, 125 were found. Both counts are static. The [permutation tests](../src/arm/vector/permute/tests.rs) cover the 256 selector variants, overlapping registers, memory operands and faults before writing the destination.

Black implements six GUID operations and 16 clipboard functions following the contracts of [COM](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/combase/combase.c#L1388-L1472), [clipboard opening and ownership](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/server/clipboard.c#L361-L397) and [format registration](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/win32u/clipboard.c#L477-L492) from Wine in Proton. The seven inspected modules contain 34 direct calls to 23 module and imported function pairs covered by this batch. The x64 cases are [ole-guid](../probes/ole-guid.c) and [clipboard](../probes/clipboard.c).

Each session keeps its own formats, registered names and movable memory blocks. Text is converted on request. Graphics and file formats, delayed rendering and exchange with the host clipboard are left out. ProgID lookup is limited to the classes in the user's virtual registry. The Black process does not load Wine, FEX or Proton to run the tests.

### Checking Ghost's buffers with a separate display

The linear capture `8200f14e` gives the same 34,816 words in the single-list test and in the variant with separate submissions. The second case `cc40609b` [writes to indirect positions](dxil-bindings.md#indirect-write-into-a-structured-buffer). For its four dispatches, Black and the independent dxil-spirv build on MoltenVK matched the 23,084 words of the CPU model. The input data was generated locally. The receiver's control frame verifies the presentation of 4,096 pixels. To demonstrate a game scene, its complete chain of resources, computations and draws still has to be validated.

On the M3 Pro, the index check was compared with a version that allocated a vector and sorted on every dispatch. The order of the two variants was alternated over three warmup pairs and 31 measured pairs. With 127 tasks and 127 targets, the median went from 688.53 to 108.59 ns per check. With 127 tasks and 16,777,216 targets, the sparse path went from 742.83 to 574.49 ns. The trial only measures the CPU work before the dispatch. 3,515,625 combinations of indices, limits and skipped tasks were checked with an independent checker.

### Replaying startup between two builds

The [startup comparison](../tools/compare-startup) takes two `verified_workspace` paths obtained with `tools/check-staged --keep`. Use only trusted builds and executables. In each direction, the first version records the clock reads. The second runs with the same process identifier and replays each read at the same point. The stop reason, instruction counter, calls, execution address and a SHA-256 digest of the file, CPU, regions and memory are checked. The comparison requires the debug format of CPU and regions to be compatible between versions. An expected stop may precede the game's first image.

```sh
export BLACK_EXPERIMENTAL_AVX=1 BLACK_EXPERIMENTAL_D3D12=1
tools/compare-startup "$previous" "$current" steam "$hades" "$castlevania"
tools/compare-startup "$previous" "$current" "benchmark thread boundary" "$ghost"
```

For the libraries of `ac36c92` and `14a7e59`, equality was confirmed in both directions on the three executables. The local copies of Hades II and Castlevania reached the Steam request after 84,411,139 and 146,982,617 instructions. The Ghost comparison stops before creating the first thread. With nine reads, there were recordings with 6,859,355 instructions and others with 6,859,370. Each replay kept the count of its recording. With independent clocks, 15 pairs up to the first call to Steam per game showed median duration changes below 0.5% in absolute value. In that span the two Ghost counts are also 15 instructions apart.

To compare memory, the whole region is walked, including the last partial block. The total size is included, plus the position and bytes of each 16 KiB block that contains any nonzero value. On the M3 Pro, over seven alternating pairs after one warmup, the median to record and replay the Ghost span went from 5.04 to 0.70 s compared with also processing the zeros with SHA-256. The savings correspond to the Mac verifier.

The integration of `14a7e59` passed 761 Rust tests on Mac and 878 in lab, plus the four and six manual tests of those profiles. The 189 Python ones, 12 of the pipeline analyzer, 506 x64 programs and 245 FEX cases also passed. The standalone APK and the ARM64 tool were built. 697 D3D11 captures, five graphics pairs and 110 of 115 D3D12 states were verified. The experimental profile translated 16 of 63 Ghost DXIL modules. The default profile kept six.

With FMOD and synthetic data, 21 pairs per load kept the hashes `53d46f73` and `3b3e4a2a`. With two voices the median paired change was +0.07% and with 32 filtered voices it was +1.03%. In both cases the 95% interval estimated by resampling included zero. Frame times, audio output and controls on Android with this code are still pending.

### Paths, registry and vector operations in 0e23f7c

The ARM64 emitter adds the BMI2 shifts and rotates, AVX2 per-element shifts, PTEST, VPTEST, VTESTPS and VTESTPD. The 16 forms of VGATHER and VPGATHER keep the completed elements and their mask if a read faults. The retry uses the indices still active. FEX's paths for [128-bit AVX](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/OpcodeDispatcher/AVX_128.cpp#L2203-L2282) and [vector operations](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/OpcodeDispatcher/Vector.cpp#L5883) were consulted. The selection of guest CPU capabilities is kept. The static walk from function entries found another 29 translatable sites and 15 complete ranges across Ghost, GameAssembly and FMOD.

Three x64 programs cover the Windows families implemented from the Wine contracts that Proton uses.

- [pathenv](../probes/pathenv.c) checks the virtual drive, the PathCch paths and the expansion of session variables. The short-buffer behavior follows the routines of [kernelbase](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/kernelbase/process.c#L1765-L1829) and [ntdll](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/ntdll/env.c#L384-L455). Being able to manipulate a UNC name in memory does not imply network access. The guest's string length limits are kept.
- [reg-enum](../probes/reg-enum.c) verifies enumeration and metadata of the virtual keys, including the two [registry](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/kernelbase/registry.c#L845-L1157) symbols that were missing among FMOD's imports. Keys live in memory during the session, without independent WOW64 views.
- [gdibits](../probes/gdibits.c) checks the orientation and color of [GDI](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/win32u/dib.c) bitmaps, reading of 1, 24 and 32-bit pixels, solid brushes and rectangle clipping. Scaling, compression and pattern brushes are excluded.

The verifier passed 509 x64 PEs, 774 default Rust tests, 891 in lab and the ten additional manual runs of the two profiles. With the verified executable of this version, the 96 sparse loads and the 235 Wine cases were checked. The comparison between versions kept the guest state with the replayed clock in the three startups. In 15 pairs with a free clock per title, the median change in the span up to Steam versus `14a7e59` was +0.10% in Castlevania, −1.13% in Hades II and +0.96% in Ghost. The three memory comparison modes matched in eight repetitions each per game.

In the audio test, 21 pairs per load were repeated. The samples were identical. The median paired changes were −0.47% with two voices and −0.13% with 32 filtered voices, with 95% intervals that included zero. These Mac times do not predict the performance of gameplay on the Legion.

### Joint validation in b200d24

The full check with `--compare-lanes`, `--wine-paths`, `--dxil-probes`, `--display`, captures, replay and Android build took 131.56 s on the Mac with dependencies and PEs cached. The 191 Python tests, 12 of the pipeline analyzer, 509 x64 programs, 341 FEX cases and 235 Wine ones were run. 774 and 891 Rust tests of the default and lab profiles passed. The remaining four and six manual tests were run separately. The signature of the DroidDeck Black ARM64 APK was verified without installing it.

To measure code generation, the Mac binary from before the batch, `ac36c92`, was compared with `b200d24` on the same M3 Pro. One PE per mix was generated with 36 instructions on XMM0 repeated 103,001 times. The immediate selectors were chosen with the weights of the twelve most frequent ones from the local sweep of each module. The full vector was compared with a scalar permutation computed separately. SHUFPS was used in the Hades II, Ghost, GameAssembly and FMOD mixes, and PSHUFD in UnityPlayer and Bink. The order of the binaries was alternated and the order of the loads was randomized. The warmup was discarded and 29 pairs per program were measured.

The median of the paired time changes was −16.77% in the Hades II mix, −6.70% in Ghost, −12.24% in GameAssembly, −16.51% in FMOD and −3.38% in Bink. In UnityPlayer the median was +0.77% and the interquartile range was from −3.75% to +4.03%. The static distribution of selectors does not tell how many times they run per frame. These results do not measure gameplay or the cost of the full audio mix.

## x64 translation, Win32 compatibility and tessellation stages in 8eda9df

The batch was checked on the M3 Pro against the `b200d24` executable. To reproduce the full set, `tools/check-staged` is used with the private captures, `--compare-lanes`, `--wine-paths`, `--dxil-probes`, `--display`, `--replay` and `--legion-apk`. 532 Windows x64 programs, 840 default Rust tests, 958 lab ones, 192 Python ones and 12 of the state analyzer were verified. The four and six Rust tests that require private files were run separately. The check and signing of the DroidDeck Black ARM64 APK were done on the Mac. The APK went from 5,923,558 to 7,234,355 bytes with the new compiler and the rest of the changes.

341 FEX cases and 235 Wine path cases were checked. The new translation includes atomic memory operations, bit extract and deposit, alternating FMA and reciprocal approximations. The Windows tests cover virtual files, CRT paths, bitmaps, text formatting, HID devices, WinMM audio and SHA-256, SHA-384 and SHA-512 hashes. The [x64 stack unwinding](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/ntdll/unwind.c), the [text formatting](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/user32/wsprintf.c) and the [sound output](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/winmm/waveform.c) were checked. Still pending, among others, are unwinding with active termination handlers and audio capture. The PCM output of the WinMM probe matched in three runs of 2,048 stereo frames with an in-memory audio receiver.

In graphics, the 697 D3D11 cases and five D3D12 stage pairs were kept. The analyzer accepted 114 of Ghost's 115 state records, versus 110 in the base. One state is still missing, with a pixel shader with neither a color nor a depth target. The bytes of Ghost's tessellation stages are missing from the capture. The [tessellation trial](../native/tessellation/README.md) verified 4,096 pixels of our own program on Vulkan.

Of the 63 captured DXIL, the default profile still accepts six and the experimental one went from 16 to 18 by supporting two group reductions with float2 output. Two additional cases with atomic operations require maximal reconvergence. To validate them, set `SPIRV_VAL_MAXIMAL` to a spirv-val that supports mode 6023, such as that of SPIRV-Tools 2026.2. With those two compute programs and synthetic inputs, the comparison with CPU verified 983,040 words in 24 cases and detected the 12 intentional alterations. Execution on Adreno and real gameplay inputs remain to be checked.

With 15 alternated pairs per executable, the median time change up to the local stop was +0.07% in Castlevania, +0.39% in Hades II and −1.22% in Ghost. The first two request to open Steam and the third reaches SteamAPI_RestartAppIfNecessary. When replaying the clock inputs with `tools/compare-startup`, the three comparisons of state, writes and pages matched in eight runs each. In Ghost this check ends before creating the first thread.

In FMOD, 21 pairs were alternated after two warmups with sample capture and verification. For 32 voices with filter and reverb the median change was −0.03% (95% bootstrap interval from −0.56% to +0.62%). For two voices with reverb it was −0.24% (from −0.70% to +0.37%). Both measurements are compatible with a null change. These tests do not measure frames per second.

## Windows application compatibility in 03ec1ac

Black implements UTF-16 composition, association of contexts with windows and IMM32 notifications. The test program queries the text from the window procedure, commits it and cancels it. This path supports text supplied by the program. The Android keyboard interface and linguistic conversion are still pending. The HID report parser supports reading and modifying buttons, axes and triggers, preserving the fields unrelated to the change. It was validated from a PE during 1,800 presentations with a simulated gamepad. The [IMM32](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/imm32/ime.c) and [HID](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/hid/hidp.c) references were consulted.

Seven variants of `crt-control` were tested with callbacks into the program, math errors, invalid parameters and guest termination. The signal handler is limited to SIGABRT. The experimental compute translator supports a partition into two lists by voting within a group of 64 threads. It verifies the selection expression and the write indices before reducing the condition by atomic OR in shared memory. Our own PE split 100 groups into 60 and 40, preserved the sentinels, and seven modifications of the shaders were rejected. The test with maximal reconvergence is kept separate.

## Bit operations and thread scaling in 3fe87fe

A register copy, a constant shift and a logical operation between the original and the copy are recognized. If the result replaces the copy, ARM64 can combine the shift and the logical operation into a single instruction. If the program keeps the shifted copy, that register is saved too. The tests compare registers, flags and the number of x64 instructions with the individual translation for 32 and 64 bits.

The [thread-scaling.c](../probes/thread-scaling.c) probe distributes four independent sequences, with 4,194,304 iterations each, among one, two or four workers. The native control uses Clang with pthreads and the PE uses MinGW with CreateThread. Both verify `0x2e29249a`. Black's time includes JIT compilation and guest startup inside the VM. The control measures from thread creation to their completion. Use the comparison between Black binaries to estimate the change in the translator, and the variation within each series to study the distribution across cores.

```sh
tools/check-thread-scaling --samples 21 --baseline "$previous" --black "$current"
tools/build-probe shift-logic
for mode in --compare --compare-pages --compare-stores
do
    "$current" "$mode" target/shift-logic.exe
done
```

The M3 Pro produced these medians in milliseconds with two warmups and 21 pairs per configuration. The order of the binaries was alternated and the order of the groups was varied. The last column compares each pair before computing the median.

| Workers | Black 03ec1ac | Black 3fe87fe | Native ARM64 | Time change in Black |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 65.246 | 31.516 | 26.002 | −51.66% |
| 2 | 65.246 | 31.608 | 13.610 | −51.61% |
| 4 | 65.208 | 31.598 | 6.995 | −51.52% |

The VM still alternates the guest threads on a single host thread. The native control scaled 3.72 times with four workers. The deterministic comparisons stop when a thread is created, so the serial `shift-logic` variant was also used. In it, 184,549,434 instructions and the result matched in the three modes of eight repetitions. The improvement corresponds to this bit pattern. Performance against DroidDeck and frames per second were not measured.

In 101 short pairs, the median time change was +1.87% in `scalar-pointer`, +1.27% in `frame` and −1.29% in `threads`. When the order of the binaries was reversed over 61 pairs, the previous one was 0.58% faster in `scalar-pointer`. With the loop constants of [scalar-pointer.S](../probes/scalar-pointer.S) multiplied by twenty and 31 pairs, the change of the new binary was +0.06% in the normal variant, +0.60% in LONG and −0.10% in FILTER. The difference observed in the short run did not hold with the same magnitude when the load was enlarged.

The emitter was extended with 16 and 64-bit ENTER and LEAVE, including the 32 nesting levels and validation of stack accesses. [FEX's dispatcher](https://github.com/FEX-Emu/FEX/blob/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/FEXCore/Source/Interface/Core/OpcodeDispatcher.cpp) and its test cases were consulted. The [console](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/kernelbase/console.c) and [GDI region](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/win32u/region.c) implementations use a private buffer and bands of disjoint rectangles, respectively. An interactive host console, attaching to other processes and region transforms other than identity are still pending.

549 x64 programs, 356 FEX vectors, 235 Wine path cases, 864 default Rust tests and 982 lab ones passed. Four and six tests that need local data were run separately. The APK signature and the AArch64 architecture of its three libraries and of the console executable were verified. The package tests were limited to building and inspection on the Mac.

## Multicore execution and x64 compatibility in 638ea18

The [scheduler](../src/vm/threads/parallel.rs) can run ahead complete cycles of all runnable threads at the end of a turn. Between two and eight threads take part, up to the CPU limit reported by the system. The [ARM64 executor](../src/vm/threads/parallel.rs) checks the instructions and current bytes of each block before starting it. Each worker uses its own copy of the registers, including the flags and rounding control. The workers access the same memory for reading and an independent table without exit links. The main thread waits for them to finish before changing memory, maps or JIT code.

Single-block loops with a conditional branch at the start are supported. The list includes integer arithmetic, logical operations, reads and a selection of SIMD. A loop's counter only serves to estimate how much work to assign. The return address, exceptions, remaining budget and each worker's instruction count are verified. If any check fails, the whole batch is discarded. The scheduler continues in turns from the same state as before the attempt. Writes, Windows calls, timed waits and traces use this cooperative path.

### Reproduction

On an ARM64 Mac with four or more cores, with the reference binary built on the same machine, run from the repository root

```sh
tools/mac-build
tools/check-thread-scaling --require-parallel --samples 21 --baseline "$BASELINE"
tools/check-fex-lanes --fex ../DroidDeck-Proton/FEX --mmx --strict --min-passed 96
tools/build-probe --parallel thread-read mmx-packed mmx-convert crt-streams crt-position nls nls-number
BLACK_PARALLEL=0 target/mac/release/black target/thread-read.exe
target/mac/release/black target/thread-read.exe
```

With `tools/check-staged --thread-scaling "$BASELINE"` the measurement is done after the other tests. The verifier alternates the order of the binaries and shuffles the number of workers. It checks the return value, the active thread at the end, the exit address, instructions, blocks and system calls against the same executable with `BLACK_PARALLEL=0`. The [thread-read](../probes/thread-read.c) probe runs two different loops over a shared table and checks `0x268000016345678`. The [thread-scaling](../probes/thread-scaling.c) probe distributes 16,777,216 iterations and checks `0x2e29249a`.

The CPU column divides the sum of the workers' CPU time by the wall-clock time of the accepted batches, including thread creation. A ratio greater than one demonstrates overlap. VM time includes code generation and also the serial stretches. The ARM64 control with pthreads has a different scope and allows studying the machine's scaling.

M3 Pro Mac, 21 pairs per configuration after two warmup rounds. Black reference built with tree `3a28a14e` of the previous verifier. The medians in ms and the relative paired change are computed separately.

| Workers | Previous Black (ms) | Current Black (ms) | Time change per pair | CPU / batch wall clock | ARM64 control (ms) |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 31.541 | 31.523 | −0.05% | No batch | 26.674 |
| 2 | 31.600 | 16.425 | −48.01% | 1.991 | 13.329 |
| 4 | 31.570 | 8.814 | −72.11% | 3.970 | 6.995 |

In the shared read probe, 51 pairs gave 18.740 ms versus 10.638 ms and a median change of −42.84%. All 51 new runs were faster. Exits to the dispatcher went from 1,044 to 30.

The controls with 51 pairs gave 0.00% in `frame`, −1.18% in `scalar-pointer`, −0.05% in `shift-logic` and +1.05% in `threads`. With the order reversed over 101 pairs, the previous one was 0.80% faster in `threads`. Alternating the scheduler in the same binary over 201 pairs, the medians were 826 µs serial and 824 µs with automatic detection. This last test runs six thread switches and no batch. The median change of −0.81% fell within the median absolute deviation of 3.20 percentage points.

The isolated validation completed 556 PE programs, 452 FEX cases, 235 Wine path and environment cases, 198 tool tests and the D3D11 and D3D12 presentation and input tests on Mac. The normal and lab configurations passed 905 and 1,023 Rust tests respectively. Another four and six tests that require local files or measurements were run separately and passed. The configurations share tests. The captures kept the previous coverage, including the limit of 19 of 63 DXIL in experimental mode.

### Functions and instructions

- Black translates 76 additional MMX integer operations and four conversions from float pairs to integers. [mmx-packed](../probes/mmx-packed.S) checks permutes, accumulation and operations between registers. [mmx-convert](../probes/mmx-convert.S) checks the result and MXCSR control. The verifier generates PE programs from 96 local [FEX](https://github.com/FEX-Emu/FEX/tree/490bb02f6e6b7b50f17049e5bb254bd5a6a2b779/unittests/ASM) cases and compares 342 64-bit words. It includes the sweep of 256 PSHUFW selectors. MOVNTQ, MASKMOVQ and 3DNow! are still pending.
- The 42 additional CRT file entry points take [Proton Wine's msvcrt/file.c](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/msvcrt/file.c) as reference. [crt-streams](../probes/crt-streams.c) checks how Win32 handles, descriptors and streams share position. [crt-position](../probes/crt-position.c) covers positioning, character pushback, secure read and resizing. Import is limited to Black's synchronous files, with one stream per descriptor. ANSI text and binary mode are supported. Pushback keeps up to 8,192 bytes per stream.
- 18 Win32 entry points were added to compare text, enumerate locales and format dates, times, numbers and currency based on [Proton Wine's kernelbase/locale.c](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/kernelbase/locale.c). The [nls](../probes/nls.c) and [nls-number](../probes/nls-number.c) probes cover callbacks into the guest, formatting parameters, sizes and errors. en-US, en and the invariant locale are supported, with CP1252 for ANSI. Rounding operates directly on the digits.

These references provide behavior and validation data. The process runs Black's ARM64 generator and native functions. The measurements correspond to test programs on the Mac. The APK and the ARM64 tests for Android were built without using the tablet.

## Stack operations, atomics and contracts in f6da1af

The [updated inventory](inventory/README.md) keeps the correspondence with FEX's tables, Wine's declarations and Proton's components. The CPU reference was FEX 490bb02f in `OpcodeDispatcher.cpp`, including the stack operations, flags and arithmetic with LOCK. The contract table comes from the proton-wine revision pinned in the inventory. Black emits ARM64 instructions and keeps its own Win32 targets.

On the M3 Pro Mac, the previous version stopped at the `pop qword ptr [rsp]` instruction of [carry-stack](../probes/carry-stack.S). The new one reached the expected return `0x43525931`. The `stack-loop` variant makes a million calls and checks the sum `0x746a5a2920`. The same PEs were measured with the previous verified binary from `staged150` and the new one from `staged152`. The figure is the `elapsed_us` counter that Black returns on each run. Five warmups and 51 pairs per PE were done.

| PE | Previous (µs) | Current (µs) | Median change per pair | Median absolute deviation (percentage points) |
| --- | ---: | ---: | ---: | ---: |
| stack-loop | 3,492 | 3,484 | −0.26% | 0.55 |
| frame | 401 | 398 | −2.51% | 5.11 |
| threads | 928 | 938 | +1.38% | 5.41 |

All three differences are smaller than their dispersion. In the fixed thread workload, the ratios between CPU time and wall-clock time were 1.989 with two workers and 3.953 with four. The time changes versus the previous binary were +0.50% and +0.16% respectively. Neither FPS nor simultaneous contention on the same memory word was measured.

To reproduce, `BASE` and `NEW` point to the Black Mac binaries being compared. The five FEX groups and the 235 Wine cases are also checked when generating the inventory. The DXIL trials of `tools/check-staged --dxil-probes` need `DXC`, `SPIRV_VAL` and, for reconvergence, `SPIRV_VAL_MAXIMAL` with absolute paths if they are not found in the environment.

```sh
tools/build-probe --parallel stack-loop frame threads carry-stack
tools/compare-probes --baseline "$BASE" --current "$NEW" --paired --samples 51 --warmup 5 target/stack-loop.exe target/frame.exe target/threads.exe
BLACK_MEASURE_LOCKED=1 cargo test --locked --offline --lib repeated_qword_updates_with_carry -- --nocapture
```

Over a million iterations per operation with aligned memory and a single writer, the median of seven warm rounds was 3.379 ms with LOCK ADD, 3.459 with ADC, 3.458 with SBB, 3.312 with NEG and 3.240 with NOT. The new operations were validated with a 128-bit oracle and forced retries after losing the exclusive reservation in ADC and SBB.

## CPU, Windows and graphics rounds

The [inventory of this cut](inventory/README.md) compares the same FEX, Wine and Proton sets with `f6da1af`. The work was done on the M3 Pro Mac with test x64 PE executables in Black. No software was installed on the tablet. The following times measure the execution of specific probes and routines. A game's frame rate is still unmeasured.

### Instructions and processor state

The SHLD and SHRD dispatch follows the reference of `FEXCore/Source/Interface/Core/OpcodeDispatcher.cpp`. The emitter uses ARM64's EXTR for constant 32 and 64-bit shifts. The 16-bit ones use a rotated pair of 32 bits. For counts above 16 the x86 result is undefined. The bit-by-bit test checks the adopted convention and only compares the defined flags. The `--shifts` series includes FEX's cases on CF at the width limit and OF in SHRD.

The virtual profile shares cache sizes and topology with Win32. The core identification comes from each thread's virtual affinity. With experimental AVX, the 832 bytes of standard XSAVE cover x87, SSE and YMM. The compact format and initial state tracking are still pending. RDRAND takes data from the system source and reports failure with CF at zero. RDSEED stays outside the advertised capabilities.

In x87, extended significands are kept and fixed-point computations are used for transcendentals. For `tan(1)` Black's significand ends in `2dc5` and that of FEX's D9_F2 case in `2dc6`. An independent check with 80 digits gave `2dc5` as the nearest representable value. The error of the transcendental functions over the full domain remains to be checked. The initial 3DNow! reciprocals are computed with division, with possible differences from the historical hardware. F16C conversion exceptions still have partial coverage in MXCSR.

In a first measurement with 31 alternated pairs after four warmups, `x87.exe` went from 19,800 to 15,945 µs with the same result and translated instructions in all pairs. A short FPREM path was added for equal normal exponents. In the YMM VCVTPS2PH conversion with round-down, correcting the FCVTN results through an ordered comparison instead of changing FPCR at every step lowered the median from 22.56 to 0.96 ms per million conversions. That comparison uses the first implementation of this round as control, since the previous cut rejected the instruction. 12,288 directed conversions were checked and the `vector-convert` program returned `0x56454354`.

### Writes and exceptions

A stale code read was reproduced using two virtual views with the same underlying bytes. The active block returned 1 after the immediate was modified to 42 through the second view. It now ends before executing the modified instruction and translates it again. The test checks both write separation configurations and two ways of declaring the code executable.

The contention trial uses private registers, stacks and JIT code for each thread and a common aligned word. Black's ARM64 code runs LOCK ADC, SBB, NEG and NOT with widths of 8, 16, 32 and 64 bits. 196,624 operations and their flags were checked against a serial reference, plus another 32 with forced collision. An independent instrumented pass counted 2,981,847 retries in 16,777,232 operations with four threads. These numbers correspond to the previous cut's emitter put to the test in this round. The results do not certify general TSO or enable simultaneous writers in the scheduler.

The `vectored` probe registered two x64 handlers, edited RIP, RAX, XMM0 and flags, and retried a division with the divisor modified. The delivery was checked against `dlls/ntdll/exception.c` and `dlls/ntdll/unix/signal_x86_64.c` of the pinned Wine revision. Entering a handler does not imply full SEH support. Privileged instructions are reported to the guest without performing host I/O operations.

### Services and presentation

- Export forwarding to local DLLs and services by name or ordinal was resolved, with cycle detection. The tests of the 150 new aliases executed 66 operations in 17 modules. Each test only vouches for the operation exercised. The `api-contracts` PE resolved XInput through its contract and rejected a nonexistent function.
- The `timer-apc` PE verified delivery of timer callbacks in alertable waits with two threads. The median observed in the debug build was 10.335 ms including the scheduled wait.
- DirectInput8 shares the gamepad state with XInput and HID. The x64 callback test enumerated two injected gamepads and checked acquisition and reading. Disconnection and formats are also tested. Buffered input, effects and other devices are missing.
- WASAPI loopback mixes Black's streams in the format of the virtual output device. In an in-memory test receiver, 2,048 stereo frames were checked through WASAPI and another 2,048 through WinMM. The output routine with 480-frame packets went from 276 ns reference to 277 ns with capture disabled and 2.08 µs with capture active. The `audio-loopback` control probe checks the interface or the absence of the device. The data variant requires the local test receiver. The microphone is not accessed.
- The PS 6.6 that queries dimensions and reads an integer texture and the two VSs with direct descriptor access gave the 4,096 expected pixels in each capture through our own geometry. One VS was reduced from 1,535 to 1,410 SPIR-V words by reusing validations, without demonstrating a translation speedup. The local median translation times of the VSs were 17.28 and 22.29 µs. Limitations with non-uniform indices, views and remote presentation persist.

### Times compared with the previous cut

51 pairs of runs were alternated after five warmups with the optimized builds of `f6da1af` and `a09b01f`. The PE binaries were identical on both sides. The result and the number of dispatches were maintained. The two times are independent medians. The change is the median of the percentage change within each pair and the dispersion is its median absolute deviation, in percentage points.

| Program | Previous in µs | Current in µs | Change per pair | Dispersion | Pairs with lower time |
| --- | ---: | ---: | ---: | ---: | ---: |
| `x87` | 19,995 | 16,184 | −19.59% | 0.81 | 51 of 51 |
| `stack-loop` | 3,493 | 3,495 | +0.03% | 0.60 | 25 of 51 |
| `frame` | 394 | 396 | −0.98% | 5.12 | 29 of 51 |
| `threads` | 865 | 865 | 0.00% | 4.63 | 25 of 51 |

Only `x87` shows a consistent improvement. The parallelism probe kept the serial result, with ratios of CPU time over real time of 1.989 with two workers and 3.961 with four. The time change versus the previous cut was +0.37% and −0.25% respectively.

### Repeating the local checks

`BASE` designates the optimized binary of the previous revision and `NEW` that of this round. The tests of the services, precision and invalidation are included in the normal suite. The timed trials are run separately.

```sh
tools/build-probe --parallel double-shift x87 x87-math vector-convert xsave vectored api-contracts timer-apc audio-loopback raw12-uint raw12-vertex stack-loop frame threads
tools/check-fex-lanes --shifts --strict --min-passed 20 --black "$NEW"
tools/compare-probes --baseline "$BASE" --current "$NEW" --paired --samples 51 --warmup 5 target/{stack-loop,frame,threads,x87}.exe
BLACK_MEASURE_CONTENDED=1 cargo test --locked --offline --lib contended_exclusive_store_retries -- --nocapture
cargo test --locked --offline --lib -- --ignored --test-threads 1 --nocapture f16c_conversion_benchmark pfadd_chain_benchmark state_cost
```

## Validating the inventory on ARM64

The `b4344b0` cut was verified on an M3 Pro Mac. The Black process runs test x64 PEs with its own translator. Wine, Proton, FEX, Steam and any game were not started. The Android cross-compilation was checked on the Mac. Output on a physical device is still pending.

```sh
tools/mac-build
tools/build-probe --parallel
tools/mac-probes --reuse-pe
tools/check-paths --reuse-mac
tools/check-fex-lanes --fex ../DroidDeck-Proton/FEX --black target/mac/release/black --x87-f64 --strict --min-passed 131
tools/check-fex-lanes --fex ../DroidDeck-Proton/FEX --black target/mac/release/black --differences --strict
```

The last command returns 1 while there are discrepancies. The [inventory](inventory/README.md) generator requires the 90 historical cases to have been run again and the eight discrepant results to correspond to the expected names. The 82 matches are already in the positive series. The `--x87-f64` profile checks 290 output values defined by FEX's reduced precision tests. It keeps Black's own configuration and requires bit equality. The other ten groups and Wine's path and environment tests are reproduced with `tools/inventory`.

The 580 probes of the main set passed and, separately, the paths program and the child processes one. The Rust sets share tests. 1,167 passed in the normal build and 1,285 in the lab one, plus 11 and 13 optional ones, respectively. The optional ones require unpublished local data. The run with image also verified the Direct3D 11 and 12 presentation tests on the Mac.

| Path | Reproducible case | Result and limit |
| --- | --- | --- |
| CPU | `segments` and `cargo test --locked --offline --lib vm::fetch` | Per-thread FS and GS bases, selectors and execution faults with the first inaccessible address. Exception 0xC0000005 contains operation 8 and preserves RIP. Data accesses remain. |
| Strings | `cargo test --locked --offline --lib stos32` | STOS with 67h, DF and REP, 32-bit limits, permissions and self-modification. The repeat path processes one element per step. |
| Memory | `nt-memory`, `heap-stress`, `iocp-race` | 4,200 nonexistent ntdll names, 13 memory operations, five threads in the heap test and four in the IOCP one. The limit of active workers per port is missing. |
| Processes | `tools/check-paths --reuse-mac` | The child PE and its parent return control in the test setup. Overall result `0x50454348`. Opening is restricted to local PE programs. |
| Audio | `xaudio`, `dsound`, `mf` | PCM mixing, resampling, callbacks, 3D positions and sample references. In WAV the first sample is retained during nine additional reads. The last release must return zero for both track selections. |
| Video | `dshow`, `mf` | Frame seeking in 24 and 32-bit BI_RGB AVI. The paused graph needs continuous playback and codecs. |
| Graphics | `vkguest`, `wgl`, `ddraw`, `d3d9` | Vulkan supports 36 functions of version 1.0 and the version query. Three memory copies were checked. WGL requires CGL on Mac. Direct3D 9 rasterizes pre-transformed triangles on the CPU, without presentation of the swap chain. |

The Win64 memory references come from [the ntdll functions](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/ntdll/string.c) and [Wine's tests](https://github.com/The412Banner/proton-wine/blob/23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8/dlls/ntdll/tests/rtl.c). For instructions conditioned on processor features, [XBEGIN](https://www.felixcloutier.com/x86/xbegin), [UMWAIT](https://www.felixcloutier.com/x86/umwait) and [RDPMC](https://www.felixcloutier.com/x86/rdpmc) were checked. The difference between dispatching the exception to a handler and executing the operation is preserved.

### Pressure on the translation cache

```sh
tools/build-probe jitset-pressure
BLACK_PROFILE=1 target/mac/release/black target/jitset-pressure.exe
target/mac/release/black --compare target/jitset-pressure.exe
```

The test walks 65,568 small blocks three times. It must return `0x30060` after 590,121 x64 instructions, with no imports. The result is checked and up to 70,000 compilations are allowed. Before, the increase from 12 to 64 MiB of generated code left the limit of 65,536 entries untouched. Black also allows up to 131,072 entries when it observes 64 repeated addresses in a window of 128 samples. One in every 16 addresses is taken by hash. The initial limit is kept for small programs.

In two builds that isolated this change, nine pairs with alternated order after one warmup one gave these results. Both runs produced the same result. The profile counters were obtained separately.

| Measure | Previous limit | Adaptive limit |
| --- | ---: | ---: |
| Compiled blocks | 196,708 | 66,642 |
| Evicted blocks | 131,172 | 1,072 |
| Recompilations | 131,137 | 1,071 |
| Median execution time | 691.633 ms | 248.394 ms |
| Median peak resident memory | 42,909,696 B | 42,893,312 B |

The median of the per-pair changes was −65.48% and the median absolute deviation was 1.37 points. With 6,144 blocks and three passes, 15 pairs gave −1.01% with a deviation of 2.08 points. In both small cases there were 6,147 compilations, zero evictions and a median peak of 14,073,856 bytes. These times measure the VM during that synthetic load. They do not estimate FPS.

### Control of frequent paths

51 pairs of runs were alternated after five warmups of each probe. To repeat the comparison, set the two optimized Mac binaries in `BASE` and `CURRENT`.

```sh
tools/compare-probes --baseline "$BASE" --current "$CURRENT" --paired --samples 51 --warmup 5 \
  target/stack-loop.exe target/frame.exe target/threads.exe target/x87.exe target/semaphores.exe
```

| Probe | `a09b01f` in µs | `b4344b0` in µs | Median per pair | Median absolute deviation in points |
| --- | ---: | ---: | ---: | ---: |
| stack-loop | 3,575 | 3,555 | −0.10% | 0.77 |
| frame | 440 | 436 | −1.13% | 2.92 |
| threads | 923 | 911 | +2.10% | 6.16 |
| x87 | 16,325 | 16,175 | −0.69% | 0.80 |
| semaphores | 9,402 | 8,524 | −9.30% | 1.36 |

The first integration of inheritance between processes increased the time of the semaphore test by 2.92% over 101 pairs. The fix reuses up to 64 local anonymous objects without external references, excluding shared or named objects. The time dropped in 50 of the 51 final pairs with result `0x9000` and 147,466 dispatches. The other four changes fell within the measured dispersion. The parallel work tests equivalent to the serial reference gave ratios between CPU time and real time of 1.977 and 3.843 with two and four workers.

## Executable views and Win64 compatibility in 4478dce

On December 14, 2026 on the M3 Pro Mac, tree `b09f46a4434283584a1c2d78c043fb334d8891a3` passed 1,190 core tests, 1,308 lab ones, 248 tool ones and 583 PE programs, including 90 negative cases. The 11 and 13 optional tests passed separately. The sets overlap. 235 path and environment vectors, 1,989 FEX x64 programs and the graphics, presentation and Android cross-compilation checks also passed. No devices were used and no games were started.

The first alias trial failed when writing through the main image and when removing a view that already had a link. The translator protects shared pages in its private table and checks executable views before entering the code. The full suite also detected that synchronizing after publishing a link discarded it when releasing an aligned reservation. The fix keeps the link until the bytes are reused.

```sh
cargo test --offline --locked --lib -- alias_tests recycling_aligned_allocations_invalidates_executable_padding
tools/mac-probes map-name token-info user-input mf gdibits
```

The five probes check respectively the view paths, the virtual identity, the text and accessibility options, Microsoft ADPCM in WAV and the conversion of bitmaps to an 8-bit palette. The instrumented capture recorded 50 additional resolutions without losing any from the previous version.

With the protocol of 51 pairs and five warmups from the previous section, the median changes versus `b4344b0` were −0.66% in stack-loop, +2.52% in frame, +1.85% in threads, +0.59% in x87 and +4.57% in semaphores. The first four fell within their dispersion. In semaphores all 51 runs took longer, with medians of 8,786 and 9,183 µs and 147,466 dispatches in both versions. It is kept as a regression case to measure the dispatch of synchronization objects.

## Keyboard and synchronization in 4e94159

On December 14, 2026, tree `d65a9f29e4aa4977a40fc14efc4adbef578ff4c3` passed 1,206 core tests and 1,324 lab ones. The 11 and 13 optional ones passed separately. 248 tool tests and 587 PE programs with 90 negative cases passed. The 235 path and environment vectors, 1,989 x64 ASM, graphics and presentation on Mac and Android cross-compilation were also verified. The two inventory captures were identical and added 84 resolutions without losses versus `4478dce`.

```sh
tools/mac-probes kbd-layout kbd-reg dead-keys keyboard-event
x86_64-w64-mingw32-gcc -O2 -fno-tree-vectorize -fno-builtin -nostdlib -Wall -Wextra -Werror \
  -DKEY_POLL_BENCH -Wl,--entry,entry,--no-insert-timestamp probes/keyboard-event.c \
  -luser32 -lkernel32 -o target/key-poll.exe
tools/compare-probes --baseline "$BASE" --current "$CURRENT" --paired --samples 51 --warmup 5 \
  target/stack-loop.exe target/frame.exe target/threads.exe target/x87.exe target/semaphores.exe target/key-poll.exe
```

Keyboard layout and key composition are tested per thread for US and US International. SendInput manages the guest's virtual keyboard. Other layouts, AltGr and integration with physical keyboards are still pending.

| Probe | `4478dce` in µs | `4e94159` in µs | Median per pair | Median absolute deviation in points |
| --- | ---: | ---: | ---: | ---: |
| stack-loop | 3,537 | 3,569 | +0.17% | 1.23 |
| frame | 428 | 421 | −1.64% | 3.93 |
| threads | 1,031 | 1,044 | +2.12% | 6.30 |
| x87 | 16,961 | 17,140 | +1.56% | 1.54 |
| semaphores | 9,138 | 2,965 | −67.57% | 0.53 |
| key-poll | 13,159 | 1,219 | −90.71% | 0.15 |

The specialized dispatch for object creation and closing keeps the permission checks. Semaphores kept the 147,466 dispatches and took less time in all 51 pairs. Key-poll checks 65,536 queries with no keys pressed. The previous version returned a fixed zero and the current one queries the state. The normal probe checks the transitions between threads. A second x87 trial with 101 pairs confirmed a 1.77% regression with a dispersion of 1.09 points. The cause is still open. These are times of synthetic VM loads.

## Vector instructions and x87 stack in 6226e44

On December 14, 2026, tree `4b6c2bc15737edd832c289067f752ed227d16254` was checked on the M3 Pro Mac. 1,216 core tests, 1,334 lab ones, the 11 and 13 optional ones separately, 261 tool ones and 587 PE programs passed. The 235 path and environment tests, shaders and presentation on Mac and the cross-compilation of console and APK for Android ARM64 were also verified. No device was used.

The new series add 193 x64 programs with 1,573 64-bit values. Each register result of the source is preserved. Validation checks the program's result without imposing FEX's internal cache policy. The last three commands reproduce known differences and return 1. The inventory requires the expected names and diagnostic results.

```sh
tools/check-fex-lanes --bugs --strict --min-passed 69
tools/check-fex-lanes --precision --strict --min-passed 37
tools/check-fex-lanes --isa --strict --min-passed 87
tools/check-fex-lanes --differences --strict
tools/check-fex-lanes --bugs-diff --strict
tools/check-fex-lanes --precision-diff --strict
```

The reference build rejected seven cases of the ISA series. The new one supports SCAS with 32-bit addresses, reserved NOPs, CLDEMOTE as a cache hint, VNNI INT8 and INT16, IFMA and SHA512. The last family requires the host's sha3 extension. These changes do not enable their CPUID flags. The 80-bit FLD and FSTP paths transfer ten bytes after checking the access. The full or empty stack case keeps the exception handling. All stack positions were checked with four tag patterns and masked and unmasked exceptions.

With 51 pairs and five warmups in each test, the median x87 change versus `4e94159` was −3.87% with a median absolute deviation of 1.44 points. The medians went from 17,043 to 16,373 µs and 47 pairs favored the new version. In another isolated comparison on the same code, before and after emitting the transfers, the median per pair was −2.26% and the dispersion 0.76 points. Versus `4e94159`, the other probes fell within their dispersion, with −0.74% in stack-loop, +0.70% in frame, −1.84% in threads, +0.46% in semaphores and +0.25% in key-poll.

## x64 returns and page boundary tests in 4aa866f

Tree `43cdc80964e2f7dd593f8b0b34bb8e0de3e713e6` passed isolated validation on the M3 Pro Mac on December 14, 2026. 1,220 core tests and 1,338 lab ones, the 11 and 13 optional ones of each configuration, 291 tool ones, 587 PE programs and 235 Wine cases were checked. Direct3D 11 and 12 presentation between processes, the seven DXIL tests and the build of the console and the Android ARM64 lab APK also passed. The ELF dependencies were inspected. The APK was not installed and no games were run.

IRETQ validates the five stack positions before restoring IP, SP and flags. It is limited to Win64 user selectors with the same privilege level. CPUID publishes ABM after checking 16, 32 and 64-bit LZCNT and POPCNT with their flags. The new prefetch hints are accepted without forcing memory traffic.

```sh
tools/check-fex-lanes --isa --strict --min-passed 91
tools/check-fex-lanes --root --strict --min-passed 22
tools/check-fex-lanes --more --strict --min-passed 12
tools/check-fex-lanes --flags --strict --min-passed 2
tools/check-fex-lanes --widths --strict --min-passed 14
tools/check-fex-lanes --smoke --strict --min-passed 18
tools/check-fex-lanes --smoke-bugs --strict --min-passed 11
tools/check-fex-lanes --isa-diff --strict
tools/check-fex-lanes --widths-diff --strict
```

The first five series add 54 new results. The 14 width matrices exercise 1,562 pairs of accesses on both sides of an uncommitted page. They check FEX's RAX marker and detect excessive accesses. They do not measure arithmetic precision or detect every access that is too short. The two series without RegData only check that the final marker is reached. The last two commands deliberately return 1. For SLDT, Black writes zero into RBX and the reference keeps 0x41424344 in the upper half. The DDD matrix uses Geode's PFRCPV and PFRSQRTV and stops with 0xc000001d.

The check of FEX programs in three processes took 25.79 s versus 58.69 s in the previous cut, with a different build load. The full validation took 249.32 s. In 51 alternated pairs with five warmups versus `6226e44`, the median changes fell within the median absolute deviation for stack-loop (−0.17%), frame (+1.18%), threads (+1.90%), x87 (−0.14%) and semaphores (+1.23%). In key-poll −6.02% and −4.54% were measured in two series. The keyboard path did not change in this cut. No performance change in games is attributed to these measurements.

## Shared memory, gamepads and waits in 191bc86

The check of tree `7fec118f33317ca8b41c481f97e400eb5d341221` finished in 341.70 s on December 14, 2026. 1,236 core tests and 1,354 lab ones, the 11 and 13 optional ones of each configuration, 291 tool tests, 593 PEs, 235 Wine cases, 21 D3D11 shaders, 45 D3D12 pairs, seven DXIL tests and both presentations between processes passed. The rebuilt set of 684 PE files produced an inventory identical to the control one. The Android build and the ELF inspection were done on Mac, with no installation or physical execution.

Six new PEs without CRT were run on the M3 Pro Mac. The DirectInput8 test activates the class through COM, checks the same IUnknown from the ANSI and Unicode interfaces, and verifies that two objects are initialized independently. The fence test uses two Windows threads that alternate, one command queue and later signals for one fence and for ANY and ALL sets without an event. It does not measure rendering latency or implement a future wait between two GPU queues.

File-less sections share pages of Black's memory. The views keep independent permissions and the storage is reclaimed when the last handle is closed and the last view is unmapped. The test runs code through one view after modifying it through another. When validating Proton's behavior, a fixed reservation above 64 TiB of guest space and the response of DXGIGetDebugInterface1 with an unreadable GUID were also checked. It was repeated with BLACK_LOG=1 to check the diagnostic.

```sh
tools/build-probe dinput-com fence-wait fixed-high dxgi-debug map-pages iocp-apc
target/mac/release/black target/{dinput-com,fence-wait,fixed-high,dxgi-debug,map-pages,iocp-apc}.exe
BLACK_LOG=1 target/mac/release/black target/dxgi-debug.exe
for pe in dinput-com fixed-high dxgi-debug map-pages; do
    target/mac/release/black --compare-stores "target/$pe.exe"
done
x86_64-w64-mingw32-gcc -O2 -fno-tree-vectorize -nostdlib -Wall -Wextra -Werror \
    -Wl,--entry,entry,--no-insert-timestamp -DIOCP_BENCH probes/iocp-race.c -lkernel32 -o target/iocp-throughput.exe
```

The IOCP Rust test distinguishes the associated port from another with the same reused number. The x64 probe verifies the order of the calls. After delivering user and timer APCs, the alertable wait returns FALSE and publishes WAIT_IO_COMPLETION, even if the guest function yielded its turn and wrote another error. The limits of the cooperative scheduler were kept. The limit of active workers per port is still pending.

The median of the per-pair changes was checked with five warmups and 51 alternated pairs versus `4aa866f`. The loop of 10,000 packets checks the result 0x2fadcf8. When the association of each thread with a port was added, the time rose 2.03% in the initial test. The dispatch of PostQueuedCompletionStatus was added to the import paths that keep the translator's links and check the last-error destination. The time dropped 21.92% in an intermediate build. In the final isolated tree, the median VM times were 4,765 and 3,684 µs. The median per pair was −24.35% with a median absolute deviation of 3.49 points and all 51 pairs favored the new version. The other six probes stayed within their dispersion. The measurement does not include game frame times.

## Process identity, cancelled threads and desktop on ARM64

Revision `0d540ca` was tested on M3 Pro on December 14, 2026. The identity probe checks AMD64 in the initial environment and in both variants of GetSystemInfo. The `check-paths` child receives an alias on the command line. The module name, the PEB and the CRT pointers must still identify the real PE. The mapping probe copies the program image and queries the protection of its entry point without executing it. A data view stays as MEM_MAPPED.

```sh
tools/mac-build
tools/mac-probes registry map-pages breakpoints break-unhandled sync-killed user32-bounds
tools/check-paths --reuse-mac
cargo test --locked --offline --lib -- amd64_ child_argv_alias mapped_pe_bytes cache_reuses_only_decoded killed_ partially_live shared_release fullscreen_cursor clip_cursor_preserves offscreen_edges us_scan_table
```

With the previous binary, `sync-killed` returned 3. It now returns `0x57414b45`. After terminating a blocked or suspended secondary thread, the release of its stack, the availability of the exit code and that the remaining threads keep their TLS slots and their waits are checked. The scheduler distinguishes the contention of the readers and writers of an SRW. The heap test keeps one block per group and refills all the holes without committing more memory. The first thread's built-in stack and the private resources created by DLLs have a different life cycle.

`user32-bounds` returns `0x55334244`. The window keeps the client area at all four edges and the cursor position can be confined to a line or a point. An inverted rectangle fails without changing the previous confinement. The last scan code of the US table is also verified. The tested desktop has a single virtual monitor.

The `breakpoints` probe handles 1,024 exceptions and returns `0x494e5433` without adding one trace per exception. Without a handler, the `0x80000003` diagnostic is required. The cache test exercises two blocks on both sides of an absent or inaccessible page with and without translator links. The inventory records 13 additional equivalences, several of them verified on already existing paths.

In the isolated build, 1,250 engine tests and 1,368 lab ones passed. 11 and 13 optional tests respectively were run separately. The 597 PE probes, the 235 path and environment cases, the seven DXIL tests, the D3D11 and D3D12 presentation and the 292 tool tests gave the expected result. The inventory kept the 2,236 FEX register matches and added 56 resolutions per program without losses.

51 pairs per probe with five warmups were alternated versus `191bc86` using `tools/compare-probes --paired --samples 51 --warmup 5`. The medians per pair in the nine tests were between −1.07% and +0.97%, within their dispersion. In synchronization the change was −0.51% with a median absolute deviation of 1.57 points. In threads it was +0.97% with 5.15 points and in heap −0.05% with 3.15 points. The dispatch counts were maintained. The 21-sample test confirmed parallel work with two and four workers. These measurements do not allow inferring FPS.

The DroidDeck Black lab APK and the ARM64 executable were generated from the same tree. The APK signature, the standalone package and the architecture and direct dependencies of the ELFs were checked through `tools/check-android-runtime`. The revision was not installed and neither Steam nor a game was started.

## Virtual memory, input and presentation life cycle on ARM64

Revision `c43f261` was tested on the M3 Pro Mac on December 14, 2026. `guest-map` checks four walks over 512 high memory reservations, gaps, a file view and the PE image. It compares VirtualQuery with VirtualQueryEx and returns `0x4d415036`. Black queries the owner and the next base with two range lookups in the ordered tree of reservations. It keeps the checks of active windows.

```sh
tools/mac-build
tools/mac-probes guest-map pool-exit cursor-warp
tools/inventory --check-reviews
x86_64-w64-mingw32-gcc -std=c11 -Os -Wall -Wextra -Werror -nostdlib -fno-stack-protector \
    -Wl,--entry,entry,--no-insert-timestamp -DCURSOR_WARP_BENCH -o target/cursor-bench.exe probes/cursor-warp.c -luser32 -lkernel32
BLACK_MAX_BLOCKS=1000000 tools/compare-probes --baseline "$BASELINE" --current target/mac/release/black \
    --paired --samples 51 --warmup 5 target/guest-map.exe target/cursor-bench.exe
for sanitizer in address,undefined thread; do
    c++ -std=c++20 -O1 -g -Wall -Wextra -Werror -fsanitize="$sanitizer" probes/screen-frames.cpp -o target/screen-frames
    target/screen-frames
done
```

With `BASELINE` pointing to the ARM64 engine of `0d540ca`, the median execution of `guest-map` dropped from 5,460 to 1,734 µs. All 51 pairs favored the new version. The median per pair was −68.59% with a median absolute deviation of 0.96 points. The 10,437 dispatches and the result were maintained. In cursor movement the change was −0.71% with a dispersion of 1.43 points. These times measure the probes' code.

`pool-exit` ends with three threads, five switches and return value `0x54580002`. Before, it was left with no runnable thread. The exit state of the last user thread is kept, active callback returns are waited for and idle workers are retired. `cursor-warp` returns `0x43575250`. It checks WM_MOUSEMOVE between threads, capture and synthetic relative and absolute movements. Selection of windows with holes in their region was also verified. The probe does not include buttons or WM_INPUT.

The loader differentiates the import of local Vulkan from the explicit system identifier even if it is loaded later. Querying XInput from DllMain was checked with the gamepad absent and after its simulated connection. The synchronization tests verified a single wait signal per address and the publication of 8,192 aligned pointer pairs between two physical threads with translated ARM64 blocks and a negative control. Verifying general memory ordering and concurrent guest writers is still pending.

The native display test uses the production code of `android/frame_session.h` with local sockets, 64 reconnections and simulated graphics objects. It includes out-of-order completions and the unbinding of sessions with pending notifications. It passed with both groups of sanitizers. Physical execution is documented separately in [Legion](legion.md).

1,270 engine tests, 1,388 lab ones, 296 tool ones and 600 PE probes with 91 expected negatives passed. 11 and 13 optional tests, 235 path and environment cases, the seven DXIL tests and the two presentation paths also passed separately. Two generations of the inventory produced the same ZIP. Eleven verified Proton equivalences and 51 resolutions per program were added without losses. The scaling test measured a CPU/real time ratio of 1.926 with two workers and 3.387 with four.

On Apple M3 Pro ARM64, `tools/measure-threads --runs 15 target/release/black` gave VM wall medians of 288.63 / 156.43 / 83.07 / 56.19 ms with 1 / 2 / 4 / 8 workers and total process CPU of 291.67 / 306.61 / 316.21 / 358.61 ms. All four configurations returned `0xbd3fcc14`. With four threads 3.47× was reached against the target of 3.5×. The simulated mixer took the wall time to 290.93 ms (+0.80%). In 151 pairs versus `feebac9`, the exit through PAUSE went from 19.43 to 10.69 ns and GetCurrentThreadId from 26.62 to 21.59 ns per call. With other builds active, 51 iterations gave 894.32 and 114.76 ms with one and four workers. Competition for CPU distorts that ratio. `BLACK_PARALLEL=0` keeps serial execution. These are synthetic probes with no frame measurement.
