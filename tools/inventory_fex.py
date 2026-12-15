"""Read FEX 490bb02f source initializers and Black's accepted lane fixtures.

Rows represent declarations, before macro expansion, table copies, grouped opcode
replication, REX instantiation or runtime selection. Only ArchSelect pairs assign
a guest mode. Neither declarations nor accepted fixtures imply working behavior.
"""

from collections import Counter
import os
from pathlib import Path
import re
import runpy
import subprocess
from types import SimpleNamespace


SMOKE = ("--smoke", "--smoke-bugs")
EXCLUSIONS = {
    "FEX_bugs/32bit_syscall.asm": "Invoca int 0x80 con la ABI de Linux de 32 bits.",
    "FEX_bugs/pdep_overlap.asm": "RegData exige dos valores incompatibles para RBX.",
    "Secondary/06_XX_00_2.asm": "Necesita modificar la LDT mediante una llamada de Linux.",
    "Secondary/07_XX_00.asm": "SGDT exige el valor de la tabla virtual de Linux. Black usa una GDT Win64 fija.",
    "TwoByte/0F_02.asm": "Llama al servicio time de Linux por su número de sistema.",
    **{f"Primary/Primary_{case}.asm": "Los selectores solicitados no existen en la GDT de usuario Win64."
       for case in ("8C", "8C_2")},
    **{f"Primary/Primary_{case}.asm": "Usa un salto relativo de 16 bits de AMD. El perfil actual decodifica rel32."
       for case in ("E8", "E9")},
    **{f"PrimaryGroup/5_FF_05_03_o64{suffix}.asm": "La prueba escribe CS en +4 de un puntero m16:64 que toma CS en +8."
       for suffix in ("", "_imm")},
}
CORE = Path("FEXCore/Source/Interface/Core")
TABLE = re.compile(
    r"constexpr\s+(?:inline\s+)?(?P<array>std::array<)?"
    r"(?P<type>DispatchTableEntry|U(?:8|16)U8InfoStruct|X86InstInfo\[2\])"
    r"(?:,\s*(?:\d+|ENTRY_MAX)>)?\s+(?P<name>\w+)(?:\[\])?\s*=?\s*(?(array)\{\{|\{)"
)
INFO = re.compile(
    r'(?:X86InstInfo)?\{\s*"([^"]*)",\s*(TYPE_\w+),\s*(.+?),\s*'
    r'(\d+|sizeof\([^)]+\))(?:,\s*\{\s*\.(?:Indirect|OpDispatch)\s*=\s*(.*?)\s*\})?\s*\}'
)
OP = re.compile(r"(.+?),\s*(\d+),\s*(X86InstInfo\{.*|&.*|nullptr)")
COMMENT = re.compile(r"//[^\n]*|/\*.*?\*/", re.S)

DIAGNOSTICS = frozenset((
    "3DNow/A6.asm", "3DNow/A7.asm", "3DNow/AE.asm", "3DNow/B6.asm",
    "VEX/vldmxcsr.asm", "X87/D9_F2.asm", "X87/D9_F9.asm", "X87/X87MMXInteraction.asm",
))
EXTRA_DIAGNOSTICS = {
    "--isa-diff": {"Secondary/06_XX_00.asm": "mismatch"},
    "--widths-diff": {"modrm_oob/DDD.asm": "unsupported"},
    "--bugs-diff": {"FEX_bugs/PFRCPIT1_MM0_selfmove.asm": "mismatch"},
    "--precision-diff": {"3DNow/86.asm": "unsupported", "3DNow/87.asm": "unsupported",
                         "3DNow/96.asm": "mismatch", "3DNow/97.asm": "mismatch"},
}


