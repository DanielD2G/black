"""Fuentes de pruebas de FEX fuera de fex_asm, sin ejecutar ni compilar casos."""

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
    # Un clon parcial puede descargar objetos al leerlos con git show.
    if hashlib.sha1(f"blob {len(data)}\0".encode() + data).hexdigest() != oid:
        raise ValueError(f"{source} no coincide con el objeto {oid}")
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
        return "externa", "binarios", f"Requiere {EXTERNAL[family]}. Casos externos sin contar."
    if family == "ThunkFunctionalTests":
        return "plataforma", "Linux", "Requiere glxinfo y vulkaninfo con y sin puentes de FEX."
    if file.name == "CMakeLists.txt":
        return "infraestructura", "compilación", "Define objetivos o selecciona pruebas de FEX."
    if file.suffix in (".md", ".asm"):
        return "referencia", "documentación", "Ejemplo o guía del formato de pruebas."
    if file.suffix in (".mac", ".h") or family == "Utilities":
        return "infraestructura", "soporte", "Macros, cabeceras o herramientas de apoyo."
    if not file.suffix or file.name.startswith("Disabled_Tests"):
        return "referencia", "configuración", "Selección, fallos conocidos o resultados esperados de FEX."
    if family == "InstructionCountCI":
        if mode == "32":
            return "separada", "x86 de 32 bits", "Separar el modo invitado de 32 bits del análisis x64."
        return "adaptar", "ARM64", "Medir la emisión de Black con funciones del host equivalentes. Los recuentos de FEX son referencias."
    if family == "FEXCore/Emitter":
        return "adaptar", "ARM64", "Contrastar las codificaciones del emisor de Black con pruebas propias."
    if family == "FEXMingwTests":
        return "evaluar", "Windows", "Evaluar la variante x64 y adaptar las pruebas de excepciones a Black."
    if family == "FEXLinuxTests":
        if mode == "32":
            return "separada", "Linux x86 de 32 bits", "Prueba específica del invitado Linux de 32 bits."
        if file.parent.name in ("cpu", "signal", "smc"):
            return "evaluar", "Linux", "Aislar los requisitos de CPU, fallos o código automodificable de la interfaz Linux."
        return "plataforma", "Linux", "Depende de interfaces del invitado Linux."
    if family == "ThunkLibs":
        return "plataforma", "ABI", "Pruebas del generador de puentes de FEX."
    if family in ("FEXCore/APITests", "APITests"):
        return "evaluar", "API interna", "Revisar si existe un contrato equivalente en Black."
    raise ValueError(f"Fuente sin clasificar: {file}")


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
