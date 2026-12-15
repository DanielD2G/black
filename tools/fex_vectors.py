"""Adapt the pinned FEX 490bb02f (MIT) register tests to isolated x64 PE probes.

The caller verifies the complete path/content digest before parsing any file.
Only local labels, numeric data and the operand forms below reach GNU as.
"""

import json
import re


# FEX maps scratch at 0xe0000000. Keep the same guest addresses, including
# 32-bit pointers, string end positions and explicitly initialized stacks.
LINK_OPTIONS = ("--image-base", "0xdfff0000", "--section-start", ".data=0xe0000000", "--disable-dynamicbase")

GPR = r"r(?:[abcd]x|[sd]i|[bs]p|[89]|1[0-5])"
REGISTER = re.compile(r"(?:[re]?(?:[abcd]x|[sd]i|[bs]p)|[abcd][hl]|(?:[sd]i|[bs]p)l|"
                      r"r(?:[89]|1[0-5])[dwb]?|[xy]mm(?:[0-9]|1[0-5])|mm[0-7])")
LABEL = r"\.?[a-z_][a-z0-9_]{0,40}"
NUMBER = r"(?:0x[\da-f]{1,16}|0b[01]{1,64}|[01]{1,64}b|\d{1,20})"
MACROS = {"cfmerge", "ofcfmerge", "clearof", "ofmerge", "swap32", "swap64", "copy", "zfcfmerge",
          "arrangeandstoreflags", "compareandstore", "tests"}
CONDITIONS = "be c e l le nbe nc ne nl nle no np ns nz o p s z".split()
OPS = frozenset("""
    adc adcx add adox and bsf bsr bswap bt btc btr bts cbw cdq cdqe clc cld cmc cmp cmpxchg cmpxchg16b
    cmpxchg8b cqo crc32 cwd cwde dec div idiv imul inc lahf lea lzcnt mov movbe movnti movsx movsxd movzx
    mul neg not or pop popcnt popfq push pushfq rcl rcr rol ror rorx sahf sar sarx sbb shl shlx shr shrx
    stc std sub test tzcnt xadd xchg xlatb xor
    f2xm1 fabs fadd faddp fbld fbstp fchs fcmovb fcmovbe fcmove fcmovnb fcmovnbe fcmovne fcmovnu fcmovu
    fcom fcomi fcomip fcomp fcompp fcos fdecstp fdiv fdivp fdivr fdivrp ffree ffreep fiadd ficomp fidiv
    fidivr fild fimul fincstp finit fist fistp fisttp fisub fisubr fld fld1 fldcw fldl2e fldl2t fldlg2
    fldln2 fldpi fldz fmul fmulp fnclex fninit fnop fnstcw fnstsw fpatan fprem fprem1 fptan frndint fscale
    fsin fsincos fsqrt fst fstcw fstp fstsw fsub fsubp fsubr fsubrp ftst fucomi fucomip fucomp fucompp
    enter fstenv fldenv fnsave frstor fwait fxam fxch fxtract fyl2x fyl2xp1
    femms pavgusb pf2id pf2iw pfacc pfadd pfcmpeq pfcmpge pfcmpgt pfmax pfmin pfmul pfnacc pfpnacc
    pfrcpit1 pfrcpit2 pfrsqit1 pfsub pfsubr pi2fd pi2fw pswapd
    sha1msg1 sha1msg2 sha1nexte sha1rnds4 sha256msg1 sha256msg2 sha256rnds2
""".split()) | {op + cc for op in ("cmov", "set") for cc in CONDITIONS}
SIMD = frozenset("""
    addpd addps addsd addss addsubpd addsubps aesdec aesdeclast aesenc aesenclast aesimc aeskeygenassist
    andnpd andnps andpd andps blendpd blendps blendvpd blendvps broadcastf128 broadcasti128 broadcastsd
    broadcastss cmppd cmpps cmpsd cmpss comisd comiss cvtdq2pd cvtdq2ps cvtpd2dq cvtpd2ps cvtph2ps
    cvtps2dq cvtps2pd cvtps2ph cvtsd2si cvtsd2ss cvtsi2sd cvtsi2ss cvtss2sd cvtss2si cvttpd2dq cvttps2dq
    cvttsd2si cvttss2si divpd divps divsd divss dppd dpps extractf128 extracti128 extractps extrq
    haddpd haddps hsubpd hsubps insertf128 inserti128 insertps insertq lddqu ldmxcsr maskmovdqu maskmovpd
    maskmovps maskmovq maxpd maxps maxsd maxss minpd minps minsd minss movapd movaps movd movddup movdqa
    movdqu movhlps movhpd movhps movlhps movlpd movlps movmskpd movmskps movntdq movntdqa movntpd movntps
    movntq movntsd movntss movq movsd movshdup movsldup movss movupd movups mpsadbw mulpd mulps mulsd mulss
    orpd orps pabsb pabsd pabsw packssdw packsswb packusdw packuswb paddb paddd paddq paddsb paddsw paddusb
    paddusw paddw palignr pand pandn pavgb pavgw pblendd pblendvb pblendw pbroadcastb pbroadcastd pbroadcastq
    pbroadcastw pclmulqdq pcmpeqb pcmpeqd pcmpeqq pcmpeqw pcmpestri pcmpestrm pcmpgtb pcmpgtd pcmpgtq
    pcmpgtw pcmpistri pcmpistrm pextrb pextrd pextrq pextrw phaddd phaddsw phaddw phminposuw phsubd
    phsubsw phsubw pinsrb pinsrd pinsrq pinsrw pmaddubsw pmaddwd pmaskmovd pmaskmovq pmaxsb pmaxsd
    pmaxsw pmaxub pmaxud pmaxuw pminsb pminsd pminsw pminub pminud pminuw pmovmskb pmovsxbd pmovsxbq
    pmovsxbw pmovsxdq pmovsxwd pmovsxwq pmovzxbd pmovzxbq pmovzxbw pmovzxdq pmovzxwd pmovzxwq pmuldq
    pmulhrsw pmulhuw pmulhw pmulld pmullw pmuludq por psadbw pshufb pshufd pshufhw pshuflw psignb
    psignd psignw pslld pslldq psllq psllvd psllvq psllw psrad psravd psraw psrld psrldq psrlq psrlvd
    psrlvq psrlw psubb psubd psubq psubsb psubsw psubusb psubusw psubw ptest punpckhbw punpckhdq punpckhqdq
    punpckhwd punpcklbw punpckldq punpcklqdq punpcklwd pxor roundpd roundps roundsd roundss shufpd shufps
    sqrtpd sqrtps sqrtsd sqrtss stmxcsr subpd subps subsd subss testpd testps ucomisd ucomiss unpckhpd
    unpckhps unpcklpd unpcklps xorpd xorps zeroall zeroupper
""".split())


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def unique(pairs):
    require(len(dict(pairs)) == len(pairs), "duplicate key")
    return dict(pairs)


