"""FEX 490bb02f (MIT) completion-only x64 programs, authenticated by grouped_sources.

The runner owns the return sequence. No original register expectations are
available here, including for the X87_F64 cases run with Black's x87 model.
"""

import hashlib
import json
import re

if "vectors" not in globals():
    import fex_vectors as vectors


require = vectors.require
SUITE = ({
    "OpSize": "15_BYTE",
    "Primary": "Pause Primary_9B",
    "Secondary": "15_XX_5 15_XX_6 15_XX_7 15_XX_7_2 Prefetch",
    "SecondaryModRM": "Reg_7_1",
    "TwoByte": "0E 77",
    "X87": "D9_05 D9_D0 DD_C0 StoreAtBoundary",
    "X87_F64": "D9_05_F64 D9_D0_F64 DD_C0_F64",
}, "a729328767330de3d9d007b388d7976c3dcc6f2cbdbd6a8e2a6781a282686f01")

NOP = "c154a20a133e415e1be7b4e3ce63684ff14f80309fc64d228195844d7203507d"
PREFETCH = "2c8fd9b21828d1cbbb97addf68f2f084981beb4d48333730b5f62a7c5db6660f"
BOUNDARY = "c84921454e3949235c3ceb66eb0ae61d1a0bc144189c35790df464c2abdb9c65"
MACROS = {"prefetch", "prefetch_pre", "prefetch_res", "prefetch_res_pre",
          "prefetch_resw", "prefetch_resw_pre"}
X87 = (["fnop"], ["mov rdx, 0xe0000000", "fldcw [rdx]"], [f"ffree st{i}" for i in range(8)])


def prefetch(lines):
    # Keep the reserved ModRM fields and all repeated prefix combinations.
    lines = [re.sub(r"\(([0-7]) << 3\)", lambda m: str(int(m[1]) << 3), line) for line in lines]
    expanded = vectors.expand(lines, allowed=MACROS)
    require(expanded[:1] == ["mov rax, 0xe0000000"], "invalid prefetch base")
    code = expanded[:1]
    pending = []
    for line in expanded[1:]:
        if line in ("prefetchnta [rax]", "prefetcht0 [rax]", "prefetcht1 [rax]", "prefetcht2 [rax]"):
            require(pending in ([], [0x66], [0xf2], [0xf3]), "invalid prefetch prefix")
            if pending:
                code.append(f".byte {pending[0]:#x}")
            code.append(line)
            pending.clear()
        else:
            require(line.startswith("db "), "invalid prefetch directive")
            pending.append(vectors.number(line[3:]))
            prefix = int(pending[0] in (0x66, 0xf2, 0xf3))
            if len(pending) == prefix + 3:
                op, table, modrm = pending[prefix:]
                require(op == 0x0f and table in (0x18, 0x0d) and modrm in range(0, 64, 8),
                        "invalid prefetch encoding")
                code.append(".byte " + ", ".join(f"{v:#x}" for v in pending))
                pending.clear()
    require(not pending and len(code) == 165, "incomplete prefetch matrix")
    return code


def fixture(raw):
    require(0 < len(raw) <= 4096, "invalid smoke fixture length")
    head, sep, body = raw.decode("ascii").strip().partition("%endif")
    require(sep and head.startswith("%ifdef CONFIG\n"), "missing CONFIG")
    config = json.loads(head.removeprefix("%ifdef CONFIG\n"), object_pairs_hook=vectors.unique)
    require(isinstance(config, dict) and config.pop("RegData", {}) == {}, "expected no register values")
    lines = [" ".join(s.lower().split()) for line in body.splitlines() if (s := line.partition(";")[0].strip())]
    require(len(lines) > 1 and lines.pop() == "hlt" and "hlt" not in lines, "expected one final halt")
    digest = hashlib.sha256(raw).hexdigest()
    if digest == NOP:
        require(not config and len(lines) == 1 and lines[0].startswith("db "), "invalid NOP")
        values = [vectors.number(s.strip()) for s in lines[0][3:].split(",")]
        require(len(values) == 15 and all(0 <= v < 256 for v in values), "invalid NOP length")
        code = [".byte " + ", ".join(f"{v:#x}" for v in values)]
    elif digest == PREFETCH:
        require(not config, "unexpected prefetch config")
        code = prefetch(lines)
    elif digest == BOUNDARY:
        require(config == {"MemoryRegions": {"0x100000000": "4096"}}, "invalid x87 store region")
        expressions = {"mov rdx, (0x100000000 + 0x1000 - 16)": "mov rdx, 0x100000ff0",
                       "mov rdx, 0x100000000 + 0x1000": "mov rdx, 0x100001000"}
        code = vectors.map_regions(config["MemoryRegions"], {})
        code.extend(vectors.instructions([expressions.get(line, line) for line in lines], {}))
    elif lines in X87:
        require(config in ({}, {"Env": {"FEX_X87REDUCEDPRECISION": "1"}}), "invalid x87 config")
        code = vectors.instructions(lines, {})
    else:
        if lines == ["rdtscp"]:
            require(config == {"HostFeatures": ["Linux"]}, "unexpected RDTSCP config")
        elif lines == ["femms"]:
            require(config == {"HostFeatures": ["3DNOW"]}, "unexpected FEMMS config")
        else:
            require(not config and lines in (["mov rcx, -1", "pause"], ["fwait"], ["lfence"],
                                             ["mfence"], ["sfence"], ["emms"],
                                             ["mov rdx, 0xe0000000", "clflush [rdx]"]),
                    "unknown smoke program")
        code = lines
    return code, [], {}
