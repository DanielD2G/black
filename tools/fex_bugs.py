"""Pinned FEX 490bb02f (MIT) x64 bug regressions with complete RegData.

Load with runpy and the caller's fex_vectors namespace. grouped_sources checks
the entire path/content digest before expansion. No NASM directives, externally
defined macros, user symbols or unverified instruction bytes reach GNU as.
"""

import hashlib
import json
import re

if "vectors" not in globals():
    import fex_vectors as vectors


require = vectors.require

SUITE = ({
    "FEX_bugs": """
        3DNow_ModRMSIBDecode BEXTR_flags BLSI_flags BLSMSK_flags BLSR_flags BT_flags BZHI_Sign
        BitConditionCheck BranchConditionCheck CodeBufferOverflow FXTRACT_inf_f64 FXTRACT_nan_f64
        LargeRotatesForSmallSizes LoopAddressSizeCheck MAXPS_NaN MinMaxNaN
        NegativeCallAddressSizeOverride SIBScaleTranspose SegmentAddressOverride SmallShiftFlags
        Test_CmpSelect_Merge Test_CmpSelect_Merge_Float Test_CmpSelect_Merge_Float_branch
        Test_CmpSelect_Merge_branch Test_JP Test_PF_Zero_Shift VectorLoadCrash a32_lods a32_rep_lods
        add_sub_carry_2 f64_to_i32_precision fcomi_flags fincstp_tag_word fnsave_fnrstor_size
        fpatan_PopStackTag fst_st0_tag_word fxch_tag_word fxrstor_bug fxsave_bug fyl2x_PopStackTag
        issue5084_crossblock_const mmx_x87_register_conflating mov_address_size_override
        nzcv_implicit_clobber nzcv_rmw o16_cvttss2si o16_leave o16_movd o16_segmentpushpop
        overlapping_memcpy_bug repeat_on_incdec repne_bsr_bsf sbbNZCVBug smallvectorload_regreg
        tls_vector_element two_byte_0xbx vgather_xmm4 vmov_size_test x87_IE_sticky x87_fprem
        x87_fxrstor_stack x87_unordered_cmp_fix zero-ah
    """,
    "FEX_bugs/REX": """
        0F_38 0F_3A DDDNow Primary Primary_2 TwoByte
    """,
}, "6e500b3ea95a032d3fc035b84fdaf0f8e993a7b0034a2ec9b1dd6a5296af33c2")

DIAGNOSTICS = ({"FEX_bugs": "PFRCPIT1_MM0_selfmove"}, "7578f4f5391bf067e5671995ccc1fb0b87f7f416b6033df289becab4cfd68ab3")

# Extra guard for in-text DB sequences that test redundant or reordered prefixes.
PREFIX_SOURCES = {
    "f24ec2f0932a7074ab03a15312687f46536b98a35a81d0d5f0568096a564fbd5",
    "fbbe1e980d1fda6fdc03d2f53a67da3ba25fe459082ec0c6ae2d414abf25d1b4",
    "f48890a89ba4db7f368bd1255c244b13ded8b0b7664be3818a7f0ea7b0a19991",
    "b6e8a2aaaa7076e1201d603f2b7f992bb302260f03b2ef81f94205da2316bf7b",
    "30186d36ed74a83a0f5b268b530982990e44cda14749fc3946d1c60482be140c",
    "8eb8026ed5d61e1b4ad7141eb052f7f256183a396e568eb4a32609bc3b1688c1",
    "242c3ee8636812cd9e9b91a8c9647b6bf03e77ef5fb589c7f4c8c349416e999b",
    "1584db2165ac605d923ac4024c3d7cb97552c216e920cc2c145f9cf548f9edbd",
}

MACROS = {
    "tooconditionalbitbranch", "toolargeconditionalbranch", "overflowbuffer",
    "case", "floatcompare", "intcompare", "run_case", "set_ie", "doremainder",
    "do_rep_movs_op", "do_crc", "single_case", "case_d", "min_s", "min_d", "max_s", "max_d", "cases",
}
EXTRA = frozenset("""
    bextr blsi blsmsk blsr bzhi emms fxrstor fxsave leave sal seta setae setb setg setge
    vgatherdps xrstor64 xsave64 rdfsbase rdgsbase wrfsbase wrgsbase
""".split())
ENV = ({"FEX_X87REDUCEDPRECISION": "1"}, {"FEX_HOSTFEATURES": "disablesve,disablefrintts"},
       {"FEX_MAXINST": "41010", "FEX_MULTIBLOCK": "1", "FEX_TSOENABLED": "0"})


def parse(raw):
    require(0 < len(raw) <= 32768, "invalid fixture size")
    head, sep, body = raw.decode("utf-8").strip().partition("%endif")
    head = head.removeprefix("BITS 64\n")
    require(sep and head.startswith("%ifdef CONFIG\n"), "missing CONFIG")
    config = json.loads(head.removeprefix("%ifdef CONFIG\n"), object_pairs_hook=vectors.unique)
    require(isinstance(config, dict), "invalid config")
    lines = [" ".join(s.lower().split()) for line in body.splitlines() if (s := line.partition(";")[0].strip())]
    return config, lines


