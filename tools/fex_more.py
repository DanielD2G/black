"""Pinned 64-bit FEX block, flag, self-modification and reciprocal probes."""

import json
from pathlib import Path
import re
import runpy
from types import SimpleNamespace

if "vectors" not in globals():
    import fex_vectors as vectors
if "isa" not in globals():
    isa = SimpleNamespace(**runpy.run_path(str(Path(vectors.__file__).with_name("fex_isa.py")),
                                           init_globals={"vectors": vectors}))

require = vectors.require
HELPERS = isa.HELPERS
MOV_NEGATIVE = "db 0x48, 0xc7, 0xc0, 0xff, 0xff, 0xff, 0xff"
EXACT = {
    "db 0xf, 0x3b": ".byte 0x0f, 0x3b",
    MOV_NEGATIVE: ".byte 0x48, 0xc7, 0xc0, 0xff, 0xff, 0xff, 0xff",
    "mov fs, ax": "mov fs, ax",
    "jmp [rsi - 8]": "jmp QWORD PTR [rsi - 8]",
}


def self_modifying(lines):
    writes = [s for s in lines if "[rel patched_op" in s or s.startswith("mov byte [rel ")]
    if not writes:
        return False
    require("patched_op:" in lines, "missing modified instruction")
    index = lines.index("patched_op:") + 1
    require(index < len(lines), "missing modified instruction")
    op = lines[index]
    if op == "mov rax,-1":
        require(writes == ["mov byte [rel patched_op], 0xc3"], "unexpected return patch")
    else:
        sizes = {MOV_NEGATIVE: 7, "mov rax,0xfabcfabcfabc0123": 10}
        require(op in sizes and writes == [f"mov byte [rel patched_op + {i}], 0x90" for i in range(sizes[op])],
                "unexpected NOP patch")
    return True


def assemble(lines, labels):
    targets = {s[:-1]: f"branch_{i}" for i, s in enumerate(lines) if re.fullmatch(vectors.LABEL + ":", s)}
    require(len(targets) == sum(s.endswith(":") for s in lines) and not labels.keys() & targets.keys(),
            "duplicate or invalid code label")
    labels.update(targets)
    code = []
    for line in lines:
        if line in EXACT:
            code.append(EXACT[line])
        elif line == "hlt":
            code.append("jmp more_capture")
        elif match := re.fullmatch(r"(jz|jg) (.+)", line):
            require(match[2] in targets, "unknown branch target")
            code.append(f"{match[1]} {targets[match[2]]}")
        else:
            code.extend(isa.instruction(line, labels, targets))
    require(len(code) > len(targets) + lines.count("hlt"), "empty program")
    if self_modifying(lines):
        # Only the original test body needs a writable, executable guest section.
        code = ["jmp more_smc", '.section .smc,"xw"', "more_smc:", *code, "jmp more_capture", ".text"]
    return [*code, "more_capture:"]


def fixture(raw):
    header, body = raw.decode("utf-8").strip().split("%endif")
    require(header.startswith("%ifdef CONFIG\n"), "missing CONFIG")
    config = json.loads(header.removeprefix("%ifdef CONFIG\n"), object_pairs_hook=vectors.unique)
    require(isinstance(config, dict) and config.pop("Match", "All") == "All", "invalid config")
    output = vectors.results(config)
    lines = [" ".join(s.lower().split()) for line in body.splitlines() if (s := line.partition(";")[0].strip())]
    require("hlt" in lines, "missing halt")
    end = len(lines) - lines[::-1].index("hlt") - 1
    text, constants = lines[:end], lines[end+1:]
    if '%include "checkprecision.mac"' not in text and text[:3] == ["section .text", "global _start", "_start:"]:
        text = text[3:]
    if constants[:1] == ["section .data"]:
        constants = constants[1:]
    data, labels = isa.constants([re.sub(r"^(result[1-4]) dd 0$", r"\1: dd 0", s) for s in constants])
    return assemble(isa.expand(text), labels), data, output


SUITE = ({
    "ConstProp": "ConstPooling",
    "Flags": "Shift",
    "GameTests": "EnderLiliesFlash",
    "Multiblock": "InvalidBlockStateIsolation ReachableInvalidCode",
    "REP": "F3_52 F3_52_2 F3_53 F3_BD",
    "SelfModifyingCode": "Delinking DifferentBlock SameBlock",
}, "9e73be2596604af2bc6c0a0b8eff6ad1421df151a55b725991e217fc04323a27")
