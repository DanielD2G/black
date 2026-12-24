# BLACK_* switches

All are read from the environment at startup. Unless stated otherwise, `0` turns off, `1` turns on and any other value leaves the default. `tools/tests/test_switches.py` checks that this list matches the code, and that the switches of the first four sections reach the tablet through `tools/black_bench.py` or `tools/steam-test`. Whoever adds or removes one must update this table.

## CPU and Windows API

| Switch | Default | Purpose |
|---|---|---|
| `BLACK_PROCESSORS` | the device's | Processors the game sees. With 5, Hades II uses less CPU. It stays the same until measured in other games. |
| `BLACK_PARALLEL` | 1 | Game threads in parallel. `0` takes turns among them on a single one. |
| `BLACK_AFFINITY` | auto | Distributes the threads according to core speed. `off` or `0` leaves it to the system. |
| `BLACK_TIER2` | 64 | Executions before optimizing a region. `0` disables tier 2, `eager` always optimizes. |
| `BLACK_N2_PARALLEL` | 1 | Optimized code keeps running between calls to Windows. |
| `BLACK_N2_FLAGS` | 1 | Omits on each exit the flags nobody reads. Needs `BLACK_N2_PARALLEL`. |
| `BLACK_N2_LOOPS` | 1 | Converts scalar loops in batches. |
| `BLACK_TSO` | per the threads | x64 memory ordering. `0` never, `1` always, `full` with full barriers, for diagnostics. |
| `BLACK_TSO_ALIGNED` | 1 | Assumes scalar accesses are aligned. `0` keeps the barrier on all of them. |
| `BLACK_RELAY` | 0 | Relocates the translated code when it stops growing. `always` does not wait, for finding errors. |
| `BLACK_AOT` | 1 | Saves and reuses tier 2 code between launches. |
| `BLACK_SHARED_BLOCKS` | 1 | Threads share the output of the tier 1 compiler. |
| `BLACK_FLAT` | 1 | Game memory at its same address, if it is free. |
| `BLACK_CODE_REGION` | 1 | Groups the generated code in large regions. |
| `BLACK_CODE_HUGE` | 0 | 2 MB pages for those regions. Not yet measured. |
| `BLACK_WORLD_FIFO` | 1 | The global lock serves in order of arrival. |
| `BLACK_WORLD_SPIN` | 1 | The next in the lock queue waits awake for a moment. |
| `BLACK_NATIVE_CRT` | 1 | Own C functions instead of the translated ones. |
| `BLACK_FAST_CV` | 1 | Condition variables without the global lock. |
| `BLACK_FAST_WAITS` | 1 | Event and object waits without the global lock. |
| `BLACK_FAST_OBJECTS` | 1 | Creating events and semaphores without the global lock. |
| `BLACK_FAST_ADDRESS` | 1 | WaitOnAddress without the global lock. |
| `BLACK_FAST_ALIGNED` | 1 | `_aligned_malloc` family without the global lock. |
| `BLACK_FAST_LARGE_BLOCKS` | 1 | Heap blocks of up to 32 KB through the fast path. `0` limits it to 16 KB. |
| `BLACK_FAST_MATH` | 1 | C math functions through the fast path. |
| `BLACK_FAST_STRSTR` | 1 | `strstr` through the fast path. |
| `BLACK_FAST_SETJMP` | 1 | `setjmp` through the fast path. |
| `BLACK_FAST_PARSE` | 1 | `strtod` and family through the fast path. |
| `BLACK_FAST_STDIO` | 1 | Reading with `FILE` without the global lock. |
| `BLACK_FAST_SHARED_FILES` | 1 | Shared open files without the global lock. |
| `BLACK_FAST_REGISTRY` | 1 | Registry queries without the global lock. |
| `BLACK_FAST_CURSOR` | 1 | Cursor without the global lock. |
| `BLACK_FAST_GLANCES` | 1 | Window, gamepad and network queries without the global lock while the answer is valid. |
| `BLACK_FAST_BACKTRACE` | 1 | Stack capture without the global lock. |
| `BLACK_FAST_SITES` | 1 | Mixes more bits in the imported call cache, so that they collide less. |
| `BLACK_FAST_SITE_PAIRS` | 1 | Two entries per position in that cache. |
| `BLACK_AUDIO_DIRECT` | 1 | Audio delivery without the global lock. |

