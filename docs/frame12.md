# Recording and replaying a Direct3D 12 frame

`tools/frame12` records one frame of a D3D12 program and replays it without the program: without Steam, without loading and without the game. It serves to test a change in Black on the same frame in seconds and with the same reference image.

## Recording level

The D3D12 API calls are recorded from the x64 guest code. `frame12.dll` is loaded when the device is created and replaces the entries of the COM tables that Black hands to the program. `repeat.exe`, also x64, creates the same objects and makes the same calls from the same threads.

Why there and not at another level:

- The replay goes through Black's whole D3D12 layer: imported calls, fast paths, global lock, descriptors, barriers, submissions and GPU. A Vulkan capture would skip that layer, which is where a good part of the CPU time is.
- Recording inside Black would freeze its internal representation, and that is exactly what changes between two versions that one wants to compare. The API does not change, so a recording works with any build.
- No hot path is touched. Without `BLACK_FRAME12`, the only new thing is a name comparison on the general path of imported calls.

## Use on the Mac

```sh
tools/frame12 build                                        # frame12.dll and repeat.exe
tools/frame12 record .local/frame12/test target/present12.exe --at 60
tools/frame12 image .local/frame12/test                  # image.png with the original image
tools/frame12 repeat .local/frame12/test exact=2 loops=60 flights=2
tools/frame12 check target/*12.exe --at all                # records and replays several programs
```

`BLACK=PATH` chooses the binary. To compare two versions, the same recording is replayed with each one, alternating them.

Replay options:

| Option | Initial value | Effect |
|---|---|---|
| `exact=N` | 2 | Initial replays that restore memory and compare the image pixel by pixel |
| `loops=N` | 60 | Measured replays |
| `flights=N` | 1 | Frames in flight, from 1 to 3 |
| `serial=1` | 0 | A single thread makes all the calls in the recorded order |
| `addresses=0` | 1 | Does not try to give the buffers their original address |

The exit code is 0 if the image matches, 1 if it differs, 2 if something is missing to start, 3 if creating an object fails, 4 if a call fails and 5 if there was nothing to compare. If the image differs, the replayed one stays in `again.bin` and is viewed with `tools/frame12 image DIR --again`.

## What the times mean

`repeat: median_ms` gives the median per frame:

- `wall`: from when the threads start until their calls finish.
- `busy`: sum of all threads without the waits between them. **It includes the time stalled on the global lock**, so it is not CPU time. To separate them, add `BLACK_PERF=1` or the same diagnostic variables as with the game.
- `wait`: sum of the waits for another thread or for a fence.
- `execute` and `present`: the part of `busy` inside `ExecuteCommandLists` and presentation.
- `gpu`: between two timestamps that surround the frame. It includes the gaps between submissions and, with several frames in flight, whatever overlaps with the previous one.
- `rewind`: returning the textures to their initial state. It is work of the tool, not of the frame.
- `whole`: the complete cycle with `rewind` and, if `flights=1`, the wait for the GPU.

`frame_ms` is the average duration of the cycle. `repeat: thread N` splits `busy` and `wait` of the last frame by thread.

The Mac checks that the replay is faithful. The times that count are the tablet's.

## Checking the image

The pixel-by-pixel comparison is only valid on the GPU where it was recorded. Two GPUs do not rasterize the same way and the replay reflects it. With `threads12`, four threads and 640×360:

| Images compared | Different pixels |
|---|---|
| Replay and recording, on the same GPU (Mac or emulator) | 0 |
| The program on the emulator and on the Mac | 18,995 |
| Recorded on the emulator and replayed on the Mac, against the program on the Mac | 411 |

The 411 come from a texture that the frame inherits from the previous one and that was recorded on the other GPU.

## Limits

- The game's own work is not there between two calls. The threads reach the global lock sooner and contend more than during gameplay. `frame_ms` does not predict the game's FPS: it serves to compare two versions of Black.
- Each method is called from a single site in the replayer. A change that depends on the number of call sites, such as the fast path table, looks better than in the game.
- A fence query that the game was polling becomes a wait.
- The descriptor writes made since the first list used by the frame began are also replayed.
- The contents of MSAA textures are not saved. In memory shared by several textures, only the last one activated keeps its contents.
- Tiled resources, stream output, `WriteToSubresource` and the layout barriers of `ID3D12GraphicsCommandList7` are not recorded.
- If a buffer does not recover its address and the frame stores addresses in memory, the replayer warns about it.

The lines `resources without contents`, `lists without their start` and `calls not recorded` say how much a recording is missing. In a complete one they are zero.

## Files