def setup(config, lines):
    regions = config.pop("MemoryRegions", {})
    memory = config.pop("MemoryData", {})
    regions_allowed = (
        {}, {"0x100000000": "4096"}, {"0xf0000000": "4096"},
        {"0x000080000": "4096", "0x100000000": "4096"},
        {"0x00000000a0000000": "4096", "0x0000000110000000": "4096"},
        {"0x500000000": "0x100000000"},
    )
    require(regions in regions_allowed and isinstance(memory, dict) and memory.keys() <= regions.keys(),
            "invalid memory layout")
    if lines[:1] == ["mov rsp, 0xe8000000"]:
        regions["0xe7ff0000"] = "65536"
    return vectors.map_regions(regions, memory)


def expand(lines):
    macros, values, result = {}, {}, []
    serial = 0

    def emit(line, depth=0):
        nonlocal serial
        require(depth <= 4 and len(line) <= (16384 if line.startswith("db ") else 512) and len(result) < 6144, "macro expansion limit")
        name, _, args = line.partition(" ")
        if name not in macros:
            if values:
                line = re.sub(r"\b\w+\b", lambda m: values.get(m[0], m[0]), line)
            result.append(line)
            return
        count, block = macros[name]
        params = [v.strip() for v in args.split(",")] if args else []
        require(len(params) == count and all(re.fullmatch(r"[a-z0-9_. +*/()\[\]-]{1,64}", v) for v in params),
                "invalid macro argument")
        serial += 1
        require(serial <= 512, "too many expansions")
        prefix = f"local_{serial}_"
        for item in block:
            inst = item.replace("%%", prefix)
            for n, param in enumerate(params, 1):
                inst = inst.replace("%" + str(n), param)
            emit(inst, depth + 1)

    source = iter(lines)
    for line in source:
        if definition := re.fullmatch(r"%macro (\w+) ([0-4])", line):
            name = definition[1]
            require(name in MACROS and name not in macros, "unexpected macro")
            block = []
            for item in source:
                if item == "%endmacro":
                    break
                block.append(item)
            else:
                raise ValueError("unterminated macro")
            require(0 < len(block) <= 48, "macro length")
            macros[name] = int(definition[2]), block
        elif equ := re.fullmatch(r"((?:negzero|zero|qnan|snan)_[sd]) equ (0x[\da-f_]{1,20})", line):
            require(equ[1] not in values, "duplicate constant")
            values[equ[1]] = hex(vectors.number(equ[2]))
        elif line == "%assign i 0":
            directive, item, step, end = (next(source, None) for _ in range(4))
            require((directive, step, end) == ("%rep 256", "%assign i i+1", "%endrep")
                    and re.fullmatch(r"d[bwdq] i|(?:sbb|adc) [a-z]{2,3}, \[rel \.data[1248] \+ i\]", item),
                    "invalid carry sweep")
            for i in range(256):
                emit(re.sub(r"\bi\b", str(i), item))
        elif line in ("times 8 fldz", "times 8 ffreep st0"):
            for _ in range(8):
                emit(line[8:])
        else:
            emit(line)
    return result


def constants(lines):
    data = []
    for line in lines:
        if line == "%define inf __?infinity?__":
            continue
        if line in ("dq inf", "dq -inf"):
            line = "dq 0xfff0000000000000" if "-" in line else "dq 0x7ff0000000000000"
        elif repeat := re.fullmatch(r"times (16|26|64|470|506|4096|\((?:8|16) \* 8\)) (d[bq]) (0|0x[\da-f]{16})", line):
            count = {"(8 * 8)": 64, "(16 * 8)": 128}.get(repeat[1], repeat[1])
            line = repeat[2] + " " + ", ".join([repeat[3]] * int(count))
        data.append(line)
    return vectors.constants(data)


def operand(arg, labels):
    special = {"~((1 << 11) | (1 << 4))": ~0x810, "~0x890": ~0x890,
               "(4096 / 8)": 512, "(4096 / 8) - 1": 511, "(4096 / 4)": 1024, "(4096 / 4) - 1": 1023,
               "0x1_0000_0000 + 4096": 0x100001000, "0x100000000 + 4096-8": 0x100000ff8,
               "0x100000000 + 4096-4": 0x100000ffc}
    if arg in special:
        return str(special[arg])
    if arg == "[r14 + (r15 * 8)]":
        return "[r14+r15*8]"
    if arg == "[rbx * 8 + rax + 0]":
        return "[rax + rbx*8]"
    if arg == "[xmm4 * 1 + rax]":
        return "[rax + xmm4*1]"
    if arg == "word [rbx+r15+0x3d4]":
        return "word PTR [rbx+r15+0x3d4]"
    if arg == "[rel .data - 0x3d4]":
        require(".data" in labels, "unknown label")
        return "[rip + " + labels[".data"] + " - 0x3d4]"
    arg = re.sub(r"\((\d{1,2}) \* (8|10|16|4)\)", lambda m: str(int(m[1]) * int(m[2])), arg)
    if gs := re.fullmatch(r"\[gs:(\d{1,3})\]", arg):
        return f"gs:[{int(gs[1])}]"
    if fs := re.fullmatch(r"qword \[fs:(-16|-8|0|8|(?:r8d|r15)(?: \+ (?:8|r9d|r15))?)\]", arg):
        return f"qword PTR fs:[{fs[1]}]"
    if arg in ("[rsp + rax - 8]", "[rdx + rax - 8]"):
        return arg
    arg = re.sub(r"rcx\*([248])\]", r"rcx * \1]", arg)
    return vectors.operand(arg.replace("[rbx + 0x1234]", "[rbx + 4660]"), labels)