def results(config):
    require(isinstance(config, dict) and set(config) <= {"RegData", "HostFeatures"}, "invalid config")
    features = config.get("HostFeatures", [])
    require(isinstance(features, list) and all(f in ("AVX", "AES256", "BMI1", "BMI2", "SSSE3", "SSE4.1", "SSE4.2",
            "SHA", "AES", "PCLMUL", "MOVBE", "ADX", "SSE4A", "3DNOW", "EMMI") for f in features), "invalid features")
    reg = config.get("RegData")
    require(isinstance(reg, dict) and reg, "missing RegData")
    output = {}
    for name, values in reg.items():
        key = name.upper()
        if re.fullmatch(GPR, key.lower()):
            widths = (1,)
        elif re.fullmatch(r"XMM(?:[0-9]|1[0-5])", key):
            widths = (2, 4)
        elif re.fullmatch(r"MM[0-7]", key):
            widths = (1, 2)
        else:
            raise ValueError("invalid result register")
        values = values if isinstance(values, list) else [values]
        require(len(values) in widths and key not in output, "invalid result width or duplicate register")
        require(all(isinstance(v, str) and re.fullmatch(r"0x[\da-fA-F]{1,16}|\d{1,20}", v) for v in values),
                "invalid result literal")
        words = [int(v, 0) for v in values]
        require(max(words) < 1 << 64, "result overflow")
        if key.startswith("MM") and len(words) == 2:
            require(words[1] < 1 << 16, "invalid extended result")
        output[key] = words
    return output


def sweep(lines):
    require(16 <= len(lines) <= 24 and lines[:3] == ["mov rax, 0", "mov rbx, 0", "%assign i 0"]
            and lines[3] in ("%rep 16", "%rep 256") and lines[-2:] == ["%assign i i+1", "%endrep"], "invalid sweep")
    code = lines[:2]
    for mask in range(int(lines[3].split()[1])):
        for template in lines[4:-2]:
            line = template
            for size in (16, 32):
                line = line.replace(f"((i * {size}) % 4096)", str(mask * size % 4096))
                line = line.replace(f"(i * {size})", str(mask * size))
            if line.endswith(", i"):
                line = line[:-1] + str(mask)
            if line in ("vpxor xmm2, xmm2", "vpxor xmm3, xmm3", "vpxor ymm0, ymm0"):
                line += ", " + line[-4:]
            code.append(line)
    return code


def comparisons(lines, output):
    require(len(lines) in (280, 287) and lines[34] == "%macro compare 4" and lines[-1] == ".fail:",
            "invalid comparison matrix")
    predicates = {}
    for i, line in enumerate(lines[2:34]):
        match = re.fullmatch(r"%define ([a-z_]+) (\d+)", line)
        require(match and int(match[2]) == i and match[1] not in predicates, "invalid comparison predicate")
        predicates[match[1]] = i
    packed = len(lines) == 287
    widths = ("xmm", "ymm") if packed else ("xmm",)
    require(output == {"RCX": [224 * len(widths)]}, "incorrect comparison count")
    end = lines.index("%endmacro")
    body = lines[35:end]
    require(body[-3:] == ["vptest ymm6, ymm6", "jnz .fail", "add ecx, 1"], "missing comparison check")
    code = lines[end+1:end+8]
    for width in widths:
        inputs = {f"xmm_{key}": f"{width}{i}" for i, key in enumerate(("neg_four", "neg_zero", "zero", "four", "nan"))}
        for line in lines[55:279]:
            match = re.fullmatch(r"compare (xmm_\w+), (xmm_\w+), ([a-z_]+), (true|false)", line)
            require(match and match[1] in inputs and match[2] in inputs and match[3] in predicates,
                    "invalid comparison case")
            args = (inputs[match[1]], inputs[match[2]], str(predicates[match[3]]), str(int(match[4] == "true")))
            for template in body:
                instruction = template.replace("result", width + "7").replace("temp", width + "8")
                for i, value in enumerate(args, 1):
                    instruction = instruction.replace(f"%{i}", value)
                code.append(instruction)
    return [*code, ".fail:"]


def precision(lines):
    modes = []
    code = []
    for line in lines:
        match = re.fullmatch(r"set_cw_precision_rounding x87_prec_(80|64|32), x87_round_(nearest|down|up|towards_zero)",
                             line)
        if not match:
            code.append(line)
            continue
        bits = {"80": 3, "64": 2, "32": 0}[match[1]]
        rounding = ("nearest", "down", "up", "towards_zero").index(match[2])
        modes.append((bits, rounding))
        code.extend(("sub rsp, 2", "fnstcw [rsp]", "movzx eax, word [rsp]", f"and eax, {~(3 << 8)}",
                     f"or eax, {bits << 8}", f"and eax, {~(3 << 10)}", f"or eax, {rounding << 10}",
                     "mov [rsp], ax", "fldcw [rsp]", "add rsp, 2"))
    require(len(modes) == len(set(modes)) == 12, "incomplete precision/rounding matrix")
    return code


def map_regions(regions, memory):
    if not regions:
        return []

    # Map only during setup. Restore all volatile integer registers and flags before the test.
    saved = ["rax", "rcx", "rdx", "r8", "r9", "r10", "r11"]
    code = ["pushfq", *("push " + reg for reg in saved), "sub rsp, 40"]

    def allocate(address, size, kind):
        code.extend((f"movabs rcx, {address:#x}", f"movabs rdx, {size:#x}", f"mov r8d, {kind:#x}",
                     "mov r9d, 4", "call QWORD PTR [rip+__imp_VirtualAlloc]", f"movabs rcx, {address:#x}",
                     "cmp rax, rcx", "jne mapping_failed"))

    for key, length in regions.items():
        address, size = int(key, 0), int(length, 0)
        if size == 1 << 32:
            # The FS-wrap test only touches the first and last page of a 4 GiB reservation.
            allocate(address, size, 0x2000)
            allocate(address, 4096, 0x1000)
            allocate(address + size - 4096, 4096, 0x1000)
        else:
            allocate(address, size, 0x3000)
        if key in memory:
            value = memory[key]
            require(isinstance(value, str) and re.fullmatch(r"0x[\da-f]{16}|[\da-f]{2}(?: [\da-f]{2}){7}", value),
                    "invalid memory initializer")
            word = int(value, 0) if value.startswith("0x") else int.from_bytes(bytes.fromhex(value), "little")
            code.extend((f"movabs rdx, {word:#x}", "mov [rax], rdx"))

    code.extend(("jmp mapping_ready", "mapping_failed:", "mov rsp, [rip+saved_rsp]", "mov eax, -1", "ret",
                 "mapping_ready:", "add rsp, 40", *("pop " + reg for reg in reversed(saved)), "popfq"))
    return code


