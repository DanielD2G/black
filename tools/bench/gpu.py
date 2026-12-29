"""D3D frame benchmarks on an ARM64 Mac using the local Vulkan backend."""
import hashlib
import json
from math import floor
import os
from pathlib import Path
import re
from statistics import median
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[2]
DEST = ROOT / "target/h22"
FRAMES = 241
PROBES = {
    "gpu2d": ("sprites11.c", "-DGPU_ALPHA", "-ld3d11"),
    "gpu3d": ("gpu3d.c", "-ld3d11"),
    "gpu2d-msaa": ("sprites12.c", "-ld3d12"),
}


def build(names):
    start = time.monotonic()
    DEST.mkdir(parents=True, exist_ok=True)
    # Publish only completed executables. Other runs may be using the same
    # paths to compare a saved runtime with the one under development.
    with tempfile.TemporaryDirectory(dir=DEST) as tmp:
        compile_probes(names, Path(tmp))
    return time.monotonic() - start


def compile_probes(names, directory):
    for api in (11, 12):
        if any(f"-ld3d{api}" in PROBES[name] for name in names):
            args = ["--d3d12", directory / "shaders12.h"] if api == 12 else [directory / "shaders.h"]
            subprocess.run([sys.executable, "-I", "probes/shaders.py", *args], cwd=ROOT, check=True)
    for name in names:
        source, *flags = PROBES[name]
        for frames, suffix in [(4, "-4"), (FRAMES, "")]:
            exe = directory / f"{name}{suffix}.exe"
            subprocess.run([
                "x86_64-w64-mingw32-gcc", "-O2", "-fno-tree-vectorize", "-fno-builtin-memcpy",
                "-nostdlib", "-Wall", "-Wextra", "-Werror", "-Wl,--entry,entry,--no-insert-timestamp",
                "-I", directory, f"-DFRAMES={frames}", "probes/" + source, *flags, "-ldxgi", "-luser32",
                "-lmsvcrt", "-lkernel32", "-o", exe,
            ], cwd=ROOT, check=True)
            exe.replace(DEST / exe.name)


def sprites(frame):
    black = bytes((0, 0, 0, 255))
    blank = black * 3040
    lines = [blank] * 2
    for row in range(25):
        band = [blank]
        for blue in (0, 170):
            line = bytearray()
            for col in range(40):
                red = 2 * ((row * 40 + col + frame) % 64 + 1)
                sprite = bytes((red, 0, blue, 255)) * 18 + bytes((red, 170, blue, 255)) * 18
                line.extend((black * 2 + sprite if frame % 2 else sprite + black * 2) * 2)
            band.extend([line] * 18)
        band.append(blank)
        lines.extend(band * 2)
    return b"".join(lines + [blank] * 2)