def instructions(lines, labels, raw):
    targets = {s[:-1]: f"jump_{i}" for i, s in enumerate(lines) if re.fullmatch(vectors.LABEL + ":", s)}
    require(len(targets) == sum(s.endswith(":") for s in lines), "invalid or duplicate label")
    code = []
    source = iter(lines)
    for line in source:
        if line.startswith("%rep "):
            item = next(source, None)
            require(next(source, None) == "%endrep" and (line, item) in {
                ("%rep 2000", "add qword [rel data], rbx"),
                ("%rep 37500", "add qword [rel data], rbx"),
                ("%rep 256", "rep movsq"),
            }, "invalid repeated block")
            code.extend((f".rept {int(line[5:])}", *vectors.instructions([item], labels), ".endr"))
            continue
        if line == "hlt":
            code.append("jmp capture")
            continue
        if line.endswith(":"):
            code.append(targets[line[:-1]] + ":")
            continue
        if line.startswith("db "):
            require(hashlib.sha256(raw).hexdigest() in PREFIX_SOURCES, "unverified inline encoding")
            octets = [vectors.number(v.strip()) for v in line[3:].split(",")]
            require(1 <= len(octets) <= 15 and all(0 <= v < 256 for v in octets), "invalid bytes")
            code.append(".byte " + ",".join(map(str, octets)))
            continue
        if line in ("a32 lodsq", "a32 rep lodsq"):
            code.extend([".byte 0x67", line[4:]])
            continue
        if line.startswith("a32 mov "):
            require("qword [fs:" in line, "invalid address override")
            if "r8d" not in line:
                code.append(".byte 0x67")
            line = line[4:]
        if line.startswith(("a32 loop ", "a64 loop ", "a32 call ")):
            if line.startswith("a32 "):
                code.append(".byte 0x67")
            line = line[4:]
        if line.startswith(("o16 cvttss2si ", "o16 leave", "o16 push ", "o16 pop ")):
            code.append(".byte 0x66")
            line = line[4:]
        if line.startswith("o16 movd "):
            # MOVD with an XMM operand already requires the 0x66 prefix.
            line = line[4:]
        if line.startswith(("rep inc ", "rep dec ", "repne bsr ", "repne bsf ")):
            code.append(".byte 0xf3" if line.startswith("rep ") else ".byte 0xf2")
            line = line.split(" ", 1)[1]
        if line in {"push fs", "pop fs", "push gs", "pop gs", "fxch st0, st1"} or line.startswith(("o16 ", "rep movs")):
            code.extend([line] if line.endswith((" fs", " gs")) else vectors.instructions([line], labels))
            continue
        op, _, args = line.partition(" ")
        if op in ("jmp", "call", "loop") or op.startswith("j") and op[1:] in (*vectors.CONDITIONS, "pe", "po", "ge", "g", "a", "ae", "b"):
            require(args in targets, "unknown jump target")
            code.append(f"{op} {targets[args]}")
            continue
        require(op in vectors.OPS or op.removeprefix("v") in vectors.SIMD or op in EXTRA,
                "unexpected instruction " + op)
        if local := re.fullmatch(r"rax, \[rel (local_\d+_top)\]", args):
            require(op == "lea" and local[1] in targets, "unknown local target")
            code.append(f"lea rax, [rip + {targets[local[1]]}]")
            continue
        operands = [operand(v.strip(), labels) for v in args.split(",")] if args else []
        if re.fullmatch(r"vpinsr[bwdq]", op) and len(operands) == 3:
            # NASM's abbreviated VEX form uses the destination as its merge operand.
            operands.insert(1, operands[0])
        require(len(operands) <= 4, "operand limit")
        code.append((op + " " + ", ".join(operands)).rstrip())
    require(len(code) > len(targets), "empty program")
    return code + ["capture:"]


def fixture(raw):
    config, lines = parse(raw)
    init = setup(config, lines)
    if "Env" in config:
        require(config.pop("Env") in ENV, "unknown FEX profile")
    if config.get("HostFeatures") in (["XSAVE"], ["FSGSBASE"]):
        config.pop("HostFeatures")
    output = vectors.results(config)
    if lines[:1] == ["bits 64"]:
        lines = lines[1:]
    lines = expand(lines)
    end = len(lines) - 1 - lines[::-1].index("hlt")
    data, labels = constants(lines[end + 1:])
    return init + instructions(lines[:end], labels, raw), data, output
