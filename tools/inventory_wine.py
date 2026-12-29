"""Index pinned Wine specs and cross-reference guest observations and source literals."""
from collections import Counter, defaultdict
import hashlib
from pathlib import Path
import re
import tarfile

REV = "23ea0b02ace10ef0fe19e34d3ade6c421dce4ff8"
SHA256 = "d92a845808d7bece939624884980d22572be2d37858b00d31bd16457636a9aa7"
URL = f"https://codeload.github.com/The412Banner/proton-wine/tar.gz/{REV}"
PATH_TESTS = ("dlls/kernelbase/tests/path.c", "dlls/kernel32/tests/environ.c")
ROOT = Path(__file__).resolve().parents[1]
KINDS = {"stdcall", "cdecl", "thiscall", "varargs", "extern", "stub", "variable", "equate", "pascal"}
STATUS = ("observed", "expected_stop", "qualified", "name_only", "unmatched")
PAIR = re.compile(r'\(\s*((?:"[-\w.]+\.dll"\s*\|\s*)*"[-\w.]+\.dll")\s*,\s*'
                  r'((?:"[^"\n]+"\s*\|\s*)*"[^"\n]+")\s*,?\s*\)')
LITERAL = re.compile(r'"([^"\n\\]{1,512})"')
TEST = re.compile(r'^\s*#\[(?:cfg\(test\)|test)\]\s*$')
MODULE = re.compile(r'^MODULE\s*=\s*(\S+)', re.M)


def sources(archive):
    with archive.open("rb") as raw:
        digest = hashlib.sha256()
        for chunk in iter(lambda: raw.read(1 << 20), b""):
            digest.update(chunk)
        if digest.hexdigest() != SHA256:
            raise ValueError(f"unexpected Wine archive, expected {REV} / {SHA256}")
        raw.seek(0)
        files = {}
        with tarfile.open(fileobj=raw, mode="r|gz") as tar:
            for member in tar:
                name = member.name.partition("/")[2]
                if not member.isfile() or not (
                    name == "server/protocol.def" or name in PATH_TESTS or
                    name.startswith("dlls/") and name.endswith((".spec", "/Makefile.in")) or
                    name.startswith(("include/", "dlls/")) and name.endswith(".idl")
                ):
                    continue
                if name in files or member.size > 4 << 20:
                    raise ValueError(f"unexpected member {name}")
                files[name] = tar.extractfile(member).read().decode("utf-8", "replace")
    return files


def production(text):
    # Preserve line numbers. Test modules generally follow production code, but not always.
    skipping = False
    indent = ""
    for line in text.splitlines():
        if not skipping and TEST.match(line):
            indent = line[:len(line) - len(line.lstrip())]
            skipping = True
        if skipping:
            if line == indent + "}" or (line.startswith(indent + "mod ") and line.endswith(";")):
                skipping = False
            yield ""
        else:
            yield line.split("//", 1)[0]


def references(root):
    pairs, names = {}, {}
    for path in sorted((root / "src").rglob("*.rs")):
        if "tests" in path.parts or path.stem.endswith(("tests", "_test")) or "coverage" in path.parts:
            continue
        file = path.relative_to(root).as_posix()
        lines = list(production(path.read_text()))
        nested = []
        for n, line in enumerate(lines, 1):
            header = re.fullmatch(r'(\s*)\(([^()]+), (\w+)\) => match \3 \{', line)
            if header:
                nested = [m for m in LITERAL.findall(header[2]) if m.endswith(".dll")]
                margin = header[1]
            elif nested and line == margin + "},":
                nested = []
            elif nested and re.match(re.escape(margin) + r'    (?:\| )?"', line):
                for token in LITERAL.findall(re.split(r"\s+(?:if|=>)\s+", line, maxsplit=1)[0]):
                    for dll in nested:
                        pairs.setdefault((dll, token), f"{file}:{n}")
            for token in LITERAL.findall(line):
                mod, sep, op = token.partition("!")
                if sep and mod.endswith(".dll") and op:
                    pairs.setdefault((mod, op), f"{file}:{n}")
                elif not sep:
                    names.setdefault(token, f"{file}:{n}")
        body = "\n".join(lines)
        for match in PAIR.finditer(body):
            location = f"{file}:{body.count(chr(10), 0, match.start()) + 1}"
            for mod in LITERAL.findall(match[1]):
                for op in LITERAL.findall(match[2]):
                    pairs.setdefault((mod, op), location)
    return pairs, names


def x64(flags):
    if "-i386" in flags:
        return False
    for flag in flags:
        if flag.startswith("-arch="):
            arches = flag.split("=", 1)[1].split(",")
            if set(arches).intersection(("!x86_64", "!win64")):
                return False
            positive = [v for v in arches if not v.startswith("!")]
            if positive and not set(positive).intersection(("x86_64", "win64")):
                return False
    return True


def declaration(line):
    tokens = line.split()
    if len(tokens) < 3 or tokens[1] not in KINDS or not re.fullmatch(r"\d+|@", tokens[0]):
        raise ValueError("unknown .spec syntax: " + line[:80])
    ordinal, kind = tokens[:2]
    flags = []
    rest = tokens[2:]
    while rest and rest[0].startswith("-"):
        flags.append(rest.pop(0))
    if not rest:
        raise ValueError("missing export")
    symbol = rest[0].split("(", 1)[0]
    target = " ".join(rest).partition(")")[2].strip() if "(" in line else " ".join(rest[1:])
    forward = target if re.fullmatch(r"[-\w]+\.\S+", target) else ""
    return ("" if ordinal == "@" else ordinal), kind, flags, symbol, forward


