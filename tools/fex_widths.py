"""FEX 490bb02f (MIT) ModRM page-edge fixtures for x64 PE probes.

grouped_sources and HELPERS pin the inputs before expansion. The same 4 KiB
hole separates the two writable guest pages. Check full-program completion,
not arithmetic values or narrower-than-declared memory accesses.
"""

import hashlib
import json
import re

if "vectors" not in globals():
    import fex_vectors as vectors


require = vectors.require
SUITE = ({"modrm_oob": """
    H0F38 H0F3A Primary PrimaryGroup Secondary SecondaryGroup SecondaryModRM
    SecondaryOpSize SecondaryREP SecondaryREPNE VEX VEXGroup X87 X87_Reduced
"""}, "d0af857dc44f3efdd922c857422c27e6e40f83658f389765cf121a4608c47d27")
DIAGNOSTICS = ({"modrm_oob": "DDD"}, "442efaf01fba7844374c67fdd79fce684c786f0b693c38019b39a01e5a3ddff5")
DDD_SHA256 = "175c96a2d193f9886b449fa7305773aaa5eb477d9fc0eb515c62f3dd83436b93"
HELPERS = {"modrm_oob_macros.mac": "17b13941d7ee61008f6375ea9176c714a374409eb3671f6bfc697018a30cb83d"}
MACROS = {"r_avx", "r_avx_2_reg", "r_avx_fma", "r2_avx", "w_avx", "rw_avx", "x87_f48_op", "x87_i24_op"}
FORMS = {
    "r2": "{m}", "w2": "{m}", "r3": "{0}, {m}", "w3": "{m}, {0}", "w3_size": "{0} {m}",
    "r4": "{0}, {m}, {1}", "w4": "{m}, {0}, {1}", "r4_size": "{1}, {0} {m}",
    "w4_size": "{0} {m}, {1}", "r4_fma": "{0}, {1}, {m}", "r5_size": "{1}, {0} {m}, {2}",
    "w5_size": "{0} {m}, {1}, {2}", "r5_fma_sized": "{1}, {2}, {0} {m}",
}
SIZES = {"byte": "BYTE", "word": "WORD", "dword": "DWORD", "qword": "QWORD",
         "tword": "TBYTE", "oword": "XMMWORD", "yword": "YMMWORD"}
OTHER = frozenset("""
    andn blsi blsmsk blsr cmovb cmovnb cvtpd2pi cvtpi2pd cvtpi2ps cvtps2pi cvttpd2pi cvttps2pi
    ficom fnstenv fxrstor fxsave mulx pdep pext pfrcp pfrcpv pfrsqrt pfrsqrtv pshufw rcpps rcpss
    rsqrtps rsqrtss setb setnb shld shrd smsw vperm2f128 vperm2i128 vpermd vpermilpd vpermilps
    vpermpd vpermps vpermq vrcpps vrcpss vrsqrtps vrsqrtss
""".split())
OPS = vectors.OPS | vectors.SIMD | {"v" + x for x in vectors.SIMD} | OTHER
ARGS = frozenset("rax eax ax al rbx ebx cl xmm0 xmm1 ymm0 ymm1 ymm2 mm0 0 1 2 3 4 5 6 7 0x1004".split())

# NASM accepts an implicit first source equal to the destination.
REUSE_DEST = frozenset("""
    vaddpd vaddps vaddsd vaddss vaddsubpd vaddsubps vaesdec vaesdeclast vaesenc vaesenclast vandnpd
    vandnps vandpd vandps vblendpd vblendps vblendvpd vblendvps vcmppd vcmpps vcmpsd vcmpss vcvtsd2ss
    vcvtsi2sd vcvtsi2ss vcvtss2sd vdivpd vdivps vdivsd vdivss vdppd vdpps vhaddpd vhaddps vhsubpd vhsubps
    vinsertf128 vinserti128 vinsertps vmaxpd vmaxps vmaxsd vmaxss vminpd vminps vminsd vminss vmovhpd
    vmovhps vmovlpd vmovlps vmpsadbw vmulpd vmulps vmulsd vmulss vorpd vorps vpackssdw vpacksswb
    vpackusdw vpackuswb vpaddb vpaddd vpaddq vpaddsb vpaddsw vpaddusb vpaddw vpalignr vpand vpandn vpavgb
    vpavgw vpblendd vpblendvb vpblendw vpclmulqdq vpcmpeqb vpcmpeqd vpcmpeqq vpcmpeqw vpcmpgtb vpcmpgtd
    vpcmpgtq vpcmpgtw vperm2f128 vperm2i128 vpermd vpermps vphaddd vphaddsw vphaddw vphsubd vphsubsw
    vphsubw vpinsrb vpinsrd vpinsrq vpinsrw vpmaddubsw vpmaddwd vpmaxsb vpmaxsd vpmaxsw vpmaxub vpmaxud
    vpmaxuw vpminsb vpminsd vpminsw vpminud vpminuw vpmuldq vpmulhrsw vpmulhuw vpmulhw vpmulld vpmullw
    vpmuludq vpor vpsadbw vpshufb vpsignb vpsignd vpsignw vpslld vpsllq vpsllvd vpsllvq vpsllw vpsrad
    vpsravd vpsraw vpsrld vpsrlq vpsrlvd vpsrlvq vpsrlw vpsubb vpsubd vpsubq vpsubsb vpsubsw vpsubusb
    vpsubusw vpsubw vpunpckhbw vpunpckhdq vpunpckhqdq vpunpckhwd vpunpcklbw vpunpckldq vpunpcklqdq
    vpunpcklwd vpxor vrcpss vroundsd vroundss vrsqrtss vshufpd vshufps vsqrtsd vsqrtss vsubpd vsubps
    vsubsd vsubss vunpckhpd vunpckhps vunpcklpd vunpcklps vxorpd vxorps
""".split())


