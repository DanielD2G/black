"""Regenerate the local D3D12 resource shader fixtures with DXC."""
import os
import subprocess
import tempfile
from pathlib import Path

source = Path(__file__).with_suffix(".hlsl")
with tempfile.TemporaryDirectory() as tmp:
    header = ["// Generated from resourceviews.hlsl by resourceviews.py\n"]
    for entry, stage in [("volume_cs", "cs"), ("layer_vs", "vs"), ("layer_ps", "ps"),
                         ("sprite_vs", "vs"), ("sprite_ps", "ps")]:
        blob = Path(tmp) / f"{entry}.dxil"
        subprocess.run([os.environ.get("DXC", "dxc"), source, "-Fo", blob, "-E", entry,
                        "-T", f"{stage}_6_6", "-O3", "-Qstrip_debug", "-Qstrip_reflect"], check=True)
        data = blob.read_bytes()
        header.append(f"static const unsigned char {entry}[] = {{\n")
        for i in range(0, len(data), 32):
            header.append("    " + ",".join(map(str, data[i:i+32])) + ",\n")
        header.append("};\n")
    source.with_suffix(".h").write_text("".join(header))