def record_extra_differences(rows, selector, output, code):
    expected = EXTRA_DIAGNOSTICS[selector]
    counts = Counter(expected.values())
    summary = (f"total={len(expected)} passed=0 mismatch={counts['mismatch']} "
               f"unsupported={counts['unsupported']} skipped=0 rejected=0 error=0")
    lines = output.splitlines()
    if code != 1 or len(lines) != len(expected) + 1 or lines[-1] != summary:
        raise ValueError(f"unexpected {selector} results: {output[-900:]}")
    remaining = {}
    for line in lines[:-1]:
        match = re.fullmatch(r"(mismatch|unsupported) '([^']+)' (.+)", line)
        if not match or expected.get(match[2]) != match[1]:
            raise ValueError(f"unexpected diagnostic: {line}")
        detail = match[3]
        pattern = r"\w+ expected 0x[0-9a-f]{16}, replay 0x[0-9a-f]{16}" if match[1] == "mismatch" else "0xc000001d"
        if not re.fullmatch(pattern, detail) or match[2] in remaining:
            raise ValueError(f"invalid diagnostic: {line}")
        remaining[match[2]] = (match[1], detail)
    for row in rows:
        name = row["file"].removeprefix("unittests/ASM/")
        if name in remaining:
            if row["lanes"] != "excluded" or "result" in row:
                raise ValueError(f"duplicate diagnostic {name}")
            status, detail = remaining.pop(name)
            row.update(result=status, evidence=f"tools/check-fex-lanes {selector} {detail}")
    if remaining:
        raise ValueError("missing diagnostic inputs")


def record_differences(rows, output, code):
    root = "unittests/ASM/"
    matches = re.findall(r"^mismatch '([^']+)' (.+ expected 0x[0-9a-f]+, replay 0x[0-9a-f]+)$", output, re.M)
    passed = re.findall(r"^passed '([^']+)' ", output, re.M)
    positive = {row["file"] for row in rows if row.get("result") == "passed"}
    if (code != 1 or len(matches) != len(DIAGNOSTICS) or set(dict(matches)) != DIAGNOSTICS
            or len(set(passed)) != 82 or any(root + n not in positive for n in passed)
            or not output.rstrip().endswith("total=90 passed=82 mismatch=8 unsupported=0 skipped=0 rejected=0 error=0")):
        raise ValueError(f"FEX diagnostic set changed, review results before publishing: {output[-900:]}")
    remaining = {root + name: detail for name, detail in matches}
    for row in rows:
        if row["file"] in remaining:
            if row["lanes"] != "excluded":
                raise ValueError("diagnostic also counted as passed")
            row.update(result="mismatch", evidence="tools/check-fex-lanes --differences " + remaining.pop(row["file"]))
    if remaining:
        raise ValueError("missing diagnostic inputs")


def _initializers(text, start, end):
    """Split at the outer braces only, allowing template commas and inline unions."""
    depth = 0
    guard = ""
    for token in re.finditer(r'"[^"]*"|#.*|[{}]|[^{}"\s#,]+', text[start:end]):
        pos = start + token.start()
        value = token.group()
        if value == "{":
            if not depth:
                begin = pos
            depth += 1
        elif value == "}" and depth:
            depth -= 1
            if not depth:
                yield begin, pos, guard
        elif not depth:
            if value.strip() == "#ifndef _WIN32":
                guard = "!_WIN32"
            elif value.strip() == "#endif" and guard:
                guard = ""
            else:
                raise ValueError(f"unexpected initializer token {value!r} at {pos}")
    if depth or guard:
        raise ValueError("unterminated initializer or guard")


def _entries(text, declaration, entry, file):
    end = text.index("}};" if declaration["array"] else "};", declaration.end())
    rows = list(_initializers(text, declaration.end(), end))
    if not rows:
        raise ValueError(f"{file}: empty table {declaration['name']}")
    if entry == "arch":
        keys = re.findall(r"^\s*(ENTRY_(?!MAX)\w+),", text, re.M)
        if len(rows) != len(keys):
            raise ValueError(f"{file}: architecture table and enum differ in size")
        for key, (start, stop, _) in zip(keys, rows):
            pair = list(_initializers(text, start + 1, stop))
            if len(pair) != 2:
                raise ValueError(f"{file}: expected 32/64-bit pair at {key}")
            for mode, (begin, last, guard) in zip(("32", "64"), pair):
                yield begin, key, 1, mode, guard, " ".join(text[begin:last + 1].split())
    else:
        for start, stop, guard in rows:
            match = OP.fullmatch(" ".join(text[start + 1:stop].split()))
            if not match:
                line = text.count("\n", 0, start) + 1
                raise ValueError(f"{file}:{line}: unknown opcode entry")
            opcode, count, payload = match.groups()
            yield start, opcode, int(count), "both", guard, payload


