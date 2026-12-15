"""Inventario del árbol fijado de Proton. La presencia de un archivo no acredita su uso."""

import configparser
import os
from pathlib import Path, PurePosixPath
import re
import subprocess


REV = "b1ffec60acdbc2e6654eb150a3594c28a79acd57"

REVIEW = ("state", "behavior", "evidence", "test", "pending")
STATES = {"out_of_scope", "missing", "unverified", "partial", "verified"}


def _test_exists(root, files, test):
    suite, _, name = test.partition(":")
    if suite == "probe" and re.fullmatch(r"[a-z0-9-]+", name):
        return any(f"probes/{name}.{suffix}" in files for suffix in ("c", "S"))
    if suite == "native" and re.fullmatch(r"[a-z0-9_-]+", name):
        return (f"probes/{name}.cpp" in files
                and name in (root / "probes/native.txt").read_text().splitlines())
    if suite == "rust" and re.fullmatch(r"[a-z0-9_]+", name):
        case = re.compile(r"#\[test\]\s+fn\s+" + name + r"\s*\(")
        return any(f.endswith(".rs") and case.search((root / f).read_text()) for f in files)
    return False


def attach_reviews(patches, reviews, root):
    """Require a review for each patch at its exact pinned blob."""
    expected = {r["source"]: r["object"] for r in patches if r["kind"] == "patch"}
    seen = {}
    root = root.resolve()
    for row in reviews:
        key = row.get("source")
        if (tuple(row) != ("source", "object", *REVIEW) or key not in expected or key in seen
                or not all(isinstance(v, str) for v in row.values())):
            raise ValueError(f"unknown, malformed or duplicate review: {key}")
        if expected[key] != row["object"] or row["state"] not in STATES:
            raise ValueError(f"stale or invalid review: {key}")
        if not row["behavior"].strip() or not row["pending"].strip():
            raise ValueError(f"missing rationale: {key}")
        files = row["evidence"].split(",") if row["evidence"] else []
        if not files and row["state"] != "out_of_scope":
            raise ValueError(f"missing evidence: {key}")
        for path in files:
            src = root / path
            if (not path.startswith(("src/", "probes/", "native/", "android/", "tools/tests/"))
                    or ".." in PurePosixPath(path).parts or not src.resolve().is_relative_to(root)
                    or not src.is_file()):
                raise ValueError(f"invalid evidence for {key}: {path}")
        if row["state"] == "verified" and not _test_exists(root, files, row["test"]):
            raise ValueError(f"verified without named test: {key}")
        if row["state"] != "verified" and row["test"]:
            raise ValueError(f"unexpected verification: {key}")
        seen[key] = {k: row[k] for k in REVIEW}
    if missing := expected.keys() - seen.keys():
        raise ValueError(f"missing reviews: {sorted(missing)[:4]}")
    blank = dict.fromkeys(REVIEW, "")
    for row in patches:
        row.update(seen.get(row["source"], blank))


