"""Additional pinned FEX x64 tests, assembled only after grouped_sources has authenticated the suite."""

import json
import re

if "vectors" not in globals():
    import fex_vectors as vectors

require = vectors.require
HELPERS = {"checkprecision.mac": "d8848ce500f0b790a0e61cbdcf926e5eb64a50119a276baadf16cc25fcd5f2f0"}
EXTRA_FEATURES = {"AVX_NE_CONVERT", "AVX_VNNI", "AVX_IFMA", "AVX_VNNI_INT8", "AVX_VNNI_INT16",
                  "SHA512", "CLZERO", "CLWB", "CLFLOPT", "SERIALIZE", "RDPID", "RAND"}


FAR = {
    "jmp far [rsp]": ".byte 0xff, 0x2c, 0x24",
    "call far dword [esp]": ".byte 0x67, 0xff, 0x1c, 0x24",
    "o32 retf": ".byte 0xcb",
    "o32 retf 0x1234": ".byte 0xca, 0x34, 0x12",
}


def data_base(raw):
    if b'"MemoryRegions"' in raw:
        return 0x10000000
    if b'"CLZERO"' in raw:
        return 0xe8000000
    if b"mov r15w, word [r15 + 15]" in raw:
        # MOV r15w leaves the original high 48 bits of the data address in R15.
        return 0x14000
    return 0xe0000000


def unique_results(pairs):
    # VPACKUSWB repeats two register names with identical, complete 256-bit vectors.
    if [k for k, _ in pairs] == ["XMM1", "XMM2", "XMM1", "XMM2", "XMM3", "XMM4"]:
        require(pairs[:2] == pairs[2:4] and all(isinstance(v, list) and len(v) == 4 for _, v in pairs),
                "conflicting duplicate results")
        pairs = pairs[2:]
    return vectors.unique(pairs)


def constants(lines):
    if "%macro d 2" in lines or "%macro d 3" in lines:
        i = next(i for i, line in enumerate(lines) if line.startswith("%macro "))
        insert = lines[i] == "%macro d 3"
        template = "dq %3, (%1 | (%2 << 8))" if insert else "dq (%1 | (%2 << 8)), 0"
        require(lines[i+1:i+5] == [template, "%endmacro", "align 16", ".data_selection:"]
                and len(lines) == i + 13, "invalid SSE4a control table")
        data = lines[:i] + lines[i+3:i+5]
        for line in lines[i+5:]:
            match = re.fullmatch(r"d (\d+), (\d+)(?:, (0x[0-9a-f]{16}))?", line)
            require(match and bool(match[3]) == insert and max(int(match[1]), int(match[2])) < 64,
                    "invalid SSE4a control")
            control = int(match[1]) | int(match[2]) << 8
            data.append(f"dq {match[3]}, {control}" if insert else f"dq {control}, 0")
        lines = data
    if lines[-1:] == ["define_check_data_constants"]:
        lines = [s.replace("times 4 dq 0", "dq 0, 0, 0, 0") for s in lines[:-1]]
        lines.append("abs_mask_float: dd 0x7fffffff")
    return vectors.constants(lines)


def expand(lines):
    if "%assign swizzle 0" in lines:
        i = lines.index("%assign swizzle 0")
        require(len(lines) == i + 9 and lines[i+1] == "%rep 256"
                and lines[-2:] == ["%assign swizzle swizzle+1", "%endrep"], "invalid blend sweep")
        result = lines[:i]
        for mask in range(256):
            for template in lines[i+2:-2]:
                text = template.replace("((16 * swizzle) % 256)", str(16 * mask % 256))
                text = text.replace("((16 * swizzle + 16) % 256)", str((16 * mask + 16) % 256))
                result.append(text.replace(", swizzle", f", {mask}"))
        return result
    if '%include "checkprecision.mac"' in lines:
        directives = {'%include "checkprecision.mac"', 'section .text', 'global _start', '_start:'}
        require(all(lines.count(s) == 1 for s in directives), "unexpected reciprocal program")
        lines = [s for s in lines if s not in directives]
    return vectors.expand(lines, allowed=vectors.MACROS | {"same_pdwords", "same_pdwords_x", "nop_enc"})


