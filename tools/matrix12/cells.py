"""The cells of the matrix and the text of cells.txt, which probes/matrix12.c reads.

A cell is a key, its checks and its fields. A key never changes its meaning: who changes what a cell does gives it another
key, or two runs cannot be compared.
"""
from pathlib import Path
import struct

RT, DS, UA, HIDE, SHARE = 1, 2, 4, 8, 32  # D3D12_RESOURCE_FLAGS
LETTER = {"1D": "1", "1DA": "1", "2D": "2", "2DA": "2", "CUBE": "C", "CUBEA": "C", "3D": "3"}
FUNCS = "NEVER LESS EQUAL LESS_EQUAL GREATER NOT_EQUAL GREATER_EQUAL ALWAYS".split()
PLANES = 21, 22, 46, 47
SCENE = 10, 16, 24, 26, 28, 29, 34, 35, 41, 42, 49, 54, 56, 61, 62, 87, 91  # What engines draw to and read most.
# In the order in which they run: the last one is the most likely to end the process.
GROUPS = "caps make copy read store draw depth state clear mips alias buffer msaa sampler behave".split()


class Format:
    def __init__(self, line):
        number, self.name, parent, self.need, self.may, self.vulkan, self.image, self.buffer = line.split()[:8]
        self.id, self.parent = int(number), int(parent)
        self.need, self.may = self.need.strip("-"), self.may.strip("-")
        self.typed, self.own = "TYPELESS" not in self.name or self.id in PLANES, self.id == self.parent
        self.integer = self.name.endswith(("_UINT", "_SINT"))

    def takes(self, letter):
        return letter in self.need + self.may

    def dims(self, wanted="1D 1DA 2D 2DA CUBE CUBEA 3D"):
        return [d for d in wanted.split() if LETTER[d] in self.need]


lines = (Path(__file__).parent / "formats.txt").read_text().splitlines()
formats = {f.id: f for f in map(Format, [line for line in lines if not line.startswith("#")])}
known = [f for f in formats.values() if f.id < 100 and f.id != 89 or f.id == 115]
typed = [f for f in known if f.typed]
planes, depth, scene = ([formats[i] for i in ids] for ids in (PLANES, (20, 40, 45, 55), SCENE))
blocks = [f for f in typed if 70 <= f.id <= 84 or 94 <= f.id <= 99]
color = [f for f in typed if f not in depth + blocks + planes and f.parent != 5]
targets, stored = ([f for f in color if f.takes(letter)] for letter in "TU")
large = scene + depth + [formats[i] for i in (71, 77, 83, 95, 98)]
cells = []


def add(key, operations, **fields):
    if operations:
        cells.append((key, operations.split(), {k: v for k, v in fields.items() if v is not None}))


def bits(x):
    return hex(struct.unpack("<I", struct.pack("<f", x))[0])


def flags(i):
    """All that the level lets a texture be, over the members of a typeless format."""
    if i in (19, 20, 40, 44, 45, 55):
        return DS
    needs = "".join(f.need for f in known if i in (f.id, f.parent))
    return RT * ("T" in needs) | UA * ("U" in needs)


def caps():
    for i in (*range(133), 189, 190, 191):
        add(f"caps/{i}", "raw", res=i)
    # Name, feature, size of its structure and its first input word.
    for line in """OPTIONS 0 60|ARCHITECTURE 1 16|LEVELS 2 24|VA 6 8|MODEL 7 4 0x66|OPTIONS1 8 24|PROTECTED 10 8|ROOTS 12 4 2
            ARCHITECTURE1 16 20|OPTIONS2 18 8|CACHE 19 4|PRIORITY 20 12|OPTIONS3 21 20|EXISTING 22 4|OPTIONS4 23 12
            SERIAL 24 8|CROSS 25 8|OPTIONS5 27 12|OPTIONS6 30 20|OPTIONS7 32 8|OPTIONS8 36 4|OPTIONS9 37 24|OPTIONS10 39 8
            OPTIONS11 40 4|OPTIONS12 41 12|OPTIONS13 42 24""".replace("\n", "|").split("|"):
        name, feature, size, word = (line.split() + ["0"])[:4]
        add(f"caps/{name}", "raw", feature=feature, bytes=size, word=word)
    for level, code in (("11_0", 0xb000), ("11_1", 0xb100), ("12_0", 0xc000), ("12_1", 0xc100), ("12_2", 0xc200)):
        add(f"caps/create-{level}", "raw", level=hex(code))