COMPONENTS = [
    ("FEX", "CPU", "revisar", "Comparar decodificación x86, memoria y excepciones con el traductor propio."),
    ("FEX_Config.json", "CPU", "datos", "Contrastar precisión x87, orden de memoria y límites de bloque."),
    ("wine", "Win32", "revisar", "Contrastar DLL, ABI y contratos de error con los servicios de Black."),
    ("wine-staging", "Win32", "referencia", "Separar las propuestas de staging del árbol fijado de Wine."),
    ("d7vk", "DirectDraw", "revisar", "Revisar superficies heredadas y presentación de Direct3D antiguo."),
    ("dxvk", "Direct3D 8–11", "revisar", "Contrastar estados, recursos, sincronización y DXGI."),
    ("vkd3d vkd3d-proton", "Direct3D 12", "revisar", "Distinguir variantes al contrastar colas, descriptores y barreras."),
    ("dxvk-igdext", "Intel", "escritorio", "Identificar consultas de extensiones antes de anunciar capacidades de Intel."),
    ("dxvk-nvapi nvidia-libs nvidia-libs/nvcuda nvidia-libs/nvcuda32 nvidia-libs/nvenc "
     "nvidia-libs/nvenc32 nvidia-libs/wine-nvml nvidia-libs/wine-nvoptix", "NVIDIA", "escritorio",
     "Separar consultas NVAPI de las interfaces que dependen del controlador NVIDIA y de su arquitectura."),
    ("SPIRV-Headers Vulkan-Headers vklayers/Vulkan-Utility-Libraries", "Vulkan", "compilación",
     "Comprobar versiones de las interfaces y extensiones usadas al compilar."),
    ("glslang", "Shaders", "revisar", "Contrastar validación y generación de SPIR-V con los shaders de prueba."),
    ("vklayers vklayers/low_latency_layer vklayers/pyroveil vklayers/vkBasalt", "Capas Vulkan", "escritorio",
     "Distinguir las capas externas de presentación y posprocesado de las funciones del dispositivo."),
    ("vulkan.py", "Vulkan", "linux", "Revisar la selección de adaptador sin depender del cargador Linux."),
    ("OpenXR-SDK openvr vrclient_x64 wineopenxr", "Realidad virtual", "escritorio",
     "Separar las interfaces XR del cliente y del entorno de ejecución disponible."),
    ("ffmpeg dav1d", "Vídeo", "revisar", "Contrastar códecs, formatos de salida, marcas de tiempo y drenaje."),
    ("media", "Vídeo", "datos", "Identificar muestras de medios y su generador para pruebas de reproducción."),
    ("pipewire", "Audio", "linux", "Separar el servicio de audio de Linux de las interfaces de Windows."),
    ("sbc", "Audio", "revisar", "Determinar si el códec Bluetooth SBC corresponde al sistema anfitrión o al invitado."),
    ("soundfonts", "MIDI", "datos", "Revisar el banco de instrumentos y sus condiciones de distribución."),
    ("kaldi openfst vosk-api", "Reconocimiento de voz", "revisar", "Verificar qué interfaces de reconocimiento se necesitan antes de evaluar modelos."),
    ("piper piper-phonemize", "Síntesis de voz", "revisar", "Separar las llamadas de síntesis de la fonetización y de los modelos de voz."),
    ("libpcap libsoup", "Red", "revisar", "Distinguir captura de paquetes y HTTP al evaluar las API solicitadas."),
    ("libxml2", "XML", "revisar", "Comparar lectura, codificación y errores de documentos XML."),
    ("graphene", "Geometría", "revisar", "Identificar las operaciones vectoriales y de matrices que exige el consumidor."),
    ("wayland-protocols libxkbcommon", "Ventanas y teclado", "escritorio", "Traducir requisitos de foco, teclado y ventanas al entorno de destino."),
    ("fonts fonts/liberation-fonts", "Texto", "datos", "Revisar cobertura de glifos, sustitución de fuentes y licencias."),
    ("locale", "Texto", "datos", "Comparar composición de teclas y configuraciones regionales."),
    ("icu", "Texto", "datos", "Examinar los paquetes ICU para x86 y x86-64 antes de elegir un equivalente."),
    ("lsteamclient steam_helper umu_helper discord-rpc-bridge", "Clientes externos", "escritorio",
     "Separar los contratos del cliente de los servicios, procesos y sesiones de escritorio."),
    ("protonfixes", "Compatibilidad", "referencia", "Extraer casos generales de API sin introducir reglas por título."),
    ("proton utilities.py filelock.py default_pfx.py", "Arranque", "linux",
     "Contrastar ciclo de vida, bloqueo y creación del prefijo de Wine con el entorno de Black."),
    ("compatibilitytool.vdf.template toolmanifest_arm64.vdf toolmanifest_x86_64.vdf "
     "proton_3.7_tracked_files user_settings.sample.py xalia-fixups.gudl", "Configuración", "datos",
     "Identificar manifiestos, ejemplos de configuración y archivos de migración del cliente."),
    ("xz bzip2", "Compresión", "revisar", "Determinar si la descompresión se exige al instalar o durante la ejecución."),
    ("banner-proton VERSION", "Versionado", "referencia", "Contrastar las versiones y procedencia declaradas en banner-proton/PINS con los objetos Git."),
    ("patches", "Parches", "referencia", "Consultar el inventario por archivo y verificar la receta antes de atribuir un cambio."),
    ("meson make Makefile Makefile.in configure.sh docker .github steampipe_fixups.py symstore",
     "Herramientas", "compilación", "Separar dependencias de construcción, empaquetado y símbolos de las API en ejecución."),
    (".coderabbit.yaml .gitattributes .gitignore .gitmodules", "Repositorio", "referencia",
     "Distinguir metadatos de desarrollo de los componentes distribuibles."),
    ("LICENSE LICENSE.proton dist.LICENSE", "Licencias", "referencia", "Consultar los términos propios y los de cada dependencia."),
    ("docs README.md CODECS.md PROGRESS_LOG.md WC3-CERTFIX.md proton_video_playback_checklist",
     "Documentación", "referencia", "Separar antecedentes y listas de comprobación de resultados verificados en Black."),
]