def mapping():
    # Windows reserves at 64 KiB granularity, then commits individual 4 KiB pages.
    saved = ["rax", "rcx", "rdx", "r8", "r9", "r10", "r11"]
    code = ["pushfq", *("push " + r for r in saved), "sub rsp, 40"]
    for address, length, flags in [(0x100000000, 12288, 0x2000),
                                   (0x100000000, 4096, 0x1000),
                                   (0x100002000, 4096, 0x1000)]:
        code.extend((f"movabs rcx, {address:#x}", f"mov edx, {length}", f"mov r8d, {flags}", "mov r9d, 4",
                     "call QWORD PTR [rip+__imp_VirtualAlloc]", f"movabs rcx, {address:#x}",
                     "cmp rax, rcx", "jne mapping_failed"))
    code.extend(("jmp mapping_ready", "mapping_failed:", "mov rsp, [rip+saved_rsp]", "mov eax, -1", "ret",
                 "mapping_ready:", "add rsp, 40", *("pop " + r for r in reversed(saved)), "popfq"))
    return code


def expand(raw):
    require(0 < len(raw) <= 16384, "invalid width fixture length")
    head, sep, body = raw.decode("ascii").strip().partition("%endif")
    require(sep and head.startswith("%ifdef CONFIG\n"), "missing CONFIG")
    cfg = json.loads(head.removeprefix("%ifdef CONFIG\n"), object_pairs_hook=vectors.unique)
    require(isinstance(cfg, dict) and set(cfg) <= {"RegData", "MemoryRegions", "HostFeatures", "Env"}
            and cfg.get("RegData") == {"RAX": "1"}
            and cfg.get("MemoryRegions") == {"0x100000000": "4096", "0x100002000": "4096"}
            and cfg.get("HostFeatures", []) in ([], ["SSE4A"], ["CLZERO"])
            and cfg.get("Env", {}) in ({}, {"FEX_X87REDUCEDPRECISION": "1"}), "unknown memory layout")
    lines = [" ".join(s.lower().split()) for line in body.splitlines() if (s := line.partition(";")[0].strip())]
    require(lines[:4] == ["mov r15, 0x100001000", "mov r14, 0x100002000", "mov rax, 0",
                          '%include "modrm_oob_macros.mac"'] and lines[-2:] == ["mov rax, 1", "hlt"],
            "invalid page-edge fixture")
    expanded = vectors.expand(lines[4:-2], allowed=MACROS)
    if any("pfrcpv" in line or "pfrsqrtv" in line for line in expanded):
        require(hashlib.sha256(raw).hexdigest() == DDD_SHA256, "unverified Geode opcode")
    return expanded, vectors.results({"RegData": cfg["RegData"]})


def instruction(op, operands):
    if op in ("pfrcpv", "pfrsqrtv"):
        # GNU as lacks the two Geode mnemonics. Only encode the pinned MM0 forms.
        require(operands in ("mm0, [r15 - 8]", "mm0, [r14]"), "invalid Geode address")
        modrm = "0x47,0xf8" if "r15" in operands else "0x06"
        suffix = "0x86" if op == "pfrcpv" else "0x87"
        return f".byte 0x41,0x0f,0x0f,{modrm},{suffix}"
    dest = operands.partition(",")[0]
    if dest in ("xmm0", "ymm0") and (op in REUSE_DEST or (
            op in ("vpermilps", "vpermilpd") and operands.count(",") == 1)):
        operands = dest + ", " + operands
    return op + " " + operands


def pair(line):
    form, _, rest = line.partition(" ")
    if form not in FORMS and form != "rw3":
        if line in ("fldz", "ffreep st0", "mov rax, 0", "mov cl, 1", "clzero rax",
                    "lea rax, [r15 - 64]", "lea rax, [r14]"):
            return [line.replace("st0", "st(0)")]
        require(re.fullmatch(r"(?:mov[zs]x rax, (?:byte|word)|cvtsi2s[sd] xmm0, [dq]word|"
                             r"(?:bextr|bzhi|shlx|shrx|sarx) [re]ax, [dq]word) \[(?:r15 - [1248]|r14)\]"
                             r"(?:, [re]bx)?", line), "unexpected direct operation")
        return [re.sub(r"(byte|[dq]?word) ", r"\1 PTR ", line)]
    fields = [x.strip() for x in rest.split(",")]
    require(len(fields) == (3 if form == "rw3" else int(form[1])), "invalid macro arity")
    op, width, *args = fields
    require(width in {"1", "2", "4", "8", "10", "14", "16", "28", "32", "94", "108", "512"}
            and all(a in ARGS or a in SIZES for a in args), "unknown macro argument")
    name = op.removeprefix("lock ").removeprefix("o16 ")
    require(name in OPS or re.fullmatch(r"vf(?:n?m(?:add|sub)|maddsub|msubadd)(?:132|213|231)[ps][sd]", name),
            "unsupported width operation")
    require(("_size" in form) == (bool(args) and args[0] in SIZES), "missing operand size")
    args = [SIZES[a] + " PTR" if a in SIZES else a for a in args]
    return [instruction(op.replace("o16 ", "data16 "), FORMS[f].format(*args, m=m))
            for f in (("r3", "w3") if form == "rw3" else (form,))
            for m in (f"[r15 - {width}]", "[r14]")]


def fixture(raw):
    lines, output = expand(raw)
    code = mapping() + ["movabs r15, 0x100001000", "movabs r14, 0x100002000", "mov rax, 0"]
    for line in lines:
        code.extend(pair(line))
    code.append("mov rax, 1")
    return code, [], output
