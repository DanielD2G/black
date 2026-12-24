# Profiler

`BLACK_PERF=1` enables a CPU sampler inside Black. `tools/prof` launches it, summarizes it and compares runs. With the switch off, nothing new runs on any path.

## Usage

```sh
tools/prof record --label lua -- target/lua/luaS.exe      # Mac: runs and summarizes
tools/prof record --label hades --gpu --legion "$SERIAL" hades --display --seconds 170
tools/prof report                                          # last run
tools/prof report .local/cycles/20261217-213748-xxxx.log  # log with "perf saved"
tools/prof diff RUN_A RUN_B                                # delta and noise verdict
tools/prof focus RUN 'dispatch_locked'                     # callers and callees
```

`--legion` passes the rest of the arguments to `tools/legion-cycle` and respects its lock. For the `pass.sh` run with a controller, it is enough to add `BLACK_PERF=1` to the environment and then run `tools/prof report` on the cycle's log. `steam-test` compresses `black.perf` on the tablet, brings it to `.local/perf/` and writes `perf saved PATH` in the log.

`--after S` and `--before S` limit sampling to an interval in seconds from startup. `--min-draws N` discards frame windows with fewer draws per frame, for example menus. `--gpu` adds `BLACK_GPU_STATS=1 BLACK_PRESENT_STATS=1`. `--hz N` changes the requested frequency (997 by default).

## Output

Each run lives in `.local/prof/<id>/`:

- `summary.md` is the summary in text. It is the first thing worth reading. The tables indicate their units, and each cut ends with `TRUNCATED: n ... omitted`.
- `summary.json` contains the same data with the `black-prof/1` schema.
- `stacks.folded` holds the folded stacks for speedscope, inferno or flamegraph.pl.
- `trace.json` is a Chrome trace that opens in ui.perfetto.dev. It carries CPU per second, the breakdown per thread and the frame windows.
- `black.perf` and `run.log` are the raw inputs.

The summary separates startup, frames and GPU from CPU per function:

- **Startup**: `ready_ms` and `elapsed_ms`.
- **Frames**: FPS with a 95% confidence interval across windows, and percentiles of the presentation interval. Per frame, the ms of CPU, recording, execution, publication and translation.
- **GPU**: median per pass.
- **CPU**: shown in two ways. *Owner* attributes each sample to the first Black frame going up the stack, so driver or libc time stays within the subsystem that asked for it. *Leaf layer* says where the instruction was running.
- **Threads**: CPU per thread, with its guest thread.
- **Functions**: the game's are listed by the function's `module+rva`, according to `.pdata`, with the hottest block and the part in tier 2. The host's are symbolized with `llvm-symbolizer` on the local binary, which is recognized by its size (`--binary` to force it).

`diff` compares FPS, percentiles, ms per frame, GPU, share per layer and functions. It marks `noise` when the change falls within the 95% interval. For FPS the variance across windows is used, and for the shares, the binomial error of the samples.

## Operation and cost

`ITIMER_PROF` counts the CPU of the whole process and delivers each expiry to the thread that consumed it. Waiting threads are never interrupted.

The handler reads the interrupted registers. If the PC is translated code, it queries the block record of `native/faults` without locks and stores the guest address of the block. In translated code it does not walk the stack, because x29 and x30 are guest registers. In native code it walks the x29 chain within the bounds of the thread's stack: on macOS pthread provides them, and on Android, the `/proc/self/maps` table that the writer publishes. Then it takes a slot in an MPMC ring of 8192 entries. If the ring is full, it discards the sample and counts it.

A writer thread aggregates per second, interns the stacks and symbolizes the native addresses with `dladdr`. The guest addresses are named by the VM thread at each frame window and at the end.

On the Mac, so that the block record covers all of tier 1 as on Android, Black records all the blocks while the sampler is active. `BLACK_PERF=1` also enables `BLACK_LOAD_STATS=1` to have frame windows.

The file itself measures the cost of the profiler: the `C` line carries the handler's cycles and the writer's CPU. `summary.md` shows it under `profiler cost`. Lua bench run serially:

| | per sample (handler) | writer | total | samples per CPU second |
|---|---|---|---|---|
| Mac M3 Pro | 0.45 µs | 34 ms | 0.54% | 219 |
| Android (emulator) | 1.06 µs | 3.8 ms | 0.14% | 252 |

On the Mac, six interleaved pairs measured with `/usr/bin/time -l` gave +0.4% instructions, and cycles and time stayed within the noise. The figure does not include signal delivery by the kernel, of a few µs per sample.

## Limits

- There are only CPU samples. Time waiting on the GPU, vsync or locks appears in the frame and GPU sections, not in functions.
- The actual rate depends on the kernel tick: about 250 samples per CPU second on Android and 180–260 on macOS. Each sample is worth a fraction of the CPU measured in its window, so the ms are proportional and not fixed counts.
- The game's functions have no name if the executable carries no symbols. They are identified by `module+rva`, which is stable across runs of the same binary.
- If the process dies, at most the last second is lost, and the `E` line is not written.

## `black.perf` format

It is text, with one record per line. Addresses and timestamps are in hexadecimal.

```text
black-perf 1 hz= pid= freq= start= base= os= exe_size= exe=
S id tid gtid kind guest pc lr frames...       # interned stack; kind 0 native, 1 tier 1, 2 tier 2
W start end user_us sys_us samples dropped id:n ...
C now handler_ticks= writer_us=
N pc module+offset symbol
G ip site function
T tid name
E now samples= dropped= stacks=
```
