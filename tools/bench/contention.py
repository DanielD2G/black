"""Checked wall-clock throughput in isolation and with all workers active."""
import hashlib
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

ROOT = Path(__file__).resolve().parents[2]
SOURCE = ROOT / "tools/bench/contention.c"
WORK = ("draw12", "file", "events", "audio")
# Batches per worker consist of draws, 64 KiB reads, event round trips, mono samples.
UNITS = (128, 1, 32, 4096)


def build(directory, flags):
    def run(*cmd):
        subprocess.run(cmd, cwd=ROOT, check=True, stdout=sys.stderr)

    mingw = "x86_64-w64-mingw32-gcc"
    base = subprocess.check_output([mingw, "-print-sysroot"], text=True).strip()
    run(sys.executable, "-I", "probes/shaders.py", "--d3d12", directory / "shaders12.h")
    run("clang", *flags, "-target", "x86_64-w64-windows-gnu", "-isystem",
        Path(base) / "x86_64-w64-mingw32/include", "-Iprobes", "-I", directory,
        "-c", SOURCE, "-o", directory / "contention.o")
    run(mingw, "-nostdlib", "-Wl,-e,entry,--no-insert-timestamp", directory / "contention.o",
        "-ld3d12", "-lkernel32", "-o", directory / "contention.exe")
    run("clang", *flags, "-fhosted", "-arch", "arm64", SOURCE, "-o", directory / "native")
    (directory / "input.bin").write_bytes(hashlib.shake_256(b"Black contention").digest(65536))


def world_stats(stderr):
    # An unlocked host request can require more than one acquisition. B2
    # reports only calls, so keep missing acquisition counts distinguishable.
    imports = {}
    result = {}
    for line in stderr.splitlines():
        if not line.startswith(("compat world ", "compat world_import ")):
            continue
        fields = dict(col.split("=", 1) for col in line.split()[2:])
        if name := fields.pop("name", None):
            imports[name] = {k: int(v) for k, v in fields.items()}
        else:
            result = {k: float(v) if k == "held_pct" else int(v) for k, v in fields.items()}
    if "held_pct" not in result:
        raise ValueError("missing BLACK_LOAD_STATS world counters")
    if "non_import" in result:
        accounted = result["non_import"] + sum(row["acquisitions"] for row in imports.values())
        if accounted != result["acquisitions"]:
            raise ValueError("inconsistent world acquisition totals")
    return dict(result, imports=imports)


