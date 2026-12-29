"""Completion-only x64 FEX 490bb02f regressions with no register oracle."""

import hashlib
import json
import re

if "vectors" not in globals():
    import fex_vectors as vectors


require = vectors.require
SUITE = ({
    "FEX_bugs": """
        Blake3 H0F3AREXBug LoadAtBoundary_LowerPrecision TrickyRA UnalignedLoadStoreSIGBUS X87MMXNZCV
        XeSS_quadratic prefetch_nop repeat_stringops_crash rex_b_mmx vcvtdq2ps_incorrect_size
    """,
}, "7fb4c5ff695feae8b3e21b5ceb652502431c819760a585f1ab9541b588a03f5e")

PAGES = {"0xf0000000": "4096", "0xf1000000": "4096"}
LARGE = {"0x200000000": "0x20000"}
BOUNDARY = {"0x100000000": "4096"}
REX_W = frozenset("""
    palignr roundps roundpd roundss roundsd blendps blendpd pextrb pextrw extractps pinsrb insertps dpps dppd
    mpsadbw pclmulqdq pcmpestrm pcmpestri pcmpistrm pcmpistri sha1rnds4 aeskeygenassist
""".split())
PROFILES = ({}, {"FEX_X87REDUCEDPRECISION": "1"}, {"FEX_TSOENABLED": "1", "FEX_TSOAUTOMIGATRION": "0"})


def string_ops(lines):
    digest = hashlib.sha256("\n".join(lines[:22]).encode()).hexdigest()
    require(digest == "3a200448bc5c806fb6bc2952eae89e83827d1b79fd01910fac5f9c59e6aa02b4"
            and len(lines) == 41, "unexpected string templates")
    code = lines[22:25]
    for i, call in enumerate(lines[25:]):
        backward = i & 4
        op = ("movs" if i >= 8 else "stos") + "bwdq"[i % 4]
        size = 1 << (i % 4)
        name = "do_backward_rep_op" if backward else "do_rep_op"
        require(call == f"{name} {op}, {size}", "invalid page sweep")
        for line in lines[11:21] if backward else lines[1:9]:
            line = line.replace("%%1", f"loop_{i}").replace("%1", op)
            line = line.replace("(4096 / %2)", str(4096 // size)).replace("(4096 - %2)", str(4096 - size))
            code.append(line)
    return code


def store_sweep():
    # A guest loop would change the translation workload.
    return [f"mov BYTE PTR [rsp + {65536 + i}], {(1 + 4 * i) & 255}" for i in range(65536)]


def instructions(lines, labels, regions):
    if regions == LARGE:
        digest = hashlib.sha256("\n".join(lines).encode()).hexdigest()
        require(digest == "e99583133c80de5a31b6aefebe3a3575ad29d4d15d15b1265de63613cbe44bc4", "invalid store sweep")
        return [lines[0], *store_sweep()]
    if regions == PAGES:
        lines = string_ops(lines)
    if lines == ["db 0x0f, 0x18, 0xcb"]:
        return [".byte 0x0f, 0x18, 0xcb"]
    if lines == ["db 0x41", "psignd mm4, mm0"]:
        return [".byte 0x41", "psignd mm4, mm0"]
    if any(s.startswith("vperm2f128 ") for s in lines):
        code = []
        for line in lines:
            if re.fullmatch(r"vperm2f128 (?:ymm(?:[0-9]|1[0-5]), ){3}0x(?:20|31)", line):
                code.append(line)
            else:
                code.extend(vectors.instructions([line], labels))
        return code
    if lines and lines[0].startswith("o64 "):
        require(all(re.fullmatch(r"o64 [a-z0-9]+ (?:mm0|xmm0|eax), (?:mm1|xmm1|xmm0|eax), 0", s)
                    and s.split()[1] in REX_W for s in lines), "unexpected REX.W operand")
        code = vectors.instructions([s[4:] for s in lines], labels)
        return ["rex.W " + instruction for instruction in code]
    adjusted = []
    for line in lines:
        if line in ("mov rdx, (0x100000000 + 0x1000 - 16)", "mov rdx, 0x100000000 + 0x1000"):
            require(regions == BOUNDARY, "missing boundary mapping")
            line = "mov rdx, " + ("0x100000ff0" if line.endswith("16)") else "0x100001000")
        line = re.sub(r"\[rbp-(0x9e8|0x9f0)\]", lambda m: f"[rbp - {int(m[1], 16)}]", line)
        adjusted.append(line)
    return vectors.instructions(adjusted, labels)


def fixture(raw):
    header, body = raw.decode("utf-8").strip().split("%endif")
    require(header.startswith("%ifdef CONFIG\n"), "missing CONFIG")
    config = json.loads(header.removeprefix("%ifdef CONFIG\n"), object_pairs_hook=vectors.unique)
    require(isinstance(config, dict) and config.pop("RegData", {}) == {}, "completion requires empty RegData")
    regions = config.pop("MemoryRegions", {})
    require(regions in ({}, BOUNDARY, PAGES, LARGE), "unexpected memory layout")
    require(config.pop("Env", {}) in PROFILES, "unexpected FEX profile")
    features = config.pop("HostFeatures", [])
    require(not config and features in ([], ["AVX"], ["SSSE3"],
                                        ["AES", "SHA", "SSE4.2", "SSE4.1", "PCLMUL", "SSSE3"]), "unknown config")
    lines = [" ".join(s.lower().split()) for line in body.splitlines() if (s := line.partition(";")[0].strip())]
    require(lines.count("hlt") == 1 and lines[0] != "hlt", "expected one final halt")
    end = lines.index("hlt")
    data, labels = vectors.constants(["times 256 dq 0, 0" if s == "times 4096 db 0" else s for s in lines[end+1:]])
    code = instructions(lines[:end], labels, regions)
    return vectors.map_regions(regions, {}) + code, data, {}