def expand(lines, allowed=MACROS):
    """Expand only the small inline register/flags templates, never includes or NASM directives."""
    macros = {}
    code = []

    def emit(line, depth=0):
        require(depth <= 2 and len(code) < 768, "macro expansion limit")
        name, _, args = line.partition(" ")
        if name not in macros:
            code.append(line)
            return
        count, body = macros[name]
        values = [x.strip() for x in args.split(",")] if args else []
        require(len(values) == count and all(re.fullmatch(r"[a-z0-9_]{1,32}", x) for x in values), "macro arguments")
        for instruction in body:
            for i, value in enumerate(values, 1):
                instruction = instruction.replace(f"%{i}", value).replace("%{" + str(i) + "}", value)
            emit(instruction, depth + 1)

    lines = iter(lines)
    for line in lines:
        if definition := re.fullmatch(r"%macro (\w+) ([0-3])", line):
            name = definition[1]
            require(name in allowed and name not in macros, "unexpected macro")
            body = []
            for line in lines:
                if line == "%endmacro":
                    break
                body.append(line)
            else:
                raise ValueError("unterminated macro")
            require(0 < len(body) <= 64, "invalid macro size")
            macros[name] = int(definition[2]), body
        else:
            emit(line)
    return code


def number(token):
    token = token.replace("_", "")
    require(re.fullmatch("-?" + NUMBER, token), "invalid number")
    if token.endswith("b") and not token.startswith(("0x", "-0x")):
        return int(token[:-1], 2)
    return int(token, 0)


def constants(lines):
    data, labels = [], {}
    for line in lines:
        if match := re.fullmatch(rf"({LABEL}):\s*(.*)", line, re.I):
            label, line = match[1].lower(), match[2]
            require(label not in labels, "duplicate data label")
            labels[label] = f"input_{len(labels)}"
            data.append(labels[label] + ":")
            if not line:
                continue
        if match := re.fullmatch(r"align (?:[1248]|16|32|64|128|4096)", line):
            data.append(".b" + line)
            continue
        if match := re.fullmatch(r"""db (['"])([a-zA-Z0-9\\]+)\1""", line):
            data.append(".byte " + ",".join(str(x) for x in match[2].encode("ascii")))
            continue
        if match := re.fullmatch(r"times (16|256) dq 0, 0(, 0, 0)?", line):
            data.append(f".zero {int(match[1]) * (32 if match[2] else 16)}")
            continue
        if match := re.fullmatch(r"times (2|16|108) d([bq]) 0", line):
            size = 8 if match[2] == "q" else 1
            data.append(f".zero {int(match[1]) * size}")
            continue
        kind, _, items = line.lower().partition(" ")
        require(kind in {"db", "dw", "dd", "dq", "dt"}, "unexpected data directive")
        for value in items.split(","):
            value = value.strip()
            if re.fullmatch(r"-?\d+(?:\.\d+|e\d+)", value):
                directive = {"dd": ".float", "dq": ".double", "dt": ".tfloat"}.get(kind)
                require(directive, "invalid float width")
                data.append(f"{directive} {value}")
            else:
                size = {"db": 1, "dw": 2, "dd": 4, "dq": 8}.get(kind)
                word = number(value)
                require(size and -(1 << (8*size - 1)) <= word < 1 << (8*size), "data overflow")
                directive = {1: ".byte", 2: ".short", 4: ".long", 8: ".quad"}[size]
                data.append(f"{directive} {word:#x}")
    return data, labels


def operand(value, labels):
    if REGISTER.fullmatch(value):
        return value
    if re.fullmatch(r"st[0-7]", value):
        return f"st({value[-1]})"
    if match := re.fullmatch(r"(?:(byte|word|dword|qword|tword|oword|yword) )?\[([^\]]+)\]", value):
        size, address = match.groups()
        sizes = {"tword": "tbyte", "oword": "xmmword", "yword": "ymmword"}
        prefix = sizes.get(size, size) + " PTR " if size else ""
        if address.startswith("rel "):
            label, _, disp = address[4:].partition(" + ")
            require(label in labels, "unknown data label")
            base = "rip + " + labels[label]
        else:
            address = re.sub(r"\s*([+-])\s*", r" \1 ", address)
            match = re.fullmatch(rf"({GPR}|e[abcd]x)(?: ([+-]) (.+))?", address)
            require(match, "invalid memory base")
            base, sign, disp = match.groups()
            if sign == "-":
                require(re.fullmatch(r"\d{1,4}", disp), "invalid displacement")
                return f"{prefix}[{base} - {disp}]"
        if disp:
            numeric = r"(?:\d{1,4}|0x[\da-f]{1,3})(?: [*+] \d{1,4}){0,3}"
            index = rf"{GPR}(?: \* [1248]| - 1)?"
            require(re.fullmatch(rf"{numeric}|\({numeric}\)|{index}", disp), "invalid displacement")
            base += " + " + disp
        return f"{prefix}[{base}]"
    if match := re.fullmatch(r"\(\(0b([01]{2}) << 6\) \| \(0b([01]{2}) << 4\) \| \(0b([01]{4})\)\)", value):
        return str(int("".join(match.groups()), 2))
    if match := re.fullmatch(r"(-?\d{1,3}) \* (\d{1,3})(?: \+ (\d{1,3}))?", value):
        return str(int(match[1]) * int(match[2]) + int(match[3] or 0))
    if value == "~0x1000":
        return str(~0x1000)
    if value in ("1 << 10", "2 << 10", "~(3 << 10)"):
        return str(~(3 << 10) if value.startswith("~") else int(value[0]) << 10)
    return str(number(value))


def instructions(lines, labels):
    code = []
    targets = {s[:-1]: f"branch_{i}" for i, s in enumerate(lines) if re.fullmatch(LABEL + ":", s)}
    require(len(targets) == sum(s.endswith(":") for s in lines), "duplicate or invalid code label")
    for line in lines:
        if line.endswith(":"):
            code.append(targets[line[:-1]] + ":")
            continue
        if re.fullmatch(r"(?:(?:rep|repe|repne) )?(?:stos|movs|lods|scas|cmps)[bwdq]", line):
            code.append(line)
            continue
        if line == "fxch st0, st1":
            code.append("fxch st(1)")
            continue
        if line in {"fdiv", "fsub", "fsubr", "fmul", "fadd"}:
            code.append(line + "p st(1), st(0)")
            continue
        if line.startswith(("push word ", "push qword ")) and "[" not in line:
            _, size, value = line.split()
            code.append(f"{'pushw' if size == 'word' else 'push'} {number(value)}")
            continue
        prefix = "lock " if line.startswith("lock ") else ""
        op, _, rest = line.removeprefix(prefix).partition(" ")
        if op in ("o16", "o32"):
            prefix = "data16 " if op == "o16" else ""
            op, _, rest = rest.partition(" ")
            require(op in {"fstenv", "fldenv", "frstor", "fnsave"}, "invalid operand size prefix")
        if op in {"jmp", "loop", "loope", "loopne", "jrcxz", "jecxz"} or op.startswith("j") and op[1:] in CONDITIONS:
            require(not prefix and rest in targets, "invalid branch")
            code.append(f"{op} {targets[rest]}")
            continue
        require(op in OPS or op.removeprefix("v") in SIMD or re.fullmatch(r"vfn?m(?:add|sub)(?:132|213|231)[ps][sd]", op),
                "unexpected instruction " + op)
        if op == "rorx":
            rest = rest.removesuffix(",")
        args = [operand(v.strip(), labels) for v in rest.split(",")] if rest else []
        require(len(args) <= 4, "too many operands")
        code.append((prefix + op + " " + ", ".join(args)).rstrip())
    require(code and len(code) > len(targets), "empty program")
    return code