## Direct3D 11

| Switch | Default | Purpose |
|---|---|---|
| `BLACK_DEPTH_PRIME11` | 1 | Draws the depth of a pass first. `0` never, `1` if worthwhile, `2` whenever it is exact, `3` only the shaders of 2. |
| `BLACK_DEPTH_FIRST11` | 1 | Uses a separate pipeline for that depth. |
| `BLACK_DEPTH_SEED11` | 1 | The second pass of a scene starts with the depth of the first. `0` never, `1` with many draws, `2` whenever it is exact, `3` half of the time, for measuring. |
| `BLACK_RECORD_THREAD11` | 1 | Records passes with many draws on another thread. `0` never, `2` all. |
| `BLACK_SERIAL_FRAMES11` | 0 | `1` leaves a single frame in flight. |
| `BLACK_UNROLL11` | 0 | Asks the driver to unroll the shortest loops. |
| `BLACK_UNIFORM_CHECK` | gpu | Who bounds the constant buffers: `gpu`, `shader` or `both`. `gpu` also changes out-of-range D3D12 reads, see `BLACK_BOUNDED12`. |

## Direct3D 12

| Switch | Default | Purpose |
|---|---|---|
| `BLACK_DEFER_GPU` | 1 | Records the next frame while the GPU draws this one. |
| `BLACK_MERGE_SUBMITS` | 1 | Joins consecutive submissions. |
| `BLACK_MERGE_BARRIERS` | 1 | Joins consecutive barriers. |
| `BLACK_NARROW_BARRIERS12` | 0 | Compute-to-compute only barriers where that is enough. |
| `BLACK_FREE_ORDER` | 1 | Orders shader accesses only where the program asks for a barrier. |
| `BLACK_DIRECTORY12` | 1 | Answers fence, view and description queries without the global lock. |
| `BLACK_FAST_COPY_DESCRIPTORS` | 1 | Descriptor copies without the global lock. |
| `BLACK_FAST_CLEAR_DEPTH` | 1 | ClearDepthStencilView without the global lock. |
| `BLACK_DIRECT_PRESENT12` | 1 | Present without the global lock. |
| `BLACK_QUEUE12` | 1 | A dedicated thread does the queue's work. |
| `BLACK_FEED12` | 1 | Submits part of what was recorded before the GPU runs out of work. |
| `BLACK_AHEAD12` | 1 | The free queue gets ahead on what the program is recording. |
| `BLACK_ASYNC12` | 1 | Compute queues can get ahead of the graphics one. |
| `BLACK_PACE12` | 2 | Unfinished submissions that make graphics wait if there is a compute queue. `0` does not wait. |
| `BLACK_CONVERT12` | 2:16 | `HILOS:ÓRDENES`: threads that convert closed lists and minimum list size. |
| `BLACK_HELD12` | the maximum | Submissions a frame can have prepared. `1` leaves the processor waiting. |
| `BLACK_ARRIVE12` | 1 | A dedicated thread signals the fence events when the GPU arrives. |
| `BLACK_PROMPT12` | 1 | Each event waits only for the submission that brings its value. |
| `BLACK_PSO_JOBS12` | 1 | Creates pipelines without holding the global lock. |
| `BLACK_SETS12` | 1 | Keeps descriptor sets between submissions. |
| `BLACK_KEEP_SETS12` | 1 | Does not forget them all when a view or a buffer is destroyed. |
| `BLACK_POOL_SETS12` | 1 | Reuses the sets when their pool is recycled. |
| `BLACK_ONE_HEAP_SET12` | 1 | A single set for the descriptor heap. |
| `BLACK_FLAT_MAP12` | 1 | A single read per descriptor chosen in the shader. `0` goes back to two. |
| `BLACK_DIRECT_SAMPLERS12` | 1 | Samplers go direct, without an intermediate table. |
| `BLACK_DIRECT_IMAGES12` | automatic | The same for images if the device has room. `1` forces it and `0` prevents it. |
| `BLACK_SHARE12` | 1 | Identical descriptors in the heap share an element. |
| `BLACK_KNOWN12` | 1 | Remembers what was already checked of a table between commands. |
| `BLACK_UPLOAD_STAMP12` | 1 | Copies an upload again only if it could have changed. |
| `BLACK_NO_RESIDENT` | 0 | `1` disables resident descriptors. On the tablet it is requested with `BLACK_TEST_NO_RESIDENT=1`. |
| `BLACK_BOUNDED12` | 1 | The GPU bounds buffer views instead of the shader. With `BLACK_UNIFORM_CHECK=gpu`, `0` adds the bounds to the shader but does not remove the GPU's. |
| `BLACK_INDEX_LIMIT12` | 1 | Bounds the index of a structured buffer once. `0` checks each field. |
| `BLACK_WORD_RUNS12` | 1 | Reads neighboring words of a buffer together. |
| `BLACK_SHARED_STRAIGHT12` | 1 | Accesses the shared memory of a group without jumps. |
| `BLACK_WAVE_CONSTANT12` | 1 | Fixes the wave size in the shader if the device has only one. |
| `BLACK_WAVE_REQUIRED12` | 0 | Also requests that size from the driver, for comparison. |
| `BLACK_LONE_GROUPS12` | 1 | Removes the barriers of groups that fit in one wave. |
| `BLACK_PLACED_UPLOADS` | 1 | Places upload buffers in game memory, without a copy. |
| `BLACK_TIGHT_UPLOADS` | 1 | Copies only the used ranges of upload buffers. |
| `BLACK_FORMAT_LIST12` | 1 | Declares each image's formats so that Adreno compresses it. |
| `BLACK_ANY_VIEWS12` | 1 | A pipeline's viewports are chosen at draw time. |
| `BLACK_LOOSE_STRIDES12` | 1 | The same with the vertex stride. On the Mac, 0. |
| `BLACK_DRAWN12` | 0 | Draws through a second image without storage usage. Loses blocks on Adreno. |
| `BLACK_UNTILED12` | always | Vertex count up to which a pass is drawn without tiles. `0` leaves it to the driver. |
| `BLACK_EXCHANGE12` | 1 | Presents the last image without copying it, if the copy was exact. |
| `BLACK_KEEP_DEPTH12` | 1 | Does not store depth that a pass only reads. |
| `BLACK_KEEP_COLORS12` | 1 | Does not store color that a pass does not touch either. |
| `BLACK_JOIN_PASSES12` | 1 | Joins consecutive passes on the same targets. |
| `BLACK_GATHER_PASSES12` | 1 | Reorders a closed list to be able to join more passes. |
| `BLACK_DROP_COLOR12` | 1 | Does not store color that will be cleared before being read. |
| `BLACK_TILE_READ12` | 0 | Brings forward the read of a just-drawn target. |
| `BLACK_TILE_COPY12` | 0 | Brings buffer copies forward, outside the pass. |
| `BLACK_TILE_RESOLVE12` | 0 | Resolves the samples inside the pass when the image allows it. |
| `BLACK_TILE_DEPTH12` | 0 | Also discards and clears the formats that combine depth and stencil. |
| `BLACK_TILE_SCOPE12` | 0 | Does not store depth that is cleared entirely after a copy. |
| `BLACK_KEEP_PIPELINES` | 1024 | Compiled pipelines that are kept. Of the rest, the compact SPIR-V remains. |
| `BLACK_LIVE_PIPELINES` | 1024,240 | `CANTIDAD,LOTES`: past that count, pipelines that have gone that number of batches unused are released. For testing. |
| `BLACK_PIPELINE_THREADS` | 2 | Threads that compile pipelines, from 0 to 2. |
| `BLACK_PIPELINE_LIBRARY` | 1 | Pipelines in parts, for first use. |
| `BLACK_PIPELINE_PRELOAD` | 0 | Compiles at startup the pipelines of the previous run. |
| `BLACK_EXPERIMENTAL_D3D12` | 0 | Allows creating a feature level 12_0 device. |
| `BLACK_VULKAN_LEGACY` | 0 | Uses VkRenderPass instead of dynamic rendering. |