def scene_pixel(frame, col, row):
    # The point comparison passes at z=.75 and fails at z=.25. The last
    # mip has R/B exchanged, and contributes 25% to the full-size composite.
    red = 160 * ((frame + col) % 2)
    return bytes((24 + 3 * red // 4, 40 * (row + 1), 72 + red // 4, 255))


def scaled_scene(frame):
    # Fit 16:9 into the panel. Red/blue change only at vertical boundaries,
    # green only at horizontal ones, so the bilinear reference is separable.
    def channel(pos, span, values):
        source = (pos + .5) * 12 / 19 - .5
        index = floor(source)
        mix = source - index
        a = values[max(0, index) // span]
        b = values[min(span * len(values) - 1, index + 1) // span]
        return round(a * (1 - mix) + b * mix)

    columns = [scene_pixel(frame, x, 0) for x in range(6)]
    template = bytearray(b"\0\0\0\xff" * 3040)
    for c in (0, 2):
        values = [p[c] for p in columns]
        template[c::4] = bytes(channel(x, 320, values) for x in range(3040))
    greens = [scene_pixel(frame, 0, y)[1] for y in range(5)]
    margin = b"\0\0\0\xff" * 3040 * 97
    rows = {}
    lines = [margin]
    for y in range(1710):
        g = channel(y, 216, greens)
        if g not in rows:
            template[1::4] = bytes([g]) * 3040
            rows[g] = bytes(template)
        lines.append(rows[g])
    return b"".join(lines + [margin])


def check_fsr(frame, pixels, reference):
    # RCAS can overshoot the bilinear step. Bound that change to 20% of
    # the largest step and require sharpening at each vertical boundary.
    edges = [round(3040 * i / 6) for i in range(1, 6)]
    span = 3040 * 4
    for y in range(1904):
        line = pixels[y * span:(y + 1) * span]
        ref = reference[y * span:(y + 1) * span]
        intervals = []
        if 97 <= y < 1807:
            if any(abs(y - 97 - 342 * i) <= 4 for i in range(1, 5)):
                intervals = [(0, 3040)]
            else:
                intervals = [(x - 4, x + 4) for x in edges]
        left = 0
        for start, end in intervals:
            region = line[start*4:end*4]
            base = ref[start*4:end*4]
            if (line[left:start*4] != ref[left:start*4] or region[3::4] != base[3::4]
                    or any(abs(a - b) > 24 for a, b in zip(region, base))):
                raise ValueError(f"fsr1 frame {frame+1} invalid pixels at y={y}")
            if y == 150 and min(region[::4]) >= 24 and max(region[::4]) <= 144:
                raise ValueError(f"fsr1 frame {frame+1} missing sharpening at x={start+4}")
            left = end * 4
        if line[left:] != ref[left:]:
            raise ValueError(f"fsr1 frame {frame+1} invalid pixels at y={y}")


def check_frame(name, frame, pixels, upscale):
    width = 3040
    if name != "gpu3d":
        expected = sprites(frame)
    elif upscale == "native":
        width = 1920
        expected = b"".join(b"".join(scene_pixel(frame, x, y) * 320 for x in range(6)) * 216 for y in range(5))
    else:
        expected = scaled_scene(frame)
    if len(pixels) != len(expected):
        raise ValueError(f"{name} expected {len(expected)} bytes, got {len(pixels)}")
    if upscale in ("fsr1", "fsr1-fused"):
        check_fsr(frame, pixels, expected)
    elif pixels != expected:
        i = next(i for i, (a, b) in enumerate(zip(pixels, expected)) if a != b) & ~3
        y, x = divmod(i // 4, width)
        raise ValueError(f"{name} frame {frame+1} x={x} y={y} expected={expected[i:i+4].hex()} "
                         f"got={pixels[i:i+4].hex()}")
    return len(expected) // 4


def counters(log):
    required = {"frame", "passes", "loads", "stores", "resolves", "full_copies", "submits",
                "pipelines", "upload_bytes"}
    rows = []
    for line in log.splitlines():
        if not line.startswith("compat gpu "):
            continue
        fields = line.split()[2:]
        row = {key: int(value) for key, value in (f.split("=") for f in fields)}
        if (not required <= row.keys() or len(row) != len(fields) or min(row.values()) < 0
                or row["frame"] != len(rows) + 1 or (rows and row.keys() != rows[0].keys())):
            raise ValueError(f"invalid GPU counters: {line}")
        rows.append(row)
    if rows and len(rows) != FRAMES:
        raise ValueError(f"expected {FRAMES} GPU records, got {len(rows)}")
    return rows[1:]


def timing(value):
    wall = (value >> 20) & 0xfffff
    cpu = value & 0xfffff
    if value >> 56 != 0xd1 or not wall or not cpu:
        raise ValueError(f"invalid GPU timing {value:#x}")
    n = FRAMES - 1
    return dict(first_present_ms=(value >> 40) & 65535, warm_s=wall / 10000,
                frame_ms=wall / (10 * n), fps=10000 * n / wall, process_cpu_ms=cpu / (10 * n))


def run(black, name, upscale, capture=None, profile=False):
    env = dict(os.environ, BLACK_LOCAL_GPU="1")
    if capture:
        env["BLACK_LAB_CAPTURE"] = str(capture)
    if profile:
        env["BLACK_LOAD_STATS"] = "1"
    if name == "gpu3d" and upscale != "native":
        env.update(BLACK_UPSCALE=upscale, BLACK_OUTPUT_SIZE="3040x1904", BLACK_SHARPNESS="0.5")
    exe = DEST / (name + ("-4.exe" if capture else ".exe"))
    start = time.monotonic()
    proc = subprocess.run([black, exe], env=env, cwd=ROOT, capture_output=True, text=True, timeout=180)
    elapsed = time.monotonic() - start
    values = re.findall(r"^returned (0x[0-9a-f]+)$", proc.stdout, re.M)
    if proc.returncode or len(values) != 1:
        raise RuntimeError(f"{name}: {proc.stdout}{proc.stderr}")
    if upscale == "fsr1-fused" and "Vulkan upscale=fsr1-fused " not in proc.stderr:
        raise RuntimeError(f"{name}: fused pass unavailable: {proc.stderr}")
    value = int(values[0], 16)
    if capture:
        if value != 0xd1100004:
            raise ValueError(f"{name} capture returned {value:#x}")
        return
    result = timing(value)
    if profile:
        return counters(proc.stderr)
    return dict(result, process_wall_s=elapsed)


def sample(args, name):
    upscale = (args.upscale or "bilinear") if name == "gpu3d" else "native"
    black = args.black.resolve()
    with tempfile.TemporaryDirectory(dir=DEST) as tmp:
        run(black, name, upscale, capture=tmp)
        paths = [Path(tmp) / f"frame-{i}.rgba" for i in range(1, 5)]
        if set(Path(tmp).glob("frame-*.rgba")) != set(paths):
            raise ValueError(f"{name} expected four captured images")
        checked = sum(check_frame(name, i, p.read_bytes(), upscale) for i, p in enumerate(paths))
    samples = [run(black, name, upscale) for _ in range(args.pairs)]
    profile = run(black, name, upscale, profile=True)
    if args.stats and not profile:
        raise ValueError(f"{name} missing compat gpu counters")
    frame_ms = median(s["frame_ms"] for s in samples)
    fps = 1000 / frame_ms
    goal = 200 if name == "gpu3d" else 400
    panel = "3040x1904"
    render = "1920x1080" if name == "gpu3d" else panel
    result = dict(upscale=upscale, render_size=render, output_size=render if upscale == "native" else panel,
                  verified_pixels=checked, intervals=FRAMES - 1,
                  exe_sha256=hashlib.sha256((DEST / f"{name}.exe").read_bytes()).hexdigest(),
                  frame_ms=frame_ms, fps=fps, fps_goal=goal, fps_ok=fps >= goal, samples=samples, counters=profile)
    if profile:
        result["per_frame"] = {k: sum(r[k] for r in profile) / len(profile) for k in profile[0] if k != "frame"}
        result["max_passes"] = max(r["passes"] for r in profile)
        result["budget_ok"] = all(1 <= r["passes"] <= 12 and r["full_copies"] == 0 and r["submits"] == 1
                                  and (name != "gpu2d-msaa" or r["resolves"] == 1) for r in profile)
    return result


def measure(args):
    names = {"all": ["gpu2d", "gpu3d"], "2d": ["gpu2d"], "3d": ["gpu3d"], "msaa": ["gpu2d-msaa"]}[args.gpu]
    report = dict(build_s=build(names), black=str(args.black.resolve()),
                  compiler=subprocess.check_output(["x86_64-w64-mingw32-gcc", "--version"], text=True).splitlines()[0],
                  black_sha256=hashlib.sha256(args.black.read_bytes()).hexdigest(),
                  model=subprocess.check_output(["sysctl", "-n", "machdep.cpu.brand_string"], text=True).strip(),
                  workloads={name: sample(args, name) for name in names})
    if args.json:
        print(json.dumps(report, indent=2))
        return
    print(f"{report['model']} build_s={report['build_s']:.3f}")
    for name, row in report["workloads"].items():
        first = median(s["first_present_ms"] for s in row["samples"])
        wall = median(s["process_wall_s"] for s in row["samples"])
        print(f"{name} output={row['output_size']} upscale={row['upscale']} verified_pixels={row['verified_pixels']} "
              f"first_present_ms={first} process_wall_s={wall:.3f} frame_ms={row['frame_ms']:.4f} "
              f"fps={row['fps']:.2f} goal={row['fps_goal']}")
        if row["counters"]:
            print("per_frame", " ".join(f"{k}={v:g}" for k, v in row["per_frame"].items()),
                  f"max_passes={row['max_passes']} budget_ok={row['budget_ok']}")
        else:
            print("GPU counters unavailable")