def _tables(file, source):
    text = COMMENT.sub(lambda m: "\n" * m.group().count("\n"), source)
    for declaration in TABLE.finditer(text):
        typ, table = declaration["type"], declaration["name"]
        entry = {"DispatchTableEntry": "dispatch", "X86InstInfo[2]": "arch"}.get(typ, "decode")
        if table in ("BaseTable", "TableGroupOps"):
            namespace = re.findall(r"namespace (AVX\d+)\s*\{", text[:declaration.start()])[-1]
            table = namespace + "::" + table
        for begin, opcode, count, mode, guard, payload in _entries(text, declaration, entry, file):
            line = text.count("\n", 0, begin) + 1
            mnemonic = kind = flags = extra = ""
            handler = payload
            if entry != "dispatch":
                match = INFO.fullmatch(payload)
                if not match:
                    raise ValueError(f"{file}:{line}: unknown instruction metadata")
                mnemonic, kind, flags, extra, handler = match.groups()
            yield dict(family=file.stem.removesuffix("Tables"), table=table, entry=entry,
                       file=file.as_posix(), line=line, opcode=opcode, count=count, mode=mode,
                       mnemonic=mnemonic, kind=kind, flags=flags, handler=handler or "",
                       extra=extra, guard=guard)


def _lanes(root, tool):
    selected = {}
    series = (*tool.vectors.SUITES, *tool.ADAPTERS)
    for folder, option, parser in (
        ("SSELanePreservation", "default", tool.read_case),
        ("VEX", "--permutations", tool.permutation),
        ("VEX", "--arithmetic", tool.arithmetic),
        ("VEX", "--gathers", tool.gather),
        (".", "--mmx", tool.mmx),
        (".", "--shifts", tool.shift),
        *((".", option, tool.series_parser(option)) for option in series if option != "--differences"),
    ):
        suite = root / folder
        if suite.resolve() != suite:
            raise ValueError(f"redirected suite {suite}")
        directory = os.open(suite, os.O_DIRECTORY | os.O_NOFOLLOW)
        try:
            if option in series:
                names = tool.series_sources(directory, option)
            elif option == "--mmx":
                names = tool.mmx_sources(directory)
            elif option == "--shifts":
                names = tool.shift_sources(directory)
            elif option == "--gathers":
                names = tool.gather_sources(directory)
            elif option == "--permutations":
                names = tool.PERMUTATIONS
            elif option == "--arithmetic":
                names = tool.ARITHMETIC
            else:
                names = [n for n in os.listdir(directory) if n.endswith(".asm")]
            if not 1 <= len(names) <= 512:
                raise ValueError(f"unexpected fixture count for {option}")
            for name in sorted(names):
                path = suite / name
                if path in selected:
                    raise ValueError(f"duplicate lane fixture {path}")
                try:
                    if option in ("--mmx", "--shifts"):
                        parser(name, names[name])
                    elif option == "--gathers" or option in series:
                        parser(names[name])
                    else:
                        parser(directory, name)
                except tool.Skip as exc:
                    status, reason = "excluded", f"skipped ({exc})"
                except (OSError, ValueError, RecursionError, OverflowError) as exc:
                    status, reason = "excluded", f"rejected ({type(exc).__name__})"
                else:
                    status, reason = "included", "accepted"
                    if option in SMOKE:
                        status, reason = "completion", "final marker only, no RegData"
                source = Path(parser.__code__.co_filename).name
                evidence = f"tools/{source}:{parser.__code__.co_firstlineno} {parser.__name__} {reason}"
                selected[path] = (status, option, evidence)
        finally:
            os.close(directory)
    return selected