`BLACK_TILE_READ12`, `COPY12`, `DEPTH12` and `SCOPE12` were measured together in Hades II with no improvement (see [legion.md](legion.md)). Together with `BLACK_TILE_RESOLVE12`, for which no measurement is recorded, they are the candidates for removal.

## Presentation, measurement and diagnostics

| Switch | Default | Purpose |
|---|---|---|
| `BLACK_DISPLAY_MODE` | 1920x1080@60 | Display mode the game sees. |
| `BLACK_RENDER_SCALE` | 1 | Reduces that mode. Only on request: measurements are at native resolution. |
| `BLACK_UPSCALE` | no upscaling | `surface`, `bilinear`, `cubic`, `fsr1` or `fsr1-fused`. |
| `BLACK_OUTPUT_SIZE` | the game's | Final size when upscaling. |
| `BLACK_SHARPNESS` | 0.5 | FSR 1 sharpness, from 0 to 1. |
| `BLACK_TARGET_FPS` | no target | Frames per second requested from the display. |
| `BLACK_PACING` | 1 | `0` presents each frame as soon as it is ready. |
| `BLACK_FRAME_SLOTS` | 5 | Presentation images, from 3 to 5. |
| `BLACK_FRAME_USAGE` | 1 | Asks Android for compressed images. |
| `BLACK_STEAM_WINDOW` | 1 | Steam session window. |
| `BLACK_PERF` | 0 | CPU sampler, see [prof.md](prof.md). Turns on `BLACK_LOAD_STATS`. |
| `BLACK_PERF_HZ` | 997 | Sampler frequency. |
| `BLACK_PERF_MS` | the sampler's | Duration of each window. |
| `BLACK_LOAD_STATS` | 0 | Windows of frames, dispatches and waits. |
| `BLACK_LOAD_DETAIL` | 0 | Adds block samples and call counts. Slows down tier 2. |
| `BLACK_LOAD_THREADS` | 1 | Splits the CPU time of those windows by thread. |
| `BLACK_WORLD_SITES` | 0 | Who takes the global lock during gameplay. |
| `BLACK_WORLD_FRAMES` | 0 | Global lock usage in each frame. |
| `BLACK_GPU_STATS` | 0 | GPU time per pass. |
| `BLACK_GPU_FRAGMENTS` | 0 | Fragments per pass. It can cost time. |
| `BLACK_GPU_EXAM` | 0 | Takes turns removing parts of a D3D11 pass to know what it costs. The image comes out wrong. |
| `BLACK_D3D12_STATS` | 0 | D3D12 times per frame. |
| `BLACK_IMAGE_STATS` | off | One line for each D3D12 image. Any value turns it on. |
| `BLACK_TIMELINE12` | 0 | Who submits, waits and presents. A number greater than 1 shows the frames that take that many milliseconds. |
| `BLACK_TRIAL12` | off | `MS:MÁSCARA,…` or `@FILE`: alternates improvements during gameplay to compare them. |
| `BLACK_SKIP12` | off | Takes turns skipping the draws of some PSOs, to know what they cost. The image comes out wrong. |
| `BLACK_CHECK_IMAGES12` | 0 | Checks the short list of images. `1` stops on a failure and `2` only counts. |
| `BLACK_PIPELINE_STATS` | 0 | Pipeline creation times. |
| `BLACK_PRESENT_STATS` | 0 | Presentation latency and graphics calls. |
| `BLACK_TIER2_STATS` | 0 | Tier 2 summary. |
| `BLACK_TIER2_TRANSITIONS` | 0 | Causes of tier changes. |
| `BLACK_AOT_PROGRESS` | 0 | Precompilation progress. |
| `BLACK_HEAP_TRACE` | off | One line for each D3D12 heap. Any value turns it on. |
| `BLACK_PROFILE` | 0 | Block and instruction counters. |
| `BLACK_PROFILE_PDATA` | 1 | Saves the function table during the `BLACK_PROFILE` report. |
| `BLACK_JIT_MAP` | no file | File with the generated code, for profilers. |
| `BLACK_LOG` | off | Call trace. `recent` keeps only the latest ones. On the tablet, `BLACK_TEST_TRACE=1`. |
| `BLACK_GUEST_DEBUG` | off | Game, gamepad and exception messages. Any value turns it on. |
| `BLACK_STRICT_IMPORTS` | 0 | Stops at the first missing function. |
| `BLACK_SURVEY` | 0 | Names what is unsupported and continues, including Steam events of a different size. Steamroid enables it. On the tablet, `BLACK_TEST_SURVEY=1`. |
| `BLACK_SHADER_BATCH` | 0 | Collects rejected shaders in `BLACK_SHADER_FAILURE_DIR`. On the tablet, `BLACK_TEST_SHADER_BATCH=1`. |
| `BLACK_SHADER_FAILURE_DIR` | no folder | Destination of those shaders. |
| `BLACK_CS_ONLY` | 0 | Limits that collection to compute. On the tablet, `BLACK_TEST_CS_ONLY=1`. |
| `BLACK_CS_MASK12` | no filter | Limits that collection to certain DXIL capabilities, in hexadecimal. On the tablet, `BLACK_TEST_CS_MASK12`. |
| `BLACK_SHADER_DUMP_DIR` | no folder | Saves the SPIR-V of each PSO. On the tablet, `BLACK_SHADER_DUMP12=1`. |
| `BLACK_SHADER_DUMP_ONLY` | all | First eight digits of the PSOs that are saved. |
| `BLACK_IMAGE_DUMP_DIR` | no folder | Copies the targets before a chosen PSO. On the tablet, `BLACK_IMAGE_DUMP12=1`. |
| `BLACK_FRAME_DIR` | no folder | Frame captures. On the tablet, `BLACK_TEST_FRAMES=1`. |

