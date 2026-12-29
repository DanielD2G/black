"""Validate the six DXIL stages and their descriptor metadata on Apple Silicon."""
import os
from pathlib import Path
import struct
import subprocess as sp
import tempfile

TESTS = Path(__file__).resolve().parent
ROOT = TESTS.parents[2]
PROBES = ROOT / "probes/dxil"
TEST = ROOT / "target/tessellation/mac/tess_test"
UNBOUNDED = (1 << 32) - 1


def check_metal_buffers(words):
    # MoltenVK must see a scalar array-length index, a directly addressed
    # shared store, and an image handle loaded in the block of each fetch.
    defs = {}
    block = None
    checked = set()
    i = 5
    while i < len(words):
        n = words[i] >> 16
        op = words[i] & 0xffff
        if op == 17:
            assert words[i + 1] not in (5288, 5350), "Compute derivatives need quad lowering"
        args = words[i + 1:i + n]
        if op == 248:  # OpLabel
            block = args[0]
        elif op in (59, 61, 65, 83):  # OpVariable, OpLoad, OpAccessChain, OpCopyObject
            defs[args[1]] = (op, block, args)
        elif op == 62:  # OpStore
            assert defs[args[0]][0] == 65
            checked.add(op)
        elif op == 68 and defs[args[2]][0] != 59:  # Indexed OpArrayLength
            index = defs[args[2]][2][3]
            assert defs[index][0] == 83
            checked.add(op)
        elif op == 95:  # OpImageFetch
            assert defs[args[2]][:2] == (61, block)
            checked.add(op)
        i += n
    assert checked == {62, 68, 95}


def translate(path, stage, width=None, typed=False):
    out = path.with_suffix(".spv")
    result = sp.check_output([TEST, path, str(stage), out, "typed" if typed else "dxil"], text=True)
    channels, *rows = result.splitlines()
    if width is not None:
        assert int(channels) == width, (path, channels, width)
    bindings = [tuple(map(int, line.split())) for line in rows]
    sp.run([os.getenv("SPIRV_VAL", "spirv-val"), "--target-env", "vulkan1.1", out], check=True)
    words = struct.unpack(f"<{out.stat().st_size // 4}I", out.read_bytes())
    if path.stem == "buffers":
        check_metal_buffers(words)
    read_without_format = False
    slots = set()
    builtins = set()
    entries = []
    i = 5
    while i < len(words):
        op = words[i] & 0xffff
        if op == 71 and words[i + 2] == 11:  # OpDecorate BuiltIn
            builtins.add(words[i + 3])
        if op == 17 and words[i + 1] == 55:  # StorageImageReadWithoutFormat
            read_without_format = True
        if op == 15:  # OpEntryPoint
            entries.append((words[i + 1], words[i + 3:i + 5]))
        if op == 71:  # OpDecorate
            if words[i + 2] == 33:
                slots.add(words[i + 3])
            if words[i + 2] == 34:
                assert words[i + 3] == 0, path
        i += words[i] >> 16
    assert entries == [((4, 0, 3, 1, 2, 5)[stage], (0x6e69616d, 0))], path
    assert read_without_format == typed, path
    # VertexIndex loses BaseVertex. InstanceIndex must keep BaseInstance, since
    # an emulated divisor draws each run of instances from its first one.
    assert (42 in builtins) == (4424 in builtins) and 4425 not in builtins, path
    assert sorted(slots) == sorted(b[3] for b in bindings), (path, slots, bindings)
    return set(bindings)


def check(tmp):
    for stage, (entry, profile) in enumerate(zip(
            ["pixel", "vertex", "geometry", "hull", "domain", "compute"],
            ["ps", "vs", "gs", "hs", "ds", "cs"])):
        src = TESTS / "resources.hlsl" if stage in (2, 5) else PROBES / "tessellation.hlsl"
        path = tmp / f"{entry}.dxil"
        sp.run([os.getenv("DXC", "dxc"), src, "-Fo", path, "-E", entry, "-T", profile + "_6_6",
                "-HV", "2021", "-O3", "-Qstrip_debug", "-Qstrip_reflect", "-Vd"], check=True)
        bindings = translate(path, stage)
        if stage == 5:
            # Space 1 t2 and u8 must not collide with space 0 t2 or counter 0.
            assert {(0, 0, 2, 2, 3, 0, 2), (3, 0, 1, 129, 1, 0, 0),
                    (2, 0, 4, 148, 1, 0, 6), (1, 0, 0, 160, 1, 0, 7),
                    (4, 0, 0, 168, 1, 0, 7)} <= bindings
            assert {(b[0], b[1], b[2]) for b in bindings if b[3] >= 256} == {(0, 1, 2), (1, 0, 8)}
        else:
            assert not bindings
    for entry, width in [("rgb", 3), ("mixed", 0), ("buffers", 0)]:
        path = tmp / f"{entry}.dxil"
        sp.run([os.getenv("DXC", "dxc"), TESTS / "resources.hlsl", "-Fo", path, "-E", entry,
                "-T", "cs_6_6", "-Qstrip_reflect", "-Vd"], check=True)
        translate(path, 5, width)
    fixtures = tmp / "fixtures"
    sp.run(["python3", "-I", PROBES / "generate.py", fixtures], check=True)
    widths = {"cs_scalar": 1, "cs_typed": 2, "cs_main": 4, "cs_static60": 4, "cs_ssbo": 0}
    results = {}
    for path in fixtures.glob("*.dxil"):
        data = path.read_bytes()
        count = struct.unpack_from("<I", data, 28)[0]
        offset = next(i for i in struct.unpack_from(f"<{count}I", data, 32) if data[i:i+4] == b"DXIL")
        stage = struct.unpack_from("<H", data, offset + 10)[0]
        results[path.stem] = translate(path, stage, widths.get(path.stem))
    typed = translate(fixtures / "cs_typed.dxil", 5, 2, typed=True)
    assert typed == results["cs_typed"]
    heap = results["cs_sample"]
    assert {(0, 0, 0, 194, UNBOUNDED, 1, 2), (1, 0, 0, 195, UNBOUNDED, 1, 3),
            (3, 0, 0, 192, UNBOUNDED, 1, 0), (2, 0, 14, 158, 1, 0, 6)} <= heap


if __name__ == "__main__":
    sp.run([ROOT / "tools/build-tessellation", "mac"], check=True)
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as folder:
        check(Path(folder))
    print("DXIL graphics, compute and SM 6.6 descriptor heaps OK")
