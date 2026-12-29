"""Eleven concurrent Win64 threads, measured from Present to Present on ARM64."""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from threading import Timer
import time

ROOT = Path(__file__).resolve().parents[2]
# Long runs let the optimizing compiler settle and exclude its warmup.
FRAMES = int(os.environ.get("BLACK_FRAME_COUNT", "20"))
if not 20 <= FRAMES <= 4096:
    raise SystemExit("BLACK_FRAME_COUNT must be between 20 and 4096")
WARMUP, WAVES, MIX_WAVES = FRAMES // 4, 184, 79
THREADS = range(1, 12)
CAPTURES = (1, 2, 4, 8, 16)
# N1 tablet route, including every worker. The comparison is diagnostic.
# No per-import deductions, even when the runtime lacks a fast path.
TABLET_ACQUISITIONS = 216986 / 1449


def build(directory, mix=False):
    extra = ["-DBLACK_FRAME_MIX", "tools/bench/frame11_mix.S", "-lvcruntime140", "-ladvapi32"] if mix else []
    exe = directory / "frame11.exe"
    subprocess.run([sys.executable, "-I", "probes/shaders.py", "--d3d12", directory / "shaders12.h"],
                   cwd=ROOT, check=True, stdout=sys.stderr)
    subprocess.run(["x86_64-w64-mingw32-gcc", "-O2", "-fno-tree-vectorize", "-fno-builtin", "-nostdlib",
                    "-I", directory, "-DBLACK_BENCH_DRAW", "-DBLACK_BENCH_FRAME11", f"-DBLACK_FRAMES={FRAMES}",
                    "-Wl,--section-alignment,16384", "-Wall", "-Wextra", "-Werror",
                    "-Wl,--entry,frame11,--no-insert-timestamp", "probes/textured12.c", "tools/bench/frame11.c",
                    *extra, "-ld3d12", "-ldxgi", "-luser32", "-lxinput1_4", "-lole32", "-lucrt", "-lkernel32",
                    "-o", exe], cwd=ROOT, check=True)
    return exe


def reference(mix=False):
    # Evaluate the same 32 LCG steps as one affine transform, in queue order
    # independent of which worker claimed a job or when it completed.
    a, b = 1, 0
    for _ in range(32):
        a, b = a * 1664525 & 0xffffffff, (b * 1664525 + 1013904223) & 0xffffffff
    waves, scales, blocks, packets = (MIX_WAVES, 45, 178, 2) if mix else (WAVES, 126, 458, 7)
    scale = sum((i + 1) << (i % 8) for i in range(scales))
    sound = [sum((i * v & 255) - 128 for v in range(1, 33)) for i in range(256)]
    digest = 1
    for f in range(FRAMES):
        pcm = 0
        count = 1 + f % 2 if mix else packets
        for i in range(f * packets * 96, (f * packets + count) * 96):
            pcm = (pcm * 33 + sound[i % 256]) & 0xffffffff
        heap = sum((side << 24) + (f << 16) + i for side, size in enumerate((blocks, 229)) for i in range(size))
        jobs = 0
        for epoch in range(f * waves, (f + 1) * waves):
            for offset, width in enumerate((3, 2, 1)):
                lane = (epoch + offset) % 6
                root = a * (epoch * 31 + lane) + b
                jobs += sum(root + a * i * 6 for i in range(width))
                if offset < 2:
                    jobs += a * (epoch * 31 + (lane + 3) % 6 + root) + b
        jobs = (jobs + scale) & 0xffffffff
        if mix:
            for _ in range(16):
                jobs = (jobs >> 1) ^ (0xedb88320 if jobs & 1 else 0)
        digest = (digest * 33 + jobs + pcm + heap) & 0xffffffff
    return digest


def validate(log, mix=False):
    waves = MIX_WAVES if mix else WAVES
    rows = re.findall(r'guest debug "frame11' + r' ([0-9a-f]{8})' * 4 + '"', log)
    rows = [tuple(int(x, 16) for x in row) for row in rows]
    peak = re.search(r"^parallel_invocations=\d+ parallel_peak=(\d+)$", log, re.MULTILINE)
    if (not re.search(r"^threads=11 ", log, re.MULTILINE) or not peak or not 2 <= int(peak[1]) <= 11
            or "returned 0x0" not in log.splitlines() or [r[0] for r in rows] != list(range(7))
            or rows[-1][1:] != (reference(mix), FRAMES, waves)):
        raise ValueError(f"invalid frame11 result {rows!r}\n{log[-1000:]}")
    workers = [dict(tid=i + 3, jobs=n, steals=s, sleeps=w) for i, n, s, w in rows[:6]]
    if (sum(w["jobs"] for w in workers) != FRAMES * waves * 8
            or any(not 0 < w["steals"] <= w["jobs"] or not w["sleeps"] for w in workers)):
        raise ValueError(f"incomplete work stealing {workers}")
    return dict(hash=hex(rows[-1][1]), parallel_peak=int(peak[1]), workers=workers,
                worker_sleeps_per_frame=sum(w["sleeps"] for w in workers) / FRAMES)