## Environment prepared by the tools

They are not chosen by hand. `tools/steam-test`, `tools/android-test` or the application set them.

| Switch | Default | Purpose |
|---|---|---|
| `BLACK_GAME_ROOT` | no game | Game folder. Goes together with the next one. |
| `BLACK_GAME_EXE` | no game | Executable relative to that folder. |
| `BLACK_GAME_ARGS` | empty | Game arguments. |
| `BLACK_PROGRAM_DATA` | no folder | The game's ProgramData. |
| `BLACK_USER_FILES` | no folder | The prefix's `steamuser` folder, with the DroidDeck saves. They are read into memory. With `BLACK_SAVE_DIR` they are also written, and if it does not exist Black creates it. |
| `BLACK_SAVE_DIR` | no folder | Journal and backups of a game's saves, see [saves.md](saves.md). Without it nothing is saved to disk. On the tablet, `BLACK_TEST_SAVES=1` or `shared`. |
| `BLACK_SAVE_SHARED` | 1 | `0` uses a copy of its own instead of the prefix's saves. |
| `BLACK_CRT_DIR` | no folder | Microsoft C libraries. |
| `BLACK_STEAM_GAPS` | `0` | With `1`, a missing Steam function or interface answers zero and is recorded in the log, instead of closing the game. |
| `BLACK_STEAM_ROOT` | no Steam | Steam installation. |
| `BLACK_STEAM_PID` | no Steam | Steam process. |
| `BLACK_SHADER_CACHE` | the system's | Shader cache folder. Empty disables it. |
| `BLACK_AOT_DIR` | next to the shader one | Folder of the tier 2 code. |
| `BLACK_PERF_DIR` | the current one | Folder of `black.perf`. |
| `BLACK_LOCAL_GPU` | 1 | `0` sends graphics to another process or leaves them offscreen. |
| `BLACK_OFFSCREEN` | 0 | Draws without a window. |
| `BLACK_PRESENT_FD` | no connection | Connection with the Android window. |
| `BLACK_PRESENT_UID` | no connection | User that owns that window. |
| `BLACK_IOSURFACE` | no connection | The same on the Mac. |
| `BLACK_MAX_BLOCKS` | no limit with tier 2 | Blocks before stopping execution. |
| `BLACK_NET` | 0 | Allows networking. |
| `BLACK_EXPERIMENTAL_AVX` | 0 | Advertises AVX. `tools/steam-test` always turns it on. |

