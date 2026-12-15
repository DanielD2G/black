"""FEX 490bb02f x64 CMPXCHG flag sweeps with the original flat guest addresses."""

import hashlib
import itertools
import json
import re

if "vectors" not in globals():
    import fex_vectors as vectors


require = vectors.require
SUITE = ({"FEX_bugs": "cmpxchg8b cmpxchg16b"},
         "08ec050ec1128f200386014ceaf45337f6544ba54698bc5589956de9cd2983a6")

# Verify every macro and conditional before expanding the fixed matrix. Never assemble source directives.
PROGRAMS = {
    "ec7ad7b1f31e9eafa7fa5d315288f7dcbb088f5c7f896fe84b66218924b94c44": 8,
    "c058de75e941c8ffd4ebab34a768fccec9dd4a14a9f9f89a6bb42954c4cb33d9": 16,
}


def matrix(size, words):
    low, high, incorrect_low, incorrect_high = words
    flat = ["flat_start:", "mov r15d, 0", "mov r14d, 0", "mov r13d, 0", "mov esp, 0xe0001000"]
    for i, (equal, carry, parity, auxiliary, sign) in enumerate(itertools.product(range(2), repeat=5)):
        flags = carry | parity << 2 | auxiliary << 4 | equal << 6 | sign << 7
        flat.extend(("inc r13", f"mov eax, {flags}", "push rax", "popfq",
                     f"movabs rax, {low:#x}", "mov [rip+temp_data], rax",
                     f"movabs rax, {high:#x}", "mov [rip+temp_data+8], rax"))
        if size == 8:
            a = low if equal else incorrect_low
            flat.extend((f"mov eax, {a & 0xffffffff:#x}", f"mov edx, {a >> 32:#x}"))
        else:
            flat.extend((f"movabs rax, {low:#x}", f"movabs rdx, {high if equal else incorrect_high:#x}"))
        # The flat harness stops on HLT. A one-byte RET reaches capture without moving any later labels.
        branch = "jnz" if equal else "jz"
        flat.extend(("mov ebx, 0", "mov ecx, 0", f"cmpxchg{size}b [rip+temp_data]", "pushfq", "pop rbx",
                     "and rbx, ~0x202", "mov rax, rbx", "and rax, 64", f"{branch} z_ok_{i}", "ret", f"z_ok_{i}:",
                     f"cmp rbx, {flags}", f"je all_ok_{i}", "ret", f"all_ok_{i}:"))
    flat.extend(("mov r15d, 1", "lea r14, [rip+flat_end]", "flat_end:", "ret",
                 ".balign 4096", "temp_data: .quad 0, 0", "previous: .long 0"))
    return flat


def fixture(raw):
    header, sep, body = raw.partition(b"%endif")
    require(sep and header.startswith(b"%ifdef CONFIG\n"), "missing CONFIG")
    config = json.loads(header.removeprefix(b"%ifdef CONFIG\n"), object_pairs_hook=vectors.unique)
    output = vectors.results(config)
    require(set(output) == {"R13", "R14", "R15"}, "incomplete flag sweep results")
    size = PROGRAMS.get(hashlib.sha256(body.strip()).hexdigest())
    require(size, "unknown flag sweep")
    definitions = dict(re.findall(rb"^%define (DATA_\w+) (0x[0-9a-fA-F]{16})$", body, re.M))
    keys = (b"DATA_LOW", b"DATA_HIGH", b"DATA_INCORRECT_LOW", b"DATA_INCORRECT_HIGH")
    require(set(definitions) == set(keys), "incomplete flag sweep inputs")
    words = [int(definitions[key], 16) for key in keys]
    # FEX starts code at 0x10000. Copy the flat block and data into guest pages, then mark only code RX.
    code = vectors.map_regions({"0x10000": "8192"}, {})
    code.extend(("cld", "lea rsi, [rip+flat_start]", "mov edi, 0x10000", f"mov ecx, {(4096 + 16) // 8}", "rep movsq",
                 "sub rsp, 40", "mov ecx, 0x10000", "mov edx, 4096", "mov r8d, 0x20", "lea r9, [rip+previous]",
                 "call QWORD PTR [rip+__imp_VirtualProtect]", "add rsp, 40", "test eax, eax", "jz mapping_failed",
                 # CALL puts the capture address at the flat program's initial RSP.
                 "mov esp, 0xe0001008", "mov eax, 0x10000", "call rax"))
    return code, matrix(size, words), output
