"""Rebuild test inputs with DXC=/path/to/dxc python3 probes/dxil/generate.py target/dxil --compile."""

import argparse
import base64
import hashlib
import json
import os
import subprocess
from pathlib import Path

parser = argparse.ArgumentParser()
parser.add_argument("output", type=Path)
parser.add_argument("--compile", action="store_true", help="refresh test data using Microsoft DXC")
parser.add_argument("--bundle-lab", action="store_true", help="omit separate headers for lab compute shaders")
args = parser.parse_args()
args.output.mkdir(parents=True, exist_ok=True)

root = Path(__file__).resolve().parent
source = root / "triangle.hlsl"
fixture = root / "fixtures.json"
raw = root / "raw.hlsl"
compute = root / "csheap.hlsl"
lab_compute = {
    "cs_guarded": "guarded.hlsl",
    "cs_conditional": "guarded.hlsl",
    "cs_wave": "wave.hlsl",
    "cs_wave_heap": "wave.hlsl",
    "cs_typed": "typed.hlsl",
    "cs_quad": "quad.hlsl",
    "cs_grid": "grid.hlsl",
    "cs_reduce": "reduce.hlsl",
    "cs_window": "window.hlsl",
    "cs_linear": "linear.hlsl",
    "cs_masked": "masked.hlsl",
    "cs_ssbo": "ssbo.hlsl",
    "cs_views": "ssbo_views.hlsl",
    "cs_shared": "group.hlsl",
    "cs_zero": "clear_grid.hlsl",
    "cs_solid": "clear_grid.hlsl",
    "cs_mixed": "clear_grid.hlsl",
}
lab_hashes = {file: hashlib.sha256((root / file).read_bytes()).hexdigest()
              for file in sorted(set(lab_compute.values()))}
digest = hashlib.sha256(source.read_bytes()).hexdigest()
raw_digest = hashlib.sha256(raw.read_bytes()).hexdigest()
compute_digest = hashlib.sha256(compute.read_bytes()).hexdigest()
names = ["vertex", "scaled", "passthrough", "swizzle", "rows_vs", "rows_ps", "flat", "trig", "precise_color", "tinted", "shifted", "solid", "project", "screen",
         "translated", "cutout", "sample_vs", "sample_ps", "sample_vs60", "sample_ps60", "choose_vs", "choose_ps", "cast_vs", "branch_ps", "branch_kill", "branch_int", "loop_ps", "indexed_vs", "depth_ps", "math_ps", "angles_ps", "half_vs", "half_ps", "count_ps", "early_ps", "gradients", "raw_vs", "raw_ps", "raw_heap", "raw_uint", "raw_vertex", "raw_varying", "raw_fold", "raw_conditional", "raw_lod", "raw_instance", "raw_struct", "raw_void", "cs_main", "cs_scalar", "cs_sample", "cs_branch", "cs_group", "cs_static", "cs_static60", "cs_space", "cs_empty", "cs_extent", "cs_pair", "cs_skip", "cs_late", "typed_ps", "empty_ps", "table_ps"]
names.extend(lab_compute)
names.extend(["registers_vs", "registers_ps"])
if args.compile:
    data = {"source_sha256": digest, "raw_sha256": raw_digest, "compute_sha256": compute_digest,
            "lab_sha256": lab_hashes}
    for name in names:
        path = args.output / f"{name}.dxil"
        profile = {"registers_vs": "vs_6_6", "vertex": "vs_6_6", "rows_vs": "vs_6_6", "half_vs": "vs_6_6", "shifted": "vs_6_0", "project": "vs_6_6",
                   "translated": "vs_6_6", "sample_vs": "vs_6_6", "sample_vs60": "vs_6_0",
                   "sample_ps60": "ps_6_0", "choose_vs": "vs_6_6", "cast_vs": "vs_6_6", "indexed_vs": "vs_6_6", "raw_vs": "vs_6_6", "raw_vertex": "vs_6_6", "raw_instance": "vs_6_6", "cs_main": "cs_6_6", "cs_scalar": "cs_6_6", "cs_sample": "cs_6_6", "cs_branch": "cs_6_6", "cs_group": "cs_6_6", "cs_static": "cs_6_6", "cs_static60": "cs_6_0", "cs_space": "cs_6_6", "cs_empty": "cs_6_6", "cs_extent": "cs_6_6", "cs_pair": "cs_6_6", "cs_skip": "cs_6_6", "cs_late": "cs_6_6"}.get(name, "ps_6_6")
        entry = name.removesuffix("60")
        bound = entry in {"project", "screen", "translated", "cutout", "sample_vs", "sample_ps", "choose_vs", "choose_ps", "indexed_vs"}
        flags = ["-all_resources_bound"] if bound else []
        shader = compute if name.startswith("cs_") else raw if name.startswith("raw_") else source
        if name in lab_compute:
            profile = "cs_6_6"
            shader = root / lab_compute[name]
            if name == "cs_shared":
                entry = "cs_group"
            if name in {"cs_typed", "cs_quad", "cs_grid", "cs_reduce", "cs_window", "cs_linear", "cs_masked", "cs_ssbo", "cs_views", "cs_shared"}:
                flags = ["-HV", "2021"]
        subprocess.run(
            [os.environ.get("DXC", "dxc"), shader, "-Fo", path, "-E", entry,
             "-T", profile, "-O3", "-Qstrip_debug", "-Qstrip_reflect", *flags],
            check=True,
        )
        data[name] = base64.b64encode(path.read_bytes()).decode("ascii")
    fixture.write_text(json.dumps(data, indent=2) + "\n")

data = json.loads(fixture.read_text())
if (data["source_sha256"] != digest or data["raw_sha256"] != raw_digest
        or data["compute_sha256"] != compute_digest or data.get("lab_sha256") != lab_hashes):
    raise SystemExit("Changed DXIL source, regenerate fixture with --compile")


def save(name, text):
    """Leaves a file with the same text untouched, so that the probes which include it are not out of date again."""
    path = args.output / name
    if not path.is_file() or path.read_text() != text:
        path.write_text(text)


header, raw_header, lab_header = [], [], []
for name in names:
    blob = base64.b64decode(data[name], validate=True)
    (args.output / f"{name}.dxil").write_bytes(blob)
    values = ",".join(map(str, blob)) + "};\n"
    if name.startswith("raw_"):
        raw_header.append(f"static const unsigned char {name}[] = {{{values}")
    definition = f"static const unsigned char {name}66[] = {{{values}"
    # A new generated filename invalidates every PE with this include search path.
    if name in lab_compute:
        lab_header.append(definition)
        if not args.bundle_lab:
            save(f"{name}.h", definition)
    elif name in {"registers_vs", "registers_ps", "solid", "screen", "cutout", "sample_vs", "sample_ps", "choose_vs", "choose_ps", "cast_vs", "branch_ps", "indexed_vs", "depth_ps", "math_ps", "angles_ps", "half_vs", "half_ps", "count_ps", "early_ps", "gradients", "cs_main", "cs_scalar", "cs_sample", "cs_branch", "cs_group", "cs_static", "cs_static60", "cs_space", "cs_empty", "cs_extent", "cs_pair", "table_ps"}:
        save(f"{name}.h", definition)
    symbol = {"vertex": "vs12", "scaled": "ps12", "passthrough": "linear12"}.get(name)
    if symbol:
        header.append(f"static const unsigned char {symbol}[] = {{{values}")
save("shaders12.h", "".join(header))
save("raw12.h", "".join(raw_header))
save("lab12.h", "".join(lab_header))