## Lab and Mac only

| Switch | Default | Purpose |
|---|---|---|
| `BLACK_LAB_DIR` | no folder | Sends graphics to the lab receiver. |
| `BLACK_LAB_CAPTURE` | no folder | Full captures. |
| `BLACK_LAB_BUFFERED11` | 0 | Three images in the D3D11 receiver. |
| `BLACK_LAB_COOPERATIVE12` | 0 | Cooperative D3D12 receiver. |
| `BLACK_LAB_PAD` | 0 | Test gamepad. |
| `BLACK_LAB_PROFILE11` | 0 | D3D11 receiver times. |
| `BLACK_LAB_SINGLE_DISPATCH` | off | One dispatch per message. Any value turns it on. |
| `BLACK_LAB_SINGLE_QUERY` | off | One query per message. Any value turns it on. |
| `BLACK_GPU_OPS` | empty | `list` names each operation of `BLACK_GPU_STATS`. |
| `BLACK_GPU_SPANS` | 0 | When each pass of one frame out of every N runs. Needs `BLACK_GPU_STATS`. |
| `BLACK_SHADER_SWAP_DIR` | no folder | Replacement shaders that `BLACK_TRIAL12` chooses. |
| `BLACK_DUMP11` | no folder | Writes a D3D11 frame when a `go` file appears there. |
| `BLACK_FRAME12` | no folder | Records a D3D12 frame, see [frame12.md](frame12.md). |
| `BLACK_FRAME12_AT` | with `go` | Frame at which recording starts, or `all`. |
| `BLACK_FRAME12_OUT` | no folder | Destination of the image when replaying a frame. |
| `BLACK_STORE_RESUME` | 1 | Writing to a watched page does not abandon the translated code. |
| `BLACK_VULKAN_PROFILE` | no limit | `adreno840` trims the Mac down to what that GPU offers. |
| `BLACK_VULKAN_SOFTWARE` | 0 | Accepts a software Vulkan. |
| `BLACK_DXIL` | dxil-spirv | `black` uses the project's own DXIL translator. |
| `BLACK_EXPERIMENTAL_SM66` | 0 | Advertises Shader Model 6.6 in the test profiles. |
| `BLACK_TRACE` | off | Traces each instruction. Any value turns it on. |
| `BLACK_STOP_IMPORT_PREFIX` | no stop | Stops before a function with that prefix. |
| `BLACK_STOP_IMPORT_ARG1` | no filter | Also requires that text as the first argument. |