def relative_error(match):
    ref, actual = match.groups()
    return [f"movss xmm12, [rel {ref}]", f"movss xmm13, [rel {actual}]", "movss xmm15, [rel abs_mask_float]",
            "movaps xmm14, xmm12", "subss xmm14, xmm13", "andps xmm12, xmm15", "mulss xmm12, [rel tolerance]",
            "movaps xmm13, xmm14", "andps xmm13, xmm15", "xor eax, eax", "comiss xmm12, xmm13", "setnc al"]


def encoded(text, labels):
    # Rebase the original RIP-relative displacements because the PE puts its inputs in a separate section.
    if re.fullmatch(r"c4(?:e2|62)7[89a-f](?:b[01]|72)[0-3][d5][0-9a-f]{4}0000", text):
        raw = bytes.fromhex(text)
        dst = (raw[4] >> 3) + (8 if raw[1] == 0x62 else 0)
        loads = {0xb1: 10, 0xb0: 2, 0x72: 5}[raw[3]]
        offset = dst & ~1 if raw[3] == 0xb1 else 0
        displacement = int.from_bytes(raw[5:], "little")
        require(dst < (10 if raw[3] == 0xb1 else 2) and ".data" in labels
                and displacement == 4096 + offset - loads * 8 - (dst + 1) * 9, "invalid VEX displacement")
        return [".byte " + ",".join(map(str, raw[:5])), f".long {labels['.data']} + {offset} - . - 4"]
    if re.fullmatch(r"(?:66f2|f266)(480f38f0052a|0f38f01d21|0f38f1056c|480f38f10d60)000000"
                    r"|f2(0f38f11d65)000000", text):
        offset = {"2a": 0, "21": 1, "6c": 0, "65": 2, "60": 8}[text[-8:-6]]
        require(".data" in labels, "missing crc32 input")
        return [".byte " + ",".join(map(str, bytes.fromhex(text[:-8]))), f".long {labels['.data']} + {offset} - . - 4"]
    require(re.fullmatch(
        r"(?:66f2|f266)(?:480f38f00c16|0f38f1146c|480f38f13cec)"
        r"|66f2480f38f1c3f266480f38f1d966f266480f38f1ca"
        r"|f20f38f134ac|660f3a15c800660f3a15d3ff|660fd6d0|63cc6663d4"
        r"|48a[13]080000e000000000|67a[13]000000e0|eb02"
        r"|480f00c0|480f01e0|660f01e1|66480f01e7f3480f01e4f2480f01e5"
        r"66410f01e0f366410f01e1f266410f01e2"
        r"|(?:0f1[9a-e]02660f1[9a-e]02480f1[9a-e]02){6}"
        r"|c4e27a72d4c4e27e72dc|c4e277cbc2c4e27fcccac4e27fcdd3"
        r"|(?:c4e2(?:f1|e5)b[45](?:c2|ca|d4|dc)){4}"
        r"|(?:c4(?:e2|c2|42)[0-7][0-9a-f](?:5[0-3]|d[23])[c-f][0-9a-f]){12}"
        r"|(?:c4e2(?:79|51|7d)5[0-3](?:e1|2a|f6|3a)){4}", text), "unknown inline encoding")
    return [".byte " + ",".join(map(str, bytes.fromhex(text)))]


