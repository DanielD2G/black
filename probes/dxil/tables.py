"""Regenerate the local D3D12 resource shader fixtures with DXC."""
import os
import subprocess
import tempfile
from pathlib import Path

source = Path(__file__).with_suffix(".hlsl")
with tempfile.TemporaryDirectory() as tmp:
    header = ["// Generated from tables.hlsl by tables.py\n"]
    for entry, stage in [("cell_vs", "vs"), ("plain_ps", "ps"), ("array_ps", "ps"),
                         ("many_vs", "vs"), ("many_ps", "ps"), ("raw_cs", "cs")]:
        blob = Path(tmp) / f"{entry}.dxil"
        subprocess.run([os.environ.get("DXC", "dxc"), source, "-Fo", blob, "-E", entry,
                        "-T", f"{stage}_6_0", "-O3", "-Qstrip_debug", "-Qstrip_reflect"], check=True)
        data = blob.read_bytes()
        header.append(f"static const unsigned char {entry}[] = {{\n")
        for i in range(0, len(data), 32):
            header.append("    " + ",".join(map(str, data[i:i+32])) + ",\n")
        header.append("};\n")
    source.with_suffix(".h").write_text("".join(header))
