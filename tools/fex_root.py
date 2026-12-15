"""Adapt the digest-checked FEX 490bb02f x64 tests located directly in unittests/ASM."""

import json
import re

if "vectors" not in globals():
    import fex_vectors as vectors


require = vectors.require

SUITE = ({
    ".": """
        CALL DAZTest Displacement_Encoding JMP MOVHPD MemoryData STOS STOSQ STOSQ2 STOSQ2_REPNE
        STOSQ_REPNE STOS_REPNE fadd fld full_pshufd_imm jump lea mov movups movzx pslldq x87_stack
    """,
}, "22e27feeb9b4857fdc9b2da48609ed2f2788efc6049a4dd9aa7061e732c1b680")


def setup(config, lines):
    regions = config.pop("MemoryRegions", {})
    memory = config.pop("MemoryData", {})
    require(regions in ({}, {"0x100000000": "4096"}, {"0x10000000": "4096"}, {"0x7FFFF000": "4096"}),
            "unknown root mapping")
    require(isinstance(memory, dict) and memory.keys() == regions.keys() - {"0x100000000"},
            "missing or unexpected memory initializer")
    writes = []
    for key, value in memory.items():
        size = 4 if key == "0x10000000" else 8
        require(isinstance(value, str) and re.fullmatch(r"[0-9a-fA-F]{2}(?: [0-9a-fA-F]{2}){%d}" % (size - 1), value),
                "invalid memory initializer")
        word = int.from_bytes(bytes.fromhex(value), "little")
        if size == 4:
            writes.append(f"mov DWORD PTR [{key}], {word:#x}")
        else:
            writes.extend(("push rax", f"movabs rax, {word:#x}", f"mov QWORD PTR [{key}], rax", "pop rax"))
    # VirtualAlloc reservations are 64 KiB aligned. Keep the page's original address for all accesses.
    if "0x7FFFF000" in regions:
        regions = {"0x7fff0000": "65536"}
    if "mov rsp, 0xe8000000" in lines:
        regions["0xe7ff0000"] = "65536"
    if any(s in lines for s in ("mov rdi, 0xe8000000", "mov rdx, 0xe8000000")):
        regions["0xe8000000"] = "4096"
    return vectors.map_regions(regions, {}) + writes


def shuffle(lines, data):
    require(len(lines) == 10 and lines[:3] == ["mov rax, 0", "%assign i 0", "%rep 256"]
            and lines[8:] == ["%assign i i+1", "%endrep"]
            and lines[3] == "movaps xmm0, [rel .random_data + ((i * 16) % 4096)]"
            and lines[4] == "pshufd xmm0, xmm0, i"
            and lines[5] == "movaps [rel .data_result + (i * 16)], xmm0"
            and lines[6:8] == [f"crc32 rax, qword [rel .data_result + (i * 16) + {offset}]" for offset in (0, 8)]
            and len(data) == 260
            and data[:4] == ["align 32", ".data_result:", "times 256 dq 0, 0", ".random_data:"]
            and all(re.fullmatch(r"db 0x[0-9a-f]{2}(?:, 0x[0-9a-f]{2}){15}", row) for row in data[4:]),
            "invalid shuffle sweep")
    program = lines[:1]
    for i in range(256):
        for line in lines[3:8]:
            line = line.replace("((i * 16) % 4096)", str(i * 16)).replace("(i * 16)", str(i * 16))
            program.append(line.replace(", i", f", {i}"))
    return program


def instructions(lines, labels):
    targets = {s[:-1]: f"branch_{i}" for i, s in enumerate(lines) if re.fullmatch(vectors.LABEL + ":", s)}
    require(len(targets) == sum(s.endswith(":") for s in lines) and not labels.keys() & targets.keys(),
            "duplicate or invalid code label")
    labels = labels | targets
    code = []
    for line in lines:
        if line.endswith(":"):
            code.append(targets[line[:-1]] + ":")
        elif line == "hlt":
            code.append("jmp capture")
        elif line in {"call rbx", "jmp rbx", "ret", "nop", "lea rax, [r15*2]", "lea rbx, [r15+r14*8 + 1]"}:
            code.append(line)
        elif match := re.fullmatch(r"(call|jmp|je|jne|jz) (.+)", line):
            require(match[2] in targets, "unknown branch target")
            code.append(f"{match[1]} {targets[match[2]]}")
        elif line in {"mov rax, [abs 0x10000000]", "mov rax, [abs 0x7fff_f000]",
                      "lea rcx, [abs 0x7fff_fff8]", "mov [abs 0x7fff_fff8], rbx"}:
            code.append(line.replace("abs ", "").replace("_", ""))
        else:
            if re.fullmatch(r"mov (?:r15|rdx|rax), qword 0x[0-9a-f]{16}", line):
                line = line.replace("qword ", "")
            if line == "or dword [rel .data_mxcsr], (1 << 6)":
                line = "or dword [rel .data_mxcsr], 64"
            code.extend(vectors.instructions([line], labels))
    require(len(code) > len(targets), "empty program")
    return code + ["capture:"]


def fixture(raw):
    header, body = raw.decode("utf-8").strip().split("%endif")
    require(header.startswith("%ifdef CONFIG\n"), "missing CONFIG")
    config = json.loads(header.removeprefix("%ifdef CONFIG\n"), object_pairs_hook=vectors.unique)
    require(isinstance(config, dict), "invalid config")
    lines = [" ".join(s.lower().split()) for line in body.splitlines() if (s := line.partition(";")[0].strip())]
    end = len(lines) - 1 - lines[::-1].index("hlt")
    program, constants = lines[:end], lines[end+1:]
    init = setup(config, program)
    # Match and Ignore apply to comparisons between cores. RegData is always checked in full.
    require(config.pop("Match", "All") == "All" and config.pop("Ignore", []) in ([], ["RAX", "RDX"]),
            "unexpected comparison mask")
    if config.get("HostFeatures") == ["AFP", "AVX"]:
        config["HostFeatures"] = ["AVX"]
    output = vectors.results(config)
    if "%assign i 0" in program:
        program = shuffle(program, constants)
    data, labels = vectors.constants(constants)
    return init + instructions(program, labels), data, output