def make():
    for i in (*range(1, 133), 189, 190, 191):
        add(f"make/{i}", "sizes footprints" if i in formats and i not in PLANES else "refused", res=i)


def copy():
    three = "buffer whole region"
    for f in color + depth + blocks:
        for d in f.dims("1D 2D 2DA 3D"):
            add(f"copy/{f.name}/{d}", three, res=f.id, dim=d, flags=DS * (f in depth))
    for f in known:
        if not f.typed and f.id != 5:
            add(f"copy/{f.id}/2DA/placed", three, res=f.id, dim="2DA", flags=flags(f.id), place=1)
    for f in large:
        add(f"copy/{f.name}/2D/large", three, res=f.id, dim="2D", size=1, flags=flags(f.id) | SHARE * (f in scene))
    for parent in {f.parent: 0 for f in color + blocks}:  # A ring, so that each member is a source and a destination.
        family = [f for f in color + blocks if f.parent == parent]
        for a, b in zip(family, family[1:] + family[:1]):
            if a is not b:
                add(f"copy/{a.name}>{b.name}", "cast", res=a.id, to=b.id)
    for a, b in ((71, 17), (74, 3), (77, 3), (80, 17), (83, 3), (95, 3), (98, 3)):  # One block is one texel.
        for x, y in ((a, b), (b, a)):
            add(f"copy/{formats[x].name}>{formats[y].name}", "cast", res=x, to=y)
    for a, plane, b in ((20, 0, 41), (20, 1, 62), (45, 1, 62)):
        add(f"copy/{a}.{plane}>{b}", "cast", res=a, plane=plane, to=b, flags=DS)
        add(f"copy/{b}>{a}.{plane}", "cast", res=b, to=a, toplane=plane)


def clear():
    for f in targets:
        view = dict(view=f.id, how="rtv", flags=RT)
        add(f"clear/{f.name}/2DA/rtv", "full rect", res=f.id, dim="2DA", **view)
        if f in scene:  # Black keeps each slice of an array with one mip as a surface of its own.
            add(f"clear/{f.name}/2DA1/rtv", "full rect", res=f.id, dim="2DA", mips=1, **view)
        if "3" in f.need:
            add(f"clear/{f.name}/3D/rtv", "slice", res=f.id, dim="3D", **view)
        if not f.own:
            add(f"clear/{f.parent}.{f.name}/2DA/rtv", "full rect", res=f.parent, dim="2DA", **view)
    for f in depth:
        for res in (f.id, f.parent):
            for name, dim, mips in (("1D", "1D", None), ("2DA", "2DA", None), ("2DA1", "2DA", 1)):
                add(f"clear/{res}.{f.name}/{name}/dsv", "depth rect" + " stencil both" * (f.id in (20, 45)), res=res,
                    view=f.id, dim=dim, mips=mips, how="dsv", flags=DS)
    for f in stored:
        view = dict(view=f.id, how="uav", flags=UA)
        steps = "uint" + " float" * (not f.integer)
        for d in ("2DA", "3D") + ("BUFFER",) * f.takes("b"):
            add(f"clear/{f.name}/{d}/uav", steps, res=f.id, dim=d, **view)
        if not f.own:
            add(f"clear/{f.parent}.{f.name}/2DA/uav", steps, res=f.parent, dim="2DA", **view)


def reads(f, dim):
    flat, volume = dim in ("1D", "1DA"), dim == "3D"
    steps = ["load"] * (not dim.startswith("CUBE")) + ["point", "linear"] * f.takes("S")
    steps += ["gather"] * (f.takes("G") and not flat and not volume)
    steps += (["compare"] + ["gathercmp"] * (not flat)) * (f.takes("P") and not volume)
    return " ".join(steps)