def instruction(line, labels, targets):
    if match := re.fullmatch(r"check_relerr rel (eresult[1-4]), rel (result[1-4]?), rel tolerance", line):
        return vectors.instructions(relative_error(match), labels)
    if line.endswith(":"):
        return [targets[line[:-1]] + ":"]
    if match := re.fullmatch(r"(call|jmp|je|jnz|jnc) (.+)", line):
        if match[2] in targets:
            return [f"{match[1]} {targets[match[2]]}"]
        if match[1] in ("call", "jmp") and match[2] == "qword [r15 + 8 * 2]":
            return [f"{match[1]} QWORD PTR [r15 + 16]"]
    if line in {"leave", "ret", "ret 0xff00", "rdtsc", "cpuid", "serialize", "clzero",
                "fxsave [rsp]", "fxrstor [rsp]", "clwb [rdx]", "clflushopt [rdx]",
                "mov ax, cs", "mov [rsp+4], cs", "iretq", "xgetbv", "smsw ebx", "sldt ebx", "sldt cx"}:
        return [line]
    if line == "smsw [rsi]":
        return ["smsw WORD PTR [rsi]"]
    if line == "sldt [rel .data]" and ".data" in labels:
        return [f"sldt WORD PTR [rip + {labels['.data']}]"]
    if line == "int 0x80":
        return [".byte 0xcd, 0x80"]
    if line == "lea rbx, [rel .end]" and ".end" in targets:
        return [f"lea rbx, [rip + {targets['.end']}]"]
    if line == "rdpid ebx":
        return ["rdpid rbx"]
    if line in FAR:
        return [FAR[line]]
    if re.fullmatch(r"(?:rd|wr)[fg]sbase (?:[er][abcd]x|r9)|(?:rdrand|rdseed) (?:ax|ebx|rcx)|[fg]s xlat", line):
        return [line.replace(" xlat", " xlatb")]
    if match := re.fullmatch(r"mov rax, qword \[([fg]s):0\]", line):
        return [f"mov rax, QWORD PTR {match[1]}:0"]
    if re.fullmatch(r"movd mm[0-7], rax", line):
        return [line.replace("movd", "movq")]
    if re.fullmatch(r"lea (?:r1[0-5]d?|r[89]|[er](?:[abcd]x|[sd]i|[bs]p)|si|cx|dx), "
                    r"\[(?:[24] \* )?(?:[er](?:[abcd]x|[sd]i|[bs]p)|r10d)"
                    r"(?: \+ (?:[er](?:[abcd]x|[bs]p)|r9d))?(?: \+ 0x[0-9a-f]{1,8})?\]", line):
        return [line]
    if line == "setne [r15 + 8 * 0]":
        return ["setne BYTE PTR [r15]"]
    if match := re.fullmatch(r"(v?r(?:cp|sqrt)(?:ps|ss)|nop) (.+)", line):
        args = [vectors.operand(s.strip(), labels) for s in match[2].split(",")]
        require(len(args) <= 3, "invalid vector operands")
        return [match[1] + " " + ", ".join(args)]
    return vectors.instructions([line.replace("dword[", "dword [")], labels)


def assemble(lines, labels):
    targets = {s[:-1]: f"branch_{i}" for i, s in enumerate(lines) if re.fullmatch(vectors.LABEL + ":", s)}
    require(len(targets) == sum(s.endswith(":") for s in lines) and not labels.keys() & targets.keys(),
            "duplicate or invalid code label")
    labels.update(targets)
    code, pending = [], bytearray()
    for line in [*lines, ""]:
        if match := re.fullmatch(r"d([bdq]) (.+)", line):
            width = {"b": 1, "d": 4, "q": 8}[match[1]]
            for token in match[2].rstrip(",").split(","):
                value = vectors.number(token.strip())
                require(0 <= value < 1 << (8 * width) and len(pending) < 80, "invalid instruction bytes")
                pending.extend(value.to_bytes(width, "little"))
            if width > 1 or len(pending) == 9 and pending[0] == 0xc4:
                code.extend(encoded(pending.hex(), labels))
                pending.clear()
            continue
        if pending:
            if len(pending) == 1:
                allowed = {0x66: {"movsxd", "pushfq", "popfq", "enter", "leave", "cmpxchg16b", "cmpxchg8b"},
                           0x67: {"rep", "cmpsb", "scasb"}, 0x48: {"palignr"},
                           0xf2: {"bt", "cmpxchg16b", "cmpxchg8b"}, 0xf3: {"bt", "cmpxchg16b", "cmpxchg8b"}}
                require(line.partition(" ")[0] in allowed.get(pending[0], ()), "unexpected prefix")
                code.append(f".byte {pending[0]}")
            else:
                code.extend(encoded(pending.hex(), labels))
            pending.clear()
        if line:
            code.extend(instruction(line, labels, targets))
    require(code and len(code) > len(targets), "empty program")
    return code


