"""Eight simultaneous workers with an identical warmup and checked result."""
import json
import os
from pathlib import Path
import re
from statistics import median
import subprocess
import sys
import tempfile
from threading import Timer
import time


def measure(args):
    source = Path(__file__).with_name("locks.c").resolve()
    result = {}
    with tempfile.TemporaryDirectory(dir=source.parents[2] / "target") as tmp:
        directory = Path(tmp)
        for mode, name in enumerate(("exclusive", "shared7_write1", "critical", "private_heap",
                                     "process_heap", "crt_malloc", "critical_pthread")):
            exe, native = directory / "locks.exe", directory / "arm64"
            started = time.monotonic()
            common = ["-O2", "-Wall", "-Wextra", "-Werror", "-fno-builtin-malloc",
                      "-fno-builtin-free", f"-DMODE={mode}", str(source)]
            subprocess.run(["x86_64-w64-mingw32-gcc", *common, "-nostdlib", "-Wl,-e,entry,--no-insert-timestamp",
                            "-lkernel32", "-lmsvcrt", "-o", exe], check=True)
            subprocess.run(["clang", *common, "-o", native], check=True)
            build_s = time.monotonic() - started
            samples, launches = [[], []], [[], []]
            for i in range(args.pairs):
                for side in (i % 2, 1 - i % 2):
                    cmd = [native] if side else [args.black, exe]
                    env = dict(os.environ, BLACK_PARALLEL="1", BLACK_GUEST_DEBUG="1")
                    if args.stats and not side:
                        env["BLACK_LOAD_STATS"] = "1"
                    start = time.monotonic()
                    with subprocess.Popen(cmd, env=env, text=True, stdout=subprocess.PIPE,
                                          stderr=subprocess.STDOUT) as p:
                        timer = Timer(60, p.kill)
                        timer.start()
                        try:
                            preamble = []
                            for line in p.stdout:
                                preamble.append(line)
                                if "workers ready" in line:
                                    launches[side].append(time.monotonic() - start)
                                    break
                            log = "".join(preamble) + p.stdout.read()
                            p.wait()
                        finally:
                            timer.cancel()
                    match = re.search(r"locks ([0-9a-f]{16})", log)
                    if (p.returncode or not match or not int(match[1], 16) or len(launches[side]) != i + 1
                            or not side and "returned 0x0" not in log.splitlines()):
                        raise RuntimeError(f"{name}: {log[-2500:]}")
                    if args.stats and not side:
                        for line in log.splitlines():
                            if line.startswith("compat world"):
                                print(name, line, file=sys.stderr)
                    samples[side].append(int(match[1], 16) / (8 * 65536))
            black, arm = samples
            ratio = median(a / b for a, b in zip(arm, black))
            result[name] = dict(black_ns=black, native_ns=arm, fraction=ratio, build_s=build_s,
                                black_launch_to_ready_s=launches[0], native_launch_to_ready_s=launches[1])
            if not args.json:
                print(f"{name:16} x64 {median(black):8.2f} ns  ARM64 {median(arm):8.2f} ns  {ratio:.1%}", flush=True)
    if args.json:
        print(json.dumps(result, indent=2))
