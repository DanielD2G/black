"""FEX test sources outside fex_asm, without running or building cases."""

import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import subprocess


REV = "490bb02f6e6b7b50f17049e5bb254bd5a6a2b779"
EXTERNAL = {
    "POSIX": "External/fex-posixtest-bins",
    "gvisor-tests": "External/fex-gvisor-tests-bins",
    "gcc-target-tests-32": "External/fex-gcc-target-tests-bins/32",
    "gcc-target-tests-64": "External/fex-gcc-target-tests-bins/64",
}


def _counts(data, oid, source):
    # A partial clone may download objects when git show reads them.
    if hashlib.sha1(f"blob {len(data)}\0".encode() + data).hexdigest() != oid:
        raise ValueError(f"{source} does not match object {oid}")
    document = json.loads(data)
    features = document.get("Features", {})
    instructions = document["Instructions"]
    skipped = sum(case.get("Skip", "").upper() == "YES" for case in instructions.values())
    return dict(mode=str(features.get("Bitness", 64)), cases=str(len(instructions)),
                skipped=str(skipped), enabled=",".join(features.get("EnabledHostFeatures", [])),
                disabled=",".join(features.get("DisabledHostFeatures", [])),
                env=",".join(f"{k}={v}" for k, v in sorted(features.get("Env", {}).items())))


def _classification(family, file, mode):
    if family in EXTERNAL and file.name == "CMakeLists.txt":
        return "external", "binaries", f"Requires {EXTERNAL[family]}. External cases not counted."
    if family == "ThunkFunctionalTests":
        return "platform", "Linux", "Requires glxinfo and vulkaninfo with and without FEX thunks."
    if file.name == "CMakeLists.txt":
        return "infrastructure", "build", "Defines targets or selects FEX tests."
    if file.suffix in (".md", ".asm"):
        return "reference", "documentation", "Example or guide to the test format."
    if file.suffix in (".mac", ".h") or family == "Utilities":
        return "infrastructure", "support", "Macros, headers or helper tools."
    if not file.suffix or file.name.startswith("Disabled_Tests"):
        return "reference", "configuration", "FEX test selection, known failures or expected results."
    if family == "InstructionCountCI":
        if mode == "32":
            return "separate", "32-bit x86", "Keep the 32-bit guest mode separate from the x64 analysis."
        return "adapt", "ARM64", "Measure Black's emission with equivalent host features. FEX counts are references."
    if family == "FEXCore/Emitter":
        return "adapt", "ARM64", "Check the encodings of Black's emitter with its own tests."
    if family == "FEXMingwTests":
        return "evaluate", "Windows", "Evaluate the x64 variant and adapt the exception tests to Black."
    if family == "FEXLinuxTests":
        if mode == "32":
            return "separate", "32-bit x86 Linux", "Test specific to the 32-bit Linux guest."
        if file.parent.name in ("cpu", "signal", "smc"):
            return "evaluate", "Linux", "Separate the CPU, fault or self-modifying code requirements from the Linux interface."
        return "platform", "Linux", "Depends on interfaces of the Linux guest."
    if family == "ThunkLibs":
        return "platform", "ABI", "Tests of the FEX thunk generator."
    if family in ("FEXCore/APITests", "APITests"):
        return "evaluate", "internal API", "Check whether Black has an equivalent contract."
    raise ValueError(f"Unclassified source: {file}")


def collect(path: Path) -> list[dict[str, str]]:
    tree = subprocess.check_output(
        ["git", "-C", path, "ls-tree", "-rz", REV, "--", "FEXCore/unittests", "unittests"],
        env={**os.environ, "GIT_NO_LAZY_FETCH": "1"},
    )
    rows = []
    for entry in tree.decode().rstrip("\0").split("\0"):
        metadata, source = entry.split("\t", 1)
        oid = metadata.split()[2]
        file = PurePosixPath(source)
        parts = file.parts
        if parts[0] == "FEXCore":
            family = "FEXCore/" + parts[2] if len(parts) > 3 else "FEXCore"
        else:
            family = parts[1] if len(parts) > 2 else "unittests"
        if family in ("ASM", "32Bit_ASM") and file.suffix == ".asm":
            continue
        fields = dict(mode="", cases="", skipped="", enabled="", disabled="", env="")
        if family == "InstructionCountCI" and file.suffix == ".json":
            fields = _counts((Path(path) / source).read_bytes(), oid, source)
        elif family in ("FEXLinuxTests", "FEXMingwTests") and file.suffix in (".cpp", ".c"):
            fields["mode"] = {".32": "32", ".64": "64"}.get(file.with_suffix("").suffix, "32/64")
        status, scope, detail = _classification(family, file, fields["mode"])
        rows.append(dict(family=family, status=status, scope=scope, **fields, source=source, detail=detail))
    return rows