def sample(directory, black, mask, stats):
    env = dict(os.environ)
    if black:
        cmd = [black, "contention.exe"]
        env.update(BLACK_GAME_ROOT=str(directory), BLACK_GAME_EXE="contention.exe",
                   BLACK_GAME_ARGS=str(mask), BLACK_PARALLEL="1", BLACK_GUEST_DEBUG="1")
        if stats:
            env["BLACK_LOAD_STATS"] = "1"
    else:
        cmd = ["./native", str(mask)]
    start = time.monotonic()
    with subprocess.Popen(cmd, cwd=directory, env=env, text=True,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
        # Bound the wait for device setup as well as the timed hot loops.
        guard = Timer(30, proc.kill)
        guard.start()
        try:
            preamble = []
            for line in proc.stderr:
                preamble.append(line)
                if "contention ready" in line:
                    break
            ready = time.monotonic()
            out, err = proc.communicate()
        finally:
            guard.cancel()
    if proc.returncode or (black and "returned 0x0" not in out.splitlines()):
        raise RuntimeError(f"{cmd} mask={mask}\n{''.join(preamble)}{out}{err}")
    if stats and mask == 9:
        for line in err.splitlines():
            if line.startswith("compat world"):
                print(line, file=sys.stderr)
    data = {}
    for row in re.findall(r"worker ([0-3])" + r" ([0-9a-f]{16})" * 4, out + err):
        i, count, begin, ns, digest = (int(x, 16) for x in row)
        if not count or ns < 250_000_000 or not digest or WORK[i] in data:
            raise ValueError(f"bad worker sample {row}")
        data[WORK[i]] = dict(begin_ns=begin, wall_ns=ns, units=count * UNITS[i], hash=hex(digest),
                             ns=ns / (count * UNITS[i]))
    expected = set(WORK) if mask == 9 else {WORK[mask.bit_length() - 1]}
    if data.keys() != expected:
        raise ValueError(f"expected {expected}, got {data}")
    overlap = (min(row["begin_ns"] + row["wall_ns"] for row in data.values())
               - max(row["begin_ns"] for row in data.values()))
    if overlap <= 0:
        raise ValueError("mixed workers did not overlap")
    result = dict(workers=data, overlap_ns=overlap, launch_to_ready_s=ready-start, run_s=time.monotonic()-ready)
    if stats and black:
        result["world"] = world_stats("".join(preamble) + err)
    return result


def measure(args, flags):
    black = args.black.resolve()
    start = time.monotonic()
    pairs = []
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as tmp:
        directory = Path(tmp)
        build(directory, flags)
        built = time.monotonic()
        for i in range(args.pairs):
            pair = {}
            for side, exe in (("black", black), ("native", None))[::(-1)**i]:
                pair[side] = {}
                for mask in (1, 2, 4, 8, 9)[::(-1)**i]:
                    key = "mixed" if mask == 9 else WORK[mask.bit_length() - 1]
                    pair[side][key] = sample(directory, exe, mask, args.stats)
            pairs.append(pair)
    rows = {}
    for name in WORK:
        def times(side, key):
            return [pair[side][key]["workers"][name]["ns"] for pair in pairs]

        hashes = {pair[side][key]["workers"][name]["hash"] for pair in pairs
                  for side in pair for key in (name, "mixed")}
        if len(hashes) != 1:
            raise ValueError(f"divergent {name} hashes {hashes}")
        row = rows[name] = dict(hash=hashes.pop())
        for side in ("black", "native"):
            solo, mixed = times(side, name), times(side, "mixed")
            row[side] = dict(solo_ns=median(solo), mixed_ns=median(mixed),
                             retained=median(a/b for a, b in zip(solo, mixed)))
        for key in (name, "mixed"):
            row["mixed_ratio" if key == "mixed" else "solo_ratio"] = median(
                a/b for a, b in zip(times("black", key), times("native", key)))
        row["meets_goal"] = row["black"]["retained"] >= .9
    report = dict(black=str(black), binary_sha256=hashlib.sha256(black.read_bytes()).hexdigest(),
                  build_s=built-start, total_s=time.monotonic()-start, stats=args.stats,
                  workloads=rows, pairs=pairs)
    if args.stats:
        pct = median(p["black"]["mixed"]["world"]["held_pct"] for p in pairs)
        report["world"] = dict(held_pct=pct, meets_goal=pct <= 5)
    if args.json:
        print(json.dumps(report, indent=2))
        return
    if args.stats:
        print(f"Mixed world lock held {pct:.3f}% of wall time (goal <=5%)")
    print("Wall ns/unit, solo → mixed. Draw12 records without submission; native stores arguments.")
    print("worker          Black ns    kept          native ns    kept   B/N solo  mixed  hash")
    for name, row in rows.items():
        def column(data):
            return f"{data['solo_ns']:8.1f} →{data['mixed_ns']:8.1f} {data['retained']:6.1%}"
        print(f"{name:7} {column(row['black'])} {column(row['native'])} "
              f"{row['solo_ratio']:7.2f}x {row['mixed_ratio']:7.2f}x {row['hash']}"
              f"{'' if row['meets_goal'] else ' <90%'}")
    print(f"build {built-start:.2f}s   {args.pairs} pairs   total {report['total_s']:.2f}s")
    for side in ("black", "native"):
        launch, run = (median(p[side]["mixed"][k] for p in pairs) for k in ("launch_to_ready_s", "run_s"))
        overlap = median(p[side]["mixed"]["overlap_ns"] for p in pairs)
        print(f"{side} mixed launch to ready {launch*1000:.2f}ms   run incl. warmup {run*1000:.2f}ms"
              f"   overlap {overlap/1e6:.2f}ms")