def fixture(raw):
    header, body = raw.decode("utf-8").strip().split("%endif")
    require(header.startswith("%ifdef CONFIG\n"), "missing CONFIG")
    config = json.loads(header.removeprefix("%ifdef CONFIG\n"), object_pairs_hook=unique_results)
    require(isinstance(config, dict), "invalid config")
    if "MemoryRegions" in config:
        require(config.pop("MemoryRegions") == {"0x10000000": "4096"}, "unexpected scratch mapping")
    if config.get("HostFeatures") == ["XSAVE"]:
        require("xgetbv" in body, "unexpected XSAVE case")
        config.pop("HostFeatures")
    if "HostFeatures" in config:
        features = config["HostFeatures"]
        require(isinstance(features, list) and all(isinstance(f, str) for f in features), "invalid feature list")
        config["HostFeatures"] = [f for f in features if f not in EXTRA_FEATURES]
    output = vectors.results(config)
    lines = [" ".join(s.lower().split()) for line in body.splitlines() if (s := line.partition(";")[0].strip())]
    if "int 0x80" in lines:
        require(lines == ["mov rax, 0", "cmp rax, 0", "je .end", "mov rax, 1", "int 0x80", ".end:", "hlt"],
                "unexpected interrupt")
    end = lines.index("hlt")
    if "hlt" in lines[end+1:] or any(s.startswith("o32 retf") for s in lines):
        lines = ["jmp asm_exit" if s == "hlt" else s for s in lines] + ["asm_exit:"]
        end = len(lines)
    data, labels = constants(lines[end+1:])
    code = assemble(expand(lines[:end]), labels)
    return code, data, output


SUITE = ({
    "H0F38": "66_F0 66_F0_2 66_F1 66_F1_2 66_F1_3",
    "H0F3A": "0_66_0F 66_0E 66_15",
    "OpSize": "66_D6",
    "Primary": """
        Primary_63_2 Primary_84_2 Primary_8D Primary_8D_2 Primary_9C Primary_9D Primary_A0 Primary_A2
        Primary_A6_REP_addrmod Primary_A6_addrmod Primary_AE_addrmod Primary_C2 Primary_C3 Primary_C8_o16
        Primary_C9 Primary_C9_o16 Primary_D7 Primary_EB Primary_CF
    """,
    "PrimaryGroup": "5_FF_02 5_FF_04 5_FF_05 5_FF_05_03_o32 5_FF_05_03_o32_imm",
    "SSE4a": "extrq_variable insertq_variable",
    "Secondary": """
        07_XX_05 08_F2_04 08_F2_04_2 08_F3_04 08_F3_04_2 09_F3_07 09_XX_01_14 09_XX_01_15 09_XX_01_16
        09_XX_01_17 09_XX_01_18 09_XX_01_19 09_XX_06 09_XX_07 15_F3_00 15_F3_01 15_F3_02 15_F3_02_2 15_F3_03
        15_F3_03_2 15_XX_0 CLFLUSHOPT CLWB 07_XX_04
    """,
    "SecondaryModRM": "Reg_7_4 Reg_7_4_2 Reg_2_0",
    "TwoByte": "19 31 52 53 8B_16 A2 C2",
    "VEX": """
        vbcstnebf162ps vbcstnesh2ps vcvtneebf162ps vcvtneeph2ps vcvtneobf162ps vcvtneoph2ps vcvtneps2bf16
        vpackuswb vpdpbusd vpdpbusds vpdpwssd vpdpwssds vrcpps vrcpss vrsqrtps vrsqrtss
        avx_vnni_int16 avx_vnni_int8 sha512 vpmadd52huq vpmadd52luq
    """,
    "FEX_bugs": "non_fatal_syscall",
}, "effdb48ada6bde1bb06d2e68faf2d0733a4e30d7a53754af2bf886f6089df868")

DIAGNOSTICS = ({"Secondary": "06_XX_00"}, "804f1b1070ec1c0e7d468cf6a69b195c6bac69f50c3177be4676c90f8542cf77")