def read():
    for f in planes:
        for d in f.dims():
            add(f"read/{f.parent}.{f.name}/{d}", reads(f, d), res=f.parent, view=f.id, dim=d, flags=DS)
    for f in color + blocks:
        for d in f.dims():
            add(f"read/{f.name}/{d}", reads(f, d), res=f.id, view=f.id, dim=d)
        for d in f.dims("2D CUBE 3D") * (not f.own):
            add(f"read/{f.parent}.{f.name}/{d}/placed", reads(f, d), res=f.parent, view=f.id, dim=d,
                flags=flags(f.parent), place=1)
        if f in large:
            add(f"read/{f.name}/2D/large", reads(f, "2D"), res=f.id, view=f.id, dim="2D", size=1,
                flags=flags(f.id) | SHARE * (f in scene))
    for f in planes + [f for f in large if f not in depth]:  # A table without an end instead of one of ten views.
        res = f.parent if f in planes else f.id
        add(f"read/{res}.{f.name}/2D/open", "load", res=res, view=f.id, dim="2D", open=1, flags=DS * (f in planes))

    def view(name, res, form, dim, steps="load", order="rgba", **fields):
        code = sum("rgba01".index(c) << 3 * i for i, c in enumerate(order)) | 0x1000
        add(f"read/view/{name}", steps, res=res, view=form, dim=dim, map=code, **fields)
    for name, res, form, order in (("map-abgr", 28, 28, "abgr"), ("map-rrr1", 28, 28, "rrr1"), ("map-0", 28, 28, "0000"),
                                   ("map-1", 28, 28, "1111"), ("map-a8", 65, 65, "aaaa"), ("map-bgrx", 88, 88, "bgra"),
                                   ("map-r8-g", 61, 61, "gggg"), ("map-depth", 44, 46, "rrr1")):
        view(name, res, form, "2D", order=order, flags=DS * (res == 44))
    view("mip1", 28, 28, "2D", vmip=1, vmips=1)
    view("mip1-2", 28, 28, "2D", vmip=1, vmips=2)
    view("lod-clamp", 28, 28, "2D", "point", clamp=bits(2))
    view("slice1", 28, 28, "2DA", vslice=1, vcount=1)
    view("slice1-2", 28, 28, "2DA", vslice=1, vcount=2)
    view("slice-of-cube", 28, 28, "CUBEA", vdim="2DA", vslice=7, vcount=2)
    view("cube-of-array", 28, 28, "CUBEA", "point", vslice=6, vcount=1)
    view("cube-at-face-3", 28, 28, "CUBEA", "point", vslice=3, vcount=1)
    view("array-of-1", 28, 28, "2D", vdim="2DA", vcount=1)
    view("2d-of-array", 28, 28, "2DA", vdim="2D")
    view("3d-mip1", 28, 28, "3D", vmip=1, vmips=1)
    for name, res, dim, mips in (("cube-target", 28, "CUBE", None), ("cube-target-1mip", 28, "CUBE", 1),
                                 ("cube-typeless-1mip", 27, "CUBE", 1), ("cubes-target-1mip", 28, "CUBEA", 1),
                                 ("array-target", 28, "2DA", None), ("array-target-1mip", 28, "2DA", 1)):
        view(name, res, 28, dim, "point", mips=mips, flags=RT)
    for a, b in ((28, 29), (29, 28), (87, 91), (91, 87), (71, 72), (98, 99), (35, 36), (41, 42)):
        view(f"cast-{a}-{b}", a, b, "2D")


def store():
    for f in stored:
        steps = "store" + " load" * f.takes("R")
        for d in f.dims("1D 1DA 2D 2DA 3D"):  # Arrays and volumes write to mip 1.
            add(f"store/{f.name}/{d}", steps, res=f.id, view=f.id, dim=d, flags=UA, vmip=int(d in ("2DA", "3D")))
        for d in ("2D", "3D") * (not f.own):
            add(f"store/{f.parent}.{f.name}/{d}/placed", steps, res=f.parent, view=f.id, dim=d, flags=flags(f.parent) | UA,
                place=1)
        if f in scene:
            add(f"store/{f.name}/2D/large", steps, res=f.id, view=f.id, dim="2D", flags=flags(f.id) | UA | SHARE, size=1)
    for i in (10, 26, 41):
        add(f"store/{formats[i].name}/3D/slices2-4", "store load", res=i, view=i, dim="3D", vslice=2, vcount=3, flags=UA)
    for i in (41, 42, 43):
        for parent in (23, 27, 33, 90, 92):
            for name, more in (("words", 0), ("words-target", RT)):
                add(f"store/{parent}.{formats[i].name}/2D/{name}", "store load", res=parent, view=i, dim="2D", flags=UA | more)
        for d in ("1D", "2D", "2DA", "3D"):
            add(f"store/{formats[i].name}/{d}/atomic", "exchange" + " add min max and or xor compare" * (i != 41), res=i,
                view=i, dim=d, flags=UA)