## Rust build and tests

| Switch | Purpose |
|---|---|
| `BLACK_MOLTENVK_DIR`, `BLACK_VULKAN_HEADERS`, `BLACK_TESS_DIR`, `BLACK_FIXED_COMPUTE_DIR`, `BLACK_VULKAN_SHIM` | Paths that `build.rs` reads. |
| `BLACK_DXBC_BUILD`, `BLACK_DXIL_BUILD` | Translator fingerprints, set by `build.rs` to invalidate the cache. |
| `BLACK_AOT_CASES`, `BLACK_DIFF_CASES`, `BLACK_DIFF_SEED`, `BLACK_FUZZ_PROGRAMS`, `BLACK_FUZZ_SEED` | Size and seed of the random tests. |
| `BLACK_TEST_FAILURES` | Child process of the failing-sets test. |
| `BLACK_REAL_CASE`, `BLACK_REAL_LIMIT`, `BLACK_REAL_SEED`, `BLACK_REAL_RETRY_SEED` | Differential test with real code. |
| `BLACK_BENCH_FILE`, `BLACK_BENCH_PE`, `BLACK_MEASURE_CONTENDED`, `BLACK_MEASURE_FAR`, `BLACK_MEASURE_LOCKED` | Measurements. |
| `BLACK_COVERAGE`, `BLACK_COVERAGE_AT`, `BLACK_CPU_INVENTORY`, `BLACK_CONTRACT_INVENTORY` | Instruction and function inventories. |
| `BLACK_REPLAY_DIR`, `BLACK_REPLAY_PSO`, `BLACK_SIGNED_PE`, `BLACK_TIMESTAMP_PE` | Inputs for manual tests. |
| `BLACK_TEST_FATAL_PROBE`, `BLACK_TEST_PRIOR_HANDLERS` | Mark the child process of a test. |

## Removed

The tools accepted them, but nobody reads them anymore: `BLACK_FRAME_TIMES`, `BLACK_N2_ROUTE`, `BLACK_ROUTE_STATS` and `BLACK_THREAD_POLICY`. `BLACK_SPLIT_ACQUIRE` only appears in the history.
