"""Assemble small DXBC programs for the Windows D3D11 and D3D12 probes."""

from math import sin
from pathlib import Path
from struct import pack, unpack
import sys

only12 = sys.argv[1:2] == ["--d3d12"]
if only12:
    del sys.argv[1]
    if len(sys.argv) != 2:
        raise SystemExit("expected one D3D12 header path")


def words(*values):
    return pack(f"<{len(values)}I", *values)


def checksum(data):
    # DXBC uses MD5 compression with a length word before the final partial block.
    mask = (1 << 32) - 1
    size = len(data)
    prefix = size & ~63
    tail = data[prefix:] + b"\x80"
    padded = data[:prefix]
    if len(tail) > 56:
        padded += tail.ljust(64, b"\0")
        tail = b""
    padded += words(size * 8) + tail.ljust(56, b"\0") + words(size * 2 + 1)
    state = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476]
    shifts = [(7, 12, 17, 22), (5, 9, 14, 20), (4, 11, 16, 23), (6, 10, 15, 21)]
    for offset in range(0, len(padded), 64):
        block = unpack("<16I", padded[offset : offset + 64])
        a, b, c, d = state
        for i in range(64):
            phase = i // 16
            f, k = (
                ((b & c) | (~b & d), i),
                ((d & b) | (~d & c), i * 5 + 1),
                (b ^ c ^ d, i * 3 + 5),
                (c ^ (b | ~d), i * 7),
            )[phase]
            s = shifts[phase][i % 4]
            value = (a + f + int(abs(sin(i + 1)) * (1 << 32)) + block[k % 16]) & mask
            rotated = ((value << s) | (value >> (32 - s))) & mask
            a, b, c, d = d, (b + rotated) & mask, b, c
        state = [(x + y) & mask for x, y in zip(state, (a, b, c, d))]
    return words(*state)


def signature(elements, inputs, precise=False):
    # The longer layout has a stream first and the minimum precision last.
    start = 8 + (32 if precise else 24) * len(elements)
    entries = words(len(elements), 8)
    names = bytearray()
    for register, (name, system, *lanes) in enumerate(elements):
        mask = lanes[0] if lanes else 15
        used = lanes[1] if len(lanes) > 1 and lanes[1] is not None else (mask if inputs else 15 ^ mask)
        component = lanes[2] if len(lanes) > 2 else (1 if system in (4, 6, 8) else 3)
        if len(lanes) > 3:
            register = lanes[3]
        entry = words(
            start + len(names), register if name == "SV_Target" else 0, system, component, register, mask | (used << 8)
        )
        entries += words(0) + entry + words(lanes[4] if len(lanes) > 4 else 0) if precise else entry
        names += name.encode("ascii") + b"\0"
    return entries + names + b"\0" * (-len(names) % 4)


def instruction(op, *args):
    return words(op | ((len(args) + 1) << 24), *args)