PATCH_GROUPS = {
    "discordrpc": ("Discord", "escritorio", "Identificar la dependencia del servicio de presencia y del cliente."),
    "dxvk": ("DXVK", "revisar", "Contrastar pérdida de foco, HDR, presentación y bloqueos de recursos compartidos."),
    "game-patches": ("Compatibilidad", "referencia", "Aislar la conducta general de la API sin copiar condiciones por título."),
    "ge-video-rework": ("Multimedia", "revisar", "Revisar negociación, drenaje y sincronización de Media Foundation y DirectShow."),
    "low_latency_layer": ("Capas Vulkan", "compilación", "Verificar la resolución de rutas de la capa al instalar."),
    "lsteamclient": ("Steam Input", "escritorio", "Separar el contrato de entrada y foco del cliente nativo."),
    "openvr": ("OpenVR", "compilación", "Revisar supuestos sobre el compilador del SDK."),
    "pipewire": ("PipeWire", "linux", "Contrastar el mapa de canales ALSA con la salida de audio de destino."),
    "proton": ("Integración Proton", "revisar", "Identificar el subsistema afectado antes de adaptar reloj, carga o presentación."),
    "proton-ds5-haptic": ("Mandos", "revisar", "Contrastar conexión en caliente, XInput, HID y audio háptico."),
    "steam_helper": ("Lanzadores", "escritorio", "Distinguir el cierre de procesos auxiliares del ciclo de vida del juego."),
    "vkd3d-proton": ("Direct3D 12", "revisar", "Contrastar esperas de presentación, ejecución de lotes y áreas de dibujo."),
    "vrclient": ("OpenVR", "compilación", "Revisar dependencias de Clang y libc++."),
    "wine-mono": (".NET", "revisar", "Contrastar metadatos, delegados y reflexión con pruebas del entorno administrado."),
    "wineopenxr": ("OpenXR", "escritorio", "Verificar detección del entorno XR y dependencia de SteamVR."),
    "bluetooth-le": ("Bluetooth LE", "revisar", "Comparar enumeración de dispositivos, eventos y retirada."),
    "em-fixups": ("Integración Wine", "revisar", "Separar llamadas Win32 de las adaptaciones del escritorio y del servidor."),
    "llvm-libc": ("Cargador Linux", "linux", "Identificar supuestos de libc sobre hilos y carga de procesos."),
    "mta-certificate": ("Certificados", "revisar", "Contrastar propiedades de certificados expuestas por crypt32."),
    "pending": ("Propuestas Wine", "revisar", "Delimitar la DLL y la conducta propuesta antes de contrastarla con Black."),
    "qcap-dshow-fixes": ("Captura DirectShow", "revisar", "Comparar negociación de medios y transferencia de estructuras WOW64."),
    "wine-staging": ("Wine Staging", "revisar", "Identificar la interfaz afectada y cotejarla con la versión de Wine fijada."),
    "wine-wayland": ("Wayland", "escritorio", "Aislar foco, eventos de entrada y presentación del protocolo Wayland."),
    "wineland-child-rendering": ("Ventanas hijas", "escritorio", "Contrastar composición y recorte de ventanas hijas fuera del compositor Wayland."),
    "winepipewire": ("PipeWire", "linux", "Distinguir enumeración de audio de la integración con el servicio Linux."),
}


