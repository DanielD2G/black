"""Regenerate the shaders of probes/half12.c with DXC, its path in DXC, and one with DXC 1.7.2212 in DXC_2212."""
import os
import subprocess
import tempfile
from pathlib import Path

folder = Path(__file__).parent
native = ["half.hlsl", "-enable-16bit-types"]
entries = [(name, "cs_6_2", native) for name in
           ("floats", "narrow", "integers", "memory", "lengths", "constants", "waves", "paint", "look")]
# The heap of Shader Model 6.6 finds the same views without a table.
entries += [(f"{name}_heap", "cs_6_6", [*native, "-DHEAP"]) for name in
            ("floats", "memory", "lengths", "waves", "paint", "look")]
entries += [("corner", "vs_6_2", native), ("shade", "ps_6_2", native), ("spread", "gs_6_2", native)]
entries += [(f"{name}_wide", f"{stage}_6_2", [*native, "-DWIDE"]) for name, stage in
            (("knot", "vs"), ("pull", "hs"), ("place", "ds"), ("shade", "ps"))]
entries += [(name, profile, ["min16.hlsl"]) for name, profile in
            (("minimum", "cs_6_0"), ("leastcorner", "vs_6_0"), ("least", "ps_6_0"))]
# Later compilers always load a whole row of constants.
entries += [("alone", "cs_6_2", [*native, "-no-legacy-cbuf-layout"])]
with tempfile.TemporaryDirectory() as tmp:
    header = ["// Generated from half.hlsl and min16.hlsl by half.py\n"]
    for name, profile, source in entries:
        blob = Path(tmp) / f"{name}.dxil"
        compiler = os.environ["DXC_2212"] if name == "alone" else os.environ.get("DXC", "dxc")
        subprocess.run([compiler, "-Fo", blob, "-E", name.split("_")[0], "-T", profile, "-O3",
                        "-Qstrip_debug", "-Qstrip_reflect", folder / source[0], *source[1:]], check=True)
        data = blob.read_bytes()
        header.append(f"static const unsigned char {name}[] = {{\n")
        for i in range(0, len(data), 32):
            header.append("    " + ",".join(map(str, data[i:i+32])) + ",\n")
        header.append("};\n")
    (folder / "half.h").write_text("".join(header))
