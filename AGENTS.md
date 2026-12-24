# Black

- Performance is the priority. Measure the relevant paths on ARM64, keep a reproducible baseline and check the program's result in addition to the time. Separate startup time, frame duration and FPS.
- To find out where the time goes, use `tools/prof record` or add `BLACK_PERF=1` and then `tools/prof report`. Read `summary.md` first and compare with `tools/prof diff`. Format and limits in `docs/prof.md`.
- The translator must be our own and general. Solve instructions and APIs shared between games. Avoid exceptions by title name or executable address.
- Keep the work independent of DroidDeck. If an Android application is created, call it DroidDeck Black and use an independent identifier, storage and processes.
- Keep commercial executables, game libraries, private traces and credentials out of Git. Use local copies in `.local/`.

## Parallel work

- Coordinate with the other session before using the Legion. A single person in charge operates the device. The rest of the team validates on the Mac. `tools/legion-cycle` atomically creates `/tmp/droiddeck-<serial>.lock` and checks the `owner` file before releasing it. Respect the same protocol for other physical tests. Never remove someone else's lock.
- Distribute tasks by subsystem and file. Before launching a game again, reproduce the failure on Mac when there is enough data. For Direct3D 12 use `tools/check-pipeline12 LOG` and verify the pixels with an x64 test. The private logs live in `.local/cycles/`.
- Distinguish an accepted call, a correct image, a verified input and a stable play session. Record build, launch, execution and frame times separately. When changing a hot path, keep a baseline measurement and check the result.