def buffer():
    for f in typed:
        if "b" in f.need:
            add(f"buffer/{f.name}/srv", "at0 at1 at3", view=f.id, kind="typed")
        if "b" in f.need and f in stored:
            add(f"buffer/{f.name}/uav", "store" + " load" * f.takes("R"), view=f.id, kind="written")
        if f.id in (42, 43):
            add(f"buffer/{f.name}/atomic", "add exchange compare", view=f.id, kind="atomic")
        if f.takes("v"):
            add(f"buffer/{f.name}/vertex", "fetch", view=f.id, kind="vertex")
    for rate in (1, 2):
        add(f"buffer/vertex/instance-{rate}", "fetch", view=2, kind="vertex", step=rate, startinstance=3)
    for base in (3, -3):
        add(f"buffer/vertex/base{base:+}", "fetch", view=2, kind="vertex", base=base, startindex=3)
    add("buffer/vertex/first", "fetch", view=2, kind="vertex", startvertex=5)
    for name, form, at in (("u16", 57, 0), ("u16-at2", 57, 2), ("u32", 42, 0), ("u32-at4", 42, 4)):
        add(f"buffer/index/{name}", "fetch", view=form, kind="index", at=at)
    for stride in (4, 8, 12, 16, 20, 28, 48, 64):
        for kind in ("srv", "uav"):
            add(f"buffer/structured{stride}/{kind}", "at0 at1 at3", stride=stride, kind=f"structured-{kind}")
    for name, steps in (("raw-srv", "at0 at16 at48"), ("raw-uav", "at0 at16 at48"), ("root-srv", "at0 at4 at12"),
                        ("root-uav", "at0 at4 at12"), ("root-cbv", "at0 at256 at768"), ("counter", "append consume"),
                        ("vertices-past-end", "fetch"), ("vertices-stride0", "fetch")):
        add(f"buffer/{name}", steps, kind=name)
    for kind, how, stride in (("typed", "raw", 4), ("typed", "structured", 4), ("raw", "typed", 4), ("raw", "structured", 12),
                              ("structured", "raw", 12), ("structured", "typed", 4)):  # A view that the shader declares as another.
        add(f"buffer/{kind}-as-{how}{stride}", "at0", view=42, kind=kind, how=how, stride=stride)


def draw():
    for f in targets:
        steps = "write" + " blend" * (f.takes("B") and not f.integer)
        for name, dim, more in (("2D", "2D", {}), ("2DA/mip1-slice1", "2DA", dict(vmip=1, vslice=1))):
            add(f"draw/{f.name}/{name}", steps, res=f.id, view=f.id, dim=dim, flags=RT, **more)
        if "3" in f.need:
            add(f"draw/{f.name}/3D/slice1", steps, res=f.id, view=f.id, dim="3D", vslice=1, flags=RT)
        if not f.own:
            add(f"draw/{f.parent}.{f.name}/2D/placed", steps, res=f.parent, view=f.id, dim="2D", flags=flags(f.parent), place=1)
        if f in scene:
            add(f"draw/{f.name}/2DA1/slice1", steps, res=f.id, view=f.id, dim="2DA", mips=1, vslice=1, flags=RT)
            add(f"draw/{f.name}/2D/large", steps, res=f.id, view=f.id, dim="2D", flags=flags(f.id) | SHARE, size=1)
    # The formats of the pipeline, 0 for UNKNOWN, and what the list binds there. Nothing says "own", its own target.
    for name, form, binds in (
            ("gbuffer", (28, 24, 10), ""), ("8xRGBA8", (28,) * 8, ""), ("8xRGBA16F", (10,) * 8, ""),
            ("mixed8", (10, 42, 28, 38, 41, 62, 26, 34), ""), ("null-101", (28, 0, 28), "own none own"),
            ("null-011", (0, 28, 28), "none own own"), ("null-1001", (28, 0, 0, 10), "own none none own"),
            ("null-10000001", (28, 0, 0, 0, 0, 0, 0, 28), "own none none none none none none own"),
            ("null-descriptor", (28, 28), "own none"), ("unwritten-descriptor", (28, 28), "own unwritten"),
            ("two-sizes", (28, 28), "own half"), ("two-slices", (28, 28), "own slice"), ("two-mips", (28, 28), "own mip"),
            ("more-than-pso", (28,), "own own"), ("fewer-than-pso", (28, 28), "own"), ("other-format", (28,), "bgra")):
        bound = len(binds.split())
        add(f"draw/mrt/{name}", "write", n=len(form), bound=bound if bound not in (0, len(form)) else None, **{f"rt{i}": f for i, f in enumerate(form)},
            **{f"bind{i}": bind for i, bind in enumerate(binds.split())})