def thumbnail(frame):
    # Point sample at the thumbnail pixel centre, then take the last draw in
    # each 16x16 scissor. The first texture is refreshed ahead of Present 5.
    red = (64 if frame >= 5 else 0, 255, 16 if frame >= 5 else 0, 64)
    image = bytearray(bytes((255, 0, 255)) * (320 * 180))
    for y in range(180):
        row = ((2*y + 1) * 256 // 360) // 16
        if row >= 7:
            break
        for x in range(320):
            col = ((2*x + 1) * 260 // 640) // 16
            if col >= 8:
                break
            last = min((row * 8 + col) * 16 + 15, 887)
            p = (320*y + x) * 3
            image[p] = red[(frame - 1 + last % 205) % 4]
            image[p+2] = 0
    return image


def check_pixels(directory, log):
    for frame in CAPTURES:
        if (f"capture frame={frame} draws=888 clears=1 " not in log
                or (directory / f"frame-{frame}.rgb").read_bytes() != thumbnail(frame)):
            raise ValueError(f"frame11 failed D3D12 readback at Present {frame}")


def world(log, shared=False):
    # 'from' is the preceding boundary, including when a dispatcher turn
    # reports multiple Presents. Never impute missing frames or absent tids.
    rows = {}
    for line in log.splitlines():
        if not line.startswith("compat world_thread "):
            continue
        items = line.split()[2:]
        fields = dict(item.split("=", 1) for item in items)
        if fields.get("api") != "12":
            continue
        if len(fields) != len(items):
            raise ValueError(f"duplicate world counter {line}")
        keys = ("from", "frame", "tid", "wall_ns", "acquisitions", "wait_ns")
        if any(not fields.get(key, "").isdecimal() for key in keys):
            raise ValueError(f"bad world counters {line}")
        first, end, tid, ns, count, wait = (int(fields[key]) for key in keys)
        if end <= WARMUP:
            continue
        interval = rows.setdefault((first, end), {})
        if tid in interval or tid not in THREADS or not ns or first >= end:
            raise ValueError(f"invalid world interval {line}")
        locks = None
        if shared:
            raw = fields.get("world_jit_locks", "")
            if not raw.isdecimal() or int(raw) > count:
                raise ValueError(f"bad world_jit_locks counter {line}")
            locks = int(raw)
        interval[tid] = (ns, count, wait, locks)

    elapsed = 0
    previous = WARMUP
    intervals = []
    totals = {tid: dict(acquisitions=0, wait_ns=0) for tid in THREADS}
    if shared:
        for t in totals.values():
            t["world_jit_locks"] = 0
    for (first, end), interval in sorted(rows.items()):
        if (first != previous or interval.keys() != set(THREADS)
                or len({row[0] for row in interval.values()}) != 1):
            raise ValueError(f"incomplete world interval {first}..{end}")
        previous = end
        ns = interval[1][0]
        elapsed += ns
        threads = {}
        for tid, (_, count, wait, locks) in interval.items():
            totals[tid]["acquisitions"] += count
            totals[tid]["wait_ns"] += wait
            threads[tid] = dict(acquisitions=count, wait_ns=wait, wait_pct=100*wait/ns,
                                acquisitions_per_frame=count/(end-first), wait_ns_per_frame=wait/(end-first))
            if locks is not None:
                threads[tid]["world_jit_locks"] = locks
                totals[tid]["world_jit_locks"] += locks
        intervals.append(dict(first=first, end=end, frames=end-first, wall_ns=ns, threads=threads))
    if previous != FRAMES:
        raise ValueError(f"missing world counters through Present {FRAMES}, last boundary {previous}")
    n = FRAMES - WARMUP
    acquisitions = sum(t["acquisitions"] for t in totals.values())
    jit_locks = sum(t["world_jit_locks"] for t in totals.values()) if shared else None
    for t in totals.values():
        t.update(acquisitions_per_frame=t["acquisitions"]/n, wait_ns_per_frame=t["wait_ns"]/n,
                 wait_pct=t["wait_ns"] * 100 / elapsed)
    passed = (acquisitions <= 20*n and jit_locks in (None, 0)
              and all(t["wait_ns"] * 100 <= elapsed for t in totals.values()))
    return dict(frames=n, warmup=WARMUP, wall_ns=elapsed, frame_ms=elapsed/n/1e6, fps=n*1e9/elapsed,
                acquisitions_per_frame=acquisitions/n, threads=totals, intervals=intervals, passed=passed,
                **({"world_jit_locks": jit_locks} if shared else {}))


def run(black, exe, capture=False):
    env = dict(os.environ, BLACK_PARALLEL="1", BLACK_OFFSCREEN="1", BLACK_GUEST_DEBUG="1",
               BLACK_AOT="0")
    if capture:
        env["BLACK_FRAME_DIR"] = str(exe.parent)
    else:
        env.update(BLACK_LOAD_STATS="1", BLACK_WORLD_FRAMES="1")
    start = time.monotonic()
    with subprocess.Popen([black, exe], cwd=ROOT, env=env, text=True,
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT) as p:
        timer = Timer(120, p.kill)
        timer.start()
        try:
            lines = []
            for line in p.stdout:
                lines.append(line)
                if 'guest debug "frame11 ready"' in line:
                    break
            ready = time.monotonic()
            log = "".join(lines) + p.stdout.read()
            usage = os.wait4(p.pid, 0)
            p.returncode = os.waitstatus_to_exitcode(usage[1])
            end = time.monotonic()
        finally:
            timer.cancel()
    if p.returncode or 'guest debug "frame11 ready"' not in log:
        raise RuntimeError(f"frame11 guest failed ({p.returncode})\n{log[-2500:]}")
    return log, ready - start, end - ready, usage[2].ru_utime + usage[2].ru_stime


def measure(args):
    mix = os.environ.get("BLACK_FRAME_MIX") == "1"
    shared = os.environ.get("BLACK_SHARED_BLOCKS") != "0"
    black = args.black.resolve()
    binary_sha = hashlib.sha256(black.read_bytes()).hexdigest()
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as tmp:
        start = time.monotonic()
        exe = build(Path(tmp), mix)
        built = time.monotonic()
        log, *_ = run(black, exe, capture=True)
        validate(log, mix)
        check_pixels(exe.parent, log)
        checked = time.monotonic()
        log, launch, run_s, cpu_s = run(black, exe)
        if args.stats:
            for line in log.splitlines():
                if line.startswith("compat world"):
                    print(line, file=sys.stderr)
        report = dict(binary_sha256=binary_sha, guest_sha256=hashlib.sha256(exe.read_bytes()).hexdigest(),
                      build_s=built-start, verification_s=checked-built, verified_frames=CAPTURES,
                      launch_to_ready_s=launch, run_s=run_s, process_cpu_s=cpu_s,
                      parallel_n2=os.environ.get("BLACK_N2_PARALLEL", "default"), frame_mix=mix, shared_blocks=shared,
                      tier2=os.environ.get("BLACK_TIER2", "default"),
                      **validate(log, mix), **world(log, shared))
    if binary_sha != hashlib.sha256(black.read_bytes()).hexdigest():
        raise ValueError("Black binary changed during frame11")
    if mix:
        deviation = 100 * (report["acquisitions_per_frame"] / TABLET_ACQUISITIONS - 1)
        report.update(tablet_n1_acquisitions_per_frame=TABLET_ACQUISITIONS,
                      deviation_pct=deviation, within_20_pct=abs(deviation) <= 20)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(f"frame11  hash {report['hash']}  readback {len(CAPTURES)} frames  "
              f"worker sleeps/frame {report['worker_sleeps_per_frame']:.1f}")
        print(f"build {built-start:.3f}s  verification {checked-built:.3f}s  launch {launch:.3f}s  "
              f"run incl. warmup {run_s:.3f}s")
        print(f"{report['frames']} frames after {WARMUP} warmup  {report['frame_ms']:.3f} ms/frame  "
              f"{report['fps']:.2f} FPS  {report['acquisitions_per_frame']:.2f} world acquisitions/frame")
        if mix:
            print(f"mix BLACK_TIER2={report['tier2']}  {deviation:+.2f}% vs tablet N1 "
                  f"({TABLET_ACQUISITIONS:.2f} acquisitions/frame, target ±20%)")
        print("tid  acquisitions/frame   wait us/frame   wait %")
        for tid, t in report["threads"].items():
            print(f"{tid:3} {t['acquisitions_per_frame']:19.2f} {t['wait_ns_per_frame']/1000:15.3f} "
                  f"{t['wait_pct']:8.4f}")
        if shared:
            print(f"stable world_jit_locks={report['world_jit_locks']} (required 0)")
        print(("PASS" if report["passed"] else "FAIL") + "  <=20 total acquisitions/frame, <=1% wait per thread")
    if not report["passed"]:
        raise SystemExit(1)