def _asm(fex, selected):
    for folder, mode in (("ASM", "64"), ("32Bit_ASM", "32")):
        root = fex / "unittests" / folder
        if not root.is_dir():
            raise ValueError(f"missing suite {root}")
        for path in sorted(root.rglob("*.asm")):
            family = path.parent.relative_to(root).as_posix()
            reason = "outside unittests/ASM" if mode == "32" else "not selected by any lane suite"
            if mode == "64":
                key = path.relative_to(root).as_posix()
                reason = "tools/check-fex-lanes --differences" if key in DIAGNOSTICS else EXCLUSIONS.get(key, reason)
            lanes, selector, evidence = selected.pop(path, ("excluded", "", reason))
            yield dict(file=path.relative_to(fex).as_posix(), mode=mode, family=family, case=path.stem,
                       lanes=lanes, selector=selector, evidence=evidence)
    if selected:
        raise ValueError(f"missing lane fixture {next(iter(selected))}")


def collect(fex: Path) -> dict[str, list[dict]]:
    fex = fex.resolve()
    tables = []
    for folder, pattern in (("X86Tables", "*Tables.cpp"), ("OpcodeDispatcher", "*Tables.h")):
        for path in sorted((fex / CORE / folder).glob(pattern)):
            rows = list(_tables(path.relative_to(fex), path.read_text(encoding="utf-8")))
            if not rows:
                raise ValueError(f"no tables in {path}")
            tables.extend(rows)
    counts = Counter(row["entry"] for row in tables)
    if counts != {"decode": 1907, "arch": 92, "dispatch": 1689}:
        raise ValueError(f"unexpected table sizes for FEX 490bb02f: {counts}")
    # Only load the local Black reader. No FEX code, assembler or probes run.
    tool = SimpleNamespace(**runpy.run_path(str(Path(__file__).with_name("check-fex-lanes"))))
    selected = _lanes(fex / "unittests/ASM", tool)
    return {"fex_tables": tables, "fex_asm": list(_asm(fex, selected))}


STATUSES = ("emitted", "vm", "conditional", "partial", "rejected", "unsampled")
ALIASES = {
    "FWAIT": "wait",
    "XLAT": "xlatb",
    **{f"PREFETCH {hint}": f"prefetch{hint.lower()}" for hint in ("NTA", "T0", "T1", "T2")},
    **{f"VCMPcc{size}": f"vcmp{size.lower()}" for size in ("PS", "PD", "SS", "SD")},
    **{prefix + cc: prefix.lower() + alias
       for prefix in ("J", "CMOV", "SET")
       for cc, alias in (("NB", "ae"), ("NBE", "a"), ("NL", "ge"), ("NLE", "g"), ("Z", "e"), ("NZ", "ne"))},
}
VARIABLE_SIZE = frozenset("""
    CMPS LODS MOVS OUTS SCAS STOS INSW CDQE CQO IRET JrCXZ PUSHF POPF
    VPMASKMOV VPSLLV VPSRLV VPEXTRD INCSSPQ
""".split())


def _match(name, mode, forms):
    if mode == "32":
        return "mode32", "", "only 32-bit architecture rows"
    if name in ("ALTINST", "CALLBACKRET"):
        return "reserved", "", "FEX internal opcode"
    if name in ("MOVSD", "CMPSD"):
        return "generic", "", "iced mnemonic combines string and scalar SIMD forms"
    if name in VARIABLE_SIZE or re.fullmatch(r"VFN?M\w+(132|213|231)(_S)?", name):
        return "generic", "", "operand or address size selects different mnemonics"
    if any(c in name for c in "*/{(") or name in ("PREFETCH Ex", "PREFETCH Mod", "PREFETCH Res"):
        return "generic", "", "compound or group label"
    target = ALIASES.get(name, name.lower())
    if target not in forms:
        return "unmapped", "", "no reviewed name match in x64 forms"
    if name in ALIASES:
        return "alias", target, "reviewed spelling or condition-code alias"
    return "exact", target, "case-insensitive name only"