def state():
    """Pipelines on a board of 3 x 3 squares, with depth below, equal and above by column and stencil the same by row."""
    def pso(key, steps="color", **fields):
        add(f"state/{key}", steps, **fields)
    factors = """ZERO ONE SRC_COLOR INV_SRC_COLOR SRC_ALPHA INV_SRC_ALPHA DEST_ALPHA INV_DEST_ALPHA DEST_COLOR INV_DEST_COLOR
        SRC_ALPHA_SAT - - BLEND_FACTOR INV_BLEND_FACTOR SRC1_COLOR INV_SRC1_COLOR SRC1_ALPHA INV_SRC1_ALPHA""".split()
    alpha = {3: 5, 4: 6, 9: 7, 10: 8, 16: 18, 17: 19}  # An alpha factor cannot name a color.
    for i, name in enumerate(factors, 1):
        if name != "-":
            dual = "dual" if i > 15 else None
            pso(f"blend/src-{name}", blend0=1, src0=i, dst0=2, srca0=alpha.get(i, i), dsta0=2, ps=dual)
            # S + (1-S)D equals (1-D)S + D. Leave S out to tell these two apart.
            src = 1 if i == 4 else 2
            pso(f"blend/dst-{name}", blend0=1, src0=src, dst0=i, srca0=src, dsta0=alpha.get(i, i), ps=dual)
    pso("blend/src-SRC_ALPHA_SAT-low", blend0=1, src0=11, dst0=2, srca0=11, dsta0=2, dest=10)
    pso("blend/dst-SRC_ALPHA_SAT-low", blend0=1, src0=2, dst0=11, srca0=2, dsta0=11, dest=10)
    for i, name in enumerate("ADD SUBTRACT REV_SUBTRACT MIN MAX".split(), 1):
        pso(f"blend/op-{name}", blend0=1, src0=5, dst0=6, op0=i, srca0=2, dsta0=6, opa0=i)
    for mask in range(16):
        pso(f"blend/mask-{mask}", mask0=mask)
    four = dict(n=4, ind=1, ps="eight", rt0=10, rt1=10, rt2=10, rt3=10)
    pso("blend/independent4", blend0=1, src0=2, dst0=2, blend1=0, blend2=1, src2=5, dst2=6, blend3=1, src3=2, dst3=2, op3=5,
        opa3=5, **four)
    pso("blend/independent-masks", mask0=15, mask1=7, mask2=8, mask3=0, **four)
    for count in (1, 2, 4):
        pso(f"blend/coverage-{count}x", "coverage", a2c=1, count=count, shape="full", ps="faded")
    pso("blend/dual-over-write", ps="dual")
    for i in (30, 62):
        pso(f"blend/logic-xor-{formats[i].name}", rt0=i, logic=1, logicop=10, ps="plain-u")
    for i, name in enumerate(FUNCS, 1):
        for write, end in ((1, "write"), (0, "keep")):
            pso(f"depth/{name}-{end}", "color depth", ds=40, depth=1, zwrite=write, zfunc=i)
    for f, i in [(f, i) for f in depth if f.id != 40 for i in (2, 7)]:
        pso(f"depth/{f.name}-{FUNCS[i - 1]}", "color depth", ds=f.id, depth=1, zwrite=1, zfunc=i)
    pso("depth/off-with-write", "color depth", ds=40, depth=0, zwrite=1, zfunc=2)
    for clip, i in ((0, 40), (0, 55), (1, 40)):
        pso(f"depth/clip-{clip}-{formats[i].name}", "color depth", ds=i, depth=1, zwrite=1, zfunc=8, clip=clip, outside=1)

    def stencil(key, ds=20, sread=255, swrite=255, **fields):
        pso(f"stencil/{key}", "color stencil", ds=ds, stencil=1, sread=sread, swrite=swrite, ref=0x5a, **fields)
    for i, name in enumerate(FUNCS, 1):
        stencil(f"func-{name}", sfunc=i, spass=3)
    for i, name in enumerate("KEEP ZERO REPLACE INCR_SAT DECR_SAT INVERT INCR DECR".split(), 1):
        for where in ("sfail", "szfail", "spass"):
            stencil(f"{where}-{name}", depth=1, zfunc=2, sfunc=3 if where == "sfail" else 8, **{where: i})
    stencil("two-sided", spass=4, bpass=5, flip=1)
    stencil("two-sided-func", sfunc=7, bfunc=3, spass=3, bpass=3, flip=1)
    for name, look, write in (("read-mask", 0xf0, 255), ("write-mask", 255, 0x0f), ("masks-both", 0x3c, 0xc3)):
        stencil(name, sread=look, swrite=write, sfunc=3, spass=3, sfail=6)
    for where in ("spass", "sfail", "szfail"):
        stencil(f"D24S8-{where}", ds=45, depth=1, zfunc=2, sfunc=3 if where == "sfail" else 8, **{where: 3})
    stencil("D24S8-func", ds=45, sfunc=7, spass=3)
    pso("stencil/without-stencil-format", ds=40, stencil=1, sfunc=3)
    pso("raster/wire-list", "edges", fill=2)
    pso("raster/wire-strip", "edges", fill=2, draw=5)
    for cull, name in enumerate(("none", "front", "back"), 1):
        for ccw, end in enumerate(("cw", "ccw")):
            pso(f"raster/cull-{name}-{end}", cull=cull, ccw=ccw, flip=1)
    on = dict(depth=1, zwrite=1, zfunc=8, shape="slope")
    for f in depth:
        for name, bias, slope, clamp in (("constant", 64, 0, 0), ("negative", -64, 0, 0), ("slope", 0, 2, 0),
                                         ("clamp", 1 << 20, 4, .001), ("clamp-negative", -(1 << 20), -4, -.001)):
            pso(f"bias/{f.name}-{name}", "depth", ds=f.id, bias=bias, slope=bits(slope), clamp=bits(clamp), n=0, ps="none", **on)
    for name, clamp in (("with-color", 0), ("with-color-clamp", .001)):
        pso(f"bias/{name}", "color depth", ds=40, bias=1000, slope=bits(1), clamp=bits(clamp), **on)
    for ms, aa in ((0, 0), (0, 1), (1, 0), (1, 1)):
        pso(f"raster/line-ms{ms}-aa{aa}", "row", topo=2, draw=2, ms=ms, aa=aa)
    pso("raster/triangle-ms1", ms=1)
    pso("raster/triangle-aa1", aa=1)
    pso("raster/conservative", conservative=1)
    pso("raster/forced-1", forced=1)
    pso("raster/forced-4", "painted", forced=4, n=0, ps="paint")
    for clip in (1, 0):
        pso(f"raster/clip-distance-{clip}", "half", shape="clipped", clip=clip)
    for name, mask in (("0", 0), ("5", 5), ("high", 0xfffffff0)):
        pso(f"raster/sample-mask-{name}", "samples", smask=mask, count=4)
    for name, kind, topology in (("POINTLIST", 1, 1), ("LINELIST", 2, 2), ("LINESTRIP", 2, 3), ("TRIANGLELIST", 3, 4),
                                 ("TRIANGLESTRIP", 3, 5), ("LINELIST_ADJ", 2, 10), ("LINESTRIP_ADJ", 2, 11),
                                 ("TRIANGLELIST_ADJ", 3, 12), ("TRIANGLESTRIP_ADJ", 3, 13)):
        pso(f"topology/{name}", "marks", topo=kind, draw=topology)
    for name, kind, topology, strip, index in (
            ("cut16-triangles", 3, 5, 1, 57), ("cut32-triangles", 3, 5, 2, 42), ("cut16-lines", 2, 3, 1, 57),
            ("cut32-lines", 2, 3, 2, 42), ("cut-set-on-list", 3, 4, 1, 57), ("no-cut-ffff", 3, 5, 0, 57)):
        pso(f"topology/{name}", "marks", topo=kind, draw=topology, strip=strip, index=index)
    for f in depth:
        for name, shader in (("no-ps", "none"), ("ps-discard", "hole")):
            pso(f"depth-only/{f.name}-{name}", "depth", ds=f.id, depth=1, zwrite=1, zfunc=7, n=0, ps=shader)
        if f.id in (20, 45):
            pso(f"depth-only/{f.name}-stencil", "stencil", ds=f.id, stencil=1, ref=0x5a, spass=3, n=0, ps="none")
    pso("depth-only/no-write", "depth", ds=40, depth=1, zwrite=0, zfunc=7, n=0, ps="none")
    pso("depth-only/no-target-uav", "painted", n=0, ps="paint")
    pso("pass/gbuffer", "color depth stencil", ds=20, depth=1, zwrite=1, zfunc=7, stencil=1, ref=0x5a, spass=3, n=3, rt0=28,
        rt1=24, rt2=10, shape="clipped", ps="gbuffer")
    pso("pass/sky-equal", "color depth", ds=20, depth=1, zwrite=0, zfunc=3)
    pso("pass/reversed-range", "color depth", port="reversed-range", shape="full", ds=40, depth=1, zwrite=1, zfunc=8)
    for name in ("offset-viewport", "fraction-viewport", "small-scissor", "empty-scissor", "two-viewports"):
        pso(f"pass/{name}", port=name, shape="full")
    for name in ("stream-graphics", "stream-compute", "cached-blob", "library"):
        pso(f"create/{name}", by=name)
    pso("create/stream-depth-only", "depth", by="stream-depth-only", ds=40, depth=1, zwrite=1, zfunc=7, n=0, ps="none")