def f64_fixture(raw):
    return fixture(raw, reduced_reference=True)


def fixture(raw, *, reduced_reference=False):
    header, body = raw.decode("utf-8").strip().split("%endif")
    require(header.startswith("%ifdef CONFIG\n"), "missing CONFIG")
    config = json.loads(header.removeprefix("%ifdef CONFIG\n"), object_pairs_hook=unique)
    if reduced_reference:
        # This selects the reference outputs. Black keeps its own x87 state and control word.
        require(isinstance(config, dict) and set(config) == {"Env", "RegData"}
                and config.pop("Env") == {"FEX_X87REDUCEDPRECISION": "1"}, "unexpected x87 profile")
    output = results(config)
    lines = [s for line in body.splitlines() if (s := line.partition(";")[0].strip())]
    end = lines.index("hlt")
    data, labels = constants(lines[end + 1:])
    start = 3 if lines[:3] == ["section .text", "global _start", "_start:"] else 0
    code = [" ".join(s.lower().split()) for s in lines[start:end]]
    if code[:1] == ['%include "x87cw.mac"']:
        code = precision(code[1:])
    if code[:2] == ["%define true 1", "%define false 0"]:
        code = comparisons(code, output)
    elif "%assign i 0" in code:
        code = sweep(code)
    else:
        code = expand(code)
    return instructions(code, labels), data, output


COMPLETION = 0x424c434b


