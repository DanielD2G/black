"""Additional pinned FEX x64 register fixtures for check-fex-lanes.

The caller provides fex_vectors as vectors and verifies grouped_sources before
prepare. No paths, macros or assembler directives from a fixture are executed.
"""

import hashlib
import json
import os
import re

if "vectors" not in globals():
    import fex_vectors as vectors


SUITE = ({
    "3DNow": "B7",
    "Secondary/xsave": "xsave xsave_avx xsave_avx_x87 xsave_sse xsave_x87",
    "X87": """
        D8_D0 D9_F4_02 DC_D0 DC_D9 DD_C8 DE_D0 DF_C8 DF_D0 DF_D8
        FST_AddrModes FScaleFXtract FXAM_Simple LoadAtBoundary Memcopy MemcopyWithCPUID
    """,
    "X87_F64": """
        D9_00_F64 D9_F2_F64 D9_F3_2_F64 D9_F4_02_F64 D9_F6_F64 D9_F7_F64 D9_F9_2_F64
        D9_FB_F64 D9_FE_F64 DB_02_F64 DB_03_F64 DF_02_F64 FCOM_F64 FLDCW_F64
        FScaleFXtract_F64 fsincos_neg_zero_F64
    """,
}, "68232b695787232dabe596aa42c6c058d7f1b77a19c7ed41d88dc77ff970b538")
DIAGNOSTICS = ({"3DNow": "86 87 96 97"},
               "17b353bf111537009861604184f16d128823ed9e0c6e4e06777f715f8c78d6e1")
HELPERS = {
    "checkprecision.mac": "d8848ce500f0b790a0e61cbdcf926e5eb64a50119a276baadf16cc25fcd5f2f0",
    "xsave_macros.mac": "ff96b5f4f28fd3cd56d9de50f856d7eb811af4fd509e209b0ca83fef61ff15d5",
}
require = vectors.require


def statements(text):
    return [" ".join(line.lower().split()) for raw in text.splitlines() if (line := raw.partition(";")[0].strip())]


def macros(raw):
    result = {}
    for match in re.finditer(r"^%macro (\w+) ([0-3])[^\n]*\n(.*?)^%endmacro\s*$",
                             raw.decode("ascii"), re.M | re.S):
        result[match[1]] = (int(match[2]), statements(match[3]))
    return result


def expand(lines, definitions):
    out = []
    for line in lines:
        op, _, params = line.partition(" ")
        if op not in definitions:
            out.append(line)
            continue
        count, body = definitions[op]
        args = [arg.strip() for arg in params.split(",")] if params else []
        require(len(args) == count and all(re.fullmatch(rf"(?:rel )?{vectors.LABEL}", a) for a in args),
                "invalid macro argument")
        for statement in body:
            for i, arg in enumerate(args, 1):
                statement = statement.replace(f"%{i}", arg)
            out.append(statement.replace("[ ", "[").replace(" ]", "]"))
        require(len(out) <= 1024, "helper expansion limit")
    return out


def prepare(directory, read_regular, fixtures):
    """Read only pinned helper bodies and keep their data independent of RegData."""
    helpers = {}
    child = os.open("Includes", os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=directory)
    try:
        for name, digest in HELPERS.items():
            raw = read_regular(child, name)
            require(hashlib.sha256(raw).hexdigest() == digest, "unknown " + name)
            helpers[name] = macros(raw)
    finally:
        os.close(child)

    for path, raw in fixtures.items():
        if b"%include" not in raw:
            continue
        config, lines = parse(raw)
        header = raw.partition(b"%endif")[0]
        avx = lines[:1] == ["%define is_avx"]
        if avx:
            lines.pop(0)
        require(lines, "missing include")
        match = re.fullmatch(r'%include "([a-z_]+\.mac)"', lines.pop(0))
        require(match and match[1] in helpers, "unknown include")
        helper = helpers[match[1]].copy()
        if match[1] == "xsave_macros.mac":
            require(config.get("HostFeatures") == (["AVX"] if avx else ["XSAVE"]), "bad AVX selector")
            # The nested move_to_xmm macro selects the encoding at assembly time.
            move = "vmovaps ymm" if avx else "movaps xmm"
            helper["set_up_xmm_state"] = (1, [f"{move}{i}, [rel %1 + 32 * {i}]" for i in range(16)])
        else:
            require(not avx, "invalid AVX selector")
        fixtures[path] = header + b"%endif\n" + "\n".join(expand(lines, helper)).encode()


def parse(raw):
    header, body = raw.decode("utf-8").strip().split("%endif")
    match = re.fullmatch(r"(?:;[^\n]*\n)*%ifdef CONFIG\n(.*)", header, re.S)
    require(match, "missing CONFIG")
    config = json.loads(match[1], object_pairs_hook=vectors.unique)
    require(isinstance(config, dict), "invalid config")
    return config, statements(body)


def memory_base(config):
    if "MemoryRegions" not in config:
        return 0xe0000000
    require(config["MemoryRegions"] == {"0x100000000": "4096"}, "unknown memory region")
    return 0x100000000