def procedures():
    """Cells that the probe knows by the last word of their key."""
    steps = """clear-load draw-load draw-point draw-compare readonly-dsv-srv array5-compare mip1-dsv-srv cube-compare to-buffer
        from-buffer image-to-image discard-clear minmax-pyramid deny-srv""".split()
    stencil = """stencil-load-cs stencil-load-ps stencil-to-buffer stencil-from-buffer readonly-depth-write-stencil
        decal-stencil-test one-plane-copy both-planes-srv""".split()
    for f in depth:
        for step in steps + stencil * (f.id in (20, 45)):
            add(f"depth/{f.name}/{step}", "value", view=f.id)
    for name in """null-before null-both committed2 placed1 small-heap heap-0 heap-44 heap-84 reuse-after-release
            written-out-of-order""".split():
        add(f"alias/{name}", "value")
    for name in "static-border static-mirror-once static-min heap-2048".split():
        add(f"sampler/{name}", "value")
    for name in """clear-uav-outside-heap discard-wrong-state discard-in-compute depth-on-without-dsv existing-heap
            unwritten-srv-unused descriptor-after-record heap-1000000 two-heaps-1000000 split-barrier
            barrier-from-wrong-state barrier-to-same-state empty-draw empty-dispatch zero-instances empty-rects
            copy-zero-bytes map-null-range release-after-execute same-pso-twice root-signature-again viewport-zero
            draw-without-vertices target-as-unused-srv compute-queue copy-queue indirect-dispatch indirect-draw-count0
            predication write-immediate null-uav-barrier depth-bounds-default sample-positions-none stream-targets-none
            shading-rate-1x1 view-mask-1""".split():
        add(f"behave/{name}", "value")