def probe(code, data, output, report=None):
    asm = [".intel_syntax noprefix", ".text", ".globl entry", "entry:", "mov [rip+saved_rsp], rsp", "fninit", *code]
    offset = 0
    extended = {}
    for reg, words in output.items():
        if reg.startswith("MM") and len(words) == 2:
            extended[int(reg[2:])] = offset
        else:
            move = "mov"
            if reg.startswith("XMM"):
                move = "movdqu"
                if len(words) == 4:
                    reg, move = "Y" + reg[1:], "vmovdqu"
            elif reg.startswith("MM"):
                move = "movq"
            asm.append(f"{move} [rip+actual+{offset}], {reg.lower()}")
        offset += 8 * len(words)
    asm.append("mov rsp, [rip+saved_rsp]")
    if extended:
        # FXSAVE stores logical ST(i), while the reference names physical MM slots.
        asm.extend(("fxsave [rip+state]", "movzx ecx, WORD PTR [rip+state+2]", "shr ecx, 11",
                    "lea r8, [rip+state+32]"))
        for slot, dest in extended.items():
            asm.extend((f"mov eax, {slot}", "sub eax, ecx", "and eax, 7", "shl eax, 4",
                        "mov rdx, [r8+rax]", f"mov [rip+actual+{dest}], rdx",
                        "movzx edx, WORD PTR [r8+rax+8]", f"mov [rip+actual+{dest+8}], rdx"))
    if not output:
        require(report is None, "missing register result")
        asm.append(f"mov eax, {COMPLETION:#x}")
    elif report is not None:
        require(1 <= report <= offset // 8, "invalid result index")
        asm.append(f"mov rax, [rip+actual+{8*(report-1)}]")
    else:
        values = (word for words in output.values() for word in words)
        for index, word in enumerate(values):
            asm.extend((f"mov eax, {index+1}", f"movabs rdx, {word:#x}",
                        f"cmp QWORD PTR [rip+actual+{8*index}], rdx", "jne done"))
        asm.extend(("xor eax, eax", "done:"))
    asm.extend(("ret", ".data", ".zero 8192", "state: .zero 512",
                "saved_rsp: .quad 0", f"actual: .zero {max(offset, 8)}", ".balign 4096", *data, ".zero 4096"))
    return ("\n".join(asm) + "\n").encode("ascii")


SUITES = {
    "--x87-f64": ({
        "X87_F64": """
            D8_00_F64 D8_01_F64 D8_04_F64 D8_05_F64 D8_06_F64 D8_07_F64 D8_C0_F64 D8_C8_F64 D8_D9_F64
            D8_E0_F64 D8_E8_F64 D8_F0_2_F64 D8_F0_F64 D8_F8_F64 D9_02_F64 D9_03_F64 D9_06_2_F64 D9_06_F64
            D9_07_F64 D9_C0_F64 D9_C8_F64 D9_E0_F64 D9_E1_F64 D9_E4_F64 D9_E8_F64 D9_E9_F64 D9_EA_F64
            D9_EB_F64 D9_EC_F64 D9_ED_F64 D9_EE_F64 D9_F0_02_F64 D9_F0_F64 D9_F1_2_F64 D9_F1_F64 D9_F3_F64
            D9_F4_F64 D9_F5_2_F64 D9_F5_F64 D9_F8_2_F64 D9_F8_F64 D9_F9_F64 D9_FA_F64 D9_FC_F64 D9_FD_2_F64
            D9_FD_3_F64 D9_FD_F64 D9_FF_F64 DA_01_F64 DA_02_F64 DA_04_F64 DA_05_F64 DA_06_F64 DA_07_F64
            DA_C0_F64 DA_C8_F64 DA_D0_F64 DA_D8_F64 DA_D9_F64 DA_E9_F64 DB_00_F64 DB_01_F64 DB_05_F64
            DB_07_F64 DB_C0_F64 DB_C8_F64 DB_D0_F64 DB_D8_F64 DB_E3 DC_00_F64 DC_01_F64 DC_04_F64 DC_05_F64
            DC_06_F64 DC_07_F64 DC_C0_F64 DC_C8_F64 DC_E0_F64 DC_E8_F64 DC_F0_F64 DC_F8_F64 DD_00_F64
            DD_01_F64 DD_02_F64 DD_03_F64 DD_04_2_F64 DD_04_F64 DD_07_F64 DD_D0_2_F64 DD_D0_F64 DD_D8_F64
            DD_E9_F64 DE_00_F64 DE_01_F64 DE_02_F64 DE_04_F64 DE_05_F64 DE_06_F64 DE_07_F64 DE_C0_F64
            DE_C8_F64 DE_E0_F64 DE_E8_F64 DE_F0_F64 DE_F8_F64 DF_00_F64 DF_01_F64 DF_03_F64 DF_04_F64
            DF_05_F64 DF_07_F64 DF_E0_F64 FILD_NEG_F64 FIST_F64 FLD_F64 FPREM1_Flags_F64 FPREM_Flags_F64
            FScale-Zero_F64 FXAM_Push_2_F64 FXAM_Push_F64 Rounding_F64 fprem1_finite_inf_F64
            fprem_exact_quotient_F64 fprem_finite_inf_F64 fprem_inf_inf_F64 fprem_rounded_integer_hazard_F64
            fprem_signed_zero_F64 fptan_neg_zero_F64 fptan_pos_zero_F64 fsin_neg_zero_F64 fsin_pos_zero_F64
        """,
    }, "948e93724387983e483d258c57d4b59e0d2ad64ecf91d76f9c57ac4f2f57c84b"),
    "--avx": ({
        "FEX_bugs": """
            PSRLDQBuf VectorShift_zero_256 VectorShift_zero_avx_128 vcvtps2ph_zeroing vroundscalar_sve256
        """,
        "VEX": """
            fma_fmadd_pd fma_fmadd_ps fma_fmadd_sd fma_fmadd_ss fma_fmsub_pd fma_fmsub_ps fma_fmsub_sd fma_fmsub_ss
            fma_fnmadd_pd fma_fnmadd_ps fma_fnmadd_sd fma_fnmadd_ss fma_fnmsub_pd fma_fnmsub_ps fma_fnmsub_sd
            fma_fnmsub_ss full_vblendpd_imm full_vblendps_imm full_vpblendd_imm full_vpblendw_imm full_vpshufd_imm
            full_vpshufhw_imm full_vpshuflw_imm full_vshufpd_imm full_vshufps_imm rorx sarx shlx shrx vaddpd vaddps
            vaddsd vaddss vaddsubpd vaddsubps vaesdec vaesdec256 vaesdeclast vaesdeclast256 vaesenc vaesenc256
            vaesenclast vaesenclast256 vaesimc vaeskeygenassist vandnpd vandnps vandpd vandps vblendpd vblendps
            vblendvpd vblendvps vbroadcastf128 vbroadcasti128 vbroadcastsd vbroadcastss vcmppd vcmppd_256
            vcmppd_full vcmpps vcmpps_256 vcmpps_full vcmpsd vcmpsd_full vcmpss vcmpss_full vcomisd vcomiss
            vcvtdq2pd vcvtdq2ps vcvtpd2dq vcvtpd2dq_inexact vcvtpd2ps vcvtph2ps vcvtps2dq vcvtps2dq_inexact
            vcvtps2pd vcvtps2ph_rd vcvtps2ph_rd_mxcsr vcvtps2ph_rtne vcvtps2ph_rtne_mxcsr vcvtps2ph_ru
            vcvtps2ph_ru_mxcsr vcvtps2ph_trunc vcvtps2ph_trunc_mxcsr vcvtsd2si vcvtsd2ss vcvtsi2sd vcvtsi2ss
            vcvtss2sd vcvtss2si vcvttpd2dq vcvttps2dq vcvttsd2si vcvttss2si vdivpd vdivps vdivsd vdivss vdppd
            vdpps_128 vdpps_256 vextractf128 vextracti128 vextractps vhaddpd vhaddps vhsubpd vhsubps vinsertf128
            vinserti128 vinsertps vlddqu vmaskmovdqu vmaskmovpd_load vmaskmovpd_store vmaskmovps_load
            vmaskmovps_store vmaxpd vmaxps vmaxsd vmaxss vminpd vminps vminsd vminss vmovapd vmovapd_mem vmovaps
            vmovaps_mem vmovddup vmovdqa vmovdqu vmovhlps vmovhpd vmovhps vmovlhps vmovlpd vmovlps vmovmskpd
            vmovmskps vmovntdq vmovntdqa vmovntpd vmovntps vmovq vmovq_vmovd_reg vmovsd_from_mem vmovsd_to_mem
            vmovsd_vectors vmovshdup vmovsldup vmovss_from_mem vmovss_to_mem vmovss_vectors vmovupd vmovupd_mem
            vmovups vmovups_mem vmpsadbw_128 vmpsadbw_256 vmulpd vmulps vmulsd vmulss vorpd vorps vpabsb vpabsd
            vpabsw vpackssdw vpacksswb vpackusdw vpaddb vpaddd vpaddq vpaddsb vpaddsw vpaddusb vpaddusw vpaddw
            vpalignr vpand vpandn vpavgb vpavgb_aliasing vpavgw vpavgw_aliasing vpblendd vpblendvb vpblendw
            vpbroadcastb vpbroadcastd vpbroadcastq vpbroadcastw vpclmulqdq vpclmulqdq_256 vpcmpeqb vpcmpeqd vpcmpeqq
            vpcmpeqw vpcmpestri_equal_any vpcmpestri_equal_each vpcmpestri_equal_ordered vpcmpestri_ranges
            vpcmpestrm_equal_any vpcmpestrm_equal_each vpcmpestrm_equal_ordered vpcmpestrm_ranges vpcmpgtb vpcmpgtd
            vpcmpgtq vpcmpgtw vpcmpistri_equal_any vpcmpistri_equal_each vpcmpistri_equal_ordered vpcmpistri_ranges
            vpcmpistrm_equal_any vpcmpistrm_equal_each vpcmpistrm_equal_ordered vpcmpistrm_ranges vpextrb vpextrd
            vpextrq vpextrw vphaddd vphaddsw vphaddsw_256 vphaddw vphminposuw vphsubd vphsubsw vphsubsw_256 vphsubw
            vpinsrb vpinsrd vpinsrq vpinsrw vpmaddubsw vpmaddubsw_256 vpmaddwd vpmaskmovd_load vpmaskmovd_store
            vpmaskmovq_load vpmaskmovq_store vpmaxsb vpmaxsd vpmaxsw vpmaxub vpmaxud vpmaxuw vpminsb vpminsd vpminsw
            vpminub vpminud vpminuw vpmovmskb vpmovsxbd vpmovsxbq vpmovsxbw vpmovsxdq vpmovsxwd vpmovsxwq vpmovzxbd
            vpmovzxbq vpmovzxbw vpmovzxdq vpmovzxwd vpmovzxwq vpmuldq vpmuldq_256 vpmulhrsw vpmulhuw vpmulhw vpmulld
            vpmullw vpmuludq vpor vpsadbw vpsadbw_256 vpshufb vpshufd vpshufhw vpshuflw vpsignb vpsignd vpsignw
            vpslld vpslld_imm vpslldq vpsllq vpsllq_imm vpsllvd vpsllvq vpsllw vpsllw_imm vpsrad vpsrad_imm vpsravd
            vpsraw vpsraw_imm vpsrld vpsrld_imm vpsrldq vpsrlq vpsrlq_imm vpsrlvd vpsrlvq vpsrlw vpsrlw_imm vpsubb
            vpsubd vpsubq vpsubsb vpsubsw vpsubusb vpsubusw vpsubw vptest vpunpckhbw vpunpckhdq vpunpckhqdq
            vpunpckhwd vpunpcklbw vpunpckldq vpunpcklqdq vpunpcklwd vpxor vroundpd vroundps vroundsd vroundss
            vshufpd vshufps vsqrtpd vsqrtps vsqrtsd vsqrtss vsubpd vsubps vsubsd vsubss vtestpd vtestps vucomisd
            vucomiss vunpckhpd vunpckhps vunpcklpd vunpcklps vxorpd vxorps vzeroall vzeroupper
        """,
    }, "3141dbb31a7c312ae72e6454787abf7708ac9ae02857f88ded0a91862a789b8e"),
    "--legacy": ({
        "3DNow": "0C 0D 0E 1C 1D 8A 8E 90 94 9A 9E A0 A4 AA B0 B4 BB BF",
        "FEX_bugs": """
            PF2ID_Saturate PF2IW_Saturate PFACC_MMXWidth nzcv_spill_enderlilies pcmpestri_garbage_rcx
        """,
        "H0F38": """
            0_F0 0_F1 66_00 66_00_2 66_01 66_02 66_03 66_04 66_05 66_06 66_07 66_08 66_09 66_0A 66_0B 66_10 66_14
            66_15 66_17 66_17_2 66_1C 66_1D 66_1E 66_20 66_21 66_22 66_23 66_24 66_25 66_28 66_29 66_2A 66_2B 66_30
            66_31 66_32 66_33 66_34 66_35 66_37 66_38 66_39 66_3A 66_3B 66_3C 66_3D 66_3E 66_3F 66_40 66_41 66_DB
            66_DC 66_DD 66_DE 66_DF F2_F0 F2_F1 adcx adox sha1msg1 sha1msg2 sha1nexte sha256msg1 sha256msg2
            sha256rnds2
        """,
        "H0F3A": """
            0_66_21 0_66_DF 66_08 66_09 66_0A 66_0B 66_0C 66_0D 66_14 66_14_2 66_16 66_16_1 66_17 66_20 66_20_1
            66_22 66_22_1 66_22_2 66_40 66_40_2 66_41 66_41_2 66_42 pclmulqdq pcmpestri_equal_any
            pcmpestri_equal_each pcmpestri_equal_ordered pcmpestri_ranges pcmpestrm_equal_any pcmpestrm_equal_each
            pcmpestrm_equal_ordered pcmpestrm_ranges pcmpistri_equal_any pcmpistri_equal_each
            pcmpistri_equal_ordered pcmpistri_ranges pcmpistrm_equal_any pcmpistrm_equal_each
            pcmpistrm_equal_ordered pcmpistrm_ranges sha1rnds4
        """,
        "OpSize": """
            66_10 66_11 66_12 66_13 66_14 66_15 66_16 66_17 66_28 66_29 66_2B 66_2E 66_2F 66_50 66_51 66_54 66_55
            66_56 66_57 66_58 66_59 66_5A 66_5A_1 66_5B 66_5B_1 66_5C 66_5D 66_5E 66_5F 66_60 66_61 66_62 66_63
            66_64 66_65 66_66 66_67 66_68 66_69 66_6A 66_6B 66_6C 66_6D 66_6E 66_6F 66_70 66_74 66_75 66_76 66_7C
            66_7D 66_7E 66_7F 66_C2 66_C4 66_C4_2 66_C5 66_C5_2 66_C6 66_D0 66_D1 66_D2 66_D3 66_D4 66_D5 66_D7
            66_D8 66_D9 66_DA 66_DB 66_DC 66_DD 66_DE 66_DF 66_E0 66_E1 66_E2 66_E3 66_E4 66_E5 66_E6 66_E6_1 66_E7
            66_E8 66_E9 66_EA 66_EB 66_EC 66_ED 66_EE 66_EF 66_F1 66_F2 66_F3 66_F4 66_F5 66_F6 66_F7 66_F8 66_F9
            66_FA 66_FB 66_FC 66_FD 66_FE
        """,
        "REP": """
            F3_10 F3_10_1 F3_11 F3_11_1 F3_12 F3_16 F3_2A F3_2A_1 F3_2A_2 F3_2B F3_2C F3_2D F3_51 F3_58 F3_59 F3_5A
            F3_5A_1 F3_5B F3_5B_1 F3_5C F3_5D F3_5E F3_5F F3_6F F3_70 F3_7E F3_7F F3_B8 F3_BC F3_BD_2 F3_BD_3
            F3_BD_4 F3_C2 F3_E6 F3_E6_1
        """,
        "REPNE": """
            F2_10 F2_11 F2_12 F2_2A F2_2A_1 F2_2B F2_2C F2_2D F2_2D_1 F2_51 F2_58 F2_59 F2_5A F2_5A_1 F2_5C F2_5D
            F2_5E F2_5F F2_70 F2_7C F2_7D F2_C2 F2_D0 F2_E6 F2_E6_1 F2_F0
        """,
        "SSE4a": "extrq_imm insertq_imm",
        "Secondary": """
            08_66_04 08_66_04_2 08_F2_07 08_XX_04 08_XX_04_2 08_XX_04_3 08_XX_05 08_XX_05_2 08_XX_05_3
            08_XX_05_3_Atomic 08_XX_05_Atomic 08_XX_06 08_XX_06_2 08_XX_06_3 08_XX_06_3_Atomic 08_XX_06_Atomic
            08_XX_07 08_XX_07_2 08_XX_07_3 08_XX_07_3_Atomic 08_XX_07_Atomic 09_XX_01 09_XX_01_10 09_XX_01_11
            09_XX_01_12 09_XX_01_13 09_XX_01_2 09_XX_01_3 09_XX_01_4 09_XX_01_5 09_XX_01_6 09_XX_01_7 09_XX_01_8
            09_XX_01_9 12_66_02 12_66_04 12_66_06 13_66_02 13_66_04 13_66_06 14_66_02 14_66_06 14_66_07
            shufps_optimization shufps_optimization_2
        """,
        "TwoByte": """
            10 10_2 11 12 13 13_2 14 15 16 17 28 29 2B 2E 2F 40 41 42 43 44 45 46 47 48 49 4A 4B 4C 4D 4E 4F 50 51
            54 55 56 57 58 59 5A 5A_1 5B 5B_1 5C 5D 5E 5F 80 81 82 83 84 85 86 87 88 89 8A 8B 8B_32 8B_64 8C 8D 8E
            8F 90 91 92 93 94 95 96 97 98 99 9A 9B 9C 9D 9E 9F A3 A3_2 AB AB_2 AB_2_Atomic AB_Atomic AF AF_2 B0
            B0_10 B0_11 B0_2 B0_3 B0_4 B0_5 B0_6 B0_7 B0_8 B0_9 B3 B3_2 B3_2_Atomic B3_Atomic B6 B7 BB BB_2
            BB_2_Atomic BB_Atomic BC BD BE BF C0 C0_2 C0_Atomic16 C0_Atomic32 C0_Atomic64 C3 C6 E7 F7
        """,
    }, "4e8479a8dc8f6328b7be0b35b43a6f1aa39359ced503cc19ef4a3a0fb67a31ba"),
    "--integer": ({
        "Atomics": """
            adc_atomic16 adc_atomic32 adc_atomic64 neg_atomic16 neg_atomic32 neg_atomic64 not_atomic16 not_atomic32
            not_atomic64 sbb_atomic16 sbb_atomic32 sbb_atomic64
        """,
        "FEX_bugs": """
            Divide32 IMUL_garbagedata_negative InitialPFFlag LargeRotatesForSmallSizes_More LongSignedDivide
            MoveMerging OptSizeConfusion Push SBCSmall SelfPop ShiftConstantBug ShiftPF ShiftZeroFlagsUpdate
            adcx_size add_sub_carry cmpxchg cmpxchg_eax crc32_8b rotate_zero_extend_with_zero xor_flags
        """,
        "Primary": """
            Primary_00 Primary_01_Atomic16 Primary_01_Atomic32 Primary_01_Atomic64 Primary_08 Primary_09_Atomic16
            Primary_09_Atomic32 Primary_09_Atomic64 Primary_10 Primary_10_2 Primary_10_3 Primary_10_4 Primary_18
            Primary_18_2 Primary_18_3 Primary_18_4 Primary_20 Primary_23_Atomic16 Primary_23_Atomic32
            Primary_23_Atomic64 Primary_28 Primary_29_Atomic16 Primary_29_Atomic32 Primary_29_Atomic64 Primary_30
            Primary_31_Atomic16 Primary_31_Atomic32 Primary_31_Atomic64 Primary_38 Primary_39 Primary_3A Primary_3B
            Primary_3C Primary_3D Primary_50 Primary_50_2 Primary_63 Primary_68 Primary_69 Primary_6A Primary_6A_2
            Primary_6B Primary_84 Primary_85 Primary_86 Primary_87 Primary_87_2 Primary_87_3 Primary_87_Atomic16
            Primary_87_Atomic32 Primary_87_Atomic64 Primary_90 Primary_90_2 Primary_90_3 Primary_90_4 Primary_98
            Primary_98_2 Primary_99 Primary_99_2 Primary_9E Primary_A4 Primary_A4_REP Primary_A4_REPNE
            Primary_A4_REPNE_Down Primary_A4_REPNE_many Primary_A4_REP_Down Primary_A4_REP_Down_Overlapping
            Primary_A4_REP_Overlapping Primary_A4_REP_many Primary_A5 Primary_A5_REP Primary_A5_REPNE
            Primary_A5_REPNE_Down Primary_A5_REP_Down Primary_A5_dword Primary_A5_dword_REP Primary_A5_dword_REPNE
            Primary_A5_dword_REPNE_Down Primary_A5_dword_REP_Down Primary_A5_qword Primary_A5_qword_REP
            Primary_A5_qword_REPNE Primary_A5_qword_REPNE_Down Primary_A5_qword_REP_Down Primary_A6 Primary_A6_REP
            Primary_A6_REPNE Primary_A6_REPNE_Equal Primary_A6_REP_Equal Primary_A6_REP_Smaller Primary_A6_REP_down
            Primary_A6_REP_down_Equal Primary_A6_down Primary_A7_dword Primary_A7_dword_down Primary_A7_qword
            Primary_A7_qword_down Primary_A7_word Primary_A7_word_down Primary_A8 Primary_A9 Primary_AA
            Primary_AA_REP Primary_AA_REPNE Primary_AA_REPNE_down Primary_AA_REP_down Primary_AB_dword
            Primary_AB_dword_REP Primary_AB_dword_REPNE Primary_AB_dword_REPNE_down Primary_AB_dword_REP_down
            Primary_AB_qword Primary_AB_qword_REP Primary_AB_qword_REPNE Primary_AB_qword_REPNE_down
            Primary_AB_qword_REP_down Primary_AB_word Primary_AB_word_REP Primary_AB_word_REPNE
            Primary_AB_word_REPNE_down Primary_AB_word_REP_down Primary_AC Primary_AC_REP Primary_AC_REPNE
            Primary_AC_REPNE_down Primary_AC_REP_down Primary_AD_REPNE_dword Primary_AD_REPNE_dword_down
            Primary_AD_REPNE_qword Primary_AD_REPNE_qword_down Primary_AD_REPNE_word Primary_AD_REPNE_word_down
            Primary_AD_REP_dword Primary_AD_REP_dword_down Primary_AD_REP_qword Primary_AD_REP_qword_down
            Primary_AD_REP_word Primary_AD_REP_word_down Primary_AD_dword Primary_AD_qword Primary_AD_word
            Primary_AE Primary_AE_REP Primary_AE_REPNE Primary_AE_REPNE_down Primary_AE_REP_down
            Primary_AF_REP_dword Primary_AF_REP_qword Primary_AF_REP_word Primary_B0 Primary_B8 Primary_B8_2
            Primary_B8_3 Primary_C8 Primary_C8_2 Primary_E0 Primary_E1 Primary_E2 Primary_E3 Primary_F5 Primary_F8
            Primary_F9 Primary_FC Primary_FD Primary_FF_0_Atomic16 Primary_FF_0_Atomic32 Primary_FF_0_Atomic64
            Primary_FF_1_Atomic16 Primary_FF_1_Atomic32 Primary_FF_1_Atomic64 ROL_Flags ROL_OF ROR_Flags ROR_OF SHL
            SHR
        """,
        "PrimaryGroup": """
            1_80_00 1_80_01 1_80_02 1_80_02_2 1_80_03 1_80_03_2 1_80_04 1_80_05 1_80_06 1_80_07 1_81_00 1_81_01
            1_81_02 1_81_02_2 1_81_03 1_81_03_2 1_81_04 1_81_05 1_81_06 1_81_07 1_83_00 1_83_01 1_83_02 1_83_02_2
            1_83_03 1_83_03_2 1_83_04 1_83_05 1_83_06 1_83_07 2_C0_00 2_C0_01 2_C0_02 2_C0_02_2 2_C0_02_3 2_C0_02_4
            2_C0_03 2_C0_03_2 2_C0_03_3 2_C0_03_4 2_C0_04 2_C0_05 2_C0_07 2_C0_07_2 2_C0_07_3 2_C0_07_4 2_C1_00
            2_C1_01 2_C1_04 2_C1_05 2_C1_05_2 2_C1_07 2_C1_07_2 2_D0_00 2_D0_01 2_D0_02 2_D0_02_2 2_D0_03 2_D0_03_2
            2_D0_04 2_D0_05 2_D0_07 2_D0_07_2 2_D1_00 2_D1_01 2_D1_02 2_D1_02_2 2_D1_02_3 2_D1_02_4 2_D1_02_5
            2_D1_02_6 2_D1_03 2_D1_03_2 2_D1_03_3 2_D1_03_4 2_D1_03_5 2_D1_03_6 2_D1_04 2_D1_05 2_D1_07 2_D1_07_2
            2_D2_02 2_D2_02_2 2_D2_02_3 2_D2_03 2_D2_03_2 2_D2_03_3 2_D3_00 2_D3_00_2 2_D3_00_3 2_D3_01 2_D3_01_2
            2_D3_01_3 2_D3_02 2_D3_02_2 2_D3_02_3 2_D3_02_4 2_D3_02_5 2_D3_03 2_D3_03_2 2_D3_03_3 2_D3_03_4
            2_D3_03_5 2_D3_03_6 2_D3_03_7 2_D3_03_8 2_D3_04 2_D3_05 2_D3_07 2_D3_07_2 3_F6_00 3_F6_02 3_F6_02_2
            3_F6_03 3_F6_03_2 3_F6_04 3_F6_05 3_F6_05_2 3_F6_05_3 3_F6_05_4 3_F6_05_5 3_F6_06 3_F6_07 3_F6_07_2
            3_F7_00 3_F7_00_2 3_F7_02 3_F7_02_2 3_F7_02_3 3_F7_03 3_F7_03_2 3_F7_04 3_F7_05 3_F7_05_2 3_F7_06
            3_F7_06_2 3_F7_07 3_F7_07_2 4_FE_00 4_FE_01 5_FF_00 5_FF_00_2 5_FF_00_3 5_FF_01 5_FF_01_2 5_FF_01_3
            5_FF_06 6_C6_00 6_C7_00
        """,
    }, "c5fe7cad92e4b44b835f9700322f1769114d9990883e1e3e04e628114401a5fe"),
    "--x87": ({
        "FEX_bugs": """
            FIST16_denormal_IE FSCALE_zero_inf FXTRACT_inf FXTRACT_nan X87ModifySTP_C1 x87DecrementStackBug
            x87IncrementStackBug x87_integer_indefinite
        """,
        "X87": """
            D8_00 D8_01 D8_04 D8_05 D8_06 D8_07 D8_C0 D8_C8 D8_D9 D8_E0 D8_E8 D8_F0 D8_F0_2 D8_F8 D9_00 D9_02 D9_03
            D9_06 D9_06_2 D9_07 D9_C0 D9_C8 D9_E0 D9_E1 D9_E4 D9_E8 D9_E9 D9_EA D9_EB D9_EC D9_ED D9_EE D9_F0 D9_F1
            D9_F3 D9_F4 D9_F5 D9_F5_2 D9_F5_3 D9_F6 D9_F7 D9_F8 D9_FA D9_FB D9_FC D9_FD D9_FD_2 D9_FE D9_FF DA_00
            DA_01 DA_02 DA_04 DA_05 DA_06 DA_07 DA_C0 DA_C8 DA_D0 DA_D8 DA_D9 DA_E9 DB_00 DB_01 DB_02 DB_03 DB_05
            DB_07 DB_07_2 DB_C0 DB_C8 DB_D0 DB_D8 DB_E2 DB_E3 DB_E3_2 DB_E8 DB_F0 DC_00 DC_01 DC_04 DC_05 DC_06
            DC_07 DC_C0 DC_C8 DC_E0 DC_E8 DC_F0 DC_F8 DD_00 DD_01 DD_02 DD_03 DD_04 DD_04_2 DD_07 DD_D0 DD_D0_2
            DD_D8 DD_E9 DE_00 DE_01 DE_02 DE_04 DE_05 DE_06 DE_07 DE_C0 DE_C8 DE_E0 DE_E8 DE_F0 DE_F8 DF_00 DF_01
            DF_02 DF_03 DF_04 DF_05 DF_07 DF_C0 DF_E0 DF_E8 DF_F0 FISTTP_16bit FISTTP_16bit_neg FISTTP_32bit
            FISTTP_32bit_neg FISTTP_64bit FISTTP_64bit_neg FPREM1_Flags FPREM_Flags FScale-Zero FXAM_Push
            FXAM_Push_2 FXAM_Push_Simple FXAM_Push_Simple_2 Rounding invalid_div_zero invalid_fcos_infinity
            invalid_fist_nan invalid_fist_nan_16bit invalid_fist_nan_32bit invalid_fist_nan_64bit
            invalid_fist_overflow invalid_fist_overflow_16bit invalid_fist_overflow_32bit
            invalid_fist_overflow_64bit invalid_fprem_infinity invalid_fptan_infinity invalid_fsin_infinity
            invalid_fsin_neg_infinity invalid_fsincos_infinity invalid_infinity_fsubr_infinity
            invalid_infinity_mul_zero invalid_infinity_ops invalid_infinity_sub_infinity
            invalid_neg_infinity_sub_neg_infinity invalid_reduced_precision invalid_simple_test
            invalid_sqrt_negative precision_test_fabs precision_test_fadd precision_test_fcos precision_test_fdiv
            precision_test_fdivr precision_test_fmul precision_test_fprem precision_test_fprem1
            precision_test_fscale precision_test_fsin precision_test_fsqrt precision_test_fsub precision_test_fsubr
            precision_test_ftan precision_test_fyl2x precision_test_fyl2xp1 precision_test_neg_fabs
            precision_test_neg_fadd precision_test_neg_fcos precision_test_neg_fdiv precision_test_neg_fdivr
            precision_test_neg_fmul precision_test_neg_fprem precision_test_neg_fprem1 precision_test_neg_fscale
            precision_test_neg_fsin precision_test_neg_fsub precision_test_neg_fsubr precision_test_neg_ftan
            precision_test_neg_fyl2x precision_test_neg_fyl2xp1 valid_fist_16bit valid_operation
        """,
    }, "f09c6c9b72a71291bbceef80306a22a3e3f45a79b6a92171b049854f4bc58dc8"),
    "--differences": ({
        "3DNow": "A6 A7 AE B6",
        "Atomics": """
            adc_atomic16 adc_atomic32 adc_atomic64 neg_atomic16 neg_atomic32 neg_atomic64 not_atomic16 not_atomic32
            not_atomic64 sbb_atomic16 sbb_atomic32 sbb_atomic64
        """,
        "FEX_bugs": "InitialPFFlag LongSignedDivide",
        "Primary": """
            Primary_01_Atomic16 Primary_01_Atomic32 Primary_01_Atomic64 Primary_09_Atomic16 Primary_09_Atomic32
            Primary_09_Atomic64 Primary_23_Atomic16 Primary_23_Atomic32 Primary_23_Atomic64 Primary_29_Atomic16
            Primary_29_Atomic32 Primary_29_Atomic64 Primary_31_Atomic16 Primary_31_Atomic32 Primary_31_Atomic64
            Primary_87_Atomic16 Primary_87_Atomic32 Primary_87_Atomic64 Primary_99 Primary_99_2 Primary_A4_REPNE
            Primary_A4_REPNE_Down Primary_A4_REPNE_many Primary_A5_REPNE Primary_A5_REPNE_Down
            Primary_A5_dword_REPNE Primary_A5_dword_REPNE_Down Primary_A5_qword_REPNE Primary_A5_qword_REPNE_Down
            Primary_AA_REPNE Primary_AA_REPNE_down Primary_AB_dword_REPNE Primary_AB_dword_REPNE_down
            Primary_AB_qword_REPNE Primary_AB_qword_REPNE_down Primary_AB_word_REPNE Primary_AB_word_REPNE_down
            Primary_FF_0_Atomic16 Primary_FF_0_Atomic32 Primary_FF_0_Atomic64 Primary_FF_1_Atomic16
            Primary_FF_1_Atomic32 Primary_FF_1_Atomic64
        """,
        "PrimaryGroup": "3_F7_02_3 3_F7_03_2 3_F7_05_2 3_F7_06 3_F7_07",
        "Secondary": """
            09_XX_01 09_XX_01_10 09_XX_01_11 09_XX_01_12 09_XX_01_13 09_XX_01_2 09_XX_01_5 09_XX_01_6 09_XX_01_7
            09_XX_01_8 09_XX_01_9
        """,
        "TwoByte": "B0_3 B0_4 B0_6 B0_7 BC BD C0_Atomic16 C0_Atomic32 C0_Atomic64",
        "VEX": "vldmxcsr",
        "X87": "D9_F2 D9_F9 X87MMXInteraction",
    }, "c05d24d15b40e22804cc5926a4ff87fce9abbd7e6f7dcf56f696d3c265add9f4"),
}