def _fex_patch(path):
    number = int(path.name.split("-", 1)[0])
    if "rpmalloc" in path.parts or number in (2, 7):
        return "FEX y herramientas", "compilación", "Comprobar requisitos del compilador, del asignador y de la instalación."
    if number in (5, 15, 19):
        return "FEX y escritorio", "escritorio", "Separar los puentes OpenGL, EGL o Wayland de la traducción de CPU."
    if number == 30:
        return "FEX y Vulkan", "revisar", "Distinguir el puente de ABI de 32 bits de las llamadas Vulkan del anfitrión."
    if number in (3, 6, 20, 27, 33, 34, 35, 37, 40, 43, 44, 45, 46):
        return "FEX y memoria", "revisar", "Contrastar límites, permisos de páginas e invalidación del código traducido."
    if number in (8, 9, 10, 11, 12, 36, 38, 41):
        return "FEX y contexto", "revisar", "Verificar restauración de registros, pila y excepciones al cruzar la ABI."
    if number in (39, 47):
        return "FEX y caché", "revisar", "Delimitar las regiones decodificadas que se leen al guardar bloques."
    if number == 42:
        return "FEX y CPU", "revisar", "Probar tamaño de dirección de 32 bits en operaciones de cadenas."
    return "FEX y Linux", "linux", "Separar interfaces de procesos y llamadas Linux de las API de Windows."


def _patch(path):
    scope = path.parent.relative_to("patches")
    if path.suffix != ".patch":
        if "tests" in scope.parts:
            return "test", (".NET", "referencia", "Evaluar la prueba y sus datos de entrada sin ejecutar código externo.")
        if path.suffix == ".sh":
            return "script", ("Preparación", "compilación", "Leer condiciones de selección y orden de los parches.")
        if path.suffix == ".md":
            return "docs", ("Documentación", "referencia", "Consultar las restricciones documentadas para esta serie.")
        return "config", ("Metadatos", "datos", "Verificar la configuración o la referencia de versión de la serie.")
    group = scope.parts[0]
    if group == "fex":
        return "patch", _fex_patch(path)
    if group == "wine-hotfixes":
        group = scope.parts[1]
        if path.name.startswith(("winewayland-", "winex11-")) or scope.name.startswith("winex11-"):
            return "patch", ("Ventanas Linux", "escritorio", "Separar el comportamiento Win32 de X11 y Wayland.")
    return "patch", PATCH_GROUPS[group]


def _git(path, *args):
    return subprocess.check_output(["git", "-C", path, *args], encoding="utf-8",
                                   env={**os.environ, "GIT_NO_LAZY_FETCH": "1", "GIT_NO_REPLACE_OBJECTS": "1"})


def _row(source, scope, kind, info, oid, upstream="", marker=""):
    family, status, detail = info
    return dict(source=source, scope=scope, kind=kind, family=family, status=status,
                detail=detail, revision=REV, object=oid, upstream=upstream, marker=marker)


def collect(path: Path) -> dict[str, list[dict[str, str]]]:
    modules = configparser.ConfigParser(interpolation=None)
    modules.read_string(_git(path, "show", f"{REV}:.gitmodules"))
    urls = {modules[s]["path"]: modules[s]["url"] for s in modules.sections()}
    groups = {item: (family, status, detail)
              for names, family, status, detail in COMPONENTS for item in names.split()}
    components, patches = [], []
    tree = _git(path, "ls-tree", "-r", "-t", "-z", REV)
    for record in tree.rstrip("\0").split("\0"):
        metadata, source = record.split("\t", 1)
        mode, kind, oid = metadata.split()
        if mode == "160000" or "/" not in source:
            scope = "nested" if "/" in source else "root"
            if mode == "160000":
                kind = "gitlink"
            upstream = urls[source] if kind == "gitlink" else ""
            components.append(_row(source, scope, kind, groups[source], oid, upstream))
        elif source.startswith("patches/") and kind == "blob":
            file = PurePosixPath(source)
            scope = file.parent.relative_to("patches")
            marker = next((s for s in scope.parts if s in ("disabled", "pending")), "")
            kind, info = _patch(file)
            patches.append(_row(source, str(scope), kind, info, oid, marker=marker))
    return {"proton_components": components, "proton_patches": patches}