def program(stage, inputs, outputs, code, model=0x40, root=()):
    # One value with minimum precision is enough for the longer layout in both.
    precise = any(len(element) > 6 for element in inputs + outputs)
    parts = [
        (b"ISG1" if precise else b"ISGN", signature(inputs, True, precise)),
        (b"OSG1" if precise else b"OSGN", signature(outputs, False, precise)),
        (b"SHEX" if model >= 0x50 else b"SHDR", words(stage << 16 | model, 2 + len(code) // 4) + code),
    ]
    if root:
        parts.append((b"RTS0", words(*root)))
    return container(parts)


def container(parts):
    offsets = []
    chunks = bytearray()
    for kind, data in parts:
        offsets.append(32 + 4 * len(parts) + len(chunks))
        chunks += kind + words(len(data)) + data
    length = 32 + 4 * len(parts) + len(chunks)
    body = words(1, length, len(parts), *offsets) + chunks
    return b"DXBC" + checksum(body) + body


def dst(file, index, mask=15):
    return (0x100002 | (file << 12) | (mask << 4), index)


def src(file, index, swizzle=0xE4):
    return (0x100006 | (file << 12) | (swizzle << 4), index)


def literal(*floats):
    return (0x4002, *unpack("<4I", pack("<4f", *floats)))


TEMP, INPUT, OUTPUT = 0, 1, 2
MOV, MUL, ADD, RET = 54, 56, 0, 62
position, color = ("POSITION", 0), ("COLOR", 0)
color_vs = (
    1,
    [position, color],
    [("SV_Position", 1), color],
    instruction(95, *dst(INPUT, 0))
    + instruction(95, *dst(INPUT, 1))
    + instruction(103, *dst(OUTPUT, 0), 1)
    + instruction(101, *dst(OUTPUT, 1))
    + instruction(MOV, *dst(OUTPUT, 0), *src(INPUT, 0))
    + instruction(MOV, *dst(OUTPUT, 1), *src(INPUT, 1))
    + instruction(RET),
)


def tinted(inputs, register):
    return (
        0,
        inputs,
        [("SV_Target", 0)],
        instruction(98 | (2 << 11), *dst(INPUT, register))
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(104, 1)
        + instruction(MUL, *dst(TEMP, 0), *src(INPUT, register), *literal(0.75, 0.5, 1.0, 1.0))
        + instruction(ADD, *dst(OUTPUT, 0), *src(TEMP, 0), *literal(0.125, 0.25, 0.0, 0.0))
        + instruction(RET),
    )


color_ps = tinted([color], 0)


def registers(sparse):
    rows = [31] if sparse else range(1, 32)
    values = [(f"VALUE{i}", 0, 15, None, 3, i) for i in rows]
    interface = [("SV_Position", 1)] + values
    vs = instruction(95, *dst(INPUT, 0)) + instruction(95, *dst(INPUT, 1))
    vs += instruction(103, *dst(OUTPUT, 0), 1)
    ps = instruction(100 | (4 << 11), *dst(INPUT, 0), 1)
    for i in rows:
        vs += instruction(101, *dst(OUTPUT, i))
        ps += instruction(98 | (2 << 11), *dst(INPUT, i))
    vs += instruction(MOV, *dst(OUTPUT, 0), *src(INPUT, 0))
    ps += instruction(101, *dst(OUTPUT, 0)) + instruction(101, 0xc001) + instruction(104, 1)
    ps += instruction(MOV, 0xc001, *src(INPUT, 0, 0xaa))
    for i in rows:
        vs += instruction(MUL, *dst(OUTPUT, i), *src(INPUT, 1), *literal(*([i] * 4)))
        if i == rows[0]:
            ps += instruction(MOV, *dst(TEMP, 0), *src(INPUT, i))
        else:
            ps += instruction(ADD, *dst(TEMP, 0), *src(TEMP, 0), *src(INPUT, i))
    ps += instruction(MUL, *dst(OUTPUT, 0), *src(TEMP, 0), *literal(*([1 / sum(rows)] * 4)))
    outputs = [("SV_Target", 0), ("SV_Depth", 0, 1, 14, 3, 0xffffffff)]
    prefix = "sparse" if sparse else "registers"
    return {
        prefix + "_vs": program(1, [position, color], interface, vs + instruction(RET), model=0x50),
        prefix + "_ps": program(0, interface, outputs, ps + instruction(RET), model=0x50),
    }

texcoord = ("TEXCOORD", 0, 3)
cb1 = (0x208E46, 1)


def register_pair():
    # The narrow field with the consumer's label lives elsewhere.
    vs = program(1, [position, color],
                 [("SV_Position", 1), ("FIELD", 0, 4), ("VECTOR", 0)],
                 instruction(95, *dst(INPUT, 0)) + instruction(95, *dst(INPUT, 1))
                 + instruction(103, *dst(OUTPUT, 0), 1)
                 + instruction(101, *dst(OUTPUT, 1, 4))
                 + instruction(101, *dst(OUTPUT, 2))
                 + instruction(MOV, *dst(OUTPUT, 0), *src(INPUT, 0))
                 + instruction(MOV, *dst(OUTPUT, 1, 4), *src(INPUT, 0))
                 + instruction(MOV, *dst(OUTPUT, 2), *src(INPUT, 1))
                 + instruction(RET))
    ps = program(0, [("FIELD", 0, 15, 14, 3, 2)], [("SV_Target", 0)],
                 instruction(98 | (2 << 11), *dst(INPUT, 2, 14))
                 + instruction(101, *dst(OUTPUT, 0))
                 + instruction(MOV, *dst(OUTPUT, 0), *src(INPUT, 2, 0xf9))
                 + instruction(RET))
    return vs, ps


def packed_pair(split=False, wide=False):
    fields = ([("RG", 1, 0), ("BLUE", 14, 0)] if wide else
              [("RG", 3, 0), ("BLUE", 4, int(split)), ("ALPHA", 8, 0)])
    inputs = [(name, 0, mask, None, 3, reg) for name, mask, reg in fields]
    outputs = [(name, 0, mask, None, 3, reg + 1) for name, mask, reg in fields]
    half_pi = 1.57079632679
    vs = program(
        1, [position, color], [("SV_Position", 1), *outputs],
        instruction(95, *dst(INPUT, 0))
        + instruction(95, *dst(INPUT, 1))
        + instruction(103, *dst(OUTPUT, 0), 1)
        + b"".join(instruction(101, *dst(OUTPUT, reg + 1, mask)) for _, mask, reg in fields)
        + instruction(104, 2)
        + instruction(MOV, *dst(OUTPUT, 0), *src(INPUT, 0))
        + instruction(77, *dst(TEMP, 0, 6), 0xd000, *literal(0, half_pi, half_pi, 0))
        + instruction(77, 0xd000, *dst(TEMP, 0, 1), *literal(0, 0, 0, 0))
        + instruction(77, *dst(TEMP, 0, 8), *dst(TEMP, 1, 8), *literal(0, 0, 0, half_pi))
        + instruction(ADD, *dst(TEMP, 0, 8), *src(TEMP, 0), *src(TEMP, 1))
        + b"".join(instruction(MUL, *dst(OUTPUT, reg + 1, mask), *src(TEMP, 0), *src(INPUT, 1))
                   for _, mask, reg in fields)
        + instruction(RET),
    )
    ps = program(
        0, inputs, [("SV_Target", 0)],
        b"".join(instruction(98 | (2 << 11), *dst(INPUT, reg, mask)) for _, mask, reg in fields)
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(104, 1)
        + b"".join(instruction(MOV, *dst(TEMP, 0, mask), *src(INPUT, reg)) for _, mask, reg in fields)
        + instruction(MUL, *dst(TEMP, 0), *src(TEMP, 0), *literal(.75, .5, 1, 1))
        + instruction(ADD, *dst(OUTPUT, 0), *src(TEMP, 0), *literal(.125, .25, 0, 0))
        + instruction(RET),
    )
    return vs, ps


material_vs = program(
    1,
    [position, texcoord],
    [("SV_Position", 1), texcoord],
    instruction(89, *cb1, 1)
    + instruction(95, *dst(INPUT, 0))
    + instruction(95, *dst(INPUT, 1, 3))
    + instruction(103, *dst(OUTPUT, 0), 1)
    + instruction(101, *dst(OUTPUT, 1, 3))
    + instruction(MUL, *dst(OUTPUT, 0), *src(INPUT, 0), *cb1, 0)
    + instruction(MOV, *dst(OUTPUT, 1, 3), *src(INPUT, 1, 0x04))
    + instruction(RET),
)


def array_load():
    return program(
        0, [], [("SV_Target", 0)],
        instruction(89, *cb1, 2)
        + instruction(88 | (8 << 11), 0x107000, 3, 0x5555)
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(45, *dst(OUTPUT, 0), *cb1, 0, *src(7, 3))
        + instruction(RET),
    )


def array_sample(explicit):
    sample = (*dst(OUTPUT, 0), *src(TEMP, 0), *src(7, 3), 0x106000, 2)
    operation = (
        instruction(72, *sample, 0x208FF6, 1, 0)
        if explicit else
        instruction(69 | (1 << 31), (8 << 6) | 2, *sample)
    )
    return program(
        0,
        [texcoord],
        [("SV_Target", 0)],
        instruction(89, *cb1, 2)
        + instruction(90, 0x106000, 2)
        + instruction(88 | (8 << 11), 0x107000, 3, 0x5555)
        + instruction(98 | (2 << 11), *dst(INPUT, 0, 3))
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(104, 1)
        + instruction(MOV, *dst(TEMP, 0, 3), *src(INPUT, 0))
        + instruction(MOV, *dst(TEMP, 0, 4), *cb1, 0)
        + operation
        + instruction(RET),
        model=0x50,
    )


def textured(explicit=False, cube=False):
    coordinate = (*cb1, 0) if cube else src(INPUT, 0, 0x04)
    sample = (*dst(TEMP, 0), *coordinate, *src(7, 3), 0x106000, 2)
    return program(
        0,
        [texcoord],
        [("SV_Target", 0)],
        instruction(89, *cb1, 2)
        + instruction(90, 0x106000, 2)
        + instruction(88 | ((6 if cube else 3) << 11), 0x107000, 3, 0x5555)
        + instruction(98 | (2 << 11), *dst(INPUT, 0, 3))
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(104, 1)
        + (instruction(72, *sample, 0x4001, 0) if explicit else instruction(69, *sample))
        + (instruction(MOV, *dst(OUTPUT, 0), *src(TEMP, 0)) if cube else
           instruction(50, *dst(OUTPUT, 0), *src(TEMP, 0), *cb1, 1, *cb1, 0))
        + instruction(RET),
    )


def sample_mode(gradient, dimension=3):
    sample = (*dst(OUTPUT, 0), *src(TEMP, 0), *src(7, 3), 0x106000, 2)
    if gradient:
        coordinate = (instruction(MOV, *dst(TEMP, 0, 3), *src(INPUT, 0)) if dimension == 3 else
                      instruction(MOV, *dst(TEMP, 0), *cb1, 0))
        operation = instruction(73 | (1 << 31), (dimension << 6) | 2, *sample, *cb1, 0, *cb1, 1)
    else:
        coordinate = instruction(MUL, *dst(TEMP, 0, 3), *src(INPUT, 0), *cb1, 1)
        operation = instruction(74, *sample, 0x20800A, 1, 0)
    return program(
        0,
        [texcoord],
        [("SV_Target", 0)],
        instruction(89, *cb1, 2)
        + instruction(90, 0x106000, 2)
        + instruction(88 | (dimension << 11), 0x107000, 3, 0x5555)
        + instruction(98 | (2 << 11), *dst(INPUT, 0, 3))
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(104, 1)
        + coordinate
        + operation
        + instruction(RET),
        model=0x50 if gradient else 0x40,
    )


def line_sample(opcode):
    args = (*dst(OUTPUT, 0), *src(INPUT, 0), *src(7, 0), 0x106000, 0)
    if opcode == 73:
        args += (*literal(0, 64, 0, 0), *literal(1 / 32, 64, 0, 0))
    elif opcode in (72, 74):
        args += (0x4001, 0x3f800000)
    return program(
        0, [texcoord], [("SV_Target", 0)],
        instruction(90, 0x106000, 0)
        + instruction(88 | (2 << 11), 0x107000, 0, 0x5555)
        + instruction(98 | (2 << 11), *dst(INPUT, 0, 1))
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(opcode | (1 << 31), (2 << 6) | 2, *args)
        + instruction(RET),
        model=0x50,
    )


def modified(modifier, operand):
    return (operand[0] | 1 << 31, 1 | modifier << 6, *operand[1:])


def math_pixel(*operations):
    return program(
        0,
        [color],
        [("SV_Target", 0)],
        instruction(98 | (2 << 11), *dst(INPUT, 0))
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(104, 4)
        + b"".join(operations)
        + instruction(RET),
        model=0x50,
    )


def uint_vertex():
    return program(
        1, [position, ("RG", 0, 3, None, 1), ("BLUE", 0, 1, None, 1), ("KEY", 0, 1, None, 1)],
        [("SV_Position", 1), color, ("TAG", 0, 1, None, 1)],
        instruction(95, *dst(INPUT, 0))
        + instruction(95, *dst(INPUT, 1, 3))
        + instruction(95, *dst(INPUT, 2, 1))
        + instruction(95, *dst(INPUT, 3, 1))
        + instruction(103, *dst(OUTPUT, 0), 1)
        + instruction(101, *dst(OUTPUT, 1))
        + instruction(101, *dst(OUTPUT, 2, 1))
        + instruction(104, 1)
        + instruction(MOV, *dst(OUTPUT, 0), *src(INPUT, 0))
        + instruction(85, *dst(TEMP, 0, 3), *src(INPUT, 1), 0x4001, 23)
        + instruction(85, *dst(TEMP, 0, 4), 0x10100a, 2, 0x4001, 23)
        + instruction(85, *dst(TEMP, 0, 8), 0x10100a, 3, 0x4001, 23)
        + instruction(86, *dst(TEMP, 0), *src(TEMP, 0))
        + instruction(MUL, *dst(OUTPUT, 1), *src(TEMP, 0), *literal(*([1 / 127] * 4)))
        + instruction(MOV, *dst(OUTPUT, 2, 1), 0x10100a, 3)
        + instruction(RET),
    )


def switch_pixel(key):
    def arm(value):
        label = instruction(10) if value is None else instruction(6, 0x4001, value)
        source = src(TEMP, 0) if key == value else literal(1, 0, 1, 1)
        return label + instruction(MOV, *dst(OUTPUT, 0), *source) + instruction(RET)

    return program(
        0, [color, ("TAG", 0, 1, None, 1)], [("SV_Target", 0)],
        instruction(98 | (2 << 11), *dst(INPUT, 0))
        + instruction(98 | (1 << 11), *dst(INPUT, 1, 1))
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(104, 2)
        + instruction(MUL, *dst(TEMP, 0), *src(INPUT, 0), *literal(0.75, 0.5, 1, 1))
        + instruction(ADD, *dst(TEMP, 0), *src(TEMP, 0), *literal(0.125, 0.25, 0, 0))
        + instruction(87, *dst(TEMP, 1, 1), 0x10100a, 1, 0x4001, 0x3f800000 ^ (key or 7))
        + instruction(76, 0x10000a, 1)
        + arm(0x80000000) + arm(0xffffffff) + arm(None)
        + instruction(23) + instruction(RET),
    )


def scan_pixel(packed, bits, expected, model5=False, weighted=False):
    def store(i):
        return dst(TEMP, i // 4, 1 << (i % 4))

    def read(i):
        return 0x10000a + 16 * (i % 4), i // 4

    # Shader model 5 takes the word, the sign and the lowest bit with one instruction each.
    if model5:
        word = [instruction(138, *store(8), 0x4001, 11, 0x4001, 5, *read(5))]
        sign = instruction(139, *store(8), 0x4001, 1, 0x4001, 31, *read(8))
        lowest = [
            instruction(136, *store(8), *read(4)),
            instruction(41, *store(9), 0x4001, 1, *read(8)),
            instruction(87, *store(1), *read(4), *read(9)),
        ]
        total = instruction(30, *store(3), *read(3), *read(8))
    else:
        word = [
            instruction(85, *store(8), *read(5), 0x4001, 5),
            instruction(1, *store(8), *read(8), 0x4001, 2047),
        ]
        sign = instruction(42, *store(8), *read(8), 0x4001, 31)
        lowest = [
            instruction(40, *store(8), *read(4)),
            instruction(1, *store(8), *read(8), *read(4)),
            instruction(86, *store(8), *read(8)),
            instruction(85, *store(8), *read(8), 0x4001, 23),
            instruction(30, *store(8), *read(8), 0x4001, 0xffffff81),
            instruction(41, *store(8), 0x4001, 1, *read(8)),
            instruction(87, *store(1), *read(4), *read(8)),
        ]
        total = instruction(30, *store(3), *read(3), 0x8010003a, 0x41, 2)
    leave = [instruction(3, *read(4))]
    if weighted:
        # Blended probes also stop once their weights are nearly one.
        limit, step = unpack("<2I", pack("<2f", 0.99, 0.25))
        leave = [
            instruction(39, *store(10), *read(4), 0x4001, 0),
            instruction(49, *store(9), *read(12), 0x4001, limit),
            instruction(1, *store(10), *read(10), *read(9)),
            instruction(3, *read(10)),
        ]
        total += instruction(ADD, *store(12), *read(12), 0x4001, step)

    # Scan word zero with an unaligned start, then consume one set bit per outer pass.
    return math_pixel(
        instruction(MOV, *store(0), 0x4001, packed),
        instruction(MOV, *store(1), 0x4001, 0),
        instruction(MOV, *store(3), 0x4001, 0),
        *([instruction(MOV, *store(12), 0x4001, 0)] if weighted else []),
        instruction(42, *store(11), 0x4001, 0x80000000, 0x4001, 63),
        instruction(48),
        instruction(85, *store(2), *read(0), 0x4001, 16),
        instruction(MOV, *store(4), *read(1)),
        instruction(MOV, *store(5), *read(0)),
        instruction(48),
        instruction(32, *store(6), *read(4), 0x4001, 0),
        instruction(1, *store(7), *read(5), 0x4001, 65535),
        instruction(80, *store(7), *read(2), *read(7)),
        instruction(1, *store(6), *read(6), *read(7)),
        instruction(3, *read(6)),
        *word,
        instruction(30, *store(8), *read(8), 0x4001, 0xffffffff),
        sign,
        instruction(41, *store(9), 0x4001, 0xffffffff, *read(5)),
        instruction(1, *store(9), *read(9), *read(8)),
        instruction(1, *store(4), *read(9), 0x4001, bits),
        instruction(30, *store(8), *read(5), 0x4001, 32),
        instruction(1, *store(5), *read(8), 0x4001, 0xffffffe0),
        instruction(22),
        instruction(MOV, *store(0), *read(5)),
        *leave,
        *lowest,
        total,
        instruction(22),
        instruction(32, *store(3), *read(3), 0x4001, expected),
        instruction(MUL, *dst(TEMP, 1), *src(INPUT, 0), *literal(0.75, 0.5, 1, 1)),
        instruction(ADD, *dst(TEMP, 1), *src(TEMP, 1), *literal(0.125, 0.25, 0, 0)),
        instruction(55, *dst(OUTPUT, 0), *read(3), *src(TEMP, 1), *literal(1, 0, 1, 1)),
    )


def counted_pixel(dynamic):
    limit = (0x208006, 1, 0) if dynamic else (0x4001, 2)
    return program(
        0, [color], [("SV_Target", 0)],
        (instruction(89, *cb1, 1) if dynamic else b"")
        + instruction(98 | (2 << 11), *dst(INPUT, 0))
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(104, 2)
        + instruction(MOV, *dst(TEMP, 0, 4), 0x4001, 0xfffffffe)
        + instruction(MOV, *dst(TEMP, 1), 0x4001, 0)
        + instruction(48)
        + instruction(33, *dst(TEMP, 0, 8), *src(TEMP, 0, 0xaa), *limit)
        + instruction(3 | (1 << 18), 0x10003a, 0)
        + instruction(ADD, *dst(TEMP, 1), *src(TEMP, 1), *src(INPUT, 0))
        + instruction(30, *dst(TEMP, 0, 4), *src(TEMP, 0, 0xaa), 0x4001, 1)
        + instruction(22)
        + instruction(MUL, *dst(TEMP, 1), *src(TEMP, 1), *literal(.1875, .125, .25, .25))
        + instruction(ADD, *dst(OUTPUT, 0), *src(TEMP, 1), *literal(.125, .25, 0, 0))
        + instruction(RET),
    )


def arithmetic_fixtures():
    # These programs produce the reference triangle's interpolated color.
    v = src(INPUT, 0)
    w = src(INPUT, 0, 0xff)
    out = dst(OUTPUT, 0)
    zero = (0x4001, 0)
    a, b = literal(0.75, 0.5, 1, 1), literal(0.125, 0.25, 0, 0)
    sat = 1 << 13
    nan = float("nan")
    return {
        "uint_target_ps": program(
            0, [], [("SV_Target", 0, 1, 14, 1)],
            instruction(101, *dst(OUTPUT, 0, 1))
            + instruction(MOV, *dst(OUTPUT, 0, 1), 0x4001, 0x12345678)
            + instruction(RET),
        ),
        "indexed_branch_ps": math_pixel(
            instruction(105, 3, 2, 4),
            instruction(MOV, 0x2030f2, 3, 1, *literal(0, 0.5, 1, 1)),
            instruction(MOV, *dst(TEMP, 0), *a),
            instruction(31 | (1 << 18), 0x10103A, 0),
            instruction(MOV, *dst(TEMP, 1, 1), 0x4001, 1),
            instruction(MOV, 0x4203012, 3, 0x10000A, 1, 0x10000A, 0),
            # Out-of-bounds writes cannot change the zero returned by a later load.
            instruction(MOV, 0x62030F2, 3, 1, 0x10000A, 1, *a),
            instruction(18),
            instruction(MOV, 0x203012, 3, 1, *zero),
            instruction(21),
            instruction(MOV, *dst(TEMP, 1, 1), 0x4001, 1),
            instruction(MOV, *dst(TEMP, 2), 0x4203E46, 3, 0x10000A, 1),
            instruction(ADD, *dst(TEMP, 2), *src(TEMP, 2), 0x6203E46, 3, 1, 0x10000A, 1),
            instruction(50, *out, *v, *src(TEMP, 2), *b),
        ),
        "indexed_ps": math_pixel(
            instruction(105, 3, 2, 1),
            instruction(MOV, 0x203012, 3, 0, 0x4001, 0),
            instruction(MOV, 0x203012, 3, 1, 0x4001, 0x3F400000),
            instruction(28, *dst(TEMP, 0, 1), *w),
            instruction(41, *dst(TEMP, 0, 1), *src(TEMP, 0, 0), 0x4001, 33),
            instruction(27, *dst(TEMP, 1, 1), *literal(-1.75, 0, 0, 0)),
            instruction(30, *dst(TEMP, 0, 1), *src(TEMP, 0, 0), *src(TEMP, 1, 0)),
            instruction(13, 0x10000A, 0),
            instruction(MOV, *dst(TEMP, 2), *a),
            instruction(MOV, *dst(TEMP, 2, 1), 0x420300A, 3, 0x10000A, 0),
            instruction(50, *out, *v, *src(TEMP, 2), *b),
        ),
        "dot_ps": math_pixel(
            instruction(MOV, *dst(TEMP, 0, 3), *v),
            instruction(MOV, *dst(TEMP, 0, 12), *v),
            instruction(15, *dst(OUTPUT, 0, 1), *src(TEMP, 0, 0x6c), *literal(.75, .125, 2, 2)),
            instruction(16, *dst(OUTPUT, 0, 2), *src(TEMP, 0, 0x34), *literal(0, .5, .25, 2)),
            instruction(17, *dst(TEMP, 1, 4), *src(TEMP, 0), *literal(0, 0, 1, 0)),
            instruction(MUL, *dst(TEMP, 2, 8), *w, *literal(0, 0, 0, 4)),
            instruction(68, *dst(TEMP, 2, 4), *src(TEMP, 2, 0xff)),
            instruction(75, *dst(TEMP, 2, 8), *src(TEMP, 2)),
            instruction(14, *dst(TEMP, 1, 4), *src(TEMP, 1), *src(TEMP, 2)),
            instruction(50 | sat, *dst(OUTPUT, 0, 4), *src(TEMP, 1), *src(TEMP, 2), *zero),
            instruction(129, *dst(TEMP, 2, 8), *src(TEMP, 2)),
            instruction(ADD, *dst(OUTPUT, 0, 8), *src(TEMP, 2), *src(TEMP, 2, 0xaa)),
        ),
        "float_ps": math_pixel(
            instruction(MOV, *dst(TEMP, 0), *modified(3, v)),
            instruction(50, *dst(TEMP, 0), *modified(2, src(TEMP, 0)), *a, *b),
            instruction(47, *dst(TEMP, 1), *src(TEMP, 0)),
            instruction(25, *dst(TEMP, 0), *src(TEMP, 1)),
            instruction(26, *dst(TEMP, 1, 1), *literal(-1.5, 0, 0, 0)),
            instruction(64, *dst(TEMP, 1, 2), *literal(0, 2.5, 0, 0)),
            instruction(65, *dst(TEMP, 1, 4), *literal(0, 0, -1.5, 0)),
            instruction(66, *dst(TEMP, 1, 8), *literal(0, 0, 0, .5)),
            instruction(67, *dst(TEMP, 2), *literal(-1.9, 2.9, -2.9, 1.9)),
            instruction(MOV, *dst(TEMP, 2, 1), *literal(.5, 0, 0, 0)),
            instruction(ADD, *dst(TEMP, 1), *src(TEMP, 1), *modified(1, src(TEMP, 2))),
            instruction(51, *dst(TEMP, 0), *src(TEMP, 0), *literal(1, nan, 1, 1)),
            instruction(52, *dst(TEMP, 0), *literal(0, 0, nan, 0), *src(TEMP, 0)),
            instruction(MOV | sat, *dst(TEMP, 2), *literal(nan, -1, 0, 2)),
            instruction(ADD, *dst(TEMP, 1), *src(TEMP, 1), *src(TEMP, 2)),
            instruction(ADD | sat, *out, *src(TEMP, 0), *src(TEMP, 1)),
        ),
        "mask_ps": math_pixel(
            instruction(50, *dst(TEMP, 0), *v, *a, *b),
            instruction(24, *dst(TEMP, 1), *w, *literal(1, nan, 1, 2)),
            instruction(57, *dst(TEMP, 2), *w, *literal(1, nan, 1, 2)),
            instruction(1, *dst(TEMP, 1), *src(TEMP, 1), *src(TEMP, 0)),
            instruction(1, *dst(TEMP, 2), *src(TEMP, 2), *src(TEMP, 0)),
            instruction(60, *dst(TEMP, 0), *src(TEMP, 1), *src(TEMP, 2)),
            instruction(29, *dst(TEMP, 1), *w, *literal(1, nan, 1, 2)),
            instruction(49, *dst(TEMP, 2), *w, *literal(1, 2, nan, 2)),
            instruction(87, *dst(TEMP, 3), *src(TEMP, 1), *src(TEMP, 2)),
            instruction(59, *dst(TEMP, 3), *src(TEMP, 3)),
            instruction(55, *dst(TEMP, 0), *src(TEMP, 3), *zero, *src(TEMP, 0)),
            instruction(55, *dst(TEMP, 2), 0x4002, 0x80000000, 0, 1, 0, *src(TEMP, 0), *zero),
            instruction(55, *out, *src(TEMP, 1), *src(TEMP, 2), *src(TEMP, 0)),
        ),
    }


def flow_fixtures():
    """Pixel shaders with the control flow, tables and slots that few of them use."""
    x, y, z, w = 0x10000a, 0x10001a, 0x10002a, 0x10003a
    nonzero = 1 << 18
    float5, float6 = unpack("<2I", pack("<2f", 5, 6))

    def tint(out):
        return (
            instruction(MUL, *dst(TEMP, 3), *src(INPUT, 0), *literal(0.75, 0.5, 1, 1))
            + instruction(ADD, *out, *src(TEMP, 3), *literal(0.125, 0.25, 0, 0))
        )

    def verdict(test):
        return tint(dst(TEMP, 3)) + instruction(
            55, *dst(OUTPUT, 0), *test, *src(TEMP, 3), *literal(1, 0, 1, 1)
        )

    bytes_ = 0x807F01FF
    table = [(0xFF, 0xFFFFFFFF), (1, 1), (0x7F, 0x7F), (0x80, 0xFFFFFF80)]
    slots = b"".join(
        [instruction(89, 0x208E46, i, 1) for i in range(14)]
        + [instruction(90, 0x106000, i) for i in range(16)]
        + [instruction(88 | (3 << 11), 0x107000, i, 0x5555) for i in range(16)]
    )
    return {
        "scan_weight_ps": scan_pixel(0x003f0001, 0xffffffff, 4, weighted=True),
        "scan_model5_ps": scan_pixel(0x003f0001, 0x80010006, 50, model5=True),
        # The table of a shader follows its first declarations.
        "table_ps": math_pixel(
            words(0x1835, 2 + 4 * len(table), *(v for row in table for v in (*row, 0, 0))),
            instruction(MOV, *dst(TEMP, 0), 0x4002, 0, 0, 0xffffffff, 0),
            instruction(48),
            instruction(80, *dst(TEMP, 0, 8), x, 0, 0x4001, len(table)),
            instruction(3 | nonzero, w, 0),
            instruction(41, *dst(TEMP, 0, 2), x, 0, 0x4001, 3),
            instruction(138, *dst(TEMP, 1, 1), 0x4001, 8, y, 0, 0x4001, bytes_),
            instruction(139, *dst(TEMP, 1, 2), 0x4001, 8, y, 0, 0x4001, bytes_),
            instruction(32, *dst(TEMP, 1, 3), *src(TEMP, 1), 0x909E46, x, 0),
            instruction(1, *dst(TEMP, 0, 4), z, 0, x, 1),
            instruction(1, *dst(TEMP, 0, 4), z, 0, y, 1),
            instruction(30, *dst(TEMP, 0, 1), x, 0, 0x4001, 1),
            instruction(22),
            verdict((z, 0)),
        ),
        # A float bound, shared cases, a break inside a branch and a return in both arms.
        "flow_ps": math_pixel(
            instruction(MOV, *dst(TEMP, 0), 0x4001, 0),
            instruction(48),
            instruction(43, *dst(TEMP, 0, 2), x, 0),
            instruction(29, *dst(TEMP, 0, 2), y, 0, 0x4001, float5),
            instruction(3 | nonzero, y, 0),
            instruction(30, *dst(TEMP, 0, 4), z, 0, x, 0),
            instruction(30, *dst(TEMP, 0, 1), x, 0, 0x4001, 1),
            instruction(22),
            instruction(76, z, 0),
            instruction(6, 0x4001, 3),
            instruction(6, 0x4001, 10),
            instruction(39, *dst(TEMP, 0, 8), z, 0, 0x4001, 3),
            instruction(31 | nonzero, w, 0),
            instruction(MOV, *dst(TEMP, 1, 1), 0x4001, 7),
            instruction(2),
            instruction(21),
            instruction(MOV, *dst(TEMP, 1, 1), 0x4001, 1),
            instruction(2),
            instruction(10),
            instruction(MOV, *dst(TEMP, 1, 1), 0x4001, 2),
            instruction(2),
            instruction(23),
            instruction(32, *dst(TEMP, 1, 2), x, 1, 0x4001, 7),
            instruction(31 | nonzero, y, 1),
            tint(dst(OUTPUT, 0)),
            instruction(RET),
            instruction(18),
            instruction(MOV, *dst(OUTPUT, 0), *literal(1, 0, 1, 1)),
            instruction(RET),
            instruction(21),
        ),
        # The comparison never ends this loop, so the limit on its turns has to.
        "endless_ps": math_pixel(
            instruction(MOV, *dst(TEMP, 0), *literal(1, 0, 0, 0)),
            instruction(48),
            instruction(49, *dst(TEMP, 0, 2), x, 0, 0x4001, float5),
            instruction(3, y, 0),
            instruction(MUL, *dst(TEMP, 0, 1), x, 0, x, 0),
            instruction(30, *dst(TEMP, 0, 4), z, 0, 0x4001, 1),
            instruction(22),
            instruction(32, *dst(TEMP, 0, 4), z, 0, 0x4001, 1 << 16),
            verdict((z, 0)),
        ),
        # Implicit gradients two loops deep. The empty slot adds nothing to the count.
        "nested_sample_ps": math_pixel(
            instruction(90, 0x106000, 0),
            instruction(88 | (3 << 11), 0x107000, 0, 0x5555),
            instruction(MOV, *dst(TEMP, 0), 0x4001, 0),
            instruction(MOV, *dst(TEMP, 2), 0x4001, 0),
            instruction(48),
            instruction(33, *dst(TEMP, 0, 8), x, 0, 0x4001, 2),
            instruction(3 | nonzero, w, 0),
            instruction(MOV, *dst(TEMP, 0, 2), 0x4001, 0),
            instruction(48),
            instruction(33, *dst(TEMP, 0, 8), y, 0, 0x4001, 3),
            instruction(3 | nonzero, w, 0),
            instruction(69, *dst(TEMP, 1), *src(INPUT, 0), *src(7, 0), 0x106000, 0),
            instruction(ADD, *dst(TEMP, 2), *src(TEMP, 2), *src(TEMP, 1)),
            instruction(ADD, *dst(TEMP, 2), *src(TEMP, 2), *literal(1, 1, 1, 1)),
            instruction(30, *dst(TEMP, 0, 2), y, 0, 0x4001, 1),
            instruction(22),
            instruction(30, *dst(TEMP, 0, 1), x, 0, 0x4001, 1),
            instruction(22),
            instruction(24, *dst(TEMP, 0, 1), x, 2, 0x4001, float6),
            verdict((x, 0)),
        ),
        # Every slot of the stage but the textures past the samplers, all of them empty.
        "slots_ps": math_pixel(
            slots,
            instruction(MOV, *dst(TEMP, 0), 0x4001, 0),
            *(instruction(ADD, *dst(TEMP, 0), *src(TEMP, 0), 0x208E46, i, 0) for i in range(14)),
            *(instruction(72, *dst(TEMP, 1), *src(INPUT, 0), *src(7, i), 0x106000, i, 0x4001, 0)
              + instruction(ADD, *dst(TEMP, 0), *src(TEMP, 0), *src(TEMP, 1)) for i in range(16)),
            tint(dst(TEMP, 3)),
            instruction(ADD, *dst(OUTPUT, 0), *src(TEMP, 0), *src(TEMP, 3)),
        ),
    }


def field_kernel():
    """Every bit field, bit search and comparison on a width, an offset and two values."""
    width, offset, value, base = ((0x10000a + 16 * i, 0) for i in range(4))

    def lane(reg, i):
        return dst(TEMP, reg, 1 << i)

    low = 0x4001, 31
    code = (
        instruction(162, 0x107000, 0, 16)
        + instruction(158, 0x11E000, 0, 64)
        + instruction(95, 0x20012)
        + instruction(104, 5)
        + instruction(155, 64, 1, 1)
        + instruction(167, *dst(TEMP, 0), 0x2000A, 0x4001, 0, *src(7, 0))
        + instruction(138, *lane(1, 0), *width, *offset, *value)
        + instruction(139, *lane(1, 1), *width, *offset, *value)
        + instruction(140, *lane(1, 2), *width, *offset, *value, *base)
        + instruction(34, *lane(1, 3), *value, *base)
        + b"".join(instruction(op, *lane(2, i), *value) for i, op in enumerate((136, 135, 137, 134)))
        + instruction(141, *lane(3, 0), *value)
        + instruction(78, *lane(3, 1), *lane(3, 2), *value, *base)
        + instruction(78, 0xD000, *lane(3, 3), *value, 0x4001, 7)
        + instruction(1, *lane(4, 3), *offset, *low)
        + instruction(43, *lane(4, 3), 0x10003a, 4)
        + instruction(28, *lane(4, 0), 0x10003a, 4)
        + instruction(27, *lane(4, 1), 0x8010003a, 0x41, 4)
        # The sign of an integer operand is its two's complement, on either side.
        + instruction(30, *lane(4, 2), offset[0] | 1 << 31, 0x41, 0, *value)
        + instruction(32, *lane(4, 3), *value, base[0] | 1 << 31, 0x41, 0)
        + b"".join(
            instruction(168, *dst(30, 0), 0x2000A, 0x4001, 16 * i, *src(TEMP, i + 1)) for i in range(4)
        )
        + instruction(RET)
    )
    return program(5, [], [], code, model=0x50)


def image_atomic_kernel():
    """Return the old counter and the maximum from a per-lane R32_UINT texel."""
    index = 0x2400A
    return program(
        5, [], [],
        instruction(156 | (3 << 11), 0x11E000, 0, 0x4444)
        + instruction(158, 0x11E000, 1, 8)
        + instruction(95, 0x24000)
        + instruction(104, 3)
        + instruction(155, 64, 1, 1)
        + instruction(30, *dst(TEMP, 0, 1), index, 0x4001, 1)
        + instruction(MOV, *dst(TEMP, 0, 2), 0x4001, 0)
        + instruction(30, *dst(TEMP, 1, 1), index, 0x4001, 0x80000000)
        + instruction(176, 0x11E000, 0, *src(TEMP, 0), 0x10000A, 1)
        + instruction(176, 0x11E000, 0, *src(TEMP, 0), 0x4001, 1)
        + instruction(177, 0x11E000, 0, *src(TEMP, 0), 0x4001, 0x80000021)
        + instruction(176, 0x11E000, 0, 0x4002, 65, 0, 0, 0, 0x4001, 1000)
        + instruction(180, *dst(TEMP, 2, 1), 0x11E000, 0, 0x4002, 0, 0, 0, 0, 0x4001, 1)
        + instruction(180, *dst(TEMP, 2, 2), 0x11E000, 0, *src(TEMP, 0), 0x4001, 0)
        + instruction(168, *dst(30, 1, 3), index, 0x4001, 0, *src(TEMP, 2))
        + instruction(RET),
        model=0x50,
    )


def raw_group_kernel():
    """Use byte addresses in group memory to reverse a block of words."""
    index = 0x2400A
    return program(
        5, [], [],
        instruction(158, 0x11E000, 0, 8)
        + instruction(95, 0x24000)
        + instruction(104, 2)
        + instruction(159, 0x11F000, 0, 256)
        + instruction(155, 64, 1, 1)
        + instruction(41, *dst(TEMP, 0, 1), index, 0x4001, 2)
        + instruction(166, *dst(31, 0, 1), 0x10000A, 0, index)
        + instruction(190 | (3 << 11))
        + instruction(87, *dst(TEMP, 0, 1), 0x10000A, 0, 0x4001, 252)
        + instruction(165, *dst(TEMP, 1, 1), 0x10000A, 0, 0x11F006, 0)
        + instruction(165, *dst(TEMP, 1, 2), 0x4001, 256, 0x11F006, 0)
        + instruction(168, *dst(30, 0, 3), index, 0x4001, 0, *src(TEMP, 1))
        + instruction(RET),
        model=0x50,
    )


def indexed_kernel():
    """Store the invocation index in one of two private cells and read both cells."""
    return program(
        5, [], [],
        instruction(158, 0x11E000, 0, 8)
        + instruction(95, 0x24000)
        + instruction(104, 2)
        + instruction(105, 0, 2, 1)
        + instruction(155, 64, 1, 1)
        + instruction(MOV, 0x203012, 0, 0, 0x4001, 100)
        + instruction(MOV, 0x203012, 0, 1, 0x4001, 101)
        + instruction(1, *dst(TEMP, 0, 1), 0x2400A, 0x4001, 1)
        + instruction(MOV, 0x4203012, 0, 0x10000A, 0, 0x2400A)
        + instruction(MOV, *dst(TEMP, 1, 1), 0x20300A, 0, 0)
        + instruction(MOV, *dst(TEMP, 1, 2), 0x20300A, 0, 1)
        + instruction(168, *dst(30, 0, 3), 0x2400A, 0x4001, 0, *src(TEMP, 1))
        + instruction(RET),
        model=0x50,
    )


def atomic_kernel():
    """Compete for a counter and a high-bit maximum, recording each old count."""
    index = 0x2400A
    code = (
        instruction(158, 0x11E000, 0, 8)
        + instruction(95, 0x24000)
        + instruction(104, 2)
        + instruction(155, 64, 1, 1)
        + instruction(30, *dst(TEMP, 0, 1), index, 0x4001, 0x80000000)
        + instruction(176, 0x11E000, 0, 0x4002, 0, 4, 0, 0, 0x10000A, 0)
        + instruction(180, *dst(TEMP, 0, 1), 0x11E000, 0, 0x4002, 0, 0, 0, 0, 0x4001, 1)
        + instruction(30, *dst(TEMP, 1, 1), index, 0x4001, 1)
        + instruction(168, *dst(30, 0, 1), 0x10000A, 1, 0x4001, 0, 0x10000A, 0)
        # Work in the second word of each invocation's own element. Exchange
        # starts with zero. Only the first comparison may replace the minimum.
        + instruction(MOV, *dst(TEMP, 1, 2), 0x4001, 4)
        + instruction(184, *dst(TEMP, 0, 2), 0x11E000, 0, *src(TEMP, 1), 0x4001, 0xffffffff)
        + instruction(177, 0x11E000, 0, *src(TEMP, 1), 0x4001, 7)
        + instruction(185, *dst(TEMP, 0, 4), 0x11E000, 0, *src(TEMP, 1), 0x4001, 7, 0x4001, 13)
        + instruction(185, *dst(TEMP, 0, 8), 0x11E000, 0, *src(TEMP, 1), 0x4001, 7, 0x4001, 99)
        # Put the old values next to the old count, for verification.
        + instruction(30, *dst(TEMP, 1, 1), 0x10000A, 1, 0x4001, 64)
        + instruction(168, *dst(30, 0, 3), 0x10000A, 1, 0x4001, 0, *src(TEMP, 0, 0xfe))
        # Out-of-range and unaligned words must leave the next element untouched.
        + instruction(176, 0x11E000, 0, 0x4002, 0, 12, 0, 0, 0x4001, 0xffffffff)
        + instruction(176, 0x11E000, 0, 0x4002, 1, 5, 0, 0, 0x4001, 0xffffffff)
        + instruction(RET)
    )
    return program(5, [], [], code, model=0x50)


def group_kernel():
    """Fills the 32 KiB of a group, passes values around it in a loop and walks them with jumps."""
    x, y, z, w = 0x10000a, 0x10001a, 0x10002a, 0x10003a
    index, nonzero = 0x2400A, 1 << 18
    wait = instruction(190 | (3 << 11))

    def cell(reg, step):
        # The word of the invocation `step` places ahead, in the sparse array.
        return (
            instruction(30, *dst(TEMP, reg, 1), index, 0x4001, step)
            + instruction(1, *dst(TEMP, reg, 1), x, reg, 0x4001, 63)
            + instruction(38, 0xD000, *dst(TEMP, reg, 1), x, reg, 0x4001, 126)
        )

    code = (
        instruction(158, 0x11E000, 0, 8)
        + instruction(95, 0x24000)
        + instruction(104, 5)
        + instruction(160, 0x11F000, 0, 4, 8000)
        + instruction(160, 0x11F000, 1, 12, 64)
        + instruction(155, 64, 1, 1)
        + instruction(38, 0xD000, *dst(TEMP, 0, 7), index, 0x4002, 3, 5, 7, 0)
        + instruction(168, *dst(31, 1, 3), index, 0x4001, 0, *src(TEMP, 0))
        + instruction(168, *dst(31, 1, 1), index, 0x4001, 8, z, 0)
        + cell(1, 0)
        + instruction(168, *dst(31, 0, 1), x, 1, 0x4001, 0, index)
        # Each turn moves every value one place. The group waits twice per turn.
        + instruction(MOV, *dst(TEMP, 2, 1), 0x4001, 0)
        + instruction(48)
        + instruction(80, *dst(TEMP, 2, 2), x, 2, 0x4001, 3)
        + instruction(3 | nonzero, y, 2)
        + wait
        + cell(3, 1)
        + instruction(167, *dst(TEMP, 3, 2), x, 3, 0x4001, 0, 0x11F006, 0)
        + wait
        + instruction(168, *dst(31, 0, 1), x, 1, 0x4001, 0, y, 3)
        + instruction(30, *dst(TEMP, 2, 1), x, 2, 0x4001, 1)
        + instruction(22)
        + wait
        + instruction(167, *dst(TEMP, 0, 1), x, 1, 0x4001, 0, 0x11F006, 0)
        + instruction(MOV, *dst(TEMP, 0, 2), 0x4001, 0)
        + instruction(48)
        + instruction(80, *dst(TEMP, 2, 1), y, 0, index)
        + instruction(3 | nonzero, x, 2)
        + instruction(30, *dst(TEMP, 0, 2), y, 0, 0x4001, 1)
        + instruction(1, *dst(TEMP, 2, 1), y, 0, 0x4001, 3)
        + instruction(32, *dst(TEMP, 2, 1), x, 2, 0x4001, 2)
        + instruction(8 | nonzero, x, 2)
        # Two words from the middle of an element.
        + instruction(30, *dst(TEMP, 3, 1), index, y, 0)
        + instruction(1, *dst(TEMP, 3, 1), x, 3, 0x4001, 63)
        + instruction(167, *dst(TEMP, 3, 6), x, 3, 0x4001, 4, 0x11F106, 1)
        + instruction(35, *dst(TEMP, 0, 1), y, 3, 0x4001, 3, x, 0)
        + instruction(30, *dst(TEMP, 0, 1), x, 0, z, 3)
        + instruction(1, *dst(TEMP, 2, 1), y, 0, 0x4001, 7)
        + instruction(76, x, 2)
        + instruction(6, 0x4001, 1)
        + instruction(6, 0x4001, 5)
        + instruction(87, *dst(TEMP, 0, 1), x, 0, 0x4001, 0x55)
        + instruction(2)
        + instruction(6, 0x4001, 3)
        + instruction(1, *dst(TEMP, 2, 2), x, 0, 0x4001, 1)
        + instruction(31 | nonzero, y, 2)
        + instruction(30, *dst(TEMP, 0, 1), x, 0, 0x4001, 9)
        + instruction(2)
        + instruction(21)
        + instruction(30, *dst(TEMP, 0, 1), x, 0, 0x4001, 2)
        + instruction(2)
        + instruction(10)
        + instruction(30, *dst(TEMP, 0, 1), x, 0, 0x4001, 1)
        + instruction(2)
        + instruction(23)
        + instruction(80, *dst(TEMP, 2, 1), x, 0, 0x4001, 9000)
        + instruction(31 | nonzero, x, 2)
        + instruction(2)
        + instruction(21)
        + instruction(22)
        + instruction(168, *dst(30, 0, 3), index, 0x4001, 0, *src(TEMP, 0))
        + instruction(RET)
    )
    return program(5, [], [], code, model=0x50)


def array_kernel():
    """Load two different slices and the first slice outside the view."""
    code = (
        instruction(88 | (8 << 11), 0x107000, 0, 0x5555)
        + instruction(158, 0x11E000, 0, 16)
        + instruction(104, 1)
        + instruction(155, 1, 1, 1)
    )
    for layer in range(3):
        code += instruction(45, *dst(TEMP, 0), 0x4002, 0, 0, layer, 0, *src(7, 0))
        code += instruction(168, *dst(30, 0), 0x4001, layer, 0x4001, 0, *src(TEMP, 0))
    return program(5, [], [], code + instruction(RET), model=0x50)


def image_kernel():
    """Reads texels of a typed view, a few of them outside it, into a buffer."""
    code = (
        instruction(156 | (3 << 11), 0x11E000, 0, 0x5555)
        + instruction(158, 0x11E000, 1, 16)
        + instruction(95, 0x20032)
        + instruction(104, 2)
        + instruction(155, 8, 8, 1)
        + instruction(35, *dst(TEMP, 0, 1), 0x2001A, 0x4001, 32, 0x2000A)
        + instruction(30, *dst(TEMP, 1), 0x20546, 0x4002, 8, 0xFFFFFFFC, 0, 0)
        + instruction(163, *dst(TEMP, 1), *src(TEMP, 1), 0x11EC66, 0)
        + instruction(168, *dst(30, 1), 0x10000a, 0, 0x4001, 0, *src(TEMP, 1))
        + instruction(RET)
    )
    return program(5, [], [], code, model=0x50)


def integer_kernel():
    """Adds an integer texture to an integer view, and leaves the sum in the view."""
    code = (
        instruction(88 | (3 << 11), 0x107000, 0, 0x4444)
        + instruction(156 | (3 << 11), 0x11E000, 0, 0x4444)
        + instruction(156 | (3 << 11), 0x11E000, 1, 0x3333)
        + instruction(95, 0x20032)
        + instruction(104, 2)
        + instruction(155, 8, 8, 1)
        + instruction(MOV, *dst(TEMP, 1), 0x20546)
        + instruction(MOV, *dst(TEMP, 1, 12), 0x4001, 0)
        + instruction(45, *dst(TEMP, 0), *src(TEMP, 1), *src(7, 0))
        + instruction(163, *dst(TEMP, 1), 0x20546, 0x11EE46, 0)
        + instruction(30, *dst(TEMP, 0), *src(TEMP, 0), *src(TEMP, 1))
        + instruction(164, *dst(30, 0), 0x20546, *src(TEMP, 0))
        + instruction(164, *dst(30, 1), 0x20546, *src(TEMP, 0))
        + instruction(RET)
    )
    return program(5, [], [], code, model=0x50)


def spill_kernel(stride):
    """Copies the words of a structured buffer into the bytes of a 64 texel wide image."""
    code = (
        instruction(162, 0x107000, 0, stride)
        + instruction(156 | (3 << 11), 0x11E000, 0, 0x5555)
        + instruction(95, 0x20032)
        + instruction(104, 2)
        + instruction(155, 8, 8, 1)
        + instruction(35, *dst(TEMP, 0, 1), 0x2001A, 0x4001, 64, 0x2000A)
        + instruction(78, *dst(TEMP, 0, 2), *dst(TEMP, 0, 4), 0x10000a, 0, 0x4001, stride // 4)
        + instruction(41, *dst(TEMP, 0, 4), 0x10002a, 0, 0x4001, 2)
        + instruction(167, *dst(TEMP, 1), 0x10001a, 0, 0x10002a, 0, 0x107006, 0)
        + instruction(138, *dst(TEMP, 1), 0x4001, 8, 0x4002, 0, 8, 16, 24, *src(TEMP, 1, 0))
        + instruction(86, *dst(TEMP, 1), *src(TEMP, 1))
        + instruction(MUL, *dst(TEMP, 1), *src(TEMP, 1), *literal(*[1 / 255] * 4))
        + instruction(164, *dst(30, 0), 0x20546, *src(TEMP, 1))
        + instruction(RET)
    )
    return program(5, [], [], code, model=0x50)


def blit_vertex(swap):
    pos, uv = (1, 0) if swap else (0, 1)
    return program(
        1,
        [texcoord, position] if swap else [position, texcoord],
        [texcoord, ("SV_Position", 1)] if swap else [("SV_Position", 1), texcoord],
        instruction(95, *dst(INPUT, pos))
        + instruction(95, *dst(INPUT, uv, 3))
        + instruction(103, *dst(OUTPUT, pos), 1)
        + instruction(101, *dst(OUTPUT, uv, 3))
        + instruction(MOV, *dst(OUTPUT, pos), *src(INPUT, pos))
        + instruction(MOV, *dst(OUTPUT, uv, 3), *src(INPUT, uv))
        + instruction(RET),
    )


def compute(volume):
    # Read the adjacent lane's red value after all 64 threads have written.
    code = (
        instruction(156 | ((5 if volume else 3) << 11), 0x11E000, 0, 0x5555)
        + instruction(95, 0x20072)
        + instruction(95, 0x24000)
        + instruction(104, 2)
        + instruction(160, 0x11F000, 0, 4, 64)
        + instruction(155, *((4, 4, 4) if volume else (8, 8, 1)))
        + instruction(31 | (128 << 11), 0x4001, 0)
        + instruction(RET)
        + instruction(21)
        + instruction(1, *dst(TEMP, 1, 1), 0x2400A, 0x4001, 3)
        + instruction(76, 0x10000A, 1)
    )
    for i in range(4):
        code += (
            instruction(6, 0x4001, i)
            + instruction(MOV, *dst(TEMP, 0), *literal(i & 1, i >> 1, 0, 1))
            + instruction(2)
        )
    code += (
        instruction(10)
        + instruction(MOV, *dst(TEMP, 0), *literal(0, 0, 0, 0))
        + instruction(2)
        + instruction(23)
        + instruction(168, *dst(31, 0, 1), 0x2400A, 0x4001, 0, 0x10000A, 0)
        + instruction(190 | (3 << 11))
        + instruction(87, *dst(TEMP, 1, 1), 0x2400A, 0x4001, 1)
        + instruction(167, *dst(TEMP, 0, 1), 0x10000A, 1, 0x4001, 0, 0x11F006, 0)
        + instruction(1, *dst(TEMP, 1, 1), 0x2002A if volume else 0x2001A, 0x4001, 1)
        + instruction(31 | (128 << 11), 0x10000A, 1)
        + instruction(MOV, *dst(TEMP, 0, 4), 0x4001, 0x3F800000)
        + instruction(21)
        + instruction(164, *dst(30, 0), 0x20A46, *src(TEMP, 0))
        + instruction(RET)
    )
    return program(5, [], [], code, model=0x50)


def depth_samples(samples):
    def fetch(reg, index, coord=src(TEMP, 0)):
        return instruction(46, *dst(TEMP, reg), *coord, *src(7, 0), 0x4001, index)
    code = (
        instruction(88 | ((4 | (samples << 5)) << 11), 0x107000, 0, 0x5555)
        + instruction(100 | (4 << 11), *dst(INPUT, 0, 3), 1)
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(104, 4)
        + instruction(27, *dst(TEMP, 0, 3), *src(INPUT, 0))
        + fetch(1, 0)
        + instruction(MOV, *dst(OUTPUT, 0, 1), 0x10000a, 1)
    )
    for i in range(1, samples):
        code += fetch(2, i) + instruction(ADD, *dst(TEMP, 1, 1), 0x10000a, 1, 0x10000a, 2)
    code += (
        instruction(MUL, *dst(OUTPUT, 0, 2), 0x10000a, 1, *literal(*([1 / samples] * 4)))
        + instruction(MOV, *dst(OUTPUT, 0, 4), 0x10000a, 2)
        + fetch(2, samples)
        + fetch(3, 0, (0x4002, 0xffffffff, 0, 0, 0))
        + instruction(ADD, *dst(TEMP, 1, 1), 0x10000a, 2, 0x10000a, 3)
        + instruction(24, *dst(TEMP, 1, 1), 0x10000a, 1, 0x4001, 0)
        + instruction(55, *dst(OUTPUT, 0, 8), 0x10000a, 1, 0x4001, 0x3f800000, 0x4001, 0)
        + instruction(RET)
    )
    return program(0, [("SV_Position", 1, 15, 3)], [("SV_Target", 0)], code)


def cube_shadow(directions, gather=False, shape=6):
    return program(
        0, [], [("SV_Target", 0)],
        instruction(90 | (1 << 11), 0x106000, 0)
        + instruction(88 | (shape << 11), 0x107000, 0, 0x5555)
        + instruction(101, *dst(OUTPUT, 0))
        + b"".join(instruction(126 if gather else 71, *dst(OUTPUT, 0, 1 << i),
                               *literal(*direction, 0), 0x107006, 0,
                               0x10600a if gather else 0x106000, 0, 0x4001, 0x3f000000)
                   for i, direction in enumerate(directions))
        + instruction(RET),
        model=0x50 if gather else 0x40,
    )


def mrt(model, colors=((1, 0, 0, 1), (0, 1, 0, 1), (0, 0, 1, 1), (1, 1, 0, 1))):
    return program(
        0, [], [("SV_Target", 0)] * len(colors),
        b"".join(instruction(101, *dst(OUTPUT, i)) for i in range(len(colors)))
        + b"".join(instruction(MOV, *dst(OUTPUT, i), *literal(*value)) for i, value in enumerate(colors))
        + instruction(RET),
        model=model,
    )


# Each thread writes the number that the thread at the other end of its group
# left in shared memory: u0[16 * group + i] = 16 * group + (i ^ 15).
def exchange(root=()):
    return program(
        5, [], [],
        instruction(106 | (1 << 11))
        + instruction(157, 0x11E000, 0)
        + instruction(95, 0x24000)
        + instruction(95, 0x21012)
        + instruction(104, 1)
        + instruction(160, 0x11F000, 0, 4, 16)
        + instruction(155, 16, 1, 1)
        + instruction(35, *dst(TEMP, 0, 1), 0x2100A, 0x4001, 16, 0x2400A)
        + instruction(168, 0x11F012, 0, 0x2400A, 0x4001, 0, 0x10000A, 0)
        + instruction(190 | (3 << 11))
        + instruction(87, *dst(TEMP, 0, 2), 0x2400A, 0x4001, 15)
        + instruction(167, *dst(TEMP, 0, 4), 0x10001A, 0, 0x4001, 0, 0x11F006, 0)
        + instruction(41, *dst(TEMP, 0, 1), 0x10000A, 0, 0x4001, 2)
        + instruction(166, 0x11E012, 0, 0x10000A, 0, 0x10002A, 0)
        + instruction(RET),
        root=root,
    )


# Adds b0.x, b1.x and the first word of t0, and leaves the total at byte b0.y of u0.
def total():
    return program(
        5, [], [],
        instruction(106 | (1 << 11))
        + instruction(89, 0x208E46, 0, 1)
        + instruction(89, 0x208E46, 1, 1)
        + instruction(161, 0x107000, 0)
        + instruction(157, 0x11E000, 0)
        + instruction(104, 1)
        + instruction(155, 1, 1, 1)
        + instruction(165, *dst(TEMP, 0, 1), 0x4001, 0, 0x107006, 0)
        + instruction(30, *dst(TEMP, 0, 1), 0x10000A, 0, 0x20800A, 0, 0)
        + instruction(30, *dst(TEMP, 0, 1), 0x10000A, 0, 0x20800A, 1, 0)
        + instruction(166, 0x11E012, 0, 0x20801A, 0, 0, 0x10000A, 0)
        + instruction(RET),
    )


# u0[id.xy] = t0[id.xy], whatever formats the two views have.
def load():
    return program(
        5, [], [],
        instruction(106 | (1 << 11))
        + instruction(88 | (3 << 11), 0x107000, 0, 0x5555)
        + instruction(156 | (3 << 11), 0x11E000, 0, 0x5555)
        + instruction(95, 0x20032)
        + instruction(104, 1)
        + instruction(155, 8, 8, 1)
        + instruction(MOV, *dst(TEMP, 0, 3), 0x20046)
        + instruction(MOV, *dst(TEMP, 0, 12), *literal(0, 0, 0, 0))
        + instruction(45, *dst(TEMP, 0), *src(TEMP, 0), *src(7, 0))
        + instruction(164, *dst(30, 0), 0x20546, *src(TEMP, 0))
        + instruction(RET),
    )


# u0[group] = the second word of t[2 * group], out of an unbounded array of
# buffers with elements of 16 bytes.
def span():
    return program(
        5, [], [],
        instruction(106 | (1 << 11))
        + instruction(162, 0x307000, 0, 0, 0xFFFFFFFF, 16, 0)
        + instruction(157, 0x31E000, 0, 0, 0, 0)
        + instruction(95, 0x21012)
        + instruction(104, 1)
        + instruction(155, 1, 1, 1)
        + instruction(41, *dst(TEMP, 0, 1), 0x2100A, 0x4001, 1)
        + instruction(41, *dst(TEMP, 0, 2), 0x2100A, 0x4001, 2)
        + instruction(167, *dst(TEMP, 0, 4), 0x4001, 0, 0x4001, 4, 0x4207006, 0, 0x10000A, 0)
        + instruction(166, 0x21E012, 0, 0, 0x10001A, 0, 0x10002A, 0)
        + instruction(RET),
        model=0x51,
    )


def filter_kernel(kind, slot=0):
    sample = 72
    ext = ()
    if kind != 0x5555:
        sample |= 1 << 31
        ext = (0x800000C2, (kind << 6) | 3)
    return program(
        5, [], [],
        instruction(89, 0x208E46, 0, 1)
        + instruction(90, 0x106000, 0)
        + instruction(88 | (3 << 11), 0x107000, 0, kind)
        + instruction(156 | (3 << 11), 0x11E000, slot, kind)
        + instruction(95, 0x20072)
        + instruction(104, 1)
        + instruction(155, 8, 8, 1)
        + instruction(86, *dst(TEMP, 0, 3), 0x20046)
        + instruction(50, *dst(TEMP, 0, 3), *src(TEMP, 0), 0x208E46, 0, 0, 0x208EE6, 0, 0)
        + instruction(sample, *ext, *dst(TEMP, 0), *src(TEMP, 0), *src(7, 0), 0x106000, 0, 0x4001, 0)
        + instruction(164, *dst(30, slot), 0x20A46, *src(TEMP, 0, 0xC6))
        + instruction(RET),
        model=0x50,
    )


programs = {
    "gather_cube_xy": cube_shadow([(1,0,0), (-1,0,0), (0,1,0), (0,-1,0)], True),
    "gather_cube_zx": cube_shadow([(0,0,1), (0,0,-1), (1,0,0), (-1,0,0)], True),
    "gather_ps": program(
        0, [], [("SV_Target", 0)],
        instruction(90, 0x106000, 2)
        + instruction(88 | (3 << 11), 0x107000, 3, 0x5555)
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(109 | (1 << 31), (1 << 31) | (3 << 6) | 2, (0x5555 << 6) | 3,
                      *dst(OUTPUT, 0), *literal(.5, .5, 0, 0), *src(7, 3, 0x1b), 0x10602a, 2)
        + instruction(RET),
        model=0x50,
    ),
    "cube_shadow_xy": cube_shadow([(1,0,0), (-1,0,0), (0,1,0), (0,-1,0)]),
    "cube_shadow_zx": cube_shadow([(0,0,1), (0,0,-1), (1,0,0), (-1,0,0)]),
    "shadow_ps": cube_shadow([(.5, .5, 0)] * 4, shape=3),
    "tile_cs": compute(False),
    "filter_cs": filter_kernel(0x5555),
    "unorm_cs": filter_kernel(0x1111),
    "snorm_cs": filter_kernel(0x2222),
    "high_cs": filter_kernel(0x1111, 63),
    "volume_cs": compute(True),
    "shared_cs": exchange(),
    "total_cs": total(),
    # Increment just the first argument as a structured word.
    "arg_word_cs": program(
        5, [], [],
        instruction(158, 0x11E000, 0, 4)
        + instruction(104, 1)
        + instruction(155, 1, 1, 1)
        + instruction(167, *dst(TEMP, 0, 1), 0x4001, 0, 0x4001, 0, *src(30, 0, 0))
        + instruction(30, *dst(TEMP, 0, 1), 0x10000A, 0, 0x4001, 1)
        + instruction(168, *dst(30, 0, 1), 0x4001, 0, 0x4001, 0, 0x10000A, 0)
        + instruction(RET),
        model=0x50,
    ),
    # Increment the three words of a dispatch argument.
    "add_cs": program(
        5, [], [],
        instruction(157, 0x11E000, 0)
        + instruction(104, 1)
        + instruction(155, 1, 1, 1)
        + instruction(165, *dst(TEMP, 0, 7), 0x4001, 0, *src(30, 0))
        + instruction(30, *dst(TEMP, 0, 7), *src(TEMP, 0), 0x4001, 1)
        + instruction(166, *dst(30, 0, 7), 0x4001, 0, *src(TEMP, 0))
        + instruction(RET),
        model=0x50,
    ),
    "load_cs": load(),
    "span_cs": span(),
    # The same with its root signature: one unordered access view.
    "rooted_cs": exchange((1, 1, 24, 0, 44, 0, 4, 0, 36, 0, 0)),
    # Moves 24-byte vertices: position * bone.zw + bone.xy, and the UV unchanged.
    "skin_cs": program(
        5, [], [],
        instruction(89, 0x208E46, 0, 1)
        + instruction(161, 0x107000, 0)
        + instruction(162, 0x107000, 1, 16)
        + instruction(157, 0x11E000, 0)
        + instruction(95, 0x20012)
        + instruction(104, 4)
        + instruction(155, 64, 1, 1)
        + instruction(80, *dst(TEMP, 0, 1), 0x2000A, 0x20800A, 0, 0)
        + instruction(31 | (128 << 11), 0x10000A, 0)
        + instruction(RET)
        + instruction(21)
        + instruction(38, 0xD000, *dst(TEMP, 0, 1), 0x2000A, 0x4001, 24)
        + instruction(0x800000A5, 0x800002C2, 0x199983, *dst(TEMP, 1), 0x10000A, 0, *src(7, 0))
        + instruction(30, *dst(TEMP, 0, 2), 0x10000A, 0, 0x4001, 16)
        + instruction(165, *dst(TEMP, 2, 3), 0x10001A, 0, *src(7, 0))
        + instruction(1, *dst(TEMP, 0, 4), 0x2000A, 0x4001, 3)
        + instruction(0x800000A7, 0x80008302, 0x199983, *dst(TEMP, 3, 3), 0x10002A, 0, 0x4001, 0, *src(7, 1))
        + instruction(MOV, *dst(TEMP, 0, 8), 0x4001, 8)
        + instruction(167, *dst(TEMP, 3, 12), 0x10002A, 0, 0x10003A, 0, *src(7, 1, 0x44))
        + instruction(50, *dst(TEMP, 1, 3), *src(TEMP, 1), *src(TEMP, 3, 0x0E), *src(TEMP, 3))
        + instruction(166, *dst(30, 0), 0x10000A, 0, *src(TEMP, 1))
        + instruction(166, *dst(30, 0, 3), 0x10001A, 0, *src(TEMP, 2))
        + instruction(RET),
        model=0x50,
    ),
    # Writes the bone cb0[1] to every element and mirrors X of the vertices in place.
    "bone_cs": program(
        5, [], [],
        instruction(89, 0x208E46, 0, 2)
        + instruction(157, 0x11E000, 0)
        + instruction(158, 0x11E000, 1, 16)
        + instruction(95, 0x20012)
        + instruction(104, 2)
        + instruction(155, 4, 1, 1)
        + instruction(168, *dst(30, 1), 0x2000A, 0x4001, 0, 0x208E46, 0, 1)
        + instruction(38, 0xD000, *dst(TEMP, 0, 1), 0x2000A, 0x4001, 24)
        + instruction(165, *dst(TEMP, 1, 1), 0x10000A, 0, *src(30, 0))
        + instruction(MUL, *dst(TEMP, 1, 1), 0x10000A, 1, 0x4001, 0xBF800000)
        + instruction(166, *dst(30, 0, 1), 0x10000A, 0, 0x10000A, 1)
        + instruction(RET),
        model=0x50,
    ),
    "structured_vs": program(
        1, [("SV_VertexID", 6, 1)], [("SV_Position", 1), color],
        instruction(106 | (1 << 11))
        + instruction(162, 0x107000, 0, 20)
        + instruction(162, 0x107000, 1, 4)
        + instruction(96, *dst(INPUT, 0, 1), 6)
        + instruction(103, *dst(OUTPUT, 0), 1)
        + instruction(101, *dst(OUTPUT, 1))
        + instruction(104, 2)
        + instruction(78, *dst(TEMP, 0, 1), *dst(TEMP, 1, 1), 0x10100a, 0, 0x4001, 3)
        + instruction(0x800000a7, 0x8000a302, 0x199983, *dst(OUTPUT, 0), 0x10000a, 1, 0x4001, 0, *src(7, 0))
        + instruction(167, *dst(OUTPUT, 1, 1), 0x10000a, 0, 0x4001, 0, *src(7, 1, 0))
        + instruction(167, *dst(OUTPUT, 1, 2), 0x10000a, 1, 0x4001, 16, *src(7, 0, 0))
        + instruction(167, *dst(OUTPUT, 1, 4), 0x4001, 1, 0x4001, 0, *src(7, 1, 0))
        + instruction(78, *dst(TEMP, 0, 1), 0xd000, 0x10100a, 0, 0x4001, 0)
        + instruction(167, *dst(OUTPUT, 1, 8), 0x10000a, 0, 0x4001, 0, *src(7, 1, 0))
        + instruction(RET),
        model=0x50,
    ),
    "structured_ps": program(
        0, [color], [("SV_Target", 0)],
        instruction(98 | (2 << 11), *dst(INPUT, 0))
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(MOV, *dst(OUTPUT, 0), *src(INPUT, 0))
        + instruction(RET),
    ),
    "vertexid_vs": program(
        1, [("SV_VertexID", 6, 1)], [("SV_Position", 1), color],
        instruction(96, *dst(INPUT, 0, 1), 6)
        + instruction(103, *dst(OUTPUT, 0), 1)
        + instruction(101, *dst(OUTPUT, 1))
        + instruction(104, 1)
        # Bits 0 and 1 position a full-screen triangle. Bit 2 selects green instead of red.
        + instruction(1, *dst(TEMP, 0, 7), *src(INPUT, 0, 0), 0x4002, 1, 2, 4, 0)
        + instruction(86, *dst(TEMP, 0, 7), *src(TEMP, 0))
        + instruction(50, *dst(OUTPUT, 0, 3), *src(TEMP, 0), *literal(4, -2, 0, 0), *literal(-1, 1, 0, 0))
        + instruction(MOV, *dst(OUTPUT, 0, 12), *literal(0, 0, 0, 1))
        + instruction(50, *dst(OUTPUT, 1), *src(TEMP, 0, 0xaa), *literal(-0.25, 0.25, 0, 0), *literal(1, 0, 0, 1))
        + instruction(RET),
        model=0x50,
    ),
    "instance_vs": program(
        1, [position, color, ("SV_InstanceID", 8, 1)], [("SV_Position", 1), color],
        instruction(95, *dst(INPUT, 0))
        + instruction(95, *dst(INPUT, 1))
        + instruction(96, *dst(INPUT, 2, 1), 8)
        + instruction(103, *dst(OUTPUT, 0), 1)
        + instruction(101, *dst(OUTPUT, 1))
        + instruction(MOV, *dst(OUTPUT, 0, 14), *src(INPUT, 0))
        + instruction(ADD, *dst(OUTPUT, 0, 1), *src(INPUT, 0), *src(INPUT, 1, 0xaa))
        + instruction(MOV, *dst(OUTPUT, 1, 11), *src(INPUT, 1))
        + instruction(86, *dst(OUTPUT, 1, 4), *src(INPUT, 2, 0))
        + instruction(RET),
        model=0x50,
    ),
    "atomic_ps": program(
        0, [], [("SV_Target", 0)],
        instruction(158, 0x11e000, 1, 16)
        + instruction(158, 0x11e000, 2, 4)
        + instruction(158, 0x11e000, 4, 16)
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(104, 2)
        + instruction(167, *dst(TEMP, 1), 0x4001, 0, 0x4001, 0, *src(30, 4))
        + instruction(180, *dst(TEMP, 0, 1), 0x11e000, 2, 0x4002, 0, 0, 0, 0, 0x4001, 1)
        + instruction(168, *dst(30, 1), 0x10000a, 0, 0x4001, 0, *src(TEMP, 1))
        + instruction(173, 0x11e000, 2, 0x4002, 1, 0, 0, 0, 0x4001, 1)
        + instruction(173, 0x11e000, 2, 0x4002, 64, 0, 0, 0, 0x4001, 1)
        + instruction(168, *dst(30, 1), 0x4001, 0x40000000, 0x4001, 0, *literal(0, 0, 0, 0))
        + instruction(MOV, *dst(OUTPUT, 0), *src(TEMP, 1))
        + instruction(RET),
        model=0x50,
    ),
    "buffer_read_ps": program(
        0, [("SV_Position", 1, 15, 3)], [("SV_Target", 0)],
        instruction(162, 0x107000, 0, 4)
        + instruction(162, 0x107000, 1, 16)
        + instruction(100 | (4 << 11), *dst(INPUT, 0, 3), 1)
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(104, 2)
        + instruction(27, *dst(TEMP, 0, 1), *src(INPUT, 0))
        + instruction(167, *dst(OUTPUT, 0, 7), 0x10000a, 0, 0x4001, 0, *src(7, 1))
        + instruction(167, *dst(TEMP, 1, 8), 0x10000a, 0, 0x4001, 0, *src(7, 0, 0))
        + instruction(86, *dst(TEMP, 1, 8), *src(TEMP, 1))
        + instruction(MUL, *dst(OUTPUT, 0, 8), *src(TEMP, 1), *literal(0, 0, 0, 1/255))
        + instruction(RET),
        model=0x50,
    ),
    "pixelstore_ps": program(
        0, [("SV_Position", 1, 15, 3)], [("SV_Target", 0)],
        instruction(156 | (3 << 11), 0x11e000, 1, 0x5555)
        + instruction(100 | (4 << 11), *dst(INPUT, 0, 3), 1)
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(104, 2)
        + instruction(50, *dst(TEMP, 0, 3), *src(INPUT, 0), *literal(2, 1, 0, 0), *literal(-1, 0, 0, 0))
        + instruction(27, *dst(TEMP, 0, 3), *src(TEMP, 0))
        + instruction(50, *dst(TEMP, 1), *src(INPUT, 0, 0x55), *literal(-1, 1, 0, 0), *literal(32.5, -31.5, 0, 1))
        + instruction(164, *dst(30, 1), *src(TEMP, 0), *src(TEMP, 1))
        + instruction(MOV, *dst(OUTPUT, 0), *literal(0, 0, 1, 1))
        + instruction(RET),
        model=0x50,
    ),
    "position_ps": program(
        0, [("SV_Position", 1, 15, 3), ("COLOR", 0, 15, 12)], [("SV_Target", 0)],
        instruction(100 | (4 << 11), *dst(INPUT, 0, 3), 1)
        + instruction(98 | (2 << 11), *dst(INPUT, 1, 12))
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(MUL, *dst(OUTPUT, 0, 3), *src(INPUT, 0), *literal(1/128, 1/96, 0, 0))
        + instruction(MOV, *dst(OUTPUT, 0, 12), *src(INPUT, 1))
        + instruction(RET),
        model=0x50,
    ),
    "unused_vs": program(
        1, [position, color, ("TEXCOORD", 0, 15, 0)], [("SV_Position", 1), color],
        instruction(95, *dst(INPUT, 0))
        + instruction(95, *dst(INPUT, 1))
        + instruction(103, *dst(OUTPUT, 0), 1)
        + instruction(101, *dst(OUTPUT, 1))
        + instruction(MUL, *dst(OUTPUT, 0), *src(INPUT, 0), *literal(1, 1, 1, 1))
        + instruction(MOV, *dst(OUTPUT, 1), *src(INPUT, 1))
        + instruction(RET),
        model=0x50,
    ),
    "grid_vs": program(
        1, [position, color], [("SV_Position", 1), color],
        instruction(95, *dst(INPUT, 0))
        + instruction(95, *dst(INPUT, 1))
        + instruction(103, *dst(OUTPUT, 0), 1)
        + instruction(101, *dst(OUTPUT, 1))
        + instruction(ADD, *dst(OUTPUT, 0, 3), *src(INPUT, 0), *src(INPUT, 1))
        + instruction(MOV, *dst(OUTPUT, 0, 12), *src(INPUT, 0))
        + instruction(MOV, *dst(OUTPUT, 1, 3), *src(INPUT, 1, 0xee))
        + instruction(MOV, *dst(OUTPUT, 1, 12), *literal(0, 0, 0, 1))
        + instruction(RET),
    ),
    "instance_ps": program(
        0, [color], [("SV_Target", 0)],
        instruction(98 | (2 << 11), *dst(INPUT, 0))
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(MOV, *dst(OUTPUT, 0), *src(INPUT, 0))
        + instruction(RET),
    ),
    "blit_vs": blit_vertex(False),
    "swap_vs": blit_vertex(True),
    "blit_ps": program(
        0, [texcoord], [("SV_Target", 0)],
        instruction(90, 0x106000, 0)
        + instruction(88 | (3 << 11), 0x107000, 0, 0x5555)
        + instruction(98 | (2 << 11), *dst(INPUT, 0, 3))
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(69, *dst(OUTPUT, 0), *src(INPUT, 0), *src(7, 0), 0x106000, 0)
        + instruction(RET),
    ),
    "line_ps": line_sample(69),
    "line_gradient_ps": line_sample(73),
    "volume_ps": program(
        0, [texcoord], [("SV_Target", 0)],
        instruction(90, 0x106000, 0)
        + instruction(88 | (5 << 11), 0x107000, 0, 0x5555)
        + instruction(98 | (2 << 11), *dst(INPUT, 0, 3))
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(69 | (1 << 31), (5 << 6) | 2, *dst(OUTPUT, 0),
                      *src(INPUT, 0, 0x04), *src(7, 0), 0x106000, 0)
        + instruction(RET),
        model=0x50,
    ),
    # For a view with a single slice of an array, after blit_vs.
    "slice_ps": program(
        0, [("SV_Position", 1, 15, 0), texcoord], [("SV_Target", 0)],
        instruction(90, 0x106000, 0)
        + instruction(88 | (8 << 11), 0x107000, 0, 0x5555)
        + instruction(98 | (2 << 11), *dst(INPUT, 1, 3))
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(69 | (1 << 31), (8 << 6) | 2, *dst(OUTPUT, 0),
                      *src(INPUT, 1, 0x04), *src(7, 0), 0x106000, 0)
        + instruction(RET),
        model=0x50,
    ),
    "mrt11_ps": mrt(0x40),
    "mrt12_ps": mrt(0x50),
    "eight11_ps": mrt(0x40, [(i / 8, 1 - i / 8, 1, 1) for i in range(8)]),
    "dual12_ps": mrt(0x50, ((1, .5, .25, 1), (0, 1, .5, .25))),
    # The pixel, its depth and its clip-space W.
    "where12_ps": program(
        0, [("SV_Position", 1)], [("SV_Target", 0)],
        instruction(100 | (4 << 11), *dst(INPUT, 0), 1)
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(MUL, *dst(OUTPUT, 0), *src(INPUT, 0), *literal(1 / 64, 1 / 64, 1, 0.25))
        + instruction(RET),
        model=0x50,
    ),
    "red11_ps": program(
        0, [], [("SV_Target", 0, 1)],
        instruction(101, *dst(OUTPUT, 0, 1))
        + instruction(MOV, *dst(OUTPUT, 0, 1), *literal(1, 0, 0, 0))
        + instruction(RET),
    ),
    "solid_ps": program(
        0, [], [("SV_Target", 0)],
        instruction(101, *dst(OUTPUT, 0))
        + instruction(MOV, *dst(OUTPUT, 0), *literal(1, 1, 0, 1))
        + instruction(RET),
    ),
    "sample12_ps": program(
        0, [texcoord], [("SV_Target", 0)],
        instruction(89, 0x208E46, 0, 1)
        + instruction(90, 0x106000, 0)
        + instruction(88 | (3 << 11), 0x107000, 0, 0x5555)
        + instruction(98 | (2 << 11), *dst(INPUT, 0, 3))
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(104, 1)
        + instruction(69, *dst(TEMP, 0), *src(INPUT, 0), *src(7, 0), 0x106000, 0)
        + instruction(MUL, *dst(TEMP, 0), *src(TEMP, 0), *src(TEMP, 0))
        + instruction(MUL, *dst(OUTPUT, 0, 7), *src(TEMP, 0), 0x208006, 0, 0)
        + instruction(MOV, *dst(OUTPUT, 0, 8), *literal(1, 1, 1, 1))
        + instruction(RET),
        model=0x50,
    ),
    "constant12_ps": program(
        0, [], [("SV_Target", 0)],
        instruction(89, 0x208E46, 0, 1)
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(MOV, *dst(OUTPUT, 0), 0x208E46, 0, 0)
        + instruction(RET),
        model=0x50,
    ),
    "uniform_ps": program(
        0, [], [("SV_Target", 0)],
        instruction(89, *cb1, 1)
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(MOV, *dst(OUTPUT, 0), *cb1, 0)
        + instruction(RET),
    ),
    "vs": program(*color_vs),
    "ps": program(*color_ps),
    "material_vs": material_vs,
    "material_ps": textured(),
    "bias_ps": sample_mode(False),
    "gradient_ps": sample_mode(True),
    "cube_ps": textured(cube=True),
    "resinfo_cs": program(
        5, [], [],
        instruction(88 | (3 << 11), 0x107000, 0, 0x5555)
        + instruction(156 | (3 << 11), 0x11E000, 0, 0x5555)
        + instruction(95, 0x20072)
        + instruction(104, 1)
        + instruction(155, 8, 8, 1)
        + instruction(61 | (2 << 11), *dst(TEMP, 0), 0x4001, 0, *src(7, 0))
        + instruction(86, *dst(TEMP, 0), *src(TEMP, 0))
        + instruction(61, *dst(TEMP, 0, 4), 0x4001, 1, *src(7, 0, 0))
        + instruction(MUL, *dst(TEMP, 0), *src(TEMP, 0), *literal(*([1/255] * 4)))
        + instruction(164, *dst(30, 0), 0x20A46, *src(TEMP, 0))
        + instruction(RET),
        model=0x50,
    ),
    "depth_compare_cs": program(
        5, [], [],
        instruction(90 | (1 << 11), 0x106000, 2)
        + instruction(88 | (3 << 11), 0x107000, 0, 0x5555)
        + instruction(156 | (3 << 11), 0x11E000, 0, 0x5555)
        + instruction(95, 0x20072)
        + instruction(104, 1)
        + instruction(155, 8, 8, 1)
        + instruction(71, *dst(TEMP, 0), *literal(0.5, 0.5, 0, 0),
                      0x107006, 0, 0x106000, 2, 0x4001, 0x3F000000)
        + instruction(164, *dst(30, 0), 0x20A46, *src(TEMP, 0))
        + instruction(RET),
        model=0x50,
    ),
    "array_load_ps": array_load(),
    "array_ps": array_sample(False),
    "array_lod": array_sample(True),
    **registers(False),
    **registers(True),
    "vs12": program(*color_vs, model=0x50),
    "ps12": program(*color_ps, model=0x50),
    # Declares the position too, so its registers are the ones that vs12 writes.
    "linked12_ps": program(*tinted([("SV_Position", 1), color], 1), model=0x50),
    "linear12": program(
        0,
        [color],
        [("SV_Target", 0)],
        instruction(98 | (2 << 11), *dst(INPUT, 0))
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(MOV, *dst(OUTPUT, 0), *src(INPUT, 0))
        + instruction(RET),
        model=0x50,
    ),
}
for vector in (0, 1):
    programs[f"extent11_{vector}_ps"] = program(
        0, [], [("SV_Target", 0)],
        instruction(89, *cb1, 2)
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(MOV, *dst(OUTPUT, 0), *cb1, vector)
        + instruction(RET),
    )
for samples in (2, 4, 8):
    programs[f"depth{samples}x_ps"] = depth_samples(samples)
programs["uint11_vs"] = uint_vertex()
programs["switch11_first"] = switch_pixel(0x80000000)
programs["switch11_last"] = switch_pixel(0xffffffff)
programs["switch11_default"] = switch_pixel(None)
programs.update(arithmetic_fixtures())
programs.update(flow_fixtures())
programs["field_cs"] = field_kernel()
programs["group_cs"] = group_kernel()
programs["atomic_cs"] = atomic_kernel()
programs["array_cs"] = array_kernel()
programs["indexed_cs"] = indexed_kernel()
programs["raw_group_cs"] = raw_group_kernel()
programs["image_atomic_cs"] = image_atomic_kernel()
programs["image_cs"] = image_kernel()
programs["integer_cs"] = integer_kernel()
programs.update({f"spill{stride}_cs": spill_kernel(stride) for stride in (8, 16, 64)})
programs["packed_vs"], programs["packed_ps"] = packed_pair()
row_index = ("ROW", 0, 1, None, 1)
row_delta = ("DELTA", 0, 1, None, 2)
programs["varying_vs"] = program(
    1, [position, texcoord, ("SV_InstanceID", 8, 1)],
    [("SV_Position", 1), texcoord, row_index, row_delta],
    instruction(89 | (1 << 11), *cb1, 1)
    + instruction(95, *dst(INPUT, 0))
    + instruction(95, *dst(INPUT, 1, 3))
    + instruction(96, *dst(INPUT, 2, 1), 8)
    + instruction(103, *dst(OUTPUT, 0), 1)
    + instruction(101, *dst(OUTPUT, 1, 3))
    + instruction(101, *dst(OUTPUT, 2, 1))
    + instruction(101, *dst(OUTPUT, 3, 1))
    + instruction(MUL, *dst(OUTPUT, 0), *src(INPUT, 0), 0x4208E46, 1, 0x10100A, 2)
    + instruction(MOV, *dst(OUTPUT, 1, 3), *src(INPUT, 1))
    + instruction(30, *dst(OUTPUT, 2, 1), 0x10100A, 2, 0x4001, 1)
    + instruction(MOV, *dst(OUTPUT, 3, 1), 0x4001, 0xFFFFFFFF)
    + instruction(RET),
)
programs["varying_ps"] = program(
    0, [row_index, row_delta, texcoord], [("SV_Target", 0)],
    instruction(89 | (1 << 11), *cb1, 2)
    + instruction(90, 0x106000, 2)
    + instruction(88 | (3 << 11), 0x107000, 3, 0x5555)
    + instruction(98 | (1 << 11), *dst(INPUT, 0, 1))
    + instruction(98 | (1 << 11), *dst(INPUT, 1, 1))
    + instruction(98 | (2 << 11), *dst(INPUT, 2, 3))
    + instruction(101, *dst(OUTPUT, 0))
    + instruction(104, 2)
    + instruction(69, *dst(TEMP, 0), *src(INPUT, 2), *src(7, 3), 0x106000, 2)
    + instruction(30, *dst(TEMP, 1, 1), 0x10100A, 0, 0x10100A, 1)
    + instruction(50, *dst(TEMP, 0), *src(TEMP, 0),
                  0x6208E46, 1, 1, 0x10000A, 1, 0x4208E46, 1, 0x10000A, 1)
    # Both cb1[2] and cb1[-1] must contribute zero even when cb1[0] is nonzero.
    + instruction(ADD, *dst(TEMP, 0), *src(TEMP, 0), 0x6208E46, 1, 1, 0x10100A, 0)
    + instruction(ADD, *dst(OUTPUT, 0), *src(TEMP, 0), 0x4208E46, 1, 0x10100A, 1)
    + instruction(RET),
)
programs["front_face_ps"] = program(
    0, [texcoord, ("SV_IsFrontFace", 9, 1, 1, 1, 6)], [("SV_Target", 0)],
    instruction(98 | (2 << 11), *dst(INPUT, 0, 3))
    + instruction(99 | (1 << 11), *dst(INPUT, 6, 1), 9)
    + instruction(101, *dst(OUTPUT, 0))
    + instruction(104, 1)
    + instruction(32, *dst(TEMP, 0, 1), 0x10100A, 6, 0x4001, 0xFFFFFFFF)
    + instruction(32, *dst(TEMP, 0, 2), 0x10100A, 6, 0x4001, 0)
    + instruction(1, *dst(OUTPUT, 0, 3), *src(TEMP, 0), 0x4001, 0x3F800000)
    + instruction(MOV, *dst(OUTPUT, 0, 4), 0x10100A, 0)
    + instruction(MOV, *dst(OUTPUT, 0, 8), 0x4001, 0x3F800000)
    + instruction(RET),
)
def edge_walk(axis, forward, channel):
    end = (0x10100a + (1 - axis) * 16, 0)
    coord = (0x10000a + axis * 16, 0)
    bound = (*coord, *end) if forward else (*end, *coord)
    delta = [0, 0, 0, 0]
    delta[axis] = 2 if forward else -2
    return (
        instruction(MOV, *dst(TEMP, 0, 3), *src(INPUT, 0, 4))
        + instruction(MOV, *dst(TEMP, 0, 4), 0x4001, 0x3f800000)
        + instruction(MOV, *dst(TEMP, 1, 1), 0x4001, 0)
        + instruction(48)
        + instruction(49, *dst(TEMP, 2, 1), *bound)
        + instruction(49, *dst(TEMP, 2, 2), 0x4001, 0x3f000000, 0x10002a, 0)
        + instruction(1, *dst(TEMP, 2, 1), 0x10001a, 2, 0x10000a, 2)
        + instruction(24, *dst(TEMP, 2, 2), 0x10000a, 1, 0x4001, 0)
        + instruction(1, *dst(TEMP, 2, 1), 0x10001a, 2, 0x10000a, 2)
        + instruction(3, 0x10000a, 2)
        + instruction(72, *dst(TEMP, 1), *src(TEMP, 0, 4),
                      *src(7, 3, 0xe1 if axis else 0xe4), 0x106000, 2, 0x4001, 0)
        + instruction(50, *dst(TEMP, 0, 3), 0x208046, 1, 0, *literal(*delta), *src(TEMP, 0, 4))
        + instruction(MOV, *dst(TEMP, 0, 4), 0x10001a, 1)
        + instruction(22)
        + instruction(MOV, *dst(TEMP, 3, 1 << channel), *coord)
    )


programs["edge_walk_ps"] = program(
    0, [texcoord], [("SV_Target", 0)],
    instruction(89, *cb1, 1)
    + instruction(90, 0x106000, 2)
    + instruction(88 | (3 << 11), 0x107000, 3, 0x5555)
    + instruction(98 | (2 << 11), *dst(INPUT, 0, 3))
    + instruction(101, *dst(OUTPUT, 0))
    + instruction(104, 4)
    + b"".join(edge_walk(n // 2, n % 2, n) for n in range(4))
    + instruction(MOV, *dst(OUTPUT, 0), *src(TEMP, 3))
    + instruction(RET),
)
programs["search_ps"] = program(
    0, [texcoord], [("SV_Target", 0)],
    instruction(90, 0x106000, 2)
    + instruction(88 | (3 << 11), 0x107000, 3, 0x5555)
    + instruction(98 | (2 << 11), *dst(INPUT, 0, 3))
    + instruction(101, *dst(OUTPUT, 0))
    + instruction(104, 4)
    + instruction(MOV, *dst(TEMP, 3), *literal(0, 0, 0, 1))
    + instruction(MOV, *dst(TEMP, 0, 11), *src(INPUT, 0, 0x44))
    + instruction(MOV, *dst(TEMP, 0, 4), 0x4001, 0xbf800000)
    + instruction(MOV, *dst(TEMP, 1, 7), *literal(-0.125, 0, 1, 0))
    + instruction(48)
    + instruction(49, *dst(TEMP, 2, 1), 0x10002a, 0, 0x4001, 0x40e00000)
    + instruction(49, *dst(TEMP, 2, 2), 0x4001, 0x3e800000, 0x10003a, 0)
    + instruction(1, *dst(TEMP, 2, 1), 0x10001a, 2, 0x10000a, 2)
    + instruction(3, 0x10000a, 2)
    + instruction(ADD, *dst(TEMP, 0, 7), *src(TEMP, 1, 0x24), *src(TEMP, 0, 0x24))
    + instruction(72, *dst(TEMP, 3), *src(TEMP, 0, 4), *src(7, 3), 0x106000, 2, 0x4001, 0)
    + instruction(15, *dst(TEMP, 0, 8), *src(TEMP, 3), *literal(0.5, 0.5, 0, 0))
    + instruction(22)
    + instruction(50, *dst(TEMP, 3, 4), 0x10002a, 0, 0x4001, 0x3e000000, 0x4001, 0x3e000000)
    + instruction(MOV, *dst(OUTPUT, 0), *src(TEMP, 3))
    + instruction(RET),
)
programs["uniform_loop_ps"] = program(
    0, [texcoord], [("SV_Target", 0)],
    instruction(89, *cb1, 2)
    + instruction(90, 0x106000, 2)
    + instruction(88 | (3 << 11), 0x107000, 3, 0x5555)
    + instruction(98 | (2 << 11), *dst(INPUT, 0, 3))
    + instruction(101, *dst(OUTPUT, 0))
    + instruction(104, 3)
    + instruction(MOV, *dst(TEMP, 0), *literal(0, 0, 0, 0))
    + instruction(27, *dst(TEMP, 1, 1), 0x20803a, 1, 1)
    + instruction(MOV, *dst(TEMP, 1, 2), 0x4001, 0)
    + instruction(48)
    + instruction(33, *dst(TEMP, 1, 4), 0x10001a, 1, 0x10000a, 1)
    + instruction(3 | (1 << 18), 0x10002a, 1)
    + instruction(69, *dst(TEMP, 2), *src(INPUT, 0, 0x04), *src(7, 3), 0x106000, 2)
    + instruction(ADD, *dst(TEMP, 0), *src(TEMP, 2), *src(TEMP, 0))
    + instruction(30, *dst(TEMP, 1, 2), 0x10001a, 1, 0x4001, 1)
    + instruction(22)
    + instruction(36, *dst(TEMP, 1, 2), 0x10001a, 1, 0x4001, 0xffffffff)
    + instruction(37, *dst(TEMP, 1, 2), 0x10001a, 1, 0x4001, 1)
    + instruction(83, *dst(TEMP, 1, 2), 0x10001a, 1, 0x4001, 0xffffffff)
    + instruction(32, *dst(TEMP, 1, 2), 0x10001a, 1, 0x4001, 0xffffffff)
    + instruction(50, *dst(TEMP, 0), *src(TEMP, 0), *cb1, 1, *cb1, 0)
    + instruction(55, *dst(OUTPUT, 0), 0x10001a, 1, *src(TEMP, 0), *literal(1, 0, 1, 1))
    + instruction(RET),
)
programs["derivative_ps"] = program(
    0, [texcoord], [("SV_Target", 0)],
    instruction(98 | (2 << 11), *dst(INPUT, 0, 3))
    + instruction(101, *dst(OUTPUT, 0))
    + instruction(104, 1)
    + instruction(MOV, *dst(TEMP, 0), *literal(0, 0, 0, 1))
    + instruction(11, *dst(TEMP, 0, 5), *src(INPUT, 0, 0x10))
    + instruction(12, *dst(TEMP, 0, 2), *src(INPUT, 0, 0x55))
    + instruction(MUL, *dst(OUTPUT, 0), *src(TEMP, 0), *literal(16, 8, 16, 1))
    + instruction(RET),
)
programs["resinfo_ps"] = program(
    0, [texcoord], [("SV_Target", 0)],
    instruction(89, *cb1, 2)
    + instruction(88 | (3 << 11), 0x107000, 3, 0x5555)
    + instruction(98 | (2 << 11), *dst(INPUT, 0, 3))
    + instruction(101, *dst(OUTPUT, 0))
    + instruction(104, 1)
    + instruction(61 | (2 << 11), *dst(TEMP, 0), 0x20800A, 1, 0, *src(7, 3, 0xB4))
    + instruction(86, *dst(TEMP, 0), *src(TEMP, 0))
    + instruction(61, *dst(TEMP, 0, 8), 0x4001, 0, *src(7, 3, 0))
    + instruction(MUL, *dst(OUTPUT, 0), *src(TEMP, 0), *literal(*([1/255] * 4)))
    + instruction(RET),
)
# Reuse one fixed view at two sites, changing only X of the address in the loop.
programs["fetch_loop_ps"] = program(
    0, [], [("SV_Target", 0)],
    instruction(88 | (3 << 11), 0x107000, 3, 0x5555)
    + instruction(101, *dst(OUTPUT, 0))
    + instruction(104, 3)
    + instruction(MOV, *dst(TEMP, 0), *literal(0, 0, 0, 0))
    + instruction(45, *dst(TEMP, 2), *src(TEMP, 0), *src(7, 3))
    + instruction(48)
    + instruction(33, *dst(TEMP, 1, 1), 0x10000a, 0, 0x4001, 8)
    + instruction(3 | (1 << 18), 0x10000a, 1)
    + instruction(45, *dst(TEMP, 1), *src(TEMP, 0), *src(7, 3))
    + instruction(ADD, *dst(TEMP, 2), *src(TEMP, 2), *src(TEMP, 1))
    + instruction(30, *dst(TEMP, 0, 1), 0x10000a, 0, 0x4001, 1)
    + instruction(22)
    + instruction(MOV, *dst(OUTPUT, 0), *src(TEMP, 2))
    + instruction(RET),
)
# Bind the same two Load slots to different combinations of RGBA and R views.
programs["fetch_views_ps"] = program(
    0, [texcoord], [("SV_Target", 0)],
    instruction(88 | (3 << 11), 0x107000, 3, 0x5555)
    + instruction(88 | (3 << 11), 0x107000, 4, 0x5555)
    + instruction(98 | (2 << 11), *dst(INPUT, 0, 3))
    + instruction(101, *dst(OUTPUT, 0))
    + instruction(104, 2)
    + instruction(MUL, *dst(TEMP, 0, 3), *src(INPUT, 0), *literal(2, 2, 0, 0))
    + instruction(27, *dst(TEMP, 0, 3), *src(TEMP, 0))
    + instruction(MOV, *dst(TEMP, 0, 8), 0x4001, 0)
    + instruction(45, *dst(TEMP, 1), *src(TEMP, 0), *src(7, 3))
    + instruction(45, *dst(TEMP, 0), *src(TEMP, 0), *src(7, 4))
    + instruction(ADD, *dst(OUTPUT, 0), *src(TEMP, 0), *src(TEMP, 1))
    + instruction(RET),
)
programs["fetch_ps"] = program(
    0, [texcoord], [("SV_Target", 0)],
    instruction(89, *cb1, 2)
    + instruction(88 | (3 << 11), 0x107000, 3, 0x5555)
    + instruction(98 | (2 << 11), *dst(INPUT, 0, 3))
    + instruction(101, *dst(OUTPUT, 0))
    + instruction(104, 1)
    + instruction(MUL, *dst(TEMP, 0, 3), *src(INPUT, 0), *literal(8, 8, 0, 0))
    + instruction(27, *dst(TEMP, 0, 3), *src(TEMP, 0))
    + instruction(MOV, *dst(TEMP, 0, 8), 0x4001, 0)
    + instruction(45, *dst(TEMP, 0), *src(TEMP, 0), *src(7, 3))
    + instruction(50, *dst(OUTPUT, 0), *src(TEMP, 0), *cb1, 1, *cb1, 0)
    + instruction(RET),
)
depth = ("SV_Depth", 0, 1, None, 3, 0xffffffff)
programs["depth_color11"] = program(
    0, [color], [("SV_Target", 0), depth],
    instruction(98 | (2 << 11), *dst(INPUT, 0))
    + instruction(101, *dst(OUTPUT, 0))
    + instruction(101, 0xc001)
    + instruction(MOV, *dst(OUTPUT, 0), *src(INPUT, 0))
    + instruction(31, 0x10100a, 0)
    + instruction(MOV, 0xc001, 0x4001, 0x3e800000)
    + instruction(18)
    + instruction(MOV, 0xc001, 0x4001, 0x3f400000)
    + instruction(21)
    + instruction(RET),
    model=0x50,
)
if len(sys.argv) > 2:
    programs["layer_vs"] = program(
        1, [position, texcoord, ("SV_InstanceID", 8, 1)],
        [("SV_Position", 1), ("TEXCOORD", 0, 7), ("SV_RenderTargetArrayIndex", 4, 1)],
        instruction(95, *dst(INPUT, 0))
        + instruction(95, *dst(INPUT, 1, 3))
        + instruction(96, *dst(INPUT, 2, 1), 8)
        + instruction(103, *dst(OUTPUT, 0), 1)
        + instruction(101, *dst(OUTPUT, 1, 7))
        + instruction(103, *dst(OUTPUT, 2, 1), 4)
        + instruction(MOV, *dst(OUTPUT, 0), *src(INPUT, 0))
        + instruction(MOV, *dst(OUTPUT, 1, 3), *src(INPUT, 1))
        + instruction(86, *dst(OUTPUT, 1, 4), *src(INPUT, 2, 0))
        + instruction(MOV, *dst(OUTPUT, 2, 1), *src(INPUT, 2, 0))
        + instruction(RET),
        model=0x50,
    )
    programs["extended_ps"] = program(
        0,
        [("SV_Position", 1, 15, 0), texcoord],
        [("SV_Target", 0)],
        instruction(106 | (0x11 << 11))
        + instruction(88 | (3 << 11), 0x107000, 7, 0x5555)
        + instruction(90, 0x106000, 4)
        + instruction(98 | (2 << 11), *dst(INPUT, 1, 3))
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(69 | (1 << 31), (1 << 31) | (3 << 6) | 2, (0x5555 << 6) | 3,
                      *dst(OUTPUT, 0), *src(INPUT, 1), *src(7, 7), 0x106000, 4)
        + instruction(RET),
        model=0x50,
    )
    programs["depth_only11"] = program(
        0, [("SV_Position", 1, 15, 0), texcoord], [depth],
        instruction(88 | (3 << 11), 0x107000, 0, 0x5555)
        + instruction(90, 0x106000, 0)
        + instruction(98 | (2 << 11), *dst(INPUT, 1, 3))
        + instruction(101, 0xc001)
        + instruction(104, 1)
        + instruction(74, *dst(TEMP, 0), *src(INPUT, 1), *src(7, 0), 0x106000, 0, 0x4001, 0)
        + instruction(MOV, 0xc001, 0x10001a, 0)
        + instruction(RET),
    )
    programs["lod_ps"] = textured(True)
    programs["layout_only"] = container([(b"ISGN", signature(color_vs[1], True))])
    programs["scan_bits"] = scan_pixel(0x003f0001, 0xffffffff, 31)
    programs["scan_empty"] = scan_pixel(0x00010002, 0xffffffff, 0)
    programs["scan_wrap"] = scan_pixel(0xffff0001, 1, 1)
    programs["scan_cycle"] = scan_pixel(0xffff0001, 0, 0)
    programs["loop_ps"] = counted_pixel(True)
    programs["loop_immediate"] = counted_pixel(False)
    programs["split_vs"], programs["split_ps"] = packed_pair(True)
    programs["direct_vs"], programs["direct_ps"] = register_pair()
    programs["wide_vs"], programs["wide_ps"] = packed_pair(wide=True)
    programs["cube_gradient"] = sample_mode(True, 6)
    programs["volume_gradient"] = sample_mode(True, 5)
    programs["line_bias_ps"] = line_sample(74)
    programs["line_lod_ps"] = line_sample(72)
    programs["volume_sample_cs"] = program(
        5, [], [],
        instruction(90, 0x106000, 0)
        + instruction(88 | (5 << 11), 0x107000, 0, 0x5555)
        + instruction(156 | (3 << 11), 0x11E000, 0, 0x5555)
        + instruction(95, 0x20072)
        + instruction(104, 1)
        + instruction(155, 8, 8, 1)
        + instruction(72, *dst(TEMP, 0), *literal(0.5, 0.5, 0.75, 0), *src(7, 0), 0x106000, 0, 0x4001, 0)
        + instruction(164, *dst(30, 0), 0x20A46, *src(TEMP, 0))
        + instruction(RET),
        model=0x50,
    )
    programs["array_gradient"] = sample_mode(True, 8)
    programs["cube_lod"] = textured(True, True)


def minimum_shaders():
    # What leastcorner and least of dxil/min16.hlsl do, as Shader Model 5.
    half, sint, uint = 1, 4, 5

    def precise(kind, operand):
        return (operand[0] | 1 << 31, 1 | kind << 14, *operand[1:])

    between = [
        ("A", 0, 3, None, 3, 1, half), ("B", 0, 3, None, 3, 2),
        ("C", 0, 3, None, 2, 3, sint), ("D", 0, 1, None, 1, 4, uint)]
    flags = instruction(106 | 1 << 11 | 1 << 16)
    scaled = (*src(INPUT, 0), *literal(3, 3, 0, 0), *literal(.25, .25, 0, 0))
    return {
        "minimum_vs": program(
            1, [("POSITION", 0, 3, None, 3, 0, half), ("U", 0, 3, 2, 1, 1, uint), ("S", 0, 3, None, 2, 2, sint)],
            [("SV_Position", 1), *between],
            flags
            + instruction(95, *precise(half, dst(INPUT, 0, 3)))
            + instruction(95, *precise(uint, dst(INPUT, 1, 2)))
            + instruction(95, *precise(sint, dst(INPUT, 2, 3)))
            + instruction(103, *dst(OUTPUT, 0), 1)
            + instruction(101, *precise(half, dst(OUTPUT, 1, 3)))
            + instruction(101, *dst(OUTPUT, 2, 3))
            + instruction(101, *precise(sint, dst(OUTPUT, 3, 3)))
            + instruction(101, *precise(uint, dst(OUTPUT, 4, 1)))
            + instruction(MOV, *dst(OUTPUT, 0, 3), *src(INPUT, 0))
            + instruction(MOV, *dst(OUTPUT, 0, 12), *literal(0, 0, .5, 1))
            + instruction(50, *precise(half, dst(OUTPUT, 1, 3)), *precise(half, scaled[:2]), *scaled[2:])
            + instruction(50, *dst(OUTPUT, 2, 3), *scaled)
            + instruction(MOV, *precise(sint, dst(OUTPUT, 3, 3)), *precise(sint, src(INPUT, 2)))
            + instruction(MOV, *precise(uint, dst(OUTPUT, 4, 1)), *precise(uint, src(INPUT, 1, 0x55)))
            + instruction(RET),
            model=0x50,
        ),
        "minimum_ps": program(
            0, [("SV_Position", 1, 15, 0), *between],
            [("SV_Target", 0, 15, None, 3, 0, half), ("SV_Target", 0)],
            flags
            + instruction(98 | 2 << 11, *precise(half, dst(INPUT, 1, 3)))
            + instruction(98 | 2 << 11, *dst(INPUT, 2, 3))
            + instruction(98 | 1 << 11, *precise(sint, dst(INPUT, 3, 3)))
            + instruction(98 | 1 << 11, *precise(uint, dst(INPUT, 4, 1)))
            + instruction(101, *precise(half, dst(OUTPUT, 0)))
            + instruction(101, *dst(OUTPUT, 1))
            + instruction(104, 1)
            + instruction(ADD, *dst(TEMP, 0, 3), *src(INPUT, 1), *modified(1, src(INPUT, 2)))
            + instruction(49, *dst(TEMP, 0, 3), *literal(.01, .01, 0, 0), *modified(2, src(TEMP, 0)))
            + instruction(60, *dst(TEMP, 0, 1), *src(TEMP, 0, 0), *src(TEMP, 0, 0x55))
            + instruction(1, *dst(TEMP, 0, 1), *src(TEMP, 0, 0), 0x4001, 0x3f800000)
            + instruction(MOV, *precise(half, dst(OUTPUT, 0, 1)), *src(TEMP, 0, 0))
            + instruction(MOV, *precise(half, dst(OUTPUT, 0, 14)), *literal(0, .1, -2.5, 3 / (1 << 24)))
            + instruction(43, *dst(OUTPUT, 1, 3), *precise(sint, src(INPUT, 3)))
            + instruction(86, *dst(OUTPUT, 1, 4), *precise(uint, src(INPUT, 4, 0)))
            + instruction(MOV, *dst(OUTPUT, 1, 8), *src(TEMP, 0, 0))
            + instruction(RET),
            model=0x50,
        ),
    }


def deferred_shaders():
    # Each G-buffer channel contributes to the final image. COLOR.xyz points
    # towards a shadow cube face, COLOR.w is the material's green intensity.
    gbuffer = program(
        0, [color], [("SV_Target", 0)] * 4,
        instruction(90 | (1 << 11), 0x106000, 0)
        + instruction(88 | (6 << 11), 0x107000, 0, 0x5555)
        + instruction(98 | (2 << 11), *dst(INPUT, 0))
        + b"".join(instruction(101, *dst(OUTPUT, i)) for i in range(4))
        + instruction(104, 1)
        + instruction(71, *dst(TEMP, 0), *src(INPUT, 0), *src(7, 0, 0), 0x106000, 0, 0x4001, 0x3f000000)
        + instruction(MUL, *dst(OUTPUT, 0), *src(TEMP, 0, 0), *literal(160/255, 0, 0, 0))
        + instruction(MUL, *dst(OUTPUT, 1), *src(INPUT, 0, 0xff), *literal(0, 1, 0, 0))
        + instruction(MOV, *dst(OUTPUT, 2), *literal(0, 0, 64/255, 0))
        + instruction(MOV, *dst(OUTPUT, 3), *literal(0, 0, 32/255, 1))
        + instruction(RET),
    )
    # Combine at full resolution, then box-filter each preceding mip. Swap
    # red and blue on downsampling so a stale or skipped mip changes pixels.
    def post(level):
        w, h = 1920 >> level, 1080 >> level
        count = 1 if level else 4
        code = (
            instruction(90, 0x106000, 0)
            + b"".join(instruction(88 | (3 << 11), 0x107000, i, 0x5555) for i in range(count))
            + instruction(156 | (3 << 11), 0x11e000, 0, 0x5555)
            + instruction(95, 0x20072)
            + instruction(104, 3)
            + instruction(155, 16, 5, 1)
            + instruction(86, *dst(TEMP, 0, 3), 0x20046)
            + instruction(50, *dst(TEMP, 0, 3), *src(TEMP, 0), *literal(1/w, 1/h, 0, 0),
                          *literal(.5/w, .5/h, 0, 0))
        )
        for i in range(count):
            code += instruction(72, *dst(TEMP, 2 if i else 1), *src(TEMP, 0), *src(7, i),
                                0x106000, 0, 0x4001, 0)
            if i:
                code += instruction(ADD, *dst(TEMP, 1), *src(TEMP, 1), *src(TEMP, 2))
        code += instruction(164, *dst(30, 0), 0x20a46, *src(TEMP, 1, 0xc6 if level else 0xe4))
        return program(5, [], [], code + instruction(RET), model=0x50)

    composite = program(
        0, [color], [("SV_Target", 0)],
        instruction(90, 0x106000, 0)
        + instruction(88 | (3 << 11), 0x107000, 0, 0x5555)
        + instruction(98 | (2 << 11), *dst(INPUT, 0))
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(104, 2)
        + b"".join(instruction(72, *dst(TEMP, i), *src(INPUT, 0), *src(7, 0),
                               0x106000, 0, 0x4001, 0x40400000 if i else 0) for i in range(2))
        + instruction(MUL, *dst(TEMP, 0), *src(TEMP, 0), *literal(*([.75]*4)))
        + instruction(50, *dst(OUTPUT, 0), *src(TEMP, 1), *literal(*([.25]*4)), *src(TEMP, 0))
        + instruction(RET),
    )
    return {"gbuffer_ps": gbuffer, "composite_ps": composite,
            **{f"post{i}_cs": post(i) for i in range(4)}}


def primed_shaders():
    # cb1: color, (alpha scale, loop scale, depth, cutoff), tint. t3 holds the texture.
    cutoff = src(TEMP, 4, 0x00)

    def pixel(code, outputs=1, extra=()):
        return program(
            0, [texcoord], [("SV_Target", 0)] * outputs + list(extra),
            instruction(89, *cb1, 3)
            + instruction(90, 0x106000, 2)
            + instruction(88 | (3 << 11), 0x107000, 3, 0x5555)
            + instruction(98 | (2 << 11), *dst(INPUT, 0, 3))
            + b"".join(instruction(101, *dst(OUTPUT, i)) for i in range(outputs))
            + (instruction(101, 0xc001) if extra else b"")
            + instruction(104, 6)
            + code
            + instruction(RET),
            model=0x50,
        )

    def level0(target, coordinate):
        return instruction(72, *dst(TEMP, target), *coordinate, *src(7, 3), 0x106000, 2, 0x4001, 0)

    def loop(body, target):
        return (
            instruction(MOV, *dst(TEMP, 0, 4), 0x4001, 0)
            + instruction(MOV, *dst(TEMP, target), 0x4001, 0)
            + instruction(48)
            + instruction(33, *dst(TEMP, 0, 8), *src(TEMP, 0, 0xaa), 0x4001, 4)
            + instruction(3 | (1 << 18), 0x10003a, 0)
            + body
            + instruction(30, *dst(TEMP, 0, 4), *src(TEMP, 0, 0xaa), 0x4001, 1)
            + instruction(22)
        )

    # Sixteen dependent samples. Each output is long next to any discard.
    start = instruction(MOV, *dst(TEMP, 0, 3), *src(INPUT, 0))
    shade = loop(
        b"".join(
            level0(2, src(TEMP, 0))
            + instruction(50, *dst(TEMP, 1), *src(TEMP, 1), *literal(*[.625] * 4), *src(TEMP, 2))
            + instruction(50, *dst(TEMP, 0, 3), *src(TEMP, 2), *literal(.375, .75, 0, 0), *src(TEMP, 0))
            for _ in range(4)
        ), 1)
    color0 = instruction(50, *dst(OUTPUT, 0), *src(TEMP, 1), *cb1, 2, *cb1, 0)
    color1 = instruction(50, *dst(OUTPUT, 1), *src(TEMP, 1, 0x1b), *cb1, 2, *cb1, 0)

    def cut(value):
        return (
            instruction(50, *dst(TEMP, 4, 1), *value, 0x20800a, 1, 1, *modified(1, (0x20803a, 1, 1)))
            + instruction(49, *dst(TEMP, 4, 2), *cutoff, 0x4001, 0)
            + instruction(13 | (128 << 11), 0x10001a, 4)
        )

    sample = instruction(69, *dst(TEMP, 3), *src(INPUT, 0), *src(7, 3), 0x106000, 2)
    walk = loop(
        level0(5, src(TEMP, 0))
        + instruction(50, *dst(TEMP, 3), *src(TEMP, 3), 0x208556, 1, 1, *src(TEMP, 5))
        + instruction(ADD, *dst(TEMP, 0, 3), *src(TEMP, 0), *literal(.21875, .40625, 0, 0)), 3)
    return {
        "prime_vs": program(
            1, [position, texcoord], [("SV_Position", 1), texcoord],
            instruction(89, *cb1, 2)
            + instruction(95, *dst(INPUT, 0))
            + instruction(95, *dst(INPUT, 1, 3))
            + instruction(103, *dst(OUTPUT, 0), 1)
            + instruction(101, *dst(OUTPUT, 1, 3))
            + instruction(50, *dst(OUTPUT, 0), *src(INPUT, 0), *cb1, 0, *cb1, 1)
            + instruction(50, *dst(OUTPUT, 1, 3), *src(INPUT, 1), *literal(1.7, .9, 0, 0),
                          *src(INPUT, 0))
            + instruction(RET),
        ),
        # Moves its mesh by a texel, the same one for all of its vertices.
        "prime_sway_vs": program(
            1, [position, texcoord], [("SV_Position", 1), texcoord],
            instruction(89, *cb1, 2)
            + instruction(90, 0x106000, 2)
            + instruction(88 | (3 << 11), 0x107000, 3, 0x5555)
            + instruction(95, *dst(INPUT, 0))
            + instruction(95, *dst(INPUT, 1, 3))
            + instruction(103, *dst(OUTPUT, 0), 1)
            + instruction(101, *dst(OUTPUT, 1, 3))
            + instruction(104, 2)
            + level0(0, literal(.109375, .171875, 0, 0))
            + instruction(50, *dst(TEMP, 1), *src(INPUT, 0), *cb1, 0, *cb1, 1)
            + instruction(50, *dst(OUTPUT, 0), *src(TEMP, 0), *literal(1, .5, 0, 0), *src(TEMP, 1))
            + instruction(50, *dst(OUTPUT, 1, 3), *src(INPUT, 1), *literal(1.7, .9, 0, 0),
                          *src(INPUT, 0))
            + instruction(RET),
        ),
        "prime_flat_ps": pixel(instruction(MOV, *dst(OUTPUT, 0), *cb1, 0)),
        "prime_long_ps": pixel(start + shade + color0),
        "prime_cut_ps": pixel(sample + cut(src(TEMP, 3, 0xff)) + start + shade + color0),
        "prime_walk_ps": pixel(start + walk + cut(src(TEMP, 3, 0x55)) + start + shade + color0),
        # The light and the alpha share a register until the end, where the discard is.
        # Its gradients come before the discard and must stay whole.
        "prime_late_ps": pixel(
            sample + instruction(MOV, *dst(TEMP, 5), *src(TEMP, 3)) + start + shade
            + instruction(50, *dst(TEMP, 3, 7), *src(TEMP, 1), *src(TEMP, 5), *src(TEMP, 5, 0x1b))
            + instruction(ADD, *dst(TEMP, 0, 3), *src(TEMP, 0), *src(INPUT, 0))
            + instruction(69, *dst(TEMP, 1), *src(TEMP, 0), *src(7, 3), 0x106000, 2)
            + instruction(ADD, *dst(TEMP, 1), *src(TEMP, 1), *src(TEMP, 3, 0x24))
            + cut(src(TEMP, 3, 0xff)) + color0),
        # Its second discard looks at a value that the first one does not know.
        "prime_twice_ps": pixel(
            sample + cut(src(TEMP, 3, 0xff)) + level0(5, src(INPUT, 0)) + start + shade
            + cut(src(TEMP, 5, 0x55)) + color0),
        "prime_dot_ps": pixel(
            sample + instruction(17, *dst(TEMP, 3, 8), *src(TEMP, 3), *literal(.5, .25, .125, .125))
            + cut(src(TEMP, 3, 0xff)) + start + shade + color0),
        "prime_depth_ps": pixel(
            start + shade + color0 + instruction(MOV, 0xc001, 0x20802a, 1, 1), extra=(depth,)),
        "prime_pair_ps": pixel(start + shade + color0 + color1, outputs=2),
        "prime_cut_pair_ps": pixel(
            sample + cut(src(TEMP, 3, 0xff)) + start + shade + color0 + color1, outputs=2),
        # Discards as prime_cut_ps when the alpha of the color is zero, and by another
        # channel otherwise. It says so twice: in a selection and in a branch.
        "prime_choice_ps": pixel(
            sample + instruction(57, *dst(TEMP, 5, 1), 0x20803a, 1, 0, 0x4001, 0)
            + instruction(55, *dst(TEMP, 3, 8), 0x10000a, 5, *src(TEMP, 3, 0x55), *src(TEMP, 3, 0xff))
            + instruction(31 | (1 << 18), 0x10000a, 5)
            + instruction(MOV, *dst(TEMP, 3, 8), *src(TEMP, 3, 0x55))
            + instruction(21)
            + cut(src(TEMP, 3, 0xff)) + start + shade + color0),
    }


def crowd_shaders():
    # As many bindings as the materials of an engine: cb0 to cb3 in each stage, t0 to t6.
    # Only cb1 has more than zeros in the vertex shader.
    def cb(slot, row):
        return (0x208E46, slot, row)

    buffers = b"".join(instruction(89, 0x208E46, i, 4) for i in range(4))
    images = b"".join(
        instruction(90, 0x106000, i) + instruction(88 | (3 << 11), 0x107000, i, 0x5555) for i in range(7))

    def pixel(discard):
        code = b"".join(
            instruction(69, *dst(TEMP, 1), *src(INPUT, 0), *src(7, i), 0x106000, i)
            + instruction(50, *dst(TEMP, 0), *src(TEMP, 0), *literal(*[.625] * 4), *src(TEMP, 1))
            for i in range(7))
        if discard:
            code += instruction(49, *dst(TEMP, 1, 1), *src(TEMP, 1), *literal(*[.25] * 4))
            code += instruction(13 | (1 << 18), 0x10000a, 1)
        return program(
            0, [texcoord], [("SV_Target", 0)],
            buffers + images
            + instruction(98 | (2 << 11), *dst(INPUT, 0, 3))
            + instruction(101, *dst(OUTPUT, 0))
            + instruction(104, 2)
            + instruction(MOV, *dst(TEMP, 0), *cb(0, 0))
            + code
            + instruction(ADD, *dst(TEMP, 0), *src(TEMP, 0), *cb(2, 1))
            + instruction(ADD, *dst(TEMP, 0), *src(TEMP, 0), *cb(3, 2))
            + instruction(50, *dst(OUTPUT, 0), *src(TEMP, 0), *cb(1, 2), *cb(1, 0))
            + instruction(RET),
            model=0x50,
        )

    return {
        "crowd_vs": program(
            1, [position, texcoord], [("SV_Position", 1), texcoord],
            buffers
            + instruction(95, *dst(INPUT, 0))
            + instruction(95, *dst(INPUT, 1, 3))
            + instruction(103, *dst(OUTPUT, 0), 1)
            + instruction(101, *dst(OUTPUT, 1, 3))
            + instruction(104, 1)
            + instruction(50, *dst(TEMP, 0), *src(INPUT, 0), *cb(1, 0), *cb(1, 1))
            + b"".join(instruction(ADD, *dst(TEMP, 0), *src(TEMP, 0), *cb(i, 3)) for i in (0, 2, 3))
            + instruction(MOV, *dst(OUTPUT, 0), *src(TEMP, 0))
            + instruction(MOV, *dst(OUTPUT, 1, 3), *src(INPUT, 1))
            + instruction(RET),
        ),
        "crowd_ps": pixel(False),
        "crowd_cut_ps": pixel(True),
    }


def faded_shaders():
    # Row 0 of cb1 scales the color in the vertex shader. In the pixel shader the first
    # rows scale it again, and the last one is added or is a limit.
    def pixel(code, outputs=1):
        return program(
            0, [color], [("SV_Target", 0)] * outputs,
            instruction(89, *cb1, 3)
            + instruction(98 | (2 << 11), *dst(INPUT, 0))
            + b"".join(instruction(101, *dst(OUTPUT, i)) for i in range(outputs))
            + instruction(104, 1)
            + code
            + instruction(RET),
        )

    scale = instruction(MUL, *dst(OUTPUT, 0), *src(INPUT, 0), *cb1, 0)
    return {
        "faded_vs": program(
            1, [position, color], [("SV_Position", 1), color],
            instruction(89, *cb1, 1)
            + instruction(95, *dst(INPUT, 0))
            + instruction(95, *dst(INPUT, 1))
            + instruction(103, *dst(OUTPUT, 0), 1)
            + instruction(101, *dst(OUTPUT, 1))
            + instruction(MOV, *dst(OUTPUT, 0), *src(INPUT, 0))
            + instruction(MUL, *dst(OUTPUT, 1), *src(INPUT, 1), *cb1, 0)
            + instruction(RET),
        ),
        "faded_ps": pixel(scale),
        "faded_sum_ps": pixel(
            instruction(50, *dst(OUTPUT, 0), *src(INPUT, 0), *cb1, 0, *cb1, 2)),
        # The greater of the two, between zero and one.
        "faded_limit_ps": pixel(
            instruction(MUL, *dst(TEMP, 0), *src(INPUT, 0), *cb1, 0)
            + instruction(52, *dst(TEMP, 0), *src(TEMP, 0), *cb1, 2)
            + instruction(MOV | 0x2000, *dst(OUTPUT, 0), *src(TEMP, 0))),
        # The second color has no alpha, and takes the one of the first in each channel.
        "faded_pair_ps": pixel(
            scale + instruction(MUL, *dst(OUTPUT, 1, 7), *src(INPUT, 0, 0xff), *cb1, 1)
            + instruction(MOV, *dst(OUTPUT, 1, 8), 0x4001, 0), outputs=2),
    }


def patch_shaders():
    # A three-point triangle. HS b0 supplies four factors and DS b0 scales
    # interpolated positions. Identical register numbers must stay independent.
    point = [("CONTROL", 0)]
    vertex = program(
        1, [position], point,
        instruction(95, *dst(INPUT, 0)) + instruction(101, *dst(OUTPUT, 0))
        + instruction(MOV, *dst(OUTPUT, 0), *src(INPUT, 0)) + instruction(RET), 0x50,
    )
    def patch(stage, outputs, code):
        usage = 14 if stage == 3 else 0
        factors = [("SV_TessFactor", 13, 1, usage)] * 3 + [("SV_InsideTessFactor", 14, 1, usage)]
        constants = bytearray(signature(factors, stage == 4))
        for index in range(3):
            constants[12 + 24 * index:16 + 24 * index] = words(index)
        return container([
            (b"ISGN", signature(point, True)),
            (b"OSGN", signature(outputs, False)),
            (b"PCSG", constants),
            (b"SHEX", words(stage << 16 | 0x50, 2 + len(code) // 4) + code),
        ])

    count = instruction(147 | (3 << 11))
    triangle = instruction(149 | (2 << 11))
    buffer = instruction(89, 0x208e46, 0, 1)
    hull = patch(
        3, point,
        instruction(113) + count + instruction(148 | (3 << 11)) + triangle
        + instruction(150 | (1 << 11)) + instruction(151 | (3 << 11))
        + instruction(152, 0x42800000) + buffer + instruction(115)
        + b"".join(instruction(103, *dst(OUTPUT, i, 1), 17 + i) for i in range(4))
        + b"".join(instruction(MOV, *dst(OUTPUT, i, 1), 0x20800a + 16 * i, 0, 0) for i in range(4))
        + instruction(RET),
    )
    domain = patch(
        4, [("SV_Position", 1)],
        count + triangle + buffer + instruction(95, 0x1c072) + instruction(95, 0x2190f2, 3, 0)
        + instruction(103, *dst(OUTPUT, 0), 1) + instruction(104, 1)
        + instruction(MUL, *dst(TEMP, 0), 0x1c006, 0x219e46, 0, 0)
        + instruction(50, *dst(TEMP, 0), 0x1c556, 0x219e46, 1, 0, *src(TEMP, 0))
        + instruction(50, *dst(TEMP, 0), 0x1caa6, 0x219e46, 2, 0, *src(TEMP, 0))
        + instruction(MUL, *dst(OUTPUT, 0), *src(TEMP, 0), 0x208e46, 0, 0)
        + instruction(RET),
    )
    return {"patch_vs": vertex, "patch_hs": hull, "patch_ds": domain}


if not only12:
    programs.update(patch_shaders())
    programs.update(deferred_shaders())
    programs.update(primed_shaders())
    programs.update(crowd_shaders())
    programs.update(faded_shaders())

if only12:
    shared = {
        "add_cs", "blit_ps", "blit_vs", "constant12_ps", "instance_ps", "instance_vs", "line_ps",
        "linear12", "mrt12_ps", "ps12", "sample12_ps", "solid_ps", "tile_cs", "vs12",
        "registers_vs", "registers_ps", "sparse_vs", "sparse_ps",
        "filter_cs", "volume_ps", "line_gradient_ps", "slice_ps",
        "dual12_ps", "linked12_ps", "load_cs", "rooted_cs", "shared_cs", "skin_cs",
        "span_cs", "total_cs", "where12_ps",
    }
    if shared - programs.keys():
        raise SystemExit("unknown D3D12 shader")
    programs = {k: v for k, v in programs.items() if k in shared}
    programs.update(minimum_shaders())
    # Read an R32_UINT texture and typed buffer. Include alpha in the sum:
    # a normal R32 view would supply a one for that missing component.
    programs["nullviews_cs"] = program(
        5, [], [],
        instruction(88 | (3 << 11), 0x107000, 0, 0x4444)
        + instruction(88 | (1 << 11), 0x107000, 1, 0x4444)
        + instruction(156 | (3 << 11), 0x11E000, 0, 0x4444)
        + instruction(104, 2)
        + instruction(155, 1, 1, 1)
        + instruction(45, *dst(TEMP, 0), *literal(0, 0, 0, 0), *src(7, 0))
        + instruction(45, *dst(TEMP, 1), *literal(0, 0, 0, 0), *src(7, 1))
        + instruction(30, *dst(TEMP, 0, 1), *src(TEMP, 0, 0), *src(TEMP, 0, 0xff))
        + instruction(30, *dst(TEMP, 0, 1), *src(TEMP, 0), *src(TEMP, 1))
        + instruction(30, *dst(TEMP, 0, 1), *src(TEMP, 0), 0x4001, 0xabc)
        + instruction(164, *dst(30, 0), *literal(0, 0, 0, 0), *src(TEMP, 0, 0))
        + instruction(RET),
        model=0x50,
    )
    programs["logic_ps"] = program(
        0, [], [("SV_Target", 0, 1, None, 1)],
        instruction(101, *dst(OUTPUT, 0, 1))
        + instruction(MOV, *dst(OUTPUT, 0, 1), 0x4001, 0x5a)
        + instruction(RET),
    )
    # The paint is yellow only for an eight-sample rasterizer.
    programs["paint8_ps"] = program(
        0, [], [("SV_Target", 0)],
        instruction(101, *dst(OUTPUT, 0))
        + instruction(104, 1)
        + instruction(111, *dst(TEMP, 0, 1), 0xe006)
        + instruction(MUL, *dst(OUTPUT, 0), 0x10000a, 0, *literal(0.125, 0.125, 0, 0.125))
        + instruction(RET),
    )
    # Last and first red, sample count / 16, and X of the last position.
    programs["eight_ps"] = program(
        0, [], [("SV_Target", 0)],
        instruction(88 | ((4 | (8 << 5)) << 11), 0x107000, 0, 0x5555)
        + instruction(101, *dst(OUTPUT, 0))
        + instruction(104, 1)
        + instruction(46, *dst(OUTPUT, 0, 1), *literal(0, 0, 0, 0), *src(7, 0), 0x4001, 7)
        + instruction(46, *dst(OUTPUT, 0, 2), *literal(0, 0, 0, 0), *src(7, 0, 0), 0x4001, 0)
        + instruction(111, *dst(TEMP, 0, 1), *src(7, 0))
        + instruction(MUL, *dst(OUTPUT, 0, 4), 0x10000a, 0, *literal(*([1 / 16] * 4)))
        + instruction(110, *dst(TEMP, 0, 3), *src(7, 0), 0x4001, 7)
        + instruction(MOV, *dst(OUTPUT, 0, 8), 0x10000a, 0)
        + instruction(RET),
    )

lines = []
for name, program_bytes in programs.items():
    lines.append(f"static const unsigned char {name}[] = {{{', '.join(hex(b) for b in program_bytes)}}};\n")
    if len(sys.argv) > 2:
        Path(sys.argv[2], name + ".dxbc").write_bytes(program_bytes)
# Untouched if nothing changed, so that the probes which include it are not out of date again.
header, text = Path(sys.argv[1]), "".join(lines)
if not header.is_file() or header.read_text() != text:
    header.write_text(text)