def msaa():
    for f in targets + depth:
        for count in (2, 4):
            if f in depth:
                add(f"msaa/{f.name}/{count}x", "load min max", res=f.parent, view=f.id, count=count, flags=DS)
                continue
            resolve = " resolve" * f.takes("V")
            add(f"msaa/{f.name}/{count}x", "clear" + resolve, res=f.id, count=count, flags=RT)
            if f in scene:  # Another value in every sample.
                add(f"msaa/{f.name}/{count}x/samples", "load" + resolve, res=f.id, count=count, flags=RT)
    for i in (28, 10, 41):
        for mode in ("average", "min", "max"):
            add(f"msaa/{formats[i].name}/region-{mode}", "resolve", res=i, count=4, flags=RT, mode=mode)
    add("msaa/R8G8B8A8_UNORM/array", "resolve", res=28, count=4, flags=RT, dim="2DA")
    add("msaa/27.R8G8B8A8_UNORM>29", "resolve", res=27, view=28, to=29, count=4, flags=RT)
    add("msaa/R8G8B8A8_UNORM/8x", "resolve", res=28, count=8, flags=RT)


def mips():
    for f in [f for f in scene if f in stored and not f.integer]:
        for d in ("2D", "CUBE") + ("3D",) * (f.id in (10, 41)):
            add(f"mips/{f.name}/{d}/compute", "chain", res=f.id, view=f.id, dim=d, flags=UA)
    for i in (10, 26, 28, 29):
        add(f"mips/{formats[i].name}/2D/draw", "chain", res=i, view=i, dim="2D", flags=RT)
    add("mips/27.R8G8B8A8_UNORM_SRGB>28/2D/compute", "chain", res=27, view=29, to=28, dim="2D", flags=RT | UA)
    for i in (41, 16):
        add(f"mips/{formats[i].name}/2D/minmax", "chain", res=i, view=i, dim="2D", flags=UA)