def scope_for(module, make, flags, kind, fixture):
    if fixture:
        return "fixture"
    if module.endswith((".dll16", ".drv16", ".exe16", ".vxd")) or "-m16" in make:
        return "legacy"
    if not x64(flags) or re.search(r"^EXTRADLLFLAGS\s*=.*-m32\b", make, re.M):
        return "other_arch"
    if module.endswith(".sys") or module in ("ntoskrnl.exe", "hal.dll") or (
        module.endswith(".drv") and module != "winspool.drv"
    ):
        return "driver"
    if kind == "stub":
        return "wine_stub"
    return "x64"


def compare_contract(row):
    if row["ntstatus"] != "0x0":
        return "query_error"
    if not row["host"]:
        return "wine_no_host"
    if row["present"] != "1":
        return "not_reported"
    if row["black_host"] == row["contract"]:
        return "direct"
    return "same_host" if row["host"] == row["black_host"] else "other_host"


def collect(files, calls, root=ROOT):
    pairs, names = references(root)
    hits = {(r["module"], r["symbol"], r["outcome"]): r["probes"] for r in calls}
    exports, contracts, modules, servers, interfaces = [], [], {}, [], []
    totals, stats = defaultdict(Counter), defaultdict(Counter)
    for path, text in sorted(files.items()):
        if re.fullmatch(r"dlls/[^/]+/Makefile.in", path):
            match = MODULE.search(text)
            module = match[1].lower() if match else path.split("/")[1]
            modules[module] = (path, "module" if match else "directory")
        elif path == "server/protocol.def":
            for n, line in enumerate(text.splitlines(), 1):
                m = re.match(r"@REQ\((\w+)\)", line)
                if m:
                    servers.append(dict(request=m[1], status="internal_protocol", source=f"{path}:{n}"))
        elif path.endswith(".idl") and "/tests/" not in path:
            body = re.sub(r"/\*.*?\*/|//[^\n]*", lambda m: "\n" * m[0].count("\n"), text, flags=re.S)
            for m in re.finditer(r"(?m)^\s*(interface|dispinterface|coclass)\s+(\w+)\s*(?::\s*(\w+)\s*)?\{", body):
                line = body.count("\n", 0, m.start(1)) + 1
                interfaces.append(dict(name=m[2], kind=m[1], parent=m[3] or "",
                                       status="declaration_only", source=f"{path}:{line}"))
    for path in sorted(k for k in files if k.endswith(".spec")):
        makefile = path.rsplit("/", 1)[0] + "/Makefile.in"
        make = files[makefile]
        fixture = "/tests/" in path
        match = MODULE.search(make)
        if not fixture and not match:
            raise ValueError("missing module: " + path)
        module = path.split("/")[-1][:-5] + ".dll" if fixture else match[1].lower()
        for n, raw in enumerate(files[path].splitlines(), 1):
            line = raw.partition("#")[0].strip()
            if not line or line.startswith(";"):
                continue
            location = f"{path}:{n}"
            if line.startswith("apiset "):
                m = re.fullmatch(r"apiset\s+(\S+)\s*=\s*(\S*)", line)
                if not m:
                    raise ValueError(location)
                dll = m[1] + ".dll"
                contracts.append(dict(contract=dll, host=m[2], evidence=names.get(dll, ""),
                                      source=location))
                continue
            ordinal, kind, flags, symbol, forward = declaration(line)
            key = "#" + ordinal if "-noname" in flags or symbol == "@" else symbol
            scope = scope_for(module, make, flags, kind, fixture)
            candidates = [key]
            if ordinal and not key.startswith("#"):
                candidates.append("#" + ordinal)
            probes, status, evidence = "", "unmatched", ""
            if scope in ("x64", "wine_stub"):
                for candidate in candidates:
                    for outcome, label in (("positive", "observed"), ("negative", "expected_stop")):
                        hit = hits.get((module, candidate, outcome))
                        if hit and (not probes or label == "observed"):
                            probes, status = hit, label
                    if (module, candidate) in pairs:
                        evidence = pairs[module, candidate]
                if not probes:
                    if evidence:
                        status = "qualified"
                    elif symbol in names and symbol != "@":
                        status = "name_only"
                evidence = evidence or (names.get(symbol, "") if symbol != "@" else "")
            else:
                status = "separate"
            exports.append(dict(module=module, symbol=symbol, ordinal=ordinal, kind=kind,
                                scope=scope, status=status, forward=forward, flags=" ".join(flags),
                                evidence=evidence, probes=probes, source=location))
            if not fixture:
                totals[module][scope] += 1
                if scope == "x64":
                    stats[module][status] += 1
    summaries = []
    for mod, (path, kind) in modules.items():
        s, t = stats[mod], totals[mod]
        summaries.append(dict(module=mod, x64=t["x64"], **{key: s[key] for key in STATUS},
                              wine_stub=t["wine_stub"], other_arch=t["other_arch"], driver=t["driver"],
                              legacy=t["legacy"], kind=kind, source=path))
    summaries.sort(key=lambda row: (-row["unmatched"], row["module"]))
    if sum(sum(counts.values()) for counts in totals.values()) != sum(e["scope"] != "fixture" for e in exports):
        raise ValueError("inconsistent module totals")
    if totals.keys() - modules.keys():
        raise ValueError("missing Wine module makefile")
    return dict(wine_modules=summaries, wine_exports=exports, wine_apisets=contracts,
                wine_server=servers, wine_idl=interfaces)