def data_base(raw):
    return memory_base(parse(raw)[0])


def constants(lines):
    fill = {
        "times 4096 db 0": "times 256 dq 0, 0",
        "times 8 dq 0": "dq " + ", ".join(["0"] * 8),
        "times 32 db 0": "dq 0, 0, 0, 0",
        "times 1000 db 0xff": "dq " + ", ".join(["0xffffffffffffffff"] * 125),
    }
    data = []
    for line in lines:
        if match := re.fullmatch(rf"({vectors.LABEL}): (.+)", line):
            data.append(match[1] + ":")
            line = match[2]
        if match := re.fullmatch(r"dq \((1|10b|11b) << (6[23])\)( \| 1)?", line):
            word = (vectors.number(match[1]) << int(match[2])) | bool(match[3])
            line = f"dq {word:#x}"
        data.append(fill.get(line, line))
    return vectors.constants(data)


def body_instructions(lines, labels):
    if "%macro examine_packed 2" in lines:
        start, stop = lines.index("%macro examine_packed 2"), lines.index("%endmacro")
        require(start < stop <= start + 16, "invalid packed macro")
        lines = lines[:start] + expand(lines[stop + 1:], {"examine_packed": (2, lines[start+1:stop])})
    tail = []
    if "hlt" in lines:
        require(len(lines) >= 5 and lines[-5] in ("je good", "jp good")
                and lines[-4:] == ["mov rax, 0", "hlt", "good:", "mov rax, 1"], "unknown stop branch")
        tail = vectors.instructions([*lines[-5:-3], "jmp finish", *lines[-2:], "finish:"], labels)
        lines = lines[:-5]
    code = []
    for line in lines:
        if line in ("xsave [rsp]", "xrstor [rsp]", "cpuid"):
            code.append(line)
        elif re.fullmatch(r"db 0x(?:dc, 0xd[19]|dd, 0xc9|de, 0xd1|df, 0x(?:[cd]9|d1))", line):
            # Preserve the alternate x87 encodings, not the canonical GAS mnemonic.
            code.append(".byte " + line[3:])
        elif match := re.fullmatch(r"(pfrcpv?|pfrsqrtv?) (mm[0-7]), \[rel (\w+)\]", line):
            name, reg, label = match.groups()
            require(label in labels, "unknown reciprocal source")
            if name.endswith("v"):
                selector = 0x86 if name == "pfrcpv" else 0x87
                code.extend((f".byte 0x0f, 0x0f, {5 + 8 * int(reg[-1])}",
                             f".long {labels[label]} - . - 5", f".byte {selector}"))
            else:
                code.append(f"{name} {reg}, [rip + {labels[label]}]")
        elif match := re.fullmatch(r"db 0x0f, 0x0f, 0x(05|0d|15|1d), 0x1c, 0x00, 0x00, 0x00, 0xb7", line):
            # FEX encodes PMULHRW with a displacement into the inline data following HLT.
            reg = int(match[1], 16) >> 3
            label = f"data{reg + 1}"
            require(label in labels, "missing PMULHRW source")
            code.append(f"pmulhrw mm{reg}, [rip + {labels[label]}]")
        elif re.fullmatch(r"(?:fst|mov r(?:9|10)d,) dword \[rdx \+ rsi(?: \* 4)? \+ 0xa\]", line):
            code.append(line.replace("dword [", "dword PTR ["))
        else:
            line = line.replace("dword[", "dword [").replace("[rel data2+8]", "[rel data2 + 8]")
            line = line.replace("test ah, 041h", "test ah, 0x41").replace("setnb al", "setnc al")
            line = line.replace("(0x100000000 + 0x1000 - 16)", "0x100000ff0")
            line = line.replace("0x100000000 + 0x1000", "0x100001000")
            code.extend(vectors.instructions([line], labels))
    require(code, "empty program")
    return code + tail


def fixture(raw):
    config, lines = parse(raw)
    if "MemoryRegions" in config:
        memory_base(config)
        config.pop("MemoryRegions")
    # The source profile selects FEX expectations only. Keep Black's normal x87 mode.
    for key in ("Env", "X86ReducedPrecision", "X87ReducedPrecision"):
        if key in config:
            expected = {"FEX_X87REDUCEDPRECISION": "1"} if key == "Env" else "1"
            require(config.pop(key) == expected, "unknown precision profile")
            break
    if config.get("HostFeatures") == ["XSAVE"]:
        require("xsave [rsp]" in lines and "xrstor [rsp]" in lines, "missing state instructions")
        config.pop("HostFeatures")
    output = vectors.results(config)
    data = []
    if lines[:1] == ["section .data"]:
        text = lines.index("section .text")
        data, lines = lines[1:text], lines[text:]
    if lines[:3] == ["section .text", "global _start", "_start:"]:
        lines = lines[3:]
    require("hlt" in lines, "missing stop")
    stop = len(lines) - 1 - lines[::-1].index("hlt")
    data, labels = constants(data + lines[stop + 1:])
    return body_instructions(lines[:stop], labels), data, output