def alias():
    # Two resources at the same place of a heap: format, dimension, width, height and flags of each.
    for name, a, b, at in (
            ("same", "28 2D 16 16 1", "28 2D 16 16 1", 0), ("28-87", "28 2D 16 16 1", "87 2D 16 16 1", 0),
            ("10-28", "10 2D 32 32 1", "28 2D 64 32 1", 0), ("26-10", "26 2D 16 16 4", "10 2D 16 16 1", 0),
            ("24-41", "24 2D 16 16 1", "41 2D 16 16 4", 0), ("28-40", "28 2D 16 16 1", "40 2D 16 16 2", 0),
            ("20-40", "20 2D 16 16 2", "40 2D 16 16 2", 0), ("28-98", "28 2D 16 16 4", "98 2D 32 32 0", 0),
            ("buffer-28", "0 BUFFER 65536 1 4", "28 2D 16 16 4", 0), ("at-64k", "28 2D 16 16 1", "28 2D 16 16 1", 65536),
            ("large", "28 2D 512 512 5", "10 2D 512 512 5", 0)):
        both = {part + side: value for side, words in (("0", a), ("1", b))
                for part, value in zip(("res", "dim", "w", "h", "flags"), words.split())}
        for how in ("clear", "discard-draw", "copy"):
            add(f"alias/{name}/{how}", "second first-again", **both, at=at, step=how, place=1)


def sampler():
    def one(key, filter=0, address=3, compare=0, border=(0, 0, 0, 0), aniso=1, bias=0, low=0, high=1000, view=28, **more):
        add(f"sampler/{key}", "value", filter=hex(filter), address=address, compare=compare, aniso=aniso, bias=bits(bias),
            low=bits(low), high=bits(high), view=view, **more, **{f"border{i}": bits(x) for i, x in enumerate(border)})
    for name, code in (("point", 0), ("linear", 0x15), ("linear-mip-point", 0x14), ("aniso2", 0x55), ("aniso16", 0x55),
                       ("min-point", 0x100), ("min-linear", 0x115), ("max-point", 0x180), ("max-linear", 0x195)):
        one(f"filter/{name}", code, aniso=int(name[5:]) if name.startswith("aniso") else 1)
    for i, name in enumerate(FUNCS, 1):
        one(f"compare/{name}", 0x80, compare=i, view=41)
    for n in (2, 16):
        one(f"filter/aniso{n}-levels", 0x55, aniso=n, ratio=8)
    one("filter/linear-point", 0x10)
    one("filter/point-linear", 0x04)
    for i in (2, 7):
        one(f"compare-linear/{FUNCS[i - 1]}", 0x94, compare=i, view=41)
    one("address/wrap-clamp", 0x15, 1, addressv=3)
    one("address/clamp-mirror", 0x15, 3, addressv=2)
    one("address/wrap-clamp-mirror", 0, 1, addressv=3, addressw=2, dim="3D")
    for i, name in enumerate(("wrap", "mirror", "clamp", "border", "mirror-once"), 1):
        one(f"address/{name}", 0x15, i)
    for name, border, view in (("0000", (0, 0, 0, 0), 28), ("0001", (0, 0, 0, 1), 28), ("1111", (1, 1, 1, 1), 28),
                               ("1110", (1, 1, 1, 0), 28), ("custom", (.2, .4, .6, .8), 28), ("hdr", (4, 2, 1, 1), 10),
                               ("depth24", (1, 1, 1, 1), 46), ("depth32", (1, 1, 1, 1), 41)):
        one(f"border/{name}", 0, 4, 0, border, view=view)
    one("border/compare", 0x80, 4, 7, view=41)
    for name, more in (("bias+1", dict(bias=1)), ("bias-1", dict(bias=-1)), ("low1", dict(low=1)), ("high1", dict(high=1)),
                       ("widest", dict(low=-3.402823466e38, high=3.402823466e38))):
        one(f"lod/{name}", 0x15, **more)


for group in (caps, make, copy, read, store, draw, procedures, state, clear, mips, alias, buffer, msaa, sampler):
    group()
cells.sort(key=lambda cell: GROUPS.index(cell[0].split("/")[0]))


def quick(key):
    """The part that a Mac checks every time and that a tablet runs first."""
    group, form = key.split("/")[:2]
    form = form.split(">")[0]
    if group not in ("copy", "read", "store", "draw", "clear", "buffer", "msaa") or form[:3] in ("20.", "45."):
        return True
    names = {f.name for f in large + planes} | {str(f.parent) for f in large}
    return form.split(".")[-1] in names or not (form.isdigit() or any(f.name in form for f in known))


def text(chosen, alone=(), seconds=60, spoil=0):
    """cells.txt for one process. The cells of `alone` go first, with a batch for each, after a stop in one of them."""
    lines = [f"seconds {seconds}", f"spoil {spoil}"] + [f"format {f.id} {f.name} {f.parent}" for f in formats.values()]
    for batch, part in ((1, alone), (32, chosen)):
        lines.append(f"batch {batch}")
        lines += [" ".join([key, ",".join(steps), *(f"{k}={v}" for k, v in fields.items())]) for key, steps, fields in part]
    return "\n".join(lines) + "\n"