def crosswalk(tables: list[dict], cpu: list[dict]) -> list[dict]:
    """Count x64 Code rows by name across all encodings, never samples or FEX support."""
    forms = {}
    for form in cpu:
        if form["status"] not in STATUSES:
            raise ValueError(f"unknown CPU status {form['status']}")
        forms.setdefault(form["mnemonic"].lower(), []).append(form)
    names = {}
    for row in tables:
        if row["kind"] in ("TYPE_INST", "TYPE_X87") and row["mnemonic"]:
            names.setdefault(row["mnemonic"], []).append(row)
    results = []
    for name, sources in sorted(names.items()):
        modes = {str(row["mode"]) for row in sources}
        mode = next(iter(modes)) if len(modes) == 1 else "both"
        match, target, reason = _match(name, mode, forms)
        linked = forms[target] if target else []
        statuses = Counter(form["status"] for form in linked)
        encodings = Counter(form["encoding"] for form in linked)
        evidence = sorted({(row["file"], int(row["line"])) for row in sources})
        results.append(dict(mnemonic=name, match=match, cpu_mnemonic=target, fex_rows=len(sources),
                            mode=mode, forms=len(linked), **{status: statuses[status] for status in STATUSES},
                            encodings=",".join(f"{key}={n}" for key, n in sorted(encodings.items())),
                            evidence=",".join(f"{file}:{line}" for file, line in evidence), reason=reason))
    return results


BLACK_FEX = "490bb02f6e6b7b50f17049e5bb254bd5a6a2b779"
PROTON_FEX = "89de358992ff7d14a789010f320d067866d9697d"
VEX_FILE = CORE / "X86Tables/VEXTables.cpp"


def _blobs(fex, revision):
    paths = [CORE / "X86Tables", CORE / "OpcodeDispatcher", "unittests/ASM", "unittests/32Bit_ASM"]
    tree = subprocess.check_output(["git", "-C", fex, "ls-tree", "-r", "-z", revision, "--", *paths], text=True)
    result = {}
    for record in tree.rstrip("\0").split("\0"):
        metadata, file = record.split("\t", 1)
        _, kind, blob = metadata.split()
        if kind == "blob" and (file.startswith("FEXCore/") or file.endswith(".asm")):
            result[Path(file)] = blob
    if VEX_FILE not in result:
        raise ValueError(f"missing VEX source at {revision}")
    return result


def _vex_delta(before, after):
    def index(rows):
        entries = {(row["table"], row["opcode"]): row for row in rows}
        if len(entries) != len(rows):
            raise ValueError("duplicate VEX table opcode")
        return entries

    old, new = index(before), index(after)
    for table, opcode in sorted(old.keys() | new.keys()):
        a, b = old.get((table, opcode), {}), new.get((table, opcode), {})
        if a and b and dict(a, line=0) == dict(b, line=0):
            continue
        row = b or a
        decode_table = "VEXGroupTable" if table.endswith("TableGroupOps") else "VEXTable"
        decode = (new if b else old).get((decode_table, opcode), {})
        yield dict(entry=row["entry"], change="added" if not a else "removed" if not b else "modified",
                   file=row["file"], table=table, opcode=opcode, mnemonic=row["mnemonic"] or decode.get("mnemonic", ""),
                   old_line=a.get("line", ""), new_line=b.get("line", ""),
                   old_handler=a.get("handler", ""), new_handler=b.get("handler", ""))


def _vex_blob(fex, blob):
    source = subprocess.check_output(["git", "-C", fex, "show", "--no-textconv", blob], text=True)
    return list(_tables(VEX_FILE, source))


def collect_delta(fex: Path) -> list[dict]:
    """Compare Black's corpus to Proton's pin in the two table and two ASM directories."""
    old, new = _blobs(fex, BLACK_FEX), _blobs(fex, PROTON_FEX)
    result = []
    for path in sorted(old.keys() | new.keys()):
        a, b = old.get(path, ""), new.get(path, "")
        if a == b:
            continue
        if path == VEX_FILE:
            changes = _vex_delta(_vex_blob(fex, a), _vex_blob(fex, b))
            result.extend(dict(row, old_blob=a, new_blob=b) for row in changes)
        else:
            result.append(dict(entry="asm" if path.suffix == ".asm" else "implementation",
                               change="added" if not a else "removed" if not b else "modified",
                               file=path.as_posix(), table="", opcode="", mnemonic="", old_line="", new_line="",
                               old_handler="", new_handler="", old_blob=a, new_blob=b))
    return result