A recording is a directory. It contains game data, so it goes in `.local/` and never into Git.

| File | Contents |
|---|---|
| `frame.bin` | Descriptors, objects, content index and, at the end, the header. Without a header, the recording did not finish |
| `events.bin` | The calls in order, with their thread |
| `data.bin` | Memory and textures at the start of the frame, what the program writes during the frame and the final image |
| `blobs.bin` | Shaders and root signatures |
| `report.bin` | Recorder messages |

`frame12/format.h` defines the structures.

A recording has three steps. When it is triggered, the descriptors are saved and the lists start being recorded. Two presents later the GPU is drained and memory is copied. On the following present the image is copied and it is closed. The second step stops the game for as long as it takes to write all its GPU memory.

It is triggered with `BLACK_FRAME12_AT=N` on present N, or by creating the file `go` inside the directory. `BLACK_FRAME12_AT=all` records programs without a window from the beginning: each read of a READBACK buffer is kept as a check.

## Recording a frame of a game on the tablet

Whoever has the turn on the device does it. Example with the world of Ghost of Tsushima:

1. Start from a branch that includes this tool and launch the game as usual, with one more variable:

   ```sh
   BLACK_TEST_FRAME12=ghost-mundo tools/steam-test "$SERIAL" 2215430 GhostOfTsushima.exe
   ```

   The variable is added to those the test already uses. `BLACK_TEST_SECONDS` has to cover loading, reaching the world and a few more minutes: `steam-test` closes the game when it elapses, and without that variable it is 40 s. The game runs with the COM tables replaced, so that run is no good for measuring FPS. The `ghost-mundo` folder is emptied on launch.

2. Load the save, wait for the world to be still and check it with a screenshot.

3. From another terminal, without closing the game:

   ```sh
   tools/frame12 go "$SERIAL" ghost-mundo
   ```

   It ends with `frame12: complete, with its image`. The game stops while it copies its memory and then continues. The tablet needs as much free space as the GPU memory the game uses.

4. Bring it over and check it on the Mac:

   ```sh
   tools/frame12 pull "$SERIAL" ghost-mundo
   tools/frame12 image .local/frame12/ghost-mundo
   tools/frame12 repeat .local/frame12/ghost-mundo exact=1 loops=0
   tools/frame12 image .local/frame12/ghost-mundo --again
   ```

   `pull` goes in 1 GB parts. If it gets cut off, repeat the command and it continues where it left off.

   `image.png` has to be the scene of the screenshot from step 2. `again.png` has to show the same to the naked eye, even if the replay reports `image differs` because the GPU is different. The Mac may not support some of the game's formats. The strict check is the one in step 5.

5. Close the game and replay on the tablet:

   ```sh
   tools/frame12 tablet "$SERIAL" .local/frame12/ghost-mundo exact=2 loops=60 flights=1
   ```

   The first time it copies the recording to `/data/local/tmp/black-frame12/`. Later times only copy the binary. `--cli PATH` uses another build from `tools/android-build` and the `BLACK_*` variables of the environment are passed to the test. It requires the same turn as any physical test.

6. Delete the copy in the game's folder with `tools/frame12 drop "$SERIAL" ghost-mundo`, and the test's copy, when no longer used, with `tools/frame12 tablet "$SERIAL" .local/frame12/ghost-mundo --forget`.

The replay process is not the game's process: `cpuset=` says which cores it can run on. Always compare replays with replays.

## Verified

On December 22, 2026, on an M3 Pro Mac and on the Android emulator:

- Drawing, presentation, textures and `threads12` (three helper threads, constant and descriptor rings, two frames in flight): 0 different pixels, also after 60 replays. A deliberately damaged texture gives 10,741.
- A recording from the Mac replays on Android with no different pixels in `present12`. `threads12`, recorded on Android with `go`, replays there without differences.
- Size: 5.4 GB and 3,110 objects are recorded in about 9 s and loaded in 3 s, with the same image and each buffer at its address. Also with 40 GB of addresses freed beforehand.
- vkd3d-proton tests in `all` mode: of 207 that leave something to compare, 201 match. Two measure time, two run out of memory because that mode does not free resources and two stress tests exceed the 5 s GPU wait. The result of the 596 does not change when the library is loaded.
- Repository probes in `all` mode: 256 match. Five differ because their result changes on each run: two time queries and three `ssbo12`. Two use tiles.
- Turned off: 654.2 million instructions in `threads12`, against 655.7 without the tool (median of 16 pairs).

`pull`, `go` and `drop` were tested with a local substitute for the tablet channel. A recording on the tablet is still missing.
